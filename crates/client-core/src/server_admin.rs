//! Explicit, scoped emoji and member administration. One request is retained at a time.
use std::collections::BTreeSet;

/// Most members with an unconfirmed nickname write retained at once.
pub const MAX_NICKNAME_UNCERTAIN: usize = 32;
use crate::{
	Command, State,
	auth::{AuthState, Failure},
};
use model::{
	Id, permissions as p,
	server_admin::{Action, Emojis, Members, Query, Result as Outcome, Stickers, VoiceChange},
};

pub struct Event {
	pub guild: Id,
	pub request: u64,
	pub result: Result<Outcome, Failure>,
}

#[derive(Default)]
pub struct View {
	webhook_url: Option<model::server_integrations::WebhookUrl>,
	pub audit_log: Option<model::server_audit_log::Page>,
	pub audit_query: Option<model::server_audit_log::Query>,
	pub audit_limit_reached: bool,
	pub tools: model::server_tools::Loaded,
	pub integrations: Option<model::server_integrations::Snapshot>,
	pub invites: Option<model::server_invites::Snapshot>,
	pub roles: Option<model::server_roles::Catalog>,
	pub selected_role: Option<Id>,
	pub member_role_filter: Option<Id>,
	pub guild: Option<Id>,
	pub emojis: Option<Emojis>,
	pub stickers: Option<Stickers>,
	pub members: Option<Members>,
	pub query: Query,
	pub pending: bool,
	pub saving: bool,
	pub error: Option<&'static str>,
	/// Members whose nickname write outcome is unknown, until a fresh member read reconciles
	/// it. Survives resets so reopening the editor cannot silently repeat the write blind.
	pub nickname_uncertain: BTreeSet<(Id, Id)>,
	pub revision: u64,
	pub pruned: Option<u64>,
	pub needs_refresh: bool,
	permission_revision: u64,
	requested_permission_revision: u64,
	sequence: u64,
	action: Option<Action>,
	prune_days: Option<u8>,
	/// A nickname write was cancelled after dispatch; its outcome may already have applied,
	/// so the uncertainty must survive resets that clear the settings data.
	cancelled_nickname: bool,
	/// A nickname result was reported unconfirmed and not yet consumed by the editor.
	unconfirmed_nickname: bool,
}
impl View {
	pub(crate) fn revoke_audit_access(&mut self) {
		self.audit_log = None;
		self.audit_query = None;
		self.audit_limit_reached = false;
		if matches!(self.action, Some(Action::AuditLog(_))) {
			self.reset();
		}
	}
	pub(crate) fn revoke_invite_access(&mut self) {
		self.invites = None;
		if matches!(self.action, Some(Action::Invites(_))) {
			self.reset();
		}
	}
	pub(crate) fn permissions_changed(&mut self, event: &crate::permissions::Event) {
		use crate::permissions::Event;
		let Some(active) = self.guild else {
			return;
		};
		let relevant = match event {
			Event::Snapshot(_) => true,
			Event::Guild(guild) => guild.id == active,
			Event::Role { guild, .. }
			| Event::RoleRemoved { guild, .. }
			| Event::Member { guild, .. }
			| Event::Owner { guild, .. }
			| Event::UnavailableGuild(guild)
			| Event::TemporarilyUnavailableGuild(guild) => *guild == active,
			Event::Members(members) => members.iter().any(|(guild, ..)| *guild == active),
			Event::Channel { guild, .. } => {
				guild.is_none_or(|guild| guild == active)
					&& (self.integrations.is_some()
						|| matches!(self.action, Some(Action::Integrations(_))))
			}
		};
		if relevant {
			self.webhook_url = None;
			self.permission_revision = self.permission_revision.wrapping_add(1);
		}
	}
	pub(crate) fn reset(&mut self) {
		let cancelled_nickname = self.cancelled_nickname;
		let unconfirmed_nickname = self.unconfirmed_nickname;
		let nickname_uncertain = self.nickname_uncertain.clone();
		*self = Self {
			sequence: self.sequence.wrapping_add(1),
			revision: self.revision.wrapping_add(1),
			cancelled_nickname,
			unconfirmed_nickname,
			nickname_uncertain,
			..Self::default()
		};
	}
	/// A nickname change was sent and has not been answered yet, was submitted and then
	/// cancelled, or was reported unconfirmed and not yet consumed: in all cases the editor
	/// must see an unconfirmed result, not a success.
	pub(crate) fn nickname_in_flight(&self) -> bool {
		self.cancelled_nickname
			|| self.unconfirmed_nickname
			|| self.pending && matches!(self.action, Some(Action::SetNickname { .. }))
	}
	/// Record an unconfirmed nickname write in the bounded set. Returns false when the set
	/// is full and the member is not already tracked; callers must then refuse further writes.
	pub(crate) fn mark_nickname_uncertain(&mut self, guild: Id, user: Id) -> bool {
		if self.nickname_uncertain.contains(&(guild, user)) {
			return true;
		}
		if self.nickname_uncertain.len() >= MAX_NICKNAME_UNCERTAIN {
			return false;
		}
		self.nickname_uncertain.insert((guild, user));
		true
	}
	/// Whether a fresh write to this member must wait for reconciliation.
	pub fn nickname_write_blocked(&self, guild: Id, user: Id) -> bool {
		self.nickname_uncertain.contains(&(guild, user))
			|| self.nickname_uncertain.len() >= MAX_NICKNAME_UNCERTAIN
	}
	/// Clear one member after a fresh read reconciled their nickname.
	pub(crate) fn reconcile_nickname(&mut self, guild: Id, user: Id) {
		self.nickname_uncertain.remove(&(guild, user));
	}
	/// Mark the editor-consumed unconfirmed result as handled, so later resets do not
	/// resurrect its error. The per-member block in `nickname_uncertain` is separate and
	/// stays until a fresh read for that member.
	pub fn consume_unconfirmed_nickname(&mut self) {
		self.unconfirmed_nickname = false;
		self.cancelled_nickname = false;
	}
	/// Leave a failed, unconfirmed nickname result behind after the settings data is cleared.
	pub(crate) fn preserve_cancelled_nickname(&mut self) {
		if self.cancelled_nickname || self.unconfirmed_nickname {
			self.error = Some("Could not confirm the nickname change; reload and check");
			self.needs_refresh = true;
		}
	}
}
impl State {
	/// Record an unconfirmed nickname write on `State`: only author lookups issued from
	/// now on may reconcile it, and any already in flight for this guild are retired
	/// (their results may predate the save; the next visibility pass reissues them).
	pub(crate) fn mark_nickname_uncertain(&mut self, guild: Id, user: Id) -> bool {
		self.nickname_reconcile_after = self.member_search_nonce;
		for view in &mut self.member_search {
			if view
				.request
				.as_ref()
				.is_some_and(|request| request.guild == guild && !view.finished)
			{
				view.request = None;
			}
		}
		self.server_admin.mark_nickname_uncertain(guild, user)
	}
	/// The pending nickname target, if the in-flight admin request is one.
	pub(crate) fn pending_nickname_target(&self) -> Option<(Id, Id)> {
		if self.server_admin.pending
			&& let Some(guild) = self.server_admin.guild
			&& let Some(Action::SetNickname { user, .. }) = &self.server_admin.action
		{
			return Some((guild, *user));
		}
		None
	}
	pub fn can_moderate_voice(
		&self,
		guild: Id,
		channel: Id,
		user: Id,
		change: VoiceChange,
	) -> bool {
		if !self.user.as_ref().is_some_and(|own| own.id != user)
			|| !self.voice.roster.iter().any(|entry| {
				entry.guild == guild && entry.channel == channel && entry.participant.user == user
			})
			|| !self
				.channel(channel)
				.is_some_and(|source| source.guild == Some(guild) && source.is_guild_voice())
			|| !self.can_view(channel)
		{
			return false;
		}
		let permission = match change {
			VoiceChange::Mute(_) => p::MUTE_MEMBERS,
			VoiceChange::Move(_) => p::MOVE_MEMBERS,
		};
		self.permission(channel, permission) == Some(true)
			&& match change {
				VoiceChange::Move(Some(to)) => {
					to != channel
						&& self.channel(to).is_some_and(|target| {
							target.guild == Some(guild) && target.is_guild_voice()
						})
						&& self.can_view(to)
						&& self.permission(to, p::CONNECT) == Some(true)
				}
				_ => true,
			}
	}

