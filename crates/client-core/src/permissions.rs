//! Bounded session-only mirror for this account; Discord remains authoritative.
use crate::{Command, State, auth::AuthState};
use model::{CustomEmoji, Freshness, Id, Patch, ReactionEmoji, permissions as p};
use std::{
	cell::RefCell,
	collections::{BTreeMap, BTreeSet},
};

pub const MAX_BYTES: usize = model::account::MAX_PERMISSION_BYTES;
// Admission always reserves room for the minimum; larger accounts may cache up to the
// maximum from whatever permission budget their metadata leaves free.
const MIN_DECISIONS: usize = 4000;
const MAX_DECISIONS: usize = 32768;
const DECISION_BYTES: usize = 128;
#[derive(Default)]
pub struct Permissions {
	cache: RefCell<BTreeMap<(Id, Id, Id), Decision>>,
	decision_limit: usize,
	pub guilds: BTreeMap<Id, p::Guild>,
	pub channels: BTreeMap<Id, p::Channel>,
}
#[derive(Clone, Copy)]
struct Decision {
	at: i64,
	until: i64,
	bits: Option<u128>,
}
impl Clone for Permissions {
	fn clone(&self) -> Self {
		Self {
			guilds: self.guilds.clone(),
			channels: self.channels.clone(),
			cache: RefCell::default(),
			decision_limit: self.decision_limit,
		}
	}
}
pub enum Event {
	Snapshot(p::Snapshot),
	Guild(p::Guild),
	Role {
		guild: Id,
		role: p::Role,
	},
	RoleRemoved {
		guild: Id,
		id: Id,
	},
	Member {
		guild: Id,
		roles: Patch<Vec<Id>>,
		timeout_until: Patch<i64>,
	},
	Members(Vec<(Id, Patch<Vec<Id>>, Patch<i64>)>),
	Owner {
		guild: Id,
		owner: Patch<Id>,
	},
	Channel {
		channel: Id,
		guild: Option<Id>,
		overwrites: Patch<Vec<p::Overwrite>>,
	},
	UnavailableGuild(Id),
}
impl Event {
	pub fn bytes(&self) -> usize {
		size_of::<Self>()
			+ match self {
				Self::Snapshot(snapshot) => snapshot.bytes(),
				Self::Guild(guild) => guild.bytes(),
				Self::Role { role, .. } => role.bytes() - size_of::<p::Role>(),
				Self::Members(members) => {
					members.capacity() * size_of::<(Id, Patch<Vec<Id>>, Patch<i64>)>()
						+ members
							.iter()
							.map(|(_, roles, _)| match roles {
								Patch::Value(roles) => roles.capacity() * size_of::<Id>(),
								_ => 0,
							})
							.sum::<usize>()
				}
				Self::Member {
					roles: Patch::Value(roles),
					..
				} => roles.capacity() * size_of::<Id>(),
				Self::Channel {
					overwrites: Patch::Value(overwrites),
					..
				} => overwrites.capacity() * size_of::<p::Overwrite>(),
				_ => 0,
			}
	}
}
impl Permissions {
	pub fn clear_cache(&self) {
		self.cache.borrow_mut().clear();
	}
	#[cfg(test)]
	pub(crate) fn cached_decisions(&self, channel: Id) -> usize {
		self.cache
			.borrow()
			.keys()
			.filter(|(_, cached, _)| *cached == channel)
			.count()
	}
	/// Drops only the cached decisions of `channels`; other channels' decisions stay valid.
	pub fn forget_channels(&self, channels: &BTreeSet<Id>) {
		self.cache
			.borrow_mut()
			.retain(|(_, channel, _), _| !channels.contains(channel));
	}
	pub(crate) fn effective(
		&self,
		target: Id,
		guild: &p::Guild,
		user: Id,
		overwrites: Option<&[p::Overwrite]>,
		now: i64,
	) -> Option<u128> {
		let key = (guild.id, target, user);
		if let Some(decision) = self.cache.borrow().get(&key)
			&& now >= decision.at
			&& now < decision.until
		{
			return decision.bits;
		}
		let bits = p::effective(guild, user, overwrites, now);
		let until = guild
			.member
			.as_ref()
			.and_then(|member| member.timeout_until)
			.filter(|until| *until > now)
			.unwrap_or(i64::MAX);
		let mut cache = self.cache.borrow_mut();
		// Evict single entries: a scan larger than the cache then keeps most of its decisions
		// warm instead of clearing them all on every miss.
		if !cache.contains_key(&key) {
			while cache.len() >= self.decision_limit.max(MIN_DECISIONS) {
				cache.pop_first();
			}
		}
		cache.insert(
			key,
			Decision {
				at: now,
				until,
				bits,
			},
		);
		bits
	}
	pub fn bytes(&self) -> usize {
		self.metadata_bytes() + self.cache.borrow().len() * DECISION_BYTES
	}
	/// Metadata size without cached decisions; admission must not depend on
	/// how warm the decision cache currently is.
	fn metadata_bytes(&self) -> usize {
		self.guilds.values().map(p::Guild::bytes).sum::<usize>()
			+ self.channels.values().map(p::Channel::bytes).sum::<usize>()
			+ (self.guilds.len() + self.channels.len()) * 64
	}
	fn valid(&self) -> bool {
		self.guilds.len() + self.channels.len() <= crate::MAX_NAV
			&& self.metadata_bytes() + MIN_DECISIONS * DECISION_BYTES <= MAX_BYTES
			&& self
				.guilds
				.values()
				.map(|g| g.roles.as_ref().map_or(0, Vec::len))
				.sum::<usize>()
				<= model::account::MAX_ROLES
			&& self
				.channels
				.values()
				.map(|c| c.overwrites.as_ref().map_or(0, Vec::len))
				.sum::<usize>()
				<= model::account::MAX_OVERWRITES
			&& self.guilds.values().all(|g| {
				g.id.0 != 0
					&& g.roles.as_ref().is_none_or(|roles| {
						roles.len() <= 512
							&& roles.iter().all(|role| {
								role.name.chars().count() <= 100 && role.colors().valid()
							})
					})
					&& g.member
						.as_ref()
						.is_none_or(|member| member.roles.len() <= 512)
			})
			&& self.channels.values().all(|c| {
				c.id.0 != 0
					&& c.guild.0 != 0
					&& c.overwrites
						.as_ref()
						.is_none_or(|overwrites| overwrites.len() <= 1000)
			})
	}
	pub fn replace(&mut self, snapshot: p::Snapshot) -> Result<(), &'static str> {
		let mut next = Self::default();
		next.update(Event::Snapshot(snapshot))?;
		*self = next;
		Ok(())
	}
	pub fn update(&mut self, event: Event) -> Result<(), &'static str> {
		self.update_changed(event).map(|_| ())
	}
	fn update_changed(&mut self, event: Event) -> Result<bool, &'static str> {
		let guild_ids: BTreeSet<Id> = match &event {
			Event::Snapshot(snapshot) => snapshot.guilds.iter().map(|guild| guild.id).collect(),
			Event::Guild(guild) => [guild.id].into(),
			Event::Role { guild, .. }
			| Event::RoleRemoved { guild, .. }
			| Event::Member { guild, .. }
			| Event::Owner { guild, .. }
			| Event::UnavailableGuild(guild) => [*guild].into(),
			Event::Members(members) => members.iter().map(|(guild, _, _)| *guild).collect(),
			Event::Channel { .. } => BTreeSet::new(),
		};
		let mut channel_ids = BTreeSet::new();
		if matches!(
			&event,
			Event::Snapshot(_) | Event::RoleRemoved { .. } | Event::UnavailableGuild(_)
		) {
			channel_ids.extend(
				self.channels
					.values()
					.filter(|channel| guild_ids.contains(&channel.guild))
					.map(|channel| channel.id),
			);
		}
		match &event {
			Event::Snapshot(snapshot) => {
				channel_ids.extend(snapshot.channels.iter().map(|channel| channel.id))
			}
			Event::Channel { channel, .. } => {
				channel_ids.insert(*channel);
			}
			_ => {}
		}
		// Only touched records need rollback storage; unrelated decisions remain warm.
		let guilds: Vec<_> = guild_ids
			.iter()
			.map(|id| (*id, self.guilds.get(id).cloned()))
			.collect();
		let channels: Vec<_> = channel_ids
			.iter()
			.map(|id| (*id, self.channels.get(id).cloned()))
			.collect();
		if let Err(error) = self.update_in_place(event) {
			for (id, old) in guilds {
				if let Some(old) = old {
					self.guilds.insert(id, old);
				} else {
					self.guilds.remove(&id);
				}
			}
			for (id, old) in channels {
				if let Some(old) = old {
					self.channels.insert(id, old);
				} else {
					self.channels.remove(&id);
				}
			}
			return Err(error);
		}
		let changed = guilds
			.iter()
			.any(|(id, old)| self.guilds.get(id) != old.as_ref())
			|| channels
				.iter()
				.any(|(id, old)| self.channels.get(id) != old.as_ref());
		let limit = self.decision_limit.max(MIN_DECISIONS);
		let cache = self.cache.get_mut();
		// Decisions are pure functions of the guild and channel records, so an event that left
		// them equal (a repeated member or role sync) keeps every cached decision valid.
		if changed {
			cache.retain(|(guild, channel, _), _| {
				!guild_ids.contains(guild) && !channel_ids.contains(channel)
			});
		}
		// Larger metadata can shrink the budget; drop only the decisions it no longer covers.
		while cache.len() > limit {
			cache.pop_last();
		}
		Ok(changed)
	}
	fn update_in_place(&mut self, event: Event) -> Result<(), &'static str> {
		let next = self;
		match event {
			Event::Snapshot(snapshot) => {
				let ids: BTreeSet<_> = snapshot.guilds.iter().map(|g| g.id).collect();
				let channels: BTreeSet<_> = snapshot.channels.iter().map(|c| c.id).collect();
				if ids.len() != snapshot.guilds.len()
					|| channels.len() != snapshot.channels.len()
					|| snapshot.channels.iter().any(|c| {
						!ids.contains(&c.guild)
							|| next
								.channels
								.get(&c.id)
								.is_some_and(|old| old.guild != c.guild)
					}) {
					return Err("Invalid permission snapshot scope");
				}
				next.channels
					.retain(|_, channel| !ids.contains(&channel.guild));
				for guild in snapshot.guilds {
					next.guilds.insert(guild.id, guild);
				}
				for channel in snapshot.channels {
					next.channels.insert(channel.id, channel);
				}
			}
			Event::Guild(guild) => {
				next.guilds.insert(guild.id, guild);
			}
			Event::Role { guild, role } => {
				if let Some(roles) = next.guilds.get_mut(&guild).and_then(|g| g.roles.as_mut()) {
					if let Some(old) = roles.iter_mut().find(|old| old.id == role.id) {
						*old = role;
					} else {
						roles.push(role);
					}
				}
			}
			Event::RoleRemoved { guild, id } => {
				if let Some(guild) = next.guilds.get_mut(&guild) {
					if let Some(roles) = &mut guild.roles {
						roles.retain(|role| role.id != id);
					}
					if let Some(member) = &mut guild.member {
						member.roles.retain(|role| *role != id);
					}
				}
				for channel in next
					.channels
					.values_mut()
					.filter(|channel| channel.guild == guild)
				{
					if let Some(overwrites) = &mut channel.overwrites {
						overwrites.retain(|overwrite| overwrite.kind != 0 || overwrite.id != id);
					}
				}
			}
			Event::Owner { guild, owner } => {
				if let Some(guild) = next.guilds.get_mut(&guild) {
					match owner {
						Patch::Value(owner) => guild.owner = Some(owner),
						Patch::Null => guild.owner = None,
						Patch::Absent => {}
					}
				}
			}
			Event::Members(members) => {
				if members.len() > crate::MAX_NAV {
					return Err("Permission member batch exceeds capacity");
				}
				let mut seen = BTreeSet::new();
				for (guild, roles, timeout) in members {
					if !seen.insert(guild) {
						return Err("Duplicate permission member scope");
					}
					next.update_member(guild, roles, timeout);
				}
			}
			Event::Member {
				guild,
				roles,
				timeout_until,
			} => {
				next.update_member(guild, roles, timeout_until);
			}
			Event::Channel {
				channel,
				guild,
				overwrites,
			} => {
				let guild =
					guild.or_else(|| next.channels.get(&channel).map(|channel| channel.guild));
				if let Some(guild) = guild.filter(|guild| next.guilds.contains_key(guild)) {
					let old = next.channels.entry(channel).or_insert(p::Channel {
						id: channel,
						guild,
						overwrites: None,
					});
					if old.guild != guild {
						return Err("Permission channel changed guild");
					}
					match overwrites {
						Patch::Value(overwrites) => old.overwrites = Some(overwrites),
						Patch::Null => old.overwrites = None,
						Patch::Absent => {}
					}
				}
			}
			Event::UnavailableGuild(guild) => {
				next.guilds.remove(&guild);
				next.channels.retain(|_, channel| channel.guild != guild);
			}
		}
		if !next.valid() {
			return Err("Permission metadata exceeds safe capacity");
		}
		next.decision_limit = (MAX_BYTES.saturating_sub(next.metadata_bytes()) / DECISION_BYTES)
			.clamp(MIN_DECISIONS, MAX_DECISIONS);
		Ok(())
	}
	fn update_member(&mut self, guild: Id, roles: Patch<Vec<Id>>, timeout_until: Patch<i64>) {
		if let Some(guild) = self.guilds.get_mut(&guild) {
			if matches!(roles, Patch::Null) {
				guild.member = None;
			} else {
				if let Patch::Value(roles) = roles {
					if let Some(member) = &mut guild.member {
						member.roles = roles;
					} else if !matches!(timeout_until, Patch::Absent) {
						guild.member = Some(p::Member {
							roles,
							timeout_until: None,
						});
					}
				}
				if let Some(member) = &mut guild.member {
					match timeout_until {
						Patch::Value(until) => member.timeout_until = Some(until),
						Patch::Null => member.timeout_until = None,
						Patch::Absent => {}
					}
				}
			}
		}
	}
}

