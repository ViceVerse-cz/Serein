//! Discord wire DTOs. JSON values never become application state.
pub mod activity_sessions;
pub mod activity_sharing;
pub mod application_commands;
pub mod archives;
mod attachments;
pub mod badges;
pub mod collectibles;
mod diagnostics;
mod embeds;
pub mod emoji_frecency;
mod extra_content;
pub mod forum;
pub mod gif_favorites;
pub mod gifs;
pub mod group_actions;
pub mod guild_folders;
pub mod invites;
mod lossy;
pub mod messaging_permissions;
pub mod notifications;
pub mod onboarding;
pub mod permissions;
pub mod pins;
pub mod polls;
pub mod presence;
pub mod profile;
mod reactions;
pub mod read_state;
pub mod ready;
pub mod relationships;
pub mod rpc;
pub mod search;
pub mod server_admin;
pub mod server_audit_log;
pub mod server_guide;
pub mod server_integrations;
pub mod server_invites;
pub mod server_roles;
pub mod server_settings;
pub mod server_tools;
pub mod settings_update;
pub mod spotify;
pub mod stickers;
pub mod stream;
pub mod thread_members;
pub mod threads;
pub mod typing;
use attachments::AttachmentList;
use embeds::EmbedList;
use model::{Channel, Guild, Id, Message, MessagePatch, Patch, User};
pub use reactions::{
	GuildEmojisUpdate, ReactionBatch, ReactionDelta, ReactionEmojiTarget, ReactionTarget,
};
use serde::Deserialize;
use serde_json::value::RawValue;

#[derive(Deserialize, Debug, PartialEq, Eq)]
#[serde(try_from = "String")]
pub struct Timestamp(i128);
impl Timestamp {
	pub fn unix_ms(&self) -> Option<i64> {
		i64::try_from(self.0 / 1_000_000).ok()
	}
}
impl TryFrom<String> for Timestamp {
	type Error = &'static str;
	fn try_from(value: String) -> Result<Self, Self::Error> {
		time::OffsetDateTime::parse(&value, &time::format_description::well_known::Rfc3339)
			.map(|t| Self(t.unix_timestamp_nanos()))
			.map_err(|_| "Invalid service timestamp")
	}
}
pub const MAX_WIRE: usize = 4 * 1024 * 1024;
/// A normal account's READY carries every joined server's channels, roles, emojis and settings,
/// and legitimately exceeds the per-event/REST bound. Retained projections keep their own limits.
pub const MAX_GATEWAY_WIRE: usize = 64 * 1024 * 1024;
#[derive(Debug, thiserror::Error)]
#[error("Unsupported or oversized Discord payload")]
pub struct DecodeError;
pub fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, DecodeError> {
	decode_limited(bytes, MAX_WIRE)
}
/// Whole Gateway packets and login snapshots (READY, READY_SUPPLEMENTAL).
pub fn decode_gateway<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, DecodeError> {
	decode_limited(bytes, MAX_GATEWAY_WIRE)
}
fn decode_limited<T: serde::de::DeserializeOwned>(
	bytes: &[u8],
	limit: usize,
) -> Result<T, DecodeError> {
	if bytes.len() > limit {
		return Err(DecodeError);
	}
	serde_json::from_slice(bytes).map_err(|_| DecodeError)
}
#[derive(Clone, Deserialize)]
pub struct UserDto {
	#[serde(default)]
	pub premium_type: model::Patch<u8>,
	pub id: Id,
	pub username: String,
	#[serde(default)]
	pub global_name: Option<String>,
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub bot: bool,
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub public_flags: u64,
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub flags: u64,
	#[serde(default)]
	pub avatar: Option<String>,
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub discriminator: String,
	#[serde(default)]
	pub primary_guild: Option<PrimaryGuildDto>,
	/// Older normal-session payloads duplicated `primary_guild` under this name.
	#[serde(default)]
	pub clan: Option<PrimaryGuildDto>,
	#[serde(default)]
	pub avatar_decoration_data: collectibles::DecorationField,
	#[serde(default)]
	pub collectibles: collectibles::CollectiblesField,
	#[serde(default)]
	pub display_name_styles: collectibles::NameStyleField,
	/// Only the signed-in account's own payloads (READY, USER_UPDATE) carry these.
	#[serde(default)]
	pub verified: Option<bool>,
	/// Presence only; the number itself is never retained.
	#[serde(default)]
	pub phone: Patch<serde::de::IgnoredAny>,
}
#[derive(Clone, Deserialize)]
pub struct PrimaryGuildDto {
	pub identity_guild_id: Option<Id>,
	pub identity_enabled: Option<bool>,
	pub tag: Option<String>,
	pub badge: Option<String>,
}
impl PrimaryGuildDto {
	fn into_model(self) -> Option<model::ClanTag> {
		let tag = self.tag?;
		if self.identity_enabled == Some(false)
			|| tag.trim().is_empty()
			|| tag.chars().count() > 4
			|| tag.len() > 16
		{
			return None;
		}
		Some(model::ClanTag {
			guild: self.identity_guild_id?,
			tag,
			badge: self.badge.filter(|hash| model::valid_avatar_hash(hash)),
		})
	}
}
impl UserDto {
	/// The account checks server verification levels require of the signed-in user.
	pub fn account_gate(&self) -> model::onboarding::AccountGate {
		model::onboarding::AccountGate {
			email_verified: self.verified,
			phone: match self.phone {
				Patch::Absent => None,
				Patch::Null => Some(false),
				Patch::Value(_) => Some(true),
			},
		}
	}
	pub fn into_model(self) -> User {
		let primary_guild = self
			.primary_guild
			.and_then(PrimaryGuildDto::into_model)
			.or_else(|| self.clan.and_then(PrimaryGuildDto::into_model))
			.map(Box::new);
		let cosmetics = collectibles::cosmetics(
			self.avatar_decoration_data,
			self.collectibles,
			self.display_name_styles,
		);
		let username = self.username.chars().take(128).collect::<String>();
		User {
			kind: if self.bot && (self.public_flags | self.flags) & (1 << 16) != 0 {
				model::AccountKind::VerifiedBot
			} else if self.bot {
				model::AccountKind::Bot
			} else {
				model::AccountKind::Human
			},
			id: self.id,
			name: self
				.global_name
				.map_or_else(|| username.clone(), |name| name.chars().take(128).collect()),
			username: (!username.is_empty()).then(|| username.into_boxed_str()),
			avatar: self.avatar.filter(|hash| model::valid_avatar_hash(hash)),
			webhook: false,
			discriminator: self
				.discriminator
				.parse::<u16>()
				.ok()
				.filter(|n| *n <= 9999)
				.unwrap_or(0),
			primary_guild,
			cosmetics,
		}
	}
}
#[derive(Deserialize)]
pub struct ChannelDto {
	#[serde(default)]
	pub icon: Option<String>,
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub flags: u64,
	#[serde(default)]
	pub last_message_id: Option<Id>,
	pub id: Id,
	#[serde(default)]
	pub guild_id: Option<Id>,
	#[serde(default)]
	pub parent_id: Option<Id>,
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub position: i32,
	#[serde(default)]
	pub name: Option<String>,
	#[serde(rename = "type")]
	pub kind: u8,
	/// An unreadable recipient is dropped without losing the conversation.
	#[serde(default, deserialize_with = "lossy::recipients")]
	pub recipients: Vec<UserDto>,
	/// Group DM owner or thread creator; absent for other channel kinds.
	#[serde(default)]
	pub owner_id: Option<Id>,
	/// READY's deduplicated form of `recipients`: IDs into its top-level `users`.
	#[serde(default, deserialize_with = "lossy::recipient_ids")]
	pub recipient_ids: Vec<Id>,
	#[serde(default)]
	pub permission_overwrites: Option<Vec<Overwrite>>,
	#[serde(default)]
	pub message_count: Option<u32>,
	/// Zero means unlimited.
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub user_limit: u32,
	/// Voice and stage channels only; zero means unknown.
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub bitrate: u32,
	/// Description of text and announcement channels; forums use it for post guidelines.
	#[serde(default)]
	pub topic: Option<String>,
	/// Slowmode seconds; zero means off.
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub rate_limit_per_user: u32,
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub is_message_request: bool,
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub is_spam: bool,
	#[serde(default)]
	pub available_tags: Option<forum::TagList>,
	#[serde(default)]
	pub applied_tags: Option<forum::AppliedTags>,
	#[serde(default)]
	pub default_reaction_emoji: Option<forum::DefaultReaction>,
	#[serde(default)]
	pub default_forum_layout: Option<u8>,
	#[serde(default)]
	pub default_sort_order: Option<u8>,
	#[serde(default)]
	pub default_tag_setting: Option<String>,
	/// The account's membership, embedded in joined thread objects.
	#[serde(default, deserialize_with = "threads::lenient")]
	pub member: Option<threads::ThreadMember>,
	#[serde(default, deserialize_with = "threads::lenient")]
	pub thread_metadata: Option<threads::ThreadMetadata>,
}
const CHANNEL_FLAG_SPAM: u64 = 1 << 5;
/// Server Guide resources, which Discord keeps out of the channel list (unofficial flag).
const CHANNEL_FLAG_RESOURCE: u64 = 1 << 7;
/// A server's "space", an activity surface with its own page in Discord's client. It arrives as
/// a channel but Discord never lists it as one (unofficial, observed 2026-12-22).
pub(crate) const CHANNEL_SPACE: u8 = 20;
impl ChannelDto {
	/// A channel this account must not see: a hidden placeholder or a server's space.
	pub fn is_obfuscated(&self) -> bool {
		self.flags & (1 << 17) != 0 || self.kind == CHANNEL_SPACE
	}
	pub fn is_stub(&self) -> bool {
		self.kind != CHANNEL_SPACE && !matches!(self.kind, 10..=12) && self.flags & (1 << 17) != 0
	}
	pub fn is_resource(&self) -> bool {
		self.flags & CHANNEL_FLAG_RESOURCE != 0
	}

	fn spam_folder(&self) -> bool {
		self.is_spam || self.flags & CHANNEL_FLAG_SPAM != 0
	}

	/// Membership and archive metadata of a thread; `None` for other channels.
	pub fn thread_change(&self) -> Option<model::threads::Change> {
		matches!(self.kind, 10..=12).then(|| model::threads::Change {
			id: self.id,
			member: self
				.member
				.as_ref()
				.map_or(Patch::Absent, |member| Patch::Value(member.into_model())),
			meta: self
				.thread_metadata
				.as_ref()
				.map(threads::ThreadMetadata::meta),
			// A whole thread object always states its flags.
			pinned: Some(model::threads::pinned(self.flags)),
		})
	}

	pub fn pending_message_request(&self) -> bool {
		self.guild_id.is_none() && self.kind == 1 && self.is_message_request && !self.spam_folder()
	}

	pub fn pending_spam_direct(&self) -> bool {
		self.guild_id.is_none() && self.kind == 1 && self.spam_folder()
	}

	pub fn into_model(self) -> Channel {
		if self.is_stub()
			&& let Some(guild) = self.guild_id
		{
			return Channel::hidden_stub(self.id, guild, self.kind, self.parent_id, self.position);
		}
		let recipients: Vec<_> = self
			.recipients
			.into_iter()
			.take(64)
			.map(UserDto::into_model)
			.collect();
		Channel {
			obfuscated: false,
			icon: self.icon.filter(|hash| model::valid_avatar_hash(hash)),
			last_message: self.last_message_id,
			id: self.id,
			guild: self.guild_id,
			parent_id: self.parent_id,
			position: self.position,
			name: self.name.unwrap_or_else(|| {
				recipients
					.iter()
					.map(|u| u.name.as_str())
					.collect::<Vec<_>>()
					.join(", ")
			}),
			tags: forum::tags(
				self.kind,
				self.available_tags,
				self.applied_tags,
				self.flags,
				forum::Defaults {
					reaction: self.default_reaction_emoji,
					layout: self.default_forum_layout,
					sort: self.default_sort_order,
					tag_setting: self.default_tag_setting,
				},
			),
			kind: self.kind,
			recipients,
			owner: self.owner_id,
			obfuscated: false,
			member_list_id: None,
			message_count: self.message_count,
			user_limit: user_limit(self.user_limit),
			bitrate: bitrate(self.bitrate),
			topic: self
				.topic
				.filter(|_| matches!(self.kind, 0 | 5))
				.and_then(channel_topic),
			slowmode: slowmode(self.rate_limit_per_user),
		}
	}
}
/// Channel descriptions hold at most 1024 characters; blank ones count as unset.
fn channel_topic(topic: String) -> Option<String> {
	let topic: String = topic.trim().chars().take(1024).collect();
	(!topic.is_empty()).then_some(topic)
}
/// [Documented](https://docs.discord.com/developers/resources/channel#channel-object) voice
/// limits stay within 0..=10000; zero and anything unrepresentable mean unlimited.
fn user_limit(limit: u32) -> Option<u16> {
	u16::try_from(limit).ok().filter(|limit| *limit > 0)
}
/// [Documented](https://docs.discord.com/developers/resources/channel#channel-object) voice
/// bitrates are at least 8000 bits per second; zero means the service sent none.
fn bitrate(bits: u32) -> Option<u32> {
	(bits > 0).then_some(bits)
}
/// [Documented](https://docs.discord.com/developers/resources/channel#channel-object) slowmode
/// stays within 0..=21600 seconds; anything beyond is held to that ceiling.
fn slowmode(seconds: u32) -> u16 {
	seconds.min(21600) as u16
}
#[derive(Deserialize)]
pub struct ChannelPatchDto {
	#[serde(default)]
	pub icon: Patch<String>,
	#[serde(default)]
	pub last_message_id: Patch<Id>,
	pub id: Id,
	#[serde(default)]
	pub name: Patch<String>,
	#[serde(default)]
	pub parent_id: Patch<Id>,
	#[serde(default)]
	pub position: Patch<i32>,
	#[serde(rename = "type", default)]
	pub kind: Patch<u8>,
	#[serde(default)]
	pub owner_id: Patch<Id>,
	#[serde(default)]
	pub permission_overwrites: Patch<Vec<Overwrite>>,
	#[serde(default)]
	pub flags: Patch<u64>,
	#[serde(default)]
	pub message_count: Patch<u32>,
	#[serde(default)]
	pub user_limit: Patch<u32>,
	#[serde(default)]
	pub bitrate: Patch<u32>,
	#[serde(default)]
	pub topic: Patch<String>,
	#[serde(default)]
	pub rate_limit_per_user: Patch<u32>,
	#[serde(default)]
	pub is_message_request: Patch<bool>,
	#[serde(default)]
	pub is_spam: Patch<bool>,
	#[serde(default)]
	pub available_tags: Patch<forum::TagList>,
	#[serde(default)]
	pub applied_tags: Patch<forum::AppliedTags>,
	#[serde(default)]
	pub default_reaction_emoji: Option<forum::DefaultReaction>,
	#[serde(default)]
	pub default_forum_layout: Option<u8>,
	#[serde(default)]
	pub default_sort_order: Option<u8>,
	#[serde(default)]
	pub default_tag_setting: Option<String>,
}
impl ChannelPatchDto {
	pub fn is_obfuscated(&self) -> bool {
		matches!(self.flags, Patch::Value(flags) if flags & (1 << 17) != 0)
			|| matches!(self.kind, Patch::Value(CHANNEL_SPACE))
	}
	/// Whether this is a Server Guide resource; `None` when the update did not say.
	pub fn resource(&self) -> Option<bool> {
		match self.flags {
			Patch::Value(flags) => Some(flags & CHANNEL_FLAG_RESOURCE != 0),
			Patch::Null => Some(false),
			Patch::Absent => None,
		}
	}

