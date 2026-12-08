//! Opt-in local API for other programs on this computer. Protocol: `docs/local-api.md`.
//!
//! A program that holds the owner's access key opens a pipe or socket only this OS user can
//! reach, proves the key without sending it, and is then pushed session and call state.
//! There is no TCP port, so a web page or another computer cannot connect. It is read-only:
//! state stays in memory and nothing is sent to Discord.
//!
//! The key is made the first time the API is switched on and is kept only in memory: it
//! lasts until the app closes, through any number of off and on switches.

use client_core::State;
use client_core::voice::{Call, Participant, Phase};
use diagnostics::{Category, Level};
use hmac::{Hmac, Mac};
use model::Id;
use platform::game_activity::{Listener, Stream, private_endpoint};
use serde::{Serialize, Serializer};
use serde_json::{Value, json};
use sha2::Sha256;
use std::{
	io,
	sync::{
		Arc, Mutex, PoisonError,
		atomic::{AtomicBool, Ordering},
	},
	time::Duration,
};
use tokio::{
	io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
	sync::{Notify, mpsc, watch},
	task::JoinSet,
};
use ui::{LocalApiState, LocalApiStatus};
use zeroize::Zeroizing;

/// `\\.\pipe\serein-api` on Windows, `serein-api.sock` in the runtime directory elsewhere.
const ENDPOINT: &str = "serein-api";
const VERSION: u32 = 1;
const MAX_CLIENTS: usize = 8;
/// Requests are a few short fields; anything longer is not this protocol.
const MAX_REQUEST: usize = 4 * 1024;
const MAX_MEMBERS: usize = 64;
const NAME_CHARS: usize = 64;
const CLIENT_NAME_CHARS: usize = 32;
const NONCE_CHARS: usize = 64;
const HANDSHAKE: Duration = Duration::from_secs(5);
const WRITE: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(1);

type Key = Arc<Zeroizing<String>>;
type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Identity {
	#[serde(serialize_with = "id_text")]
	id: u64,
	name: String,
	avatar: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Member {
	#[serde(serialize_with = "id_text")]
	user_id: u64,
	name: String,
	avatar: Option<String>,
	/// Playback percent on this device, 0–200.
	volume: u16,
	/// Silenced on this device only.
	muted: bool,
	self_mute: bool,
	self_deaf: bool,
	speaking: bool,
}

impl Member {
	/// Everything but `speaking`, which changes far more often and has its own event.
	fn same_settings(&self, other: &Self) -> bool {
		self.name == other.name
			&& self.avatar == other.avatar
			&& self.volume == other.volume
			&& self.muted == other.muted
			&& self.self_mute == other.self_mute
			&& self.self_deaf == other.self_deaf
	}
}

/// Snowflakes exceed what JavaScript numbers hold, so every ID is sent as text.
fn id_text<S: Serializer>(id: &u64, serializer: S) -> Result<S::Ok, S::Error> {
	serializer.collect_str(id)
}

fn optional_id(id: u64) -> Option<String> {
	(id != 0).then(|| id.to_string())
}

fn signed_in(state: &State) -> Option<&model::User> {
	state
		.user
		.as_ref()
		.filter(|_| state.demo || state.auth == client_core::auth::AuthState::Authenticated)
}

/// A failed call reads as no call, so a client drops its room instead of keeping a stale one.
fn active_call(state: &State) -> Option<&Call> {
	state
		.voice
		.active
		.as_ref()
		.filter(|call| call.phase != Phase::Failed)
}

/// Everything the API may show. Nothing else in the session can be read through it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
	user: Option<Identity>,
	mute: bool,
	deaf: bool,
	/// Zero while not in a call.
	channel_id: u64,
	guild_id: u64,
	/// Sorted by user ID, own account included.
	members: Vec<Member>,
}

impl Snapshot {
	/// Builds the view from the signed-in session. A signed-out window shows nothing.
	pub fn capture(state: &State, ui: &ui::MessagingUi) -> Self {
		let Some(own) = signed_in(state) else {
			return Self::default();
		};
		let call = active_call(state);
		// Discord's indicator, and what the call sends: deafening always reads as muted.
		let (mute, deaf) = call.map_or(
			(ui.voice_muted || ui.voice_deafened, ui.voice_deafened),
			|call| (call.self_muted(), call.deafened),
		);
		let mut members = Vec::new();
		if let Some(call) = call {
			// Own account first, then by ID: a call over the limit lists the same people
			// however it orders them, and never drops the owner.
			let mut people: Vec<_> = call
				.participants
				.iter()
				.filter(|person| person.user.0 != 0)
				.collect();
			people.sort_by_key(|person| (person.user != own.id, person.user.0));
			people.dedup_by_key(|person| person.user);
			people.truncate(MAX_MEMBERS);
			members.extend(
				people
					.into_iter()
					.map(|person| member_of(state, ui, call, own.id, (mute, deaf), person)),
			);
			members.sort_by_key(|member| member.user_id);
		}
		Self {
			user: Some(Identity {
				id: own.id.0,
				name: bounded_name(&own.name),
				avatar: avatar_hash(own),
			}),
			mute,
			deaf,
			channel_id: call.map_or(0, |call| call.channel.0),
			guild_id: call.and_then(|call| call.guild).map_or(0, |id| id.0),
			members,
		}
	}

	fn session(&self) -> Value {
		json!({ "signed_in": self.user.is_some(), "user": self.user })
	}

	fn voice(&self) -> Value {
		json!({
			"connected": self.channel_id != 0,
			"channel_id": optional_id(self.channel_id),
			"guild_id": optional_id(self.guild_id),
			"mute": self.mute,
			"deaf": self.deaf,
			"members": self.members,
		})
	}

	fn topic(&self, topic: Topic) -> Value {
		match topic {
			Topic::Session => self.session(),
			Topic::Voice => self.voice(),
		}
	}
}

