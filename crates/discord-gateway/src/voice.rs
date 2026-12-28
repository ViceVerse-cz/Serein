//! Guild voice signaling and unofficial DM calls. Never joins on incoming events or reconnect.
use client_core::{
	Event,
	auth::Failure,
	screen,
	voice::{self, Command, Participant, RosterEntry, Secret},
};
use discord_protocol::{
	CallDto, ChannelInfoDto, GuildDto, UserDto, VoiceChannelStartTimeDto, VoiceMemberDto,
	VoiceServerDto, VoiceStateDto, decode, stream,
};
use model::{Id, Member, User};
use serde_json::json;
use std::{collections::BTreeMap, time::Duration};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message as Frame;
use zeroize::Zeroizing;

/// Rapid mute/deafen toggles inside this window collapse into one voice state update.
const STATE_COALESCE: Duration = Duration::from_millis(120);

// Keep the original echo window independent of the number of watch slots.
const STOP_HISTORY: usize = 8;

struct StreamAttempt {
	channel: Id,
	request: u64,
	stream_request: u64,
	key: String,
	created: Option<(Id, Id)>,
	departing: bool,
}
/// One explicitly requested view of another participant's stream (unofficial opcode 20).
struct WatchAttempt {
	channel: Id,
	request: u64,
	stream_request: u64,
	streamer: Id,
	key: String,
	created: Option<(Id, Id)>,
}

/// How long a voice server that came before its move may still be replayed for the move. It
/// matches the desktop's wait for a move after a server change.
const EARLY_SERVER: std::time::Duration = std::time::Duration::from_secs(2);
const EARLY_SERVERS: usize = 4;

struct EarlyServer {
	at: Instant,
	/// The channel Discord named for it; guild updates usually name none.
	channel: Option<Id>,
	token: Secret,
	endpoint: Option<String>,
}

#[derive(Default)]
pub(super) struct Calls {
	pub(super) allowed: BTreeMap<Id, Option<Id>>,
	pub(super) active: Option<(Id, u64)>,
	active_guild: Option<Id>,
	// One validated, redacted/zeroizing candidate; ownership requires transport confirmation.
	active_session: Option<Secret>,
	// A candidate is replaceable until this device authenticates its voice transport.
	session_confirmed: bool,
	negotiation_revision: u64,
	negotiation_server: Option<(Secret, Option<String>)>,
	/// Voice servers that came for the confirmed session and may belong to a move Discord has
	/// not reported yet: an admin move can name its new server first (unverified order). One
	/// per named channel plus one named for none, at most [`EARLY_SERVERS`]. A move within
	/// [`EARLY_SERVER`] takes the one named for its channel, else the unnamed one.
	early_servers: Vec<EarlyServer>,
	muted: bool,
	deafened: bool,
	camera: bool,
	/// Last `(self_mute, self_deaf, self_video)` handed to the wire, and when.
	/// The socket owner rolls this back with `state_send_failed` if sending fails.
	sent_state: Option<((bool, bool, bool), Instant)>,
	/// A coalesced mute/deafen change is sent when this passes; only the newest state goes out.
	pub(super) state_deadline: Option<Instant>,
	departing: Option<(Id, u64)>,
	departing_guild: Option<Id>,
	departing_session: Option<Secret>,
	pub(super) departure_deadline: Option<Instant>,
	/// An expired departure a later join replaced, kept until Discord shows that join, so a
	/// late acknowledgement ends the old call and never the new one.
	superseded: Option<(Id, u64, Option<Id>)>,
	stream: Option<StreamAttempt>,
	watches: Vec<WatchAttempt>,
	/// One entry per stop packet sent for a key this device stopped watching itself;
	/// their echoed deletes must not read as the participant ending their share.
	/// Duplicate keys are kept (each stop echoes once), bounded, oldest dropped first.
	stopped_watches: Vec<String>,
	/// The newest stop packet whose send the socket owner has not confirmed yet,
	/// and the oldest entry it evicted to make room. The owner calls
	/// `watch_stop_sent` after a successful send and `watch_stop_send_failed` to
	/// roll that packet's entry back when the send fails, since Discord cannot
	/// echo a stop it never received; a rollback also restores the entry its own
	/// addition evicted. Earlier confirmed entries for the same key stay.
	unconfirmed_stop: Option<(String, Option<String>)>,
	// Optional metadata, retained until READY_SUPPLEMENTAL or reset within the roster budget.
	// Overflow leaves participants using the existing user-ID fallback.
	pub(super) users: BTreeMap<Id, User>,
}
impl Calls {
	/// The gateway socket dropped. A RESUME keeps Discord's voice state, so the joined call
	/// and its mute flags survive; only an unacknowledged hangup is abandoned.
	pub(super) fn disconnected(&mut self) {
		self.departing = None;
		self.departing_session = None;
		self.departure_deadline = None;
		self.superseded = None;
		self.unconfirmed_stop = None;
		self.users.clear();
	}
	/// A fresh READY: Discord dropped every voice state bound to the previous session.
	pub(super) fn session_reset(&mut self) {
		self.active = None;
		self.active_guild = None;
		self.active_session = None;
		self.negotiation_server = None;
		self.early_servers.clear();
		self.session_confirmed = false;
		self.muted = false;
		self.deafened = false;
		self.camera = false;
		self.sent_state = None;
		self.state_deadline = None;
		self.departing = None;
		self.departing_session = None;
		self.departure_deadline = None;
		self.superseded = None;
		self.stream = None;
		self.watches.clear();
		self.stopped_watches.clear();
		self.unconfirmed_stop = None;
		self.users.clear();
	}
	pub(super) fn invalidate(&mut self, channel: Id) {
		self.allowed.remove(&channel);
		if self.active.is_some_and(|(active, _)| active == channel) {
			self.active = None;
			self.active_guild = None;
			self.active_session = None;
			self.negotiation_server = None;
			self.early_servers.clear();
			self.session_confirmed = false;
			self.stream = None;
			self.watches.clear();
			self.stopped_watches.clear();
			self.unconfirmed_stop = None;
			self.camera = false;
		}
	}
	pub(super) fn has_call(&self) -> bool {
		self.active.is_some() || self.departing.is_some()
	}

