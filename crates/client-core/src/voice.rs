//! One explicitly joined DM or guild voice channel; bounded ephemeral participant state.
use crate::{
	State as ClientState,
	auth::{AuthState, Failure},
	screen,
};
use model::{Id, Member};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
pub const MAX_PARTICIPANTS: usize = 64;
pub const MAX_WATCHED_STREAMS: usize = 2;
/// Why a join into a room already holding [`MAX_PARTICIPANTS`] people is refused.
pub const CALL_FULL: &str = "Voice channel exceeds the 64 participant limit";
/// Why a join into a guild channel at its user limit is refused.
pub const CHANNEL_FULL: &str = "This voice channel is full";
pub const MAX_DM_CALLS: usize = 64;
pub const MAX_DM_CALL_BYTES: usize = MAX_DM_CALLS * size_of::<Id>();
pub const MAX_ROSTER: usize = 4096;
pub const MAX_ROSTER_BYTES: usize = 1024 * 1024;
use std::fmt;
use zeroize::Zeroizing;

pub struct Secret(Zeroizing<String>);
impl Secret {
	pub fn new(value: String) -> Result<Self, Failure> {
		let value = Zeroizing::new(value);
		if value.is_empty() || value.len() > 2048 || !value.bytes().all(|b| b.is_ascii_graphic()) {
			return Err(Failure::Protocol);
		}
		Ok(Self(value))
	}
	pub fn expose(&self) -> &str {
		&self.0
	}
	pub(crate) fn bytes(&self) -> usize {
		self.0.capacity()
	}
}
impl fmt::Debug for Secret {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str("VoiceSecret([REDACTED])")
	}
}
pub struct VoiceConnection {
	pub channel: Id,
	pub guild: Option<Id>,
	pub user: Id,
	/// Expected peer for a one-to-one DM; groups use the authenticated voice roster.
	pub peer: Option<Id>,
	pub session: Secret,
	pub token: Secret,
	pub endpoint: String,
	pub request: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
	Connecting,
	ConnectingTransport,
	Discovering,
	OpeningAudio,
	Ringing,
	Securing,
	Connected,
	Waiting,
	Failed,
}
impl Phase {
	pub fn label(self) -> &'static str {
		match self {
			Self::ConnectingTransport => "Connecting to voice server...",
			Self::Discovering => "Checking voice network...",
			Self::OpeningAudio => "Opening audio devices...",
			Self::Connecting => "Connecting call…",
			Self::Ringing => "Ringing…",
			Self::Securing => "Securing audio…",
			Self::Waiting => "Connected · waiting for others",
			Self::Connected => "Voice connected",
			Self::Failed => "Call failed",
		}
	}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Participant {
	pub user: Id,
	pub muted: bool,
	pub deafened: bool,
	pub server_muted: bool,
	pub server_deafened: bool,
	/// Camera on (`self_video`); frames arrive on the call transport.
	pub video: bool,
	/// Go Live screen share announced: `self_stream`, or a private call's stream key. Viewing
	/// still needs an explicit watch.
	pub streaming: bool,
}
#[derive(Clone)]
pub struct RosterEntry {
	pub guild: Id,
	pub channel: Id,
	pub participant: Participant,
	pub member: Option<Member>,
}
impl RosterEntry {
	pub fn bytes(&self) -> usize {
		// The member is stored inline, so only its heap counts beyond `Self`.
		size_of::<Self>()
			+ self
				.member
				.as_ref()
				.map_or(0, |m| m.bytes() - size_of::<Member>())
	}
}

pub struct StreamPreview {
	pub guild: Id,
	pub channel: Id,
	pub user: Id,
	pub request: u64,
	pub loading: bool,
	pub url: Option<String>,
	pub error: Option<&'static str>,
}
/// Automatic rejoins after joined media drops before the call fails.
pub const MAX_REJOIN_ATTEMPTS: u8 = 3;
pub struct Call {
	pub channel: Id,
	pub guild: Option<Id>,
	pub connected_at: Option<Instant>,
	pub channel_started_at: Option<Instant>,
	pub server_muted: bool,
	pub server_deafened: bool,
	pub request: u64,
	pub phase: Phase,
	pub muted: bool,
	pub deafened: bool,
	pub participants: Vec<Participant>,
	pub camera: bool,
	/// Participant whose screen share this device explicitly chose to watch.
	/// Stable slots so removing one watch keeps the other's decoder and audio queue.
	pub watching: [Option<Id>; MAX_WATCHED_STREAMS],
	pub error: Option<&'static str>,
	/// Automatic rejoin after joined media dropped: the attempt (1-based) and why it dropped.
	/// Cleared once the replacement session connects.
	pub reconnecting: Option<(u8, &'static str)>,
}
impl Call {
	pub fn watches(&self, streamer: Id) -> bool {
		self.watching.contains(&Some(streamer))
	}

	pub fn primary_watched_stream(&self) -> Option<Id> {
		self.watching.into_iter().flatten().next()
	}

	pub fn has_watch_slot(&self) -> bool {
		self.watching.contains(&None)
	}

	pub(crate) fn unwatch(&mut self, streamer: Id) {
		for slot in &mut self.watching {
			if *slot == Some(streamer) {
				*slot = None;
			}
		}
	}

	fn retain_live_watches(&mut self) {
		for slot in &mut self.watching {
			if slot.is_some_and(|user| {
				!self
					.participants
					.iter()
					.any(|p| p.user == user && p.streaming)
			}) {
				*slot = None;
			}
		}
	}

	/// Discord's microphone indicator: deafening always reads (and is sent) as muted.
	pub fn self_muted(&self) -> bool {
		self.muted || self.deafened
	}
}
/// Applies one local mute (`deafen == false`) or deafen toggle to the latest `(muted, deafened)`.
///
/// `muted` is the microphone choice kept underneath a deafen, so undeafening restores it.
/// Unmuting while deafened clears both, as in Discord. Callers must pass the newest state,
/// never a snapshot taken before an earlier toggle in the same burst.
pub fn toggle_self_voice(muted: bool, deafened: bool, deafen: bool) -> (bool, bool) {
	match (deafen, deafened) {
		(true, _) => (muted, !deafened),
		(false, true) => (false, false),
		(false, false) => (!muted, false),
	}
}
#[derive(Default)]
pub struct State {
	pub active: Option<Call>,
	/// Last released local request: service departure or local-only abandonment.
	pub departed: Option<(Id, u64)>,
	/// A hangup the gateway stopped waiting for. Discord never confirmed it, but nothing
	/// blocks the next join any more, so a pending call switch may go ahead.
	pub abandoned: Option<(Id, u64)>,
	pub incoming: Option<Id>,
	/// One explicit outgoing attempt, confirmed only by service ringing recipients.
	outgoing: Option<(Id, u64, bool)>,
	/// Known service calls, independent of ringing and this device's media session.
	pub(crate) dm_calls: Vec<Id>,
	/// Last reported members of each known DM call, so answering or joining shows them at once.
	pub(crate) dm_participants: Vec<(Id, Vec<Participant>)>,
	/// Streams announced in the active private call before their participants arrived.
	pending_dm_streams: Vec<Id>,
	/// Service-confirmed ringing, at most 64 calls with 64 recipient IDs each.
	pub(crate) dm_ringing: Vec<(Id, Vec<Id>)>,
	pub ring_error: Option<(Id, u64, &'static str)>,
	pub roster: Vec<RosterEntry>,
	pub preview: Option<StreamPreview>,
	/// The call Discord moved into its channel. Being connected is the access there (documented
	/// for obfuscated channels), so the usual view and connect checks do not end that call.
	placed: Option<(Id, u64)>,
	sequence: u64,
}
impl State {
	/// Bounded, retained private-call membership across conversations.
	pub fn dm_call_participants(&self) -> impl Iterator<Item = (Id, &[Participant])> {
		self.dm_participants
			.iter()
			.map(|(channel, participants)| (*channel, participants.as_slice()))
	}
	/// Known private-call membership, including calls this device has not joined.
	pub fn dm_participants(&self, channel: Id) -> &[Participant] {
		self.dm_participants
			.iter()
			.find(|(id, _)| *id == channel)
			.map_or_else(
				|| {
					self.active
						.as_ref()
						.filter(|call| call.channel == channel && call.guild.is_none())
						.map_or(&[][..], |call| call.participants.as_slice())
				},
				|(_, participants)| participants.as_slice(),
			)
	}
	pub fn has_dm_call(&self, channel: Id) -> bool {
		self.dm_calls.contains(&channel)
	}
	pub fn ringing(&self, channel: Id) -> &[Id] {
		self.dm_ringing
			.iter()
			.find(|(id, _)| *id == channel)
			.map_or(&[], |(_, recipients)| recipients)
	}
}
#[derive(Clone, Copy, Debug)]
pub enum Command {
	/// Retire an unconfirmed local negotiation without changing service voice state.
	AbandonSession {
		channel: Id,
		request: u64,
	},
	/// Local transport accepted this Gateway negotiation candidate; never sent on the wire.
	ConfirmSession {
		channel: Id,
		request: u64,
		revision: u64,
	},
	Sync {
		channel: Id,
	},
	Ring {
		channel: Id,
		request: u64,
	},
	RingRecipient {
		channel: Id,
		request: u64,
		recipient: Id,
		stop: bool,
	},
	Join {
		channel: Id,
		request: u64,
		ring: bool,
		mute: bool,
		deaf: bool,
	},
	Leave {
		channel: Id,
		request: u64,
	},
	SetMute {
		channel: Id,
		request: u64,
		mute: bool,
		deaf: bool,
	},
	StartStream {
		channel: Id,
		request: u64,
		stream_request: u64,
	},
	StopStream {
		channel: Id,
		request: u64,
		stream_request: u64,
	},
	SetCamera {
		channel: Id,
		request: u64,
		enabled: bool,
	},
	WatchStream {
		channel: Id,
		request: u64,
		stream_request: u64,
		streamer: Id,
	},
	StopWatching {
		channel: Id,
		request: u64,
		stream_request: u64,
	},
	Decline {
		channel: Id,
	},
}
pub enum Event {
	/// Gateway accepted the current local transport candidate, scoped to its attempt.
	SessionConfirmed {
		channel: Id,
		request: u64,
		revision: u64,
	},
	/// Local confirmation admission failed; only the exact unconfirmed candidate may consume it.
	SessionConfirmationFailed {
		channel: Id,
		request: u64,
		revision: u64,
		message: &'static str,
	},
	/// The confirmed local voice session was replaced. No service hangup is needed.
	TakenOver {
		channel: Id,
		request: u64,
	},
	Departed {
		channel: Id,
		request: u64,
	},
	/// Discord moved this device's own session to another voice channel of the same server.
	/// The call follows it; no join is sent.
	Moved {
		from: Id,
		channel: Id,
		request: u64,
	},
	Snapshot {
		partial: bool,
		guild: Option<Id>,
		participants: Vec<RosterEntry>,
	},
	Call {
		channel: Id,
		ringing: Option<Vec<Id>>,
		participants: Option<Vec<Participant>>,
		unavailable: bool,
	},
	Deleted {
		channel: Id,
	},
	/// A stream in the active call started or ended, announced by its stream key. Private calls
	/// carry no `self_stream` on their participants, so this is their live signal.
	ParticipantStream {
		channel: Id,
		user: Id,
		streaming: bool,
	},
	ChannelStarted {
		guild: Id,
		channel: Id,
		unix_seconds: Option<u64>,
	},
	State {
		guild: Option<Id>,
		member: Option<Box<Member>>,
		server_muted: bool,
		server_deafened: bool,
		request: Option<u64>,
		channel: Option<Id>,
		user: Id,
		session: Option<Secret>,
		/// Bounded Gateway candidate identity; not a Discord session identifier.
		negotiation_revision: Option<u64>,
		muted: bool,
		deafened: bool,
		video: bool,
		streaming: bool,
	},
	Server {
		request: u64,
		channel: Id,
		negotiation_revision: Option<u64>,
		token: Option<Secret>,
		endpoint: Option<String>,
	},
	Progress {
		channel: Id,
		request: u64,
		phase: Phase,
	},
	Failed {
		channel: Id,
		request: u64,
		message: &'static str,
	},
	/// A recipient action failed; the joined call and its media remain active.
	RingFailed {
		channel: Id,
		request: u64,
		message: &'static str,
	},
	Stream {
		channel: Id,
		request: u64,
		stream_request: u64,
		event: screen::Event,
	},
	/// Negotiation for watching another participant's screen share.
	Watch {
		channel: Id,
		request: u64,
		stream_request: u64,
		streamer: Id,
		event: screen::Event,
	},
}
impl Event {
	pub fn bytes(&self) -> usize {
		match self {
			Self::Snapshot { participants, .. } => {
				participants.capacity() * size_of::<RosterEntry>()
					+ participants.iter().map(RosterEntry::bytes).sum::<usize>()
			}
			Self::Call {
				ringing,
				participants,
				..
			} => {
				ringing
					.as_ref()
					.map_or(0, |v| v.capacity() * size_of::<Id>())
					+ participants
						.as_ref()
						.map_or(0, |v| v.capacity() * size_of::<Participant>())
			}
			Self::State {
				session, member, ..
			} => {
				session.as_ref().map_or(0, Secret::bytes)
					+ member.as_deref().map_or(0, Member::bytes)
			}
			Self::Server {
				token, endpoint, ..
			} => {
				token.as_ref().map_or(0, Secret::bytes)
					+ endpoint.as_ref().map_or(0, String::capacity)
			}
			Self::Stream { event, .. } | Self::Watch { event, .. } => event.bytes(),
			_ => 0,
		}
	}
}
impl ClientState {
	pub fn request_stream_preview(
		&mut self,
		guild: Id,
		channel: Id,
		user: Id,
	) -> Option<crate::Command> {
		self.voice.sequence = self.voice.sequence.wrapping_add(1);
		let request = self.voice.sequence;
		let allowed = !self.demo
			&& self.auth == AuthState::Authenticated
			&& self.gateway_connected
			&& self.has_voice_access(channel)
			&& self.voice.roster.iter().any(|entry| {
				entry.guild == guild
					&& entry.channel == channel
					&& entry.participant.user == user
					&& entry.participant.streaming
			});
		self.voice.preview = Some(StreamPreview {
			guild,
			channel,
			user,
			request,
			loading: allowed,
			url: None,
			error: (!allowed).then_some("Stream preview unavailable while disconnected"),
		});
		allowed.then_some(crate::Command::StreamPreview {
			guild,
			channel,
			user,
			request,
		})
	}

