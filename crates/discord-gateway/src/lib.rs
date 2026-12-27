//! Bounded, zlib-stream JSON Gateway. Normal-user Identify remains live-unverified.
mod activity;
mod channel_events;
mod compression;
mod interactions;
#[cfg(test)]
mod login_tests;
mod member_search;
mod presence;
#[cfg(test)]
mod recovery_tests;
pub mod remote_auth;
mod thread_events;
mod voice;
#[cfg(debug_assertions)]
pub use activity::debug_spotify_check;
use client_core::{
	Event, MAX_NAV,
	auth::{Failure, SessionSecret},
};
pub use discord_protocol::activity_sessions::Observation as ActivityObservation;
use discord_protocol::*;
use futures_util::{SinkExt, StreamExt};
use model::{Freshness, Id, Member, MemberList};
use std::{
	collections::BTreeMap,
	sync::Arc,
	time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
	sync::{Notify, mpsc, watch},
	time::{Instant, interval_at, sleep, timeout},
};
use tokio_tungstenite::tungstenite::{Message as Frame, protocol::WebSocketConfig};
use zeroize::Zeroizing;

/// Queues a redacted, user-copyable decode cause ahead of the fixed failure label.
fn diagnosed(
	emit: impl Fn(Event) -> Result<(), Failure>,
	failure: Failure,
	cause: String,
) -> Failure {
	let _ = emit(Event::FailureDetail(cause.into()));
	failure
}

fn socket_failure(error: tokio_tungstenite::tungstenite::Error) -> Failure {
	match error {
		tokio_tungstenite::tungstenite::Error::Capacity(_) => {
			Failure::CapacityAt("Gateway frame exceeds 64 MiB; connection stopped")
		}
		_ => Failure::Network,
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reconnect {
	Resume,
	Identify,
	Stop,
}
/// Serein conservatively stops on malformed traffic and rate-limit closes even where
/// Discord permits reconnecting; replaying the same producer could repeat the violation.
/// 4015 (unofficial: too many user-account sessions) stops too, since every identify adds one.
pub fn close_action(code: u16) -> Reconnect {
	match code {
		4001..=4005 | 4008 | 4010..=4015 | 1008 | 1009 => Reconnect::Stop,
		4007 | 4009 => Reconnect::Identify,
		_ => Reconnect::Resume,
	}
}

/// Where a failure came from. Only traffic the service sent and this client could not read is
/// retried with a fresh session; a stop-listed close and this client's own faults are not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Site {
	/// This client's inputs, invariants and event sink.
	#[default]
	Local,
	/// No socket reached HELLO within the initial login's attempts.
	Connect,
	Hello,
	Frame,
	Packet,
	Opcode(u8),
	Dispatch(&'static str),
	Close(u16),
}
impl Site {
	fn recoverable(self) -> bool {
		!matches!(self, Self::Local | Self::Connect | Self::Close(_))
	}
	fn cause(self) -> &'static str {
		match self {
			Self::Local => "local input or event sink",
			Self::Connect => "no connection",
			Self::Hello => "unsupported hello",
			Self::Frame => "unreadable frame",
			Self::Packet => "unreadable packet",
			Self::Opcode(_) => "unsupported opcode or payload",
			Self::Dispatch(_) => "unreadable dispatch",
			Self::Close(_) => "close code",
		}
	}
	fn code(self) -> Option<u16> {
		match self {
			Self::Opcode(op) => Some(op.into()),
			Self::Close(code) => Some(code),
			_ => None,
		}
	}
	fn dispatch(self) -> &'static str {
		match self {
			Self::Dispatch(name) => name,
			_ => "",
		}
	}
}

/// The site of the step in progress. A mutex only so the session future stays `Send`.
#[derive(Default)]
struct SiteCell(std::sync::Mutex<Site>);
impl SiteCell {
	fn set(&self, site: Site) {
		if let Ok(mut current) = self.0.lock() {
			*current = site;
		}
	}
	fn get(&self) -> Site {
		self.0.lock().map_or(Site::Local, |site| *site)
	}
}

/// The dispatch name as a constant for reports: handled names only, never wire text.
fn dispatch_label(name: &str) -> &'static str {
	const HANDLED: &[&str] = &[
		"READY",
		"READY_SUPPLEMENTAL",
		"RESUMED",
		"GUILD_MEMBERS_CHUNK",
		"CALL_CREATE",
		"CALL_UPDATE",
		"CALL_DELETE",
		"CHANNEL_INFO",
		"VOICE_CHANNEL_START_TIME_UPDATE",
		"VOICE_STATE_UPDATE",
		"VOICE_SERVER_UPDATE",
		"STAGE_INSTANCE_CREATE",
		"STAGE_INSTANCE_UPDATE",
		"STAGE_INSTANCE_DELETE",
		"STREAM_CREATE",
		"STREAM_SERVER_UPDATE",
		"STREAM_UPDATE",
		"STREAM_DELETE",
		"THREAD_MEMBER_LIST_UPDATE",
		"GUILD_MEMBER_LIST_UPDATE",
		"PRESENCE_UPDATE",
		"TYPING_START",
		"CHANNEL_RECIPIENT_ADD",
		"CHANNEL_RECIPIENT_REMOVE",
		"USER_NOTE_UPDATE",
		"RELATIONSHIP_ADD",
		"RELATIONSHIP_UPDATE",
		"RELATIONSHIP_REMOVE",
		"USER_UPDATE",
		"USER_GUILD_SETTINGS_UPDATE",
		"SESSIONS_REPLACE",
		"USER_SETTINGS_PROTO_UPDATE",
		"INTERACTION_SUCCESS",
		"INTERACTION_FAILURE",
		"INTERACTION_CREATE",
		"INTERACTION_MODAL_CREATE",
		"APPLICATION_COMMAND_AUTOCOMPLETE_RESPONSE",
		"GUILD_APPLICATION_COMMAND_INDEX_UPDATE",
		"USER_APPLICATION_UPDATE",
		"USER_APPLICATION_REMOVE",
		"MESSAGE_CREATE",
		"MESSAGE_ACK",
		"PASSIVE_UPDATE_V2",
		"MESSAGE_POLL_VOTE_ADD",
		"MESSAGE_POLL_VOTE_REMOVE",
		"MESSAGE_UPDATE",
		"MESSAGE_REACTION_ADD",
		"MESSAGE_REACTION_ADD_MANY",
		"MESSAGE_REACTION_REMOVE",
		"MESSAGE_REACTION_REMOVE_ALL",
		"MESSAGE_REACTION_REMOVE_EMOJI",
		"MESSAGE_DELETE",
		"MESSAGE_DELETE_BULK",
		"CHANNEL_DELETE",
		"CHANNEL_CREATE",
		"CHANNEL_UPDATE",
		"THREAD_CREATE",
		"THREAD_UPDATE",
		"THREAD_DELETE",
		"THREAD_LIST_SYNC",
		"THREAD_MEMBERS_UPDATE",
		"THREAD_MEMBER_UPDATE",
		"GUILD_STICKERS_UPDATE",
		"GUILD_EMOJIS_UPDATE",
		"GUILD_CREATE",
		"GUILD_UPDATE",
		"GUILD_MEMBER_UPDATE",
		"GUILD_DELETE",
		"GUILD_ROLE_CREATE",
		"GUILD_ROLE_UPDATE",
		"GUILD_ROLE_DELETE",
	];
	HANDLED
		.iter()
		.copied()
		.find(|known| *known == name)
		.unwrap_or("other")
}

/// What the Gateway did about a close or failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
	/// The socket closed and ordinary recovery continues.
	Reconnecting,
	/// A fresh session follows after this many seconds.
	Recovering {
		wait_secs: u16,
	},
	/// The fresh-session budget is spent, so the session ends.
	BudgetSpent,
	Stopped,
}
/// One Gateway close, recovery or stop, for the diagnostics log and report. Fixed vocabulary
/// only: no identifiers, credentials or remote text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
	pub cause: &'static str,
	/// A handled dispatch name or "other"; empty outside a dispatch.
	pub dispatch: &'static str,
	/// The close code or opcode, when the cause has one.
	pub code: Option<u16>,
	/// Whether this connection had reached READY.
	pub ready: bool,
	/// Fresh-session recoveries charged in the current window.
	pub recoveries: u8,
	pub action: Action,
}

/// Fresh sessions allowed after unreadable traffic. A local limit, not a verified service
/// quota: a decoder that keeps failing must stop instead of identifying in a loop.
const RECOVERY_WINDOW: Duration = Duration::from_secs(30 * 60);
#[cfg(not(test))]
const RECOVERY_WAITS: [Duration; 3] = [
	Duration::from_secs(30),
	Duration::from_secs(60),
	Duration::from_secs(120),
];
#[cfg(test)]
const RECOVERY_WAITS: [Duration; 3] = [Duration::from_millis(20); 3];
#[derive(Default)]
struct RecoveryBudget {
	charged: [Option<Instant>; RECOVERY_WAITS.len()],
}
impl RecoveryBudget {
	/// Charges one recovery and returns its number and wait, or `None` while the window is
	/// spent. A READY in between does not refund it.
	fn charge(&mut self, now: Instant) -> Option<(u8, Duration)> {
		for slot in &mut self.charged {
			if slot.is_some_and(|at| now.duration_since(at) >= RECOVERY_WINDOW) {
				*slot = None;
			}
		}
		let used = self.charged.iter().flatten().count();
		*self.charged.iter_mut().find(|slot| slot.is_none())? = Some(now);
		Some((used as u8 + 1, RECOVERY_WAITS[used]))
	}
}
/// The Gateway address the web client's page config names (unofficial; observed as
/// `GATEWAY_ENDPOINT`). Serein does not ask REST for it. It still passes [`validated_url`].
pub const GATEWAY_URL: &str = "wss://gateway.discord.gg";
pub fn validated_url(value: &str) -> Result<String, Failure> {
	let mut url = url::Url::parse(value).map_err(|_| Failure::Protocol)?;
	let host = url.host_str().ok_or(Failure::Protocol)?;
	if url.scheme() != "wss"
		|| !(host == "gateway.discord.gg"
			|| (host.starts_with("gateway-") && host.ends_with(".discord.gg")))
		|| url.port().is_some()
		|| !url.username().is_empty()
		|| url.password().is_some()
		|| url.path() != "/"
		|| url.fragment().is_some()
	{
		return Err(Failure::Protocol);
	}
	url.set_query(Some("v=9&encoding=json&compress=zlib-stream"));
	Ok(url.to_string())
}

fn reaction_event(
	name: &str,
	bytes: &[u8],
	sequenced: bool,
) -> Result<client_core::reactions::Event, Failure> {
	use client_core::reactions::Event as ReactionEvent;
	if sequenced {
		match name {
			"MESSAGE_REACTION_ADD" | "MESSAGE_REACTION_REMOVE" => {
				if let Ok(delta) = decode::<ReactionDelta>(bytes) {
					return Ok(ReactionEvent::Delta {
						channel: delta.channel_id,
						message: delta.message_id,
						user: delta.user_id,
						emoji: delta.emoji,
						add: name == "MESSAGE_REACTION_ADD",
						burst: delta.burst,
					});
				}
			}
			"MESSAGE_REACTION_REMOVE_EMOJI" => {
				if let Ok(target) = decode::<ReactionEmojiTarget>(bytes) {
					return Ok(ReactionEvent::Cleared {
						channel: target.channel_id,
						message: target.message_id,
						emoji: Some(target.emoji),
					});
				}
			}
			"MESSAGE_REACTION_REMOVE_ALL" => {
				let target = decode::<ReactionTarget>(bytes).map_err(|_| Failure::Protocol)?;
				return Ok(ReactionEvent::Cleared {
					channel: target.channel_id,
					message: target.message_id,
					emoji: None,
				});
			}
			_ => {}
		}
	}
	// Unknown details or an unsequenced event cannot safely change a count. Keep
	// the existing invalidation path without retaining unvalidated wire strings.
	let target = decode::<ReactionTarget>(bytes).map_err(|_| Failure::Protocol)?;
	Ok(ReactionEvent::Changed {
		channel: target.channel_id,
		message: target.message_id,
	})
}

/// Unofficial `MESSAGE_REACTION_ADD_MANY`: one added normal reaction per user and emoji. An
/// unreadable, oversized or unsequenced batch only invalidates the message, like a single
/// change that cannot be applied.
fn reaction_batch(
	bytes: &[u8],
	sequenced: bool,
) -> Result<Vec<client_core::reactions::Event>, Failure> {
	use client_core::reactions::Event as ReactionEvent;
	if sequenced && let Ok(batch) = decode::<discord_protocol::ReactionBatch>(bytes) {
		let (channel, message) = (batch.channel_id, batch.message_id);
		return Ok(batch
			.reactions
			.into_iter()
			.flat_map(|row| {
				let emoji = row.emoji;
				row.users.into_iter().map(move |user| ReactionEvent::Delta {
					channel,
					message,
					user,
					emoji: emoji.clone(),
					add: true,
					burst: false,
				})
			})
			.collect());
	}
	let target = decode::<ReactionTarget>(bytes).map_err(|_| Failure::Protocol)?;
	Ok(vec![ReactionEvent::Changed {
		channel: target.channel_id,
		message: target.message_id,
	}])
}

/// The first message on a new socket.
enum Handshake {
	Resume(serde_json::Value),
	/// Already encoded, so the identify keeps its field order.
	Identify(Zeroizing<String>),
}

#[derive(Default)]
struct ResumeState {
	session: Option<Zeroizing<String>>,
	url: Option<String>,
	sequence: Option<u64>,
	failures: u8,
}
impl ResumeState {
	fn failed(&mut self) {
		if self.session.is_some() {
			self.failures += 1;
			// A dead resume host must not strand an otherwise reachable account.
			if self.failures == 3 {
				*self = Self::default();
			}
		}
	}
	fn close(&mut self, code: u16) -> Result<(), Failure> {
		match close_action(code) {
			Reconnect::Stop => {
				return Err(if code == 4004 {
					Failure::Expired
				} else {
					Failure::ProtocolAt(
						"Gateway rejected the session or its traffic; reconnect explicitly",
					)
				});
			}
			Reconnect::Identify => *self = Self::default(),
			Reconnect::Resume => {}
		}
		Ok(())
	}
}
/// How long a recovery heartbeat may wait for its acknowledgement before the socket is replaced.
#[cfg(not(test))]
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// Short in tests, so the silent-socket case does not spend its deadline waiting. Loaded CI
/// runners stalled the synthetic server past 500 ms before it acknowledged a healthy probe.
#[cfg(test)]
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
#[derive(Default)]
struct Heartbeat {
	awaiting_since: Option<Instant>,
}
impl Heartbeat {
	fn tick(&mut self, now: Instant, interval: Duration) -> Result<(), Failure> {
		if self
			.awaiting_since
			.is_some_and(|sent| now.duration_since(sent) >= interval)
		{
			return Err(Failure::Network);
		}
		self.sent(now);
		Ok(())
	}
	fn sent(&mut self, now: Instant) {
		self.awaiting_since.get_or_insert(now);
	}
	fn ack(&mut self) {
		self.awaiting_since = None;
	}
}
/// Identify capabilities of the desktop client's connection after its first screen
/// (unofficial, recorded from 0.0.423 on 2026-11-19): lazy notes, versioned read states and
/// guild settings, deduplicated users, the split READY, non-channel read states, token
/// refresh, settings protos, client state v2, automatic call connect, debounced reactions and
/// passive updates v2, plus three undocumented bits (17, 19, 20). Its early fast-connect
/// identify also sets channel obfuscation (bit 15); this one does not.
const CAPABILITIES: u32 = 1_734_653;

/// The window's focus and a live voice connection, as the application last reported them.
static ACTIVITY: std::sync::LazyLock<watch::Sender<(bool, bool)>> =
	std::sync::LazyLock::new(|| watch::channel(client_core::fingerprint::activity()).0);

/// Reports whether the window has focus and whether a voice connection is live. The client
/// identity carries it on REST, and an open Gateway connection beside its heartbeats.
pub fn set_activity(focused: bool, rtc_connected: bool) {
	client_core::fingerprint::set_activity(focused, rtc_connected);
	ACTIVITY.send_if_modified(|current| {
		std::mem::replace(current, (focused, rtc_connected)) != (focused, rtc_connected)
	});
}

/// The use the desktop client reports in place of a bare heartbeat (unofficial opcode 40,
/// recorded 2026-11-20), and the heartbeat session it announces (opcode 41).
///
/// A heartbeat reports every reason seen since the previous one, so a short spell of use is
/// still reported once, then falls back to the present state.
#[derive(Default)]
struct Qos {
	reported: u8,
	next: Option<u8>,
	/// The heartbeat session this Gateway session was last told about.
	announced: Option<String>,
}
impl Qos {
	const FOREGROUNDED: u8 = 1;
	const RTC_CONNECTED: u8 = 2;

	fn reasons((focused, rtc_connected): (bool, bool)) -> u8 {
		u8::from(focused) * Self::FOREGROUNDED + u8::from(rtc_connected) * Self::RTC_CONNECTED
	}
	/// Takes in the present state; true when use began and should be reported now.
	fn observe(&mut self, activity: (bool, bool)) -> bool {
		let reasons = Self::reasons(activity);
		let began = self.reported == 0 && reasons != 0;
		self.reported |= reasons;
		self.next = Some(reasons);
		began
	}
	fn heartbeat(&mut self, sequence: Option<u64>) -> String {
		let reported = self.reported;
		if let Some(next) = self.next.take() {
			self.reported = next;
		}
		let sequence = sequence.map_or("null".into(), |sequence| sequence.to_string());
		let reasons = match reported {
			0 => "",
			Self::FOREGROUNDED => r#""foregrounded""#,
			Self::RTC_CONNECTED => r#""rtc_connected""#,
			_ => r#""foregrounded","rtc_connected""#,
		};
		format!(
			r#"{{"op":40,"d":{{"seq":{sequence},"qos":{{"active":{},"ver":31,"reasons":[{reasons}]}}}}}}"#,
			reported != 0
		)
	}
	/// The announcement of the current heartbeat session, unless this Gateway session
	/// already has it or there is none.
	fn session(&mut self) -> Option<String> {
		let (session, started_ms) = client_core::fingerprint::heartbeat_session()?;
		if self.announced.as_deref() == Some(session.as_str()) {
			return None;
		}
		let packet = format!(
			r#"{{"op":41,"d":{{"initialization_timestamp":{started_ms},"session_id":"{session}","client_launch_id":"{}"}}}}"#,
			client_core::fingerprint::launch_id()
		);
		self.announced = Some(session);
		Some(packet)
	}
}
fn next_attempt(attempt: u32, ready_for: Option<Duration>) -> u32 {
	// Reset backoff only after a stable connection; cap it during prolonged outages.
	if ready_for.is_some_and(|duration| duration >= Duration::from_secs(60)) {
		1
	} else {
		attempt.saturating_add(1).min(6)
	}
}
async fn recovery_signal(reconnect: Option<&Notify>) {
	match reconnect {
		Some(reconnect) => reconnect.notified().await,
		None => std::future::pending().await,
	}
}
/// Recovery cancels reads and delays, never a potentially accepted socket write.
async fn recoverable_wait<T>(
	operation: impl std::future::Future<Output = T>,
	reconnect: Option<&Notify>,
) -> Option<T> {
	tokio::select! {
		biased;
		() = recovery_signal(reconnect) => None,
		result = operation => Some(result),
	}
}
/// Exercises recovery without a socket, account, or network request.
#[cfg(debug_assertions)]
pub fn debug_recovery_check() {
	let runtime = tokio::runtime::Builder::new_current_thread()
		.enable_time()
		.build()
		.unwrap();
	runtime.block_on(async {
		let reconnect = Arc::new(Notify::new());
		for _ in 0..8 {
			reconnect.notify_one();
		}
		assert!(
			timeout(
				Duration::from_secs(1),
				recoverable_wait(sleep(Duration::from_secs(30)), Some(&reconnect)),
			)
			.await
			.unwrap()
			.is_none()
		);
		// All queued requests coalesce to one recovery, without a closed-channel spin.
		assert_eq!(
			recoverable_wait(async { 42 }, Some(&reconnect)).await,
			Some(42)
		);
		let wake = reconnect.clone();
		let sender = tokio::spawn(async move {
			tokio::task::yield_now().await;
			wake.notify_one();
		});
		assert!(
			timeout(
				Duration::from_secs(1),
				recoverable_wait(std::future::pending::<()>(), Some(&reconnect)),
			)
			.await
			.unwrap()
			.is_none()
		);
		sender.await.unwrap();
		reconnect.notify_one();
		// Initial authentication keeps its bounded attempt limit and cannot be cancelled.
		assert_eq!(recoverable_wait(async { 42 }, None).await, Some(42));
		assert!(
			recoverable_wait(std::future::pending::<()>(), Some(&reconnect))
				.await
				.is_none()
		);
		assert_eq!(next_attempt(5, None), 6);
		assert_eq!(next_attempt(5, Some(Duration::from_secs(60))), 1);
	});
}
fn jitter_ms(max: u64) -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.unwrap_or_default()
		.subsec_nanos() as u64
		% max.max(1)
}

// Explicit troubleshooting only. Each scope shares its budgets across reconnects.
// Static labels never contain received event names, credentials, IDs or payloads.
struct Diagnostics {
	scope: &'static str,
	remaining: u8,
	bytes: usize,
}
impl Diagnostics {
	fn new(scope: &'static str, enabled: bool) -> Self {
		Self {
			scope,
			remaining: if enabled { 64 } else { 0 },
			bytes: 8 * 1024,
		}
	}
	fn record(&mut self, label: &'static str) {
		self.record_to(label, &mut std::io::stderr());
	}
	fn record_to(&mut self, label: &'static str, writer: &mut impl std::io::Write) {
		let bytes = self
			.scope
			.len()
			.saturating_add(label.len())
			.saturating_add(11);
		if self.remaining == 0 || bytes > self.bytes {
			return;
		}
		// Charge attempted output even if stderr is closed or accepts only part of a line.
		self.remaining -= 1;
		self.bytes -= bytes;
		let _ = writeln!(writer, "[Serein {}] {label}", self.scope);
	}
}
fn ignored_dispatch_label(name: Option<&str>) -> &'static str {
	if name.is_none_or(str::is_empty) {
		"dispatch name missing; ignored"
	} else {
		"unsupported dispatch ignored"
	}
}

#[derive(Clone, PartialEq, Eq)]
pub struct MemberSubscription {
	pub thread: bool,
	pub guild: Id,
	pub channel: Id,
	pub request: u64,
	pub list_id: String,
	pub ranges: Vec<[usize; 2]>,
}

const MEMBER_LIST_BYTES: usize = 256 * 1024;
/// Busy lists batch many row moves into one dispatch; each costs at most one 200-slot shift.
const MAX_MEMBER_OPS: usize = 1024;
/// Lists this connection recently left: late replies are never adopted, and reopening one
/// restores the identity the service used for it.
const RETIRED_LISTS: usize = 8;
/// Server, computed list identity, and the service identity when it differed.
type RetiredList = (Id, String, Option<String>);

/// Servers this session sent channel ranges for. Past the bound every server is assumed to
/// hold some, which costs one extra frame per visit instead of a stuck list.
#[derive(Default)]
struct RangedGuilds {
	guilds: std::collections::BTreeSet<Id>,
	full: bool,
}
impl RangedGuilds {
	const MAX: usize = 512;
	fn may_hold(&self, guild: Id) -> bool {
		self.full || self.guilds.contains(&guild)
	}
	fn insert(&mut self, guild: Id) {
		if self.guilds.len() < Self::MAX {
			self.guilds.insert(guild);
		} else if !self.guilds.contains(&guild) {
			self.full = true;
		}
	}
}

fn validate_member_ranges(ranges: &[[usize; 2]]) -> bool {
	if !(1..=2).contains(&ranges.len()) {
		return false;
	}
	for window in ranges.windows(2) {
		if window[0][0] >= window[1][0] || window[0][1] >= window[1][0] {
			return false;
		}
	}
	for &[start, end] in ranges {
		if start > end || end - start >= 100 || start % 100 != 0 {
			return false;
		}
	}
	true
}

fn subscription_span(ranges: &[[usize; 2]]) -> (usize, usize) {
	let start = ranges[0][0];
	let end = ranges[ranges.len() - 1][1];
	(start, end - start + 1)
}

/// One aligned window just past `ranges`. Asking for it replaces the channel's ranges without an
/// empty range list, which Discord rejects with close code 4002.
fn elsewhere(ranges: &[[usize; 2]]) -> [[usize; 2]; 1] {
	let start = (ranges[ranges.len() - 1][1] / 100 + 1) * 100;
	[[start, start + 99]]
}

fn subscription_packet(
	guild: Id,
	typing: bool,
	channel: Option<(Id, &[[usize; 2]])>,
	thread: bool,
) -> Frame {
	let channels = match channel {
		Some((channel, ranges)) if !thread => {
			serde_json::json!({ channel.to_string(): ranges })
		}
		_ => serde_json::json!({}),
	};
	// Channel ranges are ignored until a prior frame has subscribed the guild.
	// `typing` is that subscription. It does not send a typing notification.
	// A non-empty `channels` replaces the guild's ranges; an empty one leaves them in place
	// (unofficial, from owner traces). Asking again for ranges Discord still holds is no
	// change, so it sends no new SYNC.
	let threads: Vec<_> = channel
		.filter(|_| thread)
		.map(|(id, _)| id.to_string())
		.into_iter()
		.collect();
	Frame::Text(serde_json::json!({"op":37,"d":{"subscriptions":{guild.to_string():{"typing":typing,"threads":false,"activities":true,"member_updates":false,"members":[],"channels":channels,"thread_member_lists":threads}}}}).to_string().into())
}

#[derive(Clone)]
struct ActiveMembers {
	subscription: MemberSubscription,
	start: usize,
	slots: Vec<Option<model::MemberSlot>>,
	lazy: bool,
	synced: bool,
	awaiting_sync: bool,
	/// Consecutive stalled-subscription resets; spaces out further resets.
	retries: u32,
	/// Identity Discord actually replied with when it differs from the computed one.
	wire_list: Option<String>,
	total: u64,
	groups: Vec<(String, u64)>,
	pending_presence: BTreeMap<Id, model::MemberPresence>,
	presence_deadline: Option<Instant>,
	avatar_changed: bool,
}

/// Offline debug check of the user subscription packet and its bounded snapshot path.
#[cfg(debug_assertions)]
pub fn debug_thread_member_check(guild: Id, channel: Id, request: u64) -> MemberList {
	let Frame::Text(packet) = subscription_packet(guild, true, Some((channel, &[])), true) else {
		unreachable!()
	};
	let packet: serde_json::Value = serde_json::from_str(&packet).unwrap();
	let subscription = &packet["d"]["subscriptions"][guild.to_string()];
	assert_eq!(packet["op"], 37);
	assert_eq!(subscription["channels"], serde_json::json!({}));
	assert_eq!(
		subscription["thread_member_lists"],
		serde_json::json!([channel.to_string()])
	);
	let mut active = ActiveMembers::new(MemberSubscription {
		guild,
		channel,
		request,
		list_id: String::new(),
		thread: true,
		ranges: vec![],
	});
	let payload = serde_json::json!({"guild_id":guild.to_string(),"thread_id":channel.to_string(),"members":[{"user_id":"987","member":{"user":{"id":"987","username":"Synthetic thread participant"},"nick":"Post reader","roles":[]},"presence":{"status":"online","activities":[]}}]});
	assert!(
		active
			.thread_update(&serde_json::to_vec(&payload).unwrap())
			.unwrap()
	);
	let list = active.snapshot(Freshness::Fresh);
	let model::MemberSlot::Person(first) = list.slots[0].as_ref().unwrap() else {
		panic!("expected person");
	};
	assert_eq!(first.status.as_deref(), Some("online"));
	assert_eq!(first.nick.as_deref(), Some("Post reader"));
	let mut stale = payload.clone();
	stale["thread_id"] = serde_json::json!(if channel == Id(986) { "985" } else { "986" });
	assert!(
		!active
			.thread_update(&serde_json::to_vec(&stale).unwrap())
			.unwrap()
	);
	let mut invalid = payload.clone();
	invalid["members"][0]["user_id"] = serde_json::json!("988");
	assert!(
		active
			.thread_update(&serde_json::to_vec(&invalid).unwrap())
			.is_err()
	);
	let mut large = payload.clone();
	large["members"] = serde_json::Value::Array((1..=101).map(|id| serde_json::json!({"user_id":id.to_string(),"member":{"user":{"id":id.to_string(),"username":"Synthetic"}},"presence":{"status":"offline","activities":[]}})).collect());
	assert!(
		active
			.thread_update(&serde_json::to_vec(&large).unwrap())
			.unwrap()
	);
	assert_eq!(active.slots.len(), 100);
	assert_eq!(active.total, 101);
	let empty = serde_json::json!({"guild_id":guild.to_string(),"thread_id":channel.to_string(),"members":[]});
	assert!(
		active
			.thread_update(&serde_json::to_vec(&empty).unwrap())
			.unwrap()
	);
	assert!(active.synced && active.slots.is_empty());
	let Frame::Text(packet) = subscription_packet(guild, false, None, true) else {
		unreachable!()
	};
	let packet: serde_json::Value = serde_json::from_str(&packet).unwrap();
	assert_eq!(
		packet["d"]["subscriptions"][guild.to_string()]["thread_member_lists"],
		serde_json::json!([])
	);
	list
}