	pub(crate) fn can_retain_channel_integrations(&self, guild: Id) -> bool {
		let scope = match &self.server_admin.action {
			Some(Action::Integrations(action)) => action.scope(),
			_ => self
				.server_admin
				.integrations
				.as_ref()
				.and_then(|page| page.channel),
		};
		scope.is_some_and(|channel| self.can_manage_webhook_channel(guild, channel))
	}
	pub fn can_open_invite_settings(&self, guild: Id) -> bool {
		self.can_manage_guild(guild)
	}
	pub fn can_revoke_guild_invite(&self, guild: Id, code: &str) -> bool {
		self.can_open_invite_settings(guild)
			&& self.server_admin.guild == Some(guild)
			&& model::server_invites::valid_code(code)
			&& self.server_admin.invites.as_ref().is_some_and(|page| {
				page.guild == guild && page.items.iter().any(|invite| invite.code == code)
			})
	}
	pub fn can_pause_guild_invites(&self, guild: Id) -> bool {
		self.can_open_invite_settings(guild)
			&& self.server_admin.guild == Some(guild)
			&& self
				.server_admin
				.invites
				.as_ref()
				.is_some_and(|page| page.guild == guild)
	}
	fn invite_action_allowed(&self, guild: Id, action: &model::server_invites::Action) -> bool {
		match action {
			model::server_invites::Action::Load => self.can_open_invite_settings(guild),
			model::server_invites::Action::Revoke { code } => {
				self.can_revoke_guild_invite(guild, code)
			}
			model::server_invites::Action::SetPaused { .. } => self.can_pause_guild_invites(guild),
		}
	}
	pub fn guild_permission(&self, guild: Id, bits: u128) -> bool {
		let Some(user) = &self.user else {
			return false;
		};
		let Some(metadata) = self.permissions.guilds.get(&guild) else {
			return false;
		};
		self.guild(guild).is_some()
			&& self
				.permissions
				.effective(guild, metadata, user.id, Some(&[]), Self::permission_time())
				.is_some_and(|value| value & bits == bits)
	}
	pub fn can_open_ban_settings(&self, guild: Id) -> bool {
		self.guild_permission(guild, p::BAN_MEMBERS)
	}
	/// A custom sound is yours to change if you uploaded it, or with the manage permission.
	pub fn can_edit_guild_sound(&self, guild: Id, id: Id) -> bool {
		self.server_admin.guild == Some(guild)
			&& self
				.server_admin
				.tools
				.sounds
				.as_ref()
				.and_then(|sounds| sounds.iter().find(|sound| sound.id == id))
				.is_some_and(|sound| {
					self.guild_permission(guild, p::MANAGE_GUILD_EXPRESSIONS)
						|| (self.guild_permission(guild, p::CREATE_GUILD_EXPRESSIONS)
							&& sound
								.uploader
								.as_ref()
								.zip(self.user.as_ref())
								.is_some_and(|(uploader, user)| uploader.id == user.id))
				})
	}
	/// Whether the page an answer belongs to is still open to this account.
	fn server_tool_page_allowed(&self, guild: Id, action: &model::server_tools::Action) -> bool {
		if action.sound() {
			self.can_open_emoji_settings(guild)
		} else if action.ban() {
			self.can_open_ban_settings(guild)
		} else {
			self.can_manage_guild(guild)
		}
	}
	fn server_tool_allowed(&self, guild: Id, action: &model::server_tools::Action) -> bool {
		use model::server_tools::Action as Tool;
		self.server_tool_page_allowed(guild, action)
			&& match action {
				Tool::CreateSound { .. } => {
					self.guild_permission(guild, p::CREATE_GUILD_EXPRESSIONS)
				}
				Tool::EditSound { id, .. } | Tool::DeleteSound(id) => {
					self.can_edit_guild_sound(guild, *id)
				}
				// Discord rejects a timeout action from someone who may not time members out.
				Tool::SaveRule(rule) => {
					rule.timeout.is_none() || self.guild_permission(guild, p::MODERATE_MEMBERS)
				}
				Tool::SetModeratorMfa(_) => self.owns_guild(guild),
				_ => true,
			}
	}
	pub fn can_open_emoji_settings(&self, guild: Id) -> bool {
		self.guild_permission(guild, p::MANAGE_GUILD_EXPRESSIONS)
			|| self.guild_permission(guild, p::CREATE_GUILD_EXPRESSIONS)
	}
	pub fn can_create_guild_emoji(&self, guild: Id) -> bool {
		self.guild_permission(guild, p::CREATE_GUILD_EXPRESSIONS)
	}
	pub fn can_edit_guild_emoji(&self, guild: Id, id: Id) -> bool {
		if self.server_admin.guild != Some(guild) {
			return false;
		}
		let Some(row) = self
			.server_admin
			.emojis
			.as_ref()
			.and_then(|page| page.items.iter().find(|row| row.emoji.id == id))
		else {
			return false;
		};
		!row.emoji.managed
			&& (self.guild_permission(guild, p::MANAGE_GUILD_EXPRESSIONS)
				|| (self.can_create_guild_emoji(guild)
					&& row
						.uploader
						.as_ref()
						.zip(self.user.as_ref())
						.is_some_and(|(uploader, user)| uploader.id == user.id)))
	}
	pub fn can_open_sticker_settings(&self, guild: Id) -> bool {
		self.guild_permission(guild, p::MANAGE_GUILD_EXPRESSIONS)
			|| self.guild_permission(guild, p::CREATE_GUILD_EXPRESSIONS)
	}
	pub fn can_create_guild_sticker(&self, guild: Id) -> bool {
		self.guild_permission(guild, p::CREATE_GUILD_EXPRESSIONS)
	}
	pub fn can_edit_guild_sticker(&self, guild: Id, id: Id) -> bool {
		if self.server_admin.guild != Some(guild) {
			return false;
		}
		let Some(row) = self
			.server_admin
			.stickers
			.as_ref()
			.and_then(|page| page.items.iter().find(|row| row.sticker.id == id))
		else {
			return false;
		};
		self.guild_permission(guild, p::MANAGE_GUILD_EXPRESSIONS)
			|| (self.can_create_guild_sticker(guild)
				&& row
					.uploader
					.as_ref()
					.zip(self.user.as_ref())
					.is_some_and(|(uploader, user)| uploader.id == user.id))
	}
	pub fn can_open_member_settings(&self, guild: Id) -> bool {
		self.can_manage_guild(guild)
	}
	fn admin_member(&self, guild: Id, user: Id) -> Option<&model::server_admin::Member> {
		(self.server_admin.guild == Some(guild)).then_some(())?;
		self.server_admin
			.members
			.as_ref()?
			.items
			.iter()
			.find(|member| member.user.id == user)
	}
	fn above_admin_member(&self, guild: Id, user: Id) -> bool {
		self.admin_member(guild, user)
			.is_some_and(|member| self.outranks_member(guild, user, &member.roles))
	}
	/// You own the server, or your highest role outranks the member's (`roles` are theirs).
	fn outranks_member(&self, guild: Id, user: Id, roles: &[Id]) -> bool {
		let Some(actor) = self.user.as_ref().map(|user| user.id) else {
			return false;
		};
		let Some(metadata) = self.permissions.guilds.get(&guild) else {
			return false;
		};
		let Some(owner) = metadata.owner else {
			return false;
		};
		if user == actor || user == owner {
			return false;
		}
		if actor == owner {
			return true;
		}
		let Some(server_roles) = metadata.roles.as_ref() else {
			return false;
		};
		let Some(own) = metadata.member.as_ref() else {
			return false;
		};
		let highest = |ids: &[Id]| -> Option<&p::Role> {
			let everyone = server_roles.iter().find(|role| role.id == guild)?;
			let mut highest = everyone;
			for id in ids {
				let role = server_roles.iter().find(|role| role.id == *id)?;
				if role.cmp_hierarchy(highest).is_gt() {
					highest = role;
				}
			}
			Some(highest)
		};
		highest(&own.roles)
			.zip(highest(roles))
			.is_some_and(|(own, target)| own.cmp_hierarchy(target).is_gt())
	}
	/// You own the server, or one of your roles sits above `role`.
	fn role_below_own(&self, guild: Id, role: Id) -> bool {
		let Some(metadata) = self.permissions.guilds.get(&guild) else {
			return false;
		};
		let Some(current_role) = metadata
			.roles
			.as_ref()
			.and_then(|roles| roles.iter().find(|current| current.id == role))
		else {
			return false;
		};
		if self
			.user
			.as_ref()
			.is_some_and(|user| metadata.owner == Some(user.id))
		{
			return true;
		}
		let Some(own) = metadata.member.as_ref() else {
			return false;
		};
		metadata.roles.as_ref().is_some_and(|roles| {
			roles
				.iter()
				.filter(|role| own.roles.contains(&role.id))
				.any(|role| role.cmp_hierarchy(current_role).is_gt())
		})
	}
	/// Your own assignments, or a member row in the selected channel's live list or search.
	fn live_member_role_ids(&self, guild: Id, user: Id) -> Option<&[Id]> {
		if self.user.as_ref().is_some_and(|own| own.id == user) {
			return self
				.permissions
				.guilds
				.get(&guild)?
				.member
				.as_ref()
				.map(|own| own.roles.as_slice());
		}
		self.live_member_roles(guild, self.selected?, user)
			.or_else(|| self.voice_member_roles(guild, user))
	}
	/// Roles of a voice participant whose member row is loaded in the roster.
	fn voice_member_roles(&self, guild: Id, user: Id) -> Option<&[Id]> {
		self.voice
			.roster
			.iter()
			.find(|entry| entry.guild == guild && entry.participant.user == user)
			.and_then(|entry| entry.member.as_ref())
			.map(|member| member.roles.as_slice())
	}
	/// Roles you may toggle on a live member, highest first, paired with whether they hold it.
	pub fn member_menu_roles(&self, guild: Id, user: Id) -> Vec<(&p::Role, bool)> {
		let own = self.user.as_ref().is_some_and(|actor| actor.id == user);
		let Some(assigned) = self.live_member_role_ids(guild, user) else {
			return Vec::new();
		};
		if !self.guild_permission(guild, p::MANAGE_ROLES)
			|| (!own && !self.outranks_member(guild, user, assigned))
		{
			return Vec::new();
		}
		let mut roles: Vec<_> = self
			.guild_roles(guild)
			.unwrap_or_default()
			.iter()
			.filter(|role| role.id != guild && !role.managed && self.role_below_own(guild, role.id))
			.map(|role| (role, assigned.contains(&role.id)))
			.collect();
		roles.sort_by(|(a, _), (b, _)| b.cmp_hierarchy(a));
		roles
	}
	/// A member's roles from the settings member page, else the open channel's live rows.
	fn loaded_member_roles(&self, guild: Id, user: Id) -> Option<&[Id]> {
		self.admin_member(guild, user)
			.map(|member| member.roles.as_slice())
			.or_else(|| self.live_member_role_ids(guild, user))
	}
	/// Kick, ban and timeout need the permission and a loaded member you outrank. A member
	/// whose roles are not loaded is refused, since their rank is unknown here.
	fn can_moderate_member(&self, guild: Id, user: Id, permission: u128) -> bool {
		self.guild_permission(guild, permission)
			&& self
				.loaded_member_roles(guild, user)
				.is_some_and(|roles| self.outranks_member(guild, user, roles))
	}
	pub fn can_kick_guild_member(&self, guild: Id, user: Id) -> bool {
		self.can_moderate_member(guild, user, p::KICK_MEMBERS)
	}
	/// Holds Kick, Ban, Moderate Members or Manage Nicknames. Context-menu moderation uses the
	/// administration state with these alone, so access cleanup must not treat it as settings-only.
	pub(crate) fn can_moderate_guild(&self, guild: Id) -> bool {
		[
			p::KICK_MEMBERS,
			p::BAN_MEMBERS,
			p::MODERATE_MEMBERS,
			p::MANAGE_NICKNAMES,
		]
		.into_iter()
		.any(|permission| self.guild_permission(guild, permission))
	}
	/// Discord does not time out administrators, whatever their rank.
	fn can_timeout_guild_member(&self, guild: Id, user: Id) -> bool {
		self.can_moderate_member(guild, user, p::MODERATE_MEMBERS)
			&& !self.loaded_member_roles(guild, user).is_some_and(|roles| {
				self.guild_roles(guild)
					.unwrap_or_default()
					.iter()
					.any(|role| {
						(role.id == guild || roles.contains(&role.id))
							&& role.bits & p::ADMINISTRATOR != 0
					})
			})
	}
	pub fn can_edit_guild_nickname(&self, guild: Id, user: Id) -> bool {
		if self.user.as_ref().is_some_and(|own| own.id == user) {
			self.guild_permission(guild, p::CHANGE_NICKNAME)
		} else {
			// Roster members count too, so the member context menu works without Server Settings.
			self.guild_permission(guild, p::MANAGE_NICKNAMES)
				&& self
					.loaded_member_roles(guild, user)
					.is_some_and(|roles| self.outranks_member(guild, user, roles))
		}
	}
	pub fn can_edit_member_role(&self, guild: Id, user: Id, role: Id) -> bool {
		if self.admin_member(guild, user).is_none() {
			// Context menus act on live member rows without the settings member page.
			return self
				.member_menu_roles(guild, user)
				.iter()
				.any(|(row, _)| row.id == role);
		}
		let own = self.user.as_ref().is_some_and(|actor| actor.id == user);
		if !self.guild_permission(guild, p::MANAGE_ROLES)
			|| (!own && !self.above_admin_member(guild, user))
			|| role == guild
		{
			return false;
		}
		let Some(row) = self
			.server_admin
			.members
			.as_ref()
			.and_then(|page| page.roles.iter().find(|row| row.role.id == role))
		else {
			return false;
		};
		!row.managed && self.role_below_own(guild, role)
	}
	pub fn can_prune_guild(&self, guild: Id) -> bool {
		if self.server_admin.guild != Some(guild) {
			return false;
		}
		let Some(page) = &self.server_admin.members else {
			return false;
		};
		if page
			.features
			.iter()
			.any(|feature| feature == "PRUNE_REQUIRES_ADMIN")
		{
			self.guild_permission(guild, p::ADMINISTRATOR)
		} else {
			self.guild_permission(guild, p::MANAGE_GUILD | p::KICK_MEMBERS)
		}
	}
	pub fn can_show_members_in_channel_list(&self, guild: Id) -> bool {
		self.can_manage_guild(guild)
			&& self.server_admin.guild == Some(guild)
			&& self
				.server_admin
				.members
				.as_ref()
				.is_some_and(|page| page.show_in_channel_list.is_some())
	}
	/// Discord lists the Members page above the channels of community servers, and of others
	/// that turned it on, for people who manage the server.
	pub fn lists_members_page(&self, guild: Id) -> bool {
		self.can_open_member_settings(guild)
			&& self
				.onboarding
				.gates
				.get(&guild)
				.is_some_and(|gate| gate.features.community || gate.features.members)
	}
	/// Bans one member, or several in one request.
	pub fn can_ban_guild_member(&self, guild: Id, user: Id) -> bool {
		self.can_moderate_member(guild, user, p::BAN_MEMBERS)
	}
	pub fn server_admin_action_allowed(&self, guild: Id, action: &Action) -> bool {
		if !action.valid() {
			return false;
		}
		match action {
			Action::Voice {
				user,
				channel,
				change,
			} => self.can_moderate_voice(guild, *channel, *user, *change),
			Action::AuditLog(query) => self.audit_log_action_allowed(guild, query),
			Action::Roles(action) => self.role_action_allowed(guild, action),
			Action::Invites(action) => self.invite_action_allowed(guild, action),
			Action::Integrations(action) => self.integration_action_allowed(guild, action),
			Action::Tools(action) => self.server_tool_allowed(guild, action),
			Action::LoadEmojis => self.can_open_emoji_settings(guild),
			Action::CreateEmoji { .. } => self.can_create_guild_emoji(guild),
			Action::RenameEmoji { id, .. } | Action::DeleteEmoji { id } => {
				self.can_edit_guild_emoji(guild, *id)
			}
			Action::LoadStickers => self.can_open_sticker_settings(guild),
			Action::CreateSticker { .. } => self.can_create_guild_sticker(guild),
			Action::EditSticker { id, .. } | Action::DeleteSticker { id } => {
				self.can_edit_guild_sticker(guild, *id)
			}
			Action::LoadMembers(_) => self.can_open_member_settings(guild),
			Action::SetRole { user, role, .. } => self.can_edit_member_role(guild, *user, *role),
			Action::SetNickname { user, .. } => {
				// An earlier unconfirmed write to this member blocks a blind repeat until a
				// fresh member read reconciles it (handled in `apply_server_admin` and
				// `searched_members`).
				self.can_edit_guild_nickname(guild, *user)
					&& !self.server_admin.nickname_write_blocked(guild, *user)
			}
			Action::Kick { user } => self.can_kick_guild_member(guild, *user),
			Action::Ban { user, .. } => self.can_ban_guild_member(guild, *user),
			Action::BanMany { users, .. } => {
				self.can_open_member_settings(guild)
					&& users
						.iter()
						.all(|user| self.can_ban_guild_member(guild, *user))
			}
			Action::Timeout { user, .. } => self.can_timeout_guild_member(guild, *user),
			Action::Prune { days, execute } => {
				self.can_prune_guild(guild)
					&& (!execute
						|| (self.server_admin.prune_days == Some(*days)
							&& self.server_admin.pruned.is_some()))
			}
			Action::ShowMembers { .. } => self.can_show_members_in_channel_list(guild),
		}
	}
	pub fn request_server_admin(&mut self, guild: Id, mut action: Action) -> Option<Command> {
		match &mut action {
			Action::Roles(action) => action.normalize(),
			Action::Invites(action) => action.normalize(),
			Action::Integrations(action) => action.normalize(),
			Action::LoadMembers(query) => {
				query.search.shrink_to_fit();
				query.roles.shrink_to_fit();
			}
			Action::SetNickname { nick, .. } => nick.shrink_to_fit(),
			Action::CreateEmoji { name, image } => {
				name.shrink_to_fit();
				image.shrink_to_fit();
			}
			Action::RenameEmoji { name, .. } => name.shrink_to_fit(),
			Action::CreateSticker {
				name,
				description,
				tags,
				filename,
				content_type,
				file,
			} => {
				name.shrink_to_fit();
				description.shrink_to_fit();
				tags.shrink_to_fit();
				filename.shrink_to_fit();
				content_type.shrink_to_fit();
				file.shrink_to_fit();
			}
			Action::EditSticker {
				name,
				description,
				tags,
				..
			} => {
				name.shrink_to_fit();
				description.shrink_to_fit();
				tags.shrink_to_fit();
			}
			_ => {}
		}
		if self.server_admin.pending
			|| self.server_settings.saving
			|| (self.server_admin.needs_refresh
				&& action.write()
				&& !matches!(action, Action::Voice { .. }))
			|| !self.server_admin_action_allowed(guild, &action)
			|| (!self.demo && (self.auth != AuthState::Authenticated || !self.gateway_connected))
		{
			return None;
		}
		if self.server_admin.guild != Some(guild) {
			self.server_admin.reset();
		}
		// A new request supersedes any earlier cancellation: its own result will be reported.
		self.server_admin.cancelled_nickname = false;
		self.server_admin.unconfirmed_nickname = false;
		if let Action::AuditLog(query) = &action {
			if query.before.is_none() {
				self.server_admin.audit_log = None;
				self.server_admin.audit_limit_reached = false;
			}
			self.server_admin.audit_query = Some(query.clone());
		}
		if let Action::LoadMembers(query) = &action {
			self.server_admin.query = query.clone();
			self.server_admin.member_role_filter = None;
		} else if let Action::Roles(model::server_roles::Action::Members { role, query }) = &action
		{
			self.server_admin.query = query.clone();
			self.server_admin.member_role_filter = *role;
		}
		self.server_admin.webhook_url = None;
		self.server_admin.guild = Some(guild);
		self.server_admin.sequence = self.server_admin.sequence.wrapping_add(1);
		self.server_admin.pending = true;
		self.server_admin.requested_permission_revision = self.server_admin.permission_revision;
		self.server_admin.saving = action.write();
		self.server_admin.error = None;
		let mut retained = action.clone();
		if let Action::CreateEmoji { image, .. } = &mut retained {
			*image = String::new();
		} else if let Action::CreateSticker { file, .. } = &mut retained {
			file.clear();
			file.shrink_to_fit();
		} else if let Action::Roles(
			model::server_roles::Action::Create(edit)
			| model::server_roles::Action::Edit { edit, .. },
		) = &mut retained
		{
			edit.icon = model::Patch::Absent;
		} else if let Action::Tools(action) = &mut retained {
			action.drop_payload();
		}
		self.server_admin.action = Some(retained);
		Some(Command::ServerAdmin {
			guild,
			request: self.server_admin.sequence,
			action: Box::new(action),
		})
	}
	pub fn server_admin_command_allowed(&self, guild: Id, request: u64, action: &Action) -> bool {
		self.server_admin.guild == Some(guild)
			&& self.server_admin.sequence == request
			&& self.server_admin.pending
			&& self.server_admin_action_allowed(guild, action)
	}
	/// Consume a ready URL only while the same permission-scoped settings remain open.
	pub fn take_webhook_url(
		&mut self,
		guild: Id,
		scope: Option<Id>,
	) -> Option<model::server_integrations::WebhookUrl> {
		let url = self.server_admin.webhook_url.take()?;
		let action = model::server_integrations::Action::CopyWebhookUrl {
			scope,
			webhook: url.webhook,
			channel: url.channel,
		};
		(url.guild == guild
			&& (self.demo || (self.auth == AuthState::Authenticated && self.gateway_connected))
			&& self.integration_action_allowed(guild, &action))
		.then_some(url)
	}
	/// Fence an in-flight copy without discarding the integration metadata.
	pub fn clear_webhook_url(&mut self) {
		self.server_admin.webhook_url = None;
		if matches!(
			self.server_admin.action,
			Some(Action::Integrations(
				model::server_integrations::Action::CopyWebhookUrl { .. }
			))
		) {
			self.server_admin.action = None;
			self.server_admin.pending = false;
			self.server_admin.sequence = self.server_admin.sequence.wrapping_add(1);
		}
	}
	pub fn close_server_admin(&mut self) {
		if !self.server_admin.saving {
			self.server_admin.reset();
		}
	}
	pub(crate) fn cancel_server_admin(&mut self) {
		self.server_admin.webhook_url = None;
		if self.server_admin.pending {
			self.server_admin.needs_refresh |= self.server_admin.saving;
			self.server_admin.error = Some(if self.server_admin.saving {
				"Outcome unknown; reload before retrying"
			} else {
				"Server administration disconnected; reload to continue"
			});
			if self.server_admin.saving
				&& matches!(self.server_admin.action, Some(Action::SetNickname { .. }))
			{
				self.server_admin.cancelled_nickname = true;
				if let (Some(guild), Some(Action::SetNickname { user, .. })) =
					(self.server_admin.guild, &self.server_admin.action)
				{
					self.mark_nickname_uncertain(guild, *user);
				}
			}
			self.server_admin.pending = false;
			self.server_admin.saving = false;
			self.server_admin.action = None;
			self.server_admin.sequence = self.server_admin.sequence.wrapping_add(1);
		}
	}
	pub(crate) fn apply_server_admin(&mut self, event: Event) -> Result<(), &'static str> {
		if self.server_admin.guild != Some(event.guild)
			|| self.server_admin.sequence != event.request
			|| !self.server_admin.pending
		{
			return Ok(());
		}
		let action = self.server_admin.action.take();
		self.server_admin.pending = false;
		self.server_admin.saving = false;
		if action.as_ref().is_none_or(|action| {
			if matches!(action, Action::Voice { .. }) {
				self.guild(event.guild).is_none()
			} else if matches!(action, Action::AuditLog(_)) {
				!self.can_open_audit_log_settings(event.guild)
			} else if let Action::Integrations(action) = action {
				!self.integration_action_allowed(event.guild, action)
			} else if let Action::Tools(action) = action {
				!self.server_tool_page_allowed(event.guild, action)
			} else if matches!(action, Action::Invites(_)) {
				!self.can_open_invite_settings(event.guild)
			} else if matches!(action, Action::Roles(_)) {
				!self.can_open_role_settings(event.guild)
					|| matches!(
						action,
						Action::Roles(model::server_roles::Action::Members { .. })
					) && !self.can_open_member_settings(event.guild)
			} else if action.emoji() {
				!self.can_open_emoji_settings(event.guild)
			} else if action.sticker() {
				!match action {
					Action::LoadStickers => self.can_open_sticker_settings(event.guild),
					Action::CreateSticker { .. } => self.can_create_guild_sticker(event.guild),
					Action::EditSticker { id, .. } | Action::DeleteSticker { id } => {
						self.can_edit_guild_sticker(event.guild, *id)
					}
					_ => false,
				}
			} else if matches!(action, Action::SetNickname { .. }) {
				// Checked below: resetting here would show the editor a result with no error.
				false
			} else if let Some(permission) = moderation_permission(action) {
				!self.guild_permission(event.guild, permission)
			} else {
				!self.can_open_member_settings(event.guild)
			}
		}) {
			self.server_admin.reset();
			return Ok(());
		}
		// A session-ending failure takes precedence over the nickname revalidation below,
		// which would otherwise mask an expired or restricted session as a routine failure.
		let nickname_target = match &action {
			Some(Action::SetNickname { user, .. }) => Some(*user),
			_ => None,
		};
		let can_confirm_nickname =
			nickname_target.is_some_and(|user| self.can_edit_guild_nickname(event.guild, user));
		let nickname_unconfirmed = nickname_target.is_some()
			&& !can_confirm_nickname
			&& !matches!(event.result, Err(failure) if failure.ends_session());
		if nickname_unconfirmed {
			// The request was sent and may have applied, so never report it as done: the member
			// may have left the list, or the permissions or roles may have changed meanwhile.
			if let Some(user) = nickname_target {
				self.mark_nickname_uncertain(event.guild, user);
				self.server_admin.unconfirmed_nickname = true;
			}
			self.server_admin.error =
				Some("Could not confirm the nickname change; reload and check");
			self.server_admin.needs_refresh = true;
			return Ok(());
		}
		let result = match event.result {
			Ok(result) if result.valid() => result,
			Ok(_) => {
				self.server_admin.error =
					Some("Server administration response exceeded safe bounds");
				self.server_admin.needs_refresh = true;
				return Ok(());
			}
			Err(failure) => {
				if matches!(action, Some(Action::Voice { .. })) {
					self.status = failure.label();
				}
				if matches!(action, Some(Action::AuditLog(_))) && failure == Failure::Forbidden {
					self.server_admin.revoke_audit_access();
				}
				self.server_admin.error = Some(failure.label());
				self.server_admin.needs_refresh |=
					action.as_ref().is_some_and(Action::write) && failure == Failure::Ambiguous;
				if failure.ends_session() {
					self.fail(failure);
				}
				return Ok(());
			}
		};
		if matches!(action, Some(Action::AuditLog(_)))
			&& self.server_admin.requested_permission_revision
				!= self.server_admin.permission_revision
		{
			self.server_admin.audit_log = None;
			self.server_admin.error = Some("Server permissions changed; reload the audit log");
			return Ok(());
		}
		if matches!(action, Some(Action::Integrations(_)))
			&& self.server_admin.requested_permission_revision
				!= self.server_admin.permission_revision
		{
			self.server_admin.integrations = None;
			self.server_admin.error =
				Some("Server permissions changed; reload integrations to continue");
			self.server_admin.needs_refresh = true;
			return Ok(());
		}
		if matches!(action, Some(Action::Roles(_)))
			&& self.server_admin.requested_permission_revision
				!= self.server_admin.permission_revision
			&& !matches!(&result, Outcome::Roles(model::server_roles::Result::Catalog { catalog, .. }) if self.roles_catalog_matches_permissions(catalog, matches!(action, Some(Action::Roles(model::server_roles::Action::Move { .. })))))
		{
			self.server_admin.error =
				Some("Server roles or permissions changed; reload before continuing");
			self.server_admin.needs_refresh = true;
			return Ok(());
		}
		let expected = matches!(
			(&action, &result),
			(
				Some(
					Action::LoadEmojis
						| Action::CreateEmoji { .. }
						| Action::RenameEmoji { .. }
						| Action::DeleteEmoji { .. }
				),
				Outcome::Emojis(_)
			) | (Some(Action::LoadMembers(_)), Outcome::Members(_))
				| (Some(Action::Prune { .. }), Outcome::Pruned(_))
				| (Some(Action::ShowMembers { .. }), Outcome::ChannelList(_))
		) || match (&action, &result) {
			(Some(Action::Voice { user, .. }), Outcome::VoiceUpdated(id)) => user == id,
			(
				Some(Action::Integrations(model::server_integrations::Action::CopyWebhookUrl {
					webhook,
					channel,
					..
				})),
				Outcome::WebhookUrl(url),
			) => url.guild == event.guild && url.webhook == *webhook && url.channel == *channel,
			(Some(Action::Tools(action)), Outcome::Tools(result)) => result.answers(action),
			(Some(Action::AuditLog(query)), Outcome::AuditLog(page)) => {
				page.guild == event.guild && page.matches_query(query)
			}
			(Some(Action::Integrations(action)), Outcome::Integrations(snapshot)) => {
				snapshot.guild == event.guild
					&& crate::server_integrations::expected(action, snapshot)
			}
			(Some(Action::Invites(action)), Outcome::Invites(snapshot)) => {
				snapshot.guild == event.guild
					&& match action {
						model::server_invites::Action::Load => true,
						model::server_invites::Action::Revoke { code } => {
							snapshot.items.iter().all(|invite| invite.code != *code)
						}
						model::server_invites::Action::SetPaused { paused } => {
							snapshot.paused() == *paused
						}
					}
			}
			(Some(Action::Roles(action)), Outcome::Roles(result)) => match (action, result) {
				(
					model::server_roles::Action::Members { role, .. },
					model::server_roles::Result::Members {
						role: returned,
						page,
					},
				) => {
					role == returned
						&& role.is_none_or(|role| {
							role == event.guild
								|| page.items.iter().all(|member| member.roles.contains(&role))
						})
				}
				(
					model::server_roles::Action::Load
					| model::server_roles::Action::Create(_)
					| model::server_roles::Action::Edit { .. }
					| model::server_roles::Action::Delete(_)
					| model::server_roles::Action::Move { .. },
					model::server_roles::Result::Catalog { catalog, .. },
				) => catalog.guild == event.guild,
				_ => false,
			},
			(
				Some(
					Action::SetRole { user, .. }
					| Action::SetNickname { user, .. }
					| Action::Timeout { user, .. },
				),
				Outcome::Member(member),
			) => *user == member.user.id,
			(Some(Action::Kick { user } | Action::Ban { user, .. }), Outcome::Kicked(id)) => {
				user == id
			}
			(Some(Action::BanMany { users, .. }), Outcome::Banned { users: banned, .. }) => {
				banned.iter().all(|user| users.contains(user))
			}
			(Some(action), Outcome::Stickers(page)) if action.sticker() => {
				page.items
					.iter()
					.all(|row| row.sticker.guild_id == Some(event.guild))
					&& match action {
						Action::LoadStickers => true,
						Action::CreateSticker {
							name,
							description,
							tags,
							..
						} => page.items.iter().any(|row| {
							row.sticker.name == *name
								&& row.sticker.description == *description
								&& row.sticker.tags == *tags
						}),
						Action::EditSticker {
							id,
							name,
							description,
							tags,
						} => page.items.iter().any(|row| {
							row.sticker.id == *id
								&& row.sticker.name == *name
								&& row.sticker.description == *description
								&& row.sticker.tags == *tags
						}),
						Action::DeleteSticker { id } => {
							page.items.iter().all(|row| row.sticker.id != *id)
						}
						_ => false,
					}
			}
			_ => false,
		};
		if !expected {
			self.server_admin.error =
				Some("Unexpected server administration response; reload to continue");
			self.server_admin.needs_refresh = true;
			return Ok(());
		}
		match result {
			Outcome::WebhookUrl(url) => self.server_admin.webhook_url = Some(url),
			Outcome::AuditLog(page) => self.apply_audit_log(page),
			Outcome::Integrations(snapshot) => {
				if let Some(Action::Integrations(action)) = &action {
					self.apply_integrations(snapshot, action);
				}
			}
			Outcome::Invites(snapshot) => self.server_admin.invites = Some(snapshot),
			Outcome::Tools(result) => {
				if let model::server_tools::Result::ModeratorMfa(required) = result
					&& let Some(settings) = &mut self.server_settings.snapshot
					&& settings.guild == event.guild
				{
					settings.moderator_mfa = required;
					self.server_settings.revision = self.server_settings.revision.wrapping_add(1);
				}
				self.server_admin.tools.accept(result);
			}
			Outcome::Roles(result) => match result {
				model::server_roles::Result::Catalog { catalog, selected } => {
					self.apply_roles_catalog(catalog, selected)
				}
				model::server_roles::Result::Members { role, page } => {
					self.server_admin.member_role_filter = role;
					self.server_admin.members = Some(page);
				}
			},
			Outcome::Emojis(page) => {
				self.apply(crate::Envelope {
					generation: self.generation,
					event: crate::Event::GuildEmojis {
						guild: event.guild,
						emojis: page.items.iter().map(|row| row.emoji.clone()).collect(),
					},
				});
				self.server_admin.emojis = Some(page);
			}
			Outcome::Stickers(page) => {
				self.apply(crate::Envelope {
					generation: self.generation,
					event: crate::Event::GuildStickers {
						guild: event.guild,
						stickers: page.items.iter().map(|row| row.sticker.clone()).collect(),
					},
				});
				self.server_admin.stickers = Some(page);
			}
			Outcome::Members(page) => {
				// A freshly loaded page containing an uncertain member reconciles that write.
				for row in &page.items {
					self.server_admin
						.reconcile_nickname(event.guild, row.user.id);
				}
				self.set_members_page(event.guild, page.show_in_channel_list == Some(true));
				self.server_admin.members = Some(page);
			}
			Outcome::Member(mut member) => {
				self.server_admin
					.reconcile_nickname(event.guild, member.user.id);
				if let Some(Action::SetNickname { user, .. }) = &action
					&& member.user.id == *user
				{
					// Show the confirmed nickname wherever the member is already on screen, even
					// when Server Settings' member page is not loaded.
					let nick = member.nick.clone();
					self.refresh_own_server_member(*user, event.guild, nick.as_deref());
					self.invalidate_server_profile(*user, event.guild);
				}
				if matches!(action, Some(Action::SetRole { .. }))
					&& self
						.user
						.as_ref()
						.is_some_and(|own| own.id == member.user.id)
					&& self.server_admin.requested_permission_revision
						== self.server_admin.permission_revision
				{
					if self
						.update_permissions(crate::permissions::Event::Member {
							guild: event.guild,
							roles: model::Patch::Value(member.roles.clone()),
							timeout_until: model::Patch::Absent,
						})
						.is_err()
					{
						self.fail(crate::auth::Failure::Capacity);
						return Err("Permission metadata exceeds safe capacity");
					}
					self.permissions.clear_cache();
					self.invalidate_navigation();
				}
				if let Some(Action::SetRole { role, assigned, .. }) = &action {
					if let Some(row) =
						self.server_admin.roles.as_mut().and_then(|catalog| {
							catalog.items.iter_mut().find(|row| row.id == *role)
						}) {
						row.member_count = None;
					}
					if self.server_admin.member_role_filter == Some(*role)
						&& !assigned
						&& let Some(page) = &mut self.server_admin.members
					{
						let before = page.items.len();
						page.items.retain(|row| row.user.id != member.user.id);
						page.total = page
							.total
							.saturating_sub((before - page.items.len()) as u64);
					}
				}
				if let Some(row) = self.server_admin.members.as_mut().and_then(|page| {
					page.items
						.iter_mut()
						.find(|row| row.user.id == member.user.id)
				}) {
					member.join_source = row.join_source;
					member.invite_code.clone_from(&row.invite_code);
					*row = member;
				}
			}
			Outcome::VoiceUpdated(user) => {
				self.status = "Voice moderation request accepted";
				if self.demo
					&& let Some(Action::Voice {
						channel, change, ..
					}) = action.as_ref()
					&& let Some(entry) = self
						.voice
						.roster
						.iter()
						.find(|entry| {
							entry.guild == event.guild
								&& entry.channel == *channel
								&& entry.participant.user == user
						})
						.cloned()
				{
					let participant = entry.participant;
					let (suppressed, request_to_speak, video, streaming) = match change {
						VoiceChange::Move(Some(to)) if *to != *channel => {
							let stage = self.is_stage_channel(*to);
							(
								stage,
								false,
								participant.video && !stage,
								participant.streaming && !stage,
							)
						}
						VoiceChange::Move(None) => (false, false, false, false),
						_ => (
							participant.suppressed,
							participant.request_to_speak,
							participant.video,
							participant.streaming,
						),
					};
					self.apply_voice(crate::voice::Event::State {
						guild: Some(event.guild),
						user,
						channel: match change {
							VoiceChange::Move(to) => *to,
							_ => Some(*channel),
						},
						server_muted: match change {
							VoiceChange::Mute(muted) => *muted,
							_ => participant.server_muted,
						},
						server_deafened: participant.server_deafened,
						muted: participant.muted,
						deafened: participant.deafened,
						video,
						streaming,
						suppressed,
						request_to_speak,
						member: entry.member.map(Box::new),
						request: None,
						session: None,
						negotiation_revision: None,
					});
				}
			}
			Outcome::Kicked(user) => {
				if let Some(page) = &mut self.server_admin.members {
					page.items.retain(|row| row.user.id != user);
					page.total = page.total.saturating_sub(1);
				}
			}
			Outcome::Banned { users, failed } => {
				if let Some(page) = &mut self.server_admin.members {
					page.items.retain(|row| !users.contains(&row.user.id));
					page.total = page.total.saturating_sub(users.len() as u64);
				}
				if failed > 0 {
					self.server_admin.error = Some("server-members-ban-partial-error");
				}
			}
			Outcome::Pruned(count) => {
				self.server_admin.pruned = count;
				self.server_admin.prune_days = match &action {
					Some(Action::Prune {
						days,
						execute: false,
					}) => Some(*days),
					_ => None,
				};
			}
			Outcome::ChannelList(enabled) => {
				if let Some(page) = &mut self.server_admin.members {
					page.show_in_channel_list = Some(enabled);
				}
				self.set_members_page(event.guild, enabled);
			}
		}
		if matches!(
			action,
			Some(
				Action::LoadEmojis
					| Action::LoadStickers
					| Action::Invites(model::server_invites::Action::Load)
					| Action::Integrations(model::server_integrations::Action::Load { .. })
					| Action::LoadMembers(_)
					| Action::Roles(model::server_roles::Action::Load)
			)
		) {
			self.server_admin.needs_refresh = false;
		}
		self.server_admin.revision = self.server_admin.revision.wrapping_add(1);
		Ok(())
	}
}