	pub(crate) fn apply_stream_preview(
		&mut self,
		guild: Id,
		channel: Id,
		user: Id,
		request: u64,
		result: Result<String, Failure>,
	) {
		if let Err(failure) = &result
			&& failure.ends_session()
			&& *failure != Failure::Capacity
		{
			self.fail(*failure);
			return;
		}
		if !self.can_call(channel) {
			if self
				.voice
				.preview
				.as_ref()
				.is_some_and(|preview| preview.channel == channel)
			{
				self.voice.preview = None;
			}
			return;
		}
		let Some(preview) = self.voice.preview.as_mut().filter(|preview| {
			preview.guild == guild
				&& preview.channel == channel
				&& preview.user == user
				&& preview.request == request
		}) else {
			return;
		};
		preview.loading = false;
		match result {
			Ok(url) if url.len() <= 2048 => preview.url = Some(url),
			Ok(_) => preview.error = Some("Stream preview response was too large"),
			Err(_) => preview.error = Some("Stream preview hidden or unavailable"),
		}
	}

	pub fn outgoing_ring(&mut self) -> Option<Id> {
		let (channel, request, confirmed) = self.voice.outgoing?;
		if !self.can_call(channel)
			|| self.voice.active.as_ref().is_none_or(|call| {
				call.channel != channel
					|| call.request != request
					|| matches!(call.phase, Phase::Connected | Phase::Failed)
			}) {
			self.voice.outgoing = None;
			return None;
		}
		confirmed.then_some(channel)
	}
	pub fn can_call(&self, channel: Id) -> bool {
		!self.demo
			&& self.auth == AuthState::Authenticated
			&& self.gateway_connected
			&& self.has_voice_access(channel)
	}
	/// Why `channel` has no room for this account, if it is full: the most people a call can
	/// hold, or a guild channel's user limit, which members allowed to move others bypass.
	pub fn call_full(&self, channel: Id) -> Option<&'static str> {
		let own = self.user.as_ref().map(|user| user.id);
		let (count, present) = match self.channel(channel) {
			Some(c) if c.guild.is_some() => {
				let mut users = self
					.voice
					.roster
					.iter()
					.filter(|r| r.channel == channel)
					.map(|r| r.participant.user);
				let count = users.clone().count();
				(count, users.any(|user| Some(user) == own))
			}
			Some(_) => (self.voice.dm_participants(channel).len(), false),
			None => (0, false),
		};
		if count >= MAX_PARTICIPANTS {
			return Some(CALL_FULL);
		}
		let limit = self.channel(channel).and_then(|c| c.user_limit)?;
		// Being in the channel already, from another device, takes no extra place, even when a
		// moderator moved people in past the limit or it was lowered.
		(!present
			&& count >= usize::from(limit)
			&& self.permission(channel, model::permissions::MOVE_MEMBERS) != Some(true))
		.then_some(CHANNEL_FULL)
	}
	/// Whether Discord itself moved the active server call into `channel`, which may be one this
	/// account cannot view or join by itself, and whose navigation entry may not have arrived.
	pub(crate) fn placed_in(&self, channel: Id) -> bool {
		self.voice.active.as_ref().is_some_and(|call| {
			call.guild.is_some()
				&& call.channel == channel
				// Retrying a failed call is an explicit join and takes the ordinary checks.
				&& call.phase != Phase::Failed
				&& self.voice.placed == Some((channel, call.request))
		})
	}
	pub(crate) fn has_voice_access(&self, channel: Id) -> bool {
		if self.placed_in(channel) {
			return true;
		}
		self.permission(
			channel,
			model::permissions::VIEW_CHANNEL | model::permissions::CONNECT,
		) == Some(true)
			&& self.channels.iter().any(|c| {
				c.id == channel
					&& ((c.guild.is_some() && c.kind == 2)
						|| (c.guild.is_none()
							&& ((c.kind == 1 && c.recipients.len() == 1)
								|| (c.kind == 3 && c.recipients.len() < MAX_PARTICIPANTS))))
			})
	}
	fn dm_call_participant(&self, channel: Id, user: Id) -> bool {
		self.channel(channel).is_some_and(|c| {
			c.guild.is_none()
				&& matches!(c.kind, 1 | 3)
				&& (self.user.as_ref().is_some_and(|own| own.id == user)
					|| c.recipients.iter().any(|recipient| recipient.id == user))
		})
	}
	pub fn can_camera(&self, channel: Id) -> bool {
		self.gateway_connected && self.has_camera_access(channel)
	}
	/// Whether an already-established local camera remains permitted to capture media.
	/// New camera activation must still use `can_camera`, which also requires a live Gateway.
	pub fn has_camera_access(&self, channel: Id) -> bool {
		self.has_stream_access(channel)
	}
	/// Whether an already-started screen share may keep going. A Gateway outage is not a
	/// revocation: RESUME replays permission changes, and a fresh READY ends the call itself.
	/// New shares must still use `can_stream`, which also requires a live Gateway.
	pub fn has_stream_access(&self, channel: Id) -> bool {
		!self.demo
			&& self.auth == AuthState::Authenticated
			&& self.has_voice_access(channel)
			&& self.permission(channel, model::permissions::STREAM) == Some(true)
	}
	pub fn start_call(&mut self, channel: Id, ring: bool) -> Option<crate::Command> {
		self.start_call_with_mute(channel, ring, false, false)
	}
	pub fn start_call_with_mute(
		&mut self,
		channel: Id,
		ring: bool,
		muted: bool,
		deafened: bool,
	) -> Option<crate::Command> {
		self.try_start_call(channel, ring, muted, deafened).ok()
	}
	/// [`Self::start_call_with_mute`] with the reason a join was refused, for callers that
	/// report it. A full room also leaves its reason in the status line.
	pub fn try_start_call(
		&mut self,
		channel: Id,
		ring: bool,
		muted: bool,
		deafened: bool,
	) -> Result<crate::Command, &'static str> {
		const UNAVAILABLE: &str = "Joining this call is no longer available";
		if !self.can_call(channel) {
			return Err(UNAVAILABLE);
		}
		// A failed call is not a live one: joining again replaces it instead of being refused.
		if self
			.voice
			.active
			.as_ref()
			.is_some_and(|call| call.phase != Phase::Failed)
		{
			return Err("You are already in another call");
		}
		let guild = self.channel(channel).ok_or(UNAVAILABLE)?.guild;
		if let Some(full) = self.call_full(channel) {
			self.status = full;
			return Err(full);
		}
		let ring = ring && guild.is_none() && !self.voice.has_dm_call(channel);
		let participants: Vec<_> = if guild.is_some() {
			self.voice
				.roster
				.iter()
				.filter(|r| r.channel == channel)
				.map(|r| r.participant)
				.collect()
		} else {
			self.voice.dm_participants(channel).to_vec()
		};
		let own = participants
			.iter()
			.find(|p| self.user.as_ref().is_some_and(|u| u.id == p.user));
		let server_muted = own.is_some_and(|p| p.server_muted);
		let server_deafened = own.is_some_and(|p| p.server_deafened);
		let muted = muted || !self.can_speak(channel);
		self.voice.sequence = self.voice.sequence.wrapping_add(1);
		let request = self.voice.sequence;
		self.voice.outgoing = ring.then_some((channel, request, false));
		self.voice.ring_error = None;
		// A join puts this account back in the channel; an older departure must not outlive it.
		self.voice.departed = None;
		self.voice.abandoned = None;
		self.voice.pending_dm_streams.clear();
		self.voice.active = Some(Call {
			channel,
			guild,
			connected_at: None,
			channel_started_at: None,
			server_muted,
			server_deafened,
			request,
			phase: Phase::Connecting,
			muted,
			deafened,
			camera: false,
			watching: [None; MAX_WATCHED_STREAMS],
			participants,
			error: None,
			reconnecting: None,
		});
		if self.voice.incoming == Some(channel) {
			self.voice.incoming = None;
		}
		Ok(crate::Command::Voice(Command::Join {
			channel,
			request,
			ring,
			mute: muted || deafened,
			deaf: deafened,
		}))
	}
	/// Joined media for `request` dropped; keep the call (and Discord's voice state) while the
	/// desktop waits to rejoin. Media-dependent state ends with the old session.
	pub fn reconnect_call(&mut self, request: u64, attempt: u8, reason: &'static str) {
		if let Some(call) = &mut self.voice.active
			&& call.request == request
			&& call.phase != Phase::Failed
		{
			call.phase = Phase::Connecting;
			call.camera = false;
			call.watching = [None; MAX_WATCHED_STREAMS];
			call.reconnecting = Some((attempt, reason));
		}
	}
	/// Rejoin the reconnecting call with a fresh Discord voice session, as Discord's client
	/// does after its media connection drops. Never rings and keeps the mute choice.
	pub fn rejoin_call(&mut self) -> Option<crate::Command> {
		let call = self.voice.active.as_ref()?;
		if call.reconnecting.is_none()
			|| call.phase == Phase::Failed
			|| !self.gateway_connected
			|| !self.can_call(call.channel)
		{
			return None;
		}
		let muted = call.muted || !self.can_speak(call.channel);
		self.voice.sequence = self.voice.sequence.wrapping_add(1);
		let request = self.voice.sequence;
		// The join puts this account back in the channel, so an earlier departure record must not
		// let a later rejoin skip the leave that makes its join a real one.
		self.voice.departed = None;
		let call = self.voice.active.as_mut()?;
		call.request = request;
		call.muted = muted;
		Some(crate::Command::Voice(Command::Join {
			channel: call.channel,
			request,
			ring: false,
			mute: muted || call.deafened,
			deaf: call.deafened,
		}))
	}
	pub fn leave_call(&mut self) -> Option<crate::Command> {
		self.voice.outgoing = None;
		let call = self.voice.active.take()?;
		self.voice.pending_dm_streams.clear();
		self.voice.ring_error = None;
		self.voice.departed = None;
		Some(crate::Command::Voice(Command::Leave {
			channel: call.channel,
			request: call.request,
		}))
	}
	pub fn ring_recipient(
		&self,
		channel: Id,
		request: u64,
		recipient: Id,
		stop: bool,
	) -> Option<crate::Command> {
		let call = self.voice.active.as_ref()?;
		if call.channel != channel
			|| call.request != request
			|| call.guild.is_some()
			|| !matches!(call.phase, Phase::Connected | Phase::Waiting)
			|| !self.can_call(channel)
			|| self.user.as_ref().is_none_or(|own| own.id == recipient)
			|| !self.dm_call_participant(channel, recipient)
			|| (!stop && call.participants.iter().any(|p| p.user == recipient))
			|| !self.voice.dm_ringing.iter().any(|(id, _)| *id == channel)
			|| self.voice.ringing(channel).contains(&recipient) != stop
		{
			return None;
		}
		Some(crate::Command::Voice(Command::RingRecipient {
			channel,
			request,
			recipient,
			stop,
		}))
	}
	pub fn set_call_mute(&mut self, muted: bool, deafened: bool) -> Option<crate::Command> {
		let channel = self.voice.active.as_ref()?.channel;
		if !self.demo && !self.can_call(channel) {
			return None;
		}
		let muted = muted || (!self.demo && !self.can_speak(channel));
		let call = self.voice.active.as_mut()?;
		if call.phase == Phase::Failed {
			return None;
		}
		call.muted = muted;
		call.deafened = deafened;
		Some(crate::Command::Voice(Command::SetMute {
			channel: call.channel,
			request: call.request,
			mute: muted || deafened,
			deaf: deafened,
		}))
	}
	pub fn decline_call(&mut self) -> Option<crate::Command> {
		Some(crate::Command::Voice(Command::Decline {
			channel: self.voice.incoming.take()?,
		}))
	}
	pub fn set_call_camera(&mut self, enabled: bool) -> Option<crate::Command> {
		let call = self.voice.active.as_ref()?;
		if call.camera == enabled
			|| (enabled
				&& (!matches!(call.phase, Phase::Connected | Phase::Waiting)
					|| !self.can_camera(call.channel)))
		{
			return None;
		}
		let call = self.voice.active.as_mut()?;
		call.camera = enabled;
		Some(crate::Command::Voice(Command::SetCamera {
			channel: call.channel,
			request: call.request,
			enabled,
		}))
	}
	/// Add a streaming participant of the connected call to the bounded watch set. Nothing connects
	/// until the desktop negotiates the stream; `None` when the choice is not possible.
	pub fn watch_stream(&mut self, streamer: Id) -> Option<()> {
		let own = self.user.as_ref().map(|user| user.id);
		let call = self.voice.active.as_mut()?;
		if !matches!(call.phase, Phase::Connected | Phase::Waiting)
			|| call.watches(streamer)
			|| own == Some(streamer)
			|| !call
				.participants
				.iter()
				.any(|p| p.user == streamer && p.streaming)
		{
			return None;
		}
		*call.watching.iter_mut().find(|slot| slot.is_none())? = Some(streamer);
		Some(())
	}
	pub fn stop_watching(&mut self, streamer: Id) {
		if let Some(call) = &mut self.voice.active {
			call.unwatch(streamer);
		}
	}
	pub fn apply_voice(&mut self, event: Event) {
		match event {
			Event::RingFailed {
				channel,
				request,
				message,
			} => {
				if self
					.voice
					.active
					.as_ref()
					.is_some_and(|call| call.channel == channel && call.request == request)
				{
					self.status = message;
					self.voice.ring_error = Some((channel, request, message));
				}
			}
			Event::TakenOver { channel, request } => {
				if self
					.voice
					.active
					.as_ref()
					.is_some_and(|call| call.channel == channel && call.request == request)
				{
					self.voice.ring_error = None;
					self.voice.active = None;
					self.voice.pending_dm_streams.clear();
					self.voice.outgoing = None;
					self.voice.departed = Some((channel, request));
					self.status = "This device's call session was replaced";
				}
			}
			Event::Departed { channel, request } => {
				self.voice.departed = Some((channel, request));
			}
			Event::Moved {
				from,
				channel,
				request,
			} => {
				let participants = self
					.voice
					.roster
					.iter()
					.filter(|entry| entry.channel == channel)
					.map(|entry| entry.participant)
					.take(MAX_PARTICIPANTS)
					.collect();
				if let Some(call) = &mut self.voice.active
					&& call.channel == from
					&& call.request == request
					&& call.guild.is_some()
					&& call.phase != Phase::Failed
				{
					call.channel = channel;
					self.voice.placed = Some((channel, request));
					call.channel_started_at = None;
					// Video belongs to the channel left behind; the microphone choice stays.
					call.camera = false;
					call.watching = [None; MAX_WATCHED_STREAMS];
					call.participants = participants;
				}
			}
			Event::Snapshot {
				partial,
				guild,
				participants,
			} => {
				if !partial {
					self.voice
						.roster
						.retain(|r| Some(r.guild) != guild && guild.is_some());
				}
				for entry in participants {
					if guild.is_some_and(|guild| entry.guild != guild) {
						continue;
					}
					if !self.update_roster(entry) {
						break;
					}
				}
				if self.voice.preview.as_ref().is_some_and(|preview| {
					!self.voice.roster.iter().any(|entry| {
						entry.guild == preview.guild
							&& entry.channel == preview.channel
							&& entry.participant.user == preview.user
							&& entry.participant.streaming
					})
				}) {
					self.voice.preview = None;
				}
				self.refresh_voice_participants();
			}
			Event::Call {
				channel,
				ringing,
				participants,
				unavailable,
			} => {
				if self.auth != AuthState::Authenticated
					|| !self.has_voice_access(channel)
					|| self.channel(channel).is_none_or(|c| c.guild.is_some())
				{
					return;
				}
				if ringing.as_ref().is_some_and(|r| {
					r.len() > MAX_PARTICIPANTS
						|| r.iter().enumerate().any(|(index, user)| {
							!self.dm_call_participant(channel, *user) || r[..index].contains(user)
						})
				}) || participants.as_ref().is_some_and(|p| {
					p.len() > MAX_PARTICIPANTS
						|| p.iter().enumerate().any(|(index, participant)| {
							!self.dm_call_participant(channel, participant.user)
								|| p[..index]
									.iter()
									.any(|other| other.user == participant.user)
						})
				}) {
					return;
				}
				if unavailable {
					self.end_voice_channel(channel);
					return;
				}
				if !self.voice.has_dm_call(channel) {
					if self.voice.dm_calls.len() >= MAX_DM_CALLS
						|| (self.voice.dm_calls.len() + 1) * size_of::<Id>() > MAX_DM_CALL_BYTES
					{
						// ponytail: oldest call metadata is evicted; viewing that DM queries it again.
						let evicted = self.voice.dm_calls.remove(0);
						self.voice.dm_participants.retain(|(id, _)| *id != evicted);
						self.voice.dm_ringing.retain(|(id, _)| *id != evicted);
					}
					self.voice.dm_calls.push(channel);
				}
				if let Some(ringing) = ringing {
					// Service call updates have no request ID; only a current explicit
					// outgoing attempt for this channel may consume their ringing state.
					if let Some((outgoing_channel, request, confirmed)) = self.voice.outgoing
						&& outgoing_channel == channel
						&& self
							.voice
							.active
							.as_ref()
							.is_some_and(|call| call.channel == channel && call.request == request)
					{
						let peer_ringing = self
							.user
							.as_ref()
							.is_some_and(|own| ringing.iter().any(|user| *user != own.id));
						// CALL_CREATE can be empty before the explicit REST ring is sent.
						self.voice.outgoing = if peer_ringing || !confirmed {
							Some((channel, request, peer_ringing))
						} else {
							None
						};
					}
					if self.user.as_ref().is_some_and(|u| ringing.contains(&u.id))
						&& self
							.voice
							.active
							.as_ref()
							.is_none_or(|c| c.channel != channel)
					{
						if self.voice.incoming.is_none() {
							self.voice.incoming = Some(channel);
						}
					} else if self.voice.incoming == Some(channel) {
						self.voice.incoming = None;
					}
					self.voice.dm_ringing.retain(|(id, _)| *id != channel);
					let mut retained = Vec::with_capacity(MAX_PARTICIPANTS);
					retained.extend(ringing);
					self.voice.dm_ringing.push((channel, retained));
				}
				if let Some(mut participants) = participants {
					participants.shrink_to_fit();
					// The snapshot carries no private share state; keep what the stream keys
					// announced, also for a call this device has not joined.
					if let Some((_, retained)) = self
						.voice
						.dm_participants
						.iter()
						.find(|(id, _)| *id == channel)
					{
						for participant in &mut participants {
							participant.streaming |= retained.iter().any(|previous| {
								previous.user == participant.user && previous.streaming
							});
						}
					}
					if let Some(call) = &mut self.voice.active
						&& call.channel == channel
					{
						for participant in &mut participants {
							participant.streaming |=
								self.voice.pending_dm_streams.contains(&participant.user)
									|| call.participants.iter().any(|previous| {
										previous.user == participant.user && previous.streaming
									});
						}
						self.voice.pending_dm_streams.retain(|user| {
							!participants
								.iter()
								.any(|participant| participant.user == *user)
						});
						if self.user.as_ref().is_some_and(|own| {
							participants
								.iter()
								.any(|participant| participant.user != own.id)
						}) {
							self.voice.outgoing = None;
						}
						call.participants = participants.clone();
						call.retain_live_watches();
					}
					self.remember_dm_participants(channel, participants);
				}
			}
			Event::Deleted { channel } => self.end_voice_channel(channel),
			Event::ChannelStarted {
				guild,
				channel,
				unix_seconds,
			} => {
				if let Some(call) = &mut self.voice.active
					&& call.guild == Some(guild)
					&& call.channel == channel
				{
					call.channel_started_at = unix_seconds.and_then(|timestamp| {
						let age = SystemTime::now()
							.duration_since(UNIX_EPOCH)
							.ok()?
							.as_secs()
							.checked_sub(timestamp)?;
						Instant::now().checked_sub(Duration::from_secs(age))
					});
				}
			}
			Event::State {
				guild,
				member,
				server_muted,
				server_deafened,
				request,
				channel,
				user,
				muted,
				deafened,
				video,
				streaming,
				..
			} => {
				let mut participant = Participant {
					user,
					muted,
					deafened,
					server_muted,
					server_deafened,
					video,
					streaming,
				};
				if let Some(guild) = guild {
					let previous = self
						.voice
						.roster
						.iter()
						.find(|r| r.guild == guild && r.participant.user == user)
						.and_then(|r| r.member.clone());
					self.voice
						.roster
						.retain(|r| r.guild != guild || r.participant.user != user);
					if let Some(channel) = channel {
						self.update_roster(RosterEntry {
							guild,
							channel,
							participant,
							member: member.map(|member| *member).or(previous),
						});
					}
				}
				if guild.is_none() {
					if channel.is_some_and(|channel| !self.dm_call_participant(channel, user)) {
						return;
					}
					// A private call announces a share with its stream key, not with
					// `self_stream`, so a mute or camera update keeps the announced state.
					let known_streaming = channel
						.and_then(|channel| {
							self.voice
								.dm_participants
								.iter()
								.find(|(id, _)| *id == channel)
						})
						.and_then(|(_, participants)| {
							participants
								.iter()
								.find(|participant| participant.user == user)
						})
						.is_some_and(|participant| participant.streaming);
					let pending_stream =
						self.voice.active.as_ref().is_some_and(|call| {
							call.guild.is_none() && channel == Some(call.channel)
						}) && self.voice.pending_dm_streams.contains(&user);
					self.voice
						.pending_dm_streams
						.retain(|pending| *pending != user);
					participant.streaming |= known_streaming || pending_stream;
					// DM voice states arrive whether or not this device has joined; keep the
					// known call membership current so a later join shows everyone.
					for (id, participants) in &mut self.voice.dm_participants {
						participants.retain(|p| p.user != user);
						if channel == Some(*id) && participants.len() < MAX_PARTICIPANTS {
							participants.push(participant);
						}
					}
					if let Some(channel) = channel
						&& self.voice.has_dm_call(channel)
						&& !self
							.voice
							.dm_participants
							.iter()
							.any(|(id, _)| *id == channel)
					{
						self.remember_dm_participants(channel, vec![participant]);
					}
				}
				if self.voice.preview.as_ref().is_some_and(|preview| {
					preview.user == user
						&& (guild != Some(preview.guild)
							|| channel != Some(preview.channel)
							|| !streaming)
				}) {
					self.voice.preview = None;
				}
				let Some(call) = &mut self.voice.active else {
					return;
				};
				if self.user.as_ref().is_some_and(|u| u.id == user) {
					if request != Some(call.request) {
						return;
					}
					if channel != Some(call.channel) || guild != call.guild {
						self.voice.outgoing = None;
						self.voice.pending_dm_streams.clear();
						if call.phase != Phase::Failed {
							self.voice.active = None;
						}
						return;
					}
				}
				if guild != call.guild {
					return;
				}
				if self.user.as_ref().is_some_and(|u| u.id == user) {
					call.server_muted = server_muted;
					call.server_deafened = server_deafened;
				}
				let previous_streaming = call
					.participants
					.iter()
					.find(|participant| participant.user == user)
					.is_some_and(|participant| participant.streaming);
				call.participants.retain(|p| p.user != user);
				// Private calls carry no `self_stream`; keep what their stream key announced.
				let streaming =
					participant.streaming || (call.guild.is_none() && previous_streaming);
				if channel == Some(call.channel) {
					if self.user.as_ref().is_some_and(|own| own.id != user) {
						self.voice.outgoing = None;
					}
					if call.participants.len() >= MAX_PARTICIPANTS {
						self.disconnect_voice("Voice channel exceeds the 64 participant limit");
						self.status = "Voice channel exceeds the 64 participant limit";
						return;
					}
					call.participants.push(Participant {
						streaming,
						..participant
					});
				}
				if channel != Some(call.channel) || !streaming {
					call.unwatch(user);
				}
			}
			Event::ParticipantStream {
				channel,
				user,
				streaming,
			} => {
				// A stream key is the only live signal a private call gives for its participants.
				let known_member = self.dm_call_participant(channel, user);
				if let Some(call) = &mut self.voice.active
					&& call.channel == channel
					&& call.guild.is_none()
					&& call.phase != Phase::Failed
				{
					if let Some(participant) = call
						.participants
						.iter_mut()
						.find(|participant| participant.user == user)
					{
						participant.streaming = streaming;
					} else if streaming
						&& known_member
						&& self.voice.pending_dm_streams.len() < MAX_PARTICIPANTS
						&& !self.voice.pending_dm_streams.contains(&user)
					{
						self.voice.pending_dm_streams.push(user);
					}
					if !streaming {
						self.voice
							.pending_dm_streams
							.retain(|pending| *pending != user);
						call.unwatch(user);
					}
				}
				// Keep the retained call membership current, so a later join shows it too.
				for (known, participants) in &mut self.voice.dm_participants {
					if *known != channel {
						continue;
					}
					if let Some(participant) = participants
						.iter_mut()
						.find(|participant| participant.user == user)
					{
						participant.streaming = streaming;
					}
				}
			}
			Event::Progress {
				channel,
				request,
				phase,
			} => {
				if let Some(call) = &mut self.voice.active
					&& call.channel == channel
					&& call.request == request
					&& call.phase != Phase::Failed
				{
					call.phase = phase;
					if matches!(phase, Phase::Connected | Phase::Waiting) {
						call.reconnecting = None;
					}
					if matches!(phase, Phase::Connected | Phase::Failed) {
						self.voice.outgoing = None;
					}
					if phase == Phase::Failed {
						self.voice.pending_dm_streams.clear();
					}
					if matches!(phase, Phase::Connected | Phase::Waiting)
						&& call.connected_at.is_none()
					{
						call.connected_at = Some(Instant::now());
					}
				}
			}
			Event::Failed {
				channel,
				request,
				message,
			} => {
				if request == 0 || self.voice.active.is_none() {
					self.status = message;
				}
				if request != 0
					&& self
						.voice
						.active
						.as_ref()
						.is_none_or(|call| (call.channel, call.request) != (channel, request))
				{
					self.voice.abandoned = Some((channel, request));
				}
				if let Some(call) = &mut self.voice.active
					&& call.channel == channel
					&& call.request == request
				{
					self.voice.outgoing = None;
					self.voice.pending_dm_streams.clear();
					call.phase = Phase::Failed;
					call.camera = false;
					call.watching = [None; MAX_WATCHED_STREAMS];
					call.reconnecting = None;
					call.error.get_or_insert(message);
					call.participants.clear();
				}
			}
			Event::SessionConfirmed { .. }
			| Event::SessionConfirmationFailed { .. }
			| Event::Server { .. }
			| Event::Stream { .. }
			| Event::Watch { .. } => {} // The desktop consumes negotiation material; core never retains it.
		}
	}
	fn update_roster(&mut self, entry: RosterEntry) -> bool {
		if !self
			.channels
			.iter()
			.any(|c| c.id == entry.channel && c.guild == Some(entry.guild) && c.kind == 2)
		{
			return true;
		}
		self.voice
			.roster
			.retain(|r| r.guild != entry.guild || r.participant.user != entry.participant.user);
		if self.voice.roster.len() >= MAX_ROSTER
			|| self
				.voice
				.roster
				.iter()
				.map(RosterEntry::bytes)
				.sum::<usize>()
				+ entry.bytes()
				> MAX_ROSTER_BYTES
		{
			self.disconnect_voice("Voice roster exceeds safe capacity; reconnect to refresh");
			self.status = "Voice roster exceeds safe capacity; reconnect to refresh";
			return false;
		}
		self.voice.roster.push(entry);
		true
	}
	fn refresh_voice_participants(&mut self) {
		if let Some(call) = &mut self.voice.active
			&& call.guild.is_some()
		{
			call.participants = self
				.voice
				.roster
				.iter()
				.filter(|r| r.channel == call.channel)
				.map(|r| r.participant)
				.collect();
			if let Some(own) = call
				.participants
				.iter()
				.find(|p| self.user.as_ref().is_some_and(|u| u.id == p.user))
			{
				call.server_muted = own.server_muted;
				call.server_deafened = own.server_deafened;
			}
			call.retain_live_watches();
			if call.participants.len() > MAX_PARTICIPANTS {
				self.disconnect_voice("Voice channel exceeds the 64 participant limit");
			}
		}
	}
	fn remember_dm_participants(&mut self, channel: Id, participants: Vec<Participant>) {
		if participants.len() > MAX_PARTICIPANTS || !self.voice.has_dm_call(channel) {
			return;
		}
		self.voice.dm_participants.retain(|(id, _)| *id != channel);
		while self.voice.dm_participants.len() >= MAX_DM_CALLS {
			self.voice.dm_participants.remove(0);
		}
		// Fixed capacity bounds every retained private-call roster by both items and bytes.
		let mut retained = Vec::with_capacity(MAX_PARTICIPANTS);
		retained.extend(participants);
		self.voice.dm_participants.push((channel, retained));
	}
	pub(crate) fn end_voice_channel(&mut self, channel: Id) {
		if self.voice.outgoing.is_some_and(|(id, _, _)| id == channel) {
			self.voice.outgoing = None;
		}
		self.voice.dm_calls.retain(|id| *id != channel);
		if self
			.voice
			.ring_error
			.is_some_and(|(id, _, _)| id == channel)
		{
			self.voice.ring_error = None;
		}
		self.voice.dm_participants.retain(|(id, _)| *id != channel);
		self.voice.dm_ringing.retain(|(id, _)| *id != channel);
		self.voice.roster.retain(|r| r.channel != channel);
		if self
			.voice
			.preview
			.as_ref()
			.is_some_and(|preview| preview.channel == channel)
		{
			self.voice.preview = None;
		}
		if self.voice.incoming == Some(channel) {
			self.voice.incoming = None;
		}
		if self
			.voice
			.active
			.as_ref()
			.is_some_and(|c| c.channel == channel && c.phase != Phase::Failed)
		{
			self.voice.active = None;
			self.voice.pending_dm_streams.clear();
		}
	}
	pub fn disconnect_voice(&mut self, reason: &'static str) {
		self.voice.outgoing = None;
		self.voice.dm_calls.clear();
		self.voice.dm_participants.clear();
		self.voice.pending_dm_streams.clear();
		self.voice.dm_ringing.clear();
		self.voice.ring_error = None;
		self.voice.roster.clear();
		self.voice.preview = None;
		self.voice.incoming = None;
		if let Some(call) = &mut self.voice.active {
			call.phase = Phase::Failed;
			call.camera = false;
			call.watching = [None; MAX_WATCHED_STREAMS];
			call.reconnecting = None;
			call.error.get_or_insert(reason);
			call.participants.clear();
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{Envelope, Event as CoreEvent};
	use model::{Channel, User};
	fn stream_preview_state() -> ClientState {
		let mut state = ClientState {
			auth: AuthState::Authenticated,
			gateway_connected: true,
			user: Some(User {
				id: Id(1),
				name: "Owner".into(),
				avatar: None,
				webhook: false,
				kind: Default::default(),
				discriminator: 0,
				username: None,
				primary_guild: None,
				cosmetics: None,
			}),
			guilds: vec![model::Guild {
				banner: None,
				default_message_notifications: None,
				id: Id(10),
				name: "Synthetic".into(),
				icon: None,
				emojis: None,
				stickers: None,
			}],
			channels: vec![Channel {
				user_limit: None,
				bitrate: None,
				slowmode: 0,
				id: Id(20),
				guild: Some(Id(10)),
				kind: 2,
				name: "Voice".into(),
				last_message: None,
				parent_id: None,
				position: 0,
				recipients: vec![],
				icon: None,
				member_list_id: None,
				tags: None,
				message_count: None,
			}],
			voice: State {
				roster: vec![RosterEntry {
					guild: Id(10),
					channel: Id(20),
					participant: Participant {
						user: Id(30),
						muted: false,
						deafened: false,
						server_muted: false,
						server_deafened: false,
						video: false,
						streaming: true,
					},
					member: None,
				}],
				..Default::default()
			},
			..Default::default()
		};
		crate::tests::grant_permissions(&mut state);
		state
	}

	#[test]
	fn a_failed_call_does_not_block_joining_the_channel_again() {
		let mut state = stream_preview_state();
		assert!(state.start_call(Id(20), false).is_some());
		let request = state.voice.active.as_ref().unwrap().request;
		// The call fails while Discord still has this account in the channel; its card stays up.
		state.apply_voice(Event::Failed {
			channel: Id(20),
			request,
			message: "Audio devices are unavailable",
		});
		assert_eq!(state.voice.active.as_ref().unwrap().phase, Phase::Failed);
		// Joining again replaces the failed card instead of being refused, and the old reason
		// does not follow the new attempt.
		assert!(
			state.start_call(Id(20), false).is_some(),
			"a failed call is replaceable"
		);
		let call = state.voice.active.as_ref().unwrap();
		assert_eq!(call.phase, Phase::Connecting);
		assert_ne!(call.request, request, "the new attempt has its own request");
		assert!(call.error.is_none());
	}

	#[test]
	fn deafen_implies_mute_and_undeafen_restores_the_previous_microphone() {
		use super::toggle_self_voice as toggle;
		// Deafen while live, undeafen: the microphone comes back live.
		assert_eq!(toggle(false, false, true), (false, true));
		assert_eq!(toggle(false, true, true), (false, false));
		// Deafen while muted, undeafen: still muted.
		assert_eq!(toggle(true, false, true), (true, true));
		assert_eq!(toggle(true, true, true), (true, false));
		// Unmuting while deafened clears both, like Discord's microphone button.
		assert_eq!(toggle(true, true, false), (false, false));
		assert_eq!(toggle(false, true, false), (false, false));
		// Rapid bursts are pure functions of the newest state: an even number of the same
		// toggle returns to the start, except that the first unmute also undeafens.
		for start in [(false, false), (true, false), (false, true), (true, true)] {
			for deafen in [false, true] {
				let mut state = start;
				for _ in 0..8 {
					state = toggle(state.0, state.1, deafen);
				}
				let expected = if deafen || !start.1 {
					start
				} else {
					(true, false)
				};
				assert_eq!(state, expected, "{start:?} deafen={deafen}");
			}
		}
	}
	#[test]
	fn takeover_clears_only_the_matching_call_and_allows_an_explicit_rejoin() {
		let mut state = stream_preview_state();
		state.start_call(Id(20), false).unwrap();
		let request = state.voice.active.as_ref().unwrap().request;
		state.apply_voice(Event::TakenOver {
			channel: Id(20),
			request: request + 1,
		});
		assert!(state.voice.active.is_some());
		state.apply_voice(Event::TakenOver {
			channel: Id(21),
			request,
		});
		assert!(state.voice.active.is_some());
		state.apply_voice(Event::TakenOver {
			channel: Id(20),
			request,
		});
		assert!(state.voice.active.is_none());
		assert!(state.voice.outgoing.is_none());
		assert_eq!(state.voice.departed, Some((Id(20), request)));
		assert_eq!(state.status, "This device's call session was replaced");
		assert!(state.start_call(Id(20), false).is_some());
		let next = state.voice.active.as_ref().unwrap().request;
		assert_ne!(request, next);
		state.apply_voice(Event::TakenOver {
			channel: Id(20),
			request,
		});
		assert_eq!(state.voice.active.as_ref().unwrap().request, next);
	}
	#[test]
	fn stream_preview_is_scoped_to_the_current_streamer_request() {
		{
			let mut state = stream_preview_state();
			let Some(crate::Command::StreamPreview { request, .. }) =
				state.request_stream_preview(Id(10), Id(20), Id(30))
			else {
				panic!("stream preview was not requested");
			};
			state.apply_stream_preview(Id(10), Id(20), Id(30), request + 1, Ok("stale".into()));
			assert!(state.voice.preview.as_ref().unwrap().loading);
			state.apply_stream_preview(Id(10), Id(20), Id(30), request, Ok("preview".into()));
			let preview = state.voice.preview.as_ref().unwrap();
			assert!(!preview.loading);
			assert_eq!(preview.url.as_deref(), Some("preview"));
		}
		{
			let mut state = stream_preview_state();
			let command = state
				.request_stream_preview(Id(10), Id(20), Id(30))
				.unwrap();
			state.command_rejected(command);
			assert_eq!(state.auth, AuthState::Authenticated);
			assert!(state.gateway_connected);
			let preview = state.voice.preview.as_ref().unwrap();
			assert!(!preview.loading);
			assert!(preview.error.is_some());
			let request = preview.request;
			state.apply_stream_preview(Id(10), Id(20), Id(30), request, Err(Failure::Expired));
			assert_ne!(state.auth, AuthState::Authenticated);
			assert!(state.voice.preview.is_none());
		}
		{
			use model::permissions as p;
			for cached in [false, true] {
				let mut state = stream_preview_state();
				state
					.request_stream_preview(Id(10), Id(20), Id(30))
					.unwrap();
				let request = state.voice.preview.as_ref().unwrap().request;
				if cached {
					state.apply_stream_preview(
						Id(10),
						Id(20),
						Id(30),
						request,
						Ok("preview".into()),
					);
				}
				state.apply(Envelope {
					generation: state.generation,
					event: CoreEvent::Permissions(crate::permissions::Event::Guild(p::Guild {
						id: Id(10),
						owner: Some(Id(99)),
						roles: Some(vec![p::Role {
							id: Id(10),
							name: String::new(),
							color: 0,
							secondary_color: None,
							tertiary_color: None,
							position: 0,
							hoist: false,
							managed: false,
							bits: p::VIEW_CHANNEL,
						}]),
						member: Some(p::Member {
							roles: vec![],
							timeout_until: None,
						}),
					})),
				});
				assert!(state.can_view(Id(20)));
				assert!(!state.has_voice_access(Id(20)));
				assert_eq!(state.voice.roster.len(), 1);
				assert!(state.voice.preview.is_none());
				state.apply_stream_preview(Id(10), Id(20), Id(30), request, Ok("late".into()));
				assert!(state.voice.preview.is_none());
				assert!(
					state
						.request_stream_preview(Id(10), Id(20), Id(30))
						.is_none()
				);
				let denied = state.voice.preview.as_ref().unwrap().request;
				state.apply_stream_preview(Id(10), Id(20), Id(30), denied, Ok("denied".into()));
				assert!(state.voice.preview.is_none());
			}
		}
	}

	#[test]
	fn channel_updates_change_and_clear_the_voice_bitrate() {
		let mut state = ClientState {
			channels: vec![Channel {
				user_limit: None,
				bitrate: Some(64_000),
				slowmode: 0,
				id: Id(20),
				guild: Some(Id(10)),
				kind: 2,
				name: "Room".into(),
				last_message: None,
				parent_id: None,
				position: 0,
				recipients: vec![],
				icon: None,
				member_list_id: None,
				tags: None,
				message_count: None,
			}],
			..ClientState::default()
		};
		let patch = |bitrate| {
			CoreEvent::ChannelChanged(model::ChannelPatch {
				user_limit: model::Patch::Absent,
				bitrate,
				slowmode: model::Patch::Absent,
				id: Id(20),
				name: model::Patch::Absent,
				icon: model::Patch::Absent,
				last_message: model::Patch::Absent,
				parent_id: model::Patch::Absent,
				position: model::Patch::Absent,
				kind: model::Patch::Absent,
				message_count: model::Patch::Absent,
				tags: model::Patch::Absent,
			})
		};
		for (update, expected) in [
			(model::Patch::Value(96_000), Some(96_000)),
			(model::Patch::Absent, Some(96_000)),
			(model::Patch::Null, None),
		] {
			state.apply(Envelope {
				generation: state.generation,
				event: patch(update),
			});
			assert_eq!(state.channel(Id(20)).unwrap().bitrate, expected);
		}
	}

	#[test]
	fn guild_roster_moves_mutes_limits_and_selection_never_join_implicitly() {
		{
			let mut state = ClientState {
				auth: AuthState::Authenticated,
				gateway_connected: true,
				user: Some(User {
					username: None,
					primary_guild: None,
					cosmetics: None,
					id: Id(1),
					name: "Owner".into(),
					avatar: None,
					webhook: false,
					kind: Default::default(),
					discriminator: 0,
				}),
				guilds: vec![model::Guild {
					banner: None,
					default_message_notifications: None,
					stickers: None,
					id: Id(10),
					name: "Synthetic".into(),
					icon: None,
					emojis: None,
				}],
				channels: [20, 21]
					.into_iter()
					.map(|id| Channel {
						user_limit: None,
						bitrate: None,
						slowmode: 0,
						id: Id(id),
						guild: Some(Id(10)),
						kind: 2,
						name: "Room".into(),
						last_message: None,
						parent_id: None,
						position: 0,
						recipients: vec![],
						icon: None,
						member_list_id: None,
						tags: None,
						message_count: None,
					})
					.collect(),
				..ClientState::default()
			};
			crate::tests::grant_permissions(&mut state);
			let entry = |user, channel| RosterEntry {
				guild: Id(10),
				channel: Id(channel),
				participant: Participant {
					user: Id(user),
					muted: true,
					deafened: false,
					server_muted: true,
					server_deafened: false,
					video: false,
					streaming: false,
				},
				member: None,
			};
			state.apply_voice(Event::Snapshot {
				guild: None,
				partial: false,
				participants: vec![entry(2, 20)],
			});
			assert!(state.voice.active.is_none());
			assert!(matches!(
				state.select(Id(20)),
				Some(crate::Command::History {
					channel: Id(20),
					..
				})
			));
			assert_eq!(state.selected, Some(Id(20)));
			assert!(state.history_pending);
			assert!(state.voice.active.is_none());
			state.apply_voice(Event::Snapshot {
				guild: None,
				partial: true,
				participants: vec![entry(3, 21)],
			});
			assert_eq!(state.voice.roster.len(), 2);
			assert!(matches!(
				state.start_call(Id(20), true),
				Some(crate::Command::Voice(Command::Join { ring: false, .. }))
			));
			let call = state.voice.active.as_ref().unwrap();
			let request = call.request;
			assert_eq!(call.guild, Some(Id(10)));
			assert!(call.connected_at.is_none());
			assert!(call.channel_started_at.is_none());
			assert_eq!(call.participants.len(), 1);
			let unix_seconds = SystemTime::now()
				.duration_since(UNIX_EPOCH)
				.unwrap()
				.as_secs()
				- 3663;
			state.apply_voice(Event::ChannelStarted {
				guild: Id(10),
				channel: Id(20),
				unix_seconds: Some(unix_seconds),
			});
			assert!(
				state
					.voice
					.active
					.as_ref()
					.unwrap()
					.channel_started_at
					.unwrap()
					.elapsed()
					.as_secs()
					>= 3663
			);
			state.apply_voice(Event::Progress {
				channel: Id(20),
				request,
				phase: Phase::Waiting,
			});
			let connected_at = state.voice.active.as_ref().unwrap().connected_at;
			assert!(connected_at.is_some());
			state.apply_voice(Event::Progress {
				channel: Id(20),
				request,
				phase: Phase::Connected,
			});
			assert_eq!(
				state.voice.active.as_ref().unwrap().connected_at,
				connected_at
			);
			state.apply_voice(Event::State {
				guild: Some(Id(10)),
				channel: Some(Id(21)),
				user: Id(2),
				request: None,
				session: None,
				negotiation_revision: None,
				member: None,
				muted: false,
				deafened: true,
				server_muted: false,
				server_deafened: true,
				video: false,
				streaming: false,
			});
			assert!(state.voice.active.as_ref().unwrap().participants.is_empty());
			assert_eq!(
				state
					.voice
					.roster
					.iter()
					.find(|r| r.participant.user == Id(2))
					.unwrap()
					.channel,
				Id(21)
			);
			state.apply(Envelope {
				generation: state.generation,
				event: CoreEvent::Disconnected,
			});
			assert_eq!(state.voice.roster.len(), 2);
			assert_eq!(state.voice.active.as_ref().unwrap().phase, Phase::Connected);
			state.apply(Envelope {
				generation: state.generation,
				event: CoreEvent::PermissionsChanged,
			});
			assert!(state.voice.roster.is_empty());
			crate::tests::grant_permissions(&mut state);
			let mut oversized = entry(2, 20);
			oversized.member = Some(Member {
				roles: vec![],
				user: User {
					username: None,
					primary_guild: None,
					cosmetics: None,
					id: Id(2),
					name: "x".repeat(MAX_ROSTER_BYTES),
					avatar: None,
					webhook: false,
					kind: Default::default(),
					discriminator: 0,
				},
				nick: None,
				status: None,
				custom_status: None,
				activities: vec![],
				clients: model::ClientPlatforms::default(),
			});
			state.apply_voice(Event::Snapshot {
				guild: None,
				partial: false,
				participants: vec![oversized],
			});
			assert!(state.voice.roster.is_empty());
			assert!(state.status.contains("capacity"));
			state.apply_voice(Event::Snapshot {
				guild: None,
				partial: false,
				participants: (1..=MAX_PARTICIPANTS as u64)
					.map(|user| entry(user, 20))
					.collect(),
			});
			state.leave_call();
			state.gateway_connected = true;
			assert!(state.start_call(Id(20), false).is_none());
			state.apply(Envelope {
				generation: state.generation,
				event: CoreEvent::Unavailable(Id(20)),
			});
			assert!(state.voice.roster.is_empty());

			use model::permissions as p;
			state
				.permissions
				.replace(p::Snapshot {
					guilds: vec![p::Guild {
						id: Id(10),
						owner: Some(Id(999)),
						roles: Some(vec![p::Role {
							name: String::new(),
							color: 0,
							secondary_color: None,
							tertiary_color: None,
							position: 0,
							hoist: false,
							managed: false,
							id: Id(10),
							bits: p::VIEW_CHANNEL | p::CONNECT,
						}]),
						member: Some(p::Member {
							roles: vec![],
							timeout_until: None,
						}),
					}],
					channels: vec![p::Channel {
						id: Id(21),
						guild: Id(10),
						overwrites: Some(vec![]),
					}],
				})
				.unwrap();
			assert!(
				state.start_call(Id(21), false).is_some(),
				"CONNECT permits a listen-only call"
			);
			assert!(state.voice.active.as_ref().unwrap().muted);
			state.voice.active.as_mut().unwrap().phase = Phase::Connected;
			assert!(!state.can_camera(Id(21)));
			assert!(state.set_call_camera(true).is_none());
			assert!(matches!(
				state.set_call_mute(false, false),
				Some(crate::Command::Voice(Command::SetMute { mute: true, .. }))
			));
			state
				.permissions
				.guilds
				.get_mut(&Id(10))
				.unwrap()
				.roles
				.as_mut()
				.unwrap()[0]
				.bits |= p::SPEAK | p::STREAM;
			state.permissions.clear_cache();
			assert!(state.set_call_camera(true).is_some());
			assert!(matches!(
				state.set_call_mute(false, false),
				Some(crate::Command::Voice(Command::SetMute { mute: false, .. }))
			));
			state
				.permissions
				.guilds
				.get_mut(&Id(10))
				.unwrap()
				.roles
				.as_mut()
				.unwrap()[0]
				.bits &= !p::CONNECT;
			state.permissions.clear_cache();
			assert!(!state.can_call(Id(21)));
			assert!(state.set_call_camera(false).is_some());
			assert!(!state.voice.active.as_ref().unwrap().camera);
			assert!(state.set_call_mute(false, false).is_none());
			state.leave_call();
			assert!(state.start_call(Id(21), false).is_none());
		}
		{
			use model::permissions as p;
			let mut state = ClientState {
				auth: AuthState::Authenticated,
				gateway_connected: true,
				user: Some(User {
					username: None,
					primary_guild: None,
					cosmetics: None,
					id: Id(1),
					name: "Owner".into(),
					avatar: None,
					webhook: false,
					kind: Default::default(),
					discriminator: 0,
				}),
				guilds: vec![model::Guild {
					banner: None,
					default_message_notifications: None,
					stickers: None,
					id: Id(10),
					name: "Synthetic".into(),
					icon: None,
					emojis: None,
				}],
				channels: [20, 21]
					.into_iter()
					.map(|id| Channel {
						user_limit: None,
						bitrate: None,
						slowmode: 0,
						id: Id(id),
						guild: Some(Id(10)),
						kind: 2,
						name: "Room".into(),
						last_message: None,
						parent_id: None,
						position: 0,
						recipients: vec![],
						icon: None,
						member_list_id: None,
						tags: None,
						message_count: None,
					})
					.collect(),
				..ClientState::default()
			};
			state
				.permissions
				.replace(p::Snapshot {
					guilds: vec![p::Guild {
						id: Id(10),
						owner: Some(Id(99)),
						roles: Some(vec![p::Role {
							id: Id(10),
							bits: p::VIEW_CHANNEL | p::CONNECT,
							name: String::new(),
							color: 0,
							secondary_color: None,
							tertiary_color: None,
							position: 0,
							hoist: false,
							managed: false,
						}]),
						member: Some(p::Member {
							roles: vec![],
							timeout_until: None,
						}),
					}],
					channels: [20, 21]
						.into_iter()
						.map(|id| p::Channel {
							id: Id(id),
							guild: Id(10),
							overwrites: Some(vec![]),
						})
						.collect(),
				})
				.unwrap();
			let entry = |channel| RosterEntry {
				guild: Id(10),
				channel: Id(channel),
				participant: Participant {
					user: Id(channel + 100),
					muted: false,
					deafened: false,
					server_muted: false,
					server_deafened: false,
					video: false,
					streaming: false,
				},
				member: None,
			};
			state.apply_voice(Event::Snapshot {
				guild: None,
				partial: false,
				participants: vec![entry(20), entry(21)],
			});
			assert_eq!(state.voice.roster.len(), 2);
			assert!(state.voice.active.is_none());
			let access = |bits| {
				CoreEvent::Permissions(crate::permissions::Event::Channel {
					channel: Id(20),
					guild: Some(Id(10)),
					overwrites: model::Patch::Value(vec![p::Overwrite {
						id: Id(10),
						kind: 0,
						allow: 0,
						deny: bits,
					}]),
				})
			};
			// Losing CONNECT or VIEW_CHANNEL keeps the roster; the sidebar hides hidden rows.
			state.apply(Envelope {
				generation: state.generation,
				event: access(p::CONNECT),
			});
			assert_eq!(state.voice.roster.len(), 2);
			state.apply(Envelope {
				generation: state.generation,
				event: access(p::VIEW_CHANNEL),
			});
			assert!(!state.can_view(Id(20)));
			assert_eq!(state.voice.roster.len(), 2);
			state.apply_voice(Event::State {
				guild: Some(Id(10)),
				channel: Some(Id(20)),
				user: Id(120),
				request: None,
				session: None,
				negotiation_revision: None,
				member: None,
				muted: true,
				deafened: false,
				server_muted: false,
				server_deafened: false,
				video: false,
				streaming: false,
			});
			assert_eq!(state.voice.roster.len(), 2);
			assert!(
				state
					.voice
					.roster
					.iter()
					.any(|entry| entry.channel == Id(20) && entry.participant.muted),
				"Hidden channels still receive participant updates"
			);
			// Discord moves the call into a channel that has not reached navigation yet, then into
			// one this account cannot view: being connected is the access, so the call stays.
			state.start_call(Id(21), false).unwrap();
			let request = state.voice.active.as_ref().unwrap().request;
			for (from, channel) in [(21, 22), (22, 20)] {
				state.apply_voice(Event::Moved {
					from: Id(from),
					channel: Id(channel),
					request,
				});
				state.apply(Envelope {
					generation: state.generation,
					event: access(p::VIEW_CHANNEL | p::CONNECT),
				});
				assert_eq!(
					state.voice.active.as_ref().map(|call| call.channel),
					Some(Id(channel))
				);
				assert!(state.can_call(Id(channel)));
			}
			// Neither a failed moved call nor a later call of this device's own choosing keeps
			// the exemption: retrying is an explicit join.
			state.apply_voice(Event::Failed {
				channel: Id(20),
				request,
				message: "Synthetic media failure",
			});
			assert!(!state.can_call(Id(20)));
			let call = state.voice.active.as_mut().unwrap();
			call.phase = Phase::Connected;
			assert!(state.can_call(Id(20)));
			state.voice.active.as_mut().unwrap().request += 1;
			assert!(!state.can_call(Id(20)));
		}
	}

	fn dm_state() -> ClientState {
		ClientState {
			auth: AuthState::Authenticated,
			gateway_connected: true,
			user: Some(User {
				username: None,
				primary_guild: None,
				cosmetics: None,
				id: Id(1),
				name: "Owner".into(),
				avatar: None,
				webhook: false,
				kind: Default::default(),
				discriminator: 0,
			}),
			channels: vec![Channel {
				user_limit: None,
				bitrate: None,
				slowmode: 0,
				last_message: None,
				id: Id(2),
				name: "DM".into(),
				guild: None,
				parent_id: None,
				position: 0,
				kind: 1,
				recipients: vec![User {
					username: None,
					primary_guild: None,
					cosmetics: None,
					id: Id(3),
					name: "Peer".into(),
					avatar: None,
					webhook: false,
					kind: Default::default(),
					discriminator: 0,
				}],
				icon: None,
				member_list_id: None,
				tags: None,
				message_count: None,
			}],
			..ClientState::default()
		}
	}
	#[test]
	fn ringing_metadata_has_fixed_call_and_byte_budgets() {
		let mut state = dm_state();
		let template = state.channels[0].clone();
		for id in 100..100 + MAX_DM_CALLS as u64 + 1 {
			let mut channel = template.clone();
			channel.id = Id(id);
			state.channels.push(channel);
			state.apply_voice(Event::Call {
				channel: Id(id),
				ringing: Some(vec![Id(3)]),
				participants: None,
				unavailable: false,
			});
		}
		assert_eq!(state.voice.dm_ringing.len(), MAX_DM_CALLS);
		assert!(state.voice.ringing(Id(100)).is_empty());
		let bytes: usize = state
			.voice
			.dm_ringing
			.iter()
			.map(|(_, ids)| ids.capacity() * size_of::<Id>())
			.sum();
		assert_eq!(bytes, MAX_DM_CALLS * MAX_PARTICIPANTS * size_of::<Id>());
		state.disconnect_voice("Offline");
		assert!(state.voice.dm_ringing.is_empty());
	}
	#[test]
	fn targeted_ringing_is_scoped_and_service_confirmed_without_ending_media() {
		let mut state = dm_state();
		state.start_call(Id(2), false).unwrap();
		let call = state.voice.active.as_mut().unwrap();
		call.phase = Phase::Waiting;
		let request = call.request;
		assert!(state.ring_recipient(Id(2), request, Id(3), false).is_none());
		service_ring(&mut state, &[]);
		assert!(matches!(
			state.ring_recipient(Id(2), request, Id(3), false),
			Some(crate::Command::Voice(Command::RingRecipient {
				recipient: Id(3),
				stop: false,
				..
			}))
		));
		assert!(state.ring_recipient(Id(2), request, Id(3), true).is_none());
		for (channel, req, user) in [
			(Id(9), request, Id(3)),
			(Id(2), request + 1, Id(3)),
			(Id(2), request, Id(1)),
			(Id(2), request, Id(99)),
		] {
			assert!(state.ring_recipient(channel, req, user, false).is_none());
		}
		service_ring(&mut state, &[Id(3)]);
		assert_eq!(state.voice.ringing(Id(2)), &[Id(3)]);
		assert!(state.ring_recipient(Id(2), request, Id(3), false).is_none());
		let stop = state.ring_recipient(Id(2), request, Id(3), true).unwrap();
		state.command_rejected(stop);
		assert_eq!(state.voice.active.as_ref().unwrap().phase, Phase::Waiting);
		assert_eq!(state.voice.ringing(Id(2)), &[Id(3)]);
		state.apply_voice(Event::RingFailed {
			channel: Id(2),
			request,
			message: "Recipient write failed",
		});
		assert_eq!(state.status, "Recipient write failed");
		assert_eq!(state.voice.active.as_ref().unwrap().phase, Phase::Waiting);
		state.apply_voice(Event::RingFailed {
			channel: Id(2),
			request: request + 1,
			message: "Stale failure",
		});
		assert_eq!(state.status, "Recipient write failed");
		service_ring(&mut state, &[Id(3), Id(3)]);
		assert_eq!(
			state.voice.ringing(Id(2)),
			&[Id(3)],
			"duplicate event rejected"
		);
		service_ring(&mut state, &[]);
		assert!(state.ring_recipient(Id(2), request, Id(3), false).is_some());
		state
			.voice
			.active
			.as_mut()
			.unwrap()
			.participants
			.push(Participant {
				user: Id(3),
				muted: false,
				deafened: false,
				server_muted: false,
				server_deafened: false,
				video: false,
				streaming: false,
			});
		assert!(state.ring_recipient(Id(2), request, Id(3), false).is_none());
		state.voice.active.as_mut().unwrap().guild = Some(Id(10));
		assert!(state.ring_recipient(Id(2), request, Id(3), true).is_none());
		state.end_voice_channel(Id(2));
		assert!(state.voice.ringing(Id(2)).is_empty());
	}

	#[test]
	fn dm_calls_require_gesture_and_reject_late_states() {
		{
			let mut state = dm_state();
			state.apply_voice(Event::Call {
				channel: Id(2),
				ringing: Some(vec![Id(1)]),
				participants: None,
				unavailable: false,
			});
			assert_eq!(state.voice.incoming, Some(Id(2)));
			assert!(state.voice.active.is_none()); // Incoming call never grants microphone access.
			assert!(state.start_call(Id(9), true).is_none());
			assert!(state.start_call(Id(2), false).is_some());
			assert!(!state.voice.active.as_ref().unwrap().camera);
			assert!(state.set_call_camera(true).is_none());
			let request = state.voice.active.as_ref().unwrap().request;
			assert_eq!(
				state.voice.active.as_ref().unwrap().phase,
				Phase::Connecting
			);
			assert!(state.start_call(Id(2), true).is_none());
			state.apply(Envelope {
				generation: state.generation + 1,
				event: CoreEvent::Voice(Event::Progress {
					channel: Id(2),
					request,
					phase: Phase::Connected,
				}),
			});
			state.apply_voice(Event::Progress {
				channel: Id(2),
				request: request + 1,
				phase: Phase::Connected,
			});
			assert_eq!(
				state.voice.active.as_ref().unwrap().phase,
				Phase::Connecting
			);
			state.apply_voice(Event::Progress {
				channel: Id(2),
				request,
				phase: Phase::Connected,
			});
			assert_eq!(state.voice.active.as_ref().unwrap().phase, Phase::Connected);
			assert!(matches!(
				state.set_call_camera(true),
				Some(crate::Command::Voice(Command::SetCamera {
					enabled: true,
					..
				}))
			));
			assert!(state.voice.active.as_ref().unwrap().camera);
			state.command_rejected(crate::Command::Voice(Command::SetCamera {
				channel: Id(2),
				request: request + 1,
				enabled: true,
			}));
			assert!(state.voice.active.as_ref().unwrap().camera);
			state.command_rejected(crate::Command::Voice(Command::SetCamera {
				channel: Id(2),
				request,
				enabled: true,
			}));
			assert!(!state.voice.active.as_ref().unwrap().camera);
			assert!(state.set_call_camera(true).is_some());
			assert!(matches!(
				state.set_call_mute(false, true),
				Some(crate::Command::Voice(Command::SetMute {
					mute: true,
					deaf: true,
					..
				}))
			));
			state.apply(Envelope {
				generation: state.generation,
				event: CoreEvent::Disconnected,
			});
			// The voice socket is independent of the gateway: a dropped gateway keeps the call.
			assert_eq!(state.voice.active.as_ref().unwrap().phase, Phase::Connected);
			assert!(state.voice.active.as_ref().unwrap().camera);
			state.apply_voice(Event::Progress {
				channel: Id(2),
				request,
				phase: Phase::Connected,
			});
			assert_eq!(state.voice.active.as_ref().unwrap().phase, Phase::Connected);
			assert!(state.leave_call().is_some());
			state.gateway_connected = true;
			state.channels[0].kind = 13;
			assert!(state.start_call(Id(2), true).is_none());
			let secret = Secret::new("SYNTHETIC_VOICE_SECRET".into()).unwrap();
			assert!(!format!("{secret:?}").contains("SYNTHETIC"));
			assert!(Secret::new("bad\nheader".into()).is_err());
			state.channels[0].kind = 1;
			let command = state.start_call(Id(2), true).unwrap();
			state.command_rejected(command);
			assert_eq!(state.voice.active.as_ref().unwrap().phase, Phase::Failed);
			assert!(
				state
					.voice
					.active
					.as_ref()
					.unwrap()
					.error
					.unwrap()
					.contains("queue")
			);
			state.leave_call();
			let command = state
				.start_call_with_mute(Id(2), false, true, true)
				.unwrap();
			assert!(matches!(
				command,
				crate::Command::Voice(Command::Join {
					ring: false,
					mute: true,
					deaf: true,
					..
				})
			));
			assert!(state.voice.active.as_ref().unwrap().muted);
			assert!(state.voice.active.as_ref().unwrap().deafened);
			// A rapid burst always applies to the latest state and ends where the UI does.
			let (mut muted, mut deafened) = (false, false);
			let mut last = None;
			for deafen in [false, true, true, false, true, false, false, true, true] {
				(muted, deafened) = super::toggle_self_voice(muted, deafened, deafen);
				last = state.set_call_mute(muted, deafened);
			}
			let call = state.voice.active.as_ref().unwrap();
			assert_eq!((call.muted, call.deafened), (muted, deafened));
			assert!(matches!(
				last,
				Some(crate::Command::Voice(Command::SetMute { mute, deaf, .. }))
					if mute == call.self_muted() && deaf == deafened
			));
			let mute = state.set_call_mute(true, false).unwrap();
			state.command_rejected(mute);
			assert!(state.voice.active.as_ref().unwrap().muted);
			assert_eq!(
				state.voice.active.as_ref().unwrap().phase,
				Phase::Connecting
			);
			state.logout();
			assert!(state.voice.active.is_none());
			assert!(state.voice.incoming.is_none());
		}
		{
			let mut state = ClientState {
				auth: AuthState::Authenticated,
				gateway_connected: true,
				user: Some(User {
					username: None,
					primary_guild: None,
					cosmetics: None,
					id: Id(1),
					name: "Owner".into(),
					avatar: None,
					webhook: false,
					kind: Default::default(),
					discriminator: 0,
				}),
				channels: vec![Channel {
					user_limit: None,
					bitrate: None,
					slowmode: 0,
					last_message: None,
					id: Id(2),
					name: "DM".into(),
					guild: None,
					parent_id: None,
					position: 0,
					kind: 1,
					recipients: vec![User {
						username: None,
						primary_guild: None,
						cosmetics: None,
						id: Id(3),
						name: "Peer".into(),
						avatar: None,
						webhook: false,
						kind: Default::default(),
						discriminator: 0,
					}],
					icon: None,
					member_list_id: None,
					tags: None,
					message_count: None,
				}],
				..ClientState::default()
			};
			let peer = Participant {
				user: Id(3),
				muted: false,
				deafened: false,
				server_muted: false,
				server_deafened: false,
				video: false,
				streaming: false,
			};
			// CALL_CREATE arrives before this device joins; the caller must not be forgotten.
			state.apply_voice(Event::Call {
				channel: Id(2),
				ringing: Some(vec![Id(1)]),
				participants: Some(vec![peer]),
				unavailable: false,
			});
			assert!(state.voice.active.is_none());
			assert!(state.start_call(Id(2), false).is_some());
			let call = state.voice.active.as_ref().unwrap();
			assert_eq!(call.participants, vec![peer]);
			let request = call.request;
			// The caller hanging up leaves this device alone in the call rather than ending it.
			state.apply_voice(Event::State {
				request: Some(request),
				guild: None,
				channel: None,
				user: Id(3),
				session: None,
				negotiation_revision: None,
				member: None,
				muted: false,
				deafened: false,
				server_muted: false,
				server_deafened: false,
				video: false,
				streaming: false,
			});
			let call = state.voice.active.as_ref().unwrap();
			assert!(call.participants.is_empty());
			assert_ne!(call.phase, Phase::Failed);
			// Their state while this device is not in the call still updates the known membership.
			assert!(state.leave_call().is_some());
			state.apply_voice(Event::State {
				request: None,
				guild: None,
				channel: Some(Id(2)),
				user: Id(3),
				session: None,
				negotiation_revision: None,
				member: None,
				muted: true,
				deafened: false,
				server_muted: false,
				server_deafened: false,
				video: false,
				streaming: false,
			});
			assert!(state.start_call(Id(2), false).is_some());
			let seeded = &state.voice.active.as_ref().unwrap().participants;
			assert_eq!(seeded.len(), 1);
			assert!(seeded[0].user == Id(3) && seeded[0].muted);
			state.apply_voice(Event::Deleted { channel: Id(2) });
			assert!(state.voice.dm_participants.is_empty());
		}
	}

	fn service_ring(state: &mut ClientState, ringing: &[Id]) {
		state.apply_voice(Event::Call {
			channel: Id(2),
			ringing: Some(ringing.to_vec()),
			participants: None,
			unavailable: false,
		});
	}

	#[test]
	fn outgoing_ring_requires_explicit_intent_and_service_confirmation() {
		{
			let mut state = dm_state();
			state.start_call(Id(2), true).unwrap();
			let first = state.voice.active.as_ref().unwrap().request;
			assert_eq!(state.outgoing_ring(), None);
			service_ring(&mut state, &[]); // Initial call creation can precede the ring request.
			state.apply_voice(Event::Progress {
				channel: Id(2),
				request: first,
				phase: Phase::Waiting,
			});
			assert_eq!(state.outgoing_ring(), None);
			service_ring(&mut state, &[Id(3)]);
			assert_eq!(state.outgoing_ring(), Some(Id(2)));
			service_ring(&mut state, &[]);
			assert_eq!(state.outgoing_ring(), None);
			service_ring(&mut state, &[Id(3)]);
			assert_eq!(
				state.outgoing_ring(),
				None,
				"ended ringing cannot restart itself"
			);
			state.leave_call();
			state.apply_voice(Event::Deleted { channel: Id(2) });
			state.start_call(Id(2), true).unwrap();
			service_ring(&mut state, &[Id(3)]);
			state.apply_voice(Event::Failed {
				channel: Id(2),
				request: first,
				message: "Old attempt failed",
			});
			assert_eq!(
				state.outgoing_ring(),
				Some(Id(2)),
				"stale failure cannot stop a new attempt"
			);
			for ring in [false, true] {
				state.leave_call();
				state.start_call(Id(2), ring).unwrap(); // An existing service call is a join.
				service_ring(&mut state, &[Id(3)]);
				let request = state.voice.active.as_ref().unwrap().request;
				state.apply_voice(Event::Progress {
					channel: Id(2),
					request,
					phase: Phase::Waiting,
				});
				assert_eq!(state.outgoing_ring(), None);
			}
		}
		{
			for end in [
				"leave",
				"deleted",
				"failed",
				"connected",
				"gateway",
				"disconnect",
				"logout",
				"peer-state",
				"peer-call",
				"owner-left",
				"stale-request",
			] {
				let mut state = dm_state();
				state.start_call(Id(2), true).unwrap();
				let request = state.voice.active.as_ref().unwrap().request;
				service_ring(&mut state, &[Id(3)]);
				assert_eq!(state.outgoing_ring(), Some(Id(2)));
				match end {
					"leave" => {
						state.leave_call();
					}
					"deleted" => state.apply_voice(Event::Deleted { channel: Id(2) }),
					"failed" => state.apply_voice(Event::Failed {
						channel: Id(2),
						request,
						message: "Synthetic failure",
					}),
					"connected" => state.apply_voice(Event::Progress {
						channel: Id(2),
						request,
						phase: Phase::Connected,
					}),
					"gateway" => state.gateway_connected = false,
					"disconnect" => state.disconnect_voice("Synthetic disconnect"),
					"logout" => state.logout(),
					"peer-state" | "owner-left" => state.apply_voice(Event::State {
						guild: None,
						member: None,
						server_muted: false,
						server_deafened: false,
						request: Some(request),
						channel: (end == "peer-state").then_some(Id(2)),
						user: if end == "peer-state" { Id(3) } else { Id(1) },
						session: None,
						negotiation_revision: None,
						muted: false,
						deafened: false,
						video: false,
						streaming: false,
					}),
					"peer-call" => state.apply_voice(Event::Call {
						channel: Id(2),
						ringing: Some(vec![Id(3)]),
						participants: Some(vec![Participant {
							user: Id(3),
							muted: false,
							deafened: false,
							server_muted: false,
							server_deafened: false,
							video: false,
							streaming: false,
						}]),
						unavailable: false,
					}),
					"stale-request" => state.voice.active.as_mut().unwrap().request += 1,
					_ => unreachable!(),
				}
				assert_eq!(state.outgoing_ring(), None, "{end}");
				state.gateway_connected = true;
				if let Some(call) = &mut state.voice.active {
					call.phase = Phase::Waiting;
					call.participants.clear();
				}
				service_ring(&mut state, &[Id(3)]);
				assert_eq!(state.outgoing_ring(), None, "{end} must consume the intent");
			}
		}
	}

	#[test]
	fn two_watches_are_bounded_and_a_departure_releases_only_its_slot() {
		let mut state = dm_state();
		state.start_call(Id(2), false).unwrap();
		let call = state.voice.active.as_mut().unwrap();
		call.phase = Phase::Connected;
		call.participants = [1, 3, 4, 5]
			.into_iter()
			.map(|user| Participant {
				user: Id(user),
				muted: false,
				deafened: false,
				server_muted: false,
				server_deafened: false,
				video: false,
				streaming: true,
			})
			.collect();

		assert_eq!(state.watch_stream(Id(1)), None);
		assert_eq!(state.watch_stream(Id(3)), Some(()));
		assert_eq!(state.watch_stream(Id(3)), None);
		assert_eq!(state.watch_stream(Id(4)), Some(()));
		assert_eq!(state.watch_stream(Id(5)), None);
		state.apply_voice(Event::ParticipantStream {
			channel: Id(2),
			user: Id(3),
			streaming: false,
		});
		assert_eq!(state.watch_stream(Id(5)), Some(()));
		assert_eq!(
			state.voice.active.as_ref().unwrap().watching,
			[Some(Id(5)), Some(Id(4))]
		);
		state.stop_watching(Id(5));
		assert_eq!(
			state.voice.active.as_ref().unwrap().watching,
			[None, Some(Id(4))]
		);
	}

	#[test]
	fn a_private_stream_announced_before_the_roster_can_be_watched() {
		for (snapshot, stopped) in [(true, false), (false, false), (true, true)] {
			let mut state = dm_state();
			state.start_call(Id(2), false).unwrap();
			state.voice.active.as_mut().unwrap().phase = Phase::Connected;
			state.apply_voice(Event::ParticipantStream {
				channel: Id(2),
				user: Id(3),
				streaming: true,
			});
			if stopped {
				state.apply_voice(Event::ParticipantStream {
					channel: Id(2),
					user: Id(3),
					streaming: false,
				});
			}
			let peer = Participant {
				user: Id(3),
				muted: false,
				deafened: false,
				server_muted: false,
				server_deafened: false,
				video: false,
				streaming: false,
			};
			state.apply_voice(if snapshot {
				Event::Call {
					channel: Id(2),
					ringing: None,
					participants: Some(vec![peer]),
					unavailable: false,
				}
			} else {
				Event::State {
					guild: None,
					member: None,
					server_muted: false,
					server_deafened: false,
					request: None,
					channel: Some(Id(2)),
					user: Id(3),
					session: None,
					negotiation_revision: None,
					muted: false,
					deafened: false,
					video: false,
					streaming: false,
				}
			});
			assert_eq!(state.watch_stream(Id(3)), (!stopped).then_some(()));
		}
	}

	#[test]
	fn a_private_call_stream_survives_participant_updates_until_it_ends() {
		let mut state = dm_state();
		state.start_call(Id(2), false).unwrap();
		let peer = Participant {
			user: Id(3),
			muted: false,
			deafened: false,
			server_muted: false,
			server_deafened: false,
			video: false,
			streaming: false,
		};
		let call = state.voice.active.as_mut().unwrap();
		call.participants = vec![peer];
		call.watching[0] = Some(Id(3));
		state.voice.dm_participants = vec![(Id(2), vec![peer])];
		state.apply_voice(Event::ParticipantStream {
			channel: Id(2),
			user: Id(3),
			streaming: true,
		});
		assert!(state.voice.active.as_ref().unwrap().participants[0].streaming);

		// A private call carries no `self_stream`; a mute update must not end the share.
		state.apply_voice(Event::State {
			guild: None,
			member: None,
			server_muted: false,
			server_deafened: false,
			request: None,
			channel: Some(Id(2)),
			user: Id(3),
			session: None,
			negotiation_revision: None,
			muted: true,
			deafened: false,
			video: false,
			streaming: false,
		});
		let call = state.voice.active.as_ref().unwrap();
		assert!(
			call.participants[0].streaming,
			"a mute keeps the announced stream"
		);
		assert_eq!(
			call.primary_watched_stream(),
			Some(Id(3)),
			"a mute keeps the stream's watcher"
		);
		assert!(state.voice.dm_participants[0].1[0].streaming);

		// A call snapshot carries no stream state either.
		state.apply_voice(Event::Call {
			channel: Id(2),
			ringing: None,
			participants: Some(vec![Participant {
				muted: true,
				..peer
			}]),
			unavailable: false,
		});
		assert!(
			state.voice.active.as_ref().unwrap().participants[0].streaming,
			"a call snapshot keeps the announced stream"
		);
		assert!(state.voice.dm_participants[0].1[0].streaming);

		// The stream key is what ends it.
		state.apply_voice(Event::ParticipantStream {
			channel: Id(2),
			user: Id(3),
			streaming: false,
		});
		let call = state.voice.active.as_ref().unwrap();
		assert!(!call.participants[0].streaming);
		assert_eq!(
			call.primary_watched_stream(),
			None,
			"a stream that stopped cannot stay watched"
		);
		// Another conversation's stream leaves this call alone.
		state.apply_voice(Event::ParticipantStream {
			channel: Id(9),
			user: Id(3),
			streaming: true,
		});
		assert!(!state.voice.active.as_ref().unwrap().participants[0].streaming);

		// A stream that started before this device left is still announced after rejoining.
		state.apply_voice(Event::ParticipantStream {
			channel: Id(2),
			user: Id(3),
			streaming: true,
		});
		state.voice.active = None;
		state.voice.departed = None;
		state.start_call(Id(2), false).unwrap();
		assert!(
			state
				.voice
				.active
				.as_ref()
				.unwrap()
				.participants
				.iter()
				.any(|participant| participant.user == Id(3) && participant.streaming),
			"a rejoined call keeps the retained stream"
		);
	}
}
