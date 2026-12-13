//! Versioned, bounded local extensions. No Discord or native platform access is exposed.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod runtime;
pub use runtime::invoke;
mod rich_presence;
pub use rich_presence::*;
mod discovery;
pub use discovery::*;
mod conversation_activity;
pub use conversation_activity::*;
mod message_content;
pub use message_content::*;
mod forum_data;
pub use forum_data::*;
mod channel_metadata;
pub use channel_metadata::*;
mod member_details;
pub use member_details::*;
mod app;
pub use app::*;
mod extended;
pub use extended::*;
mod start_screen;
pub use start_screen::*;
mod interface_ui;
pub use interface_ui::*;
mod media_picker;
pub use media_picker::*;

pub const API_VERSION: u32 = 1;
pub const MAX_PACKAGE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_MODULE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_BACKGROUND_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_PREVIEW_BYTES: usize = 256 * 1024;
pub const MAX_CATALOG_BYTES: usize = 1024 * 1024;
pub const MAX_IO_BYTES: usize = 256 * 1024;
pub const MAX_EVENT_CONTENT_BYTES: usize = 16 * 1024;
pub const MAX_STORAGE_BYTES: usize = 1024 * 1024;
pub const MAX_PLUGINS: usize = 8;
pub const MAX_PANEL_ELEMENTS: usize = 64;
pub const MAX_CAPABILITIES: usize = 64;
/// Minimum delay between completed host-scheduled appearance ticks.
pub const TICK_MIN_INTERVAL_MS: u64 = 250;

#[derive(Debug, thiserror::Error)]
pub enum Error {
	#[error("Extension exceeds its resource limit")]
	Limit,
	#[error("Invalid extension document")]
	Invalid,
	#[error("Unsupported extension API version")]
	Version,
	#[error("Extension capability was not granted")]
	Capability,
	#[error("Invalid or unsupported WebAssembly module")]
	Module,
	#[error("Extension execution could not start; check its Wasm exports and runtime requirements")]
	Execution,
	#[error("Extension exhausted its execution fuel; reduce handler work or requested data")]
	Fuel,
	#[error(
		"Extension memory or table allocation failed; reduce allocations within the sandbox limits"
	)]
	Memory,
	#[error("Extension exhausted its call stack; reduce recursion and stack allocations")]
	Stack,
	#[error(
		"Extension handler trapped; check for panics, invalid memory access or arithmetic errors"
	)]
	Trap,
	#[error("Extension input is invalid; check the action and input field schema")]
	Input,
	#[error(
		"Extension input exceeds its limits; reduce requested data, form values or saved storage"
	)]
	InputLimit,
	#[error("Extension response exceeds its limits; reduce panel elements, text or saved storage")]
	OutputLimit,
	#[error("Extension returned no response; check SDK input decoding and output serialization")]
	Handler,
	#[error("Extension returned an invalid response; check the output JSON schema and ABI buffer")]
	Output,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionKind {
	Plugin,
	Theme,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
	RichPresence,
	RelationshipControl,
	AccountControl,
	AudioSettings,
	VoiceConnect,
	CameraControl,

	MessageSend,
	MessageManage,
	ReactionsControl,
	ReadStateControl,
	ThreadsControl,
	ChannelControl,
	ServerControl,
	RoleControl,
	ModerationControl,
	MediaControl,
	ActionFeedback,
	DataQueries,
	MessagingSettings,
	GuildFolders,

	MessageContent,
	ForumData,
	ConversationActivity,
	ChannelMetadata,
	MemberDetails,
	SelectedMessage,
	Composer,
	Storage,
	DeletedMessages,
	ImageSharing,
	Appearance,
	MessageEvents,
	AppContext,
	ChannelDirectory,
	Timeline,
	Members,
	Presence,
	VoiceState,
	ReadState,
	LocalSettings,
	NotificationSettings,
	Navigation,
	LocalNotices,
	ClipboardWrite,
	VoiceControl,
	AppEvents,
	AccountProfile,
	GuildDirectory,
	ChannelDetails,
	DataEvents,
	MessageDetails,
	/// Read loaded attachment links, including signed CDN URLs, without bytes.
	AttachmentUrls,
	Relationships,
	ExternalNavigation,
	/// Add entries to user, channel, server and role context menus.
	ContextMenus,
	/// Switch on host-defined interface tweaks from activation and panel actions.
	InterfaceTweaks,
	/// Replace the client's main panes with a declarative tree of rows.
	InterfaceUi,
	/// Customize the start (connecting) screen shown before any account loads.
	StartScreen,
	/// Add a dismissible, client-only preview to the selected conversation.
	LocalMessages,
	/// Apply allowed notification and mute changes for your own account from message- and
	/// app-event handlers, without an Apply button.
	BackgroundEffects,
	/// Display a labeled, reversible alternative to the loaded message's original text.
	MessageAlternatives,
	/// Show short status text beside the composer in response to draft changes.
	ComposerStatus,
	/// Show a bounded native thumbnail picker from a composer action.
	MediaPicker,
	/// Add one star action to each attachment and receive the clicked attachment.
	AttachmentActions,
}

/// Host-defined interface behavior that a plugin may switch on for the whole client from
/// its activation or panel actions. Each tweak stays on while any enabled plugin requests it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceTweak {
	/// Typing indicators show still dots instead of animating.
	StaticTypingIndicator,
	/// Profiles use the client's colors instead of the member's profile theme.
	PlainProfiles,
	/// A member's roles show in full instead of collapsing into a `+N` chip.
	ExpandedRoles,
	/// Pending friend and message request counts stay off the Home button, the Pending tab
	/// and the message-request list.
	HiddenRequestCounts,
	/// A direct or group conversation alerts once until it is read, instead of for every
	/// message.
	OnePingPerDirectMessage,
	/// Messages from users you blocked are left out of conversations.
	HiddenBlockedMessages,
	/// Profiles leave out your private note about the member; the user menu still edits it.
	HiddenProfileNotes,
	/// The stream preview shown on hovering a live participant is twice as large, up to the
	/// preview image's own resolution.
	LargeStreamPreview,
	/// Double-clicking a message's blank space edits your own message or replies to someone
	/// else's, in place of the double-click reaction.
	DoubleClickReplyEdit,
	/// Close the other expanded server folders when a folder is toggled and several remain open.
	SingleOpenFolder,
	/// Opens forums in list view; takes precedence over `ForumGalleryView`.
	ForumListView,
	/// Opens forums in gallery view.
	ForumGalleryView,
	/// Opens forums ordered by recent activity; takes precedence over `ForumSortByCreation`.
	ForumSortByActivity,
	/// Opens forums ordered by newest post.
	ForumSortByCreation,
	/// Draft edits do not broadcast an outbound typing indicator.
	SilentTyping,
	/// Color names in the typing indicator by their current highest colored role.
	TypingRoleColors,
	/// User mentions take the mentioned member's highest colored role when known.
	UserMentionRoleColors,
	/// The composer GIF button starts a fresh browse on saved GIFs.
	GifFavoritesFirst,
	/// Primary-clicking the composer attachment button chooses files; right-click and keyboard
	/// activation open its menu.
	DirectUploadButton,
	/// Links in messages you send lose known tracking parameters (such as `utm_*`, `fbclid`
	/// or `si`) just before sending; the rest of the text is unchanged.
	CleanOutgoingLinks,
	/// Files you attach are renamed to a random name that keeps the extension.
	AnonymousUploadNames,
	/// Emoji picker cells and reaction chips gain a context-menu entry that copies the emoji
	/// as message markup, such as `<:name:id>` for a custom emoji.
	CopyEmojiMarkup,
	/// Image context menus gain "Search image with" entries that open a reverse image search
	/// for the image's public link in the browser.
	ReverseImageSearch,
}

