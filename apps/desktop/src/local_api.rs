//! Opt-in local API for other programs on this computer. Protocol: `docs/local-api.md`.
//!
//! A program that holds the owner's access key opens a pipe or socket only this OS user can
//! reach, proves the key without sending it, and is then pushed session and call state.
//! Changing voice needs a second opt-in. There is no TCP port, so a web page or another
//! computer cannot connect. State stays in memory, and nothing reaches Discord except the
//! mute and deafen an active call already reports.
//!
//! The key is kept in the OS credential store, and device preferences keep its [`key_id`].
//! A stored key is used only when the preferences name it, so every doubtful case (a reset
//! the store refused, a write that landed late, preferences that could not be read) ends
//! with a new key instead of an old one coming back.

use client_core::State;
use client_core::voice::{Call, Participant, Phase};
use diagnostics::{Category, Level};
use hmac::{Hmac, Mac};
use model::Id;
use platform::CredentialError;
use platform::game_activity::{Listener, Stream, private_endpoint};
use serde::{Serialize, Serializer};
use serde_json::{Value, json};
use sha2::Sha256;
use std::{
	future::Future,
	io,
	pin::Pin,
	sync::{
		Arc, Mutex, PoisonError,
		atomic::{AtomicBool, Ordering},
	},
	time::Duration,
};
use tokio::{
	io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
	sync::{Notify, mpsc, oneshot, watch},
	task::JoinSet,
};
use ui::{LocalApiKey, LocalApiState, LocalApiStatus};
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
/// How often the desktop repeats a failed save of the switch or the key ID.
pub const SAVE_RETRY: Duration = Duration::from_secs(5);

/// Paces the desktop's repeats of a save of the switch or the key ID that the disk is
/// behind on, and with them of a removal of the stored key that the store refused.
#[derive(Default)]
pub struct SaveRetry(Option<std::time::Instant>);

/// What one pass does while the disk is behind.
#[derive(Debug, PartialEq, Eq)]
pub struct SavePass {
	/// Send the preferences now.
	pub save: bool,
	/// Ask the store again for a removal it refused.
	pub withdraw: bool,
}

impl SaveRetry {
	/// Whether a save failed, or was refused before it was sent, since the disk caught up.
	pub fn failing(&self) -> bool {
		self.0.is_some()
	}
	pub fn caught_up(&mut self) {
		self.0 = None;
	}
	/// A save refused before it was sent, as by a full storage queue, goes again on every
	/// pass, and one that failed at each retry. A refused removal is asked again at each
	/// retry, whatever became of the save.
	pub fn pass(&mut self, now: std::time::Instant, saving: bool, dirty: bool) -> SavePass {
		let due = self.0.is_some_and(|at| at <= now);
		if due {
			self.0 = Some(now + SAVE_RETRY);
		}
		SavePass {
			save: !saving && (dirty || due),
			withdraw: due,
		}
	}
	/// After the pass: with no save under way, the one the disk is behind on is failing.
	pub fn settle(&mut self, now: std::time::Instant, saving: bool) {
		if !saving {
			self.0.get_or_insert(now + SAVE_RETRY);
		}
	}
}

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

/// The session and room a view describes. A voice change names the scope its client was
/// looking at. It is refused if that is not the newest one, and dropped if the owner has
/// moved on by the time it is applied.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Scope {
	generation: u64,
	/// The active call's request number, channel and Discord's moves so far; `None` while
	/// not in a call. Being moved keeps the request number, and a move back gives the first
	/// channel again, so the move count is needed too.
	call: Option<(u64, u64, u64)>,
}

impl Scope {
	fn of(state: &State) -> Self {
		Self {
			generation: state.generation,
			call: active_call(state).map(|call| (call.request, call.channel.0, state.voice.moves)),
		}
	}

	/// What a client echoes. It only has to differ whenever the scope does.
	fn token(&self) -> String {
		match self.call {
			Some((request, channel, moves)) => {
				format!("{:x}.{request:x}.{channel:x}.{moves:x}", self.generation)
			}
			None => format!("{:x}", self.generation),
		}
	}
}

fn signed_in(state: &State) -> Option<&model::User> {
	state
		.user
		.as_ref()
		.filter(|_| state.demo || state.auth == client_core::auth::AuthState::Authenticated)
}

/// A failed call reads as no call, so a client drops its room instead of keeping a stale one.
pub fn active_call(state: &State) -> Option<&Call> {
	state
		.voice
		.active
		.as_ref()
		.filter(|call| call.phase != Phase::Failed)
}

/// Whether an app may unmute the owner: wherever the owner's own button could. A failed
/// call bars nothing, because clients are shown it as no call.
fn may_unmute(state: &State) -> bool {
	state.demo || active_call(state).is_none_or(|call| state.can_speak(call.channel))
}

/// The part of a mute and deafen change an app asked for that is carried out. In a live
/// call the microphone and the speakers are opened only together with the message that
/// tells Discord, so `tell` is asked whether that can go out now. If it cannot, because
/// the Gateway is away or the pace is used up, the opening is not taken at all: none is
/// kept to be carried out later, when the owner may have moved on or cut the app off.
/// Closing is always taken.
pub fn admit(
	state: &State,
	(mute, deaf): (Option<bool>, Option<bool>),
	tell: impl FnOnce() -> bool,
) -> (Option<bool>, Option<bool>) {
	let mute = mute.filter(|mute| *mute || may_unmute(state));
	let opens = mute == Some(false) || deaf == Some(false);
	if opens && active_call(state).is_some() && (call_untold(state) || !tell()) {
		return (mute.filter(|mute| *mute), deaf.filter(|deaf| *deaf));
	}
	(mute, deaf)
}

/// In a call whose mute and deafen Discord cannot be told about right now, as while the
/// Gateway reconnects. The call's media may still be running.
pub fn call_untold(state: &State) -> bool {
	!state.demo && active_call(state).is_some_and(|call| !state.can_call(call.channel))
}

/// Closes the live call's microphone or speakers at once for a change an app asked for,
/// whatever the Gateway is doing: the call's media may be running while it reconnects, and
/// these flags are what gate it. Nothing is opened here. Returns whether Discord is still
/// to be told.
pub fn silence(state: &mut State, muted: bool, deafened: bool) -> bool {
	let live = |call: &&mut Call| call.phase != Phase::Failed;
	let Some(call) = state.voice.active.as_mut().filter(live) else {
		return false;
	};
	let was = (call.muted, call.deafened);
	call.muted |= muted;
	call.deafened |= deafened;
	was != (muted, deafened)
}

/// Paces what local API clients make Serein tell Discord. Discord documents a limit of 120
/// Gateway messages a minute for a client, shared with everything else Serein sends, and
/// the voice task's own queue holds eight. An app that flips mute in a loop must not use
/// up either: a burst of five, then one every two seconds.
pub struct Budget {
	left: u8,
	since: std::time::Instant,
}

impl Budget {
	const BURST: u8 = 5;
	pub const REFILL: Duration = Duration::from_secs(2);

	pub fn new(now: std::time::Instant) -> Self {
		Self {
			left: Self::BURST,
			since: now,
		}
	}

	/// Takes one send, if one is left.
	pub fn take(&mut self, now: std::time::Instant) -> bool {
		let earned = now.saturating_duration_since(self.since).as_secs() / Self::REFILL.as_secs();
		if earned >= u64::from(Self::BURST - self.left) {
			(self.left, self.since) = (Self::BURST, now);
		} else {
			self.left += earned as u8;
			self.since += Self::REFILL * earned as u32;
		}
		let granted = self.left > 0;
		self.left -= u8::from(granted);
		granted
	}
}

