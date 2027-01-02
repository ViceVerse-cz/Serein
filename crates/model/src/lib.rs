//! UI-neutral session entities. No filesystem or network dependencies.
pub mod account;
pub mod application_commands;
mod image_sharing;
pub mod polls;
pub mod public_upload;
pub mod registered_games;
pub use image_sharing::ImageShare;
pub mod archives;
mod channel_preferences;
pub mod keybinds;
pub mod messaging_permissions;
pub mod notification_preferences;
pub mod onboarding;
pub mod voice_settings;
pub use channel_preferences::{ChannelPreferences, PreferenceEdit, Shortcut};
pub use keybinds::{CustomBinding, KeyChord, KeybindAction, Keybinds};
pub mod forum;
pub mod gifs;
mod graphics;
pub mod network_bypass;
pub mod threads;
pub use graphics::{GpuPreference, GraphicsApi};
pub use network_bypass::{NetworkBypass, NetworkBypassMode};
mod time_format;
pub use time_format::TimeFormat;
pub mod guild_folders;
pub mod message_options;
pub mod permissions;
mod reading_preferences;
pub mod server_admin;
pub mod server_audit_log;
pub mod server_guide;
pub mod server_integrations;
pub mod server_invites;
pub mod server_roles;
pub mod server_settings;
pub mod server_tools;
pub use reading_preferences::{ReadingPreferences, SpoilerMediaStyle, TextSizes};
mod composer_tweaks;
mod reduce_motion;
pub use composer_tweaks::{
	MAX_TEXT_REPLACE_FIND_CHARS, MAX_TEXT_REPLACE_REPLACEMENT_CHARS, MAX_TEXT_REPLACE_RULES,
	MAX_TEXT_REPLACE_TOTAL_BYTES, TextReplaceRule, UsernameDisplay,
};
pub use reduce_motion::ReduceMotion;
mod cache_preferences;
pub use cache_preferences::*;
pub mod badges;
mod cosmetics;
pub use cosmetics::*;
mod profile;
mod system_messages;
pub use profile::*;
pub use system_messages::{Segment, SystemMessage};
mod attachments;
pub use attachments::*;
mod components;
pub use components::*;
mod embeds;
pub use embeds::*;
mod extra_content;
pub use extra_content::{ExtraContent, ExtraContentPatch, HubEvent, Score};
mod mentions;
pub use mentions::*;
mod stickers;
pub use stickers::*;
mod reactions;
pub use reactions::*;
mod search;
pub use gifs::*;
pub use search::*;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{fmt, str::FromStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(pub u64);
impl fmt::Display for Id {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		self.0.fmt(f)
	}
}
impl FromStr for Id {
	type Err = &'static str;
	fn from_str(s: &str) -> Result<Self, Self::Err> {
		if s.is_empty() || s.len() > 20 || !s.bytes().all(|b| b.is_ascii_digit()) {
			return Err("Invalid Discord ID");
		}
		s.parse::<u64>()
			.ok()
			.filter(|v| *v != 0)
			.map(Self)
			.ok_or("Invalid Discord ID")
	}
}
impl Serialize for Id {
	fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
		s.serialize_str(&self.to_string())
	}
}
impl<'de> Deserialize<'de> for Id {
	fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
		struct IdVisitor;
		impl serde::de::Visitor<'_> for IdVisitor {
			type Value = Id;
			fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
				f.write_str("a Discord ID string")
			}
			fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Id, E> {
				value.parse().map_err(E::custom)
			}
		}
		d.deserialize_str(IdVisitor)
	}
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
	#[serde(default)]
	pub kind: AccountKind,
	/// Set only for message authors with a service-provided webhook_id.
	#[serde(default)]
	pub webhook: bool,
	pub id: Id,
	pub name: String,
	/// Account username from the service, kept only in session memory.
	#[serde(skip)]
	pub username: Option<Box<str>>,
	pub avatar: Option<String>,
	pub discriminator: u16,
	/// Service-supplied server identity displayed beside this user's name.
	#[serde(default, skip_serializing)]
	pub primary_guild: Option<Box<ClanTag>>,
	/// Service-supplied avatar decoration and nameplate; display-only, never persisted.
	#[serde(default, skip)]
	pub cosmetics: Option<Box<Cosmetics>>,
}
impl User {
	/// Copies global identity fields from `global` while preserving server-specific `cosmetics`.
	pub fn sync_global_identity(&mut self, global: &Self) {
		self.kind = global.kind;
		self.webhook = global.webhook;
		self.id = global.id;
		self.name.clone_from(&global.name);
		self.username.clone_from(&global.username);
		self.avatar.clone_from(&global.avatar);
		self.discriminator = global.discriminator;
		self.primary_guild.clone_from(&global.primary_guild);
	}
	pub fn account_label(&self) -> Option<&'static str> {
		match (self.kind, self.webhook) {
			(AccountKind::App, _) => Some("APP"),
			(_, true) => Some("WEBHOOK"),
			// Discord tags every bot as an app; only verified ones add a check mark.
			(AccountKind::VerifiedBot | AccountKind::Bot, _) => Some("APP"),
			_ => None,
		}
	}
	pub fn heap_bytes(&self) -> usize {
		self.name.capacity()
			+ self.username.as_deref().map_or(0, str::len)
			+ self.avatar.as_ref().map_or(0, String::capacity)
			+ self.primary_guild.as_ref().map_or(0, |guild| {
				std::mem::size_of::<ClanTag>()
					+ guild.tag.capacity()
					+ guild.badge.as_ref().map_or(0, String::capacity)
			})
			+ self.cosmetics.as_ref().map_or(0, |cosmetics| {
				std::mem::size_of::<Cosmetics>() + cosmetics.heap_bytes()
			})
	}
	pub fn avatar_key(&self) -> String {
		if let Some(hash) = self
			.avatar
			.as_deref()
			.filter(|hash| valid_avatar_hash(hash))
		{
			format!("{}-{hash}", self.id)
		} else {
			let index = if self.discriminator == 0 {
				(self.id.0 >> 22) % 6
			} else {
				u64::from(self.discriminator % 5)
			};
			format!("default-{index}")
		}
	}
	pub fn avatar_url(&self) -> String {
		let key = self.avatar_key();
		if let Some(index) = key.strip_prefix("default-") {
			format!("https://cdn.discordapp.com/embed/avatars/{index}.png")
		} else {
			let (_, hash) = key.split_once('-').expect("avatar key");
			let ext = if hash.starts_with("a_") { "gif" } else { "png" };
			format!(
				"https://cdn.discordapp.com/avatars/{}/{hash}.{ext}?size=128",
				self.id
			)
		}
	}
}
/// Explicit service metadata, never inferred from a name or a failed profile request.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum AccountKind {
	#[default]
	Human = 0,
	Bot = 1,
	App = 2,
	VerifiedBot = 3,
}
/// Locally remembered account for the switcher: identity only, never a token.
/// Tokens stay in the OS credential store under their own per-account entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedAccount {
	pub id: Id,
	pub name: String,
	/// Global display name, when the account has one.
	pub display: Option<String>,
	pub avatar: Option<String>,
	pub discriminator: u16,
	/// Whether the OS credential store holds this account's own entry. Read-only output of
	/// the roster: writes go through `set_account_token`, so an identity refresh cannot
	/// claim a token exists. Keeps the client from rewriting an entry it already wrote,
	/// which on macOS is an access-controlled operation that can prompt for the keychain.
	pub has_token: bool,
}
/// Bounded roster: enough for people juggling alternates, small enough to stay readable.
pub const MAX_SAVED_ACCOUNTS: usize = 8;
impl SavedAccount {
	pub fn is_valid(&self) -> bool {
		self.id.0 != 0
			&& (1..=64).contains(&self.name.len())
			&& self
				.display
				.as_ref()
				.is_none_or(|display| (1..=64).contains(&display.len()))
			&& self.avatar.as_deref().is_none_or(valid_avatar_hash)
			&& self.discriminator <= 9999
	}
	/// What the switcher shows: display name when set, otherwise the username.
	pub fn label(&self) -> &str {
		self.display
			.as_deref()
			.filter(|display| !display.is_empty())
			.unwrap_or(&self.name)
	}
	/// Roster identity of the account that just signed in. The handle is stored apart from the
	/// display name: the user this client keeps already carries the display name, so the handle
	/// comes from `own`, the loaded profile's handle and display name. A loaded profile is
	/// authoritative, including a removed display name; until it loads the entry keeps what
	/// `previous` knew. An unknown handle is recorded as the display name, so `handle` hides it.
	pub fn identity(
		user: &User,
		own: Option<(&str, Option<&str>)>,
		previous: Option<&SavedAccount>,
	) -> Self {
		let (handle, display) = match own {
			Some((handle, display)) => (Some(handle), display),
			None => (
				previous.map(|saved| saved.name.as_str()),
				previous.and_then(|saved| saved.display.as_deref()),
			),
		};
		let handle = handle.filter(|handle| !handle.is_empty());
		let display = display
			.filter(|display| !display.is_empty())
			.or(handle.is_none().then_some(user.name.as_str()));
		Self {
			id: user.id,
			name: handle.unwrap_or(&user.name).to_owned(),
			display: display.map(str::to_owned),
			avatar: user.avatar.clone(),
			discriminator: user.discriminator,
			has_token: false,
		}
	}
	/// The handle shown under the display name. An entry recorded before the handle was kept
	/// carries the display name twice, so it shows no handle until that account signs in again
	/// and rewrites its entry.
	pub fn handle(&self) -> Option<&str> {
		let display = self
			.display
			.as_deref()
			.filter(|display| !display.is_empty());
		(display != Some(self.name.as_str())).then_some(self.name.as_str())
	}
	/// Avatar lookups and name rows reuse the ordinary user widgets.
	pub fn user(&self) -> User {
		User {
			kind: AccountKind::Human,
			webhook: false,
			id: self.id,
			// Initials fall back to the display name, as for every other avatar.
			name: self.label().to_owned(),
			avatar: self.avatar.clone(),
			discriminator: self.discriminator,
			username: None,
			primary_guild: None,
			cosmetics: None,
		}
	}
	pub fn heap_bytes(&self) -> usize {
		self.name.capacity()
			+ self.display.as_ref().map_or(0, String::capacity)
			+ self.avatar.as_ref().map_or(0, String::capacity)
	}
}
pub fn valid_avatar_hash(hash: &str) -> bool {
	let hash = hash.strip_prefix("a_").unwrap_or(hash);
	hash.len() == 32 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum JoinedTarget {
	Guild(Id),
	Channel(Id),
}
impl JoinedTarget {
	pub fn id(&self) -> Id {
		match self {
			Self::Guild(id) | Self::Channel(id) => *id,
		}
	}
}
#[derive(Clone)]
pub struct InvitePreview {
	pub guild: Option<Id>,
	pub channel: Option<Id>,
	pub embed: Embed,
	/// The server's own description, at most [`MAX_INVITE_ABOUT`] bytes.
	pub about: Option<String>,
	/// The server's validated icon hash, so cards can paint it like a server icon.
	pub guild_icon: Option<String>,
	/// Name of the invited voice or stage channel; such invites render as a voice card.
	pub voice_channel: Option<String>,
}
pub const MAX_INVITE_ABOUT: usize = 1024;
impl InvitePreview {
	pub fn bytes(&self) -> usize {
		size_of::<Self>() - size_of::<Embed>()
			+ self.embed.bytes()
			+ self.about.as_ref().map_or(0, String::capacity)
			+ self.guild_icon.as_ref().map_or(0, String::capacity)
			+ self.voice_channel.as_ref().map_or(0, String::capacity)
	}
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guild {
	/// Service default: 0 = all messages, 1 = mentions; absent/invalid stays unknown.
	pub default_message_notifications: Option<u8>,
	pub stickers: Option<Vec<Sticker>>,
	pub emojis: Option<Vec<CustomEmoji>>,
	pub id: Id,
	pub name: String,
	pub icon: Option<String>,
	/// Banner hash; absent for servers without one.
	pub banner: Option<String>,
	/// Discord `premium_tier`: Server Boost level 0..=3; `None` until the service reports one.
	#[serde(default)]
	pub premium_tier: Option<u8>,
	/// Discord `premium_subscription_count`: boosts currently applied to this server.
	#[serde(default)]
	pub premium_subscription_count: Option<u32>,
	/// Discord `premium_progress_bar_enabled`: owner enabled the Boost Goal bar.
	#[serde(default)]
	pub premium_progress_bar_enabled: Option<bool>,
}
impl Guild {
	/// Boosts everything on sale can buy: Level 3 (14) plus the standalone perks
	/// (33 total). No wire field carries a goal target (verified 2026-12-21 across
	/// the documented guild object, discord-api-types, and the userdoccers guild
	/// reference; docs.discord.food's guild object likewise carries only
	/// `premium_progress_bar_enabled`/`_user_updated_at`, no target), and no field we decode distinguishes the servers Discord shows
	/// a 36 denominator; this mirrors the denominator most servers render.
	/// Servers already past it exceed every known goal, so their bar shows the
	/// bare count instead of a stale `58/33`. Unverified against a goal-setting
	/// payload — see docs/discord-compatibility.md.
	pub const BOOST_GOAL: u32 = 33;
	/// Whether the Boost Goal bar has a denominator left to show: under the goal
	/// it reads `N/33`; at or past it only the current count, with the 🎉 label.
	pub fn boost_goal_pending(&self) -> bool {
		(self.premium_subscription_count.unwrap_or(0)) < Self::BOOST_GOAL
	}
	pub fn bytes(&self) -> usize {
		std::mem::size_of::<Self>()
			+ self.name.capacity()
			+ self.icon.as_ref().map_or(0, String::capacity)
			+ self.banner.as_ref().map_or(0, String::capacity)
			+ self.emojis.as_ref().map_or(0, custom_emoji_bytes)
			+ self.stickers.as_ref().map_or(0, sticker_bytes)
	}
	pub fn icon_key(&self) -> Option<String> {
		self.icon
			.as_deref()
			.filter(|hash| valid_avatar_hash(hash))
			.map(|hash| format!("guild-{}-{hash}", self.id))
	}
	/// Shares the `banner-` media key: guild and user banners use one documented CDN path.
	pub fn banner_key(&self) -> Option<String> {
		self.banner
			.as_deref()
			.filter(|hash| valid_avatar_hash(hash))
			.map(|hash| format!("banner-{}-{hash}", self.id))
	}
}
#[derive(Clone)]
pub struct GuildPatch {
	pub default_message_notifications: Patch<u8>,
	pub id: Id,
	pub name: Patch<String>,
	pub icon: Patch<String>,
	pub banner: Patch<String>,
	pub premium_tier: Patch<u8>,
	pub premium_subscription_count: Patch<u32>,
	pub premium_progress_bar_enabled: Patch<bool>,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
	#[serde(default)]
	pub obfuscated: bool,
	/// Group DM icon hash; absent for groups using the default icon.
	pub icon: Option<String>,
	pub last_message: Option<Id>,
	pub id: Id,
	pub guild: Option<Id>,
	pub parent_id: Option<Id>,
	pub position: i32,
	pub name: String,
	pub kind: u8,
	pub recipients: Vec<User>,
	/// Group DM owner or thread creator; absent when the service omitted it.
	#[serde(default)]
	pub owner: Option<Id>,
	/// Unofficial service member-list identity; absent when permission metadata is missing.
	pub member_list_id: Option<String>,
	/// Thread reply count reported by the service; None for non-threads or unknown.
	pub message_count: Option<u32>,
	/// Voice or stage channel user limit; None when unlimited or unknown.
	pub user_limit: Option<u16>,
	/// Voice or stage channel audio bitrate in bits per second; None for other channels or unknown.
	pub bitrate: Option<u32>,
	/// Text or announcement channel description; None when unset or not shown for this kind.
	#[serde(default)]
	pub topic: Option<String>,
	/// Seconds a member waits between messages here; zero when slowmode is off.
	pub slowmode: u16,
	/// Forum tags offered by a forum or media channel, or applied to one of its posts.
	pub tags: Option<Box<forum::Tags>>,
}
impl Channel {
	pub fn hidden_stub(id: Id, guild: Id, kind: u8, parent_id: Option<Id>, position: i32) -> Self {
		Self {
			id,
			guild: Some(guild),
			kind,
			parent_id,
			position,
			obfuscated: true,
			name: "___hidden___".into(),
			icon: None,
			last_message: None,
			recipients: Vec::new(),
			owner: None,
			member_list_id: None,
			message_count: None,
			user_limit: None,
			bitrate: None,
			topic: None,
			slowmode: 0,
			tags: None,
		}
	}
	pub fn bytes(&self) -> usize {
		size_of::<Self>()
			+ self.name.capacity()
			+ self.tags.as_ref().map_or(0, |tags| tags.bytes())
			+ self.icon.as_ref().map_or(0, String::capacity)
			+ self.member_list_id.as_ref().map_or(0, String::capacity)
			+ self.topic.as_ref().map_or(0, String::capacity)
			+ self.recipients.capacity() * size_of::<User>()
			+ self.recipients.iter().map(User::heap_bytes).sum::<usize>()
	}
	pub fn is_stage(&self) -> bool {
		self.kind == 13
	}
	pub fn is_guild_voice(&self) -> bool {
		matches!(self.kind, 2 | 13)
	}
	pub fn supports_text(&self) -> bool {
		!self.obfuscated && matches!(self.kind, 0..=3 | 5 | 10..=13)
	}
}

pub const MAX_STAGE_TOPIC_CHARS: usize = 120;
pub const MAX_STAGE_INSTANCES: usize = 256;
pub const MAX_STAGE_INSTANCES_BYTES: usize = 64 * 1024;
pub const STAGE_PRIVACY_GUILD_ONLY: u8 = 2;

pub fn valid_stage_topic(topic: &str) -> bool {
	let trimmed = topic.trim();
	!trimmed.is_empty()
		&& trimmed.chars().count() <= MAX_STAGE_TOPIC_CHARS
		&& !trimmed.chars().any(char::is_control)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageInstance {
	pub id: Id,
	pub guild_id: Id,
	pub channel_id: Id,
	pub topic: String,
	pub privacy_level: u8,
}

impl StageInstance {
	pub fn bytes(&self) -> usize {
		size_of::<Self>() + self.topic.capacity()
	}

	pub fn valid(&self) -> bool {
		self.id.0 != 0
			&& self.guild_id.0 != 0
			&& self.channel_id.0 != 0
			&& valid_stage_topic(&self.topic)
	}
}
#[derive(Clone)]
pub struct ChannelPatch {
	pub obfuscated: Patch<bool>,
	pub icon: Patch<String>,
	pub last_message: Patch<Id>,
	pub id: Id,
	pub name: Patch<String>,
	pub parent_id: Patch<Id>,
	pub position: Patch<i32>,
	pub kind: Patch<u8>,
	pub message_count: Patch<u32>,
	/// Null clears a limit; zero arrives as Null.
	pub user_limit: Patch<u16>,
	/// Null clears the bitrate; zero arrives as Null.
	pub bitrate: Patch<u32>,
	/// Null clears the description; an empty one arrives as Null.
	pub topic: Patch<String>,
	/// Null arrives as a zero value.
	pub slowmode: Patch<u16>,
	/// Channel updates carry whole objects, so present tags replace the known ones.
	pub tags: Patch<Box<forum::Tags>>,
	/// Group DM ownership changes; absent when the service omitted it.
	pub owner: Patch<Id>,
}
/// The command invocation that produced an application response message.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Interaction {
	pub user: User,
	/// Bounded command name without the leading slash; empty when the service omitted it.
	#[serde(default)]
	pub command: String,
}
impl Interaction {
	pub fn heap_bytes(&self) -> usize {
		size_of::<Self>() + self.user.heap_bytes() + self.command.capacity()
	}
}
/// The original message a forward copied, from its type-1 `message_reference`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ForwardOrigin {
	/// Absent for a forward from a direct message.
	pub guild: Option<Id>,
	pub channel: Id,
	pub message: Id,
}
impl ForwardOrigin {
	pub fn valid(&self) -> bool {
		self.guild.is_none_or(|id| id.0 != 0) && self.channel.0 != 0 && self.message.0 != 0
	}
}
/// Message flag: this message started a thread, whose thread channel shares its ID.
/// [Documented message flags](https://docs.discord.com/developers/resources/message#message-object)
pub const HAS_THREAD: u64 = 1 << 5;
#[derive(Clone, PartialEq, Eq)]
pub struct Message {
	pub poll: Option<Box<polls::Poll>>,
	pub sticker_items: Vec<Sticker>,
	/// Original outer message flags, retained for interaction submissions.
	pub flags: u64,
	pub ephemeral: bool,
	pub components: Vec<Component>,
	pub application_id: Option<Id>,
	/// Last known counts. None means they have not been loaded yet.
	pub reactions: Option<Vec<Reaction>>,
	pub id: Id,
	pub channel: Id,
	pub author: User,
	/// Role membership supplied with this message.
	pub author_roles: Vec<Id>,
	/// Guild nickname supplied with this message.
	pub author_nick: Option<String>,
	pub content: String,
	pub mentions: Vec<User>,
	/// Session-only service notification metadata; never inferred from message text.
	pub mention_roles: Vec<Id>,
	pub mention_everyone: bool,
	pub suppress_notifications: bool,
	pub edited: bool,
	pub edited_at: Option<i128>,
	pub revision: u64,
	pub nonce: Option<String>,
	/// The replied-to message, or the closed poll of a poll result (type 46).
	pub reply_to: Option<Id>,
	/// Discord message type; 255 denotes an unknown legacy cached type.
	pub kind: u8,
	/// The service explicitly returned a null referenced message, not an unresolved preview.
	pub reply_deleted: bool,
	/// Body is the immutable snapshot attached to a forwarded message.
	pub forwarded: bool,
	/// Where a forwarded snapshot was first sent; absent for older cached rows.
	pub forward_origin: Option<ForwardOrigin>,
	/// The application command invocation this message answers.
	pub interaction: Option<Box<Interaction>>,
	pub unsupported: bool,
	pub extra_content: ExtraContent,
	pub embeds: Vec<Embed>,
	pub embeds_suppressed: bool,
	pub attachments: Vec<Attachment>,
}
impl Message {
	/// A plain-text description, separate from the original service content.
	pub fn system_summary(&self) -> Option<String> {
		self.system_message().map(|system| system.summary())
	}

	/// Styled runs describing a service-generated message, or `None` for user content.
	pub fn system_message(&self) -> Option<SystemMessage> {
		self.system_message_with(|_| None)
	}
	pub fn system_message_with(
		&self,
		lookup: impl Fn(Id) -> Option<User>,
	) -> Option<SystemMessage> {
		system_messages::describe(self, lookup)
	}

	/// Whether the service, not a user, generated this message.
	pub fn is_system(&self) -> bool {
		system_messages::is_system(self.kind)
			|| (self.kind == 69 && self.extra_content.hub.is_some())
	}

	pub fn display_text(&self) -> std::borrow::Cow<'_, str> {
		match self.system_message() {
			Some(system) if system.content_shown || self.content.is_empty() => {
				system.summary().into()
			}
			Some(system) => format!("{}\n{}", system.summary(), self.content).into(),
			None => self.content.as_str().into(),
		}
	}

	pub fn bytes(&self) -> usize {
		size_of::<Self>()
			+ self.extra_content.hub.as_ref().map_or(0, |hub| hub.bytes())
			+ self.poll.as_ref().map_or(0, |poll| poll.bytes())
			+ self.reactions.as_ref().map_or(0, |r| {
				reaction_bytes(r) + r.capacity().saturating_sub(r.len()) * size_of::<Reaction>()
			})
			+ self.content.capacity()
			+ self.author.heap_bytes()
			+ self.interaction.as_ref().map_or(0, |i| i.heap_bytes())
			+ self.author_nick.as_ref().map_or(0, String::capacity)
			+ self.author_roles.capacity() * size_of::<Id>()
			+ mention_bytes(&self.mentions)
			+ self.mention_roles.capacity() * size_of::<Id>()
			+ self.nonce.as_ref().map_or(0, String::capacity)
			+ attachment_bytes(&self.attachments)
			+ self
				.attachments
				.capacity()
				.saturating_sub(self.attachments.len())
				* size_of::<Attachment>()
			+ sticker_bytes(&self.sticker_items)
			+ component_bytes(&self.components)
			+ embed_bytes(&self.embeds)
			+ self.embeds.capacity().saturating_sub(self.embeds.len()) * size_of::<Embed>()
	}
}
pub const MAX_MENTION_ROLES: usize = 100;
pub fn valid_mention_roles(roles: &Vec<Id>) -> bool {
	roles.len() <= MAX_MENTION_ROLES
		&& roles.capacity() <= MAX_MENTION_ROLES
		&& roles
			.iter()
			.enumerate()
			.all(|(index, id)| id.0 != 0 && !roles[..index].contains(id))
}
/// Missing differs from explicit null in partial service updates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Patch<T> {
	#[default]
	Absent,
	Null,
	Value(T),
}
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Patch<T> {
	fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
		Ok(Option::<T>::deserialize(d)?.map_or(Self::Null, Self::Value))
	}
}
#[derive(Clone)]
pub struct MessagePatch {
	pub poll: Patch<Option<Box<polls::Poll>>>,
	pub sticker_items: Patch<Vec<Sticker>>,
	pub flags: Patch<u64>,
	pub components: Patch<Vec<Component>>,
	pub application_id: Patch<Id>,
	pub extra_content: ExtraContentPatch,
	pub reactions: Patch<Vec<Reaction>>,
	pub id: Id,
	pub channel: Id,
	pub content: Patch<String>,
	pub mentions: Patch<Vec<User>>,
	pub edited: Patch<i128>,
	pub embeds: Patch<Vec<Embed>>,
	pub embeds_suppressed: Patch<bool>,
	pub attachments: Patch<Vec<Attachment>>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Freshness {
	Loading,
	Fresh,
	Stale,
	Unavailable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
	Sending,
	Confirmed,
	Rejected,
	Ambiguous,
}

pub const MAX_RICH_ACTIVITIES: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresenceStatus {
	#[default]
	Online,
	Idle,
	DoNotDisturb,
	Invisible,
}
impl PresenceStatus {
	pub const ALL: [Self; 4] = [
		Self::Online,
		Self::Idle,
		Self::DoNotDisturb,
		Self::Invisible,
	];
	pub fn wire(self) -> &'static str {
		match self {
			Self::Online => "online",
			Self::Idle => "idle",
			Self::DoNotDisturb => "dnd",
			Self::Invisible => "invisible",
		}
	}
	pub fn label(self) -> &'static str {
		match self {
			Self::Online => "Online",
			Self::Idle => "Idle",
			Self::DoNotDisturb => "Do Not Disturb",
			Self::Invisible => "Invisible",
		}
	}
	pub fn parse(wire: &str) -> Option<Self> {
		match wire {
			"online" => Some(Self::Online),
			"idle" => Some(Self::Idle),
			"dnd" => Some(Self::DoNotDisturb),
			"invisible" => Some(Self::Invisible),
			_ => None,
		}
	}
}

