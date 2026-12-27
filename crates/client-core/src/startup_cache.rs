//! Bounded local copy of the last known account state READY delivers (navigation, reads,
//! relationships, message requests, server folders, gates and DM statuses), so a saved login
//! opens its interface while the Gateway connects. The next live READY replaces every part.
//! Discord's native client keeps a similar on-disk store of guilds, channels, read states,
//! settings, users and relationships (unverified: binary strings only); nothing here changes
//! what Serein sends to Discord.
use crate::{
	Envelope, Event, PreparedStartup, Startup, State, auth::AuthState, notifications, onboarding,
	presence::MAX_DIRECT_PRESENCES, read_state, user_actions,
};
use model::{
	Channel, Guild, Id, MemberPresence, Patch, User,
	onboarding::{AccountGate, GuildGate},
};
use serde::{Deserialize, Serialize};

/// Bumped whenever a stored field changes meaning; other formats are discarded, never migrated.
pub const FORMAT: u32 = 3;
/// Largest encoded snapshot that is written or read back.
pub const MAX_ENCODED_BYTES: usize = 16 * 1024 * 1024;
/// Largest decoded snapshot that may cross the storage queue in either direction.
pub const MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
pub struct StartupCache {
	format: u32,
	premium_type: u8,
	user: User,
	guilds: Vec<Guild>,
	channels: Vec<Channel>,
	permissions: model::permissions::Snapshot,
	/// Channel, acknowledged message and displayed mention count.
	read_state: Vec<(Id, Option<Id>, u32)>,
	read_version: Option<u64>,
	read_known: bool,
	notifications: Vec<notifications::Setting>,
	notifications_complete: bool,
	threads: Vec<(Id, model::threads::Info)>,
	social: user_actions::Social,
	guild_folders: Option<model::guild_folders::Settings>,
	gates: Vec<GuildGate>,
	/// Server Guide resource channels.
	resources: Vec<Id>,
	account_gate: AccountGate,
	/// Friends' and DM recipients' last status and custom status; activities are not kept.
	presences: Vec<(Id, String, Option<String>)>,
}

/// Account state READY delivers after the navigation snapshot.
pub(crate) struct SavedAccount {
	social: user_actions::Social,
	gates: Vec<GuildGate>,
	/// Server Guide resource channels.
	resources: Vec<Id>,
	account_gate: AccountGate,
	presences: Vec<MemberPresence>,
}

/// Everything the copy restores, prepared on the storage worker.
pub struct CachedStartup {
	startup: PreparedStartup,
	social: user_actions::Social,
	guild_folders: Option<model::guild_folders::Settings>,
	gates: Vec<GuildGate>,
	/// Server Guide resource channels.
	resources: Vec<Id>,
	account_gate: AccountGate,
	presences: Vec<(Id, String, Option<String>)>,
}
impl CachedStartup {
	pub fn bytes(&self) -> usize {
		self.startup.bytes()
			+ extra_bytes(
				&self.social,
				&self.guild_folders,
				&self.gates,
				&self.resources,
				&self.presences,
			)
	}
}
fn extra_bytes(
	social: &user_actions::Social,
	folders: &Option<model::guild_folders::Settings>,
	gates: &[GuildGate],
	resources: &[Id],
	presences: &[(Id, String, Option<String>)],
) -> usize {
	social.bytes()
		+ folders
			.as_ref()
			.map_or(0, model::guild_folders::Settings::heap_bytes)
		+ size_of_val(gates)
		+ size_of_val(resources)
		+ presences
			.iter()
			.map(|(_, status, custom)| {
				size_of::<(Id, String, Option<String>)>()
					+ status.capacity()
					+ custom.as_ref().map_or(0, String::capacity)
			})
			.sum::<usize>()
}