impl InterfaceTweak {
	/// Every tweak this host supports.
	pub const ALL: &'static [Self] = &[
		Self::StaticTypingIndicator,
		Self::PlainProfiles,
		Self::ExpandedRoles,
		Self::HiddenRequestCounts,
		Self::OnePingPerDirectMessage,
		Self::HiddenBlockedMessages,
		Self::HiddenProfileNotes,
		Self::LargeStreamPreview,
		Self::DoubleClickReplyEdit,
		Self::SingleOpenFolder,
		Self::ForumListView,
		Self::ForumGalleryView,
		Self::ForumSortByActivity,
		Self::ForumSortByCreation,
		Self::SilentTyping,
		Self::TypingRoleColors,
		Self::UserMentionRoleColors,
		Self::GifFavoritesFirst,
		Self::DirectUploadButton,
		Self::CleanOutgoingLinks,
		Self::AnonymousUploadNames,
		Self::CopyEmojiMarkup,
		Self::ReverseImageSearch,
	];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Surface {
	Message,
	/// A star overlay on one image, video, audio or file attachment.
	Attachment,
	Composer,
	Panel,
	Activation,
	MessageEvent,
	AppEvent,
	/// Host-scheduled appearance update. Each call is a fresh Wasm invocation.
	Tick,
	/// An entry in a user's context menu; the invocation names the user.
	User,
	/// An entry in a channel's context menu; the invocation names the channel.
	Channel,
	/// An entry in a server's context menu; the invocation names the server.
	Server,
	/// An entry in a role's context menu; the invocation names the role and its server.
	Role,
	/// Read the draft after typing pauses and return status text.
	Draft,
}

/// Why an unattended composer action ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hook {
	/// The current draft changed.
	Draft,
}

impl Surface {
	/// Context-menu surfaces whose invocation carries a [`MenuTarget`].
	pub fn is_context_menu(self) -> bool {
		matches!(self, Self::User | Self::Channel | Self::Server | Self::Role)
	}
}

/// Where an action sits. A plugin the user keeps grouped shows its actions under its name
/// in "Extensions" (menus) or "Tools" (composer) instead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
	/// Menus: first entries, above Serein's own.
	Top,
	/// Message menu: right after the copy entries, where Discord places Translate. The
	/// default for message actions; other menus treat it as `top`.
	#[default]
	AfterCopy,
	/// Menus: last entries, below Serein's own.
	Bottom,
	/// Message actions: a button in the toolbar shown while hovering a message. Needs an icon.
	Toolbar,
	/// Composer actions: a button in the composer bar. Needs an icon.
	Bar,
	/// Composer actions: an entry in the composer's "Tools" menu.
	Tools,
}

impl Placement {
	/// Whether `surface` can show an action placed here.
	pub fn fits(self, surface: Surface) -> bool {
		match self {
			Self::Top | Self::AfterCopy | Self::Bottom => {
				surface == Surface::Message || surface.is_context_menu()
			}
			Self::Toolbar => surface == Surface::Message,
			Self::Bar | Self::Tools => surface == Surface::Composer,
		}
	}
}

/// Largest SVG accepted as an action icon.
pub const MAX_ACTION_ICON_BYTES: usize = 8 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
	pub id: String,
	pub label: String,
	pub surface: Surface,
	/// The plugin's own SVG glyph, drawn beside the label and as toolbar and composer buttons;
	/// Serein uses only its shape and tints it like its own icons.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub icon: Option<String>,
	/// Where the action sits, unless the user keeps its plugin grouped under its name.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub placement: Option<Placement>,
	/// Groups the action under the plugin's own submenu with this name, as
	/// "Privacy Pruning ›" does in Discord.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub menu: Option<String>,
	/// A composer button that stays on or off; Serein keeps the state and passes it to the
	/// action as the `on` value ("true" or "false").
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub toggle: bool,
	/// A toggle's icon while it is on, such as a crossed-out keyboard.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub icon_on: Option<String>,
	/// A composer bar button shown only while the draft has text, like Preview.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub needs_draft: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
	pub api_version: u32,
	pub id: String,
	pub name: String,
	pub version: String,
	pub author: String,
	pub license: String,
	pub source: String,
	pub kind: ExtensionKind,
	#[serde(default)]
	pub capabilities: Vec<Capability>,
	#[serde(default)]
	pub actions: Vec<Action>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemePalette {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub background: Option<Background>,
	#[serde(default)]
	pub colors: BTreeMap<String, String>,
	#[serde(default)]
	pub backdrop: Option<[String; 2]>,
}

/// Image settings for the package's single embedded static background.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Background {
	pub opacity: u8,
	pub fit: BackgroundFit,
	pub target: BackgroundTarget,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub sections: Option<SectionOpacity>,
}

impl Default for Background {
	fn default() -> Self {
		Self {
			opacity: 25,
			fit: BackgroundFit::Cover,
			target: BackgroundTarget::Window,
			sections: None,
		}
	}
}