/// The permission a member moderation needs. Context menus hold it without Manage Server,
/// so their results are not tied to the settings member page.
fn moderation_permission(action: &Action) -> Option<u128> {
	match action {
		Action::Kick { .. } => Some(p::KICK_MEMBERS),
		Action::Ban { .. } | Action::BanMany { .. } => Some(p::BAN_MEMBERS),
		Action::Timeout { .. } => Some(p::MODERATE_MEMBERS),
		_ => None,
	}
}

#[cfg(test)]
mod invite_tests {
	use super::*;
	use crate::{Envelope, Event as CoreEvent};
	use model::server_invites::{Action as InviteAction, Invite, Snapshot};
	fn page() -> Snapshot {
		Snapshot {
			guild: Id(2),
			items: vec![Invite {
				code: "synthetic_code".into(),
				inviter: None,
				channel: Some(Id(3)),
				channel_name: Some("chat".into()),
				uses: Some(0),
				max_uses: Some(0),
				max_age: Some(0),
				created_at: None,
				expires_at: None,
				temporary: Some(false),
				roles: None,
			}],
			features: vec!["FUTURE_FEATURE".into()],
		}
	}
	fn state() -> State {
		let mut state = State {
			auth: AuthState::Authenticated,
			gateway_connected: true,
			user: Some(model::User {
				username: None,
				primary_guild: None,
				cosmetics: None,
				id: Id(1),
				name: "Synthetic".into(),
				avatar: None,
				discriminator: 0,
				kind: Default::default(),
				webhook: false,
			}),
			guilds: vec![model::Guild {
				banner: None,
				default_message_notifications: None,
				stickers: None,
				id: Id(2),
				name: "Synthetic".into(),
				icon: None,
				premium_tier: None,
				premium_subscription_count: None,
				premium_progress_bar_enabled: None,
				emojis: None,
			}],
			..Default::default()
		};
		state.permissions.guilds.insert(
			Id(2),
			p::Guild {
				id: Id(2),
				owner: Some(Id(99)),
				member: Some(p::Member {
					roles: vec![],
					timeout_until: None,
				}),
				roles: Some(vec![p::Role {
					id: Id(2),
					name: "@everyone".into(),
					bits: p::MANAGE_GUILD | p::MANAGE_ROLES,
					color: 0,
					secondary_color: None,
					tertiary_color: None,
					position: 0,
					hoist: false,
					managed: false,
				}]),
			},
		);
		state.server_admin.guild = Some(Id(2));
		state.server_admin.invites = Some(page());
		state
	}
	fn deliver(state: &mut State, guild: Id, request: u64, result: Result<Outcome, Failure>) {
		state.apply(Envelope {
			generation: state.generation,
			event: CoreEvent::ServerAdmin(Event {
				guild,
				request,
				result,
			}),
		});
	}
	#[test]
	fn invites_stale_requests_and_permission_loss_do_not_restore_codes() {
		{
			let mut state = state();
			assert!(!state.can_revoke_guild_invite(Id(2), "unknown"));
			let Command::ServerAdmin { guild, request, .. } = state
				.request_server_admin(Id(2), Action::Invites(InviteAction::Load))
				.unwrap()
			else {
				panic!()
			};
			deliver(&mut state, guild, request + 1, Ok(Outcome::Invites(page())));
			assert!(state.server_admin.pending);
			state.close_server_admin();
			deliver(&mut state, guild, request, Ok(Outcome::Invites(page())));
			assert!(state.server_admin.invites.is_none());
			let Command::ServerAdmin { guild, request, .. } = state
				.request_server_admin(Id(2), Action::Invites(InviteAction::Load))
				.unwrap()
			else {
				panic!()
			};
			let mut role = state
				.permissions
				.guilds
				.get(&guild)
				.unwrap()
				.roles
				.as_ref()
				.unwrap()[0]
				.clone();
			role.bits = p::MANAGE_ROLES;
			state.apply(Envelope {
				generation: state.generation,
				event: CoreEvent::Permissions(crate::permissions::Event::Role { guild, role }),
			});
			assert!(!state.can_open_invite_settings(guild));
			deliver(&mut state, guild, request, Ok(Outcome::Invites(page())));
			assert!(state.server_admin.invites.is_none());
		}
		{
			let mut state = state();
			let revoke = Action::Invites(InviteAction::Revoke {
				code: "synthetic_code".into(),
			});
			let Command::ServerAdmin { guild, request, .. } =
				state.request_server_admin(Id(2), revoke.clone()).unwrap()
			else {
				panic!()
			};
			deliver(&mut state, guild, request, Err(Failure::Ambiguous));
			assert!(state.server_admin.needs_refresh);
			assert!(state.request_server_admin(guild, revoke.clone()).is_none());
			let Command::ServerAdmin { request, .. } = state
				.request_server_admin(guild, Action::Invites(InviteAction::Load))
				.unwrap()
			else {
				panic!()
			};
			deliver(&mut state, guild, request, Ok(Outcome::Invites(page())));
			assert!(!state.server_admin.needs_refresh);
			let Command::ServerAdmin { request, .. } =
				state.request_server_admin(guild, revoke).unwrap()
			else {
				panic!()
			};
			let mut empty = page();
			empty.items.clear();
			deliver(&mut state, guild, request, Ok(Outcome::Invites(empty)));
			assert!(
				state
					.server_admin
					.invites
					.as_ref()
					.unwrap()
					.items
					.is_empty()
			);
			let Command::ServerAdmin { request, .. } = state
				.request_server_admin(
					guild,
					Action::Invites(InviteAction::SetPaused { paused: true }),
				)
				.unwrap()
			else {
				panic!()
			};
			deliver(&mut state, guild, request, Ok(Outcome::Invites(page())));
			assert!(state.server_admin.needs_refresh);
			assert!(!state.server_admin.invites.as_ref().unwrap().paused());
		}
	}
}

