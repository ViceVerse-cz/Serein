//! One deliberate channel operation at a time; Discord remains authoritative.
use crate::{
	Command, State,
	auth::{AuthState, Failure},
};
use model::{
	Id, Patch,
	permissions::{
		CREATE_PUBLIC_THREADS, MANAGE_CHANNELS, MANAGE_ROLES, MANAGE_THREADS, VIEW_CHANNEL,
	},
};

const MAX_CHANNEL_REFERENCE_NAMES: usize = 64;
const MAX_CHANNEL_REFERENCE_NAME_BYTES: usize = 8 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Edit {
	pub name: String,
	pub topic: String,
	pub slowmode: u32,
	pub nsfw: bool,
	pub overwrites: Vec<model::permissions::Overwrite>,
	/// Forum and media channel settings; None for every other channel type.
	pub forum: Option<Box<ForumEdit>>,
	/// Voice and stage channel settings; None for every other channel type.
	pub voice: Option<Box<VoiceEdit>>,
	/// Minutes of inactivity before new threads hide; zero outside text and news channels.
	pub hide_after: u16,
}
/// Voice and stage channel settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceEdit {
	/// Bits per second.
	pub bitrate: u32,
	/// Most people the channel holds; zero is no limit.
	pub user_limit: u32,
	/// Video at 720p for everyone instead of the quality Discord picks (`video_quality_mode`).
	pub full_video: bool,
}
impl VoiceEdit {
	pub const BITRATE: std::ops::RangeInclusive<u32> = 8_000..=384_000;
	pub fn valid(&self) -> bool {
		Self::BITRATE.contains(&self.bitrate) && self.user_limit <= 10_000
	}
}
/// Discord's forum tag name limit.
pub const TAG_NAME_LIMIT: usize = 20;
/// "Hide After Inactivity" choices, in minutes.
pub const HIDE_AFTER: [u32; 4] = [60, 1440, 4320, 10080];
/// Forum channel flag: new posts must carry a tag.
pub const REQUIRE_TAG: u64 = 1 << 4;
/// Discord error 160004: a thread already exists for the starter message.
pub const THREAD_ALREADY_OPENED: &str = "A thread has already been opened on this message";