	pub(super) fn departure_expired(&mut self) -> Option<Event> {
		self.departure_deadline = None;
		self.departing.map(|(channel, request)| {
			Event::Voice(voice::Event::Failed {
				channel,
				request,
				message: "Discord did not acknowledge hangup",
			})
		})
	}
	pub(super) fn remember_users(&mut self, users: Vec<UserDto>) {
		self.users.clear();
		let mut bytes = 0;
		for user in users {
			if self.users.len() == voice::MAX_ROSTER {
				break;
			}
			if user.id.0 == 0 || self.users.contains_key(&user.id) {
				continue;
			}
			let user = user.into_model();
			let added = size_of::<User>() + user.heap_bytes();
			if bytes + added <= voice::MAX_ROSTER_BYTES {
				bytes += added;
				self.users.insert(user.id, user);
			}
		}
	}
	fn members(&self, members: Vec<VoiceMemberDto>) -> BTreeMap<Id, Member> {
		let mut retained = BTreeMap::new();
		let mut bytes = 0;
		for member in members {
			if retained.len() == voice::MAX_ROSTER {
				break;
			}
			let Some(member) = self.member(member) else {
				continue;
			};
			if member.user.id.0 == 0 || retained.contains_key(&member.user.id) {
				continue;
			}
			let added = member.bytes();
			if bytes + added <= voice::MAX_ROSTER_BYTES {
				bytes += added;
				retained.insert(member.user.id, member);
			}
		}
		retained
	}
	fn member(&self, member: VoiceMemberDto) -> Option<Member> {
		Some(Member {
			roles: vec![],
			user: member
				.user
				.map(UserDto::into_model)
				.or_else(|| member.user_id.and_then(|id| self.users.get(&id).cloned()))?,
			nick: member.nick.map(|n| n.chars().take(128).collect()),
			status: None,
			custom_status: None,
			activities: vec![],
			clients: model::ClientPlatforms::default(),
		})
	}
	/// Passive roster for one guild. Rows past the count or byte bound are dropped rather than
	/// failing sign-in; the roster is display-only and refreshes on reconnect.
	///
	/// Identify asks for the split READY, so guild payloads leave their voice states out and
	/// READY_SUPPLEMENTAL has them (unofficial). One without any is partial: it says nothing
	/// about who is in voice, and must not clear the people already listed.
	pub(super) fn snapshot(&self, guild: &mut GuildDto, partial: bool) -> Event {
		let partial = partial || guild.voice_states.is_empty();
		let members = self.members(std::mem::take(&mut guild.members));
		let mut participants = Vec::new();
		let mut bytes = 0;
		for mut state in std::mem::take(&mut guild.voice_states) {
			let _secret = state.session_id.take().map(Zeroizing::new);
			let Some(channel) = state.channel_id else {
				continue;
			};
			if self.allowed.get(&channel) != Some(&Some(guild.id)) {
				continue;
			}
			if participants.len() == voice::MAX_ROSTER {
				break;
			}
			let participant = participant(&state);
			let member = state
				.member
				.and_then(|m| self.member(m))
				.or_else(|| members.get(&state.user_id).cloned());
			let entry = RosterEntry {
				guild: guild.id,
				channel,
				participant,
				member,
			};
			if bytes + entry.bytes() > voice::MAX_ROSTER_BYTES {
				continue;
			}
			bytes += entry.bytes();
			participants.push(entry);
		}
		Event::Voice(voice::Event::Snapshot {
			partial,
			guild: Some(guild.id),
			participants,
		})
	}
	pub(super) fn stage_snapshot(&self, guild: &mut GuildDto) -> (Event, bool) {
		let mut instances = Vec::new();
		let mut bytes = 0;
		let mut skipped = false;
		for dto in std::mem::take(&mut guild.stage_instances) {
			if self.allowed.get(&dto.channel_id) != Some(&Some(guild.id)) {
				skipped = true;
				continue;
			}
			let Some(inst) = dto.into_model() else {
				skipped = true;
				continue;
			};
			if inst.guild_id != guild.id || !inst.valid() {
				skipped = true;
				continue;
			}
			if instances.len() >= model::MAX_STAGE_INSTANCES
				|| bytes + inst.bytes() > model::MAX_STAGE_INSTANCES_BYTES
			{
				skipped = true;
				break;
			}
			bytes += inst.bytes();
			instances.push(inst);
		}
		(
			Event::Voice(voice::Event::StageSnapshot {
				guild: Some(guild.id),
				instances,
			}),
			skipped,
		)
	}
	pub(super) fn passive(
		&mut self,
		mut update: discord_protocol::PassiveVoiceUpdate,
		owner: Option<Id>,
		emit: &impl Fn(Event) -> Result<(), Failure>,
	) -> Result<(), Failure> {
		if update.updated_voice_states.len() + update.removed_voice_states.len() > voice::MAX_ROSTER
		{
			return Err(Failure::Capacity);
		}
		let Some(guild) = update.guild_id else {
			return if update.updated_voice_states.is_empty()
				&& update.removed_voice_states.is_empty()
			{
				Ok(())
			} else {
				Err(Failure::Protocol)
			};
		};
		let members = self.members(update.updated_members);
		for mut state in update.updated_voice_states.drain(..) {
			state.guild_id = Some(guild);
			let member = members.get(&state.user_id).cloned();
			self.state(state, member, owner, emit)?;
		}
		for user in update.removed_voice_states {
			self.state(
				VoiceStateDto {
					guild_id: Some(guild),
					channel_id: None,
					user_id: user,
					member: None,
					session_id: None,
					self_mute: false,
					self_deaf: false,
					mute: false,
					deaf: false,
					suppress: false,
					request_to_speak_timestamp: None,
					self_video: false,
					self_stream: false,
				},
				None,
				owner,
				emit,
			)?;
		}
		Ok(())
	}
	/// Replaces the early server kept for the same channel; the oldest goes when full.
	fn keep_early_server(&mut self, server: EarlyServer) {
		self.early_servers
			.retain(|kept| kept.channel != server.channel);
		if self.early_servers.len() == EARLY_SERVERS {
			self.early_servers.remove(0);
		}
		self.early_servers.push(server);
	}
	pub(super) fn confirm_session(
		&mut self,
		channel: Id,
		request: u64,
		revision: u64,
	) -> Option<Event> {
		if self.active != Some((channel, request))
			|| self.allowed.get(&channel) != Some(&self.active_guild)
			|| self.active_session.is_none()
			|| self
				.negotiation_server
				.as_ref()
				.is_none_or(|(_, endpoint)| endpoint.is_none())
			|| self.negotiation_revision != revision
		{
			return None;
		}
		self.session_confirmed = true;
		self.early_servers.clear();
		Some(Event::Voice(voice::Event::SessionConfirmed {
			channel,
			request,
			revision,
		}))
	}
	pub(super) fn packet(&mut self, command: Command) -> Result<Option<Frame>, Failure> {
		let (channel, guild) = match command {
			Command::Sync { channel } => {
				if self.allowed.get(&channel) != Some(&None) {
					return Ok(None);
				}
				// Unofficial opcode 13 requests existing call state; it never joins or rings.
				return Ok(Some(Frame::Text(
					json!({"op":13,"d":{"channel_id":channel}})
						.to_string()
						.into(),
				)));
			}
			Command::Join {
				channel,
				request,
				mute,
				deaf,
				..
			} => {
				let guild = *self.allowed.get(&channel).ok_or(Failure::Protocol)?;
				// A join for a channel this account is already in changes nothing on Discord's
				// side and returns no voice credentials, so a rejoin leaves first and comes back
				// through this branch only once the departure is confirmed.
				// A departure Discord never acknowledged stops blocking once it expires, or
				// every later join would fail until the gateway reconnects.
				if self.active.is_some_and(|(active, _)| active != channel)
					|| (self.departing.is_some() && self.departure_deadline.is_some())
				{
					return Err(Failure::Protocol);
				}
				if let Some((channel, request)) = self.departing.take() {
					self.superseded = Some((channel, request, self.departing_guild));
				}
				self.departing_session = None;
				self.active = Some((channel, request));
				self.stream = None;
				self.watches.clear();
				// Stop records belong to the previous call; a stale one must not
				// suppress a genuine delete after rejoining.
				self.stopped_watches.clear();
				self.unconfirmed_stop = None;
				self.active_guild = guild;
				self.active_session = None;
				self.negotiation_server = None;
				self.early_servers.clear();
				self.session_confirmed = false;
				self.muted = mute || deaf;
				self.deafened = deaf;
				self.camera = false;
				(Some(channel), guild)
			}
			Command::AbandonSession { channel, request } => {
				if self.active == Some((channel, request)) {
					self.active = None;
					self.active_guild = None;
					self.active_session = None;
					self.negotiation_server = None;
					self.early_servers.clear();
					self.session_confirmed = false;
					self.stream = None;
					self.watches.clear();
					self.stopped_watches.clear();
					self.unconfirmed_stop = None;
					self.camera = false;
				}
				return Ok(None);
			}
			Command::Leave { channel, request } => {
				if self.active != Some((channel, request)) {
					// A repeated leave for a call that is already departing still reaches
					// Discord: the first acknowledgement may have been lost, and a second opcode 4
					// with no channel is harmless.
					if self.departing == Some((channel, request)) {
						self.departure_deadline = Some(Instant::now() + Duration::from_secs(10));
						return Ok(Some(self.state_frame(None, self.departing_guild)));
					}
					return Ok(None);
				}
				self.departing = self.active.take();
				self.departing_session = self
					.active_session
					.take()
					.filter(|_| self.session_confirmed);
				self.session_confirmed = false;
				self.negotiation_server = None;
				self.early_servers.clear();
				self.departing_guild = self.active_guild;
				self.departure_deadline = Some(Instant::now() + Duration::from_secs(10));
				self.stream = None;
				self.watches.clear();
				self.muted = true;
				self.deafened = true;
				self.camera = false;
				(None, self.active_guild)
			}
			Command::SetMute {
				channel,
				request,
				mute,
				deaf,
			} => {
				if self.active != Some((channel, request)) {
					return Ok(None);
				}
				if self.allowed.get(&channel) != Some(&self.active_guild) {
					return Err(Failure::Forbidden);
				}
				self.muted = mute || deaf;
				self.deafened = deaf;
				// Idempotent against what Discord already has; a burst waits for the window.
				match self.sent_state {
					Some((sent, _)) if sent == (self.muted, self.deafened, self.camera) => {
						self.state_deadline = None;
						return Ok(None);
					}
					Some((_, at)) if at.elapsed() < STATE_COALESCE => {
						self.state_deadline.get_or_insert(at + STATE_COALESCE);
						return Ok(None);
					}
					_ => {}
				}
				(Some(channel), self.active_guild)
			}
			Command::SetCamera {
				channel,
				request,
				enabled,
			} => {
				if self.active != Some((channel, request)) {
					return Ok(None);
				}
				if enabled && self.allowed.get(&channel) != Some(&self.active_guild) {
					return Err(Failure::Forbidden);
				}
				self.camera = enabled;
				(Some(channel), self.active_guild)
			}
			Command::ConfirmSession { .. }
			| Command::StartStream { .. }
			| Command::StopStream { .. }
			| Command::WatchStream { .. }
			| Command::StopWatching { .. }
			| Command::Decline { .. }
			| Command::Ring { .. }
			| Command::RingRecipient { .. } => return Ok(None),
		};
		Ok(Some(self.state_frame(channel, guild)))
	}
	fn state_frame(&mut self, channel: Option<Id>, guild: Option<Id>) -> Frame {
		self.sent_state = Some(((self.muted, self.deafened, self.camera), Instant::now()));
		self.state_deadline = None;
		Frame::Text(json!({"op":4,"d":{"guild_id":guild,"channel_id":channel,"self_mute":self.muted,"self_deaf":self.deafened,"self_video":self.camera}}).to_string().into())
	}
	/// Preserve a failed active-call update for the next resumed socket. A fresh READY
	/// clears this together with the old call, so it never causes an automatic rejoin.
	pub(super) fn state_send_failed(&mut self) {
		self.sent_state = None;
		self.state_deadline = self.active.map(|_| Instant::now());
	}
	/// The stop packet reached Discord, so its echoed delete may be suppressed.
	pub(super) fn watch_stop_sent(&mut self) {
		self.unconfirmed_stop = None;
	}
	/// The stop packet never reached Discord, so no echo will follow: drop its entry
	/// or a later genuine delete would be mistaken for the echo and suppressed.
	pub(super) fn watch_stop_send_failed(&mut self) {
		// Rolling back removes only this packet's entry (the newest one for the key);
		// earlier confirmed stops for the same key keep their suppression. It also
		// restores the oldest entry this stop evicted to make room.
		if let Some((key, evicted)) = self.unconfirmed_stop.take() {
			if let Some(index) = self
				.stopped_watches
				.iter()
				.rposition(|stopped| stopped == &key)
			{
				self.stopped_watches.remove(index);
			}
			if let Some(evicted) = evicted {
				self.stopped_watches.insert(0, evicted);
			}
		}
	}
	/// Sends the newest coalesced mute/deafen state, unless it already matches the wire.
	pub(super) fn flush_state(&mut self) -> Option<Frame> {
		self.state_deadline = None;
		let (channel, _) = self.active?;
		if self.allowed.get(&channel) != Some(&self.active_guild)
			|| self
				.sent_state
				.is_some_and(|(sent, _)| sent == (self.muted, self.deafened, self.camera))
		{
			return None;
		}
		Some(self.state_frame(Some(channel), self.active_guild))
	}
	pub(super) fn channel_info_packet(&self, channel: Id) -> Option<Frame> {
		let guild = self.active_guild?;
		(self.active.is_some_and(|(active, _)| active == channel)
			&& self.allowed.get(&channel) == Some(&Some(guild)))
		.then(|| {
			Frame::Text(
				json!({"op":43,"d":{"guild_id":guild,"fields":["voice_start_time"]}})
					.to_string()
					.into(),
			)
		})
	}
	fn channel_started(
		&self,
		guild: Id,
		channel: Id,
		unix_seconds: Option<u64>,
		emit: &impl Fn(Event) -> Result<(), Failure>,
	) -> Result<(), Failure> {
		if self.active.is_some_and(|(active, _)| active == channel)
			&& self.active_guild == Some(guild)
			&& self.allowed.get(&channel) == Some(&Some(guild))
		{
			emit(Event::Voice(voice::Event::ChannelStarted {
				guild,
				channel,
				unix_seconds,
			}))?;
		}
		Ok(())
	}
	pub(super) fn stream_packet(
		&mut self,
		command: Command,
		owner: Option<Id>,
	) -> Result<Option<Frame>, Failure> {
		match command {
			Command::StartStream {
				channel,
				request,
				stream_request,
			} => {
				let owner = owner.filter(|id| id.0 != 0).ok_or(Failure::Protocol)?;
				if self.stream.is_some()
					|| self.active != Some((channel, request))
					|| self.allowed.get(&channel) != Some(&self.active_guild)
				{
					return Err(Failure::Forbidden);
				}
				let (kind, key) = self.active_guild.map_or_else(
					|| ("call", format!("call:{channel}:{owner}")),
					|guild| ("guild", format!("guild:{guild}:{channel}:{owner}")),
				);
				self.stream = Some(StreamAttempt {
					channel,
					request,
					stream_request,
					key,
					created: None,
					departing: false,
				});
				Ok(Some(Frame::Text(
					json!({"op":18,"d":{"type":kind,"guild_id":self.active_guild,"channel_id":channel,"preferred_region":null}})
						.to_string()
						.into(),
				)))
			}
			Command::WatchStream {
				channel,
				request,
				stream_request,
				streamer,
			} => {
				let existing = self
					.watches
					.iter()
					.position(|watch| watch.streamer == streamer);
				if (existing.is_none() && self.watches.len() >= voice::MAX_WATCHED_STREAMS)
					|| self.watches.iter().any(|watch| {
						watch.streamer != streamer && watch.stream_request == stream_request
					})
					|| self.active != Some((channel, request))
					|| self.allowed.get(&channel) != Some(&self.active_guild)
					|| streamer.0 == 0
					|| owner == Some(streamer)
				{
					return Err(Failure::Forbidden);
				}
				let key = self.active_guild.map_or_else(
					|| format!("call:{channel}:{streamer}"),
					|guild| format!("guild:{guild}:{channel}:{streamer}"),
				);
				let packet = json!({"op":20,"d":{"stream_key":key}});
				let watch = WatchAttempt {
					channel,
					request,
					stream_request,
					streamer,
					key,
					created: None,
				};
				if let Some(index) = existing {
					self.watches[index] = watch;
				} else {
					self.watches.push(watch);
				}
				Ok(Some(Frame::Text(packet.to_string().into())))
			}
			Command::StopWatching {
				channel,
				request,
				stream_request,
			} => {
				let Some(index) = self.watches.iter().position(|watch| {
					(watch.channel, watch.request, watch.stream_request)
						== (channel, request, stream_request)
				}) else {
					return Ok(None);
				};
				let key = self.watches.remove(index).key;
				// The delete Discord echoes for this stop ends only our view; remember
				// one entry per stop packet so each echo consumes exactly one entry,
				// even after a rewatch of the same key between stops.
				let mut evicted = None;
				if self.stopped_watches.len() >= STOP_HISTORY {
					evicted = Some(self.stopped_watches.remove(0));
				}
				self.stopped_watches.push(key.clone());
				self.unconfirmed_stop = Some((key.clone(), evicted));
				Ok(Some(Frame::Text(
					json!({"op":19,"d":{"stream_key":key}}).to_string().into(),
				)))
			}
			Command::StopStream {
				channel,
				request,
				stream_request,
			} => {
				let Some(stream) = &mut self.stream else {
					return Ok(None);
				};
				if (stream.channel, stream.request, stream.stream_request)
					!= (channel, request, stream_request)
					|| stream.departing
				{
					return Ok(None);
				}
				stream.departing = true;
				Ok(Some(Frame::Text(
					json!({"op":19,"d":{"stream_key":stream.key}})
						.to_string()
						.into(),
				)))
			}
			_ => Ok(None),
		}
	}
	fn emit_stream(
		&self,
		event: screen::Event,
		emit: &impl Fn(Event) -> Result<(), Failure>,
	) -> Result<(), Failure> {
		if let Some(stream) = &self.stream {
			emit(Event::Voice(voice::Event::Stream {
				channel: stream.channel,
				request: stream.request,
				stream_request: stream.stream_request,
				event,
			}))?;
		}
		Ok(())
	}
	/// Emit a watch outcome. A failure also releases the slot so the viewer can retry.
	fn emit_watch(
		&mut self,
		index: usize,
		event: screen::Event,
		emit: &impl Fn(Event) -> Result<(), Failure>,
	) -> Result<(), Failure> {
		let ended = matches!(
			event,
			screen::Event::Failed(_) | screen::Event::Deleted { .. }
		);
		{
			let watch = &self.watches[index];
			emit(Event::Voice(voice::Event::Watch {
				channel: watch.channel,
				request: watch.request,
				stream_request: watch.stream_request,
				streamer: watch.streamer,
				event,
			}))?;
		}
		if ended {
			self.watches.remove(index);
		}
		Ok(())
	}
	fn watch_dispatch(
		&mut self,
		index: usize,
		kind: &str,
		data: &[u8],
		emit: &impl Fn(Event) -> Result<(), Failure>,
	) -> Result<(), Failure> {
		match kind {
			"STREAM_CREATE" => {
				let Ok(created) = decode::<stream::Created>(data) else {
					return self.emit_watch(
						index,
						screen::Event::Failed("Discord sent invalid stream setup"),
						emit,
					);
				};
				let ids = (
					created.rtc_server_id,
					created.rtc_channel_id.unwrap_or(created.rtc_server_id),
				);
				match self.watches[index].created {
					Some(previous) if previous != ids => self.emit_watch(
						index,
						screen::Event::Failed("Discord changed the stream connection identity"),
						emit,
					)?,
					Some(_) => {}
					None => {
						self.watches[index].created = Some(ids);
						self.emit_watch(
							index,
							screen::Event::Created {
								rtc_server: ids.0,
								rtc_channel: ids.1,
							},
							emit,
						)?;
					}
				}
			}
			"STREAM_SERVER_UPDATE" => {
				let Ok(mut server) = decode::<stream::ServerUpdate>(data) else {
					return self.emit_watch(
						index,
						screen::Event::Failed("Discord sent invalid stream server data"),
						emit,
					);
				};
				if server.token.len() > 2048
					|| server
						.endpoint
						.as_ref()
						.is_some_and(|endpoint| endpoint.len() > 512)
				{
					return self.emit_watch(
						index,
						screen::Event::Failed("Discord sent oversized stream server data"),
						emit,
					);
				}
				let token = Zeroizing::new(std::mem::take(&mut server.token));
				let Ok(token) = Secret::new(token.to_string()) else {
					return self.emit_watch(
						index,
						screen::Event::Failed("Discord sent invalid stream server data"),
						emit,
					);
				};
				self.emit_watch(
					index,
					screen::Event::Server {
						token: Some(token),
						endpoint: server.endpoint,
					},
					emit,
				)?;
			}
			"STREAM_DELETE" => {
				let reason = decode::<stream::Deleted>(data)
					.ok()
					.and_then(|deleted| deletion_reason(deleted.reason.as_deref()));
				self.emit_watch(index, screen::Event::Deleted { reason }, emit)?;
			}
			_ => {}
		}
		Ok(())
	}
	fn stream_dispatch(
		&mut self,
		kind: &str,
		data: &[u8],
		emit: &impl Fn(Event) -> Result<(), Failure>,
	) -> Result<(), Failure> {
		let Ok(key) = decode::<stream::Key>(data) else {
			return Ok(());
		};
		// A delete echoing our own stop ends only our view, not their share: consume
		// it before it can reach a watch of the same key started after we stopped.
		// The record survives creations: a creation arriving after we stopped (the
		// watch request was still in flight) must not disarm it, or the stop's echo
		// would then hide the still-running share. An explicit terminal reason is
		// never our echo, so it clears the participant. Guild keys share this path:
		// `self_stream` repeats the share on voice-state updates, so a stop echo
		// routed to a fresh watch would end the view the user just reopened.
		if kind == "STREAM_DELETE" {
			let terminal = decode::<stream::Deleted>(data)
				.ok()
				.and_then(|deleted| deleted.reason)
				.is_some_and(|reason| {
					matches!(
						reason.as_str(),
						"stream_ended"
							| "stream_full"
							| "unauthorized"
							| "safety_guidelines_violated"
							| "session_terminated"
					)
				});
			let stopped = !terminal
				&& self
					.stopped_watches
					.iter()
					.position(|stopped| stopped == &key.stream_key)
					.is_some_and(|index| {
						self.stopped_watches.remove(index);
						// Only an echo inside the live call is suppressed. After leaving,
						// the record merely retires: the update below still emits, and the
						// stale record cannot swallow a genuine delete in a later call.
						key.target().is_some_and(|(_, channel, _)| {
							self.active.is_some_and(|(active, _)| active == channel)
						})
					});
			if terminal {
				self.stopped_watches
					.retain(|stopped| stopped != &key.stream_key);
			}
			if stopped {
				self.watches.retain(|watch| {
					self.active == Some((watch.channel, watch.request))
						&& self.allowed.get(&watch.channel) == Some(&self.active_guild)
				});
				return Ok(());
			}
		}
		// A stream in this call names its owner even when this device neither streams nor
		// watches it; private calls give no `self_stream` on their participants. A creation
		// needs the joined call, while a deletion also clears the retained membership of a
		// call this device already left.
		if let Some((guild, channel, user)) = key.target()
			&& guild.is_none()
			&& self.allowed.get(&channel) == Some(&None)
			&& match kind {
				"STREAM_CREATE" => self.active.is_some_and(|(active, _)| active == channel),
				"STREAM_DELETE" => true,
				_ => false,
			} {
			emit(Event::Voice(voice::Event::ParticipantStream {
				channel,
				user,
				streaming: kind == "STREAM_CREATE",
			}))?;
		}
		self.watches.retain(|watch| {
			self.active == Some((watch.channel, watch.request))
				&& self.allowed.get(&watch.channel) == Some(&self.active_guild)
		});
		if key.stream_key.len() <= 128
			&& let Some(index) = self
				.watches
				.iter()
				.position(|watch| watch.key == key.stream_key)
		{
			return self.watch_dispatch(index, kind, data, emit);
		}
		if let Some(stream) = &self.stream
			&& (self.active != Some((stream.channel, stream.request))
				|| self.allowed.get(&stream.channel) != Some(&self.active_guild))
		{
			self.stream = None;
			self.watches.clear();
			return Ok(());
		}
		if key.stream_key.len() > 128
			|| self
				.stream
				.as_ref()
				.is_none_or(|stream| stream.key != key.stream_key)
		{
			return Ok(());
		}
		if kind != "STREAM_DELETE" && self.stream.as_ref().is_some_and(|stream| stream.departing) {
			return Ok(());
		}
		match kind {
			"STREAM_CREATE" => {
				let Ok(created) = decode::<stream::Created>(data) else {
					return self.emit_stream(
						screen::Event::Failed("Discord sent invalid screen-share setup"),
						emit,
					);
				};
				let Some(rtc_channel) = created.rtc_channel_id else {
					return self.emit_stream(
						screen::Event::Failed("Discord sent invalid screen-share setup"),
						emit,
					);
				};
				let ids = (created.rtc_server_id, rtc_channel);
				match self.stream.as_ref().and_then(|stream| stream.created) {
					Some(previous) if previous != ids => self.emit_stream(
						screen::Event::Failed("Discord changed screen-share connection identity"),
						emit,
					)?,
					Some(_) => {}
					None => {
						self.stream.as_mut().unwrap().created = Some(ids);
						self.emit_stream(
							screen::Event::Created {
								rtc_server: ids.0,
								rtc_channel: ids.1,
							},
							emit,
						)?;
					}
				}
			}
			"STREAM_SERVER_UPDATE" => {
				let Ok(mut server) = decode::<stream::ServerUpdate>(data) else {
					return self.emit_stream(
						screen::Event::Failed("Discord sent invalid screen-share server data"),
						emit,
					);
				};
				if server.token.len() > 2048
					|| server
						.endpoint
						.as_ref()
						.is_some_and(|endpoint| endpoint.len() > 512)
				{
					return self.emit_stream(
						screen::Event::Failed("Discord sent oversized screen-share server data"),
						emit,
					);
				}
				let token = Zeroizing::new(std::mem::take(&mut server.token));
				let Ok(token) = Secret::new(token.to_string()) else {
					return self.emit_stream(
						screen::Event::Failed("Discord sent invalid screen-share server data"),
						emit,
					);
				};
				self.emit_stream(
					screen::Event::Server {
						token: Some(token),
						endpoint: server.endpoint,
					},
					emit,
				)?;
			}
			"STREAM_UPDATE" => {
				// Only the count drives the viewer cue; a malformed refresh is ignored.
				if let Ok(update) = decode::<stream::Update>(data) {
					self.emit_stream(screen::Event::Viewers(update.viewers), emit)?;
				}
			}
			"STREAM_DELETE" => {
				let Ok(deleted) = decode::<stream::Deleted>(data) else {
					return self.emit_stream(
						screen::Event::Failed("Discord sent invalid screen-share deletion"),
						emit,
					);
				};
				let reason = deletion_reason(deleted.reason.as_deref());
				let stream = self.stream.take().unwrap();
				emit(Event::Voice(voice::Event::Stream {
					channel: stream.channel,
					request: stream.request,
					stream_request: stream.stream_request,
					event: screen::Event::Deleted { reason },
				}))?;
			}
			_ => {}
		}
		Ok(())
	}
	fn state(
		&mut self,
		mut state: VoiceStateDto,
		member: Option<Member>,
		owner: Option<Id>,
		emit: &impl Fn(Event) -> Result<(), Failure>,
	) -> Result<(), Failure> {
		let session = state.session_id.take().map(Zeroizing::new);
		let own = owner == Some(state.user_id);
		if own
			&& state.channel_id.is_none()
			&& let Some((channel, request, _)) = self
				.superseded
				.filter(|(_, _, guild)| *guild == state.guild_id)
		{
			self.superseded = None;
			return emit(Event::Voice(voice::Event::Departed { channel, request }));
		}
		if own && self.departing.is_some() {
			let departure_session = session
				.as_ref()
				.map(|session| Secret::new(session.to_string()))
				.transpose()?;
			let replaced = state.guild_id == self.departing_guild
				&& state.channel_id.is_some()
				&& departure_session.as_ref().is_some_and(|session| {
					self.departing_session
						.as_ref()
						.is_some_and(|previous| previous.expose() != session.expose())
				});
			if state.guild_id == self.departing_guild && (state.channel_id.is_none() || replaced) {
				let (channel, request) = self.departing.take().expect("departing call");
				self.departing_session = None;
				self.departure_deadline = None;
				emit(Event::Voice(voice::Event::Departed { channel, request }))?;
			}
			// Roster departure still applies, but this old ack must never be retagged to the next call.
			if state.guild_id.is_none() {
				return Ok(());
			}
		}
		// Discord can move this device's confirmed session into a voice channel the account
		// cannot view. Such a channel is absent until the unobfuscated CHANNEL_UPDATE that being
		// connected triggers (documented for bots; the order is unverified), so the same session
		// in the same server admits it here instead of reading the move as another client.
		if own
			&& self.session_confirmed
			&& self.active_guild.is_some()
			&& self.active_guild == state.guild_id
			&& let Some(channel) = state.channel_id
			&& !self.allowed.contains_key(&channel)
			&& self.allowed.len() < client_core::MAX_NAV
			&& session.as_ref().is_some_and(|session| {
				self.active_session
					.as_ref()
					.is_some_and(|active| active.expose() == session.as_str())
			}) {
			self.allowed.insert(channel, state.guild_id);
		}
		let allowed = state
			.channel_id
			.is_none_or(|channel| self.allowed.get(&channel) == Some(&state.guild_id));
		if !allowed && !own {
			return Ok(());
		}
		let mut matches_active = allowed
			&& self
				.active
				.is_some_and(|(channel, _)| state.channel_id == Some(channel))
			&& self.active_guild == state.guild_id;
		// Someone moved this device's own confirmed session to another voice channel of the
		// server (unverified: the moved voice state keeps its session ID). The call follows it;
		// a different session there is still another client taking the call over.
		if own
			&& allowed
			&& !matches_active
			&& self.session_confirmed
			&& self.active_guild.is_some()
			&& self.active_guild == state.guild_id
			&& let Some(channel) = state.channel_id
			&& let Some((from, request)) = self.active
			&& session.as_ref().is_some_and(|session| {
				self.active_session
					.as_ref()
					.is_some_and(|active| active.expose() == session.as_str())
			}) {
			self.active = Some((channel, request));
			self.stream = None;
			self.watches.clear();
			self.camera = false;
			matches_active = true;
			emit(Event::Voice(voice::Event::Moved {
				from,
				channel,
				request,
			}))?;
			// The move's voice server came first and went out under the old channel; name it
			// again for the new one so the client restarts media there.
			let early = std::mem::take(&mut self.early_servers)
				.into_iter()
				.filter(|early| early.at.elapsed() < EARLY_SERVER)
				.filter(|early| early.channel.is_none_or(|named| named == channel))
				.max_by_key(|early| early.channel.is_some());
			if let Some(early) = early {
				if self
					.negotiation_server
					.as_ref()
					.is_none_or(|(old, endpoint)| {
						old.expose() != early.token.expose() || *endpoint != early.endpoint
					}) {
					self.negotiation_revision = self.negotiation_revision.wrapping_add(1);
					self.negotiation_server = Some((
						Secret::new(early.token.expose().to_owned())?,
						early.endpoint.clone(),
					));
				}
				emit(Event::Voice(voice::Event::Server {
					request,
					channel,
					negotiation_revision: Some(self.negotiation_revision),
					token: Some(early.token),
					endpoint: early.endpoint,
				}))?;
			}
		}
		if own && matches_active {
			// Discord has applied the join, so any earlier hangup was processed before it.
			self.superseded = None;
		}
		if own
			&& allowed
			&& state.channel_id.is_some()
			&& self.active.is_some()
			&& !matches_active
			&& !self.session_confirmed
		{
			// A previous-channel update cannot invalidate a newly submitted, unconfirmed Join.
			return Ok(());
		}
		let secret = if own && matches_active {
			session.map(|s| Secret::new(s.to_string())).transpose()?
		} else {
			None
		};
		let moved = self.session_confirmed && state.channel_id.is_some() && !matches_active;
		let changed_session = self.session_confirmed
			&& matches_active
			&& secret.as_ref().is_some_and(|session| {
				self.active_session
					.as_ref()
					.is_some_and(|previous| previous.expose() != session.expose())
			});
		let taken_over = own && (moved || changed_session);
		if taken_over {
			let (channel, request) = self.active.take().expect("confirmed active call");
			self.active_guild = None;
			self.active_session = None;
			self.negotiation_server = None;
			self.early_servers.clear();
			self.session_confirmed = false;
			self.stream = None;
			self.watches.clear();
			self.camera = false;
			emit(Event::Voice(voice::Event::TakenOver { channel, request }))?;
		} else if let Some(session) = &secret
			&& self
				.active_session
				.as_ref()
				.is_none_or(|old| old.expose() != session.expose())
		{
			self.negotiation_revision = self.negotiation_revision.wrapping_add(1);
			self.active_session = Some(Secret::new(session.expose().to_owned())?);
		}
		let request = self.active.and_then(|(_, request)| {
			(own || self.active_guild == state.guild_id).then_some(request)
		});
		let secret = secret.filter(|_| !taken_over);
		let participant = participant(&state);
		emit(Event::Voice(voice::Event::State {
			request,
			guild: state.guild_id,
			channel: state.channel_id.filter(|_| allowed),
			user: state.user_id,
			negotiation_revision: secret.as_ref().map(|_| self.negotiation_revision),
			session: secret,
			member: state
				.member
				.and_then(|m| self.member(m))
				.or(member)
				.map(Box::new),
			muted: participant.muted,
			deafened: participant.deafened,
			server_muted: participant.server_muted,
			server_deafened: participant.server_deafened,
			video: participant.video,
			streaming: participant.streaming,
			suppressed: participant.suppressed,
			request_to_speak: participant.request_to_speak,
		}))?;
		if own && self.active.is_some() && !matches_active {
			self.active = None;
			self.active_guild = None;
			self.active_session = None;
			self.negotiation_server = None;
			self.early_servers.clear();
			self.session_confirmed = false;
			self.stream = None;
			self.watches.clear();
			self.camera = false;
		}
		Ok(())
	}
	pub(super) fn dispatch(
		&mut self,
		kind: &str,
		data: &[u8],
		owner: Option<Id>,
		emit: &impl Fn(Event) -> Result<(), Failure>,
	) -> Result<(), Failure> {
		match kind {
			"STREAM_CREATE" | "STREAM_SERVER_UPDATE" | "STREAM_UPDATE" | "STREAM_DELETE" => {
				self.stream_dispatch(kind, data, emit)?;
			}
			"CALL_CREATE" | "CALL_UPDATE" | "CALL_DELETE" => {
				let call: CallDto = decode(data).map_err(|_| Failure::Protocol)?;
				if self.allowed.get(&call.channel_id) != Some(&None) {
					return Ok(());
				}
				if kind == "CALL_DELETE" {
					if self
						.departing
						.is_some_and(|(channel, _)| channel == call.channel_id)
					{
						let (channel, request) = self.departing.take().expect("departing call");
						self.departing_session = None;
						self.departure_deadline = None;
						emit(Event::Voice(voice::Event::Departed { channel, request }))?;
					}
					if self
						.active
						.is_some_and(|(channel, _)| channel == call.channel_id)
					{
						self.active = None;
						self.active_guild = None;
						self.active_session = None;
						self.negotiation_server = None;
						self.early_servers.clear();
						self.session_confirmed = false;
						self.stream = None;
						self.watches.clear();
						self.camera = false;
					}
					emit(Event::Voice(voice::Event::Deleted {
						channel: call.channel_id,
					}))?;
				} else {
					if call
						.ringing
						.as_ref()
						.is_some_and(|v| v.len() > voice::MAX_PARTICIPANTS)
						|| call
							.voice_states
							.as_ref()
							.is_some_and(|v| v.len() > voice::MAX_PARTICIPANTS)
					{
						return Err(Failure::Capacity);
					}
					let participants = call.voice_states.map(|states| {
						states
							.into_iter()
							.map(|mut state| {
								let _secret = state.session_id.take().map(Zeroizing::new);
								participant(&state)
							})
							.collect()
					});
					emit(Event::Voice(voice::Event::Call {
						channel: call.channel_id,
						ringing: call.ringing,
						participants,
						unavailable: call.unavailable,
					}))?;
				}
			}
			"VOICE_STATE_UPDATE" => self.state(
				decode(data).map_err(|_| Failure::Protocol)?,
				None,
				owner,
				emit,
			)?,
			"CHANNEL_INFO" => {
				let info: ChannelInfoDto = decode(data).map_err(|_| Failure::Protocol)?;
				if info.channels.len() > client_core::MAX_NAV {
					return Err(Failure::Capacity);
				}
				if let Some((channel, unix_seconds)) = info
					.channels
					.into_iter()
					.find(|channel| self.active.is_some_and(|(active, _)| active == channel.id))
					.map(|channel| (channel.id, channel.voice_start_time))
				{
					self.channel_started(info.guild_id, channel, unix_seconds, emit)?;
				}
			}
			"VOICE_CHANNEL_START_TIME_UPDATE" => {
				let update: VoiceChannelStartTimeDto =
					decode(data).map_err(|_| Failure::Protocol)?;
				self.channel_started(update.guild_id, update.id, update.voice_start_time, emit)?;
			}
			"VOICE_SERVER_UPDATE" => {
				let mut server: VoiceServerDto = decode(data).map_err(|_| Failure::Protocol)?;
				let token = Zeroizing::new(std::mem::take(&mut server.token));
				let Some((channel, request)) = self.active else {
					return Ok(());
				};
				if server.guild_id != self.active_guild
					|| self.allowed.get(&channel) != Some(&self.active_guild)
					|| (self.active_guild.is_none() && server.channel_id != Some(channel))
				{
					return Ok(());
				}
				if server.endpoint.as_ref().is_some_and(|s| s.len() > 512) {
					return Err(Failure::Capacity);
				}
				let token = Secret::new(token.to_string())?;
				// A server named for another channel of this guild is not this call's: keep it
				// only for a move there.
				if server.channel_id.is_some_and(|named| named != channel) {
					if self.session_confirmed {
						self.keep_early_server(EarlyServer {
							at: Instant::now(),
							channel: server.channel_id,
							token,
							endpoint: server.endpoint,
						});
					}
					return Ok(());
				}
				if self
					.negotiation_server
					.as_ref()
					.is_none_or(|(old, endpoint)| {
						old.expose() != token.expose() || *endpoint != server.endpoint
					}) {
					self.negotiation_revision = self.negotiation_revision.wrapping_add(1);
					self.negotiation_server = Some((
						Secret::new(token.expose().to_owned())?,
						server.endpoint.clone(),
					));
					// Named for no channel, it may still be a move's new server.
					if self.session_confirmed && server.channel_id.is_none() {
						self.keep_early_server(EarlyServer {
							at: Instant::now(),
							channel: None,
							token: Secret::new(token.expose().to_owned())?,
							endpoint: server.endpoint.clone(),
						});
					}
				}
				emit(Event::Voice(voice::Event::Server {
					request,
					channel,
					negotiation_revision: Some(self.negotiation_revision),
					token: Some(token),
					endpoint: server.endpoint,
				}))?;
			}
			"STAGE_INSTANCE_CREATE" | "STAGE_INSTANCE_UPDATE" => {
				if let Ok(inst) = discord_protocol::decode_stage_instance(data)
					&& self.allowed.get(&inst.channel_id) == Some(&Some(inst.guild_id))
				{
					emit(Event::Voice(voice::Event::StageUpsert(inst)))?;
				}
			}
			"STAGE_INSTANCE_DELETE" => {
				if let Ok(deleted) = decode::<discord_protocol::StageInstanceDeleteDto>(data)
					&& self.allowed.get(&deleted.channel_id) == Some(&Some(deleted.guild_id))
				{
					emit(Event::Voice(voice::Event::StageDelete {
						guild: deleted.guild_id,
						channel: deleted.channel_id,
					}))?;
				}
			}
			_ => {}
		}
		Ok(())
	}
}
fn participant(state: &VoiceStateDto) -> Participant {
	Participant {
		user: state.user_id,
		muted: state.self_mute || state.mute || state.suppress || state.self_deaf || state.deaf,
		deafened: state.self_deaf || state.deaf,
		server_muted: state.mute,
		server_deafened: state.deaf,
		video: state.self_video,
		streaming: state.self_stream,
		suppressed: state.suppress,
		request_to_speak: state
			.request_to_speak_timestamp
			.as_deref()
			.is_some_and(|stamp| !stamp.is_empty()),
	}
}