/// This account's chosen status. Discord settings are authoritative. A local row is only the fallback when that read fails.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnPresence {
	pub status: PresenceStatus,
	pub custom_status: String,
	/// Custom-status clear deadline, unix milliseconds. The gateway presence opcode does not carry it.
	pub expires_at_ms: Option<u64>,
	/// When a timed status (Do Not Disturb) reverts to Online, unix milliseconds. Discord keeps it in
	/// account settings only; the gateway presence opcode does not carry it.
	pub status_expires_at_ms: Option<u64>,
}
impl OwnPresence {
	pub fn valid(&self) -> bool {
		self.custom_status.is_empty() || valid_presence_text(&self.custom_status)
	}
	/// Ends a timed status once `now_ms` reaches its deadline: the status returns to Online, as
	/// Discord does. Returns the status that ended, or `None` when nothing was due or it was Online.
	pub fn expire_status(&mut self, now_ms: u64) -> Option<PresenceStatus> {
		if self
			.status_expires_at_ms
			.is_none_or(|expires| now_ms < expires)
		{
			return None;
		}
		self.status_expires_at_ms = None;
		let ended = std::mem::take(&mut self.status);
		(ended != PresenceStatus::Online).then_some(ended)
	}
}

/// A service image reference, never permission to fetch an arbitrary external URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActivityImage {
	Asset { application: Id, asset: Id },
	Proxy(String),
	Spotify(String),
	Application(Id),
}
impl ActivityImage {
	pub fn valid(&self) -> bool {
		match self {
			Self::Asset { application, asset } => application.0 != 0 && asset.0 != 0,
			Self::Application(id) => id.0 != 0,
			Self::Spotify(id) => id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit()),
			Self::Proxy(path) => valid_activity_proxy_path(path),
		}
	}
	pub fn heap_bytes(&self) -> usize {
		match self {
			Self::Proxy(path) | Self::Spotify(path) => path.capacity(),
			_ => 0,
		}
	}
	pub fn key(&self) -> String {
		match self {
			Self::Asset { application, asset } => format!("activity-{application}-{asset}"),
			Self::Proxy(path) => format!("embed:https://media.discordapp.net/{path}"),
			Self::Application(id) => format!("app-icon-{id}"),
			Self::Spotify(id) => format!("spotify-{id}"),
		}
	}
}