impl StartupCache {
	pub fn account(&self) -> Id {
		self.user.id
	}
	/// Estimated heap and inline bytes, for the storage queue budget.
	pub fn bytes(&self) -> usize {
		size_of::<Self>()
			+ self.user.heap_bytes()
			+ self.guilds.capacity() * size_of::<Guild>()
			+ self
				.guilds
				.iter()
				.map(|guild| guild.bytes() - size_of::<Guild>())
				.sum::<usize>()
			+ self.channels.capacity() * size_of::<Channel>()
			+ self
				.channels
				.iter()
				.map(|channel| channel.bytes() - size_of::<Channel>())
				.sum::<usize>()
			+ self.permissions.bytes()
			+ self.read_state.capacity() * size_of::<(Id, Option<Id>, u32)>()
			+ self.notifications.capacity() * size_of::<notifications::Setting>()
			+ self
				.notifications
				.iter()
				.map(|setting| setting.bytes())
				.sum::<usize>()
			+ self.threads.capacity() * size_of::<(Id, model::threads::Info)>()
			+ extra_bytes(
				&self.social,
				&self.guild_folders,
				&self.gates,
				&self.resources,
				&self.presences,
			)
	}
	/// Validates the copy and builds its permission mirror, off the interface thread.
	/// `account` is the account the saved login belongs to; any other copy is refused.
	pub fn prepare(self, account: Id) -> Option<CachedStartup> {
		if self.format != FORMAT
			|| self.user.id != account
			|| self.bytes() > MAX_BYTES
			|| self.gates.len() > crate::MAX_NAV
			|| self.resources.len() > crate::MAX_NAV
			|| self.presences.len() > MAX_DIRECT_PRESENCES
			|| self
				.guild_folders
				.as_ref()
				.is_some_and(|folders| !folders.valid())
		{
			return None;
		}
		let startup = Startup {
			premium_type: self.premium_type,
			user: self.user,
			guilds: self.guilds,
			channels: self.channels,
			permissions: self.permissions,
			read_state: read_state::Event::Snapshot {
				entries: Some(self.read_state),
				version: self.read_version,
				partial: !self.read_known,
			},
			notifications: Some(notifications::Event::Settings {
				entries: self.notifications,
				replace: self.notifications_complete,
			}),
			session_dnd: None,
			warnings: Default::default(),
			threads: self
				.threads
				.into_iter()
				.map(|(id, info)| model::threads::Change {
					id,
					member: info.member.map_or(Patch::Null, Patch::Value),
					meta: info.meta,
					pinned: Some(info.pinned),
				})
				.collect(),
		};
		let mut prepared = startup.prepare().ok()?;
		prepared.cached = true;
		Some(CachedStartup {
			startup: prepared,
			social: self.social,
			guild_folders: self.guild_folders,
			gates: self.gates,
			resources: self.resources,
			account_gate: self.account_gate,
			presences: self.presences,
		})
	}
}