/// Maps Discord's STREAM_DELETE `reason` to a user-facing message. Unknown values still
/// tell the user Discord ended it, so a silent stop is never mistaken for a local one. With
/// `SEREIN_VOICE_DIAGNOSTICS=1` the bounded raw value also reaches stderr for reports.
fn deletion_reason(raw: Option<&str>) -> Option<&'static str> {
	let raw = raw?;
	if raw.len() > 64 {
		return Some("Discord ended the stream");
	}
	if std::env::var_os("SEREIN_VOICE_DIAGNOSTICS").is_some_and(|v| v == "1") {
		eprintln!("[Serein voice Stream] discord_delete_reason={raw}");
	}
	Some(match raw {
		"user_requested" => return None,
		"stream_ended" => "Discord reported the stream as ended",
		"stream_full" => "Discord reported the stream as full",
		"unauthorized" => "Discord refused the stream: not authorized",
		"safety_guidelines_violated" => "Discord ended the stream for a safety guideline",
		"session_terminated" => "Discord terminated the stream session",
		_ => "Discord ended the stream",
	})
}

/// Offline retry check; no gateway or media connection is opened.
#[cfg(debug_assertions)]
pub fn debug_voice_state_retry_check() {
	let mut calls = Calls::default();
	let channel = Id(20);
	calls.allowed.insert(channel, Some(Id(10)));
	assert!(
		calls
			.packet(Command::Join {
				channel,
				request: 1,
				ring: false,
				mute: false,
				deaf: false
			})
			.unwrap()
			.is_some()
	);
	assert!(
		calls
			.packet(Command::SetMute {
				channel,
				request: 1,
				mute: true,
				deaf: true
			})
			.unwrap()
			.is_none()
	);
	assert!(calls.flush_state().is_some());
	calls.state_send_failed();
	calls.disconnected();
	assert!(calls.state_deadline.is_some());
	let Some(Frame::Text(frame)) = calls.flush_state() else {
		panic!("failed state must be retried after RESUMED")
	};
	let value: serde_json::Value = serde_json::from_str(&frame).unwrap();
	assert_eq!(value["d"]["self_mute"], true);
	assert_eq!(value["d"]["self_deaf"], true);
	assert!(calls.flush_state().is_none());
	calls.state_send_failed();
	calls.session_reset();
	assert!(calls.state_deadline.is_none() && calls.flush_state().is_none());
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::Mutex;
	#[test]
	fn optional_login_users_are_bounded_without_rejecting_the_session() {
		{
			let user = |id, name: &str| UserDto {
				premium_type: model::Patch::Absent,
				primary_guild: None,
				avatar_decoration_data: None,
				collectibles: None,
				display_name_styles: None,
				verified: None,
				phone: model::Patch::Absent,
				clan: None,
				id: Id(id),
				username: name.into(),
				global_name: None,
				bot: false,
				public_flags: 0,
				flags: 0,
				avatar: None,
				discriminator: String::new(),
			};
			let mut calls = Calls::default();
			let everyone = voice::MAX_ROSTER as u64;
			calls.remember_users((1..=everyone + 1).map(|id| user(id, "Short")).collect());
			assert_eq!(calls.users.len(), voice::MAX_ROSTER);
			let long = "\u{754c}".repeat(128);
			calls.remember_users((1..=everyone).map(|id| user(id, &long)).collect());
			assert!(!calls.users.is_empty());
			assert!(calls.users.len() < voice::MAX_ROSTER);
			assert!(
				calls
					.users
					.values()
					.map(|u| size_of::<User>() + u.heap_bytes())
					.sum::<usize>()
					<= voice::MAX_ROSTER_BYTES
			);
			let mut users: Vec<_> = (0..5000).map(|_| user(1, &long)).collect();
			users.push(user(0, "Invalid"));
			users.push(user(2, "Other"));
			calls.remember_users(users);
			assert_eq!(calls.users.len(), 2);
			assert_eq!(calls.users[&Id(2)].name, "Other");
			calls.disconnected();
			assert!(calls.users.is_empty());
			calls.remember_users(vec![user(1, "Again")]);
			calls.session_reset();
			assert!(calls.users.is_empty());
		}
		{
			let mut calls = Calls::default();
			calls.allowed.insert(Id(20), Some(Id(10)));
			let member = |id: u64, name: &str| {
				decode::<VoiceMemberDto>(
					json!({"user":{"id":id.to_string(),"username":name}})
						.to_string()
						.as_bytes(),
				)
				.unwrap()
			};
			let mut guild: GuildDto = decode(br#"{"id":"10"}"#).unwrap();
			let last = voice::MAX_ROSTER as u64 + 1;
			guild.members = (1..=last).map(|id| member(id, "Short")).collect();
			guild.voice_states = (0..5000)
				.map(|_| decode(br#"{"channel_id":null,"user_id":"1"}"#).unwrap())
				.collect();
			guild
				.voice_states
				.push(decode(br#"{"channel_id":"999","user_id":"2"}"#).unwrap());
			guild.voice_states.push(
				decode(format!(r#"{{"channel_id":"20","user_id":"{last}"}}"#).as_bytes()).unwrap(),
			);
			let Event::Voice(voice::Event::Snapshot { participants, .. }) =
				calls.snapshot(&mut guild, true)
			else {
				panic!()
			};
			assert_eq!(participants.len(), 1);
			assert!(participants[0].member.is_none());
			let long = "\u{754c}".repeat(128);
			let retained = calls.members((1..last).map(|id| member(id, &long)).collect());
			assert!(!retained.is_empty());
			assert!(retained.len() < voice::MAX_ROSTER);
			assert!(retained.values().map(Member::bytes).sum::<usize>() <= voice::MAX_ROSTER_BYTES);
			let retained = calls.members(
				(0..5000)
					.map(|_| member(1u64, &long))
					.chain([member(2u64, "Other")])
					.collect(),
			);
			assert_eq!(retained.len(), 2);
		}
	}

	#[test]
	fn sync_discovers_only_admitted_dm_calls_without_joining() {
		{
			let mut calls = Calls::default();
			calls.allowed.insert(Id(2), None);
			calls.allowed.insert(Id(20), Some(Id(10)));
			for channel in [Id(9), Id(20)] {
				assert!(calls.packet(Command::Sync { channel }).unwrap().is_none());
			}
			let Some(Frame::Text(packet)) = calls.packet(Command::Sync { channel: Id(2) }).unwrap()
			else {
				panic!("expected call discovery packet");
			};
			assert_eq!(
				serde_json::from_str::<serde_json::Value>(&packet).unwrap(),
				json!({"op":13,"d":{"channel_id":"2"}})
			);
			assert!(calls.active.is_none());
			assert!(calls.departing.is_none());
			calls
				.packet(Command::Join {
					channel: Id(20),
					request: 7,
					ring: false,
					mute: false,
					deaf: false,
				})
				.unwrap();
			calls.packet(Command::Sync { channel: Id(2) }).unwrap();
			assert_eq!(calls.active, Some((Id(20), 7)));
			assert_eq!(calls.active_guild, Some(Id(10)));
			calls.invalidate(Id(2));
			assert!(
				calls
					.packet(Command::Sync { channel: Id(2) })
					.unwrap()
					.is_none()
			);
		}
		{
			let mut calls = Calls::default();
			calls.allowed.insert(Id(2), None);
			let events = Mutex::new(Vec::new());
			let emit = |event| {
				events.lock().unwrap().push(event);
				Ok(())
			};
			calls
				.dispatch(
					"CALL_CREATE",
					br#"{"channel_id":"2","ringing":["1"],"voice_states":[]}"#,
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert!(calls.active.is_none());
			assert!(
				calls
					.packet(Command::Join {
						channel: Id(9),
						request: 1,
						ring: true,
						mute: false,
						deaf: false,
					})
					.is_err()
			);
			let Frame::Text(text) = calls
				.packet(Command::Join {
					channel: Id(2),
					request: 7,
					ring: false,
					mute: false,
					deaf: false,
				})
				.unwrap()
				.unwrap()
			else {
				panic!("expected control")
			};
			let value: serde_json::Value = serde_json::from_str(&text).unwrap();
			assert_eq!(value["op"], 4);
			assert!(value["d"]["guild_id"].is_null());
			assert_eq!(value["d"]["channel_id"], "2");
			calls.dispatch("VOICE_SERVER_UPDATE",br#"{"channel_id":"9","token":"synthetic-token","endpoint":"voice.discord.media:443"}"#,Some(Id(1)),&emit).unwrap();
			calls
				.dispatch(
					"VOICE_SERVER_UPDATE",
					br#"{"token":"synthetic-token","endpoint":"voice.discord.media:443"}"#,
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert_eq!(events.lock().unwrap().len(), 1);
			calls
				.dispatch(
					"VOICE_STATE_UPDATE",
					br#"{"user_id":"1","channel_id":"2","session_id":"synthetic-session"}"#,
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			calls.dispatch("VOICE_SERVER_UPDATE",br#"{"channel_id":"2","token":"synthetic-token","endpoint":"voice.discord.media:443"}"#,Some(Id(1)),&emit).unwrap();
			assert!(
				matches!(&events.lock().unwrap()[1],Event::Voice(voice::Event::State{request:Some(7),session:Some(secret),..}) if secret.expose()=="synthetic-session")
			);
			assert!(
				matches!(&events.lock().unwrap()[2],Event::Voice(voice::Event::Server{request:7,token:Some(secret),..}) if secret.expose()=="synthetic-token")
			);
			assert!(
				calls
					.packet(Command::Leave {
						channel: Id(2),
						request: 6
					})
					.unwrap()
					.is_none()
			);
			assert!(calls.active.is_some());
			let Frame::Text(text) = calls
				.packet(Command::Leave {
					channel: Id(2),
					request: 7,
				})
				.unwrap()
				.unwrap()
			else {
				panic!("expected leave")
			};
			let value: serde_json::Value = serde_json::from_str(&text).unwrap();
			assert!(value["d"]["channel_id"].is_null());
			calls.dispatch("VOICE_SERVER_UPDATE",br#"{"channel_id":"2","token":"synthetic-token","endpoint":"voice.discord.media:443"}"#,Some(Id(1)),&emit).unwrap();
			assert_eq!(events.lock().unwrap().len(), 3);
			assert!(
				calls
					.packet(Command::Join {
						channel: Id(2),
						request: 8,
						ring: false,
						mute: false,
						deaf: false,
					})
					.is_err()
			);
			assert!(calls.departure_expired().is_some());
			calls
				.dispatch(
					"VOICE_STATE_UPDATE",
					br#"{"channel_id":null,"user_id":"1","session_id":"synthetic-old-session"}"#,
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert!(calls.departing.is_none());
			assert_eq!(events.lock().unwrap().len(), 4);
			assert!(matches!(
				events.lock().unwrap().last(),
				Some(Event::Voice(voice::Event::Departed {
					channel: Id(2),
					request: 7
				}))
			)); // never retagged to request 8
			calls
				.packet(Command::Join {
					channel: Id(2),
					request: 8,
					ring: false,
					mute: false,
					deaf: false,
				})
				.unwrap();
			calls.dispatch("VOICE_STATE_UPDATE",br#"{"guild_id":"9","channel_id":"10","user_id":"1","session_id":"synthetic-session"}"#,Some(Id(1)),&emit).unwrap();
			assert!(calls.active.is_none());
			// A hangup Discord never acknowledges must not refuse every later join.
			let join = |request| Command::Join {
				channel: Id(2),
				request,
				ring: false,
				mute: false,
				deaf: false,
			};
			calls.packet(join(9)).unwrap();
			calls
				.packet(Command::Leave {
					channel: Id(2),
					request: 9,
				})
				.unwrap();
			assert!(calls.packet(join(10)).is_err());
			assert!(calls.departure_expired().is_some());
			assert!(calls.packet(join(10)).unwrap().is_some());
			assert!(calls.departing.is_none());
			// Its late acknowledgement then ends the old call, never the join that replaced it.
			calls
				.dispatch(
					"VOICE_STATE_UPDATE",
					br#"{"channel_id":null,"user_id":"1","session_id":"synthetic-late-session"}"#,
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert_eq!(calls.active, Some((Id(2), 10)));
			assert!(matches!(
				events.lock().unwrap().last(),
				Some(Event::Voice(voice::Event::Departed {
					channel: Id(2),
					request: 9
				}))
			));
		}
	}
	#[test]
	fn camera_controls_preserve_mute_and_reject_stale_or_revoked_enable() {
		let mut calls = Calls::default();
		let channel = Id(20);
		calls.allowed.insert(channel, Some(Id(10)));
		calls
			.packet(Command::Join {
				channel,
				request: 1,
				ring: false,
				mute: false,
				deaf: false,
			})
			.unwrap();
		calls
			.packet(Command::SetMute {
				channel,
				request: 1,
				mute: true,
				deaf: true,
			})
			.unwrap();
		let Frame::Text(frame) = calls
			.packet(Command::SetCamera {
				channel,
				request: 1,
				enabled: true,
			})
			.unwrap()
			.unwrap()
		else {
			panic!("voice state")
		};
		let value: serde_json::Value = serde_json::from_str(&frame).unwrap();
		assert_eq!(value["d"]["self_video"], true);
		assert_eq!(value["d"]["self_mute"], true);
		assert_eq!(value["d"]["self_deaf"], true);
		// The camera update already carried the coalesced mute; repeating it sends nothing.
		assert!(calls.state_deadline.is_none());
		assert!(
			calls
				.packet(Command::SetMute {
					channel,
					request: 1,
					mute: true,
					deaf: true,
				})
				.unwrap()
				.is_none()
		);
		assert!(
			calls
				.packet(Command::SetCamera {
					channel,
					request: 2,
					enabled: false
				})
				.unwrap()
				.is_none()
		);
		assert!(calls.camera);
		calls.allowed.clear();
		assert!(matches!(
			calls.packet(Command::SetCamera {
				channel,
				request: 1,
				enabled: true
			}),
			Err(Failure::Forbidden)
		));
		assert!(
			calls
				.packet(Command::SetCamera {
					channel,
					request: 1,
					enabled: false
				})
				.unwrap()
				.is_some()
		);
		assert!(!calls.camera);
	}
	#[test]
	fn rapid_mute_toggles_coalesce_into_the_newest_voice_state() {
		let mut calls = Calls::default();
		let channel = Id(20);
		calls.allowed.insert(channel, Some(Id(10)));
		assert!(
			calls
				.packet(Command::Join {
					channel,
					request: 1,
					ring: false,
					mute: false,
					deaf: false,
				})
				.unwrap()
				.is_some()
		);
		let set = |calls: &mut Calls, mute: bool, deaf: bool| {
			calls
				.packet(Command::SetMute {
					channel,
					request: 1,
					mute,
					deaf,
				})
				.unwrap()
		};
		// Toggling back inside the window cancels the pending update entirely.
		assert!(set(&mut calls, true, false).is_none());
		assert!(calls.state_deadline.is_some());
		assert!(set(&mut calls, false, false).is_none());
		assert!(calls.state_deadline.is_none());
		assert!(calls.flush_state().is_none());
		// A burst ending deafened sends one update with the newest state.
		for (mute, deaf) in [(true, false), (false, true), (true, true), (false, true)] {
			assert!(set(&mut calls, mute, deaf).is_none());
		}
		let Some(Frame::Text(frame)) = calls.flush_state() else {
			panic!("coalesced voice state")
		};
		let value: serde_json::Value = serde_json::from_str(&frame).unwrap();
		assert_eq!(value["d"]["self_mute"], true);
		assert_eq!(value["d"]["self_deaf"], true);
		assert!(calls.flush_state().is_none());
		// After the window, a single toggle goes out immediately.
		calls.sent_state = Some(((true, true, false), Instant::now() - STATE_COALESCE));
		let Some(Frame::Text(frame)) = set(&mut calls, false, false) else {
			panic!("immediate voice state")
		};
		let value: serde_json::Value = serde_json::from_str(&frame).unwrap();
		assert_eq!(value["d"]["self_mute"], false);
		assert_eq!(value["d"]["self_deaf"], false);
		// Leaving drops a pending update instead of re-sending it after the hangup.
		assert!(set(&mut calls, true, false).is_none());
		assert!(
			calls
				.packet(Command::Leave {
					channel,
					request: 1
				})
				.unwrap()
				.is_some()
		);
		assert!(calls.state_deadline.is_none() && calls.flush_state().is_none());
	}
	fn confirm_transport(calls: &mut Calls, emit: &impl Fn(Event) -> Result<(), Failure>) {
		let (channel, request) = calls.active.unwrap();
		let server = serde_json::to_vec(&json!({ "guild_id":calls.active_guild, "channel_id":channel, "token":"synthetic-token", "endpoint":"synthetic.discord.media" })).unwrap();
		calls
			.dispatch("VOICE_SERVER_UPDATE", &server, Some(Id(1)), emit)
			.unwrap();
		assert!(
			calls
				.confirm_session(channel, request, calls.negotiation_revision)
				.is_some()
		);
	}
	#[test]
	fn join_candidates_remain_replaceable_until_the_exact_local_transport_is_confirmed() {
		for guild in [None, Some(Id(10))] {
			for server_first in [false, true] {
				let mut calls = Calls::default();
				calls.allowed.insert(Id(20), guild);
				let events = Mutex::new(Vec::new());
				let emit = |event| {
					events.lock().unwrap().push(event);
					Ok(())
				};
				calls
					.packet(Command::Join {
						channel: Id(20),
						request: 5,
						ring: true,
						mute: false,
						deaf: false,
					})
					.unwrap();
				assert!(calls.confirm_session(Id(20), 5, 0).is_none());
				let state = |session| {
					serde_json::to_vec(
						&json!({ "guild_id":guild, "channel_id":Id(20), "user_id":Id(1), "session_id":session }),
					)
					.unwrap()
				};
				let server = serde_json::to_vec(&json!({ "guild_id":guild, "channel_id":Id(20), "token":"synthetic-token", "endpoint":"synthetic.discord.media" })).unwrap();
				if server_first {
					calls
						.dispatch("VOICE_SERVER_UPDATE", &server, Some(Id(1)), &emit)
						.unwrap();
				}
				// The other client's existing state can arrive before this device's Join acknowledgement.
				calls
					.dispatch(
						"VOICE_STATE_UPDATE",
						&state("existing-client"),
						Some(Id(1)),
						&emit,
					)
					.unwrap();
				let old_revision = calls.negotiation_revision;
				if !server_first {
					calls
						.dispatch("VOICE_SERVER_UPDATE", &server, Some(Id(1)), &emit)
						.unwrap();
				}
				calls
					.dispatch(
						"VOICE_STATE_UPDATE",
						&state("this-local-candidate"),
						Some(Id(1)),
						&emit,
					)
					.unwrap();
				let revision = calls.negotiation_revision;
				assert_ne!(old_revision, revision);
				assert_eq!(calls.active, Some((Id(20), 5))); // Never mistake Join acknowledgement for takeover.
				assert!(!calls.session_confirmed);
				assert!(
					!events
						.lock()
						.unwrap()
						.iter()
						.any(|event| matches!(event, Event::Voice(voice::Event::TakenOver { .. })))
				);
				// Late TransportReady/confirmation from the superseded candidate cannot establish ownership.
				assert!(calls.confirm_session(Id(20), 5, old_revision).is_none());
				assert!(calls.confirm_session(Id(20), 4, revision).is_none());
				assert!(calls.confirm_session(Id(21), 5, revision).is_none());
				assert!(!calls.session_confirmed);
				assert!(
					matches!(calls.confirm_session(Id(20), 5, revision), Some(Event::Voice(voice::Event::SessionConfirmed { channel:Id(20), request:5, revision: confirmed })) if confirmed == revision)
				);
				assert!(calls.session_confirmed);
				calls
					.dispatch(
						"VOICE_STATE_UPDATE",
						&state("this-local-candidate"),
						Some(Id(1)),
						&emit,
					)
					.unwrap();
				assert_eq!(calls.negotiation_revision, revision); // Duplicate state does not invalidate the handshake.
				events.lock().unwrap().clear();
				calls
					.dispatch(
						"VOICE_STATE_UPDATE",
						&state("replacement-client"),
						Some(Id(1)),
						&emit,
					)
					.unwrap();
				assert!(matches!(
					events.lock().unwrap()[0],
					Event::Voice(voice::Event::TakenOver {
						channel: Id(20),
						request: 5
					})
				));
				assert!(calls.confirm_session(Id(20), 5, revision).is_none());
				assert!(
					calls
						.packet(Command::Leave {
							channel: Id(20),
							request: 5
						})
						.unwrap()
						.is_none()
				);
				assert!(calls.departing.is_none());
			}
		}
	}
	#[test]
	fn current_server_credentials_are_part_of_confirmation_and_abandon_sends_no_hangup() {
		let mut calls = Calls::default();
		calls.allowed.insert(Id(20), None);
		let events = Mutex::new(Vec::new());
		let emit = |event| {
			events.lock().unwrap().push(event);
			Ok(())
		};
		let join = |request| Command::Join {
			channel: Id(20),
			request,
			ring: false,
			mute: false,
			deaf: false,
		};
		calls.packet(join(5)).unwrap();
		calls
			.dispatch(
				"VOICE_STATE_UPDATE",
				br#"{"channel_id":"20","user_id":"1","session_id":"synthetic-session"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		assert!(
			calls
				.confirm_session(Id(20), 5, calls.negotiation_revision)
				.is_none()
		);
		let server = |token, endpoint| {
			serde_json::to_vec(&json!({ "channel_id":Id(20), "token":token, "endpoint":endpoint }))
				.unwrap()
		};
		let mut previous = calls.negotiation_revision;
		for (token, endpoint) in [
			("token-1", Some("a.discord.media")),
			("token-2", Some("a.discord.media")),
			("token-2", Some("b.discord.media")),
			("token-2", None),
		] {
			calls
				.dispatch(
					"VOICE_SERVER_UPDATE",
					&server(token, endpoint),
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			let current = calls.negotiation_revision;
			assert_ne!(previous, current);
			assert!(calls.confirm_session(Id(20), 5, previous).is_none());
			calls
				.dispatch(
					"VOICE_SERVER_UPDATE",
					&server(token, endpoint),
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert_eq!(calls.negotiation_revision, current); // Identical credentials are deduplicated.
			if endpoint.is_none() {
				assert!(calls.confirm_session(Id(20), 5, current).is_none());
			}
			previous = current;
		}
		assert!(
			calls
				.packet(Command::AbandonSession {
					channel: Id(20),
					request: 4
				})
				.unwrap()
				.is_none()
		);
		assert_eq!(calls.active, Some((Id(20), 5))); // Stale local cancellation cannot clear a newer attempt.
		assert!(
			calls
				.packet(Command::AbandonSession {
					channel: Id(20),
					request: 5
				})
				.unwrap()
				.is_none()
		);
		assert!(
			!calls.has_call()
				&& calls.active_session.is_none()
				&& calls.negotiation_server.is_none()
		);
		assert!(calls.departing.is_none() && calls.departure_deadline.is_none());
		events.lock().unwrap().clear();
		calls
			.dispatch(
				"VOICE_STATE_UPDATE",
				br#"{"channel_id":"20","user_id":"1","session_id":"late-session"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		assert!(matches!(
			events.lock().unwrap()[0],
			Event::Voice(voice::Event::State {
				request: None,
				session: None,
				..
			})
		));
		assert!(calls.confirm_session(Id(20), 5, previous).is_none());
		assert!(calls.packet(join(6)).unwrap().is_some());
	}
	#[test]
	fn another_client_takes_over_without_a_hangup_or_stale_departure_barrier() {
		for guild in [None, Some(Id(10))] {
			let mut calls = Calls::default();
			calls.allowed.insert(Id(20), guild);
			let events = Mutex::new(Vec::new());
			let emit = |event| {
				events.lock().unwrap().push(event);
				Ok(())
			};
			let join = |request| Command::Join {
				channel: Id(20),
				request,
				ring: false,
				mute: false,
				deaf: false,
			};
			calls.packet(join(5)).unwrap();
			let state = |user, session: Option<&str>| {
				serde_json::to_vec(&json!({
					"guild_id": guild, "channel_id": Id(20), "user_id": Id(user), "session_id": session
				}))
				.unwrap()
			};
			for (user, session) in [
				(1, Some("this-device")),
				(1, Some("this-device")),
				(2, Some("peer-device")),
				(1, None),
			] {
				calls
					.dispatch(
						"VOICE_STATE_UPDATE",
						&state(user, session),
						Some(Id(1)),
						&emit,
					)
					.unwrap();
				assert_eq!(calls.active, Some((Id(20), 5)));
			}
			confirm_transport(&mut calls, &emit);
			assert_eq!(
				format!("{:?}", calls.active_session.as_ref().unwrap()),
				"VoiceSecret([REDACTED])"
			);
			assert!(
				!events
					.lock()
					.unwrap()
					.iter()
					.any(|event| matches!(event, Event::Voice(voice::Event::TakenOver { .. })))
			);
			events.lock().unwrap().clear();
			calls
				.dispatch(
					"VOICE_STATE_UPDATE",
					&state(1, Some("other-client")),
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert!(matches!(
				events.lock().unwrap()[0],
				Event::Voice(voice::Event::TakenOver {
					channel: Id(20),
					request: 5
				})
			));
			assert!(matches!(
				events.lock().unwrap()[1],
				Event::Voice(voice::Event::State {
					request: None,
					session: None,
					..
				})
			));
			assert!(calls.active_session.is_none() && !calls.has_call());
			assert!(
				calls
					.packet(Command::Leave {
						channel: Id(20),
						request: 5
					})
					.unwrap()
					.is_none()
			);
			assert!(calls.departing.is_none() && calls.departure_deadline.is_none());
			// Explicitly taking the call back is an ordinary Join; no null voice-state ack needed.
			assert!(calls.packet(join(6)).unwrap().is_some());
			calls
				.dispatch(
					"VOICE_STATE_UPDATE",
					&state(1, Some("new-local-session")),
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert_eq!(calls.active, Some((Id(20), 6)));
			assert!(
				calls
					.packet(Command::Leave {
						channel: Id(20),
						request: 5
					})
					.unwrap()
					.is_none()
			);
			assert_eq!(calls.active, Some((Id(20), 6)));
			calls.disconnected();
			assert!(
				calls.active_session.is_some(),
				"Resume preserves the active session identity"
			);
			calls.session_reset();
			assert!(calls.active_session.is_none() && !calls.has_call());
		}
	}
	#[test]
	fn a_changed_session_acknowledges_an_old_manual_departure_without_a_null_state() {
		for guild in [None, Some(Id(10))] {
			let mut calls = Calls::default();
			calls.allowed.insert(Id(20), guild);
			let events = Mutex::new(Vec::new());
			let emit = |event| {
				events.lock().unwrap().push(event);
				Ok(())
			};
			let update = |session: &str| {
				serde_json::to_vec(
					&json!({ "guild_id": guild, "channel_id": Id(20), "user_id": Id(1), "session_id": session }),
				)
				.unwrap()
			};
			calls
				.packet(Command::Join {
					channel: Id(20),
					request: 5,
					ring: false,
					mute: false,
					deaf: false,
				})
				.unwrap();
			calls
				.dispatch(
					"VOICE_STATE_UPDATE",
					&update("old-local"),
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			confirm_transport(&mut calls, &emit);
			calls
				.packet(Command::Leave {
					channel: Id(20),
					request: 5,
				})
				.unwrap();
			calls
				.dispatch(
					"VOICE_STATE_UPDATE",
					&update("old-local"),
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert!(calls.departing.is_some());
			events.lock().unwrap().clear();
			calls
				.dispatch(
					"VOICE_STATE_UPDATE",
					&update("other-client"),
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert!(!calls.has_call());
			assert!(calls.departing_session.is_none() && calls.departure_deadline.is_none());
			assert!(matches!(
				events.lock().unwrap()[0],
				Event::Voice(voice::Event::Departed {
					channel: Id(20),
					request: 5
				})
			));
			assert!(
				calls
					.packet(Command::Join {
						channel: Id(20),
						request: 6,
						ring: false,
						mute: false,
						deaf: false
					})
					.unwrap()
					.is_some()
			);
		}
	}

	#[test]
	fn an_owner_move_to_another_channel_releases_the_original_intent_and_identity() {
		for (old_guild, new_guild) in [
			(None, None),
			(Some(Id(10)), Some(Id(10))),
			(Some(Id(10)), Some(Id(11))),
			(None, Some(Id(11))),
			(Some(Id(10)), None),
		] {
			let mut calls = Calls::default();
			calls.allowed.insert(Id(20), old_guild);
			calls.allowed.insert(Id(21), new_guild);
			let events = Mutex::new(Vec::new());
			let emit = |event| {
				events.lock().unwrap().push(event);
				Ok(())
			};
			let join = |channel, request| Command::Join {
				channel,
				request,
				ring: false,
				mute: false,
				deaf: false,
			};
			let update = |guild, channel, session| {
				serde_json::to_vec(
					&json!({"guild_id":guild,"channel_id":channel,"user_id":Id(1),"session_id":session}),
				)
				.unwrap()
			};
			calls.packet(join(Id(20), 5)).unwrap();
			calls
				.dispatch(
					"VOICE_STATE_UPDATE",
					&update(old_guild, Id(20), "old-local"),
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			confirm_transport(&mut calls, &emit);
			events.lock().unwrap().clear();
			calls
				.dispatch(
					"VOICE_STATE_UPDATE",
					&update(new_guild, Id(21), "other-client"),
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert!(!calls.has_call() && calls.active_session.is_none());
			assert!(matches!(
				events.lock().unwrap()[0],
				Event::Voice(voice::Event::TakenOver {
					channel: Id(20),
					request: 5
				})
			));
			assert!(matches!(
				events.lock().unwrap()[1],
				Event::Voice(voice::Event::State {
					channel: Some(Id(21)),
					request: None,
					session: None,
					..
				})
			));
			assert!(
				calls
					.packet(Command::Leave {
						channel: Id(20),
						request: 5
					})
					.unwrap()
					.is_none()
			);
			assert!(calls.departing.is_none());
			assert!(calls.packet(join(Id(21), 6)).unwrap().is_some());
			events.lock().unwrap().clear();
			// An older channel frame arriving before the new handshake stays outside its scope.
			calls
				.dispatch(
					"VOICE_STATE_UPDATE",
					&update(old_guild, Id(20), "old-local"),
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert_eq!(calls.active, Some((Id(21), 6)));
			assert!(events.lock().unwrap().is_empty());
			calls
				.dispatch(
					"VOICE_STATE_UPDATE",
					&update(new_guild, Id(21), "new-local"),
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert_eq!(calls.active, Some((Id(21), 6)));
			assert_eq!(calls.active_session.as_ref().unwrap().expose(), "new-local");
			assert!(
				!events
					.lock()
					.unwrap()
					.iter()
					.any(|event| matches!(event, Event::Voice(voice::Event::TakenOver { .. })))
			);
			assert!(
				calls
					.packet(Command::Leave {
						channel: Id(20),
						request: 5
					})
					.unwrap()
					.is_none()
			);
			assert_eq!(calls.active, Some((Id(21), 6)));
		}
	}

	#[test]
	fn a_move_into_a_channel_absent_from_navigation_keeps_the_call() {
		let mut calls = Calls::default();
		calls.allowed.insert(Id(20), Some(Id(10)));
		let events = Mutex::new(Vec::new());
		let emit = |event| {
			events.lock().unwrap().push(event);
			Ok(())
		};
		let update = |user: u64, channel: u64, session: &str| {
			serde_json::to_vec(
				&json!({"guild_id":Id(10),"channel_id":Id(channel),"user_id":Id(user),"session_id":session}),
			)
			.unwrap()
		};
		calls
			.packet(Command::Join {
				channel: Id(20),
				request: 5,
				ring: false,
				mute: false,
				deaf: false,
			})
			.unwrap();
		calls
			.dispatch(
				"VOICE_STATE_UPDATE",
				&update(1, 20, "local"),
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		confirm_transport(&mut calls, &emit);
		events.lock().unwrap().clear();
		// Someone else in an unknown channel never admits it.
		calls
			.dispatch(
				"VOICE_STATE_UPDATE",
				&update(2, 21, "other"),
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		assert!(events.lock().unwrap().is_empty() && !calls.allowed.contains_key(&Id(21)));
		calls
			.dispatch(
				"VOICE_STATE_UPDATE",
				&update(1, 21, "local"),
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		assert_eq!(calls.active, Some((Id(21), 5)));
		assert!(matches!(
			events.lock().unwrap()[..],
			[
				Event::Voice(voice::Event::Moved {
					from: Id(20),
					channel: Id(21),
					request: 5
				}),
				Event::Voice(voice::Event::State {
					channel: Some(Id(21)),
					request: Some(5),
					..
				})
			]
		));
		// Another client's session in an unknown channel is still a takeover.
		calls
			.dispatch(
				"VOICE_STATE_UPDATE",
				&update(1, 22, "other-client"),
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		assert!(!calls.has_call() && !calls.allowed.contains_key(&Id(22)));
	}

	#[test]
	fn server_update_before_state_update_is_reissued_with_the_new_channel_on_move() {
		// An admin move can name its new voice server before it reports the move (unverified
		// order). That Server event still carries the old channel, so the move names it again
		// under the new channel; nothing older or named for another channel is replayed.
		fn send(calls: &mut Calls, kind: &str, body: serde_json::Value) -> Vec<Event> {
			let events = Mutex::new(Vec::new());
			let emit = |event| {
				events.lock().unwrap().push(event);
				Ok(())
			};
			let body = serde_json::to_vec(&body).unwrap();
			calls.dispatch(kind, &body, Some(Id(1)), &emit).unwrap();
			events.into_inner().unwrap()
		}
		fn confirm(calls: &mut Calls) {
			confirm_transport(calls, &|_| Ok(()));
		}
		let server_events = |events: &[Event]| {
			events
				.iter()
				.filter_map(|event| match event {
					Event::Voice(voice::Event::Server {
						channel,
						token,
						endpoint,
						..
					}) => Some((
						*channel,
						token.as_ref().map(|token| token.expose().to_owned()),
						endpoint.clone(),
					)),
					_ => None,
				})
				.collect::<Vec<_>>()
		};
		let state = |channel| json!({"guild_id":Id(10),"channel_id":Id(channel),"user_id":Id(1),"session_id":"local"});
		// Documented guild payload: no channel_id.
		let server = json!({"guild_id":Id(10),"token":"move-token","endpoint":"new.discord.media"});
		let mut calls = Calls::default();
		calls.allowed.insert(Id(20), Some(Id(10)));
		calls
			.packet(Command::Join {
				channel: Id(20),
				request: 5,
				ring: false,
				mute: false,
				deaf: false,
			})
			.unwrap();
		send(&mut calls, "VOICE_STATE_UPDATE", state(20));
		confirm(&mut calls);
		// The new server comes first and still goes out under the old channel.
		let early = send(&mut calls, "VOICE_SERVER_UPDATE", server.clone());
		assert_eq!(server_events(&early)[0].0, Id(20));
		// A same-channel update in between (a mute echo) keeps it for the move.
		send(&mut calls, "VOICE_STATE_UPDATE", state(20));
		let moved = send(&mut calls, "VOICE_STATE_UPDATE", state(21));
		assert!(matches!(
			moved[..],
			[
				Event::Voice(voice::Event::Moved {
					from: Id(20),
					channel: Id(21),
					request: 5
				}),
				Event::Voice(voice::Event::Server { .. }),
				Event::Voice(voice::Event::State {
					channel: Some(Id(21)),
					request: Some(5),
					..
				})
			]
		));
		assert_eq!(
			server_events(&moved),
			[(
				Id(21),
				Some("move-token".to_owned()),
				Some("new.discord.media".to_owned())
			)]
		);
		assert_eq!(calls.active, Some((Id(21), 5)));
		// A move reported first never replays the server it is leaving.
		confirm(&mut calls);
		let moved = send(&mut calls, "VOICE_STATE_UPDATE", state(20));
		assert!(matches!(moved[0], Event::Voice(voice::Event::Moved { .. })));
		assert!(server_events(&moved).is_empty());
		// Nor a server Discord named for the channel being left.
		confirm(&mut calls);
		let mut named = server;
		named["channel_id"] = json!(Id(20));
		named["token"] = json!("failover-token");
		send(&mut calls, "VOICE_SERVER_UPDATE", named.clone());
		let moved = send(&mut calls, "VOICE_STATE_UPDATE", state(21));
		assert!(matches!(moved[0], Event::Voice(voice::Event::Moved { .. })));
		assert!(server_events(&moved).is_empty());
		// A server named for the move's target never reaches the current channel: it waits
		// for the move and then carries it.
		confirm(&mut calls);
		let revision = calls.negotiation_revision;
		named["token"] = json!("target-token");
		assert!(send(&mut calls, "VOICE_SERVER_UPDATE", named.clone()).is_empty());
		assert_eq!(calls.negotiation_revision, revision);
		let moved = send(&mut calls, "VOICE_STATE_UPDATE", state(20));
		assert_eq!(
			server_events(&moved),
			[(
				Id(20),
				Some("target-token".to_owned()),
				Some("new.discord.media".to_owned())
			)]
		);
		assert_ne!(calls.negotiation_revision, revision);
		// The next move's server, then a late update still naming the channel left behind:
		// neither touches this channel, and the move takes its own.
		let revision = calls.negotiation_revision;
		named["channel_id"] = json!(Id(22));
		named["token"] = json!("next-token");
		assert!(send(&mut calls, "VOICE_SERVER_UPDATE", named.clone()).is_empty());
		named["channel_id"] = json!(Id(21));
		named["token"] = json!("late-token");
		assert!(send(&mut calls, "VOICE_SERVER_UPDATE", named).is_empty());
		assert_eq!(calls.negotiation_revision, revision);
		let moved = send(&mut calls, "VOICE_STATE_UPDATE", state(22));
		assert_eq!(
			server_events(&moved),
			[(
				Id(22),
				Some("next-token".to_owned()),
				Some("new.discord.media".to_owned())
			)]
		);
	}

	#[test]
	fn guild_join_roster_and_departure_are_scoped_and_bounded() {
		{
			let mut calls = Calls::default();
			calls.allowed.insert(Id(20), Some(Id(10)));
			calls.allowed.insert(Id(21), Some(Id(10)));
			let events = Mutex::new(Vec::new());
			let emit = |event| {
				events.lock().unwrap().push(event);
				Ok(())
			};
			let mut guild: GuildDto = decode(br#"{"id":"10","voice_states":[{"channel_id":"20","user_id":"2","mute":true,"deaf":true}],"members":[{"user":{"id":"2","username":"Synthetic","avatar":"0123456789abcdef0123456789abcdef"},"nick":"Room member"}]}"#).unwrap();
			let Event::Voice(voice::Event::Snapshot { participants, .. }) =
				calls.snapshot(&mut guild, false)
			else {
				panic!("roster");
			};
			assert_eq!(
				participants[0].member.as_ref().unwrap().nick.as_deref(),
				Some("Room member")
			);
			assert!(participants[0].participant.muted && participants[0].participant.deafened);
			// A later guild payload without voice states keeps the people already in voice.
			let mut refresh: GuildDto = decode(br#"{"id":"10"}"#).unwrap();
			assert!(matches!(
				calls.snapshot(&mut refresh, false),
				Event::Voice(voice::Event::Snapshot { partial: true, .. })
			));
			assert!(
				participants[0].participant.server_muted
					&& participants[0].participant.server_deafened
			);
			assert!(calls.active.is_none());
			let Frame::Text(join) = calls
				.packet(Command::Join {
					channel: Id(20),
					request: 5,
					ring: false,
					mute: true,
					deaf: true,
				})
				.unwrap()
				.unwrap()
			else {
				panic!("join");
			};
			let join: serde_json::Value = serde_json::from_str(&join).unwrap();
			assert_eq!(join["d"]["guild_id"], "10");
			assert_eq!(join["d"]["self_mute"], true);
			assert_eq!(join["d"]["self_deaf"], true);
			let Frame::Text(info) = calls.channel_info_packet(Id(20)).unwrap() else {
				panic!("channel info");
			};
			let info: serde_json::Value = serde_json::from_str(&info).unwrap();
			assert_eq!(
				info,
				json!({"op":43,"d":{"guild_id":"10","fields":["voice_start_time"]}})
			);
			calls
				.dispatch(
					"CHANNEL_INFO",
					br#"{"guild_id":"10","channels":[{"id":"20","voice_start_time":1700000000}]}"#,
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert!(matches!(
				events.lock().unwrap()[0],
				Event::Voice(voice::Event::ChannelStarted {
					guild: Id(10),
					channel: Id(20),
					unix_seconds: Some(1_700_000_000)
				})
			));
			calls
				.dispatch(
					"VOICE_SERVER_UPDATE",
					br#"{"guild_id":"99","token":"synthetic","endpoint":"voice.discord.media:443"}"#,
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert_eq!(events.lock().unwrap().len(), 1);
			calls
				.dispatch(
					"VOICE_SERVER_UPDATE",
					br#"{"guild_id":"10","token":"synthetic","endpoint":"voice.discord.media:443"}"#,
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert!(matches!(
				events.lock().unwrap()[1],
				Event::Voice(voice::Event::Server {
					channel: Id(20),
					request: 5,
					..
				})
			));
			calls.dispatch("VOICE_STATE_UPDATE", br#"{"guild_id":"10","channel_id":"20","user_id":"1","session_id":"synthetic-session","suppress":true}"#, Some(Id(1)), &emit).unwrap();
			assert!(matches!(
				events.lock().unwrap()[2],
				Event::Voice(voice::Event::State {
					request: Some(5),
					server_muted: false,
					suppressed: true,
					muted: true,
					..
				})
			));
			let Frame::Text(leave) = calls
				.packet(Command::Leave {
					channel: Id(20),
					request: 5,
				})
				.unwrap()
				.unwrap()
			else {
				panic!("leave");
			};
			let leave: serde_json::Value = serde_json::from_str(&leave).unwrap();
			assert_eq!(leave["d"]["guild_id"], "10");
			assert!(leave["d"]["channel_id"].is_null());
			calls
				.dispatch(
					"VOICE_STATE_UPDATE",
					br#"{"guild_id":"99","channel_id":null,"user_id":"1"}"#,
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert!(calls.departing.is_some());
			calls
				.dispatch(
					"VOICE_STATE_UPDATE",
					br#"{"guild_id":"10","channel_id":null,"user_id":"1"}"#,
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert!(calls.departing.is_none());
			calls
				.packet(Command::Join {
					channel: Id(21),
					request: 6,
					ring: false,
					mute: false,
					deaf: false,
				})
				.unwrap();
			calls
				.passive(
					decode(br#"{"guild_id":"10","removed_voice_states":["1"]}"#).unwrap(),
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert!(calls.active.is_none());
			assert!(matches!(
				events.lock().unwrap().last(),
				Some(Event::Voice(voice::Event::State {
					request: Some(6),
					channel: None,
					..
				}))
			));
			guild.voice_states = (0..=voice::MAX_ROSTER)
				.map(|_| decode(br#"{"channel_id":"20","user_id":"2"}"#).unwrap())
				.collect();
			assert!(matches!(
				calls.snapshot(&mut guild, false),
				Event::Voice(voice::Event::Snapshot { participants, .. })
					if participants.len() == voice::MAX_ROSTER
			));
		}
		{
			let mut calls = Calls::default();
			calls.allowed.insert(Id(20), Some(Id(10)));
			calls
				.packet(Command::Join {
					channel: Id(20),
					request: 1,
					ring: false,
					mute: false,
					deaf: false,
				})
				.unwrap();
			calls.allowed.remove(&Id(20));
			assert!(matches!(
				calls.packet(Command::SetMute {
					channel: Id(20),
					request: 1,
					mute: false,
					deaf: false
				}),
				Err(Failure::Forbidden)
			));
			let events = Mutex::new(Vec::new());
			let emit = |event| {
				events.lock().unwrap().push(event);
				Ok(())
			};
			calls.dispatch("VOICE_SERVER_UPDATE", br#"{"guild_id":"10","token":"synthetic-revoked-secret","endpoint":"voice.discord.media:443"}"#, Some(Id(1)), &emit).unwrap();
			assert!(events.lock().unwrap().is_empty());
			assert!(
				calls
					.packet(Command::Leave {
						channel: Id(20),
						request: 1
					})
					.unwrap()
					.is_some()
			);
			calls
				.dispatch(
					"VOICE_STATE_UPDATE",
					br#"{"guild_id":"10","channel_id":null,"user_id":"1"}"#,
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			assert!(calls.active.is_none());
			assert!(calls.departing.is_none());
			calls.allowed.insert(Id(20), Some(Id(10)));
			calls
				.packet(Command::Join {
					channel: Id(20),
					request: 2,
					ring: false,
					mute: false,
					deaf: false,
				})
				.unwrap();
			calls.allowed.remove(&Id(20));
			calls.dispatch("VOICE_STATE_UPDATE", br#"{"guild_id":"10","channel_id":"20","user_id":"1","session_id":"synthetic-revoked-session"}"#, Some(Id(1)), &emit).unwrap();
			assert!(calls.active.is_none());
			assert!(matches!(
				events.lock().unwrap().last(),
				Some(Event::Voice(voice::Event::State {
					channel: None,
					session: None,
					request: Some(2),
					..
				}))
			));
		}
	}

	#[test]
	fn four_stream_watches_route_setup_and_teardown_by_stream_key() {
		let mut calls = Calls::default();
		let owner = Some(Id(1));
		let channel = Id(20);
		calls.allowed.insert(channel, Some(Id(10)));
		calls
			.packet(Command::Join {
				channel,
				request: 7,
				ring: false,
				mute: false,
				deaf: false,
			})
			.unwrap();
		let watch = |streamer, stream_request| Command::WatchStream {
			channel,
			request: 7,
			streamer: Id(streamer),
			stream_request,
		};
		for (streamer, request) in [(2, 8), (3, 9), (5, 11), (6, 12)] {
			if streamer == 3 {
				assert!(matches!(
					calls.stream_packet(watch(streamer, 8), owner),
					Err(Failure::Forbidden)
				));
			}
			assert!(
				calls
					.stream_packet(watch(streamer, request), owner)
					.unwrap()
					.is_some()
			);
		}
		assert!(matches!(
			calls.stream_packet(watch(4, 10), owner),
			Err(Failure::Forbidden)
		));
		let events = Mutex::new(Vec::new());
		let emit = |event| {
			events.lock().unwrap().push(event);
			Ok(())
		};
		for (streamer, rtc) in [(3, 30), (2, 40)] {
			let setup = json!({"stream_key": format!("guild:10:20:{streamer}"), "rtc_server_id": rtc.to_string()}).to_string();
			calls
				.dispatch("STREAM_CREATE", setup.as_bytes(), owner, &emit)
				.unwrap();
		}
		let events = events.lock().unwrap();
		for (event, (user, request, rtc)) in events.iter().zip([(3, 9, 30), (2, 8, 40)]) {
			assert!(matches!(event, Event::Voice(voice::Event::Watch {
				streamer, stream_request, event: screen::Event::Created { rtc_server, .. }, ..
			}) if (*streamer, *stream_request, *rtc_server) == (Id(user), request, Id(rtc))));
		}
		assert_eq!(events.len(), 2);
		drop(events);

		let stop = |stream_request| Command::StopWatching {
			channel,
			request: 7,
			stream_request,
		};
		let Some(Frame::Text(packet)) = calls.stream_packet(stop(8), owner).unwrap() else {
			panic!("expected stop packet");
		};
		let packet: serde_json::Value = serde_json::from_str(&packet).unwrap();
		assert_eq!(packet["d"]["stream_key"], "guild:10:20:2");
		assert!(calls.stream_packet(watch(4, 10), owner).unwrap().is_some());
		calls
			.dispatch(
				"STREAM_DELETE",
				br#"{"stream_key":"guild:10:20:3"}"#,
				owner,
				&emit,
			)
			.unwrap();
		assert!(calls.stream_packet(stop(9), owner).unwrap().is_none());
		assert!(calls.stream_packet(stop(10), owner).unwrap().is_some());
	}

	#[test]
	fn screen_stream_matches_one_call_attempt_until_delete() {
		let mut calls = Calls::default();
		calls.allowed.insert(Id(20), Some(Id(10)));
		calls
			.packet(Command::Join {
				channel: Id(20),
				request: 7,
				ring: false,
				mute: false,
				deaf: false,
			})
			.unwrap();
		let Frame::Text(create) = calls
			.stream_packet(
				Command::StartStream {
					channel: Id(20),
					request: 7,
					stream_request: 8,
				},
				Some(Id(1)),
			)
			.unwrap()
			.unwrap()
		else {
			panic!("expected stream create");
		};
		let packet: serde_json::Value = serde_json::from_str(&create).unwrap();
		assert_eq!(packet["op"], 18);
		assert_eq!(packet["d"]["type"], "guild");
		assert_eq!(packet["d"]["guild_id"], "10");
		assert!(packet["d"]["preferred_region"].is_null());

		let events = Mutex::new(Vec::new());
		let emit = |event| {
			events.lock().unwrap().push(event);
			Ok(())
		};
		calls
			.dispatch(
				"STREAM_CREATE",
				br#"{"stream_key":"guild:10:20:2","rtc_server_id":"30","rtc_channel_id":"31"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		calls
			.dispatch(
				"STREAM_CREATE",
				br#"{"stream_key":"guild:10:20:1","rtc_server_id":"30","rtc_channel_id":"31"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		calls.dispatch(
			"STREAM_SERVER_UPDATE",
			br#"{"stream_key":"guild:10:20:1","token":"synthetic-stream-token","endpoint":null}"#,
			Some(Id(1)),
			&emit,
		).unwrap();
		calls
			.dispatch(
				"STREAM_CREATE",
				br#"{"stream_key":"guild:10:20:1","rtc_server_id":"32","rtc_channel_id":"33"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		assert!(matches!(
			&events.lock().unwrap()[0],
			Event::Voice(voice::Event::Stream {
				channel: Id(20),
				request: 7,
				stream_request: 8,
				event: screen::Event::Created {
					rtc_server: Id(30),
					rtc_channel: Id(31)
				}
			})
		));
		assert!(matches!(
			&events.lock().unwrap()[1],
			Event::Voice(voice::Event::Stream {
				event: screen::Event::Server { token: Some(token), endpoint: None }, ..
			}) if token.expose() == "synthetic-stream-token"
		));
		assert!(matches!(
			&events.lock().unwrap()[2],
			Event::Voice(voice::Event::Stream {
				event: screen::Event::Failed("Discord changed screen-share connection identity"),
				..
			})
		));
		for key in ["guild:10:20:2", "guild:10:20:1"] {
			calls
				.dispatch(
					"STREAM_UPDATE",
					format!(r#"{{"stream_key":"{key}","viewer_ids":["4","5"],"paused":false}}"#)
						.as_bytes(),
					Some(Id(1)),
					&emit,
				)
				.unwrap();
		}
		assert!(matches!(
			events.lock().unwrap().remove(3),
			Event::Voice(voice::Event::Stream {
				stream_request: 8,
				event: screen::Event::Viewers(2),
				..
			})
		));
		assert_eq!(
			events.lock().unwrap().len(),
			3,
			"other streams' viewers are ignored"
		);

		let Frame::Text(delete) = calls
			.stream_packet(
				Command::StopStream {
					channel: Id(20),
					request: 7,
					stream_request: 8,
				},
				Some(Id(1)),
			)
			.unwrap()
			.unwrap()
		else {
			panic!("expected stream delete");
		};
		assert_eq!(
			serde_json::from_str::<serde_json::Value>(&delete).unwrap()["op"],
			19
		);
		assert!(
			calls
				.stream_packet(
					Command::StartStream {
						channel: Id(20),
						request: 7,
						stream_request: 9
					},
					Some(Id(1)),
				)
				.is_err()
		);
		calls
			.dispatch(
				"STREAM_DELETE",
				br#"{"stream_key":"guild:10:20:1"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		assert!(matches!(
			&events.lock().unwrap()[3],
			Event::Voice(voice::Event::Stream {
				event: screen::Event::Deleted { reason: None },
				..
			})
		));
		calls.dispatch(
			"STREAM_SERVER_UPDATE",
			br#"{"stream_key":"guild:10:20:1","token":"stale-token","endpoint":"stale.invalid"}"#,
			Some(Id(1)),
			&emit,
		).unwrap();
		assert_eq!(events.lock().unwrap().len(), 4);
	}

	#[test]
	fn a_private_call_stream_names_its_owner_for_the_sound_cue() {
		let mut calls = Calls::default();
		calls.allowed.insert(Id(20), None);
		calls
			.packet(Command::Join {
				channel: Id(20),
				request: 7,
				ring: false,
				mute: false,
				deaf: false,
			})
			.unwrap();
		let events = Mutex::new(Vec::new());
		let emit = |event| {
			events.lock().unwrap().push(event);
			Ok(())
		};
		// Another participant's stream is announced by its key: private calls do not set
		// `self_stream` on their participants, so the live badge and cue need this event.
		calls
			.dispatch(
				"STREAM_CREATE",
				br#"{"stream_key":"call:20:2","rtc_server_id":"30","rtc_channel_id":"31"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		assert!(matches!(
			events.lock().unwrap().pop().unwrap(),
			Event::Voice(voice::Event::ParticipantStream {
				channel: Id(20),
				user: Id(2),
				streaming: true,
			})
		));
		// Another conversation's stream and a viewer refresh say nothing about this call.
		for (kind, data) in [
			("STREAM_CREATE", br#"{"stream_key":"call:21:2"}"#.as_slice()),
			("STREAM_DELETE", br#"{"stream_key":"call:21:2"}"#.as_slice()),
			(
				"STREAM_UPDATE",
				br#"{"stream_key":"call:20:2","viewer_ids":[]}"#.as_slice(),
			),
		] {
			calls.dispatch(kind, data, Some(Id(1)), &emit).unwrap();
			assert!(events.lock().unwrap().is_empty(), "{kind}");
		}
		calls
			.dispatch(
				"STREAM_DELETE",
				br#"{"stream_key":"call:20:2"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		assert!(matches!(
			events.lock().unwrap().pop().unwrap(),
			Event::Voice(voice::Event::ParticipantStream {
				channel: Id(20),
				user: Id(2),
				streaming: false,
			})
		));
		// Leaving the call keeps the channel as an allowed private conversation: a later
		// deletion still clears the retained share, while a creation needs the joined call.
		calls.active = None;
		calls
			.dispatch(
				"STREAM_DELETE",
				br#"{"stream_key":"call:20:2"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		assert!(matches!(
			events.lock().unwrap().pop().unwrap(),
			Event::Voice(voice::Event::ParticipantStream {
				channel: Id(20),
				user: Id(2),
				streaming: false,
			})
		));
		calls
			.dispatch(
				"STREAM_CREATE",
				br#"{"stream_key":"call:20:2","rtc_server_id":"30","rtc_channel_id":"31"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		assert!(
			events.lock().unwrap().is_empty(),
			"a creation needs the joined call"
		);
	}

	#[test]
	fn stopping_a_watch_does_not_end_the_participants_stream() {
		let mut calls = Calls::default();
		calls.allowed.insert(Id(20), None);
		calls
			.packet(Command::Join {
				channel: Id(20),
				request: 7,
				ring: false,
				mute: false,
				deaf: false,
			})
			.unwrap();
		let events = Mutex::new(Vec::new());
		let emit = |event| {
			events.lock().unwrap().push(event);
			Ok(())
		};
		calls
			.dispatch(
				"STREAM_CREATE",
				br#"{"stream_key":"call:20:2","rtc_server_id":"30","rtc_channel_id":"31"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		assert!(matches!(
			events.lock().unwrap().pop().unwrap(),
			Event::Voice(voice::Event::ParticipantStream {
				channel: Id(20),
				user: Id(2),
				streaming: true,
			})
		));
		calls
			.stream_packet(
				Command::WatchStream {
					channel: Id(20),
					request: 7,
					stream_request: 1,
					streamer: Id(2),
				},
				Some(Id(1)),
			)
			.unwrap();
		calls
			.stream_packet(
				Command::StopWatching {
					channel: Id(20),
					request: 7,
					stream_request: 1,
				},
				Some(Id(1)),
			)
			.unwrap();
		// Discord echoes our own stop back as a delete for this client only; the
		// participant is still streaming, so nothing about their stream changes
		// and the share can be watched again.
		calls
			.dispatch(
				"STREAM_DELETE",
				br#"{"stream_key":"call:20:2"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		assert!(
			events.lock().unwrap().is_empty(),
			"our own stop echoed back must not end their stream"
		);
		// A later genuine end (no stop of ours outstanding) still clears it.
		calls
			.dispatch(
				"STREAM_DELETE",
				br#"{"stream_key":"call:20:2"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		assert!(matches!(
			events.lock().unwrap().pop().unwrap(),
			Event::Voice(voice::Event::ParticipantStream {
				channel: Id(20),
				user: Id(2),
				streaming: false,
			})
		));

		let watch = |stream_request| Command::WatchStream {
			channel: Id(20),
			request: 7,
			stream_request,
			streamer: Id(2),
		};
		let stop = |stream_request| Command::StopWatching {
			channel: Id(20),
			request: 7,
			stream_request,
		};
		let announce = |calls: &mut Calls| {
			calls
				.dispatch(
					"STREAM_CREATE",
					br#"{"stream_key":"call:20:2","rtc_server_id":"30","rtc_channel_id":"31"}"#,
					Some(Id(1)),
					&emit,
				)
				.unwrap();
			events.lock().unwrap().clear();
		};
		let delete = |calls: &mut Calls, payload: &[u8]| {
			calls
				.dispatch("STREAM_DELETE", payload, Some(Id(1)), &emit)
				.unwrap();
		};
		let plain_delete = br#"{"stream_key":"call:20:2"}"#;

		// A creation replying to the cancelled watch arrives after our stop: it
		// must not disarm the stop echo that follows it.
		announce(&mut calls);
		calls.stream_packet(watch(2), Some(Id(1))).unwrap();
		calls.stream_packet(stop(2), Some(Id(1))).unwrap();
		calls.watch_stop_sent();
		calls
			.dispatch(
				"STREAM_CREATE",
				br#"{"stream_key":"call:20:2","rtc_server_id":"30","rtc_channel_id":"31"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		events.lock().unwrap().clear();
		delete(&mut calls, plain_delete);
		assert!(
			events.lock().unwrap().is_empty(),
			"the stop echo must stay suppressed after a late creation"
		);

		// Stop, rewatch the same stream, then the old echo arrives: the new watch
		// survives and still receives its setup.
		calls.stream_packet(watch(3), Some(Id(1))).unwrap();
		calls.stream_packet(stop(3), Some(Id(1))).unwrap();
		calls.stream_packet(watch(4), Some(Id(1))).unwrap();
		delete(&mut calls, plain_delete);
		assert!(
			events.lock().unwrap().is_empty(),
			"the old stop echo must not delete the new watch"
		);
		calls
			.dispatch(
				"STREAM_CREATE",
				br#"{"stream_key":"call:20:2","rtc_server_id":"30","rtc_channel_id":"31"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		assert!(matches!(
			events.lock().unwrap().pop().unwrap(),
			Event::Voice(voice::Event::Watch {
				stream_request: 4,
				event: screen::Event::Created { .. },
				..
			})
		));

		// An explicit stream-ended reason is never our own echo, even with a stop
		// record outstanding for the key.
		calls.stream_packet(stop(4), Some(Id(1))).unwrap();
		delete(
			&mut calls,
			br#"{"stream_key":"call:20:2","reason":"stream_ended"}"#,
		);
		assert!(matches!(
			events.lock().unwrap().pop().unwrap(),
			Event::Voice(voice::Event::ParticipantStream {
				streaming: false,
				..
			})
		));

		// A stop whose packet never reached Discord leaves no echo: rolling its
		// record back lets the next genuine delete clear the participant.
		announce(&mut calls);
		calls.stream_packet(watch(5), Some(Id(1))).unwrap();
		calls.stream_packet(stop(5), Some(Id(1))).unwrap();
		calls.watch_stop_send_failed();
		delete(&mut calls, plain_delete);
		assert!(matches!(
			events.lock().unwrap().pop().unwrap(),
			Event::Voice(voice::Event::ParticipantStream {
				streaming: false,
				..
			})
		));

		// A failed re-stop rolls back only its own entry: the earlier confirmed
		// stop's echo is still suppressed, and the failed packet echoes nothing.
		announce(&mut calls);
		calls.stream_packet(watch(6), Some(Id(1))).unwrap();
		calls.stream_packet(stop(6), Some(Id(1))).unwrap();
		calls.watch_stop_sent();
		calls.stream_packet(watch(7), Some(Id(1))).unwrap();
		calls.stream_packet(stop(7), Some(Id(1))).unwrap();
		calls.watch_stop_send_failed();
		delete(&mut calls, plain_delete);
		assert!(
			events.lock().unwrap().is_empty(),
			"the first stop's echo stays suppressed after a failed re-stop"
		);
		delete(&mut calls, plain_delete);
		assert!(
			matches!(
				events.lock().unwrap().pop().unwrap(),
				Event::Voice(voice::Event::ParticipantStream {
					streaming: false,
					..
				})
			),
			"one entry per sent stop: the failed re-stop left no second suppression"
		);

		// A stop echo arriving after Leave retires its record (and still emits),
		// so rejoining cannot swallow the next genuine delete as that old echo.
		announce(&mut calls);
		calls.stream_packet(watch(8), Some(Id(1))).unwrap();
		calls.stream_packet(stop(8), Some(Id(1))).unwrap();
		calls.watch_stop_sent();
		calls
			.packet(Command::Leave {
				channel: Id(20),
				request: 7,
			})
			.unwrap();
		delete(&mut calls, plain_delete);
		assert!(matches!(
			events.lock().unwrap().pop().unwrap(),
			Event::Voice(voice::Event::ParticipantStream {
				streaming: false,
				..
			})
		));
		calls
			.dispatch(
				"VOICE_STATE_UPDATE",
				br#"{"channel_id":null,"user_id":"1"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		calls
			.packet(Command::Join {
				channel: Id(20),
				request: 9,
				ring: false,
				mute: false,
				deaf: false,
			})
			.unwrap();
		announce(&mut calls);
		delete(&mut calls, plain_delete);
		assert!(matches!(
			events.lock().unwrap().pop().unwrap(),
			Event::Voice(voice::Event::ParticipantStream {
				streaming: false,
				..
			})
		));

		// Rolling back a failed stop at capacity also restores the oldest record it
		// evicted: that stop's echo stays suppressed, the failed stop's does not.
		events.lock().unwrap().clear();
		for user in 9..18u64 {
			calls
				.stream_packet(
					Command::WatchStream {
						channel: Id(20),
						request: 9,
						stream_request: user,
						streamer: Id(user),
					},
					Some(Id(1)),
				)
				.unwrap();
			calls
				.stream_packet(
					Command::StopWatching {
						channel: Id(20),
						request: 9,
						stream_request: user,
					},
					Some(Id(1)),
				)
				.unwrap();
			calls.watch_stop_sent();
		}
		calls
			.stream_packet(
				Command::WatchStream {
					channel: Id(20),
					request: 9,
					stream_request: 26,
					streamer: Id(26),
				},
				Some(Id(1)),
			)
			.unwrap();
		calls
			.stream_packet(
				Command::StopWatching {
					channel: Id(20),
					request: 9,
					stream_request: 26,
				},
				Some(Id(1)),
			)
			.unwrap();
		calls.watch_stop_send_failed();
		delete(&mut calls, br#"{"stream_key":"call:20:9"}"#);
		assert!(matches!(
			events.lock().unwrap().pop(),
			Some(Event::Voice(voice::Event::ParticipantStream {
				user: Id(9),
				streaming: false,
				..
			}))
		));
		delete(&mut calls, br#"{"stream_key":"call:20:10"}"#);
		assert!(
			events.lock().unwrap().is_empty(),
			"the evicted record is restored by the rollback"
		);
		delete(&mut calls, br#"{"stream_key":"call:20:26"}"#);
		assert!(matches!(
			events.lock().unwrap().pop().unwrap(),
			Event::Voice(voice::Event::ParticipantStream {
				user: Id(26),
				streaming: false,
				..
			})
		));
	}

	#[test]
	fn stopping_a_guild_watch_does_not_end_the_new_view() {
		let mut calls = Calls::default();
		calls.allowed.insert(Id(20), Some(Id(10)));
		calls
			.packet(Command::Join {
				channel: Id(20),
				request: 7,
				ring: false,
				mute: false,
				deaf: false,
			})
			.unwrap();
		let events = Mutex::new(Vec::new());
		let emit = |event| {
			events.lock().unwrap().push(event);
			Ok(())
		};
		let watch = |stream_request| Command::WatchStream {
			channel: Id(20),
			request: 7,
			streamer: Id(2),
			stream_request,
		};
		let stop = |stream_request| Command::StopWatching {
			channel: Id(20),
			request: 7,
			stream_request,
		};
		let key = br#"{"stream_key":"guild:10:20:2"}"#;
		// Watch, stop, rewatch the same guild share, then our own stop echo arrives:
		// it must not delete the fresh watch or its setup may never arrive.
		calls.stream_packet(watch(1), Some(Id(1))).unwrap();
		calls.stream_packet(stop(1), Some(Id(1))).unwrap();
		calls.watch_stop_sent();
		calls.stream_packet(watch(2), Some(Id(1))).unwrap();
		calls
			.dispatch("STREAM_DELETE", key, Some(Id(1)), &emit)
			.unwrap();
		assert!(
			events.lock().unwrap().is_empty(),
			"the old stop echo must not end the new guild view"
		);
		calls
			.dispatch(
				"STREAM_CREATE",
				br#"{"stream_key":"guild:10:20:2","rtc_server_id":"30","rtc_channel_id":"31"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		assert!(matches!(
			events.lock().unwrap().pop().unwrap(),
			Event::Voice(voice::Event::Watch {
				stream_request: 2,
				event: screen::Event::Created { .. },
				..
			})
		));
		// A genuine end still reaches the live watch.
		calls
			.dispatch("STREAM_DELETE", key, Some(Id(1)), &emit)
			.unwrap();
		assert!(matches!(
			events.lock().unwrap().pop().unwrap(),
			Event::Voice(voice::Event::Watch {
				stream_request: 2,
				event: screen::Event::Deleted { .. },
				..
			})
		));
		// Two stops before their echoes: each echo consumes one entry, so the
		// second echo must not end the view reopened after both stops.
		calls.stream_packet(watch(3), Some(Id(1))).unwrap();
		calls.stream_packet(stop(3), Some(Id(1))).unwrap();
		calls.watch_stop_sent();
		calls.stream_packet(watch(4), Some(Id(1))).unwrap();
		calls.stream_packet(stop(4), Some(Id(1))).unwrap();
		calls.watch_stop_sent();
		calls.stream_packet(watch(5), Some(Id(1))).unwrap();
		for _ in 0..2 {
			calls
				.dispatch("STREAM_DELETE", key, Some(Id(1)), &emit)
				.unwrap();
			assert!(
				events.lock().unwrap().is_empty(),
				"each stop echo consumes one entry and must not end the reopened view"
			);
		}
		calls
			.dispatch(
				"STREAM_CREATE",
				br#"{"stream_key":"guild:10:20:2","rtc_server_id":"30","rtc_channel_id":"31"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		assert!(matches!(
			events.lock().unwrap().pop().unwrap(),
			Event::Voice(voice::Event::Watch {
				stream_request: 5,
				event: screen::Event::Created { .. },
				..
			})
		));
	}

	#[test]
	fn stage_gateway_events_propagate_instances_and_voice_state() {
		let mut calls = Calls::default();
		calls.allowed.insert(Id(38), Some(Id(10)));
		let events = Mutex::new(Vec::new());
		let emit = |event| {
			events.lock().unwrap().push(event);
			Ok(())
		};
		calls
			.dispatch(
				"STAGE_INSTANCE_CREATE",
				br#"{"id":"9","guild_id":"10","channel_id":"38","topic":"Roadmap Q&A","privacy_level":2}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		calls
			.dispatch(
				"STAGE_INSTANCE_UPDATE",
				br#"{"id":"9","guild_id":"10","channel_id":"38","topic":"Updated Q&A","privacy_level":2}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		calls
			.dispatch(
				"STAGE_INSTANCE_DELETE",
				br#"{"guild_id":"10","channel_id":"38"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		// Ignored for disallowed/unknown channels and malformed optional payloads (no session reset).
		calls
			.dispatch(
				"STAGE_INSTANCE_CREATE",
				br#"{"id":"10","guild_id":"10","channel_id":"999","topic":"Hidden","privacy_level":2}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		calls
			.dispatch(
				"STAGE_INSTANCE_CREATE",
				br#"{"id":"10","guild_id":"10","channel_id":"38","topic":"   ","privacy_level":2}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		calls
			.dispatch(
				"STAGE_INSTANCE_DELETE",
				br#"{"guild_id":"bad"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		calls
			.dispatch(
				"VOICE_STATE_UPDATE",
				br#"{"guild_id":"10","channel_id":"38","user_id":"2","suppress":true,"request_to_speak_timestamp":"2026-12-05T00:00:00Z"}"#,
				Some(Id(1)),
				&emit,
			)
			.unwrap();
		let log = events.lock().unwrap();
		assert_eq!(log.len(), 4);
		assert!(matches!(
			&log[0],
			Event::Voice(voice::Event::StageUpsert(inst)) if inst.topic == "Roadmap Q&A"
		));
		assert!(matches!(
			&log[1],
			Event::Voice(voice::Event::StageUpsert(inst)) if inst.topic == "Updated Q&A"
		));
		assert!(matches!(
			&log[2],
			Event::Voice(voice::Event::StageDelete {
				guild: Id(10),
				channel: Id(38)
			})
		));
		assert!(matches!(
			&log[3],
			Event::Voice(voice::Event::State {
				suppressed: true,
				request_to_speak: true,
				server_muted: false,
				..
			})
		));

		// READY stage_snapshot reports semantically discarded rows (e.g. blank topic) while retaining valid rows.
		let mut guild: GuildDto = serde_json::from_str(
			r#"{"id":"10","properties":{"name":"Guild"},"channels":[],"stage_instances":[{"id":"8","guild_id":"10","channel_id":"38","topic":"   ","privacy_level":2},{"id":"9","guild_id":"10","channel_id":"38","topic":"Good","privacy_level":null}]}"#,
		)
		.unwrap();
		let (snapshot, skipped) = calls.stage_snapshot(&mut guild);
		assert!(skipped, "invalid Stage row must set startup warning flag");
		assert!(matches!(
			snapshot,
			Event::Voice(voice::Event::StageSnapshot {
				guild: Some(Id(10)),
				instances
			}) if instances.len() == 1 && instances[0].topic == "Good"
		));
	}
}