fn member_of(
	state: &State,
	ui: &ui::MessagingUi,
	call: &Call,
	own: Id,
	(own_mute, own_deaf): (bool, bool),
	participant: &Participant,
) -> Member {
	// The call view's sources in the call view's order, so a client is not shown a name the
	// owner does not see.
	let (name, avatar) = ui::call_participant(state, call, participant.user)
		.map_or((String::new(), None), |(user, name)| {
			(bounded_name(name), avatar_hash(user))
		});
	let is_own = participant.user == own;
	Member {
		user_id: participant.user.0,
		name,
		avatar,
		volume: if is_own {
			100
		} else {
			ui.voice_user_volume_percent(participant.user)
		},
		muted: !is_own && ui.voice_user_mutes().contains(&participant.user.0),
		self_mute: if is_own { own_mute } else { participant.muted },
		self_deaf: if is_own {
			own_deaf
		} else {
			participant.deafened
		},
		speaking: ui.voice_speaking.contains(&participant.user),
	}
}

fn avatar_hash(user: &model::User) -> Option<String> {
	user.avatar
		.as_deref()
		.filter(|hash| model::valid_avatar_hash(hash))
		.map(str::to_owned)
}

fn bounded_name(value: &str) -> String {
	value.chars().take(NAME_CHARS).collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Topic {
	Session = 1,
	Voice = 2,
}

impl Topic {
	const ALL: [Self; 2] = [Self::Session, Self::Voice];

	fn name(self) -> &'static str {
		match self {
			Self::Session => "session",
			Self::Voice => "voice",
		}
	}
}

/// Appends one frame: a little-endian `u32` byte length, then that much JSON.
fn push(out: &mut Vec<u8>, message: &Value) {
	let start = out.len();
	out.extend_from_slice(&[0; 4]);
	// Writing an owned JSON value into memory cannot fail.
	let _ = serde_json::to_writer(&mut *out, message);
	let length = (out.len() - start - 4) as u32;
	out[start..start + 4].copy_from_slice(&length.to_le_bytes());
}

fn event(topic: Topic, kind: &str, data: Value) -> Value {
	json!({ "op": "event", "topic": topic.name(), "type": kind, "data": data })
}

/// Frames that take a subscriber of `topics` from `old` to `new`. A client that fell behind
/// gets the difference to the newest state, so nothing queues up behind a slow reader.
fn diff(old: &Snapshot, new: &Snapshot, topics: u8, out: &mut Vec<u8>) {
	if topics & Topic::Session as u8 != 0 && old.user != new.user {
		push(out, &event(Topic::Session, "state", new.session()));
	}
	if topics & Topic::Voice as u8 == 0 {
		return;
	}
	let voice = |kind: &str, data: Value| event(Topic::Voice, kind, data);
	if (old.channel_id, old.guild_id) != (new.channel_id, new.guild_id) {
		push(out, &voice("state", new.voice()));
		return;
	}
	if (old.mute, old.deaf) != (new.mute, new.deaf) {
		push(
			out,
			&voice("self", json!({ "mute": new.mute, "deaf": new.deaf })),
		);
	}
	let find = |members: &[Member], id: u64| {
		members
			.binary_search_by_key(&id, |member| member.user_id)
			.ok()
	};
	for before in &old.members {
		if find(&new.members, before.user_id).is_none() {
			let user = before.user_id.to_string();
			push(out, &voice("member_leave", json!({ "user_id": user })));
		}
	}
	for member in &new.members {
		let Some(before) = find(&old.members, member.user_id).map(|at| &old.members[at]) else {
			push(out, &voice("member_join", json!(member)));
			continue;
		};
		if !before.same_settings(member) {
			push(out, &voice("member_update", json!(member)));
		} else if before.speaking != member.speaking {
			let user = member.user_id.to_string();
			push(
				out,
				&voice(
					"speaking",
					json!({ "user_id": user, "speaking": member.speaking }),
				),
			);
		}
	}
}

fn hex(bytes: &[u8]) -> String {
	use std::fmt::Write;
	bytes
		.iter()
		.fold(String::with_capacity(bytes.len() * 2), |mut text, byte| {
			let _ = write!(text, "{byte:02x}");
			text
		})
}

fn unhex(text: &str) -> Option<[u8; 32]> {
	let text = text.as_bytes();
	if text.len() != 64 {
		return None;
	}
	let digit = |byte: u8| (byte as char).to_digit(16).map(|value| value as u8);
	let mut out = [0; 32];
	for (slot, [high, low]) in out.iter_mut().zip(text.as_chunks::<2>().0) {
		*slot = digit(*high)? << 4 | digit(*low)?;
	}
	Some(out)
}

fn random_hex() -> String {
	let mut bytes = Zeroizing::new([0u8; 32]);
	getrandom::fill(&mut bytes[..]).expect("the OS provides randomness");
	hex(&bytes[..])
}

fn fresh_key() -> Key {
	Arc::new(Zeroizing::new(random_hex()))
}

/// HMAC-SHA256 over both nonces. `role` keeps a client's proof from being replayed as the
/// server's, and the fresh server nonce keeps an old proof from opening a new connection.
fn mac(key: &str, role: &str, server: &str, client: &str) -> Hmac<Sha256> {
	let mut mac =
		Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC accepts any key length");
	mac.update(format!("serein-local-api/{VERSION} {role} {server} {client}").as_bytes());
	mac
}

/// Length-prefixed request frames. A read cancelled part-way keeps its bytes here.
#[derive(Default)]
struct Input(Vec<u8>);

impl Input {
	fn take(&mut self) -> io::Result<Option<Vec<u8>>> {
		let Some(header) = self.0.first_chunk::<4>() else {
			return Ok(None);
		};
		let length = u32::from_le_bytes(*header) as usize;
		if length > MAX_REQUEST {
			return Err(io::ErrorKind::InvalidData.into());
		}
		if self.0.len() < 4 + length {
			return Ok(None);
		}
		let frame = self.0[4..4 + length].to_vec();
		self.0.drain(..4 + length);
		Ok(Some(frame))
	}