#[cfg(test)]
mod sticker_tests {
	use super::*;

	pub(super) fn user(id: u64, name: &str) -> model::User {
		model::User {
			username: None,
			primary_guild: None,
			cosmetics: None,
			id: Id(id),
			name: name.into(),
			avatar: None,
			discriminator: 0,
			kind: Default::default(),
			webhook: false,
		}
	}
	fn row(id: u64, name: &str, uploader: u64) -> model::server_admin::Sticker {
		model::server_admin::Sticker {
			sticker: model::Sticker {
				id: Id(id),
				name: name.into(),
				description: "A friendly wave".into(),
				tags: "wave".into(),
				format_type: 1,
				guild_id: Some(Id(2)),
				pack_id: None,
				available: true,
			},
			uploader: Some(user(uploader, "Uploader")),
		}
	}
	pub(super) fn state(bits: u128) -> State {
		let mut state = State {
			auth: AuthState::Authenticated,
			gateway_connected: true,
			user: Some(user(1, "Synthetic")),
			guilds: vec![model::Guild {
				banner: None,
				default_message_notifications: None,
				id: Id(2),
				name: "Synthetic".into(),
				icon: None,
				premium_tier: None,
				premium_subscription_count: None,
				premium_progress_bar_enabled: None,
				emojis: None,
				stickers: None,
			}],
			..Default::default()
		};
		state.permissions.guilds.insert(
			Id(2),
			p::Guild {
				id: Id(2),
				owner: Some(Id(99)),
				member: Some(p::Member {
					roles: vec![],
					timeout_until: None,
				}),
				roles: Some(vec![p::Role {
					id: Id(2),
					name: "@everyone".into(),
					bits,
					color: 0,
					secondary_color: None,
					tertiary_color: None,
					position: 0,
					hoist: false,
					managed: false,
				}]),
			},
		);
		state.server_admin.guild = Some(Id(2));
		state.server_admin.stickers = Some(model::server_admin::Stickers {
			items: vec![row(4, "Wave", 1), row(5, "Other", 7)],
			limit: Some(5),
		});
		state
	}