// The source URL within an external proxy reference is opaque data. Its encoded dots
// and slashes are not routing separators, but decoded dot segments must still be rejected.
fn valid_activity_proxy_path(path: &str) -> bool {
	if path.is_empty()
		|| path.len() > 1024
		|| path.starts_with('/')
		|| path
			.chars()
			.any(|c| c.is_control() || c.is_whitespace() || c == '\\')
		|| path.split('/').any(|part| matches!(part, "." | ".."))
		|| path
			.as_bytes()
			.windows(3)
			.any(|part| part.eq_ignore_ascii_case(b"%5c"))
	{
		return false;
	}
	let encoded_separator =
		|part: &[u8]| part.eq_ignore_ascii_case(b"%2e") || part.eq_ignore_ascii_case(b"%2f");
	if !path.as_bytes().windows(3).any(encoded_separator) {
		return true;
	}
	// Confine the encoding exception to the same external-image envelope the worker
	// accepts. Do not relax references to other Discord paths or encoded authorities.
	let Some((hash, source)) = path
		.strip_prefix("external/")
		.and_then(|p| p.split_once('/'))
	else {
		return false;
	};
	if !(16..=256).contains(&hash.len())
		|| !hash
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
	{
		return false;
	}
	let Some((mut scheme, mut source)) = source.split_once('/') else {
		return false;
	};
	if scheme
		.get(..3)
		.is_some_and(|s| s.eq_ignore_ascii_case("%3f"))
	{
		let Some(parts) = source.split_once('/') else {
			return false;
		};
		(scheme, source) = parts;
	}
	let domain = source.split('/').next().unwrap_or_default();
	if !matches!(scheme, "https" | "http")
		|| domain.is_empty()
		|| domain.as_bytes().windows(3).any(encoded_separator)
	{
		return false;
	}
	let bytes = path.as_bytes();
	let (mut index, mut dots) = (0, Some(0));
	while let Some(&byte) = bytes.get(index) {
		let (byte, length) = match bytes.get(index..index + 3) {
			Some(part) if part.eq_ignore_ascii_case(b"%2e") => (b'.', 3),
			Some(part) if part.eq_ignore_ascii_case(b"%2f") => (b'/', 3),
			_ => (byte, 1),
		};
		match byte {
			b'/' => {
				if matches!(dots, Some(1 | 2)) {
					return false;
				}
				dots = Some(0);
			}
			b'.' => dots = dots.map(|n| n + 1),
			_ => dots = None,
		}
		index += length;
	}
	!matches!(dots, Some(1 | 2))
}