/// Surface coverage over one continuous window image; text and controls stay opaque.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SectionOpacity {
	pub top_bar: u8,
	pub server_list: u8,
	pub channel_list: u8,
	pub message_list: u8,
	pub member_list: u8,
	pub composer: u8,
}
impl Default for SectionOpacity {
	fn default() -> Self {
		Self {
			top_bar: 85,
			server_list: 85,
			channel_list: 85,
			message_list: 75,
			member_list: 85,
			composer: 90,
		}
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundFit {
	#[default]
	Cover,
	Contain,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundTarget {
	#[default]
	Window,
	Chat,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
	#[serde(default)]
	pub light: ThemePalette,
	#[serde(default)]
	pub dark: ThemePalette,
	#[serde(default)]
	pub style: ThemeStyle,
}

/// Native control metrics in logical pixels. Omitted fields inherit the active theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThemeStyle {
	#[serde(skip_serializing_if = "Option::is_none")]
	pub transparency_blur: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub transparency: Option<u8>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub blur: Option<u8>,
	/// Legacy switch: transparency now always covers every surface. Older themes that still
	/// set it keep parsing; the value is ignored and never written back.
	#[serde(skip_serializing)]
	pub transparent_all: Option<bool>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub body_size: Option<u8>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub heading_size: Option<u8>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub button_size: Option<u8>,
	/// Shared icon glyph size baseline in logical pixels; hit regions stay independent.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub icon_size: Option<u8>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub small_size: Option<u8>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub monospace_size: Option<u8>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub item_spacing: Option<[u8; 2]>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub button_padding: Option<[u8; 2]>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub control_height: Option<u8>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub widget_radius: Option<u8>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub window_radius: Option<u8>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub menu_radius: Option<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub background_image: Vec<u8>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub cover_image: Vec<u8>,
	pub manifest: Manifest,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub theme: Option<Theme>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub wasm: Vec<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
	pub api_version: u32,
	pub entries: Vec<CatalogEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogEntry {
	#[serde(default)]
	pub description: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub preview: Option<Preview>,
	pub manifest: Manifest,
	pub release_url: String,
	pub sha256: String,
	pub download_bytes: u64,
	pub source_commit: String,
}

/// A creator-supplied shop image, pinned independently from executable packages.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
	pub url: String,
	pub sha256: String,
	pub download_bytes: u64,
}

impl Preview {
	pub fn validate(&self) -> Result<(), Error> {
		if !valid_https_url(&self.url)
			|| self.sha256.len() != 64
			|| !self.sha256.bytes().all(|b| b.is_ascii_hexdigit())
			|| self.download_bytes == 0
			|| self.download_bytes > MAX_PREVIEW_BYTES as u64
		{
			return Err(Error::Invalid);
		}
		Ok(())
	}
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invocation {
	pub action: String,
	#[serde(default)]
	pub selected_message: Option<String>,
	/// IDs of the message whose menu action was chosen; sent with `selected_message`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub selected_message_ref: Option<Box<SelectedMessageRef>>,
	/// The attachment whose star action was clicked.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub selected_attachment_ref: Option<Box<SelectedAttachmentRef>>,
	/// The embed media whose star action was clicked.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub selected_embed_ref: Option<Box<SelectedEmbedRef>>,
	/// What a `user`, `channel` or `server` menu action was chosen on.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub menu_target: Option<Box<MenuTarget>>,
	#[serde(default)]
	pub composer: Option<String>,
	#[serde(default)]
	pub storage: Option<String>,
	#[serde(default)]
	pub values: BTreeMap<String, String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub message_event: Option<Box<MessageEvent>>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub app: Option<Box<AppSnapshot>>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub app_event: Option<AppEventKind>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub action_result: Option<ActionResult>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub queries: Option<Box<QuerySnapshot>>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub messaging_settings: Option<Box<MessagingSettingsSnapshot>>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub guild_folders: Option<Box<GuildFoldersSnapshot>>,
	/// Milliseconds elapsed since this plugin was enabled for the current session.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tick_ms: Option<u64>,
	/// True when the host routed a double click on an interface row or dock item, or
	/// Enter on the focused row or dock item; single clicks and Space leave it false.
	/// Panel button activations leave it false.
	#[serde(default, skip_serializing_if = "interface_ui::is_false")]
	pub double_clicked: bool,
	/// Absent for ordinary, user-invoked actions.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub hook: Option<Hook>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageEventKind {
	Create,
	Update,
	Delete,
	/// A loaded text message entered the visible conversation; only alternative providers receive this.
	Shown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageEvent {
	pub kind: MessageEventKind,
	pub channel_id: String,
	pub message_id: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub author_id: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub content: Option<String>,
}

/// A plugin's labeled alternative for the original content of a loaded message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageAlternative {
	pub channel_id: String,
	pub message_id: String,
	pub text: String,
	/// Short tooltip identifying the alternative.
	pub note: String,
	#[serde(default)]
	pub show: bool,
}

pub const MAX_ALTERNATIVES: usize = 1;
pub const MAX_ALTERNATIVE_TEXT_BYTES: usize = 8 * 1024;
/// Maximum attachment IDs one plugin may mark for gold-star rendering.
pub const MAX_ATTACHMENT_MARKS: usize = 1_000;
/// Discord sends at most ten embeds per message; keep a generous fixed bound.
pub const MAX_EMBED_INDEX: usize = 64;

/// The message a `message` action was invoked on. These are the IDs the user just clicked,
/// so they are granted with `selected_message`, like the text itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectedMessageRef {
	pub channel_id: String,
	pub message_id: String,
	pub author_id: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub guild_id: Option<String>,
}

impl SelectedMessageRef {
	/// Checks that every ID is a Discord snowflake.
	pub fn validate(&self) -> Result<(), Error> {
		for id in [&self.channel_id, &self.message_id, &self.author_id]
			.into_iter()
			.chain(self.guild_id.iter())
		{
			app::entity_id(id)?;
		}
		Ok(())
	}
	/// Serialized ID bytes, for invocation size budgets.
	pub fn bytes(&self) -> usize {
		self.channel_id.len()
			+ self.message_id.len()
			+ self.author_id.len()
			+ self.guild_id.as_ref().map_or(0, String::len)
	}
}

/// The attachment a star action was clicked on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectedAttachmentRef {
	pub channel_id: String,
	pub message_id: String,
	pub attachment: AttachmentSnapshot,
}

/// Which media field of an embed a star belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmbedMediaSlot {
	Image,
	Thumbnail,
	Video,
}

impl EmbedMediaSlot {
	pub fn as_str(self) -> &'static str {
		match self {
			Self::Image => "image",
			Self::Thumbnail => "thumbnail",
			Self::Video => "video",
		}
	}
}

/// The embed media a star action was clicked on. Embeds have no attachment ID, so the
/// message, embed position and media slot identify it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectedEmbedRef {
	pub channel_id: String,
	pub message_id: String,
	/// Zero-based embed position in the message.
	pub embed_index: u16,
	pub slot: EmbedMediaSlot,
	/// Validated HTTPS media link, present only with `attachment_urls`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub url: Option<String>,
}

impl SelectedEmbedRef {
	pub fn validate(&self) -> Result<(), Error> {
		app::entity_id(&self.channel_id)?;
		app::entity_id(&self.message_id)?;
		if usize::from(self.embed_index) > MAX_EMBED_INDEX {
			return Err(Error::Limit);
		}
		if let Some(url) = &self.url
			&& !model::valid_discord_attachment_url(url)
		{
			return Err(Error::Invalid);
		}
		Ok(())
	}
}

/// One embed media item a plugin marks as saved.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmbedMark {
	pub channel_id: String,
	pub message_id: String,
	pub embed_index: u16,
	pub slot: EmbedMediaSlot,
}

impl EmbedMark {
	pub fn validate(&self) -> Result<(), Error> {
		app::entity_id(&self.channel_id)?;
		app::entity_id(&self.message_id)?;
		if usize::from(self.embed_index) > MAX_EMBED_INDEX {
			return Err(Error::Limit);
		}
		Ok(())
	}

	pub fn key(&self) -> String {
		format!(
			"{}/{}/embed/{}/{}",
			self.channel_id,
			self.message_id,
			self.embed_index,
			self.slot.as_str()
		)
	}
}

impl SelectedAttachmentRef {
	pub fn validate(&self) -> Result<(), Error> {
		app::entity_id(&self.channel_id)?;
		app::entity_id(&self.message_id)?;
		app::entity_id(&self.attachment.id)?;
		app::label(&self.attachment.filename, 256)?;
		if let Some(content_type) = &self.attachment.content_type {
			app::label(content_type, 128)?;
		}
		if let Some(url) = &self.attachment.url
			&& !model::valid_discord_attachment_url(url)
		{
			return Err(Error::Invalid);
		}
		Ok(())
	}
}

/// One attachment a plugin currently marks as saved.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttachmentMark {
	pub channel_id: String,
	pub message_id: String,
	pub attachment_id: String,
}

impl AttachmentMark {
	pub fn validate(&self) -> Result<(), Error> {
		app::entity_id(&self.channel_id)?;
		app::entity_id(&self.message_id)?;
		app::entity_id(&self.attachment_id)
	}

	pub fn key(&self) -> String {
		format!(
			"{}/{}/{}",
			self.channel_id, self.message_id, self.attachment_id
		)
	}
}

/// The item a context-menu action was chosen on. IDs only: the plugin reads anything else
/// through its own data grants.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MenuTarget {
	User {
		user_id: String,
		/// The server the menu was opened in, if any.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		guild_id: Option<String>,
		/// The conversation the menu was opened in, if any.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		channel_id: Option<String>,
	},
	Channel {
		channel_id: String,
		#[serde(default, skip_serializing_if = "Option::is_none")]
		guild_id: Option<String>,
	},
	Server {
		guild_id: String,
	},
	/// Besides IDs, a role carries the name and color shown on the chip that was clicked.
	Role {
		guild_id: String,
		role_id: String,
		/// The member whose role list the menu was opened from, if any.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		user_id: Option<String>,
		name: String,
		/// `0xRRGGBB`; `0` when the role has no color.
		color: u32,
	},
}

/// Discord's role-name limit, in characters.
pub const MAX_ROLE_NAME_CHARS: usize = 100;

