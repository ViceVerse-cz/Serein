use crate::{
	ArchiveQueryKind, ChannelMetadataSnapshot, ConversationActivitySnapshot, ForumDataSnapshot,
	GuildFolderInput, MemberDetailsSnapshot, MessageContentSnapshot, MessagingSettingsChange,
	ServerAdminPage,
};
use serde::{Deserialize, Serialize};

pub const MAX_APP_SNAPSHOT_BYTES: usize = 64 * 1024;
pub const MAX_APP_CHANNELS: usize = 100;
/// Channel directory items allowed for the one focus server, listed before the others.
pub const MAX_APP_FOCUS_CHANNELS: usize = 250;
pub const MAX_APP_GUILDS: usize = 100;
pub const MAX_CHANNEL_RECIPIENTS: usize = 32;
pub const MAX_APP_MESSAGES: usize = 50;
pub const MAX_MESSAGE_DETAILS: usize = 20;
pub const MAX_MESSAGE_MENTIONS: usize = 32;
pub const MAX_MESSAGE_ATTACHMENTS: usize = 10;
pub const MAX_MESSAGE_REACTIONS: usize = 16;
pub const MAX_RELATIONSHIPS: usize = 100;
pub const MAX_APP_MEMBERS: usize = 100;
pub const MAX_APP_PRESENCES: usize = 100;
pub const MAX_VOICE_PARTICIPANTS: usize = 64;
/// Maximum voice roster entries in one snapshot.
pub const MAX_VOICE_ROSTER: usize = 128;
pub const MAX_HOST_EFFECTS: usize = 1;
pub const MAX_HOST_EFFECT_BYTES: usize = 8 * 1024;