impl State {
	/// The navigation this session last confirmed with a live READY, or None before one
	/// arrived, in the demo, or when the copy would exceed its bound.
	pub fn startup_cache(&self) -> Option<StartupCache> {
		if self.demo || self.cached_startup || self.auth != AuthState::Authenticated {
			return None;
		}
		let user = self.user.clone()?;
		let read_state = self
			.read_state
			.rows()
			.map(|(channel, message)| (channel, message, self.mention_count(channel)))
			.collect();
		let (notifications, notifications_complete) = self.notification_preferences.export();
		let cache = StartupCache {
			format: FORMAT,
			premium_type: self.premium_type,
			user,
			guilds: self.guilds.clone(),
			channels: self.channels.clone(),
			permissions: model::permissions::Snapshot {
				guilds: self.permissions.guilds.values().cloned().collect(),
				channels: self.permissions.channels.values().cloned().collect(),
			},
			read_state,
			read_version: self.read_state.version(),
			read_known: self.read_state.known(),
			notifications,
			notifications_complete,
			threads: self
				.thread_info
				.iter()
				.map(|(id, info)| (*id, *info))
				.collect(),
			social: self.user_actions.social(),
			guild_folders: self.guild_folders.clone(),
			gates: self
				.onboarding
				.gates
				.iter()
				.map(|(guild, gate)| GuildGate {
					guild: *guild,
					features: Some(gate.features),
					level: Some(gate.level),
					member: gate.member,
					look: Some(gate.look),
				})
				.collect(),
			resources: self.onboarding.resources.iter().copied().collect(),
			account_gate: self.onboarding.account,
			presences: self
				.direct_presences
				.iter()
				.filter_map(|presence| {
					Some((
						presence.user,
						presence.status.clone()?,
						presence.custom_status.clone(),
					))
				})
				.collect(),
		};
		(cache.bytes() <= MAX_BYTES).then_some(cache)
	}
	/// Shows a saved copy while the first connection is made. Only a session still waiting
	/// for its first READY accepts one; the live READY resets and replaces every part.
	pub fn apply_cached_startup(&mut self, cached: CachedStartup) {
		self.apply(Envelope {
			generation: self.generation,
			event: Event::Startup(Box::new(cached.startup)),
		});
		if !self.cached_startup {
			return;
		}
		if self.guild_folders.is_none() && !self.folders_pending {
			// Shown at once and read again from Discord once connected.
			self.guild_folders = cached.guild_folders;
			self.folders_stale = self.guild_folders.is_some();
		}
		self.restore_saved_account_state(SavedAccount {
			social: cached.social,
			gates: cached.gates,
			resources: cached.resources,
			account_gate: cached.account_gate,
			presences: cached
				.presences
				.into_iter()
				.map(|(user, status, custom_status)| MemberPresence {
					user,
					status: Some(status),
					custom_status,
					activities: Vec::new(),
					clients: Default::default(),
				})
				.filter(|presence| presence.valid())
				.collect(),
		});
	}
	/// What READY resets but delivers again in its own later events.
	pub(crate) fn saved_account_state(&self) -> SavedAccount {
		SavedAccount {
			social: self.user_actions.social(),
			gates: self
				.onboarding
				.gates
				.iter()
				.map(|(guild, gate)| GuildGate {
					guild: *guild,
					features: Some(gate.features),
					level: Some(gate.level),
					member: gate.member,
					look: Some(gate.look),
				})
				.collect(),
			resources: self.onboarding.resources.iter().copied().collect(),
			account_gate: self.onboarding.account,
			presences: self
				.direct_presences
				.iter()
				.filter(|presence| self.saved_presences.contains(&presence.user))
				.cloned()
				.collect(),
		}
	}
	/// Shows saved relationships, gates and statuses until live events replace them. Each
	/// status stays only until that person's live presence arrives or the bootstrap ends.
	pub(crate) fn restore_saved_account_state(&mut self, saved: SavedAccount) {
		let generation = self.generation;
		let event = |event| Envelope { generation, event };
		for change in saved.social.events() {
			self.apply(event(Event::UserAction(change)));
		}
		self.apply(event(Event::Onboarding(onboarding::Event::Gates {
			snapshot: true,
			gates: saved.gates,
		})));
		self.apply(event(Event::Onboarding(onboarding::Event::Resources(
			saved.resources.into_iter().map(|id| (id, true)).collect(),
		))));
		self.apply(event(Event::Onboarding(onboarding::Event::Account(
			saved.account_gate,
		))));
		self.saved_presences = saved
			.presences
			.iter()
			.map(|presence| presence.user)
			.filter(|user| user.0 != 0)
			.collect();
		self.direct_presences = saved.presences;
		self.direct_presences
			.retain(|presence| self.saved_presences.contains(&presence.user));
		self.direct_presences.truncate(MAX_DIRECT_PRESENCES);
		self.direct_presence_bytes = None;
		self.direct_presence_epoch = self.direct_presence_epoch.wrapping_add(1);
		self.revision += 1;
	}
	/// READY and its supplement carried every status there is; saved ones they did not
	/// confirm belong to people who are offline now.
	pub(crate) fn settle_saved_presences(&mut self) {
		if self.saved_presences.is_empty() {
			return;
		}
		let saved = std::mem::take(&mut self.saved_presences);
		self.direct_presences
			.retain(|presence| !saved.contains(&presence.user));
		self.direct_presence_bytes = None;
		self.direct_presence_epoch = self.direct_presence_epoch.wrapping_add(1);
		self.revision += 1;
	}
}
