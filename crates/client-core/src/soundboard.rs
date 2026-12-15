//! Soundboard catalog cache, send gating and cooldown. Audio bytes never enter this
//! state: the desktop host consumes the `Bytes` result before it is applied here.
use crate::{
	Command, State,
	auth::{AuthState, Failure},
};
use model::{Id, SoundboardSound, permissions as p, soundboard_bytes, valid_soundboard_sounds};
use std::time::{Duration, Instant};

/// Minimum spacing between two sound sends from this client.
pub const SEND_COOLDOWN: Duration = Duration::from_secs(1);

pub const ERR_NOT_IN_CALL: &str = "soundboard-error-not-in-call";
pub const ERR_UNAVAILABLE: &str = "soundboard-error-unavailable";
pub const ERR_MUTED: &str = "soundboard-error-muted";
pub const ERR_PERMISSION: &str = "soundboard-error-permission";
pub const ERR_EXTERNAL: &str = "soundboard-error-external";
pub const ERR_SERVER_SOUND: &str = "soundboard-error-server-sound";
pub const ERR_COOLDOWN: &str = "soundboard-error-cooldown";
pub const ERR_WAIT: &str = "soundboard-error-wait";
pub const ERR_FAILED: &str = "soundboard-error-failed";
pub const ERR_LOAD: &str = "soundboard-error-load";
pub const ERR_NOT_QUEUED: &str = "soundboard-error-not-queued";
pub const ERR_UNKNOWN: &str = "soundboard-error-unknown";

#[derive(Clone, Copy, Debug)]
pub enum Request {
	GuildSounds {
		guild: Id,
		request: u64,
	},
	DefaultSounds {
		request: u64,
	},
	Send {
		channel: Id,
		sound: Id,
		/// Set when the sound belongs to another server than the call's.
		source_guild: Option<Id>,
		request: u64,
	},
	/// Internal playback fetch: bounded CDN bytes for one sound the user just heard.
	Bytes {
		sound: Id,
		request: u64,
	},
}
pub enum Event {
	GuildSounds {
		guild: Id,
		request: u64,
		result: Result<Vec<SoundboardSound>, Failure>,
	},
	DefaultSounds {
		request: u64,
		result: Result<Vec<SoundboardSound>, Failure>,
	},
	Sent {
		channel: Id,
		sound: Id,
		request: u64,
		result: Result<(), Failure>,
	},
	Bytes {
		sound: Id,
		request: u64,
		result: Result<Vec<u8>, Failure>,
	},
}
impl Event {
	pub fn bytes(&self) -> usize {
		match self {
			Self::GuildSounds { result, .. } => {
				result.as_ref().map_or(0, |sounds| soundboard_bytes(sounds))
			}
			Self::DefaultSounds { result, .. } => {
				result.as_ref().map_or(0, |sounds| soundboard_bytes(sounds))
			}
			Self::Bytes { result, .. } => result.as_ref().map_or(0, Vec::capacity),
			Self::Sent { .. } => 0,
		}
	}
}