	/// The buffer never holds more than one unfinished frame plus one read.
	async fn next(&mut self, reader: &mut (impl AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
		let mut chunk = [0u8; 1024];
		loop {
			if let Some(frame) = self.take()? {
				return Ok(frame);
			}
			let read = reader.read(&mut chunk).await?;
			if read == 0 {
				return Err(io::ErrorKind::UnexpectedEof.into());
			}
			self.0.extend_from_slice(&chunk[..read]);
		}
	}
}

/// What each connection shares with the UI thread.
#[derive(Clone)]
struct Shared {
	/// Odd while the owner has the API on. Every switch adds one, so a listener that started
	/// under an earlier value knows it was switched off since, even when it is on again.
	enabled: watch::Receiver<u64>,
	snapshots: watch::Receiver<Arc<Snapshot>>,
	wake: Wake,
	/// A wrong key was already logged since the API was switched on.
	refused: Arc<AtomicBool>,
}

async fn send(writer: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> bool {
	matches!(
		tokio::time::timeout(WRITE, writer.write_all(bytes)).await,
		Ok(Ok(()))
	)
}

/// Hello, then the client's proof, then ours. Returns the name the client gave itself, or
/// the error code it is refused with. Nothing about the session is sent before the proof.
async fn handshake(
	reader: &mut (impl AsyncRead + Unpin),
	writer: &mut (impl AsyncWrite + Unpin),
	input: &mut Input,
	key: &str,
) -> Result<String, &'static str> {
	let server = random_hex();
	let mut out = Vec::new();
	push(
		&mut out,
		&json!({ "op": "hello", "v": VERSION, "nonce": server }),
	);
	if !send(writer, &out).await {
		return Err("timeout");
	}
	let frame = input.next(reader).await.map_err(|_| "bad_frame")?;
	let auth: Value = serde_json::from_slice(&frame).map_err(|_| "bad_frame")?;
	let text = |field: &str| auth.get(field).and_then(Value::as_str).unwrap_or("");
	let client = text("nonce");
	if text("op") != "auth"
		|| client.len() != NONCE_CHARS
		|| !client.bytes().all(|byte| byte.is_ascii_hexdigit())
	{
		return Err("bad_request");
	}
	// `verify_slice` compares in constant time.
	let proven = unhex(text("proof")).is_some_and(|proof| {
		mac(key, "client", &server, client)
			.verify_slice(&proof)
			.is_ok()
	});
	if !proven {
		return Err("unauthorized");
	}
	let proof = hex(&mac(key, "server", &server, client).finalize().into_bytes());
	let topics = Topic::ALL.map(Topic::name);
	out.clear();
	push(
		&mut out,
		&json!({ "op": "ready", "v": VERSION, "proof": proof, "topics": topics }),
	);
	if !send(writer, &out).await {
		return Err("timeout");
	}
	// Shown in Settings, so control, text-direction and the common invisible characters are
	// dropped. The list is not every blank in Unicode; the name is a label, not an identity.
	Ok(text("name")
		.chars()
		.filter(|character| {
			!character.is_control()
				&& !matches!(
					character,
					'\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{115F}' | '\u{1160}' | '\u{180E}'
						| '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}'
						| '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}'
						| '\u{FEFF}' | '\u{FFA0}' | '\u{E0000}'..='\u{E0FFF}'
				)
		})
		.take(CLIENT_NAME_CHARS)
		.collect::<String>()
		.trim()
		.to_owned())
}

/// Tells the peer why, then waits briefly for it to hang up: closing a pipe at once can
/// discard the reason before the peer reads it.
async fn refuse(
	reader: &mut (impl AsyncRead + Unpin),
	writer: &mut (impl AsyncWrite + Unpin),
	code: &str,
) {
	let mut out = Vec::new();
	push(&mut out, &json!({ "op": "error", "code": code }));
	if send(writer, &out).await {
		let _ = tokio::time::timeout(Duration::from_secs(1), reader.read(&mut [0u8; 64])).await;
	}
}

/// One client from hello to hang-up. `seat` runs once the key is proven; what it returns is
/// held until the client leaves.
async fn serve<S, T>(stream: S, key: Key, mut shared: Shared, seat: impl FnOnce(String) -> T)
where
	S: AsyncRead + AsyncWrite + Unpin,
{
	let (mut reader, mut writer) = tokio::io::split(stream);
	let mut input = Input::default();
	let welcome = tokio::time::timeout(
		HANDSHAKE,
		handshake(&mut reader, &mut writer, &mut input, &key),
	)
	.await;
	let _seat = match welcome.unwrap_or(Err("timeout")) {
		Ok(name) => seat(name),
		Err(code) => {
			// Once per switch-on: a program retrying a wrong key cannot fill the log.
			if code == "unauthorized" && !shared.refused.swap(true, Ordering::Relaxed) {
				diagnostics::record(Category::App, Level::Warn, "local api client refused");
			}
			return refuse(&mut reader, &mut writer, code).await;
		}
	};
	drop(key);
	// The state this client has been told about, and the topics it follows.
	let mut seen = Arc::new(Snapshot::default());
	let mut topics = 0u8;
	let mut out = Vec::new();
	loop {
		out.clear();
		let request = tokio::select! {
			frame = input.next(&mut reader) => match frame {
				Ok(frame) => Some(frame),
				Err(error) if error.kind() == io::ErrorKind::InvalidData => {
					return refuse(&mut reader, &mut writer, "bad_frame").await;
				}
				Err(_) => return,
			},
			changed = shared.snapshots.changed() => {
				if changed.is_err() {
					return;
				}
				None
			}
		};
		let latest = shared.snapshots.borrow_and_update().clone();
		// Switching the API off empties the view. That is a hang-up, not a sign-out, also for
		// a request that arrives in the same moment. The switch is read after the view: it is
		// cleared first, so an emptied view is never read with the switch still on.
		if shared.enabled.borrow().is_multiple_of(2) {
			return;
		}
		// Events first, so an answer never describes a state older than one already sent.
		diff(&seen, &latest, topics, &mut out);
		seen = latest;
		if let Some(frame) = request {
			let Ok(request) = serde_json::from_slice::<Value>(&frame) else {
				return refuse(&mut reader, &mut writer, "bad_frame").await;
			};
			respond(&request, &seen, &mut topics, &mut out);
		}
		if !out.is_empty() && !send(&mut writer, &out).await {
			return;
		}
	}
}

fn respond(request: &Value, state: &Snapshot, topics: &mut u8, out: &mut Vec<u8>) {
	let id = match request.get("id") {
		Some(id @ (Value::Number(_) | Value::String(_))) => id.clone(),
		_ => Value::Null,
	};
	let states = |mask: u8| -> Value {
		Topic::ALL
			.into_iter()
			.filter(|topic| mask & *topic as u8 != 0)
			.map(|topic| (topic.name().to_owned(), state.topic(topic)))
			.collect::<serde_json::Map<_, _>>()
			.into()
	};
	let result = match request.get("op").and_then(Value::as_str).unwrap_or("") {
		"subscribe" => requested_topics(request).map(|mask| {
			*topics |= mask;
			states(mask)
		}),
		"unsubscribe" => requested_topics(request).map(|mask| {
			*topics &= !mask;
			Value::Null
		}),
		"get" => requested_topics(request).map(states),
		_ => Err("unknown_op"),
	};
	push(
		out,
		&match result {
			Ok(data) => json!({ "op": "result", "id": id, "ok": true, "data": data }),
			Err(code) => json!({ "op": "result", "id": id, "ok": false, "error": code }),
		},
	);
}

fn requested_topics(request: &Value) -> Result<u8, &'static str> {
	let names = request
		.get("topics")
		.and_then(Value::as_array)
		.filter(|names| !names.is_empty())
		.ok_or("bad_request")?;
	names.iter().try_fold(0, |mask, name| {
		Topic::ALL
			.into_iter()
			.find(|topic| name.as_str() == Some(topic.name()))
			.map(|topic| mask | topic as u8)
			.ok_or("unknown_topic")
	})
}