/// Synthetic member stream used by the offline example; never opens a connection.
#[cfg(debug_assertions)]
pub fn debug_member_list_check() {
	use serde_json::json;
	let mut active = ActiveMembers::new(MemberSubscription {
		thread: false,
		guild: Id(1),
		channel: Id(2),
		request: 1,
		list_id: "everyone".into(),
		ranges: vec![[0, 99]],
	});
	let read =
		|value: serde_json::Value| decode::<MemberUpdate>(value.to_string().as_bytes()).unwrap();
	active
		.update(read(
			json!({"guild_id":"1","id":"everyone","ops":[{"op":"SYNC","range":[0,99],"items":[]}]}),
		))
		.unwrap();
	assert!(
		!active.synced && active.awaiting_sync,
		"ambiguous empty replies must keep retrying"
	);
	let groups: Vec<_> = (1..=100)
		.map(|id| json!({"id":id.to_string(),"count":1}))
		.collect();
	active.update(read(json!({"guild_id":"1","id":"everyone","member_count":1,"groups":groups,"ops":[{"op":"SYNC","range":[0,99],"items":[{"member":{"user":{"id":"3","username":"Synthetic"},"roles":["1"]},"presence":{"status":"online","activities":[{"type":0,"name":"Synthetic game"}]}}]}]}))).unwrap();
	assert!(active.synced && !active.awaiting_sync);
	assert_eq!(
		active.people().next().unwrap().status.as_deref(),
		Some("online")
	);
	assert_eq!(
		active.people().next().unwrap().activities[0].name,
		"Synthetic game"
	);
	active.update(read(json!({"guild_id":"1","id":"everyone","ops":[{"op":"UPDATE","index":0,"item":{"member":{"user":{"id":"3","username":"Renamed"},"roles":["2"]}}}]}))).unwrap();
	assert_eq!(active.total, 200);
	assert_eq!(active.groups.len(), 100);
	assert_eq!(
		active.people().next().unwrap().activities[0].name,
		"Synthetic game"
	);
	assert_eq!(active.people().next().unwrap().roles, vec![Id(2)]);
	assert!(active.update(read(json!({"guild_id":"1","id":"everyone","ops":[{"op":"DELETE","index":0},{"op":"SYNC","range":[9,1],"items":[]}]}))).is_err());
	assert_eq!(
		active.people().next().unwrap().user.name,
		"Renamed",
		"failed operations must be atomic"
	);
	active
		.update(read(
			json!({"guild_id":"1","id":"everyone","ops":[{"op":"INVALIDATE","range":[0,99]}]}),
		))
		.unwrap();
	assert!(active.awaiting_sync && active.synced);
	active.update(read(json!({"guild_id":"1","id":"everyone","ops":[{"op":"UPDATE","index":0,"item":{"member":{"user":{"id":"3","username":"Renamed"}},"presence":{"status":"offline","activities":[]}}}]}))).unwrap();
	assert!(
		active.awaiting_sync,
		"incremental updates cannot cancel recovery"
	);
	assert_eq!(
		active.people().next().unwrap().status.as_deref(),
		Some("offline")
	);
	assert!(active.people().next().unwrap().activities.is_empty());
	active.update(read(json!({"guild_id":"1","id":"everyone","ops":[{"op":"UPDATE","index":0,"item":{"member":{"user":{"id":"3","username":"Renamed"}},"presence":null}}]}))).unwrap();
	assert!(active.people().next().unwrap().status.is_none());
	active.retarget_ranges(vec![[200, 299]]);
	active.update(read(json!({"guild_id":"1","id":"everyone","member_count":0,"groups":[],"ops":[{"op":"SYNC","range":[200,299],"items":[]}]}))).unwrap();
	assert_eq!(active.total, 0);
	assert!(active.synced && !active.awaiting_sync && active.people().next().is_none());
}

impl ActiveMembers {
	fn new(subscription: MemberSubscription) -> Self {
		let (start, slots, lazy) = if subscription.thread {
			(0, Vec::new(), false)
		} else {
			let (start, len) = subscription_span(&subscription.ranges);
			(start, vec![None; len.min(200)], true)
		};
		Self {
			subscription,
			start,
			slots,
			lazy,
			synced: false,
			awaiting_sync: true,
			retries: 0,
			wire_list: None,
			total: 0,
			groups: vec![],
			pending_presence: BTreeMap::new(),
			presence_deadline: None,
			avatar_changed: false,
		}
	}
	fn list_id(&self) -> &str {
		self.wire_list
			.as_deref()
			.unwrap_or(&self.subscription.list_id)
	}
	/// Waits 15, 30, 60, then 120 seconds between resets of a subscription that never syncs.
	fn retry_delay(&self) -> Duration {
		Duration::from_secs(15 << self.retries.min(3))
	}
	/// The computed list identity is unofficial and built from locally cached permissions.
	/// Until this subscription first synchronizes, a populated SYNC over its viewport in the
	/// same server, from no list this connection recently left, is the list Discord chose.
	fn adopt_list(&mut self, update: &MemberUpdate, retired: &[RetiredList]) -> bool {
		if self.subscription.thread
			|| self.synced
			|| update.guild_id != self.subscription.guild
			|| update.id == self.list_id()
			|| update.id.is_empty()
			|| update.id.len() > 32
			|| retired.iter().any(|(guild, id, wire)| {
				*guild == update.guild_id
					&& (*id == update.id || wire.as_deref() == Some(update.id.as_str()))
			}) {
			return false;
		}
		let (start, end) = (self.start, self.span_end());
		let covers = update.ops.iter().any(|op| {
			matches!(op, MemberOp::Sync { range: [from, to], items }
				if !items.is_empty() && *from <= end && *to >= start)
		});
		if covers {
			self.wire_list = Some(update.id.clone());
		}
		covers
	}
	/// Sheds rich activity details from the far end first, then far rows, so an unusually
	/// heavy page still shows its people instead of failing the byte budget.
	fn fit_budget(&mut self) {
		let mut bytes = self.slot_bytes();
		for slot in self.slots.iter_mut().rev() {
			if bytes <= MEMBER_LIST_BYTES {
				return;
			}
			if let Some(model::MemberSlot::Person(member)) = slot
				&& !member.activities.is_empty()
			{
				let before = member.bytes();
				member.activities = Vec::new();
				bytes -= before - member.bytes();
			}
		}
		for slot in self.slots.iter_mut().rev() {
			if bytes <= MEMBER_LIST_BYTES {
				return;
			}
			if let Some(slot) = slot.take() {
				bytes -= slot.bytes();
			}
		}
	}
	fn span_end(&self) -> usize {
		self.start
			.saturating_add(self.slots.len().saturating_sub(1))
	}
	fn slot_bytes(&self) -> usize {
		self.slots
			.iter()
			.flatten()
			.map(model::MemberSlot::bytes)
			.sum()
	}
	fn people(&self) -> impl Iterator<Item = &Member> {
		self.slots.iter().filter_map(|slot| match slot {
			Some(model::MemberSlot::Person(member)) => Some(member),
			_ => None,
		})
	}
	fn people_mut(&mut self) -> impl Iterator<Item = &mut Member> {
		self.slots.iter_mut().filter_map(|slot| match slot {
			Some(model::MemberSlot::Person(member)) => Some(member),
			_ => None,
		})
	}
	fn retarget_ranges(&mut self, ranges: Vec<[usize; 2]>) {
		let (new_start, new_len) = subscription_span(&ranges);
		let new_len = new_len.min(200);
		let new_end = new_start + new_len.saturating_sub(1);
		let mut next = vec![None; new_len];
		for (offset, slot) in self.slots.iter().enumerate() {
			let absolute = self.start + offset;
			if absolute >= new_start && absolute <= new_end {
				next[absolute - new_start] = slot.clone();
			}
		}
		let has_people = next
			.iter()
			.any(|slot| matches!(slot, Some(model::MemberSlot::Person(_))));
		self.start = new_start;
		self.slots = next;
		self.subscription.ranges = ranges;
		if !has_people {
			self.synced = false;
		}
		self.awaiting_sync = true;
	}
	fn parse_groups(
		groups: Vec<discord_protocol::MemberGroupCount>,
	) -> Result<Vec<(String, u64)>, Failure> {
		if groups.len() > model::permissions::MAX_ROLES + 2 {
			return Err(Failure::Protocol);
		}
		let mut out = Vec::with_capacity(groups.len());
		for group in groups {
			if group.id.is_empty() || group.id.len() > 32 {
				return Err(Failure::Protocol);
			}
			out.push((group.id, group.count));
		}
		Ok(out)
	}
	/// Unreadable rows become holes at their position, keeping later indices aligned.
	fn write_slot(&mut self, absolute: usize, item: discord_protocol::MemberItem) {
		if absolute >= self.start && absolute <= self.span_end() {
			self.slots[absolute - self.start] = item.into_slot();
		}
	}
	fn snapshot(&self, freshness: Freshness) -> MemberList {
		MemberList {
			guild: Some(self.subscription.guild),
			channel: self.subscription.channel,
			request: self.subscription.request,
			start: self.start,
			slots: self.slots.clone(),
			total: self.total,
			lazy: self.lazy,
			freshness,
			groups: self.groups.clone(),
			ranges: self.subscription.ranges.clone(),
		}
	}
	fn update(&mut self, update: MemberUpdate) -> Result<bool, Failure> {
		if self.subscription.thread
			|| update.guild_id != self.subscription.guild
			|| update.id != self.list_id()
		{
			return Ok(false);
		}
		// Stage the bounded mirror so a bad item cannot partially erase a valid list.
		let mut next = self.clone();
		next.apply_update(update)?;
		*self = next;
		Ok(true)
	}
	fn apply_update(&mut self, update: MemberUpdate) -> Result<(), Failure> {
		// The emitted full snapshot includes the mirror's latest statuses, so a
		// separate queued delta must not race it or reference a removed row.
		self.clear_presence();
		if update.ops.len() > MAX_MEMBER_OPS {
			return Err(Failure::Capacity);
		}
		if let Some(groups) = update.groups {
			self.groups = Self::parse_groups(groups)?;
			// List positions include group headers and only the members visible in this list.
			self.total = self.groups.iter().fold(0u64, |total, (_, count)| {
				total.saturating_add(count.saturating_add(1))
			});
		} else if let Some(total) = update.member_count {
			self.total = total;
		}
		let span_start = self.start;
		let span_end = self.span_end();
		for op in update.ops {
			match op {
				MemberOp::Sync {
					range: [start, end],
					items,
				} => {
					if start > end
						|| items.len() > end.saturating_sub(start).saturating_add(1)
						|| items.len() > 100
					{
						return Err(Failure::Protocol);
					}
					if end < span_start || start > span_end {
						continue;
					}
					if items.is_empty() && update.member_count != Some(0) {
						continue;
					}
					if !items.is_empty() {
						self.total = self.total.max(start.saturating_add(items.len()) as u64);
					}
					let clear_from = start.max(span_start);
					let clear_to = end.min(span_end);
					for absolute in clear_from..=clear_to {
						self.slots[absolute - span_start] = None;
					}
					for (index, item) in items.into_iter().enumerate() {
						self.write_slot(start + index, item);
					}
					self.synced = true;
					self.awaiting_sync = false;
					self.retries = 0;
				}
				MemberOp::Invalidate {
					range: [start, end],
				} => {
					if start > end {
						return Err(Failure::Protocol);
					}
					if start <= span_end && end >= span_start {
						self.awaiting_sync = true;
					}
					// The range is stale, not permission to blank the sidebar. The next SYNC
					// replaces these slots. Clearing them here is what made the pane go empty.
				}
				// An unreadable replacement keeps the previous row rather than blanking it.
				MemberOp::Update {
					item: discord_protocol::MemberItem::Unreadable,
					..
				}
				| MemberOp::Unknown => {}
				MemberOp::Update { index, mut item } => {
					if self.synced && index >= span_start && index <= span_end {
						if let Some(model::MemberSlot::Person(previous)) =
							&self.slots[index - span_start]
						{
							item.preserve_presence(previous);
						}
						self.write_slot(index, item);
					}
				}
				MemberOp::Insert { index, item } => {
					if !self.synced || self.slots.is_empty() {
						continue;
					}
					if index > span_end {
						continue;
					}
					if index < span_start {
						self.slots.pop();
						self.slots.insert(0, None);
						continue;
					}
					let relative = index - span_start;
					self.slots.insert(relative, item.into_slot());
					if self.slots.len() > span_end - span_start + 1 {
						self.slots.pop();
					}
				}
				MemberOp::Delete { index } => {
					if !self.synced || self.slots.is_empty() {
						continue;
					}
					if index > span_end {
						continue;
					}
					if index < span_start {
						self.slots.remove(0);
						self.slots.push(None);
						continue;
					}
					let relative = index - span_start;
					self.slots.remove(relative);
					self.slots.push(None);
				}
			}
		}
		if self.slots.len() > 200 {
			return Err(Failure::Capacity);
		}
		self.fit_budget();
		Ok(())
	}
	fn thread_update(&mut self, bytes: &[u8]) -> Result<bool, Failure> {
		if !self.subscription.thread {
			return Ok(false);
		}
		#[derive(serde::Deserialize)]
		struct Scope {
			guild_id: Id,
			thread_id: Id,
		}
		let scope: Scope = decode(bytes).map_err(|_| Failure::Protocol)?;
		if scope.guild_id != self.subscription.guild || scope.thread_id != self.subscription.channel
		{
			return Ok(false);
		}
		let list = discord_protocol::thread_members::members(
			bytes,
			scope.guild_id,
			scope.thread_id,
			self.subscription.request,
		)
		.map_err(|_| Failure::Protocol)?;
		self.clear_presence();
		self.start = 0;
		self.slots = list.slots;
		self.lazy = false;
		self.groups = vec![];
		self.total = list.total;
		self.synced = true;
		self.awaiting_sync = false;
		Ok(true)
	}
	fn clear_presence(&mut self) {
		self.pending_presence.clear();
		self.presence_deadline = None;
		self.avatar_changed = false;
	}
	fn presence(&mut self, update: discord_protocol::presence::PresenceUpdate, now: Instant) {
		if !self.synced || update.guild != Some(self.subscription.guild) {
			return;
		}
		let Some(previous) = self.people().find(|row| row.user.id == update.user) else {
			return;
		};
		let explicit_unknown = matches!(&update.status, model::Patch::Null)
			|| matches!(&update.status, model::Patch::Value(status) if !matches!(status.as_str(), "online" | "idle" | "dnd" | "offline"));
		let status = match update.status {
			model::Patch::Absent => previous.status.clone(),
			model::Patch::Null => None,
			model::Patch::Value(status) => match status.as_str() {
				"online" | "idle" | "dnd" | "offline" => Some(status.as_str().to_owned()),
				_ => None,
			},
		};
		let activities = match update.activities {
			model::Patch::Absent => previous.activities.clone(),
			model::Patch::Null => vec![],
			model::Patch::Value(activities) => activities,
		};
		let clients = match update.clients {
			model::Patch::Absent => previous.clients,
			model::Patch::Null => model::ClientPlatforms::default(),
			model::Patch::Value(clients) => clients,
		};
		let mut custom_status = match update.custom_status {
			model::Patch::Absent => previous.custom_status.clone(),
			model::Patch::Null => None,
			model::Patch::Value(text) => Some(text.as_str().to_owned()),
		};
		if explicit_unknown || status.as_deref() == Some("offline") {
			custom_status = None;
		}
		let resolved = model::MemberPresence {
			user: update.user,
			activities: if explicit_unknown || status.as_deref() == Some("offline") {
				vec![]
			} else {
				activities
			},
			clients: if explicit_unknown || status.as_deref() == Some("offline") {
				model::ClientPlatforms::default()
			} else {
				clients
			},
			status,
			custom_status,
		};
		if !resolved.valid() {
			return;
		}
		let capped =
			self.pending_presence.len() == 100 && !self.pending_presence.contains_key(&update.user);
		if capped && matches!(update.avatar, model::Patch::Absent) {
			return;
		}
		let projected = self
			.slots
			.iter()
			.flatten()
			.map(|slot| match slot {
				model::MemberSlot::Person(row) if row.user.id == update.user => {
					let avatar_diff = match &update.avatar {
						model::Patch::Value(avatar) => avatar
							.capacity()
							.saturating_sub(row.user.avatar.as_ref().map_or(0, String::capacity)),
						_ => 0,
					};
					let presence_bytes = if capped {
						row.bytes()
					} else {
						client_core::presence::projected_row_bytes(row, &resolved)
					};
					presence_bytes + avatar_diff
				}
				model::MemberSlot::Person(row) => row.bytes(),
				model::MemberSlot::Group(id) => id.capacity(),
			})
			.sum::<usize>();
		if projected > MEMBER_LIST_BYTES {
			return;
		}
		let mut changed = false;
		let mut avatar_changed = false;
		for row in self.people_mut().filter(|row| row.user.id == update.user) {
			match &update.avatar {
				model::Patch::Absent => {}
				model::Patch::Null => {
					if row.user.avatar.is_some() {
						row.user.avatar = None;
						changed = true;
						avatar_changed = true;
					}
				}
				model::Patch::Value(avatar) => {
					if row.user.avatar.as_deref() != Some(avatar) {
						row.user.avatar = Some(avatar.clone());
						changed = true;
						avatar_changed = true;
					}
				}
			}
			if !capped
				&& (row.status != resolved.status
					|| row.custom_status != resolved.custom_status
					|| row.activities != resolved.activities
					|| row.clients != resolved.clients)
			{
				row.status = resolved.status.clone();
				row.custom_status = resolved.custom_status.clone();
				row.activities = resolved.activities.clone();
				row.clients = resolved.clients;
				changed = true;
			}
		}
		if avatar_changed {
			self.avatar_changed = true;
		}
		if changed {
			// <=100 entries within the member-row byte budget. The
			// deadline belongs to the first change, never to the latest packet.
			// Avatar changes travel in the bounded full snapshot even when this map is full.
			if !capped {
				self.pending_presence.insert(update.user, resolved);
			}
			self.presence_deadline
				.get_or_insert(now + Duration::from_millis(100));
		}
	}
	fn take_presence(&mut self) -> Option<Event> {
		self.presence_deadline = None;
		if self.avatar_changed {
			self.avatar_changed = false;
			self.pending_presence.clear();
			return (self.synced).then(|| Event::Members(self.snapshot(Freshness::Fresh)));
		}
		let pending = std::mem::take(&mut self.pending_presence);
		(self.synced && !pending.is_empty()).then(|| Event::MemberPresence {
			guild: self.subscription.guild,
			channel: self.subscription.channel,
			request: self.subscription.request,
			updates: pending.into_values().collect(),
		})
	}
}