#[derive(Default)]
pub struct Soundboard {
	pub guild_sounds: Vec<SoundboardSound>,
	/// Server the loaded guild list belongs to.
	pub guild: Option<Id>,
	pub default_sounds: Vec<SoundboardSound>,
	pub defaults_loaded: bool,
	pub loading_guild: Option<Id>,
	pub loading_defaults: bool,
	/// Snacks for the picker when a catalog load failed; an i18n key.
	pub sounds_error: Option<&'static str>,
	/// Default-catalog load refusal, kept separate from a server catalog failure.
	pub defaults_error: Option<&'static str>,
	/// `(channel, sound, request, generation)` of the one unconfirmed send. The
	/// generation scopes it to one login session: envelopes from an earlier
	/// session are dropped before reaching this state, so a stale entry can
	/// never be answered and is cleared on next use.
	pub send_pending: Option<(Id, Id, u64, u64)>,
	/// Last send refusal shown by the picker; an i18n key.
	pub send_error: Option<&'static str>,
	/// Count of send refusals so far; the UI toasts each new refusal even when the
	/// same reason repeats, without treating the retained error as a new event.
	pub send_refusals: u64,
	last_sent: Option<(Instant, u64)>,
	sounds_request: u64,
	defaults_request: u64,
	sequence: u64,
}
impl Soundboard {
	pub fn reset(&mut self) {
		// Request ids and the refusal counter stay monotonic across resets, so a
		// late stale reply can never match a reused id as current.
		let (sequence, sounds_request, defaults_request, refusals) = (
			self.sequence,
			self.sounds_request,
			self.defaults_request,
			self.send_refusals,
		);
		*self = Self::default();
		self.sequence = sequence;
		self.sounds_request = sounds_request;
		self.defaults_request = defaults_request;
		self.send_refusals = refusals;
	}
	/// Clears loaded catalogs and load state after chat navigation or session loss,
	/// keeping the send single-flight guard, cooldown, request counters and refusal
	/// count: navigation alone must not reopen an outstanding send.
	pub fn reset_catalogs(&mut self) {
		self.guild_sounds = Vec::new();
		self.guild = None;
		self.default_sounds = Vec::new();
		self.defaults_loaded = false;
		self.loading_guild = None;
		self.loading_defaults = false;
		self.sounds_error = None;
		self.defaults_error = None;
	}
	fn refuse(&mut self, error: &'static str) {
		self.send_error = Some(error);
		self.send_refusals = self.send_refusals.wrapping_add(1);
	}
	pub fn bytes(&self) -> usize {
		soundboard_bytes(&self.guild_sounds) + soundboard_bytes(&self.default_sounds)
	}
	fn next(&mut self) -> u64 {
		self.sequence = self.sequence.wrapping_add(1).max(1);
		self.sequence
	}
}