/// Everything the API may show. Nothing else in the session can be read through it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
	/// Never sent; stamps the changes a client asks for while looking at this view.
	scope: Scope,
	user: Option<Identity>,
	/// The owner's second opt-in: clients may change voice.
	control: bool,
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
			scope: Scope::of(state),
			user: Some(Identity {
				id: own.id.0,
				name: bounded_name(&own.name),
				avatar: avatar_hash(own),
			}),
			control: ui.local_api_control,
			mute,
			deaf,
			channel_id: call.map_or(0, |call| call.channel.0),
			guild_id: call.and_then(|call| call.guild).map_or(0, |id| id.0),
			members,
		}
	}

	fn session(&self) -> Value {
		json!({ "signed_in": self.user.is_some(), "user": self.user, "control": self.control })
	}

	fn voice(&self) -> Value {
		json!({
			"connected": self.channel_id != 0,
			"scope": self.scope.token(),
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

/// What a connection was let in under: the key it proved and the switch-on that accepted
/// it. A change it queued is applied only while both still stand.
#[derive(Clone)]
struct Grant {
	key: Key,
	session: u64,
}

/// A voice change a client asked for, stamped with the view it was accepted against and
/// the grant of the connection that asked.
pub struct Change {
	scope: Scope,
	grant: Grant,
	pub command: Command,
}

impl Change {
	/// The queue is drained on a later frame. A change must not land in the next call, in
	/// another session, or on someone who has left since the client asked.
	pub fn still_applies(&self, state: &State) -> bool {
		signed_in(state).is_some()
			&& self.scope == Scope::of(state)
			&& match self.command {
				Command::SelfVoice { .. } => true,
				Command::User { id, .. } => active_call(state)
					.is_some_and(|call| call.participants.iter().any(|person| person.user.0 == id)),
			}
	}
}

/// What a [`Change`] does; the UI thread applies it. Volume is a percent, 0–200.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
	SelfVoice {
		mute: Option<bool>,
		deaf: Option<bool>,
	},
	User {
		id: u64,
		volume: Option<u16>,
		mute: Option<bool>,
	},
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
	if topics & Topic::Session as u8 != 0 && (old.user != new.user || old.control != new.control) {
		push(out, &event(Topic::Session, "state", new.session()));
	}
	if topics & Topic::Voice as u8 == 0 {
		return;
	}
	let voice = |kind: &str, data: Value| event(Topic::Voice, kind, data);
	// A new scope is a new state even in the same room, as after leaving and joining again:
	// the client needs the scope to ask for changes.
	if old.scope != new.scope || (old.channel_id, old.guild_id) != (new.channel_id, new.guild_id) {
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

/// Names a key without revealing it: 64 bits of an HMAC under the key itself. Device
/// preferences keep this, never the key.
fn key_id(key: &str) -> String {
	let mut mac =
		Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC accepts any key length");
	mac.update(b"serein-local-api key id");
	hex(&mac.finalize().into_bytes()[..8])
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
	commands: mpsc::Sender<Change>,
	/// The switch-on the listener is serving, for [`Grant`].
	session: u64,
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
	let grant = Grant {
		key,
		session: shared.session,
	};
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
		// cleared first, so an emptied view is never read with the switch still on. A switch
		// back on is another session: this connection is not served by it either, also in
		// the moment before the listener has hung it up.
		if *shared.enabled.borrow() != shared.session {
			return;
		}
		// Events first, so an answer never describes a state older than one already sent.
		diff(&seen, &latest, topics, &mut out);
		seen = latest;
		if let Some(frame) = request {
			let Ok(request) = serde_json::from_slice::<Value>(&frame) else {
				return refuse(&mut reader, &mut writer, "bad_frame").await;
			};
			respond(&request, &seen, &mut topics, (&shared, &grant), &mut out);
		}
		if !out.is_empty() && !send(&mut writer, &out).await {
			return;
		}
	}
}

fn respond(
	request: &Value,
	state: &Snapshot,
	topics: &mut u8,
	asker: (&Shared, &Grant),
	out: &mut Vec<u8>,
) {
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
		"call" => call(request, state, asker).map(|()| Value::Null),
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

/// Queues one voice change for the UI thread. The result only says it was accepted; the
/// change itself arrives as events.
fn call(
	request: &Value,
	state: &Snapshot,
	(shared, grant): (&Shared, &Grant),
) -> Result<(), &'static str> {
	let method = request.get("method").and_then(Value::as_str).unwrap_or("");
	if !matches!(method, "voice.set_self" | "voice.set_user") {
		return Err("unknown_method");
	}
	let Some(own) = &state.user else {
		return Err("unavailable");
	};
	if !state.control {
		return Err("forbidden");
	}
	let params = request.get("params").unwrap_or(&Value::Null);
	let flag = |name: &str| match params.get(name) {
		None | Some(Value::Null) => Ok(None),
		Some(Value::Bool(value)) => Ok(Some(*value)),
		Some(_) => Err("bad_request"),
	};
	let mute = flag("mute")?;
	// The client says which view it acted on. `state` is the newest one, and its events may
	// still be on their way to a client that asked while looking at the one before: without
	// this, an unmute meant for one room would be accepted for the next.
	let scope = params.get("scope").and_then(Value::as_str);
	let current = scope.ok_or("bad_request")? == state.scope.token();
	let command = if method == "voice.set_self" {
		let deaf = flag("deaf")?;
		if mute.is_none() && deaf.is_none() {
			return Err("bad_request");
		}
		Command::SelfVoice { mute, deaf }
	} else {
		// Text only, as IDs are sent: a JSON number would lose digits in most clients.
		let id: u64 = params
			.get("user_id")
			.and_then(Value::as_str)
			.filter(|text| text.bytes().all(|byte| byte.is_ascii_digit()))
			.and_then(|text| text.parse().ok())
			.ok_or("bad_request")?;
		let volume = match params.get("volume") {
			None | Some(Value::Null) => None,
			Some(value) => Some(percent(value).ok_or("bad_request")?),
		};
		if volume.is_none() && mute.is_none() {
			return Err("bad_request");
		}
		if !current {
			return Err("stale");
		}
		// Only someone else in the current call: a client cannot fill the saved volume table
		// with people the owner never heard.
		if id == own.id || !state.members.iter().any(|member| member.user_id == id) {
			return Err("unknown_user");
		}
		Command::User { id, volume, mute }
	};
	if !current {
		return Err("stale");
	}
	let change = Change {
		scope: state.scope,
		grant: grant.clone(),
		command,
	};
	match shared.commands.try_send(change) {
		Ok(()) => {
			(shared.wake)();
			Ok(())
		}
		Err(mpsc::error::TrySendError::Full(_)) => Err("busy"),
		Err(mpsc::error::TrySendError::Closed(_)) => Err("unavailable"),
	}
}

/// A dial may overshoot, so a finite number is clamped to the slider's range.
fn percent(value: &Value) -> Option<u16> {
	let number = value.as_f64().filter(|number| number.is_finite())?;
	Some(number.round().clamp(0.0, 200.0) as u16)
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

/// Where the key is kept between runs: the OS credential store, or a stand-in in tests.
/// Every call is bounded by the implementation, so a stalled provider cannot hold the
/// listener or the app's exit.
trait KeyStore: Send + Sync + 'static {
	fn load(
		&self,
	) -> impl Future<Output = Result<Option<Zeroizing<String>>, CredentialError>> + Send;
	fn save(&self, key: &str) -> impl Future<Output = Result<(), CredentialError>> + Send;
	fn forget(&self) -> impl Future<Output = Result<(), CredentialError>> + Send;
}

/// The OS credential store. `scope` separates the entries of separate data roots.
struct OsStore {
	scope: String,
}

impl OsStore {
	/// The default data root has no scope. A root chosen with `SEREIN_DATA_DIR` keeps its
	/// own preferences, so it gets its own entry: one entry shared by two roots would be
	/// replaced by each in turn, since neither's preferences name the other's key.
	fn for_data_root() -> Self {
		let scope = std::env::var_os("SEREIN_DATA_DIR").map_or_else(String::new, |given| {
			let root = local_store::data_dir().unwrap_or_else(|_| given.into());
			let scope = data_root_scope(&root);
			// The default root chosen by name is still the default root.
			let default = local_store::default_data_dir().map(|default| data_root_scope(&default));
			if default.as_ref() == Some(&scope) {
				String::new()
			} else {
				scope
			}
		});
		Self { scope }
	}
}

/// Names a data root by the directory it is, not by how it was spelled: a trailing
/// separator, a link or other letter case opens the same preferences, and must not select
/// another entry and with it a new key.
fn data_root_scope(root: &std::path::Path) -> String {
	use sha2::Digest;
	// A directory that does not exist yet cannot be resolved; its spelling is tidied. The
	// store opens the data root, creating it, before the local API starts, so this is a run
	// whose preferences could not be read and that loads no stored key anyway.
	let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.components().collect());
	hex(&Sha256::digest(root.as_os_str().as_encoded_bytes())[..8])
}

impl KeyStore for OsStore {
	async fn load(&self) -> Result<Option<Zeroizing<String>>, CredentialError> {
		platform::local_api_key::load(&self.scope).await
	}
	async fn save(&self, key: &str) -> Result<(), CredentialError> {
		platform::local_api_key::save(&self.scope, key).await
	}
	async fn forget(&self) -> Result<(), CredentialError> {
		platform::local_api_key::forget(&self.scope).await
	}
}

/// What one store write found, for the key it was started for.
struct Written {
	key: Key,
	saved: bool,
	/// The store may still hold some key.
	held: bool,
}

type Write = Pin<Box<dyn Future<Output = Written> + Send>>;

/// Saves `key`, or failing that removes whatever the store holds. It owns what it needs, so
/// the listener keeps serving while a slow provider thinks.
async fn write<S: KeyStore>(store: Arc<S>, key: Key, held: bool) -> Written {
	let (saved, held) = match store.save(&key).await {
		Ok(()) => (true, true),
		// No store is running. One that held a key earlier still holds it when it returns.
		Err(CredentialError::NoStore) => (false, held),
		Err(_) => (false, store.forget().await.is_err()),
	};
	Written { key, saved, held }
}

/// The write under way, if any.
async fn written(saving: &mut Option<Write>) -> Written {
	match saving {
		Some(write) => write.await,
		None => std::future::pending().await,
	}
}

/// The key in force and what the credential store is confirmed to hold. It outlives the
/// listener, so switching the API off and on never changes a key that could not be saved.
struct Keys<S> {
	/// `None` for the fixture, which never touches the credential store.
	store: Option<Arc<S>>,
	key: Option<Key>,
	/// The [`key_id`] device preferences should hold: that of the key the store is confirmed
	/// to hold, or nothing. Only a stored key they name is ever loaded.
	named: Option<String>,
	/// The store holds exactly `key`.
	saved: bool,
	/// A store write for `key` is under way.
	saving: bool,
	/// The store could be neither written nor cleared, so it may still hold an earlier key.
	stale: bool,
	/// The store may hold a key that nothing here replaced: it held one when it last
	/// answered, or the preferences that would have named it could not be read.
	held: bool,
	/// This copy of Serein has had the endpoint in this run, so the stored key is its own
	/// to read, write and remove. True from the bind on, before any key is in force.
	owned: bool,
}

impl<S: KeyStore> Keys<S> {
	fn new(store: Option<S>) -> Self {
		Self {
			store: store.map(Arc::new),
			key: None,
			named: None,
			saved: false,
			saving: false,
			stale: false,
			held: false,
			owned: false,
		}
	}

	fn status(&self) -> LocalApiKey {
		// With no key in force yet, a switch-off whose removal the store refused still has
		// to reach Settings: the key the preferences name may come back after a restart.
		if self.key.is_none() && !self.stale {
			LocalApiKey::Pending
		} else if self.key.is_none() {
			LocalApiKey::Stale
		} else if self.saving {
			LocalApiKey::Saving
		} else if self.saved {
			LocalApiKey::Saved
		} else if self.stale {
			LocalApiKey::Stale
		} else {
			LocalApiKey::SessionOnly
		}
	}

	/// Adds what is known about the key. It is reported whether the listener is on or off,
	/// because device preferences follow it and must stop naming a key that was reset.
	fn describe(&self, status: LocalApiStatus) -> LocalApiStatus {
		LocalApiStatus {
			key: self.status(),
			key_id: self.named.clone(),
			..status
		}
	}

	/// The key to serve with. Called only once this instance owns the endpoint, so two
	/// running copies of Serein never both act on the stored key. In order: the key in force
	/// if the store still agrees, else the stored one if `named` (the ID device preferences
	/// hold) names it, else a new one. [`Self::begin`] then saves it if it has to be.
	///
	/// `trusted` is false when another program held the endpoint first. That may have been
	/// another copy of Serein, which may have reset the key since this one read its
	/// preferences, so neither the key held here nor the name read before is believed.
	async fn open(&mut self, named: Option<String>, trusted: bool) -> Key {
		// Before the store is asked: switching off can cut that read short.
		self.owned = true;
		if !trusted {
			(self.key, self.named, self.saved) = (None, None, false);
		} else if self.key.is_none() {
			self.named = named;
		}
		let Some(store) = self.store.clone() else {
			return self.key.get_or_insert_with(fresh_key).clone();
		};
		match (self.key.clone(), self.saved, self.named.clone()) {
			// Saved from here, but another copy may have replaced it while the API was off
			// in this one. A store that does not answer cannot say so, and the key stays.
			(Some(key), true, _) => match store.load().await {
				Ok(Some(stored)) if *stored == **key => return key,
				Ok(found) => self.held = found.is_some(),
				Err(_) => return key,
			},
			// An earlier write failed; switching on again is another chance.
			(Some(key), false, None) => return key,
			(_, _, Some(id)) => match store.load().await {
				Ok(Some(key)) if key_id(&key) == id => {
					(self.saved, self.held) = (true, true);
					return self.key.insert(Arc::new(key)).clone();
				}
				// Absent, or a key the preferences do not name: replaced below.
				Ok(found) => self.held = found.is_some(),
				// Unreadable for now. It may hold the named key, which nobody reset, so it is
				// left alone and this run uses a key of its own until the store answers.
				Err(_) => {
					self.held = true;
					return self.key.get_or_insert_with(fresh_key).clone();
				}
			},
			(None, _, None) => {}
		}
		self.replace()
	}

	/// Puts a new key in force at once, and stops naming any stored key: once device
	/// preferences are saved, nothing the store holds or receives late can be loaded.
	fn replace(&mut self) -> Key {
		(self.saved, self.saving) = (false, false);
		self.named = None;
		self.stale = self.store.is_some();
		self.key.insert(fresh_key()).clone()
	}

	/// Starts saving the key in force, unless the store already holds it or holds one the
	/// preferences still name. Until [`Self::settle`] hears that it was saved, no key is
	/// named: a write that is refused, never confirmed, or dropped with the listener leaves
	/// none.
	fn begin(&mut self) -> Option<Write> {
		if self.saved || self.named.is_some() {
			return None;
		}
		let (store, key) = (self.store.clone()?, self.key.clone()?);
		(self.saving, self.stale) = (true, true);
		Some(Box::pin(write(store, key, self.held)))
	}

	/// Takes a finished write. One for a key that has been reset since says nothing about
	/// the key in force, whose own write is still to come.
	fn settle(&mut self, done: Written) {
		if !(self.key.as_ref()).is_some_and(|key| Arc::ptr_eq(key, &done.key)) {
			return;
		}
		(self.saving, self.saved, self.held) = (false, done.saved, done.held);
		self.stale = !done.saved && done.held;
		self.named = done.saved.then(|| key_id(&done.key));
	}

	/// The write under way was dropped with the listener; the next switch-on starts another.
	fn abandon(&mut self) {
		self.saving = false;
	}

	/// The owner switched the API off and device preferences could not be told. They still
	/// say on and name `on_disk`, and a restart loads the stored key only if it is that one,
	/// so that one is removed: the second, independent write. An API that comes back on
	/// after a restart then finds no key that any app holds. The key stays in force in
	/// memory, so switching on again in this run serves it and saves it again.
	async fn withdraw(&mut self, on_disk: &str) {
		// For a copy that has not had the endpoint in this run, the stored key belongs to
		// the copy that is serving it. Preferences that name no key load none.
		let Some(store) = self
			.store
			.clone()
			.filter(|_| self.owned && !on_disk.is_empty())
		else {
			return;
		};
		match store.load().await {
			// A key the disk does not name is not loaded by a restart. It may be another
			// copy's, stored after this one let go of the endpoint, and is left alone.
			Ok(Some(stored)) if key_id(&stored) != on_disk => return,
			Ok(None) => self.held = false,
			// The named key, or one that cannot be read and may be it.
			_ => self.held = store.forget().await.is_err(),
		}
		(self.saved, self.named, self.stale) = (false, None, self.held);
	}
}

/// Waits for `work` unless the owner switches the API off first, so a slow credential
/// store never delays turning it off. `session` is the switch-on being served.
async fn until_off<T>(
	enabled: &mut watch::Receiver<u64>,
	session: u64,
	work: impl Future<Output = T>,
) -> Option<T> {
	tokio::select! {
		done = work => Some(done),
		_ = enabled.wait_for(|now| *now != session) => None,
	}
}

/// The listener's side of the channels [`LocalApi`] holds.
struct Link {
	enabled: watch::Receiver<u64>,
	/// The [`key_id`] device preferences hold; `None` when they hold none or were not read.
	named: watch::Receiver<Option<String>>,
	reset: mpsc::Receiver<()>,
	/// The owner's switch-off could not be saved, with the key ID the disk still names; see
	/// [`Keys::withdraw`]. The sender is told once the store has answered.
	withdraw: mpsc::Receiver<(String, oneshot::Sender<()>)>,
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

async fn supervise<S: KeyStore>(endpoint: String, store: Option<S>, doubt: bool, mut link: Link) {
	let mut keys = Keys::new(store);
	keys.held = doubt;
	// Off: nothing is bound. The key stays in memory so switching on again serves the same one.
	loop {
		let on = tokio::select! {
			// First, so a withdrawal asked for while off is not overtaken by switching on.
			biased;
			Some(withdrawal) = link.withdraw.recv() => Err(withdrawal),
			on = link.enabled.wait_for(|session| !session.is_multiple_of(2)) => {
				Ok(on.map(|session| *session))
			}
		};
		let session = match on {
			Err((on_disk, done)) => {
				// Held while the store is read and cleared when it is free, so no other copy
				// takes it and stores a key of its own in between. Only the endpoint's owner
				// writes the store; one that holds it already may still reset at that moment.
				// A copy switched on meanwhile is refused as by any holder: past its retry a
				// second later, which only a slow store makes this, it starts with a new key.
				let held = Listener::bind_private(&endpoint);
				keys.withdraw(&on_disk).await;
				drop(held);
				link.report(keys.describe(LocalApiStatus::default()));
				// An exit waiting for this may go on.
				let _ = done.send(());
				continue;
			}
			Ok(Ok(session)) => session,
			Ok(Err(_)) => return,
		};
		let running = listen(&endpoint, session, &mut keys, &mut link).await;
		// A reset the switch overtook still takes the old key out of force and out of the
		// preferences; the store is written at the next switch-on.
		if link.reset.try_recv().is_ok() {
			keys.replace();
		}
		link.key.send_replace(None);
		link.report(keys.describe(LocalApiStatus::default()));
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
		..LocalApiStatus::default()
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
async fn listen<S: KeyStore>(
	endpoint: &str,
	session: u64,
	keys: &mut Keys<S>,
	link: &mut Link,
) -> bool {
	let mut address = private_endpoint(endpoint).unwrap_or_default();
	link.report(keys.describe(LocalApiStatus {
		state: LocalApiState::Starting,
		endpoint: address.clone(),
		..LocalApiStatus::default()
	}));
	link.shared.refused.store(false, Ordering::Relaxed);
	link.shared.session = session;
	let roster = Arc::new(Roster::default());
	let mut clients = JoinSet::new();
	let mut listener = None;
	// None until this instance owns the endpoint: the stored key is not read before.
	let mut key: Option<Key> = None;
	let mut saving: Option<Write> = None;
	// A second refusal a retry later means another program holds the endpoint. One refusal
	// can be this instance's own pipe, still closing after a quick off and on.
	let mut refusals = 0u8;
	let mut next_client = 0u64;
	let mut paused = false;
	// The first tick is a full interval away, so two refusals are never one moment.
	let mut retry = tokio::time::interval_at(tokio::time::Instant::now() + RETRY, RETRY);
	retry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
	loop {
		// Binding fails while another program owns the name; it is never joined or replaced.
		if listener.is_none() {
			match Listener::bind_private(endpoint) {
				Ok(bound) => {
					// What was bound, in case the runtime directory appeared or moved since.
					address = bound.address();
					listener = Some(bound);
					let named = link.named.borrow().clone();
					let opening = keys.open(named, refusals < 2);
					let Some(opened) = until_off(&mut link.enabled, session, opening).await else {
						break;
					};
					saving = keys.begin();
					link.key.send_replace(Some(opened.clone()));
					key = Some(opened);
					diagnostics::record(Category::App, Level::Info, "local api listening");
				}
				Err(_) => refusals = refusals.saturating_add(1),
			}
		}
		link.report(keys.describe(serving(listener.is_some(), &address, &roster)));
		tokio::select! {
			// In order: a reset that arrives together with the switch-off is not left behind.
			biased;
			Some(()) = link.reset.recv() => {
				// In force and unnamed at once. The report at the top of the loop follows
				// before anything waits, so device preferences stop naming the old key even
				// if the app closes while a slow provider is still thinking.
				let replaced = keys.replace();
				// Without the endpoint there is nobody to hang up, and the store is left to
				// whichever instance owns it.
				if key.is_some() {
					link.key.send_replace(Some(replaced.clone()));
					key = Some(replaced);
					// Every connected app proved the old key.
					clients.shutdown().await;
					// Saved alongside the listener, which goes on accepting: Settings already
					// shows the new key, and a provider may take ten seconds to refuse it.
					// Starting this drops a write still under way for the key before.
					saving = keys.begin();
				}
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
			done = written(&mut saving) => {
				saving = None;
				keys.settle(done);
				if keys.status() == LocalApiKey::Stale {
					diagnostics::record(Category::App, Level::Warn, "local api key reset not stored");
				}
			}
			accepted = accept(&mut listener), if clients.len() < MAX_CLIENTS && !paused => match accepted {
				Ok(stream) => if let Some(key) = &key {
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
	drop(saving);
	keys.abandon();
	diagnostics::record(Category::App, Level::Info, "local api stopped");
	true
}

/// The UI thread's handle. Dropping it closes the endpoint and every connection.
pub struct LocalApi {
	enabled: watch::Sender<u64>,
	named: watch::Sender<Option<String>>,
	snapshot: watch::Sender<Arc<Snapshot>>,
	commands: mpsc::Receiver<Change>,
	reset: mpsc::Sender<()>,
	withdraw: mpsc::Sender<(String, oneshot::Sender<()>)>,
	status: watch::Receiver<LocalApiStatus>,
	key: watch::Receiver<Option<Key>>,
	/// The key the owner last reset, out of force here before the listener replaces it.
	revoked: Option<Key>,
	task: tokio::task::JoinHandle<()>,
}

impl LocalApi {
	/// Starts idle: nothing is bound until [`Self::publish`] is told the owner enabled it.
	/// `store` keeps the key in the OS credential store; without it the key lasts until the
	/// app closes. `preferences_read` is false when device preferences could not be read:
	/// they may name a stored key, so a reset the store does not take is reported as one
	/// that may not hold.
	pub fn start(
		handle: &tokio::runtime::Handle,
		store: bool,
		preferences_read: bool,
		wake: impl Fn() + Send + Sync + 'static,
	) -> Self {
		let store = store.then(OsStore::for_data_root);
		Self::spawn(handle, ENDPOINT.into(), store, !preferences_read, wake)
	}

	fn spawn<S: KeyStore>(
		handle: &tokio::runtime::Handle,
		endpoint: String,
		store: Option<S>,
		doubt: bool,
		wake: impl Fn() + Send + Sync + 'static,
	) -> Self {
		let (enabled, enabled_rx) = watch::channel(0);
		let (named, named_rx) = watch::channel(None);
		let (snapshot, snapshots) = watch::channel(Arc::new(Snapshot::default()));
		let (commands_tx, commands) = mpsc::channel(32);
		let (reset, reset_rx) = mpsc::channel(1);
		let (withdraw, withdraw_rx) = mpsc::channel(1);
		let (status_tx, status) = watch::channel(LocalApiStatus::default());
		let (key_tx, key) = watch::channel(None);
		let link = Link {
			enabled: enabled_rx.clone(),
			named: named_rx,
			reset: reset_rx,
			withdraw: withdraw_rx,
			status: status_tx,
			key: key_tx,
			shared: Shared {
				enabled: enabled_rx,
				snapshots,
				commands: commands_tx,
				session: 0,
				wake: Arc::new(wake),
				refused: Arc::default(),
			},
		};
		Self {
			enabled,
			named,
			snapshot,
			commands,
			reset,
			withdraw,
			status,
			key,
			revoked: None,
			task: handle.spawn(supervise(endpoint, store, doubt, link)),
		}
	}

	/// Follows the owner's switch. While it is on, `capture` supplies the newest view and
	/// clients hear about it only if it changed; while it is off, nothing is captured.
	/// `key_id` is the one device preferences hold; pass `None` when they hold none or could
	/// not be read, and the stored key is then replaced instead of loaded.
	pub fn publish(&self, enabled: bool, key_id: Option<&str>, capture: impl FnOnce() -> Snapshot) {
		// Before the switch, so the listener sees it when the switch wakes it.
		self.named.send_if_modified(|current| {
			let changed = current.as_deref() != key_id;
			if changed {
				*current = key_id.map(str::to_owned);
			}
			changed
		});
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

	/// The next voice change from a connection whose grant still stands: its key is the one
	/// in force and the API has not been switched off since. One queued by an app the owner
	/// has since cut off is discarded. Check [`Change::still_applies`] as well.
	pub fn poll(&mut self) -> Option<Change> {
		loop {
			let change = self.commands.try_recv().ok()?;
			let is = |key: &Option<Key>| {
				(key.as_ref()).is_some_and(|key| Arc::ptr_eq(key, &change.grant.key))
			};
			let stands = change.grant.session == *self.enabled.borrow()
				&& is(&self.key.borrow())
				&& !is(&self.revoked);
			if stands {
				return Some(change);
			}
		}
	}

	pub fn status(&self) -> watch::Ref<'_, LocalApiStatus> {
		self.status.borrow()
	}

	/// The access key, for the owner's Copy button. `None` while the API is off and until
	/// the listener has loaded it.
	pub fn key(&self) -> Option<Zeroizing<String>> {
		self.key.borrow().as_deref().cloned()
	}

	/// Replaces the key and disconnects every app. A reset already queued covers this one.
	pub fn reset_key(&mut self) {
		// Out of force for changes already queued, before the listener gets to replace it.
		self.revoked = self.key.borrow().clone();
		let _ = self.reset.try_send(());
	}

	/// Removes the stored key while the API is off, for a switch-off that device preferences
	/// could not record. `on_disk` is the key ID they still hold; only that key is removed.
	/// One already queued covers this one.
	pub fn withdraw_key(&self, on_disk: &str) {
		let (done, _) = oneshot::channel();
		let _ = self.withdraw.try_send((on_disk.to_owned(), done));
	}

	/// [`Self::withdraw_key`] for an exit, which does not wait for anything else, from a
	/// thread outside `runtime`: removes the stored key if it is one `on_disk` names, and
	/// returns once the store has answered or `limit` has passed. A removal already queued
	/// is carried out first. It is carried out only while the API is off.
	pub fn withdraw_keys_before_exit(
		&self,
		runtime: &tokio::runtime::Runtime,
		on_disk: &[&str],
		limit: Duration,
	) {
		// The timer is made inside the runtime: the calling thread has none of its own.
		let _ = runtime.block_on(async {
			tokio::time::timeout(limit, async {
				for id in on_disk {
					let (done, answered) = oneshot::channel();
					if self.withdraw.send(((*id).to_owned(), done)).await.is_ok() {
						let _ = answered.await;
					}
				}
			})
			.await
		});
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
		let frame = async {
			let mut header = [0u8; 4];
			stream.read_exact(&mut header).await.unwrap();
			let mut body = vec![0; u32::from_le_bytes(header) as usize];
			stream.read_exact(&mut body).await.unwrap();
			body
		};
		let body = timeout(WAIT, frame).await.expect("a frame arrives");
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
		commands: mpsc::Receiver<Change>,
		enabled: watch::Sender<u64>,
		shared: Shared,
	}

	impl Rig {
		fn new(snapshot: Snapshot) -> Self {
			let (snapshots, receiver) = watch::channel(Arc::new(snapshot));
			let (sender, commands) = mpsc::channel(4);
			let (enabled, enabled_rx) = watch::channel(1);
			Self {
				snapshots,
				commands,
				enabled,
				shared: Shared {
					enabled: enabled_rx,
					snapshots: receiver,
					commands: sender,
					session: 1,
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

		// A quick off and on: the view was emptied, and the API is on again before the
		// listener has hung this client up. The new switch-on is not this client's.
		rig.enabled.send_replace(3);
		rig.snapshots.send_replace(Arc::default());
		closed(&mut client).await;
	}

	#[tokio::test]
	async fn control_is_a_second_opt_in_and_reaches_only_call_members() {
		let mut rig = Rig::new(room());
		let mut client = rig.signed_in().await;
		// The scope a client repeats is the one the protocol gave it.
		async fn scope(client: &mut tokio::io::DuplexStream) -> Value {
			write(client, json!({ "op": "get", "id": 1, "topics": ["voice"] })).await;
			let scope = read(client).await["data"]["voice"]["scope"].clone();
			assert!(scope.is_string(), "every voice state carries its scope");
			scope
		}
		// Repeats `seen`, unless the request names a scope itself.
		async fn ask(
			client: &mut tokio::io::DuplexStream,
			seen: &Value,
			method: &str,
			mut params: Value,
		) -> String {
			if let Some(fields) = params.as_object_mut() {
				fields.entry("scope").or_insert(seen.clone());
			}
			write(
				client,
				json!({ "op": "call", "method": method, "params": params }),
			)
			.await;
			let answer = read(client).await;
			answer["error"].as_str().unwrap_or("ok").to_owned()
		}

		let seen = scope(&mut client).await;
		let mute = json!({ "mute": true });
		assert_eq!(
			ask(&mut client, &seen, "voice.set_self", mute.clone()).await,
			"forbidden"
		);
		assert!(rig.commands.try_recv().is_err());

		let mut allowed = room();
		allowed.control = true;
		rig.snapshots.send_replace(Arc::new(allowed.clone()));
		let seen = scope(&mut client).await;
		assert_eq!(ask(&mut client, &seen, "voice.set_self", mute).await, "ok");
		assert_eq!(
			rig.commands.try_recv().unwrap().command,
			Command::SelfVoice {
				mute: Some(true),
				deaf: None
			}
		);
		// A dial past the end of the slider is clamped rather than refused.
		let loud = json!({ "user_id": "20", "volume": 250.4 });
		assert_eq!(ask(&mut client, &seen, "voice.set_user", loud).await, "ok");
		assert_eq!(
			rig.commands.try_recv().unwrap().command,
			Command::User {
				id: 20,
				volume: Some(200),
				mute: None
			}
		);
		for (params, error) in [
			(json!({ "user_id": "99", "mute": true }), "unknown_user"),
			(json!({ "user_id": "10", "mute": true }), "unknown_user"),
			(json!({ "user_id": "20", "mute": "yes" }), "bad_request"),
			(json!({ "user_id": "20" }), "bad_request"),
			(json!({ "user_id": 20, "mute": true }), "bad_request"),
			// A change has to say which view it was decided on.
			(
				json!({ "user_id": "20", "mute": true, "scope": null }),
				"bad_request",
			),
		] {
			assert_eq!(
				ask(&mut client, &seen, "voice.set_user", params).await,
				error
			);
		}
		assert_eq!(
			ask(&mut client, &seen, "voice.kick", Value::Null).await,
			"unknown_method"
		);
		assert!(rig.commands.try_recv().is_err());

		// The owner is moved to another room in the same call. The server's newest view is
		// the new room, but a client that asked while still looking at the old one is not
		// unmuting the owner there.
		let mut moved = allowed;
		(moved.channel_id, moved.scope.call) = (51, Some((1, 51, 1)));
		rig.snapshots.send_replace(Arc::new(moved));
		let unmute = json!({ "mute": false });
		assert_eq!(
			ask(&mut client, &seen, "voice.set_self", unmute.clone()).await,
			"stale"
		);
		assert!(rig.commands.try_recv().is_err());
		let there = scope(&mut client).await;
		assert_ne!(there, seen);
		assert_eq!(
			ask(&mut client, &there, "voice.set_self", unmute).await,
			"ok"
		);
		assert!(rig.commands.try_recv().is_ok());

		// The queue is bounded: with nothing draining it, one change too many is refused.
		let deafen = json!({ "deaf": true });
		for _ in 0..4 {
			assert_eq!(
				ask(&mut client, &there, "voice.set_self", deafen.clone()).await,
				"ok"
			);
		}
		assert_eq!(
			ask(&mut client, &there, "voice.set_self", deafen).await,
			"busy"
		);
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
	fn a_queued_change_is_dropped_once_the_call_or_the_person_is_gone() {
		let (mut state, ui) = signed_in();
		let scope = Snapshot::capture(&state, &ui).scope;
		let grant = Grant {
			key: Arc::new(Zeroizing::new(KEY.to_owned())),
			session: 1,
		};
		let unmute = Change {
			scope,
			grant: grant.clone(),
			command: Command::SelfVoice {
				mute: Some(false),
				deaf: None,
			},
		};
		let ada = Change {
			scope,
			grant,
			command: Command::User {
				id: 20,
				volume: Some(150),
				mute: None,
			},
		};
		assert!(unmute.still_applies(&state) && ada.still_applies(&state));

		// Ada leaves: her change is dropped, the owner's own still applies.
		state.voice.active.as_mut().unwrap().participants.pop();
		assert!(unmute.still_applies(&state) && !ada.still_applies(&state));

		// A new call, even in the same channel, is not the call the client saw.
		state.voice.active.as_mut().unwrap().request = 2;
		assert!(!unmute.still_applies(&state));
		state.voice.active.as_mut().unwrap().request = 1;
		assert!(unmute.still_applies(&state));

		// Neither is another session, nor no call at all.
		state.generation += 1;
		assert!(!unmute.still_applies(&state));
		state.generation -= 1;
		let call = state.voice.active.take();
		assert!(!unmute.still_applies(&state));
		state.voice.active = call;
		assert!(unmute.still_applies(&state));

		// Being moved to another room keeps the call's request number. It is still not the
		// room the client saw, and nor is that room after a move back to it.
		let moved = |from, channel| client_core::voice::Event::Moved {
			from: Id(from),
			channel: Id(channel),
			request: 1,
		};
		state.apply_voice(moved(50, 51));
		assert!(!unmute.still_applies(&state));
		state.apply_voice(moved(51, 50));
		assert_eq!(state.voice.active.as_ref().unwrap().channel, Id(50));
		assert!(!unmute.still_applies(&state));
	}

	/// A credential store that can be made to refuse reads, writes or deletions, or to take
	/// a write only after its caller has stopped waiting.
	#[derive(Default)]
	struct Vault {
		entry: Mutex<Option<String>>,
		refuse_load: AtomicBool,
		refuse_save: AtomicBool,
		refuse_forget: AtomicBool,
		save_lands_late: AtomicBool,
		/// No provider is running, as on a Linux session without a secret service.
		absent: AtomicBool,
		/// Writes never answer, like a provider waiting for its owner.
		stall: AtomicBool,
		/// Reads never answer either.
		stall_load: AtomicBool,
		saves: std::sync::atomic::AtomicUsize,
	}

	impl<S: KeyStore> Keys<S> {
		/// Opens as the endpoint's owner and waits out the save a new key needs.
		async fn start(&mut self, named: Option<String>) -> Key {
			let key = self.open(named, true).await;
			self.persist().await;
			key
		}

		async fn persist(&mut self) {
			if let Some(write) = self.begin() {
				let done = write.await;
				self.settle(done);
			}
		}
	}

	impl KeyStore for Arc<Vault> {
		async fn load(&self) -> Result<Option<Zeroizing<String>>, CredentialError> {
			if self.stall_load.load(Ordering::SeqCst) {
				std::future::pending::<()>().await;
			}
			if self.refuse_load.load(Ordering::SeqCst) {
				return Err(CredentialError::Unavailable);
			}
			Ok(self.entry.lock().unwrap().clone().map(Zeroizing::new))
		}
		async fn save(&self, key: &str) -> Result<(), CredentialError> {
			self.saves.fetch_add(1, Ordering::SeqCst);
			if self.stall.load(Ordering::SeqCst) {
				std::future::pending::<()>().await;
			}
			if self.absent.load(Ordering::SeqCst) {
				return Err(CredentialError::NoStore);
			}
			if self.refuse_save.load(Ordering::SeqCst) {
				return Err(CredentialError::Unavailable);
			}
			*self.entry.lock().unwrap() = Some(key.to_owned());
			if self.save_lands_late.load(Ordering::SeqCst) {
				return Err(CredentialError::TimedOut);
			}
			Ok(())
		}
		async fn forget(&self) -> Result<(), CredentialError> {
			if self.refuse_forget.load(Ordering::SeqCst) {
				return Err(CredentialError::TimedOut);
			}
			*self.entry.lock().unwrap() = None;
			Ok(())
		}
	}

	#[tokio::test]
	async fn a_stored_key_is_used_only_while_preferences_name_it() {
		let vault = Arc::new(Vault::default());
		*vault.entry.lock().unwrap() = Some(KEY.into());
		let saved = |vault: &Vault| vault.entry.lock().unwrap().clone();
		let launch = || Keys::new(Some(vault.clone()));
		let mut keys = launch();
		assert_eq!(keys.start(Some(key_id(KEY))).await.as_str(), KEY);
		assert_eq!(keys.status(), LocalApiKey::Saved);

		// Preferences that name another key, or none because they could not be read, do not
		// load it. It is replaced, and the replacement is the one named from then on.
		for named in [Some(key_id(&"f".repeat(64))), None] {
			*vault.entry.lock().unwrap() = Some(KEY.into());
			let mut keys = launch();
			let key = keys.start(named).await;
			assert_ne!(key.as_str(), KEY);
			assert_eq!(saved(&vault).as_deref(), Some(key.as_str()));
			assert_eq!(keys.named, Some(key_id(&key)));
		}

		// A reset the store takes in no form: neither the replacement nor a deletion.
		let mut keys = launch();
		let before = keys.start(Some(key_id(&saved(&vault).unwrap()))).await;
		vault.refuse_save.store(true, Ordering::SeqCst);
		vault.refuse_forget.store(true, Ordering::SeqCst);
		let replaced = keys.replace();
		// No key is named from the moment of the reset, before the store is even asked.
		assert_eq!(keys.named, None);
		keys.persist().await;
		assert_eq!((keys.status(), &keys.named), (LocalApiKey::Stale, &None));
		assert_eq!(saved(&vault).as_deref(), Some(before.as_str()));
		// Switching off and on keeps the replacement and tries the store again.
		let tried = vault.saves.load(Ordering::SeqCst);
		assert_eq!(keys.start(None).await, replaced);
		assert_eq!(vault.saves.load(Ordering::SeqCst), tried + 1);
		// The next launch is told no key is named, so the old one still in the store is not
		// loaded. It is replaced now that the store works again.
		vault.refuse_save.store(false, Ordering::SeqCst);
		let mut next = launch();
		let key = next.start(None).await;
		assert!(key != before && key != replaced);
		assert_eq!(next.status(), LocalApiKey::Saved);

		// A store that refuses the replacement but allows the deletion is left empty.
		vault.refuse_save.store(true, Ordering::SeqCst);
		vault.refuse_forget.store(false, Ordering::SeqCst);
		next.replace();
		next.persist().await;
		assert_eq!(
			(next.status(), &next.named),
			(LocalApiKey::SessionOnly, &None)
		);
		assert_eq!(saved(&vault), None);

		// A save that outlives its deadline still lands, but is never named: the next launch
		// does not load a key Settings called unsaved.
		let vault = Arc::new(Vault::default());
		vault.save_lands_late.store(true, Ordering::SeqCst);
		vault.refuse_forget.store(true, Ordering::SeqCst);
		let mut keys = Keys::new(Some(vault.clone()));
		let first = keys.start(None).await;
		assert_eq!(saved(&vault).as_deref(), Some(first.as_str()));
		assert_eq!((keys.status(), &keys.named), (LocalApiKey::Stale, &None));

		// A store that cannot be read may hold the named key, which nobody reset. It is left
		// alone and stays named, so it is used again once the store answers.
		let vault = Arc::new(Vault::default());
		*vault.entry.lock().unwrap() = Some(KEY.into());
		vault.refuse_load.store(true, Ordering::SeqCst);
		let mut keys = Keys::new(Some(vault.clone()));
		assert_ne!(keys.start(Some(key_id(KEY))).await.as_str(), KEY);
		assert_eq!(
			(keys.status(), &keys.named),
			(LocalApiKey::SessionOnly, &Some(key_id(KEY)))
		);
		assert_eq!(
			(saved(&vault).as_deref(), vault.saves.load(Ordering::SeqCst)),
			(Some(KEY), 0)
		);
		vault.refuse_load.store(false, Ordering::SeqCst);
		assert_eq!(keys.start(None).await.as_str(), KEY);
		assert_eq!(keys.status(), LocalApiKey::Saved);

		// The provider goes away and the owner resets. The entry cannot be cleared and will
		// be back with the provider, so this is the failed reset Settings warns about, not
		// the quiet session key of a computer that never had a store.
		vault.absent.store(true, Ordering::SeqCst);
		keys.replace();
		keys.persist().await;
		assert_eq!((keys.status(), &keys.named), (LocalApiKey::Stale, &None));
		let mut keys = Keys::new(Some(vault.clone()));
		keys.start(None).await;
		assert_eq!(keys.status(), LocalApiKey::SessionOnly);
		// Unless the preferences could not be read: they may name the absent provider's entry.
		let mut keys = Keys::new(Some(vault.clone()));
		keys.held = true;
		keys.start(None).await;
		assert_eq!(keys.status(), LocalApiKey::Stale);
	}

	#[test]
	fn one_data_root_has_one_credential_entry_however_it_is_spelled() {
		let root = std::env::temp_dir();
		let scope = data_root_scope(&root);
		let mut spelled = root.clone().into_os_string();
		spelled.push(std::path::MAIN_SEPARATOR_STR);
		assert_eq!(data_root_scope(spelled.as_ref()), scope);
		assert_eq!(data_root_scope(&root.join(".")), scope);
		// Other letter case names the same directory on Windows; only resolving it says so.
		#[cfg(windows)]
		{
			let upper = root.to_string_lossy().to_ascii_uppercase();
			assert_eq!(data_root_scope(upper.as_ref()), scope);
		}
		// Also for a root that is still to be created.
		let new = root.join(format!("serein-absent-{:x}", getrandom::u64().unwrap()));
		assert_eq!(data_root_scope(&new.join(".")), data_root_scope(&new));
	}

	#[tokio::test]
	async fn a_key_another_copy_of_serein_may_have_reset_is_not_served() {
		let vault = Arc::new(Vault::default());
		let saved = |vault: &Vault| vault.entry.lock().unwrap().clone();
		// Another program held the endpoint when this copy wanted it. If that was Serein,
		// its owner may have reset the key since these preferences were read, and the store
		// may have refused that reset: the named key is not loaded.
		*vault.entry.lock().unwrap() = Some(KEY.into());
		let mut keys = Keys::new(Some(vault.clone()));
		assert_ne!(keys.open(Some(key_id(KEY)), false).await.as_str(), KEY);
		assert_eq!(keys.named, None);

		// A key this copy saved is checked against the store at each switch-on. One that
		// was replaced there while the API was off here is out of force here too.
		*vault.entry.lock().unwrap() = Some(KEY.into());
		let mut keys = Keys::new(Some(vault.clone()));
		let held = keys.start(Some(key_id(KEY))).await;
		assert_eq!(keys.start(None).await, held);
		*vault.entry.lock().unwrap() = Some("f".repeat(64));
		let next = keys.start(None).await;
		assert_ne!(next, held);
		assert_eq!(saved(&vault).as_deref(), Some(next.as_str()));

		// A switch-off that device preferences could not record removes the stored key they
		// name, so an API that comes back on after a restart has no key an app holds. In
		// this run the key stays in force and is saved again at the next switch-on.
		keys.withdraw(&key_id(&next)).await;
		assert_eq!((saved(&vault), &keys.named), (None, &None));
		assert_eq!(keys.start(None).await, next);
		assert_eq!(
			(saved(&vault).as_deref(), keys.status()),
			(Some(next.as_str()), LocalApiKey::Saved)
		);

		// A second copy of Serein that never got the endpoint has the same failed switch-off.
		// The stored key is the first copy's, which is serving it, and is left alone.
		Keys::new(Some(vault.clone()))
			.withdraw(&key_id(&next))
			.await;
		assert_eq!(saved(&vault).as_deref(), Some(next.as_str()));

		// Another copy took the endpoint after this one let go of it and stored a key of its
		// own. A restart here would not load that key, so it stays.
		let other = "e".repeat(64);
		*vault.entry.lock().unwrap() = Some(other.clone());
		keys.withdraw(&key_id(&next)).await;
		assert_eq!(saved(&vault), Some(other));

		// A copy that took the endpoint and was switched off while its first read of the
		// store was still out has no key yet. It is the owner all the same, and the key the
		// preferences name is its to remove.
		*vault.entry.lock().unwrap() = Some(next.as_str().to_owned());
		let mut cut = Keys::new(Some(vault.clone()));
		vault.stall_load.store(true, Ordering::SeqCst);
		let read = cut.open(Some(key_id(&next)), true);
		assert!(timeout(Duration::ZERO, read).await.is_err());
		vault.stall_load.store(false, Ordering::SeqCst);
		// If the store refuses, no key is in force, and Settings still hears that the named
		// one may come back after a restart.
		vault.refuse_forget.store(true, Ordering::SeqCst);
		cut.withdraw(&key_id(&next)).await;
		assert_eq!(
			(saved(&vault).as_deref(), cut.status()),
			(Some(next.as_str()), LocalApiKey::Stale)
		);
		vault.refuse_forget.store(false, Ordering::SeqCst);
		cut.withdraw(&key_id(&next)).await;
		assert_eq!((saved(&vault), cut.status()), (None, LocalApiKey::Pending));
	}

	#[test]
	fn a_refused_removal_is_asked_again_while_the_storage_queue_refuses_the_save() {
		let start = std::time::Instant::now();
		let mut retry = SaveRetry::default();
		// The storage queue refuses the save on every pass, so it stays unsent.
		let refused = |retry: &mut SaveRetry, at| {
			let pass = retry.pass(at, false, true);
			assert!(pass.save);
			retry.settle(at, false);
			pass.withdraw
		};
		assert!(!refused(&mut retry, start));
		assert!(!refused(&mut retry, start + SAVE_RETRY / 2));
		assert!(refused(&mut retry, start + SAVE_RETRY));
		assert!(!refused(&mut retry, start + SAVE_RETRY * 3 / 2));
		assert!(refused(&mut retry, start + SAVE_RETRY * 2));
		// Taken at last, the save is under way: no second one is sent, and the removal is
		// still asked again at the next retry.
		let at = start + SAVE_RETRY * 3;
		assert_eq!(
			retry.pass(at, true, false),
			SavePass {
				save: false,
				withdraw: true
			}
		);
		retry.settle(at, true);
		assert!(retry.failing());
	}

	#[test]
	fn a_switch_off_at_exit_removes_the_stored_key_before_the_exit_goes_on() {
		// As at exit: the caller is a thread of its own, outside the runtime.
		let runtime = tokio::runtime::Builder::new_multi_thread()
			.enable_all()
			.build()
			.unwrap();
		let name = format!("sx-{:x}", getrandom::u64().unwrap());
		let vault = Arc::new(Vault::default());
		*vault.entry.lock().unwrap() = Some(KEY.into());
		let api = LocalApi::spawn(runtime.handle(), name, Some(vault.clone()), false, || {});
		let mut status = api.status.clone();
		let named = key_id(KEY);
		api.publish(true, Some(&named), room);
		let loaded = runtime.block_on(async {
			let loaded = status.wait_for(|status| status.key == LocalApiKey::Saved);
			timeout(WAIT, loaded).await.map(|loaded| loaded.is_ok())
		});
		assert_eq!(loaded, Ok(true), "the named key loads");
		// The owner switches off and quits before the preferences on disk say so.
		api.publish(false, Some(&named), room);
		// Of the IDs the disk may name, only the stored key's own removes it.
		let other = "0".repeat(16);
		api.withdraw_keys_before_exit(&runtime, &[other.as_str(), named.as_str()], WAIT);
		assert_eq!(vault.entry.lock().unwrap().as_deref(), None);
	}

	#[tokio::test]
	async fn a_reset_cut_short_by_switching_off_still_unnames_the_old_key() {
		// Short, as in the endpoint test below.
		let name = format!("sa-{:x}", getrandom::u64().unwrap());
		let endpoint = private_endpoint(&name).unwrap();
		let vault = Arc::new(Vault::default());
		*vault.entry.lock().unwrap() = Some(KEY.into());
		let runtime = tokio::runtime::Handle::current();
		let mut api = LocalApi::spawn(&runtime, name, Some(vault.clone()), false, || {});
		let mut status = api.status.clone();
		let named = key_id(KEY);
		api.publish(true, Some(&named), room);
		timeout(
			WAIT,
			status.wait_for(|status| status.key == LocalApiKey::Saved),
		)
		.await
		.expect("the named key loads")
		.unwrap();
		assert_eq!(api.status().key_id.as_ref(), Some(&named));

		// The store stops answering. The owner resets the key, then switches the API off
		// before the store has said anything.
		vault.stall.store(true, Ordering::SeqCst);
		api.reset_key();
		timeout(
			WAIT,
			status.wait_for(|status| status.key == LocalApiKey::Saving && status.key_id.is_none()),
		)
		.await
		.expect("the old key stops being named before the store answers")
		.unwrap();
		// Settings already shows the new key, so an app given it connects without waiting
		// for the store.
		let mut client = open(&endpoint).await.unwrap();
		let replacement = api.key().unwrap();
		assert_ne!(replacement.as_str(), KEY);
		assert_eq!(authenticate(&mut client, &replacement).await["op"], "ready");
		api.publish(false, Some(&named), room);
		timeout(
			WAIT,
			status.wait_for(|status| status.state == LocalApiState::Off),
		)
		.await
		.expect("the listener stops")
		.unwrap();

		// The old key is still in the store, so the report that no key is named has to
		// outlive the listener: the desktop saves it to device preferences from here.
		assert_eq!(
			(api.status().key, api.status().key_id.clone()),
			(LocalApiKey::Stale, None)
		);
		assert_eq!(vault.entry.lock().unwrap().as_deref(), Some(KEY));

		// The store recovers and the next switch-on replaces the entry. Switching off again
		// still reports the saved key's name, so preferences follow that too.
		vault.stall.store(false, Ordering::SeqCst);
		api.publish(true, None, room);
		timeout(
			WAIT,
			status.wait_for(|status| status.key == LocalApiKey::Saved),
		)
		.await
		.expect("the replacement is saved")
		.unwrap();
		api.publish(false, None, room);
		timeout(
			WAIT,
			status.wait_for(|status| status.state == LocalApiState::Off),
		)
		.await
		.expect("the listener stops")
		.unwrap();
		let stored = vault.entry.lock().unwrap().clone().unwrap();
		assert_ne!(stored, KEY);
		let named = key_id(&stored);
		assert_eq!(
			(api.status().key, api.status().key_id.clone()),
			(LocalApiKey::Saved, Some(named.clone()))
		);

		// A reset and a switch-off that reach the listener together: the reset is not lost.
		api.publish(true, Some(&named), room);
		timeout(
			WAIT,
			status.wait_for(|status| status.state == LocalApiState::Listening),
		)
		.await
		.expect("the listener starts")
		.unwrap();
		api.reset_key();
		api.publish(false, Some(&named), room);
		timeout(
			WAIT,
			status.wait_for(|status| status.state == LocalApiState::Off),
		)
		.await
		.expect("the listener stops")
		.unwrap();
		assert_ne!(api.status().key_id.as_ref(), Some(&named));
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

	#[test]
	fn an_app_opens_the_microphone_only_where_and_when_the_owner_could() {
		let (mut state, _) = signed_in();
		let unmute = (Some(false), None);
		// In a call an opening is taken only if Discord can be told at once. One that is
		// paced out is not kept for later; the closing half of the same request is taken.
		assert_eq!(admit(&state, unmute, || true), unmute);
		assert_eq!(admit(&state, unmute, || false), (None, None));
		let mixed = (Some(true), Some(false));
		assert_eq!(admit(&state, mixed, || false), (Some(true), None));
		assert_eq!(
			admit(&state, (Some(true), None), || unreachable!()).0,
			Some(true)
		);

		// A real session: nothing here grants SPEAK in channel 50, and its Gateway is away.
		state.demo = false;
		assert_eq!(admit(&state, unmute, || unreachable!()), (None, None));
		let undeafen = (None, Some(false));
		assert_eq!(admit(&state, undeafen, || unreachable!()), (None, None));
		// The same call once it has failed is shown to clients as no call, and it bars
		// nothing: an unmute then is the owner's saved choice for the next call.
		state.voice.active.as_mut().unwrap().phase = Phase::Failed;
		assert_eq!(admit(&state, unmute, || unreachable!()), unmute);
	}

	#[test]
	fn a_mute_closes_the_microphone_while_discord_cannot_be_told() {
		let (mut state, _) = signed_in();
		// A real session whose Gateway is away: the call's own mute refuses to change.
		state.demo = false;
		let flags = |state: &State| {
			let call = state.voice.active.as_ref().unwrap();
			(call.muted, call.deafened)
		};
		assert!(call_untold(&state));
		assert!(state.set_call_mute(true, false).is_none());
		assert_eq!(flags(&state), (false, false));

		assert!(silence(&mut state, true, false));
		assert_eq!(flags(&state), (true, false));
		// Nothing is opened here: that happens only together with telling Discord.
		assert!(silence(&mut state, false, false));
		assert_eq!(flags(&state), (true, false));
		// Once Discord has the same flags there is nothing left to tell.
		assert!(!silence(&mut state, true, false));
	}

	#[test]
	fn a_loop_of_changes_reaches_discord_as_a_burst_and_then_a_trickle() {
		let start = Instant::now();
		let mut budget = Budget::new(start);
		let granted = |budget: &mut Budget, at: Duration| budget.take(start + at);
		let burst = (0..8).filter(|_| granted(&mut budget, Duration::ZERO));
		assert_eq!(burst.count(), 5);
		// One more every two seconds, and no more than that.
		assert!(!granted(&mut budget, Duration::from_millis(1900)));
		assert!(granted(&mut budget, Duration::from_secs(2)));
		assert!(!granted(&mut budget, Duration::from_secs(3)));
		assert!(granted(&mut budget, Duration::from_secs(4)));
		// A long quiet spell earns back the burst, not more.
		let later = Duration::from_secs(3600);
		assert_eq!((0..8).filter(|_| granted(&mut budget, later)).count(), 5);
	}

	#[test]
	fn unmuting_while_deafened_undeafens() {
		let mut ui = ui::MessagingUi::default();
		ui.voice_deafened = true;
		assert_eq!(
			ui.apply_local_api_self_voice(Some(false), None),
			(false, false)
		);
		// Undeafening alone restores the microphone choice kept underneath.
		ui.voice_muted = true;
		ui.voice_deafened = true;
		assert_eq!(
			ui.apply_local_api_self_voice(None, Some(false)),
			(true, false)
		);
		// Asking for both at once keeps the deafen it asked for.
		assert_eq!(
			ui.apply_local_api_self_voice(Some(false), Some(true)),
			(false, true)
		);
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
		let mut api = LocalApi::spawn(&runtime, name, None::<OsStore>, false, || {});
		let mut status = api.status.clone();
		let mut keys = api.key.clone();
		// Off by default: nothing is bound until the owner enables it.
		assert!(open(&endpoint).await.is_err());

		let controlled = || Snapshot {
			control: true,
			..room()
		};
		api.publish(true, None, controlled);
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

		// A change the app has queued is handed over while its key stands. One still waiting
		// when the owner resets the key is not, even before the listener has replaced the
		// key and hung the app up.
		let mute = json!({
			"op": "call", "method": "voice.set_self",
			"params": { "mute": true, "scope": room().scope.token() },
		});
		for _ in 0..2 {
			write(&mut client, mute.clone()).await;
			assert_eq!(read(&mut client).await["ok"], true);
		}
		assert!(api.poll().is_some());
		api.reset_key();
		assert!(api.poll().is_none());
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
		api.publish(false, None, room);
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

		// Switching back on serves the same key: one that was never saved lasts until the
		// app closes, not until the next toggle.
		api.publish(true, None, room);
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
		api.publish(false, None, room);
		api.publish(true, None, room);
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
		api.publish(false, None, room);
		timeout(
			WAIT,
			status.wait_for(|status| status.state == LocalApiState::Off),
		)
		.await
		.expect("the listener stops again")
		.unwrap();
		api.publish(true, None, room);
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