pub async fn run(
	secret: Arc<SessionSecret>,
	initial_url: String,
	subscriptions: watch::Receiver<Option<MemberSubscription>>,
	emit: impl Fn(Event) -> Result<(), Failure>,
) -> Result<(), Failure> {
	run_inner(
		secret,
		initial_url,
		subscriptions,
		mpsc::channel(1).1,
		None,
		emit,
		#[cfg(test)]
		None,
	)
	.await
}
/// Voice controls are admitted only after READY and are never replayed after a disconnect.
pub async fn run_with_voice(
	secret: Arc<SessionSecret>,
	initial_url: String,
	subscriptions: watch::Receiver<Option<MemberSubscription>>,
	controls: mpsc::Receiver<client_core::voice::Command>,
	emit: impl Fn(Event) -> Result<(), Failure>,
) -> Result<(), Failure> {
	run_inner(
		secret,
		initial_url,
		subscriptions,
		controls,
		None,
		emit,
		#[cfg(test)]
		None,
	)
	.await
}
/// Publishes the latest bounded game activity and session presence after READY/RESUMED.
/// The documented wire shape does not establish normal-user compatibility.
#[allow(clippy::type_complexity)]
pub async fn run_with_activity(
	secret: Arc<SessionSecret>,
	initial_url: String,
	subscriptions: watch::Receiver<Option<MemberSubscription>>,
	controls: mpsc::Receiver<client_core::voice::Command>,
	activity: (
		watch::Receiver<Vec<discord_protocol::rpc::Activity>>,
		watch::Receiver<model::OwnPresence>,
		watch::Receiver<client_core::member_search::Queries>,
		watch::Receiver<Option<discord_protocol::spotify::Activity>>,
		watch::Receiver<bool>,
	),
	observe: impl Fn(ActivityObservation) -> Result<(), Failure> + Sync,
	emit: impl Fn(Event) -> Result<(), Failure>,
) -> Result<(), Failure> {
	run_inner(
		secret,
		initial_url,
		subscriptions,
		controls,
		Some(ActivityInput {
			receiver: activity.0,
			own_presence: activity.1,
			member_queries: activity.2,
			spotify: activity.3,
			afk: activity.4,
			observe: &observe,
		}),
		emit,
		#[cfg(test)]
		None,
	)
	.await
}
/// Runs the gateway with immediate recovery of an established session. The notification
/// stores one pending request and preserves RESUME; writes and voice joins are never replayed.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub async fn run_with_activity_recovery(
	secret: Arc<SessionSecret>,
	initial_url: String,
	subscriptions: watch::Receiver<Option<MemberSubscription>>,
	controls: mpsc::Receiver<client_core::voice::Command>,
	reconnect: Arc<Notify>,
	activity: (
		watch::Receiver<Vec<discord_protocol::rpc::Activity>>,
		watch::Receiver<model::OwnPresence>,
		watch::Receiver<client_core::member_search::Queries>,
		watch::Receiver<Option<discord_protocol::spotify::Activity>>,
		watch::Receiver<bool>,
	),
	observe: impl Fn(ActivityObservation) -> Result<(), Failure> + Sync,
	report: impl Fn(Report) + Sync,
	emit: impl Fn(Event) -> Result<(), Failure>,
) -> Result<(), Failure> {
	run_recoverable(
		secret,
		initial_url,
		subscriptions,
		controls,
		Some(ActivityInput {
			receiver: activity.0,
			own_presence: activity.1,
			member_queries: activity.2,
			spotify: activity.3,
			afk: activity.4,
			observe: &observe,
		}),
		Some(&reconnect),
		&report,
		emit,
		#[cfg(test)]
		None,
	)
	.await
}
struct ActivityInput<'a> {
	spotify: watch::Receiver<Option<discord_protocol::spotify::Activity>>,
	member_queries: watch::Receiver<client_core::member_search::Queries>,
	receiver: watch::Receiver<Vec<discord_protocol::rpc::Activity>>,
	own_presence: watch::Receiver<model::OwnPresence>,
	afk: watch::Receiver<bool>,
	observe: &'a (dyn Fn(ActivityObservation) -> Result<(), Failure> + Sync),
}
async fn run_inner(
	secret: Arc<SessionSecret>,
	initial_url: String,
	subscriptions: watch::Receiver<Option<MemberSubscription>>,
	voice_controls: mpsc::Receiver<client_core::voice::Command>,
	activity: Option<ActivityInput<'_>>,
	emit: impl Fn(Event) -> Result<(), Failure>,
	#[cfg(test)] test_endpoint: Option<&str>,
) -> Result<(), Failure> {
	run_recoverable(
		secret,
		initial_url,
		subscriptions,
		voice_controls,
		activity,
		None,
		&|_| {},
		emit,
		#[cfg(test)]
		test_endpoint.map(|endpoint| (endpoint, endpoint)),
	)
	.await
}
/// Runs sessions until one ends for good. After READY, traffic this client cannot read starts
/// a fresh session under [`RecoveryBudget`] instead of ending the connection: identify again,
/// never resume, because the resume cursor has already moved past the unread event.
#[allow(clippy::too_many_arguments)]
async fn run_recoverable(
	secret: Arc<SessionSecret>,
	initial_url: String,
	mut subscriptions: watch::Receiver<Option<MemberSubscription>>,
	mut voice_controls: mpsc::Receiver<client_core::voice::Command>,
	activity: Option<ActivityInput<'_>>,
	reconnect: Option<&Notify>,
	report: &(dyn Fn(Report) + Sync),
	emit: impl Fn(Event) -> Result<(), Failure>,
	#[cfg(test)] test_endpoints: Option<(&str, &str)>,
) -> Result<(), Failure> {
	let initial_url = validated_url(&initial_url)?;
	let activity_enabled = activity.is_some();
	let ignore_observation = |_| Ok(());
	let mut activity = activity.unwrap_or_else(|| ActivityInput {
		receiver: watch::channel(Vec::new()).1,
		spotify: watch::channel(None).1,
		member_queries: watch::channel(Default::default()).1,
		own_presence: watch::channel(model::OwnPresence::default()).1,
		afk: watch::channel(false).1,
		observe: &ignore_observation,
	});
	let site = SiteCell::default();
	// A sink that refused an event would refuse the replayed session too.
	let sink_failed = std::sync::atomic::AtomicBool::new(false);
	let emit = |event| {
		emit(event).inspect_err(|_| sink_failed.store(true, std::sync::atomic::Ordering::Relaxed))
	};
	let mut established = false;
	let mut budget = RecoveryBudget::default();
	loop {
		let Err(failure) = run_session(
			&secret,
			&initial_url,
			&mut subscriptions,
			&mut voice_controls,
			&mut activity,
			activity_enabled,
			reconnect,
			&mut established,
			&site,
			report,
			&emit,
			#[cfg(test)]
			test_endpoints,
		)
		.await
		else {
			return Ok(());
		};
		let site = site.get();
		let outcome = Report {
			cause: site.cause(),
			dispatch: site.dispatch(),
			code: site.code(),
			ready: established,
			recoveries: 0,
			action: Action::Stopped,
		};
		if !established
			|| !site.recoverable()
			|| sink_failed.load(std::sync::atomic::Ordering::Relaxed)
			|| !matches!(failure, Failure::Protocol | Failure::ProtocolAt(_))
		{
			report(outcome);
			return Err(failure);
		}
		let Some((recoveries, wait)) = budget.charge(Instant::now()) else {
			report(Report {
				recoveries: RECOVERY_WAITS.len() as u8,
				action: Action::BudgetSpent,
				..outcome
			});
			return Err(failure);
		};
		report(Report {
			recoveries,
			action: Action::Recovering {
				wait_secs: wait.as_secs() as u16,
			},
			..outcome
		});
		emit(Event::Disconnected)?;
		// A reconnect request does not shorten this wait. Voice controls are discarded as on
		// any reconnect, so their bounded queue cannot fill and end the session meanwhile.
		let wait = sleep(wait + Duration::from_millis(jitter_ms(wait.as_millis() as u64 / 6)));
		tokio::pin!(wait);
		let mut controls_open = true;
		loop {
			tokio::select! {
				() = &mut wait => break,
				control = voice_controls.recv(), if controls_open => controls_open = control.is_some(),
			}
		}
	}
}
/// One session's lifetime, from its first dial through every ordinary reconnect and resume.
/// Its replay state is local, so a fresh call holds nothing from the session before it.
#[allow(clippy::too_many_arguments)]
async fn run_session(
	secret: &SessionSecret,
	initial_url: &str,
	subscriptions: &mut watch::Receiver<Option<MemberSubscription>>,
	voice_controls: &mut mpsc::Receiver<client_core::voice::Command>,
	activity: &mut ActivityInput<'_>,
	activity_enabled: bool,
	reconnect: Option<&Notify>,
	established: &mut bool,
	site: &SiteCell,
	report: &(dyn Fn(Report) + Sync),
	emit: &impl Fn(Event) -> Result<(), Failure>,
	#[cfg(test)] test_endpoints: Option<(&str, &str)>,
) -> Result<(), Failure> {
	let mut activity_open = activity_enabled;
	let mut presence_open = activity_enabled;
	let mut afk_open = activity_enabled;
	let mut spotify_open = activity_enabled;
	let ActivityInput {
		receiver: activity,
		spotify,
		member_queries,
		own_presence,
		afk,
		observe,
	} = activity;
	let observe = *observe;
	let mut last_observation = None;
	let mut outgoing_activity = activity::Pending::default();
	outgoing_activity.update(&activity.borrow_and_update())?;
	outgoing_activity.update_spotify(&spotify.borrow_and_update())?;
	outgoing_activity.update_presence(&own_presence.borrow_and_update())?;
	outgoing_activity.update_afk(*afk.borrow_and_update());
	let mut member_diagnostics = Diagnostics::new(
		"members",
		std::env::var_os("SEREIN_MEMBER_DIAGNOSTICS").as_deref() == Some(std::ffi::OsStr::new("1")),
	);
	let mut gateway_diagnostics = Diagnostics::new(
		"gateway",
		std::env::var_os("SEREIN_GATEWAY_DIAGNOSTICS").as_deref()
			== Some(std::ffi::OsStr::new("1")),
	);
	let mut state = ResumeState::default();
	// A session that replaces an established one resyncs on READY and keeps retrying outages.
	let mut was_ready = *established;
	let mut owner_id = None;
	let mut attempt = 0;
	let mut calls = voice::Calls::default();
	// Survives RESUME: the service keeps delivering to lists subscribed before the drop.
	let mut retired_lists: Vec<RetiredList> = Vec::new();
	// Servers whose channel ranges this session may still hold; also survives RESUME.
	let mut ranged = RangedGuilds::default();
	let mut inbox = channel_events::Inbox::default();
	let mut known_guilds = std::collections::BTreeSet::new();
	let mut voice_open = true;
	let mut skip_backoff = false;
	// Survives RESUME: the Gateway session keeps the heartbeat session it was told about.
	let mut qos = Qos::default();
	let mut app_use = ACTIVITY.subscribe();
	qos.observe(*app_use.borrow_and_update());
	// Initial login is bounded, but an established session must survive long outages.
	while was_ready || attempt < 6 {
		site.set(Site::Local);
		if attempt > 0 {
			calls.disconnected();
			while voice_controls.try_recv().is_ok() {}
			emit(Event::Disconnected)?;
			if !std::mem::take(&mut skip_backoff) {
				let _ = recoverable_wait(
					sleep(Duration::from_millis(
						(1000_u64 << attempt.min(5)) + jitter_ms(1000),
					)),
					if was_ready { reconnect } else { None },
				)
				.await;
			}
		}
		let url = state.url.as_deref().unwrap_or(initial_url);
		// Compiled out of shipped builds. Tests replace only dialing, never URL validation.
		#[cfg(test)]
		let url = test_endpoints.map_or(
			url,
			|(initial, resume)| {
				if url == initial_url { initial } else { resume }
			},
		);
		let config = WebSocketConfig::default()
			.max_message_size(Some(MAX_GATEWAY_WIRE))
			.max_frame_size(Some(MAX_GATEWAY_WIRE))
			.write_buffer_size(0)
			.max_write_buffer_size(64 * 1024);
		let Some(connection) = recoverable_wait(
			timeout(
				Duration::from_secs(15),
				client_core::fingerprint::websocket(url, config),
			),
			if was_ready { reconnect } else { None },
		)
		.await
		else {
			skip_backoff = true;
			continue;
		};
		let Ok(Ok(mut socket)) = connection else {
			state.failed();
			attempt = next_attempt(attempt, None);
			continue;
		};
		let mut compression = compression::Decoder::default();
		let Some(hello) = recoverable_wait(
			timeout(Duration::from_secs(10), async {
				while let Some(frame) = socket.next().await {
					let frame = frame.map_err(socket_failure)?;
					if let Some(frame) = compression.frame(frame)? {
						match frame {
							Frame::Ping(_) | Frame::Pong(_) => continue,
							frame => return Ok(frame),
						}
					}
				}
				Err(Failure::Network)
			}),
			if was_ready { reconnect } else { None },
		)
		.await
		else {
			skip_backoff = true;
			continue;
		};
		if let Ok(Err(failure)) = hello
			&& failure.ends_session()
		{
			return Err(failure);
		}
		if let Ok(Ok(Frame::Close(Some(close)))) = &hello {
			site.set(Site::Close(close.code.into()));
			state.close(close.code.into())?;
		}
		let Ok(Ok(Frame::Text(text))) = hello else {
			state.failed();
			attempt = next_attempt(attempt, None);
			continue;
		};
		site.set(Site::Hello);
		let packet: GatewayPacket =
			decode_gateway(text.as_bytes()).map_err(|_| Failure::Protocol)?;
		if packet.op != 10 {
			return Err(Failure::Protocol);
		}
		let hello: Hello = decode(packet.d.get().as_bytes()).map_err(|_| Failure::Protocol)?;
		if !(1000..=120_000).contains(&hello.heartbeat_interval) {
			return Err(Failure::Protocol);
		}
		site.set(Site::Local);
		outgoing_activity.update_presence(&own_presence.borrow_and_update())?;
		outgoing_activity.update_afk(*afk.borrow_and_update());
		let handshake = if let (Some(session), Some(sequence)) = (&state.session, state.sequence) {
			Handshake::Resume(
				serde_json::json!({"op":6,"d":{"token":secret.expose(),"session_id":session.as_str(),"seq":sequence}}),
			)
		} else {
			// Normal-user Identify as the desktop client sends it when it connects after its
			// first screen (unofficial, recorded 2026-11-19). Composed as text so the fields
			// keep the client's order; a JSON map would sort them. An empty `guild_versions`
			// asks for every server in full, and `qos_token` is the value both recorded
			// identifies carried; what the service derives from it is unverified.
			let properties = client_core::fingerprint::identify_properties();
			let token = Zeroizing::new(
				serde_json::to_string(secret.expose()).map_err(|_| Failure::Protocol)?,
			);
			let mut identify =
				Zeroizing::new(String::with_capacity(token.len() + properties.len() + 256));
			identify.push_str(r#"{"op":2,"d":{"token":"#);
			identify.push_str(&token);
			identify.push_str(&format!(r#","capabilities":{CAPABILITIES},"properties":"#));
			identify.push_str(&properties);
			identify.push_str(r#","presence":"#);
			identify.push_str(&outgoing_activity.identify_presence().to_string());
			identify.push_str(
				r#","compress":false,"client_state":{"guild_versions":{}},"qos_token":"CgIIAQ=="}}"#,
			);
			Handshake::Identify(identify)
		};
		let encoded = match handshake {
			Handshake::Resume(value) => Zeroizing::new(value.to_string()),
			Handshake::Identify(text) => text,
		};
		if !matches!(
			timeout(
				Duration::from_secs(5),
				socket.send(Frame::Text(encoded.as_str().to_owned().into())),
			)
			.await,
			Ok(Ok(()))
		) {
			state.failed();
			attempt = next_attempt(attempt, None);
			continue;
		}
		let mut heartbeat = Heartbeat::default();
		let interval = Duration::from_millis(hello.heartbeat_interval);
		let mut timer = interval_at(
			Instant::now() + Duration::from_millis(jitter_ms(hello.heartbeat_interval)),
			interval,
		);
		timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
		let mut ready_at: Option<Instant> = None;
		let ready_deadline = Instant::now() + Duration::from_secs(30);
		let mut probe_deadline: Option<Instant> = None;
		let mut active_members: Option<ActiveMembers> = None;
		let mut direct_presence = presence::Pending::default();
		let mut shared_presence = presence::Pending::shared();
		let mut sent_members = false;
		let mut members_deadline: Option<Instant> = None;
		let mut subscriptions_open = true;
		let mut queries_open = true;
		let mut queries = member_search::Search::default();
		outgoing_activity.reconnect();
		loop {
			site.set(Site::Local);
			if activity_enabled && last_observation != Some(outgoing_activity.observation) {
				observe(outgoing_activity.observation)?;
				last_observation = Some(outgoing_activity.observation);
			}
			if ready_at.is_some() && !sent_members {
				let subscription = subscriptions.borrow_and_update().clone();
				if let Some(subscription) = subscription {
					if subscription.list_id.len() > 32 {
						return Err(Failure::Protocol);
					}
					if !subscription.thread && !validate_member_ranges(&subscription.ranges) {
						return Err(Failure::Protocol);
					}
					let ranges = subscription_packet(
						subscription.guild,
						true,
						Some((subscription.channel, subscription.ranges.as_slice())),
						subscription.thread,
					);
					// The empty-channels frame is only the first guild subscribe. Sending it
					// again replaces the open channel and drops the history stream.
					let guild_open = active_members.as_ref().is_some_and(|active| {
						active.subscription.guild == subscription.guild
							&& !active.subscription.thread
							&& !subscription.thread
					});
					if !guild_open {
						let typing = subscription_packet(subscription.guild, true, None, false);
						if !matches!(
							timeout(Duration::from_secs(5), socket.send(typing)).await,
							Ok(Ok(()))
						) {
							break;
						}
					}
					// Discord may still hold these ranges from an earlier visit, and would then
					// send no SYNC for a list this client no longer has. Move them away first.
					if !subscription.thread
						&& active_members.is_none()
						&& ranged.may_hold(subscription.guild)
					{
						member_diagnostics
							.record("subscription: moved held ranges before requesting");
						let away = elsewhere(&subscription.ranges);
						let away = subscription_packet(
							subscription.guild,
							true,
							Some((subscription.channel, &away)),
							false,
						);
						if !matches!(
							timeout(Duration::from_secs(5), socket.send(away)).await,
							Ok(Ok(()))
						) {
							break;
						}
					}
					if !matches!(
						timeout(Duration::from_secs(5), socket.send(ranges)).await,
						Ok(Ok(()))
					) {
						break;
					}
					member_diagnostics.record("subscription sent: member ranges");
					if !subscription.thread {
						ranged.insert(subscription.guild);
					}
					if let Some(active) = &mut active_members {
						// Channels with the same list identity share the existing SYNC.
						// A new viewport still has to move the stored span, or the next
						// snapshot keeps the previous hundred slots under the new ranges.
						if !subscription.thread
							&& !active.subscription.thread
							&& active.subscription.ranges != subscription.ranges
						{
							active.retarget_ranges(subscription.ranges.clone());
						}
						active.subscription = subscription;
						active.clear_presence();
						let freshness = if active.synced && !active.awaiting_sync {
							Freshness::Fresh
						} else {
							Freshness::Loading
						};
						if active.awaiting_sync {
							members_deadline = Some(Instant::now() + Duration::from_secs(15));
						}
						emit(Event::Members(active.snapshot(freshness)))?;
					} else {
						let mut active = ActiveMembers::new(subscription);
						if !active.subscription.thread
							&& let Some(index) = retired_lists.iter().position(|(guild, id, _)| {
								*guild == active.subscription.guild
									&& *id == active.subscription.list_id
							}) {
							active.wire_list = retired_lists.remove(index).2;
						}
						active_members = Some(active);
						members_deadline = Some(Instant::now() + Duration::from_secs(15));
					}
				}
				if active_members.is_none() {
					member_diagnostics.record(
						"no active server subscription (closed pane or unavailable metadata)",
					);
				}
				sent_members = true;
			}
			let presence_deadline = active_members
				.as_ref()
				.and_then(|active| active.presence_deadline);
			let activity_deadline = if activity_enabled && ready_at.is_some() {
				outgoing_activity.deadline()
			} else {
				None
			};
			tokio::select! {
				() = recovery_signal(reconnect), if was_ready => {
					// READY/RESUMED can reach the transport before the UI drains its events.
					// Consume a late recovery request without dropping that healthy socket.
					if ready_at.is_none() {
						skip_backoff = true;
						break;
					}
					// A network change can leave a ready socket silently dead until the next two
					// heartbeats. Confirm it now with a heartbeat; a healthy socket acknowledges it.
					if probe_deadline.is_none() {
						let packet = qos.heartbeat(state.sequence);
						if !matches!(timeout(Duration::from_secs(5), socket.send(Frame::Text(packet.into()))).await, Ok(Ok(()))) { skip_backoff = true; break; }
						heartbeat.sent(Instant::now());
						probe_deadline = Some(Instant::now() + PROBE_TIMEOUT);
					}
				}
				_ = tokio::time::sleep_until(probe_deadline.unwrap_or(ready_deadline)), if probe_deadline.is_some() => {
					skip_backoff = true;
					break;
				}
				changed = own_presence.changed(), if presence_open => {
					presence_open = changed.is_ok();
					outgoing_activity.update_presence(&own_presence.borrow_and_update())?;
				}
				// The process-wide sender never closes.
				_ = app_use.changed() => {
					let began = qos.observe(*app_use.borrow_and_update());
					if ready_at.is_some() {
						// Use that begins is reported at once. A heartbeat session it starts
						// is announced and followed by another report, as recorded.
						let session = qos.session();
						let mut packets = Vec::new();
						if began { packets.push(qos.heartbeat(state.sequence)); }
						if let Some(session) = session {
							packets.push(session);
							packets.push(qos.heartbeat(state.sequence));
						}
						let mut sent = true;
						for packet in packets {
							sent &= matches!(timeout(Duration::from_secs(5), socket.send(Frame::Text(packet.into()))).await, Ok(Ok(())));
							heartbeat.sent(Instant::now());
						}
						if !sent { break; }
					}
				}
				changed = afk.changed(), if afk_open => {
					afk_open = changed.is_ok();
					outgoing_activity.update_afk(*afk.borrow_and_update());
				}
				changed = spotify.changed(), if spotify_open => {
					spotify_open = changed.is_ok();
					outgoing_activity.update_spotify(&spotify.borrow_and_update())?;
				}
				changed = activity.changed(), if activity_open => {
					activity_open = changed.is_ok();
					outgoing_activity.update(&activity.borrow_and_update())?;
				}
				_ = tokio::time::sleep_until(activity_deadline.unwrap_or(ready_deadline)), if activity_deadline.is_some() => {
					// Read the latest value even if a watch notification races the timer.
					outgoing_activity.update_spotify(&spotify.borrow_and_update())?;
					outgoing_activity.update(&activity.borrow_and_update())?;
					outgoing_activity.update_presence(&own_presence.borrow_and_update())?;
					outgoing_activity.update_afk(*afk.borrow_and_update());
					if let Some(packet) = outgoing_activity.packet(Instant::now())
						&& !matches!(timeout(Duration::from_secs(5), socket.send(packet)).await, Ok(Ok(()))) { break; }
				}
				_=tokio::time::sleep_until(direct_presence.deadline.into_iter().chain(shared_presence.deadline).min().unwrap_or(ready_deadline)), if (direct_presence.deadline.is_some() || shared_presence.deadline.is_some()) && ready_at.is_some() => {
					if let Some(event)=direct_presence.take() { emit(event)?; }
					if let Some(event)=shared_presence.take() { emit(event)?; }
				}
				command=voice_controls.recv(), if voice_open && ready_at.is_some() => {
					let Some(command)=command else {voice_open=false;continue;};
					if let client_core::voice::Command::ConfirmSession {channel,request,revision}=command {
						if let Some(event)=calls.confirm_session(channel,request,revision) {emit(event)?;}
						continue;
					}
					let connect=if let client_core::voice::Command::Join{channel,..}=command {Some(channel)}else{None};
					let stream=matches!(command,client_core::voice::Command::StartStream{..}|client_core::voice::Command::StopStream{..}|client_core::voice::Command::WatchStream{..}|client_core::voice::Command::StopWatching{..});
					let packet=match if stream {calls.stream_packet(command,owner_id)} else {calls.packet(command)} {
						Ok(packet)=>packet,
						Err(_) => {
							match command {
								client_core::voice::Command::Join{channel,request,..} => emit(Event::Voice(client_core::voice::Event::Failed{channel,request,message:"Previous call is still leaving, or the channel is unavailable; wait for departure or reconnect"}))?,
								client_core::voice::Command::StartStream{channel,request,stream_request} => emit(Event::Voice(client_core::voice::Event::Stream{channel,request,stream_request,event:client_core::screen::Event::Failed("A screen share is already active, stopping, or the call is unavailable")}))?,
								client_core::voice::Command::WatchStream{channel,request,stream_request,streamer} => emit(Event::Voice(client_core::voice::Event::Watch{channel,request,stream_request,streamer,event:client_core::screen::Event::Failed("The stream watch limit was reached, or the call is unavailable")}))?,
								_=>{}
							}
							continue;
						}
					};
					if let client_core::voice::Command::Leave { channel, request } | client_core::voice::Command::AbandonSession { channel, request } = command
						&& packet.is_none() && !calls.has_call() {
						emit(Event::Voice(client_core::voice::Event::Departed { channel, request }))?;
					}
					if let Some(channel)=connect && let Some(packet)=calls.packet(client_core::voice::Command::Sync { channel })?
						&& !matches!(timeout(Duration::from_secs(5),socket.send(packet)).await,Ok(Ok(()))) {break;}
					if let Some(packet)=packet && !matches!(timeout(Duration::from_secs(5),socket.send(packet)).await,Ok(Ok(()))) {
						if matches!(command,client_core::voice::Command::SetMute{..}|client_core::voice::Command::SetCamera{..}) {
							calls.state_send_failed();
						}
						if matches!(command,client_core::voice::Command::StopWatching{..}) {
							calls.watch_stop_send_failed();
						}
						break;
					}
					if matches!(command,client_core::voice::Command::StopWatching{..}) {
						calls.watch_stop_sent();
					}
					if let Some(channel)=connect && let Some(packet)=calls.channel_info_packet(channel)
						&& !matches!(timeout(Duration::from_secs(5),socket.send(packet)).await,Ok(Ok(()))) {break;}
				}

				_=tokio::time::sleep_until(calls.state_deadline.unwrap_or(ready_deadline)), if calls.state_deadline.is_some() && ready_at.is_some() => {
					if let Some(packet)=calls.flush_state() && !matches!(timeout(Duration::from_secs(5),socket.send(packet)).await,Ok(Ok(()))) {
						calls.state_send_failed();
						break;
					}
				}
				_=tokio::time::sleep_until(calls.departure_deadline.unwrap_or(ready_deadline)), if calls.departure_deadline.is_some() => {
					if let Some(event)=calls.departure_expired() {emit(event)?;}
				}
				changed = member_queries.changed(), if queries_open && ready_at.is_some() => {
					queries_open = changed.is_ok();
					queries.update(&member_queries.borrow_and_update());
				}
				_ = tokio::time::sleep_until(queries.deadline().unwrap_or(ready_deadline)), if queries.deadline().is_some() && ready_at.is_some() => {
					if let Some(packet) = queries.tick(&emit)?
						&& !matches!(timeout(Duration::from_secs(5), socket.send(packet)).await, Ok(Ok(()))) { break; }
				}
				changed=subscriptions.changed(), if subscriptions_open && ready_at.is_some() => {
					subscriptions_open=changed.is_ok();
					let next = subscriptions.borrow().clone();
					let mut range_only = false;
					let same_list = subscriptions_open && (members_deadline.is_some() || active_members.as_ref().is_some_and(|active| active.synced)) && active_members.as_ref().is_some_and(|active| {
						next.as_ref().is_some_and(|next| {
							!next.thread && !active.subscription.thread && next.guild == active.subscription.guild && next.list_id == active.subscription.list_id
						})
					});
					if same_list
						&& let (Some(active), Some(next)) = (active_members.as_mut(), next.as_ref())
					{
						let same_identity = next.channel == active.subscription.channel
							&& next.request == active.subscription.request;
						if same_identity && next.ranges == active.subscription.ranges {
							continue;
						}
						if same_identity && next.ranges != active.subscription.ranges {
							active.retarget_ranges(next.ranges.clone());
							active.subscription.channel = next.channel;
							active.subscription.request = next.request;
							active.subscription.list_id = next.list_id.clone();
							active.clear_presence();
							if active.awaiting_sync {
								members_deadline = Some(Instant::now() + Duration::from_secs(15));
							}
							range_only = true;
							sent_members = false;
						}
					}
					if !same_list {
						if let Some(old)=active_members.take() {
							if !old.subscription.thread {
								retired_lists.retain(|(guild, id, _)| *guild != old.subscription.guild || *id != old.subscription.list_id);
								if retired_lists.len() == RETIRED_LISTS { retired_lists.remove(0); }
								retired_lists.push((old.subscription.guild, old.subscription.list_id.clone(), old.wire_list.clone()));
							}
							if !matches!(timeout(Duration::from_secs(5),socket.send(subscription_packet(old.subscription.guild,false,None,old.subscription.thread))).await,Ok(Ok(()))) {break;}
						}
						members_deadline=None;
					}
					if !range_only {
						member_diagnostics.record("subscription replaced or canceled");
						sent_members = !subscriptions_open;
					}
				}
				_=tokio::time::sleep_until(members_deadline.unwrap_or(ready_deadline)), if members_deadline.is_some() => {
					member_diagnostics.record("timeout: resetting stalled member subscription");
					// Moving the ranges away makes the request that follows a change Discord answers.
					if let Some(active) = &active_members {
						let away = if active.subscription.thread { None } else { Some(elsewhere(&active.subscription.ranges)) };
						let packet = subscription_packet(active.subscription.guild, true, away.as_ref().map(|away| (active.subscription.channel, away.as_slice())), active.subscription.thread);
						if !matches!(timeout(Duration::from_secs(5), socket.send(packet)).await, Ok(Ok(()))) { break; }
					}
					let delay = active_members.as_mut().map_or(Duration::from_secs(15), |active| {
						active.awaiting_sync = true;
						active.retries = active.retries.saturating_add(1);
						active.retry_delay()
					});
					sent_members = false;
					members_deadline=Some(Instant::now()+delay);
				}
				_=tokio::time::sleep_until(presence_deadline.unwrap_or(ready_deadline)), if presence_deadline.is_some() => {
					if let Some(active)=&mut active_members {
						if subscriptions.has_changed().unwrap_or(true) {active.clear_presence();}
						else if let Some(event)=active.take_presence() {emit(event)?;}
					}
				}
				_ = tokio::time::sleep_until(ready_deadline), if ready_at.is_none() => break,
				_ = timer.tick() => {
					if heartbeat.tick(Instant::now(), interval).is_err() { break; }
					// A heartbeat session that lapsed and restarted is announced first.
					if ready_at.is_some()
						&& let Some(session) = qos.session()
						&& !matches!(timeout(Duration::from_secs(5), socket.send(Frame::Text(session.into()))).await, Ok(Ok(())))
					{ break; }
					let packet = qos.heartbeat(state.sequence);
					if !matches!(timeout(Duration::from_secs(5), socket.send(Frame::Text(packet.into()))).await, Ok(Ok(()))) { break; }
				}
				frame = socket.next() => {
					site.set(Site::Frame);
					let frame = match frame {
						Some(Ok(frame)) => match compression.frame(frame)? {
							Some(frame) => Some(Ok(frame)),
							None => continue,
						},
						Some(Err(error)) => {
							let failure = socket_failure(error);
							if failure.ends_session() { return Err(failure); }
							break;
						},
						other => other,
					};
					match frame {
						Some(Ok(Frame::Text(text))) => {
							site.set(Site::Packet);
							let packet: GatewayPacket = decode_gateway(text.as_bytes()).map_err(|_| diagnosed(emit, Failure::Protocol, diagnose_packet(text.as_bytes())))?;
							site.set(if packet.op == 0 { Site::Dispatch(dispatch_label(packet.t.as_deref().unwrap_or(""))) } else { Site::Opcode(packet.op) });
							// Reaction and poll vote counts are additive: do not apply a repeated dispatch or
							// move the resume cursor backwards when one is replayed.
							if packet.op == 0
								&& matches!(packet.t.as_deref(), Some("MESSAGE_POLL_VOTE_ADD" | "MESSAGE_POLL_VOTE_REMOVE" | "MESSAGE_REACTION_ADD" | "MESSAGE_REACTION_ADD_MANY" | "MESSAGE_REACTION_REMOVE" | "MESSAGE_REACTION_REMOVE_ALL" | "MESSAGE_REACTION_REMOVE_EMOJI"))
								&& packet.s.zip(state.sequence).is_some_and(|(next, last)| next <= last)
							{ continue; }
							if let Some(sequence) = packet.s { state.sequence = Some(sequence); }
							match packet.op {
								11 => { heartbeat.ack(); probe_deadline = None; }
								1 => {
									let packet = qos.heartbeat(state.sequence);
									if !matches!(timeout(Duration::from_secs(5), socket.send(Frame::Text(packet.into()))).await, Ok(Ok(()))) { break; }
									heartbeat.sent(Instant::now());
								}
								7 => break,
								9 => {
									let resumable: bool = decode(packet.d.get().as_bytes()).map_err(|_| Failure::Protocol)?;
									if !resumable { state = ResumeState::default(); }
									emit(Event::Disconnected)?;
									sleep(Duration::from_millis(1000 + jitter_ms(4000))).await;
									break;
								}
								0 => match packet.t.as_deref().unwrap_or("") {
									"READY" => {
										direct_presence=presence::Pending::default();
										shared_presence=presence::Pending::shared();
										active_members=None;members_deadline=None;sent_members = !subscriptions_open;
										// A new session holds no channel ranges.
										ranged = RangedGuilds::default();
										let mut envelope = ready::decode(packet.d.get().as_bytes()).map_err(|_| diagnosed(emit, Failure::ProtocolAt("Gateway login: invalid READY identity or relationships"), ready::diagnose(packet.d.get().as_bytes())))?;
										if envelope.user.bot { return Err(Failure::InvalidCredential); }
										// Identify asks for token refresh, so READY may replace the login token
										// (unofficial). An unusable or unchanged one is ignored.
										let refreshed = envelope.refreshed_token()
											.and_then(|token| SessionSecret::from_owner_input(token).ok())
											.filter(|token| token.expose() != secret.expose());
										let permissions = envelope.permissions().map_err(|_| diagnosed(emit, Failure::ProtocolAt("Gateway login: invalid permission metadata"), ready::diagnose(packet.d.get().as_bytes())))?;
										let gates = envelope.onboarding();
										let account_gate = envelope.user.account_gate();
										let guild_presences = envelope.guild_presences();
										let (mut ready, mut warnings) = envelope.navigation().map_err(|_| diagnosed(emit, Failure::ProtocolAt("Gateway login: invalid READY guild or channel metadata"), ready::diagnose(packet.d.get().as_bytes())))?;
										owner_id=Some(ready.user.id);
										if ready.user.username.is_empty() || ready.user.username.len() > 128 || ready.user.username.chars().any(char::is_control) || ready.session_id.is_empty() || ready.session_id.chars().any(char::is_control) {
											return Err(Failure::ProtocolAt("Gateway login: invalid account identity or session ID"));
										}
										if ready.session_id.len() > 2048 { return Err(Failure::CapacityAt("Gateway session ID exceeds 2 KiB; connection stopped")); }
										state.url = Some(validated_url(&ready.resume_gateway_url).map_err(|f|f.protocol_at("Gateway login: resume address rejected"))?);
										state.session = Some(Zeroizing::new(std::mem::take(&mut ready.session_id)));
										let resources = channel_events::resources(ready.guilds.iter().flat_map(|guild| &guild.channels));
										let friends = ready.relationships.as_ref().map(|s| s.friends(&ready.users)).transpose().map_err(|_| Failure::ProtocolAt("Invalid friend metadata"))?;
										let requests = ready.relationships.as_ref().map(|s| s.requests(&ready.users)).transpose().map_err(|_| Failure::ProtocolAt("Invalid friend request metadata"))?;
										let restricted = ready.relationships.as_ref().map(|s| s.restricted(&ready.users)).transpose().map_err(|_| Failure::ProtocolAt("Invalid blocked or ignored user metadata"))?;
										calls.session_reset();
										calls.remember_users(std::mem::take(&mut ready.users));
										known_guilds=channel_events::ready_calls(&ready,&mut calls)?;
										let mut participants = Vec::new();
										let mut roster_bytes = 0;
										let mut stage_instances = Vec::new();
										let mut stage_bytes = 0;
										for guild in &mut ready.guilds {
											if !guild.voice_states.is_empty()
												&& let Event::Voice(client_core::voice::Event::Snapshot { participants: rows, .. }) = calls.snapshot(guild, false)
											{
												for row in rows {
													if participants.len() == client_core::voice::MAX_ROSTER || roster_bytes + row.bytes() > client_core::voice::MAX_ROSTER_BYTES { break; }
													roster_bytes += row.bytes();
													participants.push(row);
												}
											}
											if !guild.stage_instances.is_empty() {
												let (event, skipped) = calls.stage_snapshot(guild);
												warnings.entries |= skipped;
												if let Event::Voice(client_core::voice::Event::StageSnapshot { instances: rows, .. }) = event {
													for row in rows {
														if stage_instances.len() >= model::MAX_STAGE_INSTANCES || stage_bytes + row.bytes() > model::MAX_STAGE_INSTANCES_BYTES {
															warnings.entries = true;
															break;
														}
														stage_bytes += row.bytes();
														stage_instances.push(row);
													}
												}
											}
										}
										let mut message_requests = Vec::new();
										let mut message_spams = Vec::new();
										inbox.reset();
										for channel in &ready.private_channels {
											inbox.observe(channel);
											if channel.is_obfuscated() {
												continue;
											}
											if channel.pending_spam_direct() {
												message_spams.push(channel.id);
											} else if channel.pending_message_request() {
												message_requests.push(channel.id);
											}
										}
										let (guilds, channels) = ready.navigation().map_err(|_| Failure::ProtocolAt("Gateway login: invalid or oversized channel/thread navigation"))?;
										warnings.entries |= ready.skipped;
										let (read_entries,read_version,partial)=ready.read_state.take().map_or((None,None,false),|snapshot|(Some(snapshot.entries.into_iter().filter(|e|e.kind==0).map(|e|(e.id,e.last_message_id,e.mention_count)).collect()),snapshot.version,snapshot.partial));
										if guilds.len() + channels.len() > MAX_NAV { return Err(Failure::CapacityAt("Account navigation exceeds 131,072 entries; connection stopped")); }
										direct_presence.bootstrap_users=friends.as_ref().into_iter().flatten().map(|(u,_)|u.id).chain(channels.iter().filter(|c|c.guild.is_none() && matches!(c.kind,1|3)).flat_map(|c|c.recipients.iter().map(|u|u.id))).take(client_core::presence::MAX_DIRECT_PRESENCES).collect();
										// DM recipients who are not friends are reported only through shared guilds.
										shared_presence.bootstrap_users=channels.iter().filter(|c|c.guild.is_none() && matches!(c.kind,1|3)).flat_map(|c|c.recipients.iter().map(|u|u.id)).filter(|id|!friends.as_ref().into_iter().flatten().any(|(u,_)|u.id==*id)).take(client_core::presence::MAX_DIRECT_PRESENCES).collect();
										for (user,_) in friends.iter().flatten() { shared_presence.set_friend(user.id,true); }
										for user in channels.iter().filter(|c|c.guild.is_none() && matches!(c.kind,1|3)).flat_map(|c|&c.recipients) { shared_presence.add_recipient(user.id); }
										calls.allowed=channels.iter().filter(|c|(c.guild.is_none() && channel_events::private_call(c.kind,c.recipients.len())) || (c.guild.is_some() && c.is_guild_voice())).map(|c|(c.id,c.guild)).collect();
										if was_ready { emit(Event::Resync)?; }
										emit(Event::Interaction(client_core::interactions::Event::Session(state.session.clone().ok_or(Failure::Protocol)?)))?;
										let notifications = ready.user_guild_settings.take().map(|snapshot| {
											let (entries, replace) = snapshot.entries();
											notification_preferences(entries, replace)
										});
										emit(Event::Startup(Box::new(client_core::Startup {
											premium_type: match ready.user.premium_type { model::Patch::Value(kind) => kind, _ => 0 },
											user: ready.user.into_model(), guilds, channels, permissions,
											read_state: client_core::read_state::Event::Snapshot {entries:read_entries,version:read_version,partial},
											notifications, session_dnd: ready.sessions.as_ref().and_then(|s| s.dnd()), warnings,
											threads: std::mem::take(&mut ready.thread_changes),
										}.prepare()?)))?;
										if let Some(token) = refreshed { emit(Event::TokenRefreshed(Arc::new(token)))?; }
										// A new session does not replay settings changed while disconnected.
										if was_ready { emit(Event::AccountSettings { status: true, folders: true })?; }
										was_ready = true;
										*established = true;
										emit(Event::Onboarding(client_core::onboarding::Event::Gates { snapshot: true, gates }))?;
										if let Some(resources) = resources { emit(resources)?; }
										emit(Event::Onboarding(client_core::onboarding::Event::Account(account_gate)))?;

										let nicknames = ready.relationships.as_ref().map(|s| s.nicknames());
										let spam_requests = ready.relationships.as_ref().map(|s| s.spam_incoming_ids());
										let friends_since = ready.relationships.as_ref().map(|s| s.friends_since()).unwrap_or_default();
										emit(Event::UserAction(client_core::user_actions::Event::Relationships(ready.relationships.take().map(|s| s.entries()))))?;
										emit(Event::UserAction(client_core::user_actions::Event::Friends(friends)))?;
										emit(Event::UserAction(client_core::user_actions::Event::FriendsSince { entries: friends_since, replace: true }))?;
										emit(Event::UserAction(client_core::user_actions::Event::Restrictions(restricted)))?;
										emit(Event::UserAction(client_core::user_actions::Event::Requests(requests)))?;
										emit(Event::UserAction(client_core::user_actions::Event::RequestSpams(spam_requests)))?;
										emit(Event::UserAction(client_core::user_actions::Event::MessageRequests(Some(message_requests))))?;
										emit(Event::UserAction(client_core::user_actions::Event::MessageSpams(Some(message_spams))))?;
										if let Some(nicknames) = nicknames { emit(Event::UserAction(client_core::user_actions::Event::Nicknames(nicknames)))?; }
										if let Some(friends) = ready.merged_presences.as_ref().and_then(|m| m.friends.as_deref()).or(ready.presences.as_deref()) {
											direct_presence.friends(friends, Instant::now(), &emit)?;
										}
										// After Startup, like the direct bootstrap: a full batch flushed earlier would be dropped.
										for presences in guild_presences { shared_presence.friends(presences, Instant::now(), &emit)?; }
										if let Some(guilds) = ready.merged_presences.as_ref().and_then(|m| m.guilds.as_deref()) { shared_presence.guilds(guilds, Instant::now(), &emit)?; }
										// READY's statuses replace the ones shown before it at once, not a batch later.
										if let Some(event) = direct_presence.take() { emit(event)?; }
										if let Some(event) = shared_presence.take() { emit(event)?; }
										if !participants.is_empty() { emit(Event::Voice(client_core::voice::Event::Snapshot { partial: false, guild: None, participants }))?; }
										if !stage_instances.is_empty() { emit(Event::Voice(client_core::voice::Event::StageSnapshot { guild: None, instances: stage_instances }))?; }
										state.failures = 0;
										ready_at = Some(Instant::now());
										// As recorded, the client names its heartbeat session to the new
										// Gateway session and reports its use at once; the timed heartbeats
										// keep their own schedule.
										qos.announced = None;
										let mut sent = true;
										for packet in qos.session().into_iter().chain([qos.heartbeat(state.sequence)]) {
											sent &= matches!(timeout(Duration::from_secs(5), socket.send(Frame::Text(packet.into()))).await, Ok(Ok(())));
										}
										if !sent { break; }
										heartbeat.sent(Instant::now());
									}
									"GUILD_MEMBERS_CHUNK" => {
										if let Some(event) = queries.chunk(packet.d.get().as_bytes()) { emit(event)?; }
									}
									"READY_SUPPLEMENTAL" => {
										let (mut extra, warnings) = ready::supplemental(packet.d.get().as_bytes()).map_err(|_| diagnosed(emit, Failure::ProtocolAt("Gateway login: invalid supplemental guild or voice metadata"), ready::diagnose_supplemental(packet.d.get().as_bytes())))?;
										if warnings != model::account::Warnings::default() { emit(Event::StartupWarnings(warnings))?; }
										if let Some(friends) = extra.merged_presences.as_ref().and_then(|m| m.friends.as_deref()).or(extra.presences.as_deref()) {
											direct_presence.friends(friends, Instant::now(), &emit)?;
										}
										if let Some(guilds) = extra.merged_presences.as_ref().and_then(|m| m.guilds.as_deref()) {
											shared_presence.guilds(guilds, Instant::now(), &emit)?;
										}
										if let Some(event) = direct_presence.take() { emit(event)?; }
										if let Some(event) = shared_presence.take() { emit(event)?; }
										emit(Event::PresenceBootstrapped)?;
										direct_presence.bootstrap_users.clear();
										shared_presence.bootstrap_users.clear();
										if let Some(owner)=owner_id {
											let updates=permissions::supplemental(packet.d.get().as_bytes(),owner).map_err(|_|Failure::Protocol)?;
											if !updates.is_empty() {emit(Event::Permissions(client_core::permissions::Event::Members(updates)))?;}
										}

										if extra.guilds.len() > MAX_NAV || extra.merged_members.len() > MAX_NAV { return Err(Failure::CapacityAt("Supplemental login exceeds 131,072 server groups; connection stopped")); }
										let mut participants = Vec::new();
										let mut roster_bytes = 0;
										for (index, guild) in extra.guilds.iter_mut().enumerate() {
											if let Some(members) = extra.merged_members.get_mut(index) { guild.members.append(members); }
											if let Event::Voice(client_core::voice::Event::Snapshot { participants: rows, .. }) = calls.snapshot(guild, true) {
												for row in rows {
													if participants.len() == client_core::voice::MAX_ROSTER || roster_bytes + row.bytes() > client_core::voice::MAX_ROSTER_BYTES { break; }
													roster_bytes += row.bytes();
													participants.push(row);
												}
											}
										}
										if !participants.is_empty() { emit(Event::Voice(client_core::voice::Event::Snapshot { partial: true, guild: None, participants }))?; }
										calls.users.clear();
									}
									"RESUMED" => { emit(Event::Interaction(client_core::interactions::Event::Session(state.session.clone().ok_or(Failure::Protocol)?)))?; emit(Event::Resumed)?; state.failures = 0; ready_at = Some(Instant::now()); },
									"CALL_CREATE" | "CALL_UPDATE" | "CALL_DELETE" | "CHANNEL_INFO" | "VOICE_CHANNEL_START_TIME_UPDATE" | "VOICE_STATE_UPDATE" | "VOICE_SERVER_UPDATE" | "STAGE_INSTANCE_CREATE" | "STAGE_INSTANCE_UPDATE" | "STAGE_INSTANCE_DELETE" | "STREAM_CREATE" | "STREAM_SERVER_UPDATE" | "STREAM_UPDATE" | "STREAM_DELETE" => calls.dispatch(packet.t.as_deref().unwrap_or(""),packet.d.get().as_bytes(),owner_id,&emit)?,
									"THREAD_MEMBER_LIST_UPDATE" => {
										if let Some(active) = &mut active_members {
											match active.thread_update(packet.d.get().as_bytes()) {
												Ok(true) => { emit(Event::Members(active.snapshot(Freshness::Fresh)))?; members_deadline = None; }
												Ok(false) => {}
												Err(_) => { active.clear_presence(); active.slots.clear(); active.synced = false; emit(Event::Members(active.snapshot(Freshness::Unavailable)))?; members_deadline = None; }
											}
										}
									}
									"GUILD_MEMBER_LIST_UPDATE" => {
										if let Some(active)=&mut active_members && !active.subscription.thread {
											let decoded = decode::<MemberUpdate>(packet.d.get().as_bytes());
											if decoded.is_err() {
												#[derive(serde::Deserialize)]
												struct Scope { guild_id: Id, id: String }
												if let Ok(scope) = decode::<Scope>(packet.d.get().as_bytes())
													&& (scope.guild_id != active.subscription.guild || scope.id != active.list_id()) { continue; }
											}
											if let Ok(update) = &decoded && active.adopt_list(update, &retired_lists) {
												member_diagnostics.record("reply list identity differs from the computed one; following the service");
											}
											if let Ok(update) = &decoded && update.ops.iter().any(|op| match op {
												MemberOp::Sync { items, .. } => items.iter().any(|item| matches!(item, discord_protocol::MemberItem::Unreadable)),
												MemberOp::Update { item, .. } | MemberOp::Insert { item, .. } => matches!(item, discord_protocol::MemberItem::Unreadable),
												_ => false,
											}) {
												member_diagnostics.record("reply contained unreadable member rows; kept their positions");
											}
											match &decoded {
												Err(_) => member_diagnostics.record("reply decode failed: unsupported member payload"),
												Ok(update) if update.guild_id != active.subscription.guild || update.id != active.list_id() => member_diagnostics.record("reply ignored: different guild or list identity"),
												Ok(update) if update.ops.iter().any(|op| matches!(op, MemberOp::Sync {items, ..} if !items.is_empty())) => member_diagnostics.record("reply: populated SYNC received"),
												Ok(update) if update.ops.iter().any(|op| matches!(op, MemberOp::Sync {items, ..} if items.is_empty())) => member_diagnostics.record("reply: empty SYNC received"),
												Ok(_) => member_diagnostics.record("reply: incremental operations only; no SYNC"),
											}
											match decoded.map_err(|_|Failure::Protocol).and_then(|update|active.update(update)) {
												Ok(true)=>{member_diagnostics.record(if active.synced {"snapshot synchronized"} else {"snapshot still awaiting populated SYNC"});let freshness=if active.synced && !active.awaiting_sync {Freshness::Fresh}else{Freshness::Loading};emit(Event::Members(active.snapshot(freshness)))?;if active.awaiting_sync {members_deadline.get_or_insert(Instant::now()+Duration::from_secs(15));} else {members_deadline=None;}},
												Ok(false)=>{},
												Err(_)=>{member_diagnostics.record("member update rejected; retaining last valid snapshot and scheduling retry");active.awaiting_sync=true;let freshness=if active.synced {Freshness::Stale}else{Freshness::Loading};emit(Event::Members(active.snapshot(freshness)))?;members_deadline.get_or_insert(Instant::now()+Duration::from_secs(15));}
											}
										}
									}
									"PRESENCE_UPDATE" => {
										if let Ok(update)=discord_protocol::presence::decode(packet.d.get().as_bytes()) {
											if update.guild.is_none() { direct_presence.push(update,Instant::now()); }
											else {
												shared_presence.push(update.clone(),Instant::now());
												if let Some(active)=&mut active_members && active.synced { active.presence(update,Instant::now()); }
											}
										}
									}
									"TYPING_START" => {
										// Malformed ephemeral signals must not interrupt message delivery.
										if let Ok(typing)=discord_protocol::typing::decode(packet.d.get().as_bytes()) {
											emit(Event::Typing(client_core::typing::Signal { channel:typing.channel_id,user:typing.user_id,timestamp:typing.timestamp }))?;
										}
									}
									"CHANNEL_RECIPIENT_ADD" => {let d:RecipientAdded=decode(packet.d.get().as_bytes()).map_err(|_|Failure::Protocol)?;shared_presence.add_recipient(d.user.id);emit(Event::RecipientAdded {channel:d.channel_id,user:d.user.into_model()})?;}
									"CHANNEL_RECIPIENT_REMOVE" => {let d:RecipientRemoved=decode(packet.d.get().as_bytes()).map_err(|_|Failure::Protocol)?;if owner_id==Some(d.user.id) {calls.allowed.remove(&d.channel_id);}emit(Event::RecipientRemoved {channel:d.channel_id,user:d.user.id})?;}
									"USER_NOTE_UPDATE" => {
										#[derive(serde::Deserialize)]
										struct NoteUpdate { id: Id, note: Option<String> }
										let note: NoteUpdate = decode(packet.d.get().as_bytes()).map_err(|_| Failure::Protocol)?;
										emit(Event::UserAction(client_core::user_actions::Event::NoteChanged { user: note.id, text: note.note.unwrap_or_default() }))?;
									}
									"RELATIONSHIP_ADD" | "RELATIONSHIP_UPDATE" | "RELATIONSHIP_REMOVE" => {
										let relationship: discord_protocol::relationships::Relationship = decode(packet.d.get().as_bytes()).map_err(|_| Failure::ProtocolAt("Unsupported relationship update"))?;
										emit(Event::UserAction(client_core::user_actions::Event::Relationship { user: relationship.id, blocked: packet.t.as_deref() != Some("RELATIONSHIP_REMOVE") && relationship.kind == 2 }))?;
										let friend = packet.t.as_deref() != Some("RELATIONSHIP_REMOVE") && relationship.kind == 1;
										shared_presence.set_friend(relationship.id, friend);
										let profile = relationship.user.map(discord_protocol::relationships::friend).transpose().map_err(|_| Failure::ProtocolAt("Invalid friend metadata"))?;
										let ignored = (packet.t.as_deref() != Some("RELATIONSHIP_REMOVE") && (relationship.kind == 2 || relationship.user_ignored)).then_some(relationship.user_ignored && relationship.kind != 2);
										let incoming = (packet.t.as_deref() != Some("RELATIONSHIP_REMOVE") && matches!(relationship.kind,3|4)).then_some(relationship.kind==3);
										emit(Event::UserAction(client_core::user_actions::Event::Friend { user: relationship.id, friend, profile: profile.clone() }))?;
										if friend && let Some(since) = relationship.since { emit(Event::UserAction(client_core::user_actions::Event::FriendsSince { entries: vec![(relationship.id, since)], replace: false }))?; }
										emit(Event::UserAction(client_core::user_actions::Event::Restriction { user: relationship.id, ignored, profile: profile.clone() }))?;
										emit(Event::UserAction(client_core::user_actions::Event::Request { user: relationship.id, incoming, profile }))?;
										emit(Event::UserAction(client_core::user_actions::Event::RequestSpam { user: relationship.id, spam: packet.t.as_deref() != Some("RELATIONSHIP_REMOVE") && relationship.kind == 3 && relationship.is_spam_request }))?;
										if friend { match relationship.nickname {
											model::Patch::Absent => {},
											model::Patch::Null => emit(Event::UserAction(client_core::user_actions::Event::Nickname { user: relationship.id, text: String::new() }))?,
											model::Patch::Value(text) => emit(Event::UserAction(client_core::user_actions::Event::Nickname { user: relationship.id, text }))?,
										} }
									}
									"USER_UPDATE" => {
										let user: discord_protocol::UserDto = decode(packet.d.get().as_bytes()).map_err(|_| Failure::ProtocolAt("Invalid user update"))?;
										emit(Event::StickerEntitlement { user: user.id, premium_type: user.premium_type.clone() })?;
										emit(Event::Onboarding(client_core::onboarding::Event::Account(user.account_gate())))?;
										let profile = discord_protocol::relationships::friend(user).map_err(|_| Failure::ProtocolAt("Invalid user update"))?;
										emit(Event::UserAction(client_core::user_actions::Event::FriendProfile(profile)))?;
									}
									"USER_GUILD_SETTINGS_UPDATE" => {
										let setting=decode::<discord_protocol::notifications::Setting>(packet.d.get().as_bytes()).map_err(|_|Failure::Protocol)?;
										emit(notification_settings(vec![setting],false))?;
									}
									"SESSIONS_REPLACE" => {
										if activity_enabled { outgoing_activity.observe(packet.d.get().as_bytes(), state.session.as_deref().map(String::as_str).unwrap_or_default()); }
										let sessions=decode::<discord_protocol::notifications::Sessions>(packet.d.get().as_bytes()).map_err(|_|Failure::Protocol)?;
										emit(Event::NotificationPreferences(client_core::notifications::Event::Presence(sessions.dnd())))?;
									}
									// Status, appearance and server folders live here. Channel and guild
									// mutes live on user guild settings, so this event must not clear them.
									"USER_SETTINGS_PROTO_UPDATE" => {
										if let Some(touched) = discord_protocol::settings_update::decode(packet.d.get().as_bytes()).unwrap_or(Some(discord_protocol::settings_update::Touched { status: true, folders: true }))
											&& (touched.status || touched.folders)
										{
											emit(Event::AccountSettings { status: touched.status, folders: touched.folders })?;
										}
									}
									"INTERACTION_SUCCESS" | "INTERACTION_FAILURE" | "INTERACTION_CREATE" | "INTERACTION_MODAL_CREATE" | "APPLICATION_COMMAND_AUTOCOMPLETE_RESPONSE" => { if let Some(event) = interactions::event(packet.t.as_deref().unwrap_or_default(),packet.d.get().as_bytes())? { emit(event)?; } },
									"GUILD_APPLICATION_COMMAND_INDEX_UPDATE" => {
										#[derive(serde::Deserialize)]
										struct Update { guild_id: model::Id }
										let update: Update = decode(packet.d.get().as_bytes()).map_err(|_| Failure::Protocol)?;
										emit(Event::ApplicationCommandsChanged { guild: Some(update.guild_id), application: None })?;
									}
									"USER_APPLICATION_UPDATE" | "USER_APPLICATION_REMOVE" => {
										#[derive(serde::Deserialize)]
										struct Update { application_id: model::Id }
										let update: Update = decode(packet.d.get().as_bytes()).map_err(|_| Failure::Protocol)?;
										emit(Event::ApplicationCommandsChanged { guild: None, application: Some(update.application_id) })?;
									}
									"MESSAGE_CREATE" => {
										let message = decode::<MessageDto>(packet.d.get().as_bytes()).map_err(|_| Failure::Protocol)?.into_model();
										if message.ephemeral { emit(Event::Interaction(client_core::interactions::Event::Ephemeral(Box::new(message))))?; }
										else { emit(Event::Message(message))?; }
									},
									"MESSAGE_ACK" => {
										let ack=decode::<read_state::Ack>(packet.d.get().as_bytes()).map_err(|_|Failure::Protocol)?;
										emit(Event::ReadState(client_core::read_state::Event::Ack{channel:ack.channel_id,message:ack.message_id,manual:ack.manual,mention_count:ack.mention_count,version:ack.version}))?;
									}
									"PASSIVE_UPDATE_V2" => {
										let envelope = ready::passive(packet.d.get().as_bytes()).map_err(|_|Failure::Protocol)?;
										if let Some(owner)=owner_id && let Some((guild,roles,timeout_until))=envelope.permissions(owner).map_err(|_|Failure::Protocol)? {
											emit(Event::Permissions(client_core::permissions::Event::Member {guild,roles,timeout_until}))?;
										}
										let mut update = envelope.voice().map_err(|_|Failure::Protocol)?;
										let latest = std::mem::take(&mut update.updated_channels);
										calls.passive(update,owner_id,&emit)?;
										emit(Event::ReadState(client_core::read_state::Event::Latest(latest.into_iter().map(|c|(c.id,c.last_message_id)).collect())))?;
									}
									"MESSAGE_POLL_VOTE_ADD" | "MESSAGE_POLL_VOTE_REMOVE" => {
										let vote: discord_protocol::polls::Vote = decode(packet.d.get().as_bytes()).map_err(|_| Failure::Protocol)?;
										if vote.channel_id.0 == 0 || vote.message_id.0 == 0 || vote.user_id.0 == 0 || vote.answer_id == 0 { return Err(Failure::Protocol); }
										if packet.s.is_some() { emit(Event::Polls(client_core::polls::Event::Vote { channel: vote.channel_id, message: vote.message_id,
											user: vote.user_id, answer: vote.answer_id, add: packet.t.as_deref() == Some("MESSAGE_POLL_VOTE_ADD") }))?; }
									}
									"MESSAGE_UPDATE" => emit(Event::Patch(decode::<PatchDto>(packet.d.get().as_bytes()).map_err(|_| Failure::Protocol)?.into_model()))?,
									"MESSAGE_REACTION_ADD" | "MESSAGE_REACTION_REMOVE" | "MESSAGE_REACTION_REMOVE_ALL" | "MESSAGE_REACTION_REMOVE_EMOJI" => {
										emit(Event::Reactions(reaction_event(packet.t.as_deref().unwrap_or(""), packet.d.get().as_bytes(), packet.s.is_some())?))?;
									}
									"MESSAGE_REACTION_ADD_MANY" => {
										for event in reaction_batch(packet.d.get().as_bytes(), packet.s.is_some())? { emit(Event::Reactions(event))?; }
									}
									"MESSAGE_DELETE" => { let d: Deleted = decode(packet.d.get().as_bytes()).map_err(|_| Failure::Protocol)?; emit(Event::Delete { channel:d.channel_id, id:d.id })?; }
									"MESSAGE_DELETE_BULK" => { let d: BulkDeleted = decode(packet.d.get().as_bytes()).map_err(|_| Failure::Protocol)?; if d.ids.len() > 100 { return Err(Failure::Capacity); } emit(Event::DeleteBulk { channel:d.channel_id, ids: d.ids })?; }
									// Only the auth-session hash changed; revocation arrives as HTTP 401 or close 4004.
									"AUTH_SESSION_CHANGE" => {}
									"CHANNEL_DELETE" => { let c: ChannelDto = decode(packet.d.get().as_bytes()).map_err(|_| Failure::Protocol)?; inbox.forget(c.id); calls.invalidate(c.id); emit(Event::Unavailable(c.id))?; }
									"CHANNEL_CREATE" => {
										let permissions=owner_id.map(|owner|channel_events::permission_metadata(packet.d.get().as_bytes(),owner)).transpose()?.flatten();
										let (event, request, spam, resource)=channel_events::create(packet.d.get().as_bytes(),&mut inbox)?;
										match &event {
											Event::ChannelCreated(c) => {
												channel_events::admit_call(c,&known_guilds,&mut calls);
												if c.guild.is_none() && matches!(c.kind,1|3) { for user in &c.recipients { shared_presence.add_recipient(user.id); } }
											}
											Event::Unavailable(id) => calls.invalidate(*id),
											_=>{}
										}
										emit(event)?;
										if let Some(resource) = resource { emit(resource)?; }
										if let Some(channel) = request {
											emit(Event::UserAction(client_core::user_actions::Event::MessageRequest { channel, pending: true }))?;
										}
										if let Some(channel) = spam {
											emit(Event::UserAction(client_core::user_actions::Event::MessageSpam { channel, spam: true }))?;
										}
										if let Some(permissions)=permissions {emit(permissions)?;}
									}
									"CHANNEL_UPDATE" => {
										let permissions=owner_id.map(|owner|channel_events::permission_metadata(packet.d.get().as_bytes(),owner)).transpose()?.flatten();
										let update=channel_events::update(packet.d.get().as_bytes(),&mut inbox)?;
										if let Some(channel)=update.restored {channel_events::admit_call(&channel,&known_guilds,&mut calls);emit(Event::ChannelRestored(channel))?;}
										if let Event::Unavailable(id)=&update.event {calls.invalidate(*id);}
										if let Event::ChannelChanged(patch)=&update.event && let model::Patch::Value(kind)=patch.kind && !matches!(kind,1..=3 | 13) {calls.invalidate(patch.id);}
										emit(update.event)?;
										if let Some(resource) = update.resource { emit(Event::Onboarding(client_core::onboarding::Event::Resources(vec![resource])))?; }
										if let Some((channel, pending)) = update.message_request {
											emit(Event::UserAction(client_core::user_actions::Event::MessageRequest { channel, pending }))?;
										}
										if let Some((channel, spam)) = update.spam_direct {
											emit(Event::UserAction(client_core::user_actions::Event::MessageSpam { channel, spam }))?;
										}
										if let Some(permissions)=permissions {emit(permissions)?;}
									}
									"THREAD_CREATE" | "THREAD_UPDATE" | "THREAD_DELETE" | "THREAD_LIST_SYNC" | "THREAD_MEMBERS_UPDATE" | "THREAD_MEMBER_UPDATE" => {
										let (event, info) = thread_events::decode_events(packet.t.as_deref().unwrap_or(""), packet.d.get().as_bytes(), owner_id)?;
										for event in event.into_iter().chain(info) { emit(event)?; }
									}
									"GUILD_STICKERS_UPDATE" => {
										let update: discord_protocol::stickers::GuildStickersUpdate = decode(packet.d.get().as_bytes()).map_err(|_| Failure::Protocol)?;
										emit(Event::GuildStickers { guild: update.guild_id, stickers: discord_protocol::stickers::guild_catalog(update.stickers.0, update.guild_id).map_err(|_| Failure::Protocol)? })?;
									}
									"GUILD_EMOJIS_UPDATE" => {
										let update: GuildEmojisUpdate = decode(packet.d.get().as_bytes()).map_err(|_| Failure::Protocol)?;
										emit(Event::GuildEmojis { guild: update.guild_id, emojis: update.emojis.0 })?;
									}
									"GUILD_CREATE" => {
										member_diagnostics.record("guild refresh received");
										let permissions=owner_id.map(|owner|permissions::guild(packet.d.get().as_bytes(),owner)).transpose().map_err(|_|Failure::ProtocolAt("Gateway guild refresh: invalid permission metadata"))?;
										let mut guild: GuildDto = decode_gateway(packet.d.get().as_bytes()).map_err(|_| Failure::ProtocolAt("Gateway guild refresh: unsupported guild payload"))?;
										if guild.channels.len() + calls.allowed.len() > MAX_NAV { return Err(Failure::Capacity); }
										if !known_guilds.contains(&guild.id) {
											if known_guilds.len() >= MAX_NAV { return Err(Failure::Capacity); }
											known_guilds.insert(guild.id);
											let name = guild.properties.as_ref().and_then(|p| match &p.name { model::Patch::Value(name) => Some(name), _ => None }).unwrap_or(&guild.name).chars().take(128).collect();
											let icon = guild.properties.as_ref().and_then(|p| match &p.icon { model::Patch::Value(icon) => Some(icon.clone()), _ => None }).or_else(|| guild.icon.clone()).filter(|h| model::valid_avatar_hash(h));
											let banner = guild.properties.as_ref().and_then(|p| match &p.banner { model::Patch::Value(banner) => Some(banner.clone()), _ => None }).or_else(|| guild.banner.clone()).filter(|h| model::valid_avatar_hash(h));
											emit(Event::GuildJoined(model::Guild { banner, default_message_notifications: guild.default_notification_level(), id: guild.id, name, icon, stickers: None, emojis: None, premium_tier: guild.resolved_premium_tier(), premium_subscription_count: guild.resolved_premium_subscription_count(), premium_progress_bar_enabled: guild.resolved_premium_progress_bar_enabled() }))?;
										}
									emit(Event::GuildChanged(model::GuildPatch { banner: model::Patch::Absent, id: guild.id, name: model::Patch::Absent, icon: model::Patch::Absent, default_message_notifications: guild.default_notification_patch(), premium_tier: guild.premium_tier_patch(), premium_subscription_count: guild.premium_subscription_count_patch(), premium_progress_bar_enabled: guild.premium_progress_bar_enabled_patch() }))?;

										if let Some(permissions)=permissions {emit(Event::Permissions(client_core::permissions::Event::Snapshot(permissions)))?;}
										if let Some(gate)=owner_id.and_then(|owner|onboarding::guild(packet.d.get().as_bytes(),owner)) {emit(Event::Onboarding(client_core::onboarding::Event::Gates { snapshot: false, gates: vec![gate] }))?;}
										if let Some(resources)=channel_events::resources(guild.channels.iter()) {emit(resources)?;}
										let hidden:std::collections::BTreeSet<_>=guild.channels.iter().filter(|c|c.is_obfuscated()).map(|c|c.id).collect();
										for mut channel in std::mem::take(&mut guild.channels) {
											channel.guild_id = Some(guild.id);
											let event=if matches!(channel.kind,10..=12) && channel.parent_id.is_some_and(|id|hidden.contains(&id)) {Event::Unavailable(channel.id)} else {channel_events::created(channel)};
											match &event {
												Event::ChannelCreated(channel)=>channel_events::admit_call(channel,&known_guilds,&mut calls),
												Event::Unavailable(id)=>calls.invalidate(*id),
												_=>{}
											}
											emit(event)?;
										}
										emit(calls.snapshot(&mut guild, false))?;
										let (stage_event, _) = calls.stage_snapshot(&mut guild);
										emit(stage_event)?;
										if let Some(stickers) = guild.stickers { emit(Event::GuildStickers { guild: guild.id, stickers: discord_protocol::stickers::guild_catalog(stickers.0, guild.id).map_err(|_| Failure::Protocol)? })?; }
										if let Some(emojis) = guild.emojis { emit(Event::GuildEmojis { guild: guild.id, emojis: emojis.0 })?; }
									}
									"GUILD_UPDATE" => {
										let owner=permissions::owner(packet.d.get().as_bytes()).map_err(|_|Failure::Protocol)?;
										emit(Event::GuildChanged(decode::<GuildPatchDto>(packet.d.get().as_bytes()).map_err(|_| Failure::Protocol)?.into_model()))?;
										if let Some((guild,owner))=owner {emit(Event::Permissions(client_core::permissions::Event::Owner {guild,owner}))?;}
										if let Some(gate)=owner_id.and_then(|owner|onboarding::guild(packet.d.get().as_bytes(),owner)) {emit(Event::Onboarding(client_core::onboarding::Event::Gates { snapshot: false, gates: vec![gate] }))?;}
									}
									"GUILD_MEMBER_UPDATE" => {
										if let Some(owner)=owner_id && let Some((guild,roles,timeout_until))=permissions::member(packet.d.get().as_bytes(),owner).map_err(|_|Failure::Protocol)? {
											emit(Event::Permissions(client_core::permissions::Event::Member {guild,roles,timeout_until}))?;
										}
										if let Some(gate)=owner_id.and_then(|owner|onboarding::member(packet.d.get().as_bytes(),owner)) {emit(Event::Onboarding(client_core::onboarding::Event::Gates { snapshot: false, gates: vec![gate] }))?;}
									}
									"GUILD_DELETE" => {
										let guild: GuildDto = decode(packet.d.get().as_bytes()).map_err(|_| Failure::Protocol)?;
										let removed: Vec<_> = calls.allowed.iter().filter_map(|(channel, id)| (*id == Some(guild.id)).then_some(*channel)).collect();
										for channel in removed { calls.invalidate(channel); emit(Event::Unavailable(channel))?; }
										emit(Event::GuildStickers { guild: guild.id, stickers: Vec::new() })?;
										emit(Event::GuildEmojis { guild: guild.id, emojis: Vec::new() })?;
										emit(Event::Permissions(client_core::permissions::Event::UnavailableGuild(guild.id)))?;
										if guild.unavailable != Some(true) {
											known_guilds.remove(&guild.id);
											emit(Event::GuildRemoved(guild.id))?;
										}
									}
									"GUILD_ROLE_CREATE" | "GUILD_ROLE_UPDATE" => {
										let (guild,role)=permissions::role(packet.d.get().as_bytes()).map_err(|_|Failure::Protocol)?;
										emit(Event::Permissions(client_core::permissions::Event::Role {guild,role}))?;
									}
									"GUILD_ROLE_DELETE" => {
										let (guild,id)=permissions::role_removed(packet.d.get().as_bytes()).map_err(|_|Failure::Protocol)?;
										emit(Event::Permissions(client_core::permissions::Event::RoleRemoved {guild,id}))?;
									}
									_ => gateway_diagnostics.record(ignored_dispatch_label(packet.t.as_deref())),
								},
								_ => {
									gateway_diagnostics.record("unsupported opcode; connection stopped");
									return Err(Failure::Protocol);
								},
							}
						}
						Some(Ok(Frame::Close(close))) => {
							let code = close.map_or(1006, |f| u16::from(f.code));
							site.set(Site::Close(code));
							state.close(code)?;
							report(Report { cause: Site::Close(code).cause(), dispatch: "", code: Some(code), ready: was_ready, recoveries: 0, action: Action::Reconnecting });
							break;
						}
						Some(Ok(Frame::Ping(data))) => { if !matches!(timeout(Duration::from_secs(5), socket.send(Frame::Pong(data))).await, Ok(Ok(()))) { break; } }
						Some(Ok(Frame::Pong(_))) => {},
						Some(Ok(Frame::Binary(_))) => return Err(Failure::Protocol),
						_ => break,
					}
				}
			}
		}
		if ready_at.is_none() && !skip_backoff {
			state.failed();
		}
		attempt = next_attempt(attempt, ready_at.map(|ready| ready.elapsed()));
	}
	site.set(Site::Connect);
	Err(Failure::Network)
}
fn notification_settings(
	entries: Vec<discord_protocol::notifications::Setting>,
	replace: bool,
) -> Event {
	Event::NotificationPreferences(notification_preferences(entries, replace))
}
fn notification_preferences(
	entries: Vec<discord_protocol::notifications::Setting>,
	replace: bool,
) -> client_core::notifications::Event {
	client_core::notifications::Event::Settings {
		entries: entries
			.into_iter()
			.map(discord_protocol::notifications::Setting::with_defaults)
			.map(|s| client_core::notifications::Setting {
				overrides_known: true,
				guild: s.guild_id,
				muted: s.muted,
				mute_until: s.mute_config.as_ref().and_then(|config| config.until()),
				level: s.message_notifications,
				suppress_everyone: s.suppress_everyone,
				suppress_roles: s.suppress_roles,
				hide_muted_channels: s.hide_muted_channels,
				channel_mute_until: s.channel_overrides.as_ref().map_or_else(Vec::new, |c| {
					c.0.iter()
						.filter_map(|c| {
							(c.muted == Some(true))
								.then(|| {
									c.mute_config
										.as_ref()
										.and_then(|m| m.until())
										.map(|until| (c.channel_id, until))
								})
								.flatten()
						})
						.collect()
				}),
				// An override with unknown flags makes the whole row read-only: every channel
				// stays listed and no complete-value write can clear its unknown bits.
				flags: s.flags.filter(|_| {
					s.channel_overrides
						.as_ref()
						.is_none_or(|c| c.0.iter().all(|c| c.flags.is_some()))
				}),
				channel_flags: s.channel_overrides.as_ref().map_or_else(Vec::new, |c| {
					c.0.iter()
						.filter_map(|c| c.flags.map(|flags| (c.channel_id, flags)))
						.collect()
				}),
				channels: s
					.channel_overrides
					.map_or_else(Vec::new, |c| c.0)
					.into_iter()
					.map(|c| (c.channel_id, c.muted, c.message_notifications))
					.collect(),
			})
			.collect(),
		replace,
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn notification_settings_forward_explicit_mention_suppression() {
		let setting = decode::<discord_protocol::notifications::Setting>(br#"{"guild_id":"1","muted":false,"message_notifications":1,"channel_overrides":[{"channel_id":"3","muted":true,"mute_config":{"end_time":"2020-01-01T00:00:00Z"}}],"suppress_everyone":false,"suppress_roles":true}"#).unwrap();
		let Event::NotificationPreferences(client_core::notifications::Event::Settings {
			entries,
			replace,
		}) = notification_settings(vec![setting], false)
		else {
			panic!()
		};
		assert!(!replace);
		assert_eq!(entries.len(), 1);
		assert_eq!(
			(entries[0].suppress_everyone, entries[0].suppress_roles),
			(Some(false), Some(true))
		);
		assert_eq!(entries[0].guild, Some(model::Id(1)));
		assert_eq!(
			entries[0].channel_mute_until,
			vec![(model::Id(3), 1577836800)]
		);
	}
	#[test]
	fn guild_mute_without_channel_overrides_and_full_defaults_are_retained() {
		let setting = decode::<discord_protocol::notifications::Setting>(
			br#"{"guild_id":"1","muted":true,"mute_config":{"end_time":"2020-01-01T00:00:00Z"}}"#,
		)
		.unwrap();
		let client_core::notifications::Event::Settings { entries, .. } =
			notification_preferences(vec![setting], false)
		else {
			panic!()
		};
		assert_eq!(entries[0].muted, Some(true));
		assert_eq!(entries[0].mute_until, Some(1577836800));
		assert_eq!(entries[0].level, Some(3));
		assert_eq!(entries[0].suppress_roles, Some(false));
		assert!(entries[0].channels.is_empty());
	}

	#[test]
	fn full_channel_overrides_default_omissions_but_keep_null_unknown() {
		let setting = decode::<discord_protocol::notifications::Setting>(br#"{"guild_id":"1","message_notifications":1,"channel_overrides":[{"channel_id":"3","message_notifications":0},{"channel_id":"4","muted":null,"message_notifications":0}]}"#).unwrap();
		let client_core::notifications::Event::Settings { entries, .. } =
			notification_preferences(vec![setting], false)
		else {
			panic!()
		};
		assert_eq!(
			entries[0].channels,
			vec![
				(model::Id(3), Some(false), Some(0)),
				(model::Id(4), None, Some(0))
			]
		);
		assert_eq!(entries[0].flags, Some(0));
		// Unknown override flags make the channel list read-only rather than reading as 0.
		let setting = decode::<discord_protocol::notifications::Setting>(br#"{"guild_id":"1","flags":16384,"channel_overrides":[{"channel_id":"3","flags":4096},{"channel_id":"4","flags":null}]}"#).unwrap();
		let client_core::notifications::Event::Settings { entries, .. } =
			notification_preferences(vec![setting], false)
		else {
			panic!()
		};
		assert_eq!(entries[0].flags, None);
	}

	use serde_json::{Value, json};
	use tokio::net::{TcpListener, TcpStream};
	use tokio_tungstenite::{
		WebSocketStream, accept_async,
		tungstenite::protocol::{CloseFrame, frame::coding::CloseCode},
	};

	pub(super) async fn packet(socket: &mut WebSocketStream<TcpStream>) -> Value {
		let frame = timeout(Duration::from_secs(5), socket.next())
			.await
			.unwrap()
			.unwrap()
			.unwrap();
		let Frame::Text(text) = frame else {
			panic!("expected synthetic JSON frame")
		};
		serde_json::from_str(&text).unwrap()
	}
	pub(super) async fn send(socket: &mut WebSocketStream<TcpStream>, value: Value) {
		socket
			.send(Frame::Text(value.to_string().into()))
			.await
			.unwrap();
	}
	pub(super) async fn acknowledge(socket: &mut WebSocketStream<TcpStream>, sequence: u64) {
		send(socket, json!({"op":1,"d":null})).await;
		// A timer heartbeat may already be queued before the preceding dispatch is read.
		for _ in 0..4 {
			let heartbeat = packet(socket).await;
			assert_eq!(heartbeat["op"], 40);
			send(socket, json!({"op":11,"d":null})).await;
			if heartbeat["d"]["seq"] == sequence {
				return;
			}
		}
		panic!("dispatch sequence was not reflected in heartbeat");
	}
	pub(super) fn ready(sequence: u64, session: &str) -> Value {
		json!({"op":0,"t":"READY","s":sequence,"d":{
			"user":{"id":"1","username":"synthetic"}, "session_id":session,
			"resume_gateway_url":"wss://gateway.discord.gg/", "guilds":[], "private_channels":[]
		}})
	}

	#[tokio::test]
	async fn late_recovery_preserves_ready_and_resumed_sockets() {
		timeout(Duration::from_secs(10), async {
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let endpoint = format!("ws://{}/", listener.local_addr().unwrap());
			let reconnect = Notify::new();
			let events = std::sync::Mutex::new(Vec::new());
			let (client_finished, terminal_observed) = tokio::sync::oneshot::channel();
			let server = async {
				let (stream, _) = listener.accept().await.unwrap();
				let mut socket = accept_async(stream).await.unwrap();
				send(
					&mut socket,
					json!({"op":10,"d":{"heartbeat_interval":1000}}),
				)
				.await;
				assert_eq!(packet(&mut socket).await["op"], 2);
				send(&mut socket, ready(41, "synthetic-recovery-session")).await;
				acknowledge(&mut socket, 41).await;
				// The READY callback queues recovery while the UI would still be disconnected.
				// Keep the established socket alive while that notification is consumed.
				assert!(
					timeout(Duration::from_millis(100), listener.accept())
						.await
						.is_err()
				);
				acknowledge(&mut socket, 41).await;
				send(&mut socket, json!({"op":7,"d":null})).await;
				// Disconnected queues another recovery request. It must still skip the >=2s backoff.
				let (stream, _) = timeout(Duration::from_millis(1500), listener.accept())
					.await
					.unwrap()
					.unwrap();
				drop(socket);
				let mut socket = accept_async(stream).await.unwrap();
				send(
					&mut socket,
					json!({"op":10,"d":{"heartbeat_interval":1000}}),
				)
				.await;
				let handshake = packet(&mut socket).await;
				assert_eq!(handshake["op"], 6);
				assert_eq!(handshake["d"]["session_id"], "synthetic-recovery-session");
				assert_eq!(handshake["d"]["seq"], 41);
				send(&mut socket, json!({"op":0,"t":"RESUMED","s":42,"d":{}})).await;
				acknowledge(&mut socket, 42).await;
				// A late send/Refresh pulse after RESUMED must also preserve the healthy socket.
				assert!(
					timeout(Duration::from_millis(100), listener.accept())
						.await
						.is_err()
				);
				acknowledge(&mut socket, 42).await;
				socket
					.send(Frame::Close(Some(CloseFrame {
						code: CloseCode::from(4004),
						reason: "synthetic expiration".into(),
					})))
					.await
					.unwrap();
				// Retain TCP until the terminal close is consumed, even if a heartbeat races it.
				terminal_observed.await.unwrap();
			};
			let client = async {
				let result = run_recoverable(
					Arc::new(
						SessionSecret::from_owner_input("synthetic-owner-session".into()).unwrap(),
					),
					"wss://gateway.discord.gg/".into(),
					watch::channel(None).1,
					mpsc::channel(1).1,
					None,
					Some(&reconnect),
					&|_| {},
					|event| {
						let label = match event {
							Event::Startup(_) => "ready",
							Event::Disconnected => "disconnected",
							Event::Resumed => "resumed",
							_ => return Ok(()),
						};
						let mut events = events.lock().unwrap();
						assert!(events.len() < 4, "recovery must not cycle a healthy socket");
						events.push(label);
						reconnect.notify_one();
						Ok(())
					},
					Some((&endpoint, &endpoint)),
				)
				.await;
				let _ = client_finished.send(());
				result
			};
			let ((), result) = tokio::join!(server, client);
			assert_eq!(result, Err(Failure::Expired));
			assert_eq!(
				events.into_inner().unwrap(),
				vec!["ready", "disconnected", "resumed"]
			);
		})
		.await
		.unwrap();
	}

	#[test]
	fn reaction_dispatch_preserves_burst_and_falls_back_for_unsafe_details() {
		use client_core::reactions::Event as ReactionEvent;
		let wire = json!({"channel_id":"2","message_id":"3","user_id":"4","emoji":{"id":"5","name":null},"type":1,"burst":true});
		for (name, adding) in [
			("MESSAGE_REACTION_ADD", true),
			("MESSAGE_REACTION_REMOVE", false),
		] {
			let event = reaction_event(name, &serde_json::to_vec(&wire).unwrap(), true).unwrap();
			assert!(matches!(event, ReactionEvent::Delta {
				channel: Id(2), message: Id(3), user: Id(4), emoji, add, burst: true,
			} if add == adding && emoji.id == Some(Id(5)) && emoji.name.is_none()));
		}
		for fields in [
			json!({"type":2}),
			json!({"type":0}),
			json!({"user_id":null}),
			json!({"emoji":{"id":null,"name":"x".repeat(129)}}),
		] {
			let mut value = wire.clone();
			value
				.as_object_mut()
				.unwrap()
				.extend(fields.as_object().unwrap().clone());
			assert!(matches!(
				reaction_event(
					"MESSAGE_REACTION_ADD",
					&serde_json::to_vec(&value).unwrap(),
					true
				)
				.unwrap(),
				ReactionEvent::Changed {
					channel: Id(2),
					message: Id(3)
				}
			));
		}
		for name in [
			"MESSAGE_REACTION_ADD",
			"MESSAGE_REACTION_REMOVE",
			"MESSAGE_REACTION_REMOVE_ALL",
			"MESSAGE_REACTION_REMOVE_EMOJI",
		] {
			assert!(matches!(
				reaction_event(name, &serde_json::to_vec(&wire).unwrap(), false).unwrap(),
				ReactionEvent::Changed {
					channel: Id(2),
					message: Id(3)
				}
			));
		}
		assert!(matches!(
			reaction_event(
				"MESSAGE_REACTION_REMOVE_EMOJI",
				br#"{"channel_id":"2","message_id":"3"}"#,
				true
			)
			.unwrap(),
			ReactionEvent::Changed {
				channel: Id(2),
				message: Id(3)
			}
		));
		assert!(matches!(
			reaction_event(
				"MESSAGE_REACTION_ADD",
				br#"{"channel_id":"0","message_id":"3"}"#,
				true
			),
			Err(Failure::Protocol)
		));
		// A debounced batch is one normal add per user and emoji.
		let batch = json!({"channel_id":"2","message_id":"3","reactions":[
			{"users":["4","6"],"emoji":{"id":null,"name":"x"}},
			{"users":["4"],"emoji":{"id":"5","name":null}},
		]});
		let added: Vec<_> = reaction_batch(&serde_json::to_vec(&batch).unwrap(), true)
			.unwrap()
			.into_iter()
			.map(|event| match event {
				ReactionEvent::Delta {
					channel: Id(2),
					message: Id(3),
					user,
					emoji,
					add: true,
					burst: false,
				} => (user.0, emoji.id.map(|id| id.0)),
				_ => panic!("a batch only adds normal reactions"),
			})
			.collect();
		assert_eq!(added, [(4, None), (6, None), (4, Some(5))]);
		// Anything oversized, malformed or replayable only invalidates the message.
		let mut crowded = batch.clone();
		crowded["reactions"][0]["users"] = (1..=257).map(|id| json!(id.to_string())).collect();
		let mut invalid = batch.clone();
		invalid["reactions"][1]["emoji"] = json!({"id":null,"name":null});
		for (wire, sequenced) in [(&crowded, true), (&invalid, true), (&batch, false)] {
			assert!(matches!(
				reaction_batch(&serde_json::to_vec(wire).unwrap(), sequenced)
					.unwrap()
					.as_slice(),
				[ReactionEvent::Changed {
					channel: Id(2),
					message: Id(3)
				}]
			));
		}
	}

	/// The order the desktop client was recorded in: use that began is reported at once, a
	/// spell of use between two heartbeats is still reported by the next one, then dropped.
	#[test]
	fn qos_reports_use_once_it_began_and_until_one_heartbeat_has_carried_it() {
		let report = |packet: String| {
			let value: Value = serde_json::from_str(&packet).unwrap();
			assert_eq!(value["op"], 40);
			(value["d"]["seq"].clone(), value["d"]["qos"].clone())
		};
		let mut qos = Qos::default();
		assert!(!qos.observe((false, false)));
		assert_eq!(
			report(qos.heartbeat(None)),
			(json!(null), json!({"active":false,"ver":31,"reasons":[]}))
		);
		assert!(qos.observe((true, false)), "use began: report now");
		assert!(!qos.observe((true, true)), "already in use");
		assert!(!qos.observe((false, false)));
		assert_eq!(
			report(qos.heartbeat(Some(7))),
			(
				json!(7),
				json!({"active":true,"ver":31,"reasons":["foregrounded","rtc_connected"]})
			)
		);
		assert_eq!(report(qos.heartbeat(Some(8))).1["active"], false);
		assert!(qos.observe((false, true)));
		assert_eq!(
			report(qos.heartbeat(Some(9))).1["reasons"],
			json!(["rtc_connected"])
		);
	}

	#[tokio::test]
	async fn outgoing_activity_waits_for_ready_coalesces_clears_and_resumes() {
		{
			timeout(Duration::from_secs(25), async {
	            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	            let endpoint = format!("ws://{}/", listener.local_addr().unwrap());
	            let game = |name: &str| discord_protocol::rpc::ActivityFields::default().into_activity(Id(42), name.into()).unwrap();
	            let (activity, receiver) = watch::channel(vec![game("osu!")]);
				let (own_presence, presence_receiver) = watch::channel(model::OwnPresence {
					status: model::PresenceStatus::DoNotDisturb, custom_status: "Synthetic focus".into(), expires_at_ms: None, status_expires_at_ms: None,
				});
	            let (observations, mut observed) = watch::channel(ActivityObservation::Unconfirmed);
	            let (finished, done) = tokio::sync::oneshot::channel();
	            let server = async {
	                let mut previous = None;
	                for connection in 0..2 {
	                    let (stream, _) = listener.accept().await.unwrap();
	                    let mut socket = accept_async(stream).await.unwrap();
	                    send(&mut socket, json!({"op":10,"d":{"heartbeat_interval":1000}})).await;
	                    let handshake = packet(&mut socket).await;
	                    assert_eq!(handshake["op"], if connection == 0 { 2 } else { 6 });
	                    if connection == 0 {
	                        assert_eq!(handshake["d"]["presence"]["activities"], json!([]));
							assert_eq!(handshake["d"]["presence"]["status"], "dnd");
	                    } else {
	                        observed.wait_for(|value| *value == ActivityObservation::Unconfirmed).await.unwrap();
	                    }
	                    // Before READY/RESUMED only heartbeats are allowed.
	                    let gate = Instant::now() + Duration::from_millis(100);
	                    while let Ok(value) = tokio::time::timeout_at(gate, packet(&mut socket)).await {
	                        assert_eq!(value["op"], 40);
	                        send(&mut socket, json!({"op":11,"d":null})).await;
	                    }
	                    send(&mut socket, if connection == 0 {
	                        ready(1, "synthetic-own-activity")
	                    } else { json!({"op":0,"t":"RESUMED","s":2,"d":{}}) }).await;
	                    let expected = if connection == 0 { vec![Some("osu!"), Some("Minecraft")] } else { vec![Some("Minecraft"), None] };
	                    for name in expected {
	                        let value = loop {
	                            let value = packet(&mut socket).await;
	                            if value["op"] == 40 {
	                                send(&mut socket, json!({"op":11,"d":null})).await;
	                            } else { break value; }
	                        };
	                        assert_eq!(value["op"], 3);
							let mut activities = name.map_or_else(Vec::new, |name| vec![json!({"name":name,"type":0,"application_id":"42"})]);
							activities.push(json!({"name":"Custom Status","type":4,"state":if name == Some("osu!") { "Synthetic focus" } else { "On a break" }}));
	                        assert_eq!(value["d"], json!({"since":null,"status":"dnd","afk":false,"activities":activities}));
	                        let now = Instant::now();
	                        // Receipt times include scheduling delay before the previous read,
	                        // which can only shorten the observed gap below the 5 s client pacing.
	                        if let Some(previous) = previous {
	                            assert!(now.duration_since(previous) >= Duration::from_millis(4500));
	                        }
	                        previous = Some(now);
	                        match name {
	                            Some("osu!") => {
	                                for (public, hidden, expected) in [
	                                    (true, false, ActivityObservation::ServerListed),
	                                    (false, true, ActivityObservation::ServerHidden),
	                                    (false, false, ActivityObservation::ServerMissing),
	                                ] {
	                                    let game = json!({"type":0,"application_id":"42"});
	                                    send(&mut socket, json!({"op":0,"t":"SESSIONS_REPLACE","s":2,"d":[{
	                                        "session_id":"all","status":"online",
	                                        "activities":if public {json!([game])} else {json!([])},
	                                        "hidden_activities":if hidden {json!([game])} else {json!([])}
	                                    }]})).await;
	                                    observed.wait_for(|value| *value == expected).await.unwrap();
	                                }
	                                activity.send(vec![game("Skipped intermediate")]).unwrap();
									own_presence.send_replace(model::OwnPresence {status:model::PresenceStatus::DoNotDisturb,custom_status:"On a break".into(),expires_at_ms:None,status_expires_at_ms:None});
	                                activity.send(vec![game("Minecraft")]).unwrap();
	                                observed.wait_for(|value| *value == ActivityObservation::Unconfirmed).await.unwrap();
	                            }
	                            Some(_) if connection == 1 => activity.send(Vec::new()).unwrap(),
	                            Some(_) => {
	                                send(&mut socket, json!({"op":0,"t":"SESSIONS_REPLACE","s":3,"d":[{
	                                    "session_id":"all","status":"online","activities":[{"type":0,"application_id":"42"}]
	                                }]})).await;
	                                observed.wait_for(|value| *value == ActivityObservation::ServerListed).await.unwrap();
	                            }
	                            None => {}
	                        }
	                    }
	                    if connection == 0 {
	                        send(&mut socket, json!({"op":7,"d":null})).await;
	                    } else {
	                        socket.send(Frame::Close(Some(CloseFrame {
	                            code: CloseCode::from(4004), reason: "synthetic stop".into()
	                        }))).await.unwrap();
	                        done.await.unwrap();
	                        break;
	                    }
	                }
	            };
	            let client = async {
	                let result = run_inner(
	                    Arc::new(SessionSecret::from_owner_input("synthetic-owner-session".into()).unwrap()),
	                    "wss://gateway.discord.gg/".into(), watch::channel(None).1,
	                    mpsc::channel(1).1, Some(ActivityInput { spotify: watch::channel(None).1, member_queries: watch::channel(Default::default()).1, receiver, own_presence: presence_receiver, afk: watch::channel(false).1, observe: &|value| { observations.send_replace(value); Ok(()) } }), |_| Ok(()), Some(&endpoint),
	                ).await;
	                finished.send(()).unwrap();
	                result
	            };
	            let ((), result) = tokio::join!(server, client);
	            assert_eq!(result, Err(Failure::Expired));
	        }).await.expect("synthetic activity lifecycle timed out");
		}
		{
			timeout(Duration::from_secs(10), async {
	            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	            let endpoint = format!("ws://{}/", listener.local_addr().unwrap());
	            let (delivered, observed) = tokio::sync::oneshot::channel();
	            let delivered = std::sync::Mutex::new(Some(delivered));
	            let server = async {
	                let (stream, _) = listener.accept().await.unwrap();
	                let mut socket = accept_async(stream).await.unwrap();
	                send(&mut socket, json!({"op":10,"d":{"heartbeat_interval":1000}})).await;
	                let identify = packet(&mut socket).await;
	                assert_eq!(identify["op"], 2);
	                let mut initial = ready(1, "synthetic-legacy-presence");
	                initial["d"]["private_channels"] = json!([{"id":"2","type":1,"recipients":[{"id":"3","username":"Synthetic player"}]}]);
	                initial["d"]["presences"] = json!([{"user":{"id":"3"},"status":"online","activities":[{"type":0,"name":"Genshin Impact"}]}]);
	                initial["d"]["relationships"] = json!([{"id":"4","type":1,"user":{"id":"4","username":"Synthetic friend"}}]);
	                initial["d"]["presences"].as_array_mut().unwrap().push(json!({"user":{"id":"4"},"status":"idle","activities":[]}));
	                send(&mut socket, initial).await;
	                // No PRESENCE_UPDATE is sent: an unchanged running game must appear at startup.
	                observed.await.unwrap();
	            };
	            let state = std::sync::Mutex::new(client_core::State::default());
	            let client = run_inner(
	                Arc::new(SessionSecret::from_owner_input("synthetic-owner-session".into()).unwrap()),
	                "wss://gateway.discord.gg/".into(),
	                watch::channel(None).1,
	                mpsc::channel(1).1,
	                None,
	                |event| {
	                    let presence = matches!(event, Event::DirectPresence(_));
	                    let mut state = state.lock().unwrap();
	                    let generation = state.generation;
	                    state.apply(client_core::Envelope { generation, event });
	                    if presence {
	                        let activity = &state.presence_for(Id(3)).unwrap().activities[0];
	                        assert_eq!(activity.summary(), "Playing Genshin Impact");
	                        assert_eq!(state.presence_for(Id(4)).unwrap().status.as_deref(), Some("idle"));
	                        delivered.lock().unwrap().take().unwrap().send(()).unwrap();
	                        return Err(Failure::Expired); // Stop the synthetic connection after delivery.
	                    }
	                    Ok(())
	                },
	                Some(&endpoint),
	            );
	            let ((), result) = tokio::join!(server, client);
	            assert_eq!(result, Err(Failure::Expired));
	        }).await.expect("legacy READY presence was not delivered");
		}
	}

	#[tokio::test]
	async fn local_ignored_dispatches_and_typing_keep_delivering_messages() {
		timeout(Duration::from_secs(10), async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let endpoint = format!("ws://{}/", listener.local_addr().unwrap());
            let (client_finished, terminal_observed) = tokio::sync::oneshot::channel();
            let server = async {
                let (stream, _) = listener.accept().await.unwrap();
                let mut socket = accept_async(stream).await.unwrap();
                send(&mut socket, json!({"op":10,"d":{"heartbeat_interval":1000}})).await;
                assert_eq!(packet(&mut socket).await["op"], 2);
                send(&mut socket, ready(1, "synthetic-typing-session")).await;
                for (sequence, name) in [(2, Some("SYNTHETIC_PRIVATE_EVENT_NAME")), (3, None), (4, Some("")), (5, Some("AUTH_SESSION_CHANGE"))] {
                    send(&mut socket, json!({"op":0,"t":name,"s":sequence,"d":{
                        "token":"SYNTHETIC_PRIVATE_PAYLOAD", "permissions":"8", "content":"not a message"
                    }})).await;
                }
                for (sequence, data) in [
                    (6, json!({"channel_id":"2","user_id":"3","timestamp":1700000000,"member":{"user":{"username":"discarded"}}})),
                    (7, json!({"channel_id":"2","user_id":"3","timestamp":"invalid"})),
                    (8, json!({"channel_id":"2","user_id":"3","timestamp":1700000000,"member":{"padding":"x".repeat(discord_protocol::typing::MAX_WIRE)}})),
                ] {
                    send(&mut socket, json!({"op":0,"t":"TYPING_START","s":sequence,"d":data})).await;
                }
                send(&mut socket, json!({"op":0,"t":"MESSAGE_CREATE","s":9,"d":{"id":"4","channel_id":"2","author":{"id":"3","username":"Synthetic"},"content":"Message after invalid typing"}})).await;
                acknowledge(&mut socket, 9).await;
                // Exercise a heartbeat reply racing the terminal close.
                send(&mut socket, json!({"op":1,"d":null})).await;
                socket.send(Frame::Close(Some(CloseFrame {
                    code: CloseCode::from(4004), reason: "synthetic stop".into(),
                }))).await.unwrap();
                // Keep TCP alive: unread heartbeat bytes on drop can reset it and lose Close.
                terminal_observed.await.unwrap();
            };
            let observed = std::sync::Mutex::new(Vec::new());
            let client = run_inner(
                Arc::new(SessionSecret::from_owner_input("SYNTHETIC_TYPING_SESSION".into()).unwrap()),
                "wss://gateway.discord.gg/".into(), watch::channel(None).1,
                mpsc::channel(1).1,
                None,
                |event| {
                    match event {
                        Event::Typing(signal) => observed.lock().unwrap().push((signal.channel, signal.user, signal.timestamp)),
                        Event::Message(message) => {
                            assert_eq!(message.content, "Message after invalid typing");
                            observed.lock().unwrap().push((message.channel, message.author.id, 0));
                        }
                        _ => {}
                    }
                    Ok(())
                }, Some(&endpoint),
            );
            let client = async {
                let result = client.await;
                let _ = client_finished.send(());
                result
            };
            let ((), result) = tokio::join!(server, client);
            assert_eq!(result, Err(Failure::Expired));
            assert_eq!(observed.into_inner().unwrap(), vec![(Id(2), Id(3), 1700000000), (Id(2), Id(3), 0)]);
        }).await.unwrap();
	}

	#[tokio::test]
	async fn local_category_create_move_permission_update_and_delete() {
		timeout(Duration::from_secs(10),async {
            let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();
            let endpoint=format!("ws://{}/",listener.local_addr().unwrap());
            let (client_finished, terminal_observed)=tokio::sync::oneshot::channel();
            let server=async {
                let (stream,_)=listener.accept().await.unwrap();
                let mut socket=accept_async(stream).await.unwrap();
                send(&mut socket,json!({"op":10,"d":{"heartbeat_interval":1000}})).await;
                assert_eq!(packet(&mut socket).await["op"],2);
                let mut initial=ready(1,"synthetic-session");
                initial["d"]["read_state"]=json!([]);
                initial["d"]["guilds"]=json!([{"id":"2","name":"Synthetic guild","properties":{"owner_id":"9"},"roles":[{"id":"2","permissions":"68608"}],"threads":[{"id":"5","parent_id":"4","type":11,"name":"Initial thread"}]}]);
                initial["d"]["merged_members"]=json!([[{"user_id":"1","roles":[]}]]);
                send(&mut socket,initial).await;
                for (sequence,name,data) in [
                    (2,"CHANNEL_CREATE",json!({"id":"3","guild_id":"2","type":4,"name":"Synthetic category","position":0})),
                    (3,"CHANNEL_CREATE",json!({"id":"4","guild_id":"2","type":0,"name":"Synthetic channel","parent_id":"3","position":1})),
                    (4,"CHANNEL_UPDATE",json!({"id":"4","parent_id":null,"position":0})),
                    (5,"CHANNEL_UPDATE",json!({"id":"4","permission_overwrites":[]})),
                    (6,"CHANNEL_DELETE",json!({"id":"3","guild_id":"2","type":4})),
                    (7,"MESSAGE_REACTION_ADD",json!({"channel_id":"4","message_id":"9","user_id":"1","emoji":{"id":null,"name":"x"}})),
                    (7,"MESSAGE_REACTION_ADD",json!({"channel_id":"4","message_id":"9","user_id":"1","emoji":{"id":null,"name":"x"}})),
                    (8,"MESSAGE_REACTION_REMOVE",json!({"channel_id":"4","message_id":"9","user_id":"1","emoji":{"id":null,"name":"x"}})),
                    (9,"MESSAGE_REACTION_REMOVE_ALL",json!({"channel_id":"4","message_id":"9"})),
                    (10,"MESSAGE_REACTION_REMOVE_EMOJI",json!({"channel_id":"4","message_id":"9","emoji":{"id":null,"name":"x"}})),
                    (11,"MESSAGE_ACK",json!({"channel_id":"4","message_id":"8","version":2})),
                    (12,"PASSIVE_UPDATE_V2",json!({"updated_channels":[{"id":"4","last_message_id":"9"}]})),
                    (13,"THREAD_CREATE",json!({"id":"6","guild_id":"2","parent_id":"4","type":12,"name":"Private thread"})),
                    (14,"THREAD_UPDATE",json!({"id":"6","guild_id":"2","name":"Renamed thread"})),
                    (15,"THREAD_LIST_SYNC",json!({"guild_id":"2","channel_ids":["4"],"threads":[{"id":"6","parent_id":"4","type":12,"name":"Synced thread"}]})),
                    (16,"THREAD_MEMBERS_UPDATE",json!({"id":"6","guild_id":"2","removed_member_ids":["99"]})),
                    (17,"THREAD_MEMBERS_UPDATE",json!({"id":"6","guild_id":"2","removed_member_ids":["1"]})),
                    (18,"THREAD_CREATE",json!({"id":"7","guild_id":"2","parent_id":"4","type":11,"name":"Archive me"})),
                    (19,"THREAD_UPDATE",json!({"id":"7","guild_id":"2","thread_metadata":{"archived":true}})),
                    (20,"THREAD_CREATE",json!({"id":"8","guild_id":"2","parent_id":"4","type":10,"name":"Delete me"})),
                    (21,"THREAD_DELETE",json!({"id":"8","guild_id":"2","parent_id":"4","type":10})),
                    (22,"GUILD_CREATE",json!({"id":"2","emojis":[{"id":"20","name":"wave","roles":[],"available":true}]})),
                    (23,"GUILD_EMOJIS_UPDATE",json!({"guild_id":"2","emojis":[{"id":"21","name":"party","animated":true,"roles":[],"available":true}]})),
                    (24,"GUILD_ROLE_CREATE",json!({"guild_id":"2","role":{"id":"30","permissions":"32768"}})),
                    (25,"GUILD_ROLE_UPDATE",json!({"guild_id":"2","role":{"id":"30","permissions":"0"}})),
                    (26,"GUILD_MEMBER_UPDATE",json!({"guild_id":"2","user":{"id":"1"},"roles":["30"],"communication_disabled_until":null})),
                    (27,"GUILD_MEMBER_UPDATE",json!({"guild_id":"2","user":{"id":"8"},"roles":["30"]})),
                    (28,"GUILD_ROLE_DELETE",json!({"guild_id":"2","role_id":"30"})),
                    (29,"GUILD_UPDATE",json!({"id":"2","owner_id":"7"})),
                    (30,"PASSIVE_UPDATE_V2",json!({"guild_id":"2","updated_members":[{"user":{"id":"1","username":"Synthetic"},"roles":[],"communication_disabled_until":null}]})),
                    (31,"READY_SUPPLEMENTAL",json!({"guilds":[{"id":"2"}],"merged_members":[[{"user_id":"1","roles":[]}]]})),
                    (32,"GUILD_DELETE",json!({"id":"2","unavailable":true})),
                    (33,"GUILD_CREATE",json!({"id":"2","owner_id":"7","roles":[{"id":"2","permissions":"68608"}],"members":[{"user":{"id":"1","username":"Synthetic"},"roles":[]}],"channels":[{"id":"4","type":0,"name":"Synthetic channel","position":0,"parent_id":null,"last_message_id":"9","permission_overwrites":[]}]})),
                ] {send(&mut socket,json!({"op":0,"t":name,"s":sequence,"d":data})).await;}
                // A stale replay must neither change counts nor regress the heartbeat cursor.
                send(&mut socket,json!({"op":0,"t":"MESSAGE_REACTION_ADD","s":7,"d":{"channel_id":"4","message_id":"9","user_id":"1","emoji":{"id":null,"name":"x"}}})).await;
                acknowledge(&mut socket,33).await;
                // Force a heartbeat reply to race the following terminal close.
                send(&mut socket,json!({"op":1,"d":null})).await;
                socket.send(Frame::Close(Some(CloseFrame {code:CloseCode::from(4004),reason:"synthetic expiration".into()}))).await.unwrap();
                // Do not drop TCP with an unread timer heartbeat: that can reset the socket
                // and discard the close frame, correctly making the client try to resume.
                terminal_observed.await.unwrap();
            };
            let state=std::sync::Mutex::new(client_core::State::default());
            let permission_changes=std::sync::atomic::AtomicUsize::new(0);
            let reaction_changes=std::sync::atomic::AtomicUsize::new(0);
            let thread_events=std::sync::atomic::AtomicUsize::new(0);
            let emoji_changes=std::sync::atomic::AtomicUsize::new(0);
            let client=run_inner(
                Arc::new(SessionSecret::from_owner_input("synthetic-owner-session".into()).unwrap()),
                "wss://gateway.discord.gg/".into(),watch::channel(None).1,mpsc::channel(1).1,None,
                |event| {
					if let Event::Startup(startup) = &event {
						let (channels, permissions) = (&startup.channels, startup.permission_state());
                        assert!(channels.iter().any(|c| c.id == Id(5) && c.guild == Some(Id(2))));
                        assert_eq!(permissions.guilds[&Id(2)].owner,Some(Id(9)));
                        assert_eq!(permissions.guilds[&Id(2)].member.as_ref().unwrap().roles,Vec::<Id>::new());
						let client_core::read_state::Event::Snapshot {entries,version,partial} = &startup.read_state else { panic!("startup read snapshot missing") };
                        assert!(entries.as_ref().is_some_and(Vec::is_empty));
                        assert_eq!(*version,None);
                        assert!(!partial);
                    }
                    if matches!(event,Event::Permissions(_)) {permission_changes.fetch_add(1,std::sync::atomic::Ordering::Relaxed);}
                    if let Event::Permissions(client_core::permissions::Event::Channel {channel,guild,overwrites})=&event {
                        assert_eq!((*channel,*guild),(Id(4),None));
                        assert_eq!(*overwrites,model::Patch::Value(Vec::new()));
                    }
                    if let Event::Reactions(reaction)=&event {
                        let change=reaction_changes.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
                        match reaction {
                            client_core::reactions::Event::Delta{channel,message,user,emoji,add,burst} => {
                                assert!(change < 2);
                                assert_eq!((*channel,*message,*user),(Id(4),Id(9),Id(1)));
                                assert_eq!(*add,change==0);
                                assert!(!burst);
                                assert_eq!(emoji.name.as_deref(),Some("x"));
                                assert_eq!(emoji.id,None);
                            }
                            client_core::reactions::Event::Cleared{channel,message,emoji} => {
                                assert!((2..4).contains(&change));
                                assert_eq!((*channel,*message),(Id(4),Id(9)));
                                assert_eq!(emoji.as_ref().and_then(|emoji|emoji.name.as_deref()),if change==2 {None}else{Some("x")});
                                assert!(emoji.as_ref().is_none_or(|emoji|emoji.id.is_none()));
                            }
                            _ => panic!("valid sequenced reactions must keep their typed change"),
                        }
                    }
                    if let Event::GuildEmojis {guild,emojis}=&event {
                        assert_eq!(*guild,Id(2));
                        let change=emoji_changes.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
                        match change {
                            0 => assert_eq!(emojis[0].markup(),"<:wave:20>"),
                            1 => assert_eq!(emojis[0].markup(),"<a:party:21>"),
                            2 => assert!(emojis.is_empty()),
                            _ => panic!("unexpected emoji update"),
                        }
                    }
                    let mut state=state.lock().unwrap();
                    let thread_change=matches!(&event, Event::ThreadChanged{..}|Event::ThreadsSync{..}|Event::ThreadRemoved{..})
                        || matches!(&event,Event::ChannelCreated(c) if matches!(c.kind,10..=12));
                    let sync=matches!(&event,Event::ThreadsSync{..});
                    let unavailable=matches!(&event,Event::Permissions(client_core::permissions::Event::UnavailableGuild(Id(2))));
                    let generation=state.generation;
                    state.apply(client_core::Envelope {generation,event});
                    if unavailable {
                        assert!(!state.can_view(Id(4)));
                        assert_eq!(state.read_marker(Id(4)),None);
                    }
                    if thread_change {thread_events.fetch_add(1,std::sync::atomic::Ordering::Relaxed);}
                    if sync {
                        assert!(!state.channels.iter().any(|c|c.id==Id(5)));
                        assert_eq!(state.channels.iter().find(|c|c.id==Id(6)).unwrap().name,"Synced thread");
                    }
                    Ok(())
                },Some(&endpoint)
            );
            let client=async {
                let result=client.await;
                let _=client_finished.send(());
                result
            };
            let (result,())=tokio::join!(client,server);
            assert_eq!(result,Err(Failure::Expired));
            let state=state.into_inner().unwrap();
            assert_eq!(state.channels.len(),1);
            assert_eq!(state.channels[0].id,Id(4));
            assert_eq!(state.channels[0].parent_id,None);
            assert_eq!(state.channels[0].position,0);
            assert_eq!(state.channels[0].name,"Synthetic channel");
            assert_eq!(state.read_marker(Id(4)),Some(Some(Id(8))));
            assert_eq!(state.unread(Id(4)),Some(true));
            assert_eq!(permission_changes.load(std::sync::atomic::Ordering::Relaxed),11);
            assert_eq!(emoji_changes.load(std::sync::atomic::Ordering::Relaxed),3);
            assert!(state.guilds[0].emojis.as_ref().unwrap().is_empty());
            assert_eq!(reaction_changes.load(std::sync::atomic::Ordering::Relaxed),4);
            assert_eq!(thread_events.load(std::sync::atomic::Ordering::Relaxed),8);
        }).await.unwrap();
	}

	#[tokio::test]
	async fn guild_delete_without_unavailable_removes_guild_and_channels() {
		timeout(Duration::from_secs(15), async {
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let endpoint = format!("ws://{}/", listener.local_addr().unwrap());
			let (client_finished, terminal_observed) = tokio::sync::oneshot::channel();
			let server = async {
				let (stream, _) = listener.accept().await.unwrap();
				let mut socket = accept_async(stream).await.unwrap();
				send(
					&mut socket,
					json!({"op":10,"d":{"heartbeat_interval":60000}}),
				)
				.await;
				assert_eq!(packet(&mut socket).await["op"], 2);
				let mut initial = ready(1, "synthetic-session");
				initial["d"]["guilds"] = json!([{
					"id": "2",
					"name": "Temp guild",
					"roles": [{"id": "2", "permissions": "68608"}],
					"channels": [{
						"id": "4",
						"type": 0,
						"name": "general",
						"position": 0,
						"parent_id": null,
						"last_message_id": null,
						"permission_overwrites": []
					}]
				}]);
				initial["d"]["merged_members"] = json!([[{"user_id": "1", "roles": []}]]);
				send(&mut socket, initial).await;
				send(
					&mut socket,
					json!({"op": 0, "t": "GUILD_DELETE", "s": 2, "d": {"id": "2"}}),
				)
				.await;
				acknowledge(&mut socket, 2).await;
				socket
					.send(Frame::Close(Some(CloseFrame {
						code: CloseCode::from(4004),
						reason: "done".into(),
					})))
					.await
					.unwrap();
				terminal_observed.await.unwrap();
			};
			let state = std::sync::Mutex::new(client_core::State::default());
			let client = run_inner(
				Arc::new(
					SessionSecret::from_owner_input("synthetic-owner-session".into()).unwrap(),
				),
				"wss://gateway.discord.gg/".into(),
				watch::channel(None).1,
				mpsc::channel(1).1,
				None,
				|event| {
					let mut state = state.lock().unwrap();
					let generation = state.generation;
					state.apply(client_core::Envelope { generation, event });
					Ok(())
				},
				Some(&endpoint),
			);
			let client = async {
				let result = client.await;
				let _ = client_finished.send(());
				result
			};
			let (result, ()) = tokio::join!(client, server);
			assert_eq!(result, Err(Failure::Expired));
			let state = state.into_inner().unwrap();
			assert!(state.guilds.is_empty());
			assert!(state.channels.is_empty());
		})
		.await
		.unwrap();
	}

	#[tokio::test]
	async fn local_socket_identify_ack_drop_resume_and_invalid_session() {
		{
			timeout(Duration::from_secs(45), async {
				let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
				let endpoint = format!("ws://{}/", listener.local_addr().unwrap());
				let (client_finished, mut terminal_observed) = tokio::sync::oneshot::channel();
				let (invalid_session_consumed, mut invalid_session_observed) =
					tokio::sync::oneshot::channel();
				let invalid_session_consumed =
					std::sync::Mutex::new(Some(invalid_session_consumed));
				let (presence_consumed, mut presence_observed) = tokio::sync::oneshot::channel();
				let presence_consumed = std::sync::Mutex::new(Some(presence_consumed));
				let server = async {
					for connection in 0..3 {
						let (stream, _) = listener.accept().await.unwrap();
						let mut socket = accept_async(stream).await.unwrap();
						send(
							&mut socket,
							json!({"op":10,"d":{"heartbeat_interval":1000}}),
						)
						.await;
						let handshake = packet(&mut socket).await;
						assert_eq!(handshake["d"]["token"], "synthetic-owner-session");
						if connection == 1 {
							assert_eq!(handshake["op"], 6);
							assert_eq!(handshake["d"]["seq"], 41);
							assert_eq!(handshake["d"]["session_id"], "synthetic-first-session");
							send(
								&mut socket,
								json!({"op":0,"t":"PRESENCE_UPDATE","s":42,"d":{"user":{"id":"3"},"status":"idle"}}),
							)
							.await;
							// Replayed presence may precede RESUMED by longer than its batch deadline.
							sleep(Duration::from_millis(150)).await;
							send(&mut socket, json!({"op":0,"t":"RESUMED","s":43,"d":{}})).await;
							(&mut presence_observed).await.unwrap();
							acknowledge(&mut socket, 43).await;
							// Leave a heartbeat reply unread to exercise the TCP-reset race.
							send(&mut socket, json!({"op":1,"d":null})).await;
							send(&mut socket, json!({"op":9,"d":false})).await;
							// Keep TCP alive until the client processes invalid-session;
							// dropping it now can discard that frame with the unread reply.
							(&mut invalid_session_observed).await.unwrap();
						} else {
							assert_eq!(handshake["op"], 2);
							assert!(handshake["d"].get("session_id").is_none());
							assert_eq!(
								handshake["d"]["properties"]["browser"],
								client_core::fingerprint::browser()
							);
							assert_eq!(
								handshake["d"]["properties"]["browser_user_agent"],
								client_core::fingerprint::user_agent()
							);
							if connection == 0 {
								send(&mut socket, ready(41, "synthetic-first-session")).await;
								acknowledge(&mut socket, 41).await;
								// Drop TCP without a close frame: the next connection must Resume.
							} else {
								send(&mut socket, ready(1, "synthetic-new-session")).await;
								socket
									.send(Frame::Close(Some(CloseFrame {
										code: CloseCode::from(4004),
										reason: "synthetic expiration".into(),
									})))
									.await
									.unwrap();
								// An unread timer heartbeat can make dropping TCP reset the
								// socket and discard this close. Wait until the client has
								// consumed the terminal result, without adding a grace sleep.
								(&mut terminal_observed).await.unwrap();
							}
						}
					}
				};
				let events = std::sync::Mutex::new(Vec::new());
				let sessions = std::sync::Mutex::new(Vec::new());
				let secret = Arc::new(
					SessionSecret::from_owner_input("synthetic-owner-session".into()).unwrap(),
				);
				assert_eq!(
					run(
						secret.clone(),
						endpoint.clone(),
						watch::channel(None).1,
						|_| Ok(())
					)
					.await,
					Err(Failure::Protocol)
				);
				let client = run_inner(
					secret,
					"wss://gateway.discord.gg/".into(),
					watch::channel(None).1,
					mpsc::channel(1).1,
					None,
					|event| {
						let label = match event {
							Event::Interaction(client_core::interactions::Event::Session(
								session,
							)) => {
								sessions.lock().unwrap().push(session.to_string());
								return Ok(());
							}
							Event::Startup(_) => "ready",
							Event::Onboarding(client_core::onboarding::Event::Gates {
								snapshot,
								gates,
							}) => {
								assert!(snapshot);
								assert!(gates.is_empty());
								"onboarding"
							}
							// The synthetic READY user names neither, so both stay unknown.
							Event::Onboarding(client_core::onboarding::Event::Account(account)) => {
								assert_eq!(account, Default::default());
								return Ok(());
							}
							Event::UserAction(client_core::user_actions::Event::FriendsSince {
								entries,
								replace,
							}) => {
								assert!(replace);
								assert!(entries.is_empty());
								return Ok(());
							}
							Event::Resumed => "resumed",
							Event::DirectPresence(_) => "presence",
							Event::Resync => "resync",
							Event::Disconnected => "disconnected",
							// A fresh session after resume failure must refetch account settings.
							Event::AccountSettings {
								status: true,
								folders: true,
							} => "settings",
							Event::ReadState(client_core::read_state::Event::Snapshot {
								..
							}) => {
								return Ok(());
							}
							Event::UserAction(
								client_core::user_actions::Event::Relationships(None)
								| client_core::user_actions::Event::Requests(None)
								| client_core::user_actions::Event::Friends(None)
								| client_core::user_actions::Event::Restrictions(None)
								| client_core::user_actions::Event::MessageRequests(_)
								| client_core::user_actions::Event::MessageSpams(_)
								| client_core::user_actions::Event::RequestSpams(_),
							) => return Ok(()),
							_ => return Err(Failure::Protocol),
						};
						let mut events = events.lock().unwrap();
						assert!(events.len() < 16);
						if label == "presence" {
							assert!(
								events.contains(&"resumed"),
								"Replay presence must wait until the reducer is connected"
							);
							presence_consumed
								.lock()
								.unwrap()
								.take()
								.unwrap()
								.send(())
								.unwrap();
						}
						// Emission is synchronous: the first connection's Disconnected
						// precedes Resumed, so it cannot release the second socket.
						if label == "disconnected"
							&& events.contains(&"resumed")
							&& let Some(consumed) = invalid_session_consumed.lock().unwrap().take()
						{
							consumed.send(()).unwrap();
						}
						events.push(label);
						Ok(())
					},
					Some(&endpoint),
				);
				let client = async {
					let result = client.await;
					let _ = client_finished.send(());
					result
				};
				let (result, ()) = tokio::join!(client, server);
				assert_eq!(result, Err(Failure::Expired));
				assert_eq!(
					sessions.into_inner().unwrap(),
					[
						"synthetic-first-session",
						"synthetic-first-session",
						"synthetic-new-session"
					]
				);
				let events = events.into_inner().unwrap();
				assert!(
					events
						.iter()
						.filter(|event| **event == "disconnected")
						.count()
						>= 2
				);
				assert_eq!(
					events
						.into_iter()
						.filter(|event| *event != "disconnected")
						.collect::<Vec<_>>(),
					[
						"ready",
						"onboarding",
						"resumed",
						"presence",
						"resync",
						"ready",
						"settings",
						"onboarding"
					]
				);
			})
			.await
			.expect("local lifecycle exceeded its bounded deadline");
		}
		{
			let mut heartbeat = Heartbeat::default();
			let now = Instant::now();
			let interval = Duration::from_secs(10);
			heartbeat.sent(now);
			// An unsolicited heartbeat immediately before the timer is not a missed ACK.
			assert!(
				heartbeat
					.tick(now + Duration::from_millis(1), interval)
					.is_ok()
			);
			assert!(heartbeat.tick(now + interval, interval).is_err());
			heartbeat.ack();
			assert!(heartbeat.tick(now + interval, interval).is_ok());
			assert_eq!(next_attempt(5, Some(Duration::from_secs(1))), 6);
			assert_eq!(next_attempt(5, Some(Duration::from_secs(60))), 1);
			assert_eq!(next_attempt(5, None), 6);
			assert_eq!(next_attempt(6, None), 6);
			assert_eq!(next_attempt(u32::MAX, None), 6);
			for code in [4002, 4008] {
				let mut resume = ResumeState::default();
				assert!(
					resume.close(code).is_err(),
					"rejected traffic must terminate recovery"
				);
			}
			assert_eq!(close_action(4004), Reconnect::Stop);
			assert_eq!(close_action(4007), Reconnect::Identify);
			assert_eq!(close_action(1006), Reconnect::Resume);
			for url in [
				"ws://gateway.discord.gg/",
				"wss://gateway.discord.gg.evil.test/",
				"wss://user@gateway.discord.gg/",
				"wss://127.0.0.1/",
				"wss://gateway.discord.gg:444/",
				"wss://gateway.discord.gg/path",
			] {
				assert!(validated_url(url).is_err());
			}
			assert_eq!(
				validated_url("wss://gateway.discord.gg/?compress=zlib-stream").unwrap(),
				"wss://gateway.discord.gg/?v=9&encoding=json&compress=zlib-stream"
			);
		}
	}

	#[tokio::test]
	async fn unjoined_dm_call_discovery_and_lifecycle_over_local_gateway() {
		use client_core::voice::{Command as V, Event as E};
		timeout(Duration::from_secs(45), async {
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let endpoint = format!("ws://{}/", listener.local_addr().unwrap());
			let (controls, receive) = mpsc::channel(8);
			let (deleted, mut deletion) = watch::channel(false);
			let observed = std::sync::Mutex::new(Vec::new());
			let (client_finished, terminal_observed) = tokio::sync::oneshot::channel();
			let server = async {
				let (stream, _) = listener.accept().await.unwrap();
				let mut socket = accept_async(stream).await.unwrap();
				send(&mut socket, json!({"op":10,"d":{"heartbeat_interval":1000}})).await;
				assert_eq!(packet(&mut socket).await["op"], 2);
				let mut snapshot = ready(1, "synthetic-main-session");
				snapshot["d"]["private_channels"] = json!([{"id":"2","type":1,"recipients":[{"id":"3","username":"Peer"}]}]);
				send(&mut socket, snapshot).await;
				loop {
					let packet = packet(&mut socket).await;
					if packet["op"] == 40 {
						send(&mut socket, json!({"op":11,"d":null})).await;
						continue;
					}
					assert_eq!(packet, json!({"op":13,"d":{"channel_id":"2"}}));
					break;
				}
				send(&mut socket, json!({"op":0,"t":"CALL_CREATE","s":2,"d":{"channel_id":"2","ringing":[],"voice_states":[{"channel_id":"2","user_id":"3","session_id":"synthetic-passive-session"}]}})).await;
				send(&mut socket, json!({"op":0,"t":"CALL_UPDATE","s":3,"d":{"channel_id":"2","ringing":[]}})).await;
				send(&mut socket, json!({"op":0,"t":"VOICE_STATE_UPDATE","s":4,"d":{"channel_id":"2","user_id":"3","session_id":"synthetic-passive-session","self_mute":true}})).await;
				send(&mut socket, json!({"op":0,"t":"CALL_DELETE","s":5,"d":{"channel_id":"2"}})).await;
				loop {
					tokio::select! {
						result = deletion.changed() => { result.unwrap(); break; }
						packet = packet(&mut socket) => {
							assert_eq!(packet["op"], 40, "discovery must not join or send other controls");
							send(&mut socket, json!({"op":11,"d":null})).await;
						}
					}
				}
				socket.send(Frame::Close(Some(CloseFrame { code: CloseCode::Library(4004), reason: "synthetic stop".into() }))).await.unwrap();
				// Keep TCP alive until the terminal frame is consumed: unread heartbeats can
				// otherwise reset the socket on drop and discard Close on Windows ARM.
				terminal_observed.await.unwrap();
			};
			let client = run_inner(
				Arc::new(SessionSecret::from_owner_input("synthetic-owner-session".into()).unwrap()),
				"wss://gateway.discord.gg/".into(), watch::channel(None).1, receive, None,
				|event| {
					match event {
						Event::Startup(_) => controls.try_send(V::Sync { channel: Id(2) }).unwrap(),
						Event::Voice(E::Call { channel, ringing, participants, unavailable }) => {
							assert_eq!(channel, Id(2));
							assert_eq!(ringing, Some(vec![]));
							assert!(!unavailable);
							observed.lock().unwrap().push(if let Some(rows) = participants { assert_eq!(rows[0].user, Id(3)); "create" } else { "update" });
						}
						Event::Voice(E::State { request, session, .. }) => { assert_eq!(request, None); assert!(session.is_none()); observed.lock().unwrap().push("state"); }
						Event::Voice(E::Deleted { channel }) => { assert_eq!(channel, Id(2)); observed.lock().unwrap().push("delete"); deleted.send(true).unwrap(); }
						_ => {}
					}
					Ok(())
				}, Some(&endpoint),
			);
			let client = async { let result = client.await; let _ = client_finished.send(()); result };
			let ((), result) = tokio::join!(server, client);
			assert_eq!(result, Err(Failure::Expired));
			assert_eq!(*observed.lock().unwrap(), ["create", "update", "state", "delete"]);
		}).await.unwrap();
	}
	#[tokio::test]
	async fn explicit_dm_join_negotiation_and_leave_over_local_gateway() {
		use client_core::voice::{Command as V, Event as E};
		timeout(Duration::from_secs(10),async {
            let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();let endpoint=format!("ws://{}/",listener.local_addr().unwrap());
            let (controls,receive)=mpsc::channel(8);
            let server=async {
                let (stream,_)=listener.accept().await.unwrap();let mut socket=accept_async(stream).await.unwrap();
                send(&mut socket,json!({"op":10,"d":{"heartbeat_interval":1000}})).await;
                assert_eq!(packet(&mut socket).await["op"],2);
                let mut ready=ready(1,"synthetic-main-session");ready["d"]["private_channels"]=json!([{"id":"2","type":1,"recipients":[{"id":"3","username":"Peer"}]}]);
                send(&mut socket,ready).await;
                let mut requested=false;let mut joined=false;
                loop {
                    let p=packet(&mut socket).await;
                    if p["op"]==40 {send(&mut socket,json!({"op":11,"d":null})).await;continue;}
                    if p["op"]==13 {assert_eq!(p["d"]["channel_id"],"2");requested=true;continue;}
                    assert_eq!(p["op"],4);assert!(p["d"]["guild_id"].is_null());
                    if !joined {
                        assert!(requested);assert_eq!(p["d"]["channel_id"],"2");joined=true;
                        send(&mut socket,json!({"op":0,"t":"VOICE_STATE_UPDATE","s":2,"d":{"user_id":"1","channel_id":"2","session_id":"synthetic-call-session","self_mute":false,"self_deaf":false}})).await;
                        send(&mut socket,json!({"op":0,"t":"VOICE_SERVER_UPDATE","s":3,"d":{"guild_id":null,"channel_id":"2","token":"synthetic-call-token","endpoint":"voice.discord.media:443"}})).await;
                    } else {assert!(p["d"]["channel_id"].is_null());break;}
                }
                socket.close(Some(CloseFrame{code:CloseCode::Library(4004),reason:"synthetic stop".into()})).await.unwrap();
            };
            let client=run_inner(Arc::new(SessionSecret::from_owner_input("synthetic-owner-session".into()).unwrap()),"wss://gateway.discord.gg/".into(),watch::channel(None).1,receive,None,|event| {
                match event {
                    Event::Startup(_)=>controls.try_send(V::Join{channel:Id(2),request:7,ring:false,mute:false,deaf:false}).unwrap(),
                    Event::Voice(E::State{request,session,..})=>{assert_eq!(request,Some(7));assert_eq!(session.unwrap().expose(),"synthetic-call-session");},
                    Event::Voice(E::Server{request,token,..})=>{assert_eq!(request,7);assert_eq!(token.unwrap().expose(),"synthetic-call-token");controls.try_send(V::Leave{channel:Id(2),request}).unwrap();},
                    _=>{},
                }
                Ok(())
            },Some(&endpoint));
            let ((),result)=tokio::join!(server,client);assert_eq!(result,Err(Failure::Expired));
        }).await.unwrap();
	}
}

#[cfg(test)]
mod member_tests {
	use super::*;
	use serde_json::json;

	fn person(list: &ActiveMembers, index: usize) -> &Member {
		match list.slots[index].as_ref().unwrap() {
			model::MemberSlot::Person(member) => member,
			_ => panic!("expected person at {index}"),
		}
	}
	fn person_mut(list: &mut ActiveMembers, index: usize) -> &mut Member {
		match list.slots[index].as_mut().unwrap() {
			model::MemberSlot::Person(member) => member,
			_ => panic!("expected person at {index}"),
		}
	}
	fn person_snap(list: &MemberList, index: usize) -> &Member {
		match list.slots[index].as_ref().unwrap() {
			model::MemberSlot::Person(member) => member,
			_ => panic!("expected person at {index}"),
		}
	}
	#[test]
	fn rich_activity_patches_preserve_absence_and_clear_on_status_loss() {
		let mut list = ActiveMembers::new(MemberSubscription {
			thread: false,
			guild: Id(1),
			channel: Id(2),
			request: 7,
			list_id: "everyone".into(),
			ranges: vec![[0, 99]],
		});
		list.update(decode(br#"{"guild_id":"1","id":"everyone","member_count":1,"ops":[{"op":"SYNC","range":[0,99],"items":[{"member":{"user":{"id":"3","username":"Synthetic"},"presence":{"status":"online","activities":[{"type":0,"name":"Synthetic","details":"In a match"},{"type":4,"state":"Custom"}]}}}]}]}"#).unwrap()).unwrap();
		let now = Instant::now();
		for (patch, active) in [
			(json!({"status":"idle"}), true),
			(json!({"status":null}), false),
			(json!({"status":"online"}), false),
			(json!({"activities":[{"type":0,"name":"Updated"}]}), true),
			(json!({"activities":[]}), false),
		] {
			let mut wire = patch;
			wire["guild_id"] = json!("1");
			wire["user"] = json!({"id":"3"});
			list.presence(
				discord_protocol::presence::decode(&serde_json::to_vec(&wire).unwrap()).unwrap(),
				now,
			);
			assert_eq!(!person(&list, 0).activities.is_empty(), active);
		}
		let event = list.take_presence().unwrap();
		assert!(event.bytes() <= client_core::MAX_MEMBER_PRESENCE_BYTES);
	}
	fn record(user: u64, status: Option<&str>, custom: Option<&str>) -> model::MemberPresence {
		model::MemberPresence {
			user: Id(user),
			status: status.map(str::to_owned),
			custom_status: custom.map(str::to_owned),
			activities: vec![],
			clients: model::ClientPlatforms::default(),
		}
	}
	#[test]
	fn presence_avatar_update_emits_members_snapshot() {
		let mut list = ActiveMembers::new(MemberSubscription {
			thread: false,
			guild: Id(1),
			channel: Id(2),
			request: 7,
			list_id: "everyone".into(),
			ranges: vec![[0, 99]],
		});
		list.update(decode(br#"{"guild_id":"1","id":"everyone","member_count":1,"ops":[{"op":"SYNC","range":[0,99],"items":[{"member":{"user":{"id":"3","username":"Synthetic"},"presence":{"status":"online"}}}]}]}"#).unwrap()).unwrap();
		let hash = "0123456789abcdef0123456789abcdef".to_string();
		list.presence(
			discord_protocol::presence::PresenceUpdate {
				guild: Some(Id(1)),
				user: Id(3),
				avatar: model::Patch::Value(hash.clone()),
				status: model::Patch::Absent,
				custom_status: model::Patch::Absent,
				activities: model::Patch::Absent,
				clients: model::Patch::Absent,
			},
			Instant::now(),
		);
		let event = list.take_presence().expect("snapshot emitted");
		match event {
			Event::Members(members) => {
				let row = person_snap(&members, 0);
				assert_eq!(row.user.avatar.as_deref(), Some(hash.as_str()));
			}
			_ => panic!("expected Event::Members"),
		}
	}

	#[test]
	fn avatar_patches_survive_a_full_presence_batch_without_expanding_it() {
		let mut list = ActiveMembers::new(MemberSubscription {
			thread: false,
			guild: Id(1),
			channel: Id(2),
			request: 7,
			list_id: "everyone".into(),
			ranges: vec![[0, 99], [100, 199]],
		});
		let people: Vec<_> = (1000..1200).map(|id| serde_json::json!({"member": {
			"user": {"id": id.to_string(), "username": "Synthetic", "avatar": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
			"presence": {"status": "online"}
		}})).collect();
		let wire = serde_json::to_vec(
			&serde_json::json!({"guild_id":"1", "id":"everyone", "member_count":200,
			"ops":[{"op":"SYNC", "range":[0,99], "items":people[..100]},
			{"op":"SYNC", "range":[100,199], "items":people[100..]}]}),
		)
		.unwrap();
		list.update(decode(&wire).unwrap()).unwrap();
		let now = Instant::now();
		let update = |user, avatar, status| discord_protocol::presence::PresenceUpdate {
			guild: Some(Id(1)),
			user: Id(user),
			avatar,
			status,
			custom_status: model::Patch::Absent,
			activities: model::Patch::Absent,
			clients: model::Patch::Absent,
		};
		for user in 1000..1100 {
			list.presence(
				update(
					user,
					model::Patch::Absent,
					model::Patch::Value("idle".into()),
				),
				now,
			);
		}
		assert_eq!(list.pending_presence.len(), 100);
		let deadline = list.presence_deadline;
		let hash = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
		list.presence(
			update(
				1100,
				model::Patch::Value(hash.into()),
				model::Patch::Value("dnd".into()),
			),
			now,
		);
		list.presence(update(1101, model::Patch::Null, model::Patch::Absent), now);
		assert_eq!(list.pending_presence.len(), 100);
		assert!(!list.pending_presence.contains_key(&Id(1100)));
		assert_eq!(person(&list, 100).status.as_deref(), Some("online"));
		assert_eq!(list.presence_deadline, deadline);
		let Some(Event::Members(snapshot)) = list.take_presence() else {
			panic!("avatar changes require a full snapshot")
		};
		assert_eq!(
			person_snap(&snapshot, 100).user.avatar.as_deref(),
			Some(hash)
		);
		assert!(person_snap(&snapshot, 101).user.avatar.is_none());
		assert!(list.pending_presence.is_empty());
		assert!(list.take_presence().is_none());
		// A snapshot does not exempt the avatar patch from the retained-row byte budget.
		for user in 1000..1100 {
			list.presence(
				update(
					user,
					model::Patch::Absent,
					model::Patch::Value("dnd".into()),
				),
				now,
			);
		}
		let used = list
			.slots
			.iter()
			.flatten()
			.map(|slot| match slot {
				model::MemberSlot::Person(row) => row.bytes(),
				model::MemberSlot::Group(id) => id.capacity(),
			})
			.sum::<usize>();
		person_mut(&mut list, 101)
			.user
			.name
			.reserve_exact(MEMBER_LIST_BYTES - used);
		list.presence(
			update(1101, model::Patch::Value(hash.into()), model::Patch::Absent),
			now,
		);
		assert!(person(&list, 101).user.avatar.is_none());
		assert!(!list.avatar_changed);
	}

	#[test]
	fn diagnostics_are_opt_in_byte_bounded_redacted_and_tolerate_closed_output() {
		let mut output = Vec::new();
		Diagnostics::new("gateway", false).record_to("disabled", &mut output);
		assert!(output.is_empty());
		let label = ignored_dispatch_label(Some("SYNTHETIC_PRIVATE_EVENT_NAME"));
		assert_eq!(label, "unsupported dispatch ignored");
		assert_eq!(
			ignored_dispatch_label(None),
			ignored_dispatch_label(Some(""))
		);
		let mut enabled = Diagnostics::new("gateway", true);
		for _ in 0..1000 {
			enabled.record_to(label, &mut output);
		}
		let line = "[Serein gateway] unsupported dispatch ignored\n";
		assert_eq!(output, line.repeat(64).as_bytes());
		assert_eq!(enabled.remaining, 0);
		assert_eq!(enabled.bytes, 8 * 1024 - output.len());
		assert!(!String::from_utf8_lossy(&output).contains("SYNTHETIC_PRIVATE"));

		// Byte accounting includes UTF-8 and formatting, independently of the line cap.
		output.clear();
		let mut short = Diagnostics::new("members", true);
		short.bytes = 20;
		short.record_to("\u{e9}", &mut output);
		short.record_to("another line", &mut output);
		assert_eq!(output, "[Serein members] \u{e9}\n".as_bytes());
		assert_eq!((short.remaining, short.bytes), (63, 0));
		static OVERSIZED: [u8; 8192] = [b'x'; 8192];
		let mut oversized = Diagnostics::new("gateway", true);
		oversized.record_to(std::str::from_utf8(&OVERSIZED).unwrap(), &mut output);
		assert_eq!(oversized.remaining, 64);
		assert_eq!(output.len(), 20);

		struct Closed;
		impl std::io::Write for Closed {
			fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
				Err(std::io::ErrorKind::BrokenPipe.into())
			}
			fn flush(&mut self) -> std::io::Result<()> {
				Ok(())
			}
		}
		let mut closed = Diagnostics::new("gateway", true);
		for _ in 0..1000 {
			closed.record_to(label, &mut Closed);
		}
		assert_eq!(
			(closed.remaining, closed.bytes),
			(enabled.remaining, enabled.bytes)
		);
	}
	#[test]
	fn custom_status_patches_preserve_replace_clear_and_coalesce() {
		let mut list = ActiveMembers::new(MemberSubscription {
			thread: false,
			guild: Id(1),
			channel: Id(2),
			request: 7,
			list_id: "everyone".into(),
			ranges: vec![[0, 99]],
		});
		list.update(decode(br#"{"guild_id":"1","id":"everyone","member_count":1,"ops":[{"op":"SYNC","range":[0,99],"items":[{"member":{"user":{"id":"3","username":"Synthetic"},"presence":{"status":"online","activities":[{"type":4,"state":"Old custom status"}]}}}]}]}"#).unwrap()).unwrap();
		let now = Instant::now();
		for (patch, status, custom) in [
			(
				json!({"status":"online"}),
				"online",
				Some("Old custom status"),
			),
			(json!({"status":"idle"}), "idle", Some("Old custom status")),
			(
				json!({"activities":[{"type":4,"state":"New custom status"}]}),
				"idle",
				Some("New custom status"),
			),
			(json!({"status":"dnd"}), "dnd", Some("New custom status")),
			(json!({"activities":[]}), "dnd", None),
			(
				json!({"activities":[{"type":4,"state":"Again"}]}),
				"dnd",
				Some("Again"),
			),
			(json!({"activities":null}), "dnd", None),
		] {
			let mut wire = patch;
			wire["guild_id"] = json!("1");
			wire["user"] = json!({"id":"3"});
			list.presence(
				discord_protocol::presence::decode(&serde_json::to_vec(&wire).unwrap()).unwrap(),
				now,
			);
			let row = person(&list, 0);
			assert_eq!(row.status.as_deref(), Some(status));
			assert_eq!(row.custom_status.as_deref(), custom);
		}
		assert_eq!(
			list.presence_deadline,
			Some(now + Duration::from_millis(100))
		);
		let Event::MemberPresence { updates, .. } = list.take_presence().unwrap() else {
			panic!("presence");
		};
		assert_eq!(updates, vec![record(3, Some("dnd"), None)]);
	}
	#[test]
	fn member_sync_and_updates_replace_role_membership() {
		{
			let mut list = ActiveMembers::new(MemberSubscription {
				thread: false,
				guild: Id(1),
				channel: Id(2),
				request: 7,
				list_id: "everyone".into(),
				ranges: vec![[0, 99]],
			});
			list.update(decode(br#"{"guild_id":"1","id":"everyone","member_count":1,"ops":[{"op":"SYNC","range":[0,99],"items":[{"member":{"user":{"id":"3","username":"Synthetic"},"roles":["12","11"]}}]}]}"#).unwrap()).unwrap();
			assert_eq!(person(&list, 0).roles, vec![Id(11), Id(12)]);
			list.update(decode(br#"{"guild_id":"1","id":"everyone","member_count":1,"ops":[{"op":"UPDATE","index":0,"item":{"member":{"user":{"id":"3","username":"Synthetic"},"roles":["13"]}}}]}"#).unwrap()).unwrap();
			assert_eq!(
				person_snap(&list.snapshot(Freshness::Fresh), 0).roles,
				vec![Id(13)]
			);
		}
		{
			let mut list = ActiveMembers::new(MemberSubscription {
				thread: false,
				guild: Id(1),
				channel: Id(2),
				request: 7,
				list_id: "everyone".into(),
				ranges: vec![[0, 99]],
			});
			let update = decode(br#"{"guild_id":"1","id":"everyone","member_count":1,"groups":[{"id":"online","count":1}],"ops":[{"op":"SYNC","range":[0,99],"items":[{"group":{"id":"online"}},{"member":{"user":{"id":"3","username":"Synthetic"}}}]}]}"#).unwrap();
			assert!(list.update(update).unwrap());
			assert!(list.synced);
			assert!(
				matches!(list.slots[0].as_ref(), Some(model::MemberSlot::Group(id)) if id == "online")
			);
			assert_eq!(person(&list, 1).user.id, Id(3));
			assert_eq!(list.groups, vec![("online".into(), 1)]);
			assert_eq!(list.snapshot(Freshness::Fresh).total, 2);
		}
		{
			let mut list = ActiveMembers::new(MemberSubscription {
				thread: false,
				guild: Id(1),
				channel: Id(2),
				request: 3,
				list_id: "everyone".into(),
				ranges: vec![[0, 99]],
			});
			let mut apply = |value: serde_json::Value| {
				list.update(decode::<MemberUpdate>(value.to_string().as_bytes()).unwrap())
			};
			assert!(
				!apply(json!({"guild_id":"9","id":"everyone","member_count":2,"ops":[]})).unwrap()
			);
			assert!(apply(json!({"guild_id":"1","id":"everyone","member_count":2,"ops":[{"op":"SYNC","range":[0,99],"items":[{"group":{"id":"online","count":2}},{"member":{"user":{"id":"4","username":"First"}}},{"member":{"user":{"id":"5","username":"Second"}}}]}]})).unwrap());
			assert!(list.synced);
			assert!(
				matches!(list.slots[0].as_ref(), Some(model::MemberSlot::Group(id)) if id == "online")
			);
			assert_eq!(person(&list, 2).user.id, Id(5));
			list.update(decode(json!({"guild_id":"1","id":"everyone","member_count":2,"ops":[{"op":"DELETE","index":1},{"op":"INSERT","index":2,"item":{"member":{"user":{"id":"6","username":"Third"}}}},{"op":"UPDATE","index":1,"item":{"member":{"user":{"id":"5","username":"Updated"}}}}]}).to_string().as_bytes()).unwrap()).unwrap();
			assert_eq!(person(&list, 1).user.name, "Updated");
			assert_eq!(person(&list, 2).user.id, Id(6));
			assert_eq!(list.slots.len(), 100);
			list.update(decode(br#"{"guild_id":"1","id":"everyone","member_count":2,"ops":[{"op":"INVALIDATE","range":[0,99]}]}"#).unwrap()).unwrap();
			assert!(list.synced);
			assert_eq!(person(&list, 1).user.name, "Updated");
			assert!(list.update(decode(br#"{"guild_id":"1","id":"everyone","member_count":2,"ops":[{"op":"SYNC","range":[9,1],"items":[]}]}"#).unwrap()).is_err());
			list.retarget_ranges(vec![[100, 199]]);
			assert_eq!(list.start, 100);
			assert_eq!(list.slots.len(), 100);
			assert!(!list.synced);
			assert!(
				list.update(
					decode::<MemberUpdate>(
						json!({"guild_id":"1","id":"everyone","member_count":150,"ops":[{"op":"SYNC","range":[100,199],"items":[{"member":{"user":{"id":"9","username":"Later"}}}]}]})
							.to_string()
							.as_bytes(),
					)
					.unwrap(),
				)
				.unwrap()
			);
			assert!(list.synced);
			assert_eq!(person(&list, 0).user.id, Id(9));
			assert_eq!(list.subscription.ranges, vec![[100, 199]]);
		}
		{
			let mut list = ActiveMembers::new(MemberSubscription {
				thread: false,
				guild: Id(1),
				channel: Id(2),
				request: 3,
				list_id: "everyone".into(),
				ranges: vec![[0, 99]],
			});
			let apply = |list: &mut ActiveMembers, value: serde_json::Value| {
				list.update(decode::<MemberUpdate>(value.to_string().as_bytes()).unwrap())
			};
			// Before, one undecodable row rejected every SYNC and the pane loaded forever.
			assert!(
				apply(
					&mut list,
					json!({"guild_id":"1","id":"everyone","ops":[{"op":"SYNC","range":[0,99],"items":[
						{"member":{"user":{"id":"4","username":"First"}}},
						{"member":{"user":{"id":"5"}}},
						{"member":{"user":{"id":"6","username":"Third"}}}
					]}]})
				)
				.unwrap()
			);
			assert!(
				apply(
					&mut list,
					json!({"guild_id":"1","id":"everyone","ops":[
						{"op":"INSERT","index":0,"item":{"member":{"user":{"id":"0","username":"Unreadable"}}}},
						{"op":"UPDATE","index":1,"item":{"group":{}}}
					]})
				)
				.unwrap()
			);
			assert!(list.synced && !list.awaiting_sync);
			assert!(
				list.slots[0].is_none(),
				"inserted placeholder keeps later indices"
			);
			assert_eq!(
				person(&list, 1).user.id,
				Id(4),
				"unreadable UPDATE keeps the row"
			);
			assert!(list.slots[2].is_none());
			assert_eq!(person(&list, 3).user.id, Id(6));
			// A heavy page sheds activity details, far rows first, instead of failing.
			let activity = |n: usize| json!({"type":0,"name":format!("Game {n}"),"details":"\u{1d54f}".repeat(128),"state":"\u{1d54f}".repeat(128)});
			let items: Vec<_> = (1..=100).map(|id| json!({"member":{"user":{"id":id.to_string(),"username":"u".repeat(32),"global_name":"g".repeat(32)},"nick":"n".repeat(32)},"presence":{"status":"online","activities":(0..4).map(activity).collect::<Vec<_>>()}})).collect();
			let ops: Vec<_> =
				std::iter::once(json!({"op":"SYNC","range":[0,99],"items":items}))
					.chain((0..300).map(
						|_| json!({"op":"UPDATE","index":200,"item":{"group":{"id":"online"}}}),
					))
					.collect();
			assert!(apply(&mut list, json!({"guild_id":"1","id":"everyone","ops":ops})).unwrap());
			assert!(list.slot_bytes() <= MEMBER_LIST_BYTES);
			assert!(list.people().count() == 100);
			assert_eq!(person(&list, 0).activities.len(), 4);
			assert!(person(&list, 99).activities.is_empty());
			assert_eq!(person(&list, 99).status.as_deref(), Some("online"));
		}
	}

	#[test]
	fn presence_coalesces_loaded_rows_at_a_fixed_deadline_and_snapshots_supersede_it() {
		{
			let mut list = ActiveMembers::new(MemberSubscription {
				thread: false,
				guild: Id(1),
				channel: Id(2),
				request: 7,
				list_id: "everyone".into(),
				ranges: vec![[0, 99]],
			});
			let now = Instant::now();
			let presence = |guild, user, status| discord_protocol::presence::PresenceUpdate {
				guild,
				user,
				avatar: model::Patch::Absent,
				status,
				custom_status: model::Patch::Absent,
				activities: model::Patch::Absent,
				clients: model::Patch::Absent,
			};
			list.presence(
				presence(Some(Id(1)), Id(3), model::Patch::Value("online".into())),
				now,
			);
			assert!(
				list.presence_deadline.is_none(),
				"Unsynced lists never accept presence"
			);
			list.update(decode(br#"{"guild_id":"1","id":"everyone","member_count":2,"ops":[{"op":"SYNC","range":[0,99],"items":[{"member":{"user":{"id":"3","username":"First"},"presence":{"status":"online"}}},{"member":{"user":{"id":"4","username":"Second"},"presence":{"status":"offline"}}}]}]}"#).unwrap()).unwrap();
			for (guild, user, status) in [
				(None, Id(3), model::Patch::Value("idle".into())),
				(Some(Id(9)), Id(3), model::Patch::Value("idle".into())),
				(Some(Id(1)), Id(99), model::Patch::Value("idle".into())),
				(Some(Id(1)), Id(3), model::Patch::Absent),
				(Some(Id(1)), Id(3), model::Patch::Value("online".into())),
			] {
				list.presence(presence(guild, user, status), now);
			}
			assert!(list.pending_presence.is_empty() && list.presence_deadline.is_none());
			list.presence(
				presence(Some(Id(1)), Id(3), model::Patch::Value("idle".into())),
				now,
			);
			list.presence(
				presence(Some(Id(1)), Id(3), model::Patch::Value("dnd".into())),
				now + Duration::from_millis(90),
			);
			list.presence(
				presence(Some(Id(1)), Id(4), model::Patch::Null),
				now + Duration::from_millis(95),
			);
			assert_eq!(
				list.presence_deadline,
				Some(now + Duration::from_millis(100))
			);
			assert_eq!(list.pending_presence.len(), 2);
			assert_eq!(person(&list, 0).status.as_deref(), Some("dnd"));
			let Event::MemberPresence {
				guild,
				channel,
				request,
				updates,
			} = list.take_presence().unwrap()
			else {
				panic!("compact presence event");
			};
			assert_eq!((guild, channel, request), (Id(1), Id(2), 7));
			assert_eq!(
				updates,
				vec![record(3, Some("dnd"), None), record(4, None, None)]
			);
			assert!(list.take_presence().is_none() && list.presence_deadline.is_none());
			list.presence(
				presence(Some(Id(1)), Id(3), model::Patch::Value("idle".into())),
				now,
			);
			assert!(
				!list
					.update(
						decode(br#"{"guild_id":"9","id":"everyone","member_count":0,"ops":[]}"#)
							.unwrap()
					)
					.unwrap()
			);
			assert!(
				list.presence_deadline.is_some(),
				"Another guild cannot supersede this batch"
			);
			list.update(decode(br#"{"guild_id":"1","id":"everyone","member_count":2,"ops":[{"op":"UPDATE","index":0,"item":{"member":{"user":{"id":"3","username":"First"},"presence":{"status":"offline"}}}}]}"#).unwrap()).unwrap();
			assert!(list.take_presence().is_none());
			assert_eq!(
				person_snap(&list.snapshot(Freshness::Fresh), 0)
					.status
					.as_deref(),
				Some("offline")
			);
			list.presence(
				presence(Some(Id(1)), Id(3), model::Patch::Value("idle".into())),
				now,
			);
			list.update(decode(br#"{"guild_id":"1","id":"everyone","member_count":2,"ops":[{"op":"INVALIDATE","range":[3,99]}]}"#).unwrap()).unwrap();
			assert!(list.synced);
			assert_eq!(person(&list, 0).user.name, "First");
			assert_eq!(person(&list, 1).user.name, "Second");
			assert!(list.slots[2].is_none());
			list.update(decode(br#"{"guild_id":"1","id":"everyone","member_count":2,"ops":[{"op":"INVALIDATE","range":[0,99]}]}"#).unwrap()).unwrap();
			assert!(
				list.synced && list.take_presence().is_none() && list.presence_deadline.is_none()
			);
		}
		{
			let mut list = ActiveMembers::new(MemberSubscription {
				thread: false,
				guild: Id(1),
				channel: Id(2),
				request: 7,
				list_id: "everyone".into(),
				ranges: vec![[0, 99]],
			});
			let items: Vec<_> = (10..110)
				.map(|id| json!({"member":{"user":{"id":id.to_string(),"username":"Synthetic"}}}))
				.collect();
			list.update(decode(&serde_json::to_vec(&json!({"guild_id":"1","id":"everyone","member_count":100,"ops":[{"op":"SYNC","range":[0,99],"items":items}]})).unwrap()).unwrap()).unwrap();
			let now = Instant::now();
			for id in 10..1010 {
				list.presence(
					discord_protocol::presence::PresenceUpdate {
						guild: Some(Id(1)),
						user: Id(id),
						avatar: model::Patch::Absent,
						status: model::Patch::Value("online".into()),
						custom_status: model::Patch::Value("\u{1f680}".repeat(128)),
						activities: model::Patch::Absent,
						clients: model::Patch::Absent,
					},
					now,
				);
			}
			assert_eq!(list.pending_presence.len(), 100);
			assert_eq!(list.slots.len(), 100);
			let event = list.take_presence().unwrap();
			assert!(event.bytes() <= client_core::MAX_MEMBER_PRESENCE_BYTES);
			let Event::MemberPresence { updates, .. } = event else {
				panic!("presence");
			};
			assert_eq!(updates.len(), 100);
			assert!(
				updates
					.iter()
					.all(|update| (10..110).contains(&update.user.0)
						&& update.status.as_deref() == Some("online")
						&& update.custom_status.as_deref()
							== Some("\u{1f680}".repeat(128).as_str()))
			);
			assert!(list.presence_deadline.is_none());
		}
		{
			let mut list = ActiveMembers::new(MemberSubscription {
				thread: false,
				guild: Id(1),
				channel: Id(2),
				request: 7,
				list_id: "everyone".into(),
				ranges: vec![[0, 99]],
			});
			list.update(decode(br#"{"guild_id":"1","id":"everyone","member_count":1,"ops":[{"op":"SYNC","range":[0,99],"items":[{"member":{"user":{"id":"3","username":"Synthetic"}}}]}]}"#).unwrap()).unwrap();
			// Fill the synthetic mirror to three bytes below its admitted budget.
			let row = person_mut(&mut list, 0);
			row.nick = Some("n".repeat(256 * 1024 - row.bytes() - 3));
			assert_eq!(row.bytes(), 256 * 1024 - 3);
			let now = Instant::now();
			let update = |status: &str| discord_protocol::presence::PresenceUpdate {
				guild: Some(Id(1)),
				user: Id(3),
				avatar: model::Patch::Absent,
				status: model::Patch::Value(status.into()),
				custom_status: model::Patch::Absent,
				activities: model::Patch::Absent,
				clients: model::Patch::Absent,
			};
			list.presence(update("idle"), now);
			assert!(person(&list, 0).status.is_none());
			assert!(list.pending_presence.is_empty() && list.presence_deadline.is_none());
			list.presence(update("dnd"), now);
			assert_eq!(person(&list, 0).bytes(), 256 * 1024);
			list.presence(update("offline"), now + Duration::from_millis(50));
			assert_eq!(person(&list, 0).status.as_deref(), Some("dnd"));
			assert_eq!(
				list.pending_presence.get(&Id(3)),
				Some(&record(3, Some("dnd"), None))
			);
			assert_eq!(
				list.presence_deadline,
				Some(now + Duration::from_millis(100))
			);
			list.presence(
				discord_protocol::presence::PresenceUpdate {
					guild: Some(Id(1)),
					user: Id(3),
					avatar: model::Patch::Absent,
					status: model::Patch::Null,
					custom_status: model::Patch::Absent,
					activities: model::Patch::Absent,
					clients: model::Patch::Absent,
				},
				now,
			);
			assert_eq!(person(&list, 0).bytes(), 256 * 1024 - 3);
		}
	}
	#[tokio::test]
	async fn replies_follow_the_service_list_identity_until_synchronized() {
		{
			let mut list = ActiveMembers::new(MemberSubscription {
				thread: false,
				guild: Id(1),
				channel: Id(2),
				request: 3,
				list_id: "computed".into(),
				ranges: vec![[0, 99]],
			});
			let sync = |id: &str| {
				decode::<MemberUpdate>(json!({"guild_id":"1","id":id,"ops":[{"op":"SYNC","range":[0,99],"items":[{"member":{"user":{"id":"4","username":"First"}}}]}]}).to_string().as_bytes()).unwrap()
			};
			let retired = [
				(Id(1), "left".to_owned(), None),
				(Id(1), "other".to_owned(), Some("other-service".to_owned())),
			];
			assert!(
				!list.adopt_list(&sync("left"), &retired),
				"a late reply from a left list"
			);
			assert!(!list.adopt_list(&sync("other-service"), &retired));
			let other_guild = decode::<MemberUpdate>(json!({"guild_id":"9","id":"service","ops":[{"op":"SYNC","range":[0,99],"items":[{"member":{"user":{"id":"4","username":"First"}}}]}]}).to_string().as_bytes()).unwrap();
			assert!(!list.adopt_list(&other_guild, &retired));
			let incremental = decode::<MemberUpdate>(
				br#"{"guild_id":"1","id":"service","ops":[{"op":"DELETE","index":0}]}"#,
			)
			.unwrap();
			assert!(!list.adopt_list(&incremental, &retired));
			assert!(list.adopt_list(&sync("service"), &retired));
			assert!(list.update(sync("service")).unwrap());
			assert!(list.synced && list.list_id() == "service");
			assert!(
				!list.adopt_list(&sync("another"), &retired),
				"never re-pointed once synced"
			);
			assert!(!list.update(sync("computed")).unwrap());
		}
		{
			let mut list = ActiveMembers::new(MemberSubscription {
				thread: false,
				guild: Id(1),
				channel: Id(2),
				request: 3,
				list_id: "everyone".into(),
				ranges: vec![[0, 99]],
			});
			let delays: Vec<_> = (0..6)
				.map(|retries| {
					list.retries = retries;
					list.retry_delay().as_secs()
				})
				.collect();
			assert_eq!(delays, [15, 30, 60, 120, 120, 120]);
		}
		{
			use tokio::net::TcpListener;
			use tokio_tungstenite::{
				accept_async,
				tungstenite::protocol::{CloseFrame, frame::coding::CloseCode},
			};
			timeout(Duration::from_secs(10),async {
	            let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();let endpoint=format!("ws://{}/",listener.local_addr().unwrap());
	            let (selection,receive)=watch::channel(Some(MemberSubscription {thread:false,guild:Id(1),channel:Id(2),request:7,list_id:"everyone".into(),
				ranges: vec![[0, 99]],
			}));
	            let server=async {
	                let (stream,_)=listener.accept().await.unwrap();let mut socket=accept_async(stream).await.unwrap();
	                socket.send(Frame::Text(json!({"op":10,"d":{"heartbeat_interval":1000}}).to_string().into())).await.unwrap();
	                assert!(matches!(socket.next().await,Some(Ok(Frame::Text(_)))));
	                socket.send(Frame::Text(json!({"op":0,"t":"READY","s":1,"d":{"user":{"id":"1","username":"Owner"},"session_id":"synthetic-members","resume_gateway_url":"wss://gateway.discord.gg/","guilds":[],"private_channels":[]}}).to_string().into())).await.unwrap();
	                let mut typing_ready=false;
	                let mut subscribed=false;
	                let mut switched=false;
	                let mut scrolled=false;
	                while let Some(Ok(Frame::Text(text)))=socket.next().await {
	                    let packet:serde_json::Value=serde_json::from_str(&text).unwrap();
	                    if packet["op"]==40 {socket.send(Frame::Text(json!({"op":11,"d":null}).to_string().into())).await.unwrap();continue;}
	                    assert_eq!(packet["op"],37);
	                    assert_eq!(packet["d"]["subscriptions"].as_object().unwrap().len(),1);
	                    let subscription=&packet["d"]["subscriptions"]["1"];
	                    assert_eq!(subscription["threads"],false);
	                    assert_eq!(subscription["activities"],true);
	                    assert_eq!(subscription["member_updates"],false);
	                    assert_eq!(subscription["members"],json!([]));
	                    if subscription["typing"]==false {
	                        assert!(subscribed && switched && scrolled, "unsubscribe before the scrolled range");
	                        assert_eq!(subscription["channels"],json!({}));
	                        break;
	                    }
	                    if subscription["channels"]==json!({}) && subscription["thread_member_lists"]==json!([]) {
	                        assert!(!subscribed, "cleared the open channel subscription while scrolling");
	                        typing_ready=true;
	                        continue;
	                    }
	                    assert!(typing_ready, "channel ranges before the guild typing subscription");
	                    if !subscribed {
	                        assert_eq!(subscription["typing"],true);assert_eq!(subscription["channels"],json!({"2":[[0,99]]}));subscribed=true;
	                        socket.send(Frame::Text(json!({"op":0,"t":"GUILD_MEMBER_LIST_UPDATE","s":2,"d":{"guild_id":"1","id":"everyone","member_count":1,"ops":[{"op":"SYNC","range":[0,99],"items":[{"member":{"user":{"id":"3","username":"Visible","avatar":"0123456789abcdef0123456789abcdef"}}}]}]}}).to_string().into())).await.unwrap();
	                        for (sequence,data) in [
	                            (3,json!({"guild_id":"9","user":{"id":"3"},"status":"dnd"})),
	                            (4,json!({"guild_id":"1","user":{"id":"4"},"status":"online"})),
	                            (5,json!({"guild_id":"1","user":{"id":"3"},"status":"idle","activities":[{"type":4,"state":"Synthetic live update"}]})),
	                            (6,json!({"guild_id":"1","user":{"id":"3"}})),
	                        ] {socket.send(Frame::Text(json!({"op":0,"t":"PRESENCE_UPDATE","s":sequence,"d":data}).to_string().into())).await.unwrap();}
	                    } else if !switched {
	                        assert_eq!(subscription["typing"],true);assert_eq!(subscription["channels"],json!({"4":[[0,99]]}));switched=true;
	                        // A shared list need not send another full SYNC on a channel switch.
	                    } else if !scrolled {
	                        assert_eq!(subscription["typing"],true);assert_eq!(subscription["channels"],json!({"4":[[100,199]]}));scrolled=true;
	                        socket.send(Frame::Text(json!({"op":0,"t":"GUILD_MEMBER_LIST_UPDATE","s":7,"d":{"guild_id":"1","id":"everyone","member_count":150,"ops":[{"op":"SYNC","range":[100,199],"items":[{"member":{"user":{"id":"9","username":"Later"}}}]}]}}).to_string().into())).await.unwrap();
	                    } else {panic!("unexpected member subscription after the scrolled range");}
	                }
	                socket.close(Some(CloseFrame{code:CloseCode::Library(4004),reason:"synthetic stop".into()})).await.unwrap();
	            };
	            let client=run_inner(Arc::new(SessionSecret::from_owner_input("synthetic-owner-session".into()).unwrap()),"wss://gateway.discord.gg/".into(),receive,mpsc::channel(1).1,None,|event| {
	                if let Event::Members(list)=&event {
	                    if list.ranges==vec![[100,199]] {
	                        assert_eq!(list.start,100);
	                        assert_eq!(list.channel,Id(4));
	                        assert_eq!(list.request,8);
	                        if list.freshness==Freshness::Fresh {
	                            assert_eq!(person_snap(list, 0).user.id,Id(9));
	                            selection.send(None).unwrap();
	                        }
	                    } else if list.request==8 {
	                        assert_eq!(list.channel,Id(4));
	                        assert_eq!(list.ranges,vec![[0,99]]);
	                        assert_eq!(list.freshness,Freshness::Fresh);
	                        assert_eq!(person_snap(list, 0).user.id,Id(3));
	                        assert_eq!(person_snap(list, 0).status.as_deref(),Some("idle"));
	                        selection.send(Some(MemberSubscription {thread:false,guild:Id(1),channel:Id(4),request:8,list_id:"everyone".into(),ranges:vec![[100,199]]})).unwrap();
	                    } else {
	                        assert_eq!(person_snap(list, 0).user.id,Id(3));
	                        assert_eq!(list.freshness,Freshness::Fresh);
	                        assert_eq!(list.request,7);assert_eq!(list.channel,Id(2));
	                    }
	                }
	                if let Event::MemberPresence {guild,channel,request,updates}=event {
	                    assert_eq!((guild,channel,request),(Id(1),Id(2),7));
	                    assert_eq!(updates,vec![record(3,Some("idle"),Some("Synthetic live update"))]);
	                    selection.send(Some(MemberSubscription {thread:false,guild:Id(1),channel:Id(4),request:8,list_id:"everyone".into(),
				ranges: vec![[0, 99]],
			})).unwrap();
	                }
	                Ok(())
	            },Some(&endpoint));
	            let ((),result)=tokio::join!(server,client);assert_eq!(result,Err(Failure::Expired));
	        }).await.unwrap();
		}
	}

	/// Connects to a loopback Gateway and returns the socket after READY.
	async fn synthetic_gateway(
		listener: tokio::net::TcpListener,
	) -> tokio_tungstenite::WebSocketStream<tokio::net::TcpStream> {
		let (stream, _) = listener.accept().await.unwrap();
		let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
		socket
			.send(Frame::Text(
				json!({"op":10,"d":{"heartbeat_interval":120000}})
					.to_string()
					.into(),
			))
			.await
			.unwrap();
		assert!(matches!(socket.next().await, Some(Ok(Frame::Text(_)))));
		socket.send(Frame::Text(json!({"op":0,"t":"READY","s":1,"d":{"user":{"id":"1","username":"Owner"},"session_id":"synthetic-members","resume_gateway_url":"wss://gateway.discord.gg/","guilds":[],"private_channels":[]}}).to_string().into())).await.unwrap();
		socket
	}

	/// Owner report: a large server's list loaded once, but after visiting another server it
	/// stayed on "Loading people…". The fake service models the unofficial large-server
	/// behaviour seen in owner traces: a non-empty `channels` replaces the server's ranges, an
	/// empty one changes nothing, an empty range list is a 4002 close, and SYNC is sent only for
	/// ranges the server did not already hold.
	#[tokio::test]
	async fn returning_to_a_large_server_loads_its_list_again() {
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let endpoint = format!("ws://{}/", listener.local_addr().unwrap());
		let open = |guild: u64, channel: u64, request: u64| MemberSubscription {
			thread: false,
			guild: Id(guild),
			channel: Id(channel),
			request,
			list_id: "everyone".into(),
			ranges: vec![[0, 99]],
		};
		let (selection, receive) = watch::channel(Some(open(1, 10, 1)));
		let rejected = Arc::new(std::sync::atomic::AtomicBool::new(false));
		let server = tokio::spawn({
			let rejected = rejected.clone();
			async move {
				let mut socket = synthetic_gateway(listener).await;
				let mut typing = std::collections::BTreeSet::<String>::new();
				let mut held = BTreeMap::<String, Vec<serde_json::Value>>::new();
				let mut sequence = 2;
				while let Some(Ok(Frame::Text(text))) = socket.next().await {
					let packet: serde_json::Value = serde_json::from_str(&text).unwrap();
					if packet["op"] == 40 {
						let _ = socket
							.send(Frame::Text(json!({"op":11,"d":null}).to_string().into()))
							.await;
						continue;
					}
					for (guild, subscription) in packet["d"]["subscriptions"].as_object().unwrap() {
						let channels = subscription["channels"].as_object().unwrap();
						if channels.values().any(|ranges| ranges == &json!([])) {
							rejected.store(true, std::sync::atomic::Ordering::Relaxed);
							let _ = socket.close(None).await;
							return;
						}
						let was_subscribed = typing.contains(guild);
						if subscription["typing"] == true {
							typing.insert(guild.clone());
						} else {
							typing.remove(guild);
						}
						if !was_subscribed || channels.is_empty() {
							continue;
						}
						let ranges: Vec<_> = channels
							.values()
							.flat_map(|ranges| ranges.as_array().unwrap().clone())
							.collect();
						let before = held
							.insert(guild.clone(), ranges.clone())
							.unwrap_or_default();
						for range in ranges.iter().filter(|range| !before.contains(range)) {
							let user = if range != &json!([0, 99]) {
								"999"
							} else if guild == "1" {
								"100"
							} else {
								"200"
							};
							let _ = socket.send(Frame::Text(json!({"op":0,"t":"GUILD_MEMBER_LIST_UPDATE","s":sequence,"d":{"guild_id":guild,"id":"everyone","member_count":1,"ops":[{"op":"SYNC","range":range,"items":[{"member":{"user":{"id":user,"username":"Synthetic"}}}]}]}}).to_string().into())).await;
							sequence += 1;
						}
					}
				}
			}
		});
		let (done, finished) = tokio::sync::oneshot::channel();
		let done = std::cell::Cell::new(Some(done));
		let client = run_inner(
			Arc::new(SessionSecret::from_owner_input("synthetic-owner-session".into()).unwrap()),
			"wss://gateway.discord.gg/".into(),
			receive,
			mpsc::channel(1).1,
			None,
			|event| {
				if let Event::Members(list) = &event
					&& list.freshness == Freshness::Fresh
				{
					// Another channel sharing the list, another server, then the first channel.
					match list.request {
						1 => selection.send(Some(open(1, 11, 2))).unwrap(),
						2 => selection.send(Some(open(2, 20, 3))).unwrap(),
						3 => selection.send(Some(open(1, 10, 4))).unwrap(),
						4 => {
							assert_eq!(person_snap(list, 0).user.id, Id(100));
							if let Some(done) = done.take() {
								let _ = done.send(());
							}
						}
						_ => {}
					}
				}
				Ok(())
			},
			Some(&endpoint),
		);
		let loaded = tokio::select! {
			result = client => Err(format!("gateway stopped: {result:?}")),
			loaded = timeout(Duration::from_secs(5), finished) => loaded.map_err(|_| "the return visit stayed loading".to_owned()),
		};
		assert!(
			!rejected.load(std::sync::atomic::Ordering::Relaxed),
			"sent an empty range list, which Discord closes with 4002"
		);
		loaded.unwrap().unwrap();
		server.abort();
	}

	/// A list Discord never answered is reset after 15 seconds. The reset must move the ranges
	/// away before asking again; asking for ranges Discord still holds gets no SYNC.
	#[tokio::test]
	async fn stalled_list_reset_moves_ranges_and_loads() {
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let endpoint = format!("ws://{}/", listener.local_addr().unwrap());
		let (_selection, receive) = watch::channel(Some(MemberSubscription {
			thread: false,
			guild: Id(1),
			channel: Id(2),
			request: 1,
			list_id: "everyone".into(),
			ranges: vec![[0, 99]],
		}));
		let (first, requested_once) = tokio::sync::oneshot::channel();
		let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
		let server = tokio::spawn({
			let requests = requests.clone();
			async move {
				let mut socket = synthetic_gateway(listener).await;
				let mut first = Some(first);
				while let Some(Ok(Frame::Text(text))) = socket.next().await {
					let packet: serde_json::Value = serde_json::from_str(&text).unwrap();
					if packet["op"] == 40 {
						let _ = socket
							.send(Frame::Text(json!({"op":11,"d":null}).to_string().into()))
							.await;
						continue;
					}
					let channels = &packet["d"]["subscriptions"]["1"]["channels"];
					if channels == &json!({}) {
						continue;
					}
					// The first request is lost; only a request after the away window is answered.
					let answer = {
						let mut requested = requests.lock().unwrap();
						requested.push(channels["2"].clone());
						requested.len() >= 3
							&& requested[requested.len() - 2] == json!([[100, 199]])
					};
					if let Some(first) = first.take() {
						let _ = first.send(());
					}
					if answer {
						let _ = socket.send(Frame::Text(json!({"op":0,"t":"GUILD_MEMBER_LIST_UPDATE","s":2,"d":{"guild_id":"1","id":"everyone","member_count":1,"ops":[{"op":"SYNC","range":[0,99],"items":[{"member":{"user":{"id":"100","username":"Synthetic"}}}]}]}}).to_string().into())).await;
					}
				}
			}
		});
		let (done, finished) = tokio::sync::oneshot::channel();
		let done = std::cell::Cell::new(Some(done));
		let client = run_inner(
			Arc::new(SessionSecret::from_owner_input("synthetic-owner-session".into()).unwrap()),
			"wss://gateway.discord.gg/".into(),
			receive,
			mpsc::channel(1).1,
			None,
			|event| {
				if let Event::Members(list) = &event
					&& list.freshness == Freshness::Fresh
					&& let Some(done) = done.take()
				{
					assert_eq!(person_snap(list, 0).user.id, Id(100));
					let _ = done.send(());
				}
				Ok(())
			},
			Some(&endpoint),
		);
		// Real time until the first request is in; then one manual jump past the reset. A clock
		// paused from the start lets the client run resets ahead of the socket.
		let reset = async {
			requested_once.await.unwrap();
			tokio::time::pause();
			tokio::time::advance(Duration::from_secs(16)).await;
			tokio::time::resume();
			timeout(Duration::from_secs(10), finished).await
		};
		let loaded = tokio::select! {
			result = client => Err(format!("gateway stopped: {result:?}")),
			loaded = reset => loaded.map_err(|_| "the reset never loaded the list".to_owned()),
		};
		server.abort();
		loaded.unwrap().unwrap();
		// The reset sends the away window, then the requested rows again.
		assert_eq!(
			requests.lock().unwrap()[..3],
			[json!([[0, 99]]), json!([[100, 199]]), json!([[0, 99]])]
		);
	}
}

#[cfg(debug_assertions)]
pub use member_search::debug_check as debug_member_search_check;

#[cfg(debug_assertions)]
pub use voice::debug_voice_state_retry_check;