impl MenuTarget {
	/// The menu surface whose actions may receive this target.
	pub fn surface(&self) -> Surface {
		match self {
			Self::User { .. } => Surface::User,
			Self::Channel { .. } => Surface::Channel,
			Self::Server { .. } => Surface::Server,
			Self::Role { .. } => Surface::Role,
		}
	}
	/// Every ID the target carries, required ones first.
	fn ids(&self) -> impl Iterator<Item = &String> {
		let (first, second, third) = match self {
			Self::User {
				user_id,
				guild_id,
				channel_id,
			} => (Some(user_id), guild_id.as_ref(), channel_id.as_ref()),
			Self::Channel {
				channel_id,
				guild_id,
			} => (Some(channel_id), guild_id.as_ref(), None),
			Self::Server { guild_id } => (Some(guild_id), None, None),
			Self::Role {
				guild_id,
				role_id,
				user_id,
				..
			} => (Some(guild_id), Some(role_id), user_id.as_ref()),
		};
		first.into_iter().chain(second).chain(third)
	}
	/// Checks the target's IDs and, for a role, that its color is `0xRRGGBB` and its name is at
	/// most `MAX_ROLE_NAME_CHARS` characters without control characters.
	pub fn validate(&self) -> Result<(), Error> {
		self.ids().try_for_each(|id| app::entity_id(id))?;
		if let Self::Role { name, color, .. } = self
			&& (*color > 0xff_ffff
				|| name.chars().count() > MAX_ROLE_NAME_CHARS
				|| name.chars().any(char::is_control))
		{
			return Err(Error::Invalid);
		}
		Ok(())
	}
	/// Serialized ID and name bytes, for invocation size budgets.
	pub fn bytes(&self) -> usize {
		let name = match self {
			Self::Role { name, .. } => name.len(),
			_ => 0,
		};
		self.ids().map(String::len).sum::<usize>() + name
	}
}

impl MessageEvent {
	pub fn validate(&self) -> Result<(), Error> {
		for id in [&self.channel_id, &self.message_id]
			.into_iter()
			.chain(self.author_id.iter())
		{
			app::entity_id(id)?;
		}
		if self
			.content
			.as_ref()
			.is_some_and(|content| content.len() > MAX_EVENT_CONTENT_BYTES)
		{
			return Err(Error::Limit);
		}
		match self.kind {
			MessageEventKind::Create | MessageEventKind::Shown
				if self.author_id.is_none() || self.content.is_none() =>
			{
				Err(Error::Invalid)
			}
			MessageEventKind::Delete if self.author_id.is_some() || self.content.is_some() => {
				Err(Error::Invalid)
			}
			_ => Ok(()),
		}
	}
}

/// Maximum text in one private, client-only message preview.
pub const MAX_LOCAL_MESSAGE_BYTES: usize = 8 * 1024;

/// Text added to the current conversation without sending it to Discord.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalMessage {
	/// Empty or omitted means the conversation in which the action ran.
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub channel_id: String,
	/// Nonempty preview text, bounded by [`MAX_LOCAL_MESSAGE_BYTES`].
	pub content: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Output {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub rich_presence: Option<RichPresenceUpdate>,
	#[serde(default)]
	pub image_sharing: bool,
	#[serde(default)]
	pub preserve_deleted_messages: bool,
	#[serde(default)]
	pub appearance: Option<Theme>,
	#[serde(default)]
	pub replacement: Option<String>,
	#[serde(default)]
	pub panel: Vec<Element>,
	#[serde(default)]
	pub storage: Option<String>,
	/// Replaces the plugin's attachment marks; absent keeps them. Requires
	/// `attachment_actions`; activation and foreground actions.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub attachment_marks: Option<Vec<AttachmentMark>>,
	/// Replaces the plugin's embed-media marks; absent keeps them.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub embed_marks: Option<Vec<EmbedMark>>,
	/// Native composer picker content; requires `media_picker` and a composer action.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub media_picker: Option<MediaPicker>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub effects: Vec<HostEffect>,
	/// Replaces the plugin's interface tweaks; absent keeps them. Activation and panel actions
	/// with `interface_tweaks` only.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub interface_tweaks: Option<Vec<InterfaceTweak>>,
	/// Replaces the plugin's declarative interface tree; `None` restores the normal layout.
	/// Requires `interface_ui`; activation, panel, message-event and app-event actions.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub interface_ui: Option<InterfaceUi>,
	/// Replaces this plugin's device-level start screen; an explicit `null` clears it and an
	/// omitted field keeps it. Requires `start_screen`; activation and panel actions only.
	#[serde(
		default,
		skip_serializing_if = "Option::is_none",
		deserialize_with = "start_screen::present"
	)]
	pub start_screen: Option<Option<StartScreen>>,
	/// A private preview; requires `local_messages` and a foreground action.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub local_message: Option<LocalMessage>,
	/// One allowed notification or mute change applied without an Apply button. Message-event
	/// and app-event actions with `background_effects` only.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub background_effects: Vec<HostEffect>,
	/// Reversible message text overrides, requiring `message_alternatives`.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub alternatives: Vec<MessageAlternative>,
	/// Preview status text beside the composer; empty clears it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub composer_status: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Element {
	ActivityPreview {
		presence: Box<CustomRichPresence>,
	},
	Text {
		text: String,
	},
	Heading {
		text: String,
	},
	Separator,
	Row {
		children: Vec<Element>,
	},
	Button {
		id: String,
		label: String,
	},
	TextInput {
		id: String,
		label: String,
		value: String,
	},
	Checkbox {
		id: String,
		label: String,
		checked: bool,
	},
	Select {
		id: String,
		label: String,
		options: Vec<String>,
		value: String,
	},
	Slider {
		id: String,
		label: String,
		min: i32,
		max: i32,
		value: i32,
	},
}

pub fn valid_id(value: &str) -> bool {
	!value.is_empty()
		&& value.len() <= 64
		&& value
			.bytes()
			.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
		&& value.as_bytes()[0].is_ascii_alphanumeric()
		&& !matches!(
			value,
			"con"
				| "prn"
				| "aux"
				| "nul"
				| "com1"
				| "com2"
				| "com3"
				| "com4"
				| "com5"
				| "com6"
				| "com7"
				| "com8"
				| "com9"
				| "lpt1"
				| "lpt2"
				| "lpt3"
				| "lpt4"
				| "lpt5"
				| "lpt6"
				| "lpt7"
				| "lpt8"
				| "lpt9"
		)
}

/// Metadata and extension links never carry credentials, control characters or non-default
/// ports, and are opened only through an explicit host action.
pub fn valid_https_url(value: &str) -> bool {
	value.len() <= 2048
		&& !value
			.chars()
			.any(|c| c.is_control() || c.is_ascii_whitespace() || c == '\\')
		&& value.split_once("://").is_some_and(|(_, rest)| {
			!rest
				.split(['/', '?', '#'])
				.next()
				.unwrap_or_default()
				.contains('@')
		})
		&& url::Url::parse(value).is_ok_and(|url| {
			url.scheme() == "https"
				&& url.host_str().is_some()
				&& url.username().is_empty()
				&& url.password().is_none()
				// `url` reports the default HTTPS port as `None`, so this also rejects
				// every explicit port except the implicit or explicit 443.
				&& url.port().is_none()
		})
}