/// Bounded activity metadata. Secrets and actions are never retained.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RichActivity {
	pub kind: u8,
	pub name: String,
	pub details: Option<String>,
	pub state: Option<String>,
	/// `assets.large_text`: the artwork caption. Music players put the album here.
	pub large_text: Option<String>,
	pub image: Option<ActivityImage>,
	pub small_image: Option<ActivityImage>,
	/// Unix milliseconds, as supplied by the activity producer.
	pub started_at: Option<u64>,
	/// Activity end in Unix milliseconds; may be present without a start for a countdown.
	pub ends_at: Option<u64>,
}
pub const MAX_ACTIVITY_TIMESTAMP: u64 = 9_007_199_254_740_991;
impl RichActivity {
	pub fn valid(&self) -> bool {
		matches!(self.kind, 0..=3 | 5)
			&& valid_presence_text(&self.name)
			&& self.details.as_deref().is_none_or(valid_presence_text)
			&& self.state.as_deref().is_none_or(valid_presence_text)
			&& self.large_text.as_deref().is_none_or(valid_presence_text)
			&& self.image.as_ref().is_none_or(ActivityImage::valid)
			&& self.small_image.as_ref().is_none_or(ActivityImage::valid)
			&& self
				.started_at
				.is_none_or(|at| at <= MAX_ACTIVITY_TIMESTAMP)
			&& self.ends_at.is_none_or(|end| {
				end <= MAX_ACTIVITY_TIMESTAMP && self.started_at.is_none_or(|start| end > start)
			})
	}
	pub fn heap_bytes(&self) -> usize {
		self.name.capacity()
			+ self.details.as_ref().map_or(0, String::capacity)
			+ self.state.as_ref().map_or(0, String::capacity)
			+ self.large_text.as_ref().map_or(0, String::capacity)
			+ self.image.as_ref().map_or(0, ActivityImage::heap_bytes)
			+ self
				.small_image
				.as_ref()
				.map_or(0, ActivityImage::heap_bytes)
	}
	pub fn summary(&self) -> String {
		let verb = match self.kind {
			0 => "Playing",
			1 => "Streaming",
			2 => "Listening to",
			3 => "Watching",
			5 => "Competing in",
			_ => return self.name.clone(),
		};
		format!("{verb} {}", self.name)
	}
}

