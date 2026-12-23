#![allow(clippy::items_after_test_module)]
//! Native egui views; emits commands without owning transports or session credentials.
mod account_badge;
mod account_menu;
mod archives;
mod audio;
mod badges;
mod forwarding;
mod role_names;
mod role_permissions;
mod role_picker;
pub use audio::{AudioCommand, AudioOrigin, AudioState, AudioUi};
mod video;
pub use video::{VideoCommand, VideoOrigin, VideoState, VideoUi};
mod attachments;
pub mod external_upload;
pub use attachments::DownloadUi;
pub use embeds::{audio_link, soundcloud_track};
mod avatars;
mod resample;
#[cfg(feature = "demo")]
pub use avatars::media::debug_heic_layout_check;
pub use avatars::media::{Lane, MAX_FRAMES, Motion, Rendition, Size, fit_edge, is_motion_video};
pub use avatars::{
	EFFECT_EDGE, EMBED_EDGE, FRAME_EDGE, GifFrames, is_hover_animated_key, is_wide_art_key,
	sharp_avatar_parts,
};
pub use resample::downscale_rgba;
mod categories;
#[cfg(feature = "demo")]
pub use categories::debug_thread_navigation_check;
#[cfg(feature = "demo")]
pub use timeline::debug_unread_navigation_check;
mod channel_marks;
mod channel_menu;
mod channel_permissions;
#[cfg(test)]
mod channel_welcome_tests;
mod components;
mod composer_dock;
mod composer_text;
#[cfg(any(test, all(debug_assertions, feature = "demo")))]
mod recovery_demo;
#[cfg(all(debug_assertions, feature = "demo"))]
pub use recovery_demo::check as debug_resume_send_check;
pub mod design;
mod embeds;
mod extension_account_actions;
mod extension_actions;
mod extension_admin_actions;
mod extension_app;
mod extension_server_actions;
mod extensions_ui;
mod interface_tweaks;
mod interface_ui;
mod new_message;
pub mod proxy_auth;
mod rich_presence;
mod start_screen;
mod theme_editor;
pub use start_screen::{DecodedStartScreen, StartScreenView};
mod thread_create;
pub use extensions_ui::{ExtensionContext, ExtensionEntry, ExtensionRequest, ExtensionUi};
pub use interface_ui::PluginInterface;
pub mod emoji;
mod emoji_details;
mod emoji_picker;
mod emoticons;
pub mod fonts;
pub mod i18n;
#[cfg(all(debug_assertions, feature = "demo"))]
pub fn debug_channel_creation(state: client_core::State) {
	channel_menu::debug_creation(state);
}
mod channel_pill;
mod formatting;
mod forum;
mod forum_settings;
mod friends;
mod group_menu;
mod guild_folders;
mod highlight;
pub mod icons;
mod invites;
pub mod local_time;
mod markdown;
mod member_search;
mod memory;
mod mentions;
mod menu;
mod message_menu;
mod message_requests;
mod messaging_permissions;
mod motion;
mod notification_settings;
mod notifications;
mod pending;
mod post_menu;
mod preload;
mod profiles;
mod rtl;
mod slash_builtin;
mod slash_commands;
mod stickers;
mod timestamp_picker;
/// Synthetic global profile used exclusively by the desktop's offline command adapter.
#[cfg(any(test, feature = "demo"))]
pub fn synthetic_own_profile(user: &model::User) -> model::UserProfile {
	profiles::synthetic(user, None)
}
/// Synthetic per-server profile used exclusively by the desktop's offline command adapter.
#[cfg(any(test, feature = "demo"))]
pub fn synthetic_own_server_profile(user: &model::User, guild: model::Id) -> model::UserProfile {
	profiles::synthetic(user, Some(guild))
}
/// Applies synthetic per-server profile edits in memory for offline demo and preview fixtures.
#[cfg(any(test, feature = "demo"))]
pub fn edit_synthetic_server_profile(
	profiles: &mut std::collections::BTreeMap<model::Id, model::UserProfile>,
	own: &model::User,
	guild: model::Id,
	changes: Option<model::ServerProfileEdit>,
) -> Result<Box<model::UserProfile>, client_core::auth::Failure> {
	let mut profile = profiles
		.get(&guild)
		.cloned()
		.unwrap_or_else(|| synthetic_own_server_profile(own, guild));
	if let Some(changes) = changes {
		if !changes.valid() {
			return Err(client_core::auth::Failure::Capacity);
		}
		let Some(server) = profile.guild.as_mut() else {
			return Err(client_core::auth::Failure::Protocol);
		};
		if let Some(nick) = changes.nick {
			server.nick = nick;
		}
		if let Some(bio) = changes.bio {
			server.bio = bio;
		}
		if let Some(pronouns) = changes.pronouns {
			server.pronouns = pronouns;
		}
		if let Some(avatar) = changes.avatar {
			// Synthetic hash: the fixture never uploads or fetches images.
			server.avatar = avatar.map(|_| "0123456789abcdef0123456789abcdef".to_owned());
		}
	}
	if profiles.len() >= 64 && !profiles.contains_key(&guild) {
		profiles.pop_first();
	}
	profiles.insert(guild, profile.clone());
	Ok(Box::new(profile))
}
mod community;
mod contact_editor;
pub mod dialog;
mod drag;
mod join_server;
mod keybinds;
mod name_styles;
mod onboarding;
mod polls;
mod profile_edit;
mod reactions;
mod reading;
mod registered_games;
pub mod screen;
pub mod scroll;
mod search;
#[cfg(test)]
mod search_navigation_tests;
pub mod select;
mod server_admin;
mod server_audit_log;
mod server_integrations;
mod server_invite;
mod server_invites;
mod server_members;
mod server_menu;
#[cfg(test)]
mod server_notification_tests;
mod server_notifications;
mod server_pages;
mod server_privacy;
mod server_roles;
mod server_settings;
mod server_stickers;
mod server_tools;
pub use server_tools::{ServerFile, ServerFileData};
mod settings;
mod settings_page;
mod setup;
mod shortcuts;
mod skeleton;
mod slowmode;
pub mod spelling;
mod split;
mod switcher;
mod text_menu;
mod thumbhash;
#[cfg(feature = "demo")]
pub use polls::debug_poll_check;
mod clean_links;
mod member_nickname;
mod moderation;
mod outgoing;
mod timeline;
#[cfg(test)]
mod title_bar_tests;
pub mod toasts;
mod typing;
pub mod updates;
mod user_direct;
mod user_menu;
mod verification;
mod voice;
use client_core::{Command, MAX_DRAFT_BYTES, NavStep, State};
use egui::{RichText, TextEdit};
use model::{Freshness, Id};
pub use verification::VerificationUi;
pub use voice::{
	StageFocus, VOICE_DEVICES_LOADED, VOICE_DEVICES_LOOKING, VoiceRosterRow, WatchedStream,
};
mod voice_latency;
pub use voice_latency::VoiceLatency;

/// Whether an IME event actually changes text. Wayland/Fcitx emits empty preedits while idle;
/// dismissing a composition still counts so shortcuts can be replayed once it ends.
fn ime_updates_text(event: &egui::Event) -> bool {
	match event {
		egui::Event::Ime(egui::ImeEvent::Preedit { text, .. } | egui::ImeEvent::Commit(text)) => {
			!text.is_empty()
		}
		egui::Event::Ime(egui::ImeEvent::DeleteSurrounding { .. }) => true,
		_ => false,
	}
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct VoiceGain {
	pub input_percent: u16,
	pub output_percent: u16,
}
impl Default for VoiceGain {
	fn default() -> Self {
		Self {
			input_percent: 100,
			output_percent: 100,
		}
	}
}

pub struct AttachmentPaste {
	pub target: egui::Id,
	pub text: Option<String>,
	pub image: Option<std::sync::Arc<egui::ColorImage>>,
	/// `text` is the primary selection from a middle-click, so the system clipboard, which
	/// holds something else, is not read.
	pub selection: bool,
}
/// A pasted image is held decoded while it is encoded, so pixels bound its memory rather than
/// its file size: 64 MiB for each RGBA copy, the composer thumbnail's decode budget, which
/// fits a 5K screenshot. Larger images attach as files.
pub const MAX_PASTE_PIXELS: usize = 16 * 1024 * 1024;
pub const PASTE_PIXELS_EXCEEDED: &str =
	"Paste an image with at most 16 million pixels, or attach it as a file";

fn oversized_text(limit: client_core::UploadLimit) -> String {
	let key = if limit.from_server {
		"public-upload-oversized-server"
	} else {
		"public-upload-oversized"
	};
	crate::i18n::translate_args(key, &[("limit", &attachments::format_size(limit.bytes))])
}

fn shift_clicked(ui: &egui::Ui, response: &egui::Response) -> bool {
	if !response.clicked() {
		return false;
	}
	ui.input(|input| {
		input.events.iter().any(|event| {
			matches!(
				event,
				egui::Event::PointerButton {
					pos,
					button: egui::PointerButton::Primary,
					pressed: false,
					modifiers,
					..
				} if modifiers.shift && response.rect.contains(*pos)
			)
		})
	})
}

/// Height of every member list row, group header or person.
const MEMBER_ROW: f32 = 42.0;

/// A person row that has not arrived, where `member_rows` paints the 32px avatar inset 8px and
/// the name 12px after it. Status lines are optional, so only the name is drawn.
const PENDING_MEMBER: skeleton::Row = skeleton::Row {
	lines: 1,
	height: MEMBER_ROW,
	..skeleton::Row::PERSON
};

fn thread_member_rows<'a>(
	state: &'a State,
	list: &'a model::MemberList,
) -> Vec<(std::borrow::Cow<'a, model::MemberSlot>, Option<u64>)> {
	use std::borrow::Cow;
	let mut members: Vec<_> = list
		.slots
		.iter()
		.flatten()
		.filter_map(|slot| {
			let model::MemberSlot::Person(member) = slot else {
				return None;
			};
			let offline = !profiles::member_presence(state, member, list.guild)
				.0
				.is_some_and(|status| matches!(status, "online" | "idle" | "dnd"));
			let role = list
				.guild
				.and_then(|guild| state.member_roles(guild, member).0)
				.filter(|_| !offline);
			Some((slot, offline, role))
		})
		.collect();
	members.sort_by(|a, b| {
		a.1.cmp(&b.1).then_with(|| match (a.2, b.2) {
			(Some(a), Some(b)) => b.cmp_hierarchy(a),
			(Some(_), None) => std::cmp::Ordering::Less,
			(None, Some(_)) => std::cmp::Ordering::Greater,
			_ => std::cmp::Ordering::Equal,
		})
	});
	let mut rows = Vec::with_capacity(members.len() * 2);
	for group in members.chunk_by(|a, b| a.1 == b.1 && a.2.map(|r| r.id) == b.2.map(|r| r.id)) {
		let id = if group[0].1 {
			"offline".into()
		} else {
			group[0]
				.2
				.map_or_else(|| "online".into(), |role| role.id.to_string())
		};
		rows.push((
			Cow::Owned(model::MemberSlot::Group(id)),
			Some(group.len() as u64),
		));
		rows.extend(group.iter().map(|row| (Cow::Borrowed(row.0), None)));
	}
	rows
}

struct SubmittedEdit {
	channel: Id,
	message: Id,
	draft: String,
	content: String,
}

struct ProfileImage {
	generation: u64,
	attachment: model::Attachment,
	floor: attachments::Floor,
}

pub const DEFAULT_IDLE_TIMEOUT_SECS: u32 = 10 * 60;

#[derive(Default)]
pub struct MessagingUi {
	/// Interface tweaks switched on by enabled plugins.
	interface_tweaks: std::sync::Arc<std::collections::BTreeSet<extensions::InterfaceTweak>>,
	poll_creator: polls::Creator,
	/// The host can read a message aloud.
	pub speech_available: bool,
	/// Message text the host should read aloud.
	pub speech_requested: Option<String>,
	pub language: i18n::Language,
	forwarding: forwarding::ForwardDialog,
	pub convert_emoticons: bool,
	/// Turn bare clock times in outgoing messages into Discord timestamp references.
	pub send_time_timestamps: bool,
	/// Literal find/replace rules for outgoing text, outside code, in order.
	pub text_replace_rules: Vec<model::TextReplaceRule>,
	/// Also apply the replacement rules to edited messages.
	pub text_replace_on_edits: bool,
	/// Last refused rule-edit reason (translation key), until an edit is accepted.
	text_replace_rejection: Option<&'static str>,
	/// Strip the common indentation from fenced code blocks in outgoing messages.
	pub unindent_code_blocks: bool,
	/// Show account usernames beside (or instead of) display names in author rows.
	pub username_display: model::UsernameDisplay,
	/// Show desktop/mobile/web/VR device icons beside names.
	pub show_device_indicator: bool,
	/// Whether interface motion is off; the app resolves `System` and calls
	/// [`design::set_reduced_motion`].
	pub reduce_motion: model::ReduceMotion,
	/// Device preference: dragged height of a direct call, voice-only and with video; 0 fits it
	/// to the window.
	pub dm_call_heights: [u16; 2],
	/// Device preference: request a conversation's page while the pointer rests on it.
	pub preload_on_hover: bool,
	preload: preload::Preload,
	pub image_share_requested: Option<(u64, Id, Vec<model::ImageShare>, String)>,
	pub interaction_file_request: Option<String>,
	pub slash_file_request: Option<String>,
	pub slash_file_removal: Option<String>,
	pub slash_submitted_key: Option<u64>,
	interaction_components: components::Components,
	pub verification: VerificationUi,
	onboarding: onboarding::OnboardingUi,
	pub extensions: ExtensionUi,
	friends: friends::Friends,
	requests: message_requests::Requests,
	account_menu: account_menu::AccountMenu,
	pub own_presence: model::OwnPresence,
	/// When the custom status clears itself, in milliseconds since the Unix epoch. The
	/// deadline is local: Discord carries it in account settings, which this client does
	/// not write, so the host enforces it and republishes the cleared presence.
	pub own_presence_expires: Option<u64>,
	pub own_presence_changed: bool,
	pub own_presence_status: &'static str,
	group_menu: group_menu::GroupMenu,
	server_menu: server_menu::ServerMenu,
	channel_menu: channel_menu::ChannelMenu,
	community: community::ServerPages,
	pub channel_preferences: model::ChannelPreferences,
	pub channel_preferences_changed: bool,
	pub channel_preferences_loaded: bool,
	pub channel_preferences_load_pending: bool,
	pub channel_preferences_reload: bool,
	pub channel_preferences_save_pending: bool,
	pub channel_preferences_status: &'static str,
	/// Saved visits still need to reach this session's navigation memory.
	last_channels_seed: bool,
	last_channel_recorded: Option<Id>,
	join_server: join_server::JoinDialog,
	folder_ui: guild_folders::FolderUi,
	rail_cache: notifications::RailCache,
	composer_layout: composer_text::Layout,
	channel_cache: categories::Cache,
	/// Rows the server banner holds at the head of the channel list; zero without one.
	banner_rows: usize,
	/// The channel list's viewport and scroll offset as last drawn, for the banner riding it.
	channel_list_view: Option<(egui::Rect, f32)>,
	/// The channel-list row being dragged, as it looked when it was picked up.
	lifted_row: Option<drag::Lifted>,
	channel_move: Option<(Id, client_core::channel_actions::Action)>,
	search: search::SearchUi,
	settings: settings::Settings,
	server_settings: server_settings::Editor,
	server_icon_sequence: u64,
	server_emoji_sequence: u64,
	server_sticker_sequence: u64,
	server_file_sequence: u64,
	server_role_icon_sequence: u64,
	switcher: switcher::Switcher,
	focus_switched_composer: bool,
	#[cfg(feature = "demo")]
	preview_slash_commands: bool,
	switcher_frame: bool,
	archives: archives::ArchivesUi,
	active_threads: archives::ActiveThreads,
	split: split::Split,
	archive_parent: Option<Id>,
	thread_create: thread_create::ThreadCreateUi,
	new_message: new_message::NewMessageUi,
	forum: forum::ForumUi,
	scroll: scroll::Session,
	side_press: scroll::SidePress,
	timeline: timeline::TimelineView,
	edit_modified: Option<(Id, Id, bool)>,
	edit_undo_cleared: bool,
	edit_widget_id: Option<egui::Id>,
	edit_closed_channel: Option<Id>,
	avatars: avatars::Avatars,
	profile: profiles::ProfileSession,
	profile_image: Option<ProfileImage>,
	user_action: Option<user_menu::Action>,
	/// A context menu role change is in flight; its failure becomes a toast.
	menu_role_change: bool,
	/// A context menu group member removal in flight, by group and request; its failure
	/// becomes a toast.
	menu_group_removal: Option<(Id, u64)>,
	pending_mention: Option<Id>,
	contact_editor: contact_editor::ContactEditor,
	moderation: moderation::Moderation,
	member_nickname: member_nickname::MemberNickname,
	profile_link: Option<String>,
	/// The docked DM card's link awaiting confirmation, apart from the popout's.
	dm_profile_link: Option<String>,
	profile_formatted: markdown::FormatCache,
	pub reading_preferences: model::ReadingPreferences,
	/// Local render filters only; neither changes relationships nor service-side read state.
	pub hide_blocked_messages: bool,
	pub hide_ignored_messages: bool,
	/// Server tags stay in profiles and lists; this only leaves them out of message headers.
	pub hide_chat_server_tags: bool,
	/// How concealed spoiler images and videos appear in chat before the reader reveals them.
	pub spoiler_media_style: model::SpoilerMediaStyle,
	pub show_hidden_channels: bool,
	pub text_sizes: model::TextSizes,
	/// Custom emoji that need Nitro stay out of `:` suggestions and are locked in pickers.
	pub hide_nitro_emojis: bool,
	/// Profile cosmetics shown on this device; hidden ones are not downloaded.
	pub cosmetics: model::CosmeticPreferences,
	/// Disk budgets and retention for downloaded images.
	pub image_cache: model::CachePreferences,
	/// Clock style for message times.
	pub time_format: model::TimeFormat,
	/// First-run setup still to show; the desktop restores and persists it.
	pub setup_pending: bool,
	setup_step: usize,
	/// Latest disk use of the media and shared-artwork caches, once measured.
	pub image_cache_usage: Option<[model::CacheUsage; 2]>,
	/// An image cache partition the owner asked to empty; the desktop consumes it.
	pub clear_image_cache: Option<model::CachePartition>,
	pub hide_title_bar: bool,
	/// Active graphics driver requires the native OS title bar for this launch (not persisted).
	pub native_title_bar_required: bool,
	pub hide_window_decorations: bool,
	pub custom_title_bar: bool,
	/// Hides the server icon column left of the channel list. Stored inverted on disk as
	/// `show_server_list`, so a default `MessagingUi` shows the rail.
	pub hide_server_list: bool,
	pub custom_font: fonts::Settings,
	/// Which GPU renders the window; the running adapter only changes on restart.
	pub gpu_preference: model::GpuPreference,
	/// Preferred graphics API on next launch.
	pub graphics_api: model::GraphicsApi,
	/// API requested when the running renderer started; reports name it, not a pending edit.
	pub startup_graphics_api: model::GraphicsApi,
	/// APIs compiled for this platform, populated by the desktop without probing drivers.
	pub available_graphics_apis: Vec<model::GraphicsApi>,
	pub graphics_api_env_override: bool,
	/// Device preference: repaint every display refresh while focused, so variable refresh rate
	/// displays hold one rate instead of flickering.
	pub steady_refresh_rate: bool,
	/// The desktop found a display with G-SYNC on, which follows this window's uneven redraws.
	pub gsync_detected: bool,
	/// The one-time offer to turn `steady_refresh_rate` on was answered; the desktop persists it.
	pub steady_refresh_prompted: bool,
	/// Adapter currently in use, shown next to the preference for bug reports.
	pub gpu_adapter: String,
	/// Applied device-local proxy and DPI bypass settings; saved with app preferences.
	pub network_bypass: model::NetworkBypass,
	/// Settings > Network edits these until Apply.
	pub network_draft: model::NetworkBypass,
	/// Set by Apply; the desktop validates the draft and applies it.
	pub network_apply: bool,
	/// Fluent ID of why the last Apply was rejected or routing is unavailable.
	pub network_error: Option<&'static str>,
	/// Latest Auto check.
	pub network_probe: Option<model::network_bypass::Probe>,
	/// Set by "Check again".
	pub network_recheck: bool,
	pub network_auth: crate::proxy_auth::Form,
	pub reading_status: &'static str,
	pub reading_save_requested: bool,
	pub minimize_to_tray: bool,
	pub tray_available: bool,
	pub tray_status: &'static str,
	pub startup_enabled: bool,
	pub startup_minimized: bool,
	pub startup_available: bool,
	pub startup_busy: bool,
	pub startup_status: &'static str,
	pub startup_disable_requested: bool,
	pub discord_activity_sharing: Option<bool>,
	pub discord_activity_sharing_busy: bool,
	pub discord_activity_sharing_retry: bool,
	/// false checks the account setting; true explicitly enables it.
	pub discord_activity_sharing_request: Option<bool>,
	pub share_game_activity: bool,
	pub own_game: Option<String>,
	pub game_activity_status: &'static str,
	/// Edited on the Registered Games page; the desktop app persists and applies the list.
	pub registered_games: Vec<model::registered_games::RegisteredGame>,
	/// The game the local process scan reports while activity sharing is on.
	pub running_game: Option<model::registered_games::RunningGame>,
	/// Set by "Add it!"; the desktop app answers in `running_processes`.
	pub running_processes_request: bool,
	pub running_processes: Option<Vec<String>>,
	/// Spell checking of the composer; the desktop app loads dictionaries and saves settings.
	pub spelling: spelling::Spelling,
	reading_sidebar_applied: Option<u16>,
	reading_sidebar_constrained: bool,
	reading_zoom_pending: bool,
	/// Slider value while the pointer is still down; zoom is applied on release so the
	/// slider does not rescale under the cursor mid-drag.
	reading_zoom_draft: Option<u16>,
	friend_removal: Option<(u64, model::User)>,
	user_direct: Option<user_direct::Pending>,
	members_narrow_open: bool,
	/// Only the open member request's revealed prefix; member data stays in the bounded core cache.
	member_extent: Option<((u64, Id, u64), usize)>,
	guild: Option<Id>,
	navigation_channel: Option<Id>,
	/// The conversation the panes beside it were last laid out for.
	sheet_channel: Option<Id>,
	pub logout_requested: bool,
	/// Accounts remembered on this device, most recently used first.
	pub accounts: Vec<model::SavedAccount>,
	/// Switch to this saved account; the host ends the session and reads its saved token.
	pub switch_account_requested: Option<Id>,
	/// End the session and return to the sign-in screen to remember one more account.
	pub add_account_requested: bool,
	/// Drop one saved account: its token, cached history and drafts.
	pub forget_account_requested: Option<Id>,
	pub reconnect_requested: bool,
	pub draft_changes: Vec<Id>,
	pub draft_restore_pending: bool,
	/// The reply target's author, kept while that message leaves the loaded window.
	reply_author: Option<(Id, String)>,
	pub attachment: Option<(String, u64)>,
	pub attachment_files: Vec<(String, u64)>,
	pub remove_attachment_index: Option<usize>,
	/// Downscaled pixels per selected file (`None` for non-images), produced off the render thread.
	pub attachment_previews: Vec<Option<std::sync::Arc<egui::ColorImage>>>,
	/// GPU copies of `attachment_previews`, keyed by the pixel buffer they were uploaded from.
	attachment_textures: Vec<Option<(usize, egui::TextureHandle)>>,
	/// Staged file the user opened full size; the app decodes it into `attachment_view_image`.
	pub attachment_view_open: Option<usize>,
	/// Stable upload selection keys, in the same order as `attachment_files`.
	pub attachment_keys: Vec<u64>,
	/// Spoiler state in selection order, projected from the native upload sources.
	pub attachment_spoilers: Vec<bool>,
	pub attachment_spoiler_requests: std::collections::BTreeMap<u64, bool>,
	attachment_view_file: Option<(String, u64, Option<u64>)>,
	pub attachment_view_image: Option<(usize, Option<std::sync::Arc<egui::ColorImage>>)>,
	/// Conversation the open viewer belongs to, so switching leaves it behind.
	attachment_view_scope: Option<(u64, Option<Id>)>,
	/// GPU copy of the full-size decode above.
	attachment_view_texture: Option<(usize, egui::TextureHandle)>,
	pub attach_requested: bool,
	pub host_attachment_requested: Option<usize>,
	pub attachment_paste_requested: Option<AttachmentPaste>,
	pub pasted_text: Option<(Id, egui::Id, String)>,
	paste_key_handled: bool,
	/// The profile card docked beside a direct message, with its own footer draft.
	dm_profile: profiles::ProfileSession,
	/// A text field whose context menu asked to paste.
	menu_paste: Option<egui::Id>,
	pasted_text_frame: Option<u64>,
	pub remove_attachment_requested: bool,
	pub cancel_upload_requested: bool,
	pub upload_busy: bool,
	/// A message upload from another channel is still running; it owns the pending-upload entry.
	pub upload_sent_elsewhere: bool,
	/// New attachments cannot be selected right now. Loading files and an upload in flight
	/// do not set this: further files join the composer and sending waits instead.
	pub attach_busy: bool,
	/// Selected files still being inspected; shown as loading tiles in the upload tray.
	pub attachment_loading: usize,
	pub external_upload: external_upload::ExternalUpload,
	/// Transient problem and progress notices. Nothing here outlives its deadline.
	pub toasts: toasts::Toasts,
	/// Session generation and startup warnings already stated in a toast.
	startup_warnings_toasted: (u64, model::account::Warnings),
	pending_upload: Option<pending::Upload>,
	pub clear_cache_requested: bool,
	pub voice_available: bool,
	pub voice_switch_ready: bool,
	voice_switch: Option<voice::CallSwitch>,
	pub screen: screen::ScreenUi,
	pub voice_camera_available: bool,
	pub voice_camera_status: &'static str,
	pub voice_cameras: Vec<(String, String)>,
	pub voice_camera_device: Option<String>,
	pub voice_camera_rate: model::voice_settings::CameraFrameRate,
	pub voice_refresh_cameras: bool,
	pub voice_camera_device_status: &'static str,
	pub voice_camera_devices_loading: bool,
	pub voice_camera_preview: Option<egui::TextureHandle>,
	pub camera_test_requested: bool,
	pub camera_test_available: bool,
	pub camera_test_status: &'static str,
	/// Why the settings preview button is disabled, shown on hover. Empty when it is not.
	pub camera_test_blocked: &'static str,
	pub camera_test_texture: Option<egui::TextureHandle>,
	/// Decoded remote cameras by user; the desktop owns, bounds and replaces the textures.
	pub voice_remote_video: Vec<(Id, egui::load::SizedTexture)>,
	/// Latest picture of the screen share this device chose to watch; desktop-owned texture.
	pub voice_streams: [WatchedStream; client_core::voice::MAX_WATCHED_STREAMS],
	/// Session-only stream playback level; unset is 100%. Mute preserves the level.
	voice_stream_volume: Option<u16>,
	voice_stream_muted: bool,
	/// Enlarged stage tile; cleared when it stops showing video or on Escape.
	pub voice_focus: Option<voice::StageFocus>,
	/// Screen share currently owning the client surface, its prior window mode and focus target.
	voice_fullscreen: Option<(voice::StageFocus, egui::Context, bool, egui::Id)>,
	/// Native window transition for the desktop to apply after this UI frame.
	voice_fullscreen_request: Option<bool>,
	/// Whether the other participants stay visible as a strip under the enlarged tile.
	pub voice_focus_participants: bool,
	/// How far the call stage's hover chrome (and tile name badges) has faded out: 0 shown.
	voice_chrome_hidden: f32,
	/// Session-only visibility of the selected guild voice channel's chat.
	pub voice_chat_open: bool,
	pub(crate) stage_ui: voice::StageUiState,
	watch_request: Option<voice::WatchRequest>,
	/// Profiles visible boxed tiles asked to preload this frame.
	tile_profile_requests: Vec<Id>,
	/// Last participant the tile preload sweep attempted, so the next wait expires
	/// into the next participant rather than restarting at the first.
	tile_profile_last: Option<Id>,
	ring_request: Option<(Id, u64, Id, bool)>,
	voice_moderation: Option<(Id, Id, Id, model::server_admin::VoiceChange)>,
	stream_preview_open: Option<((Id, Id, Id), u64)>,
	stream_preview_hover: Option<((Id, Id, Id), egui::Rect)>,
	stream_preview_request: Option<(Id, Id, Id)>,
	stream_preview_watch: Option<(Id, Id)>,
	/// Guild voice channel double-clicked in the channel list, joined after selection applies.
	voice_join: Option<Id>,
	/// The interface a granted plugin last asked to show in place of the main panes.
	plugin_interface: Option<std::sync::Arc<interface_ui::PluginInterface>>,
	/// The chat window channel the plugin interface last opened through selection.
	interface_chat: Option<Id>,
	/// The page a page control (Friends/Messages) opened in place of the plugin layout's tree
	/// and window.
	interface_page: interface_ui::InterfacePage,
	pub voice_inputs: Vec<(String, String)>,
	pub voice_outputs: Vec<(String, String)>,
	pub voice_input: Option<String>,
	pub voice_output: Option<String>,
	pub voice_gain: VoiceGain,
	voice_user_volumes: Option<Box<[(u64, u16); 64]>>,
	/// Speakers silenced on this device only; never sent to Discord.
	voice_user_muted: Vec<u64>,
	pub voice_refresh_devices: bool,
	pub voice_device_status: &'static str,
	pub voice_microphone_unavailable: bool,
	/// The running call or microphone test moved automatic suppression to RNNoise.
	pub voice_suppression_fell_back: bool,
	pub voice_push_to_talk: bool,
	/// Inverse of the saved "confirm before switching calls" setting, so a default-constructed
	/// view keeps asking.
	pub skip_call_switch_confirmation: bool,
	/// Device-local voice intent, retained between calls and restarts.
	pub voice_muted: bool,
	pub voice_deafened: bool,
	pub voice_processing: model::voice_settings::VoiceProcessing,
	pub voice_microphone_quality: model::voice_settings::MicrophoneQuality,
	pub voice_preview_requested: bool,
	pub voice_preview_level: Option<f32>,
	pub voice_preview_status: &'static str,
	/// Device-local application shortcuts; the desktop host mirrors the global binding.
	pub keybinds: model::Keybinds,
	keybind_capture: Option<crate::keybinds::CaptureTarget>,
	pub global_keybind_status: &'static str,
	/// Server folders the owner left open; restored from device preferences at startup.
	pub expanded_folders: Vec<u64>,
	pub voice_ptt_active: bool,
	pub voice_ptm_active: bool,
	/// Push-to-talk and push-to-mute chords held in the focused window, with the frame they were
	/// read in. Kept by chord, so editing the bindings never moves a hold onto another chord.
	voice_held_chords: [(u64, Vec<model::KeyChord>); 2],
	/// Keyboard chords whose key was pressed or held while a widget took keyboard input. They
	/// stay typing until the key is released, so leaving the widget never starts a hold.
	voice_typed_chords: [Vec<model::KeyChord>; 2],
	pub voice_privacy_code: Option<String>,
	pub voice_latency: VoiceLatency,
	/// Latest media activity, capped at 64 IDs (512 bytes) by the voice host.
	pub voice_speaking: Vec<Id>,
	pub notifications_enabled: bool,
	/// Show as Idle after the account's idle timeout of system inactivity, or on lock.
	pub auto_idle: bool,
	/// Idle timeout in seconds from the account, not saved locally; 0 until read (see
	/// `idle_timeout`).
	pub idle_timeout_secs: u32,
	/// Short hint when the timeout could not be saved to the account; display only.
	pub idle_timeout_status: &'static str,
	/// Set while system inactivity shows this session as Idle; display only, never saved.
	pub auto_idle_active: bool,
	pub notification_options: model::notification_preferences::Device,
	pub notification_preview: Option<model::notification_preferences::Sound>,
	pub notification_sound_status: &'static str,
	pub notification_test_available: bool,
	pub notification_test_requested: bool,
	pub notification_status: &'static str,
	pub storage_status: &'static str,
	/// Release channel and version shown in the title bar.
	pub build: design::Build,
	pub updates: updates::Updates,
	pub updates_save_failed: bool,
	/// The owner's diagnostic log level; the desktop host applies and persists it.
	pub diagnostics_log: diagnostics::Level,
	/// True when the log folder could not be written, so the page explains instead of promising.
	pub diagnostics_log_failed: bool,
	/// The file the log actually appends to, named under the level so a report can be found.
	pub diagnostics_log_path: Option<String>,
	/// True when the system refused to open the log folder; the host copied its path instead.
	pub diagnostics_log_open_failed: bool,
	/// Set by the page's save button; the host writes one report file and names it here.
	pub diagnostics_save_requested: bool,
	/// The report file the host last wrote, shown under the button so it can be attached.
	pub diagnostics_saved_path: Option<String>,
	/// Set by the page's button; the host opens the folder and clears it.
	pub open_log_folder_requested: bool,
	/// Header pin button rect while the pins popout is open.
	pins_anchor: Option<egui::Rect>,
	editing: Option<(Id, Id, String)>,
	composer_edit: Option<(Id, Id)>,
	edit_sent: Option<SubmittedEdit>,
	deleting: Option<(Id, Id)>,
	clearing_embeds: Option<(Id, Id)>,
	ime_active: bool,
	/// The composer's widget id this frame while it holds focus and could take Escape; the
	/// one field that may hold focus when Escape returns to the present.
	composer_escape_frame: Option<egui::Id>,
	/// End-of-previous-frame snapshot (see `end_frame_snapshot`): keyboard focus and a chat
	/// selection.
	focus_prev_frame: Option<egui::Id>,
	selection_prev_frame: bool,
	/// A visible call stage cleared its enlarged tile on Escape during this frame.
	tile_focus_escape_frame: bool,
	/// A middle-click autoscroll was driving at the end of the previous frame; its Escape
	/// (seen, not consumed, so dialogs keep first claim) only stops the drive.
	drive_prev_frame: bool,
	/// The channel whose timeline was painted this frame: Escape only acts on it.
	conversation_shown: Option<Id>,
	/// A popup or menu was open when the frame began, so its Escape was not for the chat.
	popup_open_frame: bool,
	/// A composer picker pick returns focus to the draft next frame, once its click is over.
	refocus_composer: bool,
	/// The one draft undo history held by the composer.
	composer_undo: Option<(u64, Id, egui::Id)>,
	/// Enter the input method passed on after finishing a composition, replayed next frame.
	ime_enter: Option<egui::Event>,
	/// The composer claimed Tab last frame, so egui left it in the input for a suggestion menu.
	composer_claims_tab: bool,
	mention_menu: mentions::Menu,
	timestamp_picker: timestamp_picker::Picker,
	slash_commands: slash_commands::Menu,
	slash_direct: Option<slash_builtin::PendingMessage>,
	mention_lookup: member_search::Search,
	emoji_picker: emoji_picker::Picker,
	reaction_picker: emoji_picker::Picker,
	/// Set when the user picks a theme preset; the host persists it.
	pub theme_variant_changed: Option<design::Variant>,
	pub primary_color: Option<[u8; 3]>,
	pub transparency_blur: bool,
	pub transparency: u8,
	pub blur: u8,
}

/// Servers in rail order: ones not yet in folder settings first, then each folder's servers,
/// whether or not the folder is expanded.
fn server_order(state: &State) -> Vec<Id> {
	let foldered: Vec<Id> = state
		.guild_folders
		.iter()
		.flat_map(|settings| &settings.folders)
		.flat_map(|folder| folder.guild_ids.iter().copied())
		.filter(|id| state.guild(*id).is_some())
		.collect();
	state
		.guilds
		.iter()
		.map(|guild| guild.id)
		.filter(|id| !foldered.contains(id))
		.chain(foldered.iter().copied())
		.collect()
}

/// Discord's notice in place of the composer for a server-level hold.
fn composer_block_text(block: client_core::onboarding::ComposeBlock) -> String {
	use client_core::onboarding::ComposeBlock as B;
	let minutes =
		|key, minutes: i64| crate::i18n::translate_args(key, &[("minutes", &minutes.to_string())]);
	match block {
		B::Timeout { .. } => crate::i18n::translate("lib-composer-timed-out"),
		B::Phone => crate::i18n::translate("lib-composer-verify-phone"),
		B::Email => crate::i18n::translate("lib-composer-verify-email"),
		B::AccountAge { .. } => minutes("lib-composer-account-age", B::ACCOUNT_AGE_MINUTES),
		B::MemberAge { .. } => minutes("lib-composer-member-age", B::MEMBER_AGE_MINUTES),
	}
}
/// `HH:MM:SS` like Discord's timer; hours keep counting past a day for long timeouts.
fn countdown(seconds: i64) -> String {
	format!(
		"{:02}:{:02}:{:02}",
		seconds / 3600,
		seconds / 60 % 60,
		seconds % 60
	)
}

/// Context strip (reply/edit) drawn as the rounded top of the composer block.
fn composer_cap(
	ui: &mut egui::Ui,
	colors: &design::Palette,
	add_contents: impl FnOnce(&mut egui::Ui),
) -> egui::Rect {
	design::glass_frame(
		ui,
		design::mix(colors.raised, colors.base, 0.45),
		egui::Margin {
			left: 16,
			right: 8,
			top: 5,
			bottom: 5,
		},
	)
	.corner_radius(egui::CornerRadius {
		nw: 8,
		ne: 8,
		sw: 0,
		se: 0,
	})
	.show(ui, |ui| {
		ui.set_min_width((ui.available_width()).max(0.0));
		ui.horizontal(|ui| add_contents(ui));
	})
	.response
	.rect
}

fn mention_switch(ui: &mut egui::Ui, colors: &design::Palette, on: &mut bool) {
	let font = egui::FontId::new(12.0, design::semibold_family(ui.ctx()));
	let padding = egui::vec2(6.0, 3.0);
	let hit = ui
		.painter()
		.layout_no_wrap("@ OFF".to_owned(), font.clone(), colors.muted)
		.size()
		+ 2.0 * padding;
	let (rect, mut response) = ui.allocate_exact_size(hit, egui::Sense::click());
	if response.clicked() {
		*on = !*on;
		response.mark_changed();
	}
	let label = if *on { "@ ON" } else { "@ OFF" };
	let color = if *on { colors.link } else { colors.muted };
	let hover = if *on {
		"Click to disable pinging the original author."
	} else {
		"Click to enable pinging the original author."
	};
	if response.hovered() || response.has_focus() {
		ui.painter().rect_filled(rect, 6, colors.hover);
	}
	let galley = ui.painter().layout_no_wrap(label.to_owned(), font, color);
	ui.painter()
		.galley(rect.center() - galley.size() / 2.0, galley, color);
	response.widget_info(|| {
		egui::WidgetInfo::selected(
			egui::Role::CheckBox,
			ui.is_enabled(),
			*on,
			crate::i18n::translate("lib-mention-switch-ping-the-original-author"),
		)
	});
	response.on_hover_text(hover);
}

enum MentionWrite {
	Inserted,
	DidNotFit,
}

/// Conservative width of the nightly/dev build pill: its glyph, label and a long version
/// string, wider than the widest pill it draws.
const BUILD_BADGE_ROOM: f32 = 250.0;
/// Conservative width of the offline-preview pill in the title bar.
const OFFLINE_BADGE_ROOM: f32 = 120.0;

/// What an empty composer says it writes to.
pub(crate) fn composer_hint(state: &State, channel: Id) -> String {
	let Some(known) = state.channel(channel) else {
		return crate::i18n::translate("composer-placeholder");
	};
	let (key, name) = match known.kind {
		10..=12 => ("composer-placeholder-thread", known.name.as_str()),
		// Voice chats are named without the text channel's number sign.
		2 | 13 => ("composer-placeholder-voice", known.name.as_str()),
		_ if known.guild.is_some() => ("composer-placeholder-channel", known.name.as_str()),
		_ => (
			"composer-placeholder-direct",
			state.conversation_name(known),
		),
	};
	let argument = if key == "composer-placeholder-direct" {
		"name"
	} else {
		"channel"
	};
	crate::i18n::translate_args(key, &[(argument, name)])
}

impl MessagingUi {
	pub fn interaction_modal_id(&self) -> Option<Id> {
		self.interaction_components.modal_id()
	}
	pub fn set_slash_files(&mut self, custom_id: &str, files: Vec<(usize, String)>) {
		self.slash_commands.set_files(custom_id, files);
	}
	pub fn slash_active_key(&self) -> Option<u64> {
		self.slash_commands.active_key()
	}
	pub fn take_slash_submitted_key(&mut self) -> Option<u64> {
		self.slash_submitted_key.take()
	}
	pub fn slash_file_removal(&mut self) -> Option<String> {
		self.slash_commands.file_removal.take()
	}
	pub fn set_interaction_files(&mut self, custom_id: &str, files: Vec<(usize, String)>) {
		self.interaction_components.set_files(custom_id, files);
	}

	/// Feed the frame's middle button before `show`. Never fed means never pressed.
	/// A bound middle button, or autoscroll turned off for paste, cancels any active
	/// drive instead of stranding it latched with no press left to stop it.
	pub fn middle_button(&mut self, middle: scroll::Middle) {
		if self.button_claimed(egui::PointerButton::Middle) || self.middle_click_pastes() {
			self.scroll.cancel();
		} else {
			self.scroll.middle(middle);
		}
	}

	/// Feed mouse 4 / mouse 5 edge presses before `show`. Flags OR so a second feed cannot clear a press.
	pub fn side_buttons(&mut self, side: scroll::SidePress) {
		self.side_press.back |= side.back;
		self.side_press.forward |= side.forward;
	}

	fn drain_side_press(&mut self) -> scroll::SidePress {
		let press = self.side_press;
		self.side_press = scroll::SidePress::default();
		press
	}

	/// True while a drive or a text selection drag needs the cursor position, including
	/// outside the window.
	pub fn tracking_pointer(&self, ctx: &egui::Context) -> bool {
		self.scroll.tracking() || select::dragging(ctx)
	}

	/// Returns whether the configured push-to-talk chord is held in the focused window.
	pub fn push_to_talk_down(&mut self, ctx: &egui::Context) -> bool {
		self.voice_hold_down(ctx, model::KeybindAction::PushToTalk)
	}

	/// Returns whether the configured push-to-mute chord is held in the focused window.
	pub fn push_to_mute_down(&mut self, ctx: &egui::Context) -> bool {
		self.voice_hold_down(ctx, model::KeybindAction::PushToMute)
	}

	/// Text entry suppresses held keys, but a held mouse button is never typing. A key typed
	/// into a widget stays typing until it is released, so it never holds without a new press
	/// once the widget loses focus. A chord held
	/// last frame keeps holding under extra modifiers (Alt+Tab); any other press, including one
	/// during the release delay, must match its chord exactly. A frame this was not asked in,
	/// such as one outside a call, may have hidden a release, so it ends every hold. As in the
	/// global poller, a chord of another active global action on the same key with more
	/// modifiers wins a fresh press, and one of the other hold action takes a running hold
	/// over, so Ctrl over a held push-to-mute button hands over to a Ctrl+button push-to-talk.
	/// A toggle fires only on its own press, which a key already down never gives, so it never
	/// takes a hold over. Push-to-talk counts only while that mode is on.
	fn voice_hold_down(&mut self, ctx: &egui::Context, action: model::KeybindAction) -> bool {
		let slot = usize::from(action == model::KeybindAction::PushToMute);
		let frame = ctx.cumulative_frame_nr();
		let (read, mut previous) = std::mem::take(&mut self.voice_held_chords[slot]);
		if read + 1 < frame {
			previous.clear();
		}
		let mut typed = std::mem::take(&mut self.voice_typed_chords[slot]);
		let wants_keyboard = ctx.egui_wants_keyboard_input();
		// Raw focus follows the window even when a hidden window runs no UI pass, which would
		// otherwise keep the last visible frame's key state.
		let held: Vec<model::KeyChord> = ctx.input(|input| {
			if !input.raw.focused {
				typed.clear();
				return Vec::new();
			}
			// A key typed into a widget stays typing until it is released, so a key held
			// across the widget losing focus needs a new press to hold.
			typed.retain(|chord| crate::keybinds::still_down(input, chord));
			if wants_keyboard {
				for chord in self.keybinds.chords(action) {
					if !model::keybinds::is_mouse_button(&chord.key)
						&& crate::keybinds::still_down(input, chord)
						&& !typed.contains(chord)
					{
						typed.push(chord.clone());
					}
				}
			}
			let outranked = |chord: &model::KeyChord, holding: bool| {
				model::KeybindAction::ALL
					.into_iter()
					.filter(|other| {
						*other != action
							&& other.is_global()
							&& (self.voice_push_to_talk
								|| *other != model::KeybindAction::PushToTalk)
							&& (!holding
								|| matches!(
									other,
									model::KeybindAction::PushToTalk
										| model::KeybindAction::PushToMute
								))
					})
					.flat_map(|other| self.keybinds.chords(other))
					.any(|other| {
						other.key == chord.key
							&& other.modifiers.count_ones() > chord.modifiers.count_ones()
							&& crate::keybinds::down(input, other, false)
					})
			};
			self.keybinds
				.chords(action)
				.filter(|chord| {
					// A release within this frame makes the press fresh for priority as well.
					let holding =
						previous.contains(chord) && crate::keybinds::continues(input, chord);
					(!wants_keyboard || model::keybinds::is_mouse_button(&chord.key))
						&& !typed.contains(chord)
						&& crate::keybinds::down(input, chord, holding)
						&& !outranked(chord, holding)
				})
				.cloned()
				.collect()
		});
		let down = !held.is_empty();
		self.voice_held_chords[slot] = (frame, held);
		self.voice_typed_chords[slot] = typed;
		down
	}

	/// Middle-click pastes the primary selection into text fields instead of autoscrolling.
	pub fn middle_click_pastes(&self) -> bool {
		// A binding on the middle button runs its action without also pasting into the draft.
		!self.reading_preferences.middle_click_autoscroll
			&& !self.button_claimed(egui::PointerButton::Middle)
	}

	/// Whether a binding claims `button`, or a capture may, instead of its built-in role. egui
	/// sees presses of mouse 3–5 only then; otherwise the host strips them for autoscroll and
	/// history navigation.
	pub fn button_claimed(&self, button: egui::PointerButton) -> bool {
		self.keybind_capture.is_some()
			|| model::KeybindAction::ALL.into_iter().any(|action| {
				self.keybinds
					.chords(action)
					.any(|chord| crate::keybinds::button_from_name(&chord.key) == Some(button))
			})
	}

	/// Returns focused-window mute/deafen presses whose chord is not registered globally.
	/// `registered_globally` answers per chord, so a focused custom chord still works while
	/// only the built-in modifier chord is owned by the native registrar. While a text field has
	/// focus only chords that cannot type text fire, so the default Ctrl+Shift+M still mutes.
	pub fn voice_toggle_pressed(
		&self,
		ctx: &egui::Context,
		registered_globally: impl Fn(model::KeybindAction, &model::KeyChord) -> bool,
	) -> u8 {
		// A row recording a shortcut reads this frame's keys after this runs, so leave them to it.
		if self.keybind_capture.is_some() || !ctx.input(|input| input.raw.focused) {
			return 0;
		}
		let wants_keyboard = ctx.egui_wants_keyboard_input();
		ctx.input_mut(|input| {
			let mut toggles = 0;
			if self
				.keybinds
				.chords(model::KeybindAction::ToggleMute)
				.any(|chord| {
					!registered_globally(model::KeybindAction::ToggleMute, chord)
						&& (!wants_keyboard || crate::keybinds::works_while_typing(chord))
						&& crate::keybinds::pressed(input, chord)
				}) {
				toggles |= 1;
			}
			if self
				.keybinds
				.chords(model::KeybindAction::ToggleDeafen)
				.any(|chord| {
					!registered_globally(model::KeybindAction::ToggleDeafen, chord)
						&& (!wants_keyboard || crate::keybinds::works_while_typing(chord))
						&& crate::keybinds::pressed(input, chord)
				}) {
				toggles |= 2;
			}
			toggles
		})
	}

	/// Pending profile picture selection: (generation, own user, editor revision).
	pub fn take_profile_picture_request(&mut self) -> Option<(u64, Id, u64)> {
		self.settings.editor.avatar_request.take()
	}
	pub fn accept_profile_picture(
		&mut self,
		ctx: &egui::Context,
		request: (u64, Id, u64),
		result: Result<Option<(String, egui::ColorImage)>, &'static str>,
	) {
		if let Err(error) = self.settings.editor.accept_avatar(ctx, request, result) {
			self.toasts.push(design::Level::Error, error);
		}
	}
	pub fn take_group_icon_request(&mut self) -> Option<(u64, Id, u64)> {
		self.group_menu.icon_request.take()
	}
	pub fn accept_group_icon(
		&mut self,
		ctx: &egui::Context,
		request: (u64, Id, u64),
		result: Result<Option<(String, egui::ColorImage)>, &'static str>,
	) {
		self.group_menu.accept_icon(ctx, request, result);
	}
	pub fn take_create_server_icon_request(&mut self) -> Option<(u64, Id, u64)> {
		self.join_server.take_icon_request()
	}
	pub fn accept_create_server_icon(
		&mut self,
		ctx: &egui::Context,
		request: (u64, Id, u64),
		result: Result<Option<(String, egui::ColorImage)>, &'static str>,
	) {
		self.join_server.accept_icon(ctx, request, result);
	}
	pub fn timeline_reflows(&self) -> (u64, u64) {
		(
			self.timeline.reflow_frames,
			self.timeline.consecutive_reflows,
		)
	}
	/// Fixture-only: keep the synthetic slash picker visible without window focus.
	#[cfg(feature = "demo")]
	pub fn preview_slash_commands(&mut self) {
		self.preview_slash_commands = true;
	}
	/// Fixture-only: show the forum list as `layout`.
	#[cfg(feature = "demo")]
	pub fn preview_forum_layout(&mut self, layout: model::forum::Layout) {
		self.forum.preview_layout(layout);
	}
	/// Fixture-only: open the settings dialog of `channel` at startup.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_channel_settings(&mut self, channel: Id, generation: u64) {
		self.channel_menu.preview_settings(channel, generation);
	}
	#[cfg(feature = "demo")]
	pub fn preview_channel_creation(&mut self, channel: Id, generation: u64) {
		self.channel_menu.preview_creation(channel, generation);
	}
	/// Fixture-only: filter the forum list by `tags`, optionally with the post composer open.
	#[cfg(feature = "demo")]
	pub fn preview_forum(&mut self, forum: Id, tags: &[Id], draft: Option<&str>) {
		self.forum.preview(forum, tags, draft);
	}
	/// Fixture-only: open the server invite dialog at startup, as the rail menu would.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_server_invite(&mut self, state: &mut State, guild: Id) {
		if let Some(channel) = state.invite_channel(guild) {
			self.guild = Some(guild);
			self.server_menu.open_invite(state, guild, channel);
		}
	}
	/// Fixture-only: open the Threads dialog for `parent` at startup, as the header control would.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_threads(&mut self, parent: Id) {
		self.archive_parent = Some(parent);
	}
	/// Fixture-only entry point: opens People and the profile card for `user` as if clicked.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_profile(&mut self, user: model::User) {
		self.members_narrow_open = true;
		self.profile.command_open(user);
	}
	/// Fixture-only entry point: the profile popout alone, beside a docked member list.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_profile_popout(&mut self, user: model::User) {
		self.profile.command_open(user);
	}
	/// Fixture-only entry point: a profile card with its badge directory (focused on
	/// `selected`) or, without one, the account's customize menu at `anchor`.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_badges(&mut self, user: model::User, selected: Option<u32>, anchor: egui::Pos2) {
		let id = user.id;
		self.profile.command_open(user);
		self.profile.preview_badges(id, selected, anchor);
	}
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_full_profile(&mut self, user: model::User) {
		self.profile.open_full(user);
	}
	/// Fixture-only entry point: opens a profile card and its anchored server tag info popout.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_guild_tag(
		&mut self,
		user: model::User,
		tag: model::ClanTag,
		anchor: egui::Rect,
	) {
		self.profile.command_open(user);
		self.profile.preview_guild_tag(tag, anchor);
	}
	/// Fixture-only entry point: opens the emoji popout as if the composer button was clicked.
	/// Fixture-only entry point: stage a synthetic attachment as if it had been selected.
	/// Repeated calls build up a batch, like choosing several files.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_attachment(
		&mut self,
		filename: &str,
		bytes: u64,
		preview: Option<egui::ColorImage>,
	) {
		if self.attachment.is_none() {
			self.attachment = Some((filename.to_owned(), bytes));
		}
		self.attachment_files.push((filename.to_owned(), bytes));
		self.attachment_spoilers
			.push(filename.starts_with("SPOILER_"));
		self.attachment_previews
			.resize(self.attachment_files.len() - 1, None);
		self.attachment_previews
			.push(preview.map(std::sync::Arc::new));
	}
	/// Every selected file; older callers and tests may stage only the first one.
	fn selected_files(&self) -> Vec<(String, u64)> {
		if self.attachment_files.is_empty() {
			self.attachment.iter().cloned().collect()
		} else {
			self.attachment_files.clone()
		}
	}
	fn toggle_attachment_spoiler(&mut self, index: usize, file_count: usize) {
		self.attachment_spoilers.resize(file_count, false);
		let spoiler = &mut self.attachment_spoilers[index];
		*spoiler = !*spoiler;
		if let Some(key) = self.attachment_keys.get(index) {
			self.attachment_spoiler_requests.insert(*key, *spoiler);
		}
	}
	/// Textures for `attachment_previews`, uploaded once per pixel buffer and reused per frame.
	fn attachment_textures(&mut self, ctx: &egui::Context) -> Vec<Option<egui::TextureHandle>> {
		let count = self.selected_files().len();
		self.attachment_textures.resize(count, None);
		(0..count)
			.map(|index| {
				let image = self.attachment_previews.get(index).cloned().flatten();
				let Some(image) = image else {
					self.attachment_textures[index] = None;
					return None;
				};
				let key = std::sync::Arc::as_ptr(&image) as usize;
				if self.attachment_textures[index]
					.as_ref()
					.is_none_or(|(k, _)| *k != key)
				{
					let handle = ctx.load_texture(
						format!("attachment-preview-{index}"),
						egui::ImageData::Color(image),
						egui::TextureOptions::LINEAR,
					);
					self.attachment_textures[index] = Some((key, handle));
				}
				self.attachment_textures[index]
					.as_ref()
					.map(|(_, handle)| handle.clone())
			})
			.collect()
	}
	/// Clears a viewer whose conversation or selected file changed, before requesting a decode.
	pub fn validate_attachment_view(&mut self, state: &State) {
		let valid = self.attachment_view_open.is_some_and(|index| {
			self.attachment_view_scope == Some((state.generation, state.selected))
				&& self
					.selected_files()
					.get(index)
					.is_some_and(|(name, bytes)| {
						self.attachment_view_file.as_ref()
							== Some(&(
								name.clone(),
								*bytes,
								self.attachment_keys.get(index).copied(),
							))
					})
		});
		if !valid {
			self.attachment_view_open = None;
			self.attachment_view_scope = None;
			self.attachment_view_file = None;
			self.attachment_view_image = None;
			self.attachment_view_texture = None;
		}
	}
	/// Full-size look at one staged image; the tray thumbnail shows until the decode lands.
	fn attachment_viewer(&mut self, ctx: &egui::Context, state: &State) {
		self.validate_attachment_view(state);
		let Some(index) = self.attachment_view_open else {
			return;
		};
		let (filename, _) = self.selected_files()[index].clone();
		let decoded = self
			.attachment_view_image
			.as_ref()
			.filter(|(current, _)| *current == index)
			.map(|(_, image)| image.clone());
		let failed = matches!(decoded, Some(None));
		// A staged file the app never received has no decode to wait for: the offline fixtures
		// stage pixels only, so their thumbnail is the whole picture instead of a stuck spinner.
		let decodable = self
			.attachment_view_file
			.as_ref()
			.is_some_and(|(_, _, key)| key.is_some());
		let loading = decoded.is_none() && decodable;
		let full = decoded.flatten();
		let texture = match full {
			Some(image) => {
				let key = std::sync::Arc::as_ptr(&image) as usize;
				if self
					.attachment_view_texture
					.as_ref()
					.is_none_or(|(current, _)| *current != key)
				{
					let handle = ctx.load_texture(
						"attachment-view",
						egui::ImageData::Color(image),
						egui::TextureOptions::LINEAR,
					);
					self.attachment_view_texture = Some((key, handle));
				}
				self.attachment_view_texture
					.as_ref()
					.map(|(_, handle)| handle.clone())
			}
			None => {
				self.attachment_view_texture = None;
				None
			}
		};
		let thumbnail = self.attachment_textures(ctx).get(index).cloned().flatten();
		if attachments::pending_viewer(
			ctx,
			&filename,
			texture.or(thumbnail).as_ref(),
			failed,
			loading,
		) {
			self.attachment_view_open = None;
			self.attachment_view_scope = None;
			self.attachment_view_texture = None;
		}
	}
	/// Moves staged files and thumbnails into the optimistic row for `command`.
	pub fn stage_pending_upload(&mut self, ctx: &egui::Context, command: &Command) {
		// The desktop refuses this send while that upload runs; keep its progress and cancel.
		if self.upload_sent_elsewhere {
			return;
		}
		let files = self.selected_files();
		if let Command::Send { nonce, .. } = command
			&& !files.is_empty()
		{
			let textures = self.attachment_textures(ctx);
			self.pending_upload = Some(pending::Upload {
				nonce: nonce.clone(),
				files: files
					.into_iter()
					.zip(textures)
					.enumerate()
					.map(|(index, ((_, bytes), preview))| {
						let spoiler = self
							.attachment_spoilers
							.get(index)
							.copied()
							.unwrap_or_default();
						pending::UploadFile {
							bytes,
							preview: preview.filter(|_| !spoiler),
							spoiler,
						}
					})
					.collect(),
				progress: None,
			});
			self.attachment = None;
			self.attachment_files.clear();
			self.attachment_spoilers.clear();
			self.attachment_previews.clear();
			self.attachment_textures.clear();
			self.upload_busy = true;
		}
	}
	/// Synthetic pending state only; no command is dispatched or file uploaded.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_sending(&mut self, ctx: &egui::Context, state: &mut State) {
		if !state.demo {
			return;
		}
		let Some(channel) = state.selected else {
			return;
		};
		state
			.drafts
			.insert(channel, "Here’s the attachment — sending it now.".into());
		let files = self.selected_files();
		let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
		if let Some(command) = state.prepare_send_with_attachments(&names) {
			self.stage_pending_upload(ctx, &command);
			if let Some(upload) = &mut self.pending_upload {
				let bytes = upload.bytes();
				upload.progress = Some((bytes * 42 / 100, bytes));
			}
		}
	}
	/// Byte counts describe data supplied to HTTP, never message delivery.
	pub fn update_upload_progress(&mut self, progress: Option<(u64, u64)>, sending: bool) {
		if let Some(upload) = &mut self.pending_upload {
			upload.progress = if sending {
				Some((upload.bytes(), upload.bytes()))
			} else {
				progress
			};
		}
	}
	/// A local Rich Presence client asked to show an invite. It is only prefilled here:
	/// the user still confirms the lookup and the join.
	pub fn open_rpc_invite(&mut self, generation: u64, code: String) {
		if invites::input_code(&code).is_some() {
			self.join_server.open_with(generation, code);
		}
	}
	/// Fixture-only: open the join-server dialog at startup.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_join_server(&mut self, generation: u64) {
		self.join_server.open(generation);
	}
	/// Fixture-only: show the native verification flow without contacting a provider.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_verification(&mut self, state: &mut State) {
		if !state.demo {
			return;
		}
		let code = "synthetic-verification".to_owned();
		state.invites.insert(
			code.clone(),
			(
				std::time::Instant::now(),
				Some(Ok(model::InvitePreview {
					guild: Some(Id(424242)),
					about: None,
					guild_icon: None,
					voice_channel: None,
					channel: None,
					embed: model::Embed {
						title: Some("Serein community".into()),
						..Default::default()
					},
				})),
			),
		);
		state.invite_join = Default::default();
		state.invite_join.code = code;
		state.invite_join.pending = true;
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::InviteChallenge {
				request: 0,
				challenge: Box::new(
					client_core::captcha::Challenge::new(
						"synthetic-preview".into(),
						None,
						None,
						None,
						false,
					)
					.expect("valid synthetic challenge"),
				),
			},
		});
	}
	/// Fixture-only: open the screen-share picker for the fixture call at startup.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_screen_share(&mut self, state: &State) {
		self.screen.launch(state);
	}
	/// Fixture-only: open the pinned messages popout on the next frame.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_pins(&mut self) {
		self.search.preview_pins();
	}
	/// Fixture-only: open the account popout above the footer card at startup.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_account_menu(&mut self, generation: u64) {
		self.account_menu.preview(generation);
	}
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_server_notifications(&mut self, state: &mut State, guild: Id) {
		self.guild = Some(guild);
		self.navigation_channel = state.selected;
		self.server_menu.open_notifications(state, guild);
	}
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_server_privacy(&mut self, state: &mut State, guild: Id) {
		self.guild = Some(guild);
		self.navigation_channel = state.selected;
		self.server_menu.open_privacy(state, guild);
	}
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_custom_status(&mut self, generation: u64) {
		let draft = self.own_presence.custom_status.clone();
		self.account_menu.preview_editor(generation, draft);
	}
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_sticker_picker(&mut self) {
		self.emoji_picker.open_stickers(None);
	}
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_emoji_picker(&mut self) {
		self.emoji_picker.preview();
	}
	/// Fixture-only: open the media viewer on `attachment` of `message` at startup.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_image_viewer(&mut self, message: model::Id, attachment: model::Id) {
		self.timeline.preview_image_viewer(message, attachment);
	}
	/// Fixture-only: opens the GIFs tab at `section` (`""`, `favorites`, `trending` or a query).
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_gif_picker(&mut self, section: &str) {
		self.emoji_picker.preview_gifs(section);
	}
	/// Fixture-only entry point: opens the search pane and submits `query` on the first frame.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_search(&mut self, query: &str) {
		self.search.preview(query);
	}
	/// Ctrl+V or a context-menu Paste in the focused field `target`: starts one bounded read of
	/// the system clipboard (files, images and text from any app), or delivers its text.
	fn clipboard_paste(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		channel: Id,
		target: egui::Id,
		allowed: bool,
	) {
		let pasted_text = self.pasted_text.take();
		let paste_key_released = ctx.input(|input| {
			input.events.iter().any(|event| {
				matches!(
					event,
					egui::Event::Key {
						key: egui::Key::V,
						pressed: false,
						..
					}
				)
			})
		});
		// A context-menu Paste reads the clipboard as Ctrl+V does, with the field refocused.
		let menu = self.menu_paste.take_if(|id| *id == target).is_some();
		let paste_enabled = allowed && (menu || ctx.memory(|m| m.has_focus(target)));
		if let Some((paste_channel, pasted_target, text)) = pasted_text {
			if paste_enabled && paste_channel == channel && pasted_target == target {
				ctx.input_mut(|i| i.events.push(egui::Event::Paste(text)));
				self.pasted_text_frame = Some(ctx.cumulative_frame_nr());
			} else {
				state.status = "status-paste-cancelled";
			}
		} else if paste_enabled && self.pasted_text_frame != Some(ctx.cumulative_frame_nr()) {
			let mut request = AttachmentPaste {
				target,
				text: None,
				image: None,
				selection: false,
			};
			let mut requested = false;
			ctx.input_mut(|input| {
				// eframe consumes native paste key-down. File-only clipboards can emit
				// no Paste event, so the matching key-up is also a paste trigger.
				let shortcut = input.events.iter().any(|event| {
					matches!(event,
				egui::Event::Key { key: egui::Key::V, pressed, repeat: false, modifiers, .. }
				if !modifiers.shift && (modifiers.ctrl || modifiers.command || modifiers.alt)
					&& (*pressed || !self.paste_key_handled))
				});
				let has_paste = input.events.iter().any(|event| {
					matches!(event, egui::Event::Paste(_) | egui::Event::PasteImage(_))
				});
				if has_paste || shortcut {
					requested = true;
					self.paste_key_handled = true;
					input.events.retain_mut(|event| match event {
						egui::Event::Paste(text) => {
							request.text = Some(std::mem::take(text));
							false
						}
						egui::Event::PasteImage(image) => {
							request.image = Some(image.clone());
							false
						}
						egui::Event::Key {
							key: egui::Key::V, ..
						} => false,
						// Option+V can also produce a platform text character.
						egui::Event::Text(_) if shortcut => false,
						_ => true,
					});
				}
			});
			if menu && !requested {
				// The menu click itself carries no clipboard data, so read like the key
				// shortcut does: the platform delivers `Event::Paste`/`PasteImage` to the
				// next frame, and `has_paste` above starts the request from that fresh
				// view. Requesting immediately instead would read arboard's own backend,
				// which on Wayland without data-control is the XWayland bridge and can
				// serve an image this client copied before newer content took the
				// selection.
				ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
				self.paste_key_handled = false;
			}
			if requested {
				self.request_paste(state, request);
			}
		}
		if paste_key_released {
			self.paste_key_handled = false;
		}
	}

	/// Hands a paste to the host, which attaches text that does not fit one message, or refuses
	/// one over the draft or pixel bound.
	fn request_paste(&mut self, state: &mut State, request: AttachmentPaste) {
		if request
			.text
			.as_ref()
			.is_some_and(|text| text.len() > MAX_DRAFT_BYTES)
		{
			state.status = "status-paste-too-large";
		} else if request
			.image
			.as_ref()
			.is_some_and(|image| image.pixels().len() > MAX_PASTE_PIXELS)
		{
			// A toast, like the clipboard worker's own rejections: the status line is
			// easy to miss, so an oversized paste looked like nothing happened.
			self.toasts
				.push(design::Level::Error, PASTE_PIXELS_EXCEEDED);
		} else {
			self.attachment_paste_requested = Some(request);
			self.upload_busy = true;
		}
	}

	pub fn downloads(&mut self) -> &mut DownloadUi {
		&mut self.timeline.download
	}
	pub fn audio(&mut self) -> &mut AudioUi {
		&mut self.timeline.audio
	}
	pub fn video(&mut self) -> &mut VideoUi {
		&mut self.timeline.video
	}
	pub fn take_voice_fullscreen_request(&mut self) -> Option<bool> {
		self.voice_fullscreen_request.take()
	}
	pub fn clear_avatars(&mut self) {
		// The `--demo-loading` artwork hold is a setting, not cached data, so it survives.
		#[cfg(feature = "demo")]
		let hold = self.avatars.hold_demo_images;
		self.avatars = avatars::Avatars::default();
		#[cfg(feature = "demo")]
		{
			self.avatars.hold_demo_images = hold;
		}
	}
	/// `--demo-loading`: withhold synthetic artwork, so avatars, icons and badges show their
	/// loading state.
	#[cfg(feature = "demo")]
	pub fn hold_demo_images(&mut self) {
		self.avatars.hold_demo_images = true;
	}
	pub fn take_avatar_requests(&mut self) -> Vec<String> {
		self.avatars.take_requests()
	}
	pub fn begin_animation_pass(&mut self, pass: u64, paint_only: bool) {
		self.avatars.begin_pass(pass, paint_only);
	}
	pub fn has_active_animations(&self) -> bool {
		self.avatars.has_active_animations()
	}
	pub fn take_animation_paint_only(&mut self) -> Option<std::time::Duration> {
		self.avatars.take_paint_only_delay()
	}
	pub fn paint_only_animations(
		&mut self,
		ctx: &egui::Context,
		update: impl FnMut(egui::TextureId, &egui::ColorImage) -> bool,
	) -> (bool, Option<std::time::Duration>) {
		self.avatars.paint_only_animations(ctx, update)
	}
	pub fn take_freed_memory_bytes(&mut self) -> usize {
		self.avatars.take_freed_bytes()
	}
	pub fn wants_avatar_animation(&self, key: &str) -> bool {
		self.avatars.wants_animation(key)
	}
	pub fn take_cancelled_avatar_requests(&mut self) -> Vec<String> {
		self.avatars.take_cancelled_requests()
	}
	pub fn cancel_avatar_request(&mut self, key: &str) {
		self.avatars.cancel_pending(key);
	}
	pub fn defer_avatar_animation(&mut self, key: String) {
		self.avatars.defer_animation(key);
	}
	/// Next idle animation/inline texture release; see `take_avatar_requests`.
	pub fn avatar_release_at(&self) -> Option<std::time::Instant> {
		self.avatars.next_release()
	}
	/// Retire idle artwork when the window runs logic without a rendered pass.
	pub fn release_hidden_artwork(
		&mut self,
		now: std::time::Instant,
	) -> Option<std::time::Instant> {
		let at = self.avatars.next_idle_release()?;
		if at > now {
			return Some(at);
		}
		self.avatars.release_idle(now);
		self.avatars.next_idle_release()
	}
	pub fn accept_gif_animation(&mut self, key: String, frames: GifFrames) {
		self.avatars.accept_animation(key, frames);
	}
	pub fn accept_avatar(
		&mut self,
		ctx: &egui::Context,
		key: String,
		image: Option<egui::ColorImage>,
	) {
		self.avatars.accept(ctx, key, image);
	}
	pub fn clear(&mut self) {
		// The native window must not stay in media fullscreen after the account is gone.
		self.exit_voice_fullscreen();
		self.timeline.video.exit_fullscreen();
		let video_fullscreen_request = self.timeline.video.fullscreen_request.take();
		// Window preferences belong to the application, not the account being cleared.
		*self = Self {
			build: self.build,
			voice_fullscreen_request: self.voice_fullscreen_request.take(),
			// The switcher roster belongs to the device, not to the account being cleared.
			accounts: std::mem::take(&mut self.accounts),
			updates: std::mem::take(&mut self.updates),
			diagnostics_log: self.diagnostics_log,
			diagnostics_log_path: self.diagnostics_log_path.take(),
			diagnostics_log_failed: self.diagnostics_log_failed,
			diagnostics_log_open_failed: self.diagnostics_log_open_failed,
			minimize_to_tray: self.minimize_to_tray,
			tray_available: self.tray_available,
			tray_status: self.tray_status,
			// Device-level chat filters belong to the device, not to the account being cleared.
			hide_blocked_messages: self.hide_blocked_messages,
			hide_ignored_messages: self.hide_ignored_messages,
			hide_chat_server_tags: self.hide_chat_server_tags,
			spoiler_media_style: self.spoiler_media_style,
			startup_enabled: self.startup_enabled,
			startup_minimized: self.startup_minimized,
			startup_available: self.startup_available,
			startup_busy: self.startup_busy,
			startup_status: self.startup_status,
			startup_disable_requested: self.startup_disable_requested,
			// The renderer outlives the account; only startup knows its adapter and APIs.
			gpu_adapter: std::mem::take(&mut self.gpu_adapter),
			startup_graphics_api: self.startup_graphics_api,
			available_graphics_apis: std::mem::take(&mut self.available_graphics_apis),
			graphics_api_env_override: self.graphics_api_env_override,
			native_title_bar_required: self.native_title_bar_required,
			// G-SYNC belongs to the device, and the desktop hands its finding over only once.
			gsync_detected: self.gsync_detected,
			// Spelling settings and loaded dictionaries belong to the device; the worker
			// loads them once and would not send them again.
			spelling: std::mem::take(&mut self.spelling),
			..Self::default()
		};
		self.timeline.video.fullscreen_request = video_fullscreen_request;
	}
	pub fn restore_channel_preferences(&mut self, preferences: model::ChannelPreferences) {
		if !self.channel_preferences_changed && preferences.is_valid() {
			self.channel_preferences = preferences;
			self.channel_preferences_loaded = true;
			self.channel_preferences_status = "";
			self.last_channels_seed = true;
			self.last_channel_recorded = None;
			self.channel_cache.invalidate();
		}
	}
	/// Direct messages and servers each remember whether the wide member list is open.
	fn members_preference(&mut self, state: &State) -> &mut bool {
		if state
			.selected
			.and_then(|id| state.channel(id))
			.is_some_and(|channel| channel.guild.is_none())
		{
			&mut self.reading_preferences.show_members_dms
		} else {
			&mut self.reading_preferences.show_members
		}
	}
	/// Opens the Threads dialog a header control or chat raised, after the frame's selection.
	fn take_archive_request(&mut self, state: &mut State, commands: &mut Vec<Command>) {
		if let Some(parent) = self.archive_parent.take()
			&& let Some(command) =
				state.request_archives(parent, model::archives::Kind::Public, None)
		{
			self.search.open = false;
			self.archives.focus = true;
			commands.push(command);
		}
	}
	/// Hands saved visits to a new session, which opens where the last one ended.
	fn restore_last_visits(&mut self, state: &mut State) -> Option<Command> {
		if self.channel_preferences_loaded && std::mem::take(&mut self.last_channels_seed) {
			state.seed_viewed_channels(&self.channel_preferences.last_channels);
			state.seed_last_open(self.channel_preferences.last_open);
		}
		state.reopen_last()
	}
	/// Servers reopen to their last text channel across restarts, not only within a session,
	/// and the app reopens on the conversation shown last.
	fn sync_last_channels(&mut self, state: &State) {
		if !self.channel_preferences_loaded || state.selected == self.last_channel_recorded {
			return;
		}
		// A server page keeps the conversation it replaced, so a restart returns to the server.
		if state.selected.is_none() && self.guild.is_some() {
			return;
		}
		self.last_channel_recorded = state.selected;
		let open = state
			.selected
			.and_then(|id| state.channel(id))
			.map(|channel| (channel.guild, channel.id));
		self.channel_preferences_changed |= self.channel_preferences.last_open != open;
		self.channel_preferences.last_open = open;
		if let Some(channel) = state
			.selected
			.and_then(|id| state.channel(id))
			.filter(|channel| !matches!(channel.kind, 2 | 10..=13))
			&& let Some(guild) = channel.guild
		{
			self.channel_preferences_changed |=
				self.channel_preferences.remember_channel(guild, channel.id);
		}
	}
	pub fn has_edit(&self) -> bool {
		self.editing.is_some()
	}
	pub fn has_edit_in(&self, channel: Option<Id>) -> bool {
		self.editing
			.as_ref()
			.is_some_and(|(edit_channel, _, _)| Some(*edit_channel) == channel)
	}
	pub fn messages_deleted(&mut self, ctx: &egui::Context, channel: Id, ids: &[Id]) {
		if ids.len() > 100 {
			return;
		}
		if self
			.deleting
			.is_some_and(|(c, id)| c == channel && ids.contains(&id))
		{
			self.deleting = None;
		}
		let Some((edit_channel, message, _)) = &self.editing else {
			return;
		};
		if *edit_channel != channel || !ids.contains(message) {
			return;
		}
		let untouched = self
			.edit_modified
			.is_some_and(|(c, id, modified)| c == channel && id == *message && !modified);
		if let Some(id) = self.edit_widget_id {
			if untouched {
				egui::text_edit::TextEditState::default().store(ctx, id);
			} else if let Some(mut editor) = egui::text_edit::TextEditState::load(ctx, id) {
				editor.clear_undoer();
				editor.store(ctx, id);
			}
		}
		self.edit_sent = None;
		self.edit_undo_cleared = true;
		if untouched {
			self.editing = None;
			self.edit_modified = None;
			self.edit_widget_id = None;
			self.edit_closed_channel = Some(channel);
		}
	}
	/// Preserves raw active text on failed edits and reconciles unavailable messages.
	fn reconcile_edit(&mut self, state: &mut State) {
		let Some((channel, id, content)) = &self.editing else {
			self.edit_modified = None;
			self.edit_undo_cleared = false;
			return;
		};
		// Keep the raw editor text on rejection/interruption; the recovery queue holds
		// the transformed payload, which must not replace the user's draft.
		if let Some(index) = state
			.message_actions
			.failed_edits
			.iter()
			.position(|(c, message, _)| c == channel && message == id)
		{
			state.message_actions.failed_edits.remove(index);
			self.edit_sent = None;
		}
		if self
			.edit_modified
			.is_none_or(|(c, message, _)| c != *channel || message != *id)
		{
			self.edit_undo_cleared = false;
			let modified = state
				.timeline
				.get(*id)
				.filter(|message| message.channel == *channel)
				.is_none_or(|message| message.content != *content);
			self.edit_modified = Some((*channel, *id, modified));
		}
		if state.selected == Some(*channel)
			&& state.timeline.get(*id).is_none()
			&& self.edit_modified.is_some_and(|(_, _, modified)| !modified)
		{
			self.editing = None;
			self.edit_modified = None;
			self.edit_sent = None;
		}
	}
	/// Window title strip: traffic-light inset, centred context title and session state.
	fn title_bar(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
		title: &str,
	) {
		let colors = design::palette(ui);
		egui::Panel::top("title-bar")
			.exact_size(design::TITLE_BAR_HEIGHT)
			.show_separator_line(false)
			.frame(egui::Frame::new().fill(design::section_surface(
				ui,
				design::window_palette(ui).base,
				design::ImageSection::TopBar,
			)))
			.show(ui, |ui| {
				// Caption text belongs to the window drag region, not text selection.
				ui.style_mut().interaction.selectable_labels = false;
				let rect = ui.max_rect();
				design::window_drag(ui, rect);
				let rtl = design::is_rtl();
				let controls_inset = if design::WINDOW_CONTROLS_WIDTH > 0.0 {
					0.0
				} else {
					12.0
				};
				let update_ready = self.updates.ready;
				let update_available = self.updates.available;
				let update_busy = self.updates.busy;
				let update_status = self.updates.status.clone();
				let build = self.build;
				let update_badge = (update_available || update_ready).then(|| {
					let (label, icon) = if update_ready {
						(
							"updates-shows-update-banner-restart-to-update",
							icons::Icon::Reload,
						)
					} else if update_busy {
						(
							"updates-shows-update-banner-updating",
							icons::Icon::Download,
						)
					} else {
						(
							"updates-shows-update-banner-update-available",
							icons::Icon::Download,
						)
					};
					let label = crate::i18n::translate(label);
					let font = egui::FontId::new(12.0, design::medium_family(ui.ctx()));
					let galley = ui.painter().layout_no_wrap(label, font, colors.accent);
					(icon, galley)
				});
				let badge_room = update_badge.as_ref().map_or(
					if build.channel != design::Channel::Stable {
						BUILD_BADGE_ROOM
					} else {
						0.0
					},
					|(_, galley)| galley.size().x + 13.0 + 5.0 + 12.0,
				);
				let show_controls = !cfg!(target_os = "linux") || self.uses_custom_title_bar();
				let traffic_left = design::TRAFFIC_LIGHT_INSET;
				let nav_rect = |left: f32, right: f32| {
					egui::Rect::from_min_max(
						egui::pos2(left, rect.top()),
						egui::pos2(right, rect.bottom()),
					)
				};
				let (left_end, right_start) = if rtl {
					// Windows caption controls stay on the right, clear of the resize target.
					let left_start = ui
						.scope_builder(
							egui::UiBuilder::new()
								.max_rect(nav_rect(
									rect.left() + traffic_left + 8.0,
									rect.left() + traffic_left + 320.0,
								))
								.layout(egui::Layout::left_to_right(egui::Align::Center)),
							|ui| {
								ui.spacing_mut().item_spacing.x = 10.0;
								if ui.available_width() >= badge_room
									&& let Some((icon, galley)) = &update_badge
								{
									let icon_size = 13.0;
									let gap = 5.0;
									let pad = egui::vec2(6.0, 2.0);
									let size = egui::vec2(
										galley.size().x + icon_size + gap + pad.x * 2.0,
										galley.size().y.max(icon_size) + pad.y * 2.0,
									);
									let (badge_rect, response) =
										ui.allocate_exact_size(size, egui::Sense::click());
									ui.painter().rect_filled(
										badge_rect,
										255,
										colors.accent.gamma_multiply(if response.hovered() {
											0.24
										} else {
											0.16
										}),
									);
									let icon_rect = egui::Rect::from_center_size(
										egui::pos2(
											badge_rect.left() + pad.x + icon_size / 2.0,
											badge_rect.center().y,
										),
										egui::Vec2::splat(icon_size),
									);
									icons::paint(ui.painter(), *icon, icon_rect, colors.accent);
									ui.painter().galley(
										egui::pos2(
											icon_rect.right() + gap,
											badge_rect.center().y - galley.size().y / 2.0,
										),
										galley.clone(),
										colors.accent,
									);
									if response
										.on_hover_text(crate::i18n::translate_if_key(
											&update_status,
										))
										.clicked()
									{
										self.open_update_settings();
									}
								} else if ui.available_width() >= badge_room {
									design::build_badge(ui, build);
								}
								if state.demo
									&& !update_available
									&& !update_ready
									&& ui.available_width() >= OFFLINE_BADGE_ROOM
								{
									egui::Frame::new()
										.stroke(egui::Stroke::new(1.0, colors.border))
										.corner_radius(10)
										.inner_margin(egui::Margin::symmetric(8, 3))
										.show(ui, |ui| {
											ui.label(
												design::semibold(
													ui,
													crate::i18n::translate(
														"lib-title-bar-offline-preview",
													),
													10.0,
												)
												.color(colors.muted),
											);
										})
										.response
										.on_hover_text(crate::i18n::translate(
											"lib-title-bar-synthetic-data-no-network-or-local-storage",
										));
								}
								if !state.demo
									&& state.auth != client_core::auth::AuthState::Authenticated
									&& ui
										.small_button(crate::i18n::translate(
											"lib-title-bar-sign-in-again",
										))
										.clicked()
								{
									self.reconnect_requested = true;
								}
							},
						)
						.response
						.rect
						.right();
					let right_end = ui
						.scope_builder(
							egui::UiBuilder::new()
								.max_rect(nav_rect(
									left_start + 10.0,
									rect.right() - controls_inset,
								))
								.layout(egui::Layout::right_to_left(egui::Align::Center)),
							|ui| {
								if show_controls {
									design::window_controls(ui);
								}
								ui.spacing_mut().item_spacing.x = 4.0;
								if ui
									.add_enabled_ui(
										self.settings.open
											|| self.server_settings.is_open()
											|| state.trail.can_go_back(),
										|ui| {
											icons::button(ui, icons::Icon::ArrowRight, 28.0, "Back")
										},
									)
									.inner
									.clicked()
								{
									self.navigate_history(state, commands, true);
								}
								if ui
									.add_enabled_ui(
										!self.settings.open
											&& !self.server_settings.is_open()
											&& state.trail.can_go_forward(),
										|ui| {
											icons::button(
												ui,
												icons::Icon::ArrowLeft,
												28.0,
												"Forward",
											)
										},
									)
									.inner
									.clicked()
								{
									self.navigate_history(state, commands, false);
								}
							},
						)
						.response
						.rect
						.left();
					(left_start, right_end)
				} else {
					let left_end = ui
						.scope_builder(
							egui::UiBuilder::new()
								.max_rect(nav_rect(rect.left() + traffic_left + 8.0, rect.right()))
								.layout(egui::Layout::left_to_right(egui::Align::Center)),
							|ui| {
								ui.spacing_mut().item_spacing.x = 4.0;
								if ui
									.add_enabled_ui(
										self.settings.open
											|| self.server_settings.is_open()
											|| state.trail.can_go_back(),
										|ui| {
											icons::button(ui, icons::Icon::ArrowLeft, 28.0, "Back")
										},
									)
									.inner
									.clicked()
								{
									self.navigate_history(state, commands, true);
								}
								if ui
									.add_enabled_ui(
										!self.settings.open
											&& !self.server_settings.is_open()
											&& state.trail.can_go_forward(),
										|ui| {
											icons::button(
												ui,
												icons::Icon::ArrowRight,
												28.0,
												"Forward",
											)
										},
									)
									.inner
									.clicked()
								{
									self.navigate_history(state, commands, false);
								}
							},
						)
						.response
						.rect
						.right();
					let right_start = ui
						.scope_builder(
							egui::UiBuilder::new()
								.max_rect(nav_rect(left_end + 10.0, rect.right() - controls_inset))
								.layout(egui::Layout::right_to_left(egui::Align::Center)),
							|ui| {
								if show_controls {
									design::window_controls(ui);
								}
								ui.spacing_mut().item_spacing.x = 10.0;
								if ui.available_width() >= badge_room
									&& let Some((icon, galley)) = &update_badge
								{
									let icon_size = 13.0;
									let gap = 5.0;
									let pad = egui::vec2(6.0, 2.0);
									let size = egui::vec2(
										galley.size().x + icon_size + gap + pad.x * 2.0,
										galley.size().y.max(icon_size) + pad.y * 2.0,
									);
									let (badge_rect, response) =
										ui.allocate_exact_size(size, egui::Sense::click());
									ui.painter().rect_filled(
										badge_rect,
										255,
										colors.accent.gamma_multiply(if response.hovered() {
											0.24
										} else {
											0.16
										}),
									);
									let icon_rect = egui::Rect::from_center_size(
										egui::pos2(
											badge_rect.left() + pad.x + icon_size / 2.0,
											badge_rect.center().y,
										),
										egui::Vec2::splat(icon_size),
									);
									icons::paint(ui.painter(), *icon, icon_rect, colors.accent);
									ui.painter().galley(
										egui::pos2(
											icon_rect.right() + gap,
											badge_rect.center().y - galley.size().y / 2.0,
										),
										galley.clone(),
										colors.accent,
									);
									if response
										.on_hover_text(crate::i18n::translate_if_key(
											&update_status,
										))
										.clicked()
									{
										self.open_update_settings();
									}
								} else if ui.available_width() >= badge_room {
									design::build_badge(ui, build);
								}
								if state.demo
									&& !update_available
									&& !update_ready
									&& ui.available_width() >= OFFLINE_BADGE_ROOM
								{
									egui::Frame::new()
										.stroke(egui::Stroke::new(1.0, colors.border))
										.corner_radius(10)
										.inner_margin(egui::Margin::symmetric(8, 3))
										.show(ui, |ui| {
											ui.label(
												design::semibold(
													ui,
													crate::i18n::translate(
														"lib-title-bar-offline-preview",
													),
													10.0,
												)
												.color(colors.muted),
											);
										})
										.response
										.on_hover_text(crate::i18n::translate(
											"lib-title-bar-synthetic-data-no-network-or-local-storage",
										));
								}
								if !state.demo
									&& state.auth != client_core::auth::AuthState::Authenticated
									&& ui
										.small_button(crate::i18n::translate(
											"lib-title-bar-sign-in-again",
										))
										.clicked()
								{
									self.reconnect_requested = true;
								}
							},
						)
						.response
						.rect
						.left();
					(left_end, right_start)
				};
				// Centred on the window while both sides leave room; otherwise the title uses all
				// the space between them, so narrow windows show more of it.
				let (start, end) = (left_end + 10.0, right_start - 10.0);
				let half = (rect.center().x - start)
					.min(end - rect.center().x)
					.min(rect.width() * 0.15);
				let title_rect = if half >= 80.0 {
					egui::Rect::from_center_size(
						rect.center(),
						egui::vec2(half * 2.0, rect.height()),
					)
				} else {
					egui::Rect::from_min_max(
						egui::pos2(start, rect.top()),
						egui::pos2(end, rect.bottom()),
					)
				};
				if title_rect.width() >= 24.0 {
					ui.scope_builder(
						egui::UiBuilder::new().max_rect(title_rect).layout(
							egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
						),
						|ui| {
							ui.add(
								egui::Label::new(
									design::semibold(ui, title, 13.0).color(colors.text),
								)
								.truncate(),
							);
						},
					);
				}
			});
	}
	/// Discord's focused navigation and picker shortcuts. They run before the composer, so a
	/// chord such as Alt+Up moves between channels instead of the text cursor.
	fn navigation_shortcuts(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		composer_open: bool,
		commands: &mut Vec<Command>,
	) {
		use model::KeybindAction as Action;
		const ACTIONS: [Action; 13] = [
			Action::NavigateBack,
			Action::NavigateForward,
			Action::PreviousChannel,
			Action::NextChannel,
			Action::PreviousUnreadChannel,
			Action::NextUnreadChannel,
			Action::PreviousServer,
			Action::NextServer,
			Action::ToggleServerList,
			Action::MarkChannelRead,
			Action::OpenEmojiPicker,
			Action::OpenGifPicker,
			Action::OpenStickerPicker,
		];
		// Exact modifiers, so Alt+Shift+Down is not taken as Alt+Down. A default that an older
		// profile already gave to another action stays with that action.
		let Some(action) = ctx.input_mut(|input| {
			ACTIONS.into_iter().find(|action| {
				let builtin = self.keybinds.chord(*action);
				std::iter::once(builtin)
					.filter(|chord| {
						chord.is_valid()
							&& self.keybinds.conflict(chord, Some(*action), None).is_none()
					})
					.chain(
						self.keybinds
							.custom
							.iter()
							.filter(|binding| binding.action == *action)
							.map(|binding| &binding.chord)
							.filter(|chord| chord.is_valid()),
					)
					.any(|chord| crate::keybinds::pressed_exact(input, chord))
			})
		}) else {
			return;
		};
		let reachable =
			|id| state.can_view(id) && state.channel(id).is_some_and(client_core::navigable);
		let channel = match action {
			Action::NavigateBack | Action::NavigateForward => {
				self.navigate_history(state, commands, action == Action::NavigateBack);
				None
			}
			// The same checks `State::select` makes, so a row it would refuse is skipped.
			Action::PreviousChannel | Action::NextChannel => {
				self.channel_cache
					.step(state.selected, action == Action::NextChannel, |id| {
						reachable(id)
					})
			}
			Action::PreviousUnreadChannel | Action::NextUnreadChannel => {
				self.channel_cache
					.step(state.selected, action == Action::NextUnreadChannel, |id| {
						reachable(id) && state.unread(id) == Some(true)
					})
			}
			Action::ToggleServerList => {
				self.set_server_list_hidden(!self.hide_server_list);
				None
			}
			Action::PreviousServer | Action::NextServer => {
				let order = server_order(state);
				let len = order.len();
				let current = self
					.guild
					.and_then(|guild| order.iter().position(|id| *id == guild));
				let next = match (current, action == Action::NextServer) {
					_ if len == 0 => None,
					(Some(index), true) => Some(order[(index + 1) % len]),
					(Some(index), false) => Some(order[(index + len - 1) % len]),
					(None, true) => order.first().copied(),
					(None, false) => order.last().copied(),
				};
				if let Some(guild) = next
					&& self.server_settings.navigate_away(state)
				{
					self.guild = Some(guild);
					commands.extend(state.select_guild(guild));
				}
				None
			}
			Action::MarkChannelRead => {
				commands.extend(
					state
						.selected
						.and_then(|channel| state.prepare_mark_channel_read(channel)),
				);
				None
			}
			Action::OpenEmojiPicker if composer_open => {
				self.emoji_picker.open_emojis();
				None
			}
			Action::OpenGifPicker if composer_open => {
				self.emoji_picker.open_gifs("");
				None
			}
			Action::OpenStickerPicker if composer_open => {
				self.emoji_picker.open_stickers(None);
				None
			}
			_ => None,
		};
		if let Some(channel) = channel {
			commands.extend(state.select(channel));
		}
	}
	fn navigate_history(&mut self, state: &mut State, commands: &mut Vec<Command>, back: bool) {
		if self.timeline.video.is_fullscreen()
			|| self.is_voice_fullscreen()
			|| self.channel_menu.is_open()
		{
			return;
		}
		if self.settings.open {
			if back {
				self.settings.open = false;
			}
		} else if self.server_settings.is_open() {
			if back {
				let _ = self.server_settings.navigate_away(state);
			}
		} else if let Some(NavStep {
			command: Some(command),
		}) = if back {
			state.navigate_back()
		} else {
			state.navigate_forward()
		} {
			commands.push(command);
		}
	}
	/// `surface` is what the list sits on; presence rings and chips cut out to it.
	fn member_rows(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		surface: egui::Color32,
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		let name_size = 15.0 * f32::from(self.text_sizes.members) / 100.0;
		let language = self.language;
		let cached = state.members_cached();
		let Some(list) = state
			.members
			.as_ref()
			.filter(|list| Some(list.channel) == state.selected)
		else {
			ui.add_space(8.0);
			ui.label(
				RichText::new(language.text("choose-conversation-people")).color(colors.muted),
			);
			return;
		};
		let has_entry = list.slots.iter().any(|slot| slot.is_some()) || cached;
		if list.guild.is_none()
			&& state
				.channel(list.channel)
				.is_some_and(|channel| channel.kind == 3)
			&& (list.freshness == Freshness::Fresh || has_entry)
		{
			let text = format!("{} — {}", language.text("members-heading"), list.total);
			egui::Frame::new()
				.inner_margin(egui::Margin::same(8))
				.show(ui, |ui| {
					ui.add(
						egui::Label::new(design::medium(ui, &text, 12.0).color(colors.muted))
							.truncate(),
					)
					.on_hover_text(&text);
				});
		}
		// Thread snapshots contain people only; paged channel lists supply their own headers.
		let thread_rows = (!list.lazy
			&& state
				.channel(list.channel)
				.is_some_and(|channel| matches!(channel.kind, 10..=12)))
		.then(|| thread_member_rows(state, list));
		let channel = list.channel;
		let lazy = list.lazy;
		let start = list.start;
		let guild = list.guild;
		let voice_users = profiles::voice_users(state);
		let guild_or_channel = guild.unwrap_or(channel);
		let member_key = (state.generation, guild_or_channel, list.request);
		let reset_scroll = self.member_extent.is_none_or(|(key, _)| key != member_key);
		if reset_scroll {
			self.member_extent = Some((member_key, 100));
		}
		let total = list.total.min(250_000) as usize;
		let row_count = if lazy {
			self.member_extent.unwrap().1.min(total)
		} else {
			thread_rows.as_ref().map_or(list.slots.len(), Vec::len)
		};
		// An invalidated list keeps its total but will not fill its slots, so it shows no
		// placeholders.
		let placeholders = list.freshness != Freshness::Unavailable;
		if !has_entry {
			if placeholders && list.freshness != Freshness::Fresh {
				if row_count == 0 {
					// Guild and thread lists both open with a group header such as ONLINE — N,
					// its 12px label centred below a 16px top margin; as many people as fit
					// follow it.
					let people = ((ui.available_height() - MEMBER_ROW) / MEMBER_ROW)
						.floor()
						.max(1.0) as usize;
					ui.scope(|ui| {
						ui.spacing_mut().item_spacing.y = 0.0;
						let (header, _) = ui.allocate_exact_size(
							egui::vec2(ui.available_width(), MEMBER_ROW),
							egui::Sense::hover(),
						);
						skeleton::bar(
							ui.painter(),
							skeleton::fill(ui),
							egui::pos2(header.left() + 8.0, header.top() + 24.0),
							egui::vec2(72.0, 10.0),
						);
						skeleton::rows(
							ui,
							&language.text("loading-people"),
							PENDING_MEMBER,
							people,
						);
					});
					return;
				}
				// Otherwise the list's own empty slots hold the placeholders below.
			} else if !placeholders {
				ui.add_space(8.0);
				ui.label(
					RichText::new(language.text("people-unavailable"))
						.small()
						.color(colors.muted),
				);
			} else {
				ui.add_space(8.0);
				ui.label(
					RichText::new(language.text("no-people"))
						.small()
						.color(colors.muted),
				);
			}
		}
		let row_spacing = ui.spacing().item_spacing.y;
		ui.spacing_mut().item_spacing.y = 0.0;
		// Slots that have not arrived yet hold a person placeholder; only the first visible one
		// is announced.
		let mut announced = false;
		let mut visible = 0usize..0;
		let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
		if reset_scroll {
			area = area.vertical_scroll_offset(0.0);
		}
		let mut pending_mention = None;
		let output = self
			.scroll
			.attach(ui, ("people", guild_or_channel, list.request), area)
			.show_rows(ui, MEMBER_ROW, row_count, |ui, range| {
				visible = range.clone();
				for index in range {
					let slot = if lazy {
						state.member_slot(index).or_else(|| {
							if index >= start {
								list.slots.get(index - start).and_then(|slot| slot.as_ref())
							} else {
								None
							}
						})
					} else if let Some(rows) = &thread_rows {
						rows.get(index).map(|row| row.0.as_ref())
					} else {
						list.slots.get(index).and_then(|s| s.as_ref())
					};
					match slot {
						Some(model::MemberSlot::Group(id)) => {
							let name = match id.as_str() {
								"online" => language.text("status-online"),
								"offline" => language.text("status-offline"),
								_ => {
									let role = id.parse::<u64>().ok().and_then(|role_id| {
										guild.and_then(|guild| {
											state.guild_roles(guild).and_then(|roles| {
												roles.iter().find(|role| role.id == Id(role_id))
											})
										})
									});
									match role {
										Some(role) if !role.name.is_empty() => role.name.clone(),
										_ => language.text("role"),
									}
								}
							};
							let text = list
								.groups
								.iter()
								.find(|(group_id, _)| group_id == id)
								.map(|(_, count)| *count)
								.or_else(|| thread_rows.as_ref().and_then(|rows| rows[index].1))
								.map(|count| format!("{name} - {count}"))
								.unwrap_or(name);
							let (rect, _) = ui.allocate_exact_size(
								egui::vec2(ui.available_width(), MEMBER_ROW),
								egui::Sense::hover(),
							);
							let mut header = ui.new_child(
								egui::UiBuilder::new()
									.max_rect(egui::Rect::from_min_max(
										rect.left_top() + egui::vec2(8.0, 16.0),
										rect.right_bottom() - egui::vec2(8.0, 0.0),
									))
									.layout(design::start_layout(egui::Align::Center)),
							);
							header
								.add(
									egui::Label::new(crate::role_names::galley(
										&header,
										&text,
										egui::FontId::new(12.0, design::medium_family(ui.ctx())),
										// Group headers stay neutral; role colours belong to names.
										None,
										surface,
										colors.text,
										header.available_width(),
									))
									.truncate(),
								)
								.on_hover_text(&text);
						}
						Some(model::MemberSlot::Person(member)) => {
							let name = member
								.nick
								.as_deref()
								.filter(|nick| !nick.is_empty())
								.unwrap_or_else(|| state.user_display_name(&member.user));
							let (status, custom, activities, clients) =
								profiles::member_presence(state, member, guild);
							let subtitle = profiles::subtitle(custom, activities);
							let in_voice = voice_users.contains(&member.user.id);
							let voice_label = in_voice.then(|| language.text("member-in-voice"));
							let online =
								status.is_some_and(|s| matches!(s, "online" | "idle" | "dnd"));
							let owner = account_badge::owner_badge(state, channel, member.user.id);
							let owner_label = owner.map(account_badge::OwnerBadge::label);
							let (rect, response) = ui.allocate_exact_size(
								egui::vec2(ui.available_width(), MEMBER_ROW),
								egui::Sense::click(),
							);
							response.widget_info(|| {
								egui::WidgetInfo::labeled(
									egui::Role::Button,
									true,
									format!(
										"{name}, {}{}{}{}",
										status.map_or_else(
											|| crate::i18n::translate(
												"friends-presence-unavailable"
											),
											profiles::presence_label,
										),
										subtitle
											.as_ref()
											.map_or_else(String::new, |text| format!(", {text}")),
										voice_label
											.as_ref()
											.map_or_else(String::new, |text| format!(", {text}")),
										owner_label
											.as_ref()
											.map_or_else(String::new, |text| format!(", {text}"))
									),
								)
							});
							let row = rect.shrink2(egui::vec2(0.0, 1.0));
							// The avatar is its own widget on top; hovering it still highlights the row.
							let pointer_over = ui.rect_contains_pointer(rect);
							let focused = pointer_over || response.has_focus();
							if focused {
								ui.painter().rect_filled(
									row,
									6,
									design::row_highlight(ui, colors.hover, 1.0),
								);
							}
							self.avatars.paint_nameplate(
								ui,
								&member.user,
								row,
								6,
								focused,
								!online,
								state.demo,
							);
							let inner_rect = row.shrink2(egui::vec2(8.0, 4.0));
							let rtl = design::is_rtl();
							let avatar_rect = if rtl {
								egui::Rect::from_min_size(
									egui::pos2(
										inner_rect.right() - 32.0,
										inner_rect.center().y - 16.0,
									),
									egui::Vec2::splat(32.0),
								)
							} else {
								egui::Rect::from_min_size(
									egui::pos2(inner_rect.left(), inner_rect.center().y - 16.0),
									egui::Vec2::splat(32.0),
								)
							};
							let text_rect = if rtl {
								egui::Rect::from_min_max(
									inner_rect.left_top(),
									egui::pos2(avatar_rect.left() - 12.0, inner_rect.bottom()),
								)
							} else {
								egui::Rect::from_min_max(
									egui::pos2(avatar_rect.right() + 12.0, inner_rect.top()),
									inner_rect.right_bottom(),
								)
							};
							let animate_avatar = pointer_over;
							let mut avatar_ui = ui.new_child(
								egui::UiBuilder::new()
									.max_rect(avatar_rect)
									.layout(egui::Layout::left_to_right(egui::Align::Center))
									.id_salt(member.user.id.0),
							);
							let avatar_resp =
								self.avatars
									.with_avatar_animation(animate_avatar, |avatars| {
										avatars.show(&mut avatar_ui, &member.user, 32.0, state.demo)
									});
							user_menu::show(
								&avatar_resp,
								state,
								&member.user,
								user_menu::Place::Open,
								&mut self.profile,
								&mut self.user_action,
							);
							let mut badge_ui = ui.new_child(
								egui::UiBuilder::new()
									.max_rect(avatar_rect)
									.layout(egui::Layout::left_to_right(egui::Align::Center)),
							);
							if state
								.typing_users(std::time::Instant::now())
								.any(|typist| typist == member.user.id)
							{
								profiles::typing_badge(
									&mut badge_ui,
									avatar_resp.rect,
									status,
									colors.sidebar,
								);
							} else if let Some(status) = status {
								profiles::presence_badge(
									&mut badge_ui,
									avatar_resp.rect,
									status,
									clients,
									colors.sidebar,
								);
							}
							let mut text_ui =
								ui.new_child(egui::UiBuilder::new().max_rect(text_rect).layout(
									egui::Layout::top_down(if rtl {
										egui::Align::Max
									} else {
										egui::Align::Min
									}),
								));
							text_ui.spacing_mut().item_spacing.y = 1.0;
							text_ui.spacing_mut().interact_size.y = 0.0;
							let role_colors = online
								.then(|| {
									guild.and_then(|guild| {
										state
											.member_roles(guild, member)
											.1
											.map(|role| role.colors())
									})
								})
								.flatten();
							let text_color = if online { colors.text } else { colors.muted };
							let mut tag_clicked = false;
							let mut show_name = |ui: &mut egui::Ui| {
								ui.allocate_ui_with_layout(
									egui::vec2(ui.available_width(), 18.0_f32.max(name_size + 2.0)),
									crate::design::start_layout(egui::Align::Center),
									|ui| {
										ui.spacing_mut().item_spacing.x = 5.0;
										let server_tag = member
											.user
											.primary_guild
											.as_deref()
											.filter(|_| !self.cosmetics.hide_clan_tags);
										let trailing = profiles::server_tag_width(ui, server_tag)
											+ if server_tag.is_some() { 5.0 } else { 0.0 }
											+ if self.show_device_indicator {
												profiles::platform_badges_width(
													status, clients, 5.0,
												)
											} else {
												0.0
											};
										crate::name_styles::in_row(
											response.contains_pointer() || response.has_focus(),
											|| {
												account_badge::name_with_owner(
													ui,
													&member.user,
													name,
													name_size,
													(
														text_color,
														role_colors,
														if response.hovered()
															|| response.has_focus()
														{
															colors.hover
														} else {
															colors.sidebar
														},
													),
													egui::Sense::hover(),
													trailing,
													owner,
												)
											},
										);
										if let Some(tag) = server_tag {
											let tag_resp = profiles::server_tag(
												ui,
												tag,
												&mut self.avatars,
												state.demo,
											);
											if self.profile.guild_tag_click(&tag_resp, tag) {
												tag_clicked = true;
											}
										}
										if self.show_device_indicator {
											profiles::platform_badges(ui, status, clients);
										}
									},
								);
							};
							if subtitle.is_some() || in_voice {
								show_name(&mut text_ui);
								text_ui.allocate_ui_with_layout(
									egui::vec2(text_ui.available_width(), 14.0),
									crate::design::start_layout(egui::Align::Center),
									|ui| {
										ui.spacing_mut().item_spacing.x = 4.0;
										profiles::voice_badge(ui, in_voice, subtitle.is_some());
										if let Some(subtitle) = subtitle {
											if activities.first().is_some_and(profiles::is_spotify)
											{
												icons::inline(
													ui,
													icons::Icon::Spotify,
													12.0,
													colors.positive,
												);
											}
											ui.add(
												egui::Label::new(
													RichText::new(subtitle)
														.size(12.0)
														.color(colors.muted),
												)
												.truncate()
												.selectable(false),
											);
										}
									},
								);
							} else {
								show_name(&mut text_ui);
							}
							user_menu::show(
								&response,
								state,
								&member.user,
								user_menu::Place::Open,
								&mut self.profile,
								&mut self.user_action,
							);
							let mention = (shift_clicked(ui, &response)
								|| shift_clicked(ui, &avatar_resp))
								&& state.can_compose(list.channel);
							if mention {
								pending_mention = Some(member.user.id);
								ui.ctx().request_repaint();
							} else if !tag_clicked {
								self.profile.person_click(
									ui,
									&response,
									Some(&avatar_resp),
									&member.user,
								);
							}
						}
						None if placeholders => {
							let label = if std::mem::replace(&mut announced, true) {
								String::new()
							} else {
								language.text("loading-people")
							};
							skeleton::custom(
								ui,
								&label,
								egui::vec2(ui.available_width(), MEMBER_ROW),
								|painter, rect, fill| {
									skeleton::paint_row(painter, fill, rect, PENDING_MEMBER, index);
								},
							);
						}
						None => {
							ui.allocate_exact_size(
								egui::vec2(ui.available_width(), MEMBER_ROW),
								egui::Sense::hover(),
							);
						}
					}
				}
			});
		ui.spacing_mut().item_spacing.y = row_spacing;
		if let Some(user) = pending_mention {
			self.pending_mention = Some(user);
		}
		if lazy && !visible.is_empty() {
			let first = visible.start;
			let mut last = visible.end.saturating_sub(1);
			if row_count < total
				&& output.state.clamped_offset().y > 0.0
				&& output.state.clamped_offset().y + output.inner_rect.height()
					>= output.content_size.y - 1.0
			{
				// Keep requesting the next chunk while at the bottom, without exposing
				// another page of empty rows before its first entry arrives.
				last = row_count;
				if state.member_slot(row_count).is_some()
					|| row_count
						.checked_sub(start)
						.is_some_and(|index| list.slots.get(index).is_some_and(Option::is_some))
				{
					self.member_extent = Some((member_key, (row_count + 100).min(total)));
					ui.ctx().request_repaint();
				}
			}
			if let Some(cmd) = state.focus_member_ranges(first, last) {
				commands.push(cmd);
			}
		}
	}
	/// A server's questions and rules beside the server rail, in place of every other pane.
	fn show_onboarding(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		if state.members.is_some() {
			commands.push(state.close_members());
		}
		let base = design::section_surface(
			ui,
			design::window_palette(ui).base,
			design::ImageSection::ServerList,
		);
		if !self.server_list_hidden() {
			egui::Panel::left("onboarding-rail")
				.resizable(false)
				.show_separator_line(false)
				.exact_size(notifications::RAIL_WIDTH)
				.frame(egui::Frame::new().fill(base).inner_margin(0))
				.show(ui, |ui| self.notification_rail(ui, state, commands));
		}
		egui::CentralPanel::default()
			.frame(egui::Frame::new().fill(base).inner_margin(0))
			.show(ui, |ui| {
				self.onboarding.page(ui, state, &mut self.avatars, commands)
			});
	}

	/// Channel sidebar: context header, scrolling list and the account card.
	fn sidebar(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		title: &str,
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		let language = self.language;
		const HEADER: f32 = 48.0;
		let banner = self
			.guild
			.and_then(|guild| state.guild(guild))
			.and_then(model::Guild::banner_key);
		// Discord's 16:9 server banner starts behind the header and holds whole rows at the head
		// of the channel list, so it scrolls away with the channels. 8px part it from them.
		let column = ui.available_rect_before_wrap();
		let rows = (((column.width() * 9.0 / 16.0).min(135.0) - HEADER) / categories::CHANNEL_ROW)
			.round()
			.max(1.0);
		let below = rows * categories::CHANNEL_ROW - 8.0;
		let scrolled = self
			.channel_list_view
			.map_or(0.0, |(_, offset)| offset.max(0.0));
		let art = banner.map(|key| {
			let seen = egui::Rect::from_min_max(
				column.min,
				egui::pos2(
					column.right(),
					column.top() + (HEADER + below - scrolled).max(HEADER),
				),
			);
			// An animated banner plays only under the pointer.
			let hovered = ui.rect_contains_pointer(seen);
			let color = colors.accent.gamma_multiply(0.4);
			self.avatars
				.guild_banner(ui.ctx(), key, hovered, color, state.demo)
		});
		// A banner that failed to load gives its rows back.
		self.banner_rows = match art {
			Some(Ok(_) | Err(true)) => rows as usize,
			_ => 0,
		};
		// How far the header has turned from the banner's top into the plain bar: not at all at
		// rest, fully once the banner has scrolled away, and ahead of the scroll in between.
		let bar = |offset: f32| {
			let left = 1.0 - (offset / below).clamp(0.0, 1.0);
			1.0 - left * left
		};
		let on_banner = matches!(art, Some(Ok(_))) && bar(scrolled) < 0.5;
		let rule = if matches!(art, Some(Ok(_))) {
			bar(scrolled)
		} else {
			1.0
		};
		// Reserved under the name and under the list; filled once the list reports its scroll.
		let mut backdrop = None;
		// Home's search spans the list; a server's name lines up with the channel icons.
		let inset: i8 = if self.guild.is_some() { 16 } else { 8 };
		egui::Panel::top("sidebar-header")
			.exact_size(HEADER)
			.show_separator_line(false)
			.frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(inset, 0)))
			.show(ui, |ui| {
				let rect = ui.max_rect();
				backdrop = Some((
					(
						ui.painter().add(egui::Shape::Noop),
						ui.painter().add(egui::Shape::Noop),
					),
					rect.expand2(egui::vec2(f32::from(inset), 0.0)),
				));
				ui.horizontal_centered(|ui| {
					if let Some(guild) = self.guild {
						if self.server_list_hidden() {
							self.home_button(ui, state, commands, on_banner);
						}
						self.server_menu.header(
							ui,
							state,
							guild,
							title,
							15.0 * f32::from(self.text_sizes.channels) / 100.0,
							on_banner,
						);
						return;
					}
					self.find_conversation(ui);
				});
				ui.painter().hline(
					rect.x_range().expand(f32::from(inset)),
					rect.bottom(),
					egui::Stroke::new(1.0, colors.border.gamma_multiply(rule)),
				);
			});
		let under_list = ui.painter().add(egui::Shape::Noop);
		egui::Frame::new()
			.inner_margin(egui::Margin {
				left: 8,
				right: 8,
				top: if self.banner_rows > 0 { 0 } else { 8 },
				bottom: 0,
			})
			.show(ui, |ui| {
				if let Some(guild) = self.guild
					&& state
						.guild(guild)
						.is_some_and(|g| g.premium_progress_bar_enabled == Some(true))
				{
					let boosts = state
						.guild(guild)
						.and_then(|g| g.premium_subscription_count)
						.unwrap_or(0);
					let goal = model::Guild::BOOST_GOAL;
					let done = boosts >= goal;
					let count = crate::i18n::translate_args(
						"boost-goal-count",
						&[("boosts", &boosts.to_string()), ("goal", &goal.to_string())],
					);
					// Display only until the Server Boosts screen lands (#1556):
					// Sense::hover so it never promises navigation it cannot do.
					let (rect, response) = ui.allocate_exact_size(
						egui::vec2(ui.available_width(), 26.0),
						egui::Sense::hover(),
					);
					let painter = ui.painter();
					let radius = 13.0;
					painter.rect_filled(rect, radius, colors.hover);
					if boosts > 0 {
						let frac = (boosts as f32 / goal.max(1) as f32).clamp(0.0, 1.0);
						let inner = rect.shrink(2.0);
						let fill = egui::Rect::from_min_size(
							inner.min,
							egui::vec2(
								(inner.width() * frac)
									.max(inner.height())
									.min(inner.width()),
								inner.height(),
							),
						);
						let pink = egui::Color32::from_rgb(0xff, 0x4c, 0xd2);
						painter.rect_filled(fill, radius - 2.0, pink.gamma_multiply(0.35));
					}
					let label = if done {
						crate::i18n::translate("boost-goal-complete")
					} else {
						crate::i18n::translate("boost-goal")
					};
					let font = egui::FontId::proportional(12.0);
					let count_galley =
						painter.layout_no_wrap(count.clone(), font.clone(), colors.text);
					let chevron_w = 18.0;
					let count_left = rect.right() - chevron_w - count_galley.size().x - 4.0;
					let label_max = (count_left - rect.left() - 16.0).max(0.0);
					let label_galley =
						painter.layout_no_wrap(label.clone(), font.clone(), colors.text);
					let shown_label = if label_galley.size().x > label_max {
						// Reserve/measure: clip the label to the space left beside the
						// count instead of painting over it at narrow widths. The
						// ellipsis counts against the budget, and if even it alone
						// does not fit, paint nothing.
						let ellipsis_w = painter
							.layout_no_wrap("…".to_owned(), font.clone(), colors.text)
							.size()
							.x;
						if ellipsis_w > label_max {
							String::new()
						} else {
							let mut shown = String::new();
							for ch in label.chars() {
								let candidate = format!("{shown}{ch}");
								let w = painter
									.layout_no_wrap(candidate.clone(), font.clone(), colors.text)
									.size()
									.x;
								if w + ellipsis_w > label_max {
									break;
								}
								shown = candidate;
							}
							format!("{shown}…")
						}
					} else {
						label.clone()
					};
					let label_galley =
						painter.layout_no_wrap(shown_label, font.clone(), colors.text);
					painter.galley(
						egui::pos2(
							rect.left() + 8.0,
							rect.center().y - label_galley.size().y / 2.0,
						),
						label_galley,
						colors.text,
					);
					painter.galley(
						egui::pos2(count_left, rect.center().y - count_galley.size().y / 2.0),
						count_galley,
						colors.text,
					);
					icons::paint(
						painter,
						icons::Icon::ChevronRight,
						egui::Rect::from_min_size(
							egui::pos2(rect.right() - 16.0, rect.center().y - 5.0),
							egui::vec2(10.0, 10.0),
						),
						colors.text,
					);
					let accessible = format!("{label}, {count}");
					response.widget_info(|| {
						egui::WidgetInfo::labeled(
							egui::Role::Label,
							ui.is_enabled(),
							accessible.clone(),
						)
					});
					ui.add_space(8.0);
				}
				if !self.channel_preferences_status.is_empty() {
					ui.colored_label(
						design::palette(ui).warning,
						crate::i18n::translate_if_key(self.channel_preferences_status),
					);
					if ui.button(language.text("retry-shortcuts")).clicked() {
						if self.channel_preferences_loaded {
							self.channel_preferences_changed = true;
						} else {
							self.channel_preferences_reload = true;
						}
					}
				}
				if let Some(command) = state.request_sidebar_forum_posts(self.guild) {
					commands.push(command);
				}
				let select = self.channel_list(ui, state);
				if let Some((guild, channel, user)) = self.stream_preview_request.take()
					&& let Some(command) = state.request_stream_preview(guild, channel, user)
				{
					commands.push(command);
				}
				self.apply_stream_preview_watch(state, commands);
				self.apply_watch_request(state);
				if let Some((channel, action)) = self.channel_move.take()
					&& let Some(command) = state.request_channel_action(channel, action)
				{
					commands.push(command);
				}
				if let Some(id) = select
					&& let Some(command) = state.select(id)
				{
					commands.push(command);
				}
				self.apply_voice_join(state, commands);
				self.take_archive_request(state, commands);
			});
		if self.banner_rows > 0
			&& let Some(art) = art
			&& let Some(((under_name, under_shade), header)) = backdrop
			&& let Some((list, offset)) = self.channel_list_view
		{
			let top = list.top() - offset;
			let frame = egui::Rect::from_min_max(
				egui::pos2(header.left(), top - HEADER),
				egui::pos2(header.right(), top + below),
			);
			let listed = ui.painter().with_clip_rect(egui::Rect::from_min_max(
				egui::pos2(header.left(), list.top()),
				egui::pos2(header.right(), list.bottom()),
			));
			match art {
				Ok(texture) => {
					let uv = avatars::cover_uv(texture.resolution_vec2(), frame.size());
					listed.set(
						under_list,
						egui::Shape::image(texture.id(), frame, uv, egui::Color32::WHITE),
					);
					// At rest the name sits on the banner under a shade that fades out by the
					// header's lower edge. Scrolling thins both away, leaving the plain bar.
					let fade = 1.0 - bar(offset.max(0.0));
					let seen = header.intersect(frame);
					if fade > 0.0 && seen.is_positive() {
						// The image mesh keeps the rounded corner of the surface the lists
						// sit on; the shade is a separate layer so transparent texels are covered too.
						let radius = if design::has_window_background(ui) {
							0.0
						} else {
							8.0f32.min(seen.height())
						};
						const STEPS: usize = 8;
						let mut outline = Vec::with_capacity(STEPS + 4);
						for step in 0..=STEPS {
							let angle = std::f32::consts::FRAC_PI_2 * step as f32 / STEPS as f32;
							outline.push(
								seen.left_top()
									+ egui::vec2(1.0 - angle.cos(), 1.0 - angle.sin()) * radius,
							);
						}
						outline.extend([seen.right_top(), seen.right_bottom(), seen.left_bottom()]);
						let mut mesh = egui::Mesh::with_texture(texture.id());
						let mut scrim = egui::Mesh::default();
						let level = (255.0 * fade) as u8;
						for pos in std::iter::once(seen.center()).chain(outline) {
							let at = (pos - frame.min) / frame.size();
							let shade = 150.0 / 255.0
								* fade
								* (1.0 - (pos.y - header.top()) / header.height()).clamp(0.0, 1.0);
							mesh.vertices.push(egui::epaint::Vertex {
								pos,
								uv: uv.min + at * uv.size(),
								color: egui::Color32::from_rgba_premultiplied(
									level, level, level, level,
								),
							});
							scrim.vertices.push(egui::epaint::Vertex {
								pos,
								uv: egui::Pos2::ZERO,
								color: egui::Color32::from_rgba_premultiplied(
									0,
									0,
									0,
									(shade * 255.0) as u8,
								),
							});
						}
						let rim = mesh.vertices.len() as u32 - 1;
						for point in 1..=rim {
							mesh.add_triangle(0, point, point % rim + 1);
							scrim.add_triangle(0, point, point % rim + 1);
						}
						ui.painter()
							.with_clip_rect(header)
							.set(under_name, egui::Shape::mesh(mesh));
						ui.painter()
							.with_clip_rect(header)
							.set(under_shade, egui::Shape::mesh(scrim));
					}
				}
				Err(_) => listed.set(
					under_list,
					egui::Shape::rect_filled(frame, 0, skeleton::fill(ui)),
				),
			}
		}
	}
	/// Home's sidebar header: the button that opens the conversation switcher.
	fn find_conversation(&mut self, ui: &mut egui::Ui) {
		let language = self.language;
		let ready =
			!self.ime_active && !ui.input(|input| input.events.iter().any(ime_updates_text));
		// The label centres itself, so without vertical padding the button keeps its height.
		ui.spacing_mut().button_padding.y = 0.0;
		let find = ui
			.add_enabled_ui(ready, |ui| {
				ui.add_sized(
					[ui.available_width(), 32.0],
					egui::Button::new(design::medium(ui, language.text("find-conversation"), 14.0))
						.truncate(),
				)
			})
			.inner
			.on_hover_text(language.text("find-conversation-tooltip"));
		find.widget_info(|| {
			egui::WidgetInfo::labeled(
				egui::Role::Button,
				ui.is_enabled(),
				language.text("find-conversation"),
			)
		});
		if find.clicked() {
			self.switcher.open(ui.ctx());
		}
	}
	/// Account card; while in a call it grows upward with the call header and quick actions.
	fn account_card(&mut self, ui: &mut egui::Ui, state: &mut State, commands: &mut Vec<Command>) {
		let colors = design::palette(ui);
		let language = self.language;
		let mut anchor = None;
		let in_call = state.voice.active.is_some();
		let (card_fill, card_edge) = design::account_card_surface(ui);
		// A see-through card has no coat of its own; the presence ring cuts out the strip's.
		let ring = if card_fill.a() == 0 {
			design::section_surface(
				ui,
				design::window_palette(ui).base,
				design::ImageSection::ServerList,
			)
		} else {
			card_fill
		};
		let card = egui::Frame::new()
			.fill(card_fill)
			.corner_radius(8)
			.inner_margin(0)
			.show(ui, |ui| {
				ui.set_width(ui.available_width());
				ui.spacing_mut().item_spacing.y = 0.0;
				let divider = |ui: &mut egui::Ui| {
					let (line, _) = ui.allocate_exact_size(
						egui::vec2(ui.available_width(), 1.0),
						egui::Sense::hover(),
					);
					ui.painter().rect_filled(line, 0, colors.border);
				};
				if self.shows_update_banner() {
					self.update_banner(ui);
					divider(ui);
				}
				if !state.demo
					&& state.auth == client_core::auth::AuthState::Authenticated
					&& !state.gateway_connected
				{
					let first = !self.shows_update_banner();
					self.reconnecting_banner(ui, first, state.cached_startup);
					divider(ui);
				}
				if in_call {
					if self.voice_stream_section(ui, state) {
						divider(ui);
					}
					self.voice_card_section(ui, state, commands);
					divider(ui);
				}
				// Reserved before the avatar so the identity hover fill stays behind it.
				let highlight = ui.painter().add(egui::Shape::Noop);
				let mut identity_hover = None;
				let mut avatar_rect = None;
				let mut avatar_focused = false;
				egui::Frame::new()
					.inner_margin(egui::Margin::symmetric(8, 6))
					.show(ui, |ui| {
						ui.set_width(ui.available_width());
						ui.with_layout(design::start_layout(egui::Align::Center), |ui| {
							ui.spacing_mut().item_spacing.x = 8.0;
							if let Some(user) = &state.user {
								let avatar = self.avatars.show(ui, user, 32.0, state.demo);
								avatar_rect = Some(avatar.rect);
								avatar_focused = avatar.has_focus();
								avatar.widget_info(|| {
									egui::WidgetInfo::labeled(
										egui::Role::Button,
										true,
										language.text("profile-and-status"),
									)
								});
								if avatar.has_focus() {
									ui.painter().rect_stroke(
										avatar.rect.expand(2.0),
										4,
										egui::Stroke::new(1.0, colors.accent),
										egui::StrokeKind::Inside,
									);
								}
								user_menu::show(
									&avatar,
									state,
									user,
									user_menu::Place::Nowhere,
									&mut self.profile,
									&mut self.user_action,
								);
								design::presence_dot(
									ui,
									avatar.rect,
									self.shown_presence_status().wire(),
									ring,
								);
								anchor =
									Some(avatar.on_hover_text(language.text("profile-and-status")));
							}
							ui.with_layout(design::end_layout(egui::Align::Center), |ui| {
								ui.spacing_mut().item_spacing.x = 2.0;
								let settings = icons::button(
									ui,
									icons::Icon::Gear,
									32.0,
									&language.text("user-settings"),
								);
								if settings.clicked() {
									self.settings.open = true;
									egui::Popup::close_all(ui.ctx());
								}
								self.mute_toggle_with_settings(ui, state, commands, true);
								ui.add_space(4.0);
								self.mute_toggle_with_settings(ui, state, commands, false);
								ui.with_layout(design::start_layout(egui::Align::Center), |ui| {
									let identity_right = ui.max_rect().right();
									let account_text =
										if !self.own_presence.custom_status.is_empty() {
											self.own_presence.custom_status.clone()
										} else if let Some(text) = profiles::subtitle(
											None,
											profiles::account_activities(state),
										) {
											text
										} else if state.demo {
											language.text("offline-preview")
										} else if state.gateway_connected {
											language.text(account_menu::presence_status_key(
												self.shown_presence_status(),
											))
										} else {
											language.text("reconnecting")
										};
									let identity = ui
										.vertical(|ui| {
											ui.spacing_mut().item_spacing.y = 0.0;
											let name = state.user.as_ref().map_or_else(
												|| language.text("your-account"),
												|u| u.name.clone(),
											);
											name_styles::label(
												ui,
												state.user.as_ref().and_then(name_styles::style),
												&name,
												egui::FontId::new(
													14.0,
													design::semibold_family(ui.ctx()),
												),
												None,
												card_fill,
												colors.text_strong,
												egui::Sense::hover(),
												true,
												false,
											);
											ui.add(
												egui::Label::new(
													RichText::new(&account_text)
														.size(12.0)
														.color(colors.muted),
												)
												.truncate()
												.selectable(false),
											);
										})
										.response;
									let identity = ui
										.interact(
											identity.rect,
											ui.scope_id().with("account-identity"),
											egui::Sense::click(),
										)
										.on_hover_text(format!(
											"{}\n{}",
											language.text("profile-and-status"),
											account_text
										));
									identity.widget_info(|| {
										egui::WidgetInfo::labeled(
											egui::Role::Button,
											true,
											language.text("profile-and-status"),
										)
									});
									let union = avatar_rect
										.map_or(identity.rect, |rect| rect.union(identity.rect));
									let left = avatar_rect
										.map_or(identity.rect.left(), |rect| rect.left());
									let height = union.height().max(32.0) + 8.0;
									let full_left = left - 4.0;
									// Leave a gap before the voice controls, but never stop under long text.
									let hover_right = (full_left
										+ (identity_right - full_left) * 0.9)
										.max(identity.rect.right() + 4.0)
										.min(identity_right);
									let hover_rect = egui::Rect::from_min_max(
										egui::pos2(full_left, union.center().y - height * 0.5),
										egui::pos2(hover_right, union.center().y + height * 0.5),
									);
									let focused = identity.has_focus() || avatar_focused;
									// The empty tail of the hover rectangle joins the identity's click
									// target without covering the avatar's own context menu. It spans
									// the unpadded row so the menu anchor does not move up.
									let space = if design::is_rtl() {
										(identity.rect.left() > hover_rect.left()).then(|| {
											ui.interact(
												egui::Rect::from_min_max(
													egui::pos2(hover_rect.left(), union.top()),
													egui::pos2(
														identity.rect.left(),
														union.bottom(),
													),
												),
												ui.scope_id().with("account-identity-space"),
												egui::Sense::CLICK,
											)
										})
									} else {
										(identity.rect.right() < hover_rect.right()).then(|| {
											ui.interact(
												egui::Rect::from_min_max(
													egui::pos2(identity.rect.right(), union.top()),
													egui::pos2(hover_rect.right(), union.bottom()),
												),
												ui.scope_id().with("account-identity-space"),
												egui::Sense::CLICK,
											)
										})
									};
									if let Some(av) = anchor.take() {
										if identity.has_focus() {
											ui.painter().rect_stroke(
												identity.rect.expand(2.0),
												4,
												egui::Stroke::new(1.0, colors.accent),
												egui::StrokeKind::Inside,
											);
										}
										let click = if let Some(space) = space {
											identity.union(space)
										} else {
											identity
										};
										anchor = Some(av.union(click));
									}
									identity_hover = Some((hover_rect, focused));
								});
							});
						});
					});
				if let Some((rect, focused)) = identity_hover
					&& (focused || ui.rect_contains_pointer(rect))
				{
					ui.painter().set(
						highlight,
						egui::Shape::rect_filled(
							rect,
							6,
							design::row_highlight(ui, colors.hover, 1.0),
						),
					);
				}
			});
		// Painted over the frame rather than as its stroke, so the card keeps the composer's height.
		ui.painter()
			.rect_stroke(card.response.rect, 8, card_edge, egui::StrokeKind::Inside);
		if let Some(anchor) = anchor {
			self.account_menu(&anchor, state, commands);
		}
	}
	/// Conversation header: channel identity on the left, tools and search on the right.
	#[allow(clippy::too_many_arguments)]
	fn channel_header(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		selected_voice: bool,
		show_members: bool,
		wide_members: bool,
		outside_chat: bool,
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		egui::Panel::top("channel-header")
			.exact_size(48.0)
			.show_separator_line(false)
			.frame(
				egui::Frame::new()
					// Like the composer, the header shares the conversation's single coat.
					.fill(if design::has_section_background(ui) {
						design::section_surface(
							ui,
							design::window_palette(ui).chat,
							design::ImageSection::TopBar,
						)
					} else if outside_chat {
						// Spanning the search pane or docked profile, the header sits outside the
						// central panel, so it paints the chat coat that panel would otherwise provide.
						design::window_palette(ui).chat
					} else {
						egui::Color32::TRANSPARENT
					})
					.inner_margin(egui::Margin::symmetric(16, 0)),
			)
			.show(ui, |ui| {
				let rect = ui.max_rect();
				ui.painter().hline(
					rect.x_range().expand(16.0),
					rect.bottom(),
					egui::Stroke::new(1.0, colors.border),
				);
				self.channel_header_row(
					ui,
					state,
					selected_voice,
					show_members,
					wide_members,
					commands,
				);
			});
	}

	/// The header's avatar, name and actions; the DM call stage draws it over the call.
	pub(crate) fn channel_header_row(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		selected_voice: bool,
		show_members: bool,
		wide_members: bool,
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		let language = self.language;
		let channel = state.selected.and_then(|id| state.channel(id)).cloned();
		let dm = channel
			.as_ref()
			.is_some_and(|c| c.kind == 1 && c.guild.is_none());
		let shortcuts_available = self.shortcuts_available(state);
		ui.with_layout(design::start_layout(egui::Align::Center), |ui| {
			ui.spacing_mut().item_spacing.x = 8.0;
			let voice_chat_label = language.text(if self.voice_chat_open {
				"hide-chat"
			} else {
				"show-chat"
			});
			match channel.as_ref() {
				Some(c) if c.guild.is_none() && c.kind == 3 => {
					let avatar = self.avatars.show_group(ui, c, 24.0, state.demo);
					self.group_menu.context(
						&avatar,
						state,
						c,
						shortcuts::ShortcutView::new(
							&self.channel_preferences,
							shortcuts_available,
						),
					);
				}
				Some(c) if c.guild.is_none() => {
					if let Some(user) = c.recipients.first() {
						// Header avatar identifies the conversation; the profile is a
						// context-menu action, not a click target.
						let avatar = self.avatars.show_plain(ui, user, 24.0, state.demo);
						if dm {
							user_menu::show_with_pin(
								&avatar,
								state,
								user,
								user_menu::Place::Conversation(c.id),
								&mut self.profile,
								&mut self.user_action,
								Some(shortcuts::ShortcutView::new(
									&self.channel_preferences,
									shortcuts_available,
								)),
							);
						}
						let (status, _, _, clients) = profiles::presence(state, user.id, None);
						let status = profiles::shown_status(state, user.id, status);
						if dm && state.direct_typing(c.id, std::time::Instant::now()) {
							profiles::typing_badge(ui, avatar.rect, status, colors.sidebar);
						} else if dm && let Some(status) = status {
							profiles::presence_badge(
								ui,
								avatar.rect,
								status,
								clients,
								colors.sidebar,
							);
						}
					} else {
						icons::inline(ui, icons::Icon::People, 22.0, colors.muted);
					}
				}
				Some(c) => {
					let locked = c.is_guild_voice() && voice::voice_channel_locked(state, c);
					let icon = match c.kind {
						_ if locked => icons::Icon::Lock,
						2 => icons::Icon::Speaker,
						5 => icons::Icon::Megaphone,
						13 => icons::Icon::Stage,
						15 | 16 => icons::Icon::Forum,
						10..=12 => icons::Icon::Thread,
						_ => icons::Icon::Hash,
					};
					let (glyph, _) =
						ui.allocate_exact_size(egui::Vec2::splat(22.0), egui::Sense::hover());
					// The same lock corner as the channel's row in the list.
					let access = state.channel_access(c.id);
					if locked || !access.limited() {
						icons::paint(ui.painter(), icon, glyph, colors.muted);
					} else {
						channel_marks::paint_glyph(ui.painter(), access, icon, glyph, colors.muted);
						channel_marks::paint_lock(ui.painter(), glyph, colors.muted);
					}
				}
				None => {}
			}
			ui.with_layout(design::end_layout(egui::Align::Center), |ui| {
				ui.spacing_mut().item_spacing.x = 4.0;
				if selected_voice
					&& icons::toggle(
						ui,
						icons::Icon::Forum,
						32.0,
						self.voice_chat_open,
						&voice_chat_label,
					)
					.clicked()
				{
					self.voice_chat_open = !self.voice_chat_open;
					self.focus_switched_composer = self.voice_chat_open;
				}
				if let Some(c) = channel
					.as_ref()
					.filter(|c| c.guild.is_none() && c.kind == 3)
				{
					self.group_menu.dropdown(
						ui,
						state,
						c,
						shortcuts::ShortcutView::new(
							&self.channel_preferences,
							shortcuts_available,
						),
					);
					let slots = state.group_dm_slots(c.id);
					let available = slots.is_some_and(|slots| slots > 0)
						&& (state.demo || state.gateway_connected)
						&& !state.group_action_pending();
					let button = ui
						.add_enabled_ui(available, |ui| {
							icons::button(
								ui,
								icons::Icon::AddPeople,
								32.0,
								&crate::i18n::translate("group-add-title"),
							)
						})
						.inner;
					if slots == Some(0) {
						button
							.clone()
							.on_disabled_hover_text(crate::i18n::translate("group-add-full"));
					}
					if button.clicked() {
						self.new_message.open_for_group(state, c.id);
					}
				}
				// Beside an open post the forum's header keeps only the forum's own tools.
				let listing = self.split.pair().is_some_and(|pair| pair.forum);
				if state.selected.is_some() && !selected_voice {
					// A parent channel beside its thread has no room for the search field.
					let narrow = self.split.pair().is_some();
					if narrow {
						if !listing
							&& ui
								.add_enabled_ui(state.can_search(), |ui| {
									icons::button(
										ui,
										icons::Icon::Search,
										32.0,
										&language.text("search-conversation"),
									)
								})
								.inner
								.clicked()
						{
							self.search.toggle(false);
						}
					} else if self.search.open && !self.search.pins() {
						ui.allocate_ui_with_layout(
							egui::vec2(
								search::SEARCH_WIDTH
									.min(ui.available_width() * 0.5)
									.max(120.0),
								28.0,
							),
							egui::Layout::left_to_right(egui::Align::Center),
							|ui| self.search.header_input(ui, state, commands),
						);
					} else {
						// Search pill.
						let (pill, response) = ui.allocate_exact_size(
							egui::vec2(search::SEARCH_WIDTH, 28.0),
							egui::Sense::click(),
						);
						let enabled = state.can_search();
						response.widget_info(|| {
							egui::WidgetInfo::labeled(
								egui::Role::Button,
								enabled,
								search::scope_hint(state),
							)
						});
						ui.painter()
							.rect_filled(pill, 6, design::glass(ui, colors.raised).0);
						let pill_text = if enabled {
							colors.muted
						} else {
							colors.muted.gamma_multiply(0.5)
						};
						let (text_pos, _text_align, icon_center) = if design::is_rtl() {
							(
								pill.right_center() - egui::vec2(10.0, 0.0),
								egui::Align2::RIGHT_CENTER,
								pill.left_center() + egui::vec2(14.0, 0.0),
							)
						} else {
							(
								pill.left_center() + egui::vec2(10.0, 0.0),
								egui::Align2::LEFT_CENTER,
								pill.right_center() - egui::vec2(14.0, 0.0),
							)
						};
						{
							let label = search::scope_hint(state);
							let max_width = (pill.width() - 44.0).max(1.0);
							// Measure against the pill's actual width so the hint elides
							// with an ellipsis instead of being cut by a clip or a cap.
							let mut job = egui::text::LayoutJob::simple_singleline(
								label,
								egui::FontId::proportional(13.0),
								pill_text,
							);
							job.wrap = egui::text::TextWrapping::truncate_at_width(max_width);
							let galley = ui.painter().layout_job(job);
							let text_x = if design::is_rtl() {
								text_pos.x - galley.size().x
							} else {
								text_pos.x
							};
							ui.painter().galley(
								egui::pos2(text_x, text_pos.y - galley.size().y / 2.0),
								galley,
								pill_text,
							);
						}
						icons::paint(
							ui.painter(),
							icons::Icon::Search,
							egui::Rect::from_center_size(icon_center, egui::Vec2::splat(16.0)),
							pill_text,
						);
						if enabled
							&& response
								.on_hover_text(language.text("search-conversation"))
								.clicked()
						{
							if state.archives.is_some() {
								commands.push(state.clear_archives());
							}
							self.search.toggle(false);
						}
					}
					ui.add_space(4.0);
					// A one-to-one DM docks the other person's profile instead of a member list.
					let direct = state
						.selected
						.and_then(|id| state.channel(id))
						.is_some_and(|channel| channel.kind == 1)
						// Narrow windows keep the member dialog for every conversation.
						&& wide_members;
					let (icon, label) = if !direct {
						(icons::Icon::People, language.text("show-member-list"))
					} else if show_members {
						(icons::Icon::Profile, language.text("hide-user-profile"))
					} else {
						(icons::Icon::Profile, language.text("show-user-profile"))
					};
					if !listing && icons::toggle(ui, icon, 32.0, show_members, &label).clicked() {
						if self.split.pair().is_some() {
							// The thread's column makes room for the parent's member list.
							*self.members_preference(state) = true;
							self.split.close();
						} else if wide_members {
							let shown = self.members_preference(state);
							*shown = !*shown;
						} else {
							self.members_narrow_open = !self.members_narrow_open;
						}
					}
					let pins_open = self.search.open && self.search.pins();
					if !listing {
						let pins = ui
							.add_enabled_ui(state.can_search() || pins_open, |ui| {
								icons::toggle(
									ui,
									icons::Icon::Pin,
									32.0,
									pins_open,
									&language.text("pinned-messages"),
								)
							})
							.inner;
						if pins.clicked()
							&& self.search.toggle(true)
							&& let Some(command) = state.request_pins()
						{
							commands.push(command);
						}
						self.pins_anchor =
							(self.search.open && self.search.pins()).then_some(pins.rect);
					}
					if let Some(c) = channel
						.as_ref()
						.filter(|c| c.guild.is_some() && matches!(c.kind, 0 | 5 | 15 | 16))
					{
						let allowed = state.can_archive(c.id, model::archives::Kind::Public);
						let archive = ui
							.add_enabled_ui(allowed, |ui| {
								icons::button(
									ui,
									icons::Icon::Thread,
									32.0,
									&language.text("threads"),
								)
							})
							.inner;
						if archive.clicked() {
							self.archive_parent = Some(c.id);
						}
					}
					if channel
						.as_ref()
						.is_some_and(|c| state.is_thread_channel(c.id))
					{
						let jump = ui
							.add_enabled_ui(state.can_jump_start(), |ui| {
								icons::button(
									ui,
									icons::Icon::ArrowUp,
									32.0,
									&language.text("jump-to-first-message"),
								)
							})
							.inner;
						if jump.clicked()
							&& let Some(command) = self.timeline.jump_to_start(state)
						{
							commands.push(command);
						}
					}
					let can_reload = state.selected.is_some_and(|id| {
						if state.is_forum(id) {
							state.can_load_posts(id) && !state.posts.loading
						} else {
							state.freshness != Freshness::Loading && state.can_read_history(id)
						}
					});
					let can_reconnect = state.auth == client_core::auth::AuthState::Authenticated
						&& !state.gateway_connected;
					let reload = ui
						.add_enabled_ui(can_reload || can_reconnect, |ui| {
							icons::button(
								ui,
								icons::Icon::Reload,
								32.0,
								&language.text("reload-history"),
							)
						})
						.inner;
					if reload.clicked() {
						if can_reconnect {
							self.reconnect_requested = true;
						}
						if can_reload {
							commands.push(state.history(None));
							self.timeline.follow_latest(state);
						}
					}
				}
				if let Some(channel) = state.selected.filter(|_| {
					channel
						.as_ref()
						.is_some_and(|c| c.guild.is_none() && matches!(c.kind, 1 | 3))
				}) {
					self.voice_settings(ui, state.demo, state.voice.active.is_some());
					self.call_button(ui, state, channel, commands);
				}
				ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
					// Centre the name block in the fixed-height header even without a subtitle.
					let name = channel.as_ref().map_or_else(
						|| language.text("direct-messages"),
						|c| state.conversation_name(c).to_owned(),
					);
					let subtitle = channel
						.as_ref()
						.filter(|_| dm)
						.and_then(|c| c.recipients.first())
						.and_then(|user| {
							let (_, custom, activities, _) =
								profiles::presence(state, user.id, None);
							profiles::subtitle(custom, activities)
						});
					let in_call = state.voice.active.as_ref().is_some_and(|call| {
						Some(call.channel) == state.selected
							&& matches!(
								call.phase,
								client_core::voice::Phase::Connected
									| client_core::voice::Phase::Waiting
							)
					});
					// The "In a call" label beside the name already says it while we share the call.
					let in_voice = !in_call
						&& channel
							.as_ref()
							.filter(|_| dm)
							.and_then(|channel| channel.recipients.first())
							.is_some_and(|user| profiles::user_in_voice(state, user.id));
					let name_size = 15.0 * f32::from(self.text_sizes.channels) / 100.0;
					let name_height = ui
						.painter()
						.layout_no_wrap(
							name.to_owned(),
							egui::FontId::new(name_size, design::semibold_family(ui.ctx())),
							colors.text_strong,
						)
						.size()
						.y;
					let subtitle_height = subtitle.as_ref().map_or(0.0, |text| {
						1.0 + ui
							.painter()
							.layout_no_wrap(
								text.clone(),
								egui::FontId::proportional(12.0),
								colors.muted,
							)
							.size()
							.y
					});
					let subtitle_height = if in_voice {
						subtitle_height.max(16.0)
					} else {
						subtitle_height
					};
					ui.vertical(|ui| {
						ui.add_space(
							((ui.available_height() - name_height - subtitle_height) / 2.0)
								.max(0.0),
						);
						ui.spacing_mut().item_spacing.y = 1.0;
						// Keep the status row at its text height so the measured centring holds.
						ui.spacing_mut().interact_size.y = 0.0;
						ui.add(
							egui::Label::new(
								design::semibold(ui, name, name_size).color(colors.text_strong),
							)
							.truncate(),
						);
						{
							if subtitle.is_some() || in_voice {
								ui.horizontal(|ui| {
									ui.spacing_mut().item_spacing.x = 4.0;
									profiles::voice_badge(ui, in_voice, subtitle.is_some());
									if let Some(text) = subtitle {
										ui.add(
											egui::Label::new(
												RichText::new(&text).size(12.0).color(colors.muted),
											)
											.truncate(),
										)
										.on_hover_text(text);
									}
								});
							}
						}
					});
					// Discord's channel description, on one line; hovering shows all of it.
					if let Some(topic) = channel.as_ref().and_then(|c| c.topic.as_deref())
						&& ui.available_width() > 60.0
					{
						ui.spacing_mut().item_spacing.x = 8.0;
						ui.add_space(4.0);
						let (dot, _) =
							ui.allocate_exact_size(egui::Vec2::splat(4.0), egui::Sense::hover());
						ui.painter().circle_filled(
							dot.center(),
							2.0,
							colors.muted.gamma_multiply(0.5),
						);
						let line = topic.split_whitespace().collect::<Vec<_>>().join(" ");
						ui.add(
							egui::Label::new(RichText::new(line).size(13.0).color(colors.muted))
								.truncate()
								.selectable(false)
								.show_tooltip_when_elided(false),
						)
						.on_hover_text(topic);
					}
					if in_call {
						ui.add_space(4.0);
						icons::inline(ui, icons::Icon::InCall, 16.0, colors.positive);
						ui.add(
							egui::Label::new(
								design::medium(ui, language.text("in-a-call"), 14.0)
									.color(colors.positive),
							)
							.selectable(false),
						);
					}
				});
			});
		});
	}
	fn clear_draft(&mut self, state: &mut State, channel: Id) {
		if self.draft_restore_pending {
			// Preserve an explicit clear until the outstanding disk snapshot is merged.
			state.drafts.insert(channel, String::new());
		} else {
			state.drafts.remove(&channel);
		}
		self.draft_changes.push(channel);
	}
	fn restore_pending(&mut self, state: &mut State, channel: Id, nonce: &str) {
		if let Some(index) = state.pending.iter().position(|p| {
			p.nonce == nonce && p.channel == channel && p.delivery != model::Delivery::Sending
		}) {
			if !state.drafts.contains_key(&channel) && state.drafts.len() >= 64 {
				state.status = "status-draft-budget-full";
			} else if state.pending[index].reply_conflicts(state.reply) {
				// Restoring now would send this text to the newer reply's author.
				state.status = "status-cancel-reply-before-restore";
			} else if state.drafts.get(&channel).is_none_or(String::is_empty) {
				let pending = state.pending.remove(index);
				if !pending.attachments.is_empty() {
					state.status = "status-text-restored-reselect-attachment";
				}
				// Hand back the raw draft when the payload was rewritten, so
				// resending applies the rewrites once, not twice.
				let restored = pending.draft_content.unwrap_or(pending.content);
				state.drafts.insert(channel, restored);
				self.draft_changes.push(channel);
				// The reply goes back with its caption; a matching active reply is kept as is.
				if state.reply.is_none() && state.selected == Some(channel) {
					state.reply = pending
						.reply
						.filter(|reply| !state.timeline.is_deleted(reply.target()));
				}
			} else {
				state.status = "status-clear-draft-before-restore";
			}
		}
	}
	/// Remembers the author seen while the target was loaded, so jumping to the latest
	/// page or a send that comes back keeps naming who is being replied to.
	fn reply_author(&mut self, state: &State, target: Id) -> String {
		if let Some(message) = state.timeline.get(target) {
			if self
				.reply_author
				.as_ref()
				.is_none_or(|(id, name)| *id != target || *name != message.author.name)
			{
				self.reply_author = Some((target, message.author.name.clone()));
			}
		} else if self
			.reply_author
			.as_ref()
			.is_some_and(|(id, _)| *id != target)
		{
			self.reply_author = None;
		}
		self.reply_author
			.as_ref()
			.filter(|(id, _)| *id == target)
			.map_or_else(
				|| crate::i18n::translate("status-earlier-message"),
				|(_, name)| name.clone(),
			)
	}
	/// The device-local send-time rewrites for one outgoing text, in order: emoticons,
	/// literal replacements (also on edits when opted in; these skip only code, so a
	/// rule can match inside a link or mention's text), then, for new messages,
	/// bare times (which also skip links and markup tokens) and code-block unindent.
	/// Link cleaning, when on, runs last in [`Self::submit_composer`].
	fn outgoing_transform(&self, text: &str, edit: bool) -> (String, bool, bool) {
		let mut out = if self.convert_emoticons {
			emoticons::convert(text)
		} else {
			text.to_owned()
		};
		// Second value: replacements were skipped because they would have
		// exceeded the output budget; the pre-replacement text is kept. Third
		// value: replacements removed all text, which the
		// caller reports instead of sending an empty message.
		let mut replacements_skipped = false;
		let mut replacements_emptied = false;
		if !self.text_replace_rules.is_empty() && (!edit || self.text_replace_on_edits) {
			match outgoing::replace_rules(&out, &self.text_replace_rules) {
				Some(replaced) => {
					// Sends read `@silent` as a marker; edits send it literally.
					replacements_emptied = if edit {
						!out.trim().is_empty() && replaced.trim().is_empty()
					} else {
						!model::message_options::content(&out).0.trim().is_empty()
							&& model::message_options::content(&replaced)
								.0
								.trim()
								.is_empty()
					};
					out = replaced;
				}
				None => replacements_skipped = true,
			}
		}
		if !edit {
			if self.send_time_timestamps {
				out = outgoing::convert_times_now(&out, crate::local_time::now());
			}
			if self.unindent_code_blocks {
				out = outgoing::unindent(&out);
			}
		}
		(out, replacements_skipped, replacements_emptied)
	}

	fn submit_composer(
		&mut self,
		state: &mut State,
		ctx: &egui::Context,
		commands: &mut Vec<Command>,
	) {
		let Some(channel) = state.selected else {
			return;
		};
		if self.upload_busy || self.image_share_requested.is_some() || !state.can_send(channel) {
			return;
		}
		let draft = state.drafts.get(&channel).map_or("", String::as_str);
		if self.selected_files().is_empty()
			&& let Some(assets) = model::ImageShare::markdown_only(draft)
		{
			if assets.len() == 1
				&& state.permission(channel, model::permissions::EMBED_LINKS) == Some(true)
				&& let Some(link) = attachments::compact_artwork_link(draft)
			{
				if let Some(command) = state.prepare_artwork_link(&link) {
					self.checkpoint_sent_draft(ctx, state.generation, channel);
					self.timeline.follow_latest(state);
					commands.push(command);
				}
				return;
			}
			if !state.can_attach(channel) {
				state.status = "status-image-share-no-attach";
				return;
			}
			self.image_share_requested =
				Some((state.generation, channel, assets, draft.to_owned()));
			return;
		}
		let clean_links = self.interface_tweak_on(extensions::InterfaceTweak::CleanOutgoingLinks);
		let transformed = self.convert_emoticons
			|| self.send_time_timestamps
			|| self.unindent_code_blocks
			|| !self.text_replace_rules.is_empty();
		let mut replacements_skipped = false;
		let mut replacements_emptied = false;
		let original_draft = if transformed || clean_links {
			state.drafts.get_mut(&channel).map(|draft| {
				let (mut converted, skipped, emptied) = self.outgoing_transform(draft, false);
				replacements_skipped = skipped;
				replacements_emptied = emptied;
				if clean_links && let Some(cleaned) = clean_links::clean(&converted) {
					converted = cleaned;
				}
				std::mem::replace(draft, converted)
			})
		} else {
			None
		};
		if replacements_skipped {
			self.toasts.push(
				design::Level::Warning,
				crate::i18n::translate("composer-replacements-too-large"),
			);
		}

		// Rewrites that empty or overflow the text are reported and keep the
		// raw draft (attachment-only sends stay valid when text empties).
		if let Some(original) = &original_draft {
			let converted = state
				.drafts
				.get(&channel)
				.map_or_else(String::new, String::clone);
			let limit = state.content_limit();
			let removed_all = replacements_emptied
				&& model::message_options::content(&converted)
					.0
					.trim()
					.is_empty()
				&& self.selected_files().is_empty();
			let too_long = model::message_options::valid(original, limit, true)
				&& !model::message_options::valid(&converted, limit, true);
			if removed_all || too_long {
				state.drafts.insert(channel, original.clone());
				self.toasts.push(
					design::Level::Error,
					if removed_all {
						crate::i18n::translate("composer-replacements-removed-all-text")
					} else {
						crate::i18n::translate_args(
							"composer-rewrite-too-long",
							&[("limit", &limit.to_string())],
						)
					},
				);
				return;
			}
		}
		if let Some(command) = state.prepare_send_with_attachments(
			&self
				.selected_files()
				.iter()
				.map(|(name, _)| name.as_str())
				.collect::<Vec<_>>(),
		) {
			self.checkpoint_sent_draft(ctx, state.generation, channel);
			// Consume this selection once, before desktop dispatch.
			self.stage_pending_upload(ctx, &command);
			// Keep the raw draft with the row: restoring it must not run the
			// rewrites a second time over the submitted payload.
			if let (
				Some(original),
				Command::Send {
					nonce,
					content: submitted,
					..
				},
			) = (&original_draft, &command)
				&& original != submitted
			{
				state.remember_pending_draft(nonce, original.clone());
			}
			self.timeline.follow_latest(state);
			commands.push(command);
		} else if let Some(original) = original_draft {
			state.drafts.insert(channel, original);
		}
	}
	fn checkpoint_sent_draft(&self, ctx: &egui::Context, session: u64, channel: Id) {
		// Start the next draft at an empty checkpoint. Undo can recall the
		// submitted text locally without changing delivery or attachments.
		if let Some((generation, target, editor)) = self.composer_undo
			&& generation == session
			&& target == channel
			&& let Some(mut editor_state) = egui::TextEdit::load_state(ctx, editor)
		{
			editor_state
				.cursor
				.set_char_range(Some(egui::text::CCursorRange::one(
					egui::text::CCursor::new(0),
				)));
			editor_state.checkpoint_undo("");
			editor_state.store(ctx, editor);
		}
	}
	/// Submits message drafts or edits after applying the device conversion preference.
	/// Accept or ignore a pending message request, as in Discord's request conversation view.
	fn message_request_bar(&mut self, ui: &mut egui::Ui, state: &State, channel: Id) {
		let colors = design::palette(ui);
		let language = self.language;
		let enabled = !state.user_action_pending();
		ui.add_space(6.0);
		egui::Frame::new()
			.fill(colors.raised)
			.stroke(egui::Stroke::new(1.0, colors.border))
			.corner_radius(8)
			.inner_margin(egui::Margin::symmetric(14, 10))
			.show(ui, |ui| {
				ui.set_width(ui.available_width());
				let button = |ui: &mut egui::Ui, label: String, fill, text| {
					message_requests::text_button(ui, &label, fill, text, enabled)
				};
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing.x = 8.0;
					let actions = 2.0 * 88.0 + 8.0 + 16.0;
					ui.allocate_ui_with_layout(
						egui::vec2((ui.available_width() - actions).max(120.0), 0.0),
						egui::Layout::top_down(egui::Align::Min),
						|ui| {
							ui.spacing_mut().item_spacing.y = 2.0;
							ui.label(
								design::semibold(ui, language.text("message-request-title"), 15.0)
									.color(colors.text_strong),
							);
							ui.add(
								egui::Label::new(
									RichText::new(language.text("message-request-banner"))
										.size(13.0)
										.color(colors.muted),
								)
								.wrap(),
							);
						},
					);
					ui.with_layout(design::end_layout(egui::Align::Center), |ui| {
						if button(
							ui,
							language.text("message-request-ignore"),
							colors.selected,
							colors.text_strong,
						) {
							self.user_action = Some(user_menu::Action::MessageRequest {
								channel,
								accept: false,
							});
						}
						if button(
							ui,
							language.text("message-request-accept"),
							colors.accent,
							colors.accent_text,
						) {
							self.user_action = Some(user_menu::Action::MessageRequest {
								channel,
								accept: true,
							});
						}
					});
				});
			});
		ui.add_space(8.0);
	}
	fn clear_inactive_composer_undo(
		&mut self,
		ctx: &egui::Context,
		generation: u64,
		channel: Option<Id>,
	) {
		if let Some((owner, target, editor)) = self.composer_undo
			&& (owner != generation || channel != Some(target))
		{
			egui::text_edit::TextEditState::default().store(ctx, editor);
			self.composer_undo = None;
		}
	}

	/// Renders the message composer for a channel, or the inline editor when a message is being edited.
	/// Starts editing the last editable message on the keybind when the draft is empty and input free.
	fn composer(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		channel: Id,
		ctx: &egui::Context,
		commands: &mut Vec<Command>,
	) {
		crate::text_menu::restore_opener(ctx);
		self.clear_inactive_composer_undo(ctx, state.generation, Some(channel));
		let had_edit = self.editing.is_some();
		self.reconcile_edit(state);
		let closed_here = self.edit_closed_channel.take() == Some(channel);
		if closed_here || (had_edit && self.editing.is_none()) {
			egui::text_edit::TextEditState::default()
				.store(ctx, ui.make_persistent_id("message-edit"));
			ui.weak(crate::i18n::translate(
				"lib-composer-message-deleted-the-unchanged-edit-was-closed",
			));
			ctx.request_repaint();
			return;
		}
		let colors = crate::design::palette(ui);
		let timestamp_blocked = self.timestamp_picker.is_open();
		let keyboard_enabled = !timestamp_blocked
			&& !self.switcher_frame
			&& !self.switcher.is_open()
			&& ctx.memory(|memory| memory.top_modal_layer().is_none());
		if keyboard_enabled
			&& self.editing.is_none()
			&& !self.ime_active
			&& !ctx.input(crate::text_menu::menu_key_pressed)
			&& !egui::Popup::is_any_open(ctx)
			&& ctx.memory(|memory| memory.has_focus(ui.make_persistent_id("message-input")))
			&& state.drafts.get(&channel).is_none_or(String::is_empty)
			&& ctx.input_mut(|input| {
				!input.events.iter().any(ime_updates_text)
					&& self
						.keybinds
						.chords(model::KeybindAction::EditLastMessage)
						.any(|chord| crate::keybinds::pressed_exact(input, chord))
			})
			&& let Some(message) = state
				.timeline
				.iter()
				.rev()
				.find(|message| !message.unsupported && state.can_edit(channel, message.id))
		{
			self.editing = Some((channel, message.id, message.content.clone()));
			self.edit_modified = None;
			self.composer_edit = None;
		}
		let editing_key = self
			.editing
			.as_ref()
			.filter(|(c, _, _)| *c == channel)
			.map(|(c, id, _)| (*c, *id));
		let editing_here = editing_key.is_some();
		let timestamp_target = timestamp_picker::Target {
			generation: state.generation,
			channel,
			editing: editing_key.map(|(_, id)| id),
		};
		let timestamp_pick = self.timestamp_picker.show(ctx, timestamp_target);

		if let Some((_, id)) = editing_key {
			if state.timeline.get(id).is_some() {
				self.edit_undo_cleared = false;
			} else if !self.edit_undo_cleared {
				let editor_id = ui.make_persistent_id("message-edit");
				if let Some(mut editor) = egui::text_edit::TextEditState::load(ctx, editor_id) {
					editor.clear_undoer();
					editor.store(ctx, editor_id);
				}
				self.edit_undo_cleared = true;
			}
		}
		if !editing_here && !state.can_compose(channel) {
			if self.pending_mention.take().is_some() {
				state.status = "status-no-mention-permission";
			}
			// Returning to an edit must restore its focus after visiting a read-only channel.
			self.composer_edit = None;
			self.mention_menu = mentions::Menu::default();
			self.slash_commands.suspend(state, channel);
			self.emoji_picker.reset();
			self.ime_active = false;
			self.focus_switched_composer = false;
			let gated = state
				.channel(channel)
				.and_then(|c| c.guild)
				.filter(|guild| state.needs_onboarding(*guild));
			if let Some(guild) = gated {
				design::glass_frame(ui, colors.raised, egui::Margin::same(12))
					.corner_radius(8)
					.show(ui, |ui| {
						ui.with_layout(design::end_layout(egui::Align::Center), |ui| {
							if dialog::action(
								ui,
								"lib-composer-onboarding-complete",
								dialog::Action::Primary,
							)
							.clicked()
							{
								state.open_onboarding(guild);
							}
							let hint =
								crate::i18n::translate(if state.verification_pending(guild) {
									"lib-composer-onboarding-rules-pending"
								} else {
									"lib-composer-onboarding-incomplete"
								});
							ui.with_layout(
								egui::Layout::left_to_right(egui::Align::Center),
								|ui| {
									ui.add(
										egui::Label::new(
											egui::RichText::new(&hint).color(colors.muted),
										)
										.truncate(),
									)
									.on_hover_text(&hint);
								},
							);
						});
					});
				return;
			}
			// Same margin and row height as the writable composer, so switching channels
			// never resizes the bar.
			design::glass_frame(ui, colors.raised, egui::Margin::symmetric(10, 6))
				.corner_radius(8)
				.show(ui, |ui| {
					// The frame otherwise shrinks to the hint; span the composer row instead.
					ui.set_min_width(ui.available_width());
					let block = state.compose_block(channel);
					let hint = block.map_or_else(
						|| crate::i18n::translate("lib-composer-no-permission"),
						composer_block_text,
					);
					let remaining = block.and_then(|block| block.remaining());
					if remaining.is_some() {
						// The countdown ticks, and the composer returns once it reaches zero.
						ctx.request_repaint_after(std::time::Duration::from_secs(1));
					}
					ui.allocate_ui_with_layout(
						egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
						design::end_layout(egui::Align::Center),
						|ui| {
							ui.add_space(4.0);
							if let Some(seconds) = remaining {
								ui.label(
									egui::RichText::new(countdown(seconds))
										.color(colors.muted)
										.monospace(),
								);
								ui.add_space(8.0);
							}
							ui.with_layout(
								egui::Layout::left_to_right(egui::Align::Center),
								|ui| {
									ui.add_space(4.0);
									// A specific reason is Discord's bright notice; the generic
									// permission hint stays a muted placeholder.
									let text = if block.is_some() {
										let size = egui::TextStyle::Body.resolve(ui.style()).size;
										design::medium(ui, hint.as_str(), size).color(colors.text)
									} else {
										egui::RichText::new(hint.as_str()).color(colors.muted)
									};
									ui.add(egui::Label::new(text).truncate())
										.on_hover_text(hint.as_str());
								},
							);
						},
					);
				});
			return;
		}
		let focus_edit =
			keyboard_enabled && editing_key.is_some() && self.composer_edit != editing_key;
		let focus_composer = keyboard_enabled
			&& (std::mem::take(&mut self.focus_switched_composer)
				|| (self.composer_edit != editing_key
					&& (editing_here || self.composer_edit.is_some_and(|(c, _)| c == channel))));
		if self.composer_edit != editing_key {
			self.composer_edit = editing_key;
			self.ime_active = false;
			self.mention_menu = mentions::Menu::default();
			self.emoji_picker.reset();
		}
		let mut cancel_edit = false;
		if ctx.input(|input| !input.raw.hovered_files.is_empty()) {
			let available = state.can_attach(channel) && !self.attach_busy && !editing_here;
			egui::Frame::new()
				.fill(colors.accent.gamma_multiply(0.12))
				.stroke(egui::Stroke::new(1.5, colors.accent))
				.corner_radius(12)
				.inner_margin(20)
				.show(ui, |ui| {
					ui.set_min_width((ui.available_width() - 2.0).max(0.0));
					ui.label(design::semibold(
						ui,
						crate::i18n::translate_if_key(if available {
							"lib-ime-updates-text-drop-files-to-attach"
						} else {
							"lib-ime-updates-text-attachments-unavailable-right-now"
						}),
						18.0,
					));
					ui.add_space(6.0);
					ui.label(
						egui::RichText::new(crate::i18n::translate_if_key(if available {
							"lib-ime-updates-text-up-to-10-files-1-gb-max-account-limit-applies"
						} else {
							"lib-ime-updates-text-return-to-an-available-conversation-after-the-current-operation-finishes"
						}))
						.color(colors.muted),
					);
				});
			ui.add_space(8.0);
		}
		// Reply/edit context sits flush on top of the input as one rounded block, like Discord.
		let mut cap_top: Option<f32> = None;
		if editing_here {
			let unavailable = editing_key.is_some_and(|(_, id)| state.timeline.get(id).is_none());
			let cap = composer_cap(ui, &colors, |ui| {
				ui.label(
					RichText::new(crate::i18n::translate_if_key(if unavailable {
						"lib-ime-updates-text-message-unavailable-unsent-edit"
					} else {
						"lib-ime-updates-text-editing-message"
					}))
					.size(13.0)
					.color(colors.muted),
				);
				if self.edit_sent.is_some() {
					ui.label(
						RichText::new(crate::i18n::translate(
							"lib-ime-updates-text-save-requested-check-the-connection-before-retrying",
						))
						.size(12.0)
						.color(colors.muted),
					);
				}
				ui.with_layout(design::end_layout(egui::Align::Center), |ui| {
					cancel_edit = icons::button(
						ui,
						icons::Icon::Close,
						22.0,
						&crate::i18n::translate("lib-ime-updates-text-cancel-edit"),
					)
					.clicked();
					if unavailable
						&& ui
							.add(
								egui::Button::new(
									RichText::new(crate::i18n::translate(
										"lib-ime-updates-text-copy-edit-text",
									))
									.size(12.0)
									.color(colors.muted),
								)
								.frame(false),
							)
							.clicked()
						&& let Some((_, _, text)) = &self.editing
					{
						ui.ctx().copy_text(text.clone());
					}
				});
			});
			cap_top = Some(cap.top());
		} else if let Some(reply) = state.reply {
			let author = self.reply_author(state, reply.target());
			let cap = composer_cap(ui, &colors, |ui| {
				ui.spacing_mut().item_spacing.x = 0.0;
				ui.label(
					RichText::new(crate::i18n::translate("lib-ime-updates-text-replying-to"))
						.size(13.0)
						.color(colors.muted),
				);
				ui.add_space(4.0);
				ui.label(design::semibold(ui, author.as_str(), 13.0).color(colors.text_strong));
				ui.with_layout(design::end_layout(egui::Align::Center), |ui| {
					ui.spacing_mut().item_spacing.x = 6.0;
					if icons::button(
						ui,
						icons::Icon::Close,
						22.0,
						&crate::i18n::translate("lib-ime-updates-text-cancel-reply"),
					)
					.clicked()
					{
						state.reply = None;
					}
					if let Some(reply) = state.reply.as_mut() {
						mention_switch(ui, &colors, &mut reply.mention);
					}
					if ui
						.add_enabled(
							state.can_open_reply_target(reply.target()),
							egui::Button::new(
								RichText::new(crate::i18n::translate(
									"lib-ime-updates-text-view-original",
								))
								.size(12.0)
								.color(colors.muted),
							)
							.frame(false),
						)
						.on_disabled_hover_text(crate::i18n::translate_if_key(
							if state.timeline.is_deleted(reply.target()) {
								"lib-ime-updates-text-the-original-message-was-deleted"
							} else {
								"lib-ime-updates-text-wait-for-readable-current-message-history"
							},
						))
						.clicked()
					{
						self.timeline.request_reply_target(reply.target());
					}
				});
			});
			cap_top = Some(cap.top());
		}
		let full = state.draft_bytes() >= MAX_DRAFT_BYTES
			|| (!state.drafts.contains_key(&channel) && state.drafts.len() >= 64);
		if full && !editing_here {
			ui.label(crate::i18n::translate(
				"lib-ime-updates-text-draft-budget-full-clear-an-existing-draft-to-continue",
			));
			if state.drafts.contains_key(&channel)
				&& ui
					.button(crate::i18n::translate(
						"lib-ime-updates-text-clear-this-draft",
					))
					.clicked()
			{
				self.clear_draft(state, channel);
			}
			return;
		}
		let composer_id = ui.make_persistent_id(if editing_here {
			"message-edit"
		} else {
			"message-input"
		});
		// Input methods write into the focused field; with Wayland text-input every key in
		// another field, such as the picker search, arrives as a commit and is not composing here.
		let composer_ime = ctx.memory(|memory| memory.focused().is_none_or(|id| id == composer_id));
		// Wayland/Fcitx can repeatedly emit empty preedits while idle. Only real
		// composition blocks shortcuts; dismissing an active composition still does.
		let ime_this_frame = keyboard_enabled
			&& (self.ime_active
				|| (composer_ime && ctx.input(|i| i.events.iter().any(ime_updates_text))));
		if keyboard_enabled {
			ctx.input(|i| {
				for event in &i.events {
					if let egui::Event::Ime(event) = event {
						match event {
							egui::ImeEvent::Preedit { text, .. } => {
								self.ime_active = composer_ime && !text.is_empty()
							}
							egui::ImeEvent::Commit(_) => self.ime_active = false,
							_ => {}
						}
					}
				}
			});
			// Korean input methods commit the syllable and pass Enter on in the same frame;
			// input methods that confirm with Enter keep it. Replay it once the commit is in
			// the draft, so it sends or picks a suggestion instead of adding a newline.
			if let Some(enter) = self.ime_enter.take() {
				ctx.input_mut(|i| i.events.push(enter));
			} else if ime_this_frame && !self.ime_active {
				ctx.input_mut(|i| {
					let at = i.events.iter().position(|event| {
						matches!(
							event,
							egui::Event::Key {
								key: egui::Key::Enter,
								pressed: true,
								..
							}
						)
					});
					self.ime_enter = at.map(|at| i.events.remove(at));
				});
				if self.ime_enter.is_some() {
					ctx.request_repaint();
				}
			}
		} else {
			self.ime_enter = None;
		}
		if editing_here {
			self.edit_widget_id = Some(composer_id);
		}
		// Typing while nothing has keyboard focus starts writing in the composer, like Discord.
		// Focus moves before the editor runs this frame, so it also receives the typed text.
		let typed = keyboard_enabled
			&& !egui::Popup::is_any_open(ctx)
			&& ctx.memory(|m| m.focused().is_none())
			&& ctx.input(|i| {
				i.events.iter().any(|event| match event {
					egui::Event::Paste(_) | egui::Event::PasteImage(_) => true,
					egui::Event::Key {
						key: egui::Key::V,
						pressed: false,
						modifiers,
						..
					} => !modifiers.shift && (modifiers.ctrl || modifiers.command),
					egui::Event::Text(text) => {
						!i.modifiers.command
							&& !i.modifiers.ctrl
							&& text.chars().any(|c| !c.is_control() && !c.is_whitespace())
					}
					_ => false,
				})
			});
		let refocus = std::mem::take(&mut self.refocus_composer) && keyboard_enabled;
		if focus_composer || typed || refocus {
			ctx.memory_mut(|m| m.request_focus(composer_id));
		}
		let new_undo_scope =
			!editing_here && self.composer_undo != Some((state.generation, channel, composer_id));
		if new_undo_scope
			&& let Some((_, _, previous)) =
				self.composer_undo
					.replace((state.generation, channel, composer_id))
		{
			egui::text_edit::TextEditState::default().store(ctx, previous);
		}
		if new_undo_scope || focus_edit || (focus_composer && !editing_here) {
			let mut edit_state = if new_undo_scope || focus_edit {
				egui::text_edit::TextEditState::default()
			} else {
				egui::text_edit::TextEditState::load(ctx, composer_id).unwrap_or_default()
			};
			let text = if editing_here {
				self.editing
					.as_ref()
					.map_or("", |(_, _, content)| content.as_str())
			} else {
				state.drafts.get(&channel).map_or("", String::as_str)
			};
			edit_state
				.cursor
				.set_char_range(Some(egui::text::CCursorRange::one(
					egui::text::CCursor::end_of_str(text),
				)));
			if new_undo_scope {
				edit_state.checkpoint_undo(text);
			}
			edit_state.store(ctx, composer_id);
		}
		let paste_allowed = keyboard_enabled
			&& !editing_here
			&& self.slash_commands.active.is_none()
			&& !self.ime_active
			&& !ime_this_frame;
		self.clipboard_paste(ctx, state, channel, composer_id, paste_allowed);
		if !editing_here
			&& state
				.drafts
				.get(&channel)
				.is_some_and(|draft| draft.starts_with('/'))
			&& let Some(command) = state.request_application_commands(channel, false)
		{
			commands.push(command);
		}
		let composer_content = if editing_here {
			self.editing
				.as_ref()
				.map_or("", |(_, _, text)| text.as_str())
		} else {
			state.drafts.get(&channel).map_or("", String::as_str)
		};
		let effective = if editing_here {
			composer_content
		} else {
			model::message_options::content(composer_content).0
		};
		let count_before = effective.chars().count();
		let max_content = state.content_limit();
		emoji_picker::set_content_limit(max_content);
		let new_content_valid =
			model::message_options::valid(composer_content, max_content, self.attachment.is_some());
		// Discord refuses any file over the effective (account or server boost band)
		// limit, so such a message is never sent.
		let upload_limit = state.upload_limit_in(channel);
		let oversized = !editing_here
			&& self
				.selected_files()
				.iter()
				.any(|(_, bytes)| *bytes > upload_limit.bytes);
		// Suggestion rows can take focus on press; keep the editor alive until release
		// so the shared member/channel/emoji popup can finish the click.
		let suggestion_pointer = self.mention_menu.pointer_interacting(ctx, channel)
			|| (self.slash_commands.active.is_none()
				&& self.slash_commands.pointer_interacting(ctx, channel));
		if keyboard_enabled && !self.ime_active && !ime_this_frame && suggestion_pointer {
			ctx.memory_mut(|memory| memory.request_focus(composer_id));
		}
		let mention_enabled = keyboard_enabled
			&& !self.ime_active
			&& !ime_this_frame
			&& ctx.memory(|m| m.has_focus(composer_id));
		// Wayland input methods commit every typed character. The list follows that text at once;
		// only its keys wait a frame, since the input method may have used them.
		let mention_list =
			keyboard_enabled && !self.ime_active && ctx.memory(|m| m.has_focus(composer_id));
		self.slash_commands.refresh(
			state,
			channel,
			composer_content,
			!editing_here
				&& keyboard_enabled
				&& !self.ime_active
				&& !ime_this_frame
				&& (mention_enabled || self.slash_commands.active.is_some()),
		);
		let slash_pick = if !editing_here
			&& keyboard_enabled
			&& !self.ime_active
			&& !ime_this_frame
			&& (mention_enabled || self.slash_commands.form_has_focus(ctx))
		{
			self.slash_commands.keys(ctx)
		} else {
			None
		};
		self.slash_commands.autocomplete_open = state.interactions.autocomplete.open
			&& !state.interactions.autocomplete.choices.is_empty()
			&& state.interactions.autocomplete.pending.is_none()
			&& self.slash_commands.autocomplete_matches(state);
		let mention_users = if mention_list || composer_content.contains("<@") {
			mentions::known_users(state, channel)
		} else {
			Vec::new()
		};
		let mass_mentions =
			state.permission(channel, model::permissions::MENTION_EVERYONE) == Some(true);
		let cursor = egui::text_edit::TextEditState::load(ctx, composer_id)
			.and_then(|s| s.cursor.char_range())
			.filter(|r| r.is_empty())
			.map(|r| r.primary.index.0);
		self.mention_menu.hide_nitro_emojis = self.hide_nitro_emojis;
		self.mention_menu.editing = editing_here;
		if std::mem::take(&mut self.mention_menu.retry_games) {
			state.game_mentions.status = client_core::game_mentions::Status::Idle;
		}
		self.mention_menu.refresh(
			state,
			channel,
			composer_content,
			cursor.filter(|_| mention_list),
			&mention_users,
		);
		if state.game_mentions.status == client_core::game_mentions::Status::Idle
			&& (self.mention_menu.needs_games() || composer_content.contains("<@$"))
		{
			state.game_mentions.request();
			ctx.request_repaint();
		}
		let mention_pick = timestamp_pick.or_else(|| {
			if mention_enabled {
				self.mention_menu.keys(ctx)
			} else {
				None
			}
		});
		if std::mem::take(&mut self.composer_claims_tab) && ctx.memory(|m| m.has_focus(composer_id))
		{
			// A menu that closed this frame must not leave Tab for the editor to indent with.
			ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab));
		}
		let mut editing = if editing_here {
			self.editing.take()
		} else {
			None
		};
		let demo = state.demo;
		// A menu that just closed on Escape asked for focus back; apply it before the
		// opener ownership check so the next frame still belongs to the field.
		text_menu::apply_refocus(ctx, composer_id);
		// Read the opener before anything below can consume it: a SendMessage chord
		// bound to Menu or Shift+F10 must not eat the event the menu still needs.
		let menu_opening = crate::text_menu::menu_opening(ctx)
			&& ctx.memory(|m| m.has_focus(composer_id) || m.had_focus_last_frame(composer_id));
		let mut opener_events = Vec::new();
		if menu_opening && keyboard_enabled {
			// Hold the opener events back from shortcut checks and take plain Enter out
			// of this frame even during IME composition, so the editor below cannot turn
			// it into a newline and a deferred IME Enter cannot activate a menu row.
			ctx.input_mut(|i| {
				i.events.retain(|event| {
					if crate::text_menu::menu_key_event(event) {
						opener_events.push(event.clone());
						false
					} else {
						true
					}
				});
				i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
			});
			self.ime_enter = None;
		}
		let send_pressed = keyboard_enabled
			&& !self.ime_active
			&& !ime_this_frame
			&& ctx.memory(|m| m.has_focus(composer_id))
			&& ctx.input_mut(|i| {
				self.keybinds
					.chords(model::KeybindAction::SendMessage)
					.any(|chord| crate::keybinds::pressed_exact(i, chord))
			});
		if menu_opening && keyboard_enabled {
			ctx.input_mut(|i| i.events.extend(opener_events));
		}
		// The text menu owns the frame its opener is pressed in; Enter there opens
		// the menu instead of sending, even when no suggestion consumed it.
		let enter = send_pressed && !menu_opening;
		let placeholder = composer_hint(state, channel);
		let can_attach = !editing_here
			&& self.slash_commands.active.is_none()
			&& state.can_attach(channel)
			&& !self.attach_busy
			&& self.attachment_files.len() + self.attachment_loading < 10;
		let can_create_poll =
			!editing_here && self.slash_commands.active.is_none() && state.can_create_poll(channel);
		let application_command = !editing_here && self.slash_commands.active.is_some();
		let can_send = if let Some((edit_channel, message)) = editing_key {
			state.freshness == Freshness::Fresh
				&& state.can_edit(edit_channel, message)
				&& count_before > 0
		} else if application_command {
			self.slash_commands.can_submit(state, channel)
		} else {
			state.can_send(channel)
				&& (self.attachment.is_none() || state.can_attach(channel))
				&& !self.upload_busy
				&& !(state.demo && self.attachment.is_some())
				&& new_content_valid
				&& !oversized
		};
		if cap_top.is_some() {
			// The cap and the input form one block: undo the automatic vertical item gap.
			ui.add_space(-ui.spacing().item_spacing.y);
		}
		design::glass_frame(ui, colors.raised, egui::Margin::symmetric(10, 6))
			.corner_radius(if cap_top.is_some() {
				egui::CornerRadius {
					nw: 0,
					ne: 0,
					sw: 8,
					se: 8,
				}
			} else {
				egui::CornerRadius::same(8)
			})
            .show(ui, |ui| {
                // Outer frame bounds for the autocomplete popout: undo the inner margin and
                // include the reply/edit cap so the popout never covers it.
                let composer_anchor = egui::Rect::from_min_max(
                    egui::pos2(ui.max_rect().left() - 10.0, cap_top.unwrap_or(ui.max_rect().top() - 6.0)),
                    egui::pos2(ui.max_rect().right() + 10.0, ui.max_rect().top()),
                );
                if !editing_here && (self.attachment.is_some() || self.attachment_loading > 0) {
                    self.attachment_tray(ui, state, state.can_send(channel), upload_limit);
                }
                // Tall drafts stack the actions in bottom-aligned columns so the text keeps the
                // width. Last pass's visible draft height decides.
                let stack_id = composer_id.with("stacked-actions");
                let (stacked, draft_height) = ctx.data(|d| d.get_temp::<(bool, f32)>(stack_id)).unwrap_or_default();
                // A column shorter than its buttons would grow upward past the panel's clip, so
                // each keeps at least the height its buttons took last pass.
                let column = |ui: &mut egui::Ui, side: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
                    if stacked {
                        let id = stack_id.with(side);
                        let buttons = ctx.data(|d| d.get_temp::<f32>(id)).unwrap_or_default();
                        let height = ui.allocate_ui_with_layout(
                            egui::vec2(28.0, draft_height.max(buttons)),
                            egui::Layout::bottom_up(egui::Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                let bottom = ui.cursor().bottom();
                                add(ui);
                                bottom - ui.min_rect().top()
                            },
                        ).inner;
                        ctx.data_mut(|d| d.insert_temp(id, height));
                    } else {
                        add(ui);
                    }
                };
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    column(ui, "start", &mut |ui| {
                    // An active application command shows its app in place of the attach button.
                    let attach = if !editing_here && self.slash_commands.composer_badge(ui, state, &mut self.avatars) {
                        None
                    } else {
                        Some(ui
                            .add_enabled_ui(can_attach || can_create_poll, |ui| {
                                icons::button(ui, icons::Icon::Attach, 28.0, &crate::i18n::translate("lib-ime-updates-text-attach-files"))
                            })
                            .inner
                            .on_hover_text(crate::i18n::translate("lib-ime-updates-text-choose-drop-or-paste-files-ctrl-cmd-option-v-up")))
                    };
                    if !editing_here {
                        self.extensions.composer_menu(ui, state);
                        self.extensions.composer_bar(ui, state, true);
                    }
                    if let Some(attach) = attach {
                        let direct = can_attach
                            && self.interface_tweak_on(extensions::InterfaceTweak::DirectUploadButton);
                        let pointer_upload = direct && attach.clicked_by(egui::PointerButton::Primary);
                        let double_upload = !direct
                            && can_attach
                            && attach.double_clicked();
                        if pointer_upload || double_upload {
                            self.attach_requested = true;
                        }
                        let menu = if direct || double_upload {
                            egui::Popup::menu(&attach).open_memory(
                                if pointer_upload || double_upload {
                                    Some(egui::SetOpenCommand::Bool(false))
                                } else if attach.secondary_clicked() || attach.clicked() {
                                    Some(egui::SetOpenCommand::Bool(true))
                                } else {
                                    None
                                },
                            )
                        } else {
                            egui::Popup::menu(&attach)
                        };
                        menu
                            .id(attach.id.with(("composer-add", state.generation, channel)))
                            .gap(6.0)
                            .frame(menu::frame(ui.ctx()))
                            .show(|ui| {
                                menu::setup(ui);
                                if menu::Item::key("lib-ime-updates-text-attach-files")
                                    .icon(icons::Icon::File)
                                    .enabled(can_attach)
                                    .pick(ui)
                                {
                                    self.attach_requested = true;
                                }
                                if menu::Item::key("lib-ime-updates-text-create-a-poll")
                                    .icon(icons::Icon::ChartBar)
                                    .enabled(can_create_poll)
                                    .pick(ui)
                                {
                                    self.poll_creator.open(state, channel);
                                }
                            });
                    }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let mut actions = None;
                        column(ui, "end", &mut |ui| {
                        let send_button = ui
                            .add_enabled_ui(can_send, |ui| {
                                icons::button(
                                    ui,
                                    icons::Icon::Send,
                                    28.0,
                                    &crate::i18n::translate_if_key(if editing_here { "lib-ime-updates-text-save-edit" } else if application_command { "lib-ime-updates-text-send-command" } else { "lib-ime-updates-text-send-message" }),
                                )
                            })
                            .inner;
                        let send = enter || send_button.clicked();
                        if count_before + 200 >= max_content {
                            ui.label(
                                RichText::new(format!("{}", max_content.saturating_sub(count_before)))
                                    .size(11.0)
                                    .color(if count_before >= max_content { colors.danger } else { colors.muted }),
                            );
                        }
                        let pick = ui
                            .add_enabled_ui(!application_command && !self.ime_active && !ime_this_frame, |ui| {
                                self.emoji_picker.hide_nitro_emojis = self.hide_nitro_emojis;
                                self.emoji_picker.preload = self.preload_on_hover;
                                self.emoji_picker
                                    .show(ui, state, channel, &mut self.avatars, commands)
                            })
                            .inner;
                        if let Some(guild) = self.emoji_picker.add_sticker.take()
                            && let Some(command) = self.preview_server_admin(state, guild, "stickers")
                        {
                            commands.push(command);
                        }
                        let picked = pick.is_some() && !self.emoji_picker.is_open();
                        // A chosen GIF is its own message; the typed draft stays untouched.
                        if self.emoji_picker.is_open() {
                            self.reaction_picker.dismiss(state, commands);
                        }
                        // Plugin buttons sit left of GIF and emoji, as in Discord.
                        if !editing_here {
                            self.extensions.composer_bar(ui, state, false);
                        }
                        let pick = match pick {
                            Some(emoji_picker::Pick::Insert(text)) => Some(text),
                            Some(emoji_picker::Pick::React(_, _) | emoji_picker::Pick::Choose(_)) => None,
                            Some(emoji_picker::Pick::Sticker(sticker)) => {
                                if editing_here { state.status = "Finish or cancel the edit before sending a sticker."; }
                                else if self.upload_busy { state.status = "Wait for the upload before sending a sticker."; }
                                else if let Some(command) = state.prepare_sticker_send(&sticker) { self.timeline.follow_latest(state); commands.push(command); }
                                None
                            },
                            Some(emoji_picker::Pick::Send(url)) => {
                                if editing_here {
                                    state.status = "Finish or cancel the edit before sending a GIF.";
                                } else if self.upload_busy || !state.can_send(channel) {
                                    state.status = "Sending is unavailable with the current connection or permissions";
                                } else {
                                    let saved = state.drafts.insert(channel, url);
                                    let command = state.prepare_send();
                                    match saved {
                                        Some(saved) => {
                                            state.drafts.insert(channel, saved);
                                        }
                                        None => {
                                            state.drafts.remove(&channel);
                                        }
                                    }
                                    if let Some(command) = command {
                                        self.timeline.follow_latest(state);
                                        commands.push(command);
                                    }
                                }
                                None
                            }
                            None => None,
                        };
                        actions = Some((send, pick, picked));
                        });
                        let (send, pick, picked) = actions.expect("composer actions ran");
                        let edit = ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.vertical(|ui| {
                                ui.set_width(ui.available_width());
                        if application_command {
                            return ui.scope(|ui| {
                                let query = ui.add_enabled_ui(keyboard_enabled, |ui| {
                                    self.slash_commands.composer(ui, state, channel, &self.keybinds)
                                });
                                self.mention_lookup.text = query.inner;
                                self.mention_lookup.sync(ctx, state, channel, 0, commands);
                                if self.slash_commands.active.is_none() {
                                    ctx.memory_mut(|memory| memory.request_focus(composer_id));
                                }
                                self.slash_commands.show(ui, composer_anchor, state, channel, &mut self.avatars);
                            }).response;
                        }
                        let composer_escape = keyboard_enabled
                            && !self.ime_active
                            && !ime_this_frame
                            && ctx.memory(|m| {
                                m.has_focus(composer_id) || m.had_focus_last_frame(composer_id)
                            })
                            // The field's text menu takes Escape before the reply or edit does.
                            && !text_menu::takes_escape(ctx, composer_id);
                        self.composer_escape_frame = composer_escape.then_some(composer_id);
                        cancel_edit |= editing_here
                            && composer_escape
                            && ctx.input_mut(|i| {
                                i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                            });
                        if !editing_here
                            && state.reply.is_some()
                            && composer_escape
                            && ctx.input_mut(|i| {
                                i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                            })
                        {
                            state.reply = None;
                        }
                        let remaining = if editing_here { max_content * 4 } else { MAX_DRAFT_BYTES.saturating_sub(state.draft_bytes()) };
                        // Temporarily own the buffer so suggestions can borrow the current
                        // permission state without cloning the draft or server catalogs.
                        let restore_empty_draft = self.draft_restore_pending && state.drafts.contains_key(&channel);
                        let mut new_draft = if editing_here { String::new() } else {
                            state.drafts.remove(&channel).unwrap_or_default()
                        };
                        let draft = if let Some((_, _, content)) = &mut editing {
                            content
                        } else {
                            &mut new_draft
                        };
						let mut mention_changed = false;
						match self.apply_pending_mention(ctx, composer_id, draft, remaining, editing_here) {
							None => {}
							Some(MentionWrite::Inserted) => mention_changed = true,
							Some(MentionWrite::DidNotFit) => {
								state.status = "Mention will not fit. Shorten this message or free draft space.";
							}
						}
						if let Some(pick) = pick {
                            let mut edit_state =
                                egui::text_edit::TextEditState::load(ctx, composer_id).unwrap_or_default();
                            let range = edit_state.cursor.char_range();
                            if let Some(cursor) = emoji_picker::insert(draft, &pick, range, remaining, editing_here) {
                                edit_state
                                    .cursor
                                    .set_char_range(Some(egui::text::CCursorRange::one(
                                        egui::text::CCursor::new(cursor),
                                    )));
                                edit_state.store(ctx, composer_id);
                                mention_changed = true;
                            } else {
                                state.status =
                                    "Emoji will not fit. Shorten this message or free draft space.";
                            }
                        }
                        if let Some(pick) = slash_pick
                            && let Some(cursor) = self.slash_commands.accept(pick, draft, remaining) {
                            let mut edit_state = egui::text_edit::TextEditState::load(ctx, composer_id).unwrap_or_default();
                            edit_state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(cursor))));
                            edit_state.store(ctx, composer_id);
                            mention_changed = true;
                        }
                        if let Some(pick) = mention_pick
                            && let Some(cursor) = self.timestamp_picker.accept(draft, pick, timestamp_target, remaining)
                        {
                            let mut edit_state =
                                egui::text_edit::TextEditState::load(ctx, composer_id).unwrap_or_default();
                            edit_state
                                .cursor
                                .set_char_range(Some(egui::text::CCursorRange::one(
                                    egui::text::CCursor::new(cursor),
                                )));
                            edit_state.store(ctx, composer_id);
                            mention_changed = true;
                        }
						if mention_enabled
							&& let Some(cursor) = cursor
							&& let Some(cursor) =
								emoji_picker::complete_shortcode(draft, cursor, remaining, editing_here)
						{
							let mut edit_state = egui::text_edit::TextEditState::load(ctx, composer_id)
								.unwrap_or_default();
							edit_state.cursor.set_char_range(Some(egui::text::CCursorRange::one(
								egui::text::CCursor::new(cursor),
							)));
							edit_state.store(ctx, composer_id);
							mention_changed = true;
						}
                        if keyboard_enabled
                            && !self.ime_active
                            && !ime_this_frame
                            && !menu_opening
                            && ctx.memory(|m| m.has_focus(composer_id))
							&& let Some(style) = formatting::Style::consume(ctx, &self.keybinds)
                        {
                            let mut edit_state =
                                egui::text_edit::TextEditState::load(ctx, composer_id).unwrap_or_default();
                            let range = edit_state.cursor.char_range();
                            if let Some(range) = formatting::apply(draft, style, range, remaining, editing_here) {
                                edit_state.cursor.set_char_range(Some(range));
                                edit_state.store(ctx, composer_id);
                                mention_changed = true;
                            } else {
                                state.status = "Formatting will not fit. Shorten this message or free draft space.";
                            }
                        }
                        // The text edit would cut a middle-click paste at the limit without a word,
                        // so text that can be attached goes the Ctrl+V way, as `message.txt`.
                        // Elsewhere the edit keeps it, normalized, where the click landed.
                        // Pasting is never allowed while editing, so the limit has the prefix room.
                        if paste_allowed
                            && let Some(text) = composer_text::take_oversized_middle_paste(
                                ctx,
                                composer_id,
                                draft,
                                max_content + model::message_options::PREFIX_ALLOWANCE,
                                can_attach && state.freshness != Freshness::Unavailable,
                            )
                        {
                            self.request_paste(state, AttachmentPaste { target: composer_id, text: Some(text), image: None, selection: true });
                        }
                        let rich_layout = &mut self.composer_layout;
                        if !self.ime_active
                            && !ime_this_frame
                            && ctx.input(|i| {
                                i.key_pressed(egui::Key::Backspace) || i.key_pressed(egui::Key::Delete)
                            })
                        {
                            rich_layout.galley_games(
                                ui,
                                draft,
                                ui.available_width(),
                                &mention_users,
                                mentions::known_roles(state, channel),
                                &state.channels,
                                &state.game_mentions,
                                mass_mentions,
                                &mut self.avatars,
                                demo,
                            );
                            rich_layout.select_deleted_inline(ctx, composer_id);
                        }
                        let selection = text_menu::selection_for_menu(ctx, composer_id);
                        let char_limit = max_content + if editing_here { 0 } else { model::message_options::PREFIX_ALLOWANCE };
                        if keyboard_enabled && !self.ime_active && !ime_this_frame {
                            composer_text::paste_link_on_selection(ctx, composer_id, draft, char_limit);
                        }
                        // Right-to-left drafts are drawn in visual order, so arrows follow the
                        // reading direction of the paragraph holding the caret.
                        let bidi_draft = rich_layout.bidi_active(draft);
                        if bidi_draft
                            && ctx.memory(|m| m.has_focus(composer_id))
                            && egui::text_edit::TextEditState::load(ctx, composer_id)
                                .and_then(|state| state.cursor.char_range())
                                .is_some_and(|range| composer_text::paragraph_rtl(draft, range.primary.index.0))
                        {
                            ctx.input_mut(|input| {
                                for event in &mut input.events {
                                    if let egui::Event::Key { key, .. } = event {
                                        *key = match *key {
                                            egui::Key::ArrowLeft => egui::Key::ArrowRight,
                                            egui::Key::ArrowRight => egui::Key::ArrowLeft,
                                            other => other,
                                        };
                                    }
                                }
                            });
                        }
                        let mut output = egui::ScrollArea::vertical()
                            .id_salt((composer_id, channel, editing_key))
                            .max_height(ui.ctx().viewport_rect().height() * 0.5)
                            .min_scrolled_height(ui.ctx().viewport_rect().height() * 0.5)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, width: f32| {
                                    rich_layout.galley_games(
                                        ui,
                                        buffer.as_str(),
                                        width,
                                        &mention_users,
                                        mentions::known_roles(state, channel),
                                        &state.channels,
                                        &state.game_mentions,
                                        mass_mentions,
                                        &mut self.avatars,
                                        demo,
                                    )
                                };
                                // Multiline edits wrap their hint; a pre-laid galley keeps a
                                // long channel name on one elided line.
                                let hint = if draft.is_empty() {
                                    let mut job = egui::text::LayoutJob::simple_singleline(
                                        placeholder.clone(),
                                        egui::TextStyle::Body.resolve(ui.style()),
                                        ui.visuals().weak_text_color(),
                                    );
                                    job.wrap = egui::text::TextWrapping::truncate_at_width(ui.available_width());
                                    egui::WidgetText::from(ui.painter().layout_job(job))
                                } else {
                                    egui::WidgetText::default()
                                };
                                let selection_slot = ui.painter().add(egui::Shape::Noop);
                                let mut output = ui.scope(|ui| {
                                // The composer paints the caret and selection of visual-order drafts.
                                if bidi_draft {
                                    let visuals = ui.visuals_mut();
                                    visuals.text_cursor.stroke.color = egui::Color32::TRANSPARENT;
                                    visuals.selection.bg_fill = egui::Color32::TRANSPARENT;
                                }
                                TextEdit::multiline(draft)
                                    .interactive(keyboard_enabled)
                                    .layouter(&mut layouter)
                                    .id(composer_id)
                                    .event_filter(egui::EventFilter {
                                        horizontal_arrows: true, vertical_arrows: true, escape: editing_here,
                                        ..Default::default()
                                    })
                                    .char_limit(char_limit)
                                    .desired_rows(1)
                                    .desired_width(f32::INFINITY)
                                    // Horizontal layouts reserve the interaction height, including around icons.
                                    .min_size(egui::vec2(0.0, ui.spacing().interact_size.y))
                                    .align(egui::Align2::LEFT_CENTER)
                                    .frame(egui::Frame::NONE)
                                    .hint_text(hint)
                                    .show(ui)
                                }).inner;
                                rich_layout.bidi_pointer(&mut output, ctx);
                                rich_layout.paint(ui, &output, &mut self.avatars);
                                if bidi_draft {
                                    rich_layout.paint_bidi(ui, &output, selection_slot);
                                } else {
                                    // Visual-order drafts move glyphs away from their chars.
                                    self.spelling.paint(ui, &output, draft);
                                }
                                self.spelling.track_menu_target(
                                    ctx,
                                    composer_id,
                                    &output,
                                    draft,
                                    !bidi_draft,
                                );
                                output
                            }).inner;
                        if !self.ime_active && !ime_this_frame {
                            rich_layout.snap_cursor(&mut output, ctx);
                        }
                        if mention_changed || (mention_enabled && suggestion_pointer) {
                            output.response.request_focus();
                        }
                        let mention_cursor = output
                            .cursor_range
                            .filter(|r| r.is_empty())
                            .map(|r| r.primary.index.0)
                            .or(cursor.filter(|_| suggestion_pointer))
                            .filter(|_| mention_list);
                        self.mention_menu
                            .refresh(state, channel, draft, mention_cursor, &mention_users);
                        if let Some(pick) = self.mention_menu.show(ui, composer_anchor, &mut self.avatars, demo)
                            && let Some(cursor) = self.timestamp_picker.accept(draft, pick, timestamp_target, remaining)
                        {
                            output
                                .state
                                .cursor
                                .set_char_range(Some(egui::text::CCursorRange::one(
                                    egui::text::CCursor::new(cursor),
                                )));
                            output.state.clone().store(ctx, composer_id);
                            output.response.request_focus();
                            mention_changed = true;
                        }
                        #[cfg(not(feature = "demo"))]
                        let slash_preview = false;
                        #[cfg(feature = "demo")]
                        let slash_preview = state.demo && self.preview_slash_commands;
                        self.slash_commands.refresh(state, channel, draft,
                            !editing_here && keyboard_enabled && !self.ime_active && !ime_this_frame
                                && (output.response.has_focus() || suggestion_pointer || self.slash_commands.active.is_some() || slash_preview));
                        if let Some(pick) = self.slash_commands.show(ui, composer_anchor, state, channel, &mut self.avatars)
                            && let Some(cursor) = self.slash_commands.accept(pick, draft, remaining) {
                            output.state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(cursor))));
                            output.state.clone().store(ctx, composer_id);
                            output.response.request_focus();
                            mention_changed = true;
                        }
                        // egui moves focus on unclaimed Tab before any menu can consume it.
                        self.composer_claims_tab = mention_list
                            && (self.mention_menu.claims_tab() || (!editing_here && self.slash_commands.claims_tab(ctx)));
                        if self.composer_claims_tab {
                            ctx.memory_mut(|m| m.set_focus_lock_filter(composer_id, egui::EventFilter {
                                tab: true, horizontal_arrows: true, vertical_arrows: true, escape: editing_here,
                            }));
                        }
                        let menu_caret = self.composer_layout.bidi_caret_anchor(&output);
                        if text_menu::show(
                            &mut output.response,
                            composer_id,
                            draft,
                            paste_allowed,
                            selection,
                            menu_caret,
                            Some(text_menu::ComposerSpelling {
                                spelling: &mut self.spelling,
                                content_limit: max_content,
                                allow_silent: !editing_here,
                            }),
                        ) {
                            self.menu_paste = Some(composer_id);
                        }
                        let edit = output.response;
                        if !editing_here && !edit.changed() && !mention_changed
                            && let Some(status) = self.extensions.composer_status(state.generation, channel, draft.as_str())
                        {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.add(egui::Label::new(
                                    egui::RichText::new(status).size(11.0).color(colors.muted),
                                ).truncate());
                            });
                        }
                        let cleared = draft.is_empty();
                        if edit.changed() || mention_changed {
                            // Record actual draft changes immediately. An idle timeout would
                            // combine rapid edits and can lose the final text when Send clears it.
                            if !self.ime_active
                                && let Some(editor) = egui::TextEdit::load_state(ctx, composer_id)
                            {
                                editor.checkpoint_undo(draft);
                            }
                            if editing_here && let Some((_, _, modified)) = &mut self.edit_modified {
                                *modified = true;
                            }
                            if editing_here {
                                self.edit_sent = None;
                            } else if cleared {
                                self.clear_draft(state, channel);
                            } else {
                                self.draft_changes.push(channel);
                                // Tell the conversation, as the official client does, unless
                                // silent typing is on; a silent edit also leaves the cooldown unset.
                                if edit.changed()
                                    && !self.interface_tweak_on(extensions::InterfaceTweak::SilentTyping)
                                    && let Some(command) =
                                        state.prepare_typing(channel, std::time::Instant::now())
                                {
                                    commands.push(command);
                                }
                            }
                        }
                        self.mention_lookup.text = self.mention_menu.member_query().to_owned();
                        self.mention_lookup.sync(ctx, state, channel, 0, commands);
                        if !editing_here && (!new_draft.is_empty() || restore_empty_draft) {
                            state.drafts.insert(channel, new_draft);
                        }
                        edit.response
                            }).inner
                        }).inner;
                        // The picker hands focus to its button and the click surrenders the
                        // draft's, so return to the draft on the next frame.
                        if picked {
                            self.refocus_composer = true;
                            ctx.request_repaint();
                        }
                        // Stack once three buttons fit beside the draft; unstack only at one line,
                        // so the width gained by stacking cannot flip the layout back and forth.
                        // The text edit reports its full content height; the scroll area shows at most half the viewport.
                        let height = edit.rect.height().min(ctx.viewport_rect().height() * 0.5);
                        let stacked = if height >= 3.0 * 28.0 + 8.0 {
                            true
                        } else if height <= ui.spacing().interact_size.y + 1.0 {
                            false
                        } else {
                            stacked
                        };
                        ctx.data_mut(|d| d.insert_temp(stack_id, (stacked, height)));
                        if std::mem::take(&mut self.slash_commands.retry)
                            && let Some(command) = state.request_application_commands(channel, true) {
                            commands.push(command);
                        }
                        let slash_run = std::mem::take(&mut self.slash_commands.run)
                            && keyboard_enabled && !self.ime_active && !ime_this_frame
                            && self.slash_commands.can_submit(state, channel);
                        if (send || slash_run) && !cancel_edit {
                            if let Some((edit_channel, message, content)) = &editing {
                                let (edited, replacements_skipped, replacements_emptied) =
                                    self.outgoing_transform(content, true);
                                // Like the official client, saving an emptied edit asks to delete the
                                // message. Attachments would outlive the text, so those keep the edit.
                                if content.trim().is_empty()
                                    && state.timeline.get(*message).is_some_and(|target| {
                                        target.channel == *edit_channel && target.attachments.is_empty()
                                    })
                                {
                                    self.deleting = Some((*edit_channel, *message));
                                } else if replacements_emptied
    && edited.trim().is_empty()
    && state.timeline.get(*message).is_some_and(|target| {
        target.channel == *edit_channel && target.attachments.is_empty()
    })
{
    self.toasts.push(
        design::Level::Error,
        crate::i18n::translate("composer-replacements-removed-all-text"),
    );
} else if content.chars().count() <= state.content_limit()
    && edited.chars().count() > state.content_limit()
{
    self.toasts.push(
        design::Level::Error,
        crate::i18n::translate_args(
            "composer-rewrite-too-long",
            &[("limit", &state.content_limit().to_string())],
        ),
    );
} else if state.freshness == Freshness::Fresh
                                    && let Some(command) = state.prepare_edit(*edit_channel, *message,
                                        edited)
                                {
                                    if let Command::Edit { content: submitted, .. } = &command {
                                        self.edit_sent = Some(SubmittedEdit {
                                            channel: *edit_channel,
                                            message: *message,
                                            draft: content.clone(),
                                            content: submitted.clone(),
                                        });
                                        if content.as_str() != submitted.as_str() {
                                            state.message_actions.remember_edit_draft(
                                                *edit_channel,
                                                *message,
                                                content.clone(),
                                            );
                                        }
                                    }
                                    commands.push(command);
                                    if replacements_skipped {
                                        self.toasts.push(design::Level::Warning, crate::i18n::translate("composer-replacements-too-large"));
                                    }
                                } else {
                                    state.status = "Edit kept. Wait for your current message and connection, and enter nonempty text.";
                                }
                            } else if self.send_application_command(state, channel, commands)
                                || self.handle_builtin_slash(state, channel, ctx, commands) {
                            } else if oversized {
                                self.toasts.push(design::Level::Error, oversized_text(upload_limit));
                            } else if !self.upload_busy && !(state.demo && self.attachment.is_some()) {
                                self.submit_composer(state, ctx, commands);
                            }
                            if !application_command { edit.request_focus(); }
                            if application_command && self.slash_commands.active.is_none() {
                                ctx.memory_mut(|memory| memory.request_focus(composer_id));
                            }
                        }
                    });
                });
                if !editing_here && state.drafts.get(&channel).is_some_and(|draft| model::message_options::content(draft).1) {
                    timestamp_picker::silent_indicator(ui);
                }
                if let Some((edit_channel, message)) = editing_key {
                    if state.freshness != Freshness::Fresh || !state.can_edit(edit_channel, message) { ui.weak(crate::i18n::translate("lib-ime-updates-text-editing-this-message-is-unavailable-your-text-is-kept-until")); }
                } else if !state.can_send(channel) && !application_command {
                    ui.weak(crate::i18n::translate("lib-ime-updates-text-sending-messages-is-unavailable-in-this-conversation-your-draft-is"));
                } else if self.attachment.is_some() && !state.can_attach(channel) {
                    ui.weak(crate::i18n::translate("lib-ime-updates-text-attaching-files-is-unavailable-here-remove-the-attachment-to-send"));
                }
            });
		if editing_here {
			self.editing = if cancel_edit { None } else { editing };
			if cancel_edit {
				self.edit_sent = None;
			}
		}
		if self.edit_sent.as_ref().is_some_and(|submitted| {
			self.editing
				.as_ref()
				.is_some_and(|(channel, message, draft)| {
					*channel == submitted.channel
						&& *message == submitted.message
						&& *draft == submitted.draft
				})
				&& !state
					.message_actions
					.edit_pending(submitted.channel, submitted.message)
				&& state
					.timeline
					.get(submitted.message)
					.is_some_and(|message| {
						message.channel == submitted.channel && message.content == submitted.content
					})
		}) {
			self.editing = None;
			self.edit_sent = None;
		}
	}
	/// Selected-file cards above the composer input, in the style of Discord's upload tray.
	fn attachment_tray(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		can_host: bool,
		upload_limit: client_core::UploadLimit,
	) {
		let colors = design::palette(ui);
		let textures = self.attachment_textures(ui.ctx());
		ui.add_space(4.0);
		let files = self.selected_files();
		// Public hosting is only offered for files Discord would refuse.
		if files.iter().any(|(_, bytes)| *bytes > upload_limit.bytes) {
			design::notice(ui, design::Level::Error, &oversized_text(upload_limit));
			ui.add_space(6.0);
		}
		egui::ScrollArea::horizontal()
			.id_salt("pending-attachments")
			.show(ui, |ui| {
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing.x = 12.0;
					for (index, (filename, bytes)) in files.iter().enumerate() {
						ui.push_id(index, |ui| {
							ui.vertical(|ui| {
								match ui
									.scope(|ui| {
										attachments::pending_card(
											ui,
											filename,
											*bytes,
											textures.get(index).and_then(Option::as_ref),
											!self.upload_busy,
											self.attachment_spoilers
												.get(index)
												.copied()
												.unwrap_or_default(),
										)
									})
									.inner
								{
									attachments::PendingAction::Remove => {
										self.remove_attachment_index = Some(index);
										self.attachment_view_open = None;
										self.attachment_view_scope = None;
									}
									attachments::PendingAction::Preview => {
										self.attachment_view_file = Some((
											filename.clone(),
											*bytes,
											self.attachment_keys.get(index).copied(),
										));
										self.attachment_view_open = Some(index);
										self.attachment_view_scope =
											Some((state.generation, state.selected));
									}
									attachments::PendingAction::ToggleSpoiler => {
										self.toggle_attachment_spoiler(index, files.len());
									}
									attachments::PendingAction::None => {}
								}
								if *bytes > upload_limit.bytes
									&& ui
										.add_enabled_ui(!self.upload_busy && can_host, |ui| {
											design::button(
												ui,
												"public-upload-host-file",
												design::ButtonKind::Neutral,
											)
										})
										.inner
										.clicked()
								{
									self.host_attachment_requested = Some(index);
								}
							});
						});
					}
					for index in 0..self.attachment_loading.min(10) {
						ui.push_id(("loading", index), attachments::loading_card);
					}
				});
			});
		ui.add_space(8.0);
		let line = ui.max_rect().x_range();
		let y = ui.cursor().top();
		ui.painter()
			.hline(line, y, egui::Stroke::new(1.0, colors.border));
		ui.add_space(6.0);
	}
	/// Whether the native OS title bar is active for this session, either from the owner's
	/// preference or because the active graphics driver requires it.
	pub fn uses_native_title_bar(&self) -> bool {
		self.hide_title_bar || self.native_title_bar_required
	}
	fn shows_title_bar(&self) -> bool {
		if cfg!(target_os = "linux") {
			self.uses_custom_title_bar()
		} else {
			!self.uses_native_title_bar()
		}
	}
	/// Linux only: Serein draws its own GTK 4 style header bar instead of the system one.
	pub fn uses_custom_title_bar(&self) -> bool {
		cfg!(target_os = "linux") && self.custom_title_bar
	}
	fn apply_pending_mention(
		&mut self,
		ctx: &egui::Context,
		composer_id: egui::Id,
		draft: &mut String,
		remaining: usize,
		editing: bool,
	) -> Option<MentionWrite> {
		let user_id = self.pending_mention.take()?;
		if user_id == Id(0) {
			return None;
		}
		let loaded = egui::text_edit::TextEditState::load(ctx, composer_id);
		let had_editor = loaded.is_some();
		let mut edit_state = loaded.unwrap_or_default();
		let range = edit_state
			.cursor
			.char_range()
			.filter(|_| had_editor)
			.or_else(|| {
				Some(egui::text::CCursorRange::one(egui::text::CCursor::new(
					draft.chars().count(),
				)))
			});
		let start = range.map_or(draft.chars().count(), |range| {
			range
				.as_sorted_char_range()
				.start
				.0
				.min(draft.chars().count())
		});
		let glue = start > 0
			&& draft
				.chars()
				.nth(start - 1)
				.is_some_and(|c| !c.is_whitespace());
		let token = mentions::user_mention_token(user_id);
		let token = if glue { format!(" {token}") } else { token };
		let Some(cursor) = emoji_picker::insert(draft, &token, range, remaining, editing) else {
			return Some(MentionWrite::DidNotFit);
		};
		edit_state
			.cursor
			.set_char_range(Some(egui::text::CCursorRange::one(
				egui::text::CCursor::new(cursor),
			)));
		edit_state.store(ctx, composer_id);
		Some(MentionWrite::Inserted)
	}
	fn drain_profile(&mut self, state: &mut State, commands: &mut Vec<Command>) -> bool {
		let mut cleared = false;
		for effect in self.profile.drain_effects() {
			match effect {
				profiles::ProfileEffect::ClearCore => {
					commands.push(state.clear_profile());
					self.profile_link = None;
					cleared = true;
				}
			}
		}
		cleared
	}

	/// Discord's user profile panel beside a direct message: the recipient's card, kept loaded
	/// while no popout needs the single open profile, and drawn from the recent cache otherwise.
	fn dm_profile_panel(
		&mut self,
		ui: &mut egui::Ui,
		ctx: &egui::Context,
		state: &mut State,
		commands: &mut Vec<Command>,
		recipient: &model::User,
		fill: egui::Color32,
	) {
		let view = state
			.profile
			.as_ref()
			.filter(|view| view.user == recipient.id && view.guild.is_none());
		let cached = view
			.is_none()
			.then(|| state.known_profile(recipient.id))
			.flatten();
		// `--demo-loading` keeps the docked card loading, like every open profile card.
		#[cfg(feature = "demo")]
		let cached = cached.filter(|_| !self.avatars.hold_demo_images);
		self.dm_profile.calls_blocked = self.calls_unavailable(state);
		self.dm_profile.viewer_open = self.profile_image.is_some();
		let mut action = None;
		// The panel shares the conversation surface, so the card floats on the chat itself.
		let dm_panel = if design::is_rtl() {
			egui::Panel::left("dm-profile-pane")
		} else {
			egui::Panel::right("dm-profile-pane")
		};
		dm_panel
			.resizable(false)
			.show_separator_line(false)
			.exact_size(340.0)
			.frame(
				egui::Frame::new()
					.fill(design::section_surface(
						ui,
						fill,
						design::ImageSection::MessageList,
					))
					.inner_margin(egui::Margin::same(8)),
			)
			.show(ui, |ui| {
				action = profiles::show_docked(
					ui,
					recipient,
					view,
					cached,
					state,
					&mut self.avatars,
					&mut self.dm_profile_link,
					&mut self.profile_formatted,
					self.reading_preferences.confirm_external_links,
					&mut self.dm_profile,
				);
			});
		if self.dm_profile.take_full_request() {
			self.profile.open_full(recipient.clone());
		}
		match action {
			// The panel closes from its header button, not from the card.
			None | Some(profiles::Action::Close) => {}
			Some(action) => self.profile_action(ctx, state, commands, recipient, None, action),
		}
		// After the card's action, so a popout it opened keeps the single profile slot.
		if self.profile.open_user().is_none() {
			self.sync_profile(state, commands, recipient, None);
		} else {
			let now = std::time::Instant::now();
			if let Some(command) = state.preload_docked_profile(recipient.id, now) {
				commands.push(command);
			} else if let Some(wait) = state.docked_profile_wake(recipient.id, now) {
				ctx.request_repaint_after(wait);
			}
		}
		if let Some(command) = profile_note(state, &mut self.dm_profile, recipient) {
			commands.push(command);
		}
	}

	/// Applies an action picked on a profile card, the popout's or the one docked beside a DM.
	fn profile_action(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		commands: &mut Vec<Command>,
		user: &model::User,
		profile_guild: Option<Id>,
		action: profiles::Action,
	) {
		match action {
			profiles::Action::Avatar {
				media,
				points,
				grid,
			} => {
				let ext = media
					.url
					.as_deref()
					.and_then(|u| u.split('?').next()?.rsplit_once('.').map(|(_, ext)| ext))
					.unwrap_or("png");
				self.profile_image = Some(ProfileImage {
					generation: state.generation,
					attachment: model::Attachment {
						id: Id(0),
						filename: format!("avatar.{ext}"),
						description: Some(format!("{}’s profile picture", user.name)),
						content_type: Some(format!("image/{ext}")),
						size: 0,
						media,
						spoiler: false,
						duration_ms: None,
						waveform: Vec::new(),
					},
					floor: attachments::Floor::Thumbnail(attachments::Thumbnail {
						longest_side_points: points,
						grid,
					}),
				});
			}
			profiles::Action::Banner(media) => {
				let ext = media
					.url
					.as_deref()
					.and_then(|u| u.split('?').next()?.rsplit_once('.').map(|(_, ext)| ext))
					.unwrap_or("png");
				self.profile_image = Some(ProfileImage {
					generation: state.generation,
					attachment: model::Attachment {
						id: Id(0),
						filename: format!("banner.{ext}"),
						description: Some(format!("{}’s banner", user.name)),
						content_type: Some(format!("image/{ext}")),
						size: 0,
						media,
						spoiler: false,
						duration_ms: None,
						waveform: Vec::new(),
					},
					floor: attachments::Floor::Fit,
				});
			}
			profiles::Action::AddFriend(id) => {
				if let Some(command) = state.add_profile_friend(id) {
					commands.push(command);
				}
			}
			profiles::Action::AcceptFriend(id) => {
				if let Some(command) = state.resolve_friend_request(id, true) {
					commands.push(command);
				}
			}
			profiles::Action::RemoveFriend => {
				self.friend_removal = Some((state.generation, user.clone()));
			}
			profiles::Action::Menu(action) => {
				// Dispatched with the other user menus on the next frame.
				self.user_action = Some(action);
			}
			profiles::Action::Edit => {
				self.profile.close();
				self.open_profile_settings(None);
			}
			profiles::Action::EditServer(guild) => {
				self.profile.close();
				self.open_profile_settings(Some(guild));
			}
			profiles::Action::Profile(next) => {
				self.profile.navigate(next);
			}
			profiles::Action::Server(guild) => {
				self.profile.close();
				if state.guild(guild).is_some() && self.server_settings.navigate_away(state) {
					self.guild = Some(guild);
					if let Some(command) = state.select_guild(guild) {
						commands.push(command);
					}
				}
			}
			profiles::Action::JoinVoice { guild, channel } => {
				match self.join_from_profile(state, guild, channel, commands) {
					Ok(()) => self.profile.close(),
					// The card stays open beside the reason.
					Err(reason) => self
						.toasts
						.push(design::Level::Error, voice::call_reason(&reason)),
				}
			}
			profiles::Action::EditStatus => self.open_custom_status_editor(),
			profiles::Action::ClearStatus => self.clear_custom_status(),
			profiles::Action::Close => {
				self.profile.close_unless_armed(ctx);
			}
			profiles::Action::SaveBadges(settings) => {
				if let Some(command) = state.save_badge_settings(settings) {
					commands.push(command);
				}
			}
			profiles::Action::Retry => {
				if let Some(command) = state.request_profile(user.id, profile_guild) {
					commands.push(command);
				}
			}
			profiles::Action::GuildTag { tag, anchor } => {
				self.profile.open_guild_tag(tag, anchor);
			}
			profiles::Action::SendMessage { user, content } => {
				self.open_user_direct(state, user, user_direct::Intent::Send(content), commands);
			}
			profiles::Action::OpenDirect(user) => {
				self.open_user_direct(state, user, user_direct::Intent::Message, commands);
			}
		}
	}

	/// The server a profile card opens in: the one being administered, else the open channel's.
	fn profile_guild(&self, state: &State) -> Option<model::Id> {
		self.server_settings.guild().or_else(|| {
			state
				.selected
				.and_then(|id| state.channel(id))
				.and_then(|channel| channel.guild)
		})
	}

	fn sync_profile(
		&mut self,
		state: &mut State,
		commands: &mut Vec<Command>,
		user: &model::User,
		profile_guild: Option<model::Id>,
	) {
		if user.webhook {
			if state.profile.is_some() {
				commands.push(state.clear_profile());
			}
			return;
		}
		if state
			.profile
			.as_ref()
			.is_some_and(|view| view.user == user.id && view.guild == profile_guild)
		{
			return;
		}
		self.profile_link = None;
		#[cfg(any(test, feature = "demo"))]
		if state.demo {
			let data = match profile_guild {
				Some(guild) => state
					.own_server_profile
					.data
					.as_ref()
					.filter(|data| {
						data.user.id == user.id
							&& data.guild.as_ref().is_some_and(|g| g.guild == guild)
					})
					.cloned()
					.unwrap_or_else(|| profiles::synthetic(user, Some(guild))),
				None => state
					.own_profile
					.data
					.as_ref()
					.filter(|data| data.user.id == user.id)
					.cloned()
					.unwrap_or_else(|| profiles::synthetic(user, None)),
			};
			state.profile = Some(client_core::profile::ProfileView {
				user: user.id,
				guild: profile_guild,
				request: 0,
				loading: false,
				error: None,
				data: Some(data),
			});
		}
		if !state.demo
			&& let Some(command) = state.request_profile(user.id, profile_guild)
		{
			commands.push(command);
		}
	}

	/// Whether an enabled plugin switched `tweak` on.
	pub fn interface_tweak_on(&self, tweak: extensions::InterfaceTweak) -> bool {
		self.interface_tweaks.contains(&tweak)
	}

	/// Loaded message rows that intersected the viewport in the last render.
	pub fn take_shown_messages(&mut self) -> Vec<Id> {
		std::mem::take(&mut self.timeline.shown)
	}
	/// Replaces the interface tweaks that enabled plugins switched on.
	pub fn set_interface_tweaks(
		&mut self,
		tweaks: std::collections::BTreeSet<extensions::InterfaceTweak>,
	) {
		if *self.interface_tweaks != tweaks {
			self.interface_tweaks = std::sync::Arc::new(tweaks);
		}
	}
	/// Replaces the interface a granted plugin asked to show in place of the main panes;
	/// `None` restores the normal layout.
	pub fn set_plugin_interface(&mut self, interface: Option<interface_ui::PluginInterface>) {
		// A page stands in for the plugin's tree and window only while the same plugin keeps
		// offering its control for the same window: a switched or closed window (a
		// double-clicked channel, a joined call) takes the pane back, and an interface that
		// drops the control, or another plugin's, must not leave the user on a page they can no
		// longer close.
		let mut friends = false;
		let mut messages = false;
		if let Some((previous, next)) = self.plugin_interface.as_deref().zip(interface.as_ref())
			&& previous.plugin == next.plugin
			&& previous.tree.window == next.tree.window
		{
			friends = next
				.tree
				.controls
				.contains(&extensions::InterfaceControl::Friends);
			messages = next
				.tree
				.controls
				.contains(&extensions::InterfaceControl::Messages);
		}
		self.interface_page = match self.interface_page {
			interface_ui::InterfacePage::Friends if friends => interface_ui::InterfacePage::Friends,
			interface_ui::InterfacePage::Messages if messages => {
				interface_ui::InterfacePage::Messages
			}
			_ => interface_ui::InterfacePage::Tree,
		};
		if interface.is_none() {
			self.interface_chat = None;
		}
		self.plugin_interface = interface.map(std::sync::Arc::new);
	}
	/// The window size the plugin interface in place of the main panes asks for.
	pub fn plugin_interface_size(&self) -> Option<extensions::InterfaceSize> {
		self.plugin_interface
			.as_ref()
			.and_then(|interface| interface.tree.size)
	}
	/// Draws one frame of the signed-in client and returns the commands it produced for the
	/// service layer.
	pub fn show(&mut self, ui: &mut egui::Ui, state: &mut State) -> Vec<Command> {
		self.avatars.sync_pass(ui.ctx().cumulative_pass_nr());
		design::frost_controls(ui);
		let commands = self.show_frame(ui, state);
		self.end_unseen_keybind_capture();
		crate::text_menu::restore_opener(ui.ctx());
		self.end_frame_snapshot(ui.ctx());
		commands
	}
	/// What Escape's handler needs from the end of the previous frame, recorded on every path
	/// out of `show`: egui drops a text field's focus and clears a bidi selection on Escape
	/// before we run, so only the earlier frame shows the key was meant for them.
	fn end_frame_snapshot(&mut self, ctx: &egui::Context) {
		let escaped = ctx.input(|input| input.key_pressed(egui::Key::Escape));
		self.focus_prev_frame = ctx.memory(|m| m.focused());
		// An Escape frame clears the selection, so a second press is free.
		self.selection_prev_frame = !escaped && select::has_selection(ctx);
		self.tile_focus_escape_frame = false;
		self.drive_prev_frame = self.scroll.tracking();
		self.composer_escape_frame = None;
		if self.conversation_shown.is_none() {
			self.timeline.present_requested = None;
		}
		self.conversation_shown = None;
	}
	fn show_frame(&mut self, ui: &mut egui::Ui, state: &mut State) -> Vec<Command> {
		let focused = ui.ctx().memory(|m| m.focused()).or(self.focus_prev_frame);
		crate::text_menu::begin_frame(ui.ctx(), focused);
		self.clear_inactive_composer_undo(ui.ctx(), state.generation, state.selected);
		interface_tweaks::publish(ui.ctx(), &self.interface_tweaks);
		rtl::scope(
			ui.ctx(),
			state.generation,
			state.user.as_ref().map(|user| user.id),
			state.selected,
		);
		self.avatars.cosmetics = self.cosmetics;
		name_styles::set_enabled(self.cosmetics.name_styles);
		role_names::set_gradients(!self.cosmetics.solid_names);
		let cosmetics_refresh = state.set_profile_cosmetics(self.cosmetics);
		if self.timeline.download.gif_favorites_revision != state.gifs.favorites_revision {
			self.timeline.download.gif_favorites = state
				.gifs
				.favorites
				.iter()
				.map(|gif| gif.url.clone())
				.collect();
			self.timeline.download.gif_favorites_revision = state.gifs.favorites_revision;
		}
		crate::scroll::apply_preferences(ui.ctx(), self.reading_preferences);
		self.scroll.anchor(ui.ctx());
		let diagnostics_chords: Vec<model::KeyChord> = self
			.keybinds
			.chords(model::KeybindAction::CopyIssueDiagnostics)
			.cloned()
			.collect();
		// Text entry only suppresses plain chords; an F-key or modified chord keeps working.
		let diagnostics_typing = ui.ctx().egui_wants_keyboard_input()
			|| ui.input(|input| {
				input
					.events
					.iter()
					.any(|event| matches!(event, egui::Event::Text(_) | egui::Event::Paste(_)))
			});
		let diagnostics_allowed = |chord: &model::KeyChord| {
			!diagnostics_typing || crate::keybinds::works_while_typing(chord)
		};
		if self.keybind_capture.is_none()
			&& !self.ime_active
			&& diagnostics_chords.iter().any(&diagnostics_allowed)
			&& ui.input(|input| input.focused && !input.events.iter().any(ime_updates_text))
			&& ui.input_mut(|input| {
				diagnostics_chords
					.iter()
					.filter(|chord| diagnostics_allowed(chord))
					.any(|chord| crate::keybinds::pressed_exact(input, chord))
			}) {
			self.copy_diagnostic_info(ui.ctx());
		}
		crate::i18n::set_current(self.language);
		let language = self.language;
		if let Some(status) = state.take_user_action_status() {
			self.toasts.push(design::Level::Error, status);
		}
		let mention_waiting = self.pending_mention.is_some();
		let composer_open = self.editing.is_some()
			|| state.selected.is_some_and(|id| {
				state
					.channel(id)
					.is_some_and(|channel| channel.supports_text())
			});
		if mention_waiting && !composer_open {
			self.pending_mention = None;
			state.status = "status-no-message-box-mention";
		}
		if self.editing.is_none()
			&& let Some(index) = state
				.message_actions
				.failed_edits
				.iter()
				.position(|(channel, _, _)| Some(*channel) == state.selected)
		{
			let (channel, message, content) = state.message_actions.failed_edits.remove(index);
			self.editing = Some((channel, message, content));
			self.edit_modified = Some((channel, message, true));
			self.edit_sent = None;
		}

		if self
			.pending_upload
			.as_ref()
			.is_some_and(|upload| !state.pending.iter().any(|p| p.nonce == upload.nonce))
		{
			self.pending_upload = None;
		}
		self.timeline.audio.seen = false;
		self.timeline.video.seen = false;
		self.timeline.video.position_shown = false;
		let side = self.drain_side_press();
		let mut commands = Vec::new();
		if let Some(command) = self.slash_commands.autocomplete_command(state) {
			commands.push(command);
		}
		if let Some((channel, command_id, target_id)) = self.slash_commands.context_request.take() {
			match state.prepare_context_command_in(channel, command_id, target_id) {
				Ok(command) => commands.push(command),
				Err(error) => {
					state.interactions.error = Some(error);
					state.status = error;
				}
			}
		}
		if let Some(name) = self.slash_commands.file_request.take() {
			self.slash_file_request = Some(name);
		}
		if let Some(channel) = crate::user_menu::take_context_catalog_request(ui)
			&& let Some(command) = state.request_application_commands(channel, true)
		{
			commands.push(command);
		}
		if let Some(custom_id) = self.slash_commands.file_removal.take() {
			self.slash_file_removal = Some(custom_id);
		}
		if self.slash_commands.autocomplete_clear {
			self.slash_commands.autocomplete_clear = false;
			state.clear_autocomplete();
		}
		if let Some(selected) = self.slash_commands.autocomplete_selected.take()
			&& state.interactions.autocomplete.query.is_some()
		{
			state.interactions.autocomplete.selected = selected;
		}
		commands.extend(cosmetics_refresh);
		commands.extend(self.restore_last_visits(state));
		// A server joined from an invite opens as soon as the Gateway delivers it.
		commands.extend(state.navigate_after_join());
		// A chat link to an unloaded thread opens once its bounded channel read admits it.
		commands.extend(state.resolve_pending_link());
		if let Some(action) =
			self.poll_creator
				.show(ui.ctx(), state, &mut self.avatars, self.hide_nitro_emojis)
			&& let Some(command) = state.prepare_poll(None, action)
		{
			commands.push(command);
		}
		// Bound side buttons run their binding instead of history navigation.
		let back = side.back && !self.button_claimed(egui::PointerButton::Extra1);
		let forward = side.forward && !self.button_claimed(egui::PointerButton::Extra2);
		if back || forward {
			self.navigate_history(state, &mut commands, back);
		}
		// Granted changes still apply when fullscreen media returns before the chat surface.
		self.apply_background_effects(ui.ctx(), state, &mut commands);
		// Fullscreen media owns the whole client surface, including during native resizing.
		if self.show_fullscreen_voice(ui.ctx(), state) {
			return commands;
		}
		if self.timeline.show_fullscreen_video(ui.ctx(), state) {
			ui.painter()
				.rect_filled(ui.max_rect(), 0, egui::Color32::BLACK);
			return commands;
		}
		self.profile.disarm();
		ui.ctx().data_mut(|data| {
			data.remove::<egui::Rect>(profiles::profile_opener_id());
		});
		let ctx = ui.ctx().clone();
		self.popup_open_frame = egui::Popup::is_any_open(&ctx);
		user_menu::set_voice_available(&ctx, self.voice_available);
		self.extensions.reset_theme_shortcut(&ctx);
		self.extensions.context_menus(&ctx, state);
		// A tool's result takes the window; a plugin's own settings dialog sits over Settings.
		if self.extensions.has_result() && !self.extensions.settings_open() {
			self.settings.open = false;
		}
		if let Some(effect) = self.extensions.show_result(
			&ctx,
			state,
			&mut self.draft_changes,
			self.editing.is_some(),
			&mut self.avatars,
			(self.game_activity_status, self.share_game_activity),
		) && let Err(error) = self.apply_extension_effect(&ctx, state, effect, &mut commands)
		{
			self.extensions.report_error(error);
		}
		self.keybinds_shortcut(&ctx);
		self.theme_preview_navigation(ui);
		let settings_open =
			self.settings.open || self.server_settings.is_open() || self.channel_menu.is_open();
		self.extensions.begin_theme_editor_frame();
		if self.settings.open {
			self.show_settings(&ctx, state, &mut commands);
			if self.extensions.previewing_theme() {
				self.settings.open = false;
			}
			ui.disable();
		}
		// An open image viewer owns Escape; it runs later this frame.
		if self.profile.guild_tag_open()
			&& self.profile_image.is_none()
			&& ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
		{
			self.profile.close_guild_tag();
			state.clear_guild_tag();
		}
		if self.server_settings.is_open() {
			self.extensions.stop_theme_preview(&ctx);
			if self.profile.open_user().is_some()
				&& self.profile_image.is_none()
				&& ctx
					.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
			{
				self.profile.close();
			}
			self.server_settings.show(
				&ctx,
				state,
				&mut self.avatars,
				&mut self.profile,
				&mut self.timeline.audio,
				&mut commands,
			);
			if self.profile.open_user().is_some() {
				ctx.set_sublayer(
					egui::LayerId::new(
						egui::Order::Foreground,
						egui::Id::unique("server-settings"),
					),
					egui::LayerId::new(
						egui::Order::Foreground,
						egui::Id::unique("user-profile-popout"),
					),
				);
			}
			if std::mem::take(&mut self.server_settings.members_requested)
				&& let Some(guild) = self.server_settings.guild()
				&& self.server_settings.navigate_away(state)
			{
				self.open_server_page(state, guild, client_core::server_guide::Page::Members);
			}
			ui.disable();
		}
		// Foreground confirmation handles Escape before background search/archive shortcuts.
		self.confirm_friend_removal(&ctx, state, &mut commands);
		if let Some(link) = self
			.timeline
			.opening
			.as_deref()
			.and_then(markdown::discord_chat_link)
		{
			self.timeline.opening = None;
			match state.open_chat_link(link.guild, link.channel, link.message) {
				Ok(Some(command)) => commands.push(command),
				Ok(None) => {}
				Err(message) => state.status = message,
			}
		}
		if markdown::take_never_ask(&ctx) {
			self.reading_preferences.confirm_external_links = false;
		}
		let truncated = self.timeline.truncated_translation.is_some()
			&& self.timeline.truncated_translation == self.timeline.browser_opening;
		markdown::confirm_external_link_noting(
			&ctx,
			&mut self.timeline.browser_opening,
			self.reading_preferences.confirm_external_links,
			truncated,
		);
		if !truncated || self.timeline.browser_opening.is_none() {
			self.timeline.truncated_translation = None;
		}
		markdown::confirm_external_link(
			&ctx,
			&mut self.timeline.opening,
			self.reading_preferences.confirm_external_links,
		);
		let colors = crate::design::palette(ui);
		let background = crate::design::window_palette(ui);
		if !settings_open
			&& !self.switcher.is_open()
			&& !self.ime_active
			&& ctx.input(|input| input.focused && !input.events.iter().any(ime_updates_text))
			&& ctx.input_mut(|input| {
				self.keybinds
					.chords(model::KeybindAction::SwitchConversation)
					.any(|chord| crate::keybinds::pressed(input, chord))
			}) {
			self.switcher.open(&ctx);
		}
		if !settings_open
			&& !self.switcher.is_open()
			&& !self.ime_active
			&& self.keybind_capture.is_none()
			&& ctx.input(|input| input.focused)
		{
			self.navigation_shortcuts(&ctx, state, composer_open, &mut commands);
		}
		self.switcher_frame = self.switcher.is_open();
		let direct_origin = (state.selected, state.request);
		if let Some(command) = state.select_opened_dm() {
			commands.push(command);
		}
		if let Some(command) = state.select_created_group() {
			commands.push(command);
		}
		self.finish_user_direct(state, direct_origin, &mut commands);
		self.finish_slash_direct(state);
		if let Some(target) = self.switcher.show(&ctx, state, &mut self.avatars) {
			match target {
				switcher::Target::Channel(channel) => {
					if state.selected != Some(channel)
						&& let Some(command) = state.select(channel)
					{
						commands.push(command);
					}
					self.focus_switched_composer = state.selected == Some(channel)
						&& state
							.channel(channel)
							.is_some_and(|known| known.supports_text());
				}
				switcher::Target::Friend(user) => {
					if let Some(command) = state.open_friend_dm(user) {
						commands.push(command);
					}
				}
			}
		}
		// Home and other views without a composer must also invalidate its pending dialog.
		self.timestamp_picker.retain(state.selected.map(|channel| {
			timestamp_picker::Target {
				generation: state.generation,
				channel,
				editing: self
					.editing
					.as_ref()
					.filter(|(c, _, _)| *c == channel)
					.map(|(_, id, _)| *id),
			}
		}));
		if self.navigation_channel != state.selected {
			// A retained footer draft keeps focus instead of moving it to the new composer.
			let profile_keeps_focus = self.profile.open_user().is_some_and(|user| {
				self.profile
					.message_draft(state.generation, user.id)
					.is_some()
			});
			self.focus_switched_composer = state.selected.is_some() && !profile_keeps_focus;
			self.navigation_channel = state.selected;
			self.guild = state
				.selected
				.and_then(|id| state.channel(id))
				.and_then(|channel| channel.guild);
		}
		// A server can go away while its channels are browsed beside another conversation.
		if self.guild.is_some_and(|id| state.guild(id).is_none()) {
			self.guild = state
				.selected
				.and_then(|id| state.channel(id))
				.and_then(|channel| channel.guild)
				.filter(|id| state.guild(*id).is_some());
		}
		let title = self
			.guild
			.and_then(|id| state.guild(id))
			.map_or_else(|| language.text("direct-messages"), |g| g.name.clone());
		if self.shows_title_bar() {
			self.title_bar(ui, state, &mut commands, &title);
		}
		// A server's onboarding or a plugin's declarative interface stands in for the navigation,
		// conversation and member panes; the dialogs above and the overlays after the panes still run.
		let joining = self
			.onboarding
			.sync(state, &mut self.guild, &mut commands)
			.is_some();
		if !joining {
			self.poll_server_page(state, &mut commands);
		}
		let interface = self.plugin_interface.clone().filter(|_| !joining);
		if joining || interface.is_some() {
			// The replaced panes have no conversation header or search pane, so an open
			// search would leave an orphaned overlay and pending results behind.
			self.search.close();
			if state.search.is_some() {
				commands.push(state.clear_search());
			}
			// Nor can they draw the channel menu: an open settings dialog would stay open
			// invisibly and keep the settings-open gate shut, so it closes here.
			self.channel_menu.close_dialog(state);
			// This layout never shows the forum pane, so a forum reopens with its defaults.
			self.forum.leave();
			match interface {
				Some(interface) => {
					self.show_plugin_interface(ui, state, &mut commands, &interface);
				}
				None => self.show_onboarding(ui, state, &mut commands),
			}
			// A plugin chat visit is remembered like one from the channel list.
			self.sync_last_channels(state);
			if let Some(command) = state.continue_mark_all_read() {
				commands.push(command);
			}
			let mut commands = self.show_overlays(ui, state, ctx, commands, settings_open, None);
			// No sidebar runs in this layout, so a Threads request raised this frame opens here.
			self.take_archive_request(state, &mut commands);
			return commands;
		}
		// Server rail and channel list share one resizable column so the account card can
		// span both, like Discord's bottom-left user pill.
		// A hidden rail gives its width to the list: the column, and the account card that spans
		// it, keep their width, and the saved list width means the same in both states.
		let hidden = self.server_list_hidden();
		let rail = notifications::RAIL_WIDTH;
		let sidebar_max = self.prepare_reading_sidebar(ui, "navigation", rail);
		// See-through chrome paints each section once; a shared column coat would stack under
		// the rail and account strip and make them denser than the title bar.
		let layered = design::layered_sections(ui);
		let navigation = if design::is_rtl() {
			egui::Panel::right("navigation")
		} else {
			egui::Panel::left("navigation")
		}
		.resizable(true)
		.show_separator_line(!design::has_window_background(ui))
		.default_size(rail + f32::from(self.reading_preferences.sidebar_width).min(sidebar_max))
		.size_range(rail + 190.0..=rail + sidebar_max)
		.frame(
			egui::Frame::new()
				.fill(if layered {
					egui::Color32::TRANSPARENT
				} else {
					background.base
				})
				.inner_margin(0),
		)
		.show(ui, |ui| {
			egui::Panel::bottom("account-footer")
				.show_separator_line(false)
				.frame(
					egui::Frame::new()
						// Over a window image the card's strip continues the channel list;
						// over desktop transparency it is the rail's material, like the title bar.
						.fill(if design::has_window_background(ui) {
							design::section_surface(
								ui,
								background.sidebar,
								design::ImageSection::ChannelList,
							)
						} else if layered {
							design::section_surface(
								ui,
								background.base,
								design::ImageSection::ServerList,
							)
						} else {
							egui::Color32::TRANSPARENT
						})
						.inner_margin(egui::Margin {
							left: 8,
							right: 8,
							top: 8,
							bottom: 8,
						}),
				)
				.show(ui, |ui| self.account_card(ui, state, &mut commands));
			if hidden {
				// Previous/Next Server still follow the folder order the rail would load.
				self.request_guild_folders(state, &mut commands);
			}
			let body = ui.available_rect_before_wrap();
			let (rail_rect, lists) = if hidden {
				(None, body)
			} else if design::is_rtl() {
				let (lists, rail_rect) =
					body.split_left_right_at_x(body.right() - notifications::RAIL_WIDTH);
				(Some(rail_rect), lists)
			} else {
				let (rail_rect, lists) =
					body.split_left_right_at_x(body.left() + notifications::RAIL_WIDTH);
				(Some(rail_rect), lists)
			};
			if let Some(rail_rect) = rail_rect {
				let mut rail_ui = ui.new_child(
					egui::UiBuilder::new()
						.max_rect(rail_rect)
						.layout(egui::Layout::top_down(egui::Align::Center)),
				);
				rail_ui.painter().rect_filled(
					rail_rect,
					0,
					design::section_surface(
						&rail_ui,
						design::window_palette(&rail_ui).base,
						design::ImageSection::ServerList,
					),
				);
				egui::Frame::new()
					.inner_margin(egui::Margin {
						left: notifications::RAIL_MARGIN,
						right: notifications::RAIL_MARGIN,
						top: 4,
						bottom: 8,
					})
					.show(&mut rail_ui, |ui| {
						self.notification_rail(ui, state, &mut commands);
					});
			}
			// The lists sit on their own rounded surface beside the rail, above the card.
			// A window image continues the lists into the card strip, so only it stays square.
			// Without the rail the lists start at the window edge, which is square too.
			let rounded = !hidden && !design::has_window_background(ui);
			let fill =
				design::section_surface(ui, background.sidebar, design::ImageSection::ChannelList);
			if rounded && layered {
				// No column coat sits under the corners, so the rail's material fills the
				// notches and the curve still reads from the title bar into the account strip.
				let notch =
					design::section_surface(ui, background.base, design::ImageSection::ServerList);
				if design::is_rtl() {
					design::paint_right_rounded_surface(ui.painter(), lists, 8.0, fill, notch);
				} else {
					design::paint_left_rounded_surface(ui.painter(), lists, 8.0, fill, notch);
				}
			} else {
				let radius = if rounded {
					if design::is_rtl() {
						egui::CornerRadius {
							ne: 8,
							se: 8,
							..Default::default()
						}
					} else {
						egui::CornerRadius {
							nw: 8,
							sw: 8,
							..Default::default()
						}
					}
				} else {
					egui::CornerRadius::ZERO
				};
				ui.painter().rect_filled(lists, radius, fill);
			}
			let mut sidebar_ui = ui.new_child(
				egui::UiBuilder::new()
					.max_rect(lists)
					.layout(egui::Layout::top_down(egui::Align::Min)),
			);
			self.sidebar(&mut sidebar_ui, state, &title, &mut commands);
		});
		self.record_reading_sidebar(navigation.response.rect.width() - rail);
		if self.channel_preferences_changed {
			self.channel_cache.invalidate();
		}
		// After the sidebar check: remembering a visit does not change the channel list.
		self.sync_last_channels(state);
		self.channel_menu
			.show(&ctx, state, self.guild, &mut self.avatars, &mut commands);
		if let Some((guild, channel)) = self.channel_menu.invite_requested.take() {
			self.server_menu.open_invite(state, guild, channel);
		}
		self.server_menu
			.show(&ctx, state, self.guild, &mut commands, &mut self.avatars);
		if let Some(guild) = self
			.channel_menu
			.browse_requested
			.take()
			.or(self.server_menu.browse_requested.take())
		{
			self.open_server_page(state, guild, client_core::server_guide::Page::Browse);
		}
		if let Some(page) = self.community.requested.take()
			&& let Some(guild) = self.guild
		{
			self.open_server_page(state, guild, page);
		}
		if let Some((guild, change)) = self.server_menu.channel_list_requested.take()
			&& Some(guild) == self.guild
			&& let Some(command) = state.change_channel_list(guild, change)
		{
			commands.push(command);
		}
		if let Some((guild, hidden)) = self.server_menu.hide_muted_requested.take() {
			self.set_muted_channels_hidden(state, guild, hidden);
		}
		if let Some((anchor, category)) = self.server_menu.create_requested.take() {
			self.channel_menu.create(anchor, category, state.generation);
		}
		if let Some(guild) = self.server_menu.profile_requested.take() {
			self.open_profile_settings(Some(guild));
		}
		if let Some(guild) = self.server_menu.threads_requested.take() {
			self.active_threads.open(guild);
		}
		if let Some(guild) = self.server_menu.settings_requested.take()
			&& let Some(command) = self.preview_server_settings(state, guild)
		{
			commands.push(command);
		}
		if let Some(guild) = self.server_menu.mark_read_requested.take()
			&& let Some(command) = state.prepare_mark_guild_read(guild)
		{
			commands.push(command);
		}
		if std::mem::take(&mut self.server_menu.mark_all_read_requested)
			&& let Some(command) = state.prepare_mark_all_read()
		{
			commands.push(command);
		}
		if let Some(command) = state.continue_mark_all_read() {
			commands.push(command);
		}
		if let Some(id) = state.posting.created.take()
			&& let Some(command) = state.select(id)
		{
			commands.push(command);
		}
		let selected_voice = state
			.selected
			.and_then(|id| state.channel(id))
			.is_some_and(model::Channel::is_guild_voice);
		let selected_forum = state.selected.is_some_and(|id| state.is_forum(id));
		let wide_members = ui.available_width() >= 720.0;
		if !settings_open
			&& !self.switcher_frame
			&& !self.ime_active
			&& state.can_search()
			&& ctx.memory(|memory| memory.top_modal_layer().is_none())
			&& !egui::Popup::is_any_open(&ctx)
			&& ctx.input(|input| input.focused && !input.events.iter().any(ime_updates_text))
			&& ctx.input_mut(|input| {
				self.keybinds
					.chords(model::KeybindAction::SearchConversation)
					.any(|chord| crate::keybinds::pressed_exact(input, chord))
			})
			&& let Some(channel) = state.selected
		{
			self.search.focus_conversation(channel, state);
		}
		self.search.sync(
			&ctx,
			state,
			&mut commands,
			self.attachment_view_open.is_none(),
		);
		self.search.extension_actions = self.extensions.message_actions();
		let search_open =
			self.search.results_visible(state) && state.selected.is_some() && !selected_voice;
		let split = if search_open {
			None
		} else {
			self.sync_split(state, ui.available_width(), &mut commands)
		};
		let selected_forum = selected_forum || split.is_some_and(|pair| pair.forum);
		let show_members = !selected_voice
			&& !search_open
			&& split.is_none()
			&& state.selected.is_some()
			&& if wide_members {
				*self.members_preference(state)
			} else {
				self.members_narrow_open
			};
		if search_open {
			self.channel_header(
				ui,
				state,
				selected_voice,
				show_members,
				wide_members,
				true,
				&mut commands,
			);
			let width = if wide_members {
				search::PANE_WIDTH.min(ui.available_width() * 0.45)
			} else {
				(ui.available_width() * 0.6).max(240.0)
			};
			let search_panel = if design::is_rtl() {
				egui::Panel::left("search-pane")
			} else {
				egui::Panel::right("search-pane")
			};
			search_panel
				.resizable(false)
				.show_separator_line(!design::has_window_background(ui))
				.exact_size(width)
				.frame(
					egui::Frame::new()
						.fill(design::section_surface(
							ui,
							background.sidebar,
							design::ImageSection::MemberList,
						))
						.inner_margin(egui::Margin::same(12)),
				)
				.show(ui, |ui| {
					self.search.pane(
						ui,
						state,
						&mut commands,
						&mut self.avatars,
						search::MediaUi {
							download: &mut self.timeline.download,
							audio: &mut self.timeline.audio,
							video: &mut self.timeline.video,
						},
						&mut self.profile,
					);
				});
		}
		// Whether a sheet of its own stands beside the conversation.
		let mut beside = false;
		// A one-to-one DM shows the other person's profile where servers list members.
		let dm_recipient = (show_members && wide_members)
			.then(|| state.selected.and_then(|id| state.channel(id)))
			.flatten()
			.filter(|channel| channel.kind == 1)
			.and_then(|channel| channel.recipients.first().cloned());
		if dm_recipient.is_none() {
			self.dm_profile_link = None;
		}
		if let Some(recipient) = &dm_recipient {
			self.channel_header(
				ui,
				state,
				selected_voice,
				show_members,
				wide_members,
				true,
				&mut commands,
			);
			self.dm_profile_panel(ui, &ctx, state, &mut commands, recipient, background.chat);
			if state.members.is_some() {
				commands.push(state.close_members());
			}
		} else if show_members {
			if state
				.members
				.as_ref()
				.is_none_or(|list| Some(list.channel) != state.selected)
				&& let Some(command) = state.request_members()
			{
				commands.push(command);
			}
			if wide_members {
				let panel = if design::is_rtl() {
					egui::Panel::left("people-pane")
				} else {
					egui::Panel::right("people-pane")
				}
				.resizable(false)
				.show_separator_line(false)
				.exact_size(240.0 + design::SEAM)
				.frame(
					egui::Frame::new()
						.fill(design::section_surface(
							ui,
							background.base,
							design::ImageSection::MemberList,
						))
						.corner_radius(split::sheet_radius(ui))
						.outer_margin(split::seam_margin())
						.inner_margin(egui::Margin::same(8)),
				);
				beside = true;
				// It glides when toggled, not on every visit to a conversation that has it.
				let settled = self.sheet_channel != state.selected;
				split::show_sheet(ui, panel, "people-pane", settled, |ui| {
					self.member_rows(ui, state, colors.base, &mut commands);
				});
			} else {
				let response = dialog::Dialog::new("members-narrow", language.text("members"))
					.subtitle(language.text("members-description"))
					.width(360.0)
					.show(&ctx, |d| {
						let max = (d.available_height() - 180.0).clamp(120.0, 620.0);
						d.content(|ui| {
							ui.set_max_height(max);
							self.member_rows(ui, state, colors.sidebar, &mut commands);
						});
					});
				if response.close {
					self.members_narrow_open = false;
				}
			}
		} else if state.members.is_some() {
			commands.push(state.close_members());
		}
		self.sheet_channel = state.selected;
		self.reaction_picker.sync(state, state.selected);
		let mut voice_beside = false;
		if let Some(pair) = split {
			beside = true;
			self.split_thread(ui, state, pair, &mut commands);
		} else if selected_voice
			&& self.voice_chat_open
			&& ui.available_width() >= split::MIN_BODY
			&& let Some(channel) = state.selected
		{
			(voice_beside, beside) = (true, true);
			self.split_voice_chat(ui, state, channel, &mut commands);
		}
		let split = split.filter(|_| self.split.pair().is_some());
		let body = ui.available_rect_before_wrap();
		egui::CentralPanel::default()
			.frame(
				egui::Frame::new()
					.fill(if design::has_section_background(ui) {
						egui::Color32::TRANSPARENT
					} else {
						background.chat
					})
					.corner_radius(if beside && !design::has_window_background(ui) {
						egui::CornerRadius {
							ne: 8,
							se: 8,
							..egui::CornerRadius::ZERO
						}
					} else {
						egui::CornerRadius::ZERO
					})
					.inner_margin(0),
			)
			.show(ui, |ui| {
				let message_surface =
					design::section_surface(ui, background.chat, design::ImageSection::MessageList);
				if design::has_section_background(ui)
					&& (state.selected.is_none() || selected_voice || selected_forum)
				{
					ui.painter().rect_filled(ui.max_rect(), 0, message_surface);
				}
				let warnings = state.startup_warnings;
				if !warnings.presence {
					self.friends.presence_warning_dismissed = None;
				}
				// Say once per connection what failed to load instead of keeping a banner up;
				// a later category failing in the same session gets its own toast.
				let (generation, toasted) = self.startup_warnings_toasted;
				let toasted = if generation == state.generation {
					toasted
				} else {
					Default::default()
				};
				let unavailable: Vec<_> = [
					(warnings.read_state && !toasted.read_state, "read status"),
					(
						warnings.notifications && !toasted.notifications,
						"notification settings",
					),
					(warnings.sessions && !toasted.sessions, "session status"),
					(warnings.emojis && !toasted.emojis, "some server emoji"),
					(
						warnings.stickers && !toasted.stickers,
						"some server stickers",
					),
					(
						warnings.entries && !toasted.entries,
						"some channels or contacts",
					),
				]
				.into_iter()
				.filter_map(|(unavailable, label)| unavailable.then_some(label))
				.collect();
				if !unavailable.is_empty() {
					self.toasts.push(
						design::Level::Warning,
						format!(
							"Couldn't load {}. Reconnect to retry.",
							unavailable.join(", ")
						),
					);
				}
				self.startup_warnings_toasted = (state.generation, warnings);
				if !selected_forum {
					self.forum.leave();
				}
				if state.selected.is_none() && self.guild.is_none() {
					self.call_bar(ui, state, &mut commands, None);
					self.timeline.download.show_status(ui);
					self.home_view(ui, state, &mut commands);
					return;
				}
				if let Some(page) = self.server_page(state) {
					self.call_bar(ui, state, &mut commands, None);
					self.timeline.download.show_status(ui);
					self.show_server_page(ui, state, page, &mut commands);
					return;
				}
				// In a DM call the header moves onto the call stage, shown while hovered.
				let header_in_call = !search_open && self.dm_call_stage(state).is_some();
				if let Some(pair) = split {
					self.split_parent_header(ui, state, pair, &mut commands);
				} else if !search_open && !header_in_call && dm_recipient.is_none() {
					self.channel_header(
						ui,
						state,
						selected_voice,
						show_members,
						wide_members,
						false,
						&mut commands,
					);
				}
				let message_fill = (design::has_section_background(ui)
					&& state.selected.is_some()
					&& !selected_voice
					&& !selected_forum)
					.then(|| {
						(
							ui.painter().add(egui::Shape::Noop),
							ui.available_rect_before_wrap().top(),
						)
					});
				// A docked DM profile already keeps the header above the call.
				self.call_bar(
					ui,
					state,
					&mut commands,
					(header_in_call && dm_recipient.is_none()).then_some((
						selected_voice,
						show_members,
						wide_members,
					)),
				);
				self.timeline.download.show_status(ui);
				let Some(channel) = state.selected else {
					ui.add_space((ui.available_height() * 0.32).max(24.0));
					ui.vertical_centered(|ui| {
						ui.label(
							design::semibold(ui, language.text("no-conversation-selected"), 20.0)
								.color(colors.text_strong),
						);
						ui.add_space(8.0);
						ui.label(
							RichText::new(language.text("select-conversation")).color(colors.muted),
						);
					});
					return;
				};
				if selected_voice {
					// Beside the stage the chat has its own column; a narrow window shows
					// one or the other.
					if !self.voice_chat_open || voice_beside {
						self.voice_channel(ui, state, channel, &mut commands);
						return;
					}
				}
				// The forum's own list stays while one of its posts is open beside it.
				let channel = split
					.filter(|pair| pair.forum)
					.map_or(channel, |pair| pair.parent);
				if selected_forum {
					// Both post fields paste like the message composer: files and images from
					// any app join the post's attachments, text lands in the focused field.
					if let Some(field) = self.forum.paste.take() {
						self.menu_paste = Some(field);
					}
					if let Some(field) =
						[forum::title_id(), forum::body_id()]
							.into_iter()
							.find(|id| {
								self.menu_paste == Some(*id)
									|| ui.ctx().memory(|m| m.has_focus(*id))
							}) {
						let ctx = ui.ctx().clone();
						self.clipboard_paste(
							&ctx,
							state,
							channel,
							field,
							!egui::Popup::is_any_open(&ctx),
						);
					}
					// A post's first message uses the same upload tray as the composer.
					let textures = self.attachment_textures(ui.ctx());
					let files = self.selected_files();
					let view = shortcuts::ShortcutView::new(
						&self.channel_preferences,
						self.shortcuts_available(state),
					);
					let mut toggle_spoiler = None;
					let mut staged = forum::Staged {
						files: &files,
						spoilers: &self.attachment_spoilers,
						toggle_spoiler: &mut toggle_spoiler,
						textures: &textures,
						choose: &mut self.attach_requested,
						remove: &mut self.remove_attachment_index,
						clear: &mut self.remove_attachment_requested,
						busy: self.upload_busy,
					};
					crate::text_menu::restore_opener(ui.ctx());
					self.forum.show(
						ui,
						state,
						channel,
						&mut commands,
						(&mut self.scroll, &mut staged, &mut self.avatars),
						(&mut self.channel_menu, view, &mut self.profile),
					);
					if let Some(index) = toggle_spoiler {
						self.toggle_attachment_spoiler(index, files.len());
					}
					// A new post's fields and files belong to the forum, not to the open post.
					if self.forum.drafting()
						&& let Some(pair) = split
						&& let Some(command) = state.select(pair.parent)
					{
						commands.push(command);
					}
					return;
				}
				if let Some(pair) = split
					&& pair.open == pair.thread
				{
					self.other_column(ui, state, pair.parent, &mut commands);
				} else {
					self.conversation(ui, state, channel, &mut commands, message_fill);
				}
			});
		if beside {
			let gap = egui::Rect::from_min_size(
				body.right_top(),
				egui::vec2(design::SEAM, body.height()),
			);
			design::paint_seam(ui, gap);
		}
		self.finish_split(state, &mut commands);
		self.show_overlays(
			ui,
			state,
			ctx,
			commands,
			settings_open,
			Some(selected_forum),
		)
	}
	/// Escape, once nothing else wanted it: acknowledge the open channel and return to the
	/// present, as Discord does. It runs after every overlay, the composer's edit/reply
	/// cancel and the other Escape consumers, which all consume the key, so it only sees a
	/// press that is left over. Other text fields keep Escape, and a reply or edit is
	/// cancelled first, so a second press gets here.
	fn escape_to_present(&mut self, ctx: &egui::Context, state: &mut State, settings_open: bool) {
		let focused = ctx.memory(|m| m.focused());
		let before = self.focus_prev_frame;
		// The composer, or the edit field an Escape just closed, may still hold focus.
		let owned = |id: Option<egui::Id>| {
			id.is_none() || id == self.composer_escape_frame || id == self.edit_widget_id
		};
		// Bound to the channel painted this frame: a pending channel reference can still select
		// another one later in the frame, and Escape must not acknowledge a channel never shown.
		if self.conversation_shown.is_none()
			|| self.conversation_shown != state.selected
			|| settings_open
			|| !owned(focused)
			|| !owned(before)
			|| select::has_selection(ctx)
			|| self.selection_prev_frame
			|| self.tile_focus_escape_frame
			|| self.drive_prev_frame
			|| self.ime_active
			|| self.popup_open_frame
			|| egui::Popup::is_any_open(ctx)
			|| ctx.memory(|m| m.top_modal_layer().is_some())
			|| self.editing.is_some()
			|| state.reply.is_some()
			|| self.deleting.is_some()
			|| self.search.open
			|| state.archives.is_some()
			|| self.switcher.is_open()
			|| self.switcher_frame
			|| self.emoji_picker.is_open()
			|| self.timestamp_picker.is_open()
			|| self.profile.open_user().is_some()
			|| self.profile_image.is_some()
			|| self.attachment_view_open.is_some()
			|| self.timeline.viewing.is_some()
			|| self.timeline.embed_viewing.is_some()
			|| self.timeline.opening.is_some()
			|| state.interactions.modal.is_some()
			|| state.selected.is_none()
		{
			return;
		}
		if !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
			return;
		}
		// The acknowledgement goes out next frame through the banner's own hand-off.
		if self.timeline.escape_to_present(state).is_some() {
			ctx.request_repaint();
		}
	}
	/// Paints the open conversation's rows with the reader's display settings.
	fn conversation_timeline(&mut self, ui: &mut egui::Ui, state: &mut State) {
		let Some(channel) = state.selected else {
			return;
		};
		// Rows keep their widgets wherever the split puts this conversation.
		let id = egui::Id::unique(("conversation-timeline", state.generation, channel));
		ui.scope_builder(egui::UiBuilder::new().scope_id(id), |ui| {
			design::paint_chat_background(ui, ui.available_rect_before_wrap());
			self.timeline.can_speak = self.speech_available;
			self.timeline.hide_media_links = self.reading_preferences.hide_media_links;
			self.timeline.hide_blocked_messages = self.hide_blocked_messages;
			self.timeline.hide_ignored_messages = self.hide_ignored_messages;
			self.timeline.hide_server_tags =
				self.hide_chat_server_tags || self.cosmetics.hide_clan_tags;
			self.timeline.spoiler_media_style = self.spoiler_media_style;
			self.timeline.compact_messages = self.reading_preferences.compact_messages;
			self.timeline.username_display = self.username_display;
			self.timeline.show_device_indicator = self.show_device_indicator;
			self.timeline.double_click_reaction = self
				.reading_preferences
				.double_click_reaction_enabled
				.then_some(self.reading_preferences.double_click_emoji());
			self.timeline.instant_scrolling =
				!self.reading_preferences.smooth_scrolling || motion::reduced(ui.ctx());
			self.timeline.extension_actions = self.extensions.message_actions();
			let alternatives = self.extensions.alternatives();
			if !std::sync::Arc::ptr_eq(&self.timeline.alternatives, &alternatives)
				&& crate::select::has_selection(ui.ctx())
			{
				let changed: Vec<_> = self
					.timeline
					.alternatives
					.keys()
					.chain(alternatives.keys())
					.copied()
					.filter(|id| self.timeline.alternatives.get(id) != alternatives.get(id))
					.map(|id| id.0)
					.collect();
				crate::select::forget_items(ui.ctx(), &changed, false);
			}
			self.timeline.alternatives = alternatives;
			self.timeline.observe_shown = self.extensions.observes_shown_messages();
			self.timeline.quick_reactions = Some(self.reaction_picker.quick_reactions(state));
			let normal_style = (self.text_sizes.chat != 100).then(|| ui.style().clone());
			if normal_style.is_some() {
				let mut body = egui::TextStyle::Body.resolve(ui.style());
				body.size *= f32::from(self.text_sizes.chat) / 100.0;
				ui.style_mut()
					.text_styles
					.insert(egui::TextStyle::Body, body);
			}
			self.timeline.show_with_scroll(
				ui,
				state,
				&mut self.editing,
				&mut self.deleting,
				(&mut self.avatars, &mut self.profile),
				self.pending_upload.as_ref(),
				&mut self.scroll,
			);
			if let Some(style) = normal_style {
				ui.set_style(style);
			}
		});
	}
	/// A text conversation's composer, notices and timeline below whatever header the caller
	/// drew, with the requests they raise. The usual layout and a plugin's chat window share it.
	/// `message_fill` is the caller's reserved backdrop shape and its top edge.
	fn conversation(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		channel: Id,
		commands: &mut Vec<Command>,
		message_fill: Option<(egui::layers::ShapeIdx, f32)>,
	) {
		let ctx = ui.ctx().clone();
		let colors = design::palette(ui);
		let background = design::window_palette(ui);
		let message_surface =
			design::section_surface(ui, background.chat, design::ImageSection::MessageList);
		let dock = composer_dock::Dock::show(ui, |ui| {
			egui::Panel::bottom("composer")
				.show_separator_line(false)
				.frame(
					egui::Frame::new()
						// The central panel already paints the chat surface; a second
						// coat would band a darker strip under a see-through timeline.
						.fill(if design::has_section_background(ui) {
							design::section_surface(
								ui,
								background.chat,
								design::ImageSection::Composer,
							)
						} else {
							egui::Color32::TRANSPARENT
						})
						// The insets match the account card's, so the input and the account pill
						// sit on one line across the window.
						.inner_margin(composer_dock::MARGIN),
				)
				.show(ui, |ui| {
					if message_requests::waiting(state, channel) {
						self.message_request_bar(ui, state, channel);
					}
					self.composer(ui, state, channel, &ctx, commands);
				})
				.response
				.rect
		});
		if let Some((shape, top)) = message_fill {
			let remaining = ui.available_rect_before_wrap();
			ui.painter().set(
				shape,
				egui::Shape::rect_filled(
					egui::Rect::from_min_max(
						egui::pos2(remaining.left(), top),
						remaining.right_bottom(),
					),
					0.0,
					message_surface,
				),
			);
		}
		let notices: Vec<String> = [
			match state.freshness {
				Freshness::Fresh | Freshness::Loading => None,
				Freshness::Stale => Some(crate::i18n::translate(
					"status-cached-history-awaiting-sync",
				)),
				Freshness::Unavailable => {
					Some(crate::i18n::translate("status-conversation-unavailable"))
				}
			},
			state
				.read_state
				.status(channel)
				.map(crate::i18n::translate_if_key),
			(state.archived_thread.is_some() && state.archived_thread == state.selected)
				.then(|| crate::i18n::translate("status-opened-from-archive")),
		]
		.into_iter()
		.flatten()
		.collect();
		if !notices.is_empty() {
			egui::Frame::new()
				.inner_margin(egui::Margin::symmetric(16, 4))
				.show(ui, |ui| {
					ui.label(
						RichText::new(notices.join(" · "))
							.size(11.0)
							.color(colors.muted),
					);
				});
		}
		egui::Frame::new()
			.inner_margin(egui::Margin {
				left: 0,
				right: 0,
				top: 4,
				bottom: 0,
			})
			.show(ui, |ui| {
				let mut seen = std::collections::BTreeSet::new();
				let author_lookup: Vec<_> = state
					.timeline
					.iter()
					.rev()
					.filter(|message| !message.author.webhook)
					.map(|message| message.author.id)
					.filter(|id| seen.insert(*id))
					.take(client_core::member_search::LIMIT)
					.collect();
				if let Some(command) = state.request_author_members(&author_lookup) {
					commands.push(command);
				}
				self.conversation_shown = state.selected;
				self.conversation_timeline(ui, state);
				if let Some((id, action)) = self.timeline.poll_action.take()
					&& let Some(command) = state.prepare_poll(Some(id), action)
				{
					commands.push(command);
				}
				if let Some(id) = self.timeline.sticker_request.take() {
					if let Some(command) = state.request_sticker(id) {
						commands.push(command);
					}
					if let Some(command) = state.request_sticker_packs() {
						commands.push(command);
					}
				}
				if let Some(sticker) = self.timeline.browse_sticker.take() {
					self.emoji_picker.open_stickers(Some(&sticker));
				}
				if let Some(command) = state.request_author_members(&self.timeline.visible_authors)
				{
					commands.push(command);
				}
				if let Some(id) = self.timeline.alternative_toggle.take() {
					self.extensions.toggle_message_alternative(id);
					ui.ctx().request_repaint();
				}
				if let Some((action, text, target)) = self.timeline.extension_request.take() {
					self.extensions
						.invoke_message(action, text, target, state, ui.ctx());
				}
				if let Some((message, anchor, trigger)) = self.timeline.reaction_picker.take() {
					self.emoji_picker.dismiss(state, commands);
					self.reaction_picker
						.open_reaction(state, message, anchor, trigger);
				}
				self.reaction_picker.hide_nitro_emojis = self.hide_nitro_emojis;
				self.reaction_picker
					.show_reaction(ui, state, &mut self.avatars, commands);
				if let Some((message, emoji, open)) = self.timeline.reaction_users.take()
					&& let Some(command) = state.request_reaction_users(message, emoji, open)
				{
					commands.push(command);
				}
				if let Some(user) =
					crate::reactions::show_users(ui.ctx(), state, &mut self.avatars, commands)
				{
					self.profile.open_full(user);
				}
				if let Some((channel, message)) = self.timeline.quick_delete.take()
					&& let Some(command) = state.prepare_delete(channel, message)
				{
					commands.push(command);
				}
				if let Some(pair) = self.timeline.clear_embeds.take() {
					self.clearing_embeds = Some(pair);
				}
				if let Some((channel, message)) = self.timeline.clear_embeds_direct.take()
					&& let Some(command) = state.prepare_clear_embeds(channel, message)
				{
					commands.push(command);
				}
				if let Some(id) = self.timeline.remove_preserved.take() {
					state.discard_preserved_deleted(id);
				}
				if let Some(nonce) = self.timeline.restore_pending.take() {
					if state
						.pending
						.iter()
						.any(|p| p.nonce == nonce && p.sticker.is_some())
					{
						state.discard_pending_sticker(&nonce);
					} else {
						self.restore_pending(state, channel, &nonce);
					}
				}
				if let Some(nonce) = self.timeline.dismiss_pending.take()
					&& let Some(channel) = state.discard_pending(&nonce)
				{
					// The recovery draft may have been the dismissed caption; save it again.
					self.draft_changes.push(channel);
				}
				self.cancel_upload_requested |= std::mem::take(&mut self.timeline.cancel_upload);
				if let Some(gif) = self.timeline.gif_favorite.take() {
					state.toggle_gif_favorite(&gif);
				}
				match self.timeline.invite_action.take() {
					Some(invites::Action::OpenGuild(guild)) if state.guild(guild).is_some() => {
						self.guild = Some(guild);
						if let Some(command) = state.select_guild(guild) {
							commands.push(command);
						}
					}
					Some(invites::Action::OpenChannel(channel))
						if state.channel(channel).is_some() =>
					{
						if let Some(command) = state.select(channel) {
							commands.push(command);
						}
					}
					Some(invites::Action::JoinVoice(channel))
						if state.channel(channel).is_some() =>
					{
						// The invite's button cannot know every call condition; say why
						// a join did not start instead of ignoring the click.
						if let Err(reason) =
							self.request_call_audio(state, channel, false, None, commands)
						{
							self.toasts.push(design::Level::Error, reason);
						}
					}
					Some(invites::Action::Join(code)) => {
						if state.invite_join.code == code && state.invite_challenge().is_some() {
							self.verification.active = false;
						} else if let Some(command) = state.join_invite(code) {
							commands.push(command);
						}
					}
					_ => {}
				}
				for code in std::mem::take(&mut self.timeline.invite_requests) {
					if let Some(command) = state.request_invite(code) {
						commands.push(command);
					}
				}
				if std::mem::take(&mut self.timeline.edit_started) {
					self.edit_modified = None;
					self.edit_undo_cleared = false;
					self.composer_edit = None;
					self.edit_sent = None;
				}
				if std::mem::take(&mut self.timeline.reply_started) {
					self.focus_switched_composer = true;
					ctx.request_repaint();
				}
				if let Some(target) = self.timeline.reply_target.take() {
					if let Some(command) = state.open_reply_target(target) {
						commands.push(command);
					}
					ctx.request_repaint();
				} else if std::mem::take(&mut self.timeline.unread_jump) {
					if let Some(command) = state.open_unread() {
						commands.push(command);
					}
					ctx.request_repaint();
				} else if std::mem::take(&mut self.timeline.load_newer)
					| (std::mem::take(&mut self.timeline.fill_newer)
								// A scroll up outranks filling; it asks for older messages.
								&& !self.timeline.load_older
								// A history request cancels a loading search; only a scroll may.
								&& !state.search.as_ref().is_some_and(|s| s.loading)
								&& !state.archives.as_ref().is_some_and(|a| a.loading))
				{
					if let Some(command) = state.newer_history() {
						commands.push(command);
					}
					ctx.request_repaint();
				} else if std::mem::take(&mut self.timeline.latest) {
					commands.push(state.history(None));
				} else if std::mem::take(&mut self.timeline.load_older)
					&& let Some(command) = state.older_history()
				{
					commands.push(command);
				}
			});
		dock.finish(ui);
	}
	/// Dialogs, overlays, the profile card, toasts and the requests they raise: everything after
	/// the panes, in the usual and the plugin-interface layout alike. `selected_forum` is
	/// `None` while a plugin interface hides the forum pane: its archives then float, and no
	/// forum visit marks posts read that the user cannot see.
	fn show_overlays(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		ctx: egui::Context,
		mut commands: Vec<Command>,
		settings_open: bool,
		selected_forum: Option<bool>,
	) -> Vec<Command> {
		let forum_pane = selected_forum.is_some();
		let selected_forum = selected_forum == Some(true);
		if state
			.archives
			.as_ref()
			.is_some_and(|view| self.guild != Some(view.guild))
		{
			commands.push(state.clear_archives());
		}
		if let Some((channel, message, pinned)) = self.timeline.pin_request.take()
			&& let Some(command) = state.prepare_pin(channel, message, pinned)
		{
			commands.push(command);
		}
		if let Some(channel) = state.pins_changed.take()
			&& self.search.open
			&& self.search.pins()
			&& state.selected == Some(channel)
			&& let Some(command) = state.request_pins()
		{
			commands.push(command);
		}
		self.external_upload
			.show(&ctx, state, &mut self.draft_changes);
		self.search
			.overlays(&ctx, state, &mut self.avatars, &mut commands);
		if state.invite_challenge().is_none() {
			self.join_server
				.show(&ctx, state, &mut self.avatars, &mut commands);
		}
		if let Some(anchor) = self.pins_anchor {
			let dm = state
				.channels
				.iter()
				.any(|c| Some(c.id) == state.selected && c.guild.is_none());
			self.search.pins_popout(
				ui,
				state,
				anchor,
				dm,
				&mut commands,
				&mut self.avatars,
				search::MediaUi {
					download: &mut self.timeline.download,
					audio: &mut self.timeline.audio,
					video: &mut self.timeline.video,
				},
				&mut self.profile,
			);
			if !(self.search.open && self.search.pins()) {
				self.pins_anchor = None;
			}
		}
		if let Some(link) = self.search.opening.take() {
			self.timeline.opening = Some(link);
		}
		if let Some((action, text, target)) = self.search.extension_request.take() {
			self.extensions
				.invoke_message(action, text, target, state, &ctx);
		}
		if let Some(channel) = self.search.channel_reference.take() {
			self.timeline.channel_reference = Some(channel);
		}
		if let Some(channel) = self.search.channel_reference_load.take() {
			self.timeline.channel_reference_load = Some(channel);
		}
		// A forum pane lists its own archived posts inline instead of the floating window.
		if !(selected_forum
			&& state
				.archives
				.as_ref()
				.is_some_and(|view| Some(view.parent) == state.selected))
		{
			self.archives
				.show(&ctx, state, &mut commands, &mut self.avatars);
		}
		self.active_threads
			.show(&ctx, state, &mut commands, &mut self.avatars);
		if let Some(parent) = self.timeline.threads_request.take() {
			self.archive_parent = Some(parent);
		}
		if let Some((channel, message)) = self.timeline.thread_request.take() {
			state.clear_channel_action_result(channel);
			// Discord seeds the name from the starter's first line; the user can still edit it.
			let name = state
				.timeline
				.get(message)
				.map(|m| thread_create::suggested_name(&crate::i18n::message_text(m)))
				.unwrap_or_default();
			self.thread_create.open(channel, Some(message), name);
		}
		// A thread shows the message it hangs off; read it lazily like other per-channel data.
		if let Some(command) = state.request_thread_starter() {
			commands.push(command);
		}
		// A visible thread card reads its latest message once; the state bounds the request.
		if let Some(message) = self.timeline.thread_preview_request.take()
			&& let Some(command) = state.request_thread_preview(message)
		{
			commands.push(command);
		}
		if let Some(channel) = self.archives.create_requested.take() {
			// The editor replaces the Threads dialog instead of stacking on it.
			commands.push(state.clear_archives());
			state.clear_channel_action_result(channel);
			self.thread_create.open(channel, None, String::new());
		}
		self.thread_create.show(&ctx, state, &mut commands);
		self.new_message
			.show(&ctx, state, &mut self.avatars, &mut commands);
		self.attachment_viewer(&ctx, state);
		self.screen.show(&ctx, state);
		if let Some(id) = self.timeline.channel_reference_load.take()
			&& state.channel(id).is_none()
			&& state.channel_reference_name(id).is_none()
			&& let Some(guild) = state
				.selected
				.and_then(|selected| state.channel(selected))
				.and_then(|source| source.guild)
			&& let Some(command) = state.request_channel_reference(guild, id)
		{
			commands.push(command);
		}
		if let Some(id) = self.timeline.channel_reference.take() {
			state.clear_channel_action_result(id);
			self.timeline.pending_channel_reference = Some(id);
		}
		if let Some(id) = self.timeline.pending_channel_reference {
			if let Some(target) = state
				.channel(id)
				.filter(|c| c.guild.is_some() && (c.supports_text() || matches!(c.kind, 15 | 16)))
			{
				self.timeline.pending_channel_reference = None;
				self.guild = target.guild;
				if let Some(command) = state.select(id) {
					commands.push(command);
				}
			} else if state.channel_action_status(id).is_some() {
				self.timeline.pending_channel_reference = None;
			} else if let Some(guild) = state
				.selected
				.and_then(|selected| state.channel(selected))
				.and_then(|source| source.guild)
			{
				if let Some(command) = state.request_channel_reference(guild, id) {
					commands.push(command);
				}
			} else {
				self.timeline.pending_channel_reference = None;
			}
		}
		if let Some((channel, message)) = self.timeline.leave_read.take()
			&& let Some(command) = state.prepare_mark_left_channel_read(channel, message)
		{
			commands.push(command);
		}
		// Deferred acknowledgements go out in order as the single read slot frees, each up to
		// the message captured when it was asked for. Entries that can no longer be sent
		// (read since, channel gone or offline) are dropped. Leaving a channel above has first
		// call on the slot, because its request is one-shot.
		for (channel, message) in std::mem::take(&mut self.timeline.mark_channel_reads) {
			if Some(channel) == state.selected {
				self.timeline.mark_read = None;
			}
			if let Some(command) = state.prepare_mark_left_channel_read(channel, message) {
				commands.push(command);
			} else if state.auth == client_core::auth::AuthState::Authenticated
				&& state.gateway_connected
				&& state
					.read_marker(channel)
					.is_some_and(|read| read.is_none_or(|read| message > read))
				&& state
					.channel(channel)
					.and_then(|c| c.last_message)
					.is_some_and(|latest| message <= latest)
			{
				self.timeline.mark_channel_reads.push((channel, message));
			}
		}
		if forum_pane
			&& !settings_open
			&& let Some(command) = state.prepare_forum_visit_read()
		{
			commands.push(command);
		}
		if let Some(message) = self.timeline.mark_unread.take() {
			self.timeline.mark_read = None;
			if !settings_open && let Some(command) = state.prepare_mark_unread(message) {
				self.timeline.browse_away();
				self.timeline.reset_unread_divider();
				commands.push(command);
			}
		} else if let Some(message) = self.timeline.mark_read.take() {
			if !settings_open
				&& state.search_target.is_none()
				&& let Some(command) = state.prepare_mark_read(message)
			{
				commands.push(command);
			} else if self.timeline.auto_read_attempt == Some(message) {
				// A suppressed action never reached the worker; allow it after the overlay closes.
				self.timeline.auto_read_attempt = None;
			}
		}

		if let Some(message) = self.timeline.forward_request.take() {
			self.forwarding.open(state, message);
		}
		self.forwarding
			.show(&ctx, state, &mut self.avatars, &mut commands);

		if let Some((message, custom_id, values)) = self.timeline.component_action.take()
			&& let Some(command) = state.prepare_component(message, &custom_id, values)
		{
			commands.push(command);
		}
		if let Some(channel) = state.selected {
			if state.interactions.modal.is_none()
				&& self.timeline.components.remote_search
				&& !self.timeline.components.search.text.is_empty()
			{
				self.timeline
					.components
					.search
					.sync(&ctx, state, channel, 0, &mut commands);
			}
			if self.interaction_components.remote_search
				&& !self.interaction_components.search.text.is_empty()
			{
				self.interaction_components
					.search
					.sync(&ctx, state, channel, 0, &mut commands);
			}
		}
		self.interaction_components.dialogs(
			&ctx,
			state,
			&mut commands,
			&mut self.avatars,
			&mut self.timeline.opening,
		);
		self.interaction_file_request = self.interaction_components.file_request.take();
		if let Some(post) = self.timeline.post_details_request.take() {
			self.channel_menu.load_post(post);
		}
		if let Some(text) = self.timeline.speak.take() {
			self.speech_requested = Some(text);
		}
		if let Some((post, follow)) = self.timeline.follow_request.take() {
			self.channel_menu.follow_post(post, follow);
		}
		if let Some(id) = self.timeline.dismiss_ephemeral.take() {
			state.dismiss_ephemeral(id);
			self.timeline.components.forget_message(id);
		}
		if let Some(text) = self.timeline.quick_reaction_used.take() {
			self.reaction_picker.record(state, text, true);
		}
		if let Some((message, emoji)) = self.timeline.reaction.take() {
			if let Some(emoji) = emoji {
				if let Some(command) = state.prepare_reaction(message, emoji) {
					commands.push(command);
				}
			} else {
				state.refresh_reactions(message);
			}
		}
		self.group_menu
			.show(&ctx, state, &mut self.avatars, &mut commands);
		for intent in self
			.channel_menu
			.shortcut_requested
			.take()
			.into_iter()
			.chain(self.group_menu.pin_requested.take())
		{
			self.apply_shortcut(state, intent);
		}
		if self.menu_role_change && !state.server_admin.pending {
			self.menu_role_change = false;
			if let Some(error) = state.server_admin.error {
				self.toasts
					.push(design::Level::Error, crate::i18n::translate_if_key(error));
			}
			// Settings own the admin state while open; otherwise drop the reload fence.
			if !self.server_settings.is_open() {
				state.close_server_admin();
			}
		}
		if let Some((channel, request)) = self.menu_group_removal
			&& let Some(success) = state.group_action_completed(channel, request)
		{
			self.menu_group_removal = None;
			if !success && let Some(status) = state.group_action_status(channel) {
				self.toasts.push(design::Level::Error, status);
			}
		}
		if let Some(channel) = self.timeline.context_catalog_request.take()
			&& let Some(command) = state.request_application_commands(channel, true)
		{
			commands.push(command);
		}
		if let Some(request) = self.timeline.context_request.take() {
			self.slash_commands.context_request = Some(request);
			if let Some((channel, command_id, target_id)) =
				self.slash_commands.context_request.take()
			{
				match state.prepare_context_command_in(channel, command_id, target_id) {
					Ok(command) => commands.push(command),
					Err(error) => {
						state.interactions.error = Some(error);
						state.status = error;
					}
				}
			}
		}
		if let Some(action) = self.user_action.take().or(self.timeline.user_action.take()) {
			let role_change = matches!(action, user_menu::Action::SetRole { .. });
			let command = match action {
				user_menu::Action::Message(user) => {
					self.open_user_direct(state, user, user_direct::Intent::Message, &mut commands);
					None
				}
				user_menu::Action::StartCall(user) => {
					self.open_user_direct(state, user, user_direct::Intent::Call, &mut commands);
					None
				}
				user_menu::Action::Note(user) => {
					self.profile.hide();
					self.contact_editor.open(user, false, state)
				}
				user_menu::Action::Nickname(user) => {
					self.profile.hide();
					self.contact_editor.open(user, true, state)
				}
				user_menu::Action::RemoveFriend(user) => {
					self.friend_removal = Some((state.generation, user));
					None
				}
				user_menu::Action::ChangeNickname { guild, user } => {
					self.profile.hide();
					self.member_nickname.open(guild, user, state);
					None
				}
				user_menu::Action::Moderate { guild, user, kind } => {
					self.profile.hide();
					self.moderation.open(guild, user, kind, state);
					None
				}
				user_menu::Action::Shortcut(intent) => {
					self.apply_shortcut(state, intent);
					None
				}
				user_menu::Action::InviteToServer { guild, user } => {
					self.profile.hide();
					self.server_menu.invite_friend(state, guild, &user);
					None
				}
				user_menu::Action::Mention(user) => {
					if user.id != Id(0) {
						self.pending_mention = Some(user.id);
						ctx.request_repaint();
					}
					None
				}
				action => user_menu::prepare(action, state),
			};
			if let Some(command) = command {
				self.menu_role_change |= role_change;
				if let Command::GroupAction {
					action: client_core::group_actions::Action::RemoveRecipient { channel, .. },
					request,
				} = &command
				{
					self.menu_group_removal = Some((*channel, *request));
				}
				commands.push(command);
			}
		}
		self.contact_editor.show(&ctx, state, &mut commands);
		let holds_admin = self.server_settings.is_open()
			|| matches!(
				self.server_page(state),
				Some((_, client_core::server_guide::Page::Members))
			);
		self.moderation
			.show(&ctx, state, &mut commands, holds_admin);
		self.member_nickname
			.show(&ctx, state, &mut commands, holds_admin);
		self.drain_profile(state, &mut commands);
		// While the card's DM waits on a captcha, step aside for the dialog but keep its draft.
		let direct_verifying = self.user_direct.is_some()
			&& matches!(
				state.verification(),
				Some((client_core::captcha::Verification::Direct { .. }, _))
			);
		if let Some(user) = self.profile.open_user().cloned()
			&& !direct_verifying
		{
			let profile_guild = self.profile_guild(state);
			self.sync_profile(state, &mut commands, &user, profile_guild);
			if let Some(command) = profile_note(state, &mut self.profile, &user) {
				commands.push(command);
			}
			self.profile
				.own_status
				.clone_from(&self.own_presence.custom_status);
			let anchor = self.profile.anchor_or_place(&ctx, user.id);
			self.profile.ingest_opener_rect(&ctx);
			self.profile.calls_blocked = self.calls_unavailable(state);
			// The viewer and server tag popout open over the card and closing them returns here.
			self.profile.viewer_open =
				self.profile_image.is_some() || self.profile.guild_tag_open();
			let action = profiles::show_with_session(
				ui,
				&user,
				state.profile.as_ref(),
				state,
				&mut self.avatars,
				&mut self.profile_link,
				&mut self.profile_formatted,
				self.reading_preferences.confirm_external_links,
				anchor,
				&mut self.profile,
			);
			if let Some(action) = action {
				self.profile_action(&ctx, state, &mut commands, &user, profile_guild, action);
			}
			if self.drain_profile(state, &mut commands)
				&& let Some(user) = self.profile.open_user().cloned()
			{
				self.sync_profile(state, &mut commands, &user, profile_guild);
			}
		} else {
			self.profile_link = None;
		}

		if let Some(tag) = self.profile.guild_tag_target().cloned() {
			if state.guild_tag.as_ref().is_none_or(|view| view.tag != tag)
				&& let Some(command) = state.request_guild_tag(tag.clone())
			{
				commands.push(command);
			}
			if let Some(action) = profiles::show_guild_tag(
				ui,
				state,
				&mut self.avatars,
				&mut self.profile,
				self.profile_image.is_some(),
			) {
				match action {
					profiles::GuildTagAction::Close => {
						self.profile.close_guild_tag();
						state.clear_guild_tag();
					}
					profiles::GuildTagAction::Retry => {
						state.guild_tag_cache.clear();
						if let Some(command) = state.request_guild_tag(tag) {
							commands.push(command);
						}
					}
					profiles::GuildTagAction::OpenServer(guild) => {
						self.profile.close_guild_tag();
						state.clear_guild_tag();
						self.profile.close();
						if state.guild(guild).is_some() && self.server_settings.navigate_away(state)
						{
							self.guild = Some(guild);
							if let Some(command) = state.select_guild(guild) {
								commands.push(command);
							}
						}
					}
				}
			}
		} else if state.guild_tag.is_some() {
			state.clear_guild_tag();
		}

		if let Some(image) = &self.profile_image
			&& (image.generation != state.generation
				|| attachments::viewer(
					ui,
					std::slice::from_ref(&image.attachment),
					image.attachment.id,
					image.floor,
					&mut self.avatars,
					&mut self.timeline.download,
					&mut self.timeline.opening,
					state.demo,
				)
				.is_none())
		{
			self.profile_image = None;
		}

		self.reconcile_edit(state);
		if self.deleting.is_some_and(|(channel, message)| {
			state.selected != Some(channel) || state.timeline.get(message).is_none()
		}) {
			self.deleting = None;
		}
		if let Some((channel, message)) = self.deleting {
			let allowed = state.can_delete(channel, message);
			let conversation = state
				.channel(channel)
				.map_or("this conversation", |c| c.name.as_str());
			let mut confirm = dialog::Confirm::new(
				"delete-message",
				"Delete message?",
				format!(
					"This permanently removes the selected message from {conversation} for everyone."
				),
			)
			.danger()
			.confirm_label("Delete")
			.cancel_label("Keep Message")
			.enabled(allowed);
			if !allowed {
				confirm = confirm.note(
					dialog::Level::Warning,
					"Deleting this message is unavailable.",
				);
			}
			match confirm.show(&ctx) {
				Some(dialog::Choice::Confirmed) => {
					if let Some(command) = state.prepare_delete(channel, message) {
						commands.push(command);
						// An emptied edit has nothing left to keep once its message goes.
						if self.editing.as_ref().is_some_and(|(c, id, text)| {
							*c == channel && *id == message && text.trim().is_empty()
						}) {
							self.editing = None;
							self.edit_sent = None;
						}
					}
					self.deleting = None;
				}
				Some(dialog::Choice::Cancelled) => self.deleting = None,
				None => {}
			}
		}
		if self.clearing_embeds.is_some_and(|(channel, message)| {
			state.selected != Some(channel) || state.timeline.get(message).is_none()
		}) {
			self.clearing_embeds = None;
		}
		if let Some((channel, message)) = self.clearing_embeds {
			let allowed = state.can_clear_embeds(channel, message);
			let confirm = dialog::Confirm::new(
				"remove-all-embeds",
				"timeline-message-actions-remove-embeds-title",
				"timeline-message-actions-remove-embeds-body",
			)
			.danger()
			.confirm_label("timeline-message-actions-remove-all-embeds")
			.enabled(allowed);
			let confirm = if allowed {
				confirm.note(
					dialog::Level::Info,
					"timeline-message-actions-remove-embeds-shift-note",
				)
			} else {
				confirm.note(
					dialog::Level::Warning,
					"timeline-message-actions-remove-embeds-unavailable",
				)
			};
			match confirm.show(&ctx) {
				Some(dialog::Choice::Confirmed) => {
					if let Some(command) = state.prepare_clear_embeds(channel, message) {
						commands.push(command);
					}
					self.clearing_embeds = None;
				}
				Some(dialog::Choice::Cancelled) => self.clearing_embeds = None,
				None => {}
			}
		}
		select::show_menu(&ctx);
		self.show_call_switch(&ctx, state, &mut commands);
		self.apply_ring_request(state, &mut commands);
		if let Some((guild, channel, user, change)) = self.voice_moderation.take()
			&& let Some(command) = state.request_server_admin(
				guild,
				model::server_admin::Action::Voice {
					user,
					channel,
					change,
				},
			) {
			commands.push(command);
		}
		if let Some((guild, channel, user, suppress)) = self.stage_ui.moderation.take()
			&& let Some(command) = state.moderate_stage_speaker(guild, channel, user, suppress)
		{
			commands.push(command);
		}
		self.verification.show(&ctx, state);
		// Discord's notice for a rate-limited send; the messages stay queued and go out on their own.
		if state.send_throttled {
			let result = dialog::Dialog::new(
				"send-throttled",
				crate::i18n::translate("send-throttled-title"),
			)
			.subtitle(crate::i18n::translate("send-throttled-body"))
			.width(400.0)
			.show(&ctx, |d| {
				let mut close = false;
				d.footer(|ui| {
					close = dialog::action(ui, "send-throttled-dismiss", dialog::Action::Primary)
						.clicked();
				});
				close
			});
			if result.inner || result.close {
				state.dismiss_send_throttle();
			}
		}
		if self.setup_pending {
			self.show_setup(&ctx);
		} else {
			self.show_steady_refresh_prompt(&ctx);
		}
		self.scroll.clear_if_unbound(&ctx);
		self.scroll.paint(&ctx);
		for (level, text) in self.extensions.take_notices() {
			self.toasts.push(level, text);
		}
		// Clear the title bar and channel header so a notice never sits on the chrome.
		self.toasts
			.show(&ctx, if self.shows_title_bar() { 96.0 } else { 60.0 });
		self.preload.person(self.profile.take_hovered());
		let profile_guild = self.profile_guild(state);
		self.preload.finish(
			&ctx,
			state,
			self.preload_on_hover,
			profile_guild,
			&mut commands,
		);
		self.escape_to_present(&ctx, state, settings_open);
		if !commands.is_empty() {
			ctx.request_repaint();
		}
		if let Some(gif) = self.timeline.download.gif_favorite_request.take() {
			state.toggle_gif_favorite(&gif);
		}
		commands
	}
}

/// The private note's one read per profile card; it never locks the card's message actions.
fn profile_note(
	state: &mut State,
	session: &mut profiles::ProfileSession,
	user: &model::User,
) -> Option<Command> {
	(!user.webhook
		&& state.user.as_ref().is_some_and(|own| own.id != user.id)
		&& state.user_note(user.id).is_none()
		&& (state.demo
			|| (state.gateway_connected
				&& state.auth == client_core::auth::AuthState::Authenticated))
		&& session.note_wanted(state.generation, user.id))
	.then(|| state.load_user_note(user.id))
	.flatten()
}

#[cfg(test)]
mod composer_tests {
	use super::*;
	use client_core::MAX_CONTENT;

	fn composer_frame(
		language: crate::i18n::Language,
		draft: &str,
	) -> (egui::Rect, egui::Rect, egui::Rect) {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let prev = crate::i18n::current();
		crate::i18n::set_current(language);
		let mut state = edit_state();
		let channel = state.selected.unwrap();
		state.drafts.insert(channel, draft.into());
		let mut view = MessagingUi::default();
		ctx.enable_accesskit();
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 220.0),
				)),
				..Default::default()
			},
			|ui| {
				view.composer(ui, &mut state, channel, &ctx, &mut Vec::new());
			},
		);
		output.drop_without_applying_deltas();
		let mut input_rect = egui::Rect::NOTHING;
		let mut attach_rect = egui::Rect::NOTHING;
		let mut send_rect = egui::Rect::NOTHING;
		// rerender to get stable layout
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 220.0),
				)),
				..Default::default()
			},
			|ui| {
				view.composer(ui, &mut state, channel, &ctx, &mut Vec::new());
			},
		);
		if let Some(update) = output.platform_output.accesskit_update.as_ref() {
			for (_id, node) in &update.nodes {
				if let Some(bounds) = node.bounds() {
					let rect = egui::Rect::from_min_max(
						egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
						egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
					);
					let label = node.label().unwrap_or_default();
					let attach =
						crate::i18n::Language::English.text("lib-ime-updates-text-attach-files");
					let attach_ar =
						crate::i18n::Language::Arabic.text("lib-ime-updates-text-attach-files");
					let send_en =
						crate::i18n::Language::English.text("lib-ime-updates-text-send-message");
					let send_ar =
						crate::i18n::Language::Arabic.text("lib-ime-updates-text-send-message");
					if label == attach || label == attach_ar {
						attach_rect = rect;
					} else if label == send_en || label == send_ar {
						send_rect = rect;
					} else if node.role() == egui::accesskit::Role::MultilineTextInput {
						input_rect = rect;
					}
				}
			}
		}
		output.drop_without_applying_deltas();
		crate::i18n::set_current(prev);
		(input_rect, attach_rect, send_rect)
	}

	#[test]
	fn composer_is_compact_and_mirrors_controls_in_rtl() {
		let (ltr_input, ltr_attach, ltr_send) = composer_frame(crate::i18n::Language::English, "");
		let (rtl_input, rtl_attach, rtl_send) = composer_frame(crate::i18n::Language::Arabic, "");
		assert!(ltr_input.height() > 0.0 && rtl_input.height() > 0.0);
		assert!(
			ltr_input.height() < 80.0,
			"empty composer grew too tall: {}",
			ltr_input.height()
		);
		assert!(
			(ltr_input.height() - rtl_input.height()).abs() < 2.0,
			"RTL/LTR composer height drift: {} vs {}",
			ltr_input.height(),
			rtl_input.height()
		);
		assert!(
			rtl_attach.center().x > rtl_input.center().x,
			"attach should be on logical right in RTL"
		);
		assert!(
			rtl_send.center().x < rtl_input.center().x,
			"send should be on logical left in RTL"
		);
		assert!(ltr_attach.center().x < ltr_input.center().x);
		assert!(ltr_send.center().x > ltr_input.center().x);
	}

	#[test]
	fn idle_ime_events_do_not_count_as_composition() {
		let idle = [
			egui::Event::Ime(egui::ImeEvent::Preedit {
				text: String::new(),
				active_range_chars: None,
			}),
			egui::Event::Ime(egui::ImeEvent::Preedit {
				text: String::new(),
				active_range_chars: Some(0..0),
			}),
			egui::Event::Ime(egui::ImeEvent::Commit(String::new())),
		];
		assert!(idle.iter().all(|event| !ime_updates_text(event)));
		let real = [
			egui::Event::Ime(egui::ImeEvent::Preedit {
				text: "Ž".into(),
				active_range_chars: None,
			}),
			egui::Event::Ime(egui::ImeEvent::Commit("Ž".into())),
			egui::Event::Ime(egui::ImeEvent::DeleteSurrounding {
				before_chars: 1,
				after_chars: 0,
			}),
		];
		assert!(real.iter().all(ime_updates_text));
	}

	#[test]
	fn clearing_an_account_preserves_device_level_preferences() {
		let mut ui = MessagingUi {
			diagnostics_log: diagnostics::Level::Info,
			diagnostics_log_path: Some("local-log".into()),
			hide_blocked_messages: true,
			hide_ignored_messages: true,
			..Default::default()
		};
		ui.clear();
		assert_eq!(ui.diagnostics_log, diagnostics::Level::Info);
		assert_eq!(ui.diagnostics_log_path.as_deref(), Some("local-log"));
		// Account filters are device preferences; clearing one account must not turn them off.
		assert!(ui.hide_blocked_messages && ui.hide_ignored_messages);
		assert!(!ui.open_log_folder_requested);
	}

	#[test]
	fn composer_context_menu_saves_cuts_and_gates_clipboard_requests() {
		let ctx = egui::Context::default();
		let mut state = edit_state();
		let mut view = MessagingUi::default();
		let paste_commanded = std::cell::Cell::new(false);
		let frame = |view: &mut MessagingUi, state: &mut State, events| {
			paste_commanded.set(false);
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(1000.0, 700.0),
					)),
					events,
					focused: true,
					..Default::default()
				},
				|ui| {
					view.show(ui, state);
				},
			);
			let mut labels = Vec::new();
			fn walk(shape: &egui::Shape, labels: &mut Vec<(String, egui::Rect)>) {
				match shape {
					egui::Shape::Text(text) => labels.push((
						text.galley.job.text.clone(),
						text.galley.rect.translate(text.pos.to_vec2()),
					)),
					egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, labels)),
					_ => {}
				}
			}
			output
				.shapes
				.iter()
				.for_each(|shape| walk(&shape.shape, &mut labels));
			paste_commanded.set(output.viewport_output.values().any(|viewport| {
				viewport
					.commands
					.iter()
					.any(|command| matches!(command, egui::ViewportCommand::RequestPaste))
			}));
			output.drop_without_applying_deltas();
			labels
		};
		let click = |pos, button| {
			let mut events = vec![egui::Event::PointerMoved(pos)];
			for pressed in [true, false] {
				events.push(egui::Event::PointerButton {
					pos,
					button,
					pressed,
					modifiers: Default::default(),
				});
			}
			events
		};
		for _ in 0..3 {
			frame(&mut view, &mut state, vec![]);
		}
		let channel = state.selected.unwrap();
		state.drafts.insert(channel, "draft".into());
		let composer = ctx
			.memory(|memory| memory.focused())
			.expect("composer focused");
		let rect = ctx.read_response(composer).unwrap().rect;
		let key = |key| {
			[true, false]
				.map(|pressed| egui::Event::Key {
					key,
					physical_key: None,
					pressed,
					repeat: false,
					modifiers: Default::default(),
				})
				.to_vec()
		};
		let shift_f10 = || {
			[true, false]
				.map(|pressed| egui::Event::Key {
					key: egui::Key::F10,
					physical_key: None,
					pressed,
					repeat: false,
					modifiers: egui::Modifiers::SHIFT,
				})
				.to_vec()
		};
		let repeated_menu = || {
			vec![egui::Event::Key {
				key: egui::Key::Menu,
				physical_key: None,
				pressed: true,
				repeat: true,
				modifiers: Default::default(),
			}]
		};
		// egui derives repeat from held keys, overriding the raw event flag, so seed Menu as held.
		ctx.input_mut(|input| input.keys_down.insert(egui::Key::Menu));
		// A held Menu key repeats; repeats alone do not open the menu.
		frame(&mut view, &mut state, repeated_menu());
		let labels = frame(&mut view, &mut state, vec![]);
		assert!(
			!labels.iter().any(|(text, _)| text == "Paste"),
			"{labels:?}"
		);
		assert_eq!(ctx.memory(|memory| memory.focused()), Some(composer));
		// Release Menu so the next press can open the menu.
		frame(
			&mut view,
			&mut state,
			vec![egui::Event::Key {
				key: egui::Key::Menu,
				physical_key: None,
				pressed: false,
				repeat: false,
				modifiers: Default::default(),
			}],
		);
		// The Menu key opens the same menu with a row focused; Escape hands focus back.
		frame(&mut view, &mut state, key(egui::Key::Menu));
		let labels = frame(&mut view, &mut state, vec![]);
		assert!(labels.iter().any(|(text, _)| text == "Paste"), "{labels:?}");
		assert_ne!(ctx.memory(|memory| memory.focused()), Some(composer));
		frame(&mut view, &mut state, key(egui::Key::Escape));
		let labels = frame(&mut view, &mut state, vec![]);
		assert!(
			!labels.iter().any(|(text, _)| text == "Paste"),
			"{labels:?}"
		);
		assert_eq!(ctx.memory(|memory| memory.focused()), Some(composer));
		// Shift+F10 opens the same menu where there is no Menu key.
		frame(&mut view, &mut state, shift_f10());
		let labels = frame(&mut view, &mut state, vec![]);
		assert!(labels.iter().any(|(text, _)| text == "Paste"), "{labels:?}");
		assert_ne!(ctx.memory(|memory| memory.focused()), Some(composer));
		frame(&mut view, &mut state, key(egui::Key::Escape));
		let labels = frame(&mut view, &mut state, vec![]);
		assert!(
			!labels.iter().any(|(text, _)| text == "Paste"),
			"{labels:?}"
		);
		assert_eq!(ctx.memory(|memory| memory.focused()), Some(composer));
		// Menu and Enter in one frame open the menu; the opener frame must not send.
		frame(
			&mut view,
			&mut state,
			[key(egui::Key::Menu), key(egui::Key::Enter)].concat(),
		);
		let labels = frame(&mut view, &mut state, vec![]);
		assert!(labels.iter().any(|(text, _)| text == "Paste"), "{labels:?}");
		assert_eq!(
			state.drafts.get(&channel).map(String::as_str),
			Some("draft")
		);
		frame(&mut view, &mut state, key(egui::Key::Escape));
		let labels = frame(&mut view, &mut state, vec![]);
		assert!(
			!labels.iter().any(|(text, _)| text == "Paste"),
			"{labels:?}"
		);
		assert_eq!(ctx.memory(|memory| memory.focused()), Some(composer));
		// Rebinding SendMessage does not change opener-frame ownership: with
		// Ctrl+Enter, plain Enter must not reach the editor as a newline; with
		// Shift+F10 as the send chord, the opener opens the menu instead of sending.
		view.keybinds.send_message = model::KeyChord::new("Enter", model::keybinds::CTRL);
		frame(
			&mut view,
			&mut state,
			[key(egui::Key::Menu), key(egui::Key::Enter)].concat(),
		);
		let labels = frame(&mut view, &mut state, vec![]);
		assert!(labels.iter().any(|(text, _)| text == "Paste"), "{labels:?}");
		assert_eq!(
			state.drafts.get(&channel).map(String::as_str),
			Some("draft")
		);
		frame(&mut view, &mut state, key(egui::Key::Escape));
		let labels = frame(&mut view, &mut state, vec![]);
		assert!(
			!labels.iter().any(|(text, _)| text == "Paste"),
			"{labels:?}"
		);
		assert_eq!(ctx.memory(|memory| memory.focused()), Some(composer));
		view.keybinds.send_message = model::KeyChord::new("F10", model::keybinds::SHIFT);
		frame(&mut view, &mut state, shift_f10());
		let labels = frame(&mut view, &mut state, vec![]);
		assert!(labels.iter().any(|(text, _)| text == "Paste"), "{labels:?}");
		assert_eq!(
			state.drafts.get(&channel).map(String::as_str),
			Some("draft")
		);
		frame(&mut view, &mut state, key(egui::Key::Escape));
		let labels = frame(&mut view, &mut state, vec![]);
		assert!(
			!labels.iter().any(|(text, _)| text == "Paste"),
			"{labels:?}"
		);
		assert_eq!(ctx.memory(|memory| memory.focused()), Some(composer));
		view.keybinds.send_message = model::KeyChord::new("Enter", 0);
		// While the menu is open, or opening in the same frame, Escape closes it and keeps
		// the reply; only a later Escape cancels the reply.
		state.reply = Some(client_core::Reply::to(Id(20)));
		frame(&mut view, &mut state, vec![]);
		let replying = ctx.read_response(composer).unwrap().rect;
		// egui hit-tests a click against the pointer's previous position, so move it first.
		frame(
			&mut view,
			&mut state,
			vec![egui::Event::PointerMoved(replying.center())],
		);
		frame(
			&mut view,
			&mut state,
			click(replying.center(), egui::PointerButton::Secondary),
		);
		let labels = frame(&mut view, &mut state, vec![]);
		assert!(labels.iter().any(|(text, _)| text == "Paste"), "{labels:?}");
		for escape in [
			key(egui::Key::Escape),
			[key(egui::Key::Menu), key(egui::Key::Escape)].concat(),
			[shift_f10(), key(egui::Key::Escape)].concat(),
		] {
			frame(&mut view, &mut state, escape);
			let labels = frame(&mut view, &mut state, vec![]);
			assert!(
				!labels.iter().any(|(text, _)| text == "Paste"),
				"{labels:?}"
			);
			assert!(state.reply.is_some(), "the menu took Escape");
		}
		// The field kept its focus, so the next Escape is the reply's.
		assert_eq!(ctx.memory(|memory| memory.focused()), Some(composer));
		frame(&mut view, &mut state, key(egui::Key::Escape));
		assert!(state.reply.is_none());
		frame(&mut view, &mut state, vec![]);
		frame(
			&mut view,
			&mut state,
			vec![egui::Event::PointerMoved(rect.center())],
		);
		frame(
			&mut view,
			&mut state,
			click(rect.center(), egui::PointerButton::Secondary),
		);
		let labels = frame(&mut view, &mut state, vec![]);
		for item in ["Cut", "Copy", "Select All"] {
			assert!(
				labels.iter().any(|(text, _)| text == item),
				"{item}: {labels:?}"
			);
		}
		let (_, paste) = labels
			.iter()
			.find(|(text, _)| text == "Paste")
			.unwrap()
			.clone();
		frame(
			&mut view,
			&mut state,
			click(paste.center(), egui::PointerButton::Primary),
		);
		// The menu click carries no clipboard data: the view asks the platform for a
		// paste instead of reading arboard's own, possibly stale, view of the selection.
		frame(&mut view, &mut state, vec![]);
		assert!(
			paste_commanded.get(),
			"menu paste requests a platform paste"
		);
		assert!(view.attachment_paste_requested.is_none());
		frame(
			&mut view,
			&mut state,
			vec![egui::Event::Paste("https://example.com/link".into())],
		);
		let request = view
			.attachment_paste_requested
			.take()
			.expect("the delivered clipboard text starts the paste");
		assert_eq!(request.target, composer);
		assert_eq!(request.text.as_deref(), Some("https://example.com/link"));
		assert!(request.image.is_none());
		for (editing, cut_all) in [(false, false), (false, true), (true, false)] {
			state = edit_state();
			view = MessagingUi::default();
			state.drafts.insert(channel, "draft".into());
			if editing {
				view.editing = Some((Id(10), Id(20), "Original".into()));
			}
			for _ in 0..3 {
				frame(&mut view, &mut state, vec![]);
			}
			let composer = ctx.memory(|memory| memory.focused()).unwrap();
			let rect = ctx.read_response(composer).unwrap().rect;
			let mut cursor = egui::TextEdit::load_state(&ctx, composer).unwrap();
			cursor
				.cursor
				.set_char_range(Some(egui::text::CCursorRange::two(
					egui::text::CCursor::new(0),
					egui::text::CCursor::new(if cut_all { 5 } else { 2 }),
				)));
			cursor.store(&ctx, composer);
			let mut open_menu = click(
				rect.left_center() + egui::vec2(1.0, 0.0),
				egui::PointerButton::Secondary,
			);
			if cut_all {
				let release = open_menu.pop().unwrap();
				frame(&mut view, &mut state, open_menu);
				frame(&mut view, &mut state, vec![release]);
			} else {
				frame(&mut view, &mut state, open_menu);
			}
			frame(&mut view, &mut state, vec![]);
			frame(&mut view, &mut state, vec![]);
			let labels = frame(&mut view, &mut state, vec![]);
			assert!(
				!egui::TextEdit::load_state(&ctx, composer)
					.unwrap()
					.cursor
					.char_range()
					.unwrap()
					.is_empty(),
				"selection for cut: {editing}/{cut_all}"
			);
			let (_, cut) = labels.iter().find(|(text, _)| text == "Cut").unwrap();
			view.draft_changes.clear();
			frame(
				&mut view,
				&mut state,
				click(cut.center(), egui::PointerButton::Primary),
			);
			if editing {
				assert_eq!(view.editing.as_ref().unwrap().2, "iginal");
				assert_eq!(view.edit_modified, Some((Id(10), Id(20), true)));
				assert!(view.draft_changes.is_empty());
				assert_eq!(state.drafts.get(&channel).unwrap(), "draft");
				frame(&mut view, &mut state, vec![]);
				frame(
					&mut view,
					&mut state,
					click(rect.center(), egui::PointerButton::Secondary),
				);
				let labels = frame(&mut view, &mut state, vec![]);
				let (_, paste) = labels.iter().find(|(text, _)| text == "Paste").unwrap();
				frame(
					&mut view,
					&mut state,
					click(paste.center(), egui::PointerButton::Primary),
				);
				frame(&mut view, &mut state, vec![]);
				assert!(view.menu_paste.is_none());
				assert!(view.attachment_paste_requested.is_none());
			} else {
				assert_eq!(
					view.draft_changes,
					[channel],
					"cut={cut_all}, draft={:?}",
					state.drafts
				);
				if cut_all {
					assert!(!state.drafts.contains_key(&channel));
				} else {
					assert_eq!(state.drafts.get(&channel).unwrap(), "aft");
				}
			}
		}
		// Real clicks press and release on separate frames; the release lands outside the
		// field and used to leave it unfocused, dropping Select All and menu pastes (#865).
		state = edit_state();
		view = MessagingUi::default();
		state.drafts.insert(channel, "draft".into());
		for _ in 0..3 {
			frame(&mut view, &mut state, vec![]);
		}
		let composer = ctx.memory(|memory| memory.focused()).unwrap();
		let rect = ctx.read_response(composer).unwrap().rect;
		let menu_click = |view: &mut MessagingUi, state: &mut State, label: &str| {
			for (pos, button) in [
				(Some(rect.center()), egui::PointerButton::Secondary),
				(None, egui::PointerButton::Primary),
			] {
				let pos = pos.unwrap_or_else(|| {
					frame(view, state, vec![]);
					let labels = frame(view, state, vec![]);
					labels
						.into_iter()
						.find(|(text, _)| text == label)
						.unwrap()
						.1
						.center()
				});
				let mut events = click(pos, button);
				let release = events.pop().unwrap();
				frame(view, state, events);
				frame(view, state, vec![release]);
			}
			frame(view, state, vec![]);
		};
		menu_click(&mut view, &mut state, "Select All");
		assert!(ctx.memory(|memory| memory.has_focus(composer)));
		let range = egui::TextEdit::load_state(&ctx, composer)
			.unwrap()
			.cursor
			.char_range()
			.unwrap();
		assert_eq!(range.sorted_cursors().map(|cursor| cursor.index.0), [0, 5]);
		menu_click(&mut view, &mut state, "Paste");
		assert!(
			paste_commanded.get(),
			"menu paste requests a platform paste"
		);
		assert!(view.attachment_paste_requested.is_none());
		view.upload_busy = false;
		view.pasted_text = Some((channel, composer, "https://example.com/link".into()));
		frame(&mut view, &mut state, vec![]);
		assert_eq!(
			state.drafts.get(&channel).unwrap(),
			"[draft](https://example.com/link)"
		);
	}

	#[test]
	fn paste_into_an_idle_conversation_focuses_composer_without_sending() {
		let ctx = egui::Context::default();
		let mut state = edit_state();
		let mut view = MessagingUi::default();
		// A foreground popup laid over this rect, as a profile or picker can cover the composer.
		let cover = std::cell::Cell::new(None::<egui::Rect>);
		let frame = |view: &mut MessagingUi, state: &mut State, events| {
			let mut commands = Vec::new();
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(1000.0, 700.0),
					)),
					events,
					focused: true,
					..Default::default()
				},
				|ui| {
					commands = view.show(ui, state);
					if let Some(rect) = cover.get() {
						egui::Area::new(egui::Id::unique("cover"))
							.order(egui::Order::Foreground)
							.fixed_pos(rect.min)
							.show(ui.ctx(), |ui| {
								ui.allocate_exact_size(rect.size(), egui::Sense::click())
							});
					}
				},
			);
			output.drop_without_applying_deltas();
			commands
		};
		for _ in 0..3 {
			frame(&mut view, &mut state, vec![]);
		}
		ctx.memory_mut(|memory| {
			if let Some(id) = memory.focused() {
				memory.surrender_focus(id);
			}
		});
		let channel = state.selected.unwrap();
		state.drafts.remove(&channel);
		let commands = frame(
			&mut view,
			&mut state,
			vec![egui::Event::Paste("Pasted offline text".into())],
		);
		let request = view
			.attachment_paste_requested
			.take()
			.expect("idle paste is admitted to the existing bounded clipboard worker");
		assert!(ctx.memory(|memory| memory.has_focus(request.target)));
		assert!(request.image.is_none());
		let text = request.text.unwrap();
		assert_eq!(text, "Pasted offline text");
		view.upload_busy = false;
		view.pasted_text = Some((channel, request.target, text));
		let completion_commands = frame(&mut view, &mut state, vec![]);
		assert_eq!(
			state.drafts.get(&channel).map(String::as_str),
			Some("Pasted offline text")
		);
		assert!(
			completion_commands
				.iter()
				.all(|command| !matches!(command, Command::Send { .. } | Command::Edit { .. }))
		);
		// A middle-click paste that fits goes in where it lands; one the edit would cut at the
		// limit goes to the clipboard worker like Ctrl+V, which must not read the clipboard.
		let at = ctx
			.read_response(request.target)
			.unwrap()
			.interact_rect
			.center();
		let middle = |text: String| {
			vec![
				egui::Event::PointerMoved(at),
				egui::Event::MiddleClickPaste { pos: at, text },
			]
		};
		frame(&mut view, &mut state, middle(" selected".into()));
		let draft = state.drafts[&channel].clone();
		assert!(draft.contains(" selected"), "{draft}");
		let long = "x".repeat(state.content_limit() + model::message_options::PREFIX_ALLOWANCE);
		frame(&mut view, &mut state, middle(long.clone()));
		let request = view
			.attachment_paste_requested
			.take()
			.expect("an oversized middle-click paste is not cut silently");
		assert!(request.selection);
		assert_eq!(request.text, Some(long.clone()));
		assert_eq!(state.drafts[&channel], draft);
		// A popup over the composer keeps the paste, whatever its length.
		cover.set(
			ctx.read_response(request.target)
				.map(|response| response.interact_rect),
		);
		// A new area is laid out unseen first, then takes input from the frame after.
		for _ in 0..2 {
			frame(&mut view, &mut state, vec![]);
		}
		frame(&mut view, &mut state, middle(long));
		assert!(view.attachment_paste_requested.is_none());
		assert_eq!(state.drafts[&channel], draft);
		cover.set(None);
		frame(&mut view, &mut state, vec![]);
		// Line ends are counted as the LF they become, so text that fits once they are stays
		// in the edit rather than going to the worker.
		let room = state.content_limit() + model::message_options::PREFIX_ALLOWANCE
			- draft.chars().count();
		frame(&mut view, &mut state, middle("y\r\n".repeat(room / 2)));
		assert!(view.attachment_paste_requested.is_none());
		let draft = &state.drafts[&channel];
		assert_eq!(draft.matches("y\n").count(), room / 2, "{draft:?}");
		assert!(!draft.contains('\r'));
		// Offline the worker could not attach it, and the composer may lack focus for the text
		// it hands back, so the edit keeps the paste where it landed.
		state.gateway_connected = false;
		state.drafts.insert(channel, String::new());
		let limit = state.content_limit() + model::message_options::PREFIX_ALLOWANCE;
		frame(&mut view, &mut state, middle("z".repeat(limit + 1)));
		assert!(view.attachment_paste_requested.is_none());
		assert!(state.drafts[&channel].starts_with('z'));
		assert!(
			!commands
				.iter()
				.any(|command| matches!(command, Command::Send { .. } | Command::Edit { .. }))
		);
		// Attach-less pastes stay in the edit but still normalize CRLF, or CRs eat the limit.
		state.drafts.insert(channel, String::new());
		frame(&mut view, &mut state, middle("y\r\n".repeat(limit / 2)));
		assert!(view.attachment_paste_requested.is_none());
		let draft = &state.drafts[&channel];
		assert_eq!(draft.matches("y\n").count(), limit / 2, "{draft:?}");
		assert!(!draft.contains('\r'));
	}

	#[test]
	fn diagnostics_shortcut_copies_existing_report_and_respects_key_capture() {
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
		let mut view = MessagingUi::default();
		let event = || egui::Event::Key {
			key: egui::Key::F12,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: egui::Modifiers::NONE,
		};
		for (assigned, capturing, composing, copies) in [
			(false, false, false, false),
			(true, false, false, true),
			(true, true, false, false),
			(true, false, true, false),
		] {
			view.keybinds.copy_issue_diagnostics =
				model::KeyChord::new(if assigned { "F12" } else { "" }, 0);
			view.keybind_capture = capturing.then_some(crate::keybinds::CaptureTarget::BuiltIn(
				model::KeybindAction::ToggleMute,
			));
			view.ime_active = composing;
			let expected = view.diagnostic_info(&ctx);
			let output = ctx.run_ui(
				egui::RawInput {
					focused: true,
					events: vec![
						egui::Event::Key {
							key: egui::Key::F12,
							physical_key: None,
							pressed: false,
							repeat: false,
							modifiers: egui::Modifiers::NONE,
						},
						event(),
					],
					..Default::default()
				},
				|ui| {
					assert!(!view.show(ui, &mut state).iter().any(|command| matches!(
						command,
						Command::Send { .. } | Command::Edit { .. }
					)));
				},
			);
			assert_eq!(
				output.platform_output.commands.iter().any(
					|command| matches!(command, egui::OutputCommand::CopyText(text) if text == &expected)
				),
				copies
			);
			output.drop_without_applying_deltas();
		}
	}

	#[test]
	fn a_bound_mouse_button_holds_push_to_mute_instead_of_navigating() {
		let mut view = MessagingUi::default();
		assert!(!view.button_claimed(egui::PointerButton::Middle));
		view.keybinds.push_to_mute = model::KeyChord::new("MouseExtra1", 0);
		assert!(view.button_claimed(egui::PointerButton::Extra1));
		assert!(!view.button_claimed(egui::PointerButton::Extra2));
		let ctx = egui::Context::default();
		for focused in [true, false] {
			ctx.run_ui(
				egui::RawInput {
					focused,
					events: vec![egui::Event::PointerButton {
						pos: egui::pos2(10.0, 10.0),
						button: egui::PointerButton::Extra1,
						pressed: true,
						modifiers: egui::Modifiers::NONE,
					}],
					..Default::default()
				},
				|ui| {
					assert_eq!(view.push_to_mute_down(ui.ctx()), focused);
					assert!(!view.push_to_talk_down(ui.ctx()));
				},
			)
			.drop_without_applying_deltas();
		}
	}

	#[test]
	fn a_registered_global_mute_chord_does_not_hide_a_focused_custom_chord() {
		let mut view = MessagingUi::default();
		view.keybinds.toggle_mute =
			model::KeyChord::new("M", model::keybinds::PRIMARY | model::keybinds::SHIFT);
		view.keybinds.custom = vec![model::CustomBinding {
			action: model::KeybindAction::ToggleMute,
			chord: model::KeyChord::new("Y", 0),
		}];
		let mut registered = view.keybinds.toggle_mute.clone();
		let ctx = egui::Context::default();
		let pressed = |registered: &model::KeyChord,
		               typing: bool,
		               key: egui::Key,
		               modifiers: egui::Modifiers,
		               expected: u8| {
			ctx.run_ui(
				egui::RawInput {
					focused: true,
					events: vec![egui::Event::Key {
						key,
						physical_key: None,
						pressed: true,
						repeat: false,
						modifiers,
					}],
					..Default::default()
				},
				|ui| {
					if typing {
						ui.memory_mut(|memory| memory.request_focus(egui::Id::unique("composer")));
					}
					assert_eq!(
						view.voice_toggle_pressed(ui.ctx(), |action, chord| {
							action == model::KeybindAction::ToggleMute && chord == registered
						}),
						expected
					);
				},
			)
			.drop_without_applying_deltas();
		};
		let mute = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
		// The plain custom chord still works while only the built-in chord is global.
		pressed(&registered, false, egui::Key::Y, egui::Modifiers::NONE, 1);
		// The globally registered chord is left to the native handler.
		pressed(&registered, false, egui::Key::M, mute, 0);
		// Once the default chord is focused-only, typing in a text field must not swallow it,
		// as the native registration never did. A plain key still types.
		registered = model::KeyChord::default();
		pressed(&registered, true, egui::Key::M, mute, 1);
		pressed(&registered, true, egui::Key::Y, egui::Modifiers::NONE, 0);

		// While a row records a shortcut, the press belongs to the recorder. This handler runs
		// first, in the logic pass, so it must neither toggle nor consume the key.
		view.keybind_capture = Some(crate::keybinds::CaptureTarget::Custom(0));
		ctx.run_ui(
			egui::RawInput {
				focused: true,
				events: vec![egui::Event::Key {
					key: egui::Key::M,
					physical_key: None,
					pressed: true,
					repeat: false,
					modifiers: mute,
				}],
				..Default::default()
			},
			|ui| {
				assert_eq!(view.voice_toggle_pressed(ui.ctx(), |_, _| false), 0);
				assert!(
					ui.input(|input| input.key_pressed(egui::Key::M)),
					"the chord being recorded was consumed before the recorder saw it",
				);
			},
		)
		.drop_without_applying_deltas();
	}

	#[test]
	fn a_custom_push_to_talk_chord_holds_in_the_focused_window() {
		let mut view = MessagingUi::default();
		view.keybinds.custom = vec![model::CustomBinding {
			action: model::KeybindAction::PushToTalk,
			chord: model::KeyChord::new("Y", 0),
		}];
		let ctx = egui::Context::default();
		for focused in [true, false] {
			ctx.run_ui(
				egui::RawInput {
					focused,
					events: vec![egui::Event::Key {
						key: egui::Key::Y,
						physical_key: None,
						pressed: true,
						repeat: false,
						modifiers: egui::Modifiers::NONE,
					}],
					..Default::default()
				},
				|ui| assert_eq!(view.push_to_talk_down(ui.ctx()), focused),
			)
			.drop_without_applying_deltas();
		}
		// The key stays held across frames that carry no repeat event.
		ctx.run_ui(
			egui::RawInput {
				focused: true,
				..Default::default()
			},
			|ui| assert!(view.push_to_talk_down(ui.ctx())),
		)
		.drop_without_applying_deltas();
	}

	#[test]
	fn a_key_typed_into_a_field_needs_a_new_press_to_hold() {
		use egui::Key::V;
		let mut view = MessagingUi::default();
		view.keybinds.push_to_talk = model::KeyChord::new("V", 0);
		let ctx = egui::Context::default();
		let mut text = String::new();
		let mut frame =
			|view: &mut MessagingUi, typing: bool, modifiers, keys: &[(egui::Key, bool)]| {
				let mut events = vec![egui::Event::ModifiersChanged(modifiers)];
				events.extend(keys.iter().map(|&(key, pressed)| egui::Event::Key {
					key,
					physical_key: None,
					pressed,
					repeat: false,
					modifiers,
				}));
				let mut down = false;
				ctx.run_ui(
					egui::RawInput {
						focused: true,
						events,
						..Default::default()
					},
					|ui| {
						let field = ui.text_edit_singleline(&mut text);
						if typing {
							field.request_focus();
						} else {
							field.surrender_focus();
						}
						down = view.push_to_talk_down(ui.ctx());
					},
				)
				.drop_without_applying_deltas();
				down
			};
		let (none, alt) = (egui::Modifiers::NONE, egui::Modifiers::ALT);
		// V held in a text field, then the field loses focus with V still down: still typing.
		assert!(!frame(&mut view, true, none, &[(V, true)]));
		assert!(!frame(&mut view, false, none, &[]));
		// Alt pressed and released over it changes nothing.
		assert!(!frame(&mut view, false, alt, &[]));
		assert!(!frame(&mut view, false, none, &[]));
		// A release and a new press, even within one frame, holds.
		assert!(frame(&mut view, false, none, &[(V, false), (V, true)]));
		assert!(frame(&mut view, false, none, &[]));
		assert!(!frame(&mut view, false, none, &[(V, false)]));
		assert!(frame(&mut view, false, none, &[(V, true)]));
		assert!(!frame(&mut view, false, none, &[(V, false)]));
	}

	#[test]
	fn only_a_chord_already_held_survives_extra_modifiers() {
		use egui::Key::{B, C, V};
		let mut view = MessagingUi::default();
		view.keybinds.push_to_talk = model::KeyChord::new("V", 0);
		view.keybinds.custom = [B, C]
			.map(|key| model::CustomBinding {
				action: model::KeybindAction::PushToTalk,
				chord: model::KeyChord::new(key.name(), 0),
			})
			.into();
		let ctx = egui::Context::default();
		let mute = std::cell::Cell::new(false);
		let frame = |view: &mut MessagingUi, modifiers, keys: &[(egui::Key, bool)]| {
			let mut events = vec![egui::Event::ModifiersChanged(modifiers)];
			events.extend(keys.iter().map(|&(key, pressed)| egui::Event::Key {
				key,
				physical_key: None,
				pressed,
				repeat: false,
				modifiers,
			}));
			let mut down = false;
			ctx.run_ui(
				egui::RawInput {
					focused: true,
					events,
					..Default::default()
				},
				|ui| {
					down = view.push_to_talk_down(ui.ctx());
					mute.set(view.push_to_mute_down(ui.ctx()));
				},
			)
			.drop_without_applying_deltas();
			down
		};
		let (none, alt) = (egui::Modifiers::NONE, egui::Modifiers::ALT);
		assert!(frame(&mut view, none, &[(V, true)]));
		// Alt+Tab over the running V hold keeps it.
		assert!(frame(&mut view, alt, &[]));
		// B pressed under Alt never matched its own chord, so releasing V ends push-to-talk.
		assert!(frame(&mut view, alt, &[(B, true)]));
		assert!(!frame(&mut view, alt, &[(V, false)]));
		assert!(!frame(&mut view, none, &[(B, false)]));
		// A fresh Alt+V right after a release, inside the release delay, is not a hold either,
		// nor is a release and an Alt+V press within one frame.
		assert!(!frame(&mut view, alt, &[(V, true)]));
		assert!(frame(&mut view, none, &[(V, false), (V, true)]));
		assert!(!frame(&mut view, alt, &[(V, false), (V, true)]));
		assert!(!frame(&mut view, none, &[(V, false)]));
		// Removing the held B binding does not pass its hold to C, which moves into its place.
		assert!(frame(&mut view, none, &[(B, true)]));
		assert!(frame(&mut view, alt, &[(C, true)]));
		view.keybinds.custom.remove(0);
		assert!(!frame(&mut view, alt, &[]));
		// A frame without the check, as outside a call, can hide V's release: Alt+V after it
		// is a fresh press, not a continuing hold.
		assert!(!frame(&mut view, none, &[(B, false), (C, false)]));
		assert!(frame(&mut view, none, &[(V, true)]));
		ctx.run_ui(
			egui::RawInput {
				focused: true,
				events: vec![egui::Event::Key {
					key: V,
					physical_key: None,
					pressed: false,
					repeat: false,
					modifiers: none,
				}],
				..Default::default()
			},
			|_| {},
		)
		.drop_without_applying_deltas();
		assert!(!frame(&mut view, alt, &[(V, true)]));
		// Ctrl over a held push-to-mute V hands over to Ctrl+V push-to-talk, as the poller does,
		// and back once Ctrl is released.
		view.keybinds.custom.clear();
		view.keybinds.push_to_mute = model::KeyChord::new("V", 0);
		view.keybinds.push_to_talk = model::KeyChord::new("V", model::keybinds::CTRL);
		let ctrl = egui::Modifiers::CTRL;
		assert!(!frame(&mut view, none, &[(V, false)]));
		// With push-to-talk mode off nothing checks Ctrl+V, so push-to-mute must not yield.
		view.voice_push_to_talk = false;
		assert!(!frame(&mut view, none, &[(V, true)]) && mute.get());
		frame(&mut view, ctrl, &[]);
		assert!(mute.get());
		view.voice_push_to_talk = true;
		assert!(frame(&mut view, ctrl, &[]) && !mute.get());
		assert!(!frame(&mut view, none, &[]) && mute.get());
		// Toggle Mute on Ctrl+V fires only on its own press, so it never ends that hold.
		view.keybinds.push_to_talk = model::KeyChord::new("", 0);
		view.keybinds.toggle_mute = model::KeyChord::new("V", model::keybinds::CTRL);
		frame(&mut view, ctrl, &[]);
		assert!(mute.get());
		// A fresh Shift+V bound to Toggle Mute is that toggle, not push-to-talk on V with an
		// extra Shift.
		view.keybinds.push_to_mute = model::KeyChord::new("", 0);
		view.keybinds.push_to_talk = model::KeyChord::new("V", 0);
		view.keybinds.toggle_mute = model::KeyChord::new("V", model::keybinds::SHIFT);
		assert!(!frame(&mut view, none, &[(V, false)]));
		assert!(!frame(&mut view, egui::Modifiers::SHIFT, &[(V, true)]));
		// So is one that replaces a running V hold within a frame: the release ended that hold.
		assert!(!frame(&mut view, none, &[(V, false)]));
		assert!(frame(&mut view, none, &[(V, true)]));
		assert!(!frame(
			&mut view,
			egui::Modifiers::SHIFT,
			&[(V, false), (V, true)]
		));
	}

	#[test]
	fn an_unmodified_diagnostics_key_does_not_replace_the_clipboard_while_typing() {
		let ctx = egui::Context::default();
		let mut state = edit_state();
		state.demo = true;
		let mut view = MessagingUi::default();
		view.keybinds.copy_issue_diagnostics = model::KeyChord::new("F12", 0);
		view.keybinds.custom = vec![model::CustomBinding {
			action: model::KeybindAction::CopyIssueDiagnostics,
			chord: model::KeyChord::new("C", 0),
		}];
		for events in [
			vec![],
			vec![egui::Event::Text("seed".into())],
			vec![
				egui::Event::Key {
					key: egui::Key::C,
					physical_key: None,
					pressed: true,
					repeat: false,
					modifiers: egui::Modifiers::NONE,
				},
				egui::Event::Text("c".into()),
			],
		] {
			let output = ctx.run_ui(
				egui::RawInput {
					focused: true,
					events,
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 600.0),
					)),
					..Default::default()
				},
				|ui| {
					view.show(ui, &mut state);
				},
			);
			assert!(
				!output
					.platform_output
					.commands
					.iter()
					.any(|command| matches!(command, egui::OutputCommand::CopyText(_)))
			);
			output.drop_without_applying_deltas();
		}
		assert!(
			state
				.selected
				.and_then(|channel| state.drafts.get(&channel))
				.is_some_and(|draft| draft.ends_with('c')),
			"the diagnostic shortcut leaves normal typing intact"
		);
		// An F-key still qualifies while text entry has focus.
		let output = ctx.run_ui(
			egui::RawInput {
				focused: true,
				events: vec![egui::Event::Key {
					key: egui::Key::F12,
					physical_key: None,
					pressed: true,
					repeat: false,
					modifiers: egui::Modifiers::NONE,
				}],
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 600.0),
				)),
				..Default::default()
			},
			|ui| {
				view.show(ui, &mut state);
			},
		);
		assert!(
			output
				.platform_output
				.commands
				.iter()
				.any(|command| matches!(command, egui::OutputCommand::CopyText(_))),
			"the F-key diagnostics chord works while typing"
		);
		output.drop_without_applying_deltas();
	}

	#[test]
	fn emoticon_conversion_composer_on_off_and_rejected_sends_keep_raw_drafts() {
		for enabled in [false, true] {
			for rejection in [None, Some("budget"), Some("oversized")] {
				let mut state = edit_state();
				if rejection == Some("budget") {
					for _ in 0..64 {
						state.drafts.insert(Id(10), "Queued".into());
						assert!(state.prepare_send().is_some());
					}
				}
				state.drafts.insert(Id(10), "Hello :)".into());
				let mut view = MessagingUi {
					convert_emoticons: enabled,
					focus_switched_composer: true,
					attachment: (rejection == Some("oversized"))
						.then(|| ("large.txt".into(), 500 * 1024 * 1024 + 1)),
					..Default::default()
				};
				let ctx = egui::Context::default();
				for _ in 0..2 {
					edit_frame(&ctx, &mut view, &mut state, vec![]);
				}
				let commands = edit_frame(
					&ctx,
					&mut view,
					&mut state,
					vec![edit_key(egui::Key::Enter)],
				);
				if rejection.is_some() {
					assert!(
						!commands
							.iter()
							.any(|command| matches!(command, Command::Send { .. }))
					);
					assert_eq!(state.drafts[&Id(10)], "Hello :)");
				} else {
					let expected = if enabled { "Hello 🙂" } else { "Hello :)" };
					assert!(commands.iter().any(
						|command| matches!(command, Command::Send { content, .. } if content == expected)
					));
				}
			}
		}
	}

	#[test]
	fn saving_an_emptied_edit_asks_to_delete_and_keeps_the_edit_open() {
		let mut state = edit_state();
		let mut view = MessagingUi {
			editing: Some((Id(10), Id(20), String::new())),
			..Default::default()
		};
		let ctx = egui::Context::default();
		edit_frame(&ctx, &mut view, &mut state, vec![]);
		let commands = edit_frame(
			&ctx,
			&mut view,
			&mut state,
			vec![edit_key(egui::Key::Enter)],
		);
		// Nothing leaves before the confirmation, and declining it must not lose the edit.
		assert!(commands.is_empty());
		assert_eq!(view.deleting, Some((Id(10), Id(20))));
		assert!(view.has_edit());
		assert_eq!(state.timeline.get(Id(20)).unwrap().content, "Original");
	}

	#[test]
	fn emoticon_conversion_edits_wait_for_confirmation_and_keep_raw_text_on_failure() {
		for success in [false, true] {
			let mut state = edit_state();
			let mut view = MessagingUi {
				convert_emoticons: true,
				editing: Some((Id(10), Id(20), "Hello :)".into())),
				..Default::default()
			};
			let ctx = egui::Context::default();
			edit_frame(&ctx, &mut view, &mut state, vec![]);
			let commands = edit_frame(
				&ctx,
				&mut view,
				&mut state,
				vec![edit_key(egui::Key::Enter)],
			);
			let [
				Command::Edit {
					content, request, ..
				},
			] = commands.as_slice()
			else {
				panic!("One converted edit")
			};
			assert_eq!(content, "Hello 🙂");
			assert_eq!(view.editing.as_ref().unwrap().2, "Hello :)");
			assert_eq!(state.timeline.get(Id(20)).unwrap().content, "Hello 🙂");
			// An optimistic update and an unrelated result must not close the editor.
			let confirmed = state.timeline.get(Id(20)).unwrap().clone();
			state.apply_edit_result(Id(10), Id(20), request + 1, Ok(confirmed.clone()));
			edit_frame(&ctx, &mut view, &mut state, vec![]);
			assert!(view.has_edit());
			// Navigation must retain the submitted value and the raw draft.
			state.selected = Some(Id(11));
			edit_frame(&ctx, &mut view, &mut state, vec![]);
			state.selected = Some(Id(10));
			let result = if success {
				Ok(confirmed)
			} else {
				Err(client_core::auth::Failure::Network)
			};
			state.apply_edit_result(Id(10), Id(20), *request, result);
			edit_frame(&ctx, &mut view, &mut state, vec![]);
			assert_eq!(state.drafts[&Id(10)], "Unsent draft 👋");
			assert!(view.edit_sent.is_none());
			if success {
				assert!(!view.has_edit());
			} else {
				assert_eq!(view.editing.as_ref().unwrap().2, "Hello :)");
				assert!(state.message_actions.failed_edits.is_empty());
				let retry = edit_frame(
					&ctx,
					&mut view,
					&mut state,
					vec![edit_key(egui::Key::Enter)],
				);
				assert!(
					matches!(retry.as_slice(), [Command::Edit { content, .. }] if content == "Hello 🙂")
				);
			}
		}
	}

	#[test]
	fn emoticon_conversion_failed_noop_edit_and_success_with_newer_input_stay_open() {
		for success in [false, true] {
			let ctx = egui::Context::default();
			let mut state = edit_state();
			let mut original = state.timeline.get(Id(20)).unwrap().clone();
			original.content = "Hello 🙂".into();
			state.timeline.insert(original, true, false).unwrap();
			let mut view = MessagingUi {
				convert_emoticons: true,
				editing: Some((Id(10), Id(20), "Hello :)".into())),
				..Default::default()
			};
			edit_frame(&ctx, &mut view, &mut state, vec![]);
			let commands = edit_frame(
				&ctx,
				&mut view,
				&mut state,
				vec![edit_key(egui::Key::Enter)],
			);
			let [Command::Edit { request, .. }] = commands.as_slice() else {
				panic!()
			};
			if success {
				edit_frame(
					&ctx,
					&mut view,
					&mut state,
					vec![egui::Event::Text(" newer".into())],
				);
			}
			let kept = view.editing.as_ref().unwrap().2.clone();
			let result = if success {
				Ok(state.timeline.get(Id(20)).unwrap().clone())
			} else {
				Err(client_core::auth::Failure::Network)
			};
			state.apply_edit_result(Id(10), Id(20), *request, result);
			edit_frame(&ctx, &mut view, &mut state, vec![]);
			assert_eq!(view.editing.as_ref().unwrap().2, kept);
			assert!(view.edit_sent.is_none());
		}
	}

	/// A composer frame paints exactly one squiggle, under the one misspelled word.
	#[test]
	fn misspelled_composer_words_are_underlined() {
		let ctx = egui::Context::default();
		let mut state = edit_state();
		state.drafts.insert(Id(10), "helo world ".into());
		let mut view = MessagingUi::default();
		view.spelling.load(spelling::Settings {
			enabled: true,
			languages: vec!["en".into()],
			words: Default::default(),
			excluded: Default::default(),
		});
		view.spelling.install(
			"en".into(),
			std::sync::Arc::new(
				spelling::Dictionary::new("SET UTF-8\n", "2\nhello\nworld\n").unwrap(),
			),
		);
		view.refocus_composer = true;
		let mut red = 0;
		for _ in 0..3 {
			let input = egui::RawInput {
				focused: true,
				..Default::default()
			};
			let mut output = ctx.run_ui(input, |ui| {
				view.composer(ui, &mut state, Id(10), &ctx, &mut vec![]);
			});
			output.textures_delta.clear();
			red = output
				.shapes
				.iter()
				.filter(|clipped| matches!(&clipped.shape,
					egui::Shape::Path(path) if path.stroke.color == egui::epaint::ColorMode::Solid(egui::Color32::from_rgb(0xf2, 0x3f, 0x43))))
				.count();
		}
		assert_eq!(red, 1, "one squiggle under \"helo\"");
		// The menu key corrects the word at the caret: its first suggestion takes focus. A
		// word with no suggestion focuses Add to dictionary, which hands focus back too.
		let composer = ctx
			.memory(|memory| memory.focused())
			.expect("composer focused");
		for (draft, caret, expected, opener) in [
			(
				"helo world ",
				2,
				"hello world ",
				(egui::Key::Menu, egui::Modifiers::NONE),
			),
			(
				"hello qxzv ",
				8,
				"hello qxzv ",
				(egui::Key::Menu, egui::Modifiers::NONE),
			),
			(
				"helo world ",
				2,
				"hello world ",
				(egui::Key::F10, egui::Modifiers::SHIFT),
			),
		] {
			state.drafts.insert(Id(10), draft.into());
			let mut editor = egui::TextEdit::load_state(&ctx, composer).unwrap();
			editor
				.cursor
				.set_char_range(Some(egui::text::CCursorRange::one(
					egui::text::CCursor::new(caret),
				)));
			editor.store(&ctx, composer);
			for key in [
				Some(opener),
				None,
				Some((egui::Key::Enter, egui::Modifiers::NONE)),
				None,
				None,
			] {
				let events = key
					.into_iter()
					.flat_map(|(key, modifiers)| {
						[true, false].map(|pressed| egui::Event::Key {
							key,
							physical_key: None,
							pressed,
							repeat: false,
							modifiers,
						})
					})
					.collect();
				let mut output = ctx.run_ui(
					egui::RawInput {
						events,
						focused: true,
						..Default::default()
					},
					|ui| {
						view.composer(ui, &mut state, Id(10), &ctx, &mut vec![]);
					},
				);
				output.textures_delta.clear();
			}
			assert_eq!(
				state.drafts.get(&Id(10)).map(String::as_str),
				Some(expected)
			);
			assert_eq!(
				ctx.memory(|memory| memory.focused()),
				Some(composer),
				"{draft}"
			);
		}
		assert!(view.spelling.misspelled("qxzv", None).is_empty());
		// Logging out keeps the device's spelling settings and dictionaries.
		view.clear();
		assert_eq!(view.spelling.misspelled("helo world ", None).len(), 1);
	}

	fn edit_state() -> State {
		let user = model::User {
			id: Id(1),
			name: "Alex".into(),
			avatar: None,
			webhook: false,
			kind: Default::default(),
			discriminator: 0,
			username: None,
			primary_guild: None,
			cosmetics: None,
		};
		let mut state = State {
			selected: Some(Id(10)),
			channels: vec![model::Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				id: Id(10),
				guild: None,
				parent_id: None,
				kind: 1,
				name: "Synthetic edit conversation".into(),
				position: 0,
				recipients: vec![],
				last_message: None,
				member_list_id: None,
				tags: None,
				message_count: None,
				icon: None,
				owner: None,
			}],
			user: Some(user.clone()),
			demo: true,
			freshness: Freshness::Fresh,
			auth: client_core::auth::AuthState::Authenticated,
			gateway_connected: true,
			..Default::default()
		};
		state
			.timeline
			.insert(
				model::Message {
					poll: None,
					sticker_items: vec![],
					id: Id(20),
					channel: Id(10),
					author: user,
					content: "Original".into(),
					edited: false,
					edited_at: None,
					revision: 0,
					nonce: None,
					reply_to: None,
					kind: 0,
					reply_deleted: false,
					interaction: None,
					forwarded: false,
					forward_origin: None,
					unsupported: false,
					extra_content: Default::default(),
					components: vec![],
					application_id: None,
					ephemeral: false,
					flags: 0,
					embeds: vec![],
					attachments: vec![],
					author_nick: None,
					author_roles: vec![],
					mention_roles: vec![],
					mention_everyone: false,
					suppress_notifications: false,
					mentions: vec![],
					reactions: None,
					embeds_suppressed: false,
				},
				false,
				false,
			)
			.unwrap();
		state.drafts.insert(Id(10), "Unsent draft 👋".into());
		state
	}

	fn edit_frame(
		ctx: &egui::Context,
		view: &mut MessagingUi,
		state: &mut State,
		events: Vec<egui::Event>,
	) -> Vec<Command> {
		let mut commands = vec![];
		let output = ctx.run_ui(
			egui::RawInput {
				events,
				..Default::default()
			},
			|ui| {
				view.composer(ui, state, state.selected.unwrap(), ctx, &mut commands);
			},
		);
		output.drop_without_applying_deltas();
		// This helper simulates key taps; raw-input tests explicitly model held keys.
		ctx.input_mut(|i| i.keys_down.clear());
		// These tests are about sending; the typing indicator has its own test.
		commands.retain(|command| !matches!(command, Command::Typing { .. }));
		commands
	}

	#[test]
	fn composer_undo_keeps_recent_edits_and_recalls_submitted_text() {
		let ctx = egui::Context::default();
		let mut state = edit_state();
		let channel = state.selected.unwrap();
		state.drafts.remove(&channel);
		let mut view = MessagingUi {
			focus_switched_composer: true,
			..Default::default()
		};
		edit_frame(&ctx, &mut view, &mut state, vec![]);
		let shortcut = |key| egui::Event::Key {
			key,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
		};
		for text in ["hello", " world"] {
			edit_frame(
				&ctx,
				&mut view,
				&mut state,
				vec![egui::Event::Text(text.into())],
			);
		}
		edit_frame(&ctx, &mut view, &mut state, vec![shortcut(egui::Key::Z)]);
		assert_eq!(
			state.drafts.get(&channel).map(String::as_str),
			Some("hello")
		);
		edit_frame(&ctx, &mut view, &mut state, vec![shortcut(egui::Key::Y)]);
		assert_eq!(state.drafts[&channel], "hello world");

		let sent = edit_frame(
			&ctx,
			&mut view,
			&mut state,
			vec![edit_key(egui::Key::Enter)],
		);
		assert!(
			matches!(sent.as_slice(), [Command::Send { content, .. }] if content == "hello world")
		);
		assert!(!state.drafts.contains_key(&channel));
		edit_frame(
			&ctx,
			&mut view,
			&mut state,
			vec![egui::Event::Text("new draft".into())],
		);
		edit_frame(&ctx, &mut view, &mut state, vec![shortcut(egui::Key::Z)]);
		assert!(!state.drafts.contains_key(&channel));
		let undo = edit_frame(&ctx, &mut view, &mut state, vec![shortcut(egui::Key::Z)]);
		assert!(undo.is_empty());
		assert_eq!(state.drafts[&channel], "hello world");

		state.generation += 1;
		state.drafts.insert(channel, "another session".into());
		edit_frame(&ctx, &mut view, &mut state, vec![shortcut(egui::Key::Z)]);
		assert_eq!(state.drafts[&channel], "another session");
	}

	#[test]
	fn typing_a_draft_sends_one_typing_indicator_until_it_lapses() {
		let ctx = egui::Context::default();
		let mut state = edit_state();
		state.gateway_connected = true;
		let channel = state.selected.unwrap();
		let mut view = MessagingUi::default();
		ctx.run_ui(Default::default(), |ui| {
			view.composer(ui, &mut state, channel, &ctx, &mut vec![]);
			ctx.memory_mut(|m| m.request_focus(ui.make_persistent_id("message-input")));
		})
		.drop_without_applying_deltas();
		let typed = |text: &str, state: &mut State, view: &mut MessagingUi| {
			let mut commands = vec![];
			ctx.run_ui(
				egui::RawInput {
					events: vec![egui::Event::Text(text.into())],
					..Default::default()
				},
				|ui| view.composer(ui, state, channel, &ctx, &mut commands),
			)
			.drop_without_applying_deltas();
			commands
				.iter()
				.filter(
					|command| matches!(command, Command::Typing { channel: at } if *at == channel),
				)
				.count()
		};
		assert_eq!(typed("h", &mut state, &mut view), 1);
		assert_eq!(
			typed("i", &mut state, &mut view),
			0,
			"throttled while Discord still shows it"
		);

		let mut fresh = edit_state();
		fresh.gateway_connected = true;
		fresh.drafts.remove(&channel);
		view.set_interface_tweaks([extensions::InterfaceTweak::SilentTyping].into());
		assert_eq!(typed("a", &mut fresh, &mut view), 0);
		assert_eq!(
			fresh.drafts[&channel], "a",
			"silent edits still update the draft"
		);

		view.set_interface_tweaks(Default::default());
		assert_eq!(
			typed("b", &mut fresh, &mut view),
			1,
			"disabling silent typing restores announcements without a hidden cooldown"
		);
	}

	fn edit_key(key: egui::Key) -> egui::Event {
		egui::Event::Key {
			key,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: egui::Modifiers::NONE,
		}
	}

	#[test]
	fn quiet_composer_completion_rejects_empty_text_and_paste_allows_full_payload() {
		let ctx = egui::Context::default();
		let mut view = MessagingUi {
			focus_switched_composer: true,
			..Default::default()
		};
		let mut state = edit_state();
		let channel = state.selected.unwrap();
		state.drafts.insert(channel, "@silent".into());
		for _ in 0..2 {
			edit_frame(&ctx, &mut view, &mut state, vec![]);
		}
		let command = edit_frame(
			&ctx,
			&mut view,
			&mut state,
			vec![edit_key(egui::Key::Enter)],
		);
		assert!(!command.iter().any(|c| matches!(c, Command::Send { .. })));
		assert_eq!(state.drafts[&channel], "@silent ");
		let command = edit_frame(
			&ctx,
			&mut view,
			&mut state,
			vec![edit_key(egui::Key::Enter)],
		);
		assert!(!command.iter().any(|c| matches!(c, Command::Send { .. })));
		assert_eq!(state.drafts[&channel], "@silent ");
		assert!(state.pending.is_empty());
		state.drafts.insert(channel, String::new());
		let full = format!("@silent {}", "x".repeat(MAX_CONTENT));
		edit_frame(
			&ctx,
			&mut view,
			&mut state,
			vec![egui::Event::Paste(full.clone())],
		);
		let clipboard = view.attachment_paste_requested.take().unwrap();
		view.pasted_text = Some((channel, clipboard.target, clipboard.text.unwrap()));
		view.upload_busy = false;
		edit_frame(&ctx, &mut view, &mut state, vec![]);
		assert_eq!(state.drafts[&channel], full);
		let command = edit_frame(
			&ctx,
			&mut view,
			&mut state,
			vec![edit_key(egui::Key::Enter)],
		);
		assert!(
			command
				.iter()
				.any(|c| matches!(c, Command::Send { content, .. } if content == &full))
		);
	}

	#[test]
	fn composer_enter_ignores_idle_linux_ime_updates() {
		for editing in [false, true] {
			for shift in [false, true] {
				for ime in [
					egui::ImeEvent::Preedit {
						text: String::new(),
						active_range_chars: None,
					},
					egui::ImeEvent::Preedit {
						text: String::new(),
						active_range_chars: Some(0..0),
					},
					egui::ImeEvent::Commit(String::new()),
				] {
					let ctx = egui::Context::default();
					ctx.set_os(egui::os::OperatingSystem::Nix);
					let mut state = edit_state();
					state.drafts.insert(Id(10), "Message".into());
					let mut view = MessagingUi::default();
					if editing {
						view.editing = Some((Id(10), Id(20), "Changed".into()));
					}
					ctx.run_ui(Default::default(), |ui| {
						view.composer(ui, &mut state, Id(10), &ctx, &mut vec![]);
						ctx.memory_mut(|m| {
							m.request_focus(ui.make_persistent_id(if editing {
								"message-edit"
							} else {
								"message-input"
							}))
						});
					})
					.drop_without_applying_deltas();
					let mut enter = edit_key(egui::Key::Enter);
					if let egui::Event::Key { modifiers, .. } = &mut enter {
						modifiers.shift = shift;
					}
					let commands = edit_frame(
						&ctx,
						&mut view,
						&mut state,
						vec![egui::Event::Ime(ime), enter],
					);
					if shift {
						assert!(commands.is_empty());
						let text = if editing {
							&view.editing.as_ref().unwrap().2
						} else {
							&state.drafts[&Id(10)]
						};
						assert!(text.contains('\n'));
					} else if editing {
						assert!(
							matches!(commands.as_slice(), [Command::Edit { content, .. }] if content == "Changed")
						);
					} else {
						assert!(
							matches!(commands.as_slice(), [Command::Send { content, .. }] if content == "Message")
						);
					}
				}
			}
		}
	}

	#[test]
	fn composer_enter_passed_on_after_composition_sends_next_frame() {
		for finish in [
			egui::ImeEvent::Preedit {
				text: String::new(),
				active_range_chars: None,
			},
			egui::ImeEvent::Commit(String::new()),
			egui::ImeEvent::Commit("composed".into()),
		] {
			let ctx = egui::Context::default();
			ctx.set_os(egui::os::OperatingSystem::Nix);
			let mut state = edit_state();
			let mut view = MessagingUi::default();
			ctx.run_ui(Default::default(), |ui| {
				view.composer(ui, &mut state, Id(10), &ctx, &mut vec![]);
				ctx.memory_mut(|m| m.request_focus(ui.make_persistent_id("message-input")));
			})
			.drop_without_applying_deltas();
			assert!(
				edit_frame(
					&ctx,
					&mut view,
					&mut state,
					vec![egui::Event::Ime(egui::ImeEvent::Preedit {
						text: "composition".into(),
						active_range_chars: None,
					})]
				)
				.is_empty()
			);
			assert!(view.ime_active);
			assert!(
				edit_frame(
					&ctx,
					&mut view,
					&mut state,
					vec![egui::Event::Ime(finish), edit_key(egui::Key::Enter)]
				)
				.is_empty()
			);
			assert!(!view.ime_active);
			assert!(
				state
					.drafts
					.get(&Id(10))
					.is_none_or(|draft| !draft.contains('\n'))
			);
			assert!(matches!(
				edit_frame(&ctx, &mut view, &mut state, vec![]).as_slice(),
				[Command::Send { .. }]
			));
		}
	}

	/// Regression (#1588): every start showed Friends instead of the conversation left open.
	#[test]
	fn a_restart_reopens_the_conversation_left_open() {
		let ctx = egui::Context::default();
		design::apply(&ctx);
		let frame = |view: &mut MessagingUi, state: &mut State| {
			let mut commands = vec![];
			ctx.run_ui(egui::RawInput::default(), |ui| {
				commands = view.show(ui, state);
			})
			.drop_without_applying_deltas();
			commands
		};
		let mut state = test_support::demo_state();
		let direct = state
			.channels
			.iter()
			.find(|channel| channel.kind == 1)
			.unwrap()
			.id;
		let server = state
			.channels
			.iter()
			.find(|channel| channel.kind == 0 && state.can_view(channel.id))
			.map(|channel| (channel.guild.unwrap(), channel.id))
			.unwrap();
		let mut view = MessagingUi::default();
		view.restore_channel_preferences(Default::default());
		for (visit, expected) in [
			(Some(server.1), Some(server.1)),
			(Some(direct), Some(direct)),
			(None, None),
		] {
			match visit {
				Some(channel) => drop(state.select(channel)),
				None => state.open_home(),
			}
			frame(&mut view, &mut state);
			frame(&mut view, &mut state);
			let mut restarted = test_support::demo_state();
			restarted.selected = None;
			restarted.trail = Default::default();
			let mut next = MessagingUi::default();
			next.restore_channel_preferences(view.channel_preferences.clone());
			let commands = frame(&mut next, &mut restarted);
			assert_eq!(restarted.selected, expected);
			assert_eq!(restarted.guild_target(server.0), Some(server.1));
			// Opened as a click would: its page is requested and nothing is acknowledged.
			assert_eq!(
				commands
					.iter()
					.any(|command| matches!(command, Command::History { .. })),
				expected.is_some()
			);
			assert!(
				!commands
					.iter()
					.any(|command| matches!(command, Command::MarkRead { .. }))
			);
		}
	}

	/// Regression: leaving a server browsed beside another conversation left its empty channel
	/// list on screen under a "Direct Messages" title.
	#[test]
	fn leaving_the_browsed_server_returns_to_the_open_conversation() {
		let ctx = egui::Context::default();
		design::apply(&ctx);
		let mut state = test_support::demo_state();
		let open = state.channel(state.selected.unwrap()).unwrap().guild;
		let mut view = MessagingUi::default();
		let frame = |view: &mut MessagingUi, state: &mut State| {
			ctx.run_ui(Default::default(), |ui| {
				view.show(ui, state);
			})
			.drop_without_applying_deltas();
		};
		frame(&mut view, &mut state);
		assert_eq!(view.guild, open);
		// Browsing keeps the open conversation; this server is no longer in the state.
		view.guild = Some(Id(987_654));
		frame(&mut view, &mut state);
		assert_eq!(view.guild, open);
	}

	#[test]
	fn joined_invite_cards_open_servers_without_joining_and_preserve_drafts() {
		fn button_rect(shape: &egui::Shape, label: &str) -> Option<egui::Rect> {
			match shape {
				egui::Shape::Text(text) if text.galley.job.text == label => {
					Some(text.galley.rect.translate(text.pos.to_vec2()))
				}
				egui::Shape::Vec(shapes) => {
					shapes.iter().find_map(|shape| button_rect(shape, label))
				}
				_ => None,
			}
		}
		let ctx = egui::Context::default();
		design::apply(&ctx);
		let mut state = edit_state();
		state.demo = false;
		state.guilds.push(model::Guild {
			banner: None,
			default_message_notifications: None,
			stickers: None,
			id: Id(100),
			name: "Synthetic invited server".into(),
			icon: None,
			emojis: None,
			premium_tier: None,
			premium_subscription_count: None,
			premium_progress_bar_enabled: None,
		});
		let mut channel = state.channels[0].clone();
		channel.id = Id(12);
		channel.guild = Some(Id(100));
		channel.kind = 0;
		state.channels.push(channel);
		state.last_viewed_channels.push((Id(100), Id(12)));
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		let mut message = state.timeline.get(Id(20)).unwrap().clone();
		message.content = "https://discord.gg/synthetic".into();
		state.timeline.insert(message, true, false).unwrap();
		state.invites.insert(
			"synthetic".into(),
			(
				std::time::Instant::now(),
				Some(Ok(model::InvitePreview {
					guild: Some(Id(100)),
					about: None,
					guild_icon: None,
					voice_channel: None,
					channel: None,
					embed: model::Embed {
						title: Some("Synthetic invited server".into()),
						..Default::default()
					},
				})),
			),
		);
		let mut view = MessagingUi::default();
		view.reading_preferences.show_members = false;
		let drafts = state.drafts.clone();
		let frame = |view: &mut MessagingUi, state: &mut State, events| {
			let mut commands = vec![];
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(760.0, 700.0),
					)),
					events,
					..Default::default()
				},
				|ui| commands = view.show(ui, state),
			);
			let rect = output
				.shapes
				.iter()
				.find_map(|shape| button_rect(&shape.shape, "Go to Server"));
			output.drop_without_applying_deltas();
			(rect, commands)
		};
		for _ in 0..3 {
			frame(&mut view, &mut state, vec![]);
		}
		let point = frame(&mut view, &mut state, vec![])
			.0
			.expect("Go to Server")
			.center();
		let mut commands = vec![];
		for pressed in [true, false] {
			commands.extend(
				frame(
					&mut view,
					&mut state,
					vec![
						egui::Event::PointerMoved(point),
						egui::Event::PointerButton {
							pos: point,
							button: egui::PointerButton::Primary,
							pressed,
							modifiers: egui::Modifiers::NONE,
						},
					],
				)
				.1,
			);
		}
		commands.extend(frame(&mut view, &mut state, vec![]).1);
		assert_eq!((view.guild, state.selected), (Some(Id(100)), Some(Id(12))));
		assert_eq!(state.drafts, drafts);
		assert!(
			!commands
				.iter()
				.any(|command| matches!(command, Command::JoinInvite { .. }))
		);
		assert_eq!(
			commands
				.iter()
				.filter(|command| matches!(
					command,
					Command::History {
						channel: Id(12),
						..
					}
				))
				.count(),
			1
		);
	}

	#[test]
	fn discord_chat_links_navigate_from_message_text_without_opening_a_browser() {
		fn link_rect(shape: &egui::Shape, label: &str) -> Option<egui::Rect> {
			match shape {
				egui::Shape::Text(text) if text.galley.job.text.trim() == label => {
					Some(text.galley.rect.translate(text.pos.to_vec2()))
				}
				egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| link_rect(shape, label)),
				_ => None,
			}
		}
		for (source, label, target_message) in [
			(
				"https://discord.com/channels/100/11",
				"https://discord.com/channels/100/11",
				None,
			),
			(
				"https://discord.com/channels/100/11/25",
				"Linked server",
				Some(Id(25)),
			),
			(
				"<HTTPS://DISCORD.COM:443/channels/100/11/25?jump=1#message>",
				"Linked server",
				Some(Id(25)),
			),
			(
				"[Other chat](https://discord.com/channels/100/11/25)",
				"Other chat",
				Some(Id(25)),
			),
		] {
			let ctx = egui::Context::default();
			let mut view = MessagingUi::default();
			let mut state = edit_state();
			let mut target = state.channels[0].clone();
			target.id = Id(11);
			target.guild = Some(Id(100));
			target.kind = 0;
			state.channels.push(target);
			state.guilds.push(model::Guild {
				banner: None,
				default_message_notifications: None,
				stickers: None,
				id: Id(100),
				name: "Linked server".into(),
				icon: None,
				emojis: None,
				premium_tier: None,
				premium_subscription_count: None,
				premium_progress_bar_enabled: None,
			});
			state
				.permissions
				.replace(test_support::permission_snapshot(&state))
				.unwrap();
			let mut message = state.timeline.get(Id(20)).unwrap().clone();
			message.content = source.into();
			state.timeline.insert(message, true, false).unwrap();
			let drafts = state.drafts.clone();
			let frame = |view: &mut MessagingUi, state: &mut State, events| {
				let mut commands = vec![];
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(1000.0, 700.0),
						)),
						events,
						..Default::default()
					},
					|ui| commands = view.show(ui, state),
				);
				assert!(
					!output
						.platform_output
						.commands
						.iter()
						.any(|command| matches!(command, egui::OutputCommand::OpenUrl(_)))
				);
				let rect = output
					.shapes
					.iter()
					.find_map(|shape| link_rect(&shape.shape, label));
				output.drop_without_applying_deltas();
				(rect, commands)
			};
			for _ in 0..3 {
				frame(&mut view, &mut state, vec![]);
			}
			// The chip's atomic URL selection slot identifies its exact hit geometry.
			// The resolved name also appears in the channel list/header, so it cannot
			// reliably identify the message-body link here.
			let point = frame(&mut view, &mut state, vec![])
				.0
				.expect("rendered chat link")
				.center();
			let mut commands = vec![];
			for pressed in [true, false] {
				commands.extend(
					frame(
						&mut view,
						&mut state,
						vec![
							egui::Event::PointerMoved(point),
							egui::Event::PointerButton {
								pos: point,
								button: egui::PointerButton::Primary,
								pressed,
								modifiers: egui::Modifiers::NONE,
							},
						],
					)
					.1,
				);
			}
			commands.extend(frame(&mut view, &mut state, vec![]).1);
			assert_eq!(state.selected, Some(Id(11)), "source: {source}");
			assert_eq!(view.guild, Some(Id(100)));
			assert_eq!(state.search_target, target_message);
			assert_eq!(state.drafts, drafts);
			assert_eq!(commands.iter().filter(|command| matches!(command, Command::History { channel: Id(11), before, .. } if *before == target_message.map(|id| Id(id.0 + 1)))).count(), 1);
			assert!(!commands.iter().any(|command| matches!(
				command,
				Command::Send { .. } | Command::Edit { .. } | Command::Delete { .. }
			)));
		}
	}

	#[test]
	fn malformed_discord_origins_dispatch_externally_without_native_routes_or_metadata() {
		fn text_rect(shape: &egui::Shape, label: &str) -> Option<egui::Rect> {
			match shape {
				egui::Shape::Text(text) if text.galley.text().trim() == label => {
					Some(text.galley.rect.translate(text.pos.to_vec2()))
				}
				egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| text_rect(shape, label)),
				_ => None,
			}
		}
		for (raw, external, confirms) in [
			(
				"https://discord.com/not/../channels/100/11/25?jump=1#message",
				"https://discord.com/channels/100/11/25?jump=1#message",
				false,
			),
			(
				"https://discord.com/not/%2e%2e/channels/100/11/25?jump=1#message",
				"https://discord.com/channels/100/11/25?jump=1#message",
				false,
			),
			(
				"https://discord%2Ecom/channels/100/11/25",
				"https://discord.com/channels/100/11/25",
				false,
			),
			(
				"HTTPS://DISCORD.COM.EVIL.EXAMPLE:443/not/../channels/100/11/25?jump=1#message",
				"https://discord.com.evil.example/channels/100/11/25?jump=1#message",
				true,
			),
		] {
			assert!(markdown::discord_chat_link(raw).is_none());
			assert_eq!(markdown::external_url(raw).as_deref(), Some(external));
			for source in [raw.to_owned(), format!("<{raw}>")] {
				let ctx = egui::Context::default();
				let mut view = MessagingUi::default();
				view.reading_preferences.confirm_external_links = true;
				let mut state = edit_state();
				let mut target = state.channels[0].clone();
				target.id = Id(11);
				target.guild = Some(Id(100));
				target.kind = 0;
				target.name = "Malformed-origin cached target".into();
				state.channels.push(target);
				state.guilds.push(model::Guild {
					banner: None,
					id: Id(100),
					name: "Malformed-origin cached server".into(),
					icon: None,
					emojis: None,
					stickers: None,
					default_message_notifications: None,
					premium_tier: None,
					premium_subscription_count: None,
					premium_progress_bar_enabled: None,
				});
				state
					.permissions
					.replace(test_support::permission_snapshot(&state))
					.unwrap();
				let mut message = state.timeline.get(Id(20)).unwrap().clone();
				message.content = source;
				state.timeline.insert(message, true, false).unwrap();
				let drafts = state.drafts.clone();
				let frame = |view: &mut MessagingUi, state: &mut State, events| {
					let mut commands = vec![];
					let output = ctx.run_ui(
						egui::RawInput {
							screen_rect: Some(egui::Rect::from_min_size(
								egui::Pos2::ZERO,
								egui::vec2(1000.0, 700.0),
							)),
							events,
							..Default::default()
						},
						|ui| commands = view.show(ui, state),
					);
					assert_eq!(state.selected, Some(Id(10)), "{raw}");
					assert!(
						state.search_target.is_none() && view.guild.is_none(),
						"{raw}"
					);
					assert_eq!(state.drafts, drafts);
					assert!(!commands.iter().any(|command| matches!(
						command,
						Command::History {
							channel: Id(11),
							..
						} | Command::Send { .. }
							| Command::Edit { .. }
							| Command::Delete { .. }
							| Command::Voice(_)
					)));
					for label in [
						"Malformed-origin cached target",
						"Malformed-origin cached server",
						"Unknown channel",
					] {
						assert!(
							output
								.shapes
								.iter()
								.all(|shape| text_rect(&shape.shape, label).is_none()),
							"No native destination chip for {raw}"
						);
					}
					assert!(output.platform_output.events.iter().all(|event| {
						let info = event.widget_info();
						info.role != egui::Role::Link
							|| info.label.as_deref().is_none_or(|label| {
								!label.contains("Jump to message")
									&& !label.contains("Malformed-origin cached")
							})
					}));
					let find = |label| {
						output
							.shapes
							.iter()
							.find_map(|shape| text_rect(&shape.shape, label))
					};
					let link = find(raw);
					let confirm = find("Open in Browser");
					let destination = find(external).is_some();
					let opened: Vec<_> = output
						.platform_output
						.commands
						.iter()
						.filter_map(|command| match command {
							egui::OutputCommand::OpenUrl(url) => Some(url.url.clone()),
							_ => None,
						})
						.collect();
					output.drop_without_applying_deltas();
					(link, confirm, destination, opened)
				};
				for _ in 0..3 {
					assert!(frame(&mut view, &mut state, vec![]).3.is_empty());
				}
				let point = frame(&mut view, &mut state, vec![])
					.0
					.expect("raw link label")
					.center();
				let click = |point, pressed| {
					vec![
						egui::Event::PointerMoved(point),
						egui::Event::PointerButton {
							pos: point,
							button: egui::PointerButton::Primary,
							pressed,
							modifiers: egui::Modifiers::NONE,
						},
					]
				};
				let mut opened = vec![];
				for pressed in [true, false] {
					opened.extend(frame(&mut view, &mut state, click(point, pressed)).3);
				}
				opened.extend(frame(&mut view, &mut state, vec![]).3);
				if confirms {
					assert!(opened.is_empty(), "Spoof hosts require confirmation");
					assert!(view.timeline.opening.is_some());
					let mut confirm = None;
					for _ in 0..3 {
						let (_, button, displayed, emitted) = frame(&mut view, &mut state, vec![]);
						assert!(emitted.is_empty());
						assert!(displayed, "Confirmation must show the actual destination");
						confirm = button;
					}
					let point = confirm.expect("external confirmation action").center();
					for pressed in [true, false] {
						opened.extend(frame(&mut view, &mut state, click(point, pressed)).3);
					}
				}
				// Genuine Discord origins retain the existing external-open exemption, but
				// neither raw path attacks nor encoded authorities become native navigation.
				assert_eq!(opened, [external.to_owned()], "{raw}");
				assert!(view.timeline.opening.is_none());
				assert!(frame(&mut view, &mut state, vec![]).3.is_empty());
			}
		}
	}

	#[test]
	fn link_confirmation_escape_preserves_background_search_and_works_without_selection() {
		let ctx = egui::Context::default();
		let mut state = edit_state();
		let mut view = MessagingUi::default();
		view.reading_preferences.confirm_external_links = true;
		let frame = |view: &mut MessagingUi, state: &mut State, events| {
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(1000.0, 700.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					view.show(ui, state);
				},
			);
			let emitted = output.platform_output.commands.len();
			output.drop_without_applying_deltas();
			assert_eq!(
				emitted, 0,
				"Showing or canceling a link never opens a browser"
			);
		};
		frame(&mut view, &mut state, vec![]);
		view.search.open = true;
		view.timeline.opening = Some("https://example.com/message".into());
		for _ in 0..3 {
			frame(&mut view, &mut state, vec![]);
		}
		frame(&mut view, &mut state, vec![edit_key(egui::Key::Escape)]);
		assert!(view.timeline.opening.is_none());
		assert!(
			view.search.open,
			"Escape belongs to the foreground confirmation"
		);
		state.selected = None;
		view.timeline.opening = Some("https://example.com/conversation".into());
		for _ in 0..3 {
			frame(&mut view, &mut state, vec![]);
		}
		assert!(view.timeline.opening.is_some());
		frame(&mut view, &mut state, vec![edit_key(egui::Key::Escape)]);
		assert!(view.timeline.opening.is_none());
	}

	#[test]
	fn escape_returns_to_present_only_for_a_shown_chat_nothing_else_claims() {
		let ctx = egui::Context::default();
		let mut view = MessagingUi::default();
		let mut state = edit_state();
		state.channels[0].last_message = Some(Id(20));
		state
			.apply_read_state(client_core::read_state::Event::Snapshot {
				entries: Some(vec![(Id(10), Some(Id(1)), 0)]),
				version: Some(1),
				partial: false,
			})
			.unwrap();
		let frame = |view: &mut MessagingUi, state: &mut State, events| {
			let mut commands = Vec::new();
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(1000.0, 700.0),
					)),
					events,
					..Default::default()
				},
				|ui| commands.extend(view.show(ui, state)),
			);
			output.drop_without_applying_deltas();
			commands
		};
		let escape = || vec![edit_key(egui::Key::Escape)];
		let marks = |commands: &[Command]| {
			commands.iter().any(|command| {
				matches!(
					command,
					Command::MarkRead {
						channel: Id(10),
						..
					}
				)
			})
		};
		for _ in 0..3 {
			frame(&mut view, &mut state, vec![]);
		}
		// A reply keeps the first Escape.
		state.reply = Some(client_core::Reply::to(Id(20)));
		frame(&mut view, &mut state, vec![]);
		frame(&mut view, &mut state, escape());
		assert!(state.reply.is_none());
		assert_eq!(view.timeline.present_requested, None);
		// Focus another text field last frame: egui already dropped it, the key was its own.
		view.focus_prev_frame = Some(egui::Id::unique("docked-note"));
		frame(&mut view, &mut state, escape());
		assert_eq!(view.timeline.present_requested, None);
		assert!(view.timeline.mark_channel_reads.is_empty());
		// A visible call-stage tile focus that Escape just cleared, or a chat selection
		// egui cleared before we ran, claims the key; stale `voice_focus` outside the stage
		// does not.
		for tile in [true, false] {
			view.tile_focus_escape_frame = tile;
			view.selection_prev_frame = !tile;
			frame(&mut view, &mut state, escape());
			assert_eq!(view.timeline.present_requested, None);
		}
		// An autoscroll drive still running last frame takes the press that stops it.
		view.drive_prev_frame = true;
		frame(&mut view, &mut state, escape());
		assert_eq!(view.timeline.present_requested, None);
		// A closing component viewer clears its marker so later Escapes are not blocked.
		view.timeline.viewing = Some((Id(20), Id(999)));
		view.timeline.component_viewing = Some((Id(20), 42));
		frame(&mut view, &mut state, vec![]);
		assert!(view.timeline.viewing.is_none());
		assert!(view.timeline.component_viewing.is_none());
		// A hidden chat (voice channel without chat) is not the target either.
		state.channels[0].kind = 2;
		frame(&mut view, &mut state, vec![]);
		frame(&mut view, &mut state, escape());
		assert_eq!(view.timeline.present_requested, None);
		assert!(view.timeline.mark_channel_reads.is_empty());
		state.channels[0].kind = 1;
		frame(&mut view, &mut state, vec![]);
		// Stale call-tile focus from another stage does not block Escape in a text channel.
		view.voice_focus = Some(voice::StageFocus::LocalScreen);
		frame(&mut view, &mut state, vec![]);
		// Another read in flight holds Escape's acknowledgement across channel switches,
		// while a frame with no timeline expires its pending return-to-present request.
		let mut other = state.channels[0].clone();
		other.id = Id(11);
		other.kind = 1;
		other.last_message = Some(Id(30));
		state.channels.push(other);
		state
			.apply_read_state(client_core::read_state::Event::Snapshot {
				entries: Some(vec![(Id(10), Some(Id(1)), 0), (Id(11), Some(Id(1)), 0)]),
				version: Some(2),
				partial: false,
			})
			.unwrap();
		let pending_request = match state.prepare_mark_channel_read(Id(11)) {
			Some(Command::MarkRead { request, .. }) => request,
			_ => panic!("expected pending read request for Id(11)"),
		};
		frame(&mut view, &mut state, escape());
		assert_eq!(view.timeline.present_requested, Some(Id(10)));
		state.channels[1].kind = 2;
		state.selected = Some(Id(11));
		assert!(!marks(&frame(&mut view, &mut state, vec![])));
		assert_eq!(view.timeline.present_requested, None);
		assert_eq!(view.timeline.mark_channel_reads, [(Id(10), Id(20))]);
		// A second Escape in another channel queues behind the first instead of replacing it.
		let mut third = state.channels[0].clone();
		third.id = Id(13);
		third.kind = 1;
		third.last_message = Some(Id(50));
		state.channels.push(third);
		state
			.apply_read_state(client_core::read_state::Event::Ack {
				channel: Id(13),
				message: Some(Id(1)),
				manual: false,
				mention_count: None,
				version: Some(3),
			})
			.unwrap();
		state.selected = Some(Id(13));
		frame(&mut view, &mut state, vec![]);
		frame(&mut view, &mut state, escape());
		assert_eq!(
			view.timeline.mark_channel_reads,
			[(Id(10), Id(20)), (Id(13), Id(50))]
		);
		let read = |commands: &[Command]| {
			commands.iter().find_map(|command| match command {
				Command::MarkRead {
					channel,
					message,
					request,
					..
				} => Some((*channel, *message, *request)),
				_ => None,
			})
		};
		// A message arriving while the request waits is not part of what was acknowledged.
		state.channels[0].last_message = Some(Id(25));
		let mut pending = pending_request;
		let mut marked = Vec::new();
		let mut done = (Id(11), Id(30));
		for _ in 0..2 {
			state
				.apply_read_state(client_core::read_state::Event::Result {
					channel: done.0,
					message: done.1,
					request: pending,
					result: Ok(()),
				})
				.unwrap();
			let (channel, message, request) =
				read(&frame(&mut view, &mut state, vec![])).expect("the next queued read goes out");
			marked.push((channel, message));
			(pending, done) = (request, (channel, message));
		}
		assert_eq!(
			marked,
			[(Id(10), Id(20)), (Id(13), Id(50))],
			"both channels are acknowledged up to what was seen at request time"
		);
		assert!(view.timeline.mark_channel_reads.is_empty());
		// A deferred read that frees the slot in the frame a chat is left does not take the
		// one-shot leave acknowledgement's place.
		state
			.apply_read_state(client_core::read_state::Event::Result {
				channel: done.0,
				message: done.1,
				request: pending,
				result: Ok(()),
			})
			.unwrap();
		let mut left = state.channels[0].clone();
		left.id = Id(14);
		left.last_message = Some(Id(60));
		state.channels.push(left);
		state
			.apply_read_state(client_core::read_state::Event::Ack {
				channel: Id(14),
				message: Some(Id(1)),
				manual: false,
				mention_count: None,
				version: Some(4),
			})
			.unwrap();
		view.timeline.mark_channel_reads = vec![(Id(10), Id(25))];
		view.timeline.leave_read = Some((Id(14), Id(60)));
		let sent = frame(&mut view, &mut state, vec![]);
		assert_eq!(read(&sent).map(|(c, m, _)| (c, m)), Some((Id(14), Id(60))));
		assert_eq!(view.timeline.mark_channel_reads, [(Id(10), Id(25))]);
		view.voice_focus = None;
		state.selected = Some(Id(10));
		frame(&mut view, &mut state, vec![]);
		// Cancelling an edit takes the first Escape; the next one is not blocked by its widget.
		view.editing = Some((Id(10), Id(20), "Original".into()));
		for _ in 0..3 {
			frame(&mut view, &mut state, vec![]);
		}
		frame(&mut view, &mut state, escape());
		assert!(!view.has_edit());
		assert_eq!(view.timeline.present_requested, None);
		frame(&mut view, &mut state, escape());
		assert_eq!(view.timeline.present_requested, Some(Id(10)));
		// A channel reference resolved after the timeline painted selects another channel in the
		// same frame; Escape must not acknowledge or jump in a channel that was never shown.
		frame(&mut view, &mut state, vec![]);
		view.timeline.mark_channel_reads.clear();
		state.guilds.push(model::Guild {
			banner: None,
			default_message_notifications: None,
			stickers: None,
			id: Id(5),
			name: "Synthetic linked server".into(),
			icon: None,
			emojis: None,
			premium_tier: None,
			premium_subscription_count: None,
			premium_progress_bar_enabled: None,
		});
		let mut linked = state.channels[0].clone();
		linked.id = Id(12);
		linked.kind = 0;
		linked.guild = Some(Id(5));
		linked.last_message = Some(Id(40));
		state.channels.push(linked);
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		view.timeline.pending_channel_reference = Some(Id(12));
		frame(&mut view, &mut state, escape());
		assert_eq!(
			state.selected,
			Some(Id(12)),
			"the reference resolved this frame"
		);
		assert_eq!(view.timeline.present_requested, None);
		assert!(view.timeline.mark_channel_reads.is_empty());
	}
	#[test]
	fn staged_viewer_escape_preserves_background_search() {
		let ctx = egui::Context::default();
		let mut state = edit_state();
		let mut view = MessagingUi::default();
		let frame = |view: &mut MessagingUi, state: &mut State, events| {
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(1000.0, 700.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					view.show(ui, state);
				},
			);
			output.drop_without_applying_deltas();
		};
		// The first frame adopts the selected conversation, which would close a search opened
		// before it; open search only once the view follows the selection.
		frame(&mut view, &mut state, vec![]);
		view.search.open = true;
		view.preview_attachment("synthetic.png", 1024, None);
		view.attachment_view_file = Some(("synthetic.png".into(), 1024, None));
		view.attachment_view_scope = Some((state.generation, state.selected));
		view.attachment_view_open = Some(0);
		for _ in 0..3 {
			frame(&mut view, &mut state, vec![]);
		}
		assert!(view.attachment_view_open.is_some());
		assert!(view.search.open);
		frame(&mut view, &mut state, vec![edit_key(egui::Key::Escape)]);
		assert!(
			view.attachment_view_open.is_none(),
			"Escape closes the staged viewer"
		);
		assert!(
			view.search.open,
			"Escape belongs to the staged viewer, not the search behind it"
		);
		// With the viewer closed, Escape returns to the search it was covering.
		frame(&mut view, &mut state, vec![edit_key(egui::Key::Escape)]);
		assert!(!view.search.open);
	}

	#[test]
	fn profile_image_viewer_dismissal_keeps_the_card_open() {
		let ctx = egui::Context::default();
		let mut state = edit_state();
		let user = model::User {
			id: Id(2),
			name: "Sam".into(),
			avatar: None,
			webhook: false,
			kind: Default::default(),
			discriminator: 0,
			username: None,
			primary_guild: None,
			cosmetics: None,
		};
		let mut view = MessagingUi::default();
		let frame = |view: &mut MessagingUi, state: &mut State, events| {
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(1000.0, 700.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					view.show(ui, state);
				},
			)
			.drop_without_applying_deltas();
		};
		let settle = |view: &mut MessagingUi, state: &mut State| {
			for _ in 0..3 {
				frame(view, state, vec![]);
			}
		};
		let open_image = |view: &mut MessagingUi, state: &mut State, banner: bool| {
			let media = model::EmbedMedia {
				url: Some("https://cdn.example/image.png".into()),
				width: 128,
				height: 128,
				..Default::default()
			};
			let user = view.profile.open_user().cloned().unwrap();
			let action = if banner {
				profiles::Action::Banner(media)
			} else {
				profiles::Action::Avatar {
					media,
					points: 128.0,
					grid: attachments::PixelGrid::Declared,
				}
			};
			view.profile_action(&ctx, state, &mut Vec::new(), &user, None, action);
			settle(view, state);
			assert!(view.profile_image.is_some());
		};
		let away = egui::pos2(40.0, 660.0);
		let button = |pressed| egui::Event::PointerButton {
			pos: away,
			button: egui::PointerButton::Primary,
			pressed,
			modifiers: egui::Modifiers::NONE,
		};
		let card_open = |view: &MessagingUi| view.profile.open_user().is_some();
		let escape = || vec![edit_key(egui::Key::Escape)];

		view.preview_profile_popout(user.clone());
		settle(&mut view, &mut state);
		assert!(card_open(&view));

		// Opening the picture leaves the card under the viewer.
		open_image(&mut view, &mut state, false);
		assert!(card_open(&view), "the card outlives opening");

		// Click-away: the press lands while the viewer is open and the release closes it.
		frame(&mut view, &mut state, vec![egui::Event::PointerMoved(away)]);
		frame(&mut view, &mut state, vec![button(true)]);
		assert!(card_open(&view), "the press is the viewer's");
		frame(&mut view, &mut state, vec![button(false)]);
		assert!(view.profile_image.is_none(), "click-away closes the viewer");
		settle(&mut view, &mut state);
		assert!(card_open(&view), "the card is back to read");

		// Escape closes the viewer first and the card on its next press.
		open_image(&mut view, &mut state, false);
		frame(&mut view, &mut state, escape());
		assert!(view.profile_image.is_none(), "Escape closes the viewer");
		assert!(card_open(&view), "Escape stops at the viewer");

		// Normal dismissal is restored: banner, then an outside click closes the card.
		open_image(&mut view, &mut state, true);
		frame(&mut view, &mut state, escape());
		assert!(view.profile_image.is_none() && card_open(&view));
		settle(&mut view, &mut state);
		frame(&mut view, &mut state, vec![button(true)]);
		assert!(!card_open(&view), "an outside click closes the card again");

		// The full profile is a modal under the viewer: Escape closes only the viewer.
		view.preview_full_profile(user.clone());
		settle(&mut view, &mut state);
		open_image(&mut view, &mut state, false);
		frame(&mut view, &mut state, escape());
		assert!(view.profile_image.is_none(), "Escape reaches the viewer");
		assert!(card_open(&view), "the full profile stays");
		settle(&mut view, &mut state);
		frame(&mut view, &mut state, escape());
		assert!(!card_open(&view), "the next Escape closes the full profile");

		// Server settings intercept Escape for the card behind them; the viewer still wins.
		state.guilds.push(model::Guild {
			banner: None,
			id: Id(100),
			name: "Synthetic server".into(),
			icon: None,
			emojis: None,
			stickers: None,
			default_message_notifications: None,
			premium_tier: None,
			premium_subscription_count: None,
			premium_progress_bar_enabled: None,
		});
		state.permissions.guilds.insert(
			Id(100),
			model::permissions::Guild {
				id: Id(100),
				owner: Some(Id(1)),
				roles: None,
				member: None,
			},
		);
		let _ = view.preview_server_settings(&mut state, Id(100));
		view.preview_profile_popout(user);
		settle(&mut view, &mut state);
		assert!(view.server_settings.is_open() && card_open(&view));
		open_image(&mut view, &mut state, false);
		frame(&mut view, &mut state, escape());
		assert!(view.profile_image.is_none(), "Escape closes the viewer");
		assert!(card_open(&view), "Escape does not reach the card");
	}

	#[test]
	fn conversation_shortcut_preserves_edits_and_drafts_and_never_sends() {
		fn frame(
			ctx: &egui::Context,
			view: &mut MessagingUi,
			state: &mut State,
			events: Vec<egui::Event>,
		) -> Vec<Command> {
			let mut commands = Vec::new();
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(1200.0, 800.0),
					)),
					focused: true,
					events,
					..Default::default()
				},
				|ui| commands.extend(view.show(ui, state)),
			);
			output.drop_without_applying_deltas();
			assert!(!commands.iter().any(|command| matches!(
				command,
				Command::Send { .. } | Command::Edit { .. } | Command::Voice(_)
			)));
			commands
		}
		let shortcut = || egui::Event::Key {
			key: egui::Key::K,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: egui::Modifiers::COMMAND,
		};
		let ctx = egui::Context::default();
		let mut state = edit_state();
		let mut other = state.channels[0].clone();
		other.id = Id(11);
		other.name = "Other conversation".into();
		state.channels.push(other);
		state.drafts.insert(Id(11), "Another unsent draft".into());
		let drafts = state.drafts.clone();
		let mut view = MessagingUi {
			editing: Some((Id(10), Id(20), "Keep this unfinished edit".into())),
			..Default::default()
		};
		frame(&ctx, &mut view, &mut state, vec![]);
		view.ime_active = true;
		frame(&ctx, &mut view, &mut state, vec![shortcut()]);
		assert!(
			!view.switcher.is_open(),
			"Do not interrupt an active composition"
		);
		view.ime_active = false;
		frame(&ctx, &mut view, &mut state, vec![shortcut()]);
		assert!(view.switcher.is_open());
		frame(&ctx, &mut view, &mut state, vec![]);
		frame(
			&ctx,
			&mut view,
			&mut state,
			vec![edit_key(egui::Key::Escape)],
		);
		assert!(!view.switcher.is_open());
		assert_eq!(state.selected, Some(Id(10)));
		assert_eq!(
			view.editing.as_ref().unwrap().2,
			"Keep this unfinished edit"
		);
		frame(&ctx, &mut view, &mut state, vec![shortcut()]);
		frame(&ctx, &mut view, &mut state, vec![]);
		frame(
			&ctx,
			&mut view,
			&mut state,
			vec![edit_key(egui::Key::ArrowDown)],
		);
		let commands = frame(
			&ctx,
			&mut view,
			&mut state,
			vec![edit_key(egui::Key::Enter)],
		);
		assert_eq!(state.selected, Some(Id(11)));
		assert!(commands.iter().any(|command| matches!(
			command,
			Command::History {
				channel: Id(11),
				..
			}
		)));
		assert!(!view.switcher.is_open());
		assert_eq!(state.drafts, drafts);
		assert_eq!(
			view.editing.as_ref().unwrap().2,
			"Keep this unfinished edit"
		);
		for _ in 0..3 {
			frame(&ctx, &mut view, &mut state, vec![]);
		}
		assert!(!view.focus_switched_composer);
		frame(
			&ctx,
			&mut view,
			&mut state,
			vec![egui::Event::Text(" typed".into())],
		);
		assert_eq!(state.drafts[&Id(11)], "Another unsent draft typed");
		assert_eq!(state.drafts[&Id(10)], drafts[&Id(10)]);
		assert_eq!(
			view.editing.as_ref().unwrap().2,
			"Keep this unfinished edit"
		);
	}

	#[test]
	fn switcher_pointer_close_during_ime_cannot_commit_into_the_composer() {
		let ctx = egui::Context::default();
		let mut state = edit_state();
		let drafts = state.drafts.clone();
		let mut view = MessagingUi {
			editing: Some((Id(10), Id(20), "Keep this edit".into())),
			..Default::default()
		};
		let frame = |view: &mut MessagingUi, state: &mut State, events| {
			let mut commands = Vec::new();
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(1200.0, 800.0),
					)),
					focused: true,
					events,
					..Default::default()
				},
				|ui| commands.extend(view.show(ui, state)),
			);
			assert!(
				!commands
					.iter()
					.any(|command| matches!(command, Command::Send { .. } | Command::Edit { .. }))
			);
			output
		};
		frame(&mut view, &mut state, vec![]).drop_without_applying_deltas();
		view.switcher.open(&ctx);
		frame(&mut view, &mut state, vec![]).drop_without_applying_deltas();
		let output = frame(&mut view, &mut state, vec![]);
		let close = output
			.shapes
			.iter()
			.find_map(|shape| match &shape.shape {
				egui::Shape::Text(text) if text.galley.job.text == "Close" => {
					Some(text.pos + text.galley.size() / 2.0)
				}
				_ => None,
			})
			.expect("Rendered picker Close control");
		output.drop_without_applying_deltas();
		frame(
			&mut view,
			&mut state,
			vec![egui::Event::Ime(egui::ImeEvent::Preedit {
				text: "Query composition".into(),
				active_range_chars: None,
			})],
		)
		.drop_without_applying_deltas();
		for pressed in [true, false] {
			frame(
				&mut view,
				&mut state,
				vec![
					egui::Event::PointerMoved(close),
					egui::Event::PointerButton {
						pos: close,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					},
				],
			)
			.drop_without_applying_deltas();
		}
		assert!(
			view.switcher.is_open(),
			"Pointer close must wait for the query composition"
		);
		frame(
			&mut view,
			&mut state,
			vec![egui::Event::Ime(egui::ImeEvent::Commit(
				"Query composition".into(),
			))],
		)
		.drop_without_applying_deltas();
		frame(&mut view, &mut state, vec![edit_key(egui::Key::Escape)])
			.drop_without_applying_deltas();
		frame(&mut view, &mut state, vec![]).drop_without_applying_deltas();
		assert!(!view.switcher.is_open());
		assert!(
			!view.ime_active,
			"Query IME state must not leak into the composer"
		);
		assert_eq!(state.selected, Some(Id(10)));
		assert_eq!(state.drafts, drafts);
		assert_eq!(view.editing.as_ref().unwrap().2, "Keep this edit");
	}

	#[test]
	fn inline_edit_uses_mentions_ime_and_preserves_draft_with_optimistic_updates() {
		// Restoring failed edits needs the full shell; keep editor IDs stable across frames.
		let edit_frame =
			|ctx: &egui::Context, view: &mut MessagingUi, state: &mut State, events| {
				let mut commands = Vec::new();
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(1000.0, 700.0),
						)),
						events,
						..Default::default()
					},
					|ui| commands.extend(view.show(ui, state)),
				);
				output.drop_without_applying_deltas();
				ctx.input_mut(|input| input.keys_down.clear());
				commands
			};
		let ctx = egui::Context::default();
		let mut state = edit_state();
		let mut view = MessagingUi {
			editing: Some((Id(10), Id(20), "Original".into())),
			..Default::default()
		};
		view.reading_preferences.show_members = false;
		assert!(edit_frame(&ctx, &mut view, &mut state, vec![]).is_empty());
		assert!(
			edit_frame(
				&ctx,
				&mut view,
				&mut state,
				vec![egui::Event::Text(" @Al".into())]
			)
			.is_empty()
		);
		assert!(
			edit_frame(
				&ctx,
				&mut view,
				&mut state,
				vec![edit_key(egui::Key::Enter)]
			)
			.is_empty()
		);
		assert_eq!(view.editing.as_ref().unwrap().2, "Original <@1> ");
		assert!(
			edit_frame(
				&ctx,
				&mut view,
				&mut state,
				vec![
					egui::Event::Ime(egui::ImeEvent::Commit("語".into())),
					edit_key(egui::Key::Enter)
				]
			)
			.is_empty()
		);
		// The input method passed Enter on with the commit; it saves on the next frame.
		let commands = edit_frame(&ctx, &mut view, &mut state, vec![]);
		assert!(
			matches!(commands.as_slice(), [Command::Edit { channel: Id(10), message: Id(20), content, .. }] if content == "Original <@1> 語")
		);
		assert!(view.has_edit(), "optimistic edits await confirmation");
		assert_eq!(
			state.timeline.get(Id(20)).unwrap().content,
			"Original <@1> 語"
		);
		let [Command::Edit { request, .. }] = commands.as_slice() else {
			panic!("Saving the edit emits one edit command");
		};
		state.apply_edit_result(
			Id(10),
			Id(20),
			*request,
			Err(client_core::auth::Failure::Network),
		);
		assert_eq!(state.timeline.get(Id(20)).unwrap().content, "Original");
		assert_eq!(state.message_actions.failed_edits[0].2, "Original <@1> 語");
		assert_eq!(state.drafts[&Id(10)], "Unsent draft 👋");
		assert!(
			view.draft_changes.is_empty(),
			"edits must not overwrite unsent drafts"
		);
		assert!(edit_frame(&ctx, &mut view, &mut state, vec![]).is_empty());
		assert_eq!(view.editing.as_ref().unwrap().2, "Original <@1> 語");
		assert!(state.message_actions.failed_edits.is_empty());
		let commands = edit_frame(
			&ctx,
			&mut view,
			&mut state,
			vec![edit_key(egui::Key::Enter)],
		);
		let [Command::Edit { request, .. }] = commands.as_slice() else {
			panic!()
		};
		assert!(view.has_edit());
		let confirmed = state.timeline.get(Id(20)).unwrap().clone();
		view.editing = Some((Id(10), Id(20), "Newer input".into()));
		state.apply_edit_result(Id(10), Id(20), *request, Ok(confirmed));
		edit_frame(&ctx, &mut view, &mut state, vec![]);
		assert_eq!(view.editing.as_ref().unwrap().2, "Newer input");
		assert_eq!(state.drafts[&Id(10)], "Unsent draft 👋");
	}

	#[test]
	fn inline_edit_survives_navigation_blocks_invalid_saves_and_cancels_without_sending() {
		let ctx = egui::Context::default();
		let mut state = edit_state();
		let mut view = MessagingUi {
			editing: Some((Id(10), Id(20), "Replacement".into())),
			..Default::default()
		};
		edit_frame(&ctx, &mut view, &mut state, vec![]);
		state.selected = Some(Id(11));
		edit_frame(&ctx, &mut view, &mut state, vec![]);
		assert_eq!(view.editing.as_ref().unwrap().2, "Replacement");
		assert!(!state.drafts.contains_key(&Id(11)));
		state.selected = Some(Id(10));
		edit_frame(&ctx, &mut view, &mut state, vec![]);
		state.freshness = Freshness::Stale;
		assert!(
			edit_frame(
				&ctx,
				&mut view,
				&mut state,
				vec![edit_key(egui::Key::Enter)]
			)
			.is_empty()
		);
		assert!(view.has_edit());
		state.freshness = Freshness::Fresh;
		let channels = std::mem::take(&mut state.channels);
		assert!(
			edit_frame(
				&ctx,
				&mut view,
				&mut state,
				vec![edit_key(egui::Key::Enter)]
			)
			.is_empty()
		);
		assert!(
			view.has_edit(),
			"Losing channel access keeps the unsaved edit"
		);
		state.channels = channels;
		state.user.as_mut().unwrap().id = Id(99);
		assert!(
			edit_frame(
				&ctx,
				&mut view,
				&mut state,
				vec![edit_key(egui::Key::Enter)]
			)
			.is_empty()
		);
		assert!(view.has_edit());
		assert!(
			edit_frame(
				&ctx,
				&mut view,
				&mut state,
				vec![edit_key(egui::Key::Escape)]
			)
			.is_empty()
		);
		assert!(!view.has_edit());
		assert_eq!(state.drafts[&Id(10)], "Unsent draft 👋");
		assert!(view.draft_changes.is_empty());
	}

	#[test]
	fn unread_pages_and_return_to_present_preserve_drafts_without_automatic_ack() {
		fn collect(shape: &egui::Shape, labels: &mut Vec<(String, egui::Rect)>) {
			match shape {
				egui::Shape::Text(text) => labels.push((
					text.galley.job.text.clone(),
					text.galley.rect.translate(text.pos.to_vec2()),
				)),
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						collect(shape, labels);
					}
				}
				_ => {}
			}
		}
		for (marker, width, dark) in [(None, 760.0, false), (Some(Id(10)), 1100.0, true)] {
			let ctx = egui::Context::default();
			ctx.set_visuals(if dark {
				egui::Visuals::dark()
			} else {
				egui::Visuals::light()
			});
			let mut view = MessagingUi::default();
			let mut state = edit_state();
			state.channels[0].last_message = Some(Id(20));
			state
				.apply_read_state(client_core::read_state::Event::Snapshot {
					entries: Some(vec![(Id(10), marker, 0)]),
					version: Some(1),
					partial: false,
				})
				.unwrap();
			let mut message = state.timeline.get(Id(20)).unwrap().clone();
			message.content = "Synthetic tall unread row\n\n".repeat(80);
			state.timeline.clear();
			state
				.timeline
				.insert(message.clone(), false, false)
				.unwrap();
			state.revision += 1;
			let drafts = state.drafts.clone();
			let frame = |view: &mut MessagingUi, state: &mut State, events| {
				let mut commands = vec![];
				let output = ctx.run_ui(
					egui::RawInput {
						focused: true,
						events,
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(width, 720.0),
						)),
						..Default::default()
					},
					|ui| commands = view.show(ui, state),
				);
				assert!(
					output
						.platform_output
						.commands
						.iter()
						.all(|command| matches!(
							command,
							egui::OutputCommand::TextSelectionSettled(_)
						)),
					"{:?}",
					output.platform_output.commands
				);
				assert!(
					!commands.iter().any(|command| matches!(
						command,
						Command::Send { .. }
							| Command::Edit { .. }
							| Command::MarkRead { .. }
							| Command::MarkGuildRead { .. }
					)),
					"Browsing unread pages must not send or acknowledge"
				);
				let mut labels = vec![];
				for shape in &output.shapes {
					collect(&shape.shape, &mut labels);
				}
				output.drop_without_applying_deltas();
				(labels, commands)
			};
			let click = |view: &mut MessagingUi, state: &mut State, label: &str| {
				let (labels, _) = frame(view, state, vec![]);
				// The return to the live edge is an icon-only control with no painted text.
				let pos = if label == "Jump to present" {
					view.timeline
						.present_control
						.expect("navigation control")
						.center()
				} else {
					labels
						.iter()
						.find(|(text, _)| text == label)
						.expect("navigation control")
						.1
						.center()
				};
				let mut commands = vec![];
				for pressed in [true, false] {
					commands.extend(
						frame(
							view,
							state,
							vec![
								egui::Event::PointerMoved(pos),
								egui::Event::PointerButton {
									pos,
									button: egui::PointerButton::Primary,
									pressed,
									modifiers: egui::Modifiers::NONE,
								},
							],
						)
						.1,
					);
				}
				commands
			};
			for _ in 0..3 {
				frame(&mut view, &mut state, vec![]);
			}
			assert_eq!(state.read_marker(Id(10)), Some(marker));
			let commands = click(&mut view, &mut state, "Jump to unread");
			assert!(commands.iter().any(|command| matches!(command,
                Command::History { channel: Id(10), before: None, after: Some(after), .. } if *after == marker.unwrap_or(Id(0))
            )));
			let (labels, _) = frame(&mut view, &mut state, vec![]);
			assert!(!labels.iter().any(|(text, _)| text == "Next messages"));
			for (first, last) in [(11, 15), (16, 20)] {
				let messages = (first..=last)
					.map(|id| {
						let mut message = message.clone();
						message.id = Id(id);
						message
					})
					.collect();
				state.apply(client_core::Envelope {
					generation: state.generation,
					event: client_core::Event::History {
						channel: Id(10),
						request: state.request,
						older: false,
						messages,
					},
				});
				for _ in 0..3 {
					frame(&mut view, &mut state, vec![]);
				}
				if last == 15 {
					// Older history has no bar of its own; this is the request its end sends.
					view.timeline.load_newer = true;
					let (_, commands) = frame(&mut view, &mut state, vec![]);
					assert!(commands.iter().any(|command| matches!(
						command,
						Command::History {
							before: None,
							after: Some(Id(15)),
							..
						}
					)));
				}
			}
			let (labels, _) = frame(&mut view, &mut state, vec![]);
			assert!(!labels.iter().any(|(text, _)| text == "Next messages"));
			assert_eq!(state.read_marker(Id(10)), Some(marker));
			let commands = click(&mut view, &mut state, "Jump to present");
			assert!(commands.iter().any(|command| matches!(
				command,
				Command::History {
					before: None,
					after: None,
					..
				}
			)));
			assert_eq!(state.drafts, drafts);
		}
	}

	#[test]
	fn reply_controls_are_inert_when_deleted_loading_stale_or_unavailable() {
		fn collect(shape: &egui::Shape, labels: &mut Vec<(String, egui::Rect)>) {
			match shape {
				egui::Shape::Text(text) => labels.push((
					text.galley.job.text.clone(),
					text.galley.rect.translate(text.pos.to_vec2()),
				)),
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						collect(shape, labels);
					}
				}
				_ => {}
			}
		}
		for blocked in 0..5 {
			let ctx = egui::Context::default();
			let mut view = MessagingUi::default();
			let mut state = edit_state();
			let mut source = state.timeline.get(Id(20)).unwrap().clone();
			source.reply_to = Some(Id(19));
			source.reply_deleted = blocked == 0;
			source.kind = 19;
			state.timeline.insert(source.clone(), true, false).unwrap();
			state.reply = Some(client_core::Reply::to(Id(19)));
			match blocked {
				0 => {}
				1 => {
					state.timeline.delete(Id(19)).unwrap();
				}
				2 => {
					state.freshness = Freshness::Loading;
					state.history_pending = true;
				}
				3 => {
					state.freshness = Freshness::Stale;
				}
				4 => {
					state.channels.clear();
					state.freshness = Freshness::Unavailable;
				}
				_ => unreachable!(),
			}
			let draft = state.drafts.clone();
			let request = state.request;
			let frame = |view: &mut MessagingUi, state: &mut State, events| {
				let mut commands = vec![];
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(760.0, 650.0),
						)),
						events,
						..Default::default()
					},
					|ui| commands = view.show(ui, state),
				);
				assert!(
					output
						.platform_output
						.commands
						.iter()
						.all(|command| matches!(
							command,
							egui::OutputCommand::TextSelectionSettled(_)
						)),
					"{:?}",
					output.platform_output.commands
				);
				assert!(!commands.iter().any(|command| matches!(
					command,
					Command::History { .. }
						| Command::Send { .. }
						| Command::Edit { .. }
						| Command::Delete { .. }
						| Command::MarkRead { .. }
						| Command::MarkGuildRead { .. }
				)));
				let mut labels = vec![];
				for shape in &output.shapes {
					collect(&shape.shape, &mut labels);
				}
				output.drop_without_applying_deltas();
				labels
			};
			for _ in 0..3 {
				frame(&mut view, &mut state, vec![]);
			}
			let labels = frame(&mut view, &mut state, vec![]);
			if blocked < 2 {
				assert!(labels.iter().any(|(text, _)| text == "Message deleted"));
			}
			// Activate the visible disabled controls (and the inert deleted label) with real input.
			for (_, rect) in labels.iter().filter(|(text, _)| {
				text == "View original"
					|| text == "Message deleted"
					|| text.starts_with("@Alex  ")
					|| text.starts_with("Earlier message")
			}) {
				let pos = rect.center();
				for pressed in [true, false] {
					frame(
						&mut view,
						&mut state,
						vec![
							egui::Event::PointerMoved(pos),
							egui::Event::PointerButton {
								pos,
								button: egui::PointerButton::Primary,
								pressed,
								modifiers: egui::Modifiers::NONE,
							},
						],
					);
				}
			}
			assert_eq!(state.request, request);
			assert!(state.search_target.is_none());
			assert_eq!(state.drafts, draft);
			assert_eq!(state.reply_target(), Some(Id(19)));
		}
	}

	#[test]
	fn reply_original_buttons_navigate_locally_or_request_one_page_without_sending() {
		fn collect(shape: &egui::Shape, labels: &mut Vec<(String, egui::Rect)>) {
			match shape {
				egui::Shape::Text(text) => labels.push((
					text.galley.job.text.clone(),
					text.galley.rect.translate(text.pos.to_vec2()),
				)),
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						collect(shape, labels);
					}
				}
				_ => {}
			}
		}
		for (loaded, composer, keyboard, width) in [
			(true, false, false, 900.0),
			(false, false, true, 760.0),
			(true, true, true, 900.0),
			(false, true, false, 760.0),
		] {
			let ctx = egui::Context::default();
			let mut view = MessagingUi::default();
			let mut state = edit_state();
			let mut source = state.timeline.get(Id(20)).unwrap().clone();
			source.content = "Reply source".into();
			source.reply_to = Some(Id(19));
			state.timeline.insert(source.clone(), true, false).unwrap();
			if loaded {
				source.id = Id(19);
				source.reply_to = None;
				source.content = "||Hidden original||".into();
				state.timeline.insert(source, false, false).unwrap();
			}
			state.reply = Some(client_core::Reply::to(Id(19)));
			let draft = state.drafts.clone();
			let frame = |view: &mut MessagingUi, state: &mut State, events| {
				let mut commands = vec![];
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(width, 650.0),
						)),
						events,
						..Default::default()
					},
					|ui| commands = view.show(ui, state),
				);
				assert!(
					output
						.platform_output
						.commands
						.iter()
						.all(|command| matches!(
							command,
							egui::OutputCommand::TextSelectionSettled(_)
						)),
					"{:?}",
					output.platform_output.commands
				);
				assert!(!commands.iter().any(|command| matches!(
					command,
					Command::Send { .. }
						| Command::Edit { .. }
						| Command::Delete { .. }
						| Command::MarkRead { .. }
						| Command::MarkGuildRead { .. }
				)));
				let mut labels = vec![];
				for shape in &output.shapes {
					collect(&shape.shape, &mut labels);
				}
				for event in &output.platform_output.events {
					if let egui::output::OutputEvent::FocusGained(info) = event
						&& let Some(label) = &info.label
						&& let Some(response) = ctx
							.memory(|m| m.focused())
							.and_then(|id| ctx.read_response(id))
					{
						labels.push((label.clone(), response.rect));
					}
				}
				output.drop_without_applying_deltas();
				(labels, commands)
			};
			for _ in 0..3 {
				frame(&mut view, &mut state, vec![]);
			}
			let label_matches = |text: &str| {
				if composer {
					text == "View original"
				} else if loaded {
					text == "@Alex  Spoiler"
				} else {
					text == "Earlier message \u{b7} View original"
				}
			};
			let (labels, _) = frame(&mut view, &mut state, vec![]);
			assert!(
				!labels
					.iter()
					.any(|(text, _)| text.contains("Hidden original"))
			);
			let request = state.request;
			let commands = if keyboard {
				ctx.memory_mut(|memory| {
					if let Some(id) = memory.focused() {
						memory.surrender_focus(id);
					}
				});
				frame(&mut view, &mut state, vec![egui::Event::PointerGone]);
				let key = |key| egui::Event::Key {
					key,
					physical_key: None,
					pressed: true,
					repeat: false,
					modifiers: egui::Modifiers::NONE,
				};
				let mut activated = None;
				for _ in 0..60 {
					let (labels, _) = frame(&mut view, &mut state, vec![key(egui::Key::Tab)]);
					if ctx
						.memory(|memory| memory.focused())
						.and_then(|id| ctx.read_response(id))
						.is_some_and(|response| {
							response.rect.height() < 36.0
								&& labels.iter().any(|(text, rect)| {
									label_matches(text) && response.rect.contains(rect.center())
								})
						}) {
						activated =
							Some(frame(&mut view, &mut state, vec![key(egui::Key::Enter)]).1);
						break;
					}
				}
				activated.expect("Tab must reach the original-message button")
			} else {
				let point = labels
					.iter()
					.find(|(text, _)| label_matches(text))
					.unwrap()
					.1
					.center();
				let mut activated = vec![];
				for pressed in [true, false] {
					activated.extend(
						frame(
							&mut view,
							&mut state,
							vec![
								egui::Event::PointerMoved(point),
								egui::Event::PointerButton {
									pos: point,
									button: egui::PointerButton::Primary,
									pressed,
									modifiers: egui::Modifiers::NONE,
								},
							],
						)
						.1,
					);
				}
				activated
			};
			assert_eq!(state.reply_target(), Some(Id(19)));
			assert_eq!(state.drafts, draft);
			assert!(view.draft_changes.is_empty());
			assert_eq!(state.search_target, Some(Id(19)));
			if loaded {
				assert_eq!(state.request, request);
				assert!(
					!commands
						.iter()
						.any(|command| matches!(command, Command::History { .. }))
				);
				for _ in 0..3 {
					frame(&mut view, &mut state, vec![]);
				}
				assert!(state.search_target.is_none());
			} else {
				assert_eq!(
					commands
						.iter()
						.filter(|command| matches!(
							command,
							Command::History {
								channel: Id(10),
								before: Some(Id(20)),
								..
							}
						))
						.count(),
					1
				);
				assert!(state.history_pending);
				assert_eq!(state.freshness, Freshness::Loading);
				for _ in 0..3 {
					let (_, commands) = frame(&mut view, &mut state, vec![]);
					assert!(
						!commands
							.iter()
							.any(|command| matches!(command, Command::History { .. }))
					);
				}
				state.apply(client_core::Envelope {
					generation: state.generation,
					event: client_core::Event::HistoryFailed {
						channel: Id(10),
						request: state.request,
						failure: client_core::auth::Failure::Network,
					},
				});
				let failure = state.status;
				let (_, commands) = frame(&mut view, &mut state, vec![]);
				assert_eq!(
					state.status, failure,
					"Rendering must preserve the actual request error"
				);
				assert!(
					!commands
						.iter()
						.any(|command| matches!(command, Command::History { .. }))
				);
				assert_eq!(state.drafts, draft);
				ctx.memory_mut(|memory| {
					if let Some(id) = memory.focused() {
						memory.surrender_focus(id);
					}
				});
				let mut reload = None;
				for _ in 0..80 {
					let (labels, _) = frame(&mut view, &mut state, vec![edit_key(egui::Key::Tab)]);
					if let Some((_, rect)) =
						labels.iter().find(|(text, _)| text == "Reload history")
					{
						reload = Some(rect.center());
						break;
					}
				}
				let pos = reload.expect("Tab must reach Reload history");
				let mut reloads = 0;
				for pressed in [true, false] {
					let (_, commands) = frame(
						&mut view,
						&mut state,
						vec![
							egui::Event::PointerMoved(pos),
							egui::Event::PointerButton {
								pos,
								button: egui::PointerButton::Primary,
								pressed,
								modifiers: egui::Modifiers::NONE,
							},
						],
					);
					reloads += commands
						.iter()
						.filter(|command| {
							matches!(
								command,
								Command::History {
									channel: Id(10),
									before: None,
									..
								}
							)
						})
						.count();
				}
				assert_eq!(reloads, 1, "Explicit Reload returns to recent history");
			}
		}
	}

	#[test]
	fn deleted_edit_target_keeps_user_changes_but_releases_untouched_original() {
		fn collect(shape: &egui::Shape, labels: &mut Vec<(String, egui::Rect)>) {
			match shape {
				egui::Shape::Text(text) => labels.push((
					text.galley.job.text.clone(),
					text.galley.rect.translate(text.pos.to_vec2()),
				)),
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						collect(shape, labels);
					}
				}
				_ => {}
			}
		}
		let shortcut = |key| egui::Event::Key {
			key,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: egui::Modifiers::COMMAND,
		};
		for (modified, reopen) in [(false, false), (true, false), (true, true)] {
			let ctx = egui::Context::default();
			let mut state = edit_state();
			let mut view = MessagingUi {
				editing: Some((Id(10), Id(20), "Original".into())),
				..Default::default()
			};
			let frame = |view: &mut MessagingUi, state: &mut State, events| {
				let mut commands = vec![];
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(900.0, 650.0),
						)),
						events,
						..Default::default()
					},
					|ui| commands = view.show(ui, state),
				);
				assert!(!commands.iter().any(|command| matches!(
					command,
					Command::Send { .. } | Command::Edit { .. } | Command::Delete { .. }
				)));
				assert!(
					output
						.platform_output
						.commands
						.iter()
						.all(|command| matches!(
							command,
							egui::OutputCommand::TextSelectionSettled(_)
						))
				);
				let mut labels = vec![];
				for shape in &output.shapes {
					collect(&shape.shape, &mut labels);
				}
				for event in &output.platform_output.events {
					if let egui::output::OutputEvent::FocusGained(info) = event
						&& let Some(label) = &info.label
						&& let Some(response) = ctx
							.memory(|m| m.focused())
							.and_then(|id| ctx.read_response(id))
					{
						labels.push((label.clone(), response.rect));
					}
				}
				output.drop_without_applying_deltas();
				labels
			};
			for _ in 0..3 {
				frame(&mut view, &mut state, vec![]);
			}
			if modified {
				frame(
					&mut view,
					&mut state,
					vec![
						shortcut(egui::Key::A),
						egui::Event::Text("Only my unsent text".into()),
					],
				);
				assert_eq!(view.editing.as_ref().unwrap().2, "Only my unsent text");
			}
			if reopen {
				let labels = frame(&mut view, &mut state, vec![]);
				let message = labels
					.iter()
					.find(|(text, _)| text.trim_end() == "Original")
					.expect("Loaded message remains visible")
					.1
					.center();
				frame(
					&mut view,
					&mut state,
					vec![egui::Event::PointerMoved(message)],
				);
				ctx.memory_mut(|memory| {
					if let Some(id) = memory.focused() {
						memory.surrender_focus(id);
					}
				});
				let mut activated = false;
				for _ in 0..80 {
					let labels = frame(&mut view, &mut state, vec![edit_key(egui::Key::Tab)]);
					if labels.iter().any(|(text, _)| text == "Edit Message") {
						frame(&mut view, &mut state, vec![edit_key(egui::Key::Enter)]);
						activated = true;
						break;
					}
				}
				assert!(activated, "Tab must reach the own-message edit action");
				assert_eq!(view.editing.as_ref().unwrap().2, "Original");
			}
			let retained = view.editing.as_ref().unwrap().2.clone();
			let keep_edit = modified && !reopen;
			assert_eq!(retained != "Original", keep_edit);
			view.deleting = Some((Id(10), Id(20)));
			state.timeline.delete(Id(20)).unwrap();
			state.revision += 1;
			view.messages_deleted(&ctx, Id(10), &[Id(20)]);
			frame(&mut view, &mut state, vec![edit_key(egui::Key::Enter)]);
			assert!(view.deleting.is_none());
			assert_eq!(view.has_edit(), keep_edit);
			if keep_edit {
				frame(&mut view, &mut state, vec![shortcut(egui::Key::Z)]);
				assert_eq!(
					view.editing.as_ref().unwrap().2,
					retained,
					"Undo cannot restore the deleted original"
				);
				let labels = frame(&mut view, &mut state, vec![]);
				assert_eq!(view.editing.as_ref().unwrap().2, retained);
				assert!(labels.iter().any(|(label, _)| label == "Copy edit text"));
				assert!(
					labels
						.iter()
						.any(|(label, _)| label.contains("Message unavailable"))
				);
				frame(&mut view, &mut state, vec![edit_key(egui::Key::Escape)]);
				assert!(!view.has_edit());
			}
			assert_eq!(state.drafts[&Id(10)], "Unsent draft 👋");
			assert!(view.draft_changes.is_empty());
		}
	}

	#[test]
	fn off_channel_deletion_releases_original_and_undo_without_touching_other_input() {
		for modified in [false, true] {
			let ctx = egui::Context::default();
			let mut state = edit_state();
			let mut view = MessagingUi {
				editing: Some((Id(10), Id(20), "Original".into())),
				..Default::default()
			};
			for _ in 0..3 {
				edit_frame(&ctx, &mut view, &mut state, vec![]);
			}
			if modified {
				let select_all = egui::Event::Key {
					key: egui::Key::A,
					physical_key: None,
					pressed: true,
					repeat: false,
					modifiers: egui::Modifiers::COMMAND,
				};
				edit_frame(
					&ctx,
					&mut view,
					&mut state,
					vec![select_all, egui::Event::Text("User replacement".into())],
				);
			}
			let text = view.editing.as_ref().unwrap().2.clone();
			let widget = view.edit_widget_id.unwrap();
			let cursor = egui::text_edit::TextEditState::load(&ctx, widget)
				.unwrap()
				.cursor
				.char_range()
				.unwrap();
			state.selected = Some(Id(11));
			state.channels.push(model::Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				id: Id(11),
				guild: None,
				kind: 1,
				name: "Other conversation".into(),
				last_message: None,
				parent_id: None,
				position: 0,
				recipients: vec![],
				member_list_id: None,
				tags: None,
				message_count: None,
				icon: None,
				owner: None,
			});
			edit_frame(&ctx, &mut view, &mut state, vec![]);
			view.deleting = Some((Id(10), Id(20)));
			for (channel, ids) in [
				(Id(11), vec![Id(20)]),
				(Id(10), vec![Id(21)]),
				(Id(10), vec![Id(20); 101]),
			] {
				view.messages_deleted(&ctx, channel, &ids);
				assert_eq!(view.editing.as_ref().unwrap().2, text);
				assert!(view.deleting.is_some());
			}
			view.messages_deleted(&ctx, Id(10), &[Id(20)]);
			assert!(view.deleting.is_none());
			assert_eq!(view.has_edit(), modified);
			let editor = egui::text_edit::TextEditState::load(&ctx, widget).unwrap();
			assert!(
				editor.undoer().undo(&(cursor, text.clone())).is_none(),
				"Original undo snapshots must be gone before revisiting the conversation"
			);
			if modified {
				assert_eq!(view.editing.as_ref().unwrap().2, "User replacement");
				assert_eq!(editor.cursor.char_range(), Some(cursor));
			}
			// The close notification is scoped to A; B must still accept this frame's input.
			let output = ctx.run_ui(
				egui::RawInput {
					events: vec![egui::Event::Text("B input".into())],
					..Default::default()
				},
				|ui| {
					ctx.memory_mut(|memory| {
						memory.request_focus(ui.make_persistent_id("message-input"))
					});
					view.composer(ui, &mut state, Id(11), &ctx, &mut vec![]);
				},
			);
			output.drop_without_applying_deltas();
			assert_eq!(state.drafts[&Id(11)], "B input");
			assert_eq!(state.drafts[&Id(10)], "Unsent draft 👋");
		}
	}

	#[test]
	fn member_pane_virtualizes_and_preview_never_requests_network() {
		fn collect_text(shape: &egui::Shape, text: &mut Vec<String>) {
			match shape {
				egui::Shape::Text(shape) => text.push(shape.galley.job.text.clone()),
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						collect_text(shape, text);
					}
				}
				_ => {}
			}
		}

		let mut state = State {
			demo: true,
			selected: Some(Id(1)),
			channels: vec![model::Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				last_message: None,
				id: Id(1),
				guild: Some(Id(2)),
				parent_id: None,
				position: 0,
				name: "Synthetic".into(),
				kind: 0,
				recipients: Vec::new(),
				member_list_id: Some("everyone".into()),
				tags: None,
				message_count: None,
				icon: None,
				owner: None,
			}],
			members: Some(model::MemberList {
				channel: Id(1),
				guild: Some(Id(2)),
				request: 1,
				total: 100,
				lazy: false,
				groups: vec![
					("8".into(), 2),
					("online".into(), 1),
					("offline".into(), 97),
				],
				ranges: vec![],
				freshness: Freshness::Fresh,
				start: 0,
				slots: (1..=100)
					.map(|id| {
						Some(model::MemberSlot::Person(model::Member {
							user: model::User {
								id: Id(id),
								name: format!("Synthetic {id}"),
								avatar: None,
								webhook: false,
								kind: Default::default(),
								discriminator: 0,
								username: None,
								primary_guild: None,
								cosmetics: None,
							},
							nick: None,
							roles: vec![],
							status: match id {
								1 => Some("online"),
								2 => Some("idle"),
								3 => Some("dnd"),
								4 => Some("offline"),
								5 => Some("unknown"),
								_ => None,
							}
							.map(str::to_owned),
							custom_status: None,
							activities: vec![],
							clients: model::ClientPlatforms::default(),
						}))
					})
					.collect(),
			}),
			..Default::default()
		};
		state.permissions.guilds.insert(
			Id(2),
			model::permissions::Guild {
				id: Id(2),
				owner: None,
				member: None,
				roles: Some(vec![model::permissions::Role {
					id: Id(8),
					bits: 0,
					name: "Founders".into(),
					color: 0xe78284,
					secondary_color: None,
					tertiary_color: None,
					position: 1,
					hoist: true,
					managed: false,
				}]),
			},
		);
		for member in state
			.members
			.as_mut()
			.unwrap()
			.slots
			.iter_mut()
			.flatten()
			.filter_map(|slot| match slot {
				model::MemberSlot::Person(m) => Some(m),
				_ => None,
			})
			.take(2)
		{
			member.roles.push(Id(8));
		}
		let slots = &mut state.members.as_mut().unwrap().slots;
		if let Some(model::MemberSlot::Person(m)) = slots[0].as_mut() {
			m.user.kind = model::AccountKind::Bot;
		}
		if let Some(model::MemberSlot::Person(m)) = slots[1].as_mut() {
			m.user.kind = model::AccountKind::App;
		}
		if let Some(model::MemberSlot::Person(m)) = slots[2].as_mut() {
			m.user.webhook = true;
		}
		slots.insert(0, Some(model::MemberSlot::Group("offline".into())));
		slots.insert(0, Some(model::MemberSlot::Group("online".into())));
		slots.insert(0, Some(model::MemberSlot::Group("8".into())));
		let mut messaging = MessagingUi::default();
		let context = egui::Context::default();
		let output = context.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(1120.0, 760.0),
				)),
				..Default::default()
			},
			|ui| {
				assert!(messaging.show(ui, &mut state).is_empty());
			},
		);
		assert!(messaging.take_avatar_requests().is_empty());
		let mut text = Vec::new();
		for shape in &output.shapes {
			collect_text(&shape.shape, &mut text);
		}
		for heading in [
			"APP",
			"WEBHOOK",
			"Founders - 2",
			"Online - 1",
			"Offline - 97",
		] {
			assert!(
				text.iter().any(|label| label == heading),
				"Missing {heading}"
			);
		}
		for id in 1..=6 {
			assert!(text.iter().any(|label| label == &format!("Synthetic {id}")));
		}
		for status in [
			"Online",
			"Away",
			"Do not disturb",
			"Offline",
			"Presence unavailable",
		] {
			assert!(
				!text.iter().any(|label| label == status),
				"Members without activity or custom status must have no subtitle: {status}"
			);
		}
		assert!(
			!output.textures_delta.set.is_empty(),
			"Preview must exercise actual image uploads"
		);
		assert!(
			output.textures_delta.set.len() < 30,
			"Offscreen members must not upload textures"
		);
		output.drop_without_applying_deltas();
	}

	#[test]
	fn shift_clicking_a_member_queues_a_mention_instead_of_opening_the_profile() {
		fn text_point(shape: &egui::Shape, wanted: &str) -> Option<egui::Pos2> {
			match shape {
				egui::Shape::Text(text) if text.galley.job.text == wanted => {
					Some(text.galley.rect.translate(text.pos.to_vec2()).center())
				}
				egui::Shape::Vec(shapes) => {
					shapes.iter().find_map(|shape| text_point(shape, wanted))
				}
				_ => None,
			}
		}

		let mut state = State {
			demo: true,
			selected: Some(Id(1)),
			user: Some(model::User {
				id: Id(1),
				name: "You".into(),
				avatar: None,
				webhook: false,
				kind: Default::default(),
				discriminator: 0,
				username: None,
				primary_guild: None,
				cosmetics: None,
			}),
			channels: vec![model::Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				last_message: None,
				id: Id(1),
				guild: None,
				parent_id: None,
				position: 0,
				name: "Synthetic".into(),
				kind: 1,
				recipients: Vec::new(),
				member_list_id: None,
				tags: None,
				message_count: None,
				icon: None,
				owner: None,
			}],
			members: Some(model::MemberList {
				channel: Id(1),
				guild: None,
				request: 1,
				total: 2,
				lazy: false,
				groups: vec![],
				ranges: vec![],
				freshness: Freshness::Fresh,
				start: 0,
				slots: [2, 3]
					.into_iter()
					.map(|id| {
						Some(model::MemberSlot::Person(model::Member {
							user: model::User {
								id: Id(id),
								name: format!("Synthetic {id}"),
								avatar: None,
								webhook: false,
								kind: Default::default(),
								discriminator: 0,
								username: None,
								primary_guild: None,
								cosmetics: None,
							},
							nick: None,
							roles: vec![],
							status: Some("online".into()),
							custom_status: None,
							activities: vec![],
							clients: model::ClientPlatforms::default(),
						}))
					})
					.collect(),
			}),
			..Default::default()
		};
		let mut messaging = MessagingUi::default();
		let context = egui::Context::default();
		crate::design::apply(&context);
		let mut commands = Vec::new();
		let mut frame = |messaging: &mut MessagingUi, state: &mut State, events| {
			let output = context.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(320.0, 500.0),
					)),
					events,
					..Default::default()
				},
				|ui| messaging.member_rows(ui, state, egui::Color32::BLACK, &mut commands),
			);
			let point = output
				.shapes
				.iter()
				.find_map(|shape| text_point(&shape.shape, "Synthetic 2"));
			output.drop_without_applying_deltas();
			point
		};
		let text = frame(&mut messaging, &mut state, vec![]).expect("member row");
		let point = egui::pos2(310.0, text.y);
		let click = |pressed| {
			vec![
				egui::Event::PointerMoved(point),
				egui::Event::ModifiersChanged(egui::Modifiers::SHIFT),
				egui::Event::PointerButton {
					pos: point,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: egui::Modifiers::SHIFT,
				},
			]
		};
		frame(&mut messaging, &mut state, click(true));
		frame(&mut messaging, &mut state, click(false));
		assert_eq!(messaging.pending_mention, Some(Id(2)));
		assert!(messaging.profile.open_user().is_none());
	}

	#[test]
	fn group_dm_member_count_tracks_participants_and_unavailable_states() {
		fn collect(shape: &egui::Shape, labels: &mut Vec<String>) {
			match shape {
				egui::Shape::Text(text) => labels.push(text.galley.job.text.clone()),
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						collect(shape, labels);
					}
				}
				_ => {}
			}
		}
		let mut state = test_support::demo_state();
		let channel = Id(29);
		state.selected = Some(channel);
		let _ = state.request_members();
		let ctx = egui::Context::default();
		let mut view = MessagingUi::default();
		let render = |view: &mut MessagingUi, state: &mut State, width| {
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(width, 400.0),
					)),
					..Default::default()
				},
				|ui| view.member_rows(ui, state, egui::Color32::BLACK, &mut vec![]),
			);
			let mut labels = vec![];
			for shape in &output.shapes {
				collect(&shape.shape, &mut labels);
			}
			output.drop_without_applying_deltas();
			labels
		};
		assert_eq!(state.channel(channel).unwrap().recipients.len(), 2);
		assert!(render(&mut view, &mut state, 240.0).contains(&"Members — 3".into()));
		view.language = i18n::Language::Czech;
		assert!(render(&mut view, &mut state, 240.0).contains(&"Členové — 3".into()));
		view.language = i18n::Language::English;
		let mut user = test_support::message(9, channel).author;
		user.id = Id(90001);
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::RecipientAdded {
				channel,
				user: user.clone(),
			},
		});
		assert!(render(&mut view, &mut state, 340.0).contains(&"Members — 4".into()));
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::RecipientRemoved {
				channel,
				user: user.id,
			},
		});
		assert!(render(&mut view, &mut state, 240.0).contains(&"Members — 3".into()));
		// A recipient snapshot containing the current account must not count it twice.
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::RecipientAdded {
				channel,
				user: state.user.clone().unwrap(),
			},
		});
		assert!(render(&mut view, &mut state, 240.0).contains(&"Members — 3".into()));
		for freshness in [Freshness::Loading, Freshness::Unavailable, Freshness::Fresh] {
			let list = state.members.as_mut().unwrap();
			list.slots.clear();
			list.total = 0;
			list.freshness = freshness;
			let labels = render(&mut view, &mut state, 240.0);
			assert_eq!(
				labels.contains(&"Members — 0".into()),
				freshness == Freshness::Fresh
			);
		}
		state.selected = Some(Id(22)); // A one-to-one DM keeps its existing presentation.
		let _ = state.request_members();
		assert!(
			!render(&mut view, &mut state, 240.0)
				.iter()
				.any(|label| label.starts_with("Members —"))
		);
	}

	#[test]
	fn owner_crowns_mark_guild_and_group_dm_owners_in_member_lists_only() {
		let ctx = egui::Context::default();
		ctx.enable_accesskit();
		let labels = |output: &egui::FullOutput| -> Vec<String> {
			output
				.platform_output
				.accesskit_update
				.as_ref()
				.into_iter()
				.flat_map(|update| update.nodes.iter())
				.filter_map(|(_, node)| node.label().map(str::to_owned))
				.collect()
		};
		fn crown_parts(shape: &egui::Shape, color: egui::Color32) -> usize {
			match shape {
				egui::Shape::Path(path) if path.fill == color && path.points.len() >= 3 => 1,
				egui::Shape::Rect(rect) if rect.fill == color => 1,
				egui::Shape::Circle(circle) if circle.fill == color => 1,
				egui::Shape::Vec(shapes) => {
					shapes.iter().map(|shape| crown_parts(shape, color)).sum()
				}
				_ => 0,
			}
		}
		let render =
			|view: &mut MessagingUi, state: &mut State, members: bool| -> (Vec<String>, usize) {
				let mut found = Vec::new();
				let mut crowns = 0;
				for frame in 0..3 {
					let output = ctx.run_ui(
						egui::RawInput {
							screen_rect: Some(egui::Rect::from_min_size(
								egui::Pos2::ZERO,
								egui::vec2(420.0, 700.0),
							)),
							..Default::default()
						},
						|ui| {
							if members {
								view.member_rows(ui, state, egui::Color32::BLACK, &mut vec![]);
							} else {
								let _ = view.show(ui, state);
							}
						},
					);
					found.extend(labels(&output));
					if frame == 2 {
						crowns = output
							.shapes
							.iter()
							.map(|shape| {
								crown_parts(&shape.shape, crate::account_badge::OWNER_CROWN_COLOR)
							})
							.sum();
					}
					output.drop_without_applying_deltas();
				}
				(found, crowns)
			};
		let member = |id: u64, name: &str| {
			Some(model::MemberSlot::Person(model::Member {
				user: model::User {
					id: Id(id),
					name: name.into(),
					avatar: None,
					webhook: false,
					kind: Default::default(),
					discriminator: 0,
					username: None,
					primary_guild: None,
					cosmetics: None,
				},
				nick: None,
				roles: vec![],
				status: Some("online".into()),
				custom_status: None,
				activities: vec![],
				clients: model::ClientPlatforms::default(),
			}))
		};
		let mut view = MessagingUi {
			language: i18n::Language::English,
			reading_preferences: model::ReadingPreferences {
				show_members: false,
				show_members_dms: false,
				..Default::default()
			},
			..Default::default()
		};

		let mut state = test_support::demo_state();
		state.permissions.guilds.get_mut(&Id(10)).unwrap().owner = Some(Id(2));
		state.members = Some(model::MemberList {
			channel: Id(20),
			guild: Some(Id(10)),
			request: 1,
			total: 2,
			start: 0,
			lazy: false,
			groups: vec![],
			ranges: vec![],
			freshness: Freshness::Fresh,
			slots: vec![
				member(2, "Alpha (synthetic)"),
				member(3, "Beta (synthetic)"),
			],
		});
		let (found, crowns) = render(&mut view, &mut state, true);
		assert!(crowns > 0, "server owner row paints the crown");
		assert!(
			found
				.iter()
				.any(|label| label.contains("Alpha (synthetic)") && label.contains("Server Owner"))
		);
		assert!(
			!found
				.iter()
				.any(|label| label.contains("Beta (synthetic)") && label.contains("Server Owner"))
		);
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::Message(test_support::message(999, Id(20))),
		});
		let (_, crowns) = render(&mut view, &mut state, false);
		assert_eq!(
			crowns, 0,
			"message authors do not carry the server owner crown"
		);

		let mut state = test_support::demo_state();
		if let Some(client_core::Command::History { before, after, .. }) = state.select(Id(29)) {
			test_support::load_page_with_cursors(&mut state, before, after);
		}
		let _ = state.request_members();
		let (found, crowns) = render(&mut view, &mut state, true);
		assert!(crowns > 0, "group DM owner row paints the crown");
		assert!(
			found.iter().any(
				|label| label.contains("Robin (synthetic)") && label.contains("Group DM Owner")
			)
		);
		assert!(!found.iter().any(|label| {
			label.contains("Casey (synthetic)") && label.contains("Group DM Owner")
		}));
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::Message(test_support::message(999, Id(29))),
		});
		let (_, crowns) = render(&mut view, &mut state, false);
		assert_eq!(
			crowns, 0,
			"message authors do not carry the group DM owner crown"
		);
		state
			.channels
			.iter_mut()
			.find(|c| c.id == Id(29))
			.unwrap()
			.owner = Some(Id(1));
		let _ = state.request_members();
		let (found, crowns) = render(&mut view, &mut state, true);
		assert!(crowns > 0);
		assert!(!found.iter().any(|label| {
			label.contains("Robin (synthetic)") && label.contains("Group DM Owner")
		}));
	}

	#[test]
	fn incoming_custom_status_updates_people_and_open_profile_without_refetch() {
		fn collect(shape: &egui::Shape, labels: &mut Vec<String>) {
			match shape {
				egui::Shape::Text(text) => labels.push(text.galley.job.text.clone()),
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						collect(shape, labels);
					}
				}
				_ => {}
			}
		}
		let mut state = test_support::demo_state();
		state.demo = false; // Exercise normal command admission using synthetic loaded data.
		state.guild_folders = Some(Default::default()); // Folder fetch is outside this presence-only scenario.
		// Forum sidebar loading is outside this presence-only scenario.
		state
			.channels
			.retain(|entry| !matches!(entry.kind, 15 | 16));
		let channel = state.selected.unwrap();
		let guild = state
			.channels
			.iter()
			.find(|entry| entry.id == channel)
			.unwrap()
			.guild
			.unwrap();
		let user = test_support::message(499, channel).author;
		// No read acknowledgement is part of this presence-only scenario: clear the page and
		// the latest-message metadata that an empty live edge would otherwise acknowledge.
		state.timeline.clear();
		if let Some(channel) = state.channels.iter_mut().find(|c| c.id == channel) {
			channel.last_message = None;
		}
		state.members = Some(model::MemberList {
			channel,
			guild: Some(guild),
			request: 7,
			total: 1,
			lazy: false,
			groups: vec![],
			ranges: vec![],
			freshness: Freshness::Fresh,
			start: 0,
			slots: vec![Some(model::MemberSlot::Person(model::Member {
				user: user.clone(),
				nick: None,
				roles: vec![],
				status: Some("online".into()),
				custom_status: Some("Initial synthetic status".into()),
				activities: vec![],
				clients: model::ClientPlatforms::default(),
			}))],
		});
		state.profile = Some(client_core::profile::ProfileView {
			user: user.id,
			guild: Some(guild),
			request: 314,
			loading: false,
			error: None,
			data: Some(profiles::synthetic(&user, Some(guild))),
		});
		// The card's one private-note read is outside this presence-only scenario.
		let Some(Command::UserAction { request, .. }) = state.load_user_note(user.id) else {
			panic!("The synthetic profile note loads");
		};
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::UserAction(client_core::user_actions::Event::NoteLoaded {
				user: user.id,
				request,
				result: Ok(String::new()),
			}),
		});
		assert_eq!(state.user_note(user.id), Some(""));
		state
			.drafts
			.insert(channel, "Keep this unsent draft".into());
		let mut messaging = MessagingUi {
			navigation_channel: Some(channel),
			guild: Some(guild),
			profile: {
				let mut profile = profiles::ProfileSession::default();
				profile.command_open(user.clone());
				profile
			},
			..Default::default()
		};
		let ctx = egui::Context::default();
		design::apply(&ctx);
		let frame = |messaging: &mut MessagingUi, state: &mut State| {
			let mut commands = vec![];
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(1280.0, 900.0),
					)),
					..Default::default()
				},
				|ui| commands = messaging.show(ui, state),
			);
			let platform_commands_empty = output.platform_output.commands.is_empty();
			let mut labels = vec![];
			for shape in &output.shapes {
				collect(&shape.shape, &mut labels);
			}
			output.drop_without_applying_deltas();
			assert!(
				commands.is_empty(),
				"Presence rendering must not fetch a profile or emit other commands"
			);
			assert!(platform_commands_empty);
			labels
		};
		for _ in 0..3 {
			frame(&mut messaging, &mut state);
		}
		let labels = frame(&mut messaging, &mut state);
		assert_eq!(
			labels
				.iter()
				.filter(|text| text.as_str() == "Initial synthetic status")
				.count(),
			2,
			"People and the already-open profile both show the loaded status"
		);
		for custom_status in [Some("Updated synthetic status"), None] {
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: client_core::Event::MemberPresence {
					guild,
					channel,
					request: 7,
					updates: vec![model::MemberPresence {
						user: user.id,
						status: Some("online".into()),
						custom_status: custom_status.map(str::to_owned),
						activities: vec![],
						clients: model::ClientPlatforms::default(),
					}],
				},
			});
			for _ in 0..2 {
				frame(&mut messaging, &mut state);
			}
			let labels = frame(&mut messaging, &mut state);
			assert!(!labels.iter().any(|text| text == "Initial synthetic status"));
			assert_eq!(
				labels
					.iter()
					.filter(|text| text.as_str() == "Updated synthetic status")
					.count(),
				if custom_status.is_some() { 2 } else { 0 }
			);
			assert_eq!(state.profile.as_ref().unwrap().request, 314);
			assert_eq!(messaging.profile.open_user().unwrap().id, user.id);
			assert_eq!(state.drafts[&channel], "Keep this unsent draft");
			assert!(messaging.draft_changes.is_empty());
		}
	}

	#[test]
	fn webhook_profile_does_not_request_a_user_profile() {
		for webhook in [false, true] {
			let mut user = test_support::message(1, Id(22)).author;
			user.webhook = webhook;
			let mut state = State {
				auth: client_core::auth::AuthState::Authenticated,
				gateway_connected: true,
				..Default::default()
			};
			let mut messaging = MessagingUi {
				profile: {
					let mut profile = profiles::ProfileSession::default();
					profile.command_open(user);
					profile
				},
				..Default::default()
			};
			let mut commands = vec![];
			let output = egui::Context::default().run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(1120.0, 900.0),
					)),
					..Default::default()
				},
				|ui| commands = messaging.show(ui, &mut state),
			);
			output.drop_without_applying_deltas();
			assert_eq!(
				commands
					.iter()
					.any(|command| matches!(command, Command::Profile { .. })),
				!webhook
			);
			assert_eq!(state.profile.is_some(), !webhook);
		}
	}

	#[test]
	fn profile_uses_open_conversation_not_browsed_sidebar_server() {
		for guild in [None, Some(Id(10))] {
			let user = model::User {
				id: Id(2),
				name: "Synthetic".into(),
				avatar: None,
				webhook: false,
				kind: Default::default(),
				discriminator: 0,
				username: None,
				primary_guild: None,
				cosmetics: None,
			};
			let mut state = State {
				demo: true,
				selected: Some(Id(1)),
				channels: vec![model::Channel {
					user_limit: None,
					bitrate: None,
					topic: None,
					slowmode: 0,
					last_message: None,
					id: Id(1),
					guild,
					parent_id: None,
					position: 0,
					name: "Open conversation".into(),
					kind: if guild.is_some() { 0 } else { 1 },
					recipients: vec![user.clone()],
					member_list_id: None,
					tags: None,
					message_count: None,
					icon: None,
					owner: None,
				}],
				..Default::default()
			};
			let mut messaging = MessagingUi {
				navigation_channel: state.selected,
				guild: Some(Id(99)),
				profile: {
					let mut profile = profiles::ProfileSession::default();
					profile.command_open(user);
					profile
				},
				..Default::default()
			};
			let output = egui::Context::default().run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(1120.0, 900.0),
					)),
					..Default::default()
				},
				|ui| {
					messaging.show(ui, &mut state);
				},
			);
			assert_eq!(state.profile.as_ref().unwrap().guild, guild);
			output.drop_without_applying_deltas();
		}
	}

	#[test]
	fn profile_footer_open_chat_hands_its_draft_to_the_loaded_dm() {
		let mut state = test_support::demo_state();
		state.selected = Some(Id(20));
		let user = test_support::message(1, Id(22)).author;
		let mut view = MessagingUi {
			profile: {
				let mut profile = profiles::ProfileSession::default();
				profile.command_open(user.clone());
				profile.set_message_draft(state.generation, user.id, "keep this unsent");
				profile
			},
			..Default::default()
		};
		let mut commands = vec![];
		view.profile_action(
			&egui::Context::default(),
			&mut state,
			&mut commands,
			&user,
			None,
			profiles::Action::OpenDirect(user.clone()),
		);
		assert_eq!(state.selected, Some(Id(22)));
		assert_eq!(
			state.drafts.get(&Id(22)).map(String::as_str),
			Some("keep this unsent")
		);
		assert!(view.draft_changes.contains(&Id(22)));
		assert!(view.focus_switched_composer);
		assert!(view.profile.open_user().is_none());
		assert!(
			!commands
				.iter()
				.any(|command| matches!(command, Command::Send { .. }))
		);
	}

	#[test]
	fn in_voice_card_joins_a_visible_server_channel_without_ringing() {
		use model::permissions as p;
		let mut state = test_support::voice_demo_state();
		state.demo = false;
		state.gateway_connected = true;
		state.voice.active = None;
		state.select(Id(20));
		// Robin shares room 25 with Fern and the account.
		let user = test_support::message(1, Id(20)).author;
		let spot = profiles::voice_spot(&state, user.id, None).expect("Robin is in a visible room");
		assert_eq!(
			(spot.guild.id, spot.channel.id, spot.count),
			(Id(10), Id(25), 3)
		);
		assert_eq!(
			spot.shown[0].participant.user, user.id,
			"the owner leads the tile"
		);
		let mut view = MessagingUi {
			voice_available: true,
			..Default::default()
		};
		view.profile.command_open(user.clone());
		// The card's Join is enabled exactly when the join path would accept it.
		let agree = |view: &MessagingUi, state: &State| {
			let blocked = profiles::join_blocked(state, Id(25), view.calls_unavailable(state));
			assert_eq!(
				blocked.is_none(),
				view.call_unavailable(state, Id(25)).is_none()
			);
			blocked
		};
		assert_eq!(agree(&view, &state), None);
		// Session-wide refusals disable Join too, with the reason the call buttons give.
		view.voice_available = false;
		assert_eq!(
			agree(&view, &state).as_deref(),
			view.calls_unavailable(&state)
		);
		let previous = i18n::current();
		i18n::set_current(i18n::Language::Polish);
		let blocked = agree(&view, &state).unwrap();
		i18n::set_current(previous);
		assert_eq!(blocked, i18n::Language::Polish.text("voice-join-session"));
		assert_ne!(blocked, view.calls_unavailable(&state).unwrap());
		view.voice_available = true;
		let mut commands = vec![];
		// A refused join (here a full room) keeps the card open and goes nowhere.
		// This account takes no extra place in a room it is already in, so it sits elsewhere.
		let limit = |state: &mut State, limit: Option<u16>| {
			let room = state.channels.iter_mut().find(|c| c.id == Id(25));
			room.unwrap().user_limit = limit;
			state.voice.roster[0].channel = Id(if limit.is_some() { 37 } else { 25 });
		};
		limit(&mut state, Some(2));
		assert_eq!(
			agree(&view, &state).as_deref(),
			Some(client_core::voice::CHANNEL_FULL)
		);
		let join = profiles::Action::JoinVoice {
			guild: Id(10),
			channel: Id(25),
		};
		view.profile_action(
			&egui::Context::default(),
			&mut state,
			&mut commands,
			&user,
			None,
			join,
		);
		assert!(commands.is_empty() && state.voice.active.is_none());
		assert_eq!(state.selected, Some(Id(20)));
		assert!(view.profile.open_user().is_some());
		// Asking again still says why, although the status line already holds that reason.
		assert_eq!(
			view.join_from_profile(&mut state, Id(10), Id(25), &mut commands),
			Err(client_core::voice::CHANNEL_FULL.to_owned())
		);
		limit(&mut state, None);
		view.profile_action(
			&egui::Context::default(),
			&mut state,
			&mut commands,
			&user,
			None,
			profiles::Action::JoinVoice {
				guild: Id(10),
				channel: Id(25),
			},
		);
		let joins: Vec<_> = commands
			.iter()
			.filter_map(|command| match command {
				Command::Voice(client_core::voice::Command::Join { channel, ring, .. }) => {
					Some((*channel, *ring))
				}
				_ => None,
			})
			.collect();
		assert_eq!(joins, [(Id(25), false)], "one join, never a ring");
		assert_eq!(state.selected, Some(Id(25)), "the joined room opens");
		assert!(view.profile.open_user().is_none());
		assert_eq!(
			agree(&view, &state),
			Some(crate::i18n::translate("profiles-in-voice-joined"))
		);
		// A failed call is dismissed from its call card first; Join must not offer a retry
		// that the join path then refuses.
		state.voice.active.as_mut().unwrap().phase = client_core::voice::Phase::Failed;
		assert_eq!(
			agree(&view, &state),
			Some(crate::i18n::translate("profiles-in-voice-failed"))
		);
		// Discord may report rosters for rooms this account cannot see; those stay hidden.
		let mut snapshot = test_support::permission_snapshot(&state);
		snapshot
			.channels
			.iter_mut()
			.find(|channel| channel.id == Id(25))
			.unwrap()
			.overwrites = Some(vec![p::Overwrite {
			id: Id(10),
			kind: 0,
			allow: 0,
			deny: p::VIEW_CHANNEL,
		}]);
		state.permissions.replace(snapshot).unwrap();
		assert!(profiles::voice_spot(&state, user.id, None).is_none());
	}

	#[test]
	fn profile_footer_open_chat_keeps_the_card_when_the_destination_has_text() {
		let mut state = test_support::demo_state();
		state.selected = Some(Id(20));
		state
			.drafts
			.insert(Id(22), "existing direct message draft".into());
		let user = test_support::message(1, Id(22)).author;
		let mut view = MessagingUi {
			profile: {
				let mut profile = profiles::ProfileSession::default();
				profile.command_open(user.clone());
				profile.set_message_draft(state.generation, user.id, "keep this unsent");
				profile
			},
			..Default::default()
		};
		let mut commands = vec![];
		view.profile_action(
			&egui::Context::default(),
			&mut state,
			&mut commands,
			&user,
			None,
			profiles::Action::OpenDirect(user.clone()),
		);
		assert_eq!(state.selected, Some(Id(22)));
		assert_eq!(
			state.drafts.get(&Id(22)).map(String::as_str),
			Some("existing direct message draft")
		);
		assert_eq!(
			view.profile
				.message_draft(state.generation, user.id)
				.map(String::as_str),
			Some("keep this unsent")
		);
		assert!(view.profile.open_user().is_some());
		assert!(!view.focus_switched_composer);
		assert!(
			!commands
				.iter()
				.any(|command| matches!(command, Command::Send { .. }))
		);
	}

	#[test]
	fn open_chat_conflict_keeps_profile_focus_on_the_next_frame() {
		let mut state = test_support::demo_state();
		state.selected = Some(Id(20));
		state
			.drafts
			.insert(Id(22), "existing direct message draft".into());
		let user = test_support::message(1, Id(22)).author;
		let mut view = MessagingUi {
			navigation_channel: state.selected,
			profile: {
				let mut profile = profiles::ProfileSession::default();
				profile.command_open(user.clone());
				profile.set_message_draft(state.generation, user.id, "keep this unsent");
				profile
			},
			..Default::default()
		};
		let ctx = egui::Context::default();
		view.profile_action(
			&ctx,
			&mut state,
			&mut vec![],
			&user,
			None,
			profiles::Action::OpenDirect(user.clone()),
		);
		assert_eq!(state.selected, Some(Id(22)));
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(1120.0, 900.0),
				)),
				..Default::default()
			},
			|ui| {
				view.show(ui, &mut state);
			},
		);
		output.drop_without_applying_deltas();
		assert!(view.profile.open_user().is_some());
		assert_eq!(
			state.drafts.get(&Id(22)).map(String::as_str),
			Some("existing direct message draft")
		);
		assert!(
			ctx.memory(|memory| memory.focused().is_none()),
			"the retained profile keeps focus instead of the destination composer"
		);
	}

	#[test]
	fn attachment_spoiler_requests_keep_the_latest_choice_for_each_file() {
		let mut view = MessagingUi {
			attachment_keys: vec![10, 11],
			..Default::default()
		};
		view.toggle_attachment_spoiler(0, 2);
		view.toggle_attachment_spoiler(1, 2);
		view.toggle_attachment_spoiler(0, 2);
		assert_eq!(
			view.attachment_spoiler_requests,
			std::collections::BTreeMap::from([(10, false), (11, true)])
		);
	}

	#[test]
	fn direct_upload_button_chooses_files_and_preserves_the_add_menu() {
		use egui::PointerButton::{Primary, Secondary};
		for (direct, clicks, button, key, expected) in [
			(false, 1, Some(Primary), None, (false, true)),
			(false, 2, Some(Primary), None, (true, false)),
			(true, 1, Some(Primary), None, (true, false)),
			(true, 2, Some(Primary), None, (true, false)),
			(true, 1, Some(Secondary), None, (false, true)),
			(true, 1, None, Some(egui::Key::Enter), (false, true)),
			(true, 1, None, Some(egui::Key::Space), (false, true)),
		] {
			let ctx = egui::Context::default();
			ctx.enable_accesskit();
			let mut state = edit_state();
			let channel = state.selected.unwrap();
			let mut view = MessagingUi::default();
			if direct {
				view.set_interface_tweaks([extensions::InterfaceTweak::DirectUploadButton].into());
			}
			let mut frame = |events| {
				ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(800.0, 600.0),
						)),
						events,
						..Default::default()
					},
					|ui| view.composer(ui, &mut state, channel, &ctx, &mut Vec::new()),
				)
			};
			let mut output = frame(vec![]);
			let label = crate::i18n::translate("lib-ime-updates-text-attach-files");
			let (node, bounds) = output
				.platform_output
				.accesskit_update
				.take()
				.unwrap()
				.nodes
				.into_iter()
				.filter(|(_, node)| node.label() == Some(label.as_str()))
				.find_map(|(id, node)| node.bounds().map(|bounds| (id, bounds)))
				.expect("composer attachment button");
			output.drop_without_applying_deltas();
			let pos = egui::pos2(
				((bounds.x0 + bounds.x1) / 2.0) as f32,
				((bounds.y0 + bounds.y1) / 2.0) as f32,
			);
			if let Some(button) = button {
				for _ in 0..clicks {
					for pressed in [true, false] {
						frame(vec![
							egui::Event::PointerMoved(pos),
							egui::Event::PointerButton {
								pos,
								button,
								pressed,
								modifiers: egui::Modifiers::NONE,
							},
						])
						.drop_without_applying_deltas();
					}
				}
			} else {
				use egui::accesskit::{Action, ActionRequest, TreeId};
				let focused = frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
					action: Action::Focus,
					target_node: node,
					target_tree: TreeId::ROOT,
					data: None,
				})]);
				assert_eq!(
					focused
						.platform_output
						.accesskit_update
						.as_ref()
						.unwrap()
						.focus,
					node
				);
				focused.drop_without_applying_deltas();
				let key = key.unwrap();
				frame(vec![egui::Event::Key {
					key,
					physical_key: Some(key),
					pressed: true,
					repeat: false,
					modifiers: egui::Modifiers::NONE,
				}])
				.drop_without_applying_deltas();
			}
			assert_eq!(
				(view.attach_requested, egui::Popup::is_any_open(&ctx)),
				expected,
				"tweak enabled: {direct}, clicks: {clicks}, button: {button:?}, key: {key:?}",
			);
		}
	}

	#[test]
	fn inline_edit_keeps_the_pending_draft_attachment_separate() {
		let ctx = egui::Context::default();
		let mut state = edit_state();
		let mut view = MessagingUi {
			editing: Some((Id(10), Id(20), "Replacement".into())),
			attachment: Some(("draft.txt".into(), 32)),
			upload_busy: true,
			..Default::default()
		};
		edit_frame(&ctx, &mut view, &mut state, vec![]);
		let commands = edit_frame(
			&ctx,
			&mut view,
			&mut state,
			vec![edit_key(egui::Key::Enter)],
		);
		assert!(
			matches!(commands.as_slice(), [Command::Edit { content, .. }] if content == "Replacement")
		);
		assert_eq!(state.drafts[&Id(10)], "Unsent draft 👋");
		assert_eq!(view.attachment, Some(("draft.txt".into(), 32)));
		assert!(
			!view.attach_requested
				&& !view.remove_attachment_requested
				&& !view.cancel_upload_requested
		);
	}

	#[test]
	fn edit_replacements_keep_silent_literal() {
		let view = MessagingUi {
			text_replace_on_edits: true,
			text_replace_rules: vec![model::TextReplaceRule::new("cat".into(), "@silent".into())],
			..Default::default()
		};
		let (edited, _, emptied) = view.outgoing_transform("cat", true);
		assert_eq!(edited, "@silent");
		assert!(!emptied, "an edit to the literal text @silent is not empty");
		let (sent, _, sent_emptied) = view.outgoing_transform("cat", false);
		assert_eq!(sent, "@silent");
		assert!(sent_emptied, "a send of only the @silent marker is empty");
	}

	#[test]
	fn pending_preview_waits_for_confirmation_and_restore_preserves_new_drafts() {
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
		let channel = state.selected.unwrap();
		let mut view = MessagingUi::default();
		view.preview_attachment(
			"synthetic.png",
			100,
			Some(egui::ColorImage::filled([2, 2], egui::Color32::WHITE)),
		);
		view.preview_sending(&ctx, &mut state);
		let nonce = state.pending.last().unwrap().nonce.clone();
		assert!(
			view.pending_upload.as_ref().unwrap().files[0]
				.preview
				.is_some()
		);
		assert!(view.attachment.is_none());
		view.update_upload_progress(None, true);
		assert_eq!(
			view.pending_upload.as_ref().unwrap().progress,
			Some((100, 100))
		);
		assert_eq!(
			state.pending.last().unwrap().delivery,
			model::Delivery::Sending
		);
		state.pending.last_mut().unwrap().delivery = model::Delivery::Ambiguous;
		state.drafts.insert(channel, "New draft".into());
		view.restore_pending(&mut state, channel, &nonce);
		assert_eq!(state.drafts[&channel], "New draft");
		assert!(state.pending.iter().any(|p| p.nonce == nonce));
		state.drafts.remove(&channel);
		state
			.pending
			.iter_mut()
			.find(|pending| pending.nonce == nonce)
			.unwrap()
			.draft_content = Some("raw caption".into());
		view.restore_pending(&mut state, channel, &nonce);
		assert_eq!(
			state.drafts[&channel], "raw caption",
			"restore hands back the raw draft, not the rewritten payload"
		);
		assert!(!state.pending.iter().any(|p| p.nonce == nonce));
		ctx.run_ui(Default::default(), |ui| {
			view.show(ui, &mut state);
		})
		.drop_without_applying_deltas();
		assert!(view.pending_upload.is_none());

		view.preview_attachment("synthetic.png", 100, None);
		view.preview_sending(&ctx, &mut state);
		let nonce = state.pending.last().unwrap().nonce.clone();
		let mut confirmed = test_support::message(999_999, channel);
		confirmed.author = state.user.clone().unwrap();
		confirmed.nonce = Some(nonce.clone());
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::SendResult {
				nonce,
				result: Ok(confirmed),
			},
		});
		ctx.run_ui(Default::default(), |ui| {
			view.show(ui, &mut state);
		})
		.drop_without_applying_deltas();
		assert!(view.pending_upload.is_none());
		assert!(state.timeline.get(Id(999_999)).is_some());
	}

	#[test]
	fn attachment_only_enter_sends_once_and_busy_upload_blocks_resending() {
		for (busy, allowed, modifiers, repeat) in [
			(true, true, egui::Modifiers::NONE, false),
			(false, true, egui::Modifiers::NONE, false),
			(false, false, egui::Modifiers::NONE, false),
			(false, true, egui::Modifiers::SHIFT, false),
			(false, true, egui::Modifiers::ALT, false),
			(false, true, egui::Modifiers::NONE, true),
		] {
			let ctx = egui::Context::default();
			let mut state = test_support::demo_state();
			state.demo = false;
			let channel = state.selected.unwrap();
			state.drafts.remove(&channel);
			if !allowed {
				state.channels.clear();
			}
			let mut messaging = MessagingUi {
				attachment: Some(("synthetic.txt".into(), 32)),
				upload_busy: busy,
				..Default::default()
			};
			let mut commands = Vec::new();
			let mut editor = egui::Id::NULL;
			ctx.run_ui(Default::default(), |ui| {
				editor = ui.make_persistent_id("message-input");
				messaging.composer(ui, &mut state, channel, &ctx, &mut commands);
			})
			.drop_without_applying_deltas();
			assert!(commands.is_empty(), "Selecting a file must not send it");
			ctx.memory_mut(|m| m.request_focus(editor));
			if repeat {
				// egui derives repeat from held keys, overriding the raw event flag.
				ctx.input_mut(|i| i.keys_down.insert(egui::Key::Enter));
			}
			ctx.run_ui(
				egui::RawInput {
					events: vec![egui::Event::Key {
						key: egui::Key::Enter,
						physical_key: None,
						pressed: true,
						repeat,
						modifiers,
					}],
					..Default::default()
				},
				|ui| messaging.composer(ui, &mut state, channel, &ctx, &mut commands),
			)
			.drop_without_applying_deltas();
			let sends = !busy && allowed && modifiers == egui::Modifiers::NONE && !repeat;
			// A newline is typing too; this test counts sends.
			commands.retain(|command| !matches!(command, Command::Typing { .. }));
			assert_eq!(commands.len(), usize::from(sends));
			if modifiers == egui::Modifiers::SHIFT {
				assert_eq!(state.drafts[&channel], "\n");
			}
			if sends {
				assert!(
					matches!(&commands[0], Command::Send { content, .. } if content.is_empty())
				);
				assert_eq!(state.pending[0].attachments, ["synthetic.txt"]);
				assert!(messaging.attachment.is_none());
				assert!(messaging.upload_busy);
				let mut release = edit_key(egui::Key::Enter);
				if let egui::Event::Key { pressed, .. } = &mut release {
					*pressed = false;
				}
				assert!(
					edit_frame(
						&ctx,
						&mut messaging,
						&mut state,
						vec![release, edit_key(egui::Key::Enter)],
					)
					.is_empty(),
					"Another Send before desktop dispatch must not enqueue the attachment again"
				);
			} else {
				assert!(
					messaging.attachment.is_some(),
					"Unavailable sends retain selected metadata"
				);
			}
		}
	}

	#[test]
	fn rendering_does_not_hide_saved_drafts_and_clears_survive_hydration() {
		let mut state = State {
			selected: Some(Id(1)),
			channels: vec![model::Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				last_message: None,
				id: Id(1),
				guild: None,
				parent_id: None,
				position: 0,
				name: "Synthetic".into(),
				kind: 1,
				recipients: Vec::new(),
				member_list_id: None,
				tags: None,
				message_count: None,
				icon: None,
				owner: None,
			}],
			..Default::default()
		};
		let mut messaging = MessagingUi {
			draft_restore_pending: true,
			..Default::default()
		};
		let mut output = egui::Context::default().run_ui(Default::default(), |ui| {
			messaging.show(ui, &mut state);
		});
		output.textures_delta.clear();
		assert!(
			state.drafts.is_empty(),
			"merely viewing must not suppress asynchronous hydration"
		);
		state
			.drafts
			.entry(Id(1))
			.or_insert("saved synthetic draft".into());
		assert_eq!(state.drafts[&Id(1)], "saved synthetic draft");
		messaging.clear_draft(&mut state, Id(1));
		for _ in 0..3 {
			egui::Context::default()
				.run_ui(Default::default(), |ui| {
					messaging.show(ui, &mut state);
				})
				.drop_without_applying_deltas();
		}
		assert!(
			state.drafts.contains_key(&Id(1)),
			"unchanged renders must retain the explicit clear until hydration completes"
		);
		state
			.drafts
			.entry(Id(1))
			.or_insert("old disk snapshot".into());
		assert!(state.drafts[&Id(1)].is_empty());

		messaging.draft_restore_pending = false;
		state.drafts.retain(|_, text| !text.is_empty());
		for channel in 1..=64 {
			state.drafts.insert(Id(channel), "synthetic".into());
		}
		messaging.clear_draft(&mut state, Id(1));
		assert_eq!(
			state.drafts.len(),
			63,
			"clearing at the slot limit must free capacity"
		);
		assert_eq!(messaging.draft_changes, [Id(1), Id(1)]);
	}
}

/// Offline guild/private-call member-row check; no service or audio access.
#[cfg(debug_assertions)]
pub fn debug_member_voice_status_check(mut state: State, mut private: State) {
	let entry = state.voice.roster[1].clone();
	state.voice.roster = vec![entry.clone()];
	state.voice.active = None;
	let text_channel = state
		.channels
		.iter()
		.find(|channel| channel.guild == Some(entry.guild) && channel.kind == 0)
		.unwrap()
		.id;
	let mut member = entry.member.clone().unwrap();
	member.custom_status = Some("Synthetic status".into());
	state.selected = Some(text_channel);
	state.gateway_connected = true;
	state.members = Some(model::MemberList {
		guild: Some(entry.guild),
		channel: text_channel,
		request: 0,
		start: 0,
		slots: vec![Some(model::MemberSlot::Person(member))],
		total: 1,
		lazy: false,
		freshness: model::Freshness::Fresh,
		groups: vec![],
		ranges: vec![],
	});
	let mut view = MessagingUi {
		language: i18n::Language::English,
		..Default::default()
	};
	let ctx = egui::Context::default();
	let render = |view: &mut MessagingUi, state: &mut State| {
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(240.0, 100.0),
				)),
				..Default::default()
			},
			|ui| view.member_rows(ui, state, egui::Color32::BLACK, &mut vec![]),
		);
		let labels = output
			.shapes
			.iter()
			.filter_map(|shape| match &shape.shape {
				egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
				_ => None,
			})
			.collect::<Vec<_>>();
		output.drop_without_applying_deltas();
		labels
	};
	for _ in 0..2 {
		let labels = render(&mut view, &mut state);
		assert!(labels.iter().any(|text| text == "In voice"));
		assert!(labels.iter().any(|text| text == "Synthetic status"));
	}
	state.gateway_connected = false;
	assert!(
		!render(&mut view, &mut state)
			.iter()
			.any(|text| text == "In voice")
	);
	state.gateway_connected = true;
	state.voice.roster[0].guild = Id(999);
	assert!(
		!render(&mut view, &mut state)
			.iter()
			.any(|text| text == "In voice")
	);
	state.voice.roster[0].guild = entry.guild;
	state.voice.roster.clear();
	assert!(
		!render(&mut view, &mut state)
			.iter()
			.any(|text| text == "In voice")
	);
	state.voice.roster.push(entry.clone());
	state.channels.retain(|channel| channel.id != entry.channel);
	assert!(
		!render(&mut view, &mut state)
			.iter()
			.any(|text| text == "In voice")
	);

	let channel = private.selected.unwrap();
	let user = private.channel(channel).unwrap().recipients[0].clone();
	private.gateway_connected = true;
	private.members = Some(model::MemberList {
		guild: None,
		channel,
		request: 0,
		start: 0,
		slots: vec![Some(model::MemberSlot::Person(model::Member {
			user: user.clone(),
			roles: vec![],
			nick: None,
			status: Some("online".into()),
			custom_status: Some("Synthetic status".into()),
			activities: vec![],
			clients: Default::default(),
		}))],
		total: 1,
		lazy: false,
		freshness: Freshness::Fresh,
		groups: vec![],
		ranges: vec![],
	});
	// The peer is in a shared server, while the viewer is looking at their DM.
	let mut server_entry = entry.clone();
	server_entry.participant.user = user.id;
	private.voice.roster = vec![server_entry];
	assert!(
		render(&mut view, &mut private)
			.iter()
			.any(|text| text == "In voice")
	);
	private.apply(client_core::Envelope {
		generation: private.generation,
		event: client_core::Event::UserAction(client_core::user_actions::Event::Friends(Some(
			vec![(user.clone(), "synthetic".into())],
		))),
	});
	private.direct_presences.push(model::MemberPresence {
		user: user.id,
		status: Some("online".into()),
		custom_status: Some("Synthetic status".into()),
		activities: vec![],
		clients: Default::default(),
	});
	let check_cards = |view: &mut MessagingUi, state: &mut State, header: bool| {
		let check_dm_alignment = |output: &egui::FullOutput| {
			let text_rect = |label: &str| {
				output
					.shapes
					.iter()
					.find_map(|shape| match &shape.shape {
						egui::Shape::Text(text) if text.galley.text() == label => {
							Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
						}
						_ => None,
					})
					.unwrap()
			};
			let name = text_rect(&user.name);
			let status = text_rect("Synthetic status");
			let avatar = text_rect("RS"); // The synthetic peer's avatar initials.
			assert!(status.top() >= name.bottom(), "DM status overlaps its name");
			assert!(
				(name.union(status).center().y - avatar.center().y).abs() < 1.0,
				"DM name/status block is not centered beside its avatar"
			);
		};
		for surface in ["friends", "profile", "dm-list", "dm-header"]
			.into_iter()
			.filter(|surface| header || *surface != "dm-header")
		{
			for frame in 0..2 {
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(800.0, 700.0),
						)),
						..Default::default()
					},
					|ui| match surface {
						"friends" => view.friends_page(ui, state, &mut vec![]),
						"profile" => {
							profiles::show_with_session(
								ui,
								&user,
								None,
								state,
								&mut view.avatars,
								&mut None,
								&mut markdown::FormatCache::default(),
								true,
								egui::pos2(50.0, 50.0),
								&mut profiles::ProfileSession::default(),
							);
						}
						"dm-list" => {
							view.channel_list(ui, state);
						}
						_ => view.channel_header_row(ui, state, false, false, false, &mut vec![]),
					},
				);
				let found = output.shapes.iter().any(|shape| {
					matches!(&shape.shape,
				egui::Shape::Text(text) if text.galley.text() == "In voice")
				});
				if surface == "dm-list" && frame == 1 {
					check_dm_alignment(&output);
					let voice = std::mem::take(&mut state.voice);
					let status_only = ctx.run_ui(egui::RawInput::default(), |ui| {
						view.channel_list(ui, state);
					});
					check_dm_alignment(&status_only);
					status_only.drop_without_applying_deltas();
					state.voice = voice;
				}
				output.drop_without_applying_deltas();
				if frame == 1 {
					assert!(found, "shared-server voice badge missing from {surface}");
				}
			}
		}
	};
	check_cards(&mut view, &mut private, true);
	private.gateway_connected = false;
	assert!(!profiles::voice_users(&private).contains(&user.id));
	assert!(!profiles::user_in_voice(&private, user.id));
	private.gateway_connected = true;
	let guild = private
		.guilds
		.iter()
		.find(|guild| guild.id == entry.guild)
		.unwrap()
		.clone();
	private.guilds.retain(|guild| guild.id != entry.guild);
	assert!(!profiles::voice_users(&private).contains(&user.id));
	assert!(!profiles::user_in_voice(&private, user.id));
	private.guilds.push(guild);
	private.voice.roster.clear();
	assert!(
		!render(&mut view, &mut private)
			.iter()
			.any(|text| text == "In voice")
	);
	private.demo = false;
	private.apply_voice(client_core::voice::Event::Call {
		channel,
		ringing: Some(vec![]),
		unavailable: false,
		participants: Some(vec![client_core::voice::Participant {
			user: user.id,
			muted: false,
			deafened: false,
			server_muted: false,
			server_deafened: false,
			video: false,
			streaming: false,
			suppressed: false,
			request_to_speak: false,
		}]),
	});
	private.demo = true;
	for _ in 0..2 {
		assert!(
			render(&mut view, &mut private)
				.iter()
				.any(|text| text == "In voice")
		);
	}
	private.selected = Some(entry.channel);
	assert!(profiles::voice_users(&private).contains(&user.id));
	assert!(profiles::user_in_voice(&private, user.id));
	check_cards(&mut view, &mut private, false);
	private.selected = Some(channel);
	private.demo = false;
	private.apply_voice(client_core::voice::Event::Call {
		channel,
		ringing: None,
		participants: Some(vec![]),
		unavailable: false,
	});
	private.demo = true;
	assert!(
		!render(&mut view, &mut private)
			.iter()
			.any(|text| text == "In voice")
	);

	println!(
		"Member voice status debug check passed: shared-server voice across member rows, friends, profile, DM list and header; private calls, disconnect and departure. Synthetic egui rendering only."
	);
}

#[cfg(debug_assertions)]
pub fn debug_member_search_check(state: &State, channel: Id) {
	mentions::debug_member_search_check(state, channel);
}

#[cfg(debug_assertions)]
pub fn debug_suggestion_pointer_check(state: &mut State, channel: Id) {
	mentions::debug_pointer_check(state, channel);
}

#[cfg(debug_assertions)]
pub fn debug_role_mentions_check(state: &mut State) {
	mentions::debug_role_mentions_check(state);
}

#[cfg(debug_assertions)]
pub fn debug_forward_check(state: &mut State) {
	let source = state
		.timeline
		.row_ids()
		.find(|id| state.can_forward(*id))
		.expect("forwardable fixture");
	let target = state.selected.unwrap();
	let draft = state.drafts.get(&target).cloned();
	let mut dialog = forwarding::ForwardDialog::default();
	dialog.open(state, source);
	let ctx = egui::Context::default();
	let mut avatars = avatars::Avatars::default();
	for _ in 0..2 {
		ctx.run_ui(egui::RawInput::default(), |ui| {
			dialog.show(ui.ctx(), state, &mut avatars, &mut Vec::new())
		})
		.drop_without_applying_deltas();
	}
	// Exercise the shared row through its text area, not just the checkbox.
	let row_ctx = egui::Context::default();
	let mut selected = false;
	let mut row = egui::Rect::NOTHING;
	let mut draw = |events| {
		row_ctx
			.run_ui(
				egui::RawInput {
					events,
					..Default::default()
				},
				|ui| {
					ui.set_width(320.0);
					let response =
						design::selection_row(ui, selected, "Destination", "Server", |_, _| {});
					row = response.rect;
					assert_eq!(row.height(), 56.0);
					if response.clicked() {
						selected = !selected;
					}
					icons::button(
						ui,
						icons::Icon::Forward,
						28.0,
						&crate::i18n::translate("lib-debug-forward-check-forward-message"),
					);
				},
			)
			.drop_without_applying_deltas();
	};
	draw(Vec::new());
	draw(Vec::new());
	let point = egui::pos2(90.0, 22.0);
	for pressed in [true, false] {
		draw(vec![
			egui::Event::PointerMoved(point),
			egui::Event::PointerButton {
				pos: point,
				button: egui::PointerButton::Primary,
				pressed,
				modifiers: egui::Modifiers::NONE,
			},
		]);
	}
	assert!(selected, "Clicking the row label selects the destination");
	assert!(state.prepare_forward(source, &[target; 6], "").is_empty());
	assert!(
		state
			.prepare_forward(source, &[target, target], "")
			.is_empty()
	);
	let commands = state.prepare_forward(source, &[target], "Optional note");
	assert_eq!(commands.len(), 2);
	assert!(
		matches!(&commands[0], Command::Forward { message, channel, .. } if *message == source && *channel == target)
	);
	assert!(
		matches!(&commands[1], Command::Send { content, reply: None, .. } if content == "Optional note")
	);
	assert_eq!(state.drafts.get(&target).cloned(), draft);
	for command in commands {
		state.command_rejected(command);
	}
	assert!(
		state
			.pending
			.iter()
			.all(|p| p.delivery != model::Delivery::Sending)
	);
}

/// Offline issue #559 check; no transport, image worker or audio device is attached.
#[cfg(feature = "demo")]
pub fn debug_gif_favorites_check(mut message: model::Message) -> Vec<model::Gif> {
	let proxy = "https://images-ext-1.discordapp.net/external/synthetic/https/example.org/wave.gif";
	let cases = [
		(
			"https://cdn.discordapp.com/attachments/1/2/wave.gif?ex=abc&is=def&hm=123",
			None,
			false,
		),
		("https://example.org/wave.gif", Some(proxy), false),
		("https://media.tenor.com/synthetic/wave.mp4", None, true),
	];
	let mut gifs = Vec::new();
	for (url, proxy_url, animated) in cases {
		let media = model::EmbedMedia {
			url: Some(url.into()),
			proxy_url: proxy_url.map(str::to_owned),
			width: 320,
			height: 200,
			..Default::default()
		};
		let gif = embeds::gif_for_media(&media, None, animated).expect("GIF can be starred");
		assert_eq!(gif.url, url);
		assert_eq!(gif.preview, proxy_url.unwrap_or(url));
		gifs.push(gif);
	}
	let webp_media = model::EmbedMedia {
		url: Some("https://static.klipy.com/ii/synthetic/a1.webp".into()),
		proxy_url: None,
		width: 320,
		height: 200,
		..Default::default()
	};
	let webp_gif = embeds::gif_for_media(&webp_media, None, true)
		.expect("Animated WebP provider media recognized");
	assert_eq!(
		webp_gif.url,
		"https://static.klipy.com/ii/synthetic/a1.webp"
	);
	assert!(
		embeds::gif_for_media(
			&model::EmbedMedia {
				url: Some("https://example.org/still.png".into()),
				proxy_url: Some(proxy.into()),
				..Default::default()
			},
			None,
			false
		)
		.is_some()
	); // Proxy itself identifies an animated image.
	assert!(
		embeds::gif_for_media(
			&model::EmbedMedia {
				url: Some("https://example.org/wave.gif".into()),
				..Default::default()
			},
			None,
			false
		)
		.is_none(),
		"foreign originals do not authorize a fetch"
	);
	for bad in [
		"https://user@example.org/x.gif",
		"http://example.org/x.gif",
		"https://example.org/x.gif\n",
	] {
		assert!(!model::valid_gif_favorite_url(bad));
	}
	let ctx = egui::Context::default();
	let mut state = client_core::State::default();
	let mut images = avatars::Avatars::default();
	let mut download = DownloadUi::default();
	message.attachments.clear();
	message.attachments.push(model::Attachment {
		id: model::Id(2),
		filename: "wave.gif".into(),
		description: None,
		content_type: Some("image/gif".into()),
		size: 100,
		spoiler: false,
		duration_ms: None,
		waveform: vec![],
		media: model::EmbedMedia {
			url: Some(gifs[0].url.clone()),
			width: 320,
			height: 200,
			..Default::default()
		},
	});
	let mut star = None;
	for click in [false, true] {
		let events = star
			.filter(|_| click)
			.map(|pos| {
				vec![
					egui::Event::PointerMoved(pos),
					egui::Event::PointerButton {
						pos,
						button: egui::PointerButton::Primary,
						pressed: true,
						modifiers: Default::default(),
					},
					egui::Event::PointerButton {
						pos,
						button: egui::PointerButton::Primary,
						pressed: false,
						modifiers: Default::default(),
					},
				]
			})
			.unwrap_or_default();
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(640.0, 480.0),
				)),
				events,
				..Default::default()
			},
			|ui| {
				attachments::show(
					ui,
					&message,
					&mut images,
					&mut None,
					&mut None,
					&mut download,
					&mut audio::AudioUi::default(),
					&mut video::VideoUi::default(),
					true,
					&mut select::Surface::new(ui, "gif-check"),
					design::MessageCardSurface::Opaque,
				);
			},
		);
		star = output.shapes.iter().find_map(|shape| match &shape.shape {
			egui::Shape::Rect(rect) if rect.rect.size() == egui::Vec2::splat(30.0) => {
				Some(rect.rect.center())
			}
			_ => None,
		});
		output.drop_without_applying_deltas();
	}
	let clicked = download
		.gif_favorite_request
		.take()
		.expect("attachment star click");
	assert!(state.toggle_gif_favorite(&clicked));
	assert!(state.is_gif_favorite(&clicked));
	assert!(state.toggle_gif_favorite(&clicked));
	assert!(!state.is_gif_favorite(&clicked));
	gifs
}

/// Offline exercise of the same picker, composer, Markdown and optimistic row paths.
#[cfg(all(debug_assertions, feature = "demo"))]
pub fn debug_image_sharing(state: &mut State) -> (Vec<model::ImageShare>, String) {
	let ctx = egui::Context::default();
	let channel = state.selected.unwrap();
	let mut view = MessagingUi::default();
	let mut commands = Vec::new();
	let picked = mentions::debug_image_completion(state);
	assert_eq!(picked, emoji_picker::debug_fallback_choice(state));
	let sticker = model::ImageShare::Sticker {
		id: Id(9201),
		format_type: 1,
	}
	.markdown("Wave [hello]")
	.unwrap();
	let mixed = format!("Hello {picked} {sticker}!");
	assert!(model::ImageShare::markdown_only(&mixed).is_none());
	assert!(model::ImageShare::markdown_only("[evil](https://example.com/image.png)").is_none());
	assert!(
		model::ImageShare::from_url("https://cdn.discordapp.com/emojis/9002.gif?size=64&extra=1")
			.is_none()
	);
	assert!(
		model::ImageShare::from_url("https://cdn.discordapp.com/emojis/09002.gif?size=64")
			.is_none()
	);
	state.drafts.insert(channel, mixed.clone());
	for dark in [true, false] {
		ctx.set_visuals(if dark {
			egui::Visuals::dark()
		} else {
			egui::Visuals::light()
		});
		for _ in 0..2 {
			let output = ctx.run_ui(Default::default(), |ui| {
				view.composer(ui, state, channel, &ctx, &mut commands);
				markdown::Formatted::parse(&mixed).show_with_images(
					ui,
					&mut None,
					&mut None,
					&[],
					None,
					&mut profiles::ProfileSession::default(),
					(&mut view.avatars, true, &[]),
					design::MessageCardSurface::Conversation,
				);
			});
			assert!(
				output.shapes.iter().any(
					|shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.brush.is_some())
				),
				"native inline artwork renders"
			);
			output.drop_without_applying_deltas();
		}
	}
	assert!(
		commands.is_empty() && view.image_share_requested.is_none(),
		"picking and rendering never sends"
	);
	view.submit_composer(state, &ctx, &mut commands);
	assert!(matches!(commands.as_slice(), [Command::Send { content, .. }] if content == &mixed));
	assert!(state.pending.last().unwrap().attachments.is_empty());
	state.pending.clear();
	commands.clear();
	// The demo guild denies embeds, so it must still use the file path.
	state.drafts.insert(channel, sticker.clone());
	view.submit_composer(state, &ctx, &mut commands);
	assert!(commands.is_empty());
	assert_eq!(view.image_share_requested.take().unwrap().2.len(), 1);
	let dm = Id(22);
	state.selected = Some(dm);
	for (draft, expected) in [
		(
			sticker.clone(),
			r"[Wave \[hello\]](https://media.discordapp.net/stickers/9201.png?size=160&lossless=true&name=Wave+%5Bhello%5D)",
		),
		(
			model::ImageShare::Sticker {
				id: Id(9203),
				format_type: 4,
			}
			.markdown("Party")
			.unwrap(),
			"[Party](https://media.discordapp.net/stickers/9203.gif?size=160&lossless=true&name=Party)",
		),
		(
			format!("{picked} "),
			r"[serein\_party](https://cdn.discordapp.com/emojis/9002.gif?size=48&lossless=true&name=serein_party)",
		),
	] {
		state.drafts.insert(dm, draft);
		view.submit_composer(state, &ctx, &mut commands);
		assert!(view.image_share_requested.is_none());
		let [Command::Send { content, .. }] = commands.as_slice() else {
			panic!("single artwork should send as a named link");
		};
		assert_eq!(content, expected);
		assert!(state.pending.last().unwrap().attachments.is_empty());
		state.pending.clear();
		commands.clear();
	}
	let animated = model::ImageShare::Sticker {
		id: Id(9202),
		format_type: 2,
	};
	state.drafts.insert(dm, animated.markdown("Dance").unwrap());
	view.submit_composer(state, &ctx, &mut commands);
	assert!(commands.is_empty());
	assert_eq!(view.image_share_requested.take().unwrap().2, [animated]);
	state.drafts.remove(&dm);
	state.selected = Some(channel);
	view.preview_attachment(
		"emoji-9002.gif",
		12,
		Some(egui::ColorImage::filled([4, 4], egui::Color32::WHITE)),
	);
	let command = state.prepare_image_send(&["emoji-9002.gif"]).unwrap();
	view.stage_pending_upload(&ctx, &command);
	let output = ctx.run_ui(Default::default(), |ui| {
		pending::show(
			ui,
			state.pending.last().unwrap(),
			(false, 10, false, u64::MAX),
			state,
			(
				&mut view.avatars,
				&mut None,
				&mut view.profile,
				&mut None,
				&mut markdown::FormatCache::default(),
			),
			view.pending_upload.as_ref(),
			(&mut None, &mut None, &mut false),
		);
	});
	assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == "Restore to composer")), "sending artwork has no restore button");
	output.drop_without_applying_deltas();
	state.pending.clear();
	view = MessagingUi::default();
	let alone = format!("{picked} {sticker}");
	state.drafts.insert(channel, alone.clone());
	view.submit_composer(state, &ctx, &mut commands);
	view.submit_composer(state, &ctx, &mut commands);
	assert!(commands.is_empty() && state.pending.is_empty());
	let (generation, queued_channel, assets, draft) = view.image_share_requested.take().unwrap();
	assert_eq!((generation, queued_channel), (state.generation, channel));
	assert_eq!(assets.len(), 2);
	assert_eq!(
		state.drafts[&channel], alone,
		"preparation retains the draft until success"
	);
	(assets, draft)
}

/// Offline interaction check for PR 565; never attaches service or image workers.
#[cfg(all(debug_assertions, feature = "demo"))]
pub fn debug_pr565(mut state: State, mut user: model::User) {
	state.debug_profile_note_read_check(&user);
	profiles::debug_activity_panel(&state);
	profiles::debug_board_layout();
	user.avatar = Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into());
	markdown::Formatted::debug_quote_regressions();
	let ctx = egui::Context::default();
	ctx.enable_accesskit();
	design::apply(&ctx);
	let mut view = MessagingUi::default();
	view.preview_profile(user.clone());
	let frame = |view: &mut MessagingUi, state: &mut State, events| {
		let mut output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(1120.0, 900.0),
				)),
				events,
				focused: true,
				..Default::default()
			},
			|ui| {
				view.show(ui, state);
			},
		);
		output.textures_delta.clear();
		output
	};
	let avatar = |output: &egui::FullOutput, label: &str| {
		let bounds = output
			.platform_output
			.accesskit_update
			.as_ref()
			.unwrap()
			.nodes
			.iter()
			.find_map(|(_, node)| {
				(node.label() == Some(label))
					.then(|| node.bounds())
					.flatten()
					.filter(|rect| rect.x1 - rect.x0 > 50.0)
			})
			.expect("profile avatar is accessible");
		egui::pos2(
			((bounds.x0 + bounds.x1) / 2.0) as f32,
			((bounds.y0 + bounds.y1) / 2.0) as f32,
		)
	};
	let click = |view: &mut MessagingUi, state: &mut State, pos| {
		for pressed in [true, false] {
			frame(
				view,
				state,
				vec![
					egui::Event::PointerMoved(pos),
					egui::Event::PointerButton {
						pos,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					},
				],
			);
		}
	};
	for _ in 0..3 {
		frame(&mut view, &mut state, vec![]);
	}
	let compact = frame(&mut view, &mut state, vec![]);
	let connection = state
		.profile
		.as_ref()
		.unwrap()
		.data
		.as_ref()
		.unwrap()
		.connections[0]
		.name
		.clone();
	assert!(!compact.shapes.iter().any(
		|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == connection)
	));
	let own = state.user.clone().unwrap();
	state.own_profile.data = Some(profiles::synthetic(&own, None));
	assert_eq!(
		profiles::known_username(&state, own.id).as_deref(),
		Some("serein.preview")
	);
	click(
		&mut view,
		&mut state,
		avatar(&compact, &i18n::translate("profiles-view-full-profile")),
	);
	for _ in 0..3 {
		frame(&mut view, &mut state, vec![]);
	}
	let full = frame(&mut view, &mut state, vec![]);
	assert!(
		ctx.memory(|memory| memory.area_rect(egui::Id::unique("user-profile-full")))
			.is_some()
	);
	assert!(
		full.shapes.iter().any(
			|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == connection)
		),
		"full profile retains connections"
	);
	click(
		&mut view,
		&mut state,
		avatar(
			&full,
			&i18n::translate("profiles-show-view-profile-picture"),
		),
	);
	let image = &view
		.profile_image
		.as_ref()
		.expect("full avatar opens image")
		.attachment;
	assert!(image.media.url.as_ref().unwrap().contains("size=2048"));
	view.profile_image = None;
	user.webhook = true;
	view.preview_profile(user);
	for _ in 0..3 {
		frame(&mut view, &mut state, vec![]);
	}
	let webhook = frame(&mut view, &mut state, vec![]);
	click(
		&mut view,
		&mut state,
		avatar(
			&webhook,
			&i18n::translate("profiles-show-view-profile-picture"),
		),
	);
	assert!(
		view.profile_image.is_some(),
		"webhook avatar still opens its image"
	);
	emoji_picker::debug_gif_retry(&mut state);
	println!(
		"Profile avatar navigation, connections, username fallback, GIF retry and Markdown checks passed."
	);
}

#[cfg(all(debug_assertions, feature = "demo"))]
pub use timeline::debug_copy_feedback_check;