impl Manifest {
	/// Checks the manifest's version, identity, source URL, capabilities and actions, including
	/// that each action's surface has the capability it requires.
	pub fn validate(&self) -> Result<(), Error> {
		if self.api_version != API_VERSION {
			return Err(Error::Version);
		}
		if !valid_id(&self.id)
			|| !(valid_https_url(&self.source)
				|| self.kind == ExtensionKind::Theme && self.source.is_empty())
		{
			return Err(Error::Invalid);
		}
		for value in [&self.name, &self.version, &self.author, &self.license] {
			if value.is_empty() || value.len() > 128 || value.chars().any(char::is_control) {
				return Err(Error::Invalid);
			}
		}
		if self.capabilities.len() > MAX_CAPABILITIES || self.actions.len() > 16 {
			return Err(Error::Limit);
		}
		let mut capabilities = BTreeSet::new();
		if self.capabilities.iter().any(|c| !capabilities.insert(*c)) {
			return Err(Error::Invalid);
		}
		if capabilities.contains(&Capability::DataEvents)
			&& !capabilities.contains(&Capability::AppEvents)
		{
			return Err(Error::Capability);
		}
		if capabilities.contains(&Capability::ActionFeedback)
			&& (!capabilities.contains(&Capability::AppEvents)
				|| !self
					.actions
					.iter()
					.any(|action| action.surface == Surface::AppEvent))
		{
			return Err(Error::Capability);
		}
		if capabilities.contains(&Capability::DataQueries)
			&& (!capabilities.contains(&Capability::AppEvents)
				|| !self
					.actions
					.iter()
					.any(|action| action.surface == Surface::AppEvent))
		{
			return Err(Error::Capability);
		}
		for surface in [
			Surface::Activation,
			Surface::MessageEvent,
			Surface::AppEvent,
			Surface::Tick,
			Surface::Draft,
		] {
			if self
				.actions
				.iter()
				.filter(|action| action.surface == surface)
				.count()
				> 1
			{
				return Err(Error::Invalid);
			}
		}
		let mut ids = BTreeSet::new();
		for action in &self.actions {
			// The reserved interface-row action keeps the SDK's spelling.
			if !(valid_id(&action.id) || action.id == INTERFACE_CLICK_ACTION)
				|| !ids.insert(&action.id)
				|| action.label.is_empty()
				|| action.label.len() > 128
				|| action.label.chars().any(char::is_control)
				|| action.icon.as_deref().is_some_and(|svg| {
					svg.len() > MAX_ACTION_ICON_BYTES || !svg.trim_start().starts_with("<svg")
				})
				|| action
					.placement
					.is_some_and(|placement| !placement.fits(action.surface))
				|| action.menu.as_deref().is_some_and(|menu| {
					menu.is_empty()
						|| menu.len() > 64
						|| menu.chars().any(char::is_control)
						|| !(action.surface == Surface::Message || action.surface.is_context_menu())
				})
				|| (action.toggle && action.surface != Surface::Composer)
				|| action.icon_on.as_deref().is_some_and(|svg| {
					!action.toggle
						|| svg.len() > MAX_ACTION_ICON_BYTES
						|| !svg.trim_start().starts_with("<svg")
				})
				|| (action.needs_draft && action.surface != Surface::Composer)
			{
				return Err(Error::Invalid);
			}
			let required = match action.surface {
				Surface::Message => Some(Capability::SelectedMessage),
				Surface::Attachment => Some(Capability::AttachmentActions),
				Surface::Composer => Some(Capability::Composer),
				Surface::Panel => None,
				Surface::User | Surface::Channel | Surface::Server | Surface::Role => {
					Some(Capability::ContextMenus)
				}
				Surface::Activation => None,
				Surface::MessageEvent => Some(Capability::MessageEvents),
				Surface::AppEvent => Some(Capability::AppEvents),
				Surface::Tick => Some(Capability::Appearance),
				Surface::Draft => Some(Capability::Composer),
			};
			if required.is_some_and(|c| !capabilities.contains(&c)) {
				return Err(Error::Capability);
			}
			if action.surface == Surface::Draft
				&& !capabilities.contains(&Capability::ComposerStatus)
			{
				return Err(Error::Capability);
			}
		}
		if self
			.actions
			.iter()
			.filter(|action| action.surface == Surface::Attachment)
			.count()
			> 1
		{
			return Err(Error::Invalid);
		}
		if self.kind == ExtensionKind::Theme
			&& (!self.actions.is_empty() || !self.capabilities.is_empty())
		{
			return Err(Error::Invalid);
		}
		if self.kind == ExtensionKind::Plugin && self.actions.is_empty() {
			return Err(Error::Invalid);
		}
		Ok(())
	}
}

pub fn parse_color(value: &str) -> Result<[u8; 4], Error> {
	let bytes = value.as_bytes();
	if !matches!(bytes.len(), 7 | 9)
		|| bytes[0] != b'#'
		|| !bytes[1..].iter().all(u8::is_ascii_hexdigit)
	{
		return Err(Error::Invalid);
	}
	let mut rgba = [0, 0, 0, 255];
	for (i, pair) in bytes[1..].as_chunks::<2>().0.iter().enumerate() {
		let digit = |b: u8| {
			if b.is_ascii_digit() {
				b - b'0'
			} else {
				b.to_ascii_lowercase() - b'a' + 10
			}
		};
		rgba[i] = digit(pair[0]) * 16 + digit(pair[1]);
	}
	Ok(rgba)
}

impl Theme {
	/// Apply only explicitly supplied values, preserving the underlying theme's other tokens.
	pub fn overlay(&mut self, other: &Self) {
		for (base, overlay) in [
			(&mut self.light, &other.light),
			(&mut self.dark, &other.dark),
		] {
			base.colors.extend(overlay.colors.clone());
			base.background = overlay.background.or(base.background);
			if overlay.backdrop.is_some() {
				base.backdrop.clone_from(&overlay.backdrop);
			}
		}
		self.style.body_size = other.style.body_size.or(self.style.body_size);
		self.style.transparency_blur = other
			.style
			.transparency_blur
			.or(self.style.transparency_blur);
		self.style.transparency = other.style.transparency.or(self.style.transparency);
		self.style.blur = other.style.blur.or(self.style.blur);
		self.style.heading_size = other.style.heading_size.or(self.style.heading_size);
		self.style.button_size = other.style.button_size.or(self.style.button_size);
		self.style.icon_size = other.style.icon_size.or(self.style.icon_size);
		self.style.small_size = other.style.small_size.or(self.style.small_size);
		self.style.monospace_size = other.style.monospace_size.or(self.style.monospace_size);
		self.style.item_spacing = other.style.item_spacing.or(self.style.item_spacing);
		self.style.button_padding = other.style.button_padding.or(self.style.button_padding);
		self.style.control_height = other.style.control_height.or(self.style.control_height);
		self.style.widget_radius = other.style.widget_radius.or(self.style.widget_radius);
		self.style.window_radius = other.style.window_radius.or(self.style.window_radius);
		self.style.menu_radius = other.style.menu_radius.or(self.style.menu_radius);
	}

	pub fn validate(&self) -> Result<(), Error> {
		let style = self.style;
		if [style.transparency, style.blur]
			.into_iter()
			.flatten()
			.any(|value| value > 100)
			|| ![
				style.body_size,
				style.button_size,
				style.small_size,
				style.monospace_size,
			]
			.into_iter()
			.flatten()
			.all(|size| (10..=28).contains(&size))
			|| style
				.heading_size
				.is_some_and(|size| !(12..=40).contains(&size))
			|| style
				.icon_size
				.is_some_and(|size| !(16..=24).contains(&size))
			|| style
				.control_height
				.is_some_and(|size| !(24..=56).contains(&size))
			|| style
				.item_spacing
				.is_some_and(|sizes| sizes.into_iter().any(|size| size > 24))
			|| style
				.button_padding
				.is_some_and(|sizes| sizes.into_iter().any(|size| size > 24))
			|| [style.widget_radius, style.window_radius, style.menu_radius]
				.into_iter()
				.flatten()
				.any(|size| size > 24)
		{
			return Err(Error::Invalid);
		}
		const NAMES: &[&str] = &[
			"base",
			"sidebar",
			"chat",
			"raised",
			"hover",
			"selected",
			"border",
			"text_strong",
			"text",
			"muted",
			"link",
			"accent",
			"accent_text",
			"positive",
			"warning",
			"danger",
			"mention_bg",
			"mention_text",
		];
		for palette in [&self.light, &self.dark] {
			if palette.background.is_some_and(|background| {
				background.opacity > 100
					|| background.sections.is_some_and(|s| {
						[
							s.top_bar,
							s.server_list,
							s.channel_list,
							s.message_list,
							s.member_list,
							s.composer,
						]
						.into_iter()
						.any(|opacity| opacity > 100)
					})
			}) {
				return Err(Error::Invalid);
			}
			if palette.colors.len() > NAMES.len() {
				return Err(Error::Limit);
			}
			for (name, color) in &palette.colors {
				if !NAMES.contains(&name.as_str()) {
					return Err(Error::Invalid);
				}
				parse_color(color)?;
			}
			if let Some(stops) = &palette.backdrop {
				for color in stops {
					parse_color(color)?;
				}
			}
		}
		Ok(())
	}
}