fn valid_presence_text(text: &str) -> bool {
	!text.is_empty()
		&& text.len() <= 512
		&& text.chars().count() <= 128
		&& text.trim() == text
		&& !text.chars().any(char::is_control)
}

/// Fixed-size client session flags for an already-loaded user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClientPlatforms {
	pub desktop: bool,
	pub mobile: bool,
	pub web: bool,
	pub vr: bool,
}

impl ClientPlatforms {
	pub fn any(self) -> bool {
		self.desktop || self.mobile || self.web || self.vr
	}
}

/// Complete, bounded presence values for an already-loaded user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberPresence {
	pub user: Id,
	pub status: Option<String>,
	pub custom_status: Option<String>,
	pub activities: Vec<RichActivity>,
	pub clients: ClientPlatforms,
}

impl MemberPresence {
	pub fn valid(&self) -> bool {
		self.user.0 != 0
			&& self
				.status
				.as_deref()
				.is_none_or(|status| matches!(status, "online" | "idle" | "dnd" | "offline"))
			&& self
				.custom_status
				.as_deref()
				.is_none_or(valid_presence_text)
			&& self.activities.len() <= MAX_RICH_ACTIVITIES
			&& self.activities.iter().all(RichActivity::valid)
	}
	pub fn heap_bytes(&self) -> usize {
		self.status.as_ref().map_or(0, String::capacity)
			+ self.custom_status.as_ref().map_or(0, String::capacity)
			+ self.activities.capacity() * size_of::<RichActivity>()
			+ self
				.activities
				.iter()
				.map(RichActivity::heap_bytes)
				.sum::<usize>()
	}
}