	fn spam_folder(&self) -> Option<bool> {
		let flagged = match self.flags {
			Patch::Value(flags) => Some(flags & CHANNEL_FLAG_SPAM != 0),
			Patch::Null => Some(false),
			Patch::Absent => None,
		};
		let marked = match self.is_spam {
			Patch::Value(marked) => Some(marked),
			Patch::Null => Some(false),
			Patch::Absent => None,
		};
		match (marked, flagged) {
			(Some(true), _) | (_, Some(true)) => Some(true),
			(None, None) => None,
			_ => Some(false),
		}
	}

	pub fn pending_message_request(&self) -> Option<bool> {
		let request = match self.is_message_request {
			Patch::Value(v) => Some(v),
			Patch::Null => Some(false),
			Patch::Absent => None,
		};
		match (request, self.spam_folder()) {
			(_, Some(true)) => Some(false),
			(Some(false), _) => Some(false),
			(Some(true), _) => Some(true),
			(None, _) => None,
		}
	}

	pub fn merged_inbox(&self, prior: (bool, bool)) -> (bool, bool) {
		if matches!(self.kind, Patch::Value(kind) if kind != 1) {
			return (false, false);
		}
		let request = match self.is_message_request {
			Patch::Value(v) => v,
			Patch::Null => false,
			Patch::Absent => prior.0,
		};
		(request, self.spam_folder().unwrap_or(prior.1))
	}

	pub fn pending_spam_direct(&self) -> Option<bool> {
		match self.is_spam {
			Patch::Value(_) | Patch::Null => self.spam_folder(),
			Patch::Absent => match self.flags {
				Patch::Value(flags) if flags & CHANNEL_FLAG_SPAM != 0 => Some(true),
				_ => None,
			},
		}
	}