impl Package {
	pub fn validate(&self) -> Result<(), Error> {
		self.manifest.validate()?;
		if self.background_image.len() > MAX_BACKGROUND_BYTES
			|| self.cover_image.len() > MAX_BACKGROUND_BYTES
		{
			return Err(Error::Limit);
		}
		match self.manifest.kind {
			ExtensionKind::Theme if self.wasm.is_empty() => {
				self.theme.as_ref().ok_or(Error::Invalid)?.validate()
			}
			ExtensionKind::Plugin
				if self.theme.is_none()
					&& self.background_image.is_empty()
					&& self.cover_image.is_empty() =>
			{
				if self.wasm.len() > MAX_MODULE_BYTES {
					return Err(Error::Limit);
				}
				runtime::validate_module(&self.wasm)
			}
			_ => Err(Error::Invalid),
		}
	}
}

pub fn parse_package(bytes: &[u8]) -> Result<Package, Error> {
	if bytes.len() > MAX_PACKAGE_BYTES {
		return Err(Error::Limit);
	}
	let mut package: Package = serde_json::from_slice(bytes).map_err(|_| Error::Invalid)?;
	// Creator theme IDs are case-insensitive; storage still uses validated lowercase IDs.
	// Keep plugin identities unchanged, including their action/capability references.
	if package.manifest.kind == ExtensionKind::Theme {
		package.manifest.id.make_ascii_lowercase();
	}
	package.validate()?;
	Ok(package)
}

pub fn parse_catalog(bytes: &[u8]) -> Result<Catalog, Error> {
	if bytes.len() > MAX_CATALOG_BYTES {
		return Err(Error::Limit);
	}
	let mut value: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| Error::Invalid)?;
	// Catalogs cached before the API Proxy plugin became a native setting still list it; drop
	// that entry instead of rejecting every other one. Packages requesting it stay rejected.
	if let Some(entries) = value
		.get_mut("entries")
		.and_then(serde_json::Value::as_array_mut)
	{
		entries.retain(|entry| {
			!entry["manifest"]["capabilities"]
				.as_array()
				.is_some_and(|caps| caps.iter().any(|cap| cap == "api_proxy"))
		});
	}
	let catalog: Catalog = serde_json::from_value(value).map_err(|_| Error::Invalid)?;
	if catalog.api_version != API_VERSION {
		return Err(Error::Version);
	}
	if catalog.entries.len() > 256 {
		return Err(Error::Limit);
	}
	let mut ids = BTreeSet::new();
	for entry in &catalog.entries {
		entry.manifest.validate()?;
		if !valid_https_url(&entry.manifest.source) {
			return Err(Error::Invalid);
		}
		if entry.description.len() > 1024
			|| entry.description.chars().count() > 256
			|| entry.description.chars().any(char::is_control)
		{
			return Err(Error::Invalid);
		}
		if let Some(preview) = &entry.preview {
			preview.validate()?;
		}
		if !ids.insert(&entry.manifest.id)
			|| !valid_https_url(&entry.release_url)
			|| entry.sha256.len() != 64
			|| !entry.sha256.bytes().all(|b| b.is_ascii_hexdigit())
		{
			return Err(Error::Invalid);
		}
		if entry.download_bytes == 0
			|| entry.download_bytes > MAX_PACKAGE_BYTES as u64
			|| !matches!(entry.source_commit.len(), 40 | 64)
			|| !entry.source_commit.bytes().all(|b| b.is_ascii_hexdigit())
		{
			return Err(Error::Invalid);
		}
	}
	Ok(catalog)
}

impl Invocation {
	/// Heap data carried by a media click in the UI and worker queues.
	pub fn selected_media_bytes(&self) -> usize {
		self.selected_attachment_ref.as_ref().map_or(0, |item| {
			let a = &item.attachment;
			std::mem::size_of::<SelectedAttachmentRef>()
				+ item.channel_id.len()
				+ item.message_id.len()
				+ a.id.len()
				+ a.filename.len()
				+ a.content_type.as_ref().map_or(0, String::len)
				+ a.url.as_ref().map_or(0, String::len)
		}) + self.selected_embed_ref.as_ref().map_or(0, |item| {
			std::mem::size_of::<SelectedEmbedRef>()
				+ item.channel_id.len()
				+ item.message_id.len()
				+ item.url.as_ref().map_or(0, String::len)
		})
	}

	/// Checks the invocation against the plugin's manifest: the action exists, each optional
	/// input is allowed for its surface and granted capability, and every field fits its limit.
	pub fn validate(&self, manifest: &Manifest) -> Result<(), Error> {
		let action = manifest
			.actions
			.iter()
			.find(|a| a.id == self.action)
			.ok_or(Error::Invalid)?;
		if let Some(snapshot) = &self.app {
			snapshot.validate(manifest)?;
			if let Some(details) = &snapshot.message_details {
				for item in &details.items {
					if item.attachments.iter().any(|a| a.url.is_some())
						&& !self.selected_message_ref.as_ref().is_some_and(|target| {
							target.channel_id == details.channel_id && target.message_id == item.id
						}) {
						return Err(Error::Capability);
					}
				}
			}
		}
		if action.surface == Surface::AppEvent {
			if !manifest.capabilities.contains(&Capability::AppEvents)
				|| self.selected_message.is_some()
				|| self.composer.is_some()
				|| !self.values.is_empty()
			{
				return Err(Error::Capability);
			}
			self.app_event.ok_or(Error::Invalid)?.validate(manifest)?;
		} else if self.app_event.is_some() {
			return Err(Error::Capability);
		}
		if let Some(result) = &self.action_result {
			if action.surface != Surface::AppEvent
				|| self.app_event != Some(AppEventKind::Context)
				|| !manifest.capabilities.contains(&Capability::ActionFeedback)
			{
				return Err(Error::Capability);
			}
			result.validate()?;
		}
		if let Some(queries) = &self.queries {
			if !manifest.capabilities.contains(&Capability::DataQueries) {
				return Err(Error::Capability);
			}
			queries.validate()?;
		}
		if let Some(settings) = &self.messaging_settings {
			if !manifest
				.capabilities
				.contains(&Capability::MessagingSettings)
			{
				return Err(Error::Capability);
			}
			settings.validate()?;
		}
		if let Some(folders) = &self.guild_folders {
			if !manifest.capabilities.contains(&Capability::GuildFolders) {
				return Err(Error::Capability);
			}
			folders.validate()?;
		}
		if action.surface == Surface::MessageEvent {
			if !manifest.capabilities.contains(&Capability::MessageEvents)
				|| self.selected_message.is_some()
				|| self.composer.is_some()
				|| !self.values.is_empty()
			{
				return Err(Error::Capability);
			}
			let event = self.message_event.as_ref().ok_or(Error::Invalid)?;
			if event.kind == MessageEventKind::Shown
				&& !manifest
					.capabilities
					.contains(&Capability::MessageAlternatives)
			{
				return Err(Error::Capability);
			}
			event.validate()?;
		} else if self.message_event.is_some() {
			return Err(Error::Capability);
		}
		for (data, capability) in [
			(&self.selected_message, Capability::SelectedMessage),
			(&self.composer, Capability::Composer),
			(&self.storage, Capability::Storage),
		] {
			if let Some(data) = data {
				if !manifest.capabilities.contains(&capability) {
					return Err(Error::Capability);
				}
				if data.len() > MAX_IO_BYTES {
					return Err(Error::Limit);
				}
			}
		}
		// Context-menu actions always name their item, and nothing else receives one.
		match (&self.menu_target, action.surface.is_context_menu()) {
			(Some(target), true) if target.surface() == action.surface => target.validate()?,
			(None, false) => {}
			_ => return Err(Error::Invalid),
		}
		if let Some(reference) = &self.selected_message_ref {
			// The IDs describe the selected text; they never travel without it.
			if self.selected_message.is_none() {
				return Err(Error::Invalid);
			}
			reference.validate()?;
		}
		let attachment_ref = self.selected_attachment_ref.as_deref();
		let embed_ref = self.selected_embed_ref.as_deref();
		match action.surface {
			Surface::Attachment => match (attachment_ref, embed_ref) {
				(Some(reference), None) => {
					reference.validate()?;
					if reference.attachment.url.is_some()
						&& !manifest.capabilities.contains(&Capability::AttachmentUrls)
					{
						return Err(Error::Capability);
					}
				}
				(None, Some(reference)) => {
					reference.validate()?;
					if reference.url.is_some()
						&& !manifest.capabilities.contains(&Capability::AttachmentUrls)
					{
						return Err(Error::Capability);
					}
				}
				_ => return Err(Error::Invalid),
			},
			_ if attachment_ref.is_some() || embed_ref.is_some() => return Err(Error::Invalid),
			_ => {}
		}
		if self.selected_message.is_some() && action.surface != Surface::Message
			|| self.composer.is_some()
				&& !matches!(action.surface, Surface::Composer | Surface::Draft)
			|| self.tick_ms.is_some() && action.surface != Surface::Tick
			|| self.tick_ms.is_none() && action.surface == Surface::Tick
		{
			return Err(Error::Capability);
		}
		if (self.hook == Some(Hook::Draft)) != (action.surface == Surface::Draft)
			|| action.surface == Surface::Draft && self.composer.is_none()
		{
			return Err(Error::Invalid);
		}
		if action.surface == Surface::Tick
			&& (!self.values.is_empty()
				|| self.message_event.is_some()
				|| self.app.is_some()
				|| self.app_event.is_some()
				|| self.action_result.is_some()
				|| self.queries.is_some()
				|| self.messaging_settings.is_some()
				|| self.guild_folders.is_some())
		{
			return Err(Error::Capability);
		}
		if self.values.len() > MAX_PANEL_ELEMENTS
			|| self
				.values
				.iter()
				.any(|(id, value)| !valid_id(id) || value.len() > 4096)
		{
			return Err(Error::Limit);
		}
		Ok(())
	}
}