/// Only the active member pane is retained; group rows and unloaded slots remain None.
#[derive(Clone)]
pub struct Member {
	pub roles: Vec<Id>,
	pub user: User,
	pub nick: Option<String>,
	pub status: Option<String>,
	/// Custom status text with any unicode emoji; bounded, never a rich activity.
	pub custom_status: Option<String>,
	pub activities: Vec<RichActivity>,
	pub clients: ClientPlatforms,
}
impl Member {
	pub fn valid(&self) -> bool {
		self.user.id.0 != 0
			&& self
				.status
				.as_deref()
				.is_none_or(|status| matches!(status, "online" | "idle" | "dnd" | "offline"))
			&& self
				.custom_status
				.as_deref()
				.is_none_or(valid_presence_text)
			&& self.activities.len() <= MAX_RICH_ACTIVITIES
			&& self.activities.iter().all(RichActivity::valid)
	}
	/// Drops presence details this client cannot show, keeping the member row itself.
	pub fn sanitize_presence(&mut self) {
		if self
			.status
			.as_deref()
			.is_some_and(|status| !matches!(status, "online" | "idle" | "dnd" | "offline"))
		{
			self.status = None;
		}
		if self
			.custom_status
			.as_deref()
			.is_some_and(|text| !valid_presence_text(text))
		{
			self.custom_status = None;
		}
		self.activities.retain(RichActivity::valid);
		self.activities.truncate(MAX_RICH_ACTIVITIES);
	}
	pub fn bytes(&self) -> usize {
		size_of::<Self>()
			+ self.roles.capacity() * size_of::<Id>()
			+ self.user.heap_bytes()
			+ self.nick.as_ref().map_or(0, String::capacity)
			+ self.status.as_ref().map_or(0, String::capacity)
			+ self.custom_status.as_ref().map_or(0, String::capacity)
			+ self.activities.capacity() * size_of::<RichActivity>()
			+ self
				.activities
				.iter()
				.map(RichActivity::heap_bytes)
				.sum::<usize>()
	}
}
#[derive(Clone)]
pub enum MemberSlot {
	Person(Member),
	/// Gateway group id: role snowflake, "online", or "offline".
	Group(String),
}

