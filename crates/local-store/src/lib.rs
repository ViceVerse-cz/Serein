//! Account-isolated bounded SQLite cache. This is not Discord's authoritative state.
mod account_presence;
mod channel_preferences;
use model::{Id, Message, ReadingPreferences, User};
use rusqlite::{Connection, OptionalExtension, params};
use std::{
	collections::{BTreeMap, BTreeSet},
	ffi::OsString,
	path::{Path, PathBuf},
};

const MAX_MEDIA_JSON: usize = 256 * 1024;
const MAX_WINDOW_BYTES: usize = 4 * 1024 * 1024;
const NATIVE_SCHEMA: u32 = 29;
/// Largest encoded startup snapshot kept per account.
pub const MAX_STARTUP_BYTES: usize = 16 * 1024 * 1024;
const READABLE_SCHEMA: u32 = 29;
#[derive(serde::Deserialize)]
struct CachedMentions(#[serde(deserialize_with = "model::deserialize_mentions")] Vec<User>);

fn same_cached_user(old: &User, live: &User) -> bool {
	old.id == live.id
		&& old.name == live.name
		&& old.avatar == live.avatar
		&& old.discriminator == live.discriminator
		&& old.kind == live.kind
		&& old.webhook == live.webhook
}

/// Compare the fields written to the messages table without allocating or serializing.
fn same_cached_message(old: &Message, live: &Message) -> bool {
	old.id == live.id
		&& old.channel == live.channel
		&& same_cached_user(&old.author, &live.author)
		&& old.content == live.content
		&& old.edited == live.edited
		&& old.reply_to == live.reply_to
		&& old.unsupported == live.unsupported
		&& old.embeds == live.embeds
		&& old.embeds_suppressed == live.embeds_suppressed
		&& old.attachments == live.attachments
		&& old.mentions.len() == live.mentions.len()
		&& old
			.mentions
			.iter()
			.zip(&live.mentions)
			.all(|(old, live)| same_cached_user(old, live))
		&& old.extra_content == live.extra_content
		&& old.kind == live.kind
		&& old.reply_deleted == live.reply_deleted
		&& old.forwarded == live.forwarded
		&& old.author_roles == live.author_roles
		&& old.author_nick == live.author_nick
		&& old.components == live.components
		&& old.application_id == live.application_id
		&& old.flags == live.flags
		&& old.sticker_items == live.sticker_items
		&& match (old.interaction.as_deref(), live.interaction.as_deref()) {
			(Some(old), Some(live)) => {
				old.command == live.command && same_cached_user(&old.user, &live.user)
			}
			(None, None) => true,
			_ => false,
		}
		&& old.reactions == live.reactions
		&& old.forward_origin == live.forward_origin
}

fn parse_author_roles(raw: &str) -> std::result::Result<Vec<Id>, StoreError> {
	let values: Vec<String> = serde_json::from_str(raw).map_err(|_| StoreError::Incompatible)?;
	if values.len() > model::permissions::MAX_MEMBER_ROLES {
		return Err(StoreError::Capacity);
	}
	let mut roles = Vec::with_capacity(values.len());
	let mut seen = BTreeSet::new();
	for value in values {
		let id = value.parse::<Id>().map_err(|_| StoreError::Incompatible)?;
		if id.0 == 0 || !seen.insert(id) {
			return Err(StoreError::Incompatible);
		}
		roles.push(id);
	}
	Ok(roles)
}
pub struct LocalStore(Connection);
/// Largest serialized preferences row the store persists; the
/// app_preferences table check mirrors this bound.
pub const MAX_APP_PREFERENCES_BYTES: usize = 16384;

/// Device-local controls, bounded independently of account caches.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AppPreferences {
	pub window_geometry: Option<WindowGeometry>,
	/// Folder of the last saved attachment, where the next save dialog opens. Linux only:
	/// desktop portals start in the home folder unless the application names one.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub save_folder: Option<String>,
	/// `None` follows the operating-system locale; otherwise this is a bounded BCP 47 tag.
	pub language: Option<String>,
	pub notifications_enabled: bool,
	pub auto_update: bool,
	pub update_nightly: bool,
	pub notification_options: model::notification_preferences::Device,
	pub show_hidden_channels: bool,
	pub text_sizes: model::TextSizes,
	/// Keep custom emoji that need Nitro out of suggestions and lock them in the picker.
	/// On by default for new or unset preferences; an explicitly saved value is kept.
	pub hide_nitro_emojis: bool,
	/// Device-local opt-in; older saved preferences deserialize with conversion off.
	pub convert_emoticons: bool,
	/// Hide visible rows authored by blocked users without changing account relationships.
	pub hide_blocked_messages: bool,
	/// When the blocked-message filter is on, also hide rows authored by ignored users.
	pub hide_ignored_messages: bool,
	/// Leave server tags out of message headers; older preferences keep them shown.
	pub hide_chat_server_tags: bool,
	/// How concealed spoiler images and videos appear in chat; older preferences use blurred previews.
	pub spoiler_media_style: model::SpoilerMediaStyle,
	/// Request a conversation's page while the pointer rests on it. Off unless the owner turns
	/// it on: the official client makes no such requests. A saved value is kept as it is.
	pub preload_on_hover: bool,
	/// Show as Idle after 10 minutes of system inactivity; older preferences enable it.
	pub auto_idle: bool,
	/// Hide the in-app title strip. macOS and Windows then show the system title bar.
	pub hide_title_bar: bool,
	pub hide_window_decorations: bool,
	/// Linux: replace the system title bar with Serein's own GTK 4 style header bar.
	/// On by default, including for saved preferences from before the setting existed.
	pub custom_title_bar: bool,
	/// Show the server icon column. On by default, including for saved preferences from
	/// before the setting existed.
	pub show_server_list: bool,
	pub primary_color: Option<[u8; 3]>,
	pub transparency_blur: bool,
	pub transparency: u8,
	pub blur: u8,
	#[serde(default)]
	pub voice_noise_suppression: bool,
	/// Absent in older preferences; migrate using the legacy suppression setting.
	#[serde(default)]
	pub voice_processing: Option<model::voice_settings::VoiceProcessing>,
	/// Absent in older preferences, which then follow the channel bitrate.
	pub voice_microphone_quality: model::voice_settings::MicrophoneQuality,
	pub voice_push_to_talk: bool,
	/// Ask before leaving one call to join another; older preferences keep asking.
	pub confirm_call_switch: bool,
	pub voice_muted: bool,
	pub voice_deafened: bool,
	pub voice_input: Option<String>,
	pub voice_output: Option<String>,
	pub input_percent: u16,
	pub output_percent: u16,
	/// Which GPU renders the window; applied on the next start.
	pub gpu_preference: model::GpuPreference,
	/// Preferred graphics API; applied on restart, with Automatic as a driver fallback.
	pub graphics_api: model::GraphicsApi,
	/// Repaint every display refresh while the window is focused, so variable refresh rate
	/// displays hold one rate; older preferences deserialize with it off.
	pub steady_refresh_rate: bool,
	/// The one-time offer of the steady refresh rate on a G-SYNC display was answered; absent
	/// in older preferences, so existing installs are asked once too.
	pub steady_refresh_prompted: bool,
	/// Device-local, account-independent keyboard bindings.
	pub keybinds: model::Keybinds,
	/// Expanded server folders, bounded so one device preference stays small.
	pub expanded_folders: Vec<u64>,
	/// Per-user voice volume overrides, bounded so one device preference stays small.
	pub user_volumes: Vec<(u64, u16)>,
	/// Voice participants silenced on this device only, bounded like the volume overrides.
	pub muted_users: Vec<u64>,
	/// Profile cosmetics shown on this device; older preferences show all of them.
	pub cosmetics: model::CosmeticPreferences,
	/// Disk budgets and retention for downloaded images, from bounded presets.
	pub image_cache: model::CachePreferences,
	/// Clock style for message times; older preferences follow the language.
	pub time_format: model::TimeFormat,
	/// Owner opt-in diagnostic log; older preferences deserialize with logging off.
	pub diagnostics_log: diagnostics::Level,
	/// First-run setup finished or skipped; absent in older preferences, so existing installs
	/// see it once too.
	pub setup_done: bool,
	/// Settings > Network: device-local proxy and DPI bypass routing. Absent in older
	/// preferences, which therefore stay Direct. Proxy credentials live in the OS store.
	#[serde(default)]
	pub network_bypass: model::NetworkBypass,
	/// Plugin IDs whose menu, toolbar and composer entries stay grouped under the plugin's name
	/// instead of where the plugin placed them; absent in older preferences, so every plugin
	/// starts ungrouped. At most 64 IDs.
	pub grouped_plugins: Vec<String>,
	/// Plugin composer bar buttons sit next to the attach button instead of GIF and emoji.
	pub plugin_bar_left: bool,
	/// Turn bare clock times (such as `14:30` or `2:30pm`) in outgoing messages into
	/// Discord timestamp references for the next occurrence. Off unless opted in;
	/// older saved preferences deserialize with it off.
	pub send_time_timestamps: bool,
	/// Literal find/replace rules applied to outgoing messages outside code, in order.
	/// At most [`model::MAX_TEXT_REPLACE_RULES`], each bounded; empty by default.
	pub text_replace_rules: Vec<model::TextReplaceRule>,
	/// Also apply the text replacement rules when editing a message. Off by default.
	pub text_replace_on_edits: bool,
	/// Strip the indentation common to every non-empty line from fenced code blocks
	/// in outgoing messages. Off unless opted in.
	pub unindent_code_blocks: bool,
	/// Show account usernames beside (or instead of) display names in author rows.
	pub username_display: model::UsernameDisplay,
	/// Show desktop/mobile/web/VR device icons beside names in member lists, the DM
	/// list and message authors. Off unless opted in.
	pub show_device_indicator: bool,
	// Read the initial inline format, but write these flags separately so they
	// never consume space in an existing 16 KiB profile.
	/// Force border-safe scaling on non-AMD VA devices.
	#[serde(skip_serializing)]
	pub screen_share_border_safe: bool,
	/// Opt out of the automatic second pass on AMD only.
	#[serde(skip_serializing)]
	pub screen_share_amd_single_pass: bool,
	/// Remember automatic AMD scaling without forcing two passes on other GPUs.
	#[serde(skip_serializing)]
	pub screen_share_amd_border_safe: bool,
	/// Whether menus, dialogs and panels move; follows the system unless chosen.
	pub reduce_motion: model::ReduceMotion,
	/// Dragged height of a direct call, voice-only and with video; 0 fits it to the window.
	pub dm_call_heights: [u16; 2],
	/// Dragged width of the column beside a conversation, for a thread or post and for a voice
	/// channel's chat; 0 fits it to the window.
	pub split_chat_widths: [u16; 2],
}
impl Default for AppPreferences {
	fn default() -> Self {
		Self {
			window_geometry: None,
			save_folder: None,
			language: None,
			notifications_enabled: true,
			auto_update: false,
			update_nightly: true,
			notification_options: Default::default(),
			show_hidden_channels: false,
			text_sizes: model::TextSizes::default(),
			hide_nitro_emojis: true,
			convert_emoticons: false,
			hide_blocked_messages: false,
			hide_ignored_messages: false,
			hide_chat_server_tags: false,
			spoiler_media_style: model::SpoilerMediaStyle::default(),
			preload_on_hover: false,
			auto_idle: true,
			hide_title_bar: false,
			hide_window_decorations: false,
			custom_title_bar: true,
			show_server_list: true,
			primary_color: None,
			transparency_blur: false,
			transparency: 15,
			blur: 50,
			voice_noise_suppression: true,
			voice_processing: Some(model::voice_settings::VoiceProcessing::default()),
			voice_microphone_quality: Default::default(),
			voice_push_to_talk: false,
			confirm_call_switch: true,
			voice_muted: false,
			voice_deafened: false,
			voice_input: None,
			voice_output: None,
			input_percent: 100,
			output_percent: 100,
			gpu_preference: Default::default(),
			graphics_api: Default::default(),
			steady_refresh_rate: false,
			steady_refresh_prompted: false,
			keybinds: Default::default(),
			expanded_folders: Vec::new(),
			user_volumes: Vec::new(),
			muted_users: Vec::new(),
			cosmetics: Default::default(),
			image_cache: Default::default(),
			time_format: Default::default(),
			diagnostics_log: diagnostics::Level::Off,
			setup_done: false,
			network_bypass: Default::default(),
			grouped_plugins: Vec::new(),
			plugin_bar_left: false,
			send_time_timestamps: false,
			text_replace_rules: Vec::new(),
			text_replace_on_edits: false,
			unindent_code_blocks: false,
			username_display: model::UsernameDisplay::Off,
			show_device_indicator: false,
			screen_share_border_safe: false,
			screen_share_amd_single_pass: false,
			screen_share_amd_border_safe: false,
			reduce_motion: model::ReduceMotion::System,
			dm_call_heights: [0; 2],
			split_chat_widths: [0; 2],
		}
	}
}
impl AppPreferences {
	/// Field validity only; stored rows must load even if they now
	/// re-serialize past the cap (see `app_preferences`).
	fn fields_valid(&self) -> bool {
		self.window_geometry.is_none_or(WindowGeometry::is_valid)
			&& self.language.as_ref().is_none_or(|language| {
				!language.is_empty()
					&& language.len() <= 35
					&& language
						.bytes()
						.all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
			})
			&& self.transparency <= 100
			&& self.blur <= 100
			&& self.input_percent <= 200
			&& self.output_percent <= 200
			&& self
				.voice_processing
				.is_none_or(|value| value.custom.is_valid())
			&& self.expanded_folders.len() <= 256
			&& self.user_volumes.len() <= 64
			&& self.user_volumes.iter().all(|(_, volume)| *volume <= 200)
			&& self.muted_users.len() <= 64
			&& self.grouped_plugins.len() <= 64
			&& self
				.grouped_plugins
				.iter()
				.all(|id| !id.is_empty() && id.len() <= 128)
			&& self.text_replace_rules.len() <= model::MAX_TEXT_REPLACE_RULES
			&& self
				.text_replace_rules
				.iter()
				.all(model::TextReplaceRule::valid)
			&& self
				.text_replace_rules
				.iter()
				.map(model::TextReplaceRule::bytes)
				.sum::<usize>()
				<= model::MAX_TEXT_REPLACE_TOTAL_BYTES
			&& self.keybinds.is_valid()
			&& self.image_cache.is_valid()
			&& self.text_sizes.is_valid()
			// Bounded only: an unusable saved route is reported in Settings > Network and
			// pauses Discord requests, without discarding every other preference.
			&& self.network_bypass.proxy_url.len() <= model::network_bypass::MAX_URL_LEN
			&& self.network_bypass.doh_url.len() <= model::network_bypass::MAX_URL_LEN
			&& [&self.save_folder, &self.voice_input, &self.voice_output]
				.into_iter()
				.all(|value| value.as_ref().is_none_or(|value| value.len() <= 1024))
	}
	/// Saveable validity: every field valid and the serialized row within
	/// the persisted cap. A combination valid field by field can still
	/// serialize past the cap, and such a row never saves.
	pub fn is_valid(&self) -> bool {
		self.fields_valid()
			&& serde_json::to_string(self)
				.is_ok_and(|value| value.len() <= MAX_APP_PREFERENCES_BYTES)
	}
}

/// Normal client size in logical pixels; outer position in physical desktop pixels.
/// Position is absent on Wayland, where the compositor owns window placement.
/// While maximized, size and position keep the normal geometry the window restores to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WindowGeometry {
	pub size: [u32; 2],
	pub position: Option<[i32; 2]>,
	/// Absent in older preferences, which were only saved while not maximized.
	#[serde(default)]
	pub maximized: bool,
}
impl WindowGeometry {
	pub fn is_valid(self) -> bool {
		self.size
			.into_iter()
			.all(|value| (1..=16384).contains(&value))
			&& self.position.is_none_or(|position| {
				position
					.into_iter()
					.all(|value| (-131072..=131072).contains(&value))
			})
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Appearance {
	#[default]
	System,
	Light,
	Dark,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreError {
	Unavailable,
	Capacity,
	Incompatible,
}
type Result<T> = std::result::Result<T, StoreError>;
impl From<rusqlite::Error> for StoreError {
	fn from(_: rusqlite::Error) -> Self {
		Self::Unavailable
	}
}

/// Resolves an explicit absolute root without falling back when it is invalid.
fn resolve_data_dir(configured: Option<OsString>, default: Option<PathBuf>) -> Result<PathBuf> {
	match configured {
		Some(root) => {
			let root = PathBuf::from(root);
			if root.as_os_str().is_empty() || !root.is_absolute() {
				return Err(StoreError::Unavailable);
			}
			Ok(root)
		}
		None => default.ok_or(StoreError::Unavailable),
	}
}

/// Keeps source-build data persistent but separate from installed Serein data.
fn default_data_dir() -> Option<PathBuf> {
	#[cfg(feature = "development-data")]
	{
		dirs::data_local_dir().map(|root| root.join("serein-development"))
	}
	#[cfg(not(feature = "development-data"))]
	{
		dirs::data_local_dir().map(|root| root.join("serein"))
	}
}

/// Creates only missing directories privately on Unix and preserves existing permissions.
fn create_data_dir(root: &Path) -> Result<()> {
	#[cfg(unix)]
	{
		use std::os::unix::fs::DirBuilderExt;
		std::fs::DirBuilder::new()
			.recursive(true)
			.mode(0o700)
			.create(root)
			.map_err(|_| StoreError::Unavailable)
	}
	#[cfg(not(unix))]
	{
		std::fs::create_dir_all(root).map_err(|_| StoreError::Unavailable)
	}
}

/// Shared root for local application data. Developers may select an isolated absolute path.
pub fn data_dir() -> std::result::Result<PathBuf, StoreError> {
	resolve_data_dir(std::env::var_os("SEREIN_DATA_DIR"), default_data_dir())
}

/// Reject excess entries during parsing, before allocating a whole malformed array.
struct CachedEmbeds(Vec<model::Embed>);
impl<'de> serde::Deserialize<'de> for CachedEmbeds {
	fn deserialize<D: serde::Deserializer<'de>>(
		deserializer: D,
	) -> std::result::Result<Self, D::Error> {
		struct Visitor;
		impl<'de> serde::de::Visitor<'de> for Visitor {
			type Value = CachedEmbeds;
			fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
				f.write_str("at most ten cached embeds")
			}
			fn visit_seq<A: serde::de::SeqAccess<'de>>(
				self,
				mut sequence: A,
			) -> std::result::Result<Self::Value, A::Error> {
				let mut embeds = Vec::new();
				for _ in 0..model::MAX_EMBEDS {
					match sequence.next_element()? {
						Some(embed) => embeds.push(embed),
						None => return Ok(CachedEmbeds(embeds)),
					}
				}
				if sequence.next_element::<serde::de::IgnoredAny>()?.is_some() {
					return Err(serde::de::Error::custom("cached embed limit"));
				}
				Ok(CachedEmbeds(embeds))
			}
		}
		deserializer.deserialize_seq(Visitor)
	}
}
/// Creates `path` owner-only when it is missing, or tightens an existing file to
/// owner-only. Any failure is reported: opening a database this user cannot
/// restrict would leave private history readable by its owner without warning.
#[cfg(unix)]
fn restrict_database_file(path: &Path) -> Result<()> {
	use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
	match std::fs::OpenOptions::new()
		.write(true)
		.create_new(true)
		.mode(0o600)
		.open(path)
	{
		Ok(_file) => Ok(()),
		Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
			std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
				.map_err(|_| StoreError::Unavailable)
		}
		Err(_) => Err(StoreError::Unavailable),
	}
}

/// Tightens `path` to owner-only when it exists; a missing file (a sidecar SQLite
/// has not created yet) is not an error.
#[cfg(unix)]
fn tighten_existing_file(path: &Path) -> Result<()> {
	use std::os::unix::fs::PermissionsExt;
	if path.exists() {
		std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
			.map_err(|_| StoreError::Unavailable)?;
	}
	Ok(())
}