	#[test]
	fn sticker_permissions_follow_creator_and_manager_rules() {
		{
			let mut state = state(p::CREATE_GUILD_EXPRESSIONS);
			assert!(state.can_open_sticker_settings(Id(2)));
			assert!(state.can_create_guild_sticker(Id(2)));
			assert!(state.can_edit_guild_sticker(Id(2), Id(4)));
			assert!(!state.can_edit_guild_sticker(Id(2), Id(5)));

			state
				.permissions
				.guilds
				.get_mut(&Id(2))
				.unwrap()
				.roles
				.as_mut()
				.unwrap()[0]
				.bits = p::MANAGE_GUILD_EXPRESSIONS;
			state.permissions.clear_cache();
			assert!(!state.can_create_guild_sticker(Id(2)));
			assert!(state.can_edit_guild_sticker(Id(2), Id(5)));
		}
		{
			let mut state = state(p::CREATE_GUILD_EXPRESSIONS);
			let action = Action::CreateSticker {
				name: "New Sticker".into(),
				description: "A friendly wave".into(),
				tags: "wave".into(),
				filename: "wave.png".into(),
				content_type: "image/png".into(),
				file: vec![1, 2, 3],
			};
			let Command::ServerAdmin {
				request, action, ..
			} = state.request_server_admin(Id(2), action).unwrap()
			else {
				panic!()
			};
			assert!(
				matches!(*action, Action::CreateSticker { ref file, .. } if file == &[1, 2, 3])
			);
			assert!(
				matches!(state.server_admin.action, Some(Action::CreateSticker { ref file, .. }) if file.is_empty())
			);

			let page = model::server_admin::Stickers {
				items: vec![row(6, "New Sticker", 1)],
				limit: Some(5),
			};
			state
				.apply_server_admin(Event {
					guild: Id(2),
					request,
					result: Ok(Outcome::Stickers(page)),
				})
				.unwrap();
			assert!(
				state.guild(Id(2)).unwrap().stickers.is_some(),
				"status={} admin={:?}",
				state.status,
				state.server_admin.error
			);
			assert_eq!(
				state.guild(Id(2)).unwrap().stickers.as_ref().unwrap()[0].id,
				Id(6)
			);
			assert_eq!(
				state.server_admin.stickers.as_ref().unwrap().items[0]
					.sticker
					.id,
				Id(6)
			);
		}
	}
}