impl MemberSlot {
	pub fn bytes(&self) -> usize {
		match self {
			Self::Person(member) => member.bytes(),
			Self::Group(id) => id.capacity(),
		}
	}
}

#[derive(Clone)]
pub struct MemberList {
	pub guild: Option<Id>,
	pub channel: Id,
	pub request: u64,
	/// Absolute index of `slots[0]`.
	pub start: usize,
	/// Contiguous window. None is a hole. At most 200 entries.
	pub slots: Vec<Option<MemberSlot>>,
	pub total: u64,
	/// Guild channel lazy list. Scrollbar length is `total`. DMs and threads are false and scroll `slots.len()`.
	pub lazy: bool,
	pub freshness: Freshness,
	/// id -> count from the update's top-level groups array. At most MAX_ROLES + 2.
	pub groups: Vec<(String, u64)>,
	/// Ranges last requested for a lazy guild list.
	pub ranges: Vec<[usize; 2]>,
}

impl MemberList {
	pub fn slot_bytes(&self) -> usize {
		self.slots.iter().flatten().map(MemberSlot::bytes).sum()
	}
}

#[cfg(test)]
mod presence_tests {
	use super::*;

	#[test]
	fn own_presence_bounds_unicode_and_allows_explicit_clear() {
		let mut presence = OwnPresence::default();
		assert!(presence.valid());
		assert_eq!(
			PresenceStatus::ALL.map(PresenceStatus::wire),
			["online", "idle", "dnd", "invisible"]
		);
		for text in [
			" x".into(),
			"x ".into(),
			"line\nfeed".into(),
			"\0".into(),
			"x".repeat(129),
			"🦀".repeat(129),
		] {
			presence.custom_status = text;
			assert!(!presence.valid());
		}
		presence.custom_status = "🦀".repeat(128);
		assert!(presence.valid());
		assert_eq!(presence.custom_status.len(), 512);
		presence.custom_status.clear();
		assert!(presence.valid());
	}

	#[test]
	fn timed_status_returns_to_online_only_once_due() {
		let mut presence = OwnPresence {
			status: PresenceStatus::DoNotDisturb,
			custom_status: "Heads down".into(),
			status_expires_at_ms: Some(1_000),
			..Default::default()
		};
		assert_eq!(presence.expire_status(999), None);
		assert_eq!(presence.status, PresenceStatus::DoNotDisturb);
		assert_eq!(
			presence.expire_status(1_000),
			Some(PresenceStatus::DoNotDisturb)
		);
		assert_eq!(presence.status, PresenceStatus::Online);
		assert_eq!(presence.status_expires_at_ms, None);
		assert_eq!(presence.custom_status, "Heads down");
		assert_eq!(presence.expire_status(u64::MAX), None);
	}

	#[test]
	fn rich_presence_validates_retained_fields_and_accounts_for_allocations() {
		let activity = RichActivity {
			kind: 0,
			name: "Synthetic".into(),
			details: Some("Level 2".into()),
			state: Some("In a party".into()),
			large_text: None,
			image: None,
			small_image: None,
			ends_at: None,
			started_at: None,
		};
		let mut presence = MemberPresence {
			user: Id(2),
			status: None,
			custom_status: None,
			activities: vec![activity.clone(); MAX_RICH_ACTIVITIES],
			clients: ClientPlatforms::default(),
		};
		assert!(presence.valid());
		assert_eq!(
			presence.heap_bytes(),
			presence.activities.capacity() * size_of::<RichActivity>()
				+ presence
					.activities
					.iter()
					.map(RichActivity::heap_bytes)
					.sum::<usize>()
		);
		presence.activities.push(activity.clone());
		assert!(!presence.valid());
		for text in [
			"",
			" padded",
			"control\n",
			&"x".repeat(129),
			&"🌙".repeat(129),
		] {
			let mut invalid = activity.clone();
			invalid.name = text.into();
			assert!(!invalid.valid());
			invalid.name = activity.name.clone();
			invalid.details = Some(text.into());
			assert!(!invalid.valid());
			invalid.details = None;
			invalid.state = Some(text.into());
			assert!(!invalid.valid());
		}
		for kind in [4, 6, 255] {
			assert!(
				!RichActivity {
					kind,
					..activity.clone()
				}
				.valid()
			);
		}
		let mut allocated = activity;
		allocated.name.reserve(100);
		let mut path = String::from("external/synthetic-hash-01/https/example.com/art.png");
		path.reserve(2048);
		allocated.image = Some(ActivityImage::Proxy(path));
		let mut small_path = String::from("external/synthetic-small/https/example.com/badge.png");
		small_path.reserve(1024);
		allocated.small_image = Some(ActivityImage::Proxy(small_path));
		assert!(allocated.valid());
		assert_eq!(
			allocated.heap_bytes(),
			allocated.name.capacity()
				+ allocated.details.as_ref().unwrap().capacity()
				+ allocated.state.as_ref().unwrap().capacity()
				+ allocated.image.as_ref().unwrap().heap_bytes()
				+ allocated.small_image.as_ref().unwrap().heap_bytes()
		);
		allocated.started_at = Some(MAX_ACTIVITY_TIMESTAMP);
		assert!(allocated.valid());
		allocated.started_at = Some(MAX_ACTIVITY_TIMESTAMP + 1);
		assert!(!allocated.valid());
		allocated.started_at = None;
		allocated.ends_at = Some(1000);
		assert!(allocated.valid());
		allocated.started_at = Some(1000);
		assert!(!allocated.valid());
		allocated.started_at = None;
		allocated.ends_at = Some(MAX_ACTIVITY_TIMESTAMP + 1);
		assert!(!allocated.valid());
		allocated.ends_at = None;
		allocated.small_image = Some(ActivityImage::Proxy("external/../secret".into()));
		assert!(!allocated.valid());
	}