impl LocalStore {
	/// Opens the SQLite store beneath the selected application-data root.
	pub fn open_default() -> Result<Self> {
		let root = data_dir()?;
		create_data_dir(&root)?;
		let path = root.join("client.sqlite3");
		// The database also holds the startup snapshot and history: on Unix its
		// files are created owner-only before SQLite opens them (never at the
		// umask-derived mode), pre-existing files are tightened first, and any
		// permission failure aborts the open instead of being discarded. The data
		// directory keeps its existing create-private/preserve-existing policy.
		#[cfg(unix)]
		let files = ["", "-wal", "-shm"].map(|suffix| {
			let mut candidate = path.as_os_str().to_owned();
			candidate.push(suffix);
			PathBuf::from(candidate)
		});
		#[cfg(unix)]
		for file in &files {
			restrict_database_file(file)?;
		}
		let store = Self::open(&path)?;
		#[cfg(unix)]
		for file in &files {
			tighten_existing_file(file)?;
		}
		Ok(store)
	}
	pub fn open(path: &Path) -> Result<Self> {
		Self::initialize(Connection::open(path)?)
	}
	fn initialize(mut connection: Connection) -> Result<Self> {
		connection.busy_timeout(std::time::Duration::from_secs(2))?;
		let version: u32 = connection.pragma_query_value(None, "user_version", |r| r.get(0))?;
		if version > READABLE_SCHEMA {
			return Err(StoreError::Incompatible);
		}
		connection.execute_batch("PRAGMA page_size=4096; PRAGMA max_page_count=16384; PRAGMA cache_size=-2048; PRAGMA temp_store=MEMORY; PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA wal_autocheckpoint=256; PRAGMA journal_size_limit=8388608; PRAGMA secure_delete=ON; PRAGMA auto_vacuum=INCREMENTAL;
            CREATE TABLE IF NOT EXISTS messages(account TEXT NOT NULL,channel TEXT NOT NULL,id TEXT NOT NULL,author TEXT NOT NULL,name TEXT NOT NULL,content TEXT NOT NULL,edited INTEGER NOT NULL,reply TEXT,unsupported INTEGER NOT NULL,PRIMARY KEY(account,channel,id));
            CREATE INDEX IF NOT EXISTS messages_channel_order ON messages(account,channel,length(id),id);
            CREATE TABLE IF NOT EXISTS channels(account TEXT NOT NULL,channel TEXT NOT NULL,touched INTEGER NOT NULL,PRIMARY KEY(account,channel));
            CREATE TABLE IF NOT EXISTS history_starts(account TEXT NOT NULL,channel TEXT NOT NULL,first TEXT NOT NULL CHECK(length(first) BETWEEN 1 AND 20),PRIMARY KEY(account,channel));
            CREATE TABLE IF NOT EXISTS drafts(account TEXT NOT NULL,channel TEXT NOT NULL,content TEXT NOT NULL,PRIMARY KEY(account,channel));
            CREATE TABLE IF NOT EXISTS appearance(singleton INTEGER PRIMARY KEY CHECK(singleton=1),theme TEXT NOT NULL CHECK(theme IN ('light','dark')));
            CREATE TABLE IF NOT EXISTS theme_variant(singleton INTEGER PRIMARY KEY CHECK(singleton=1),variant TEXT NOT NULL CHECK(length(variant) BETWEEN 1 AND 32));
            CREATE TABLE IF NOT EXISTS gif_favorites(account TEXT NOT NULL,position INTEGER NOT NULL CHECK(typeof(position)='integer' AND position BETWEEN 0 AND 3999),id TEXT NOT NULL CHECK(length(id) BETWEEN 1 AND 64),title TEXT NOT NULL CHECK(length(title) <= 256),url TEXT NOT NULL CHECK(length(url) BETWEEN 1 AND 512),preview TEXT NOT NULL CHECK(length(preview) BETWEEN 1 AND 512),width INTEGER NOT NULL CHECK(typeof(width)='integer' AND width BETWEEN 1 AND 4096),height INTEGER NOT NULL CHECK(typeof(height)='integer' AND height BETWEEN 1 AND 4096),PRIMARY KEY(account,position));
            ")?;
		let has_avatar: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='avatar')",
			[],
			|row| row.get(0),
		)?;
		if !has_avatar {
			connection.execute_batch("BEGIN; ALTER TABLE messages ADD COLUMN avatar TEXT; ALTER TABLE messages ADD COLUMN discriminator INTEGER NOT NULL DEFAULT 0; PRAGMA user_version=3; COMMIT;")?;
		}
		let has_embeds: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='embeds')",
			[],
			|row| row.get(0),
		)?;
		if !has_embeds {
			connection.execute_batch("BEGIN; ALTER TABLE messages ADD COLUMN embeds TEXT NOT NULL DEFAULT '[]'; ALTER TABLE messages ADD COLUMN embeds_suppressed INTEGER NOT NULL DEFAULT 0; PRAGMA user_version=4; COMMIT;")?;
		}
		let has_attachments: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='attachments')",
			[],
			|row| row.get(0),
		)?;
		if !has_attachments {
			connection.execute_batch("BEGIN; ALTER TABLE messages ADD COLUMN attachments TEXT NOT NULL DEFAULT '[]'; PRAGMA user_version=5; COMMIT;")?;
		} else if version < 5 {
			connection.pragma_update(None, "user_version", 5)?;
		}
		let has_mentions: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='mentions')",
			[],
			|row| row.get(0),
		)?;
		if !has_mentions {
			connection.execute_batch("BEGIN; ALTER TABLE messages ADD COLUMN mentions TEXT NOT NULL DEFAULT '[]'; PRAGMA user_version=6; COMMIT;")?;
		} else if version < 6 {
			connection.pragma_update(None, "user_version", 6)?;
		}
		// Schema 7 was used independently for markers and system-message kinds.
		// Detect both columns and commit their union with reading preferences atomically.
		let has_extra_content: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='extra_content')",
			[],
			|row| row.get(0),
		)?;
		let has_message_kind: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='message_kind')",
			[],
			|row| row.get(0),
		)?;
		let has_reply_deleted: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='reply_deleted')",
			[],
			|row| row.get(0),
		)?;
		let has_account_kind: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='account_kind')",
			[],
			|row| row.get(0),
		)?;
		let has_forwarded: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='forwarded')",
			[],
			|row| row.get(0),
		)?;
		let has_hub: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='hub_event')",
			[],
			|r| r.get(0),
		)?;
		let has_forward_origin: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='forward_origin')",
			[],
			|row| row.get(0),
		)?;
		let has_webhook: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='webhook')",
			[],
			|row| row.get(0),
		)?;
		let has_verified_bot: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='verified_bot')",
			[],
			|row| row.get(0),
		)?;
		let has_stickers: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='sticker_items')",
			[],
			|row| row.get(0),
		)?;
		let has_reactions: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='reactions')",
			[],
			|row| row.get(0),
		)?;
		let has_components: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='components')",
			[],
			|row| row.get(0),
		)?;
		let has_application_id: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='application_id')",
			[],
			|row| row.get(0),
		)?;
		let has_original_flags: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='original_flags')",
			[],
			|row| row.get(0),
		)?;
		let has_interaction: bool = connection.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='interaction')",
			[],
			|row| row.get(0),
		)?;
		let transaction = connection.transaction()?;
		// SQLite cannot alter a CHECK constraint, so widen an older favorites table in place.
		let gif_positions_capped: bool = transaction.query_row(
			"SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='gif_favorites' AND sql NOT LIKE '%position BETWEEN 0 AND 3999%')",
			[],
			|row| row.get(0),
		)?;
		if gif_positions_capped {
			transaction.execute_batch(
				"CREATE TABLE gif_favorites_wide(
					account TEXT NOT NULL,
					position INTEGER NOT NULL CHECK(typeof(position)='integer' AND position BETWEEN 0 AND 3999),
					id TEXT NOT NULL CHECK(length(id) BETWEEN 1 AND 64),
					title TEXT NOT NULL CHECK(length(title) <= 256),
					url TEXT NOT NULL CHECK(length(url) BETWEEN 1 AND 512),
					preview TEXT NOT NULL CHECK(length(preview) BETWEEN 1 AND 512),
					width INTEGER NOT NULL CHECK(typeof(width)='integer' AND width BETWEEN 1 AND 4096),
					height INTEGER NOT NULL CHECK(typeof(height)='integer' AND height BETWEEN 1 AND 4096),
					PRIMARY KEY(account,position)
				);
				INSERT INTO gif_favorites_wide SELECT * FROM gif_favorites;
				DROP TABLE gif_favorites;
				ALTER TABLE gif_favorites_wide RENAME TO gif_favorites;",
			)?;
		}
		if !has_interaction {
			transaction.execute_batch("ALTER TABLE messages ADD COLUMN interaction TEXT CHECK(interaction IS NULL OR length(CAST(interaction AS BLOB))<=4096);")?;
		}
		if !has_original_flags {
			transaction.execute_batch("ALTER TABLE messages ADD COLUMN original_flags TEXT NOT NULL DEFAULT '0' CHECK(typeof(original_flags)='text' AND length(CAST(original_flags AS BLOB)) BETWEEN 1 AND 20);")?;
		}

		if !has_application_id {
			transaction.execute_batch("ALTER TABLE messages ADD COLUMN application_id TEXT;")?;
		}
		if !has_stickers {
			transaction.execute_batch("ALTER TABLE messages ADD COLUMN sticker_items TEXT NOT NULL DEFAULT '[]' CHECK(length(CAST(sticker_items AS BLOB))<=32768);")?;
		}
		if !has_reactions {
			transaction.execute_batch("ALTER TABLE messages ADD COLUMN reactions TEXT CHECK(reactions IS NULL OR (typeof(reactions)='text' AND length(CAST(reactions AS BLOB))<=16384));")?;
		}
		if !has_components {
			transaction.execute_batch("ALTER TABLE messages ADD COLUMN components TEXT NOT NULL DEFAULT '[]' CHECK(length(CAST(components AS BLOB))<=262144);")?;
		}

		if !has_forwarded {
			transaction.execute_batch("ALTER TABLE messages ADD COLUMN forwarded INTEGER NOT NULL DEFAULT 0 CHECK(typeof(forwarded)='integer' AND forwarded IN (0,1));")?;
		}
		// Nullable, so binaries without it keep reading and writing this schema.
		if !has_hub {
			transaction.execute_batch("ALTER TABLE messages ADD COLUMN hub_event TEXT CHECK(hub_event IS NULL OR (typeof(hub_event)='text' AND length(CAST(hub_event AS BLOB))<=2048));")?;
		}
		if !has_forward_origin {
			transaction.execute_batch("ALTER TABLE messages ADD COLUMN forward_origin TEXT CHECK(forward_origin IS NULL OR (typeof(forward_origin)='text' AND length(CAST(forward_origin AS BLOB))<=128));")?;
		}
		if !has_account_kind {
			transaction.execute_batch("ALTER TABLE messages ADD COLUMN account_kind INTEGER NOT NULL DEFAULT 0 CHECK(typeof(account_kind)='integer' AND account_kind BETWEEN 0 AND 2);")?;
		}
		if !has_webhook {
			transaction.execute_batch("ALTER TABLE messages ADD COLUMN webhook INTEGER NOT NULL DEFAULT 0 CHECK(typeof(webhook)='integer' AND webhook IN (0,1));")?;
		}
		if !has_verified_bot {
			transaction.execute_batch("ALTER TABLE messages ADD COLUMN verified_bot INTEGER NOT NULL DEFAULT 0 CHECK(typeof(verified_bot)='integer' AND verified_bot IN (0,1));")?;
		}
		transaction.execute_batch("CREATE TABLE IF NOT EXISTS app_preferences(
            singleton INTEGER PRIMARY KEY CHECK(singleton=1),
            value TEXT NOT NULL CHECK(typeof(value)='text' AND length(CAST(value AS BLOB))<=16384));")?;
		transaction.execute_batch("CREATE TABLE IF NOT EXISTS custom_font(
            singleton INTEGER PRIMARY KEY CHECK(singleton=1),
            name TEXT NOT NULL CHECK(typeof(name)='text' AND length(CAST(name AS BLOB)) BETWEEN 1 AND 128),
            data BLOB NOT NULL CHECK(typeof(data)='blob' AND length(data) BETWEEN 1 AND 33554432));")?;
		if version < 27 {
			transaction.execute_batch("CREATE TABLE custom_font_v27(
                singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                name TEXT NOT NULL CHECK(typeof(name)='text' AND length(CAST(name AS BLOB)) BETWEEN 1 AND 128),
                data BLOB NOT NULL CHECK(typeof(data)='blob' AND length(data) BETWEEN 1 AND 33554432));
                INSERT INTO custom_font_v27 SELECT * FROM custom_font;
                DROP TABLE custom_font;
                ALTER TABLE custom_font_v27 RENAME TO custom_font;")?;
		}
		if !has_reply_deleted {
			transaction.execute_batch("ALTER TABLE messages ADD COLUMN reply_deleted INTEGER NOT NULL DEFAULT 0 CHECK(typeof(reply_deleted)='integer' AND reply_deleted IN (0,1));")?;
		}
		if !has_extra_content {
			transaction.execute_batch("ALTER TABLE messages ADD COLUMN extra_content INTEGER NOT NULL DEFAULT 0 CHECK(typeof(extra_content)='integer' AND extra_content BETWEEN 0 AND 31);")?;
		}
		if !has_message_kind {
			transaction.execute_batch("ALTER TABLE messages ADD COLUMN message_kind INTEGER NOT NULL DEFAULT 0 CHECK(typeof(message_kind)='integer' AND message_kind BETWEEN 0 AND 255); UPDATE messages SET message_kind=255 WHERE unsupported<>0;")?;
		}
		transaction.execute_batch("CREATE TABLE IF NOT EXISTS reading_preferences(
                singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                zoom_percent INTEGER NOT NULL CHECK(typeof(zoom_percent)='integer' AND zoom_percent BETWEEN 50 AND 150),
                sidebar_width INTEGER NOT NULL CHECK(typeof(sidebar_width)='integer' AND sidebar_width BETWEEN 190 AND 360),
                show_members INTEGER NOT NULL CHECK(typeof(show_members)='integer' AND show_members IN (0,1))
            );
            CREATE TABLE IF NOT EXISTS game_activity(
                singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                enabled INTEGER NOT NULL CHECK(typeof(enabled)='integer' AND enabled IN (0,1))
            );
            CREATE TABLE IF NOT EXISTS minimize_to_tray(
                singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                enabled INTEGER NOT NULL CHECK(typeof(enabled)='integer' AND enabled IN (0,1))
            );
            CREATE TABLE IF NOT EXISTS channel_preferences(
                account TEXT PRIMARY KEY NOT NULL,
                value TEXT NOT NULL CHECK(typeof(value)='text' AND length(CAST(value AS BLOB))<=8192)
            );
            CREATE TABLE IF NOT EXISTS account_presence(
                account TEXT PRIMARY KEY NOT NULL,
                status TEXT NOT NULL CHECK(status IN ('online','idle','dnd','invisible')),
                custom_status TEXT NOT NULL CHECK(typeof(custom_status)='text' AND length(CAST(custom_status AS BLOB))<=512),
                expires INTEGER CHECK(expires IS NULL OR (typeof(expires)='integer' AND expires>=0))
            );
            CREATE TABLE IF NOT EXISTS accounts(
                account TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL CHECK(typeof(name)='text' AND length(CAST(name AS BLOB)) BETWEEN 1 AND 64),
                display TEXT CHECK(display IS NULL OR (typeof(display)='text' AND length(CAST(display AS BLOB)) BETWEEN 1 AND 64)),
                avatar TEXT CHECK(avatar IS NULL OR (typeof(avatar)='text' AND length(avatar) BETWEEN 1 AND 34)),
                discriminator INTEGER NOT NULL CHECK(typeof(discriminator)='integer' AND discriminator BETWEEN 0 AND 9999),
                touched INTEGER NOT NULL CHECK(typeof(touched)='integer'),
                has_token INTEGER NOT NULL DEFAULT 0 CHECK(typeof(has_token)='integer' AND has_token IN (0,1))
            );
            CREATE TABLE IF NOT EXISTS startup_snapshots(
                account TEXT PRIMARY KEY NOT NULL,
                data BLOB NOT NULL CHECK(typeof(data)='blob' AND length(data) BETWEEN 1 AND 16777216)
            );")?;
		let has_token_column: bool = transaction.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('accounts') WHERE name='has_token')",
			[],
			|row| row.get(0),
		)?;
		if !has_token_column {
			// Rows predating the flag came from a build that wrote a per-account entry on every
			// connect, so their entries exist. Claiming otherwise would rewrite each one, which
			// on macOS is an access-controlled keychain operation; a wrong claim self-heals on
			// the next switch instead.
			transaction.execute_batch("ALTER TABLE accounts ADD COLUMN has_token INTEGER NOT NULL DEFAULT 0 CHECK(typeof(has_token)='integer' AND has_token IN (0,1)); UPDATE accounts SET has_token=1;")?;
		}
		transaction.pragma_update(None, "user_version", version.max(NATIVE_SCHEMA))?;
		let has_animate_gifs: bool = transaction.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('reading_preferences') WHERE name='animate_gifs')",
			[],
			|row| row.get(0),
		)?;
		if !has_animate_gifs {
			transaction.execute_batch("ALTER TABLE reading_preferences ADD COLUMN animate_gifs INTEGER NOT NULL DEFAULT 0 CHECK(typeof(animate_gifs)='integer' AND animate_gifs IN (0,1));")?;
		}
		let has_hide_media_links: bool = transaction.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('reading_preferences') WHERE name='hide_media_links')", [], |row| row.get(0),
		)?;
		if !has_hide_media_links {
			transaction.execute_batch("ALTER TABLE reading_preferences ADD COLUMN hide_media_links INTEGER NOT NULL DEFAULT 1 CHECK(typeof(hide_media_links)='integer' AND hide_media_links IN (0,1));")?;
		}
		let has_confirm_external_links: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('reading_preferences') WHERE name='confirm_external_links')", [], |row| row.get(0),
        )?;
		if !has_confirm_external_links {
			transaction.execute_batch("ALTER TABLE reading_preferences ADD COLUMN confirm_external_links INTEGER NOT NULL DEFAULT 1 CHECK(typeof(confirm_external_links)='integer' AND confirm_external_links IN (0,1));")?;
		}
		let has_smooth_scrolling: bool = transaction.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('reading_preferences') WHERE name='smooth_scrolling')", [], |row| row.get(0),
		)?;
		if !has_smooth_scrolling {
			transaction.execute_batch("ALTER TABLE reading_preferences ADD COLUMN smooth_scrolling INTEGER NOT NULL DEFAULT 1 CHECK(typeof(smooth_scrolling)='integer' AND smooth_scrolling IN (0,1));")?;
		}
		let has_scroll_speed: bool = transaction.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('reading_preferences') WHERE name='scroll_speed_percent')", [], |row| row.get(0),
		)?;
		if !has_scroll_speed {
			transaction.execute_batch("ALTER TABLE reading_preferences ADD COLUMN scroll_speed_percent INTEGER NOT NULL DEFAULT 100 CHECK(typeof(scroll_speed_percent)='integer' AND scroll_speed_percent BETWEEN 25 AND 300);")?;
		}
		let has_show_members_dms: bool = transaction.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('reading_preferences') WHERE name='show_members_dms')", [], |row| row.get(0),
		)?;
		if !has_show_members_dms {
			// Direct messages start from the single member-list choice saved before the split.
			transaction.execute_batch("ALTER TABLE reading_preferences ADD COLUMN show_members_dms INTEGER NOT NULL DEFAULT 1 CHECK(typeof(show_members_dms)='integer' AND show_members_dms IN (0,1)); UPDATE reading_preferences SET show_members_dms=show_members;")?;
		}
		let has_compact_messages: bool = transaction.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('reading_preferences') WHERE name='compact_messages')", [], |row| row.get(0),
		)?;
		if !has_compact_messages {
			transaction.execute_batch("ALTER TABLE reading_preferences ADD COLUMN compact_messages INTEGER NOT NULL DEFAULT 0 CHECK(typeof(compact_messages)='integer' AND compact_messages IN (0,1));")?;
		}
		if version < 26 {
			// SQLite cannot alter a CHECK constraint. Preserve all fixed-size settings
			// in the same transaction that upgrades the schema.
			transaction.execute_batch("CREATE TABLE reading_preferences_zoom(
				singleton INTEGER PRIMARY KEY CHECK(singleton=1),
				zoom_percent INTEGER NOT NULL CHECK(typeof(zoom_percent)='integer' AND zoom_percent BETWEEN 50 AND 150),
				sidebar_width INTEGER NOT NULL CHECK(typeof(sidebar_width)='integer' AND sidebar_width BETWEEN 190 AND 360),
				show_members INTEGER NOT NULL CHECK(typeof(show_members)='integer' AND show_members IN (0,1)),
				animate_gifs INTEGER NOT NULL DEFAULT 0 CHECK(typeof(animate_gifs)='integer' AND animate_gifs IN (0,1)),
				hide_media_links INTEGER NOT NULL DEFAULT 1 CHECK(typeof(hide_media_links)='integer' AND hide_media_links IN (0,1)),
				confirm_external_links INTEGER NOT NULL DEFAULT 1 CHECK(typeof(confirm_external_links)='integer' AND confirm_external_links IN (0,1)),
				smooth_scrolling INTEGER NOT NULL DEFAULT 1 CHECK(typeof(smooth_scrolling)='integer' AND smooth_scrolling IN (0,1)),
				scroll_speed_percent INTEGER NOT NULL DEFAULT 100 CHECK(typeof(scroll_speed_percent)='integer' AND scroll_speed_percent BETWEEN 25 AND 300),
				show_members_dms INTEGER NOT NULL DEFAULT 1 CHECK(typeof(show_members_dms)='integer' AND show_members_dms IN (0,1)),
				compact_messages INTEGER NOT NULL DEFAULT 0 CHECK(typeof(compact_messages)='integer' AND compact_messages IN (0,1))
			); INSERT INTO reading_preferences_zoom SELECT singleton,zoom_percent,sidebar_width,show_members,animate_gifs,hide_media_links,confirm_external_links,smooth_scrolling,scroll_speed_percent,show_members_dms,compact_messages FROM reading_preferences;
			DROP TABLE reading_preferences; ALTER TABLE reading_preferences_zoom RENAME TO reading_preferences;")?;
		}
		let has_double_click_reaction: bool = transaction.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('reading_preferences') WHERE name='double_click_reaction')", [], |row| row.get(0),
		)?;
		if !has_double_click_reaction {
			transaction.execute_batch("ALTER TABLE reading_preferences ADD COLUMN double_click_reaction INTEGER NOT NULL DEFAULT 0 CHECK(typeof(double_click_reaction)='integer' AND double_click_reaction BETWEEN 0 AND 5);")?;
		}
		let has_double_click_enabled: bool = transaction.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('reading_preferences') WHERE name='double_click_reaction_enabled')", [], |row| row.get(0),
		)?;
		if !has_double_click_enabled {
			transaction.execute_batch("ALTER TABLE reading_preferences ADD COLUMN double_click_reaction_enabled INTEGER NOT NULL DEFAULT 0 CHECK(typeof(double_click_reaction_enabled)='integer' AND double_click_reaction_enabled IN (0,1));")?;
		}
		let has_middle_click_autoscroll: bool = transaction.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('reading_preferences') WHERE name='middle_click_autoscroll')", [], |row| row.get(0),
		)?;
		if !has_middle_click_autoscroll {
			// Saved settings predate the choice and keep this platform's default.
			transaction.execute_batch(&format!("ALTER TABLE reading_preferences ADD COLUMN middle_click_autoscroll INTEGER NOT NULL DEFAULT {} CHECK(typeof(middle_click_autoscroll)='integer' AND middle_click_autoscroll IN (0,1));", u8::from(ReadingPreferences::MIDDLE_CLICK_AUTOSCROLL_DEFAULT)))?;
		}
		let has_show_avatars_in_compact: bool = transaction.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('reading_preferences') WHERE name='show_avatars_in_compact')", [], |row| row.get(0),
		)?;
		if !has_show_avatars_in_compact {
			transaction.execute_batch("ALTER TABLE reading_preferences ADD COLUMN show_avatars_in_compact INTEGER NOT NULL DEFAULT 0 CHECK(typeof(show_avatars_in_compact)='integer' AND show_avatars_in_compact IN (0,1));")?;
		}
		let has_author_roles: bool = transaction.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='author_roles')",
			[],
			|row| row.get(0),
		)?;
		if !has_author_roles {
			transaction.execute_batch(
				"ALTER TABLE messages ADD COLUMN author_roles TEXT NOT NULL DEFAULT '[]';",
			)?;
		}
		let has_author_nick: bool = transaction.query_row(
			"SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='author_nick')",
			[],
			|row| row.get(0),
		)?;
		if !has_author_nick {
			transaction.execute_batch("ALTER TABLE messages ADD COLUMN author_nick TEXT;")?;
		}
		transaction.commit()?;
		Ok(Self(connection))
	}
	pub fn app_preferences(&self) -> Result<AppPreferences> {
		let value: Option<String> = self.0.query_row(
            "SELECT CASE WHEN length(CAST(value AS BLOB))<=16384 THEN value ELSE NULL END FROM app_preferences WHERE singleton=1",
            [], |row| row.get(0)).optional()?;
		let mut value: AppPreferences = match value {
			Some(value) => serde_json::from_str(&value).map_err(|_| StoreError::Incompatible)?,
			None => return Ok(AppPreferences::default()),
		};
		// Stored rows skip the serialized cap: earlier rows can re-serialize
		// past it once new fields default in. The cap applies to new writes.
		if !value.fields_valid() {
			return Err(StoreError::Incompatible);
		}
		// Missing or unreadable VA metadata must not invalidate an otherwise usable profile.
		if let Some([force, single, automatic]) = self.va_scaling() {
			value.screen_share_border_safe = force;
			value.screen_share_amd_single_pass = single;
			value.screen_share_amd_border_safe = automatic;
		}
		Ok(value)
	}
	fn va_scaling(&self) -> Option<[bool; 3]> {
		if !self.0.table_exists(None, "va_scaling").ok()? {
			return None;
		}
		self.0.query_row(
			"SELECT force_non_amd,amd_single_pass,amd_border_safe FROM va_scaling
			 WHERE singleton=1 AND force_non_amd IN (0,1) AND amd_single_pass IN (0,1) AND amd_border_safe IN (0,1)",
			[],
			|row| Ok([row.get(0)?, row.get(1)?, row.get(2)?]),
		).ok()
	}
	/// One device-local font, atomically replaced; account logout leaves it intact.
	pub fn custom_font(&self) -> Result<Option<(String, Vec<u8>)>> {
		self.0.query_row(
			"SELECT
             CASE WHEN typeof(name)='text' AND length(CAST(name AS BLOB)) BETWEEN 1 AND 128 THEN name ELSE NULL END,
             CASE WHEN typeof(data)='blob' AND length(data) BETWEEN 1 AND 33554432 THEN data ELSE NULL END
             FROM custom_font WHERE singleton=1",
			[], |row| Ok((row.get(0)?, row.get(1)?)),
		).optional().map_err(Into::into)
	}
	pub fn save_custom_font(&self, font: Option<(&str, &[u8])>) -> Result<()> {
		if let Some((name, bytes)) = font {
			if name.is_empty()
				|| name.len() > 128
				|| bytes.is_empty()
				|| bytes.len() > 32 * 1024 * 1024
			{
				return Err(StoreError::Capacity);
			}
			self.0.execute(
				"INSERT INTO custom_font VALUES(1,?1,?2)
                 ON CONFLICT(singleton) DO UPDATE SET name=excluded.name,data=excluded.data",
				params![name, bytes],
			)?;
		} else {
			self.0.execute("DELETE FROM custom_font", [])?;
		}
		Ok(())
	}
	pub fn save_app_preferences(&self, value: &AppPreferences) -> Result<()> {
		if !value.is_valid() {
			return Err(StoreError::Incompatible);
		}
		let mut json = serde_json::to_string(value).map_err(|_| StoreError::Incompatible)?;
		// The stored blob is capped at 16 KiB (larger rows read back as defaults),
		// so refuse to write one that would silently reset every preference.
		if json.len() > MAX_APP_PREFERENCES_BYTES {
			return Err(StoreError::Capacity);
		}
		let flags = [
			value.screen_share_border_safe,
			value.screen_share_amd_single_pass,
			value.screen_share_amd_border_safe,
		];
		if self.va_scaling().unwrap_or_default() == flags {
			return self.save_preferences_json(&json);
		}
		// Migrate atomically, but don't let a failed VA write block ordinary edits.
		let transaction = self.0.unchecked_transaction()?;
		if let Err(error) = self.save_va_scaling(flags) {
			drop(transaction);
			if let Some(fallback) = self.with_previous_inline_flags(&json) {
				json = fallback;
			}
			self.save_preferences_json(&json)?;
			return Err(error);
		}
		self.save_preferences_json(&json)?;
		transaction.commit()?;
		Ok(())
	}
	fn save_preferences_json(&self, json: &str) -> Result<()> {
		self.0.execute(
			"INSERT INTO app_preferences VALUES(1,?1)
			 ON CONFLICT(singleton) DO UPDATE SET value=excluded.value",
			[json],
		)?;
		Ok(())
	}
	fn with_previous_inline_flags(&self, json: &str) -> Option<String> {
		let previous: String = self
			.0
			.query_row(
				"SELECT value FROM app_preferences WHERE singleton=1 AND length(CAST(value AS BLOB))<=16384",
				[],
				|row| row.get(0),
			)
			.ok()?;
		let previous: serde_json::Value = serde_json::from_str(&previous).ok()?;
		let mut updated: serde_json::Value = serde_json::from_str(json).ok()?;
		for key in [
			"screen_share_border_safe",
			"screen_share_amd_single_pass",
			"screen_share_amd_border_safe",
		] {
			if previous[key] == true {
				updated[key] = true.into();
			}
		}
		let fallback = serde_json::to_string(&updated).ok()?;
		(fallback.len() <= MAX_APP_PREFERENCES_BYTES).then_some(fallback)
	}
	fn save_va_scaling(&self, flags: [bool; 3]) -> Result<()> {
		self.0.execute_batch(
			"CREATE TABLE IF NOT EXISTS va_scaling(
			 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
			 force_non_amd INTEGER NOT NULL CHECK(force_non_amd IN (0,1)),
			 amd_single_pass INTEGER NOT NULL CHECK(amd_single_pass IN (0,1)),
			 amd_border_safe INTEGER NOT NULL CHECK(amd_border_safe IN (0,1)));",
		)?;
		self.0.execute(
			"INSERT OR REPLACE INTO va_scaling(singleton,force_non_amd,amd_single_pass,amd_border_safe)
			 VALUES(1,?1,?2,?3)",
			flags,
		)?;
		Ok(())
	}
	/// Application-wide opt-in; an absent override never enables activity sharing.
	pub fn game_activity_enabled(&self) -> Result<bool> {
		let stored = self
			.0
			.query_row(
				"SELECT enabled FROM game_activity WHERE singleton=1",
				[],
				|row| {
					Ok(match row.get_ref(0)? {
						rusqlite::types::ValueRef::Integer(enabled @ 0..=1) => Some(enabled == 1),
						_ => None,
					})
				},
			)
			.optional()?;
		match stored {
			None => Ok(false),
			Some(Some(enabled)) => Ok(enabled),
			Some(None) => Err(StoreError::Incompatible),
		}
	}
	pub fn save_game_activity_enabled(&self, enabled: bool) -> Result<()> {
		if enabled {
			self.0.execute(
				"INSERT INTO game_activity(singleton,enabled) VALUES(1,1)
                ON CONFLICT(singleton) DO UPDATE SET enabled=1",
				[],
			)?;
		} else {
			self.0
				.execute("DELETE FROM game_activity WHERE singleton=1", [])?;
		}
		Ok(())
	}
	/// Application-wide opt-out; an absent override keeps the tray icon enabled.
	pub fn minimize_to_tray(&self) -> Result<bool> {
		let stored = self
			.0
			.query_row(
				"SELECT enabled FROM minimize_to_tray WHERE singleton=1",
				[],
				|row| {
					Ok(match row.get_ref(0)? {
						rusqlite::types::ValueRef::Integer(enabled @ 0..=1) => Some(enabled == 1),
						_ => None,
					})
				},
			)
			.optional()?;
		match stored {
			None => Ok(true),
			Some(Some(enabled)) => Ok(enabled),
			Some(None) => Err(StoreError::Incompatible),
		}
	}
	pub fn save_minimize_to_tray(&self, enabled: bool) -> Result<()> {
		if enabled {
			self.0
				.execute("DELETE FROM minimize_to_tray WHERE singleton=1", [])?;
		} else {
			self.0.execute(
				"INSERT INTO minimize_to_tray(singleton,enabled) VALUES(1,0)
                ON CONFLICT(singleton) DO UPDATE SET enabled=0",
				[],
			)?;
		}
		Ok(())
	}
	/// Application-wide settings survive account logout; missing override means defaults.
	pub fn reading_preferences(&self) -> Result<ReadingPreferences> {
		use rusqlite::types::ValueRef;
		let stored = self
			.0
			.query_row(
				"SELECT zoom_percent,sidebar_width,show_members,animate_gifs,hide_media_links,confirm_external_links,smooth_scrolling,scroll_speed_percent,show_members_dms,compact_messages,double_click_reaction,double_click_reaction_enabled,middle_click_autoscroll,show_avatars_in_compact FROM reading_preferences WHERE singleton=1",
				[],
				|row| {
					Ok(match (
						row.get_ref(0)?,
						row.get_ref(1)?,
						row.get_ref(2)?,
						row.get_ref(3)?,
						row.get_ref(4)?,
						row.get_ref(5)?,
						row.get_ref(6)?,
						row.get_ref(7)?,
						row.get_ref(8)?,
						row.get_ref(9)?,
						row.get_ref(10)?,
						row.get_ref(11)?,
						row.get_ref(12)?,
						row.get_ref(13)?,
					) {
						(
							ValueRef::Integer(zoom @ 50..=150),
							ValueRef::Integer(width @ 190..=360),
							ValueRef::Integer(members @ 0..=1),
							ValueRef::Integer(animate_gifs @ 0..=1),
							ValueRef::Integer(hide_media_links @ 0..=1),
							ValueRef::Integer(confirm_external_links @ 0..=1),
							ValueRef::Integer(smooth_scrolling @ 0..=1),
							ValueRef::Integer(scroll_speed_percent @ 25..=300),
							ValueRef::Integer(members_dms @ 0..=1),
							ValueRef::Integer(compact_messages @ 0..=1),
							ValueRef::Integer(double_click_reaction @ 0..=5),
							ValueRef::Integer(double_click_enabled @ 0..=1),
							ValueRef::Integer(middle_click_autoscroll @ 0..=1),
							ValueRef::Integer(show_avatars_in_compact @ 0..=1),
						) => Some(ReadingPreferences {
							zoom_percent: zoom as u16,
							sidebar_width: width as u16,
							show_members: members == 1,
							show_members_dms: members_dms == 1,
							compact_messages: compact_messages == 1,
							double_click_reaction: double_click_reaction as u8,
							double_click_reaction_enabled: double_click_enabled == 1,
							animate_gifs: animate_gifs == 1,
							hide_media_links: hide_media_links == 1,
							confirm_external_links: confirm_external_links == 1,
							smooth_scrolling: smooth_scrolling == 1,
							scroll_speed_percent: scroll_speed_percent as u16,
							middle_click_autoscroll: middle_click_autoscroll == 1,
							show_avatars_in_compact: show_avatars_in_compact == 1,
						}),
						_ => None,
					})
				},
			)
			.optional()?;
		match stored {
			None => Ok(ReadingPreferences::default()),
			Some(Some(preferences)) => Ok(preferences),
			Some(None) => Err(StoreError::Incompatible),
		}
	}
	pub fn save_reading_preferences(&self, preferences: ReadingPreferences) -> Result<()> {
		if !preferences.is_valid() {
			return Err(StoreError::Capacity);
		}
		// Each statement is one SQLite transaction; reset only removes this override.
		if preferences == ReadingPreferences::default() {
			self.0
				.execute("DELETE FROM reading_preferences WHERE singleton=1", [])?;
		} else {
			self.0.execute("INSERT INTO reading_preferences(singleton,zoom_percent,sidebar_width,show_members,animate_gifs,hide_media_links,confirm_external_links,smooth_scrolling,scroll_speed_percent,show_members_dms,compact_messages,double_click_reaction,double_click_reaction_enabled,middle_click_autoscroll,show_avatars_in_compact)
				VALUES(1,?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14) ON CONFLICT(singleton) DO UPDATE SET
				zoom_percent=excluded.zoom_percent,sidebar_width=excluded.sidebar_width,show_members=excluded.show_members,animate_gifs=excluded.animate_gifs,hide_media_links=excluded.hide_media_links,confirm_external_links=excluded.confirm_external_links,smooth_scrolling=excluded.smooth_scrolling,scroll_speed_percent=excluded.scroll_speed_percent,show_members_dms=excluded.show_members_dms,compact_messages=excluded.compact_messages,double_click_reaction=excluded.double_click_reaction,double_click_reaction_enabled=excluded.double_click_reaction_enabled,middle_click_autoscroll=excluded.middle_click_autoscroll,show_avatars_in_compact=excluded.show_avatars_in_compact",
				params![preferences.zoom_percent, preferences.sidebar_width, preferences.show_members, preferences.animate_gifs, preferences.hide_media_links, preferences.confirm_external_links, preferences.smooth_scrolling, preferences.scroll_speed_percent, preferences.show_members_dms, preferences.compact_messages, preferences.double_click_reaction, preferences.double_click_reaction_enabled, preferences.middle_click_autoscroll, preferences.show_avatars_in_compact])?;
		}
		Ok(())
	}
	/// One account-independent application preference. System deletes the override.
	pub fn appearance(&self) -> Result<Appearance> {
		match self
			.0
			.query_row("SELECT theme FROM appearance WHERE singleton=1", [], |r| {
				r.get::<_, String>(0)
			})
			.optional()?
			.as_deref()
		{
			None => Ok(Appearance::System),
			Some("light") => Ok(Appearance::Light),
			Some("dark") => Ok(Appearance::Dark),
			Some(_) => Err(StoreError::Incompatible),
		}
	}
	pub fn save_appearance(&self, appearance: Appearance) -> Result<()> {
		match appearance {
			Appearance::System => {
				self.0.execute("DELETE FROM appearance", [])?;
			}
			Appearance::Light | Appearance::Dark => {
				let theme = if appearance == Appearance::Light {
					"light"
				} else {
					"dark"
				};
				self.0.execute("INSERT INTO appearance VALUES(1,?1) ON CONFLICT(singleton) DO UPDATE SET theme=excluded.theme", [theme])?;
			}
		}
		Ok(())
	}
	/// Recolour preset key (see the UI crate's theme variants); `None` means the default.
	pub fn theme_variant(&self) -> Result<Option<String>> {
		Ok(self
			.0
			.query_row(
				"SELECT variant FROM theme_variant WHERE singleton=1",
				[],
				|r| r.get::<_, String>(0),
			)
			.optional()?)
	}
	pub fn save_theme_variant(&self, variant: Option<&str>) -> Result<()> {
		match variant {
			None => {
				self.0.execute("DELETE FROM theme_variant", [])?;
			}
			Some(variant) if (1..=32).contains(&variant.len()) => {
				self.0.execute("INSERT INTO theme_variant VALUES(1,?1) ON CONFLICT(singleton) DO UPDATE SET variant=excluded.variant", [variant])?;
			}
			Some(_) => return Err(StoreError::Capacity),
		}
		Ok(())
	}
	/// Apply a bounded changed-row batch while retaining exactly the current window IDs.
	/// `start`: the saved window reaches the channel's first message.
	pub fn save_changes(
		&mut self,
		account: Id,
		channel: Id,
		messages: &[Message],
		retained: &[Id],
		start: bool,
	) -> Result<()> {
		if retained.len() > 500
			|| messages.len() > 500
			|| messages.iter().map(Message::bytes).sum::<usize>() > MAX_WINDOW_BYTES
		{
			return Err(StoreError::Capacity);
		}
		let retained: std::collections::BTreeSet<_> = retained.iter().copied().collect();
		let existing = self.load_channel(account, channel)?;
		let mut window: BTreeMap<_, _> = existing
			.iter()
			.filter(|m| retained.contains(&m.id))
			.map(|m| (m.id, m))
			.collect();
		for message in messages {
			if !retained.contains(&message.id) {
				return Err(StoreError::Capacity);
			}
			window.insert(message.id, message);
		}
		self.save_channel_loaded(
			account,
			channel,
			&window.into_values().collect::<Vec<_>>(),
			&existing,
			start,
		)
	}
	/// `start`: the saved window reaches the channel's first message.
	pub fn save_channel(
		&mut self,
		account: Id,
		channel: Id,
		messages: &[Message],
		start: bool,
	) -> Result<()> {
		if messages.len() > 500 {
			return Err(StoreError::Capacity);
		}
		let existing = self.load_channel(account, channel)?;
		self.save_channel_loaded(
			account,
			channel,
			&messages.iter().collect::<Vec<_>>(),
			&existing,
			start,
		)
	}
	fn save_channel_loaded(
		&mut self,
		account: Id,
		channel: Id,
		messages: &[&Message],
		existing: &[Message],
		start: bool,
	) -> Result<()> {
		if messages.len() > 500
			|| messages
				.iter()
				.map(|message| message.bytes())
				.sum::<usize>()
				> MAX_WINDOW_BYTES
			|| messages.iter().any(|m| {
				m.channel != channel
					|| (m.reply_deleted
						&& (!matches!(m.kind, 19 | 23)
							|| !m.reply_to.is_some_and(|id| id.0 > 0 && id < m.id)))
					|| !model::valid_mentions(&m.mentions)
					|| m.ephemeral
					|| m.flags & 64 != 0
					|| m.application_id.is_some_and(|id| id.0 == 0)
					|| !model::valid_stickers(&m.sticker_items, model::MAX_MESSAGE_STICKERS)
					|| !model::valid_components(&m.components)
					|| !model::valid_embeds(&m.embeds)
					|| !model::valid_attachments(&m.attachments)
					|| m.reactions
						.as_ref()
						.is_some_and(|reactions| !model::valid_reactions(reactions))
			}) {
			return Err(StoreError::Capacity);
		}
		// Compare on the storage worker; unchanged rows need no serialization or write.
		let transaction = self.0.transaction()?;
		let account = account.to_string();
		let channel = channel.to_string();
		let retained: std::collections::BTreeSet<_> = messages.iter().map(|m| m.id).collect();
		let previous: BTreeMap<_, _> = existing.iter().map(|m| (m.id, m)).collect();
		let mut deleted = false;
		{
			let mut delete = transaction
				.prepare_cached("DELETE FROM messages WHERE account=?1 AND channel=?2 AND id=?3")?;
			for message in existing {
				if !retained.contains(&message.id) {
					deleted |=
						delete.execute(params![account, channel, message.id.to_string()])? > 0;
				}
			}
		}
		let mut insert = transaction.prepare_cached(
            "INSERT OR REPLACE INTO messages(account,channel,id,author,name,content,edited,reply,unsupported,avatar,discriminator,embeds,embeds_suppressed,attachments,mentions,extra_content,message_kind,reply_deleted,webhook,account_kind,forwarded,author_roles,author_nick,components,application_id,original_flags,sticker_items,interaction,reactions,verified_bot,forward_origin,hub_event) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32)")?;
		for message in messages {
			if previous
				.get(&message.id)
				.is_some_and(|old| same_cached_message(old, message))
			{
				continue;
			}
			let mentions =
				serde_json::to_string(&message.mentions).map_err(|_| StoreError::Incompatible)?;
			if mentions.len() > 128 * 1024 {
				return Err(StoreError::Capacity);
			}
			if message.author_roles.len() > model::permissions::MAX_MEMBER_ROLES
				|| message.author_roles.iter().any(|role| role.0 == 0)
			{
				return Err(StoreError::Capacity);
			}
			{
				let mut seen = BTreeSet::new();
				if message.author_roles.iter().any(|role| !seen.insert(*role)) {
					return Err(StoreError::Capacity);
				}
			}
			let author_roles = serde_json::to_string(
				&message
					.author_roles
					.iter()
					.map(|role| role.to_string())
					.collect::<Vec<_>>(),
			)
			.map_err(|_| StoreError::Incompatible)?;
			if author_roles.len() > 16 * 1024 {
				return Err(StoreError::Capacity);
			}
			if message
				.author_nick
				.as_ref()
				.is_some_and(|nick| nick.len() > 512)
			{
				return Err(StoreError::Capacity);
			}
			let sticker_items = serde_json::to_string(&message.sticker_items)
				.map_err(|_| StoreError::Incompatible)?;
			if sticker_items.len() > 32768 {
				return Err(StoreError::Capacity);
			}
			let interaction = message
				.interaction
				.as_deref()
				.map(serde_json::to_string)
				.transpose()
				.map_err(|_| StoreError::Incompatible)?;
			if interaction.as_ref().is_some_and(|json| json.len() > 4096) {
				return Err(StoreError::Capacity);
			}
			let reactions = message
				.reactions
				.as_ref()
				.map(serde_json::to_string)
				.transpose()
				.map_err(|_| StoreError::Incompatible)?;
			if reactions.as_ref().is_some_and(|json| json.len() > 16384) {
				return Err(StoreError::Capacity);
			}
			let components =
				serde_json::to_string(&message.components).map_err(|_| StoreError::Incompatible)?;
			if components.len() > MAX_MEDIA_JSON {
				return Err(StoreError::Capacity);
			}
			let embeds =
				serde_json::to_string(&message.embeds).map_err(|_| StoreError::Incompatible)?;
			let attachments = serde_json::to_string(&message.attachments)
				.map_err(|_| StoreError::Incompatible)?;
			if embeds.len() > MAX_MEDIA_JSON || attachments.len() > MAX_MEDIA_JSON {
				return Err(StoreError::Capacity);
			}
			let forward_origin = message
				.forward_origin
				.filter(|origin| message.forwarded && origin.valid())
				.map(|origin| serde_json::to_string(&origin))
				.transpose()
				.map_err(|_| StoreError::Incompatible)?;
			let verified_bot = message.author.kind == model::AccountKind::VerifiedBot;
			let account_kind = if verified_bot {
				model::AccountKind::Bot
			} else {
				message.author.kind
			};
			insert.execute(params![
				account,
				channel,
				message.id.to_string(),
				message.author.id.to_string(),
				message.author.name,
				message.content,
				message.edited,
				message.reply_to.map(|id| id.to_string()),
				message.unsupported,
				message.author.avatar,
				message.author.discriminator,
				embeds,
				message.embeds_suppressed,
				attachments,
				mentions,
				message.extra_content.bits(),
				message.kind,
				message.reply_deleted,
				message.author.webhook,
				account_kind as u8,
				message.forwarded,
				author_roles,
				message.author_nick.as_deref(),
				components,
				message.application_id.map(|id| id.to_string()),
				message.flags.to_string(),
				sticker_items,
				interaction,
				reactions,
				verified_bot,
				forward_origin,
				message
					.extra_content
					.hub
					.as_ref()
					.filter(|h| message.kind == 69 && !message.forwarded && h.valid())
					.map(serde_json::to_string)
					.transpose()
					.map_err(|_| StoreError::Incompatible)?,
			])?;
		}
		drop(insert);
		transaction.execute("INSERT INTO channels VALUES(?1,?2,unixepoch('subsec')*1000) ON CONFLICT(account,channel) DO UPDATE SET touched=excluded.touched",params![account,channel])?;
		// The start holds only while the window still begins at the same first message.
		match messages
			.iter()
			.map(|message| message.id)
			.min()
			.filter(|_| start)
		{
			Some(first) => transaction.execute(
				"INSERT OR REPLACE INTO history_starts VALUES(?1,?2,?3)",
				params![account, channel, first.to_string()],
			)?,
			None => transaction.execute(
				"DELETE FROM history_starts WHERE account=?1 AND channel=?2",
				params![account, channel],
			)?,
		};
		// Global limit: 20 channel windows, 10000 messages AND 48 MiB content, below the 64 MiB database page ceiling.
		loop {
			let channels: i64 =
				transaction.query_row("SELECT count(*) FROM channels", [], |row| row.get(0))?;
			let page_count: i64 =
				transaction.pragma_query_value(None, "page_count", |row| row.get(0))?;
			let free_pages: i64 =
				transaction.pragma_query_value(None, "freelist_count", |row| row.get(0))?;
			let page_size: i64 =
				transaction.pragma_query_value(None, "page_size", |row| row.get(0))?;
			let bytes = if (page_count - free_pages) * page_size <= 48 * 1024 * 1024 {
				0
			} else {
				transaction.query_row("SELECT coalesce(sum(length(CAST(content AS BLOB))+length(CAST(name AS BLOB))+length(CAST(original_flags AS BLOB))+length(CAST(components AS BLOB))+length(CAST(sticker_items AS BLOB))+coalesce(length(CAST(application_id AS BLOB)),0)+length(CAST(embeds AS BLOB))+length(CAST(attachments AS BLOB))+length(CAST(mentions AS BLOB))+length(CAST(author_roles AS BLOB))+coalesce(length(CAST(author_nick AS BLOB)),0)+coalesce(length(CAST(interaction AS BLOB)),0)+coalesce(length(CAST(reactions AS BLOB)),0)+coalesce(length(CAST(forward_origin AS BLOB)),0)+coalesce(length(CAST(hub_event AS BLOB)),0)+256),0) FROM messages",[],|row|row.get(0))?
			};
			if channels <= 20 && bytes <= 48 * 1024 * 1024 {
				break;
			}
			let (a, c): (String, String) = transaction.query_row(
				"SELECT account,channel FROM channels ORDER BY touched,account,channel LIMIT 1",
				[],
				|r| Ok((r.get(0)?, r.get(1)?)),
			)?;
			transaction.execute(
				"DELETE FROM messages WHERE account=?1 AND channel=?2",
				params![a, c],
			)?;
			transaction.execute(
				"DELETE FROM channels WHERE account=?1 AND channel=?2",
				params![a, c],
			)?;
			transaction.execute(
				"DELETE FROM history_starts WHERE account=?1 AND channel=?2",
				params![a, c],
			)?;
			deleted = true;
		}
		transaction.commit()?;
		if deleted {
			self.0.execute_batch("PRAGMA incremental_vacuum(64);")?;
		}
		Ok(())
	}
	/// Whether a cached window that begins with `messages` reaches the channel's first message.
	pub fn history_start(&self, account: Id, channel: Id, messages: &[Message]) -> Result<bool> {
		let Some(first) = messages.iter().map(|message| message.id).min() else {
			return Ok(false);
		};
		let saved: Option<String> = self
			.0
			.query_row(
				"SELECT first FROM history_starts WHERE account=?1 AND channel=?2",
				params![account.to_string(), channel.to_string()],
				|row| row.get(0),
			)
			.optional()?;
		Ok(saved.is_some_and(|saved| saved == first.to_string()))
	}
	pub fn load_channel(&self, account: Id, channel: Id) -> Result<Vec<Message>> {
		let mut query = self.0.prepare_cached("SELECT id,author,name,content,edited,reply,unsupported,avatar,discriminator,embeds,embeds_suppressed,attachments,mentions,extra_content,message_kind,reply_deleted,webhook,account_kind,forwarded,author_roles,author_nick,components,application_id,original_flags,sticker_items,interaction,reactions,verified_bot,forward_origin,hub_event FROM messages WHERE account=?1 AND channel=?2 ORDER BY length(id),id LIMIT 500")?;
		let mut rows = query.query(params![account.to_string(), channel.to_string()])?;
		let mut messages = Vec::new();
		let mut bytes = 0;
		while let Some(row) = rows.next()? {
			let mut account_kind = match row.get_ref(17)? {
				rusqlite::types::ValueRef::Integer(0) => model::AccountKind::Human,
				rusqlite::types::ValueRef::Integer(1) => model::AccountKind::Bot,
				rusqlite::types::ValueRef::Integer(2) => model::AccountKind::App,
				_ => return Err(StoreError::Incompatible),
			};
			match row.get_ref(27)? {
				rusqlite::types::ValueRef::Integer(0) => {}
				rusqlite::types::ValueRef::Integer(1)
					if account_kind == model::AccountKind::Bot =>
				{
					account_kind = model::AccountKind::VerifiedBot;
				}
				_ => return Err(StoreError::Incompatible),
			}
			let webhook = match row.get_ref(16)? {
				rusqlite::types::ValueRef::Integer(0) => false,
				rusqlite::types::ValueRef::Integer(1) => true,
				_ => return Err(StoreError::Incompatible),
			};
			let reply_deleted = match row.get_ref(15)? {
				rusqlite::types::ValueRef::Integer(0) => false,
				rusqlite::types::ValueRef::Integer(1) => true,
				_ => return Err(StoreError::Incompatible),
			};
			let mut extra_content = row
				.get_ref(13)?
				.as_i64()
				.ok()
				.and_then(|bits| u8::try_from(bits).ok())
				.and_then(model::ExtraContent::from_bits)
				.ok_or(StoreError::Incompatible)?;
			// Inspect borrowed SQLite fields before allocating attacker-controlled cache strings.
			for (column, maximum) in [
				(0, 20),
				(1, 20),
				(2, 512),
				(3, 64 * 1024),
				(9, MAX_MEDIA_JSON),
				(11, MAX_MEDIA_JSON),
				(12, 128 * 1024),
				(19, 16 * 1024),
				(21, MAX_MEDIA_JSON),
				(23, 20),
				(24, 32768),
			] {
				if row
					.get_ref(column)?
					.as_str()
					.map_err(|_| StoreError::Incompatible)?
					.len()
					> maximum
				{
					return Err(StoreError::Capacity);
				}
			}
			for (column, maximum) in [(5, 20), (7, 34), (20, 512), (22, 20), (25, 4096)] {
				if !matches!(row.get_ref(column)?, rusqlite::types::ValueRef::Null)
					&& row
						.get_ref(column)?
						.as_str()
						.map_err(|_| StoreError::Incompatible)?
						.len()
						> maximum
				{
					return Err(StoreError::Capacity);
				}
			}
			let embeds = serde_json::from_str::<CachedEmbeds>(
				row.get_ref(9)?
					.as_str()
					.map_err(|_| StoreError::Incompatible)?,
			)
			.map_err(|_| StoreError::Incompatible)?
			.0;
			let attachments = serde_json::from_str::<model::AttachmentList>(
				row.get_ref(11)?
					.as_str()
					.map_err(|_| StoreError::Incompatible)?,
			)
			.map_err(|_| StoreError::Incompatible)?
			.0;
			let mentions = serde_json::from_str::<CachedMentions>(
				row.get_ref(12)?
					.as_str()
					.map_err(|_| StoreError::Incompatible)?,
			)
			.map_err(|_| StoreError::Incompatible)?
			.0;
			if !model::valid_mentions(&mentions)
				|| !model::valid_embeds(&embeds)
				|| !model::valid_attachments(&attachments)
			{
				return Err(StoreError::Capacity);
			}
			let parse = |value: String| value.parse::<Id>().map_err(|_| StoreError::Incompatible);
			let author_roles = parse_author_roles(
				row.get_ref(19)?
					.as_str()
					.map_err(|_| StoreError::Incompatible)?,
			)?;
			let author_nick = match row.get_ref(20)? {
				rusqlite::types::ValueRef::Null => None,
				rusqlite::types::ValueRef::Text(bytes) => {
					let nick = std::str::from_utf8(bytes).map_err(|_| StoreError::Incompatible)?;
					if nick.is_empty() {
						None
					} else {
						Some(nick.chars().take(128).collect())
					}
				}
				_ => return Err(StoreError::Incompatible),
			};
			let flags_text = row
				.get_ref(23)?
				.as_str()
				.map_err(|_| StoreError::Incompatible)?;
			if flags_text.is_empty() || !flags_text.bytes().all(|b| b.is_ascii_digit()) {
				return Err(StoreError::Incompatible);
			}
			let flags = flags_text
				.parse::<u64>()
				.map_err(|_| StoreError::Incompatible)?;
			if flags & 64 != 0 {
				return Err(StoreError::Incompatible);
			}
			let interaction = match row.get_ref(25)? {
				rusqlite::types::ValueRef::Null => None,
				rusqlite::types::ValueRef::Text(bytes) => {
					let interaction = serde_json::from_slice::<model::Interaction>(bytes)
						.map_err(|_| StoreError::Incompatible)?;
					if interaction.user.name.len() > 512 || interaction.command.len() > 256 {
						return Err(StoreError::Capacity);
					}
					Some(Box::new(interaction))
				}
				_ => return Err(StoreError::Incompatible),
			};
			let reactions = match row.get_ref(26)? {
				rusqlite::types::ValueRef::Null => None,
				rusqlite::types::ValueRef::Text(bytes) => {
					let text = std::str::from_utf8(bytes).map_err(|_| StoreError::Incompatible)?;
					if text.len() > 16384 {
						return Err(StoreError::Capacity);
					}
					let reactions = serde_json::from_str::<Vec<model::Reaction>>(text)
						.map_err(|_| StoreError::Incompatible)?;
					if !model::valid_reactions(&reactions) {
						return Err(StoreError::Incompatible);
					}
					Some(reactions)
				}
				_ => return Err(StoreError::Incompatible),
			};
			let forwarded: bool = row.get(18)?;
			if !forwarded
				&& row.get::<_, u8>(14)? == 69
				&& let rusqlite::types::ValueRef::Text(bytes) = row.get_ref(29)?
				&& bytes.len() <= 2048
			{
				extra_content.hub = serde_json::from_slice::<model::HubEvent>(bytes)
					.ok()
					.filter(model::HubEvent::valid)
					.map(Box::new);
			}
			// The source only adds a link, so an unusable one is dropped rather than rejecting
			// the window, which would also block saving a fresh page over it.
			let forward_origin = match row.get_ref(28)? {
				rusqlite::types::ValueRef::Text(bytes) if forwarded && bytes.len() <= 128 => {
					serde_json::from_slice(bytes)
						.ok()
						.filter(model::ForwardOrigin::valid)
				}
				_ => None,
			};
			let message = Message {
				poll: None,
				sticker_items: serde_json::from_str::<
					model::StickerList<{ model::MAX_MESSAGE_STICKERS }>,
				>(
					row.get_ref(24)?
						.as_str()
						.map_err(|_| StoreError::Incompatible)?,
				)
				.map_err(|_| StoreError::Incompatible)?
				.0,
				flags,
				ephemeral: false,
				application_id: row.get::<_, Option<String>>(22)?.map(parse).transpose()?,
				components: serde_json::from_str::<model::ComponentList>(
					row.get_ref(21)?
						.as_str()
						.map_err(|_| StoreError::Incompatible)?,
				)
				.map_err(|_| StoreError::Incompatible)?
				.0,
				reactions,
				id: parse(row.get(0)?)?,
				channel,
				author: User {
					username: None,
					primary_guild: None,
					cosmetics: None,
					id: parse(row.get(1)?)?,
					name: row.get(2)?,
					avatar: row.get(7)?,
					webhook,
					kind: account_kind,
					discriminator: row.get(8)?,
				},
				content: row.get(3)?,
				edited: row.get(4)?,
				edited_at: None,
				reply_to: row.get::<_, Option<String>>(5)?.map(parse).transpose()?,
				unsupported: row.get(6)?,
				extra_content,
				kind: row.get(14)?,
				reply_deleted,
				forwarded,
				forward_origin,
				interaction,
				nonce: None,
				revision: 0,
				embeds,
				author_nick,
				author_roles,
				mention_roles: vec![],
				mention_everyone: false,
				suppress_notifications: false,
				mentions,
				embeds_suppressed: row.get(10)?,
				attachments,
			};
			if message.reply_deleted
				&& (!matches!(message.kind, 19 | 23)
					|| !message
						.reply_to
						.is_some_and(|id| id.0 > 0 && id < message.id))
			{
				return Err(StoreError::Incompatible);
			}
			bytes += message.bytes();
			if bytes > MAX_WINDOW_BYTES {
				return Err(StoreError::Capacity);
			}
			messages.push(message);
		}
		Ok(messages)
	}
	pub fn save_draft(&mut self, account: Id, channel: Id, content: &str) -> Result<()> {
		if content.len() > 8192 {
			return Err(StoreError::Capacity);
		}
		let transaction = self.0.transaction()?;
		transaction.execute(
			"DELETE FROM drafts WHERE account=?1 AND channel=?2",
			params![account.to_string(), channel.to_string()],
		)?;
		if !content.is_empty() {
			transaction.execute(
				"INSERT INTO drafts VALUES(?1,?2,?3)",
				params![account.to_string(), channel.to_string(), content],
			)?;
		}
		let (count, bytes): (i64, i64) = transaction.query_row(
			"SELECT count(*),coalesce(sum(length(CAST(content AS BLOB))),0) FROM drafts",
			[],
			|r| Ok((r.get(0)?, r.get(1)?)),
		)?;
		if count > 64 || bytes > 2 * 1024 * 1024 {
			return Err(StoreError::Capacity);
		}
		transaction.commit()?;
		Ok(())
	}
	pub fn load_drafts(&self, account: Id) -> Result<BTreeMap<Id, String>> {
		let mut query = self
			.0
			.prepare("SELECT channel,content FROM drafts WHERE account=?1 LIMIT 64")?;
		let rows = query.query_map([account.to_string()], |r| {
			Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
		})?;
		let mut drafts = BTreeMap::new();
		let mut bytes = 0;
		for row in rows {
			let (id, content) = row?;
			bytes += content.len();
			if bytes > 2 * 1024 * 1024 || content.len() > 8192 {
				return Err(StoreError::Capacity);
			}
			drafts.insert(id.parse().map_err(|_| StoreError::Incompatible)?, content);
		}
		Ok(drafts)
	}
	/// Replaces the account's encoded startup snapshot; the caller owns its format.
	pub fn save_startup(&mut self, account: Id, data: &[u8]) -> Result<()> {
		if account.0 == 0 || data.is_empty() || data.len() > MAX_STARTUP_BYTES {
			return Err(StoreError::Capacity);
		}
		self.0.execute(
			"INSERT INTO startup_snapshots(account,data) VALUES(?1,?2) ON CONFLICT(account) DO UPDATE SET data=excluded.data",
			params![account.to_string(), data],
		)?;
		Ok(())
	}
	/// The account's encoded startup snapshot, if one was saved.
	pub fn load_startup(&self, account: Id) -> Result<Option<Vec<u8>>> {
		let data: Option<Vec<u8>> = self
			.0
			.query_row(
				"SELECT data FROM startup_snapshots WHERE account=?1 AND length(data)<=?2",
				params![account.to_string(), MAX_STARTUP_BYTES as i64],
				|row| row.get(0),
			)
			.optional()?;
		Ok(data)
	}
	/// Drops the account's encoded startup snapshot, if one was saved. Used to discard a
	/// copy that no longer decodes or validates, or that does not belong to the account
	/// it was loaded for.
	pub fn delete_startup(&mut self, account: Id) -> Result<()> {
		self.0.execute(
			"DELETE FROM startup_snapshots WHERE account=?1",
			[account.to_string()],
		)?;
		Ok(())
	}
	pub fn clear_history(&mut self, account: Id) -> Result<()> {
		let transaction = self.0.transaction()?;
		// Navigation names are history too: drop the startup copy with the messages.
		transaction.execute(
			"DELETE FROM startup_snapshots WHERE account=?1",
			[account.to_string()],
		)?;
		transaction.execute(
			"DELETE FROM messages WHERE account=?1",
			[account.to_string()],
		)?;
		transaction.execute(
			"DELETE FROM channels WHERE account=?1",
			[account.to_string()],
		)?;
		transaction.execute(
			"DELETE FROM history_starts WHERE account=?1",
			[account.to_string()],
		)?;
		transaction.commit()?;
		self.0
			.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA incremental_vacuum(64);")?;
		Ok(())
	}
	pub fn delete_messages(&mut self, account: Id, channel: Id, ids: &[Id]) -> Result<()> {
		if ids.len() > 100 || account.0 == 0 || channel.0 == 0 || ids.iter().any(|id| id.0 == 0) {
			return Err(StoreError::Capacity);
		}
		let transaction = self.0.transaction()?;
		{
			let mut statement = transaction
				.prepare("DELETE FROM messages WHERE account=?1 AND channel=?2 AND id=?3")?;
			for id in ids {
				statement.execute(params![
					account.to_string(),
					channel.to_string(),
					id.to_string()
				])?;
			}
		}
		transaction.commit()?;
		self.0
			.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA incremental_vacuum(64);")?;
		Ok(())
	}
	/// Saved GIF favorites for one account, newest first. Rejected rows are skipped.
	pub fn gif_favorites(&self, account: Id) -> Result<Vec<model::Gif>> {
		let mut statement = self.0.prepare(
			"SELECT id,title,url,preview,width,height FROM gif_favorites WHERE account=?1 ORDER BY position LIMIT ?2",
		)?;
		let rows = statement.query_map(
			rusqlite::params![account.to_string(), model::MAX_GIF_FAVORITES as i64],
			|row| {
				Ok(model::Gif {
					id: row.get(0)?,
					title: row.get(1)?,
					url: row.get(2)?,
					preview: row.get(3)?,
					width: row.get::<_, u32>(4)?,
					height: row.get::<_, u32>(5)?,
				})
			},
		)?;
		let mut favorites = Vec::new();
		for gif in rows {
			let gif = gif?;
			if gif.valid()
				&& !favorites
					.iter()
					.any(|known: &model::Gif| known.id == gif.id)
			{
				favorites.push(gif);
			}
		}
		Ok(favorites)
	}
	/// Replaces the account's favorites atomically; the list is bounded like the in-memory one.
	pub fn save_gif_favorites(&mut self, account: Id, favorites: &[model::Gif]) -> Result<()> {
		if favorites.len() > model::MAX_GIF_FAVORITES || !favorites.iter().all(model::Gif::valid) {
			return Err(StoreError::Capacity);
		}
		let transaction = self.0.transaction()?;
		transaction.execute(
			"DELETE FROM gif_favorites WHERE account=?1",
			[account.to_string()],
		)?;
		for (position, gif) in favorites.iter().enumerate() {
			transaction.execute(
				"INSERT INTO gif_favorites VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
				rusqlite::params![
					account.to_string(),
					position as i64,
					gif.id,
					gif.title,
					gif.url,
					gif.preview,
					gif.width,
					gif.height
				],
			)?;
		}
		transaction.commit()?;
		Ok(())
	}
	/// Switcher roster, most recently used first. Damaged rows are skipped, never fatal.
	pub fn accounts(&self) -> Result<Vec<model::SavedAccount>> {
		Ok(self.ordered_accounts()?.0)
	}
	/// Valid rows newest first, bounded, plus the IDs of every row that cannot produce a
	/// usable account. Filtering happens before the bound, so a row the switcher could never
	/// offer — a damaged ID or avatar written outside this client — cannot hide a real one.
	fn ordered_accounts(&self) -> Result<(Vec<model::SavedAccount>, Vec<String>)> {
		let mut query = self.0.prepare(
			"SELECT account,name,display,avatar,discriminator,has_token FROM accounts ORDER BY touched DESC,account",
		)?;
		let mut rows = query.query([])?;
		let mut accounts = Vec::new();
		let mut damaged = Vec::new();
		while let Some(row) = rows.next()? {
			let stored: String = row.get(0)?;
			let account = row.get::<_, String>(0)?.parse::<Id>().ok().map(|id| {
				Ok::<_, rusqlite::Error>(model::SavedAccount {
					id,
					name: row.get(1)?,
					display: row.get(2)?,
					avatar: row.get(3)?,
					discriminator: row.get::<_, i64>(4)?.clamp(0, 9999) as u16,
					has_token: row.get::<_, i64>(5)? == 1,
				})
			});
			match account {
				Some(account) if account.as_ref().is_ok_and(model::SavedAccount::is_valid) => {
					accounts.push(account?);
				}
				_ => damaged.push(stored),
			}
		}
		accounts.truncate(model::MAX_SAVED_ACCOUNTS);
		Ok((accounts, damaged))
	}
	/// Records whether the credential store holds this account's own entry. Separate from
	/// `save_account` so an identity refresh can never claim a token that was never written.
	pub fn set_account_token(&self, account: Id, has_token: bool) -> Result<()> {
		self.0.execute(
			"UPDATE accounts SET has_token=?2 WHERE account=?1",
			params![account.to_string(), i64::from(has_token)],
		)?;
		Ok(())
	}
	/// Remembers one account and returns the IDs pruned to keep the roster bounded.
	/// Callers own removing the pruned accounts' credential-store entries.
	pub fn save_account(&mut self, account: &model::SavedAccount) -> Result<Vec<Id>> {
		if !account.is_valid() {
			return Err(StoreError::Capacity);
		}
		let transaction = self.0.transaction()?;
		transaction.execute(
			"INSERT INTO accounts(account,name,display,avatar,discriminator,touched) VALUES(?1,?2,?3,?4,?5,
             MAX(unixepoch('subsec')*1000,(SELECT IFNULL(MAX(touched),0)+1 FROM accounts)))
             ON CONFLICT(account) DO UPDATE SET name=excluded.name,display=excluded.display,avatar=excluded.avatar,discriminator=excluded.discriminator,touched=excluded.touched",
			params![
				account.id.to_string(),
				account.name,
				account.display,
				account.avatar,
				account.discriminator
			],
		)?;
		transaction.commit()?;
		// Keep the newest valid rows and drop everything else, damaged rows included, so a row
		// that cannot be offered never costs a real account its place.
		let (keep, damaged) = self.ordered_accounts()?;
		let keep: std::collections::BTreeSet<Id> = keep.into_iter().map(|a| a.id).collect();
		let transaction = self.0.transaction()?;
		let mut pruned = Vec::new();
		{
			let mut query = transaction.prepare("SELECT account FROM accounts")?;
			let mut rows = query.query([])?;
			while let Some(row) = rows.next()? {
				let stored: String = row.get(0)?;
				match stored.parse::<Id>() {
					Ok(id) if keep.contains(&id) => {}
					Ok(id) => pruned.push(id),
					Err(_) => {}
				}
			}
		}
		for id in pruned.iter().map(Id::to_string).chain(damaged) {
			transaction.execute("DELETE FROM accounts WHERE account=?1", [id])?;
		}
		transaction.commit()?;
		Ok(pruned)
	}
	pub fn forget_account(&mut self, account: Id) -> Result<()> {
		let transaction = self.0.transaction()?;
		for table in [
			"messages",
			"channels",
			"history_starts",
			"drafts",
			"gif_favorites",
			"channel_preferences",
			"account_presence",
			"startup_snapshots",
			"accounts",
		] {
			transaction.execute(
				&format!("DELETE FROM {table} WHERE account=?1"),
				[account.to_string()],
			)?;
		}
		transaction.commit()?;
		self.0
			.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA incremental_vacuum(64);")?;
		Ok(())
	}
}
#[cfg(test)]
mod tests {
	#[test]
	fn custom_font_migration_preserves_saved_data_and_accepts_cjk_sizes() {
		let connection = rusqlite::Connection::open_in_memory().unwrap();
		connection.execute_batch("PRAGMA user_version=26;
            CREATE TABLE custom_font(
                singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                name TEXT NOT NULL CHECK(typeof(name)='text' AND length(CAST(name AS BLOB)) BETWEEN 1 AND 128),
                data BLOB NOT NULL CHECK(typeof(data)='blob' AND length(data) BETWEEN 1 AND 8388608));
            INSERT INTO custom_font VALUES(1,'Saved',X'010203');").unwrap();
		let store = super::LocalStore::initialize(connection).unwrap();
		assert_eq!(
			store.custom_font().unwrap(),
			Some(("Saved".into(), vec![1, 2, 3]))
		);
		let bytes = vec![0; 20 * 1024 * 1024];
		store.save_custom_font(Some(("CJK", &bytes))).unwrap();
		assert_eq!(store.custom_font().unwrap().unwrap().1, bytes);
		assert_eq!(
			store.save_custom_font(Some(("Oversized", &vec![0; 32 * 1024 * 1024 + 1]))),
			Err(super::StoreError::Capacity)
		);
		assert_eq!(store.custom_font().unwrap().unwrap().0, "CJK");
	}

	#[test]
	fn data_directory_override_is_absolute_and_never_falls_back() {
		let default = std::env::temp_dir();
		assert!(default.is_absolute());
		assert_eq!(
			resolve_data_dir(None, Some(default.clone())),
			Ok(default.clone())
		);
		let configured = default.join("serein-development");
		assert_eq!(
			resolve_data_dir(Some(configured.clone().into_os_string()), None),
			Ok(configured)
		);
		assert_eq!(
			resolve_data_dir(Some(OsString::new()), Some(default.clone())),
			Err(StoreError::Unavailable)
		);
		assert_eq!(
			resolve_data_dir(Some(OsString::from("relative")), Some(default)),
			Err(StoreError::Unavailable)
		);
	}

	#[cfg(feature = "development-data")]
	#[cfg(unix)]
	#[test]
	fn existing_data_directory_permissions_are_preserved() {
		use std::os::unix::fs::PermissionsExt;
		let root = std::env::temp_dir().join(format!(
			"serein-existing-permissions-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		std::fs::create_dir(&root).unwrap();
		std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
		create_data_dir(&root).unwrap();
		assert_eq!(
			std::fs::metadata(&root).unwrap().permissions().mode() & 0o777,
			0o755
		);
		std::fs::remove_dir(root).unwrap();
	}

	#[cfg(unix)]
	#[test]
	fn database_files_are_created_owner_only_and_tightened() {
		use std::os::unix::fs::PermissionsExt;
		let root = std::env::temp_dir().join(format!(
			"serein-db-permissions-{}-{}",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		std::fs::create_dir(&root).unwrap();
		let file = root.join("client.sqlite3");
		super::restrict_database_file(&file).unwrap();
		assert_eq!(
			std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
			0o600
		);
		std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
		super::restrict_database_file(&file).unwrap();
		assert_eq!(
			std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
			0o600
		);
		// A path that cannot be prepared (missing parent) surfaces the failure
		// instead of being silently skipped.
		assert!(
			super::restrict_database_file(&root.join("missing").join("client.sqlite3")).is_err()
		);
		// A dangling symlink exercises the set_permissions failure path:
		// creation reports AlreadyExists, then chmod follows the link to a
		// missing target and fails, which must surface rather than be ignored.
		let dangling = root.join("dangling.sqlite3");
		std::os::unix::fs::symlink("missing-target", &dangling).unwrap();
		assert!(super::restrict_database_file(&dangling).is_err());
		std::fs::remove_file(&dangling).unwrap();
		std::fs::remove_file(&file).unwrap();
		std::fs::remove_dir(root).unwrap();
	}

	#[cfg(not(feature = "development-data"))]
	#[test]
	fn changed_rows_preserve_retained_data_and_rollback_invalid_updates() {
		let mut store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		for (account, channel, id) in [(1, 2, 10), (1, 2, 20), (1, 2, 30), (9, 2, 10), (1, 9, 10)] {
			store.0.execute("INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported) VALUES(?1,?2,?3,'4','Synthetic','original',0,0)", params![account.to_string(), channel.to_string(), id.to_string()]).unwrap();
		}
		let original = store.load_channel(Id(1), Id(2)).unwrap();
		let mut edited = original[1].clone();
		edited.content = "edited".into();
		edited.edited = true;
		let mut added = original[0].clone();
		added.id = Id(40);
		let mut superseded = edited.clone();
		superseded.content = "superseded".into();
		let retained = [Id(10), Id(20), Id(40)];
		store
			.save_changes(
				Id(1),
				Id(2),
				&[superseded, edited.clone(), added.clone()],
				&retained,
				false,
			)
			.unwrap();
		let expected = vec![original[0].clone(), edited.clone(), added];
		assert!(store.load_channel(Id(1), Id(2)).unwrap() == expected);
		assert_eq!(
			store.load_channel(Id(9), Id(2)).unwrap()[0].content,
			"original"
		);
		assert_eq!(
			store.load_channel(Id(1), Id(9)).unwrap()[0].content,
			"original"
		);
		// Invalid author metadata is discovered after deletions begin: roll them back too.
		edited.author_roles = vec![Id(0)];
		assert_eq!(
			store.save_changes(
				Id(1),
				Id(2),
				std::slice::from_ref(&edited),
				&[Id(20)],
				false
			),
			Err(StoreError::Capacity)
		);
		assert!(store.load_channel(Id(1), Id(2)).unwrap() == expected);
		edited.author_roles.clear();
		assert_eq!(
			store.save_changes(
				Id(1),
				Id(2),
				std::slice::from_ref(&edited),
				&[Id(10)],
				false
			),
			Err(StoreError::Capacity)
		);
		edited.ephemeral = true;
		assert_eq!(
			store.save_changes(
				Id(1),
				Id(2),
				std::slice::from_ref(&edited),
				&retained,
				false
			),
			Err(StoreError::Capacity)
		);
		edited.ephemeral = false;
		// The changed batch fits by itself, but its retained neighbors exceed the window budget.
		edited.content = "x".repeat(MAX_WINDOW_BYTES - edited.bytes() + edited.content.capacity());
		assert_eq!(edited.bytes(), MAX_WINDOW_BYTES);
		assert_eq!(
			store.save_changes(
				Id(1),
				Id(2),
				std::slice::from_ref(&edited),
				&retained,
				false
			),
			Err(StoreError::Capacity)
		);
		assert!(store.load_channel(Id(1), Id(2)).unwrap() == expected);
		store.save_changes(Id(1), Id(2), &[], &[], false).unwrap();
		assert!(store.load_channel(Id(1), Id(2)).unwrap().is_empty());
	}

	#[test]
	fn channel_order_index_upgrades_existing_cache_and_preserves_unsigned_ids() {
		let store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		let ids = [9, 10, 99, 100, i64::MAX as u64 + 1, u64::MAX];
		for id in ids.into_iter().rev() {
			store.0.execute("INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported) VALUES('1','2',?1,'4','Synthetic','body',0,0)", [id.to_string()]).unwrap();
		}
		store
			.0
			.execute_batch("DROP INDEX messages_channel_order")
			.unwrap();
		let store = LocalStore::initialize(store.0).unwrap();
		for _ in 0..2 {
			assert_eq!(
				store
					.load_channel(Id(1), Id(2))
					.unwrap()
					.iter()
					.map(|m| m.id.0)
					.collect::<Vec<_>>(),
				ids
			);
			assert!(store.load_channel(Id(2), Id(2)).unwrap().is_empty());
		}
		let mut query = store.0.prepare("EXPLAIN QUERY PLAN SELECT id,content FROM messages WHERE account=?1 AND channel=?2 ORDER BY length(id),id LIMIT 500").unwrap();
		let plan = query
			.query_map(["1", "2"], |row| row.get::<_, String>(3))
			.unwrap()
			.collect::<rusqlite::Result<Vec<_>>>()
			.unwrap();
		assert!(
			plan.iter()
				.any(|step| step.contains("messages_channel_order")),
			"{plan:?}"
		);
		assert!(
			!plan.iter().any(|step| step.contains("TEMP B-TREE")),
			"{plan:?}"
		);
	}

	#[test]
	fn switcher_roster_orders_by_last_use_prunes_and_clears_with_the_account() {
		use super::{Id, LocalStore};
		let path =
			std::env::temp_dir().join(format!("serein-accounts-{}.sqlite", std::process::id()));
		let _ = std::fs::remove_file(&path);
		let mut store = LocalStore::open(&path).unwrap();
		let entry = |id: u64| model::SavedAccount {
			id: Id(id),
			name: format!("synthetic{id}"),
			display: Some(format!("Synthetic {id}")),
			avatar: None,
			discriminator: 0,
			has_token: false,
		};
		assert!(store.accounts().unwrap().is_empty());
		// One extra account beyond the bound: the least recently used entry is pruned.
		let mut pruned = Vec::new();
		for id in 1..=(model::MAX_SAVED_ACCOUNTS as u64 + 1) {
			pruned.extend(store.save_account(&entry(id)).unwrap());
		}
		assert_eq!(pruned, vec![Id(1)]);
		let accounts = store.accounts().unwrap();
		assert_eq!(accounts.len(), model::MAX_SAVED_ACCOUNTS);
		assert_eq!(accounts[0].id, Id(model::MAX_SAVED_ACCOUNTS as u64 + 1));
		assert!(!accounts.iter().any(|account| account.id == Id(1)));
		// Re-saving moves an account back to the front and updates its identity.
		let mut renamed = entry(2);
		renamed.display = Some("Renamed".into());
		assert!(store.save_account(&renamed).unwrap().is_empty());
		let accounts = store.accounts().unwrap();
		assert_eq!(accounts[0], renamed);
		// The token flag is owned by set_account_token: an identity refresh never claims one,
		// so the client cannot be tricked into skipping the write that backs the switcher.
		assert!(!store.accounts().unwrap()[0].has_token);
		store.set_account_token(Id(2), true).unwrap();
		assert!(
			store
				.accounts()
				.unwrap()
				.iter()
				.find(|account| account.id == Id(2))
				.unwrap()
				.has_token
		);
		let mut renamed_again = renamed.clone();
		renamed_again.display = Some("Renamed twice".into());
		assert!(store.save_account(&renamed_again).unwrap().is_empty());
		let refreshed = store.accounts().unwrap();
		let refreshed = refreshed
			.iter()
			.find(|account| account.id == Id(2))
			.unwrap();
		assert_eq!(refreshed.display.as_deref(), Some("Renamed twice"));
		assert!(refreshed.has_token);
		store.set_account_token(Id(2), false).unwrap();
		assert!(
			!store
				.accounts()
				.unwrap()
				.iter()
				.find(|account| account.id == Id(2))
				.unwrap()
				.has_token
		);
		store.set_account_token(Id(2), true).unwrap();
		// A row that could never be offered — written outside this client — neither occupies a
		// slot in the bounded roster nor survives the next write.
		store
			.0
			.execute(
				"INSERT INTO accounts(account,name,display,avatar,discriminator,touched,has_token)
                 VALUES('0','damaged',NULL,NULL,0,unixepoch('subsec')*1000+5000,0)",
				[],
			)
			.unwrap();
		let listed = store.accounts().unwrap();
		// The damaged row is newest, so an unfiltered LIMIT would have dropped a real account.
		assert_eq!(listed.len(), model::MAX_SAVED_ACCOUNTS);
		assert!(listed.iter().all(|account| account.id != Id(0)));
		for id in 2..=(model::MAX_SAVED_ACCOUNTS as u64 + 1) {
			assert!(listed.iter().any(|account| account.id == Id(id)), "{id}");
		}
		assert!(store.save_account(&entry(2)).unwrap().is_empty());
		let damaged: i64 = store
			.0
			.query_row(
				"SELECT COUNT(*) FROM accounts WHERE account='0'",
				[],
				|row| row.get(0),
			)
			.unwrap();
		assert_eq!(damaged, 0, "a damaged row is dropped, not counted");
		// Oversized identities never reach the table, and forgetting an account drops its row.
		let mut invalid = entry(3);
		invalid.name = "n".repeat(65);
		assert!(store.save_account(&invalid).is_err());
		store.forget_account(Id(2)).unwrap();
		let accounts = store.accounts().unwrap();
		assert!(!accounts.iter().any(|account| account.id == Id(2)));
		assert_eq!(accounts.len(), model::MAX_SAVED_ACCOUNTS - 1);
		drop(store);
		let _ = std::fs::remove_file(&path);
	}
	#[test]
	fn startup_snapshot_is_bounded_per_account_and_removed_with_history_and_logout() {
		use super::{Id, LocalStore, MAX_STARTUP_BYTES, StoreError};
		let path =
			std::env::temp_dir().join(format!("serein-startup-{}.sqlite", std::process::id()));
		let _ = std::fs::remove_file(&path);
		let mut store = LocalStore::open(&path).unwrap();
		store.save_startup(Id(1), b"one").unwrap();
		store.save_startup(Id(2), b"two").unwrap();
		store.save_startup(Id(1), b"newer").unwrap();
		assert_eq!(
			store.load_startup(Id(1)).unwrap().as_deref(),
			Some(&b"newer"[..])
		);
		assert_eq!(
			store.save_startup(Id(1), &vec![0; MAX_STARTUP_BYTES + 1]),
			Err(StoreError::Capacity)
		);
		assert_eq!(store.save_startup(Id(1), b""), Err(StoreError::Capacity));
		// A row written past the bound outside this client is never read back.
		store
			.0
			.execute_batch("DROP TABLE startup_snapshots; CREATE TABLE startup_snapshots(account TEXT PRIMARY KEY NOT NULL, data BLOB NOT NULL);")
			.unwrap();
		store
			.0
			.execute(
				"INSERT INTO startup_snapshots VALUES('3',zeroblob(?1))",
				[MAX_STARTUP_BYTES as i64 + 1],
			)
			.unwrap();
		assert_eq!(store.load_startup(Id(3)).unwrap(), None);
		store.save_startup(Id(1), b"one").unwrap();
		store.save_startup(Id(2), b"two").unwrap();
		// Explicit discard removes only that account's copy and tolerates a missing row.
		store.delete_startup(Id(1)).unwrap();
		assert_eq!(store.load_startup(Id(1)).unwrap(), None);
		assert_eq!(
			store.load_startup(Id(2)).unwrap().as_deref(),
			Some(&b"two"[..])
		);
		store.delete_startup(Id(1)).unwrap();
		store.save_startup(Id(1), b"one").unwrap();
		store.clear_history(Id(1)).unwrap();
		assert_eq!(store.load_startup(Id(1)).unwrap(), None);
		store.forget_account(Id(2)).unwrap();
		assert_eq!(store.load_startup(Id(2)).unwrap(), None);
		drop(store);
		let _ = std::fs::remove_file(&path);
	}
	#[test]
	fn roster_upgrade_keeps_existing_accounts_switchable_without_rewriting_their_entries() {
		use super::{Id, LocalStore};
		let path = std::env::temp_dir().join(format!(
			"serein-roster-upgrade-{}.sqlite",
			std::process::id()
		));
		let _ = std::fs::remove_file(&path);
		let mut store = LocalStore::open(&path).unwrap();
		store
			.save_account(&model::SavedAccount {
				id: Id(7),
				name: "synthetic".into(),
				display: None,
				avatar: None,
				discriminator: 0,
				has_token: false,
			})
			.unwrap();
		// Reopen as a build that predates the flag, then upgrade again.
		store
			.0
			.execute_batch("ALTER TABLE accounts DROP COLUMN has_token;")
			.unwrap();
		drop(store);
		let store = LocalStore::open(&path).unwrap();
		let accounts = store.accounts().unwrap();
		assert_eq!(accounts.len(), 1);
		assert!(accounts[0].has_token, "upgraded rows keep their entry");
		drop(store);
		let _ = std::fs::remove_file(&path);
	}

	#[test]
	fn hub_metadata_survives_upgrade_and_corruption_only_drops_the_preview() {
		let path = std::env::temp_dir().join(format!("serein-hub-{}.sqlite", std::process::id()));
		let _ = std::fs::remove_file(&path);
		let store = LocalStore::open(&path).unwrap();
		store.0.execute_batch("ALTER TABLE messages DROP COLUMN hub_event; INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported,message_kind) VALUES('1','2','100','4','Synthetic','',0,1,69);").unwrap();
		drop(store);
		let mut store = LocalStore::open(&path).unwrap();
		let mut rows = store.load_channel(Id(1), Id(2)).unwrap();
		assert!(rows[0].extra_content.hub.is_none());
		rows[0].extra_content.hub = Some(Box::new(model::HubEvent::Winner(
			Id(4),
			model::Score::Days(4),
		)));
		store.save_channel(Id(1), Id(2), &rows, false).unwrap();
		drop(store);
		let store = LocalStore::open(&path).unwrap();
		assert_eq!(
			store.load_channel(Id(1), Id(2)).unwrap()[0].extra_content,
			rows[0].extra_content
		);
		store
			.0
			.execute("UPDATE messages SET hub_event='{}'", [])
			.unwrap();
		assert!(
			store.load_channel(Id(1), Id(2)).unwrap()[0]
				.extra_content
				.hub
				.is_none()
		);
		drop(store);
		let _ = std::fs::remove_file(path);
	}

	#[test]
	fn forwarded_snapshot_survives_cache_reopen_and_upgrade() {
		let path =
			std::env::temp_dir().join(format!("serein-forwarded-{}.sqlite", std::process::id()));
		let _ = std::fs::remove_file(&path);
		let store = LocalStore::open(&path).unwrap();
		store.0.execute("INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported) VALUES('1','2','100','4','Synthetic','snapshot text',0,0)", []).unwrap();
		store
			.0
			.execute_batch("ALTER TABLE messages DROP COLUMN forwarded; PRAGMA user_version=15;")
			.unwrap();
		drop(store);
		let mut store = LocalStore::open(&path).unwrap();
		let mut messages = store.load_channel(Id(1), Id(2)).unwrap();
		assert!(!messages[0].forwarded);
		messages[0].forwarded = true;
		let origin = model::ForwardOrigin {
			guild: Some(Id(7)),
			channel: Id(8),
			message: Id(9),
		};
		messages[0].forward_origin = Some(origin);
		store.save_channel(Id(1), Id(2), &messages, false).unwrap();
		drop(store);
		let store = LocalStore::open(&path).unwrap();
		let restored = store.load_channel(Id(1), Id(2)).unwrap();
		assert!(restored[0].forwarded);
		assert_eq!(restored[0].forward_origin, Some(origin));
		assert_eq!(restored[0].content, "snapshot text");
		// An origin on an ordinary row, naming no message, of the wrong type or past its
		// bound is dropped; the row still loads, so a fresh page can still be saved over it.
		store
			.0
			.execute_batch("PRAGMA ignore_check_constraints=ON;")
			.unwrap();
		for corrupt in [
			"UPDATE messages SET forwarded=0",
			r#"UPDATE messages SET forward_origin='{"guild":null,"channel":"8","message":"0"}'"#,
			"UPDATE messages SET forward_origin=X'7B7D'",
			&format!(
				r#"UPDATE messages SET forward_origin='{{"guild":"7","channel":"8","message":"9"}}{}'"#,
				" ".repeat(100)
			),
		] {
			store
				.0
				.execute_batch(&format!("SAVEPOINT corrupt; {corrupt};"))
				.unwrap();
			let loaded = store.load_channel(Id(1), Id(2)).unwrap();
			assert!(loaded[0].forward_origin.is_none(), "{corrupt}");
			assert_eq!(loaded[0].content, "snapshot text");
			store
				.0
				.execute_batch("ROLLBACK TO corrupt; RELEASE corrupt;")
				.unwrap();
		}
		store
			.0
			.execute_batch("PRAGMA ignore_check_constraints=OFF;")
			.unwrap();
		assert!(
			store
				.0
				.execute(
					&format!("UPDATE messages SET forward_origin='{}'", "x".repeat(129)),
					[]
				)
				.is_err()
		);
		assert!(
			store
				.0
				.execute("UPDATE messages SET forwarded=2", [])
				.is_err()
		);
		drop(store);
		std::fs::remove_file(path).unwrap();
	}
	#[test]
	fn webhook_author_survives_cache_and_legacy_migration() {
		let mut store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		store.0.execute("INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported) VALUES('1','2','100','3','Synthetic webhook','body',0,0)", []).unwrap();
		let mut message = store.load_channel(Id(1), Id(2)).unwrap().remove(0);
		message.author.webhook = true;
		store.save_channel(Id(1), Id(2), &[message], false).unwrap();
		assert!(store.load_channel(Id(1), Id(2)).unwrap()[0].author.webhook);
		store
			.0
			.execute_batch("ALTER TABLE messages DROP COLUMN webhook; PRAGMA user_version=12;")
			.unwrap();
		let store = LocalStore::initialize(store.0).unwrap();
		assert!(!store.load_channel(Id(1), Id(2)).unwrap()[0].author.webhook);
		assert!(
			store
				.0
				.execute("UPDATE messages SET webhook=2", [])
				.is_err()
		);
		store
			.0
			.execute_batch("PRAGMA ignore_check_constraints=ON; UPDATE messages SET webhook=2;")
			.unwrap();
		assert!(matches!(
			store.load_channel(Id(1), Id(2)),
			Err(StoreError::Incompatible)
		));
	}
	#[test]
	fn account_kinds_survive_cache_and_migrate_legacy_without_guessing() {
		let mut store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		store.0.execute("INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported) VALUES('1','2','100','3','Synthetic','body',0,0)", []).unwrap();
		let mut message = store.load_channel(Id(1), Id(2)).unwrap().remove(0);
		for kind in [
			model::AccountKind::Human,
			model::AccountKind::Bot,
			model::AccountKind::App,
			model::AccountKind::VerifiedBot,
		] {
			message.author.kind = kind;
			store
				.save_channel(Id(1), Id(2), &[message.clone()], false)
				.unwrap();
			assert_eq!(
				store.load_channel(Id(1), Id(2)).unwrap()[0].author.kind,
				kind
			);
		}
		message.author.kind = model::AccountKind::Human;
		store
			.save_channel(Id(1), Id(2), &[message.clone()], false)
			.unwrap();
		store
			.0
			.execute_batch("ALTER TABLE messages DROP COLUMN account_kind; ALTER TABLE messages DROP COLUMN verified_bot; PRAGMA user_version=13;")
			.unwrap();
		let store = LocalStore::initialize(store.0).unwrap();
		assert_eq!(
			store.load_channel(Id(1), Id(2)).unwrap()[0].author.kind,
			model::AccountKind::Human
		);
		assert!(
			store
				.0
				.execute("UPDATE messages SET account_kind=3", [])
				.is_err()
		);
		assert!(
			store
				.0
				.execute("UPDATE messages SET verified_bot=2", [])
				.is_err()
		);
		store
			.0
			.execute("UPDATE messages SET verified_bot=1", [])
			.unwrap();
		assert!(matches!(
			store.load_channel(Id(1), Id(2)),
			Err(StoreError::Incompatible)
		));
		store
			.0
			.execute("UPDATE messages SET verified_bot=0", [])
			.unwrap();
		store
			.0
			.execute_batch(
				"PRAGMA ignore_check_constraints=ON; UPDATE messages SET account_kind=3;",
			)
			.unwrap();
		assert!(matches!(
			store.load_channel(Id(1), Id(2)),
			Err(StoreError::Incompatible)
		));
	}
	#[test]
	fn emoticon_conversion_defaults_off_and_persists_across_reopens() {
		let legacy: AppPreferences = serde_json::from_str("{}").unwrap();
		assert!(!legacy.convert_emoticons);
		let root = std::env::temp_dir().join(format!("serein-emoticons-{}", std::process::id()));
		std::fs::create_dir(&root).unwrap();
		let path = root.join("preferences.sqlite3");
		for enabled in [true, false] {
			{
				let store = LocalStore::open(&path).unwrap();
				let mut preferences = store.app_preferences().unwrap();
				assert_eq!(preferences.convert_emoticons, !enabled);
				preferences.convert_emoticons = enabled;
				store.save_app_preferences(&preferences).unwrap();
			}
			let store = LocalStore::open(&path).unwrap();
			assert_eq!(store.app_preferences().unwrap().convert_emoticons, enabled);
		}
		std::fs::remove_dir_all(root).unwrap();
	}

	#[test]
	fn app_preferences_round_trip_and_reject_invalid_replacement() {
		let store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		assert_eq!(store.app_preferences().unwrap(), AppPreferences::default());
		let legacy: AppPreferences =
			serde_json::from_str(r#"{"voice_noise_suppression":true}"#).unwrap();
		assert!(legacy.voice_processing.is_none());
		assert!(legacy.voice_noise_suppression);
		assert!(
			legacy.show_server_list,
			"older preferences keep the server list"
		);
		// A shortcut added later takes its default only if the saved profile left it free.
		let toggle = model::Keybinds::default().toggle_server_list;
		let saved = |previous: &model::KeyChord| {
			let json = format!(
				r#"{{"keybinds":{{"previous_channel":{{"key":"{}","modifiers":{}}}}}}}"#,
				previous.key, previous.modifiers
			);
			serde_json::from_str::<AppPreferences>(&json)
				.unwrap()
				.keybinds
		};
		let free = saved(&model::Keybinds::default().previous_channel);
		assert_eq!(free.toggle_server_list, toggle);
		let taken = saved(&toggle);
		assert_eq!(taken.previous_channel, toggle, "the saved choice is kept");
		assert!(taken.toggle_server_list.key.is_empty() && taken.toggle_server_list.modifiers == 0);
		assert!(taken.is_valid());
		assert_eq!(legacy.text_sizes, model::TextSizes::default());
		assert!(!legacy.hide_blocked_messages && !legacy.hide_ignored_messages);
		// Preferences saved before the chat switch existed keep server tags in messages.
		assert!(!legacy.hide_chat_server_tags);
		assert_eq!(legacy.spoiler_media_style, model::SpoilerMediaStyle::Blur);
		assert!(!legacy.setup_done);
		// Older preferences leave every plugin's entries where the plugin placed them.
		assert!(legacy.grouped_plugins.is_empty() && !legacy.plugin_bar_left);
		// Existing serialized bindings omit the newly optional diagnostics shortcut.
		let mut old_bindings = serde_json::to_value(model::Keybinds::default()).unwrap();
		old_bindings
			.as_object_mut()
			.unwrap()
			.remove("copy_issue_diagnostics");
		// Files written before custom bindings existed have no `custom` key at all.
		old_bindings.as_object_mut().unwrap().remove("custom");
		let restored: model::Keybinds = serde_json::from_value(old_bindings).unwrap();
		assert!(restored.is_valid());
		assert!(restored.custom.is_empty());
		assert_eq!(restored.copy_issue_diagnostics, model::KeyChord::new("", 0));
		assert_eq!(
			restored.send_message,
			model::Keybinds::default().send_message
		);
		// An action this build no longer has drops only its own row.
		let lenient: model::Keybinds = serde_json::from_value(serde_json::json!({
			"custom": [
				{"action": "push_to_talk", "chord": {"key": "Y", "modifiers": 0}},
				{"action": "removed_action", "chord": {"key": "Q", "modifiers": 0}},
				{"action": "bold", "chord": {"key": "G", "modifiers": 0}},
			]
		}))
		.unwrap();
		assert_eq!(
			lenient.custom,
			vec![
				model::CustomBinding {
					action: model::KeybindAction::PushToTalk,
					chord: model::KeyChord::new("Y", 0),
				},
				model::CustomBinding {
					action: model::KeybindAction::Bold,
					chord: model::KeyChord::new("G", 0),
				},
			]
		);
		// The saved file keeps the full action and chord of every extra binding.
		let saved = AppPreferences {
			keybinds: model::Keybinds {
				custom: vec![model::CustomBinding {
					action: model::KeybindAction::ToggleDeafen,
					chord: model::KeyChord::new("F9", 0),
				}],
				..Default::default()
			},
			..Default::default()
		};
		store.save_app_preferences(&saved).unwrap();
		assert_eq!(
			store.app_preferences().unwrap().keybinds.custom,
			saved.keybinds.custom
		);
		let mut value = AppPreferences {
			language: Some("cs".into()),
			notifications_enabled: true,
			hide_title_bar: true,
			primary_color: Some([80, 120, 220]),
			transparency_blur: true,
			transparency: 30,
			blur: 60,
			notification_options: model::notification_preferences::Device {
				current_channel: true,
				disable_sounds: true,
				unread_badge: false,
				..Default::default()
			},
			hide_blocked_messages: true,
			hide_ignored_messages: true,
			spoiler_media_style: model::SpoilerMediaStyle::Button,
			voice_noise_suppression: true,
			voice_processing: Some(model::voice_settings::VoiceProcessing::from_legacy(true)),
			voice_muted: true,
			voice_deafened: true,
			voice_input: Some("synthetic microphone".into()),
			screen_share_border_safe: true,
			screen_share_amd_single_pass: true,
			screen_share_amd_border_safe: true,
			output_percent: 75,
			gpu_preference: model::GpuPreference::PowerSaving,
			graphics_api: model::GraphicsApi::OpenGl,
			text_sizes: model::TextSizes {
				chat: 120,
				channels: 90,
				members: 110,
			},
			steady_refresh_rate: true,
			steady_refresh_prompted: true,
			dm_call_heights: [260, 540],
			split_chat_widths: [480, 0],
			grouped_plugins: vec!["synthetic-words".into()],
			plugin_bar_left: true,
			..Default::default()
		};
		store.save_app_preferences(&value).unwrap();
		assert_eq!(store.app_preferences().unwrap(), value);
		value.grouped_plugins = (0..65).map(|index| format!("plugin-{index}")).collect();
		assert!(store.save_app_preferences(&value).is_err());
		value.grouped_plugins = vec![String::new()];
		assert!(store.save_app_preferences(&value).is_err());
		value.grouped_plugins = vec!["synthetic-words".into()];
		value.text_sizes.chat = 126;
		assert!(store.save_app_preferences(&value).is_err());
		assert_eq!(store.app_preferences().unwrap().text_sizes.chat, 120);
		value.text_sizes.chat = 120;
		value
			.voice_processing
			.as_mut()
			.unwrap()
			.custom
			.sensitivity_db = Some(-81);
		assert!(store.save_app_preferences(&value).is_err());
		value
			.voice_processing
			.as_mut()
			.unwrap()
			.custom
			.sensitivity_db = None;
		value
			.voice_processing
			.as_mut()
			.unwrap()
			.custom
			.suppression_level = 4;
		assert!(store.save_app_preferences(&value).is_err());
		value
			.voice_processing
			.as_mut()
			.unwrap()
			.custom
			.suppression_level = 0;
		value.transparency = 101;
		assert!(store.save_app_preferences(&value).is_err());
		value.transparency = 30;
		value.input_percent = 201;
		assert!(store.save_app_preferences(&value).is_err());
		assert_eq!(store.app_preferences().unwrap().input_percent, 100);
		value.input_percent = 100;
		value.voice_input = Some("x".repeat(1025));
		assert!(store.save_app_preferences(&value).is_err());
		assert_eq!(
			store.app_preferences().unwrap().voice_input.as_deref(),
			Some("synthetic microphone")
		);
		assert_eq!(
			store.app_preferences().unwrap().gpu_preference,
			model::GpuPreference::PowerSaving
		);
		// Older rows show no cosmetics (they are opt-in) and keep the historical budgets.
		let legacy: AppPreferences = serde_json::from_str("{}").unwrap();
		assert_eq!(legacy.graphics_api, model::GraphicsApi::Automatic);
		assert_eq!(legacy.cosmetics, model::CosmeticPreferences::default());
		assert_eq!(legacy.image_cache, model::CachePreferences::default());
		assert_eq!(legacy.time_format, model::TimeFormat::Auto);
		assert!(
			legacy.auto_idle,
			"older preferences enable Go idle when away"
		);
		assert!(
			legacy.confirm_call_switch,
			"older preferences keep confirming call switches"
		);
		assert!(
			legacy.hide_nitro_emojis,
			"unset preferences keep Nitro-only emoji suggestions off by default"
		);
		let explicit_suggest: AppPreferences =
			serde_json::from_str(r#"{"hide_nitro_emojis":false}"#).unwrap();
		assert!(
			!explicit_suggest.hide_nitro_emojis,
			"an explicitly saved preference keeps Nitro-only emoji suggestions enabled"
		);
		for (key, format) in [
			("12-hour", model::TimeFormat::TwelveHour),
			("24-hour", model::TimeFormat::TwentyFourHour),
			("36-hour", model::TimeFormat::Auto),
		] {
			let saved: AppPreferences =
				serde_json::from_str(&format!(r#"{{"time_format":"{key}"}}"#)).unwrap();
			assert_eq!(saved.time_format, format);
		}
		let partial: AppPreferences = serde_json::from_str(
			r#"{"cosmetics":{"nameplates":true},"image_cache":{"media_mib":512}}"#,
		)
		.unwrap();
		assert!(partial.cosmetics.nameplates && !partial.cosmetics.decorations);
		assert_eq!(partial.image_cache.artwork_mib, 128);
		let mut cache = AppPreferences {
			cosmetics: model::CosmeticPreferences::SHOWN,
			..Default::default()
		};
		cache.image_cache.media_mib = 2048;
		store.save_app_preferences(&cache).unwrap();
		assert_eq!(store.app_preferences().unwrap(), cache);
		cache.image_cache.media_mib = 3000;
		assert!(store.save_app_preferences(&cache).is_err());
		assert_eq!(store.app_preferences().unwrap().image_cache.media_mib, 2048);
		value.voice_input = None;
		value.language = Some("../cs".into());
		assert!(store.save_app_preferences(&value).is_err());

		{
			let store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
			store
				.0
				.execute(
					"INSERT INTO app_preferences VALUES(1,?1)",
					[
						r#"{"gpu_preference":"quantum-gpu","graphics_api":"future-api","steady_refresh_rate":true}"#,
					],
				)
				.unwrap();
			assert_eq!(
				store.app_preferences().unwrap().gpu_preference,
				model::GpuPreference::Automatic
			);
			let saved = store.app_preferences().unwrap();
			assert_eq!(saved.graphics_api, model::GraphicsApi::Automatic);
			assert!(saved.steady_refresh_rate);
		}
	}
	#[test]
	fn ordinary_settings_survive_missing_or_incompatible_va_storage() {
		let store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		let mut prefs = AppPreferences {
			language: Some("es".into()),
			confirm_call_switch: false,
			..Default::default()
		};
		store.save_app_preferences(&prefs).unwrap();
		assert!(!store.0.table_exists(None, "va_scaling").unwrap());
		store
			.0
			.execute_batch("CREATE TABLE va_scaling(unrelated TEXT)")
			.unwrap();
		let store = LocalStore::initialize(store.0).unwrap();
		assert_eq!(store.app_preferences().unwrap(), prefs);
		prefs.confirm_call_switch = true;
		store.save_app_preferences(&prefs).unwrap();
		assert_eq!(store.app_preferences().unwrap(), prefs);
	}

	#[test]
	fn failed_va_change_does_not_undo_other_edits() {
		let store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		let mut prefs = AppPreferences {
			screen_share_amd_border_safe: true,
			confirm_call_switch: false,
			..Default::default()
		};
		store.save_app_preferences(&prefs).unwrap();
		store
			.0
			.execute_batch(
				"CREATE TRIGGER reject_va BEFORE INSERT ON va_scaling
			 BEGIN SELECT RAISE(ABORT,'unavailable'); END;",
			)
			.unwrap();
		prefs.language = Some("es".into());
		store.save_app_preferences(&prefs).unwrap();
		prefs.confirm_call_switch = true;
		prefs.screen_share_amd_single_pass = true;
		assert!(store.save_app_preferences(&prefs).is_err());
		prefs.screen_share_amd_single_pass = false;
		assert_eq!(store.app_preferences().unwrap(), prefs);
	}

	#[test]
	fn va_scaling_does_not_crowd_out_existing_preferences() {
		let store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		let mut prefs = AppPreferences {
			confirm_call_switch: false,
			grouped_plugins: vec!["p".repeat(128); 64],
			save_folder: Some(String::new()),
			..Default::default()
		};
		let remaining = MAX_APP_PREFERENCES_BYTES - serde_json::to_vec(&prefs).unwrap().len();
		prefs.expanded_folders = vec![u64::MAX; remaining / 21];
		let padding = MAX_APP_PREFERENCES_BYTES - serde_json::to_vec(&prefs).unwrap().len();
		prefs.save_folder = Some("x".repeat(padding));
		let json = serde_json::to_string(&prefs).unwrap();
		assert_eq!(json.len(), MAX_APP_PREFERENCES_BYTES);
		store
			.0
			.execute("INSERT INTO app_preferences VALUES(1,?1)", [json])
			.unwrap();
		assert_eq!(store.app_preferences().unwrap(), prefs);
		prefs.screen_share_amd_border_safe = true;
		store.save_app_preferences(&prefs).unwrap();
		assert_eq!(store.app_preferences().unwrap(), prefs);
		prefs.confirm_call_switch = true;
		prefs.screen_share_amd_single_pass = true;
		prefs.screen_share_border_safe = true;
		store.save_app_preferences(&prefs).unwrap();
		assert_eq!(store.app_preferences().unwrap(), prefs);
	}

	#[test]
	fn va_scaling_migrates_inline_overrides_and_can_clear_them() {
		let store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		store
			.0
			.execute(
				"INSERT INTO app_preferences VALUES(1,?1)",
				[r#"{"screen_share_amd_single_pass":true}"#],
			)
			.unwrap();
		let mut prefs = store.app_preferences().unwrap();
		assert!(prefs.screen_share_amd_single_pass);
		store
			.0
			.execute_batch(
				"CREATE TABLE va_scaling(singleton INTEGER PRIMARY KEY, force_non_amd INTEGER,
				 amd_single_pass INTEGER, amd_border_safe INTEGER);
				 CREATE TRIGGER reject_migration BEFORE INSERT ON va_scaling
				 BEGIN SELECT RAISE(ABORT,'unavailable'); END;",
			)
			.unwrap();
		prefs.language = Some("es".into());
		prefs.screen_share_border_safe = true;
		assert!(store.save_app_preferences(&prefs).is_err());
		let store = LocalStore::initialize(store.0).unwrap();
		prefs.screen_share_border_safe = false;
		assert_eq!(store.app_preferences().unwrap(), prefs);
		store
			.0
			.execute_batch("DROP TRIGGER reject_migration")
			.unwrap();
		store.save_app_preferences(&prefs).unwrap();
		assert_eq!(store.app_preferences().unwrap(), prefs);
		store
			.0
			.execute_batch(
				"CREATE TRIGGER reject_preferences BEFORE UPDATE ON app_preferences
				 BEGIN SELECT RAISE(ABORT,'unavailable'); END;",
			)
			.unwrap();
		assert!(
			store
				.save_app_preferences(&AppPreferences::default())
				.is_err()
		);
		assert_eq!(store.app_preferences().unwrap(), prefs);
		store
			.0
			.execute_batch("DROP TRIGGER reject_preferences")
			.unwrap();
		store
			.save_app_preferences(&AppPreferences::default())
			.unwrap();
		assert_eq!(store.app_preferences().unwrap(), AppPreferences::default());
	}

	#[test]
	fn preferences_validity_matches_the_serialized_row_cap() {
		// Every capped list at its maximum, plus rules at the editor's
		// budget: valid field by field, but the row serializes past the
		// persisted cap, so this state must not pass as saveable.
		let crowded = AppPreferences {
			grouped_plugins: (0..64).map(|_| "p".repeat(128)).collect(),
			user_volumes: (0..64).map(|_| (u64::MAX, 200)).collect(),
			muted_users: (0..64).map(|_| u64::MAX).collect(),
			text_replace_rules: (0..32)
				.map(|_| model::TextReplaceRule::new("a".repeat(64), String::new()))
				.collect(),
			..AppPreferences::default()
		};
		assert!(serde_json::to_string(&crowded).unwrap().len() > MAX_APP_PREFERENCES_BYTES);
		assert!(!crowded.is_valid());
		let store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		assert!(store.save_app_preferences(&crowded).is_err());
		assert!(crowded.fields_valid());
		// A stored row near the cap still loads after newer fields default in
		// and push its re-serialized form past the cap; only writes are capped.
		let mut scenario = None;
		for folders in 0..=256u64 {
			let prefs = AppPreferences {
				expanded_folders: vec![u64::MAX; folders as usize],
				grouped_plugins: (0..64).map(|_| "p".repeat(128)).collect(),
				user_volumes: (0..64).map(|_| (u64::MAX, 200)).collect(),
				muted_users: (0..64).map(|_| u64::MAX).collect(),
				text_replace_rules: vec![model::TextReplaceRule::new("a".into(), String::new())],
				..AppPreferences::default()
			};
			let mut value = serde_json::to_value(&prefs).unwrap();
			for field in [
				"send_time_timestamps",
				"text_replace_rules",
				"text_replace_on_edits",
				"unindent_code_blocks",
				"username_display",
				"show_device_indicator",
				"reduce_motion",
				"dm_call_heights",
				"split_chat_widths",
			] {
				value.as_object_mut().unwrap().remove(field);
			}
			let stored = serde_json::to_string(&value).unwrap();
			let loaded: AppPreferences = serde_json::from_str(&stored).unwrap();
			if stored.len() <= MAX_APP_PREFERENCES_BYTES
				&& serde_json::to_string(&loaded).unwrap().len() > MAX_APP_PREFERENCES_BYTES
			{
				scenario = Some((stored, loaded));
				break;
			}
		}
		let (stored, loaded) = scenario.expect("a near-cap stored row");
		assert!(loaded.fields_valid() && !loaded.is_valid());
		store
			.0
			.execute(
				"INSERT INTO app_preferences VALUES(1,?1) ON CONFLICT(singleton) DO UPDATE SET value=excluded.value",
				[stored],
			)
			.unwrap();
		assert_eq!(store.app_preferences().unwrap(), loaded);
		// The default row and a maximal-rules row on their own still save.
		assert!(AppPreferences::default().is_valid());
		let with_rules = AppPreferences {
			text_replace_rules: crowded.text_replace_rules.clone(),
			..AppPreferences::default()
		};
		assert!(with_rules.is_valid());
		store.save_app_preferences(&with_rules).unwrap();
		assert_eq!(store.app_preferences().unwrap(), with_rules);
	}
	use super::*;
	#[test]
	fn reply_deletion_schema_migrates_reopens_and_rejects_invalid_markers() {
		let root = std::env::temp_dir().join(format!(
			"serein-synthetic-reply-schema-{}",
			std::process::id()
		));
		std::fs::create_dir_all(&root).unwrap();
		let path = root.join("test.sqlite3");
		let mut store = LocalStore::open(&path).unwrap();
		store.save_draft(Id(1), Id(2), "preserved draft").unwrap();
		let prefs = ReadingPreferences {
			zoom_percent: 125,
			..Default::default()
		};
		store.save_reading_preferences(prefs).unwrap();
		store.0.execute("INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported,message_kind,extra_content,reply) VALUES('1','2','100','4','Synthetic','reply body',0,0,19,31,'50')", []).unwrap();
		store
			.0
			.execute_batch("ALTER TABLE messages DROP COLUMN reply_deleted; PRAGMA user_version=9;")
			.unwrap();
		drop(store);
		let mut store = LocalStore::open(&path).unwrap();
		let mut messages = store.load_channel(Id(1), Id(2)).unwrap();
		assert!(!messages[0].reply_deleted);
		assert_eq!(messages[0].reply_to, Some(Id(50)));
		assert_eq!(messages[0].kind, 19);
		assert_eq!(messages[0].extra_content.bits(), 31);
		assert_eq!(store.reading_preferences().unwrap(), prefs);
		assert_eq!(store.load_drafts(Id(1)).unwrap()[&Id(2)], "preserved draft");
		messages[0].reply_deleted = true;
		store.save_channel(Id(1), Id(2), &messages, false).unwrap();
		for target in [None, Some(Id(0)), Some(Id(100)), Some(Id(101))] {
			messages[0].reply_to = target;
			assert_eq!(
				store.save_channel(Id(1), Id(2), &messages, false),
				Err(StoreError::Capacity)
			);
		}
		drop(store);
		let store = LocalStore::open(&path).unwrap();
		let messages = store.load_channel(Id(1), Id(2)).unwrap();
		assert!(messages[0].reply_deleted);
		assert_eq!(messages[0].reply_to, Some(Id(50)));
		assert_eq!(messages[0].content, "reply body");
		let version: u32 = store
			.0
			.pragma_query_value(None, "user_version", |row| row.get(0))
			.unwrap();
		assert_eq!(version, NATIVE_SCHEMA);
		for invalid in ["-1", "2", "1.5", "'bad'"] {
			assert!(
				store
					.0
					.execute(&format!("UPDATE messages SET reply_deleted={invalid}"), [])
					.is_err()
			);
		}
		// SQLite files remain untrusted even if constraints were deliberately disabled.
		store
			.0
			.execute_batch(
				"PRAGMA ignore_check_constraints=ON; UPDATE messages SET reply_deleted=2;",
			)
			.unwrap();
		assert!(matches!(
			store.load_channel(Id(1), Id(2)),
			Err(StoreError::Incompatible)
		));
		store
			.0
			.execute_batch("UPDATE messages SET reply_deleted=1,reply='100';")
			.unwrap();
		assert!(matches!(
			store.load_channel(Id(1), Id(2)),
			Err(StoreError::Incompatible)
		));
		drop(store);
		std::fs::remove_dir_all(root).unwrap();
	}
	#[test]
	fn divergent_schema_seven_and_eight_preserve_union_after_reopen() {
		let root = std::env::temp_dir().join(format!(
			"serein-synthetic-union-schema-{}",
			std::process::id()
		));
		std::fs::create_dir_all(&root).unwrap();
		let preferences = ReadingPreferences {
			zoom_percent: 125,
			sidebar_width: 300,
			show_members: false,
			show_members_dms: false,
			compact_messages: false,
			double_click_reaction_enabled: false,
			double_click_reaction: 0,
			animate_gifs: false,
			smooth_scrolling: true,
			scroll_speed_percent: 100,
			middle_click_autoscroll: ReadingPreferences::MIDDLE_CLICK_AUTOSCROLL_DEFAULT,
			show_avatars_in_compact: false,
			hide_media_links: true,
			confirm_external_links: true,
		};
		for (name, legacy, expected_kind, expected_markers, expected_preferences) in [
			(
				"system7",
				"ALTER TABLE messages DROP COLUMN extra_content; DROP TABLE reading_preferences; PRAGMA user_version=7;",
				7,
				0,
				ReadingPreferences::default(),
			),
			(
				"markers7",
				"ALTER TABLE messages DROP COLUMN message_kind; DROP TABLE reading_preferences; PRAGMA user_version=7;",
				255,
				31,
				ReadingPreferences::default(),
			),
			(
				"reading8",
				"ALTER TABLE messages DROP COLUMN message_kind; PRAGMA user_version=8;",
				255,
				31,
				preferences,
			),
		] {
			let path = root.join(format!("{name}.sqlite3"));
			let mut store = LocalStore::open(&path).unwrap();
			store.save_draft(Id(1), Id(2), "preserved draft").unwrap();
			store.save_appearance(Appearance::Dark).unwrap();
			store.save_reading_preferences(preferences).unwrap();
			store.0.execute("INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported,message_kind,extra_content) VALUES('1','2','3','4','Synthetic','preserved body',0,1,7,31)", []).unwrap();
			store.0.execute_batch(legacy).unwrap();
			drop(store);

			let mut store = LocalStore::open(&path).unwrap();
			let version: u32 = store
				.0
				.pragma_query_value(None, "user_version", |row| row.get(0))
				.unwrap();
			assert_eq!(version, NATIVE_SCHEMA);
			let mut messages = store.load_channel(Id(1), Id(2)).unwrap();
			assert_eq!(messages[0].kind, expected_kind);
			assert_eq!(messages[0].extra_content.bits(), expected_markers);
			assert_eq!(messages[0].content, "preserved body");
			assert_eq!(store.reading_preferences().unwrap(), expected_preferences);
			assert_eq!(store.appearance().unwrap(), Appearance::Dark);
			assert_eq!(store.load_drafts(Id(1)).unwrap()[&Id(2)], "preserved draft");
			messages[0].kind = 9;
			messages[0].extra_content = model::ExtraContent::from_bits(31).unwrap();
			store.save_channel(Id(1), Id(2), &messages, false).unwrap();
			store
				.save_reading_preferences(ReadingPreferences::default())
				.unwrap();
			drop(store);

			let store = LocalStore::open(&path).unwrap();
			let messages = store.load_channel(Id(1), Id(2)).unwrap();
			assert_eq!(messages[0].kind, 9);
			assert_eq!(messages[0].extra_content.bits(), 31);
			assert_eq!(store.load_drafts(Id(1)).unwrap()[&Id(2)], "preserved draft");
			assert_eq!(store.appearance().unwrap(), Appearance::Dark);
			assert_eq!(
				store.reading_preferences().unwrap(),
				ReadingPreferences::default()
			);
		}
		std::fs::remove_dir_all(root).unwrap();
	}

	#[test]
	fn union_migration_failure_rolls_back_columns_and_schema_version() {
		let root = std::env::temp_dir().join(format!(
			"serein-synthetic-union-rollback-{}",
			std::process::id()
		));
		std::fs::create_dir_all(&root).unwrap();
		let path = root.join("test.sqlite3");
		let store = LocalStore::open(&path).unwrap();
		store.0.execute_batch("ALTER TABLE messages DROP COLUMN extra_content; ALTER TABLE messages DROP COLUMN message_kind; PRAGMA user_version=7;").unwrap();
		store.0.execute("INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported) VALUES('1','2','3','4','Synthetic','preserved body',0,1)", []).unwrap();
		store.0.execute_batch("CREATE TRIGGER reject_kind_migration BEFORE UPDATE ON messages BEGIN SELECT RAISE(ABORT, 'synthetic failure'); END;").unwrap();
		drop(store);
		assert!(matches!(
			LocalStore::open(&path),
			Err(StoreError::Unavailable)
		));
		let connection = Connection::open(&path).unwrap();
		let version: u32 = connection
			.pragma_query_value(None, "user_version", |row| row.get(0))
			.unwrap();
		assert_eq!(version, 7);
		let columns: u32 = connection.query_row("SELECT count(*) FROM pragma_table_info('messages') WHERE name IN ('extra_content','message_kind')", [], |row| row.get(0)).unwrap();
		assert_eq!(columns, 0);
		connection
			.execute_batch("DROP TRIGGER reject_kind_migration;")
			.unwrap();
		let store = LocalStore::initialize(connection).unwrap();
		let messages = store.load_channel(Id(1), Id(2)).unwrap();
		assert_eq!(messages[0].content, "preserved body");
		assert_eq!(messages[0].kind, 255);
		assert_eq!(messages[0].extra_content.bits(), 0);
		drop(store);
		std::fs::remove_dir_all(root).unwrap();
	}

	#[test]
	fn message_cache_skips_writes_for_session_only_usernames() {
		let mut store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		store.0.execute("INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported) VALUES('1','2','3','4','Synthetic','original',0,0)", []).unwrap();
		let mut messages = store.load_channel(Id(1), Id(2)).unwrap();
		let author = messages[0].author.clone();
		messages[0].mentions.push(author.clone());
		messages[0].interaction = Some(Box::new(model::Interaction {
			user: author,
			command: "synthetic".into(),
		}));
		store.save_channel(Id(1), Id(2), &messages, false).unwrap();
		store.0.execute_batch("CREATE TRIGGER reject_message_write BEFORE INSERT ON messages BEGIN SELECT RAISE(ABORT, 'unexpected rewrite'); END;").unwrap();
		messages[0].author.username = Some("author".into());
		messages[0].mentions[0].username = Some("mention".into());
		messages[0].interaction.as_mut().unwrap().user.username = Some("invoker".into());
		store.save_channel(Id(1), Id(2), &messages, false).unwrap();
		messages[0].content = "edited".into();
		assert!(store.save_channel(Id(1), Id(2), &messages, false).is_err());
		store
			.0
			.execute_batch("DROP TRIGGER reject_message_write;")
			.unwrap();
		store.save_channel(Id(1), Id(2), &messages, false).unwrap();
		assert_eq!(
			store.load_channel(Id(1), Id(2)).unwrap()[0].content,
			"edited"
		);
	}

	#[test]
	fn message_kind_migration_round_trip_and_bounds() {
		let store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		store
			.0
			.execute_batch("ALTER TABLE messages DROP COLUMN message_kind; PRAGMA user_version=6;")
			.unwrap();
		store.0.execute("INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported) VALUES('1','2','3','4','Synthetic','',0,1),('1','2','4','4','Synthetic','body',0,0)", []).unwrap();
		let mut store = LocalStore::initialize(store.0).unwrap();
		let mut messages = store.load_channel(Id(1), Id(2)).unwrap();
		assert_eq!(messages[0].kind, 255);
		assert_eq!(messages[1].kind, 0);
		messages[0].kind = 7;
		store.save_channel(Id(1), Id(2), &messages, false).unwrap();
		let store = LocalStore::initialize(store.0).unwrap();
		assert_eq!(store.load_channel(Id(1), Id(2)).unwrap()[0].kind, 7);
		for value in ["-1", "256", "1.5", "'invalid'"] {
			assert!(
				store
					.0
					.execute(&format!("UPDATE messages SET message_kind={value}"), [])
					.is_err()
			);
		}
		// Column detection also handles another feature using this schema version.
		store
			.0
			.execute_batch("ALTER TABLE messages DROP COLUMN message_kind; PRAGMA user_version=7;")
			.unwrap();
		let store = LocalStore::initialize(store.0).unwrap();
		assert_eq!(store.load_channel(Id(1), Id(2)).unwrap()[0].kind, 255);
	}
	#[test]
	fn minimize_to_tray_is_bounded_opt_out_surviving_restart_and_logout() {
		let root = std::env::temp_dir().join(format!(
			"serein-synthetic-minimize-to-tray-{}",
			std::process::id()
		));
		std::fs::create_dir_all(&root).unwrap();
		let path = root.join("test.sqlite3");
		let store = LocalStore::open(&path).unwrap();
		assert!(store.minimize_to_tray().unwrap());
		store
			.0
			.execute_batch("DROP TABLE minimize_to_tray;")
			.unwrap();
		drop(store);
		let store = LocalStore::open(&path).unwrap();
		assert!(store.minimize_to_tray().unwrap());
		store.save_minimize_to_tray(false).unwrap();
		store.save_minimize_to_tray(false).unwrap();
		assert!(
			store
				.0
				.execute("INSERT INTO minimize_to_tray VALUES(2,0)", [])
				.is_err()
		);
		assert!(
			store
				.0
				.execute("UPDATE minimize_to_tray SET enabled=2", [])
				.is_err()
		);
		drop(store);
		let mut store = LocalStore::open(&path).unwrap();
		assert!(!store.minimize_to_tray().unwrap());
		store.forget_account(Id(1)).unwrap();
		assert!(!store.minimize_to_tray().unwrap());
		store.0.execute_batch("PRAGMA query_only=ON;").unwrap();
		assert_eq!(
			store.save_minimize_to_tray(true),
			Err(StoreError::Unavailable)
		);
		assert!(!store.minimize_to_tray().unwrap());
		store
			.0
			.execute_batch("PRAGMA query_only=OFF; PRAGMA ignore_check_constraints=ON;")
			.unwrap();
		for invalid in ["2", "-1", "0.5", "'invalid'", "x'01'"] {
			store
				.0
				.execute(
					&format!("UPDATE minimize_to_tray SET enabled={invalid}"),
					[],
				)
				.unwrap();
			assert_eq!(store.minimize_to_tray(), Err(StoreError::Incompatible));
		}
		store.save_minimize_to_tray(true).unwrap();
		let count: u32 = store
			.0
			.query_row("SELECT count(*) FROM minimize_to_tray", [], |row| {
				row.get(0)
			})
			.unwrap();
		assert_eq!(count, 0);
		drop(store);
		let store = LocalStore::open(&path).unwrap();
		assert!(store.minimize_to_tray().unwrap());
		store
			.0
			.execute_batch("DROP TABLE minimize_to_tray;")
			.unwrap();
		assert_eq!(store.minimize_to_tray(), Err(StoreError::Unavailable));
		drop(store);
		std::fs::remove_dir_all(root).unwrap();
	}

	#[test]
	fn game_activity_defaults_migrates_reopens_and_survives_logout() {
		let root = std::env::temp_dir().join(format!(
			"serein-synthetic-game-activity-{}",
			std::process::id()
		));
		std::fs::create_dir_all(&root).unwrap();
		let path = root.join("test.sqlite3");
		let mut store = LocalStore::open(&path).unwrap();
		assert!(!store.game_activity_enabled().unwrap());
		store.save_draft(Id(1), Id(2), "Synthetic draft").unwrap();
		store.0.execute_batch("DROP TABLE game_activity;").unwrap();
		drop(store);

		let store = LocalStore::open(&path).unwrap();
		assert!(!store.game_activity_enabled().unwrap());
		store.save_game_activity_enabled(true).unwrap();
		drop(store);
		let mut store = LocalStore::open(&path).unwrap();
		assert!(store.game_activity_enabled().unwrap());
		store.forget_account(Id(1)).unwrap();
		assert!(store.game_activity_enabled().unwrap());
		assert!(store.load_drafts(Id(1)).unwrap().is_empty());
		store.0.execute_batch("PRAGMA query_only=ON;").unwrap();
		assert_eq!(
			store.save_game_activity_enabled(false),
			Err(StoreError::Unavailable)
		);
		assert!(store.game_activity_enabled().unwrap());
		store.0.execute_batch("PRAGMA query_only=OFF;").unwrap();
		store.save_game_activity_enabled(false).unwrap();
		let count: u32 = store
			.0
			.query_row("SELECT count(*) FROM game_activity", [], |row| row.get(0))
			.unwrap();
		assert_eq!(count, 0);
		drop(store);
		let store = LocalStore::open(&path).unwrap();
		assert!(!store.game_activity_enabled().unwrap());
		drop(store);
		std::fs::remove_dir_all(root).unwrap();

		{
			let store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
			store.save_game_activity_enabled(true).unwrap();
			assert!(
				store
					.0
					.execute("INSERT INTO game_activity VALUES(2,1)", [])
					.is_err()
			);
			assert!(
				store
					.0
					.execute("UPDATE game_activity SET enabled=2", [])
					.is_err()
			);
			store
				.0
				.execute_batch("PRAGMA ignore_check_constraints=ON;")
				.unwrap();
			for invalid in ["2", "-1", "0.5", "'invalid'", "x'01'"] {
				store
					.0
					.execute(&format!("UPDATE game_activity SET enabled={invalid}"), [])
					.unwrap();
				assert_eq!(store.game_activity_enabled(), Err(StoreError::Incompatible));
			}
			store.save_game_activity_enabled(false).unwrap();
			assert!(!store.game_activity_enabled().unwrap());
			store.0.execute_batch("DROP TABLE game_activity;").unwrap();
			assert_eq!(store.game_activity_enabled(), Err(StoreError::Unavailable));
		}
	}

	#[test]
	fn schema_seven_reading_preferences_migrate_reopen_reset_and_survive_logout() {
		let root = std::env::temp_dir().join(format!(
			"serein-synthetic-reading-preferences-{}",
			std::process::id()
		));
		std::fs::create_dir_all(&root).unwrap();
		let path = root.join("test.sqlite3");
		let mut store = LocalStore::open(&path).unwrap();
		store.save_draft(Id(1), Id(2), "preserved draft").unwrap();
		store.save_appearance(Appearance::Dark).unwrap();
		store.0.execute("INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported) VALUES('1','2','3','4','Synthetic','preserved body',0,0)", []).unwrap();
		store
			.0
			.execute_batch("DROP TABLE reading_preferences; PRAGMA user_version=7;")
			.unwrap();
		drop(store);

		let store = LocalStore::open(&path).unwrap();
		let version: u32 = store
			.0
			.pragma_query_value(None, "user_version", |row| row.get(0))
			.unwrap();
		assert_eq!(version, NATIVE_SCHEMA);
		assert_eq!(
			store.reading_preferences().unwrap(),
			ReadingPreferences::default()
		);
		let preferences = ReadingPreferences {
			zoom_percent: 125,
			sidebar_width: 300,
			show_members: false,
			show_members_dms: false,
			compact_messages: false,
			double_click_reaction_enabled: false,
			double_click_reaction: 0,
			animate_gifs: false,
			smooth_scrolling: true,
			scroll_speed_percent: 100,
			middle_click_autoscroll: !ReadingPreferences::MIDDLE_CLICK_AUTOSCROLL_DEFAULT,
			show_avatars_in_compact: false,
			hide_media_links: true,
			confirm_external_links: true,
		};
		store.save_reading_preferences(preferences).unwrap();
		drop(store);

		let store = LocalStore::open(&path).unwrap();
		assert_eq!(store.reading_preferences().unwrap(), preferences);
		// A store saved before the switch existed keeps the rest and takes this platform's default.
		store
			.0
			.execute_batch("ALTER TABLE reading_preferences DROP COLUMN middle_click_autoscroll;")
			.unwrap();
		drop(store);
		let store = LocalStore::open(&path).unwrap();
		assert_eq!(
			store.reading_preferences().unwrap(),
			ReadingPreferences {
				middle_click_autoscroll: ReadingPreferences::MIDDLE_CLICK_AUTOSCROLL_DEFAULT,
				..preferences
			}
		);
		store.save_reading_preferences(preferences).unwrap();
		store.0.execute_batch("PRAGMA query_only=ON;").unwrap();
		for replacement in [
			ReadingPreferences::default(),
			ReadingPreferences {
				zoom_percent: 150,
				sidebar_width: 360,
				show_members: true,
				show_members_dms: true,
				compact_messages: false,
				double_click_reaction_enabled: false,
				double_click_reaction: 0,
				animate_gifs: false,
				smooth_scrolling: true,
				scroll_speed_percent: 100,
				middle_click_autoscroll: ReadingPreferences::MIDDLE_CLICK_AUTOSCROLL_DEFAULT,
				show_avatars_in_compact: false,
				hide_media_links: true,
				confirm_external_links: true,
			},
		] {
			assert_eq!(
				store.save_reading_preferences(replacement),
				Err(StoreError::Unavailable)
			);
			assert_eq!(store.reading_preferences().unwrap(), preferences);
		}
		drop(store);

		let store = LocalStore::open(&path).unwrap();
		assert_eq!(store.reading_preferences().unwrap(), preferences);
		store
			.save_reading_preferences(ReadingPreferences::default())
			.unwrap();
		let count: u32 = store
			.0
			.query_row("SELECT count(*) FROM reading_preferences", [], |row| {
				row.get(0)
			})
			.unwrap();
		assert_eq!(count, 0);
		drop(store);

		let mut store = LocalStore::open(&path).unwrap();
		assert_eq!(
			store.reading_preferences().unwrap(),
			ReadingPreferences::default()
		);
		assert_eq!(store.appearance().unwrap(), Appearance::Dark);
		assert_eq!(store.load_drafts(Id(1)).unwrap()[&Id(2)], "preserved draft");
		assert_eq!(
			store.load_channel(Id(1), Id(2)).unwrap()[0].content,
			"preserved body"
		);
		store.save_reading_preferences(preferences).unwrap();
		store.forget_account(Id(1)).unwrap();
		drop(store);

		let store = LocalStore::open(&path).unwrap();
		assert_eq!(store.reading_preferences().unwrap(), preferences);
		assert_eq!(store.appearance().unwrap(), Appearance::Dark);
		assert!(store.load_drafts(Id(1)).unwrap().is_empty());
		assert!(store.load_channel(Id(1), Id(2)).unwrap().is_empty());
		drop(store);
		std::fs::remove_dir_all(root).unwrap();

		{
			let store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
			store
				.save_reading_preferences(ReadingPreferences {
					animate_gifs: true,
					..Default::default()
				})
				.unwrap();
			store
				.0
				.execute_batch(
					"ALTER TABLE reading_preferences DROP COLUMN hide_media_links; PRAGMA user_version=11;",
				)
				.unwrap();
			let store = LocalStore::initialize(store.0).unwrap();
			let mut preferences = store.reading_preferences().unwrap();
			assert!(preferences.animate_gifs && preferences.hide_media_links);
			preferences.hide_media_links = false;
			store.save_reading_preferences(preferences).unwrap();
			let store = LocalStore::initialize(store.0).unwrap();
			assert_eq!(store.reading_preferences().unwrap(), preferences);
		}

		{
			let store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
			store
				.save_reading_preferences(ReadingPreferences {
					smooth_scrolling: false,
					scroll_speed_percent: 100,
					middle_click_autoscroll: ReadingPreferences::MIDDLE_CLICK_AUTOSCROLL_DEFAULT,
					..Default::default()
				})
				.unwrap();
			store
				.0
				.execute_batch(
					"ALTER TABLE reading_preferences DROP COLUMN smooth_scrolling; PRAGMA user_version=18;",
				)
				.unwrap();
			let store = LocalStore::initialize(store.0).unwrap();
			let mut preferences = store.reading_preferences().unwrap();
			assert!(preferences.smooth_scrolling);
			preferences.smooth_scrolling = false;
			store.save_reading_preferences(preferences).unwrap();
			let store = LocalStore::initialize(store.0).unwrap();
			assert_eq!(store.reading_preferences().unwrap(), preferences);
		}

		{
			let store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
			store
				.save_reading_preferences(ReadingPreferences {
					zoom_percent: 125,
					..Default::default()
				})
				.unwrap();
			store
				.0
				.execute_batch(
					"ALTER TABLE reading_preferences DROP COLUMN animate_gifs; PRAGMA user_version=10;",
				)
				.unwrap();
			let store = LocalStore::initialize(store.0).unwrap();
			let mut preferences = store.reading_preferences().unwrap();
			assert_eq!(preferences.zoom_percent, 125);
			assert!(!preferences.animate_gifs);
			preferences.animate_gifs = true;
			store.save_reading_preferences(preferences).unwrap();
			let store = LocalStore::initialize(store.0).unwrap();
			assert_eq!(store.reading_preferences().unwrap(), preferences);
		}
	}

	#[test]
	fn gif_favorites_round_trip_and_remain_account_isolated() {
		let mut store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		let gif = model::Gif {
			id: "chat-synthetic".into(),
			title: "Synthetic GIF".into(),
			url: "https://static.klipy.com/synthetic/wave.gif".into(),
			preview: "https://static.klipy.com/synthetic/wave.png".into(),
			width: 320,
			height: 180,
		};
		store
			.save_gif_favorites(Id(1), std::slice::from_ref(&gif))
			.unwrap();
		let mut store = LocalStore::initialize(store.0).unwrap();
		assert_eq!(store.gif_favorites(Id(1)).unwrap(), vec![gif]);
		let video = model::Gif {
			id: "discord-video".into(),
			title: String::new(),
			url: "https://tenor.com/view/synthetic-video".into(),
			preview: "https://media.tenor.com/synthetic/video.mp4".into(),
			width: 300,
			height: 200,
		};
		store
			.save_gif_favorites(Id(1), std::slice::from_ref(&video))
			.unwrap();
		assert_eq!(store.gif_favorites(Id(1)).unwrap(), vec![video]);
		assert!(store.gif_favorites(Id(2)).unwrap().is_empty());
		store.save_gif_favorites(Id(1), &[]).unwrap();
		assert!(store.gif_favorites(Id(1)).unwrap().is_empty());
	}

	#[test]
	fn gif_favorites_beyond_the_old_position_cap_survive_reopen() {
		let mut store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		store
			.0
			.execute_batch(
				"DROP TABLE gif_favorites;
				CREATE TABLE gif_favorites(account TEXT NOT NULL,position INTEGER NOT NULL CHECK(typeof(position)='integer' AND position BETWEEN 0 AND 2047),id TEXT NOT NULL CHECK(length(id) BETWEEN 1 AND 64),title TEXT NOT NULL CHECK(length(title) <= 256),url TEXT NOT NULL CHECK(length(url) BETWEEN 1 AND 512),preview TEXT NOT NULL CHECK(length(preview) BETWEEN 1 AND 512),width INTEGER NOT NULL CHECK(typeof(width)='integer' AND width BETWEEN 1 AND 4096),height INTEGER NOT NULL CHECK(typeof(height)='integer' AND height BETWEEN 1 AND 4096),PRIMARY KEY(account,position));",
			)
			.unwrap();
		let gif = |index: usize| model::Gif {
			id: format!("f{index}"),
			title: format!("Synthetic {index}"),
			url: format!("https://static.klipy.com/synthetic/{index}.gif"),
			preview: format!("https://static.klipy.com/synthetic/{index}.png"),
			width: 320,
			height: 180,
		};
		store
			.save_gif_favorites(Id(1), std::slice::from_ref(&gif(0)))
			.unwrap();
		// Reopening widens the old CHECK; the following save needs positions past 2047.
		let mut store = LocalStore::initialize(store.0).unwrap();
		assert_eq!(store.gif_favorites(Id(1)).unwrap(), vec![gif(0)]);
		let favorites: Vec<_> = (0..model::MAX_GIF_FAVORITES).map(gif).collect();
		store.save_gif_favorites(Id(1), &favorites).unwrap();
		let store = LocalStore::initialize(store.0).unwrap();
		assert_eq!(store.gif_favorites(Id(1)).unwrap(), favorites);
	}

	#[test]
	fn older_zoom_constraint_migrates_without_losing_reading_settings() {
		let store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		let preferences = ReadingPreferences {
			zoom_percent: 80,
			sidebar_width: 310,
			show_members: false,
			show_members_dms: false,
			animate_gifs: true,
			hide_media_links: false,
			confirm_external_links: false,
			smooth_scrolling: false,
			compact_messages: true,
			double_click_reaction_enabled: false,
			double_click_reaction: 0,
			scroll_speed_percent: 140,
			middle_click_autoscroll: ReadingPreferences::MIDDLE_CLICK_AUTOSCROLL_DEFAULT,
			show_avatars_in_compact: false,
		};
		store.save_reading_preferences(preferences).unwrap();
		let sql: String = store
			.0
			.query_row(
				"SELECT sql FROM sqlite_schema WHERE name='reading_preferences'",
				[],
				|row| row.get(0),
			)
			.unwrap();
		let old = sql
			.replace("reading_preferences", "old_reading_preferences")
			.replace("BETWEEN 50 AND 150", "BETWEEN 80 AND 150");
		store.0.execute_batch(&format!("{old}; INSERT INTO old_reading_preferences SELECT * FROM reading_preferences; DROP TABLE reading_preferences; ALTER TABLE old_reading_preferences RENAME TO reading_preferences; PRAGMA user_version=25;")).unwrap();
		assert!(
			store
				.0
				.execute("UPDATE reading_preferences SET zoom_percent=50", [])
				.is_err()
		);
		store.0.execute_batch("DELETE FROM reading_preferences; INSERT INTO reading_preferences(singleton,zoom_percent,sidebar_width,show_members) VALUES(1,80,236,1);").unwrap();
		assert_eq!(
			store.reading_preferences().unwrap(),
			ReadingPreferences {
				zoom_percent: 80,
				animate_gifs: false,
				..ReadingPreferences::default()
			}
		);
		store.save_reading_preferences(preferences).unwrap();
		let upgraded = LocalStore::initialize(store.0).unwrap();
		assert_eq!(upgraded.reading_preferences().unwrap(), preferences);
		let smaller = ReadingPreferences {
			zoom_percent: 50,
			..preferences
		};
		upgraded.save_reading_preferences(smaller).unwrap();
		let reopened = LocalStore::initialize(upgraded.0).unwrap();
		assert_eq!(reopened.reading_preferences().unwrap(), smaller);
		reopened.0.execute_batch("DELETE FROM reading_preferences; INSERT INTO reading_preferences(singleton,zoom_percent,sidebar_width,show_members) VALUES(1,50,236,1);").unwrap();
		assert_eq!(
			reopened.reading_preferences().unwrap(),
			ReadingPreferences {
				zoom_percent: 50,
				animate_gifs: false,
				..ReadingPreferences::default()
			}
		);
		assert!(
			reopened
				.0
				.execute("UPDATE reading_preferences SET zoom_percent=49", [])
				.is_err()
		);
	}

	#[test]
	fn reading_preferences_validate_storage_types_bounds_and_atomic_replacement() {
		let store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		for (zoom_percent, sidebar_width) in [(50, 190), (80, 190), (150, 360)] {
			for show_members in [false, true] {
				let preferences = ReadingPreferences {
					zoom_percent,
					sidebar_width,
					show_members,
					show_members_dms: show_members,
					compact_messages: false,
					double_click_reaction_enabled: false,
					double_click_reaction: 0,
					animate_gifs: false,
					smooth_scrolling: true,
					scroll_speed_percent: 100,
					middle_click_autoscroll: ReadingPreferences::MIDDLE_CLICK_AUTOSCROLL_DEFAULT,
					show_avatars_in_compact: true,
					hide_media_links: true,
					confirm_external_links: true,
				};
				store.save_reading_preferences(preferences).unwrap();
				assert_eq!(store.reading_preferences().unwrap(), preferences);
			}
		}
		let previous = store.reading_preferences().unwrap();
		for (zoom_percent, sidebar_width) in [
			(0, 236),
			(49, 236),
			(151, 236),
			(u16::MAX, 236),
			(100, 189),
			(100, 361),
			(100, u16::MAX),
		] {
			assert_eq!(
				store.save_reading_preferences(ReadingPreferences {
					zoom_percent,
					sidebar_width,
					show_members: false,
					show_members_dms: false,
					compact_messages: false,
					double_click_reaction_enabled: false,
					double_click_reaction: 0,
					animate_gifs: false,
					smooth_scrolling: true,
					scroll_speed_percent: 100,
					middle_click_autoscroll: ReadingPreferences::MIDDLE_CLICK_AUTOSCROLL_DEFAULT,
					show_avatars_in_compact: false,
					hide_media_links: true,
					confirm_external_links: true,
				}),
				Err(StoreError::Capacity)
			);
			assert_eq!(store.reading_preferences().unwrap(), previous);
		}
		store.0.execute_batch("CREATE TRIGGER reject_reading_update AFTER UPDATE ON reading_preferences BEGIN SELECT RAISE(ABORT, 'synthetic failure'); END;").unwrap();
		assert_eq!(
			store.save_reading_preferences(ReadingPreferences {
				zoom_percent: 90,
				sidebar_width: 200,
				show_members: false,
				show_members_dms: false,
				compact_messages: false,
				double_click_reaction_enabled: false,
				double_click_reaction: 0,
				animate_gifs: false,
				smooth_scrolling: true,
				scroll_speed_percent: 100,
				middle_click_autoscroll: ReadingPreferences::MIDDLE_CLICK_AUTOSCROLL_DEFAULT,
				show_avatars_in_compact: false,
				hide_media_links: true,
				confirm_external_links: true,
			}),
			Err(StoreError::Unavailable)
		);
		assert_eq!(store.reading_preferences().unwrap(), previous);
		store
			.0
			.execute_batch("DROP TRIGGER reject_reading_update;")
			.unwrap();
		assert!(
			store
				.0
				.execute("INSERT INTO reading_preferences(singleton,zoom_percent,sidebar_width,show_members) VALUES(2,100,236,1)", [])
				.is_err()
		);
		assert!(
			store
				.0
				.execute("UPDATE reading_preferences SET show_members=2", [])
				.is_err()
		);
		store
			.0
			.execute_batch("PRAGMA ignore_check_constraints=ON;")
			.unwrap();
		for invalid in [
			"zoom_percent=49",
			"zoom_percent=151",
			"zoom_percent=-1",
			"zoom_percent=65536",
			"zoom_percent=80.5",
			"zoom_percent='invalid'",
			"sidebar_width=189",
			"sidebar_width=361",
			"sidebar_width=x'00'",
			"show_members=2",
			"show_members=-1",
			"show_members='invalid'",
		] {
			store.save_reading_preferences(previous).unwrap();
			store
				.0
				.execute(&format!("UPDATE reading_preferences SET {invalid}"), [])
				.unwrap();
			assert_eq!(store.reading_preferences(), Err(StoreError::Incompatible));
		}
		store
			.save_reading_preferences(ReadingPreferences::default())
			.unwrap();
		assert_eq!(
			store.reading_preferences().unwrap(),
			ReadingPreferences::default()
		);
	}

	#[test]
	fn known_deletions_survive_reopen_and_preserve_other_channels_accounts_and_drafts() {
		let root =
			std::env::temp_dir().join(format!("serein-synthetic-deletions-{}", std::process::id()));
		std::fs::create_dir_all(&root).unwrap();
		let path = root.join("test.sqlite3");
		let mut store = LocalStore::open(&path).unwrap();
		for (account, channel, id) in [(1, 2, 10), (1, 2, 11), (1, 3, 10), (9, 2, 10)] {
			store.0.execute("INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported) VALUES(?1,?2,?3,'4','Synthetic','deleted synthetic body',0,0)", params![account.to_string(), channel.to_string(), id.to_string()]).unwrap();
		}
		store.save_draft(Id(1), Id(2), "preserved draft").unwrap();
		store.0.execute_batch("CREATE TRIGGER reject_second_deletion BEFORE DELETE ON messages WHEN old.id='11' BEGIN SELECT RAISE(ABORT, 'synthetic failure'); END;").unwrap();
		assert_eq!(
			store.delete_messages(Id(1), Id(2), &[Id(10), Id(11)]),
			Err(StoreError::Unavailable)
		);
		assert_eq!(store.load_channel(Id(1), Id(2)).unwrap().len(), 2);
		store
			.0
			.execute_batch("DROP TRIGGER reject_second_deletion;")
			.unwrap();
		// Disk deletion is independent of whether a channel is selected, stale, or loading.
		store.delete_messages(Id(1), Id(2), &[Id(10)]).unwrap();
		store
			.delete_messages(Id(1), Id(2), &[Id(11), Id(11), Id(999)])
			.unwrap();
		assert_eq!(
			store.delete_messages(Id(9), Id(2), &[Id(10); 101]),
			Err(StoreError::Capacity)
		);
		drop(store);
		let store = LocalStore::open(&path).unwrap();
		assert!(store.load_channel(Id(1), Id(2)).unwrap().is_empty());
		assert_eq!(store.load_channel(Id(1), Id(3)).unwrap().len(), 1);
		assert_eq!(store.load_channel(Id(9), Id(2)).unwrap().len(), 1);
		assert_eq!(store.load_drafts(Id(1)).unwrap()[&Id(2)], "preserved draft");
		drop(store);
		std::fs::remove_dir_all(root).unwrap();
	}

	#[test]
	fn schema_six_marker_migration_preserves_rows_and_rejects_invalid_bits() {
		let root = std::env::temp_dir().join(format!(
			"serein-synthetic-content-markers-{}",
			std::process::id()
		));
		std::fs::create_dir_all(&root).unwrap();
		let path = root.join("test.sqlite3");
		let mut store = LocalStore::open(&path).unwrap();
		store.save_draft(Id(1), Id(2), "preserved draft").unwrap();
		store.save_appearance(Appearance::Dark).unwrap();
		store
			.0
			.execute_batch("ALTER TABLE messages DROP COLUMN extra_content; PRAGMA user_version=6;")
			.unwrap();
		store.0.execute("INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported) VALUES('1','2','3','4','Synthetic','preserved body',1,1)", []).unwrap();
		drop(store);
		let mut store = LocalStore::open(&path).unwrap();
		let legacy = store.load_channel(Id(1), Id(2)).unwrap();
		assert_eq!(legacy.len(), 1);
		assert_eq!(legacy[0].extra_content, model::ExtraContent::default());
		assert_eq!(legacy[0].content, "preserved body");
		assert!(legacy[0].edited && legacy[0].unsupported);
		assert_eq!(store.load_drafts(Id(1)).unwrap()[&Id(2)], "preserved draft");
		assert_eq!(store.appearance().unwrap(), Appearance::Dark);
		let version: u32 = store
			.0
			.pragma_query_value(None, "user_version", |row| row.get(0))
			.unwrap();
		assert_eq!(version, NATIVE_SCHEMA);
		let messages: Vec<_> = (0..32_u8)
			.map(|bits| {
				let mut message = legacy[0].clone();
				message.id = Id(100 + u64::from(bits));
				message.extra_content = model::ExtraContent::from_bits(bits).unwrap();
				message
			})
			.collect();
		store.save_channel(Id(1), Id(2), &messages, false).unwrap();
		drop(store);
		let store = LocalStore::open(&path).unwrap();
		let reopened = store.load_channel(Id(1), Id(2)).unwrap();
		assert_eq!(reopened.len(), 32);
		for (actual, expected) in reopened.iter().zip(&messages) {
			assert_eq!(actual.id, expected.id);
			assert_eq!(actual.extra_content, expected.extra_content);
			assert_eq!(actual.content, "preserved body");
			assert!(actual.edited && actual.unsupported);
		}
		assert!(store.load_channel(Id(9), Id(2)).unwrap().is_empty());
		for value in [
			rusqlite::types::Value::Integer(-1),
			rusqlite::types::Value::Integer(32),
			rusqlite::types::Value::Integer(256),
			rusqlite::types::Value::Real(1.5),
			rusqlite::types::Value::Text("invalid".into()),
		] {
			assert!(
				store
					.0
					.execute(
						"UPDATE messages SET extra_content=?1 WHERE id='131'",
						[&value]
					)
					.is_err()
			);
			// A tampered local database still cannot introduce unknown marker bits.
			store
				.0
				.execute_batch("PRAGMA ignore_check_constraints=ON;")
				.unwrap();
			store
				.0
				.execute(
					"UPDATE messages SET extra_content=?1 WHERE id='131'",
					[&value],
				)
				.unwrap();
			assert!(matches!(
				store.load_channel(Id(1), Id(2)),
				Err(StoreError::Incompatible)
			));
			store
				.0
				.execute("UPDATE messages SET extra_content=31 WHERE id='131'", [])
				.unwrap();
			store
				.0
				.execute_batch("PRAGMA ignore_check_constraints=OFF;")
				.unwrap();
		}
		assert_eq!(store.load_drafts(Id(1)).unwrap()[&Id(2)], "preserved draft");
		assert_eq!(store.appearance().unwrap(), Appearance::Dark);
		drop(store);
		std::fs::remove_dir_all(root).unwrap();
	}
	#[test]
	fn schema_five_mentions_round_trip_and_reject_oversized_metadata() {
		let mut store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		store.save_draft(Id(1), Id(2), "kept draft").unwrap();
		store
			.0
			.execute_batch("ALTER TABLE messages DROP COLUMN mentions; PRAGMA user_version=5;")
			.unwrap();
		store.0.execute("INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported) VALUES('1','2','3','4','Synthetic','<@5>',0,0)",[]).unwrap();
		let mut store = LocalStore::initialize(store.0).unwrap();
		let mut messages = store.load_channel(Id(1), Id(2)).unwrap();
		assert!(messages[0].reactions.is_none());
		assert!(messages[0].mentions.is_empty());
		assert_eq!(store.load_drafts(Id(1)).unwrap()[&Id(2)], "kept draft");
		messages[0].mentions = vec![User {
			username: None,
			primary_guild: None,
			cosmetics: None,
			id: Id(5),
			name: "Mentioned user".into(),
			avatar: None,
			webhook: false,
			kind: Default::default(),
			discriminator: 0,
		}];
		store.save_channel(Id(1), Id(2), &messages, false).unwrap();
		assert_eq!(
			store.load_channel(Id(1), Id(2)).unwrap()[0].mentions[0].name,
			"Mentioned user"
		);
		let excessive = serde_json::to_string(&vec![messages[0].mentions[0].clone(); 101]).unwrap();
		store
			.0
			.execute("UPDATE messages SET mentions=?1", [excessive])
			.unwrap();
		assert!(matches!(
			store.load_channel(Id(1), Id(2)),
			Err(StoreError::Incompatible)
		));
		store
			.0
			.execute(
				"UPDATE messages SET mentions=?1",
				[" ".repeat(128 * 1024 + 1)],
			)
			.unwrap();
		assert!(matches!(
			store.load_channel(Id(1), Id(2)),
			Err(StoreError::Capacity)
		));
	}
	#[test]
	fn schema_four_attachment_migration_reopen_and_limits() {
		let root = std::env::temp_dir().join(format!(
			"serein-synthetic-attachments-{}",
			std::process::id()
		));
		std::fs::create_dir_all(&root).unwrap();
		let path = root.join("test.sqlite3");
		let mut store = LocalStore::open(&path).unwrap();
		store.save_draft(Id(1), Id(2), "synthetic draft").unwrap();
		store
			.0
			.execute_batch("ALTER TABLE messages DROP COLUMN attachments; PRAGMA user_version=4;")
			.unwrap();
		store.0.execute(r#"INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported,embeds,embeds_suppressed) VALUES('1','2','3','4','Synthetic','body',0,0,'[{"title":"kept embed"}]',1)"#, []).unwrap();
		drop(store);
		let mut store = LocalStore::open(&path).unwrap();
		let mut loaded = store.load_channel(Id(1), Id(2)).unwrap();
		assert!(loaded[0].attachments.is_empty());
		assert_eq!(loaded[0].embeds[0].title.as_deref(), Some("kept embed"));
		assert!(loaded[0].embeds_suppressed);
		assert_eq!(store.load_drafts(Id(1)).unwrap()[&Id(2)], "synthetic draft");
		loaded[0].attachments = vec![model::Attachment {
			duration_ms: None,
			waveform: Vec::new(),
			id: Id(5),
			filename: "SPOILER_synthetic.png".into(),
			description: Some("Synthetic alt text".into()),
			content_type: Some("image/png".into()),
			size: 2048,
			spoiler: true,
			media: model::EmbedMedia {
				url: Some("https://cdn.discordapp.com/attachments/2/5/synthetic.png".into()),
				width: 640,
				height: 480,
				..Default::default()
			},
		}];
		store.save_channel(Id(1), Id(2), &loaded, false).unwrap();
		drop(store);
		let store = LocalStore::open(&path).unwrap();
		assert_eq!(
			store.load_channel(Id(1), Id(2)).unwrap()[0].attachments,
			loaded[0].attachments
		);
		assert!(store.load_channel(Id(9), Id(2)).unwrap().is_empty());
		for (json, error) in [
			("invalid JSON".to_owned(), StoreError::Incompatible),
			(
				serde_json::to_string(&vec![loaded[0].attachments[0].clone(); 11]).unwrap(),
				StoreError::Incompatible,
			),
			(" ".repeat(MAX_MEDIA_JSON + 1), StoreError::Capacity),
		] {
			store
				.0
				.execute("UPDATE messages SET attachments=?1", [json])
				.unwrap();
			assert!(matches!(store.load_channel(Id(1), Id(2)), Err(actual) if actual == error));
		}
		drop(store);
		std::fs::remove_dir_all(root).unwrap();
	}
	#[test]
	fn schema_three_and_untrusted_cached_embeds_remain_bounded() {
		let store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		store.0.execute_batch("ALTER TABLE messages DROP COLUMN embeds; ALTER TABLE messages DROP COLUMN embeds_suppressed; PRAGMA user_version=3;").unwrap();
		store.0.execute("INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported) VALUES('1','2','3','4','Synthetic','body',0,0)", []).unwrap();
		let store = LocalStore::initialize(store.0).unwrap();
		let loaded = store.load_channel(Id(1), Id(2)).unwrap();
		assert_eq!(loaded[0].content, "body");
		assert!(loaded[0].embeds.is_empty());
		assert!(!loaded[0].embeds_suppressed);
		let version: u32 = store
			.0
			.pragma_query_value(None, "user_version", |r| r.get(0))
			.unwrap();
		assert_eq!(version, NATIVE_SCHEMA);
		for (json, error) in [
			("broken JSON".to_owned(), StoreError::Incompatible),
			(
				serde_json::to_string(&vec![model::Embed::default(); 11]).unwrap(),
				StoreError::Incompatible,
			),
			(
				serde_json::json!([{"fields": vec![model::EmbedField::default(); 26]}]).to_string(),
				StoreError::Incompatible,
			),
			(" ".repeat(MAX_MEDIA_JSON + 1), StoreError::Capacity),
		] {
			store
				.0
				.execute("UPDATE messages SET embeds=?1", [json])
				.unwrap();
			assert!(matches!(store.load_channel(Id(1), Id(2)), Err(actual) if actual == error));
		}
		store
			.0
			.execute(
				"UPDATE messages SET embeds='[]',content=?1",
				["x".repeat(64 * 1024 + 1)],
			)
			.unwrap();
		assert!(matches!(
			store.load_channel(Id(1), Id(2)),
			Err(StoreError::Capacity)
		));
	}
	#[test]
	fn account_isolation_draft_reopen_eviction_and_logout() {
		let root =
			std::env::temp_dir().join(format!("serein-synthetic-store-{}", std::process::id()));
		std::fs::create_dir_all(&root).unwrap();
		let path = root.join("test.sqlite3");
		let legacy = Connection::open(&path).unwrap();
		legacy.execute_batch("CREATE TABLE IF NOT EXISTS messages(account TEXT NOT NULL,channel TEXT NOT NULL,id TEXT NOT NULL,author TEXT NOT NULL,name TEXT NOT NULL,content TEXT NOT NULL,edited INTEGER NOT NULL,reply TEXT,unsupported INTEGER NOT NULL,PRIMARY KEY(account,channel,id)); PRAGMA user_version=1;").unwrap();
		legacy.execute("INSERT OR REPLACE INTO messages(account,channel,id,author,name,content,edited,reply,unsupported) VALUES('9','90','900','9','Legacy','Synthetic',0,NULL,0)", []).unwrap();
		drop(legacy);
		let mut store = LocalStore::open(&path).unwrap();
		let upgraded = store.load_channel(Id(9), Id(90)).unwrap();
		assert!(upgraded[0].author.avatar.is_none());
		assert_eq!(upgraded[0].author.discriminator, 0);
		assert!(upgraded[0].embeds.is_empty());
		assert!(!upgraded[0].embeds_suppressed);
		assert_eq!(store.appearance().unwrap(), Appearance::System);
		store.save_appearance(Appearance::Light).unwrap();
		store.save_draft(Id(1), Id(20), "synthetic draft").unwrap();
		// The prior schema remains readable and is upgraded without losing drafts.
		store.0.pragma_update(None, "user_version", 1).unwrap();
		drop(store);
		let mut store = LocalStore::open(&path).unwrap();
		assert_eq!(store.appearance().unwrap(), Appearance::Light);
		store.save_appearance(Appearance::Dark).unwrap();
		store.0.execute_batch("PRAGMA query_only=ON;").unwrap();
		assert_eq!(
			store.save_appearance(Appearance::System),
			Err(StoreError::Unavailable)
		);
		assert_eq!(store.appearance().unwrap(), Appearance::Dark);
		store.0.execute_batch("PRAGMA query_only=OFF;").unwrap();
		assert_eq!(
			store.load_drafts(Id(1)).unwrap()[&Id(20)],
			"synthetic draft"
		);
		assert!(store.load_drafts(Id(2)).unwrap().is_empty());
		for channel in 1..=63 {
			store
				.save_draft(Id(3), Id(channel), "other synthetic draft")
				.unwrap();
		}
		assert_eq!(
			store.save_draft(Id(1), Id(21), "over capacity"),
			Err(StoreError::Capacity)
		);
		assert_eq!(store.load_drafts(Id(1)).unwrap().len(), 1);
		assert_eq!(
			store.load_drafts(Id(1)).unwrap()[&Id(20)],
			"synthetic draft"
		);
		for channel in 1..=30 {
			let mut message = Message {
				poll: None,
				flags: 0,
				sticker_items: vec![],
				components: vec![],
				application_id: None,
				ephemeral: false,
				reactions: Some(vec![]),
				id: Id(100),
				channel: Id(channel),
				author: User {
					username: None,
					primary_guild: None,
					cosmetics: None,
					id: Id(1),
					name: "Synthetic".into(),
					avatar: Some("0123456789abcdef0123456789abcdef".into()),
					webhook: false,
					kind: Default::default(),
					discriminator: 1234,
				},
				content: "synthetic".into(),
				edited: false,
				edited_at: None,
				reply_to: None,
				unsupported: false,
				extra_content: model::ExtraContent::default(),
				kind: 0,
				reply_deleted: false,
				interaction: None,
				forwarded: false,
				forward_origin: None,
				embeds: vec![model::Embed {
					title: Some("Cached synthetic embed".into()),
					..Default::default()
				}],
				author_nick: None,
				author_roles: vec![],
				mention_roles: vec![],
				mention_everyone: false,
				suppress_notifications: false,
				mentions: Vec::new(),
				embeds_suppressed: true,
				attachments: Vec::new(),
				nonce: None,
				revision: 0,
			};
			// Notification targeting is session-only; disk hydration never replays it.
			message.mention_roles = vec![Id(77)];
			message.mention_everyone = true;
			message.suppress_notifications = true;
			store
				.save_channel(Id(1), Id(channel), &[message], false)
				.unwrap();
		}
		let count: i64 = store
			.0
			.query_row("SELECT count(*) FROM channels", [], |r| r.get(0))
			.unwrap();
		assert_eq!(count, 20);
		assert!(store.load_channel(Id(2), Id(30)).unwrap().is_empty());
		drop(store);
		let mut store = LocalStore::open(&path).unwrap();
		let cached = store.load_channel(Id(1), Id(30)).unwrap();
		assert_eq!(
			cached[0].embeds[0].title.as_deref(),
			Some("Cached synthetic embed")
		);
		assert!(cached[0].embeds_suppressed);
		assert!(cached[0].mention_roles.is_empty());
		assert!(!cached[0].mention_everyone);
		assert!(!cached[0].suppress_notifications);
		let cached_author = &cached[0].author;
		assert_eq!(
			cached_author.avatar.as_deref(),
			Some("0123456789abcdef0123456789abcdef")
		);
		assert_eq!(cached_author.discriminator, 1234);
		// A failed logout must leave the whole account transaction intact.
		store.0.execute_batch("CREATE TRIGGER reject_draft_delete BEFORE DELETE ON drafts BEGIN SELECT RAISE(ABORT, 'synthetic failure'); END;").unwrap();
		assert_eq!(store.forget_account(Id(1)), Err(StoreError::Unavailable));
		assert!(!store.load_channel(Id(1), Id(30)).unwrap().is_empty());
		assert!(!store.load_drafts(Id(1)).unwrap().is_empty());
		store
			.0
			.execute_batch("DROP TRIGGER reject_draft_delete;")
			.unwrap();
		store.forget_account(Id(1)).unwrap();
		assert!(store.load_drafts(Id(1)).unwrap().is_empty());
		assert!(store.load_channel(Id(1), Id(30)).unwrap().is_empty());
		assert_eq!(store.appearance().unwrap(), Appearance::Dark);
		assert_eq!(store.theme_variant().unwrap(), None);
		store.save_theme_variant(Some("onyx")).unwrap();
		assert_eq!(store.theme_variant().unwrap().as_deref(), Some("onyx"));
		store.save_theme_variant(Some("sunset")).unwrap();
		assert_eq!(store.theme_variant().unwrap().as_deref(), Some("sunset"));
		assert_eq!(
			store.save_theme_variant(Some(&"x".repeat(40))),
			Err(StoreError::Capacity)
		);
		store.save_theme_variant(None).unwrap();
		assert_eq!(store.theme_variant().unwrap(), None);
		store.save_appearance(Appearance::System).unwrap();
		drop(store);
		let store = LocalStore::open(&path).unwrap();
		assert_eq!(store.appearance().unwrap(), Appearance::System);
		drop(store);
		std::fs::remove_dir_all(root).unwrap();
	}
}

#[cfg(test)]
mod component_storage_tests {
	use super::*;

	#[test]
	fn components_migrate_round_trip_and_never_persist_private_replies() {
		let mut store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		store.0.execute("INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported) VALUES('1','2','3','4','Synthetic','kept',0,0)", []).unwrap();
		for column in ["components", "application_id", "original_flags"] {
			store
				.0
				.execute_batch(&format!(
					"ALTER TABLE messages DROP COLUMN {column}; PRAGMA user_version=18;"
				))
				.unwrap();
			store = LocalStore::initialize(store.0).unwrap();
		}
		let mut messages = store.load_channel(Id(1), Id(2)).unwrap();
		messages[0].flags = !64;
		messages[0].application_id = Some(Id(4));
		messages[0].components = vec![model::Component {
			kind: 2,
			custom_id: Some("synthetic".into()),
			label: Some("Press".into()),
			style: Some(1),
			..Default::default()
		}];
		store.save_channel(Id(1), Id(2), &messages, false).unwrap();
		store = LocalStore::initialize(store.0).unwrap();
		let loaded = store.load_channel(Id(1), Id(2)).unwrap();
		assert_eq!(loaded[0].components, messages[0].components);
		assert_eq!(loaded[0].application_id, Some(Id(4)));
		assert_eq!(loaded[0].flags, !64);
		messages[0].ephemeral = true;
		messages[0].content = "private synthetic reply".into();
		assert_eq!(
			store.save_channel(Id(1), Id(2), &messages, false),
			Err(StoreError::Capacity)
		);
		assert_eq!(store.load_channel(Id(1), Id(2)).unwrap()[0].content, "kept");
	}
	#[test]
	fn stickers_migrate_round_trip_and_reject_oversized_metadata() {
		let mut store = LocalStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
		store.0.execute("INSERT INTO messages(account,channel,id,author,name,content,edited,unsupported) VALUES('1','2','3','4','Synthetic','kept',0,0)", []).unwrap();
		store
			.0
			.execute_batch(
				"ALTER TABLE messages DROP COLUMN sticker_items; PRAGMA user_version=20;",
			)
			.unwrap();
		store = LocalStore::initialize(store.0).unwrap();
		let mut messages = store.load_channel(Id(1), Id(2)).unwrap();
		assert!(messages[0].sticker_items.is_empty());
		messages[0].sticker_items.push(model::Sticker {
			id: Id(99),
			name: "Wave".into(),
			description: String::new(),
			tags: String::new(),
			format_type: 1,
			guild_id: None,
			pack_id: None,
			available: true,
		});
		store.save_channel(Id(1), Id(2), &messages, false).unwrap();
		store = LocalStore::initialize(store.0).unwrap();
		assert_eq!(
			store.load_channel(Id(1), Id(2)).unwrap()[0].sticker_items,
			messages[0].sticker_items
		);
		messages[0].sticker_items[0].name = "x".repeat(121);
		assert_eq!(
			store.save_channel(Id(1), Id(2), &messages, false),
			Err(StoreError::Capacity)
		);
	}
}

#[cfg(debug_assertions)]
impl LocalStore {
	/// In-memory migration and persistence check; never opens the account database.
	pub fn debug_double_click_reaction_check() {
		let store = Self::initialize(Connection::open_in_memory().unwrap()).unwrap();
		let mut preferences = ReadingPreferences {
			zoom_percent: 125,
			..Default::default()
		};
		store.save_reading_preferences(preferences).unwrap();
		store
			.0
			.execute_batch(
				"ALTER TABLE reading_preferences DROP COLUMN double_click_reaction; ALTER TABLE reading_preferences DROP COLUMN double_click_reaction_enabled; PRAGMA user_version=27;",
			)
			.unwrap();
		let store = Self::initialize(store.0).unwrap();
		assert_eq!(store.reading_preferences().unwrap(), preferences);
		assert!(
			!store
				.reading_preferences()
				.unwrap()
				.double_click_reaction_enabled
		);
		assert_eq!(preferences.double_click_emoji(), "❤️");
		preferences.double_click_reaction = 3;
		store.save_reading_preferences(preferences).unwrap();
		store.0.execute_batch("ALTER TABLE reading_preferences DROP COLUMN double_click_reaction_enabled; PRAGMA user_version=28;").unwrap();
		let store = Self::initialize(store.0).unwrap();
		assert_eq!(
			store.reading_preferences().unwrap(),
			preferences,
			"migration preserves the chosen emoji and defaults to disabled"
		);
		preferences.double_click_reaction_enabled = true;
		store.save_reading_preferences(preferences).unwrap();
		let store = Self::initialize(store.0).unwrap();
		assert_eq!(store.reading_preferences().unwrap(), preferences);
		assert_eq!(
			store.reading_preferences().unwrap().double_click_emoji(),
			"🎉"
		);
		let invalid = ReadingPreferences {
			double_click_reaction_enabled: false,
			double_click_reaction: u8::MAX,
			..preferences
		};
		assert_eq!(
			store.save_reading_preferences(invalid),
			Err(StoreError::Capacity)
		);
		assert_eq!(store.reading_preferences().unwrap(), preferences);
		println!("Double-click reaction migration, roundtrip and bounds passed in memory");
	}
}