impl State {
	pub(crate) fn update_permissions(&mut self, event: Event) -> Result<(), &'static str> {
		let update = self.permissions.update_changed(event);
		if update.is_err() {
			self.clear_profile();
			self.profile_cache.clear();
		}
		let result = update.and_then(|_| {
			if self.navigation_bytes() + self.permissions.bytes() > model::account::MAX_BYTES {
				Err("Account navigation exceeds safe capacity")
			} else {
				Ok(())
			}
		});
		if result.is_err() {
			self.permissions = Permissions::default();
		}
		result
	}
	/// Highest separately displayed role, then highest role carrying a name color.
	pub fn member_roles(
		&self,
		guild: Id,
		member: &model::Member,
	) -> (Option<&p::Role>, Option<&p::Role>) {
		self.display_roles(guild, &member.roles)
	}
	/// Primary color of the highest colored role on the member's current assignment.
	pub fn live_member_name_color(&self, channel: Id, user: Id) -> Option<u32> {
		let guild = self.channel(channel)?.guild?;
		let roles = self
			.own_roles_in_guild(guild, user)
			.or_else(|| self.live_member_roles(guild, channel, user))?;
		self.display_roles(guild, roles)
			.1
			.map(|role| role.colors().primary)
	}
	/// Known roles for a server, in the order the gateway delivered them.
	pub fn guild_roles(&self, guild: Id) -> Option<&[p::Role]> {
		self.permissions
			.guilds
			.get(&guild)
			.and_then(|guild| guild.roles.as_deref())
	}
	fn own_roles_in_guild(&self, guild: Id, user: Id) -> Option<&[Id]> {
		self.user.as_ref().filter(|own| own.id == user)?;
		Some(&self.permissions.guilds.get(&guild)?.member.as_ref()?.roles)
	}
	/// Assignments from the open profile view for this guild, if it shows this member.
	pub(crate) fn profile_member_roles(&self, guild: Id, user: Id) -> Option<&[Id]> {
		self.profile
			.as_ref()
			.filter(|view| view.user == user && view.guild == Some(guild))
			.and_then(|view| view.data.as_ref())
			.and_then(|data| data.guild.as_ref())
			.filter(|member| member.guild == guild)
			.map(|member| member.roles.as_slice())
	}
	/// Assignments from live sources only (own permissions, member lists, member
	/// search), excluding the fetched profile and the settings page. Moderation
	/// checks layer the settings page next, then the profile.
	pub(crate) fn member_roles_live(&self, guild: Id, user: Id) -> Option<&[Id]> {
		if let Some(roles) = self.own_roles_in_guild(guild, user) {
			return Some(roles);
		}
		if let Some(channel) = self.selected
			&& let Some(roles) = self.live_member_roles(guild, channel, user)
		{
			return Some(roles);
		}
		if let Some(roles) = self
			.members
			.as_ref()
			.filter(|list| list.guild == Some(guild))
			.and_then(|list| {
				list.slots
					.iter()
					.flatten()
					.filter_map(|slot| match slot {
						model::MemberSlot::Person(m) => Some(m),
						_ => None,
					})
					.find(|member| member.user.id == user)
					.map(|member| member.roles.as_slice())
			})
		{
			return Some(roles);
		}
		for view in &self.member_search {
			if let Some(request) = &view.request
				&& request.guild == guild
				&& let Some(member) = view.rows.iter().find(|member| member.user.id == user)
			{
				return Some(member.roles.as_slice());
			}
		}
		None
	}
	/// The member's current assignments from any loaded source for the guild: own
	/// permissions, the live list in any channel, the open profile, member search
	/// rows, or the settings member page. Live rows win over the fetched profile so
	/// role removals show immediately; the profile is the fallback when the member
	/// is not in any loaded list (for example in a private channel).
	pub(crate) fn member_roles_anywhere(&self, guild: Id, user: Id) -> Option<&[Id]> {
		if let Some(roles) = self.own_roles_in_guild(guild, user) {
			return Some(roles);
		}
		if let Some(channel) = self.selected
			&& let Some(roles) = self.live_member_roles(guild, channel, user)
		{
			return Some(roles);
		}
		if let Some(roles) = self
			.members
			.as_ref()
			.filter(|list| list.guild == Some(guild))
			.and_then(|list| {
				list.slots
					.iter()
					.flatten()
					.filter_map(|slot| match slot {
						model::MemberSlot::Person(m) => Some(m),
						_ => None,
					})
					.find(|member| member.user.id == user)
					.map(|member| member.roles.as_slice())
			})
		{
			return Some(roles);
		}
		if let Some(roles) = self.profile_member_roles(guild, user) {
			return Some(roles);
		}
		for view in &self.member_search {
			if let Some(request) = &view.request
				&& request.guild == guild
				&& let Some(member) = view.rows.iter().find(|member| member.user.id == user)
			{
				return Some(member.roles.as_slice());
			}
		}
		if self.server_admin.guild == Some(guild)
			&& let Some(member) = self
				.server_admin
				.members
				.as_ref()
				.and_then(|page| page.items.iter().find(|member| member.user.id == user))
		{
			return Some(member.roles.as_slice());
		}
		None
	}
	/// Prefer current member assignments over the fetched profile, including role removals.
	pub fn profile_role_ids<'a>(&'a self, user: Id, member: &'a model::GuildProfile) -> &'a [Id] {
		self.member_roles_anywhere(member.guild, user)
			.unwrap_or(&member.roles)
	}
	/// Roles shown on a profile, highest hierarchy position first.
	/// Equal positions keep the lower role ID first. `@everyone` is omitted.
	pub fn profile_roles<'a>(
		&'a self,
		user: Id,
		member: &'a model::GuildProfile,
	) -> Vec<&'a p::Role> {
		let role_ids = self.profile_role_ids(user, member);
		let Some(roles) = self.guild_roles(member.guild) else {
			return Vec::new();
		};
		if role_ids.len() > p::MAX_MEMBER_ROLES {
			return Vec::new();
		}
		let assigned: BTreeSet<Id> = role_ids.iter().copied().collect();
		let mut roles: Vec<&p::Role> = roles
			.iter()
			.filter(|role| role.id != member.guild && assigned.contains(&role.id))
			.collect();
		roles.sort_unstable_by(|left, right| right.cmp_hierarchy(left));
		roles
	}
	pub fn profile_name_colors(
		&self,
		user: &model::User,
		member: &model::GuildProfile,
	) -> Option<model::server_roles::Colors> {
		if user.webhook {
			return None;
		}
		self.display_roles(member.guild, self.profile_role_ids(user.id, member))
			.1
			.map(p::Role::colors)
	}
	pub fn message_author_color(&self, message: &model::Message) -> Option<u32> {
		self.message_author_colors(message)
			.map(|colors| colors.primary)
	}
	pub fn message_author_colors(
		&self,
		message: &model::Message,
	) -> Option<model::server_roles::Colors> {
		if message.author.webhook {
			return None;
		}
		let guild = self.channel(message.channel)?.guild?;
		let roles = self
			.live_author_roles(guild, message.channel, message.author.id)
			.unwrap_or(message.author_roles.as_slice());
		self.display_roles(guild, roles).1.map(p::Role::colors)
	}
	pub fn forum_author_color(
		&self,
		channel: Id,
		author: Id,
		webhook: bool,
		roles: &[Id],
	) -> Option<u32> {
		self.forum_author_colors(channel, author, webhook, roles)
			.map(|colors| colors.primary)
	}
	pub fn forum_author_colors(
		&self,
		channel: Id,
		author: Id,
		webhook: bool,
		roles: &[Id],
	) -> Option<model::server_roles::Colors> {
		if webhook {
			return None;
		}
		let guild = self.channel(channel)?.guild?;
		let roles = self
			.selected
			.and_then(|selected| self.live_author_roles(guild, selected, author))
			.unwrap_or(roles);
		self.display_roles(guild, roles).1.map(p::Role::colors)
	}
	fn live_author_roles(&self, guild: Id, channel: Id, user: Id) -> Option<&[Id]> {
		// Found-but-empty is authoritative (last role removed): callers fall
		// back to the message's stale roles only when this returns None.
		self.live_member_roles(guild, channel, user)
	}
	pub(crate) fn live_member_roles(&self, guild: Id, channel: Id, user: Id) -> Option<&[Id]> {
		let member = self
			.members
			.as_ref()
			.filter(|list| list.guild == Some(guild) && list.channel == channel)
			.and_then(|list| {
				list.slots
					.iter()
					.flatten()
					.filter_map(|slot| match slot {
						model::MemberSlot::Person(m) => Some(m),
						_ => None,
					})
					.find(|member| member.user.id == user)
			})
			.or_else(|| {
				let view = &self.member_search[1];
				view.request
					.as_ref()
					.filter(|request| request.guild == guild && request.channel == channel)?;
				view.rows.iter().find(|member| member.user.id == user)
			})?;
		Some(member.roles.as_slice())
	}
	fn display_roles(
		&self,
		guild: Id,
		member_roles: &[Id],
	) -> (Option<&p::Role>, Option<&p::Role>) {
		let Some(roles) = self
			.permissions
			.guilds
			.get(&guild)
			.and_then(|guild| guild.roles.as_deref())
		else {
			return (None, None);
		};
		if member_roles.len() > p::MAX_MEMBER_ROLES {
			return (None, None);
		}
		let assigned: BTreeSet<_> = member_roles.iter().copied().collect();
		let assigned = roles
			.iter()
			.filter(|role| role.id != guild && assigned.contains(&role.id));
		(
			assigned
				.clone()
				.filter(|role| role.hoist)
				.max_by(|a, b| a.cmp_hierarchy(b)),
			assigned
				.filter(|role| role.color != 0)
				.max_by(|a, b| a.cmp_hierarchy(b)),
		)
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelAccess {
	hidden: bool,
	muted: bool,
	limited: bool,
}

impl ChannelAccess {
	pub fn hidden(self) -> bool {
		self.hidden
	}
	pub fn muted(self) -> bool {
		self.muted
	}
	pub fn limited(self) -> bool {
		self.limited
	}
	pub fn dim(self) -> bool {
		self.hidden || self.muted
	}
}

impl State {
	pub(crate) fn member_list_id(&self, channel: &model::Channel) -> Option<String> {
		// Threads use a different member protocol; never borrow their parent's list.
		if matches!(channel.kind, 10..=12) {
			return None;
		}
		let guild_id = channel.guild?;
		let guild = self.permissions.guilds.get(&guild_id)?;
		let metadata = self.permissions.channels.get(&channel.id)?;
		if metadata.guild != guild_id {
			return None;
		}
		let everyone = guild
			.roles
			.as_ref()?
			.iter()
			.find(|role| role.id == guild_id)?;
		p::member_list_id(everyone.bits, metadata.overwrites.as_deref()?)
	}

	pub fn permission(&self, channel: Id, bits: u128) -> Option<bool> {
		let channel = self.channel(channel)?;
		let Some(guild) = channel.guild else {
			return matches!(channel.kind, 1 | 3).then_some(true);
		};
		self.guild(guild)?;
		let target = self.overwrite_target(channel)?;
		let guild = self.permissions.guilds.get(&guild)?;
		let overwrites = self
			.permissions
			.channels
			.get(&target)
			.filter(|c| c.guild == guild.id)
			.and_then(|c| c.overwrites.as_deref());
		self.permissions
			.effective(
				target,
				guild,
				self.user.as_ref()?.id,
				overwrites,
				if guild
					.member
					.as_ref()
					.is_some_and(|member| member.timeout_until.is_some())
				{
					Self::permission_time()
				} else {
					0
				},
			)
			.map(|permissions| permissions & bits == bits)
	}
	pub(crate) fn permission_time() -> i64 {
		std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.map_or(0, |duration| duration.as_secs().min(i64::MAX as u64) as i64)
	}
	pub fn can_view(&self, channel: Id) -> bool {
		self.permission(channel, p::VIEW_CHANNEL) == Some(true)
	}
	pub(crate) fn overwrite_target(&self, channel: &model::Channel) -> Option<Id> {
		if matches!(channel.kind, 10..=12) {
			let parent = channel.parent_id?;
			self.channel(parent)
				.filter(|c| c.guild == channel.guild && matches!(c.kind, 0 | 5 | 15 | 16))
				.map(|c| c.id)
		} else {
			Some(channel.id)
		}
	}
	fn everyone_view(&self, channel: Id) -> Option<bool> {
		let channel = self.channel(channel)?;
		let guild_id = channel.guild?;
		let target = self.overwrite_target(channel)?;
		let guild = self.permissions.guilds.get(&guild_id)?;
		let everyone = guild
			.roles
			.as_ref()?
			.iter()
			.find(|role| role.id == guild.id)?;
		let overwrites = self
			.permissions
			.channels
			.get(&target)
			.filter(|c| c.guild == guild.id)
			.and_then(|c| c.overwrites.as_deref())?;
		p::everyone_can_view(everyone.bits, guild.id, overwrites)
	}
	pub fn channel_access(&self, channel: Id) -> ChannelAccess {
		let hidden = self.permission(channel, p::VIEW_CHANNEL) != Some(true);
		let Some(target) = self.channel(channel) else {
			return ChannelAccess {
				hidden,
				muted: false,
				limited: false,
			};
		};
		if target.guild.is_none() {
			return ChannelAccess {
				hidden,
				muted: self.dm_muted(channel) == Some(true),
				limited: false,
			};
		}
		ChannelAccess {
			hidden,
			muted: self.guild_channel_muted(channel) == Some(true),
			limited: self.everyone_view(channel) == Some(false),
		}
	}
	pub fn can_read_history(&self, channel: Id) -> bool {
		self.permission(channel, p::VIEW_CHANNEL | p::READ_MESSAGE_HISTORY) == Some(true)
	}
	/// An explicit REST send can proceed during a transient Gateway outage. Discord
	/// remains authoritative over the last known channel permissions.
	pub fn can_send(&self, channel: Id) -> bool {
		self.auth == AuthState::Authenticated
			&& self.selected == Some(channel)
			&& self.freshness != Freshness::Unavailable
			&& self.can_compose(channel)
	}
	/// Permission-only composer availability, including while drafting offline.
	pub fn can_compose(&self, channel: Id) -> bool {
		self.channel(channel)
			.filter(|c| c.supports_text())
			.is_some_and(|c| {
				let send = if matches!(c.kind, 10..=12) {
					p::SEND_MESSAGES_IN_THREADS
				} else {
					p::SEND_MESSAGES
				};
				self.permission(channel, p::VIEW_CHANNEL | send) == Some(true)
					&& !c.guild.is_some_and(|guild| {
						self.verification_pending(guild)
							|| self
								.verification_block(guild, Self::permission_time())
								.is_some()
					})
			})
	}
	/// The specific reason a visible text channel's composer is unavailable, when known.
	pub fn compose_block(&self, channel: Id) -> Option<crate::onboarding::ComposeBlock> {
		let guild = self.channel(channel).filter(|c| c.supports_text())?.guild?;
		let now = Self::permission_time();
		if self.timed_out(channel) {
			let until = self
				.permissions
				.guilds
				.get(&guild)?
				.member
				.as_ref()?
				.timeout_until?;
			return Some(crate::onboarding::ComposeBlock::Timeout { until });
		}
		self.verification_block(guild, now)
	}

	pub fn can_attach(&self, channel: Id) -> bool {
		self.gateway_connected
			&& self.can_send(channel)
			&& self.permission(channel, p::ATTACH_FILES) == Some(true)
	}
	pub fn can_speak(&self, channel: Id) -> bool {
		if self.is_stage_channel(channel) {
			return self.has_voice_access(channel)
				&& self.voice.active.as_ref().is_some_and(|call| {
					call.channel == channel
						&& call.phase != crate::voice::Phase::Failed
						&& call.stage_speaker()
						&& !call.server_muted
				});
		}
		// A call Discord moved here needs neither VIEW_CHANNEL nor CONNECT to keep talking.
		let bits = if self.placed_in(channel) {
			p::SPEAK
		} else {
			p::VIEW_CHANNEL | p::CONNECT | p::SPEAK
		};
		self.permission(channel, bits) == Some(true)
	}
	pub fn can_stream(&self, channel: Id) -> bool {
		self.gateway_connected && self.has_stream_access(channel)
	}
	/// Resolve provenance from the bounded catalogs already received for this account.
	pub fn custom_emoji(&self, id: Id) -> Option<(&model::Guild, &CustomEmoji)> {
		self.guilds.iter().find_map(|guild| {
			guild
				.emojis
				.as_ref()?
				.iter()
				.find(|emoji| emoji.id == id)
				.map(|emoji| (guild, emoji))
		})
	}
	pub fn can_send_custom_emoji(&self, channel: Id, source: Id, emoji: &CustomEmoji) -> bool {
		self.custom_emoji_unavailable_reason(channel, source, emoji)
			.is_none()
			&& (matches!(self.premium_type, 1..=3)
				|| (!emoji.animated
					&& self.channel(channel).and_then(|target| target.guild) == Some(source)))
	}
	/// Any Nitro tier allows animated emoji and emoji from other servers; without one, only
	/// the conversation's own server's static emoji are native. Entitlement is Discord's call.
	pub fn custom_emoji_requires_nitro(
		&self,
		channel: Id,
		source: Id,
		emoji: &CustomEmoji,
	) -> bool {
		self.premium_type == 0
			&& (emoji.animated
				|| self.channel(channel).and_then(|target| target.guild) != Some(source))
	}
	/// Local eligibility for an emoji borrowed from `source`'s catalog. Discord still
	/// decides account entitlements, including Nitro; this is not a send guarantee.
	pub fn custom_emoji_unavailable_reason(
		&self,
		channel: Id,
		source: Id,
		emoji: &CustomEmoji,
	) -> Option<&'static str> {
		if !emoji.valid() || !emoji.available {
			return Some("This emoji is unavailable on its server");
		}
		if self.guild(source).is_none() {
			return Some("This emoji's server is no longer available");
		}
		if emoji.managed {
			return Some("Access to this integration's emoji could not be verified");
		}
		let Some(roles) = &emoji.roles else {
			return Some("This emoji's role requirements are unavailable");
		};
		if !roles.is_empty() {
			let Some(member) = self
				.permissions
				.guilds
				.get(&source)
				.and_then(|guild| guild.member.as_ref())
			else {
				return Some("Your roles on this emoji's server are unavailable");
			};
			if !roles
				.iter()
				.any(|role| *role == source || member.roles.contains(role))
			{
				return Some("You need an allowed role on this emoji's server");
			}
		}
		let Some(target) = self
			.channel(channel)
			.filter(|target| self.can_view(target.id))
		else {
			return Some("Access to this conversation is unavailable");
		};
		if target.guild.is_some_and(|guild| guild != source) {
			match self.permission(channel, p::USE_EXTERNAL_EMOJIS) {
				Some(true) => {}
				Some(false) => return Some("Use External Emojis is disabled in this channel"),
				None => {
					return Some("External emoji permissions are unavailable; reload the channel");
				}
			}
		}
		None
	}
	pub fn can_react(&self, message: Id, emoji: Option<&ReactionEmoji>, add: bool) -> bool {
		let Some(channel) = self.selected else {
			return false;
		};
		if self.auth != AuthState::Authenticated
			|| !self.gateway_connected
			|| self.freshness != Freshness::Fresh
			|| !self.can_read_history(channel)
		{
			return false;
		}
		let Some(message) = self.timeline.get(message) else {
			return false;
		};
		if message.channel != channel || message.reactions.is_none() {
			return false;
		}
		let existing = emoji.is_some_and(|emoji| {
			message.reactions.as_ref().is_some_and(|reactions| {
				reactions
					.iter()
					.any(|reaction| reaction.emoji.same(emoji) && reaction.count > 0)
			})
		});
		if add
			&& !existing
			&& let Some(id) = emoji.and_then(|emoji| emoji.id)
		{
			let Some((source, custom)) = self.custom_emoji(id) else {
				return false;
			};
			if self
				.custom_emoji_unavailable_reason(channel, source.id, custom)
				.is_some()
			{
				return false;
			}
		}
		(!add || existing || self.permission(channel, p::ADD_REACTIONS) == Some(true))
			&& (!add || !self.timed_out(channel))
	}
	pub(crate) fn timed_out(&self, channel: Id) -> bool {
		self.channel(channel)
			.and_then(|c| c.guild)
			.and_then(|guild| self.permissions.guilds.get(&guild))
			.is_some_and(|guild| {
				guild
					.member
					.as_ref()
					.and_then(|m| m.timeout_until)
					.is_some_and(|until| until > Self::permission_time())
					&& self.permission(channel, p::ADMINISTRATOR) != Some(true)
			})
	}
	pub fn can_edit(&self, channel: Id, message: Id) -> bool {
		self.auth == AuthState::Authenticated
			&& self.gateway_connected
			&& self.can_view(channel)
			&& self.timeline.get(message).is_some_and(|message| {
				message.channel == channel
					&& !message.forwarded
					&& !message.extra_content.poll
					&& self
						.user
						.as_ref()
						.is_some_and(|user| user.id == message.author.id)
			})
	}
	pub fn can_delete(&self, channel: Id, message: Id) -> bool {
		if self.auth != AuthState::Authenticated
			|| !self.gateway_connected
			|| !self.can_view(channel)
		{
			return false;
		}
		let Some(user) = self.user.as_ref().filter(|user| user.id.0 != 0) else {
			return false;
		};
		let Some(message) = self
			.timeline
			.get(message)
			.filter(|message| message.channel == channel && message.id.0 != 0)
		else {
			return false;
		};
		let Some(target) = self
			.channel(channel)
			.filter(|target| target.supports_text())
		else {
			return false;
		};
		// Discord's message-type table explicitly excludes several system messages.
		if !matches!(message.kind, 0 | 6..=12 | 14..=20 | 22..=29 | 31 | 32 | 36..=39 | 44 | 46) {
			return false;
		}
		(message.author.id == user.id && message.kind != 24)
			|| (target.guild.is_some()
				&& matches!(target.kind, 0 | 5 | 10..=12)
				&& self.permission(channel, p::MANAGE_MESSAGES) == Some(true))
	}
	/// Pinning needs Manage Messages in servers; direct and group messages allow any member.
	pub fn can_pin(&self, channel: Id, message: Id) -> bool {
		if self.auth != AuthState::Authenticated
			|| !self.gateway_connected
			|| !self.can_view(channel)
			|| self.user.as_ref().is_none_or(|user| user.id.0 == 0)
		{
			return false;
		}
		if !self.timeline.get(message).is_some_and(|message| {
			message.channel == channel && message.id.0 != 0 && matches!(message.kind, 0 | 19)
		}) {
			return false;
		}
		let Some(target) = self
			.channel(channel)
			.filter(|target| target.supports_text())
		else {
			return false;
		};
		target.guild.is_none() || self.permission(channel, p::MANAGE_MESSAGES) == Some(true)
	}
	/// True when the current pins page lists `message`.
	pub fn is_pinned(&self, channel: Id, message: Id) -> bool {
		self.message_actions
			.pin(channel, message)
			.unwrap_or_else(|| {
				self.search
					.as_ref()
					.filter(|view| view.pins && view.channel == channel)
					.and_then(|view| view.page.as_ref())
					.is_some_and(|page| page.hits.iter().any(|hit| hit.id == message))
			})
	}
	pub fn prepare_pin(&mut self, channel: Id, message: Id, pinned: bool) -> Option<Command> {
		if !self.can_pin(channel, message) {
			self.status = "This message cannot be pinned with the current access";
			return None;
		}
		let request = self.optimistic_pin(channel, message, pinned)?;
		Some(Command::Pin {
			request,
			channel,
			message,
			pinned,
		})
	}
	pub fn prepare_edit(&mut self, channel: Id, message: Id, content: String) -> Option<Command> {
		if !self.can_edit(channel, message)
			|| content.trim().is_empty()
			|| content.chars().count() > self.content_limit()
		{
			self.status = "This message cannot be edited with the current access";
			return None;
		}
		let request = self.optimistic_edit(channel, message, &content)?;
		Some(Command::Edit {
			request,
			channel,
			message,
			content,
		})
	}
	pub fn prepare_delete(&mut self, channel: Id, message: Id) -> Option<Command> {
		if !self.can_delete(channel, message) {
			self.status = "This message cannot be deleted with the current access";
			return None;
		}
		Some(Command::Delete { channel, message })
	}
	pub(crate) fn permission_access(&self) -> Option<(Option<bool>, Option<bool>)> {
		self.selected.map(|channel| {
			(
				self.permission(channel, p::VIEW_CHANNEL),
				self.permission(channel, p::VIEW_CHANNEL | p::READ_MESSAGE_HISTORY),
			)
		})
	}
	pub(crate) fn reconcile_permissions(&mut self, previous: Option<(Option<bool>, Option<bool>)>) {
		if let Some(channel) = self.selected
			&& previous != self.permission_access()
			&& !self.can_read_history(channel)
		{
			self.cancel_history();
			self.clear_search();
			self.clear_archives();
			self.timeline.clear();
			self.reply = None;
			self.reactions.reset();
			self.invalidate_members();
			self.freshness = if self.can_view(channel) && self.gateway_connected {
				Freshness::Fresh
			} else {
				Freshness::Unavailable
			};
			self.status = if self.can_view(channel) {
				"Message history is unavailable with the current permissions"
			} else {
				"Channel permissions are unavailable or access was revoked"
			};
			self.revision += 1;
		}
		// The roster keeps participants of hidden channels; views decide whether to show them.
		if self
			.voice
			.preview
			.as_ref()
			.is_some_and(|preview| !self.has_voice_access(preview.channel))
		{
			self.voice.preview = None;
		}
		if let Some(channel) = self.voice.active.as_ref().map(|call| call.channel)
			&& !self.has_voice_access(channel)
		{
			self.end_voice_channel(channel);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn decisions_expire_at_timeout_and_recompute_after_clock_rollback() {
		let store = Permissions::default();
		let guild = p::Guild {
			id: Id(1),
			owner: Some(Id(9)),
			roles: Some(vec![p::Role {
				name: String::new(),
				color: 0,
				secondary_color: None,
				tertiary_color: None,
				position: 0,
				hoist: false,
				managed: false,
				id: Id(1),
				bits: p::VIEW_CHANNEL | p::READ_MESSAGE_HISTORY | p::SEND_MESSAGES,
			}]),
			member: Some(p::Member {
				roles: vec![],
				timeout_until: Some(100),
			}),
		};
		let decide = |now| {
			store
				.effective(Id(2), &guild, Id(3), Some(&[]), now)
				.unwrap()
				& p::SEND_MESSAGES
				!= 0
		};
		assert!(!decide(90));
		assert!(!decide(99));
		assert!(decide(100));
		assert!(decide(101));
		assert!(!decide(95));
		assert!(decide(100));
	}
}