impl Output {
	/// Checks the output against the action's surface and the manifest's capabilities: which
	/// fields that surface may return, each field's limits and that host effects are allowed.
	pub fn validate(&self, manifest: &Manifest, input: &Invocation) -> Result<(), Error> {
		let surface = manifest
			.actions
			.iter()
			.find(|action| action.id == input.action)
			.ok_or(Error::Invalid)?
			.surface;
		if let Some(local) = &self.local_message {
			if !manifest.capabilities.contains(&Capability::LocalMessages)
				|| !matches!(
					surface,
					Surface::Composer | Surface::Message | Surface::Panel
				) {
				return Err(Error::Capability);
			}
			if !local.channel_id.is_empty() {
				app::entity_id(&local.channel_id)?;
			}
			if local.content.trim().is_empty() {
				return Err(Error::Invalid);
			}
			if local.content.len() > MAX_LOCAL_MESSAGE_BYTES {
				return Err(Error::Limit);
			}
		}
		if !self.alternatives.is_empty() {
			if !manifest
				.capabilities
				.contains(&Capability::MessageAlternatives)
				|| !matches!(surface, Surface::Message | Surface::MessageEvent)
			{
				return Err(Error::Capability);
			}
			if self.alternatives.len() > MAX_ALTERNATIVES {
				return Err(Error::Limit);
			}
			// The host has a snapshot only for the triggering message. Do not attach a
			// result to a different message whose content may have changed meanwhile.
			let origin = match surface {
				Surface::Message => input
					.selected_message_ref
					.as_ref()
					.map(|r| (&r.channel_id, &r.message_id)),
				Surface::MessageEvent => input
					.message_event
					.as_ref()
					.map(|event| (&event.channel_id, &event.message_id)),
				_ => None,
			};
			for alternative in &self.alternatives {
				app::entity_id(&alternative.channel_id)?;
				app::entity_id(&alternative.message_id)?;
				if origin != Some((&alternative.channel_id, &alternative.message_id)) {
					return Err(Error::Invalid);
				}
				if alternative.text.trim().is_empty()
					|| alternative.text.len() > MAX_ALTERNATIVE_TEXT_BYTES
					|| alternative.note.trim().is_empty()
					|| alternative.note.len() > 128
					|| alternative.note.chars().any(char::is_control)
				{
					return Err(Error::Limit);
				}
			}
		}
		if let Some(status) = &self.composer_status {
			if surface != Surface::Draft
				|| !manifest.capabilities.contains(&Capability::ComposerStatus)
			{
				return Err(Error::Capability);
			}
			if status.len() > 64 || status.chars().any(char::is_control) {
				return Err(Error::Limit);
			}
		}
		if let Some(marks) = &self.attachment_marks {
			if !manifest
				.capabilities
				.contains(&Capability::AttachmentActions)
				|| !matches!(
					surface,
					Surface::Activation | Surface::Attachment | Surface::Message | Surface::Panel
				) {
				return Err(Error::Capability);
			}
			if marks.len() > MAX_ATTACHMENT_MARKS {
				return Err(Error::Limit);
			}
			let mut unique = BTreeSet::new();
			for mark in marks {
				mark.validate()?;
				if !unique.insert(mark) {
					return Err(Error::Invalid);
				}
			}
		}
		if let Some(marks) = &self.embed_marks {
			if !manifest
				.capabilities
				.contains(&Capability::AttachmentActions)
				|| !matches!(
					surface,
					Surface::Activation | Surface::Attachment | Surface::Message | Surface::Panel
				) {
				return Err(Error::Capability);
			}
			if marks.len() > MAX_ATTACHMENT_MARKS {
				return Err(Error::Limit);
			}
			let mut unique = BTreeSet::new();
			for mark in marks {
				mark.validate()?;
				if !unique.insert(mark) {
					return Err(Error::Invalid);
				}
			}
		}
		if let Some(picker) = &self.media_picker {
			// A follow-up page arrives through the picker's own load-more
			// action (a panel action); the first page opens from the composer.
			let via_load_more = surface == Surface::Panel
				&& picker.load_more_action.as_deref() == Some(input.action.as_str())
				&& input
					.values
					.get("media-cursor")
					.is_some_and(|cursor| picker_text(cursor));
			if (surface != Surface::Composer && !via_load_more)
				|| !manifest.capabilities.contains(&Capability::MediaPicker)
				|| !self.panel.is_empty()
			{
				return Err(Error::Capability);
			}
			if picker.items.len() > MAX_MEDIA_PICKER_ITEMS {
				return Err(Error::Limit);
			}
			for action in [&picker.send_action, &picker.copy_action]
				.into_iter()
				.chain(picker.open_action.iter())
				.chain(picker.remove_action.iter())
				.chain(picker.load_more_action.iter())
			{
				if !manifest
					.actions
					.iter()
					.any(|declared| declared.id == *action && declared.surface == Surface::Panel)
				{
					return Err(Error::Invalid);
				}
			}
			if picker.next_cursor.is_some() && picker.load_more_action.is_none()
				|| picker
					.next_cursor
					.as_deref()
					.is_some_and(|cursor| !picker_text(cursor))
			{
				return Err(Error::Invalid);
			}
			let mut ids = BTreeSet::new();
			for item in &picker.items {
				if !picker_text(&item.id)
					|| !crate::valid_https_url(&item.value)
					|| !picker_text(&item.label)
					|| item.subtitle.len() > MAX_MEDIA_PICKER_TEXT
					|| item.subtitle.chars().any(char::is_control)
					|| !ids.insert(item.id.as_str())
				{
					return Err(Error::Invalid);
				}
				if let Some(preview) = &item.preview
					&& (item.kind != MediaPickerKind::Image || !crate::valid_https_url(preview))
				{
					return Err(Error::Invalid);
				}
			}
		}
		if surface == Surface::Draft
			&& (self.replacement.is_some()
				|| self.appearance.is_some()
				|| !self.panel.is_empty()
				|| !self.effects.is_empty()
				|| self.storage.is_some()
				|| self.attachment_marks.is_some()
				|| self.embed_marks.is_some()
				|| self.media_picker.is_some()
				|| self.image_sharing
				|| self.preserve_deleted_messages
				|| !self.background_effects.is_empty()
				|| !self.alternatives.is_empty())
		{
			return Err(Error::Capability);
		}
		if let Some(tweaks) = &self.interface_tweaks {
			if !manifest.capabilities.contains(&Capability::InterfaceTweaks)
				|| !(matches!(surface, Surface::Activation | Surface::Panel)
					|| surface == Surface::Composer && action_toggle(manifest, input))
			{
				return Err(Error::Capability);
			}
			let unique: std::collections::BTreeSet<_> = tweaks.iter().collect();
			if unique.len() != tweaks.len() {
				return Err(Error::Invalid);
			}
		}
		if let Some(interface) = &self.interface_ui {
			if !manifest.capabilities.contains(&Capability::InterfaceUi)
				|| !matches!(
					surface,
					Surface::Activation
						| Surface::Panel
						| Surface::MessageEvent
						| Surface::AppEvent
				) {
				return Err(Error::Capability);
			}
			interface.validate().map_err(|_| Error::Invalid)?;
			if serde_json::to_vec(interface).is_ok_and(|bytes| bytes.len() > MAX_IO_BYTES) {
				return Err(Error::Limit);
			}
		}
		if let Some(start) = &self.start_screen {
			if !manifest.capabilities.contains(&Capability::StartScreen)
				|| !matches!(surface, Surface::Activation | Surface::Panel)
			{
				return Err(Error::Capability);
			}
			if let Some(screen) = start {
				screen.validate().map_err(|_| Error::Invalid)?;
			}
		}
		if surface == Surface::Tick
			&& (self.rich_presence.is_some()
				|| self.image_sharing
				|| self.preserve_deleted_messages
				|| self.replacement.is_some()
				|| !self.panel.is_empty()
				|| self.storage.is_some()
				|| self.attachment_marks.is_some()
				|| self.embed_marks.is_some()
				|| self.media_picker.is_some()
				|| !self.effects.is_empty())
		{
			return Err(Error::Capability);
		}
		if let Some(update) = &self.rich_presence {
			if !manifest.capabilities.contains(&Capability::RichPresence)
				|| !matches!(surface, Surface::Activation | Surface::Panel)
			{
				return Err(Error::Capability);
			}
			if let RichPresenceUpdate::Set { presence } = update {
				presence.validate()?;
			}
		}
		if !self.panel.is_empty() && matches!(surface, Surface::MessageEvent | Surface::AppEvent) {
			return Err(Error::Capability);
		}
		if !self.effects.is_empty() {
			if self.replacement.is_some()
				|| matches!(
					surface,
					Surface::Activation | Surface::MessageEvent | Surface::AppEvent
				) {
				return Err(Error::Capability);
			}
			app::validate_effects(&self.effects, manifest)?;
		}
		if !self.background_effects.is_empty() {
			if !manifest
				.capabilities
				.contains(&Capability::BackgroundEffects)
				|| !matches!(surface, Surface::MessageEvent | Surface::AppEvent)
				|| !self.background_effects.iter().all(
					|effect| matches!(effect, HostEffect::AppAction { action } if action.runs_in_background()),
				) {
				return Err(Error::Capability);
			}
			app::validate_effects(&self.background_effects, manifest)?;
		}
		if let Some(appearance) = &self.appearance {
			if !manifest.capabilities.contains(&Capability::Appearance) {
				return Err(Error::Capability);
			}
			appearance.validate()?;
		}
		if self.image_sharing
			&& (!manifest.capabilities.contains(&Capability::ImageSharing)
				|| !manifest
					.actions
					.iter()
					.any(|a| a.id == input.action && a.surface == Surface::Activation))
		{
			return Err(Error::Capability);
		}
		if self.preserve_deleted_messages
			&& (!manifest.capabilities.contains(&Capability::DeletedMessages)
				|| !manifest
					.actions
					.iter()
					.any(|a| a.id == input.action && a.surface == Surface::Activation))
		{
			return Err(Error::Capability);
		}
		if self.replacement.is_some()
			&& (input.composer.is_none() || !manifest.capabilities.contains(&Capability::Composer))
		{
			return Err(Error::Capability);
		}
		if self.storage.is_some() && !manifest.capabilities.contains(&Capability::Storage) {
			return Err(Error::Capability);
		}
		if self
			.replacement
			.as_ref()
			.is_some_and(|s| s.len() > MAX_IO_BYTES)
			|| self
				.storage
				.as_ref()
				.is_some_and(|s| s.len() > MAX_STORAGE_BYTES)
		{
			return Err(Error::Limit);
		}
		let mut count = 0;
		let mut ids = BTreeSet::new();
		validate_elements(&self.panel, 0, &mut count, &mut ids, manifest)
	}
}