#[cfg(test)]
mod moderation_tests {
	use super::{
		sticker_tests::{state, user},
		*,
	};

	fn role(id: u64, position: i32, bits: u128) -> p::Role {
		p::Role {
			id: Id(id),
			name: format!("Role {id}"),
			bits,
			color: 0,
			secondary_color: None,
			tertiary_color: None,
			position,
			hoist: false,
			managed: false,
		}
	}
	fn person(id: u64, roles: &[u64]) -> Option<model::MemberSlot> {
		Some(model::MemberSlot::Person(model::Member {
			roles: roles.iter().map(|id| Id(*id)).collect(),
			user: user(id, "Member"),
			nick: None,
			status: None,
			custom_status: None,
			activities: vec![],
			clients: Default::default(),
		}))
	}
	/// You are user 1 in server 2 (owned by user 99), holding role 30 with `bits` at rank 2.
	/// The open channel lists members below (5), above (6) and below with Administrator (7).
	fn moderator(bits: u128) -> State {
		let mut state = state(0);
		let metadata = state.permissions.guilds.get_mut(&Id(2)).unwrap();
		metadata.roles.as_mut().unwrap().extend([
			role(30, 2, bits),
			role(31, 1, 0),
			role(32, 3, 0),
			role(33, 1, p::ADMINISTRATOR),
		]);
		metadata.member.as_mut().unwrap().roles = vec![Id(30)];
		state.permissions.clear_cache();
		state.server_admin.guild = None;
		state.selected = Some(Id(20));
		state.members = Some(model::MemberList {
			guild: Some(Id(2)),
			channel: Id(20),
			request: 0,
			start: 0,
			slots: vec![
				person(1, &[30]),
				person(5, &[31]),
				person(6, &[32]),
				person(7, &[33]),
				person(99, &[]),
			],
			total: 5,
			lazy: true,
			freshness: model::Freshness::Fresh,
			groups: vec![],
			ranges: vec![],
		});
		state
	}
	fn allowed(state: &State, user: u64) -> [bool; 3] {
		let user = Id(user);
		[
			Action::Kick { user },
			Action::Ban {
				user,
				delete_seconds: 0,
			},
			Action::Timeout {
				user,
				seconds: Some(60),
			},
		]
		.map(|action| state.server_admin_action_allowed(Id(2), &action))
	}