	#[test]
	fn activity_image_keys_preserve_only_bounded_service_references() {
		for (image, key) in [
			(
				ActivityImage::Asset {
					application: Id(10),
					asset: Id(20),
				},
				"activity-10-20",
			),
			(ActivityImage::Application(Id(10)), "app-icon-10"),
			(
				ActivityImage::Proxy("external/synthetic-hash-01/https/example.com/art.png".into()),
				"embed:https://media.discordapp.net/external/synthetic-hash-01/https/example.com/art.png",
			),
		] {
			assert!(image.valid());
			assert_eq!(image.key(), key);
		}
		assert!(!ActivityImage::Application(Id(0)).valid());
		assert!(
			!ActivityImage::Asset {
				application: Id(1),
				asset: Id(0)
			}
			.valid()
		);
		assert!(!ActivityImage::Proxy("external/../secret".into()).valid());
		assert!(!ActivityImage::Proxy("x".repeat(1025)).valid());
		for path in [
			"external/abcdefghijklmnopqrstuvwxyzABCDEFG/https/example.com/art/%2e%2E/secret.png",
			"external/abcdefghijklmnopqrstuvwxyzABCDEFG/https/example.com/art%2F..%2fsecret.png",
			"external/abcdefghijklmnopqrstuvwxyzABCDEFG/https/example.com/art%5csecret.png",
			"external/abcdefghijklmnopqrstuvwxyzABCDEFG/https/example%2ecom/art.png",
			"external/abcdefghijklmnopqrstuvwxyzABCDEFG/%3Fv%3D4/file/example.com/art%2Epng",
			"attachments/1/2/art%2Fsecret.png",
		] {
			assert!(!ActivityImage::Proxy(path.into()).valid(), "{path}");
		}
	}
}

#[cfg(test)]
mod roster_identity_tests {
	use super::*;

	fn user(name: &str) -> User {
		User {
			id: Id(2),
			name: name.into(),
			avatar: None,
			webhook: false,
			kind: AccountKind::Human,
			discriminator: 0,
			username: None,
			primary_guild: None,
			cosmetics: None,
		}
	}

	#[test]
	fn a_roster_entry_keeps_the_handle_apart_from_the_display_name() {
		// The user this client keeps already carries the display name, so a roster entry built
		// from it alone showed that name on both switcher lines.
		let user = user("Display name");
		let saved = SavedAccount::identity(&user, Some(("handle", Some("Display name"))), None);
		assert_eq!(
			(saved.name.as_str(), saved.label()),
			("handle", "Display name")
		);
		assert_eq!(saved.user().name, "Display name");
		assert!(saved.is_valid());
		// Regression: before the own profile loads, the display name is never shown as a handle.
		let pending = SavedAccount::identity(&user, None, None);
		assert_eq!((pending.label(), pending.handle()), ("Display name", None));
		assert!(pending.is_valid());
		// Until it loads, a known entry keeps its handle and display name.
		let kept = SavedAccount::identity(&user, None, Some(&saved));
		assert_eq!(
			(kept.label(), kept.handle()),
			("Display name", Some("handle"))
		);
		// Regression: a loaded profile without a display name clears the saved one.
		let plain = SavedAccount::identity(&user, Some(("handle", None)), Some(&saved));
		assert_eq!((plain.label(), plain.display.as_deref()), ("handle", None));
		assert_eq!(plain.handle(), Some("handle"));
		assert_eq!(saved.handle(), Some("handle"));
		// A row written before the handle was kept names the account once, never twice.
		let stale = SavedAccount {
			name: "Display name".into(),
			display: Some("Display name".into()),
			..saved
		};
		assert_eq!(stale.handle(), None);
		assert_eq!(stale.label(), "Display name");
	}
}

#[cfg(test)]
mod boost_goal_tests {
	use super::*;

	fn guild(boosts: Option<u32>) -> Guild {
		Guild {
			default_message_notifications: None,
			stickers: None,
			emojis: None,
			id: Id(1),
			name: "Synthetic".into(),
			icon: None,
			banner: None,
			premium_tier: Some(3),
			premium_subscription_count: boosts,
			premium_progress_bar_enabled: Some(true),
		}
	}

	#[test]
	fn boost_goal_stays_pending_only_below_the_goal() {
		// Regression (#1594): a 58-boost server rendered "58/33 Boosts". Past the
		// goal the bar drops the denominator; an unknown count reads as zero.
		assert!(guild(Some(0)).boost_goal_pending());
		assert!(guild(Some(32)).boost_goal_pending());
		assert!(guild(None).boost_goal_pending());
		assert!(!guild(Some(33)).boost_goal_pending());
		assert!(!guild(Some(58)).boost_goal_pending());
	}
}

#[cfg(test)]
mod notification_metadata_tests {
	use super::*;
	#[test]
	fn role_mentions_bound_identity_count_and_reserved_allocation() {
		assert!(valid_mention_roles(&Vec::new()));
		assert!(valid_mention_roles(&(1..=100).map(Id).collect()));
		assert!(!valid_mention_roles(&vec![Id(0)]));
		assert!(!valid_mention_roles(&vec![Id(1), Id(1)]));
		assert!(!valid_mention_roles(&(1..=101).map(Id).collect()));
		assert!(!valid_mention_roles(&Vec::with_capacity(101)));
	}
}