/// Each group is present only when granted and available; partial lists say so explicitly.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSnapshot {
	#[serde(skip_serializing_if = "Option::is_none")]
	pub message_content: Option<MessageContentSnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub forum_data: Option<ForumDataSnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub conversation_activity: Option<ConversationActivitySnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub channel_metadata: Option<ChannelMetadataSnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub member_details: Option<MemberDetailsSnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub message_details: Option<MessageDetailsSnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub relationships: Option<RelationshipsSnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub account_profile: Option<AccountProfileSnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub guilds: Option<GuildDirectorySnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub channel_details: Option<ChannelDetailsSnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub context: Option<AppContextSnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub channels: Option<ChannelDirectorySnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub timeline: Option<TimelineSnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub members: Option<MembersSnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub presence: Option<PresenceSnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub voice: Option<VoiceSnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub read_state: Option<ReadSnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub settings: Option<LocalSettingsSnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub notification_settings: Option<NotificationSettingsSnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub audio_settings: Option<AudioSettingsSnapshot>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub own_presence: Option<OwnPresenceSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageDetailsSnapshot {
	pub channel_id: String,
	pub items: Vec<MessageDetailSnapshot>,
	pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageDetailSnapshot {
	pub id: String,
	pub kind: u8,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub reply_to: Option<String>,
	pub mention_ids: Vec<String>,
	pub mentions_truncated: bool,
	pub mention_everyone: bool,
	pub attachments: Vec<AttachmentSnapshot>,
	pub attachments_truncated: bool,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub reactions: Option<Vec<ReactionSnapshot>>,
	pub reactions_truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentSnapshot {
	pub id: String,
	pub filename: String,
	pub size: u64,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub content_type: Option<String>,
	pub spoiler: bool,
	/// Validated HTTPS attachment link, present only with `attachment_urls`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactionSnapshot {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub emoji_id: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub emoji_name: Option<String>,
	pub count: u32,
	pub me: bool,
	pub me_burst: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelationshipsSnapshot {
	pub items: Vec<RelationshipSnapshot>,
	pub truncated: bool,
	pub friends_known: bool,
	pub requests_known: bool,
	pub restricted_known: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelationshipSnapshot {
	pub user: UserSnapshot,
	pub kind: RelationshipKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationshipKind {
	Friend,
	IncomingRequest,
	OutgoingRequest,
	Blocked,
	Ignored,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountProfileSnapshot {
	pub user: UserSnapshot,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub avatar: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub profile: Option<OwnProfileSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnProfileSnapshot {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub display_name: Option<String>,
	pub bio: String,
	pub pronouns: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuildSnapshot {
	pub id: String,
	pub name: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub icon: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuildDirectorySnapshot {
	pub items: Vec<GuildSnapshot>,
	pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelDetailsSnapshot {
	pub channel: ChannelSnapshot,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub parent_id: Option<String>,
	pub position: i32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub last_message_id: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub message_count: Option<u32>,
	pub recipients: Vec<UserSnapshot>,
	pub recipients_truncated: bool,
	pub can_send: bool,
	pub can_read_history: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppContextSnapshot {
	pub connected: bool,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub user: Option<UserSnapshot>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub channel: Option<ChannelSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserSnapshot {
	pub id: String,
	pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelSnapshot {
	pub id: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub guild_id: Option<String>,
	pub name: String,
	pub kind: u8,
	/// The category (or, for a thread, the parent channel) this channel sits under.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub parent_id: Option<String>,
	/// The channel's position among its siblings, as the server orders them.
	#[serde(default)]
	pub position: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelDirectorySnapshot {
	pub items: Vec<ChannelSnapshot>,
	pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineSnapshot {
	pub channel_id: String,
	pub messages: Vec<MessageSnapshot>,
	pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageSnapshot {
	pub id: String,
	pub author: UserSnapshot,
	pub content: String,
	pub attachment_count: u16,
	pub edited: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MembersSnapshot {
	pub channel_id: String,
	pub items: Vec<UserSnapshot>,
	pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresenceSnapshot {
	pub items: Vec<PresenceEntry>,
	pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresenceEntry {
	pub user_id: String,
	pub status: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceSnapshot {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub channel_id: Option<String>,
	pub phase: String,
	pub muted: bool,
	pub deafened: bool,
	pub camera: bool,
	pub streaming: bool,
	pub participants: Vec<String>,
	/// Tracked voice participants across channels, with display names and voice flags when
	/// the host has them; at most [`MAX_VOICE_ROSTER`] entries, snowflake ID strings and
	/// names of at most 256 bytes. Empty on hosts predating the roster; `participants`
	/// stays the bounded ID-only list of the current call.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub roster: Vec<VoiceRosterEntry>,
}

/// One tracked voice participant. `name` is the resolved display name when member data is
/// loaded; `speaking` reflects the host's current speaking indication, not measured audio.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceRosterEntry {
	pub guild_id: String,
	pub channel_id: String,
	pub user_id: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub name: Option<String>,
	pub muted: bool,
	pub deafened: bool,
	pub server_muted: bool,
	pub server_deafened: bool,
	pub speaking: bool,
	/// Avatar hash of the resolved user (not image bytes or a URL); absent until member
	/// data loads or when the user has no avatar. Added after `speaking`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub avatar: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadSnapshot {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub channel_id: Option<String>,
	pub unread: Option<bool>,
	pub mentions: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalSettingsSnapshot {
	pub zoom_percent: u16,
	pub sidebar_width: u16,
	pub show_members: bool,
	pub animate_gifs: bool,
	pub hide_media_links: bool,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub smooth_scrolling: Option<bool>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub scroll_speed_percent: Option<u16>,
}

/// Omitted preferences keep their current values when the user approves the proposal.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalSettingsPatch {
	#[serde(skip_serializing_if = "Option::is_none")]
	pub zoom_percent: Option<u16>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub sidebar_width: Option<u16>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub show_members: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub animate_gifs: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub hide_media_links: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub smooth_scrolling: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub scroll_speed_percent: Option<u16>,
}

/// Device-local notification preferences, available only with an explicit grant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationSettingsSnapshot {
	pub new_message: bool,
	pub current_channel: bool,
	pub incoming_ring: bool,
	pub outgoing_ring: bool,
	pub disable_sounds: bool,
	pub unread_badge: bool,
	pub mute: bool,
	pub unmute: bool,
	pub deafen: bool,
	pub undeafen: bool,
	pub camera_on: bool,
	pub screen_share_on: bool,
	pub user_join: bool,
	pub user_leave: bool,
	pub volume: u8,
}

/// Omitted preferences keep their current values when the user approves the proposal.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationSettingsPatch {
	#[serde(skip_serializing_if = "Option::is_none")]
	pub new_message: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub current_channel: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub incoming_ring: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub outgoing_ring: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub disable_sounds: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub unread_badge: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub mute: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub unmute: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub deafen: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub undeafen: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub camera_on: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub screen_share_on: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub user_join: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub user_leave: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub volume: Option<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppEventKind {
	Reactions,
	Pins,
	Typing,
	Polls,
	Threads,
	Roles,
	Permissions,
	Recovered,
	MessageDetails,
	Relationships,
	Account,
	Channels,
	Members,
	Presence,
	ReadState,
	Ready,
	Navigation,
	Connection,
	Context,
	Voice,
	Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionResultStatus {
	Accepted,
	Rejected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionResultCode {
	Accepted,
	ContextChanged,
	Unavailable,
	Invalid,
	Denied,
	Failed,
}

/// Bounded result of applying a tracked proposal. This reports host acceptance, not network completion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionResult {
	pub request_id: String,
	pub status: ActionResultStatus,
	pub code: ActionResultCode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppView {
	Friends,
	Search,
	Pins,
	Members,
	Threads,
	Settings,
	Account,
	ProfileSettings,
	Appearance,
	MessagingPermissions,
	Notifications,
	Activity,
	Keybinds,
	Storage,
	Updates,
	Extensions,
	Themes,
	VoiceSettings,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioSettingsSnapshot {
	pub input_percent: u16,
	pub output_percent: u16,
	pub push_to_talk: bool,
	pub input_profile: String,
	pub suppression: String,
	pub suppression_level: u8,
	pub echo_cancellation: bool,
	pub automatic_gain: bool,
	pub sensitivity_db: Option<i16>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnPresenceSnapshot {
	pub status: String,
	pub custom_status: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub expires_at_ms: Option<u64>,
	pub share_game_activity: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OwnProfilePatch {
	#[serde(skip_serializing_if = "Option::is_none")]
	pub global_name: Option<String>,
	pub clear_global_name: bool,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub bio: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub pronouns: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub accent_color: Option<u32>,
	pub clear_accent_color: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OwnPresencePatch {
	#[serde(skip_serializing_if = "Option::is_none")]
	pub status: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub custom_status: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub clear_after_seconds: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettingsPatch {
	#[serde(skip_serializing_if = "Option::is_none")]
	pub input_percent: Option<u16>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub output_percent: Option<u16>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub push_to_talk: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub input_profile: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub suppression: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub suppression_level: Option<u8>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub echo_cancellation: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub automatic_gain: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub sensitivity_db: Option<i16>,
	pub open_microphone: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionOverwriteInput {
	pub id: String,
	pub kind: u8,
	pub allow: String,
	pub deny: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelEditInput {
	pub name: String,
	pub topic: String,
	pub slowmode: u32,
	pub nsfw: bool,
	pub overwrites: Vec<PermissionOverwriteInput>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelPositionInput {
	pub channel_id: String,
	pub position: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerTraitInput {
	pub label: String,
	pub emoji: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerSettingsPatch {
	pub name: Option<String>,
	pub banner_color: Option<u32>,
	pub traits: Option<Vec<ServerTraitInput>>,
	pub description: Option<String>,
	pub system_channel_id: Option<String>,
	pub clear_system_channel: bool,
	pub system_channel_flags: Option<u64>,
	pub activity_feed: Option<bool>,
	pub default_message_notifications: Option<u8>,
	pub afk_channel_id: Option<String>,
	pub clear_afk_channel: bool,
	pub afk_timeout: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RolePatch {
	pub name: Option<String>,
	pub primary_color: Option<u32>,
	pub secondary_color: Option<u32>,
	pub tertiary_color: Option<u32>,
	pub permissions: Option<String>,
	pub permission_mask: Option<String>,
	pub hoist: Option<bool>,
	pub mentionable: Option<bool>,
	pub unicode_emoji: Option<String>,
	pub clear_unicode_emoji: bool,
}

/// App operation proposed by a foreground action; the host revalidates it at Apply.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AppAction {
	OpenFriendDm {
		user_id: String,
	},
	SetFriendNickname {
		user_id: String,
		text: String,
	},
	SetUserNote {
		user_id: String,
		text: String,
	},
	AddFriend {
		username: String,
	},
	RemoveFriend {
		user_id: String,
	},
	ResolveFriendRequest {
		user_id: String,
		accept: bool,
	},
	SetUserBlocked {
		user_id: String,
		blocked: bool,
	},
	SetOwnProfile {
		profile: OwnProfilePatch,
	},
	SetOwnPresence {
		presence: OwnPresencePatch,
	},
	SetActivitySharing {
		enabled: bool,
	},
	SetAudioSettings {
		settings: AudioSettingsPatch,
	},
	SetParticipantAudio {
		user_id: String,
		volume_percent: Option<u16>,
		muted: Option<bool>,
	},
	SetStreamAudio {
		volume_percent: Option<u16>,
		muted: Option<bool>,
	},
	WatchStream {
		user_id: String,
	},
	StopWatching,
	DeclineCall {
		channel_id: String,
	},
	JoinVoice {
		channel_id: String,
		ring: bool,
		muted: bool,
		deafened: bool,
	},
	SetCamera {
		enabled: bool,
	},
	OpenAttachmentPicker {
		channel_id: String,
	},
	SelectAudioDevices {
		input_id: Option<String>,
		output_id: Option<String>,
	},
	RefreshMediaDevices,
	SelectCameraDevice {
		device_id: Option<String>,
	},
	OpenScreenSharePicker,
	StopScreenShare,
	RequestMessageSearch {
		query: String,
		before_id: Option<String>,
	},
	RequestPins {
		before: Option<String>,
	},
	RequestArchives {
		parent_id: String,
		kind: ArchiveQueryKind,
		before: Option<String>,
	},
	RequestMemberSearch {
		channel_id: String,
		query: String,
	},
	RequestProfile {
		user_id: String,
		guild_id: Option<String>,
	},
	RequestGifs {
		query: Option<String>,
	},
	SetMessagingSettings {
		change: MessagingSettingsChange,
	},
	SetGuildFolders {
		base_version: u64,
		folders: Vec<GuildFolderInput>,
	},
	OpenJoinServer {
		invite: String,
	},
	SendServerInvite {
		guild_id: String,
		user_id: String,
	},
	OpenServerAdmin {
		guild_id: String,
		page: ServerAdminPage,
	},
	OpenGroupEditor {
		channel_id: String,
	},
	OpenExternalLink {
		url: String,
	},

	SendMessage {
		channel_id: String,
		content: String,
	},
	SendReply {
		channel_id: String,
		message_id: String,
		content: String,
		mention: bool,
	},
	SendSticker {
		channel_id: String,
		sticker_id: String,
	},
	ForwardMessage {
		channel_id: String,
		message_id: String,
		target_channel_ids: Vec<String>,
		note: String,
	},
	EditMessage {
		channel_id: String,
		message_id: String,
		content: String,
	},
	DeleteMessage {
		channel_id: String,
		message_id: String,
	},
	SetReaction {
		channel_id: String,
		message_id: String,
		emoji: String,
		add: bool,
	},
	SetMessagePinned {
		channel_id: String,
		message_id: String,
		pinned: bool,
	},
	MarkRead {
		channel_id: String,
		message_id: String,
	},
	MarkChannelRead {
		channel_id: String,
	},
	MarkUnread {
		channel_id: String,
		message_id: String,
	},
	MarkGuildRead {
		guild_id: String,
	},
	JumpToUnread,
	CreateThread {
		channel_id: String,
		name: String,
		message_id: Option<String>,
	},
	CreateForumPost {
		parent_id: String,
		title: String,
		content: String,
	},
	SetThreadArchived {
		channel_id: String,
		archived: bool,
	},
	SetThreadLocked {
		channel_id: String,
		locked: bool,
	},
	SetThreadFollowed {
		channel_id: String,
		followed: bool,
	},
	SetThreadPinned {
		channel_id: String,
		pinned: bool,
	},
	RenameThread {
		channel_id: String,
		name: String,
	},
	SetChannelMute {
		channel_id: String,
		duration_seconds: Option<u32>,
	},
	SetChannelNotifications {
		channel_id: String,
		level: u8,
	},
	SetGuildHideMuted {
		guild_id: String,
		hide: bool,
	},
	/// Your notification settings for one server; omitted fields stay unchanged.
	SetServerNotifications {
		guild_id: String,
		/// 0 all messages, 1 only mentions, 2 nothing, 3 the server default.
		level: Option<u8>,
		muted: Option<bool>,
		suppress_everyone: Option<bool>,
		suppress_roles: Option<bool>,
	},
	CreateChannel {
		guild_id: String,
		name: String,
		kind: String,
	},
	CreateCategory {
		guild_id: String,
		name: String,
	},
	DuplicateChannel {
		channel_id: String,
		name: String,
	},
	EditChannel {
		channel_id: String,
		before: ChannelEditInput,
		after: ChannelEditInput,
	},
	DeleteChannel {
		channel_id: String,
	},
	MoveChannel {
		channel_id: String,
		parent_id: Option<String>,
		position: i32,
		lock_permissions: bool,
		shifts: Vec<ChannelPositionInput>,
	},
	CreateServerInvite {
		guild_id: String,
		channel_id: Option<String>,
		max_age: u32,
		max_uses: u16,
		temporary: bool,
	},
	LeaveServer {
		guild_id: String,
	},
	UpdateServerSettings {
		guild_id: String,
		settings: ServerSettingsPatch,
	},
	CreateRole {
		guild_id: String,
		role: RolePatch,
	},
	EditRole {
		guild_id: String,
		role_id: String,
		role: RolePatch,
	},
	DeleteRole {
		guild_id: String,
		role_id: String,
	},
	MoveRole {
		guild_id: String,
		role_id: String,
		position: i32,
	},
	SetMemberRole {
		guild_id: String,
		user_id: String,
		role_id: String,
		assigned: bool,
	},
	SetMemberNickname {
		guild_id: String,
		user_id: String,
		nickname: String,
	},
	KickMember {
		guild_id: String,
		user_id: String,
	},
	PruneMembers {
		guild_id: String,
		days: u8,
		execute: bool,
	},
	SetMemberListVisible {
		guild_id: String,
		enabled: bool,
	},
	RenameServerEmoji {
		guild_id: String,
		emoji_id: String,
		name: String,
	},
	DeleteServerEmoji {
		guild_id: String,
		emoji_id: String,
	},
	LeaveGroup {
		channel_id: String,
	},
	RenameGroup {
		channel_id: String,
		name: String,
	},
	CloseDm {
		channel_id: String,
	},
	SetConversationMuted {
		channel_id: String,
		muted: bool,
	},
}

/// One host proposal per response, applied only after explicit user confirmation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostEffect {
	AppAction {
		action: AppAction,
	},
	TrackedAppAction {
		request_id: String,
		action: AppAction,
	},
	Navigate {
		channel_id: String,
	},
	Home,
	OpenView {
		view: AppView,
	},
	OpenProfile {
		user_id: String,
	},
	JumpToMessage {
		channel_id: String,
		message_id: String,
	},
	Search {
		query: String,
	},
	Notice {
		text: String,
	},
	CopyText {
		text: String,
	},
	SetVoice {
		muted: bool,
		deafened: bool,
	},
	LeaveVoice,
	SetLocalSettings {
		settings: LocalSettingsPatch,
	},
	SetNotificationSettings {
		settings: NotificationSettingsPatch,
	},
}

use crate::{Invocation, MessageEvent, Output};

/// Optional app data is capability-scoped; the original invocation types stay unchanged.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInvocation {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub host: Option<crate::HostInfo>,
	#[serde(flatten)]
	pub invocation: Invocation,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub message_event: Option<MessageEvent>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub app: Option<AppSnapshot>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub app_event: Option<AppEventKind>,
}

/// Opt-in action feedback while preserving `AppInvocation` struct-literal compatibility.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtendedAppInvocation {
	#[serde(flatten)]
	pub invocation: AppInvocation,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub action_result: Option<ActionResult>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub queries: Option<crate::QuerySnapshot>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub messaging_settings: Option<crate::MessagingSettingsSnapshot>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub guild_folders: Option<crate::GuildFoldersSnapshot>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppOutput {
	#[serde(flatten)]
	pub output: Output,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub effects: Vec<HostEffect>,
}