/// Names of the apps that proved the key, for the settings page.
#[derive(Default)]
struct Roster {
	names: Mutex<Vec<(u64, String)>>,
	changed: Notify,
}

impl Roster {
	fn names(&self) -> Vec<String> {
		let names = self.names.lock().unwrap_or_else(PoisonError::into_inner);
		names.iter().map(|(_, name)| name.clone()).collect()
	}

	fn seat(self: Arc<Self>, id: u64, name: String) -> Seat {
		self.names
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.push((id, name));
		self.changed.notify_one();
		Seat(self, id)
	}
}

/// Removes its name when the client's task ends, however it ends.
struct Seat(Arc<Roster>, u64);

impl Drop for Seat {
	fn drop(&mut self) {
		self.0
			.names
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.retain(|(id, _)| *id != self.1);
		self.0.changed.notify_one();
	}
}

/// The listener's side of the channels [`LocalApi`] holds.
struct Link {
	enabled: watch::Receiver<u64>,
	reset: mpsc::Receiver<()>,
	status: watch::Sender<LocalApiStatus>,
	key: watch::Sender<Option<Key>>,
	shared: Shared,
}

impl Link {
	fn report(&self, next: LocalApiStatus) {
		let changed = self.status.send_if_modified(|current| {
			let changed = *current != next;
			if changed {
				*current = next;
			}
			changed
		});
		if changed {
			(self.shared.wake)();
		}
	}
}

async fn supervise(endpoint: String, mut link: Link) {
	// The key outlives the listener, so switching the API off and on serves the same one.
	let mut key = None;
	// Off: nothing is bound.
	while let Ok(session) = link
		.enabled
		.wait_for(|session| !session.is_multiple_of(2))
		.await
		.map(|session| *session)
	{
		let running = listen(&endpoint, session, &mut key, &mut link).await;
		// A reset the switch overtook still takes the old key out of force.
		if link.reset.try_recv().is_ok() {
			key = Some(fresh_key());
		}
		link.key.send_replace(None);
		link.report(LocalApiStatus::default());
		if !running {
			return;
		}
	}
}

fn serving(listening: bool, address: &str, roster: &Roster) -> LocalApiStatus {
	LocalApiStatus {
		state: if listening {
			LocalApiState::Listening
		} else {
			LocalApiState::Unavailable
		},
		endpoint: address.to_owned(),
		clients: roster.names(),
	}
}

async fn accept(listener: &mut Option<Listener>) -> io::Result<Stream> {
	match listener {
		Some(listener) => listener.accept().await,
		None => std::future::pending().await,
	}
}