/// Whether the invoked action is a composer toggle, which may switch interface tweaks.
fn action_toggle(manifest: &Manifest, input: &Invocation) -> bool {
	manifest
		.actions
		.iter()
		.any(|action| action.id == input.action && action.toggle)
}

fn picker_text(value: &str) -> bool {
	!value.trim().is_empty()
		&& value.len() <= MAX_MEDIA_PICKER_TEXT
		&& !value.chars().any(char::is_control)
}

fn validate_elements(
	elements: &[Element],
	depth: usize,
	count: &mut usize,
	ids: &mut BTreeSet<String>,
	manifest: &Manifest,
) -> Result<(), Error> {
	if depth > 8 || elements.len() > MAX_PANEL_ELEMENTS {
		return Err(Error::Limit);
	}
	for element in elements {
		*count += 1;
		if *count > MAX_PANEL_ELEMENTS {
			return Err(Error::Limit);
		}
		let (id, label) = match element {
			Element::ActivityPreview { presence } => {
				presence.validate()?;
				continue;
			}
			Element::Text { text } => {
				if text.len() > 4096 {
					return Err(Error::Limit);
				}
				continue;
			}
			Element::Heading { text } => {
				if text.is_empty() || text.len() > 128 || text.chars().any(char::is_control) {
					return Err(Error::Invalid);
				}
				continue;
			}
			Element::Separator => continue,
			Element::Row { children } => {
				validate_elements(children, depth + 1, count, ids, manifest)?;
				continue;
			}
			Element::Button { id, label } => {
				if !manifest
					.actions
					.iter()
					.any(|a| a.id == *id && a.surface == Surface::Panel)
				{
					return Err(Error::Invalid);
				}
				(id, label)
			}
			Element::TextInput { id, label, value } => {
				if value.len() > 4096 {
					return Err(Error::Limit);
				}
				(id, label)
			}
			Element::Checkbox { id, label, .. } => (id, label),
			Element::Select {
				id,
				label,
				options,
				value,
			} => {
				if options.len() > 32 {
					return Err(Error::Limit);
				}
				let mut unique = BTreeSet::new();
				if options.is_empty()
					|| !options.contains(value)
					|| options.iter().any(|option| {
						option.is_empty()
							|| option.len() > 128
							|| option.chars().any(char::is_control)
							|| !unique.insert(option)
					}) {
					return Err(Error::Invalid);
				}
				(id, label)
			}
			Element::Slider {
				id,
				label,
				min,
				max,
				value,
			} => {
				if min >= max || !(*min..=*max).contains(value) {
					return Err(Error::Invalid);
				}
				(id, label)
			}
		};
		// The reserved interface-row action keeps the SDK's spelling, which `valid_id`
		// rejects; a Button for that exact declared action is accepted.
		let reserved =
			matches!(element, Element::Button { id, .. } if *id == INTERFACE_CLICK_ACTION);
		if (!reserved && !valid_id(id))
			|| !ids.insert(id.clone())
			|| label.is_empty()
			|| label.len() > 128
			|| label.chars().any(char::is_control)
		{
			return Err(Error::Invalid);
		}
	}
	Ok(())
}