	#[test]
	fn moderation_needs_its_permission_and_a_loaded_member_of_lower_rank() {
		let state = moderator(p::KICK_MEMBERS | p::BAN_MEMBERS | p::MODERATE_MEMBERS);
		assert_eq!(allowed(&state, 5), [true; 3], "lower rank");
		assert_eq!(allowed(&state, 6), [false; 3], "higher rank");
		assert_eq!(
			allowed(&state, 7),
			[true, true, false],
			"administrators are never timed out"
		);
		assert_eq!(allowed(&state, 99), [false; 3], "owner");
		assert_eq!(allowed(&state, 1), [false; 3], "yourself");
		assert_eq!(allowed(&state, 8), [false; 3], "roles not loaded");
		assert_eq!(
			allowed(&moderator(p::BAN_MEMBERS), 5),
			[false, true, false],
			"each action needs its own permission"
		);
		let many = |users: &[u64]| Action::BanMany {
			users: users.iter().map(|id| Id(*id)).collect(),
			delete_seconds: 0,
		};
		let manager = moderator(p::BAN_MEMBERS | p::MANAGE_GUILD);
		assert!(manager.server_admin_action_allowed(Id(2), &many(&[5, 7])));
		assert!(!manager.server_admin_action_allowed(Id(2), &many(&[5, 6])));
		assert!(!moderator(p::BAN_MEMBERS).server_admin_action_allowed(Id(2), &many(&[5])));
		for action in [
			Action::Ban {
				user: Id(5),
				delete_seconds: model::server_admin::MAX_BAN_DELETE_SECONDS + 1,
			},
			Action::Timeout {
				user: Id(5),
				seconds: Some(0),
			},
			Action::Timeout {
				user: Id(5),
				seconds: Some(model::server_admin::MAX_TIMEOUT_SECONDS + 1),
			},
		] {
			assert!(!state.server_admin_action_allowed(Id(2), &action));
		}
	}

	#[test]
	fn a_refused_ban_keeps_its_failure_without_manage_server() {
		let mut state = moderator(p::BAN_MEMBERS);
		let Some(Command::ServerAdmin { request, .. }) = state.request_server_admin(
			Id(2),
			Action::Ban {
				user: Id(5),
				delete_seconds: 3600,
			},
		) else {
			panic!("a permitted ban is requested")
		};
		// Delivered through `State::apply`, whose access cleanup runs after every event.
		let deliver = |state: &mut State, request| {
			state.apply(crate::Envelope {
				generation: state.generation,
				event: crate::Event::ServerAdmin(Event {
					guild: Id(2),
					request,
					result: Err(Failure::Forbidden),
				}),
			});
		};
		deliver(&mut state, request.wrapping_add(1));
		assert!(
			state.server_admin.pending,
			"an unrelated event leaves the request in flight"
		);
		deliver(&mut state, request);
		assert!(!state.server_admin.pending);
		assert_eq!(
			state.server_admin.error,
			Some(Failure::Forbidden.label()),
			"the context menu shows why the ban did not happen"
		);
	}
}