/// Forum and media channel settings, loaded and saved with the rest of the channel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ForumEdit {
	/// Tags in display order; `Id(0)` marks one the service has not created yet.
	pub tags: Vec<model::forum::Tag>,
	pub require_tag: bool,
	pub reaction: Option<model::ReactionEmoji>,
	/// Slowmode for messages inside posts (`default_thread_rate_limit_per_user`).
	pub message_slowmode: u32,
	pub layout: model::forum::Layout,
	pub sort: model::forum::Sort,
	pub match_all: bool,
	/// Minutes of inactivity before new posts hide (`default_auto_archive_duration`).
	pub hide_after: u32,
	/// Channel flags other than [`REQUIRE_TAG`], preserved on save.
	pub flags: u64,
}
impl ForumEdit {
	pub fn valid(&self) -> bool {
		self.tags.len() <= model::forum::MAX_TAGS
			&& self.tags.iter().enumerate().all(|(index, tag)| {
				valid_tag_name(&tag.name)
					&& tag.emoji_name.as_ref().is_none_or(|name| name.len() <= 128)
					&& (tag.id.0 == 0 || !self.tags[..index].iter().any(|other| other.id == tag.id))
			})
			&& self
				.reaction
				.as_ref()
				.is_none_or(model::ReactionEmoji::valid)
			&& self.message_slowmode <= 21600
			&& HIDE_AFTER.contains(&self.hide_after)
			&& self.flags & REQUIRE_TAG == 0
	}
	pub fn bytes(&self) -> usize {
		size_of::<Self>()
			+ self.tags.capacity() * size_of::<model::forum::Tag>()
			+ self
				.tags
				.iter()
				.map(|tag| {
					tag.name.capacity() + tag.emoji_name.as_ref().map_or(0, String::capacity)
				})
				.sum::<usize>()
			+ self
				.reaction
				.as_ref()
				.and_then(|emoji| emoji.name.as_ref())
				.map_or(0, String::capacity)
	}
}
pub fn valid_tag_name(name: &str) -> bool {
	!name.trim().is_empty()
		&& name.chars().count() <= TAG_NAME_LIMIT
		&& !name.chars().any(char::is_control)
}
impl Edit {
	pub fn valid(&self) -> bool {
		self.forum.as_deref().is_none_or(ForumEdit::valid)
			&& self.voice.as_deref().is_none_or(VoiceEdit::valid)
			&& (self.hide_after == 0 || HIDE_AFTER.contains(&self.hide_after.into()))
			&& valid_name(&self.name)
			&& self.name.capacity() <= 400
			&& self.topic.chars().count() <= 4096
			&& self.topic.capacity() <= 16384
			&& self.slowmode <= 21600
			&& !self.topic.contains('\0')
			&& self.overwrites.capacity() <= model::permissions::MAX_OVERWRITES
			&& self.overwrites.iter().enumerate().all(|(index, row)| {
				row.id.0 != 0
					&& row.kind <= 1
					&& !self.overwrites[..index]
						.iter()
						.any(|other| other.id == row.id)
			})
	}
	pub fn bytes(&self) -> usize {
		self.name.capacity()
			+ self.topic.capacity()
			+ self.overwrites.capacity() * size_of::<model::permissions::Overwrite>()
			+ self.forum.as_deref().map_or(0, ForumEdit::bytes)
			+ self.voice.as_ref().map_or(0, |_| size_of::<VoiceEdit>())
	}
}
pub fn valid_name(name: &str) -> bool {
	!name.trim().is_empty()
		&& name.chars().count() <= 100
		&& name.len() <= 400
		&& !name.chars().any(char::is_control)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mute {
	Unmute,
	For(u32),
	Forever,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PostDetails {
	pub owner: Option<Id>,
	pub archived: bool,
	pub locked: bool,
	pub pinned: bool,
	pub followed: bool,
	pub muted: bool,
	pub level: u8,
	pub mute_until: Option<i64>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CreateKind {
	#[default]
	Text,
	Voice,
	Announcement,
	Forum,
}
impl CreateKind {
	pub fn wire_kind(self) -> u8 {
		match self {
			Self::Text => 0,
			Self::Voice => 2,
			Self::Announcement => 5,
			Self::Forum => 15,
		}
	}
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
	Reference,
	Load,
	PostLoad,
	PostFollow(bool),
	PostArchive(bool),
	PostLock(bool),
	PostRename(String),
	/// Adds (`true`) or removes one tag on a forum post, applied to its current tags.
	PostTag(Id, bool),
	PostPin(bool),
	PostMute(Mute),
	PostNotifications(u8),
	Edit {
		before: Edit,
		after: Edit,
	},
	Duplicate {
		name: String,
	},
	Create {
		name: String,
		kind: CreateKind,
	},
	/// Start a thread in this channel, optionally from one of its messages.
	CreateThread {
		name: String,
		message: Option<Id>,
	},
	CreateCategory {
		name: String,
	},
	Move {
		parent: Option<Id>,
		position: i32,
		lock_permissions: bool,
		shifts: Vec<(Id, i32)>,
	},
	Delete,
	Mute(Mute),
	Notifications(u8),
	HideMuted(bool),
}
impl Action {
	pub fn valid(&self) -> bool {
		match self {
			Self::Edit { before, after } => before.valid() && after.valid(),
			Self::Move {
				parent,
				position,
				shifts,
				..
			} => {
				*position >= 0
					&& parent.is_none_or(|id| id.0 != 0)
					&& shifts.len() <= 100
					&& shifts.capacity() <= 128
					&& shifts.iter().all(|(id, pos)| id.0 != 0 && *pos >= 0)
			}
			Self::PostRename(name)
			| Self::Duplicate { name }
			| Self::Create { name, .. }
			| Self::CreateCategory { name } => valid_name(name) && name.capacity() <= 400,
			Self::CreateThread { name, message } => {
				valid_name(name) && name.capacity() <= 400 && message.is_none_or(|id| id.0 != 0)
			}
			Self::Mute(Mute::For(seconds)) | Self::PostMute(Mute::For(seconds)) => {
				matches!(seconds, 900 | 3600 | 10800 | 28800 | 86400)
			}
			Self::Notifications(level) | Self::PostNotifications(level) => *level <= 3,
			Self::PostTag(tag, _) => tag.0 != 0,
			_ => true,
		}
	}
}
pub enum Outcome {
	Post {
		channel: Box<model::Channel>,
		details: PostDetails,
	},
	Details(Edit),
	Channel {
		channel: Box<model::Channel>,
		permissions: Option<model::permissions::Channel>,
	},
	Deleted,
	Moved,
	Preferences {
		muted: Option<bool>,
		level: Option<u8>,
		mute_until: Option<i64>,
	},
	HideMuted(bool),
}
impl Outcome {
	pub fn bytes(&self) -> usize {
		match self {
			Self::Details(edit) => edit.bytes(),
			Self::Post { channel, .. } => channel.bytes(),
			Self::Channel {
				channel,
				permissions,
			} => {
				channel.bytes()
					+ permissions
						.as_ref()
						.and_then(|p| p.overwrites.as_ref())
						.map_or(0, |o| {
							o.capacity() * size_of::<model::permissions::Overwrite>()
						})
			}
			_ => 0,
		}
	}
}
pub enum Event {
	Finished {
		guild: Id,
		channel: Id,
		request: u64,
		result: Result<Outcome, Failure>,
	},
}
#[derive(Default)]
pub struct Actions {
	sequence: u64,
	pending: Option<(Id, Id, u64, Action, bool)>,
	details: Option<(Id, Edit)>,
	/// Settings can be open for a channel other than the active conversation.
	pub member_lookup: crate::member_search::View,
	post: Option<(Id, PostDetails)>,
	/// The loaded post's owner. A thread's owner never changes, so this survives the live
	/// updates that invalidate the rest of the details, including the echo of a rename.
	post_owner: Option<(Id, Id)>,
	status: Option<(Id, &'static str, bool)>,
	reference_names: Vec<(Id, Box<str>)>,
}
impl Actions {
	pub(crate) fn reset(&mut self) {
		*self = Self {
			sequence: self.sequence,
			..Self::default()
		};
	}
}
impl State {
	pub fn is_forum_post(&self, channel: Id) -> bool {
		self.channel(channel).is_some_and(|c| {
			c.kind == 11
				&& c.guild.is_some()
				&& c.parent_id
					.and_then(|id| self.channel(id))
					.is_some_and(|p| p.guild == c.guild && matches!(p.kind, 15 | 16))
		})
	}
	/// Any thread the session can act on: a forum post or a thread under a text channel.
	pub fn is_thread_channel(&self, channel: Id) -> bool {
		self.channel(channel).is_some_and(|c| {
			matches!(c.kind, 10..=12)
				&& c.guild.is_some()
				&& c.parent_id
					.and_then(|id| self.channel(id))
					.is_some_and(|p| p.guild == c.guild && matches!(p.kind, 0 | 5 | 15 | 16))
		})
	}
	pub fn post_details(&self, channel: Id) -> Option<&PostDetails> {
		self.channel_actions
			.post
			.as_ref()
			.filter(|(id, _)| {
				*id == channel && self.is_thread_channel(channel) && self.can_view(channel)
			})
			.map(|(_, p)| p)
	}
	pub fn can_manage_post(&self, channel: Id) -> bool {
		self.is_thread_channel(channel)
			&& self.permission(channel, VIEW_CHANNEL | MANAGE_THREADS) == Some(true)
	}
	pub fn can_edit_post(&self, channel: Id) -> bool {
		self.can_manage_post(channel)
			|| self
				.post_details(channel)
				.and_then(|p| p.owner)
				.or_else(|| {
					self.channel_actions
						.post_owner
						.filter(|(id, _)| {
							*id == channel
								&& self.is_thread_channel(channel)
								&& self.can_view(channel)
						})
						.map(|(_, owner)| owner)
				})
				.is_some_and(|owner| self.user.as_ref().is_some_and(|u| u.id == owner))
	}
	/// Whether a thread may be started in `channel`; the service stays authoritative.
	pub fn can_create_thread(&self, channel: Id) -> bool {
		self.channel(channel)
			.is_some_and(|c| c.guild.is_some() && matches!(c.kind, 0 | 5))
			&& self.permission(channel, VIEW_CHANNEL | CREATE_PUBLIC_THREADS) == Some(true)
	}
	pub fn can_manage_channel(&self, channel: Id) -> bool {
		self.channel(channel)
			.is_some_and(|c| c.guild.is_some() && matches!(c.kind, 0 | 2 | 4 | 5 | 13 | 15 | 16))
			&& self.permission(channel, VIEW_CHANNEL | MANAGE_CHANNELS) == Some(true)
	}
	/// Resolved channel overwrites from the permission snapshot or loaded channel details.
	pub(crate) fn channel_permission_overwrites(
		&self,
		guild: Id,
		channel: Id,
	) -> Option<&[model::permissions::Overwrite]> {
		self.channel_actions
			.details
			.as_ref()
			.filter(|(id, _)| *id == channel)
			.map(|(_, edit)| edit.overwrites.as_slice())
			.or_else(|| {
				self.permissions
					.channels
					.get(&channel)
					.filter(|c| c.guild == guild)
					.and_then(|c| c.overwrites.as_deref())
			})
	}
	/// Check if the current user has authority to manage permissions on a channel.
	pub fn can_manage_channel_permissions(&self, channel: Id) -> bool {
		if !self.can_manage_channel(channel) {
			return false;
		}
		if self.permission(channel, MANAGE_ROLES) == Some(true) {
			return true;
		}
		let Some(source) = self.channel(channel) else {
			return false;
		};
		let Some(guild_id) = source.guild else {
			return false;
		};
		let Some(guild) = self.permissions.guilds.get(&guild_id) else {
			return false;
		};
		let Some(user) = self.user.as_ref().map(|u| u.id) else {
			return false;
		};
		let Some(overwrites) = self.channel_permission_overwrites(guild_id, channel) else {
			return false;
		};
		let elevated = overwrites.iter().any(|row| {
			row.allow & MANAGE_ROLES != 0
				&& match row.kind {
					0 => {
						row.id == guild.id
							|| guild
								.member
								.as_ref()
								.is_some_and(|m| m.roles.contains(&row.id))
					}
					1 => row.id == user,
					_ => false,
				}
		});
		if elevated {
			return true;
		}
		let now = Self::permission_time();
		model::permissions::effective(guild, user, Some(overwrites), now)
			.is_some_and(|bits| bits & MANAGE_ROLES != 0)
	}
	pub fn can_open_channel_settings(&self, channel: Id) -> bool {
		self.can_manage_channel(channel)
			|| self
				.channel(channel)
				.and_then(|channel| channel.guild)
				.is_some_and(|guild| self.can_manage_webhook_channel(guild, channel))
	}
	fn channel_move_allowed(
		&self,
		channel: Id,
		parent: Option<Id>,
		lock_permissions: bool,
		shifts: &[(Id, i32)],
	) -> bool {
		let Some(source) = self.channel(channel) else {
			return false;
		};
		if !self.can_manage_channel(channel) {
			return false;
		}
		if source.kind == 4 {
			if parent.is_some() || lock_permissions {
				return false;
			}
			return shifts.iter().all(|(id, _)| {
				self.channel(*id).is_some_and(|target| {
					target.kind == 4 && target.guild == source.guild && self.can_manage_channel(*id)
				})
			});
		}
		let valid_parent = parent.is_none_or(|id| {
			id != channel
				&& self.channel(id).is_some_and(|target| {
					target.kind == 4 && target.guild == source.guild && self.can_manage_channel(id)
				})
		});
		if !valid_parent || lock_permissions != (source.parent_id != parent && parent.is_some()) {
			return false;
		}
		shifts.iter().all(|(id, _)| {
			self.channel(*id)
				.is_some_and(|c| c.guild == source.guild && self.can_manage_channel(*id))
		})
	}
	/// Check if the current user has authority to edit specific permission bits on a channel.
	pub fn can_edit_channel_permission(&self, channel: Id, bits: u128) -> bool {
		if !self.can_manage_channel_permissions(channel) {
			return false;
		}
		let Some(source) = self.channel(channel) else {
			return false;
		};
		let Some(guild) = source.guild.and_then(|id| self.permissions.guilds.get(&id)) else {
			return false;
		};
		let Some(user) = self.user.as_ref().map(|u| u.id) else {
			return false;
		};
		let channel_overwrites = self.channel_permission_overwrites(guild.id, channel);
		// Discord permits guild/parent bits, or any bit when the actor has an
		// applicable MANAGE_ROLES channel overwrite. Existing unknown bits stay intact.
		let elevated = channel_overwrites.is_some_and(|rows| {
			rows.iter().any(|row| {
				row.allow & MANAGE_ROLES != 0
					&& match row.kind {
						0 => {
							row.id == guild.id
								|| guild
									.member
									.as_ref()
									.is_some_and(|m| m.roles.contains(&row.id))
						}
						1 => row.id == user,
						_ => false,
					}
			})
		});
		if elevated {
			return true;
		}
		let now = Self::permission_time();
		let Some(mut available) = model::permissions::effective(guild, user, Some(&[]), now) else {
			return false;
		};
		if let Some(parent) = source
			.parent_id
			.and_then(|id| self.channel(id))
			.filter(|p| p.guild == Some(guild.id) && p.kind == 4)
			&& let Some(overwrites) = self
				.permissions
				.channels
				.get(&parent.id)
				.filter(|p| p.guild == guild.id)
				.and_then(|p| p.overwrites.as_deref())
			&& let Some(parent_bits) =
				model::permissions::effective(guild, user, Some(overwrites), now)
		{
			available |= parent_bits;
		}
		if let Some(overwrites) = channel_overwrites
			&& let Some(channel_bits) =
				model::permissions::effective(guild, user, Some(overwrites), now)
		{
			available |= channel_bits;
		}
		available & bits == bits
	}
	fn channel_edit_allowed(&self, channel: Id, before: &Edit, after: &Edit) -> bool {
		let overview = before.name != after.name
			|| before.topic != after.topic
			|| before.slowmode != after.slowmode
			|| before.nsfw != after.nsfw
			|| before.voice != after.voice
			|| before.hide_after != after.hide_after;
		if before.topic != after.topic && after.topic.chars().count() > 1024 {
			return false;
		}
		if overview && !self.can_manage_channel(channel) {
			return false;
		}
		if (before.topic != after.topic
			|| before.slowmode != after.slowmode
			|| before.nsfw != after.nsfw)
			&& !self
				.channel(channel)
				.is_some_and(|c| matches!(c.kind, 0 | 5))
		{
			return false;
		}
		if (before.voice != after.voice
			&& !self
				.channel(channel)
				.is_some_and(|c| matches!(c.kind, 2 | 13)))
			|| (before.hide_after != after.hide_after
				&& !self
					.channel(channel)
					.is_some_and(|c| matches!(c.kind, 0 | 5)))
		{
			return false;
		}
		if !self.can_replace_channel_overwrites(channel, &before.overwrites, &after.overwrites) {
			return false;
		}
		self.can_manage_channel(channel)
	}
	/// Whether the current user may turn one overwrite list into the other: every permission
	/// that differs must be one they can edit there.
	pub fn can_replace_channel_overwrites(
		&self,
		channel: Id,
		before: &[model::permissions::Overwrite],
		after: &[model::permissions::Overwrite],
	) -> bool {
		if before == after {
			return true;
		}
		if !self.can_manage_channel_permissions(channel) {
			return false;
		}
		before.iter().chain(after).all(|row| {
			let bits = |rows: &[model::permissions::Overwrite]| {
				rows.iter()
					.find(|o| o.id == row.id && o.kind == row.kind)
					.map_or((0, 0), |o| (o.allow, o.deny))
			};
			let (old, new) = (bits(before), bits(after));
			self.can_edit_channel_permission(channel, old.0 ^ new.0 | (old.1 ^ new.1))
		})
	}
	pub fn channel_action_pending(&self) -> bool {
		self.channel_actions.pending.is_some()
	}
	pub fn channel_details(&self, channel: Id) -> Option<&Edit> {
		self.channel_actions
			.details
			.as_ref()
			.filter(|(id, _)| *id == channel && self.can_open_channel_settings(channel))
			.map(|(_, edit)| edit)
	}
	pub fn channel_action_status(&self, channel: Id) -> Option<&'static str> {
		self.channel_actions
			.status
			.filter(|(id, _, _)| *id == channel)
			.map(|(_, status, _)| status)
	}
	pub fn channel_action_succeeded(&self, channel: Id) -> bool {
		self.channel_actions
			.status
			.is_some_and(|(id, _, success)| id == channel && success)
	}
	pub fn clear_channel_action_result(&mut self, channel: Id) {
		if self
			.channel_actions
			.status
			.is_some_and(|(id, _, _)| id == channel)
		{
			self.channel_actions.status = None;
		}
	}
	pub fn request_channel_action(&mut self, channel: Id, action: Action) -> Option<Command> {
		if self.channel_action_pending() {
			return None;
		}
		self.clear_channel_action_result(channel);
		let source = self.channel(channel)?;
		let guild = source.guild?;
		let personal = matches!(
			action,
			Action::Mute(_) | Action::Notifications(_) | Action::HideMuted(_)
		);
		if !action.valid()
			|| !self.can_view(channel)
			|| (!personal
				&& !match &action {
					Action::Reference => false,
					Action::Load => self.can_open_channel_settings(channel),
					Action::PostLoad => self.is_thread_channel(channel),
					Action::PostFollow(_) => {
						self.post_details(channel).is_some_and(|p| !p.archived)
					}
					Action::PostArchive(archived) => {
						self.can_edit_post(channel)
							&& self.post_details(channel).is_some_and(|p| {
								*archived || !p.locked || self.can_manage_post(channel)
							})
					}
					Action::PostRename(_) => self.can_edit_post(channel),
					Action::PostTag(tag, on) => self.can_toggle_post_tag(channel, *tag, *on),
					Action::CreateThread { message, .. } => {
						self.can_create_thread(channel)
							&& message.is_none_or(|id| {
								self.timeline.get(id).is_some_and(|m| m.channel == channel)
							})
					}
					Action::PostPin(_) | Action::PostLock(_) => self.can_manage_post(channel),
					Action::PostMute(_) | Action::PostNotifications(_) => {
						self.post_details(channel).is_some_and(|p| p.followed)
					}
					Action::Delete if self.is_thread_channel(channel) => {
						self.can_manage_post(channel)
					}
					Action::Edit { before, after } => {
						self.channel_edit_allowed(channel, before, after)
					}
					Action::Move {
						parent,
						lock_permissions,
						shifts,
						..
					} => self.channel_move_allowed(channel, *parent, *lock_permissions, shifts),
					_ => self.can_manage_channel(channel),
				}) {
			self.channel_actions.status =
				Some((channel, "Channel action unavailable or invalid", false));
			return None;
		}
		if !self.demo && (self.auth != AuthState::Authenticated || !self.gateway_connected) {
			self.channel_actions.status = Some((
				channel,
				"Channel actions unavailable while disconnected",
				false,
			));
			return None;
		}
		if matches!(action, Action::Delete)
			&& (self.pending.iter().any(|p| p.channel == channel)
				|| self
					.voice
					.active
					.as_ref()
					.is_some_and(|call| call.channel == channel))
		{
			self.channel_actions.status = Some((
				channel,
				"Finish pending messages and leave the call before deleting this channel",
				false,
			));
			return None;
		}
		if let Action::Edit { before, .. } = &action
			&& self.channel_details(channel) != Some(before)
		{
			self.channel_actions.status = Some((
				channel,
				"Channel settings changed; reopen the editor",
				false,
			));
			return None;
		}
		if matches!(action, Action::PostLoad) && !self.demo {
			self.channel_actions.post = None;
		}
		if matches!(action, Action::Load) && !self.demo {
			self.channel_actions.details = None;
			self.channel_actions.member_lookup = Default::default();
		}
		if let Action::HideMuted(hide) = &action
			&& let Err(status) = self.confirm_guild_hides_muted(guild, *hide)
		{
			self.channel_actions.status = Some((channel, status, false));
			self.status = status;
			return None;
		}
		self.channel_actions.sequence = self.channel_actions.sequence.wrapping_add(1);
		let request = self.channel_actions.sequence;
		self.channel_actions.pending = Some((guild, channel, request, action.clone(), false));
		Some(Command::ChannelAction {
			guild,
			channel,
			request,
			action,
		})
	}
	/// One bounded channel read for an unloaded thread named in the open conversation.
	pub fn request_channel_reference(&mut self, guild: Id, channel: Id) -> Option<Command> {
		if self
			.selected
			.and_then(|id| self.channel(id))
			.and_then(|source| source.guild)
			!= Some(guild)
		{
			return None;
		}
		self.request_thread_reference(guild, channel)
	}
	/// The same bounded read, admitted for any joined server: a Discord chat link may name a
	/// thread of another server. The service remains authoritative over the thread's access.
	pub(crate) fn request_thread_reference(&mut self, guild: Id, channel: Id) -> Option<Command> {
		if self.channel_action_pending()
			|| self.channel(channel).is_some()
			|| self.channel_action_status(channel).is_some()
			|| self.guild(guild).is_none()
			|| (!self.demo && (self.auth != AuthState::Authenticated || !self.gateway_connected))
		{
			return None;
		}
		self.channel_actions.sequence = self.channel_actions.sequence.wrapping_add(1);
		let request = self.channel_actions.sequence;
		let action = Action::Reference;
		self.channel_actions.pending = Some((guild, channel, request, action.clone(), false));
		Some(Command::ChannelAction {
			guild,
			channel,
			request,
			action,
		})
	}
	pub fn channel_reference_name(&self, id: Id) -> Option<&str> {
		if let Some(channel) = self.channel(id) {
			return (!channel.obfuscated
				&& channel.guild.is_some()
				&& matches!(channel.kind, 0 | 5 | 10..=12 | 15 | 16))
			.then_some(channel.name.as_str());
		}
		self.channel_actions
			.reference_names
			.iter()
			.find(|(known, _)| *known == id)
			.map(|(_, name)| name.as_ref())
	}
	fn remember_channel_reference_name(&mut self, channel: &model::Channel) {
		self.forget_channel_reference_name(channel.id);
		if channel.obfuscated || channel.name.len() > MAX_CHANNEL_REFERENCE_NAME_BYTES {
			return;
		}
		while self.channel_actions.reference_names.len() >= MAX_CHANNEL_REFERENCE_NAMES
			|| self
				.channel_actions
				.reference_names
				.iter()
				.map(|(_, name)| name.len())
				.sum::<usize>()
				+ channel.name.len()
				> MAX_CHANNEL_REFERENCE_NAME_BYTES
		{
			self.channel_actions.reference_names.remove(0);
		}
		self.channel_actions
			.reference_names
			.push((channel.id, channel.name.clone().into_boxed_str()));
	}
	pub(crate) fn forget_channel_reference_name(&mut self, id: Id) {
		self.channel_actions
			.reference_names
			.retain(|(known, _)| *known != id);
	}
	pub(crate) fn cancel_channel_action(&mut self) {
		if let Some((_, channel, _, action, _)) = self.channel_actions.pending.take() {
			self.channel_actions.status = Some((
				channel,
				if matches!(action, Action::Reference | Action::Load | Action::PostLoad) {
					"Channel load interrupted"
				} else {
					Failure::Ambiguous.label()
				},
				false,
			));
		}
		self.channel_actions.details = None;
		self.channel_actions.member_lookup = Default::default();
		self.channel_actions.post = None;
	}
	pub(crate) fn observe_channel_action(&mut self, event: &crate::Event) {
		if let Some((channel, _)) = &self.channel_actions.post {
			let invalid = match event {
				crate::Event::ChannelChanged(p) | crate::Event::ThreadChanged { patch: p, .. } => {
					p.id == *channel
				}
				crate::Event::Unavailable(id) => id == channel,
				crate::Event::ChannelCreated(c) => c.id == *channel,
				_ => false,
			};
			if invalid {
				self.channel_actions.post = None;
			}
		}
		if let Some((channel, _)) = &self.channel_actions.details {
			let invalid = match event {
				crate::Event::ChannelChanged(p) | crate::Event::ThreadChanged { patch: p, .. } => {
					p.id == *channel
				}
				crate::Event::Unavailable(id) => id == channel,
				crate::Event::ChannelCreated(c) => c.id == *channel,
				crate::Event::Permissions(crate::permissions::Event::Channel {
					channel: id,
					..
				}) => id == channel,
				_ => false,
			};
			if invalid {
				self.channel_actions.details = None;
				self.channel_actions.member_lookup = Default::default();
			}
		}
		if let Some((guild, channel, _, action, changed)) = &mut self.channel_actions.pending {
			*changed |= match event {
				crate::Event::ChannelChanged(p) | crate::Event::ThreadChanged { patch: p, .. } => {
					p.id == *channel && !matches!(action, Action::Delete)
				}
				crate::Event::Unavailable(id) => id == channel && !matches!(action, Action::Delete),
				crate::Event::ChannelCreated(c) => c.id == *channel,
				crate::Event::Permissions(crate::permissions::Event::Channel {
					channel: id,
					..
				}) => id == channel && !matches!(action, Action::Delete),
				crate::Event::NotificationPreferences(crate::notifications::Event::Settings {
					entries,
					..
				}) if matches!(
					action,
					Action::Mute(_) | Action::Notifications(_) | Action::HideMuted(_)
				) =>
				{
					entries.iter().any(|s| s.guild == Some(*guild))
				}
				_ => false,
			};
		}
	}
	pub(crate) fn apply_channel_action(&mut self, event: Event) -> Result<(), &'static str> {
		let Event::Finished {
			guild,
			channel,
			request,
			result,
		} = event;
		let Some((g, c, r, _, _)) = &self.channel_actions.pending else {
			return Ok(());
		};
		if (*g, *c, *r) != (guild, channel, request) {
			return Ok(());
		}
		let (_, _, _, action, observed) = self.channel_actions.pending.take().unwrap();
		let result = result.and_then(|outcome| {
			let valid = match (&action, &outcome) {
				(
					Action::Reference,
					Outcome::Channel {
						channel: target, ..
					},
				) => {
					target.id == channel
						&& target.guild == Some(guild)
						&& matches!(target.kind, 10..=12)
						&& target.parent_id.is_some_and(|parent| {
							self.channel(parent).is_some_and(|source| {
								source.guild == Some(guild) && self.can_view(parent)
							})
						})
				}
				(
					Action::PostLoad
					| Action::PostFollow(_)
					| Action::PostArchive(_)
					| Action::PostLock(_)
					| Action::PostRename(_)
					| Action::PostTag(..)
					| Action::PostPin(_)
					| Action::PostMute(_)
					| Action::PostNotifications(_),
					Outcome::Post {
						channel: target,
						details,
					},
				) => {
					target.id == channel
						&& target.guild == Some(guild)
						&& matches!(target.kind, 10..=12)
						&& self
							.channel(channel)
							.is_some_and(|c| c.parent_id == target.parent_id)
						&& valid_name(&target.name)
						&& details.owner.is_none_or(|id| id.0 != 0)
						&& details.level <= 3
						&& match &action {
							Action::PostFollow(value) => details.followed == *value,
							Action::PostArchive(value) => details.archived == *value,
							Action::PostLock(value) => details.locked == *value,
							Action::PostPin(value) => details.pinned == *value,
							Action::PostRename(value) => target.name == *value,
							Action::PostTag(tag, on) => has_tag(target, *tag) == *on,
							Action::PostMute(value) => details.muted == (*value != Mute::Unmute),
							Action::PostNotifications(value) => details.level == *value,
							_ => true,
						}
				}
				(Action::Load, Outcome::Details(edit)) => edit.valid(),
				(Action::Edit { .. }, Outcome::Channel { channel: c, .. }) => {
					c.id == channel && c.guild == Some(guild)
				}
				(
					Action::Duplicate { .. }
					| Action::Create { .. }
					| Action::CreateCategory { .. }
					| Action::CreateThread { .. },
					Outcome::Channel { channel: c, .. },
				) => {
					c.id.0 != 0
						&& c.id != channel
						&& c.guild == Some(guild)
						&& match &action {
							Action::Create { kind, .. } => c.kind == kind.wire_kind(),
							Action::CreateCategory { .. } => c.kind == 4,
							Action::CreateThread { name, message } => {
								matches!(c.kind, 10..=12)
									&& c.parent_id == Some(channel)
									&& (c.name.trim() == name.trim()
										|| message.is_some_and(|m| c.id == m))
							}
							_ => true,
						}
				}
				(Action::Delete, Outcome::Deleted) => true,
				(Action::Move { .. }, Outcome::Moved) => true,
				(Action::Mute(mute), Outcome::Preferences { muted, .. }) => {
					*muted == Some(*mute != Mute::Unmute)
				}
				(Action::Notifications(wanted), Outcome::Preferences { level, .. }) => {
					*level == Some(*wanted)
				}
				(Action::HideMuted(hide), Outcome::HideMuted(actual)) => hide == actual,
				_ => false,
			};
			if valid && outcome.bytes() <= 64 * 1024 {
				Ok(outcome)
			} else {
				Err(Failure::Ambiguous)
			}
		});
		let status = match result {
			Err(failure) => {
				if let Action::HideMuted(hide) = &action
					&& !observed
				{
					let _ = self.confirm_guild_hides_muted(guild, !*hide);
				}
				if failure.ends_session() {
					self.fail(failure);
				}
				// A thread read that admitted nothing names a destination this account cannot
				// open; it is not an ambiguous write.
				let status = if matches!(action, Action::Reference) && failure == Failure::Ambiguous
				{
					"This chat is unavailable"
				} else {
					failure.label()
				};
				self.channel_actions.status = Some((channel, status, false));
				self.status = status;
				return Ok(());
			}
			Ok(Outcome::Post {
				channel: updated,
				details,
			}) => {
				if observed
					&& self.is_thread_channel(channel)
					&& self.can_view(channel)
					&& self.channel(channel).is_some_and(|c| match &action {
						Action::PostRename(_) => c.name == updated.name,
						Action::PostTag(tag, on) => has_tag(c, *tag) == *on,
						_ => false,
					}) {
					// The echo confirms the edit, but the same update can change other details.
					self.channel_actions.post = None;
				} else if self.is_thread_channel(channel) && self.can_view(channel) && !observed {
					let renamed = self
						.channel(channel)
						.is_some_and(|c| c.name != updated.name);
					let retagged = matches!(action, Action::PostTag(..) | Action::PostLoad)
						&& self
							.channel(channel)
							.is_some_and(|c| c.tags != updated.tags);
					if renamed || retagged {
						self.apply(crate::Envelope {
							generation: self.generation,
							event: crate::Event::ChannelChanged(model::ChannelPatch {
								user_limit: Patch::Absent,
								bitrate: Patch::Absent,
								topic: Patch::Absent,
								obfuscated: Patch::Absent,
								slowmode: Patch::Absent,
								id: channel,
								name: if renamed {
									Patch::Value(updated.name.clone())
								} else {
									Patch::Absent
								},
								icon: Patch::Absent,
								last_message: Patch::Absent,
								parent_id: Patch::Absent,
								position: Patch::Absent,
								kind: Patch::Absent,
								message_count: Patch::Absent,
								tags: match &updated.tags {
									_ if !retagged => Patch::Absent,
									Some(tags) => Patch::Value(tags.clone()),
									None => Patch::Null,
								},
								owner: Patch::Absent,
							}),
						});
					}
					if !details.archived && self.archived_thread == Some(channel) {
						self.archived_thread = None;
					}
					if let Some(view) = &mut self.archives
						&& let Some(page) = &mut view.page
					{
						if !details.archived {
							page.threads.retain(|c| c.id != channel);
							if page.threads.is_empty() {
								page.next = None;
							}
						} else if let Some(index) =
							page.threads.iter().position(|c| c.id == channel)
						{
							// Archived cards and tag filters read this row, so it follows the
							// confirmed name and tags within the page's byte budget.
							let row = &mut page.threads[index];
							row.name = updated.name.clone();
							row.tags = updated.tags.clone();
							if page.bytes() > model::archives::MAX_BYTES {
								view.page = None;
							}
						}
					}
					if let Err(status) = self
						.confirm_channel_preferences(
							guild,
							channel,
							Some(details.muted),
							Some(details.level),
						)
						.and_then(|_| {
							self.confirm_channel_mute_timer(
								channel,
								Some(details.muted),
								details.mute_until,
							)
						}) {
						self.channel_actions.status = Some((channel, status, false));
						self.status = status;
						return Ok(());
					}
					if let Some(member) = self
						.thread_info
						.get_mut(&channel)
						.and_then(|info| info.member.as_mut())
					{
						member.muted = details.muted;
						member.mute_end = details.mute_until.map(|until| until * 1_000);
					}
					self.channel_actions.post_owner = details.owner.map(|owner| (channel, owner));
					self.channel_actions.post = Some((channel, details));
				} else {
					self.channel_actions.status =
						Some((channel, "Post changed; reopen the menu to refresh", false));
					return Ok(());
				}
				"Post updated"
			}
			Ok(Outcome::Details(edit)) => {
				if self.can_open_channel_settings(channel) && !observed {
					self.channel_actions.details = Some((channel, edit));
				} else {
					self.channel_actions.status = Some((
						channel,
						"Channel changed while loading; reopen settings",
						false,
					));
				}
				return Ok(());
			}
			Ok(Outcome::Channel {
				channel: updated,
				permissions,
			}) => {
				let reference = action == Action::Reference;
				let creating = matches!(
					action,
					Action::Duplicate { .. }
						| Action::Create { .. }
						| Action::CreateCategory { .. }
						| Action::CreateThread { .. }
				);
				if self.guild(guild).is_some()
					&& (if reference {
						true
					} else if matches!(action, Action::CreateThread { .. }) {
						self.can_create_thread(channel)
					} else if creating {
						self.can_manage_channel(channel)
					} else {
						self.can_open_channel_settings(channel)
					})
					&& (if creating {
						self.channel(updated.id).is_none()
							|| matches!(action, Action::CreateThread { .. })
					} else {
						!observed
					}) {
					let target = updated.id;
					if reference {
						self.remember_channel_reference_name(&updated);
					}
					if !matches!(action, Action::CreateThread { .. })
						|| self.channel(target).is_none()
					{
						self.apply(crate::Envelope {
							generation: self.generation,
							event: crate::Event::ChannelCreated(*updated),
						});
					}
					if reference {
						if self.channel(target).is_none() {
							self.forget_channel_reference_name(target);
							self.channel_actions.status =
								Some((channel, "Thread could not be loaded", false));
							return Ok(());
						}
						self.retire_archived_thread(None);
						self.archived_thread = Some(target);
					}
					if let Some(p) = permissions.filter(|p| p.id == target && p.guild == guild) {
						self.apply(crate::Envelope {
							generation: self.generation,
							event: crate::Event::Permissions(crate::permissions::Event::Channel {
								channel: target,
								guild: Some(guild),
								overwrites: p.overwrites.map_or(Patch::Absent, Patch::Value),
							}),
						});
					}
				}
				if self.demo
					&& !observed
					&& self.can_open_channel_settings(channel)
					&& let Action::Edit { after, .. } = &action
				{
					self.channel_actions.details = Some((channel, after.clone()));
				}
				if reference {
					"Thread loaded"
				} else if creating {
					"Channel created"
				} else {
					"Channel updated"
				}
			}
			Ok(Outcome::Deleted) => {
				if let Some(page) = self.archives.as_mut().and_then(|view| view.page.as_mut()) {
					page.threads.retain(|c| c.id != channel);
					if page.threads.is_empty() {
						page.next = None;
					}
				}
				if !observed {
					self.apply(crate::Envelope {
						generation: self.generation,
						event: crate::Event::Unavailable(channel),
					});
				}
				"Channel deleted"
			}
			Ok(Outcome::Moved) => {
				if !observed
					&& let Action::Move {
						parent,
						position,
						shifts,
						..
					} = action
				{
					self.apply(crate::Envelope {
						generation: self.generation,
						event: crate::Event::ChannelChanged(model::ChannelPatch {
							user_limit: Patch::Absent,
							bitrate: Patch::Absent,
							topic: Patch::Absent,
							obfuscated: Patch::Absent,
							slowmode: Patch::Absent,
							id: channel,
							name: Patch::Absent,
							icon: Patch::Absent,
							last_message: Patch::Absent,
							parent_id: parent.map_or(Patch::Null, Patch::Value),
							position: Patch::Value(position),
							kind: Patch::Absent,
							message_count: Patch::Absent,
							tags: Patch::Absent,
							owner: Patch::Absent,
						}),
					});
					for (shift_id, shift_pos) in shifts {
						self.apply(crate::Envelope {
							generation: self.generation,
							event: crate::Event::ChannelChanged(model::ChannelPatch {
								user_limit: Patch::Absent,
								bitrate: Patch::Absent,
								topic: Patch::Absent,
								obfuscated: Patch::Absent,
								slowmode: Patch::Absent,
								id: shift_id,
								name: Patch::Absent,
								icon: Patch::Absent,
								last_message: Patch::Absent,
								parent_id: Patch::Absent,
								position: Patch::Value(shift_pos),
								kind: Patch::Absent,
								message_count: Patch::Absent,
								tags: Patch::Absent,
								owner: Patch::Absent,
							}),
						});
					}
				}
				"Channel moved"
			}
			Ok(Outcome::Preferences {
				muted,
				level,
				mute_until,
			}) => {
				if self.can_view(channel)
					&& !observed
					&& let Err(status) = self
						.confirm_channel_preferences(guild, channel, muted, level)
						.and_then(|_| self.confirm_channel_mute_timer(channel, muted, mute_until))
				{
					self.channel_actions.status = Some((channel, status, false));
					self.status = status;
					return Ok(());
				}
				"Notification settings updated"
			}
			Ok(Outcome::HideMuted(hide)) => {
				if let Err(status) = self.confirm_guild_hides_muted(guild, hide) {
					self.channel_actions.status = Some((channel, status, false));
					self.status = status;
					return Ok(());
				}
				if hide {
					"Muted channels hidden"
				} else {
					"Muted channels shown"
				}
			}
		};
		self.channel_actions.status = Some((channel, status, true));
		self.status = status;
		Ok(())
	}
}
fn has_tag(post: &model::Channel, tag: Id) -> bool {
	post.tags
		.as_deref()
		.is_some_and(|tags| tags.applied.contains(&tag))
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{Envelope, Event as CoreEvent};
	fn state() -> State {
		let mut state = State {
			demo: true,
			gateway_connected: true,
			user: Some(model::User {
				username: None,
				primary_guild: None,
				cosmetics: None,
				id: Id(1),
				name: "Synthetic".into(),
				avatar: None,
				webhook: false,
				kind: Default::default(),
				discriminator: 0,
			}),
			guilds: vec![model::Guild {
				banner: None,
				default_message_notifications: None,
				stickers: None,
				id: Id(2),
				name: "Synthetic guild".into(),
				icon: None,
				emojis: None,
				premium_tier: None,
				premium_subscription_count: None,
				premium_progress_bar_enabled: None,
			}],
			channels: vec![model::Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				id: Id(3),
				guild: Some(Id(2)),
				name: "general".into(),
				kind: 0,
				parent_id: None,
				position: 0,
				recipients: vec![],
				last_message: None,
				icon: None,
				obfuscated: false,
				member_list_id: None,
				tags: None,
				message_count: None,
				owner: None,
			}],
			..State::default()
		};
		state
			.permissions
			.replace(model::permissions::Snapshot {
				guilds: vec![model::permissions::Guild {
					id: Id(2),
					owner: Some(Id(1)),
					roles: None,
					member: None,
				}],
				channels: vec![model::permissions::Channel {
					id: Id(3),
					guild: Id(2),
					overwrites: Some(vec![]),
				}],
			})
			.unwrap();
		state
	}
	fn finish(state: &mut State, command: Command, result: Result<Outcome, Failure>) {
		let Command::ChannelAction {
			guild,
			channel,
			request,
			..
		} = command
		else {
			panic!()
		};
		state.apply(Envelope {
			generation: state.generation,
			event: CoreEvent::ChannelAction(Event::Finished {
				guild,
				channel,
				request,
				result,
			}),
		});
	}
	#[test]
	fn channel_member_lookup_requires_current_settings_and_rejects_late_searches() {
		let mut state = state();
		state.demo = false;
		state.auth = AuthState::Authenticated;
		let channel = Id(3);
		state.selected = None;
		assert!(
			state
				.lookup_channel_members(channel, "ana", vec![])
				.is_none()
		);
		let load = state.request_channel_action(channel, Action::Load).unwrap();
		finish(
			&mut state,
			load,
			Ok(Outcome::Details(Edit {
				name: "general".into(),
				..Edit::default()
			})),
		);
		let Some(Command::MemberSearch(old)) = state.lookup_channel_members(channel, "ana", vec![])
		else {
			panic!()
		};
		let Some(Command::MemberSearch(current)) =
			state.lookup_channel_members(channel, "", vec![Id(7), Id(6), Id(7)])
		else {
			panic!()
		};
		assert_eq!(current.users, [Id(6), Id(7)]);
		assert!(!old.pending_dispatch());
		assert!(!old.claim_dispatch());
		assert!(current.claim_dispatch());
		assert!(!current.clone().claim_dispatch());
		state.searched_members(old, Ok(vec![]));
		assert!(!state.channel_actions.member_lookup.finished);
		state.searched_members(current, Ok(vec![]));
		assert!(state.channel_actions.member_lookup.finished);
		let Some(Command::MemberSearch(stale)) =
			state.lookup_channel_members(channel, "new", vec![])
		else {
			panic!()
		};
		state.cancel_channel_action();
		assert!(!stale.claim_dispatch());
		state.searched_members(stale, Ok(vec![]));
		assert!(state.channel_actions.member_lookup.request.is_none());
	}

	#[test]
	fn creation_checks_kind_name_and_permissions() {
		{
			for kind in [CreateKind::Text, CreateKind::Voice, CreateKind::Forum] {
				for response_kind in [kind.wire_kind(), 4] {
					let mut state = state();
					assert!(
						state
							.request_channel_action(
								Id(3),
								Action::Create {
									name: " ".into(),
									kind,
								}
							)
							.is_none()
					);
					let action = Action::Create {
						name: "new".into(),
						kind,
					};
					let command = state.request_channel_action(Id(3), action.clone()).unwrap();
					let mut created = state.channels[0].clone();
					created.id = Id(4);
					created.kind = response_kind;
					finish(
						&mut state,
						command,
						Ok(Outcome::Channel {
							channel: Box::new(created),
							permissions: None,
						}),
					);
					assert_eq!(
						state.channel(Id(4)).is_some(),
						response_kind == kind.wire_kind()
					);
					assert_eq!(
						state.channel_action_succeeded(Id(3)),
						response_kind == kind.wire_kind()
					);
					state.permissions.guilds.get_mut(&Id(2)).unwrap().owner = Some(Id(9));
					state.permissions.clear_cache();
					assert!(state.request_channel_action(Id(3), action).is_none());
				}
			}
		}
		{
			let mut state = state();
			state.channels[0].kind = 4;
			let before = Edit {
				name: "Category".into(),
				overwrites: vec![model::permissions::Overwrite {
					id: Id(2),
					kind: 0,
					allow: 1 << 100,
					deny: 0,
				}],
				..Edit::default()
			};
			let load = state.request_channel_action(Id(3), Action::Load).unwrap();
			finish(&mut state, load, Ok(Outcome::Details(before.clone())));
			let after = Edit {
				name: "Renamed".into(),
				..before.clone()
			};
			assert!(
				state
					.request_channel_action(
						Id(3),
						Action::Edit {
							before: before.clone(),
							after
						}
					)
					.is_some()
			);
			state.cancel_channel_action();
			let load = state.request_channel_action(Id(3), Action::Load).unwrap();
			finish(&mut state, load, Ok(Outcome::Details(before.clone())));
			assert_eq!(
				state.channel_details(Id(3)).unwrap().overwrites,
				before.overwrites
			);
			let guild = state.permissions.guilds.get_mut(&Id(2)).unwrap();
			guild.owner = Some(Id(99));
			guild.roles = Some(vec![model::permissions::Role {
				id: Id(2),
				name: String::new(),
				color: 0,
				secondary_color: None,
				tertiary_color: None,
				position: 0,
				hoist: false,
				managed: false,
				bits: VIEW_CHANNEL | MANAGE_ROLES,
			}]);
			guild.member = Some(model::permissions::Member {
				roles: vec![],
				timeout_until: None,
			});
			state.permissions.clear_cache();
			assert!(!state.can_manage_channel(Id(3)));
			assert!(!state.can_open_channel_settings(Id(3)));
			assert!(!state.can_edit_channel_permission(Id(3), VIEW_CHANNEL));
			state
				.permissions
				.guilds
				.get_mut(&Id(2))
				.unwrap()
				.roles
				.as_mut()
				.unwrap()[0]
				.bits |= MANAGE_CHANNELS;
			state.permissions.clear_cache();
			assert!(state.can_open_channel_settings(Id(3)));
			assert!(state.can_edit_channel_permission(Id(3), VIEW_CHANNEL));
			assert!(state.can_edit_channel_permission(Id(3), 0));
			assert!(!state.can_edit_channel_permission(Id(3), model::permissions::MANAGE_GUILD));
			let mut after = before.clone();
			after.topic = "Unsupported category topic".into();
			assert!(
				state
					.request_channel_action(
						Id(3),
						Action::Edit {
							before: before.clone(),
							after
						}
					)
					.is_none()
			);
			let mut after = before.clone();
			after.overwrites[0].deny |= VIEW_CHANNEL;
			assert!(
				state
					.request_channel_action(
						Id(3),
						Action::Edit {
							before: before.clone(),
							after: after.clone()
						}
					)
					.is_some()
			);
			state.cancel_channel_action();
			let load = state.request_channel_action(Id(3), Action::Load).unwrap();
			finish(&mut state, load, Ok(Outcome::Details(before.clone())));
			let mut stale = before.clone();
			stale.overwrites[0].allow = 0;
			assert!(
				state
					.request_channel_action(
						Id(3),
						Action::Edit {
							before: stale,
							after
						}
					)
					.is_none()
			);
			let mut invalid = before;
			invalid.overwrites.push(invalid.overwrites[0]);
			assert!(!invalid.valid());
		}
	}

	fn owned_post() -> (State, model::Channel, PostDetails) {
		let mut state = state();
		let thread = model::Channel {
			user_limit: None,
			bitrate: None,
			topic: None,
			slowmode: 0,
			id: Id(4),
			guild: Some(Id(2)),
			parent_id: Some(Id(3)),
			kind: 11,
			name: "Videos higher than 1080p?".into(),
			position: 0,
			recipients: vec![],
			last_message: None,
			icon: None,
			obfuscated: false,
			member_list_id: None,
			tags: None,
			message_count: None,
			owner: None,
		};
		state.channels.push(thread.clone());
		let details = PostDetails {
			owner: Some(Id(1)),
			..PostDetails::default()
		};
		let load = state
			.request_channel_action(Id(4), Action::PostLoad)
			.unwrap();
		finish(
			&mut state,
			load,
			Ok(Outcome::Post {
				channel: Box::new(thread.clone()),
				details,
			}),
		);
		// A post owner without Manage Threads may still rename their own post.
		let guild = state.permissions.guilds.get_mut(&Id(2)).unwrap();
		guild.owner = Some(Id(99));
		guild.roles = Some(vec![model::permissions::Role {
			id: Id(2),
			name: String::new(),
			color: 0,
			secondary_color: None,
			tertiary_color: None,
			position: 0,
			hoist: false,
			managed: false,
			bits: VIEW_CHANNEL,
		}]);
		guild.member = Some(model::permissions::Member {
			roles: vec![],
			timeout_until: None,
		});
		state.permissions.clear_cache();
		assert!(!state.can_manage_post(Id(4)));
		assert!(state.can_edit_post(Id(4)));
		(state, thread, details)
	}

	#[test]
	fn post_ownership_requires_current_view_access() {
		let (mut state, _, _) = owned_post();
		state.apply(Envelope {
			generation: state.generation,
			event: CoreEvent::Permissions(crate::permissions::Event::Channel {
				channel: Id(3),
				guild: Some(Id(2)),
				overwrites: Patch::Value(vec![model::permissions::Overwrite {
					id: Id(2),
					kind: 0,
					allow: 0,
					deny: VIEW_CHANNEL,
				}]),
			}),
		});
		assert!(!state.can_view(Id(4)));
		assert!(state.post_details(Id(4)).is_none());
		assert!(!state.can_edit_post(Id(4)));
		assert!(
			state
				.request_channel_action(Id(4), Action::PostRename("Renamed".into()))
				.is_none()
		);
	}

	/// A post owner without Manage Threads toggles plain tags but not moderated or foreign ones,
	/// and only a refreshed post that reflects the toggle counts as success.
	#[test]
	fn a_post_owner_edits_only_the_tags_they_may_apply() {
		let (mut state, mut thread, details) = owned_post();
		let tag = |id, moderated| model::forum::Tag {
			id: Id(id),
			name: format!("tag {id}"),
			moderated,
			emoji_id: None,
			emoji_name: None,
		};
		let forum = state.channels.iter_mut().find(|c| c.id == Id(3)).unwrap();
		forum.kind = 15;
		forum.tags = Some(Box::new(model::forum::Tags {
			available: vec![tag(10, false), tag(11, true), tag(12, false)],
			..Default::default()
		}));
		let applied = |ids: &[u64]| {
			Some(Box::new(model::forum::Tags {
				applied: ids.iter().copied().map(Id).collect(),
				..Default::default()
			}))
		};
		state
			.channels
			.iter_mut()
			.find(|c| c.id == Id(4))
			.unwrap()
			.tags = applied(&[10, 11]);
		state.permissions.clear_cache();
		assert!(state.is_forum_post(Id(4)));
		for (tag, on) in [(11, false), (13, true)] {
			assert!(
				state
					.request_channel_action(Id(4), Action::PostTag(Id(tag), on))
					.is_none(),
				"{tag} {on}"
			);
		}
		let mut toggle = |state: &mut State, tag, on, response: &[u64]| {
			let request = state
				.request_channel_action(Id(4), Action::PostTag(Id(tag), on))
				.expect("a plain offered tag may be toggled");
			thread.tags = applied(response);
			finish(
				state,
				request,
				Ok(Outcome::Post {
					channel: Box::new(thread.clone()),
					details,
				}),
			);
			state.channel_action_succeeded(Id(4))
		};
		assert!(!toggle(&mut state, 12, true, &[10, 11]));
		assert!(toggle(&mut state, 12, true, &[11, 10, 12]));
		let post = state.channel(Id(4)).unwrap();
		assert_eq!(
			post.tags.as_ref().unwrap().applied,
			vec![Id(11), Id(10), Id(12)]
		);

		// Discord's echo of the edit may arrive first; the matching response is still success.
		let request = state
			.request_channel_action(Id(4), Action::PostTag(Id(10), false))
			.unwrap();
		state.apply(Envelope {
			generation: state.generation,
			event: CoreEvent::ThreadChanged {
				guild: Id(2),
				patch: model::ChannelPatch {
					user_limit: Patch::Absent,
					bitrate: Patch::Absent,
					topic: Patch::Absent,
					obfuscated: Patch::Absent,
					slowmode: Patch::Absent,
					id: Id(4),
					name: Patch::Absent,
					icon: Patch::Absent,
					last_message: Patch::Absent,
					parent_id: Patch::Value(Id(3)),
					position: Patch::Absent,
					kind: Patch::Value(11),
					message_count: Patch::Absent,
					tags: Patch::Value(applied(&[11, 12]).unwrap()),
					owner: Patch::Absent,
				},
			},
		});
		thread.tags = applied(&[11, 12]);
		finish(
			&mut state,
			request,
			Ok(Outcome::Post {
				channel: Box::new(thread.clone()),
				details,
			}),
		);
		assert!(state.channel_action_succeeded(Id(4)));

		// Reloading after a failed refresh picks up tags the write already applied.
		let request = state
			.request_channel_action(Id(4), Action::PostLoad)
			.unwrap();
		thread.tags = applied(&[11]);
		finish(
			&mut state,
			request,
			Ok(Outcome::Post {
				channel: Box::new(thread),
				details,
			}),
		);
		let post = state.channel(Id(4)).unwrap();
		assert_eq!(post.tags.as_ref().unwrap().applied, vec![Id(11)]);

		// An archived post's card and the tag filter read its archive row, which follows too.
		let mut archived = state.channel(Id(4)).unwrap().clone();
		state.auth = crate::auth::AuthState::Authenticated;
		state.gateway_connected = true;
		let guild = state.permissions.guilds.get_mut(&Id(2)).unwrap();
		guild.roles.as_mut().unwrap()[0].bits |= model::permissions::READ_MESSAGE_HISTORY;
		state.permissions.clear_cache();
		assert!(state.can_archive(Id(3), model::archives::Kind::Public));
		state.archives = Some(crate::archives::View {
			parent: Id(3),
			guild: Id(2),
			kind: model::archives::Kind::Public,
			before: None,
			request: 0,
			loading: false,
			error: None,
			page: Some(model::archives::Page {
				threads: vec![archived.clone()],
				next: None,
			}),
		});
		let request = state
			.request_channel_action(Id(4), Action::PostTag(Id(12), true))
			.unwrap();
		archived.tags = applied(&[11, 12]);
		finish(
			&mut state,
			request,
			Ok(Outcome::Post {
				channel: Box::new(archived),
				details: PostDetails {
					archived: true,
					..details
				},
			}),
		);
		let page = state.archives.as_ref().unwrap().page.as_ref().unwrap();
		assert_eq!(
			page.threads[0].tags.as_ref().unwrap().applied,
			vec![Id(11), Id(12)]
		);
	}

	#[test]
	fn unmuting_a_followed_post_updates_its_membership() {
		let (mut state, thread, details) = owned_post();
		state.thread_info.entry(Id(4)).or_default().member = Some(model::threads::Member {
			joined: 1,
			muted: true,
			mute_end: None,
		});
		let muted = PostDetails {
			followed: true,
			muted: true,
			..details
		};
		for (action, details) in [
			(Action::PostLoad, muted),
			(
				Action::PostMute(Mute::Unmute),
				PostDetails {
					muted: false,
					..muted
				},
			),
		] {
			let pending = state.request_channel_action(Id(4), action).unwrap();
			finish(
				&mut state,
				pending,
				Ok(Outcome::Post {
					channel: Box::new(thread.clone()),
					details,
				}),
			);
			assert_eq!(state.muted_for_guild_rail(&thread), details.muted);
		}
	}

	/// Discord echoes this client's own rename as a thread update, often before the response.
	#[test]
	fn renaming_a_post_survives_the_echo_of_its_own_rename() {
		let (mut state, thread, details) = owned_post();
		let renamed = "FIXED Videos higher than 1080p?";
		let rename = state
			.request_channel_action(Id(4), Action::PostRename(renamed.into()))
			.unwrap();
		state.apply(Envelope {
			generation: state.generation,
			event: CoreEvent::ThreadChanged {
				guild: Id(2),
				patch: model::ChannelPatch {
					user_limit: Patch::Absent,
					bitrate: Patch::Absent,
					topic: Patch::Absent,
					obfuscated: Patch::Absent,
					slowmode: Patch::Absent,
					id: Id(4),
					name: Patch::Value(renamed.into()),
					icon: Patch::Absent,
					last_message: Patch::Absent,
					parent_id: Patch::Value(Id(3)),
					position: Patch::Absent,
					kind: Patch::Value(11),
					message_count: Patch::Absent,
					tags: Patch::Absent,
					owner: Patch::Absent,
				},
			},
		});
		// The update dropped the loaded details, but the owner may still edit their post.
		assert!(state.can_edit_post(Id(4)));
		let mut updated = thread;
		updated.name = renamed.into();
		finish(
			&mut state,
			rename,
			Ok(Outcome::Post {
				channel: Box::new(updated),
				details,
			}),
		);
		assert!(
			state.channel_action_succeeded(Id(4)),
			"{:?}",
			state.channel_action_status(Id(4))
		);
		assert_eq!(state.channel(Id(4)).unwrap().name, renamed);
		// A same-name update can also carry a newer lock/archive state from another client.
		assert!(state.post_details(Id(4)).is_none());
		assert!(state.can_edit_post(Id(4)));
		let load = state
			.request_channel_action(Id(4), Action::PostLoad)
			.unwrap();
		let updated = state.channel(Id(4)).unwrap().clone();
		finish(
			&mut state,
			load,
			Ok(Outcome::Post {
				channel: Box::new(updated),
				details: PostDetails {
					locked: true,
					..details
				},
			}),
		);
		assert!(state.post_details(Id(4)).unwrap().locked);
	}

	#[test]
	fn renaming_a_post_preserves_a_later_name() {
		let (mut state, mut thread, details) = owned_post();
		let rename = state
			.request_channel_action(Id(4), Action::PostRename("Requested".into()))
			.unwrap();
		state.apply(Envelope {
			generation: state.generation,
			event: CoreEvent::ChannelChanged(model::ChannelPatch {
				user_limit: Patch::Absent,
				bitrate: Patch::Absent,
				topic: Patch::Absent,
				obfuscated: Patch::Absent,
				slowmode: Patch::Absent,
				id: Id(4),
				name: Patch::Value("Later edit".into()),
				icon: Patch::Absent,
				last_message: Patch::Absent,
				parent_id: Patch::Absent,
				position: Patch::Absent,
				kind: Patch::Absent,
				message_count: Patch::Absent,
				tags: Patch::Absent,
				owner: Patch::Absent,
			}),
		});
		thread.name = "Requested".into();
		finish(
			&mut state,
			rename,
			Ok(Outcome::Post {
				channel: Box::new(thread),
				details,
			}),
		);
		assert!(!state.channel_action_succeeded(Id(4)));
		assert_eq!(state.channel(Id(4)).unwrap().name, "Later edit");
		assert!(state.post_details(Id(4)).is_none());
	}

	#[test]
	fn thread_references_reuse_channel_loading_and_require_a_viewable_parent() {
		let mut valid = state();
		valid.selected = Some(Id(3));
		let command = valid.request_channel_reference(Id(2), Id(4)).unwrap();
		assert!(matches!(
			command,
			Command::ChannelAction {
				action: Action::Reference,
				..
			}
		));
		assert!(valid.request_channel_reference(Id(2), Id(4)).is_none());
		finish(
			&mut valid,
			command,
			Ok(Outcome::Channel {
				channel: Box::new(model::Channel {
					user_limit: None,
					bitrate: None,
					topic: None,
					slowmode: 0,
					id: Id(4),
					guild: Some(Id(2)),
					parent_id: Some(Id(3)),
					kind: 11,
					name: "Synthetic thread".into(),
					position: 0,
					recipients: vec![],
					last_message: None,
					icon: None,
					obfuscated: false,
					member_list_id: None,
					tags: None,
					message_count: None,
					owner: None,
				}),
				permissions: None,
			}),
		);
		assert_eq!(valid.channel(Id(4)).unwrap().name, "Synthetic thread");
		assert_eq!(
			valid.channel_reference_name(Id(4)),
			Some("Synthetic thread")
		);
		assert_eq!(valid.archived_thread, Some(Id(4)));
		valid.retire_archived_thread(None);
		assert!(valid.channel(Id(4)).is_none());
		assert_eq!(
			valid.channel_reference_name(Id(4)),
			Some("Synthetic thread")
		);

		let mut state = state();
		state.selected = Some(Id(3));
		let command = state.request_channel_reference(Id(2), Id(4)).unwrap();
		finish(
			&mut state,
			command,
			Ok(Outcome::Channel {
				channel: Box::new(model::Channel {
					user_limit: None,
					bitrate: None,
					topic: None,
					slowmode: 0,
					id: Id(4),
					guild: Some(Id(2)),
					parent_id: Some(Id(99)),
					kind: 11,
					name: "Unknown parent".into(),
					position: 0,
					recipients: vec![],
					last_message: None,
					icon: None,
					obfuscated: false,
					member_list_id: None,
					tags: None,
					message_count: None,
					owner: None,
				}),
				permissions: None,
			}),
		);
		assert!(state.channel(Id(4)).is_none());
		assert!(!state.channel_action_succeeded(Id(4)));
	}

	#[test]
	fn channel_writes_check_access_bounds_queue_failure_and_stale_completions() {
		let mut state = state();
		assert!(state.can_manage_channel(Id(3)));
		for action in [
			Action::Notifications(4),
			Action::Mute(Mute::For(1)),
			Action::Duplicate { name: " ".into() },
			Action::Edit {
				before: Edit {
					name: "general".into(),
					..Edit::default()
				},
				after: Edit {
					name: "valid".into(),
					topic: "x".repeat(1025),
					..Edit::default()
				},
			},
		] {
			assert!(state.request_channel_action(Id(3), action).is_none());
		}
		let pending = state.request_channel_action(Id(3), Action::Load).unwrap();
		assert!(
			state
				.request_channel_action(Id(3), Action::Delete)
				.is_none()
		);
		state.command_rejected(pending);
		assert!(!state.channel_action_pending());
		let pending = state.request_channel_action(Id(3), Action::Load).unwrap();
		state.cancel_channel_action();
		finish(
			&mut state,
			pending,
			Ok(Outcome::Details(Edit {
				name: "late".into(),
				..Edit::default()
			})),
		);
		assert!(state.channel_details(Id(3)).is_none());
		let pending = state
			.request_channel_action(
				Id(3),
				Action::CreateCategory {
					name: "projects".into(),
				},
			)
			.unwrap();
		let mut category = state.channels[0].clone();
		category.id = Id(4);
		category.kind = 4;
		category.name = "projects".into();
		finish(
			&mut state,
			pending,
			Ok(Outcome::Channel {
				channel: Box::new(category),
				permissions: None,
			}),
		);
		assert!(
			state
				.channel(Id(4))
				.is_some_and(|channel| channel.kind == 4)
		);
		state.permissions.guilds.get_mut(&Id(2)).unwrap().owner = Some(Id(9));
		state.permissions.clear_cache();
		assert!(
			state
				.request_channel_action(Id(3), Action::Delete)
				.is_none()
		);
	}
	#[test]
	fn channel_moves_require_a_manageable_category_and_apply_the_confirmed_position() {
		{
			let mut state = state();
			let mut category = state.channels[0].clone();
			category.id = Id(4);
			category.kind = 4;
			category.name = "projects".into();
			state.channels.push(category);
			state.permissions.channels.insert(
				Id(4),
				model::permissions::Channel {
					id: Id(4),
					guild: Id(2),
					overwrites: Some(vec![]),
				},
			);
			state.permissions.clear_cache();
			let action = Action::Move {
				parent: Some(Id(4)),
				position: 2,
				lock_permissions: true,
				shifts: vec![(Id(4), 1)],
			};
			let command = state.request_channel_action(Id(3), action).unwrap();
			finish(&mut state, command, Ok(Outcome::Moved));
			assert_eq!(state.channel(Id(3)).unwrap().parent_id, Some(Id(4)));
			assert_eq!(state.channel(Id(3)).unwrap().position, 2);
			assert_eq!(state.channel(Id(4)).unwrap().position, 1);
		}
		{
			let mut state = state();
			let pending = state.request_channel_action(Id(3), Action::Delete).unwrap();
			let mut renamed = state.channels[0].clone();
			renamed.name = "renamed".into();
			state.observe_channel_action(&CoreEvent::ChannelChanged(model::ChannelPatch {
				user_limit: Patch::Absent,
				bitrate: Patch::Absent,
				topic: Patch::Absent,
				obfuscated: Patch::Absent,
				slowmode: Patch::Absent,
				id: Id(3),
				name: Patch::Value("renamed".into()),
				icon: Patch::Absent,
				last_message: Patch::Absent,
				parent_id: Patch::Absent,
				position: Patch::Absent,
				kind: Patch::Absent,
				message_count: Patch::Absent,
				tags: Patch::Absent,
				owner: Patch::Absent,
			}));
			finish(&mut state, pending, Ok(Outcome::Deleted));
			assert!(state.channel(Id(3)).is_none());
			assert!(state.channel_action_succeeded(Id(3)));
			let mut state = self::state();
			state.channel_actions.details = Some((
				Id(3),
				Edit {
					name: "general".into(),
					..Edit::default()
				},
			));
			let pending = state
				.request_channel_action(
					Id(3),
					Action::Edit {
						before: Edit {
							name: "general".into(),
							..Edit::default()
						},
						after: Edit {
							name: "rename".into(),
							..Edit::default()
						},
					},
				)
				.unwrap();
			state.apply(Envelope {
				generation: state.generation,
				event: CoreEvent::Unavailable(Id(3)),
			});
			finish(
				&mut state,
				pending,
				Ok(Outcome::Channel {
					channel: Box::new(renamed),
					permissions: None,
				}),
			);
			assert!(state.channel(Id(3)).is_none());
		}
	}
	#[test]
	fn timed_mutes_expire_for_delivery_and_matching_gateway_echo_preserves_timer() {
		let mut state = state();
		let setting = crate::notifications::Setting {
			guild: Some(Id(2)),
			muted: Some(false),
			level: Some(0),
			channels: vec![(Id(3), Some(true), Some(3))],
			channel_mute_until: vec![(Id(3), State::permission_time() - 1)],
			..Default::default()
		};
		state
			.apply_notification_preferences(crate::notifications::Event::Settings {
				entries: vec![setting.clone()],
				replace: true,
			})
			.unwrap();
		state
			.apply_notification_preferences(crate::notifications::Event::Presence(Some(false)))
			.unwrap();
		state
			.confirm_channel_mute_timer(Id(3), Some(true), Some(State::permission_time() - 1))
			.unwrap();
		state
			.apply_notification_preferences(crate::notifications::Event::Settings {
				entries: vec![setting.clone()],
				replace: false,
			})
			.unwrap();
		assert_eq!(state.guild_channel_muted(Id(3)), Some(false));
		assert!(state.notification_allowed(Id(3)));
		let mut permanent = setting;
		permanent.channel_mute_until.clear();
		state
			.apply_notification_preferences(crate::notifications::Event::Settings {
				entries: vec![permanent.clone()],
				replace: false,
			})
			.unwrap();
		assert!(!state.notification_allowed(Id(3)));
		state
			.confirm_channel_mute_timer(Id(3), Some(true), Some(State::permission_time() - 1))
			.unwrap();
		state
			.apply_notification_preferences(crate::notifications::Event::Settings {
				entries: vec![permanent],
				replace: true,
			})
			.unwrap();
		assert_eq!(state.guild_channel_muted(Id(3)), Some(true));
		assert!(!state.notification_allowed(Id(3)));
	}

	/// Verify voice channel permission overwrite editing accounts for channel-level VIEW_CHANNEL access.
	#[test]
	fn voice_channel_permission_overwrites_rely_on_channel_access_for_view_channel() {
		use model::permissions as p;
		let mut state = state();
		state.channels[0].kind = 2;
		let guild = state.permissions.guilds.get_mut(&Id(2)).unwrap();
		guild.owner = Some(Id(99));
		guild.roles = Some(vec![
			p::Role {
				id: Id(2),
				bits: 0,
				name: "everyone".into(),
				color: 0,
				secondary_color: None,
				tertiary_color: None,
				position: 0,
				hoist: false,
				managed: false,
			},
			p::Role {
				id: Id(10),
				bits: p::MANAGE_CHANNELS | p::MANAGE_ROLES,
				name: "Manager".into(),
				color: 0,
				secondary_color: None,
				tertiary_color: None,
				position: 1,
				hoist: false,
				managed: false,
			},
		]);
		guild.member = Some(p::Member {
			roles: vec![Id(10)],
			timeout_until: None,
		});
		let before = Edit {
			name: "Private VC".into(),
			overwrites: vec![
				p::Overwrite {
					id: Id(2),
					kind: 0,
					allow: 0,
					deny: p::VIEW_CHANNEL,
				},
				p::Overwrite {
					id: Id(10),
					kind: 0,
					allow: p::VIEW_CHANNEL | p::CONNECT,
					deny: 0,
				},
			],
			..Edit::default()
		};
		state.apply(crate::Envelope {
			generation: state.generation,
			event: crate::Event::Permissions(crate::permissions::Event::Channel {
				channel: Id(3),
				guild: Some(Id(2)),
				overwrites: model::Patch::Value(before.overwrites.clone()),
			}),
		});
		let load = state.request_channel_action(Id(3), Action::Load).unwrap();
		finish(&mut state, load, Ok(Outcome::Details(before.clone())));

		assert!(
			state.can_edit_channel_permission(Id(3), p::VIEW_CHANNEL),
			"user with channel-level VIEW_CHANNEL access must be able to edit VIEW_CHANNEL"
		);

		let mut after = before.clone();
		after.overwrites.push(p::Overwrite {
			id: Id(50),
			kind: 1,
			allow: p::VIEW_CHANNEL,
			deny: 0,
		});
		assert!(
			state
				.request_channel_action(
					Id(3),
					Action::Edit {
						before: before.clone(),
						after
					}
				)
				.is_some(),
			"saving VIEW_CHANNEL overwrite on private voice channel must succeed"
		);
	}

	/// Verify channel settings overwrite fallback allows permission management when snapshot lacks overwrites.
	#[test]
	fn channel_settings_with_manage_roles_overwrite_allows_permission_management_when_snapshot_empty()
	 {
		use model::permissions as p;
		let mut state = state();
		state.channels[0].kind = 2;
		let guild = state.permissions.guilds.get_mut(&Id(2)).unwrap();
		guild.owner = Some(Id(99));
		guild.roles = Some(vec![
			p::Role {
				id: Id(2),
				bits: 0,
				name: "everyone".into(),
				color: 0,
				secondary_color: None,
				tertiary_color: None,
				position: 0,
				hoist: false,
				managed: false,
			},
			p::Role {
				id: Id(10),
				bits: p::MANAGE_CHANNELS,
				name: "Channel Mod".into(),
				color: 0,
				secondary_color: None,
				tertiary_color: None,
				position: 1,
				hoist: false,
				managed: false,
			},
		]);
		guild.member = Some(p::Member {
			roles: vec![Id(10)],
			timeout_until: None,
		});
		let snapshot_overwrites = vec![
			p::Overwrite {
				id: Id(2),
				kind: 0,
				allow: 0,
				deny: p::VIEW_CHANNEL,
			},
			p::Overwrite {
				id: Id(10),
				kind: 0,
				allow: p::VIEW_CHANNEL | p::CONNECT,
				deny: 0,
			},
		];
		state.apply(crate::Envelope {
			generation: state.generation,
			event: crate::Event::Permissions(crate::permissions::Event::Channel {
				channel: Id(3),
				guild: Some(Id(2)),
				overwrites: model::Patch::Value(snapshot_overwrites),
			}),
		});
		assert_eq!(state.permission(Id(3), p::MANAGE_ROLES), Some(false));
		assert!(!state.can_manage_channel_permissions(Id(3)));

		let before = Edit {
			name: "Private VC".into(),
			overwrites: vec![
				p::Overwrite {
					id: Id(2),
					kind: 0,
					allow: 0,
					deny: p::VIEW_CHANNEL,
				},
				p::Overwrite {
					id: Id(10),
					kind: 0,
					allow: p::VIEW_CHANNEL | p::CONNECT | p::MANAGE_ROLES,
					deny: 0,
				},
			],
			..Edit::default()
		};
		let load = state.request_channel_action(Id(3), Action::Load).unwrap();
		finish(&mut state, load, Ok(Outcome::Details(before.clone())));

		assert!(
			state.can_manage_channel_permissions(Id(3)),
			"loaded channel settings with MANAGE_ROLES overwrite must authorize channel permission management"
		);
		state.demo = false;
		state.auth = AuthState::Authenticated;
		assert!(state.lookup_channel_members(Id(3), "ana", vec![]).is_none());
		state.demo = true;
		assert!(
			state.can_edit_channel_permission(Id(3), p::VIEW_CHANNEL),
			"can_edit_channel_permission must pass when loaded details grant MANAGE_ROLES"
		);

		let mut after = before.clone();
		after.overwrites.push(p::Overwrite {
			id: Id(50),
			kind: 1,
			allow: p::VIEW_CHANNEL,
			deny: 0,
		});
		assert!(
			state
				.request_channel_action(
					Id(3),
					Action::Edit {
						before: before.clone(),
						after
					}
				)
				.is_some(),
			"saving channel overwrites must succeed when loaded details grant MANAGE_ROLES"
		);
	}

	#[test]
	fn confirmed_channel_edit_updates_an_existing_channel_without_a_gateway_echo() {
		let mut state = state();
		let load = state.request_channel_action(Id(3), Action::Load).unwrap();
		finish(
			&mut state,
			load,
			Ok(Outcome::Details(Edit {
				name: "general".into(),
				..Edit::default()
			})),
		);
		let command = state
			.request_channel_action(
				Id(3),
				Action::Edit {
					before: Edit {
						name: "general".into(),
						..Edit::default()
					},
					after: Edit {
						name: "renamed".into(),
						..Edit::default()
					},
				},
			)
			.unwrap();
		let mut updated = state.channels[0].clone();
		updated.name = "renamed".into();
		finish(
			&mut state,
			command,
			Ok(Outcome::Channel {
				channel: Box::new(updated),
				permissions: None,
			}),
		);
		assert_eq!(state.channel(Id(3)).unwrap().name, "renamed");
		assert!(state.channel_action_succeeded(Id(3)));
	}

	#[test]
	fn thread_create_matches_existing_starter_message_thread_even_with_divergent_name() {
		let mut state = state();
		let mut starter = crate::tests::message(42);
		starter.channel = Id(3);
		state.timeline.insert(starter, false, false).unwrap();
		let action = Action::CreateThread {
			name: "User Typed Name".into(),
			message: Some(Id(42)),
		};
		let command = state.request_channel_action(Id(3), action).unwrap();
		let mut existing = state.channels[0].clone();
		existing.id = Id(42);
		existing.parent_id = Some(Id(3));
		existing.kind = 11;
		existing.name = "Original Name by Other User".into();
		finish(
			&mut state,
			command,
			Ok(Outcome::Channel {
				channel: Box::new(existing),
				permissions: None,
			}),
		);
		assert!(state.channel(Id(42)).is_some());
		assert!(state.channel_action_succeeded(Id(3)));
		assert_eq!(
			state.channel(Id(42)).unwrap().name,
			"Original Name by Other User"
		);
	}

	#[test]
	fn thread_create_outcome_does_not_overwrite_already_loaded_channel_with_stale_data() {
		let mut state = state();
		let mut starter = crate::tests::message(42);
		starter.channel = Id(3);
		state.timeline.insert(starter, false, false).unwrap();
		let mut current = state.channels[0].clone();
		current.id = Id(42);
		current.parent_id = Some(Id(3));
		current.kind = 11;
		current.name = "Renamed via Gateway".into();
		state.channels.push(current);

		let action = Action::CreateThread {
			name: "Creation Time Name".into(),
			message: Some(Id(42)),
		};
		let command = state.request_channel_action(Id(3), action).unwrap();

		let mut stale = state.channels[0].clone();
		stale.id = Id(42);
		stale.parent_id = Some(Id(3));
		stale.kind = 11;
		stale.name = "Stale Creation Time Name".into();
		finish(
			&mut state,
			command,
			Ok(Outcome::Channel {
				channel: Box::new(stale),
				permissions: None,
			}),
		);
		assert_eq!(state.channel(Id(42)).unwrap().name, "Renamed via Gateway");
		assert!(state.channel_action_succeeded(Id(3)));
	}
}