/// Serves the switch-on numbered `session` until the owner turns the API off. Returns false
/// once the app itself is closing.
async fn listen(endpoint: &str, session: u64, kept: &mut Option<Key>, link: &mut Link) -> bool {
	let mut address = private_endpoint(endpoint).unwrap_or_default();
	link.report(LocalApiStatus {
		state: LocalApiState::Starting,
		endpoint: address.clone(),
		..LocalApiStatus::default()
	});
	let mut key = kept.get_or_insert_with(fresh_key).clone();
	link.key.send_replace(Some(key.clone()));
	link.shared.refused.store(false, Ordering::Relaxed);
	let roster = Arc::new(Roster::default());
	let mut clients = JoinSet::new();
	let mut listener = None;
	let mut next_client = 0u64;
	let mut paused = false;
	let mut retry = tokio::time::interval(RETRY);
	retry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
	loop {
		// Binding fails while another program owns the name; it is never joined or replaced.
		if listener.is_none()
			&& let Ok(bound) = Listener::bind_private(endpoint)
		{
			diagnostics::record(Category::App, Level::Info, "local api listening");
			// What was bound, in case the runtime directory appeared or moved since.
			address = bound.address();
			listener = Some(bound);
		}
		link.report(serving(listener.is_some(), &address, &roster));
		tokio::select! {
			// In order: a reset that arrives together with the switch-off is not left behind.
			biased;
			Some(()) = link.reset.recv() => {
				key = kept.insert(fresh_key()).clone();
				link.key.send_replace(Some(key.clone()));
				// Every connected app proved the old key.
				clients.shutdown().await;
			}
			changed = link.enabled.changed() => {
				if changed.is_err() {
					return false;
				}
				// Any other value is a switch-off, also when the owner switched back on
				// before this was polled: apps connected before it are hung up either way.
				if *link.enabled.borrow_and_update() != session {
					break;
				}
			}
			accepted = accept(&mut listener), if clients.len() < MAX_CLIENTS && !paused => match accepted {
				Ok(stream) => {
					next_client += 1;
					let (roster, id) = (roster.clone(), next_client);
					clients.spawn(serve(stream, key.clone(), link.shared.clone(), move |name| {
						roster.seat(id, name)
					}));
				}
				// Out of handles, or a pipe instance still closing. The endpoint is kept and
				// tried again on the next tick: on Windows it could not be bound again until
				// every connected app had left.
				Err(_) => paused = true,
			},
			Some(_) = clients.join_next(), if !clients.is_empty() => {}
			() = roster.changed.notified() => {}
			_ = retry.tick(), if listener.is_none() || paused => paused = false,
		}
	}
	clients.shutdown().await;
	diagnostics::record(Category::App, Level::Info, "local api stopped");
	true
}

/// The UI thread's handle. Dropping it closes the endpoint and every connection.
pub struct LocalApi {
	enabled: watch::Sender<u64>,
	snapshot: watch::Sender<Arc<Snapshot>>,
	reset: mpsc::Sender<()>,
	status: watch::Receiver<LocalApiStatus>,
	key: watch::Receiver<Option<Key>>,
	task: tokio::task::JoinHandle<()>,
}

impl LocalApi {
	/// Starts idle: nothing is bound until [`Self::publish`] is told the owner enabled it.
	pub fn start(handle: &tokio::runtime::Handle, wake: impl Fn() + Send + Sync + 'static) -> Self {
		Self::spawn(handle, ENDPOINT.into(), wake)
	}

	fn spawn(
		handle: &tokio::runtime::Handle,
		endpoint: String,
		wake: impl Fn() + Send + Sync + 'static,
	) -> Self {
		let (enabled, enabled_rx) = watch::channel(0);
		let (snapshot, snapshots) = watch::channel(Arc::new(Snapshot::default()));
		let (reset, reset_rx) = mpsc::channel(1);
		let (status_tx, status) = watch::channel(LocalApiStatus::default());
		let (key_tx, key) = watch::channel(None);
		let link = Link {
			enabled: enabled_rx.clone(),
			reset: reset_rx,
			status: status_tx,
			key: key_tx,
			shared: Shared {
				enabled: enabled_rx,
				snapshots,
				wake: Arc::new(wake),
				refused: Arc::default(),
			},
		};
		Self {
			enabled,
			snapshot,
			reset,
			status,
			key,
			task: handle.spawn(supervise(endpoint, link)),
		}
	}

	/// Follows the owner's switch. While it is on, `capture` supplies the newest view and
	/// clients hear about it only if it changed; while it is off, nothing is captured.
	pub fn publish(&self, enabled: bool, capture: impl FnOnce() -> Snapshot) {
		let switch = |session: &mut u64| {
			let flip = session.is_multiple_of(2) == enabled;
			*session += u64::from(flip);
			flip
		};
		if !enabled {
			if self.enabled.send_if_modified(switch) {
				self.snapshot.send_replace(Arc::default());
			}
			return;
		}
		let next = capture();
		self.snapshot.send_if_modified(|current| {
			let changed = **current != next;
			if changed {
				*current = Arc::new(next);
			}
			changed
		});
		// After the view, so the first app to connect never reads an empty one.
		self.enabled.send_if_modified(switch);
	}

	pub fn status(&self) -> watch::Ref<'_, LocalApiStatus> {
		self.status.borrow()
	}

	/// The access key, for the owner's Copy button. `None` while the API is off.
	pub fn key(&self) -> Option<Zeroizing<String>> {
		self.key.borrow().as_deref().cloned()
	}

	/// Replaces the key and disconnects every app. A reset already queued covers this one.
	pub fn reset_key(&self) {
		let _ = self.reset.try_send(());
	}
}