impl State {
	/// Why this sound cannot be played in the active call right now, as an i18n key.
	/// `None` means the documented send requirements are met locally; Discord still
	/// has the final say, and its refusal surfaces through `send_error`.
	pub fn soundboard_block(&self, sound: &SoundboardSound) -> Option<&'static str> {
		if self.auth != AuthState::Authenticated {
			return Some(ERR_NOT_IN_CALL);
		}
		let Some(call) = self.voice.active.as_ref() else {
			return Some(ERR_NOT_IN_CALL);
		};
		if !matches!(
			call.phase,
			crate::voice::Phase::Connected | crate::voice::Phase::Waiting
		) {
			return Some(ERR_NOT_IN_CALL);
		}
		if !sound.available {
			return Some(ERR_UNAVAILABLE);
		}
		if call.muted
			|| call.deafened
			|| call.server_muted
			|| call.server_deafened
			|| call.stage_listen_only()
		{
			return Some(ERR_MUTED);
		}
		// A guild sound played outside its own server needs the external-sounds
		// permission; in a DM there is no source server to send it from at all.
		let external = sound
			.guild_id
			.is_some_and(|guild| Some(guild) != call.guild);
		if external && call.guild.is_none() {
			return Some(ERR_SERVER_SOUND);
		}
		if external && self.permission(call.channel, p::USE_EXTERNAL_SOUNDS) != Some(true) {
			return Some(ERR_EXTERNAL);
		}
		let mut needed = p::CONNECT | p::SPEAK | p::USE_SOUNDBOARD;
		if external {
			needed |= p::USE_EXTERNAL_SOUNDS;
		}
		if self.permission(call.channel, needed) != Some(true) {
			return Some(ERR_PERMISSION);
		}
		None
	}

	/// Queues one sound send after the local gate and cooldown pass.
	pub fn prepare_soundboard_send(
		&mut self,
		sound: &SoundboardSound,
		now: Instant,
	) -> Option<Command> {
		// An unconfirmed send from a previous login session or call is stale:
		// its reply can never arrive under this generation, so it must not
		// block sends in the new session or channel.
		if self
			.soundboard
			.send_pending
			.is_some_and(|(pending, _, _, generation)| {
				generation != self.generation
					|| self
						.voice
						.active
						.as_ref()
						.is_none_or(|call| call.channel != pending)
			}) {
			self.soundboard.send_pending = None;
		}
		if self.soundboard.send_pending.is_some() {
			self.soundboard.refuse(ERR_WAIT);
			return None;
		}
		if let Some(blocked) = self.soundboard_block(sound) {
			self.soundboard.refuse(blocked);
			return None;
		}
		if self.soundboard.last_sent.is_some_and(|(last, generation)| {
			generation == self.generation && now.duration_since(last) < SEND_COOLDOWN
		}) {
			self.soundboard.refuse(ERR_COOLDOWN);
			return None;
		}
		let call = self.voice.active.as_ref()?;
		let request = self.soundboard.next();
		self.soundboard.send_pending = Some((call.channel, sound.id, request, self.generation));
		self.soundboard.last_sent = Some((now, self.generation));
		self.soundboard.send_error = None;
		Some(Command::Soundboard(Request::Send {
			channel: call.channel,
			sound: sound.id,
			source_guild: sound.guild_id.filter(|guild| Some(*guild) != call.guild),
			request,
		}))
	}

	/// Loads one server's sounds, unless they are loaded or already loading.
	pub fn request_soundboard_sounds(&mut self, guild: Id) -> Option<Command> {
		if self.soundboard.loading_guild == Some(guild)
			|| (self.soundboard.guild == Some(guild) && self.soundboard.sounds_error.is_none())
		{
			return None;
		}
		let request = self.soundboard.next();
		self.soundboard.sounds_request = request;
		self.soundboard.loading_guild = Some(guild);
		self.soundboard.sounds_error = None;
		Some(Command::Soundboard(Request::GuildSounds { guild, request }))
	}

	/// Loads Discord's default sounds once per session.
	pub fn request_default_soundboard_sounds(&mut self) -> Option<Command> {
		if self.soundboard.loading_defaults || self.soundboard.defaults_loaded {
			return None;
		}
		let request = self.soundboard.next();
		self.soundboard.defaults_request = request;
		self.soundboard.loading_defaults = true;
		self.soundboard.defaults_error = None;
		Some(Command::Soundboard(Request::DefaultSounds { request }))
	}

	pub(crate) fn apply_soundboard(&mut self, event: Event) {
		match event {
			Event::GuildSounds {
				guild,
				request,
				result,
			} => {
				if self.soundboard.sounds_request != request
					|| self.soundboard.loading_guild != Some(guild)
				{
					return;
				}
				self.soundboard.loading_guild = None;
				match result {
					Ok(sounds) if valid_soundboard_sounds(&sounds) => {
						self.soundboard.guild_sounds = sounds;
						self.soundboard.guild = Some(guild);
					}
					Ok(_) => self.soundboard.sounds_error = Some(ERR_LOAD),
					Err(failure) => {
						if failure.ends_session() {
							self.fail(failure);
						}
						self.soundboard.sounds_error = Some(ERR_LOAD);
					}
				}
			}
			Event::DefaultSounds { request, result } => {
				if self.soundboard.defaults_request != request || !self.soundboard.loading_defaults
				{
					return;
				}
				self.soundboard.loading_defaults = false;
				match result {
					Ok(sounds) if valid_soundboard_sounds(&sounds) => {
						self.soundboard.default_sounds = sounds;
						self.soundboard.defaults_loaded = true;
					}
					Ok(_) => self.soundboard.defaults_error = Some(ERR_LOAD),
					Err(failure) => {
						if failure.ends_session() {
							self.fail(failure);
						}
						self.soundboard.defaults_error = Some(ERR_LOAD);
					}
				}
			}
			Event::Sent {
				channel,
				sound,
				request,
				result,
			} => {
				if self
					.soundboard
					.send_pending
					.is_none_or(|(c, s, r, _)| (c, s, r) != (channel, sound, request))
				{
					return;
				}
				self.soundboard.send_pending = None;
				if let Err(failure) = result {
					if failure.ends_session() {
						self.fail(failure);
					}
					// Local queue refusal, Discord refusal, and unknown outcome are
					// different advice: only the first two are safe to retry blindly.
					let error = if failure == crate::WRITE_QUEUE_FULL {
						ERR_NOT_QUEUED
					} else if matches!(failure, Failure::Network | Failure::Ambiguous) {
						ERR_UNKNOWN
					} else {
						ERR_FAILED
					};
					self.soundboard.refuse(error);
				}
			}
			// Playback bytes are consumed by the desktop host before this state sees
			// them; nothing audible is retained here.
			Event::Bytes { .. } => {}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::voice::Phase;
	use model::{Channel, Guild, User, permissions as p};

	fn sound(id: u64, guild_id: Option<Id>) -> SoundboardSound {
		SoundboardSound {
			id: Id(id),
			name: "Test sound".into(),
			volume: 1.0,
			emoji_id: None,
			emoji_name: Some("🔊".into()),
			guild_id,
			available: true,
		}
	}

	/// Owner-free guild 10 / voice channel 20 with `bits` on the member's role.
	fn state_with_bits(bits: u128) -> State {
		let mut state = State {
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
			guilds: vec![Guild {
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
			..Default::default()
		};
		let role = |id: u64, bits: u128| p::Role {
			id: Id(id),
			bits,
			name: String::new(),
			color: 0,
			secondary_color: None,
			tertiary_color: None,
			position: 0,
			hoist: false,
			managed: false,
		};
		state
			.permissions
			.replace(p::Snapshot {
				guilds: vec![p::Guild {
					id: Id(10),
					owner: Some(Id(999)),
					roles: Some(vec![role(10, 0), role(11, bits)]),
					member: Some(p::Member {
						roles: vec![Id(11)],
						timeout_until: None,
					}),
				}],
				channels: vec![p::Channel {
					id: Id(20),
					guild: Id(10),
					overwrites: Some(vec![]),
				}],
			})
			.unwrap();
		state.permissions.clear_cache();
		assert_eq!(
			state.permission(Id(20), bits),
			Some(true),
			"test permissions must resolve"
		);
		assert!(state.start_call(Id(20), false).is_some(), "call must start");
		let call = state.voice.active.as_mut().unwrap();
		call.phase = Phase::Connected;
		state
	}

	const FULL: u128 = p::VIEW_CHANNEL | p::CONNECT | p::SPEAK | p::USE_SOUNDBOARD;

	#[test]
	fn send_gate_enforces_call_permissions_external_and_cooldown() {
		let now = Instant::now();
		// Happy path: own-server sound with every required permission.
		let mut state = state_with_bits(FULL);
		let own = sound(5, Some(Id(10)));
		assert_eq!(state.soundboard_block(&own), None);
		let sent = state.prepare_soundboard_send(&own, now);
		assert!(matches!(
			sent,
			Some(Command::Soundboard(Request::Send {
				channel: Id(20),
				sound: Id(5),
				source_guild: None,
				..
			}))
		));
		// A second send inside the cooldown (and while one is pending) is refused.
		state.apply_soundboard(Event::Sent {
			channel: Id(20),
			sound: Id(5),
			request: state.soundboard.send_pending.unwrap().2,
			result: Ok(()),
		});
		assert!(state.prepare_soundboard_send(&own, now).is_none());
		assert_eq!(state.soundboard.send_error, Some(ERR_COOLDOWN));
		assert!(
			state
				.prepare_soundboard_send(&own, now + SEND_COOLDOWN)
				.is_some()
		);

		// Missing USE_SOUNDBOARD refuses even a permitted speaker.
		let mut state = state_with_bits(p::VIEW_CHANNEL | p::CONNECT | p::SPEAK);
		assert_eq!(state.soundboard_block(&own), Some(ERR_PERMISSION));
		assert!(state.prepare_soundboard_send(&own, now).is_none());

		// Cross-server sounds additionally need USE_EXTERNAL_SOUNDS and name their source.
		let foreign = sound(6, Some(Id(99)));
		assert_eq!(state.soundboard_block(&foreign), Some(ERR_EXTERNAL));
		let mut state = state_with_bits(FULL | p::USE_EXTERNAL_SOUNDS);
		assert_eq!(state.soundboard_block(&foreign), None);
		assert!(matches!(
			state.prepare_soundboard_send(&foreign, now),
			Some(Command::Soundboard(Request::Send {
				source_guild: Some(Id(99)),
				..
			}))
		));

		// Default sounds need no source server and no external permission.
		let state = state_with_bits(FULL);
		assert_eq!(state.soundboard_block(&sound(1, None)), None);

		// Muted, deafened, suppressed and unavailable sounds never send.
		let mut state = state_with_bits(FULL);
		state.voice.active.as_mut().unwrap().muted = true;
		assert_eq!(state.soundboard_block(&own), Some(ERR_MUTED));
		let mut state = state_with_bits(FULL);
		state.voice.active.as_mut().unwrap().deafened = true;
		assert_eq!(state.soundboard_block(&own), Some(ERR_MUTED));
		let mut state = state_with_bits(FULL);
		state.voice.active.as_mut().unwrap().suppressed = true;
		assert_eq!(state.soundboard_block(&own), Some(ERR_MUTED));
		let state = state_with_bits(FULL);
		let mut gone = own.clone();
		gone.available = false;
		assert_eq!(state.soundboard_block(&gone), Some(ERR_UNAVAILABLE));

		// No call (or a still-connecting one) refuses everything.
		let mut state = state_with_bits(FULL);
		state.voice.active = None;
		assert_eq!(state.soundboard_block(&own), Some(ERR_NOT_IN_CALL));
		let mut state = state_with_bits(FULL);
		state.voice.active.as_mut().unwrap().phase = Phase::Connecting;
		assert_eq!(state.soundboard_block(&own), Some(ERR_NOT_IN_CALL));
	}

	#[test]
	fn catalog_loads_accept_only_the_current_request() {
		let mut state = state_with_bits(FULL);
		let Some(Command::Soundboard(Request::GuildSounds { guild, request })) =
			state.request_soundboard_sounds(Id(10))
		else {
			panic!("first load issues a command");
		};
		assert_eq!(guild, Id(10));
		// A stale or mismatched reply changes nothing.
		state.apply_soundboard(Event::GuildSounds {
			guild: Id(10),
			request: request + 1,
			result: Ok(vec![sound(5, Some(Id(10)))]),
		});
		assert!(state.soundboard.guild_sounds.is_empty());
		assert_eq!(state.soundboard.loading_guild, Some(Id(10)));
		state.apply_soundboard(Event::GuildSounds {
			guild: Id(10),
			request,
			result: Ok(vec![sound(5, Some(Id(10)))]),
		});
		assert_eq!(state.soundboard.guild_sounds.len(), 1);
		assert_eq!(state.soundboard.guild, Some(Id(10)));
		// Already loaded: no second fetch.
		assert!(state.request_soundboard_sounds(Id(10)).is_none());
		// Failed loads surface an error and allow a retry.
		let mut state = state_with_bits(FULL);
		let Some(Command::Soundboard(Request::GuildSounds { request, .. })) =
			state.request_soundboard_sounds(Id(10))
		else {
			panic!("load issues a command");
		};
		state.apply_soundboard(Event::GuildSounds {
			guild: Id(10),
			request,
			result: Err(Failure::Protocol),
		});
		assert_eq!(state.soundboard.sounds_error, Some(ERR_LOAD));
		assert!(state.request_soundboard_sounds(Id(10)).is_some());
	}

	#[test]
	fn navigation_reset_preserves_send_guard_and_ids_stay_monotonic() {
		let now = Instant::now();
		let mut state = state_with_bits(FULL);
		let own = sound(5, Some(Id(10)));
		// First catalog request id.
		let Some(Command::Soundboard(Request::GuildSounds {
			request: first_id, ..
		})) = state.request_soundboard_sounds(Id(10))
		else {
			panic!("load issues a command");
		};
		// Full reset must not reuse request ids: a late reply to the old id is stale.
		state.soundboard.reset();
		state.apply_soundboard(Event::GuildSounds {
			guild: Id(10),
			request: first_id,
			result: Ok(vec![own.clone()]),
		});
		assert!(state.soundboard.guild_sounds.is_empty());
		let Some(Command::Soundboard(Request::GuildSounds {
			request: second_id, ..
		})) = state.request_soundboard_sounds(Id(10))
		else {
			panic!("reload after reset issues a command");
		};
		assert!(second_id > first_id);

		// Send once, then simulate chat navigation (catalog reset): the pending
		// single-flight guard and the cooldown both survive it.
		assert!(state.prepare_soundboard_send(&own, now).is_some());
		let pending = state.soundboard.send_pending;
		assert!(pending.is_some());
		state.soundboard.reset_catalogs();
		assert_eq!(state.soundboard.send_pending, pending);
		assert!(state.prepare_soundboard_send(&own, now).is_none());
		assert_eq!(state.soundboard.send_error, Some(ERR_WAIT));
		state.apply_soundboard(Event::Sent {
			channel: pending.unwrap().0,
			sound: pending.unwrap().1,
			request: pending.unwrap().2,
			result: Ok(()),
		});
		assert!(state.prepare_soundboard_send(&own, now).is_none());
		assert_eq!(state.soundboard.send_error, Some(ERR_COOLDOWN));
		assert!(
			state
				.prepare_soundboard_send(&own, now + SEND_COOLDOWN)
				.is_some()
		);

		// A pending send scoped to a call that ended is stale and never blocks.
		state.voice.active.as_mut().unwrap().channel = Id(21);
		assert!(
			state
				.prepare_soundboard_send(&own, now + SEND_COOLDOWN * 2)
				.is_none()
		);
		assert_eq!(state.soundboard.send_error, Some(ERR_PERMISSION));
		assert!(state.soundboard.send_pending.is_none());
	}

	#[test]
	fn send_failures_distinguish_local_refusal_outcome_and_discord_refusal() {
		let now = Instant::now();
		for (failure, expected) in [
			(crate::WRITE_QUEUE_FULL, ERR_NOT_QUEUED),
			(Failure::Network, ERR_UNKNOWN),
			(Failure::Ambiguous, ERR_UNKNOWN),
			(Failure::Forbidden, ERR_FAILED),
			(Failure::Protocol, ERR_FAILED),
		] {
			let mut state = state_with_bits(FULL);
			let own = sound(5, Some(Id(10)));
			assert!(state.prepare_soundboard_send(&own, now).is_some());
			let (channel, sent, request) = {
				let pending = state.soundboard.send_pending.unwrap();
				(pending.0, pending.1, pending.2)
			};
			let refusals = state.soundboard.send_refusals;
			state.apply_soundboard(Event::Sent {
				channel,
				sound: sent,
				request,
				result: Err(failure),
			});
			assert_eq!(state.soundboard.send_error, Some(expected), "{failure:?}");
			assert_eq!(state.soundboard.send_refusals, refusals + 1);
			assert!(state.soundboard.send_pending.is_none());
		}
	}

	#[test]
	fn pending_send_from_an_ended_login_session_never_blocks_the_next() {
		let now = Instant::now();
		let mut state = state_with_bits(FULL);
		let own = sound(5, Some(Id(10)));
		assert!(state.prepare_soundboard_send(&own, now).is_some());
		let stale = state.soundboard.send_pending.unwrap();
		// Login session ends and a new one begins under a fresh generation; the
		// old session's reply can never be applied here.
		state.generation += 1;
		// Neither the stale single-flight guard nor its cooldown survive.
		assert!(state.prepare_soundboard_send(&own, now).is_some());
		assert_ne!(state.soundboard.send_pending, Some(stale));
		// The old session's late reply does not clear the new pending send.
		state.apply_soundboard(Event::Sent {
			channel: stale.0,
			sound: stale.1,
			request: stale.2,
			result: Ok(()),
		});
		assert!(state.soundboard.send_pending.is_some());
	}
}