	pub fn into_model(self) -> model::ChannelPatch {
		let topic = match self.topic {
			Patch::Value(topic) if matches!(self.kind, Patch::Value(0 | 5) | Patch::Absent) => {
				channel_topic(topic).map_or(Patch::Null, Patch::Value)
			}
			Patch::Value(_) | Patch::Null => Patch::Null,
			Patch::Absent => Patch::Absent,
		};
		model::ChannelPatch {
			obfuscated: match self.flags {
				Patch::Value(flags) => Patch::Value(flags & (1 << 17) != 0),
				Patch::Null => Patch::Value(false),
				Patch::Absent => Patch::Absent,
			},
			icon: match self.icon {
				Patch::Value(hash) if model::valid_avatar_hash(&hash) => Patch::Value(hash),
				Patch::Value(_) | Patch::Null => Patch::Null,
				Patch::Absent => Patch::Absent,
			},
			last_message: self.last_message_id,
			id: self.id,
			name: self.name,
			parent_id: self.parent_id,
			position: self.position,
			owner: self.owner_id,
			tags: forum::patched_tags(
				self.kind.clone(),
				self.available_tags,
				self.applied_tags,
				&self.flags,
				forum::Defaults {
					reaction: self.default_reaction_emoji,
					layout: self.default_forum_layout,
					sort: self.default_sort_order,
					tag_setting: self.default_tag_setting,
				},
			),
			kind: self.kind,
			message_count: self.message_count,
			user_limit: match self.user_limit {
				Patch::Value(limit) => user_limit(limit).map_or(Patch::Null, Patch::Value),
				Patch::Null => Patch::Null,
				Patch::Absent => Patch::Absent,
			},
			bitrate: match self.bitrate {
				Patch::Value(bits) => bitrate(bits).map_or(Patch::Null, Patch::Value),
				Patch::Null => Patch::Null,
				Patch::Absent => Patch::Absent,
			},
			topic,
			slowmode: match self.rate_limit_per_user {
				Patch::Value(seconds) => Patch::Value(slowmode(seconds)),
				Patch::Null => Patch::Value(0),
				Patch::Absent => Patch::Absent,
			},
		}
	}
}
#[cfg(test)]
mod channel_tests {
	use super::*;
	#[test]
	fn text_channel_topics_are_bounded_and_patched() {
		let read = |text: &[u8]| decode::<ChannelDto>(text).unwrap().into_model().topic;
		assert_eq!(
			read(br#"{"id":"3","type":0,"topic":" logs "}"#).as_deref(),
			Some("logs")
		);
		assert_eq!(read(br#"{"id":"3","type":0,"topic":"  "}"#), None);
		assert_eq!(read(br#"{"id":"3","type":0,"topic":null}"#), None);
		assert_eq!(read(br#"{"id":"3","type":15,"topic":"Post rules"}"#), None);
		let long = format!(r#"{{"id":"3","type":5,"topic":"{}"}}"#, "é".repeat(4096));
		assert_eq!(read(long.as_bytes()).unwrap().chars().count(), 1024);
		let patch = |text: &[u8]| decode::<ChannelPatchDto>(text).unwrap().into_model().topic;
		assert!(matches!(patch(br#"{"id":"3","topic":"new"}"#), Patch::Value(t) if t == "new"));
		assert!(matches!(patch(br#"{"id":"3","topic":""}"#), Patch::Null));
		assert!(matches!(patch(br#"{"id":"3","name":"x"}"#), Patch::Absent));
	}
	#[test]
	fn voice_bitrate_is_read_and_patched() {
		let voice = decode::<ChannelDto>(br#"{"id":"3","type":2,"bitrate":96000}"#)
			.unwrap()
			.into_model();
		assert_eq!(voice.bitrate, Some(96_000));
		for text in [
			&br#"{"id":"3","type":0}"#[..],
			br#"{"id":"3","type":2,"bitrate":null}"#,
			br#"{"id":"3","type":2,"bitrate":0}"#,
		] {
			assert_eq!(
				decode::<ChannelDto>(text).unwrap().into_model().bitrate,
				None
			);
		}
		let patch = |json: &[u8]| {
			decode::<ChannelPatchDto>(json)
				.unwrap()
				.into_model()
				.bitrate
		};
		assert!(matches!(patch(br#"{"id":"3"}"#), Patch::Absent));
		assert!(matches!(
			patch(br#"{"id":"3","bitrate":null}"#),
			Patch::Null
		));
		assert!(matches!(patch(br#"{"id":"3","bitrate":0}"#), Patch::Null));
		assert!(matches!(
			patch(br#"{"id":"3","bitrate":128000}"#),
			Patch::Value(128_000)
		));
	}
	#[test]
	fn group_icon_hash_and_patches_keep_absent_null_and_value_distinct() {
		{
			let channel = decode::<ChannelDto>(
				br#"{"id":"3","type":3,"icon":"0123456789abcdef0123456789abcdef"}"#,
			)
			.unwrap()
			.into_model();
			assert_eq!(
				channel.icon.as_deref(),
				Some("0123456789abcdef0123456789abcdef")
			);
			assert!(matches!(
				decode::<ChannelPatchDto>(br#"{"id":"3"}"#)
					.unwrap()
					.into_model()
					.icon,
				Patch::Absent
			));
			assert!(matches!(
				decode::<ChannelPatchDto>(br#"{"id":"3","icon":null}"#)
					.unwrap()
					.into_model()
					.icon,
				Patch::Null
			));
			assert!(matches!(
				decode::<ChannelPatchDto>(br#"{"id":"3","icon":"../invalid"}"#)
					.unwrap()
					.into_model()
					.icon,
				Patch::Null
			));
		}
		{
			let channel = decode::<ChannelDto>(
				br#"{"id":"3","guild_id":"1","type":0,"name":"general","position":12,"parent_id":"2"}"#,
			)
			.unwrap()
			.into_model();
			assert_eq!(channel.parent_id, Some(Id(2)));
			assert_eq!(channel.position, 12);
			assert!(channel.supports_text());
			let category =
				decode::<ChannelDto>(br#"{"id":"2","guild_id":"1","type":4,"name":"Category"}"#)
					.unwrap()
					.into_model();
			assert!(!category.supports_text());
			let patch = decode::<ChannelPatchDto>(br#"{"id":"3","position":0,"parent_id":null}"#)
				.unwrap()
				.into_model();
			assert_eq!(patch.parent_id, Patch::Null);
			assert_eq!(patch.position, Patch::Value(0));
			assert_eq!(patch.name, Patch::Absent);
			assert_eq!(patch.kind, Patch::Absent);
			assert_eq!(
				decode::<ChannelPatchDto>(br#"{"id":"3"}"#)
					.unwrap()
					.into_model()
					.parent_id,
				Patch::Absent
			);
			assert!(decode::<ChannelDto>(br#"{"id":"3","type":0,"position":4294967296}"#).is_err());
		}
	}
	#[test]
	fn ready_retains_stubs_and_independently_visible_children() {
		let mut ready: Ready = decode(br#"{
            "user":{"id":"9","username":"Synthetic"},"session_id":"synthetic",
            "resume_gateway_url":"wss://gateway.discord.gg", "private_channels":[{"id":"8","type":1}],
            "guilds":[{"id":"1","name":"Synthetic","channels":[
                {"id":"2","type":0,"flags":131072,"name":"not-a-placeholder","topic":"secret"},
                {"id":"20","type":20,"name":"server-hub"},
                {"id":"7","type":4,"flags":131072,"name":"hidden category"},
                {"id":"5","type":0,"parent_id":"7","name":"___hidden___"}
            ],"threads":[
                {"id":"3","type":11,"parent_id":"2","name":"Hidden parent's thread"},
                {"id":"4","type":11,"parent_id":"5","name":"Visible thread"},
                {"id":"6","type":11,"parent_id":"5","flags":131072}
            ]}]}"#).unwrap();
		let (guilds, channels) = ready.navigation().unwrap();
		assert_eq!(guilds.len(), 1);
		assert_eq!(
			channels.iter().map(|c| c.id).collect::<Vec<_>>(),
			vec![Id(8), Id(2), Id(7), Id(5), Id(4)]
		);
		assert_eq!(
			channels[3].name, "___hidden___",
			"Names never imply visibility"
		);
		assert!(channels[1].obfuscated && channels[2].obfuscated && !channels[3].obfuscated);
		assert_eq!(channels[1].name, "___hidden___");
		assert!(channels[1].topic.is_none());
		let flags = decode::<ChannelDto>(br#"{"id":"3","type":0,"flags":16}"#).unwrap();
		assert!(!flags.is_obfuscated());
		let payload = serde_json::json!({"user":{"id":"9","username":"Synthetic"},"session_id":"s","resume_gateway_url":"wss://gateway.discord.gg","guilds":[{"id":"1","channels":[{"id":"2","type":0,"flags":131072},{"id":"2","type":0}]}]});
		let mut ready: Ready = decode(&serde_json::to_vec(&payload).unwrap()).unwrap();
		let (_, channels) = ready.navigation().unwrap();
		assert!(
			ready.skipped && channels.len() == 1 && channels[0].obfuscated,
			"A duplicate never replaces the first (hidden) channel"
		);
	}
}
/// Documented GUILD_DELETE: only explicit true is a temporary outage.
#[derive(Deserialize)]
pub struct GuildDeleteDto {
	pub id: Id,
	#[serde(default, deserialize_with = "lossy::lenient_bool_flat")]
	pub unavailable: Patch<bool>,
}
#[cfg(test)]
#[test]
fn guild_delete_distinguishes_outage_from_departure() {
	for (payload, expected) in [
		(br#"{"id":"2","unavailable":true}"#.as_slice(), true),
		(br#"{"id":"2","unavailable":false}"#, false),
		(br#"{"id":"2"}"#, false),
		(br#"{"id":"2","unavailable":"true"}"#, false),
	] {
		let delete: GuildDeleteDto = decode(payload).unwrap();
		assert_eq!(delete.id, Id(2));
		assert_eq!(matches!(delete.unavailable, Patch::Value(true)), expected);
	}
}
#[derive(Deserialize)]
pub struct GuildDto {
	#[serde(default)]
	pub default_message_notifications: Patch<u8>,
	#[serde(default)]
	pub stickers: Option<stickers::Catalog>,
	#[serde(default)]
	pub emojis: Option<reactions::CustomEmojiList>,
	pub id: Id,
	#[serde(default)]
	pub properties: Option<GuildProperties>,
	#[serde(default)]
	pub icon: Option<String>,
	#[serde(default)]
	pub banner: Option<String>,
	/// Documented `premium_tier` (Server Boost level 0..=3), validated on conversion.
	/// Presence is retained (`Patch`): explicit `null` clears a stored tier on the
	/// `GUILD_CREATE` path, absent/malformed keeps it. Malformed or out-of-type
	/// values decode as `Absent` instead of rejecting the guild.
	#[serde(default, deserialize_with = "lossy::bounded_u8_flat")]
	pub premium_tier: Patch<u8>,
	/// Documented `premium_subscription_count`, validated on conversion.
	#[serde(default, deserialize_with = "lossy::bounded_u32_flat")]
	pub premium_subscription_count: Patch<u32>,
	/// Documented `premium_progress_bar_enabled`.
	#[serde(default, deserialize_with = "lossy::lenient_bool_flat")]
	pub premium_progress_bar_enabled: Patch<bool>,
	#[serde(default)]
	pub name: String,
	#[serde(default)]
	pub channels: Vec<ChannelDto>,
	#[serde(default, deserialize_with = "threads::list")]
	pub threads: Vec<ChannelDto>,
	#[serde(default)]
	pub roles: Vec<RoleDto>,
	#[serde(default)]
	pub voice_states: Vec<VoiceStateDto>,
	#[serde(default)]
	pub members: Vec<VoiceMemberDto>,
	#[serde(default)]
	pub stage_instances: Vec<StageInstanceDto>,
}
impl GuildDto {
	pub fn default_notification_level(&self) -> Option<u8> {
		match self.default_notification_patch() {
			Patch::Value(level) => Some(level),
			Patch::Absent | Patch::Null => None,
		}
	}
	pub fn default_notification_patch(&self) -> Patch<u8> {
		let value = match self
			.properties
			.as_ref()
			.map(|p| &p.default_message_notifications)
		{
			Some(Patch::Value(level)) => Patch::Value(*level),
			Some(Patch::Null) => Patch::Null,
			_ => self.default_message_notifications.clone(),
		};
		match value {
			Patch::Value(level) if level > 1 => Patch::Null,
			other => other,
		}
	}
	/// Resolved `premium_tier`: a nested `properties` value wins, `null` clears the
	/// outer field, absent/malformed keeps it. Nested out-of-range values resolve
	/// to `Null` (clear); flat out-of-range values resolve to `Absent` (keep) so a
	/// briefly malformed flat update cannot erase a known-good stored tier.
	/// Explicit flat `null` resolves to `Null` (clear).
	pub fn premium_tier_patch(&self) -> Patch<u8> {
		match self.properties.as_ref().map(|p| &p.premium_tier) {
			Some(Patch::Value(tier)) if *tier <= 3 => Patch::Value(*tier),
			Some(Patch::Value(_)) | Some(Patch::Null) => Patch::Null,
			_ => match self.premium_tier {
				Patch::Value(tier) if tier <= 3 => Patch::Value(tier),
				Patch::Null => Patch::Null,
				_ => Patch::Absent,
			},
		}
	}
	pub fn resolved_premium_tier(&self) -> Option<u8> {
		match self.premium_tier_patch() {
			Patch::Value(tier) => Some(tier),
			Patch::Absent | Patch::Null => None,
		}
	}
	/// Resolved `premium_subscription_count`, bounded like `premium_tier`: nested
	/// out-of-range clears (`Null`), flat out-of-range keeps (`Absent`).
	pub fn premium_subscription_count_patch(&self) -> Patch<u32> {
		match self
			.properties
			.as_ref()
			.map(|p| &p.premium_subscription_count)
		{
			Some(Patch::Value(count)) if *count <= 1_000_000 => Patch::Value(*count),
			Some(Patch::Value(_)) | Some(Patch::Null) => Patch::Null,
			_ => match self.premium_subscription_count {
				Patch::Value(count) if count <= 1_000_000 => Patch::Value(count),
				Patch::Null => Patch::Null,
				_ => Patch::Absent,
			},
		}
	}
	pub fn resolved_premium_subscription_count(&self) -> Option<u32> {
		match self.premium_subscription_count_patch() {
			Patch::Value(count) => Some(count),
			Patch::Absent | Patch::Null => None,
		}
	}
	/// Resolved `premium_progress_bar_enabled` patch (nested wins, `null` clears;
	/// flat explicit `null` clears, absent/malformed keeps).
	pub fn premium_progress_bar_enabled_patch(&self) -> Patch<bool> {
		match self
			.properties
			.as_ref()
			.map(|p| &p.premium_progress_bar_enabled)
		{
			Some(Patch::Value(enabled)) => Patch::Value(*enabled),
			Some(Patch::Null) => Patch::Null,
			_ => match self.premium_progress_bar_enabled {
				Patch::Value(enabled) => Patch::Value(enabled),
				Patch::Null => Patch::Null,
				Patch::Absent => Patch::Absent,
			},
		}
	}
	pub fn resolved_premium_progress_bar_enabled(&self) -> Option<bool> {
		match self.premium_progress_bar_enabled_patch() {
			Patch::Value(enabled) => Some(enabled),
			Patch::Absent | Patch::Null => None,
		}
	}
}
#[derive(Deserialize)]
pub struct GuildProperties {
	#[serde(default)]
	pub default_message_notifications: Patch<u8>,
	#[serde(default)]
	pub name: Patch<String>,
	#[serde(default)]
	pub icon: Patch<String>,
	#[serde(default)]
	pub banner: Patch<String>,
	#[serde(default, deserialize_with = "lossy::bounded_u8_patch")]
	pub premium_tier: Patch<u8>,
	#[serde(default, deserialize_with = "lossy::bounded_u32_patch")]
	pub premium_subscription_count: Patch<u32>,
	#[serde(default, deserialize_with = "lossy::lenient_bool_patch")]
	pub premium_progress_bar_enabled: Patch<bool>,
}
pub struct GuildPatchDto {
	pub id: Id,
	pub properties: GuildProperties,
}
/// Flat `GUILD_UPDATE` boost patch over a raw member: valid in-range → `Value`,
/// explicit `null` → `Null` (clear), anything malformed, out-of-range, or
/// overflowing (e.g. `1e400`, which cannot survive `serde_json::Value` buffering)
/// → `Absent` (keep the stored guild). Distinct from the nested `properties`
/// patch decoders, where malformed also clears (`Null`).
fn flat_boost_tier(value: Option<&RawValue>) -> Patch<u8> {
	flat_boost_uint::<u8>(value, 3)
}
fn flat_boost_count(value: Option<&RawValue>) -> Patch<u32> {
	flat_boost_uint::<u32>(value, 1_000_000)
}
fn flat_boost_uint<T>(value: Option<&RawValue>, max: T) -> Patch<T>
where
	T: serde::de::DeserializeOwned + PartialOrd + Copy,
{
	match value {
		None => Patch::Absent,
		Some(wire) if wire.get() == "null" => Patch::Null,
		Some(wire) => match serde_json::from_str::<T>(wire.get()) {
			Ok(v) if v <= max => Patch::Value(v),
			_ => Patch::Absent,
		},
	}
}
fn flat_boost_bar(value: Option<&RawValue>) -> Patch<bool> {
	match value {
		None => Patch::Absent,
		Some(wire) if wire.get() == "null" => Patch::Null,
		Some(wire) => serde_json::from_str::<bool>(wire.get()).map_or(Patch::Absent, Patch::Value),
	}
}
impl<'de> serde::Deserialize<'de> for GuildPatchDto {
	fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
	where
		D: serde::Deserializer<'de>,
	{
		// No `#[serde(flatten)]`: members are buffered as raw JSON so an
		// overflowing literal (`1e400`) degrades per-field instead of rejecting
		// the whole patch, and malformed flat values can map to `Absent` (keep)
		// while an explicit `null` maps to `Null` (clear). Flattened buffering
		// also cannot serve the `RawValue` decoders on `GuildProperties`.
		let map = std::collections::BTreeMap::<String, Box<RawValue>>::deserialize(deserializer)?;
		let id = map
			.get("id")
			.and_then(|v| serde_json::from_str::<Id>(v.get()).ok())
			.ok_or_else(|| serde::de::Error::custom("GUILD_UPDATE without a guild id"))?;
		let field = |name: &str| map.get(name).map(|v| &**v);
		let text = |name: &str| match field(name) {
			None => Patch::Absent,
			Some(wire) if wire.get() == "null" => Patch::Null,
			Some(wire) => {
				serde_json::from_str::<String>(wire.get()).map_or(Patch::Absent, Patch::Value)
			}
		};
		let properties = GuildProperties {
			default_message_notifications: match field("default_message_notifications") {
				None => Patch::Absent,
				Some(wire) if wire.get() == "null" => Patch::Null,
				Some(wire) => {
					serde_json::from_str::<u8>(wire.get()).map_or(Patch::Absent, |level| {
						if level <= 1 {
							Patch::Value(level)
						} else {
							Patch::Null
						}
					})
				}
			},
			name: text("name"),
			icon: text("icon"),
			banner: text("banner"),
			premium_tier: flat_boost_tier(field("premium_tier")),
			premium_subscription_count: flat_boost_count(field("premium_subscription_count")),
			premium_progress_bar_enabled: flat_boost_bar(field("premium_progress_bar_enabled")),
		};
		Ok(Self { id, properties })
	}
}
impl GuildPatchDto {
	pub fn into_model(self) -> model::GuildPatch {
		model::GuildPatch {
			default_message_notifications: self.properties.default_message_notifications,
			id: self.id,
			name: self.properties.name,
			icon: self.properties.icon,
			banner: self.properties.banner,
			// Flat decoding already mapped malformed/out-of-range to Absent and
			// explicit null to Null; valid values pass through unchanged.
			premium_tier: self.properties.premium_tier,
			premium_subscription_count: self.properties.premium_subscription_count,
			premium_progress_bar_enabled: self.properties.premium_progress_bar_enabled,
		}
	}
}
#[derive(Deserialize)]
pub struct Ready {
	#[serde(default)]
	pub relationships: Option<relationships::Snapshot>,
	#[serde(default)]
	pub presences: Option<Box<RawValue>>,
	#[serde(default)]
	pub merged_presences: Option<presence::MergedPresences>,
	#[serde(default)]
	pub users: Vec<UserDto>,
	#[serde(default)]
	pub read_state: Option<read_state::Snapshot>,
	#[serde(default)]
	pub user_guild_settings: Option<notifications::Snapshot>,
	#[serde(default)]
	pub sessions: Option<notifications::Sessions>,
	pub user: UserDto,
	pub session_id: String,
	pub resume_gateway_url: String,
	#[serde(default)]
	pub guilds: Vec<GuildDto>,
	#[serde(default)]
	pub private_channels: Vec<ChannelDto>,
	/// Set when decoding or [`Ready::navigation`] dropped malformed or conflicting entries.
	#[serde(skip)]
	pub skipped: bool,
	/// Membership and archive metadata of the threads [`Ready::navigation`] admitted.
	#[serde(skip)]
	pub thread_changes: Vec<model::threads::Change>,
}
impl Ready {
	pub fn navigation(&mut self) -> Result<(Vec<Guild>, Vec<Channel>), DecodeError> {
		let incoming = self.private_channels.len()
			+ self.guilds.len()
			+ self
				.guilds
				.iter()
				.map(|g| g.channels.len() + g.threads.len())
				.sum::<usize>();
		if incoming > threads::MAX_ITEMS {
			return Err(DecodeError);
		}
		if self.user.id.0 == 0 {
			return Err(DecodeError);
		}
		// Zero, repeated or cross-server entries are dropped individually; the first one wins.
		let mut skipped = false;
		let mut guild_ids = std::collections::BTreeSet::new();
		self.guilds.retain(|g| {
			let keep = g.id.0 != 0 && guild_ids.insert(g.id);
			skipped |= !keep;
			keep
		});
		let mut ids = std::collections::BTreeSet::new();
		self.private_channels.retain(|c| {
			let keep = c.id.0 != 0 && ids.insert(c.id);
			skipped |= !keep;
			keep
		});
		for g in &mut self.guilds {
			let guild = g.id;
			for list in [&mut g.channels, &mut g.threads] {
				list.retain(|c| {
					let keep =
						c.id.0 != 0 && c.guild_id.is_none_or(|id| id == guild) && ids.insert(c.id);
					skipped |= !keep;
					keep
				});
			}
		}
		drop(ids);
		let mut channels: Vec<_> = std::mem::take(&mut self.private_channels)
			.into_iter()
			.filter(|c| !c.is_obfuscated())
			.map(ChannelDto::into_model)
			.collect();
		let guilds = std::mem::take(&mut self.guilds)
			.into_iter()
			.map(|mut g| {
				// Normal-user READY may wrap guild identity in `properties`; public bot objects
				// are flat. The nested values override only fields actually present there.
				if let Some(properties) = g.properties {
					match properties.default_message_notifications {
						Patch::Value(level) => {
							g.default_message_notifications = Patch::Value(level)
						}
						Patch::Null => g.default_message_notifications = Patch::Null,
						Patch::Absent => {}
					}
					match properties.name {
						Patch::Value(name) => g.name = name,
						Patch::Null => g.name.clear(),
						Patch::Absent => {}
					}
					match properties.icon {
						Patch::Value(icon) => g.icon = Some(icon),
						Patch::Null => g.icon = None,
						Patch::Absent => {}
					}
					match properties.banner {
						Patch::Value(banner) => g.banner = Some(banner),
						Patch::Null => g.banner = None,
						Patch::Absent => {}
					}
					match properties.premium_tier {
						Patch::Value(tier) => g.premium_tier = Patch::Value(tier),
						Patch::Null => g.premium_tier = Patch::Null,
						Patch::Absent => {}
					}
					match properties.premium_subscription_count {
						Patch::Value(count) => g.premium_subscription_count = Patch::Value(count),
						Patch::Null => g.premium_subscription_count = Patch::Null,
						Patch::Absent => {}
					}
					match properties.premium_progress_bar_enabled {
						Patch::Value(enabled) => {
							g.premium_progress_bar_enabled = Patch::Value(enabled)
						}
						Patch::Null => g.premium_progress_bar_enabled = Patch::Null,
						Patch::Absent => {}
					}
				}
				let everyone = g
					.roles
					.iter()
					.find(|r| r.id == g.id)
					.and_then(|r| r.permissions.parse::<u128>().ok());
				let hidden: std::collections::BTreeSet<_> = g
					.channels
					.iter()
					.filter(|c| c.is_obfuscated())
					.map(|c| c.id)
					.collect();
				channels.extend(
					g.channels
						.into_iter()
						.filter(|c| {
							(!c.is_obfuscated() || c.is_stub())
								&& !(matches!(c.kind, 10..=12)
									&& c.parent_id.is_some_and(|id| hidden.contains(&id)))
						})
						.map(|mut c| {
							c.guild_id = Some(g.id);
							if c.is_stub() {
								return c.into_model();
							}
							let list_id = everyone.and_then(|permissions| {
								c.permission_overwrites
									.as_ref()
									.and_then(|o| member_list_id(permissions, o))
							});
							let mut channel = c.into_model();
							channel.member_list_id = list_id;
							channel
						}),
				);
				for thread in g.threads {
					if thread.is_obfuscated()
						|| thread.parent_id.is_some_and(|id| hidden.contains(&id))
					{
						continue;
					}
					let change = thread.thread_change();
					match threads::into_thread(thread, g.id) {
						Ok(thread) => {
							channels.push(thread);
							self.thread_changes.extend(change);
						}
						Err(_) => skipped = true,
					}
				}
				Guild {
					premium_tier: match g.premium_tier {
						Patch::Value(tier) if tier <= 3 => Some(tier),
						_ => None,
					},
					premium_subscription_count: match g.premium_subscription_count {
						Patch::Value(count) if count <= 1_000_000 => Some(count),
						_ => None,
					},
					premium_progress_bar_enabled: match g.premium_progress_bar_enabled {
						Patch::Value(enabled) => Some(enabled),
						_ => None,
					},
					default_message_notifications: match g.default_message_notifications {
						Patch::Value(level) if level <= 1 => Some(level),
						_ => None,
					},
					emojis: g.emojis.map(|emojis| emojis.0),
					stickers: g.stickers.and_then(|list| {
						let stickers = stickers::guild_catalog(list.0, g.id).ok();
						skipped |= stickers.is_none();
						stickers
					}),
					id: g.id,
					name: g.name.chars().take(128).collect(),
					icon: g.icon.filter(|hash| model::valid_avatar_hash(hash)),
					banner: g.banner.filter(|hash| model::valid_avatar_hash(hash)),
				}
			})
			.collect::<Vec<_>>();
		self.skipped |= skipped;
		let bytes = channels.iter().map(Channel::bytes).sum::<usize>()
			+ guilds.iter().map(Guild::bytes).sum::<usize>();
		if channels.len() + guilds.len() > threads::MAX_ITEMS || bytes > model::account::MAX_BYTES {
			return Err(DecodeError);
		}
		Ok((guilds, channels))
	}
}
#[derive(Deserialize, Default)]
pub struct MentionList(#[serde(deserialize_with = "model::deserialize_mentions")] pub Vec<UserDto>);
fn mention_roles<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Id>, D::Error> {
	struct Roles;
	impl<'de> serde::de::Visitor<'de> for Roles {
		type Value = Vec<Id>;
		fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
			f.write_str("at most 100 unique role IDs")
		}
		fn visit_seq<A: serde::de::SeqAccess<'de>>(
			self,
			mut seq: A,
		) -> Result<Self::Value, A::Error> {
			let mut roles = Vec::new();
			while let Some(role) = seq.next_element::<Id>()? {
				if roles.len() == model::MAX_MENTION_ROLES || roles.contains(&role) {
					return Err(serde::de::Error::custom(
						"Invalid or excessive role mentions",
					));
				}
				roles.push(role);
			}
			Ok(roles.into_boxed_slice().into_vec())
		}
	}
	d.deserialize_seq(Roles)
}
#[derive(Deserialize)]
pub struct MessageDto {
	#[serde(default)]
	pub application_id: Option<Id>,
	#[serde(default)]
	pub webhook_id: Option<Id>,
	#[serde(default)]
	pub poll: Option<polls::PollDto>,
	pub guild_space_data: Option<extra_content::GuildSpace>,
	#[serde(default)]
	pub sticker_items: Patch<stickers::MessageStickers>,
	#[serde(default)]
	pub stickers: Patch<stickers::MessageStickers>,
	#[serde(default)]
	pub components: Option<model::ComponentList>,
	#[serde(default)]
	pub reactions: reactions::ReactionList,
	pub id: Id,
	pub channel_id: Id,
	pub author: UserDto,
	#[serde(default)]
	pub member: Option<MessageMemberDto>,
	#[serde(default)]
	pub content: String,
	#[serde(default)]
	pub mentions: MentionList,
	#[serde(default, deserialize_with = "mention_roles")]
	pub mention_roles: Vec<Id>,
	#[serde(default)]
	pub mention_everyone: bool,
	#[serde(default)]
	pub edited_timestamp: Option<Timestamp>,
	#[serde(default)]
	pub nonce: Option<Nonce>,
	#[serde(default)]
	pub message_reference: Option<Reference>,
	/// Legacy invocation summary; still the only field carrying the command name.
	#[serde(default)]
	pub interaction: Option<InteractionDto>,
	#[serde(default)]
	pub interaction_metadata: Option<InteractionDto>,
	#[serde(default)]
	pub message_snapshots: Snapshots,
	#[serde(default)]
	pub referenced_message: model::Patch<extra_content::Object>,
	#[serde(default)]
	pub attachments: AttachmentList,
	#[serde(default)]
	pub embeds: EmbedList,
	#[serde(default)]
	pub flags: u64,
	#[serde(rename = "type", default)]
	pub kind: u8,
}
#[derive(Deserialize)]
pub struct MessageMemberDto {
	#[serde(default)]
	pub avatar_decoration_data: collectibles::DecorationField,
	#[serde(default)]
	pub collectibles: collectibles::CollectiblesField,
	#[serde(default)]
	pub display_name_styles: collectibles::NameStyleField,
	#[serde(default)]
	pub nick: Option<String>,
	#[serde(default, deserialize_with = "permissions::member_roles")]
	pub roles: Vec<Id>,
}
#[derive(Deserialize)]
#[serde(untagged)]
pub enum Nonce {
	Text(String),
	Number(u64),
}
#[derive(Deserialize)]
pub struct InteractionDto {
	#[serde(rename = "type", default)]
	pub kind: u8,
	#[serde(default)]
	pub name: Option<String>,
	#[serde(default)]
	pub user: Option<UserDto>,
}
impl InteractionDto {
	/// Application command invocations only (type 2); components and modals show no header.
	fn into_model(self, name: Option<String>) -> Option<model::Interaction> {
		if self.kind != 2 {
			return None;
		}
		let user = self.user?.into_model();
		let command = name
			.or(self.name)
			.map(|name| name.trim().chars().take(64).collect())
			.unwrap_or_default();
		Some(model::Interaction { user, command })
	}
}
#[derive(Deserialize)]
pub struct Reference {
	/// A malformed ID leaves the reference unresolved instead of rejecting the message.
	#[serde(default, deserialize_with = "lenient_id")]
	pub message_id: Option<Id>,
	#[serde(default, deserialize_with = "lenient_id")]
	pub channel_id: Option<Id>,
	/// Only names a forward's source; a malformed value leaves the source unknown.
	#[serde(default, deserialize_with = "lenient_id")]
	pub guild_id: Option<Id>,
	#[serde(rename = "type", default)]
	pub kind: u64,
}
/// A Discord ID string, else `None`; other values are skipped without being buffered.
fn lenient_id<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Id>, D::Error> {
	struct Visitor;
	impl<'de> serde::de::Visitor<'de> for Visitor {
		type Value = Option<Id>;
		fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
			f.write_str("a Discord ID")
		}
		fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
			Ok(value.parse().ok())
		}
		fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_seq<A: serde::de::SeqAccess<'de>>(
			self,
			mut seq: A,
		) -> Result<Self::Value, A::Error> {
			while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
			Ok(None)
		}
		fn visit_map<A: serde::de::MapAccess<'de>>(
			self,
			mut map: A,
		) -> Result<Self::Value, A::Error> {
			while map
				.next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?
				.is_some()
			{}
			Ok(None)
		}
	}
	d.deserialize_any(Visitor)
}
#[derive(Default)]
pub struct Snapshots(Option<Snapshot>);
impl<'de> Deserialize<'de> for Snapshots {
	fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
		struct Visitor;
		impl<'de> serde::de::Visitor<'de> for Visitor {
			type Value = Snapshots;
			fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
				f.write_str("a bounded message snapshot array")
			}
			fn visit_seq<A: serde::de::SeqAccess<'de>>(
				self,
				mut seq: A,
			) -> Result<Snapshots, A::Error> {
				let first = seq.next_element::<Snapshot>()?;
				let mut extra = false;
				for _ in 0..100 {
					if seq.next_element::<serde::de::IgnoredAny>()?.is_none() {
						return Ok(Snapshots(if extra { None } else { first }));
					}
					extra = true;
				}
				Err(serde::de::Error::custom("Too many message snapshots"))
			}
		}
		d.deserialize_seq(Visitor)
	}
}
impl Snapshots {
	/// The supported body of a forward (reference type 1 on a default message) and where it
	/// was first sent. Anything else keeps the unsupported-content fallback.
	pub(crate) fn forward(
		&mut self,
		kind: u8,
		reference: Option<&Reference>,
	) -> Option<(SnapshotBody, Option<model::ForwardOrigin>)> {
		let reference = reference.filter(|r| r.kind == 1 && kind == 0)?;
		let Snapshot { message } = self.0.take().filter(|snapshot| {
			matches!(snapshot.message.kind, 0 | 19 | 20 | 23)
				&& snapshot.message.content.len() <= 64 * 1024
		})?;
		let origin = reference
			.channel_id
			.zip(reference.message_id)
			.map(|(channel, message)| model::ForwardOrigin {
				guild: reference.guild_id,
				channel,
				message,
			})
			.filter(model::ForwardOrigin::valid);
		Some((message, origin))
	}
}
#[derive(Deserialize)]
struct Snapshot {
	message: SnapshotBody,
}
#[derive(Deserialize)]
pub(crate) struct SnapshotBody {
	#[serde(rename = "type")]
	kind: u8,
	#[serde(default)]
	pub(crate) content: String,
	#[serde(default)]
	pub(crate) attachments: AttachmentList,
	#[serde(default)]
	pub(crate) embeds: EmbedList,
	#[serde(default)]
	pub(crate) flags: u64,
	#[serde(default)]
	poll: Option<polls::PollDto>,
	#[serde(default)]
	sticker_items: Patch<stickers::MessageStickers>,
	#[serde(default)]
	stickers: Patch<stickers::MessageStickers>,
	#[serde(default)]
	components: Option<model::ComponentList>,
}
impl MessageDto {
	pub fn into_model(mut self) -> Message {
		let snapshot = self
			.message_snapshots
			.forward(self.kind, self.message_reference.as_ref());
		let forwarded = snapshot.is_some();
		let mut snapshot_flags = None;
		let mut forward_origin = None;
		if let Some((message, origin)) = snapshot {
			forward_origin = origin;
			self.content = message.content;
			self.attachments = message.attachments;
			self.embeds = message.embeds;
			self.poll = message.poll;
			self.sticker_items = message.sticker_items;
			self.stickers = message.stickers;
			self.components = message.components;
			snapshot_flags = Some(message.flags);
		}
		// Reply navigation is confined to this conversation. Crossposts and
		// incomplete/unknown references without a supported snapshot retain the ordinary unsupported-content fallback.
		let reply_to = self
			.message_reference
			.as_ref()
			.filter(|reference| {
				// Poll results (46) reference the closed poll for "View Poll".
				matches!(self.kind, 19 | 23 | 46)
					&& self.flags & (1 << 1) == 0
					&& reference.kind == 0
					&& reference.channel_id == Some(self.channel_id)
			})
			.and_then(|reference| reference.message_id)
			.filter(|id| id.0 > 0 && id.0 < self.id.0);
		let unsupported_reference =
			self.message_reference.is_some() && reply_to.is_none() && !forwarded;
		let reply_deleted =
			reply_to.is_some() && matches!(self.referenced_message, model::Patch::Null);
		let interaction = match (self.interaction.take(), self.interaction_metadata.take()) {
			(Some(legacy), Some(metadata)) if metadata.user.is_some() => {
				metadata.into_model(legacy.name)
			}
			(Some(legacy), _) => legacy.into_model(None),
			(None, Some(metadata)) => metadata.into_model(None),
			(None, None) => None,
		}
		.map(Box::new);
		let mut author = self.author.into_model();
		if let Some(member) = self.member.as_mut() {
			collectibles::apply_member(
				&mut author,
				member.avatar_decoration_data.take(),
				member.collectibles.take(),
			);
			collectibles::apply_member_style(&mut author, member.display_name_styles.take());
		}
		author.webhook = self.webhook_id.is_some();
		if self.application_id.is_some()
			&& (author.webhook || author.kind == model::AccountKind::Bot)
		{
			author.kind = model::AccountKind::App;
		}
		let has_poll = self.poll.is_some();
		Message {
			poll: self.poll.and_then(|poll| poll.0),
			flags: self.flags,
			ephemeral: self.flags & (1 << 6) != 0,
			extra_content: model::ExtraContent {
				hub: if self.kind == 69 && !forwarded {
					self.guild_space_data.and_then(|v| v.0)
				} else {
					None
				},
				poll: has_poll,
				sticker_items: matches!(&self.sticker_items, Patch::Value(a) if a.1),
				stickers: matches!(&self.stickers, Patch::Value(a) if a.1),
				components: self.components.as_ref().is_some_and(|a| !a.0.is_empty()),
				components_v2: snapshot_flags.unwrap_or(self.flags) & (1 << 15) != 0,
			},
			sticker_items: match stickers::preferred(self.sticker_items, self.stickers) {
				Patch::Value(a) => a.0,
				_ => Vec::new(),
			},
			components: self.components.map_or_else(Vec::new, |a| a.0),
			application_id: self.application_id,
			reactions: Some(self.reactions.0),
			id: self.id,
			channel: self.channel_id,
			author,
			content: self.content,
			author_nick: self.member.as_ref().and_then(|member| {
				member
					.nick
					.as_ref()
					.map(|nick| nick.chars().take(128).collect())
			}),
			author_roles: self.member.map_or_else(Vec::new, |member| member.roles),
			mention_roles: self.mention_roles,
			mention_everyone: self.mention_everyone,
			suppress_notifications: self.flags & (1 << 12) != 0,
			mentions: self
				.mentions
				.0
				.into_iter()
				.map(UserDto::into_model)
				.collect(),
			edited: self.edited_timestamp.is_some(),
			edited_at: self.edited_timestamp.map(|t| t.0),
			revision: 0,
			nonce: self.nonce.map(|n| match n {
				Nonce::Text(s) => s,
				Nonce::Number(n) => n.to_string(),
			}),
			kind: self.kind,
			reply_to,
			reply_deleted,
			forwarded,
			forward_origin,
			interaction,
			unsupported: !matches!(self.kind, 0 | 19 | 20 | 23) || unsupported_reference,
			attachments: self.attachments.0,
			embeds: embeds::bounded(self.embeds.0),
			embeds_suppressed: snapshot_flags.unwrap_or(self.flags) & 4 != 0,
		}
	}
}
#[derive(Deserialize)]
pub struct PatchDto {
	#[serde(default)]
	pub application_id: Patch<Id>,
	#[serde(default)]
	pub poll: Patch<polls::PollDto>,
	#[serde(default)]
	pub guild_space_data: Patch<extra_content::GuildSpace>,
	#[serde(default)]
	pub sticker_items: Patch<stickers::MessageStickers>,
	#[serde(default)]
	pub stickers: Patch<stickers::MessageStickers>,
	#[serde(default)]
	pub components: Patch<model::ComponentList>,
	#[serde(default)]
	pub reactions: Patch<reactions::ReactionList>,
	pub id: Id,
	pub channel_id: Id,
	#[serde(default)]
	pub content: Patch<String>,
	#[serde(default)]
	pub mentions: Patch<MentionList>,
	#[serde(default)]
	pub edited_timestamp: Patch<Timestamp>,
	#[serde(default)]
	pub embeds: Patch<EmbedList>,
	#[serde(default)]
	pub attachments: Patch<AttachmentList>,
	#[serde(default)]
	pub flags: Patch<u64>,
}
impl PatchDto {
	pub fn into_model(self) -> MessagePatch {
		MessagePatch {
			poll: match &self.poll {
				Patch::Absent => Patch::Absent,
				Patch::Null => Patch::Null,
				Patch::Value(poll) => Patch::Value(poll.0.clone()),
			},
			sticker_items: stickers::items_patch(&self.sticker_items, &self.stickers),
			flags: self.flags.clone(),
			application_id: self.application_id,
			extra_content: model::ExtraContentPatch {
				hub: match self.guild_space_data {
					Patch::Absent => Patch::Absent,
					Patch::Null => Patch::Null,
					Patch::Value(v) => v.0.map_or(Patch::Null, Patch::Value),
				},
				poll: match self.poll {
					Patch::Absent => Patch::Absent,
					Patch::Null => Patch::Null,
					Patch::Value(_) => Patch::Value(true),
				},
				sticker_items: match &self.sticker_items {
					Patch::Absent => Patch::Absent,
					Patch::Null => Patch::Null,
					Patch::Value(s) => Patch::Value(s.1),
				},
				stickers: match &self.stickers {
					Patch::Absent => Patch::Absent,
					Patch::Null => Patch::Null,
					Patch::Value(s) => Patch::Value(s.1),
				},
				components: match &self.components {
					Patch::Absent => Patch::Absent,
					Patch::Null => Patch::Null,
					Patch::Value(c) => Patch::Value(!c.0.is_empty()),
				},
				components_v2: match &self.flags {
					Patch::Absent => Patch::Absent,
					Patch::Null => Patch::Null,
					Patch::Value(flags) => Patch::Value(flags & (1 << 15) != 0),
				},
			},
			components: match self.components {
				Patch::Absent => Patch::Absent,
				Patch::Null => Patch::Null,
				Patch::Value(c) => Patch::Value(c.0),
			},
			reactions: match self.reactions {
				Patch::Absent => Patch::Absent,
				Patch::Null => Patch::Null,
				Patch::Value(list) => Patch::Value(list.0),
			},
			id: self.id,
			channel: self.channel_id,
			content: self.content,
			mentions: match self.mentions {
				Patch::Absent => Patch::Absent,
				Patch::Null => Patch::Null,
				Patch::Value(users) => {
					Patch::Value(users.0.into_iter().map(UserDto::into_model).collect())
				}
			},
			attachments: match self.attachments {
				Patch::Absent => Patch::Absent,
				Patch::Null => Patch::Null,
				Patch::Value(values) => Patch::Value(values.0),
			},
			embeds: match self.embeds {
				Patch::Absent => Patch::Absent,
				Patch::Null => Patch::Null,
				Patch::Value(values) => Patch::Value(embeds::bounded(values.0)),
			},
			embeds_suppressed: match self.flags {
				Patch::Absent => Patch::Absent,
				Patch::Null => Patch::Null,
				Patch::Value(flags) => Patch::Value(flags & 4 != 0),
			},
			edited: match self.edited_timestamp {
				Patch::Absent => Patch::Absent,
				Patch::Null => Patch::Null,
				Patch::Value(t) => Patch::Value(t.0),
			},
		}
	}
}
#[derive(Deserialize)]
pub struct Deleted {
	pub id: Id,
	pub channel_id: Id,
}
#[derive(Deserialize)]
pub struct BulkDeleted {
	pub ids: Vec<Id>,
	pub channel_id: Id,
}
/// Redacted decode cause of a whole Gateway packet, for a user-copyable failure report.
pub fn diagnose_packet(bytes: &[u8]) -> String {
	if bytes.len() > MAX_GATEWAY_WIRE {
		return format!(
			"Gateway packet is {} bytes; limit is {MAX_GATEWAY_WIRE}",
			bytes.len()
		);
	}
	diagnostics::trace::<GatewayPacket>("packet", bytes)
		.unwrap_or_else(|| "Gateway packet decoded; a later check failed".into())
}
#[derive(Deserialize)]
pub struct GatewayPacket {
	pub op: u8,
	#[serde(default)]
	pub s: Option<u64>,
	#[serde(default)]
	pub t: Option<String>,
	pub d: Box<RawValue>,
}
#[derive(Deserialize)]
pub struct Hello {
	pub heartbeat_interval: u64,
}
#[derive(Deserialize, Default)]
pub struct ErrorBody {
	#[serde(default)]
	pub code: Option<u64>,
	#[serde(default)]
	pub retry_after: Option<f64>,
	#[serde(default)]
	pub global: bool,
	#[serde(default)]
	pub captcha_key: Option<Box<RawValue>>,
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn webhook_authors_require_explicit_message_metadata() {
		{
			let mut wire = serde_json::json!({"id":"100","channel_id":"2","author":{"id":"3","username":"Synthetic webhook","bot":true},"content":"webhook"});
			let read =
				|wire: &serde_json::Value| decode::<MessageDto>(&serde_json::to_vec(wire).unwrap());
			assert!(!read(&wire).unwrap().into_model().author.webhook);
			wire["webhook_id"] = serde_json::json!("3");
			let author = read(&wire).unwrap().into_model().author;
			assert!(author.webhook);
			assert_eq!(author.name, "Synthetic webhook");
			wire["webhook_id"] = serde_json::Value::Null;
			assert!(!read(&wire).unwrap().into_model().author.webhook);
			wire["webhook_id"] = serde_json::json!("invalid");
			assert!(read(&wire).is_err());
		}
		{
			let mut wire = serde_json::json!({"id":"100","channel_id":"2","author":{"id":"3","username":"BOT WEBHOOK APP"},"content":"synthetic"});
			let label = |wire: &serde_json::Value| {
				decode::<MessageDto>(&serde_json::to_vec(wire).unwrap())
					.unwrap()
					.into_model()
					.author
					.account_label()
			};
			assert_eq!(label(&wire), None, "Names are not account metadata");
			wire["author"]["bot"] = serde_json::json!(true);
			assert_eq!(label(&wire), Some("APP"));
			wire["author"]["public_flags"] = serde_json::json!(1 << 16);
			assert_eq!(label(&wire), Some("APP"));
			wire["author"]["public_flags"] = serde_json::json!(0);
			wire["author"]["flags"] = serde_json::json!(1 << 16);
			assert_eq!(label(&wire), Some("APP"));
			wire["webhook_id"] = serde_json::json!("3");
			assert_eq!(label(&wire), Some("WEBHOOK"));
			wire["application_id"] = serde_json::json!("4");
			assert_eq!(label(&wire), Some("APP"));
			wire["webhook_id"] = serde_json::Value::Null;
			assert_eq!(label(&wire), Some("APP"));
			wire["author"]["bot"] = serde_json::json!(false);
			assert_eq!(
				label(&wire),
				None,
				"Human rich-presence/game messages are not apps"
			);
			let user: UserDto =
				decode(br#"{"id":"3","username":"Synthetic member","bot":true}"#).unwrap();
			assert_eq!(user.into_model().account_label(), Some("APP"));
		}
	}
	#[test]
	fn message_nickname_is_bounded_and_keeps_global_identity() {
		{
			let mut message = decode::<MessageDto>(
				&serde_json::to_vec(&serde_json::json!({
					"id":"100", "channel_id":"20", "author":{"id":"3","username":"Global"},
					"member":{"nick":"界".repeat(200)}
				}))
				.unwrap(),
			)
			.unwrap()
			.into_model();
			assert_eq!(message.author.name, "Global");
			assert_eq!(
				message.author_nick.as_deref(),
				Some("界".repeat(128).as_str())
			);
			let bytes = message.bytes();
			let nick = message.author_nick.take().unwrap();
			assert_eq!(bytes - message.bytes(), nick.capacity());
		}
		{
			let mut wire = serde_json::json!({
				"id":"100", "channel_id":"20", "author":{"id":"3","username":"Synthetic"},
				"member":{"roles":["12", "11"]}
			});
			let read = |value: &serde_json::Value| {
				decode::<MessageDto>(&serde_json::to_vec(value).unwrap())
			};
			let mut message = read(&wire).unwrap().into_model();
			assert_eq!(message.author_roles, vec![Id(11), Id(12)]);
			let bytes = message.bytes();
			let roles = std::mem::take(&mut message.author_roles);
			assert_eq!(bytes - message.bytes(), roles.capacity() * size_of::<Id>());
			for roles in [
				serde_json::json!(["0"]),
				serde_json::json!(["11", "11"]),
				serde_json::json!(
					(1..=model::permissions::MAX_MEMBER_ROLES + 1)
						.map(|id| id.to_string())
						.collect::<Vec<_>>()
				),
			] {
				wire["member"]["roles"] = roles;
				assert!(read(&wire).is_err());
			}
			wire["member"] = serde_json::Value::Null;
			assert!(read(&wire).unwrap().into_model().author_roles.is_empty());
		}
	}
	#[test]
	fn notification_metadata_is_service_derived_and_role_mentions_are_bounded() {
		{
			let wire = || {
				serde_json::json!({
					"id":"100", "channel_id":"2", "author":{"id":"3","username":"Synthetic"},
					"content":"@everyone <@&4>",
				})
			};
			let read = |value: &serde_json::Value| {
				decode::<MessageDto>(&serde_json::to_vec(value).unwrap())
			};
			let plain = read(&wire()).unwrap().into_model();
			assert!(plain.mention_roles.is_empty());
			assert!(!plain.mention_everyone && !plain.suppress_notifications);
			let mut value = wire();
			value["mention_roles"] = serde_json::json!(["4", "5"]);
			value["mention_everyone"] = true.into();
			value["flags"] = (4096 | 4 | 32768).into();
			let message = read(&value).unwrap().into_model();
			assert_eq!(message.mention_roles, vec![Id(4), Id(5)]);
			assert!(message.mention_everyone && message.suppress_notifications);
			assert!(message.embeds_suppressed && message.extra_content.components_v2);
			assert!(model::valid_mention_roles(&message.mention_roles));
			let bytes = message.bytes();
			let role_bytes = message.mention_roles.capacity() * size_of::<Id>();
			let mut without_roles = message;
			without_roles.mention_roles = Vec::new();
			assert_eq!(bytes - without_roles.bytes(), role_bytes);
			value["mention_roles"] = (1..=100)
				.map(|id| id.to_string())
				.collect::<Vec<_>>()
				.into();
			assert!(model::valid_mention_roles(
				&read(&value).unwrap().into_model().mention_roles
			));
			for roles in [
				serde_json::json!(null),
				serde_json::json!({}),
				serde_json::json!(["0"]),
				serde_json::json!([1]),
				serde_json::json!(["4", "4"]),
				serde_json::json!((1..=101).map(|id| id.to_string()).collect::<Vec<_>>()),
			] {
				value["mention_roles"] = roles;
				assert!(read(&value).is_err());
			}
			value["mention_roles"] = serde_json::json!([]);
			value["mention_everyone"] = serde_json::json!("true");
			assert!(read(&value).is_err());
		}
		{
			let message=decode::<MessageDto>(br#"{"id":"1","channel_id":"2","author":{"id":"3","username":"author"},"content":"<@4>","mentions":[{"id":"4","username":"user","global_name":"Display name"}]}"#).unwrap().into_model();
			assert_eq!(message.mentions[0].id, Id(4));
			assert_eq!(message.mentions[0].name, "Display name");
			assert_eq!(message.mentions[0].username.as_deref(), Some("user"));
			assert!(matches!(
				decode::<PatchDto>(br#"{"id":"1","channel_id":"2"}"#)
					.unwrap()
					.into_model()
					.mentions,
				Patch::Absent
			));
			assert!(matches!(
				decode::<PatchDto>(br#"{"id":"1","channel_id":"2","mentions":null}"#)
					.unwrap()
					.into_model()
					.mentions,
				Patch::Null
			));
			let large = serde_json::json!({"id":"1","channel_id":"2","mentions":(1..=101).map(|id|serde_json::json!({"id":id.to_string(),"username":"synthetic"})).collect::<Vec<_>>()});
			assert!(decode::<PatchDto>(&serde_json::to_vec(&large).unwrap()).is_err());
		}
	}
	#[test]
	fn forwarded_snapshot_uses_bounded_audio_body_and_outer_identity() {
		{
			let mut wire = serde_json::json!({
				"id":"100", "channel_id":"2", "author":{"id":"3","username":"Forwarder"},
				"type":0, "content":"", "message_reference":{"type":1,"guild_id":"98","channel_id":"99","message_id":"50"},
				"message_snapshots":[{"message":{"type":0,"content":"Frozen text", "mention_everyone":true,
					"attachments":[{"id":"60","filename":"Samsung.mp3","size":3850000,"content_type":"audio/mpeg", "url":"https://cdn.discordapp.com/attachments/99/60/Samsung.mp3"}],
					"embeds":[{"type":"rich","title":"Snapshot embed"}]}}]
			});
			let read = |wire: &serde_json::Value| {
				decode::<MessageDto>(&serde_json::to_vec(wire).unwrap())
					.unwrap()
					.into_model()
			};
			let message = read(&wire);
			assert!(message.forwarded && !message.unsupported);
			assert_eq!(message.content, "Frozen text");
			assert_eq!(message.author.id, Id(3));
			assert_eq!(message.channel, Id(2));
			assert_eq!(message.id, Id(100));
			assert!(message.reply_to.is_none() && !message.mention_everyone);
			assert!(message.attachments[0].is_audio());
			assert_eq!(message.embeds[0].title.as_deref(), Some("Snapshot embed"));
			assert_eq!(
				message.forward_origin,
				Some(model::ForwardOrigin {
					guild: Some(Id(98)),
					channel: Id(99),
					message: Id(50),
				})
			);
			// A reference without a usable source still shows the snapshot, without a link.
			let mut sourceless = wire.clone();
			sourceless["message_reference"]
				.as_object_mut()
				.unwrap()
				.remove("message_id");
			let message = read(&sourceless);
			assert!(message.forwarded && message.forward_origin.is_none());
			let snapshot = wire["message_snapshots"][0].clone();
			for snapshots in [
				serde_json::json!([]),
				serde_json::json!([snapshot.clone(), snapshot]),
			] {
				wire["message_snapshots"] = snapshots;
				let message = read(&wire);
				assert!(
					!message.forwarded && message.unsupported && message.attachments.is_empty()
				);
			}
		}
		{
			let wire = || {
				serde_json::json!({
					"id":"100", "channel_id":"2", "author":{"id":"3","username":"Synthetic"},
					"type":19, "message_reference":{"message_id":"50","channel_id":"2"}
				})
			};
			let read = |value: serde_json::Value| {
				decode::<MessageDto>(&serde_json::to_vec(&value).unwrap())
					.unwrap()
					.into_model()
			};
			let unknown = read(wire());
			assert_eq!(unknown.reply_to, Some(Id(50)));
			assert!(!unknown.reply_deleted && !unknown.unsupported);
			for kind in [19, 23] {
				let mut value = wire();
				value["type"] = kind.into();
				value["referenced_message"] = serde_json::Value::Null;
				let deleted = read(value);
				assert_eq!(deleted.reply_to, Some(Id(50)));
				assert!(deleted.reply_deleted && !deleted.unsupported);
			}
			let mut value = wire();
			// Nested bodies are deliberately discarded, never rendered or cached as another message.
			value["referenced_message"] = serde_json::json!({"content":"nested secret marker", "referenced_message":{"content":"nested"}});
			let resolved = read(value);
			assert!(!resolved.reply_deleted);
			assert!(resolved.content.is_empty());
			for invalid in 0..9 {
				let mut value = wire();
				value["referenced_message"] = serde_json::Value::Null;
				match invalid {
					0 => {
						value["message_reference"]["channel_id"] = "9".into();
					}
					1 => {
						value["message_reference"]
							.as_object_mut()
							.unwrap()
							.remove("channel_id");
					}
					2 => {
						value["message_reference"]["type"] = 1.into();
					}
					3 => {
						value["message_reference"]["type"] = 999.into();
					}
					// A malformed ID leaves the reply unresolved instead of dropping the message.
					4 => {
						value["message_reference"]["message_id"] = "0".into();
					}
					5 => {
						value["message_reference"]["message_id"] = "100".into();
					}
					6 => {
						value["message_reference"]["message_id"] = "101".into();
					}
					7 => {
						value["type"] = 21.into();
					}
					_ => {
						value["flags"] = 2.into();
					}
				}
				let message = read(value);
				assert!(
					message.reply_to.is_none() && !message.reply_deleted && message.unsupported
				);
			}
			for invalid in [
				serde_json::json!([]),
				serde_json::json!("invalid"),
				serde_json::Value::Object(
					(0..65)
						.map(|i| (i.to_string(), serde_json::Value::Null))
						.collect(),
				),
			] {
				let mut value = wire();
				value["referenced_message"] = invalid;
				assert!(decode::<MessageDto>(&serde_json::to_vec(&value).unwrap()).is_err());
			}
		}
	}
	#[test]
	fn command_responses_keep_bounded_invoker_and_command_name() {
		let read = |value: serde_json::Value| {
			decode::<MessageDto>(&serde_json::to_vec(&value).unwrap())
				.unwrap()
				.into_model()
		};
		let mut wire = serde_json::json!({
			"id":"100", "channel_id":"2", "type":20, "application_id":"7",
			"author":{"id":"3","username":"Synthetic bot","bot":true},
			"interaction":{"id":"90","type":2,"name":"ping","user":{"id":"4","username":"Invoker"}},
			"interaction_metadata":{"id":"90","type":2,"user":{"id":"4","username":"Invoker","avatar":"a1b2c3d4e5f60718293a4b5c6d7e8f90"}}
		});
		let message = read(wire.clone());
		let interaction = message.interaction.as_deref().unwrap();
		assert_eq!(interaction.command, "ping");
		assert_eq!(interaction.user.id, Id(4));
		assert_eq!(
			interaction.user.avatar.as_deref(),
			Some("a1b2c3d4e5f60718293a4b5c6d7e8f90")
		);
		wire["interaction"]["name"] = "x".repeat(500).into();
		assert_eq!(read(wire.clone()).interaction.unwrap().command.len(), 64);
		wire.as_object_mut().unwrap().remove("interaction");
		assert_eq!(read(wire.clone()).interaction.unwrap().command, "");
		wire["interaction_metadata"]["type"] = 3.into();
		assert!(read(wire.clone()).interaction.is_none());
		wire.as_object_mut().unwrap().remove("interaction_metadata");
		assert!(read(wire).interaction.is_none());
	}
	#[test]
	fn system_types_keep_original_content_and_describe_known_events() {
		let wire = |kind| {
			serde_json::json!({
				"id":"1", "channel_id":"2", "author":{"id":"3", "username":"Robin"},
				"type":kind, "content":"original text", "mentions":[{"id":"4", "username":"Casey"}]
			})
		};
		for kind in [
			1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 15, 16, 17, 18, 21, 22, 24, 25, 26, 27, 28,
			29, 30, 31, 32, 36, 37, 38, 39, 44, 46, 55, 58, 59, 60, 61, 62, 65, 67,
		] {
			let message = decode::<MessageDto>(&serde_json::to_vec(&wire(kind)).unwrap())
				.unwrap()
				.into_model();
			assert_eq!(message.kind, kind);
			assert_eq!(message.content, "original text");
			assert!(message.system_summary().is_some(), "type {kind}");
			if matches!(kind, 4 | 18) {
				// New channel/thread names are shown inline instead of as a second line.
				assert!(message.display_text().ends_with(": original text"));
			} else {
				assert!(message.display_text().ends_with("\noriginal text"));
			}
		}
		for kind in [0, 19, 20, 23, 222, 255] {
			let message = decode::<MessageDto>(&serde_json::to_vec(&wire(kind)).unwrap())
				.unwrap()
				.into_model();
			assert_eq!(message.kind, kind);
			assert!(message.system_summary().is_none());
			assert_eq!(message.display_text(), "original text");
			assert_eq!(message.unsupported, matches!(kind, 222 | 255));
		}
		let mut message = decode::<MessageDto>(&serde_json::to_vec(&wire(7)).unwrap())
			.unwrap()
			.into_model();
		message.content.clear();
		assert_eq!(message.display_text(), "Welcome, Robin! Joined the server.");
		message.kind = 1;
		assert_eq!(
			message.system_summary().unwrap(),
			"Robin added Casey to the conversation."
		);
		message.kind = 2;
		message.mentions[0] = message.author.clone();
		assert_eq!(
			message.system_summary().unwrap(),
			"Robin left the conversation."
		);
		message.mentions.clear();
		assert_eq!(
			message.system_summary().unwrap(),
			"Robin removed a member from the conversation."
		);
		message.author.name = "界".repeat(1000);
		assert!(message.system_summary().unwrap().chars().count() < 150);
		let mut invalid = wire(0);
		invalid["type"] = serde_json::json!(256);
		assert!(decode::<MessageDto>(&serde_json::to_vec(&invalid).unwrap()).is_err());
		invalid["type"] = serde_json::json!(-1);
		assert!(decode::<MessageDto>(&serde_json::to_vec(&invalid).unwrap()).is_err());
	}
	#[test]
	fn precision_patches_and_hostile_payloads() {
		let id: Id = decode(br#""18446744073709551615""#).unwrap();
		assert_eq!(id.0, u64::MAX);
		assert!(decode::<Id>(b"123").is_err());
		let patch: PatchDto = decode(br#"{"id":"1","channel_id":"2","content":null}"#).unwrap();
		assert_eq!(patch.content, Patch::Null);
		assert_eq!(patch.edited_timestamp, Patch::Absent);
		assert!(decode::<GatewayPacket>(b"{").is_err());
		assert!(decode::<GatewayPacket>(&vec![b' '; MAX_WIRE + 1]).is_err());
		assert!(decode::<serde_json::Value>(&[vec![b'['; 200], vec![b']'; 200]].concat()).is_err());
	}
}

#[derive(Deserialize)]
pub struct RoleDto {
	pub id: Id,
	#[serde(deserialize_with = "lossy::text_or_number")]
	pub permissions: String,
}
#[derive(Deserialize)]
pub struct Overwrite {
	pub id: Id,
	#[serde(deserialize_with = "lossy::text_or_number")]
	pub allow: String,
	#[serde(deserialize_with = "lossy::text_or_number")]
	pub deny: String,
}
fn member_list_id(everyone: u128, overwrites: &[Overwrite]) -> Option<String> {
	if overwrites.len() > model::permissions::MAX_OVERWRITES {
		return None;
	}
	let overwrites = overwrites
		.iter()
		.map(|o| {
			Some(model::permissions::Overwrite {
				id: o.id,
				kind: 0, // List identity uses IDs and view bits, regardless of overwrite kind.
				allow: o.allow.parse::<u128>().ok()?,
				deny: o.deny.parse::<u128>().ok()?,
			})
		})
		.collect::<Option<Vec<_>>>()?;
	model::permissions::member_list_id(everyone, &overwrites)
}
#[derive(Deserialize)]
pub struct MemberDto {
	#[serde(default, deserialize_with = "permissions::member_roles")]
	pub roles: Vec<Id>,
	pub user: UserDto,
	#[serde(default)]
	pub nick: Option<String>,
	#[serde(default)]
	pub presence: Patch<PresenceDto>,
	#[serde(default)]
	pub avatar_decoration_data: collectibles::DecorationField,
	#[serde(default)]
	pub collectibles: collectibles::CollectiblesField,
	#[serde(default)]
	pub display_name_styles: collectibles::NameStyleField,
}
/// Re-parse shape for a member row whose strict decode failed: its presence can no longer
/// fail the row, only be dropped.
#[derive(Deserialize)]
struct LenientMemberDto {
	#[serde(default, deserialize_with = "permissions::member_roles")]
	roles: Vec<Id>,
	user: UserDto,
	#[serde(default)]
	nick: Option<String>,
	#[serde(default, deserialize_with = "lenient_presence")]
	presence: Patch<PresenceDto>,
	#[serde(default)]
	avatar_decoration_data: collectibles::DecorationField,
	#[serde(default)]
	collectibles: collectibles::CollectiblesField,
	#[serde(default)]
	display_name_styles: collectibles::NameStyleField,
}
/// Unrepresentable activities cost the presence its details; an unreadable status drops it.
pub(crate) fn lenient_presence<'de, D: serde::Deserializer<'de>>(
	d: D,
) -> Result<Patch<PresenceDto>, D::Error> {
	#[derive(Deserialize)]
	struct Status {
		status: String,
		#[serde(default, deserialize_with = "lenient_activities")]
		activities: presence::Activities,
		#[serde(default)]
		client_status: presence::ClientStatus,
	}
	let raw = Box::<RawValue>::deserialize(d)?;
	if raw.get() == "null" {
		return Ok(Patch::Null);
	}
	Ok(serde_json::from_str(raw.get()).map_or(
		Patch::Absent,
		|Status {
		     status,
		     activities,
		     client_status,
		 }| {
			Patch::Value(PresenceDto {
				status,
				activities,
				client_status,
			})
		},
	))
}
fn lenient_activities<'de, D: serde::Deserializer<'de>>(
	d: D,
) -> Result<presence::Activities, D::Error> {
	let raw = Box::<RawValue>::deserialize(d)?;
	Ok(serde_json::from_str(raw.get()).unwrap_or_default())
}
#[derive(Deserialize)]
pub struct PresenceDto {
	pub status: String,
	#[serde(default)]
	pub activities: presence::Activities,
	#[serde(default)]
	client_status: presence::ClientStatus,
}
impl PresenceDto {
	/// The same bounded custom-status normalization is used for snapshots and updates.
	pub fn custom_status(&self) -> Option<String> {
		self.activities.0.clone()
	}
	pub fn clients(&self) -> model::ClientPlatforms {
		self.client_status.platforms()
	}
}
pub enum MemberItem {
	Member {
		member: Box<MemberDto>,
		presence: Patch<PresenceDto>,
	},
	Group {
		group: MemberGroup,
	},
	/// A row this client cannot decode. It still occupies its list position so later
	/// indexed operations stay aligned; one unusual member must not reject the whole list.
	Unreadable,
}
impl<'de> Deserialize<'de> for MemberItem {
	fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
		#[derive(Deserialize)]
		struct Row {
			member: Box<MemberDto>,
			#[serde(default)]
			presence: Patch<PresenceDto>,
		}
		#[derive(Deserialize)]
		struct Header {
			group: MemberGroup,
		}
		#[derive(Deserialize)]
		struct LenientRow {
			member: LenientMemberDto,
			#[serde(default, deserialize_with = "lenient_presence")]
			presence: Patch<PresenceDto>,
		}
		let raw = Box::<RawValue>::deserialize(d)?;
		// Rows are almost always well formed; only a failed row pays for the lenient re-parse.
		if let Ok(Row { member, presence }) = serde_json::from_str(raw.get()) {
			return Ok(Self::Member { member, presence });
		}
		if let Ok(Header { group }) = serde_json::from_str(raw.get()) {
			return Ok(Self::Group { group });
		}
		let Ok(LenientRow { member, presence }) = serde_json::from_str(raw.get()) else {
			return Ok(Self::Unreadable);
		};
		let member = Box::new(MemberDto {
			roles: member.roles,
			user: member.user,
			nick: member.nick,
			presence: member.presence,
			avatar_decoration_data: member.avatar_decoration_data,
			collectibles: member.collectibles,
			display_name_styles: member.display_name_styles,
		});
		Ok(Self::Member { member, presence })
	}
}
#[derive(Deserialize)]
pub struct MemberGroup {
	pub id: String,
}
impl MemberItem {
	pub fn preserve_presence(&mut self, previous: &model::Member) {
		if let Self::Member { member, presence } = self
			&& member.user.id == previous.user.id
			&& matches!(member.presence, Patch::Absent)
			&& matches!(presence, Patch::Absent)
			&& let Some(status) = &previous.status
		{
			member.presence = Patch::Value(PresenceDto {
				status: status.clone(),
				activities: presence::Activities(
					previous.custom_status.clone(),
					previous.activities.clone(),
				),
				client_status: presence::ClientStatus::from(previous.clients),
			});
		}
	}
	pub fn into_model(self) -> Option<model::Member> {
		match self.into_slot()? {
			model::MemberSlot::Person(member) => Some(member),
			model::MemberSlot::Group(_) => None,
		}
	}
	pub fn into_slot(self) -> Option<model::MemberSlot> {
		match self {
			Self::Unreadable => None,
			Self::Group { group } => {
				if group.id.is_empty() || group.id.len() > 32 {
					return None;
				}
				Some(model::MemberSlot::Group(group.id))
			}
			Self::Member {
				member: m,
				presence,
			} => {
				let presence = match presence {
					Patch::Absent => m.presence,
					other => other,
				};
				let mut presence = match presence {
					Patch::Value(value) => Some(value),
					_ => None,
				};
				let mut user = m.user.into_model();
				collectibles::apply_member(&mut user, m.avatar_decoration_data, m.collectibles);
				collectibles::apply_member_style(&mut user, m.display_name_styles);
				let mut member = model::Member {
					roles: m.roles,
					user,
					nick: m.nick.map(|n| n.chars().take(128).collect()),
					custom_status: presence
						.as_ref()
						.filter(|p| p.status != "offline")
						.and_then(PresenceDto::custom_status),
					activities: presence
						.as_mut()
						.filter(|p| p.status != "offline")
						.map_or_else(Vec::new, |p| std::mem::take(&mut p.activities.1)),
					clients: presence
						.as_ref()
						.filter(|p| p.status != "offline")
						.map_or_default(PresenceDto::clients),
					status: presence.and_then(|p| match p.status.as_str() {
						"online" | "idle" | "dnd" | "offline" => Some(p.status),
						_ => None,
					}),
				};
				member.sanitize_presence();
				Some(model::MemberSlot::Person(member))
			}
		}
	}
}
pub enum MemberOp {
	Sync {
		range: [usize; 2],
		items: Vec<MemberItem>,
	},
	Invalidate {
		range: [usize; 2],
	},
	Update {
		index: usize,
		item: MemberItem,
	},
	Insert {
		index: usize,
		item: MemberItem,
	},
	Delete {
		index: usize,
	},
	/// An operation name this client does not know; it carries no position change.
	Unknown,
}
impl<'de> Deserialize<'de> for MemberOp {
	fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
		// Flat rather than internally tagged: serde's buffered tag dispatch cannot carry
		// the raw rows that keep member decoding isolated per item.
		#[derive(Deserialize)]
		struct Wire {
			op: String,
			#[serde(default)]
			range: Option<[usize; 2]>,
			#[serde(default)]
			index: Option<usize>,
			#[serde(default)]
			items: Option<Vec<MemberItem>>,
			#[serde(default)]
			item: Option<MemberItem>,
		}
		let wire = Wire::deserialize(d)?;
		let missing = || serde::de::Error::custom("Incomplete member-list operation");
		Ok(match wire.op.as_str() {
			"SYNC" => Self::Sync {
				range: wire.range.ok_or_else(missing)?,
				items: wire.items.unwrap_or_default(),
			},
			"INVALIDATE" => Self::Invalidate {
				range: wire.range.ok_or_else(missing)?,
			},
			"UPDATE" => Self::Update {
				index: wire.index.ok_or_else(missing)?,
				item: wire.item.unwrap_or(MemberItem::Unreadable),
			},
			"INSERT" => Self::Insert {
				index: wire.index.ok_or_else(missing)?,
				item: wire.item.unwrap_or(MemberItem::Unreadable),
			},
			"DELETE" => Self::Delete {
				index: wire.index.ok_or_else(missing)?,
			},
			_ => Self::Unknown,
		})
	}
}
#[derive(Deserialize)]
pub struct MemberGroupCount {
	pub id: String,
	#[serde(default)]
	pub count: u64,
}

#[derive(Deserialize)]
pub struct MemberUpdate {
	pub guild_id: Id,
	pub id: String,
	pub member_count: Option<u64>,
	pub ops: Vec<MemberOp>,
	pub groups: Option<Vec<MemberGroupCount>>,
}

#[cfg(test)]
mod member_tests {
	use super::*;
	#[test]
	fn member_roles_are_retained_sorted_and_bounded_before_list_admission() {
		{
			let member: MemberItem = decode(
				br#"{"member":{"user":{"id":"5","username":"Synthetic"},"roles":["12","11"]}}"#,
			)
			.unwrap();
			let mut member = member.into_model().unwrap();
			assert_eq!(member.roles, vec![Id(11), Id(12)]);
			let bytes = member.bytes();
			member.roles.reserve(100);
			assert!(member.bytes() >= bytes + 100 * size_of::<Id>());
			for roles in [
				serde_json::json!(["0"]),
				serde_json::json!(["11", "11"]),
				serde_json::json!((1..=513).map(|id| id.to_string()).collect::<Vec<_>>()),
			] {
				let value = serde_json::json!({"member":{"user":{"id":"5","username":"Synthetic"},"roles":roles}});
				// The row is rejected alone; its list position survives as a placeholder.
				let item = decode::<MemberItem>(&serde_json::to_vec(&value).unwrap()).unwrap();
				assert!(matches!(item, MemberItem::Unreadable));
			}
		}
		{
			let update: MemberUpdate = decode(
				serde_json::json!({"guild_id":"1","id":"everyone","ops":[
					{"op":"SYNC","range":[0,99],"items":[
						{"group":{"id":"online","count":3}},
						{"member":{"user":{"id":"2","username":"Readable"}},"presence":{"status":"online","activities":[{"type":0,"name":"Game","timestamps":{"start":"not a number"}}]}},
						{"member":{"user":{"id":"0","username":"Bad identity"}}},
						{"member":{"user":{"id":"4","username":"Kept"},"presence":{"status":"idle","activities":[]}}}
					]},
					{"op":"FUTURE_OPERATION","index":1},
					{"op":"UPDATE","index":3}
				]})
				.to_string()
				.as_bytes(),
			)
			.unwrap();
			let [
				MemberOp::Sync { items, .. },
				MemberOp::Unknown,
				MemberOp::Update {
					item: MemberItem::Unreadable,
					..
				},
			] = <[MemberOp; 3]>::try_from(update.ops).ok().unwrap()
			else {
				panic!("operations keep their order and shape");
			};
			let slots: Vec<_> = items.into_iter().map(MemberItem::into_slot).collect();
			assert!(matches!(&slots[0], Some(model::MemberSlot::Group(id)) if id == "online"));
			// An unrepresentable activity is dropped, never the member or its status.
			let Some(model::MemberSlot::Person(readable)) = &slots[1] else {
				panic!("readable member stays");
			};
			assert_eq!(readable.user.id, Id(2));
			assert_eq!(readable.status.as_deref(), Some("online"));
			assert!(readable.activities.is_empty());
			assert!(slots[2].is_none(), "an unreadable row keeps its position");
			let Some(model::MemberSlot::Person(kept)) = &slots[3] else {
				panic!("later rows keep their index");
			};
			assert_eq!(kept.status.as_deref(), Some("idle"));
			assert!(
				decode::<MemberUpdate>(
					br#"{"guild_id":"1","id":"everyone","ops":[{"op":"DELETE"}]}"#
				)
				.is_err(),
				"a position change without a position cannot be applied"
			);
		}
	}

	#[test]
	fn avatars_recipients_and_permission_scoped_list_ids() {
		let mut nested: Ready = decode(br#"{"user":{"id":"1","username":"Synthetic"},"session_id":"synthetic","resume_gateway_url":"wss://gateway.discord.gg","guilds":[{"id":"2","properties":{"name":"Nested","icon":"0123456789abcdef0123456789abcdef","premium_tier":3,"premium_subscription_count":18,"premium_progress_bar_enabled":true}},{"id":"3","name":"Flat fallback","icon":"0123456789abcdef0123456789abcdef","properties":{"icon":null}}]}"#).unwrap();
		let (nested_guilds, _) = nested.navigation().unwrap();
		assert_eq!(nested_guilds[0].name, "Nested");
		assert!(nested_guilds[0].icon_key().is_some());
		assert_eq!(nested_guilds[0].premium_tier, Some(3));
		assert_eq!(nested_guilds[0].premium_subscription_count, Some(18));
		assert_eq!(nested_guilds[0].premium_progress_bar_enabled, Some(true));
		assert_eq!(nested_guilds[1].name, "Flat fallback");
		assert!(nested_guilds[1].icon.is_none());
		let patch = decode::<GuildPatchDto>(br#"{"id":"2","icon":null}"#)
			.unwrap()
			.into_model();
		assert_eq!(patch.name, Patch::Absent);
		assert_eq!(patch.icon, Patch::Null);
		let patch = decode::<GuildPatchDto>(br#"{"id":"2","name":"Renamed"}"#)
			.unwrap()
			.into_model();
		assert_eq!(patch.name, Patch::Value("Renamed".into()));
		assert_eq!(patch.icon, Patch::Absent);
		// GUILD_CREATE resolution: nested boost fields win, `null` clears the outer
		// field, absent keeps it, and out-of-range values resolve to unknown.
		let created: GuildDto = decode(
			br#"{"id":"4","premium_tier":1,"premium_subscription_count":2,"premium_progress_bar_enabled":false,"properties":{"premium_tier":3,"premium_subscription_count":18,"premium_progress_bar_enabled":true}}"#,
		)
		.unwrap();
		assert_eq!(created.resolved_premium_tier(), Some(3));
		assert_eq!(created.resolved_premium_subscription_count(), Some(18));
		assert_eq!(created.resolved_premium_progress_bar_enabled(), Some(true));
		assert_eq!(created.premium_tier_patch(), Patch::Value(3));
		assert_eq!(created.premium_subscription_count_patch(), Patch::Value(18));
		assert_eq!(
			created.premium_progress_bar_enabled_patch(),
			Patch::Value(true)
		);
		let cleared: GuildDto = decode(
			br#"{"id":"5","premium_tier":2,"premium_subscription_count":9,"premium_progress_bar_enabled":true,"properties":{"premium_tier":null,"premium_subscription_count":null,"premium_progress_bar_enabled":null}}"#,
		)
		.unwrap();
		assert_eq!(cleared.resolved_premium_tier(), None);
		assert_eq!(cleared.premium_tier_patch(), Patch::Null);
		assert_eq!(cleared.premium_subscription_count_patch(), Patch::Null);
		assert_eq!(cleared.premium_progress_bar_enabled_patch(), Patch::Null);
		let flat: GuildDto =
			decode(br#"{"id":"6","premium_tier":2,"premium_subscription_count":9}"#).unwrap();
		assert_eq!(flat.resolved_premium_tier(), Some(2));
		assert_eq!(flat.premium_progress_bar_enabled_patch(), Patch::Absent);
		let invalid: GuildDto = decode(
			br#"{"id":"7","premium_tier":9,"premium_subscription_count":2000000,"properties":{"premium_tier":9}}"#,
		)
		.unwrap();
		assert_eq!(invalid.resolved_premium_tier(), None);
		assert_eq!(invalid.premium_tier_patch(), Patch::Null);
		assert_eq!(invalid.resolved_premium_subscription_count(), None);
		let mut ready: Ready = decode(br#"{"user":{"id":"1","username":"Synthetic"},"session_id":"synthetic","resume_gateway_url":"wss://gateway.discord.gg","guilds":[{"id":"2","name":"Server","icon":"a_0123456789abcdef0123456789abcdef"},{"id":"3","name":"Missing icon","icon":"../../invalid"}]}"#).unwrap();
		let (guilds, _) = ready.navigation().unwrap();
		assert_eq!(
			guilds[0].icon_key().as_deref(),
			Some("guild-2-a_0123456789abcdef0123456789abcdef")
		);
		assert!(guilds[1].icon_key().is_none());
		let user: UserDto = decode(
			br#"{"id":"4194304","username":"Name","avatar":"../../invalid","discriminator":"0"}"#,
		)
		.unwrap();
		let user = user.into_model();
		assert!(user.avatar.is_none());
		assert!(user.primary_guild.is_none());
		assert_eq!(user.avatar_key(), "default-1");
		assert_eq!(
			user.avatar_url(),
			"https://cdn.discordapp.com/embed/avatars/1.png"
		);
		let tagged: UserDto = decode(br#"{"id":"7","username":"Tagged","primary_guild":{"identity_guild_id":"9","identity_enabled":true,"tag":"SPDY","badge":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}"#).unwrap();
		let tag = tagged.into_model().primary_guild.unwrap();
		assert_eq!((tag.guild, tag.tag.as_str()), (Id(9), "SPDY"));
		assert_eq!(
			tag.badge.as_deref(),
			Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
		);
		let legacy: UserDto = decode(br#"{"id":"7","username":"Legacy","primary_guild":{"identity_enabled":false,"tag":"OFF"},"clan":{"identity_guild_id":"10","identity_enabled":true,"tag":"OLD","badge":"../invalid"}}"#).unwrap();
		let tag = legacy.into_model().primary_guild.unwrap();
		assert_eq!(
			(tag.guild, tag.tag.as_str(), tag.badge),
			(Id(10), "OLD", None)
		);
		let oversized: UserDto = decode(br#"{"id":"7","username":"Oversized","primary_guild":{"identity_guild_id":"9","identity_enabled":true,"tag":"ABCDE"}}"#).unwrap();
		assert!(oversized.into_model().primary_guild.is_none());
		let member: MemberItem = decode(br#"{"member":{"user":{"id":"5","username":"Presence"},"presence":{"status":"idle","activities":[{"type":0,"name":"Game","state":"ignored"},{"type":4,"name":"Custom Status","state":" semifluent in computerspeak ","emoji":{"name":"\ud83c\udf19","id":null}}]}}}"#).unwrap();
		let member = member.into_model().unwrap();
		assert_eq!(member.status.as_deref(), Some("idle"));
		assert_eq!(
			member.custom_status.as_deref(),
			Some("🌙 semifluent in computerspeak")
		);
		let custom_emoji: MemberItem = decode(br#"{"member":{"user":{"id":"5","username":"Presence"},"presence":{"status":"online","activities":[{"type":4,"emoji":{"name":"serein_wave","id":"9001"}}]}}}"#).unwrap();
		assert!(custom_emoji.into_model().unwrap().custom_status.is_none());
		let long: MemberItem = decode(format!(r#"{{"member":{{"user":{{"id":"5","username":"P"}},"presence":{{"status":"dnd","activities":[{{"type":4,"state":"{}"}}]}}}}}}"#, "x".repeat(400)).as_bytes()).unwrap();
		assert_eq!(
			long.into_model()
				.unwrap()
				.custom_status
				.unwrap()
				.chars()
				.count(),
			128
		);
		assert_eq!(member_list_id(1024, &[]), Some("everyone".into()));
		assert_eq!(member_list_id(0, &[]), Some("0".into()));
		assert_eq!(
			member_list_id(
				1024 | (1 << 100),
				&[Overwrite {
					id: Id(5),
					allow: (1u128 << 100).to_string(),
					deny: "0".into(),
				}]
			),
			Some("everyone".into())
		);
		let deny = Overwrite {
			id: Id(5),
			allow: "0".into(),
			deny: "1024".into(),
		};
		assert_ne!(member_list_id(1024, &[deny]), Some("everyone".into()));
		assert!(
			member_list_id(
				1024,
				&[Overwrite {
					id: Id(5),
					allow: "0".into(),
					deny: "invalid".into()
				}]
			)
			.is_none()
		);
		let channel:ChannelDto=decode(br#"{"id":"1","type":1,"recipients":[{"id":"2","username":"Person","avatar":"a_0123456789abcdef0123456789abcdef","discriminator":"1337"}]}"#).unwrap();
		let channel = channel.into_model();
		assert_eq!(channel.recipients.len(), 1);
		assert_eq!(
			channel.recipients[0].avatar_key(),
			"2-a_0123456789abcdef0123456789abcdef"
		);
		assert_eq!(channel.owner, None);
		let owned: ChannelDto = decode(br#"{"id":"2","type":3,"owner_id":"7"}"#).unwrap();
		assert_eq!(owned.into_model().owner, Some(Id(7)));
		let patch = decode::<ChannelPatchDto>(br#"{"id":"2","owner_id":"7"}"#)
			.unwrap()
			.into_model();
		assert_eq!(patch.owner, Patch::Value(Id(7)));
		let patch = decode::<ChannelPatchDto>(br#"{"id":"2","owner_id":null}"#)
			.unwrap()
			.into_model();
		assert_eq!(patch.owner, Patch::Null);
		let patch = decode::<ChannelPatchDto>(br#"{"id":"2"}"#)
			.unwrap()
			.into_model();
		assert_eq!(patch.owner, Patch::Absent);
		assert!(decode::<ChannelPatchDto>(br#"{"id":"2","owner_id":"invalid"}"#).is_err());
	}
}

#[derive(Deserialize)]
pub struct MemberIdentity {
	pub user: UserIdentity,
}
#[derive(Deserialize)]
pub struct UserIdentity {
	pub id: Id,
}

#[derive(Deserialize)]
pub struct RecipientAdded {
	pub channel_id: Id,
	pub user: UserDto,
}
#[derive(Deserialize)]
pub struct RecipientRemoved {
	pub channel_id: Id,
	pub user: UserIdentity,
}

/// Normal-user DM call dispatches; public developer guild voice docs do not cover CALL_*.
#[derive(Deserialize)]
pub struct CallDto {
	pub channel_id: Id,
	#[serde(default)]
	pub ringing: Option<Vec<Id>>,
	#[serde(default)]
	pub voice_states: Option<Vec<VoiceStateDto>>,
	#[serde(default)]
	pub unavailable: bool,
}
#[derive(Deserialize)]
pub struct VoiceStateDto {
	#[serde(default)]
	pub guild_id: Option<Id>,
	pub channel_id: Option<Id>,
	pub user_id: Id,
	#[serde(default)]
	pub session_id: Option<String>,
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub self_mute: bool,
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub self_deaf: bool,
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub mute: bool,
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub deaf: bool,
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub suppress: bool,
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub self_video: bool,
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub self_stream: bool,
	#[serde(default)]
	pub request_to_speak_timestamp: Option<String>,
	#[serde(default)]
	pub member: Option<VoiceMemberDto>,
}
#[derive(Deserialize)]
pub struct VoiceServerDto {
	#[serde(default)]
	pub guild_id: Option<Id>,
	#[serde(default)]
	pub channel_id: Option<Id>,
	pub token: String,
	pub endpoint: Option<String>,
}

#[derive(Deserialize)]
pub struct ChannelInfoDto {
	pub guild_id: Id,
	#[serde(default)]
	pub channels: Vec<ChannelInfoChannelDto>,
}
#[derive(Deserialize)]
pub struct ChannelInfoChannelDto {
	pub id: Id,
	#[serde(default)]
	pub voice_start_time: Option<u64>,
}
#[derive(Deserialize)]
pub struct VoiceChannelStartTimeDto {
	pub id: Id,
	pub guild_id: Id,
	#[serde(default)]
	pub voice_start_time: Option<u64>,
}

/// READY_SUPPLEMENTAL member identities can reference the READY users array.
#[derive(Deserialize)]
pub struct VoiceMemberDto {
	#[serde(default)]
	pub user: Option<UserDto>,
	#[serde(default)]
	pub user_id: Option<Id>,
	#[serde(default)]
	pub nick: Option<String>,
}
#[derive(Deserialize)]
pub struct ReadySupplemental {
	#[serde(default)]
	pub presences: Option<Box<RawValue>>,
	#[serde(default)]
	pub merged_presences: Option<presence::MergedPresences>,
	#[serde(default)]
	pub guilds: Vec<GuildDto>,
	#[serde(default)]
	pub merged_members: Vec<Vec<VoiceMemberDto>>,
}
#[derive(Deserialize)]
pub struct PassiveVoiceUpdate {
	#[serde(default, deserialize_with = "read_state::account_entries")]
	pub updated_channels: Vec<read_state::LatestChannel>,
	#[serde(default)]
	pub guild_id: Option<Id>,
	#[serde(default)]
	pub updated_voice_states: Vec<VoiceStateDto>,
	#[serde(default)]
	pub removed_voice_states: Vec<Id>,
	#[serde(default)]
	pub updated_members: Vec<VoiceMemberDto>,
}

const fn default_stage_privacy() -> u8 {
	model::STAGE_PRIVACY_GUILD_ONLY
}

fn null_default_stage_privacy<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
	Option::<u8>::deserialize(d).map(|value| value.unwrap_or(model::STAGE_PRIVACY_GUILD_ONLY))
}

#[derive(Deserialize)]
pub struct StageInstanceDto {
	pub id: Id,
	pub guild_id: Id,
	pub channel_id: Id,
	#[serde(default, deserialize_with = "lossy::null_default")]
	pub topic: String,
	#[serde(
		default = "default_stage_privacy",
		deserialize_with = "null_default_stage_privacy"
	)]
	pub privacy_level: u8,
}

impl StageInstanceDto {
	pub fn into_model(self) -> Option<model::StageInstance> {
		let instance = model::StageInstance {
			id: self.id,
			guild_id: self.guild_id,
			channel_id: self.channel_id,
			topic: self.topic.trim().to_owned(),
			privacy_level: self.privacy_level,
		};
		instance.valid().then_some(instance)
	}
}

#[derive(Deserialize)]
pub struct StageInstanceDeleteDto {
	pub guild_id: Id,
	pub channel_id: Id,
}

pub fn decode_stage_instance(bytes: &[u8]) -> Result<model::StageInstance, DecodeError> {
	if bytes.len() > 4096 {
		return Err(DecodeError);
	}
	let dto: StageInstanceDto = serde_json::from_slice(bytes).map_err(|_| DecodeError)?;
	dto.into_model().ok_or(DecodeError)
}

pub fn stage_self_voice_state_body(
	channel: Id,
	suppress: Option<bool>,
	request_to_speak: Option<bool>,
	now_millis: i64,
) -> Result<serde_json::Value, DecodeError> {
	let mut map = serde_json::Map::new();
	map.insert(
		"channel_id".to_owned(),
		serde_json::Value::String(channel.to_string()),
	);
	if let Some(suppress) = suppress {
		map.insert("suppress".to_owned(), serde_json::Value::Bool(suppress));
	}
	match request_to_speak {
		Some(true) => {
			let nanos = i128::from(now_millis)
				.checked_mul(1_000_000)
				.ok_or(DecodeError)?;
			let stamp = time::OffsetDateTime::from_unix_timestamp_nanos(nanos)
				.ok()
				.and_then(|dt| {
					dt.format(&time::format_description::well_known::Rfc3339)
						.ok()
				})
				.ok_or(DecodeError)?;
			map.insert(
				"request_to_speak_timestamp".to_owned(),
				serde_json::Value::String(stamp),
			);
		}
		Some(false) => {
			map.insert(
				"request_to_speak_timestamp".to_owned(),
				serde_json::Value::Null,
			);
		}
		None => {}
	}
	Ok(serde_json::Value::Object(map))
}

#[cfg(test)]
mod stage_tests {
	use super::*;

	#[test]
	fn stage_instance_and_voice_state_decode_with_strict_bounds() {
		let ok = decode_stage_instance(
			br#"{"id":"9","guild_id":"10","channel_id":"38","topic":"  Town Hall Q&A  ","privacy_level":2}"#,
		)
		.unwrap();
		assert_eq!(ok.id, Id(9));
		assert_eq!(ok.guild_id, Id(10));
		assert_eq!(ok.channel_id, Id(38));
		assert_eq!(ok.topic, "Town Hall Q&A");
		assert_eq!(ok.privacy_level, 2);

		// Explicit null privacy_level falls back to guild-only (2), matching omitted field.
		let null_privacy = decode_stage_instance(
			br#"{"id":"9","guild_id":"10","channel_id":"38","topic":"Town Hall","privacy_level":null}"#,
		)
		.unwrap();
		assert_eq!(null_privacy.privacy_level, model::STAGE_PRIVACY_GUILD_ONLY);

		// Empty, oversized, control-character, zero-id, and >4096-byte inputs are rejected.
		assert!(
			decode_stage_instance(br#"{"id":"9","guild_id":"10","channel_id":"38","topic":"   "}"#)
				.is_err()
		);
		let long_topic = "x".repeat(model::MAX_STAGE_TOPIC_CHARS + 1);
		assert!(
			decode_stage_instance(
				format!(r#"{{"id":"9","guild_id":"10","channel_id":"38","topic":"{long_topic}"}}"#)
					.as_bytes()
			)
			.is_err()
		);
		assert!(
			decode_stage_instance(
				br#"{"id":"9","guild_id":"10","channel_id":"38","topic":"bad\ntopic"}"#
			)
			.is_err()
		);
		assert!(
			decode_stage_instance(br#"{"id":"0","guild_id":"10","channel_id":"38","topic":"ok"}"#)
				.is_err()
		);
		let oversized = vec![b' '; 4097];
		assert!(decode_stage_instance(&oversized).is_err());

		let vs_null: VoiceStateDto = decode(
			br#"{"guild_id":"10","channel_id":"38","user_id":"2","suppress":true,"request_to_speak_timestamp":null}"#,
		)
		.unwrap();
		assert!(vs_null.suppress);
		assert!(vs_null.request_to_speak_timestamp.is_none());

		let vs_raised: VoiceStateDto = decode(
			br#"{"guild_id":"10","channel_id":"38","user_id":"2","suppress":true,"request_to_speak_timestamp":"2026-12-05T00:00:00.000Z"}"#,
		)
		.unwrap();
		assert!(vs_raised.suppress);
		assert_eq!(
			vs_raised.request_to_speak_timestamp.as_deref(),
			Some("2026-12-05T00:00:00.000Z")
		);

		assert_eq!(
			stage_self_voice_state_body(Id(38), Some(false), None, 1_700_000_000_000).unwrap(),
			serde_json::json!({"channel_id": "38", "suppress": false})
		);
		assert_eq!(
			stage_self_voice_state_body(Id(38), None, Some(true), 1_700_000_000_000).unwrap(),
			serde_json::json!({"channel_id": "38", "request_to_speak_timestamp": "2023-11-14T22:13:20Z"})
		);
		assert_eq!(
			stage_self_voice_state_body(Id(38), None, Some(false), 1_700_000_000_000).unwrap(),
			serde_json::json!({"channel_id": "38", "request_to_speak_timestamp": null})
		);
		assert!(stage_self_voice_state_body(Id(38), None, Some(true), i64::MAX).is_err());
	}
}