impl Drop for LocalApi {
	fn drop(&mut self) {
		self.task.abort();
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use client_core::voice::RosterEntry;
	use model::{AccountKind, ClientPlatforms, Member as RosterMember, User};
	use std::time::Instant;
	use tokio::time::timeout;

	const KEY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
	const WAIT: Duration = Duration::from_secs(5);

	fn person(id: u64, name: &str) -> User {
		User {
			kind: AccountKind::Human,
			webhook: false,
			id: Id(id),
			name: name.into(),
			username: None,
			avatar: None,
			discriminator: 0,
			primary_guild: None,
			cosmetics: None,
		}
	}

	fn participant(user: u64, muted: bool) -> Participant {
		Participant {
			user: Id(user),
			muted,
			deafened: false,
			server_muted: false,
			server_deafened: false,
			video: false,
			streaming: false,
			suppressed: false,
			request_to_speak: false,
		}
	}

	// `voice::State` keeps call bookkeeping private, so the fixture fills the public fields
	// after `Default` instead of building the struct in one literal.
	#[allow(clippy::field_reassign_with_default)]
	fn signed_in() -> (State, ui::MessagingUi) {
		let mut state = State::default();
		state.demo = true;
		state.auth = client_core::auth::AuthState::Authenticated;
		state.user = Some(person(10, "Mina"));
		state.voice.active = Some(Call {
			channel: Id(50),
			guild: Some(Id(7)),
			connected_at: Some(Instant::now()),
			channel_started_at: None,
			server_muted: false,
			server_deafened: false,
			request: 1,
			phase: Phase::Connected,
			muted: false,
			deafened: false,
			participants: vec![participant(10, false), participant(20, true)],
			camera: false,
			watching: [None; 2],
			error: None,
			reconnecting: None,
			suppressed: false,
			request_to_speak: false,
		});
		state.voice.roster.push(RosterEntry {
			guild: Id(7),
			channel: Id(50),
			participant: participant(20, true),
			member: Some(RosterMember {
				roles: Vec::new(),
				user: person(20, "ada"),
				nick: Some("Ada".into()),
				status: None,
				custom_status: None,
				activities: Vec::new(),
				clients: ClientPlatforms::default(),
			}),
		});
		(state, ui::MessagingUi::default())
	}

	fn member(user_id: u64, name: &str) -> Member {
		Member {
			user_id,
			name: name.into(),
			avatar: None,
			volume: 100,
			muted: false,
			self_mute: false,
			self_deaf: false,
			speaking: false,
		}
	}

	/// Mina (10) in channel 50 with Ada (20).
	fn room() -> Snapshot {
		Snapshot {
			user: Some(Identity {
				id: 10,
				name: "Mina".into(),
				avatar: None,
			}),
			channel_id: 50,
			members: vec![member(10, "Mina"), member(20, "Ada")],
			..Snapshot::default()
		}
	}

	async fn read(stream: &mut (impl AsyncRead + Unpin)) -> Value {
		let mut header = [0u8; 4];
		timeout(WAIT, stream.read_exact(&mut header))
			.await
			.expect("a frame arrives")
			.unwrap();
		let mut body = vec![0; u32::from_le_bytes(header) as usize];
		stream.read_exact(&mut body).await.unwrap();
		serde_json::from_slice(&body).unwrap()
	}

	async fn write(stream: &mut (impl AsyncWrite + Unpin), message: Value) {
		let mut out = Vec::new();
		push(&mut out, &message);
		stream.write_all(&out).await.unwrap();
	}

	/// The client's half of the handshake. Returns the server's answer after checking that a
	/// `ready` proves the key back.
	async fn authenticate(stream: &mut (impl AsyncRead + AsyncWrite + Unpin), key: &str) -> Value {
		let hello = read(stream).await;
		assert_eq!(hello["op"], "hello");
		let server = hello["nonce"].as_str().unwrap().to_owned();
		let client = random_hex();
		let proof = hex(&mac(key, "client", &server, &client).finalize().into_bytes());
		// The name carries a direction override and an invisible filler; Settings shows neither.
		let name = "\u{202E}Deck\u{3164}";
		let auth = json!({ "op": "auth", "name": name, "nonce": client, "proof": proof });
		write(stream, auth).await;
		let reply = read(stream).await;
		if reply["op"] == "ready" {
			let theirs = unhex(reply["proof"].as_str().unwrap()).unwrap();
			mac(key, "server", &server, &client)
				.verify_slice(&theirs)
				.expect("the server proves the key too");
		}
		reply
	}

	struct Rig {
		snapshots: watch::Sender<Arc<Snapshot>>,
		shared: Shared,
	}

	impl Rig {
		fn new(snapshot: Snapshot) -> Self {
			let (snapshots, receiver) = watch::channel(Arc::new(snapshot));
			Self {
				snapshots,
				shared: Shared {
					enabled: watch::channel(1).1,
					snapshots: receiver,
					wake: Arc::new(|| {}),
					refused: Arc::default(),
				},
			}
		}

		/// A new connection to a server holding [`KEY`].
		fn connect(&self) -> tokio::io::DuplexStream {
			let (client, server) = tokio::io::duplex(64 * 1024);
			let key = Arc::new(Zeroizing::new(KEY.to_owned()));
			tokio::spawn(serve(server, key, self.shared.clone(), |_| ()));
			client
		}

		async fn signed_in(&self) -> tokio::io::DuplexStream {
			let mut client = self.connect();
			assert_eq!(authenticate(&mut client, KEY).await["op"], "ready");
			client
		}
	}

	#[test]
	fn proof_matches_the_documented_construction() {
		let (server, client) = ("11".repeat(32), "22".repeat(32));
		let proof = |role| hex(&mac(KEY, role, &server, &client).finalize().into_bytes());
		// Computed independently: HMAC-SHA256(key text, "serein-local-api/1 <role> <s> <c>").
		assert_eq!(
			proof("client"),
			"72021e203224508142d4cf926521ca6b9c904aae47ff176774cf3045d0fa769a"
		);
		assert_eq!(
			proof("server"),
			"2e51534838c33f5e4a9ed4878544f57fc5c78e7f5c56d2e2836dc083ab1172a6"
		);
	}

	#[tokio::test]
	async fn nothing_is_readable_without_proving_the_key() {
		let rig = Rig::new(room());

		let mut wrong = rig.connect();
		let refused = authenticate(&mut wrong, &"f".repeat(64)).await;
		assert_eq!(refused, json!({ "op": "error", "code": "unauthorized" }));
		// Refused is closed: a request sent after it is not answered.
		write(&mut wrong, json!({ "op": "get", "topics": ["session"] })).await;
		closed(&mut wrong).await;

		// A request in place of the proof is refused, not answered.
		let mut eager = rig.connect();
		read(&mut eager).await;
		write(
			&mut eager,
			json!({ "op": "subscribe", "topics": ["voice"] }),
		)
		.await;
		assert_eq!(read(&mut eager).await["op"], "error");

		// A client proof replayed as the server's role does not open the door either.
		let mut replay = rig.connect();
		let server = read(&mut replay).await["nonce"]
			.as_str()
			.unwrap()
			.to_owned();
		let client = random_hex();
		let proof = hex(&mac(KEY, "server", &server, &client).finalize().into_bytes());
		write(
			&mut replay,
			json!({ "op": "auth", "nonce": client, "proof": proof }),
		)
		.await;
		assert_eq!(read(&mut replay).await["code"], "unauthorized");

		let mut client = rig.signed_in().await;
		write(
			&mut client,
			json!({ "op": "get", "id": 1, "topics": ["voice"] }),
		)
		.await;
		let answer = read(&mut client).await;
		assert_eq!(answer["id"], 1);
		assert_eq!(answer["data"]["voice"]["channel_id"], "50");
		assert!(answer["data"].get("session").is_none());
	}

	#[tokio::test]
	async fn a_subscriber_gets_changes_for_its_topics_only() {
		let rig = Rig::new(room());
		let mut client = rig.signed_in().await;
		write(
			&mut client,
			json!({ "op": "subscribe", "id": "a", "topics": ["voice"] }),
		)
		.await;
		let answer = read(&mut client).await;
		assert_eq!(answer["data"]["voice"]["members"][1]["user_id"], "20");

		// Session changed too, but this client follows voice: only the speaker is reported.
		let mut next = room();
		next.user.as_mut().unwrap().name = "Mina B".into();
		next.members[1].speaking = true;
		rig.snapshots.send_replace(Arc::new(next.clone()));
		let speaking = read(&mut client).await;
		assert_eq!(speaking["type"], "speaking");
		assert_eq!(
			speaking["data"],
			json!({ "user_id": "20", "speaking": true })
		);

		next.members[1].volume = 40;
		rig.snapshots.send_replace(Arc::new(next.clone()));
		let update = read(&mut client).await;
		assert_eq!(update["type"], "member_update");
		assert_eq!(update["data"]["volume"], 40);

		next.members.pop();
		rig.snapshots.send_replace(Arc::new(next.clone()));
		let leave = read(&mut client).await;
		assert_eq!(leave["type"], "member_leave");
		assert_eq!(leave["data"]["user_id"], "20");

		// Leaving the call replaces the room instead of listing each departure.
		next.channel_id = 0;
		next.members.clear();
		rig.snapshots.send_replace(Arc::new(next));
		let left = read(&mut client).await;
		assert_eq!(left["type"], "state");
		assert_eq!(left["data"]["connected"], false);
		assert_eq!(left["data"]["channel_id"], Value::Null);
	}

	#[tokio::test]
	async fn an_oversized_or_malformed_frame_ends_the_connection() {
		let rig = Rig::new(room());
		for frame in [
			(MAX_REQUEST as u32 + 1).to_le_bytes().to_vec(),
			[&2u32.to_le_bytes()[..], &b"{["[..]].concat(),
		] {
			let mut client = rig.signed_in().await;
			client.write_all(&frame).await.unwrap();
			let refused = read(&mut client).await;
			assert_eq!(refused, json!({ "op": "error", "code": "bad_frame" }));
			// Hanging up ends the server's short wait; it then closes without another frame.
			client.shutdown().await.unwrap();
			let mut rest = Vec::new();
			timeout(WAIT, client.read_to_end(&mut rest))
				.await
				.expect("the server closes")
				.unwrap();
			assert!(rest.is_empty());
		}
	}

	#[test]
	fn capture_shows_the_call_and_nothing_once_it_fails_or_the_owner_signs_out() {
		let (mut state, mut ui) = signed_in();
		// Ada also has a roster entry in another server, under another nickname, and this
		// call's own entry has no member yet: her name comes from this server's member list.
		let mut elsewhere = state.voice.roster[0].clone();
		(elsewhere.guild, elsewhere.channel) = (Id(99), Id(77));
		elsewhere.member.as_mut().unwrap().nick = Some("Elsewhere".into());
		let listed = state.voice.roster[0].member.take().unwrap();
		state.voice.roster.insert(0, elsewhere);
		state.members = Some(model::MemberList {
			guild: Some(Id(7)),
			channel: Id(50),
			request: 0,
			start: 0,
			slots: vec![Some(model::MemberSlot::Person(listed))],
			total: 1,
			lazy: false,
			freshness: model::Freshness::Fresh,
			groups: Vec::new(),
			ranges: Vec::new(),
		});
		ui.set_voice_user_volume_overrides(&[(20, 150)]);
		ui.set_voice_user_mutes(&[20]);
		ui.voice_speaking.push(Id(20));
		let snapshot = Snapshot::capture(&state, &ui);
		assert_eq!(snapshot.channel_id, 50);
		let [own, ada] = &snapshot.members[..] else {
			panic!("both people are in the room");
		};
		assert_eq!((own.user_id, own.volume, own.muted), (10, 100, false));
		// A local mute keeps the slider's percent, and the nickname wins over the username.
		assert_eq!(
			(ada.name.as_str(), ada.volume, ada.muted),
			("Ada", 150, true)
		);
		assert!(ada.self_mute && ada.speaking);

		// A private call reads no server's roster or member list, so no nickname follows her
		// into it. Nothing else names her here, so she has no name yet.
		let call = state.voice.active.as_mut().unwrap();
		(call.guild, call.channel) = (None, Id(60));
		let private = Snapshot::capture(&state, &ui);
		assert_eq!(private.members[1].name, "");
		assert_eq!(private.members[0].name, "Mina");

		state.voice.active.as_mut().unwrap().phase = Phase::Failed;
		let failed = Snapshot::capture(&state, &ui);
		assert_eq!(failed.channel_id, 0);
		assert!(failed.members.is_empty() && failed.user.is_some());

		// A real session that has expired shows nothing, the account included.
		(state.demo, state.auth) = (false, client_core::auth::AuthState::Expired);
		assert_eq!(Snapshot::capture(&state, &ui), Snapshot::default());
	}

	#[test]
	fn a_call_over_the_limit_lists_the_owner_and_the_lowest_ids() {
		let (mut state, ui) = signed_in();
		state.user = Some(person(900, "Mina"));
		// Seventy other people, and the owner's entry twice.
		state.voice.active.as_mut().unwrap().participants = (1..=70)
			.chain([900, 900])
			.map(|id| participant(id, false))
			.collect();
		let listed: Vec<_> = Snapshot::capture(&state, &ui)
			.members
			.iter()
			.map(|member| member.user_id)
			.collect();
		assert_eq!(listed, (1..=63).chain([900]).collect::<Vec<_>>());
	}

	#[test]
	fn deafened_reads_as_muted() {
		let (mut state, ui) = signed_in();
		state.voice.active.as_mut().unwrap().deafened = true;
		let snapshot = Snapshot::capture(&state, &ui);
		assert!(snapshot.mute && snapshot.deaf);
		assert!(snapshot.members[0].self_mute);
	}

	#[cfg(windows)]
	async fn open(endpoint: &str) -> io::Result<impl AsyncRead + AsyncWrite + Unpin> {
		tokio::net::windows::named_pipe::ClientOptions::new().open(endpoint)
	}

	#[cfg(unix)]
	async fn open(endpoint: &str) -> io::Result<impl AsyncRead + AsyncWrite + Unpin> {
		tokio::net::UnixStream::connect(endpoint).await
	}

	async fn closed(stream: &mut (impl AsyncRead + Unpin)) {
		let mut rest = Vec::new();
		// A torn-down pipe reports an error where a socket reports end of file.
		let _ = timeout(WAIT, stream.read_to_end(&mut rest))
			.await
			.expect("the connection is closed");
		assert!(rest.is_empty());
	}

	#[tokio::test]
	async fn the_endpoint_follows_the_switch_and_a_key_reset_disconnects_everyone() {
		// Short: a socket path holds about 100 bytes and macOS's temporary directory is long.
		let name = format!("sa-{:x}", getrandom::u64().unwrap());
		let endpoint = private_endpoint(&name).unwrap();
		let runtime = tokio::runtime::Handle::current();
		let api = LocalApi::spawn(&runtime, name, || {});
		let mut status = api.status.clone();
		let mut keys = api.key.clone();
		// Off by default: nothing is bound until the owner enables it.
		assert!(open(&endpoint).await.is_err());

		api.publish(true, room);
		timeout(
			WAIT,
			status.wait_for(|status| status.state == LocalApiState::Listening),
		)
		.await
		.expect("the endpoint binds")
		.unwrap();
		let first = api.key().unwrap();
		let mut client = open(&endpoint).await.unwrap();
		assert_eq!(authenticate(&mut client, &first).await["op"], "ready");
		timeout(WAIT, status.wait_for(|status| status.clients == ["Deck"]))
			.await
			.expect("the app is listed")
			.unwrap();

		api.reset_key();
		closed(&mut client).await;
		let second = timeout(
			WAIT,
			keys.wait_for(|key| key.as_ref().is_some_and(|key| **key != first)),
		)
		.await
		.expect("the key is replaced")
		.unwrap()
		.as_deref()
		.cloned()
		.unwrap();
		let mut stale = open(&endpoint).await.unwrap();
		assert_eq!(
			authenticate(&mut stale, &first).await["code"],
			"unauthorized"
		);
		let mut client = open(&endpoint).await.unwrap();
		assert_eq!(authenticate(&mut client, &second).await["op"], "ready");
		write(
			&mut client,
			json!({ "op": "subscribe", "topics": ["session"] }),
		)
		.await;
		assert_eq!(
			read(&mut client).await["data"]["session"]["signed_in"],
			true
		);

		// Switching off hangs up; a subscriber is not told the owner signed out first.
		api.publish(false, room);
		closed(&mut client).await;
		timeout(
			WAIT,
			status.wait_for(|status| status.state == LocalApiState::Off),
		)
		.await
		.expect("the listener stops")
		.unwrap();
		assert!(api.status().clients.is_empty() && api.status().endpoint.is_empty());
		assert!(api.key().is_none());
		timeout(WAIT, async {
			// The OS releases the name once the cancelled accept completes.
			while open(&endpoint).await.is_ok() {
				tokio::task::yield_now().await;
			}
		})
		.await
		.expect("the endpoint is gone");

		// Switching back on serves the same key: it lasts until the app closes, not until
		// the next toggle.
		api.publish(true, room);
		timeout(
			WAIT,
			status.wait_for(|status| status.state == LocalApiState::Listening),
		)
		.await
		.expect("the endpoint binds again")
		.unwrap();
		assert_eq!(api.key().unwrap(), second);

		// Off and on again before the listener looks: an app connected before is still hung up.
		let mut client = open(&endpoint).await.unwrap();
		assert_eq!(authenticate(&mut client, &second).await["op"], "ready");
		timeout(WAIT, status.wait_for(|status| status.clients == ["Deck"]))
			.await
			.expect("the app is listed again")
			.unwrap();
		api.publish(false, room);
		api.publish(true, room);
		closed(&mut client).await;
		timeout(
			WAIT,
			status.wait_for(|status| {
				status.state == LocalApiState::Listening && status.clients.is_empty()
			}),
		)
		.await
		.expect("the endpoint serves again")
		.unwrap();

		// A reset and a switch-off that reach the listener together: the reset is not lost.
		api.reset_key();
		api.publish(false, room);
		timeout(
			WAIT,
			status.wait_for(|status| status.state == LocalApiState::Off),
		)
		.await
		.expect("the listener stops again")
		.unwrap();
		api.publish(true, room);
		timeout(
			WAIT,
			status.wait_for(|status| status.state == LocalApiState::Listening),
		)
		.await
		.expect("the endpoint binds a third time")
		.unwrap();
		assert_ne!(api.key().unwrap(), second);
	}
}
