//! Native community extensions UI. The desktop owns all package IO and execution.
use crate::{design, icons};
use client_core::{MAX_DRAFT_BYTES, State};
use extensions::{
	Capability, Element, ExtensionKind, Invocation, Manifest, Output, Placement, Surface,
};
use model::Id;
use std::{
	collections::{BTreeMap, BTreeSet},
	sync::Arc,
};

/// A reversible text replacement tied to the exact original message text.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct AlternativeView {
	plugin: Arc<str>,
	plugin_name: Arc<str>,
	note: Arc<str>,
	pub(crate) text: Arc<str>,
	pub(crate) show: bool,
	pub(crate) channel: Id,
	original: Arc<str>,
}

impl AlternativeView {
	pub(crate) fn matches(&self, message: &model::Message) -> bool {
		self.channel == message.channel && self.original.as_ref() == message.content.as_str()
	}

	pub(crate) fn paint(
		&self,
		ui: &mut egui::Ui,
		surface: &mut crate::select::Surface,
	) -> egui::Rect {
		let (pos, galley, response) =
			egui::Label::new(egui::RichText::new(self.text.as_ref()).size(16.0))
				.selectable(false)
				.layout_in_ui(ui);
		surface.run(ui, &response, pos, galley, Vec::new());
		response.rect
	}

	/// A native switch identifies the extension and the text version currently displayed.
	pub(crate) fn switch(&self, ui: &mut egui::Ui) -> egui::Response {
		let label = if self.show {
			format!("{} · {} — show original text", self.plugin_name, self.note)
		} else {
			format!("{} · Original text — show {}", self.plugin_name, self.note)
		};
		icons::button_immediate(ui, icons::Icon::SortArrows, 18.0, &label)
	}
}

const MAX_ALTERNATIVES_KEPT: usize = 500;

/// Structured saved-media key for one attachment star. Built from the numeric IDs
/// already on the message, so checking a star costs no per-frame allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct AttachmentMarkKey {
	pub channel: Id,
	pub message: Id,
	pub attachment: Id,
}

impl AttachmentMarkKey {
	pub fn from_mark(mark: &extensions::AttachmentMark) -> Option<Self> {
		Some(Self {
			channel: mark.channel_id.parse().ok()?,
			message: mark.message_id.parse().ok()?,
			attachment: mark.attachment_id.parse().ok()?,
		})
	}
}

/// Structured saved-media key for one embed-media star.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct EmbedMarkKey {
	pub channel: Id,
	pub message: Id,
	pub embed_index: u16,
	pub slot: extensions::EmbedMediaSlot,
}

impl EmbedMarkKey {
	pub fn from_mark(mark: &extensions::EmbedMark) -> Option<Self> {
		Some(Self {
			channel: mark.channel_id.parse().ok()?,
			message: mark.message_id.parse().ok()?,
			embed_index: mark.embed_index,
			slot: mark.slot,
		})
	}
}

#[derive(Clone)]
pub struct ExtensionEntry {
	pub description: String,
	pub preview: Option<extensions::Preview>,
	pub theme_preview: Option<extensions::Theme>,
	pub cover_image: Option<Arc<egui::ColorImage>>,
	pub local_theme: bool,
	pub manifest: Manifest,
	pub reviewed: bool,
	pub sha256: String,
	pub download_bytes: u64,
	pub enabled: bool,
	pub cleanup_pending: bool,
	pub update_available: bool,
	pub update_manifest: Option<Manifest>,
	/// Attachment keys the plugin currently marks as saved.
	pub attachment_marks: Arc<std::collections::BTreeSet<AttachmentMarkKey>>,
	/// Embed-media keys the plugin currently marks as saved.
	pub embed_marks: Arc<std::collections::BTreeSet<EmbedMarkKey>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtensionContext {
	// Host-only correlation. A delayed page cannot reopen or mutate another picker.
	media_page: Option<u64>,
	pub app_wide: bool,
	pub generation: u64,
	pub channel: Option<Id>,
	pub draft: Option<String>,
	/// The call at invocation time; only voice proposals use this guard.
	pub voice_request: Option<(Id, u64)>,
	pub watched_streams: [Option<Id>; client_core::voice::MAX_WATCHED_STREAMS],
}
impl ExtensionContext {
	pub fn capture(state: &State, composer: bool) -> Self {
		Self {
			media_page: None,
			app_wide: false,
			generation: state.generation,
			channel: state.selected,
			watched_streams: state
				.voice
				.active
				.as_ref()
				.map(|call| call.watching)
				.unwrap_or_default(),
			voice_request: state
				.voice
				.active
				.as_ref()
				.map(|call| (call.channel, call.request)),
			draft: composer.then(|| {
				state
					.selected
					.and_then(|id| state.drafts.get(&id))
					.cloned()
					.unwrap_or_default()
			}),
		}
	}
	pub fn panel(state: &State) -> Self {
		Self {
			app_wide: true,
			channel: None,
			..Self::capture(state, false)
		}
	}
	pub fn is_current(&self, state: &State) -> bool {
		self.generation == state.generation
			&& (self.app_wide || self.channel == state.selected)
			&& self.draft.as_ref().is_none_or(|draft| {
				state
					.selected
					.and_then(|id| state.drafts.get(&id))
					.map_or("", String::as_str)
					== draft
			})
	}
}

#[allow(clippy::large_enum_variant)]
pub enum ExtensionRequest {
	ExportStorage {
		id: String,
	},
	EditTheme {
		id: String,
		preview: bool,
	},
	PickThemeImage,
	PickThemeCover,
	SaveTheme {
		package: Box<extensions::Package>,
	},
	ExportTheme {
		package: Box<extensions::Package>,
	},
	PreviewTheme {
		theme: Option<Box<extensions::Theme>>,
		image: Option<Arc<egui::ColorImage>>,
	},
	SelectTheme {
		id: Option<String>,
	},
	Preview {
		id: String,
	},
	RefreshCatalog,
	Import,
	Enable {
		id: String,
		grants: Vec<Capability>,
		sha256: String,
		reviewed: bool,
	},
	Disable {
		id: String,
	},
	Invoke {
		id: String,
		invocation: Invocation,
		context: ExtensionContext,
	},
	ActionResult {
		id: String,
		result: extensions::ActionResult,
		context: ExtensionContext,
	},
}

const CONTEXT_ACTIONS: &str = "extension-context-actions";
const CONTEXT_CHOICE: &str = "extension-context-choice";
/// The session the published menu entries belong to, stored with a choice so that a choice
/// made before an account or connection change is dropped instead of run for the new one.
const CONTEXT_SESSION: &str = "extension-context-session";

/// A plugin menu action chosen this frame, with what it was chosen on and for which session.
type MenuChoice = (MenuAction, extensions::MenuTarget, ExtensionContext);

/// Adds plugin actions for `target` to a user, channel or server menu: the "Extensions"
/// group first, then entries placed at the top. The choice is dispatched next frame.
pub(crate) fn context_menu_items(ui: &mut egui::Ui, target: extensions::MenuTarget) {
	context_menu_targets(ui, std::slice::from_ref(&target));
}

/// The top of a menu for a row that is one or several things at once (a DM row is both a
/// user and a channel). Plugins that keep their entries grouped sit under their own name in
/// an "Extensions" submenu; when more than one target has grouped actions, each group is
/// headed by what it acts on, so equal labels stay distinct. Plugins allowed to place their
/// own entries follow with those placed at the top. Absent when no plugin offers anything.
pub(crate) fn context_menu_targets(ui: &mut egui::Ui, targets: &[extensions::MenuTarget]) {
	let actions = context_actions(ui.ctx());
	let for_target = |target: &extensions::MenuTarget, grouped: bool| -> Vec<MenuAction> {
		actions
			.iter()
			.filter(|(surface, action)| {
				*surface == target.surface() && action.slot.is_none() == grouped
			})
			.map(|(_, action)| action.clone())
			.collect()
	};
	let grouped: Vec<_> = targets
		.iter()
		.map(|target| (target, for_target(target, true)))
		.filter(|(_, list)| !list.is_empty())
		.collect();
	let mut shown = false;
	if !grouped.is_empty() {
		shown = true;
		ui.menu_button(
			crate::i18n::translate("timeline-message-actions-extensions"),
			|ui| {
				for (index, (target, list)) in grouped.iter().enumerate() {
					if grouped.len() > 1 {
						if index > 0 {
							ui.separator();
						}
						let heading = match target.surface() {
							Surface::User => "extensions-ui-menu-group-user",
							_ => "extensions-ui-menu-group-conversation",
						};
						ui.label(
							egui::RichText::new(crate::i18n::translate(heading))
								.small()
								.color(crate::design::palette(ui).muted),
						);
					}
					plugin_groups(ui, list, &mut |ui, action| {
						choose_context(ui, action, target);
					});
				}
			},
		);
	}
	for target in targets {
		let own = for_target(target, false);
		shown |= slot_entries(
			ui,
			&own,
			&[Placement::Top, Placement::AfterCopy],
			&mut |ui, action| {
				choose_context(ui, action, target);
			},
		);
	}
	if shown {
		ui.separator();
	}
}

/// The bottom of the same menus: entries plugins placed last, after a separator.
pub(crate) fn context_menu_bottom(ui: &mut egui::Ui, targets: &[extensions::MenuTarget]) {
	let actions = context_actions(ui.ctx());
	let mut separated = false;
	for target in targets {
		let own: Vec<_> = actions
			.iter()
			.filter(|(surface, action)| {
				*surface == target.surface() && action.slot == Some(Placement::Bottom)
			})
			.map(|(_, action)| action.clone())
			.collect();
		if own.is_empty() {
			continue;
		}
		if !separated {
			ui.separator();
			separated = true;
		}
		slot_entries(ui, &own, &[Placement::Bottom], &mut |ui, action| {
			choose_context(ui, action, target);
		});
	}
}

fn context_actions(ctx: &egui::Context) -> Arc<Vec<(Surface, MenuAction)>> {
	ctx.data(|data| {
		data.get_temp::<Arc<Vec<(Surface, MenuAction)>>>(egui::Id::unique(CONTEXT_ACTIONS))
	})
	.unwrap_or_default()
}

/// Whether any enabled plugin offers an action in menus of this kind.
pub(crate) fn has_context_actions(ctx: &egui::Context, surface: Surface) -> bool {
	context_actions(ctx).iter().any(|(s, _)| *s == surface)
}

/// Records `action` on `target` as this frame's choice, for dispatch next frame.
fn choose_context(ui: &mut egui::Ui, action: &MenuAction, target: &extensions::MenuTarget) {
	let session = ui
		.ctx()
		.data(|data| data.get_temp::<ExtensionContext>(egui::Id::unique(CONTEXT_SESSION)));
	let Some(session) = session else {
		return;
	};
	ui.ctx().data_mut(|data| {
		data.insert_temp::<Option<MenuChoice>>(
			egui::Id::unique(CONTEXT_CHOICE),
			Some((action.clone(), target.clone(), session)),
		);
	});
	ui.ctx().request_repaint();
	ui.close();
}

/// All plugin placements for a menu with no built-in commands, such as a role chip.
pub(crate) fn context_menu_entries(ui: &mut egui::Ui, target: &extensions::MenuTarget) {
	let targets = std::slice::from_ref(target);
	context_menu_targets(ui, targets);
	context_menu_bottom(ui, targets);
}

/// Grouped actions: one submenu per plugin, named after it, holding its actions in order.
pub(crate) fn plugin_groups(
	ui: &mut egui::Ui,
	actions: &[MenuAction],
	chosen: &mut dyn FnMut(&mut egui::Ui, &MenuAction),
) {
	let mut plugins: Vec<&str> = Vec::new();
	for action in actions {
		if !plugins.contains(&action.plugin.as_str()) {
			plugins.push(&action.plugin);
		}
	}
	for plugin in plugins {
		let own: Vec<_> = actions
			.iter()
			.filter(|action| action.plugin == plugin)
			.collect();
		ui.menu_button(own[0].plugin_name.clone(), |ui| {
			for action in own {
				if action_button(ui, action).clicked() {
					chosen(ui, action);
				}
			}
		});
	}
}

/// Entries placed in one of `slots`: plain entries in order, with actions that name a
/// submenu gathered under it at the position of its first action. Returns whether any showed.
pub(crate) fn slot_entries(
	ui: &mut egui::Ui,
	actions: &[MenuAction],
	slots: &[Placement],
	chosen: &mut dyn FnMut(&mut egui::Ui, &MenuAction),
) -> bool {
	let placed: Vec<&MenuAction> = actions
		.iter()
		.filter(|action| action.slot.is_some_and(|slot| slots.contains(&slot)))
		.collect();
	let mut menus = Vec::new();
	for action in &placed {
		match action.menu.as_deref() {
			None => {
				if action_button(ui, action).clicked() {
					chosen(ui, action);
				}
			}
			Some(menu) if !menus.contains(&(action.plugin.as_str(), menu)) => {
				menus.push((action.plugin.as_str(), menu));
				let shared = placed.iter().any(|other| {
					other.plugin != action.plugin && other.menu.as_deref() == Some(menu)
				});
				let caption = if shared {
					format!("{menu} · {}", action.plugin_name)
				} else {
					menu.to_owned()
				};
				ui.menu_button(caption, |ui| {
					for inner in placed.iter().filter(|inner| {
						inner.plugin == action.plugin && inner.menu.as_deref() == Some(menu)
					}) {
						if action_button(ui, inner).clicked() {
							chosen(ui, inner);
						}
					}
				});
			}
			Some(_) => {}
		}
	}
	!placed.is_empty()
}

/// The message menu's "Extensions" submenu for plugins that keep their entries grouped,
/// with a separator after it. Returns the action chosen this frame.
pub(crate) fn message_menu_group(ui: &mut egui::Ui, actions: &[MenuAction]) -> Option<MenuAction> {
	let grouped: Vec<MenuAction> = actions
		.iter()
		.filter(|a| a.slot.is_none())
		.cloned()
		.collect();
	if grouped.is_empty() {
		return None;
	}
	let mut chosen = None;
	ui.menu_button(
		crate::i18n::translate("timeline-message-actions-extensions"),
		|ui| {
			plugin_groups(ui, &grouped, &mut |ui, action| {
				chosen = Some(action.clone());
				ui.close();
			});
		},
	);
	ui.separator();
	chosen
}

/// Message menu entries plugins placed in `slot`. Returns the action chosen this frame.
pub(crate) fn message_menu_slot(
	ui: &mut egui::Ui,
	actions: &[MenuAction],
	slot: Placement,
) -> Option<MenuAction> {
	let mut chosen = None;
	slot_entries(ui, actions, &[slot], &mut |ui, action| {
		chosen = Some(action.clone());
		ui.close();
	});
	chosen
}

/// A menu entry for `action`: its icon, when it has one, beside its label.
pub(crate) fn action_button(ui: &mut egui::Ui, action: &MenuAction) -> egui::Response {
	match action
		.icon
		.as_ref()
		.and_then(|svg| icon_texture(ui.ctx(), svg))
	{
		Some(texture) => ui.add(egui::Button::new((
			egui::Atom::paint(egui::Vec2::splat(18.0), move |ui, args| {
				ui.painter()
					.image(texture.id(), args.rect, full_uv(), args.fallback_text_color);
			}),
			action.label.clone(),
		))),
		None => ui.button(&action.label),
	}
}

/// A square icon button for `action` in the message toolbar or composer bar. `on` keeps a
/// toggle's icon in the strong text colour.
pub(crate) fn action_icon_button(
	ui: &mut egui::Ui,
	action: &MenuAction,
	size: f32,
	on: bool,
) -> egui::Response {
	let colors = design::palette(ui);
	let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::click());
	let hot = response.hovered() || response.has_focus();
	if hot {
		ui.painter().rect_filled(rect, 6, colors.hover);
	}
	let color = if !ui.is_enabled() {
		colors.muted.gamma_multiply(0.5)
	} else if on || hot {
		colors.text_strong
	} else {
		colors.muted
	};
	let icon = if on {
		action.icon_on.as_ref().or(action.icon.as_ref())
	} else {
		action.icon.as_ref()
	};
	if let Some(texture) = icon.and_then(|svg| icon_texture(ui.ctx(), svg)) {
		ui.painter()
			.image(texture.id(), rect.shrink(size * 0.2), full_uv(), color);
	} else {
		// An icon that does not render still leaves a visible button: the label's initial.
		let initial: String = action
			.label
			.chars()
			.take(1)
			.flat_map(char::to_uppercase)
			.collect();
		ui.painter().text(
			rect.center(),
			egui::Align2::CENTER_CENTER,
			initial,
			egui::FontId::proportional(size * 0.5),
			color,
		);
	}
	response.widget_info(|| {
		if action.toggle {
			egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, &action.label)
		} else {
			egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &action.label)
		}
	});
	icons::immediate_tooltip(response, &action.label)
}

fn full_uv() -> egui::Rect {
	egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0))
}

type IconCache = Arc<std::sync::Mutex<std::collections::HashMap<u64, Option<egui::TextureHandle>>>>;

/// Plugin IDs kept grouped that preferences can save; matches `AppPreferences::is_valid`.
const MAX_GROUPED_PLUGINS: usize = 64;

/// Rasterized plugin icons kept at once: every icon and on-icon of the plugin limit's actions.
const MAX_ICON_TEXTURES: usize = 256;

/// A plugin's SVG icon as a white glyph texture, rasterized once per distinct SVG; `None`
/// when it does not parse, so the entry falls back to its label alone.
fn icon_texture(ctx: &egui::Context, svg: &Arc<str>) -> Option<egui::TextureHandle> {
	use std::hash::{Hash, Hasher};
	let mut hasher = std::collections::hash_map::DefaultHasher::new();
	svg.hash(&mut hasher);
	let key = hasher.finish();
	let cache = ctx.data_mut(|data| {
		data.get_temp_mut_or_default::<IconCache>(egui::Id::unique("plugin-action-icons"))
			.clone()
	});
	let mut cache = cache
		.lock()
		.unwrap_or_else(std::sync::PoisonError::into_inner);
	// Plugin updates and removals leave old icons behind; start over rather than grow.
	if cache.len() >= MAX_ICON_TEXTURES && !cache.contains_key(&key) {
		cache.clear();
	}
	cache
		.entry(key)
		.or_insert_with(|| {
			rasterize_icon(svg).map(|image| {
				ctx.load_texture(
					format!("plugin-icon-{key:x}"),
					image,
					egui::TextureOptions::LINEAR,
				)
			})
		})
		.clone()
}

/// Renders `svg` into a 48 px square and keeps only its coverage, as a white glyph that the
/// painter tints like Serein's own icons.
fn rasterize_icon(svg: &str) -> Option<egui::ColorImage> {
	use resvg::{tiny_skia, usvg};
	const SIZE: u32 = 48;
	// A plugin's SVG must not make the host read local files or nested images: `<image>`
	// hrefs resolve to nothing, so a path such as `/dev/zero` cannot stall the UI.
	let options = usvg::Options {
		image_href_resolver: usvg::ImageHrefResolver {
			resolve_data: Box::new(|_, _, _| None),
			resolve_string: Box::new(|_, _| None),
		},
		..Default::default()
	};
	let tree = usvg::Tree::from_str(svg, &options).ok()?;
	let size = tree.size();
	let scale = SIZE as f32 / size.width().max(size.height());
	if !scale.is_finite() || scale <= 0.0 {
		return None;
	}
	let mut pixmap = tiny_skia::Pixmap::new(SIZE, SIZE)?;
	let dx = (SIZE as f32 - size.width() * scale) / 2.0;
	let dy = (SIZE as f32 - size.height() * scale) / 2.0;
	resvg::render(
		&tree,
		tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, dx, dy),
		&mut pixmap.as_mut(),
	);
	let rgba: Vec<u8> = pixmap
		.pixels()
		.iter()
		.flat_map(|pixel| [255, 255, 255, pixel.alpha()])
		.collect();
	Some(egui::ColorImage::from_rgba_unmultiplied(
		[SIZE as usize, SIZE as usize],
		&rgba,
	))
}

/// The message a menu action was chosen on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MessageTarget {
	pub channel: Id,
	pub message: Id,
	pub author: Id,
}

/// One enabled plugin action as menus, the message toolbar and the composer show it.
#[derive(Clone)]
pub(crate) struct MenuAction {
	pub plugin: String,
	/// The plugin's name, which titles its group in "Extensions" or "Tools".
	pub plugin_name: String,
	pub action: String,
	pub label: String,
	pub icon: Option<Arc<str>>,
	/// Where the plugin placed it; `None` keeps it grouped under the plugin's name.
	pub slot: Option<Placement>,
	pub menu: Option<String>,
	pub toggle: bool,
	/// A toggle's icon while it is on.
	pub icon_on: Option<Arc<str>>,
	/// A composer bar button shown only while the draft has text.
	pub needs_draft: bool,
	/// Attachment keys the plugin marks as saved, for the per-attachment star overlay.
	pub attachment_marks: Arc<std::collections::BTreeSet<AttachmentMarkKey>>,
	/// Embed-media keys the plugin marks as saved, for the per-embed star overlay.
	pub embed_marks: Arc<std::collections::BTreeSet<EmbedMarkKey>>,
	/// Whether the attachment or embed reference may carry its URL.
	pub include_attachment_urls: bool,
}

impl MenuAction {
	/// Each action sits where the plugin placed it, or by default after the copy entries
	/// (message), at the top (other menus) or as a composer bar button. A plugin the user
	/// keeps grouped shows its actions under its name in "Extensions" or "Tools" instead.
	/// Toolbar and composer bar buttons need an icon; without one they fall back to a menu.
	fn new(entry: &ExtensionEntry, action: &extensions::Action, placed: bool) -> Self {
		let default = match action.surface {
			Surface::Composer => Placement::Bar,
			Surface::Message => Placement::AfterCopy,
			_ => Placement::Top,
		};
		let slot = placed
			.then(|| action.placement.unwrap_or(default))
			.map(|slot| match slot {
				Placement::Toolbar | Placement::Bar if action.icon.is_none() => {
					default_without_icon(action.surface)
				}
				slot => slot,
			});
		Self {
			plugin: entry.manifest.id.clone(),
			plugin_name: entry.manifest.name.clone(),
			action: action.id.clone(),
			label: action.label.clone(),
			icon: action.icon.as_deref().map(Arc::from),
			slot,
			menu: action.menu.clone(),
			toggle: action.toggle,
			icon_on: action.icon_on.as_deref().map(Arc::from),
			needs_draft: action.needs_draft,
			attachment_marks: entry.attachment_marks.clone(),
			embed_marks: entry.embed_marks.clone(),
			include_attachment_urls: entry
				.manifest
				.capabilities
				.contains(&Capability::AttachmentUrls),
		}
	}
}

/// Where an icon-less action that asked for a button goes instead.
fn default_without_icon(surface: Surface) -> Placement {
	if surface == Surface::Composer {
		Placement::Tools
	} else {
		Placement::AfterCopy
	}
}

struct Consent {
	entry: ExtensionEntry,
	grants: Vec<Capability>,
}
/// An open plugin settings dialog. Its pages are the plugin's panel actions: the shown one runs
/// as the dialog opens and its returned panel renders inline, with no button in between.
struct SettingsView {
	id: String,
	page: Option<String>,
	loading: bool,
	failed: bool,
}
struct ResultPanel {
	id: String,
	context: ExtensionContext,
	invocation: Invocation,
	output: Output,
	values: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum MediaPickerTab {
	#[default]
	All,
	Images,
	Videos,
	Audio,
	Files,
}

impl MediaPickerTab {
	fn key(self) -> &'static str {
		match self {
			Self::All => "extensions-ui-media-picker-all",
			Self::Images => "extensions-ui-media-picker-images",
			Self::Videos => "extensions-ui-media-picker-videos",
			Self::Audio => "extensions-ui-media-picker-audio",
			Self::Files => "extensions-ui-media-picker-files",
		}
	}

	fn matches(self, kind: extensions::MediaPickerKind) -> bool {
		matches!(
			(self, kind),
			(Self::All, _)
				| (Self::Images, extensions::MediaPickerKind::Image)
				| (Self::Videos, extensions::MediaPickerKind::Video)
				| (Self::Audio, extensions::MediaPickerKind::Audio)
				| (Self::Files, extensions::MediaPickerKind::File)
		)
	}
}

// Every validated response is at most 200 items and 256 KiB serialized.
// Bound the whole session too, including automatic paging during search.
const MAX_PICKER_PAGES: usize = 40;

struct MediaPickerState {
	plugin: String,
	picker: extensions::MediaPicker,
	anchor: egui::Rect,
	tab: MediaPickerTab,
	search: String,
	/// A follow-up page was requested; its response merges into this picker
	/// instead of reopening it.
	loading_more: Option<u64>,
	pages: usize,
	/// The last clicked item could not be inserted (editing, or send
	/// permission lost); the picker stays open and shows the notice.
	unavailable: bool,
	/// Session and conversation the picker was opened from. A primary click inserts
	/// into that conversation's draft, so a picker whose origin no longer matches
	/// the selected channel (or session) closes instead of inserting elsewhere.
	generation: u64,
	channel: Option<Id>,
}

enum MediaChoice {
	Insert(String),
	Action(String, String),
}

fn media_tile(
	ui: &mut egui::Ui,
	item: &extensions::MediaPickerItem,
	side: f32,
	avatars: &mut crate::avatars::Avatars,
	demo: bool,
) -> egui::Response {
	let colors = design::palette(ui);
	ui.push_id(&item.id, |ui| {
		ui.allocate_ui_with_layout(
			egui::vec2(side, 0.0),
			egui::Layout::top_down(egui::Align::Center),
			|ui| {
				ui.set_width(side);
				let (rect, pick) =
					ui.allocate_exact_size(egui::Vec2::splat(side), egui::Sense::click());
				ui.painter().rect_filled(
					rect,
					6,
					if pick.hovered() || pick.has_focus() {
						colors.hover
					} else {
						colors.base
					},
				);
				if let Some(url) = item
					.preview
					.as_deref()
					.filter(|url| model::valid_discord_attachment_url(url))
				{
					let media = model::EmbedMedia {
						url: Some(url.into()),
						..Default::default()
					};
					let mut preview =
						ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(2.0)).layout(
							egui::Layout::centered_and_justified(egui::Direction::TopDown),
						));
					avatars.show_media(
						&mut preview,
						&media,
						rect.shrink(2.0).size(),
						demo,
						crate::avatars::Surface::Inline,
					);
				} else {
					icons::paint(
						ui.painter(),
						match item.kind {
							extensions::MediaPickerKind::Image => icons::Icon::FileImage,
							extensions::MediaPickerKind::Video => icons::Icon::FileVideo,
							extensions::MediaPickerKind::Audio => icons::Icon::FileAudio,
							extensions::MediaPickerKind::File => icons::Icon::File,
						},
						rect.shrink(side * 0.27),
						colors.muted,
					);
				}
				pick.widget_info(|| {
					egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &item.label)
				});
				let pick = pick
					.on_hover_cursor(egui::CursorIcon::PointingHand)
					.on_hover_text(&item.value);
				ui.add(egui::Label::new(egui::RichText::new(&item.label).small()).truncate())
					.on_hover_text(format!("{}\n{}", item.label, item.subtitle));
				pick
			},
		)
		.inner
	})
	.inner
}

fn media_grid(
	ui: &mut egui::Ui,
	items: &[&extensions::MediaPickerItem],
	picker: &extensions::MediaPicker,
	avatars: &mut crate::avatars::Avatars,
	demo: bool,
) -> (Option<MediaChoice>, bool) {
	let mut return_value = None;
	let columns = ((ui.available_width() / 96.0) as usize).clamp(1, 4);
	let side =
		((ui.available_width() - 12.0) / columns as f32 - ui.spacing().item_spacing.x).min(88.0);
	let row_height =
		side + ui.spacing().item_spacing.y + ui.text_style_height(&egui::TextStyle::Small);
	let rows = items.len().div_ceil(columns);
	let remaining = ui.available_height() - if picker.truncated { 28.0 } else { 0.0 };
	let mut rendered_end = 0usize;
	egui::ScrollArea::vertical()
		.max_height(remaining.max(48.0))
		.show_rows(ui, row_height, rows, |ui, range| {
			rendered_end = range.end;
			for row in range {
				ui.horizontal_top(|ui| {
					for column in 0..columns {
						let Some(item) = items.get(row * columns + column) else {
							continue;
						};
						let pick = media_tile(ui, item, side, avatars, demo);
						if pick.clicked() {
							return_value = Some(MediaChoice::Insert(item.value.clone()));
						}
						pick.context_menu(|ui| {
							for (key, action) in [
								("extensions-ui-media-picker-send", Some(&picker.send_action)),
								("extensions-ui-media-picker-copy", Some(&picker.copy_action)),
								(
									"extensions-ui-media-picker-open",
									picker.open_action.as_ref(),
								),
								(
									"extensions-ui-media-picker-remove",
									picker.remove_action.as_ref(),
								),
							] {
								if let Some(action) = action
									&& ui.button(crate::i18n::translate(key)).clicked()
								{
									return_value =
										Some(MediaChoice::Action(action.clone(), item.id.clone()));
									ui.close();
								}
							}
						});
					}
				});
			}
		});
	// The last rows were rendered (within a small prefetch margin), so the
	// caller can fetch the next page before the user hits the bottom.
	let near_end = rows > 0 && rendered_end + 2 >= rows;
	(return_value, near_end)
}

fn result_invocation(result: &ResultPanel, action: String) -> Invocation {
	let mut invocation = result.invocation.clone();
	invocation.action = action;
	invocation.composer = None;
	invocation.selected_message = None;
	invocation.selected_message_ref = None;
	invocation.menu_target = None;
	// A follow-up button in the result window is its own click, never the row's double.
	invocation.double_clicked = false;
	invocation.values = result.values.clone();
	invocation
}

/// Card chrome under the 16:9 preview: badges, title, blurb and the action row.
const CARD_BODY: f32 = 196.0;
/// Height of a plugin card: padding, icon row, tags and two description lines.
const PLUGIN_CARD: f32 = 154.0;
const CARD_RADIUS: u8 = 12;
const FOOTER_HEIGHT: f32 = 34.0;

// Twenty-four 640x360 RGBA thumbnails: at most 22,118,400 bytes of image pixels. A three
// column gallery shows nine cards at once, so the bound covers a couple of scrolled pages.
const MAX_PREVIEWS: usize = 24;
/// Background changes waiting for the next frame; more are dropped until the queue drains.
pub(crate) const MAX_BACKGROUND_EFFECTS: usize = 16;
/// Notices waiting for the toast stack, which itself shows only a few.
const MAX_NOTICES: usize = 8;
struct PreviewImage {
	image: Option<egui::ColorImage>,
	texture: Option<egui::TextureHandle>,
	used: u64,
	loading: bool,
}
#[derive(Default)]
pub struct ExtensionUi {
	pub active_theme: Option<String>,
	pub entries: Vec<ExtensionEntry>,
	/// The plugin whose settings dialog is open.
	settings_view: Option<SettingsView>,
	/// A settings dialog asked for by a card or the details dialog, opened next frame.
	pending_settings: Option<String>,
	/// Outcomes waiting to be shown as toasts, oldest first; see [`Self::notify`].
	notices: std::collections::VecDeque<(design::Level, String)>,
	pub busy: bool,
	pub catalog_refreshing: bool,
	pub requests: Vec<ExtensionRequest>,
	consent: Option<Consent>,
	result: Option<ResultPanel>,
	details: Option<String>,
	error: Option<String>,
	composer_status: BTreeMap<String, String>,
	/// The draft context every entry in `composer_status` was produced for.
	composer_status_context: Option<ExtensionContext>,
	message_actions: Arc<Vec<MenuAction>>,
	/// Enabled plugins' per-attachment star actions.
	attachment_actions: Arc<Vec<MenuAction>>,
	/// The open native composer picker, if any.
	media_picker: Option<MediaPickerState>,
	/// The composer button that opened the pending media picker.
	media_picker_anchor: Option<egui::Rect>,
	media_page_sequence: u64,
	alternatives: Arc<BTreeMap<Id, AlternativeView>>,
	alternative_order: std::collections::VecDeque<Id>,
	observe_shown_messages: bool,
	/// User, channel, server and role menu entries, published to menus each frame.
	context_actions: Arc<Vec<(Surface, MenuAction)>>,
	/// Composer actions: grouped in "Tools", in it directly, or as composer bar buttons.
	composer_actions: Arc<Vec<MenuAction>>,
	/// Composer toggle buttons that are on, by plugin and action.
	toggles: std::collections::BTreeSet<(String, String)>,
	/// Plugins the user keeps grouped: their entries stay under the plugin's name.
	grouped: std::collections::BTreeSet<String>,
	/// Composer bar plugin buttons sit on the left, next to the attach button, instead of the
	/// right, next to GIF and emoji.
	pub bar_left: bool,
	themes: bool,
	query: String,
	previews: BTreeMap<String, PreviewImage>,
	preview_clock: u64,
	enlarged: Option<String>,
	theme_editor: Option<crate::theme_editor::ThemeEditor>,
	theme_editor_visible: bool,
	gallery_preview: Option<String>,
	/// Granted notification and mute changes waiting for the next frame, applied without an
	/// Apply button.
	background: Vec<crate::extension_app::ConfirmedEffect>,
}
impl ExtensionUi {
	pub fn editing_theme(&self) -> bool {
		self.theme_editor.is_some()
	}
	pub(crate) fn theme_editor_tab_key(&self) -> u8 {
		self.theme_editor
			.as_ref()
			.map_or(0, |editor| editor.tab_key() + 1)
	}
	pub fn theme_editor_dirty(&self) -> bool {
		self.theme_editor
			.as_ref()
			.is_some_and(|editor| editor.dirty)
	}
	pub fn receive_theme_edit(
		&mut self,
		package: Box<extensions::Package>,
		image: Option<Arc<egui::ColorImage>>,
		cover: Option<Arc<egui::ColorImage>>,
		local_theme: bool,
		preview: bool,
	) {
		if self.theme_editor.is_none()
			&& package.manifest.kind == ExtensionKind::Theme
			&& package.theme.is_some()
		{
			self.gallery_preview = preview.then(|| package.manifest.name.clone());
			self.theme_editor = Some(if local_theme {
				crate::theme_editor::ThemeEditor::edit(package, image, cover)
			} else {
				crate::theme_editor::ThemeEditor::duplicate(package, image, cover)
			});
		}
	}
	#[cfg(feature = "demo")]
	pub fn preview_theme_editor_tab(&mut self, label: &str) {
		if let Some(editor) = &mut self.theme_editor {
			editor.preview_tab(label);
		}
	}
	/// Fixture-only entry point: opens the theme maker on `label` with a fresh draft.
	#[cfg(feature = "demo")]
	pub fn preview_theme_maker(&mut self, label: &str) {
		self.themes = true;
		self.theme_editor = Some(crate::theme_editor::ThemeEditor::new());
		self.preview_theme_editor_tab(label);
	}
	pub fn receive_theme_image(&mut self, bytes: Vec<u8>, image: Arc<egui::ColorImage>) {
		if bytes.len() > extensions::MAX_BACKGROUND_BYTES
			|| image.resolution().contains(&0)
			|| image.resolution().into_iter().any(|side| side > 4096)
			|| image.pixels().len() > 4_000_000
			|| image.pixels().len() != image.resolution()[0] * image.resolution()[1]
		{
			return;
		}
		if let Some(editor) = &mut self.theme_editor {
			editor.receive_image(bytes, image);
			if editor.preview {
				self.requests
					.retain(|request| !matches!(request, ExtensionRequest::PreviewTheme { .. }));
				let request = editor.preview_request();
				if self.requests.len() < 4
					&& request_bytes(&request)
						.saturating_add(self.requests.iter().map(request_bytes).sum::<usize>())
						<= 2 * extensions::MAX_PACKAGE_BYTES
				{
					self.requests.push(request);
				}
			}
		}
	}
	pub fn receive_theme_cover(&mut self, bytes: Vec<u8>, image: Arc<egui::ColorImage>) {
		if bytes.len() > extensions::MAX_BACKGROUND_BYTES
			|| image.resolution().contains(&0)
			|| image.resolution()[0] > 640
			|| image.resolution()[1] > 360
			|| image.pixels().len() != image.resolution()[0] * image.resolution()[1]
		{
			return;
		}
		if let Some(editor) = &mut self.theme_editor {
			editor.receive_cover(bytes, image);
		}
	}
	pub fn theme_saved(&mut self, id: &str) {
		if let Some(editor) = &mut self.theme_editor
			&& editor.package.manifest.id == id
		{
			editor.dirty = false;
			editor.preview = false;
		}
	}
	pub fn stop_theme_preview(&mut self, ctx: &egui::Context) {
		if let Some(editor) = &mut self.theme_editor
			&& editor.preview
		{
			editor.preview = false;
			self.queue(
				ctx,
				ExtensionRequest::PreviewTheme {
					theme: None,
					image: None,
				},
			);
		}
		if self.gallery_preview.take().is_some() {
			self.theme_editor = None;
		}
	}
	pub(crate) fn begin_gallery_preview(&mut self, ctx: &egui::Context) -> bool {
		if self.gallery_preview.is_none() || self.previewing_theme() {
			return false;
		}
		let Some(editor) = &mut self.theme_editor else {
			return false;
		};
		editor.preview = true;
		let request = editor.preview_request();
		self.queue(ctx, request);
		true
	}
	pub(crate) fn begin_theme_editor_frame(&mut self) {
		self.theme_editor_visible = false;
	}
	pub(crate) fn previewing_theme(&self) -> bool {
		self.theme_editor
			.as_ref()
			.is_some_and(|editor| editor.preview)
	}
	pub(crate) fn theme_preview_bar(&mut self, ui: &mut egui::Ui, inset: f32) -> bool {
		if !self.previewing_theme() {
			return false;
		}
		let colors = design::palette(ui);
		let surface = design::section_surface(
			ui,
			design::window_palette(ui).base,
			design::ImageSection::TopBar,
		);
		let gallery = self.gallery_preview.clone();
		let mut back = false;
		let mut customize = false;
		egui::Panel::top("theme-preview-return")
			.exact_size(52.0)
			.show_separator_line(false)
			.frame(egui::Frame::new().fill(surface).inner_margin(egui::Margin {
				left: (inset + 16.0).min(120.0) as i8,
				right: 16,
				top: 0,
				bottom: 0,
			}))
			.show(ui, |ui| {
				let rect = ui.max_rect();
				if inset > 0.0 {
					// The bar sits beside the traffic lights, so it doubles as a drag region.
					design::window_drag(ui, rect);
				}
				ui.painter().hline(
					rect.x_range().expand(inset + 16.0),
					rect.bottom() - 0.5,
					egui::Stroke::new(1.0, colors.border),
				);
				ui.horizontal_centered(|ui| {
					ui.spacing_mut().item_spacing.x = 12.0;
					let (icon, _) =
						ui.allocate_exact_size(egui::Vec2::splat(30.0), egui::Sense::hover());
					ui.painter().circle_filled(
						icon.center(),
						15.0,
						design::mix(colors.raised, colors.accent, 0.22),
					);
					icons::paint(
						ui.painter(),
						icons::Icon::Sparkle,
						egui::Rect::from_center_size(icon.center(), egui::Vec2::splat(16.0)),
						colors.accent,
					);
					// Two buttons plus their gap; the title truncates before they wrap.
					let title_width = (ui.available_width() - 262.0).max(80.0);
					ui.allocate_ui_with_layout(
						egui::vec2(title_width, rect.height()),
						egui::Layout::top_down(egui::Align::Min),
						|ui| {
							ui.add_space(8.0);
							ui.spacing_mut().item_spacing.y = 1.0;
							ui.label(design::eyebrow(
								ui,
								crate::i18n::translate_if_key(if gallery.is_some() {
									"extensions-ui-theme-preview-bar-previewing-theme"
								} else {
									"extensions-ui-theme-preview-bar-theme-preview"
								}),
								colors.muted,
							));
							ui.add(
								egui::Label::new(
									design::semibold(
										ui,
										gallery.clone().unwrap_or_else(|| {
											crate::i18n::translate(
												"extensions-ui-theme-preview-bar-changes-are-not-saved-yet",
											)
										}),
										14.0,
									)
									.color(colors.text_strong),
								)
								.truncate(),
							);
						},
					);
					ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
						ui.spacing_mut().item_spacing.x = 8.0;
						back = design::button(
							ui,
							&crate::i18n::translate_if_key(if gallery.is_some() {
								"extensions-ui-theme-preview-bar-back-to-themes"
							} else {
								"extensions-ui-theme-preview-bar-back-to-theme-editor"
							}),
							design::ButtonKind::Primary,
						)
						.clicked();
						if gallery.is_some() {
							customize = design::button(
								ui,
								&crate::i18n::translate(
									"extensions-ui-theme-preview-bar-customize",
								),
								design::ButtonKind::Outline,
							)
							.clicked();
						}
					});
				});
			});
		if customize {
			self.gallery_preview = None;
		}
		if back || customize {
			self.stop_theme_preview(ui.ctx());
		}
		back || customize
	}
	fn edit_theme(&mut self, ui: &mut egui::Ui) {
		let Some(mut editor) = self.theme_editor.take() else {
			return;
		};
		let mut requests = Vec::new();
		let close = editor.show(ui, self.busy, &mut requests);
		for request in requests {
			self.queue(ui.ctx(), request);
		}
		if close {
			if editor.preview {
				self.queue(
					ui.ctx(),
					ExtensionRequest::PreviewTheme {
						theme: None,
						image: None,
					},
				);
			}
		} else {
			self.theme_editor = Some(editor);
		}
	}
	pub(crate) fn theme_editor_toolbar(&mut self, ui: &mut egui::Ui) {
		let Some(mut editor) = self.theme_editor.take() else {
			return;
		};
		let mut requests = Vec::new();
		let close = ui
			.scope(|ui| {
				ui.set_max_width(ui.available_width().min(720.0));
				editor.toolbar(ui, self.busy, &mut requests)
			})
			.inner;
		for request in requests {
			self.queue(ui.ctx(), request);
		}
		if !close {
			self.theme_editor = Some(editor);
		}
	}
	/// Replaces the gallery entries, dropping consent and previews they invalidated, and rebuilds
	/// the plugin actions offered in message and context menus.
	pub fn set_entries(&mut self, entries: Vec<ExtensionEntry>) {
		if self.consent.as_ref().is_some_and(|consent| {
			consent.entry.reviewed
				&& !entries.iter().any(|entry| {
					entry.reviewed
						&& !entry.cleanup_pending
						&& entry.sha256 == consent.entry.sha256
						&& entry.download_bytes == consent.entry.download_bytes
						&& entry.update_manifest.as_ref().unwrap_or(&entry.manifest)
							== &consent.entry.manifest
				})
		}) {
			self.consent = None;
		}
		if self.details.as_ref().is_some_and(|id| {
			!entries.iter().any(|entry| {
				&entry.manifest.id == id && entry.manifest.kind == ExtensionKind::Plugin
			})
		}) {
			self.details = None;
		}
		self.previews.retain(|id, _| {
			let old = self.entries.iter().find(|entry| &entry.manifest.id == id);
			let new = entries.iter().find(|entry| &entry.manifest.id == id);
			matches!((old, new), (Some(old), Some(new))
				if old.preview == new.preview
					&& old.cover_image.as_ref().map(Arc::as_ptr)
						== new.cover_image.as_ref().map(Arc::as_ptr))
		});
		self.entries = entries;
		self.composer_status.retain(|id, _| {
			self.entries
				.iter()
				.any(|entry| entry.enabled && entry.manifest.id == *id)
		});
		if self.media_picker.as_ref().is_some_and(|picker| {
			!self
				.entries
				.iter()
				.any(|entry| entry.enabled && entry.manifest.id == picker.plugin)
		}) {
			self.media_picker = None;
		}
		self.observe_shown_messages = self.entries.iter().any(|entry| {
			entry.enabled
				&& entry
					.manifest
					.capabilities
					.contains(&Capability::MessageAlternatives)
				&& entry
					.manifest
					.actions
					.iter()
					.any(|action| action.surface == Surface::MessageEvent)
		});
		if self.alternatives.values().any(|view| {
			!self
				.entries
				.iter()
				.any(|entry| entry.enabled && entry.manifest.id == view.plugin.as_ref())
		}) {
			Arc::make_mut(&mut self.alternatives).retain(|_, view| {
				self.entries
					.iter()
					.any(|entry| entry.enabled && entry.manifest.id == view.plugin.as_ref())
			});
			self.alternative_order
				.retain(|id| self.alternatives.contains_key(id));
		}
		self.rebuild_actions();
	}
	/// Plugins the user keeps grouped under their name, by ID. Every other plugin's entries
	/// sit where it placed them.
	pub fn grouped(&self) -> &std::collections::BTreeSet<String> {
		&self.grouped
	}
	/// Restores or changes which plugins keep their entries grouped under their name.
	pub fn set_grouped(&mut self, grouped: std::collections::BTreeSet<String>) {
		if self.grouped != grouped {
			self.grouped = grouped;
			self.rebuild_actions();
		}
	}
	/// Keeps `id` grouped. Preferences save at most [`MAX_GROUPED_PLUGINS`] IDs and reject a
	/// longer list as a whole, which would stop every other setting from saving, so at the
	/// limit IDs of plugins not currently listed are forgotten first.
	fn keep_grouped(&mut self, id: String) {
		if self.grouped.len() >= MAX_GROUPED_PLUGINS {
			let entries = &self.entries;
			self.grouped
				.retain(|kept| entries.iter().any(|entry| entry.manifest.id == *kept));
		}
		if self.grouped.len() < MAX_GROUPED_PLUGINS {
			self.grouped.insert(id);
		}
	}
	/// Starting a new plugin runtime resets its buttons rather than replaying user actions.
	pub fn reset_composer_toggles(&mut self) {
		self.toggles.clear();
	}
	/// Undoes the switch a composer toggle made when its invocation was queued, for a request
	/// the desktop dropped before the plugin received it, so the next click repeats the state.
	pub fn revert_composer_toggle(&mut self, id: &str, invocation: &Invocation) {
		let key = (id.to_owned(), invocation.action.clone());
		match invocation.values.get("on").map(String::as_str) {
			Some("true") => {
				self.toggles.remove(&key);
			}
			Some("false")
				if self.composer_actions.iter().any(|action| {
					action.toggle && action.plugin == key.0 && action.action == key.1
				}) =>
			{
				self.toggles.insert(key);
			}
			_ => {}
		}
	}
	/// Recomputes the menu, toolbar and composer entries of enabled plugins.
	fn rebuild_actions(&mut self) {
		let grouped = &self.grouped;
		let actions = |pick: &dyn Fn(Surface) -> bool| -> Vec<(Surface, MenuAction)> {
			self.entries
				.iter()
				.filter(|entry| entry.enabled)
				.flat_map(|entry| {
					let loose = !grouped.contains(&entry.manifest.id);
					entry
						.manifest
						.actions
						.iter()
						.filter(|action| pick(action.surface))
						.map(move |action| (action.surface, MenuAction::new(entry, action, loose)))
				})
				.collect()
		};
		let message = actions(&|surface| surface == Surface::Message);
		let attachments = actions(&|surface| surface == Surface::Attachment);
		let context = actions(&|surface| surface.is_context_menu());
		let composer = actions(&|surface| surface == Surface::Composer);
		self.message_actions = Arc::new(message.into_iter().map(|(_, a)| a).collect());
		self.attachment_actions = Arc::new(attachments.into_iter().map(|(_, a)| a).collect());
		self.context_actions = Arc::new(context);
		self.composer_actions = Arc::new(composer.into_iter().map(|(_, a)| a).collect());
	}

	/// Publish this frame's context-menu entries and dispatch one chosen last frame, unless
	/// the account or connection it was chosen in has changed since.
	pub(crate) fn context_menus(&mut self, ctx: &egui::Context, state: &State) {
		let chosen = ctx.data_mut(|data| {
			let chosen = data
				.get_temp::<Option<MenuChoice>>(egui::Id::unique(CONTEXT_CHOICE))
				.flatten();
			data.remove::<Option<MenuChoice>>(egui::Id::unique(CONTEXT_CHOICE));
			data.insert_temp(
				egui::Id::unique(CONTEXT_ACTIONS),
				self.context_actions.clone(),
			);
			data.insert_temp(
				egui::Id::unique(CONTEXT_SESSION),
				ExtensionContext::panel(state),
			);
			chosen
		});
		if let Some((action, target, context)) = chosen {
			if !context.is_current(state) {
				self.notify(
					design::Level::Warning,
					"Menu action discarded because the account changed.",
				);
				return;
			}
			self.queue(
				ctx,
				ExtensionRequest::Invoke {
					id: action.plugin,
					invocation: Invocation {
						action: action.action,
						menu_target: Some(Box::new(target)),
						..Default::default()
					},
					context,
				},
			);
		}
	}
	/// Select the catalog tab in an offline native fixture.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_themes(&mut self, themes: bool) {
		self.themes = themes;
	}
	pub(crate) fn select_themes(&mut self, themes: bool) {
		if self.themes != themes {
			self.themes = themes;
			self.query.clear();
			self.enlarged = None;
			self.details = None;
			self.settings_view = None;
		}
	}
	pub fn receive_preview(&mut self, id: String, image: Option<egui::ColorImage>) {
		if !self.entries.iter().any(|entry| entry.manifest.id == id) {
			return;
		}
		if let Some(preview) = self.previews.get_mut(&id) {
			preview.loading = false;
			preview.image = image.filter(|image| {
				image.resolution()[0] > 0
					&& image.resolution()[1] > 0
					&& image.resolution()[0] <= 640
					&& image.resolution()[1] <= 360
					&& image.pixels().len() == image.resolution()[0] * image.resolution()[1]
			});
		}
	}
	pub fn retry_preview(&mut self, id: &str) {
		self.previews.remove(id);
	}
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_fixture_image(&mut self, id: String, image: egui::ColorImage) {
		if self.reserve_preview(&id) {
			self.receive_preview(id, Some(image));
		}
	}
	fn reserve_preview(&mut self, id: &str) -> bool {
		if self.previews.contains_key(id) {
			return true;
		}
		if self.previews.len() >= MAX_PREVIEWS {
			let oldest = self
				.previews
				.iter()
				.filter(|(_, image)| image.used.saturating_add(1) < self.preview_clock)
				.min_by_key(|(_, image)| image.used)
				.map(|(id, _)| id.clone());
			let Some(oldest) = oldest else {
				return false;
			};
			self.previews.remove(&oldest);
		}
		self.previews.insert(
			id.into(),
			PreviewImage {
				image: None,
				texture: None,
				used: self.preview_clock,
				loading: true,
			},
		);
		true
	}
	fn open_preview(&mut self, ctx: &egui::Context, entry: &ExtensionEntry) {
		if entry.manifest.kind == ExtensionKind::Theme && entry.theme_preview.is_some() {
			if !self.busy && !entry.cleanup_pending && self.theme_editor.is_none() {
				self.queue(
					ctx,
					ExtensionRequest::EditTheme {
						id: entry.manifest.id.clone(),
						preview: true,
					},
				);
			}
		} else {
			self.enlarged = Some(entry.manifest.id.clone());
		}
	}
	fn preview_image(
		&mut self,
		ui: &mut egui::Ui,
		entry: &ExtensionEntry,
		radius: egui::CornerRadius,
	) {
		let colors = design::palette(ui);
		let size = egui::vec2(ui.available_width(), ui.available_width() * 9.0 / 16.0);
		let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
		if !ui.is_rect_visible(rect) {
			return;
		}
		// A theme without artwork draws its own palette; the click previews it live.
		if entry.cover_image.is_none() && entry.theme_preview.is_some() {
			draw_native_preview(ui, rect, entry, radius);
			let response = ui.interact(
				rect,
				ui.scope_id().with("enlarge-preview"),
				egui::Sense::click(),
			);
			response.widget_info(|| {
				egui::WidgetInfo::labeled(
					egui::Role::Button,
					true,
					format!(
						"{} {}",
						crate::i18n::translate("extensions-ui-preview-image-preview"),
						entry.manifest.name
					),
				)
			});
			if response
				.on_hover_text(format!(
					"{} {}",
					crate::i18n::translate("extensions-ui-preview-image-preview"),
					entry.manifest.name
				))
				.clicked()
			{
				self.open_preview(ui.ctx(), entry);
			}
			return;
		}
		let id = &entry.manifest.id;
		if let Some(cover) = &entry.cover_image
			&& !self.previews.contains_key(id)
			&& self.reserve_preview(id)
		{
			self.receive_preview(id.clone(), Some((**cover).clone()));
		}
		if entry.cover_image.is_none()
			&& entry.preview.is_some()
			&& !self.previews.contains_key(id)
			&& !self.busy
			&& self.requests.len() < 4
			&& self
				.previews
				.values()
				.filter(|preview| preview.loading)
				.count()
				< 4
			&& self.reserve_preview(id)
		{
			self.queue(ui.ctx(), ExtensionRequest::Preview { id: id.clone() });
		}
		if let Some(preview) = self.previews.get_mut(id) {
			preview.used = self.preview_clock;
			if let Some(image) = preview.image.take() {
				preview.texture = Some(ui.ctx().load_texture(
					format!("extension-preview-{id}"),
					image,
					egui::TextureOptions::LINEAR,
				));
			}
			if let Some(texture) = &preview.texture {
				ui.painter().rect_filled(rect, radius, colors.base);
				if entry.cover_image.is_some() {
					let source = texture.resolution_vec2();
					let source_ratio = source.x / source.y;
					let target_ratio = rect.width() / rect.height();
					let uv = if source_ratio > target_ratio {
						let inset = (1.0 - target_ratio / source_ratio) / 2.0;
						egui::Rect::from_min_max(
							egui::pos2(inset, 0.0),
							egui::pos2(1.0 - inset, 1.0),
						)
					} else {
						let inset = (1.0 - source_ratio / target_ratio) / 2.0;
						egui::Rect::from_min_max(
							egui::pos2(0.0, inset),
							egui::pos2(1.0, 1.0 - inset),
						)
					};
					egui::Image::new(texture)
						.uv(uv)
						.corner_radius(radius)
						.paint_at(ui, rect);
				} else {
					let fit = texture.resolution_vec2()
						* (rect.width() / texture.resolution_vec2().x)
							.min(rect.height() / texture.resolution_vec2().y);
					egui::Image::new(texture)
						.corner_radius(radius)
						.paint_at(ui, egui::Rect::from_center_size(rect.center(), fit));
				}
				let response = ui.interact(
					rect,
					ui.scope_id().with("enlarge-preview"),
					egui::Sense::click(),
				);
				response.widget_info(|| {
					egui::WidgetInfo::labeled(
						egui::Role::Button,
						true,
						format!(
							"{} {}",
							crate::i18n::translate("extensions-ui-preview-image-preview"),
							entry.manifest.name
						),
					)
				});
				if response
					.on_hover_text(crate::i18n::translate(
						"extensions-ui-preview-image-view-preview",
					))
					.clicked()
				{
					self.open_preview(ui.ctx(), entry);
				}
				return;
			}
		}
		if self.previews.get(id).is_some_and(|preview| preview.loading) {
			// The artwork is on its way; a flat placeholder holds its area.
			ui.painter()
				.rect_filled(rect, radius, crate::skeleton::fill(ui));
			return;
		}
		ui.painter().rect_filled(rect, radius, colors.sidebar);
		let inset = rect.shrink(18.0);
		let icon = egui::Rect::from_center_size(
			inset.center() - egui::vec2(0.0, 14.0),
			egui::vec2(42.0, 32.0),
		);
		ui.painter().rect_stroke(
			icon,
			5,
			egui::Stroke::new(1.5, colors.muted),
			egui::StrokeKind::Inside,
		);
		ui.painter().circle_filled(icon.center(), 4.0, colors.muted);
		ui.painter().text(
			inset.center() + egui::vec2(0.0, 23.0),
			egui::Align2::CENTER_CENTER,
			if entry.preview.is_some() && !self.previews.contains_key(id) {
				"Preview not loaded"
			} else {
				"Preview unavailable"
			},
			egui::FontId::proportional(12.0),
			colors.muted,
		);
	}
	/// An enlarged catalog image opens in the same full-window viewer as chat images.
	fn preview_modal(&mut self, ctx: &egui::Context) {
		let Some(id) = self.enlarged.clone() else {
			return;
		};
		let entry = self.entries.iter().find(|entry| entry.manifest.id == id);
		let texture = self.previews.get(&id).and_then(|p| p.texture.as_ref());
		let open = match (entry, texture) {
			(Some(entry), Some(texture)) => crate::attachments::texture_viewer(
				ctx,
				texture,
				&entry.manifest.name,
				&format!(
					"{} {}",
					crate::i18n::translate("extensions-ui-card-body-by"),
					entry.manifest.author
				),
			),
			_ => false,
		};
		if !open {
			self.enlarged = None;
		}
	}
	pub fn open_details(&mut self, id: &str) {
		if self
			.entries
			.iter()
			.any(|entry| entry.manifest.id == id && entry.manifest.kind == ExtensionKind::Plugin)
		{
			self.enlarged = None;
			self.details = Some(id.into());
		}
	}
	/// Opens `id`'s settings and loads its first page.
	pub(crate) fn open_settings(&mut self, ctx: &egui::Context, state: &State, id: &str) {
		let Some(entry) = self.entries.iter().find(|entry| {
			entry.manifest.id == id
				&& entry.manifest.kind == ExtensionKind::Plugin
				&& entry.enabled
				&& !entry.cleanup_pending
		}) else {
			return;
		};
		let page = entry
			.manifest
			.actions
			.iter()
			.find(|action| action.surface == Surface::Panel)
			.map(|action| action.id.clone());
		self.details = None;
		self.enlarged = None;
		self.result = None;
		self.settings_view = Some(SettingsView {
			id: id.into(),
			page: None,
			loading: false,
			failed: false,
		});
		if let Some(page) = page {
			self.load_settings_page(ctx, state, page);
		}
	}
	/// Shows `page` in the open settings dialog, running its panel action for fresh contents.
	fn load_settings_page(&mut self, ctx: &egui::Context, state: &State, page: String) {
		let Some(id) = self.settings_view.as_ref().map(|view| view.id.clone()) else {
			return;
		};
		self.result = None;
		let queued = self.requests.len();
		self.invoke_panel(ctx, state, id, page.clone());
		let started = self.requests.len() > queued;
		if let Some(view) = self.settings_view.as_mut() {
			view.page = Some(page);
			view.loading = started;
			view.failed = !started;
		}
	}
	pub fn offer_import(&mut self, entry: ExtensionEntry) {
		self.enlarged = None;
		self.details = None;
		self.consent = Some(Consent {
			entry,
			grants: vec![],
		});
	}
	/// Whether a plugin settings dialog is open, so its results stay over app Settings.
	pub(crate) fn settings_open(&self) -> bool {
		self.settings_view.is_some()
	}
	pub(crate) fn has_result(&self) -> bool {
		self.result.is_some() || self.error.is_some()
	}
	/// Queues an outcome for the app's toasts. Bounded: the oldest notice gives way.
	pub fn notify(&mut self, level: design::Level, text: impl Into<String>) {
		let text: String = text.into().chars().take(512).collect();
		if text.is_empty() {
			return;
		}
		if self.notices.len() >= MAX_NOTICES {
			self.notices.pop_front();
		}
		self.notices.push_back((level, text));
	}
	/// Notices since the last call, oldest first, for the app's toast stack.
	pub(crate) fn take_notices(&mut self) -> std::collections::VecDeque<(design::Level, String)> {
		std::mem::take(&mut self.notices)
	}
	pub fn report_error(&mut self, message: String) {
		let message: String = message.chars().take(512).collect();
		if let Some(view) = self.settings_view.as_mut().filter(|view| view.loading) {
			view.loading = false;
			view.failed = true;
		}
		// The error dialog states it where one can show; the theme editor keeps working
		// under a toast instead.
		if self.theme_editor_visible && self.theme_editor.is_some() {
			self.error = None;
			self.notify(design::Level::Error, message);
		} else {
			self.error = Some(message);
		}
	}
	pub fn reset_runtime(&mut self) {
		self.media_picker = None;
		self.media_picker_anchor = None;
		self.catalog_refreshing = false;
		self.theme_editor = None;
		self.gallery_preview = None;
		self.error = None;
		self.result = None;
		self.details = None;
		self.settings_view = None;
		self.pending_settings = None;
		self.consent = None;
		self.requests.clear();
		self.previews.clear();
		self.enlarged = None;
		self.alternatives = Arc::default();
		self.alternative_order.clear();
		self.reset_composer_toggles();
		self.clear_composer_status();
	}
	/// Forgets a removed plugin's open result, pending invocations and queued background changes.
	pub fn remove_runtime(&mut self, id: &str) {
		if self
			.alternatives
			.values()
			.any(|view| view.plugin.as_ref() == id)
		{
			Arc::make_mut(&mut self.alternatives).retain(|_, view| view.plugin.as_ref() != id);
			self.alternative_order
				.retain(|id| self.alternatives.contains_key(id));
		}
		self.toggles.retain(|(plugin, _)| plugin != id);
		self.composer_status.remove(id);
		if self.result.as_ref().is_some_and(|result| result.id == id) {
			self.result = None;
		}
		if self.details.as_deref() == Some(id) {
			self.details = None;
		}
		self.requests.retain(
			|request| !matches!(request, ExtensionRequest::Invoke { id: plugin, .. } if plugin == id),
		);
		self.background.retain(|effect| effect.plugin != id);
	}
	/// Queues a plugin's validated background effects, at most `MAX_BACKGROUND_EFFECTS` waiting at
	/// once; the next frame applies them through the same checks as an approved effect, against the
	/// context the plugin ran in.
	pub fn queue_background_effects(
		&mut self,
		id: &str,
		context: &ExtensionContext,
		effects: &[extensions::HostEffect],
	) {
		let room = MAX_BACKGROUND_EFFECTS.saturating_sub(self.background.len());
		if effects.len() > room {
			self.notify(
				design::Level::Warning,
				format!("Background changes from {id} were dropped: too many are waiting"),
			);
		}
		self.background
			.extend(effects.iter().take(room).map(|effect| {
				crate::extension_app::ConfirmedEffect {
					plugin: id.to_owned(),
					context: context.clone(),
					effect: effect.clone(),
				}
			}));
	}
	/// Takes the queued background effects in arrival order.
	pub(crate) fn take_background_effects(&mut self) -> Vec<crate::extension_app::ConfirmedEffect> {
		std::mem::take(&mut self.background)
	}

	pub(crate) fn alternatives(&self) -> Arc<BTreeMap<Id, AlternativeView>> {
		self.alternatives.clone()
	}

	pub(crate) fn observes_shown_messages(&self) -> bool {
		self.observe_shown_messages
	}

	/// Installs validated alternatives, returning evicted message IDs for delivery bookkeeping.
	pub fn set_message_alternatives(
		&mut self,
		plugin: &str,
		items: impl IntoIterator<Item = (Id, Id, Arc<str>, extensions::MessageAlternative)>,
	) -> Vec<Id> {
		let Some(entry) = self
			.entries
			.iter()
			.find(|entry| entry.enabled && entry.manifest.id == plugin)
		else {
			return Vec::new();
		};
		let plugin: Arc<str> = Arc::from(plugin);
		let plugin_name: Arc<str> = Arc::from(entry.manifest.name.as_str());
		let mut items = items.into_iter().peekable();
		if items.peek().is_none() {
			return Vec::new();
		}
		let views = Arc::make_mut(&mut self.alternatives);
		for (id, channel, original, item) in items {
			let show = views
				.get(&id)
				.filter(|old| {
					old.plugin == plugin
						&& old.channel == channel
						&& old.original == original
						&& old.text.as_ref() == item.text
				})
				.map_or(item.show, |old| old.show);
			let old = views.insert(
				id,
				AlternativeView {
					plugin: plugin.clone(),
					plugin_name: plugin_name.clone(),
					text: Arc::from(item.text),
					note: Arc::from(item.note),
					channel,
					original,
					show,
				},
			);
			if old.is_none() {
				self.alternative_order.push_back(id);
			}
		}
		let mut evicted = Vec::new();
		while self.alternative_order.len() > MAX_ALTERNATIVES_KEPT {
			if let Some(id) = self.alternative_order.pop_front() {
				views.remove(&id);
				evicted.push(id);
			}
		}
		evicted
	}

	/// Switches the displayed text without changing the stored message.
	pub(crate) fn toggle_message_alternative(&mut self, id: Id) {
		if let Some(view) = Arc::make_mut(&mut self.alternatives).get_mut(&id) {
			view.show = !view.show;
		}
	}

	/// Clears status when its draft, account or channel changes.
	pub fn clear_composer_status(&mut self) {
		self.composer_status.clear();
		self.composer_status_context = None;
	}

	/// Updates or clears one plugin's status for the draft context that produced it. A new
	/// context drops statuses produced for an earlier one.
	pub fn set_composer_status(
		&mut self,
		id: &str,
		status: Option<String>,
		context: &ExtensionContext,
	) {
		if self.composer_status_context.as_ref() != Some(context) {
			self.composer_status.clear();
			self.composer_status_context = Some(context.clone());
		}
		if let Some(status) = status.filter(|status| !status.is_empty()) {
			self.composer_status.insert(id.into(), status);
		} else {
			self.composer_status.remove(id);
		}
	}

	/// Status in stable plugin order, only while the composer's channel and draft still match
	/// the context that produced it. The composer renders before the bridge clears statuses,
	/// and it holds the draft outside `State` while drawing, so it passes both explicitly.
	pub(crate) fn composer_status(
		&self,
		generation: u64,
		channel: Id,
		draft: &str,
	) -> Option<String> {
		let current = self
			.composer_status_context
			.as_ref()
			.is_some_and(|context| {
				context.generation == generation
					&& context.channel == Some(channel)
					&& context.draft.as_deref() == Some(draft)
			});
		(current && !self.composer_status.is_empty()).then(|| {
			self.composer_status
				.values()
				.map(String::as_str)
				.collect::<Vec<_>>()
				.join(" · ")
		})
	}
	fn invoke_panel(&mut self, ctx: &egui::Context, state: &State, id: String, action: String) {
		if !self.panel_action_declared(&id, &action) {
			return;
		}
		self.details = None;
		self.queue(
			ctx,
			ExtensionRequest::Invoke {
				id,
				invocation: Invocation {
					action,
					..Default::default()
				},
				context: ExtensionContext::panel(state),
			},
		);
	}

	/// Whether `id` is an enabled plugin declaring `action` as a panel action.
	pub(crate) fn panel_action_declared(&self, id: &str, action: &str) -> bool {
		self.entries.iter().any(|entry| {
			entry.manifest.id == id
				&& entry.manifest.kind == ExtensionKind::Plugin
				&& entry.enabled
				&& !entry.cleanup_pending
				&& entry
					.manifest
					.actions
					.iter()
					.any(|declared| declared.id == action && declared.surface == Surface::Panel)
		})
	}

	/// Routes an interface-row click exactly like a panel button: the owning plugin's declared
	/// `interface_click` panel action runs with the row's id in `values` and `double_clicked`
	/// set for double clicks. Rows of a plugin without the declaration are inert.
	pub(crate) fn invoke_interface_row(
		&mut self,
		ctx: &egui::Context,
		state: &State,
		id: &str,
		row: &str,
		double_clicked: bool,
	) {
		if !self.panel_action_declared(id, extensions::INTERFACE_CLICK_ACTION) {
			return;
		}
		self.queue(
			ctx,
			ExtensionRequest::Invoke {
				id: id.into(),
				invocation: Invocation {
					action: extensions::INTERFACE_CLICK_ACTION.into(),
					double_clicked,
					values: [("id".into(), row.into())].into(),
					..Default::default()
				},
				context: ExtensionContext::panel(state),
			},
		);
	}
	pub fn present_output(
		&mut self,
		id: String,
		mut invocation: Invocation,
		context: ExtensionContext,
		mut output: Output,
		state: &State,
	) {
		if !context.is_current(state) {
			self.notify(
				design::Level::Warning,
				"Result discarded because the conversation or draft changed.",
			);
			return;
		}
		invocation.storage = None;
		invocation.selected_attachment_ref = None;
		invocation.selected_embed_ref = None;
		invocation.app = None;
		output.storage = None;
		match self.settings_view.as_mut() {
			Some(view) if view.id == id => view.loading = false,
			Some(_) => self.settings_view = None,
			None => {}
		}
		self.result = Some(ResultPanel {
			id,
			invocation,
			context,
			output,
			values: BTreeMap::new(),
		});
	}
	pub(crate) fn queue(&mut self, ctx: &egui::Context, request: ExtensionRequest) {
		self.try_queue(ctx, request);
	}
	fn try_queue(&mut self, ctx: &egui::Context, request: ExtensionRequest) -> bool {
		if matches!(request, ExtensionRequest::PreviewTheme { .. }) {
			self.requests
				.retain(|pending| !matches!(pending, ExtensionRequest::PreviewTheme { .. }));
		}
		if self.requests.len()
			< if matches!(&request, ExtensionRequest::Disable { .. }) {
				extensions::MAX_PLUGINS * 2
			} else {
				4
			}
			&& request_bytes(&request)
				.saturating_add(self.requests.iter().map(request_bytes).sum::<usize>())
				<= if matches!(
					request,
					ExtensionRequest::SaveTheme { .. }
						| ExtensionRequest::ExportTheme { .. }
						| ExtensionRequest::PreviewTheme { .. }
				) {
					2 * extensions::MAX_PACKAGE_BYTES
				} else {
					4 * extensions::MAX_IO_BYTES
				} {
			self.requests.push(request);
			ctx.request_repaint();
			true
		} else {
			self.notify(
				design::Level::Warning,
				"Extensions are busy. Try again after the current action finishes.",
			);
			false
		}
	}
	pub(crate) fn message_actions(&self) -> Arc<Vec<MenuAction>> {
		self.message_actions.clone()
	}
	pub(crate) fn attachment_actions(&self) -> Arc<Vec<MenuAction>> {
		self.attachment_actions.clone()
	}
	/// Replaces one plugin's saved-media keys and repaints its star overlays.
	pub fn set_media_marks(
		&mut self,
		id: &str,
		attachments: std::collections::BTreeSet<AttachmentMarkKey>,
		embeds: std::collections::BTreeSet<EmbedMarkKey>,
	) {
		let attachments = Arc::new(attachments);
		let embeds = Arc::new(embeds);
		if let Some(entry) = self
			.entries
			.iter_mut()
			.find(|entry| entry.manifest.id == id)
		{
			entry.attachment_marks = attachments;
			entry.embed_marks = embeds;
		}
		self.rebuild_actions();
	}
	/// Opens the native composer picker above the button that requested it, bound to
	/// the invocation's session and channel so it can only insert into that draft.
	pub fn open_media_picker(
		&mut self,
		id: &str,
		picker: extensions::MediaPicker,
		context: &ExtensionContext,
	) {
		if let Some(token) = context.media_page {
			let Some(state) = &mut self.media_picker else {
				return;
			};
			if state.plugin != id
				|| state.loading_more != Some(token)
				|| state.generation != context.generation
				|| state.channel != context.channel
			{
				return;
			}
			state.loading_more = None;
			let current = &mut state.picker;
			// Keep the original actions for existing tiles. A page may add items,
			// but must not change the meaning of Send, Copy, Open or Remove.
			if picker.load_more_action != current.load_more_action
				|| picker.send_action != current.send_action
				|| picker.copy_action != current.copy_action
				|| picker.open_action != current.open_action
				|| picker.remove_action != current.remove_action
				|| state.pages >= MAX_PICKER_PAGES
			{
				current.next_cursor = None;
				current.truncated = true;
				return;
			}
			let seen: BTreeSet<_> = current.items.iter().map(|item| item.id.as_str()).collect();
			let page: Vec<_> = picker
				.items
				.into_iter()
				.filter(|item| !seen.contains(item.id.as_str()))
				.collect();
			state.pages += 1;
			let stalled = page.is_empty() || current.next_cursor == picker.next_cursor;
			current.items.extend(page);
			current.truncated = picker.truncated || picker.next_cursor.is_some();
			current.next_cursor = if stalled || state.pages >= MAX_PICKER_PAGES {
				None
			} else {
				picker.next_cursor
			};
			return;
		}
		// A panel action without a host-issued page request cannot open a picker.
		if context.draft.is_none() {
			return;
		}
		let anchor = self
			.media_picker_anchor
			.take()
			.unwrap_or_else(|| egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::Vec2::ZERO));
		self.media_picker = Some(MediaPickerState {
			plugin: id.to_owned(),
			picker,
			anchor,
			tab: MediaPickerTab::All,
			search: String::new(),
			loading_more: None,
			pages: 1,
			unavailable: false,
			generation: context.generation,
			channel: context.channel,
		});
	}
	pub fn clear_media_picker_anchor(&mut self) {
		self.media_picker_anchor = None;
	}

	/// Stop paging after a rejected request or a response without a page.
	pub fn clear_media_picker_load_more(&mut self, id: &str, context: &ExtensionContext) {
		if let Some(token) = context.media_page
			&& let Some(state) = &mut self.media_picker
			&& state.plugin == id
			&& state.loading_more == Some(token)
		{
			state.loading_more = None;
			state.picker.next_cursor = None;
			state.picker.truncated = true;
		}
	}

	/// Opens a synthetic picker anchored at `anchor` for offline screenshots.
	pub fn preview_media_picker(
		&mut self,
		picker: extensions::MediaPicker,
		context: &ExtensionContext,
		anchor: egui::Rect,
	) {
		self.media_picker_anchor = Some(anchor);
		self.open_media_picker("media-favorites", picker, context);
	}

	/// Draws the non-modal native composer picker above its button.
	pub(crate) fn media_picker(
		&mut self,
		ctx: &egui::Context,
		state: &State,
		avatars: &mut crate::avatars::Avatars,
		editing: bool,
	) -> Option<String> {
		let mut picker = self.media_picker.take()?;
		if picker.generation != state.generation || picker.channel != state.selected {
			return None;
		}
		// Insertion is decided before the selection is consumed: while
		// editing or without send permission the picker stays open instead
		// of silently dropping the chosen link.
		let blocked = editing
			|| picker
				.channel
				.is_some_and(|channel| !state.can_send(channel));
		if !blocked {
			picker.unavailable = false;
		}
		let colors = design::palette_for(ctx);
		let mut close = ctx.input(|input| input.key_pressed(egui::Key::Escape));
		let mut choice: Option<(String, String)> = None;
		let mut insert: Option<String> = None;
		let mut load_more = false;
		let screen = ctx.content_rect();
		let width = (screen.width() - 16.0).clamp(160.0, 430.0);
		let height = (screen.height() - 16.0).clamp(220.0, 410.0);
		let mut pos = egui::pos2(picker.anchor.left(), picker.anchor.top() - height - 8.0);
		pos.x = pos.x.clamp(
			screen.left() + 8.0,
			(screen.right() - width - 8.0).max(screen.left() + 8.0),
		);
		pos.y = pos.y.clamp(
			screen.top() + 8.0,
			(screen.bottom() - height - 8.0).max(screen.top() + 8.0),
		);
		let area = egui::Area::new(egui::Id::unique("extension-media-picker"))
			.order(egui::Order::Foreground)
			.fixed_pos(pos)
			.show(ctx, |ui| {
				egui::Frame::new()
					.fill(colors.raised)
					.stroke(egui::Stroke::new(1.0, colors.border))
					.corner_radius(10)
					.inner_margin(egui::Margin::symmetric(12, 10))
					.show(ui, |ui| {
						ui.set_width(width - 26.0);
						ui.set_height(height - 22.0);
						ui.horizontal(|ui| {
							ui.heading(crate::i18n::translate("extensions-ui-media-picker-title"));
							ui.with_layout(
								egui::Layout::right_to_left(egui::Align::Center),
								|ui| {
									if ui
										.button(crate::i18n::translate(
											"extensions-ui-media-picker-close",
										))
										.clicked()
									{
										close = true;
									}
								},
							);
						});
						ui.horizontal_wrapped(|ui| {
							for tab in [
								MediaPickerTab::All,
								MediaPickerTab::Images,
								MediaPickerTab::Videos,
								MediaPickerTab::Audio,
								MediaPickerTab::Files,
							] {
								if ui
									.selectable_label(
										picker.tab == tab,
										crate::i18n::translate(tab.key()),
									)
									.clicked()
								{
									picker.tab = tab;
								}
							}
						});
						ui.add(
							egui::TextEdit::singleline(&mut picker.search)
								.char_limit(128)
								.hint_text(crate::i18n::translate(
									"extensions-ui-media-picker-search",
								))
								.desired_width(f32::INFINITY),
						);
						ui.label(
							egui::RichText::new(crate::i18n::translate(
								"extensions-ui-media-picker-hint",
							))
							.small()
							.color(colors.muted),
						);
						let search = picker.search.trim().to_lowercase();
						let items: Vec<&extensions::MediaPickerItem> = picker
							.picker
							.items
							.iter()
							.filter(|item| {
								picker.tab.matches(item.kind)
									&& (search.is_empty()
										|| item.label.to_lowercase().contains(&search)
										|| item.subtitle.to_lowercase().contains(&search))
							})
							.collect();
						if items.is_empty() {
							// A tab or search may match only a later page.
							load_more = picker.picker.next_cursor.is_some();
							if !load_more {
								ui.label(crate::i18n::translate(
									"extensions-ui-media-picker-no-matches",
								));
							}
						} else {
							match media_grid(ui, &items, &picker.picker, avatars, state.demo) {
								(Some(MediaChoice::Insert(value)), _) => insert = Some(value),
								(Some(MediaChoice::Action(action, id)), _) => {
									choice = Some((action, id))
								}
								(None, near_end) => load_more = near_end,
							}
						}
						if picker.unavailable {
							ui.label(crate::i18n::translate(
								"extensions-ui-media-picker-unavailable",
							));
						} else if picker.loading_more.is_some() {
							ui.label(crate::i18n::translate(
								"extensions-ui-media-picker-loading-more",
							));
						} else if picker.picker.truncated && picker.picker.next_cursor.is_none() {
							ui.label(crate::i18n::translate(
								"extensions-ui-media-picker-truncated",
							));
						}
					});
			});
		let pointer = ctx.input(|input| input.pointer.interact_pos());
		if !close
			&& ctx.input(|input| input.pointer.any_click())
			&& pointer.is_some_and(|point| !area.response.rect.contains(point))
		{
			close = true;
		}
		// Scrolling to the last loaded rows fetches the next page; the
		// response merges into this picker (see `open_media_picker`).
		if load_more
			&& choice.is_none()
			&& insert.is_none()
			&& !close
			&& picker.loading_more.is_none()
			&& let (Some(action), Some(cursor)) =
				(&picker.picker.load_more_action, &picker.picker.next_cursor)
		{
			self.media_page_sequence = self.media_page_sequence.wrapping_add(1);
			let mut context = ExtensionContext::capture(state, false);
			context.media_page = Some(self.media_page_sequence);
			if self.try_queue(
				ctx,
				ExtensionRequest::Invoke {
					id: picker.plugin.clone(),
					invocation: Invocation {
						action: action.clone(),
						values: [("media-cursor".to_owned(), cursor.clone())].into(),
						..Default::default()
					},
					context,
				},
			) {
				picker.loading_more = Some(self.media_page_sequence);
			} else {
				picker.picker.next_cursor = None;
				picker.picker.truncated = true;
			}
		}
		if insert.is_some() && blocked {
			picker.unavailable = true;
		} else if let Some(value) = insert {
			self.media_picker = None;
			return Some(value);
		}
		if let Some((action, id)) = choice {
			let context = ExtensionContext::capture(state, false);
			self.queue(
				ctx,
				ExtensionRequest::Invoke {
					id: picker.plugin.clone(),
					invocation: Invocation {
						action,
						values: [("media".to_owned(), id)].into(),
						..Default::default()
					},
					context,
				},
			);
			self.media_picker = None;
		} else if !close {
			self.media_picker = Some(picker);
		}
		None
	}
	pub(crate) fn invoke_media(
		&mut self,
		action: MenuAction,
		selection: crate::attachments::MediaSelection,
		state: &State,
		ctx: &egui::Context,
	) {
		let mut invocation = Invocation {
			action: action.action,
			..Default::default()
		};
		let marked = match selection {
			crate::attachments::MediaSelection::Attachment(reference, marked) => {
				invocation.selected_attachment_ref = Some(Box::new(reference));
				marked
			}
			crate::attachments::MediaSelection::Embed(reference, marked) => {
				invocation.selected_embed_ref = Some(Box::new(reference));
				marked
			}
		};
		invocation
			.values
			.insert("marked".into(), marked.to_string());
		self.queue(
			ctx,
			ExtensionRequest::Invoke {
				id: action.plugin,
				invocation,
				context: ExtensionContext::capture(state, false),
			},
		);
	}
	pub(crate) fn invoke_message(
		&mut self,
		action: MenuAction,
		text: String,
		target: MessageTarget,
		state: &State,
		ctx: &egui::Context,
	) {
		let guild = state
			.channel(target.channel)
			.and_then(|channel| channel.guild);
		self.queue(
			ctx,
			ExtensionRequest::Invoke {
				id: action.plugin,
				invocation: Invocation {
					action: action.action,
					selected_message: Some(text),
					selected_message_ref: Some(Box::new(extensions::SelectedMessageRef {
						channel_id: target.channel.to_string(),
						message_id: target.message.to_string(),
						author_id: target.author.to_string(),
						guild_id: guild.map(|guild| guild.to_string()),
					})),
					..Default::default()
				},
				context: ExtensionContext::capture(state, false),
			},
		);
	}
	/// The composer's "Tools" menu: plugins grouped under their names, then entries plugins
	/// placed directly in it. Absent when no composer action lives there.
	pub(crate) fn composer_menu(&mut self, ui: &mut egui::Ui, state: &State) {
		let actions = self.composer_actions.clone();
		let grouped: Vec<MenuAction> = actions
			.iter()
			.filter(|a| a.slot.is_none())
			.cloned()
			.collect();
		let direct: Vec<MenuAction> = actions
			.iter()
			.filter(|a| a.slot == Some(Placement::Tools))
			.cloned()
			.collect();
		if grouped.is_empty() && direct.is_empty() {
			return;
		}
		let mut selected = None;
		ui.add_enabled_ui(!self.busy, |ui| {
			ui.menu_button(
				crate::i18n::translate("extensions-ui-composer-menu-tools"),
				|ui| {
					plugin_groups(ui, &grouped, &mut |ui, action| {
						selected = Some(action.clone());
						ui.close();
					});
					if !grouped.is_empty() && !direct.is_empty() {
						ui.separator();
					}
					slot_entries(ui, &direct, &[Placement::Tools], &mut |ui, action| {
						selected = Some(action.clone());
						ui.close();
					});
				},
			);
		});
		if let Some(action) = selected {
			self.invoke_composer(ui.ctx(), state, &action, false);
		}
	}

	/// Composer bar buttons plugins placed on the side `left` names (the attach side when
	/// true, the GIF and emoji side otherwise), in manifest order.
	pub(crate) fn composer_bar(&mut self, ui: &mut egui::Ui, state: &State, left: bool) {
		if self.bar_left != left {
			return;
		}
		let actions = self.composer_actions.clone();
		let mut selected = None;
		let has_draft = state
			.selected
			.and_then(|channel| state.drafts.get(&channel))
			.is_some_and(|draft| !draft.trim().is_empty());
		ui.add_enabled_ui(!self.busy, |ui| {
			for action in actions
				.iter()
				.filter(|a| a.slot == Some(Placement::Bar) && (has_draft || !a.needs_draft))
			{
				let key = (action.plugin.clone(), action.action.clone());
				let on = self.toggles.contains(&key);
				let response = action_icon_button(ui, action, 28.0, on);
				let secondary = response.secondary_clicked()
					|| response.clicked() && ui.input(|input| input.modifiers.shift);
				if response.clicked() && !secondary {
					self.media_picker_anchor = Some(response.rect);
					selected = Some((action.clone(), false));
				} else if secondary && !action.toggle {
					selected = Some((action.clone(), true));
				}
			}
		});
		if let Some((action, secondary)) = selected {
			self.invoke_composer(ui.ctx(), state, &action, secondary);
		}
	}

	/// Runs a composer action with the current draft. A toggle also receives its new state as
	/// the `on` value; a right or Shift click arrives as the `click` value `secondary`.
	fn invoke_composer(
		&mut self,
		ctx: &egui::Context,
		state: &State,
		action: &MenuAction,
		secondary: bool,
	) {
		let context = ExtensionContext::capture(state, true);
		// Keep the draft locally for reconciliation. Standalone picker actions
		// do not need it in the serialized plugin invocation.
		let picker = !action.needs_draft
			&& self.entries.iter().any(|entry| {
				entry.manifest.id == action.plugin
					&& entry
						.manifest
						.capabilities
						.contains(&Capability::MediaPicker)
			});
		let mut invocation = Invocation {
			action: action.action.clone(),
			composer: if picker { None } else { context.draft.clone() },
			..Default::default()
		};
		if secondary {
			invocation.values.insert("click".into(), "secondary".into());
		}
		let toggle = (action.toggle && !secondary).then(|| {
			let key = (action.plugin.clone(), action.action.clone());
			let on = !self.toggles.contains(&key);
			invocation.values.insert("on".into(), on.to_string());
			(key, on)
		});
		let pending = self.requests.len();
		self.queue(
			ctx,
			ExtensionRequest::Invoke {
				id: action.plugin.clone(),
				invocation,
				context,
			},
		);
		if self.requests.len() > pending
			&& let Some((key, on)) = toggle
		{
			if on {
				self.toggles.insert(key);
			} else {
				self.toggles.remove(&key);
			}
		}
	}
	fn toolbar(&mut self, ui: &mut egui::Ui, colors: &design::Palette) {
		let height = 38.0;
		// Fixed action widths keep the buttons still while the search field flexes.
		let actions = if self.themes {
			132.0 + 8.0 + 84.0
		} else {
			92.0 + 8.0 + 150.0
		};
		let working = self.busy || self.catalog_refreshing;
		ui.horizontal_wrapped(|ui| {
			ui.spacing_mut().item_spacing.x = 8.0;
			ui.spacing_mut().interact_size.y = height;
			let field = (ui.available_width() - actions - 8.0).max(160.0);
			egui::Frame::new()
				.fill(colors.base)
				.corner_radius(9)
				.stroke(egui::Stroke::new(1.0, colors.border))
				.inner_margin(egui::Margin::symmetric(10, 0))
				.show(ui, |ui| {
					// Margins plus the 1px stroke on each side; any less and the last
					// button wraps onto its own row.
					ui.set_width(field - 22.0);
					ui.set_height(height);
					ui.horizontal_centered(|ui| {
						ui.spacing_mut().item_spacing.x = 8.0;
						let (icon, _) =
							ui.allocate_exact_size(egui::Vec2::splat(15.0), egui::Sense::hover());
						icons::paint(ui.painter(), icons::Icon::Search, icon, colors.muted);
						// Progress and clear affordances live inside the field so the
						// buttons beside it never shift.
						let trailing =
							24.0 * f32::from(u8::from(working) + u8::from(!self.query.is_empty()));
						ui.add(
							egui::TextEdit::singleline(&mut self.query)
								.align(egui::Align2::LEFT_CENTER)
								.hint_text(crate::i18n::translate_if_key(
									&(if self.themes {
										crate::i18n::translate(
											"extensions-ui-toolbar-search-themes",
										)
									} else {
										crate::i18n::translate(
											"extensions-ui-toolbar-search-extensions",
										)
									}),
								))
								.char_limit(128)
								.frame(egui::Frame::NONE)
								.desired_width((ui.available_width() - trailing).max(60.0)),
						);
						if working {
							ui.add(egui::Spinner::new().size(16.0).color(colors.muted))
								.on_hover_text(crate::i18n::translate_if_key(
									&(if self.catalog_refreshing {
										crate::i18n::translate(
											"extensions-ui-toolbar-checking-for-packages-and-updates",
										)
									} else {
										crate::i18n::translate(
											"extensions-ui-toolbar-working-on-your-last-action",
										)
									}),
								));
						}
						if !self.query.is_empty() {
							let (rect, response) = ui
								.allocate_exact_size(egui::Vec2::splat(16.0), egui::Sense::click());
							icons::paint(
								ui.painter(),
								icons::Icon::Close,
								rect,
								if response.hovered() {
									colors.text_strong
								} else {
									colors.muted
								},
							);
							if response
								.on_hover_text(crate::i18n::translate(
									"extensions-ui-toolbar-clear-search",
								))
								.clicked()
							{
								self.query.clear();
							}
						}
					});
				});
			if self.themes {
				if toolbar_button(
					ui,
					"Create theme",
					true,
					!self.busy,
					egui::vec2(132.0, height),
					colors,
				)
				.clicked()
				{
					self.theme_editor = Some(crate::theme_editor::ThemeEditor::new());
				}
				let more =
					toolbar_button(ui, "More", false, true, egui::vec2(84.0, height), colors);
				egui::Popup::menu(&more).show(|ui| {
					ui.set_min_width(176.0);
					if ui
						.add_enabled(
							!self.busy,
							egui::Button::new(crate::i18n::translate(
								"extensions-ui-toolbar-import-theme",
							)),
						)
						.clicked()
					{
						self.queue(ui.ctx(), ExtensionRequest::Import);
						ui.close();
					}
					if ui
						.add_enabled(
							!self.busy,
							egui::Button::new(crate::i18n::translate(
								"extensions-ui-toolbar-refresh-catalog",
							)),
						)
						.clicked()
					{
						self.previews.clear();
						self.queue(ui.ctx(), ExtensionRequest::RefreshCatalog);
						ui.close();
					}
				});
				return;
			}
			if toolbar_button(
				ui,
				"Refresh",
				false,
				!self.busy,
				egui::vec2(92.0, height),
				colors,
			)
			.on_hover_text(crate::i18n::translate(
				"extensions-ui-toolbar-look-for-new-packages-and-updates-nothing-installs-on-its",
			))
			.clicked()
			{
				self.previews.clear();
				self.queue(ui.ctx(), ExtensionRequest::RefreshCatalog);
			}
			if toolbar_button(
				ui,
				"Import package…",
				true,
				!self.busy,
				egui::vec2(150.0, height),
				colors,
			)
			.on_hover_text(crate::i18n::translate(
				"extensions-ui-toolbar-open-a-package-file-from-this-computer",
			))
			.clicked()
			{
				self.queue(ui.ctx(), ExtensionRequest::Import);
			}
		});
	}
	pub(crate) fn settings(&mut self, ui: &mut egui::Ui, state: &State) {
		self.theme_editor_visible = self.themes;
		if self.themes && self.theme_editor.is_some() {
			self.edit_theme(ui);
			return;
		}
		self.preview_clock = self.preview_clock.saturating_add(1);

		let colors = design::palette(ui);
		self.toolbar(ui, &colors);
		if !self.themes {
			ui.add_space(8.0);
			ui.checkbox(
				&mut self.bar_left,
				crate::i18n::translate("extensions-ui-plugin-bar-left"),
			);
		}
		ui.add_space(14.0);
		let mut enable = None;
		let mut disable = None;
		let query = self.query.trim().to_lowercase();
		let entries: Vec<_> = self
			.entries
			.iter()
			.enumerate()
			.filter(|(_, entry)| {
				(entry.manifest.kind == ExtensionKind::Theme) == self.themes
					&& (query.is_empty()
						|| [
							&entry.manifest.name,
							&entry.manifest.author,
							&entry.description,
						]
						.into_iter()
						.any(|text| text.to_lowercase().contains(&query)))
			})
			.map(|(index, _)| index)
			.collect();
		let columns = if self.themes && ui.available_width() >= 700.0 {
			3
		} else if ui.available_width() >= if self.themes { 460.0 } else { 560.0 } {
			2
		} else {
			1
		};
		let gap = 16.0;
		let width = ((ui.available_width() - gap * (columns - 1) as f32) / columns as f32).max(1.0);
		let card = (width - 2.0).max(1.0);
		let body = (card - 28.0).max(1.0);
		let body_height = if self.themes {
			theme_card_body(ui)
		} else {
			CARD_BODY
		};
		let card_height = card * 9.0 / 16.0 + body_height;
		// The card frame paints its 1px stroke outside the content, so placeholders for
		// culled rows must match or the scroll extent jitters at the bottom of the list.
		let row_height = card_height + 2.0;
		let top_radius = egui::CornerRadius {
			nw: CARD_RADIUS,
			ne: CARD_RADIUS,
			sw: 0,
			se: 0,
		};
		// A refresh with nothing listed yet shows cards, not the empty catalog.
		let placeholder = entries.is_empty() && self.catalog_refreshing && query.is_empty();
		let themes = self.themes;
		let mut visible = Vec::new();
		if !themes {
			self.plugin_catalog(
				ui,
				&colors,
				&entries,
				placeholder,
				&mut enable,
				&mut disable,
			);
		}
		// Installed themes, the active one first, lead the catalog.
		let mut entries = entries;
		if themes {
			entries.sort_by_key(|index| {
				let entry = &self.entries[*index];
				let active = self.active_theme.as_deref() == Some(entry.manifest.id.as_str());
				(!active, !(entry.enabled || entry.cleanup_pending))
			});
		}
		ui.vertical(|ui| {
			if !themes {
				return;
			}
			ui.spacing_mut().item_spacing.y = gap;
			if placeholder {
				let rows = crate::skeleton::visible_count(ui, row_height + gap, 4);
				catalog_placeholder(
					ui,
					themes,
					(columns, rows),
					egui::vec2(width, row_height),
					gap,
				);
			}
			for row in entries.chunks(columns) {
				let row_rect = egui::Rect::from_min_size(
					ui.cursor().min,
					egui::vec2(ui.available_width(), row_height),
				);
				if !ui.is_rect_visible(row_rect) {
					ui.allocate_space(row_rect.size());
					continue;
				}
				visible.extend_from_slice(row);
				ui.horizontal_top(|ui| {
					ui.spacing_mut().item_spacing.x = gap;
					for index in row {
						let entry = self.entries[*index].clone();
						ui.push_id(&entry.manifest.id, |ui| {
							ui.allocate_ui_with_layout(
								egui::vec2(width, row_height),
								egui::Layout::top_down(egui::Align::Min),
								|ui| {
									egui::Frame::new()
										.fill(colors.raised)
										.corner_radius(CARD_RADIUS)
										.stroke(egui::Stroke::new(
											1.0,
											if self.themes
												&& self.active_theme.as_deref()
													== Some(entry.manifest.id.as_str())
											{
												colors.accent
											} else {
												colors.border
											},
										))
										.show(ui, |ui| {
											ui.set_width(card);
											ui.set_min_height(card_height);
											ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
											self.preview_image(ui, &entry, top_radius);
											egui::Frame::new()
												.inner_margin(egui::Margin {
													left: 14,
													right: 14,
													top: 12,
													bottom: 12,
												})
												.show(ui, |ui| {
													ui.set_width(body);
													ui.set_min_height(body_height - 24.0);
													ui.spacing_mut().item_spacing =
														egui::vec2(6.0, 6.0);
													self.card_body(
														ui,
														&colors,
														&entry,
														&mut enable,
														&mut disable,
													);
												});
										});
								},
							);
						});
					}
				});
			}
		});
		if self
			.previews
			.values()
			.filter(|preview| preview.loading)
			.count()
			< 4
			&& self
				.previews
				.values()
				.any(|preview| preview.used < self.preview_clock)
			&& visible.iter().any(|index| {
				self.entries[*index].preview.is_some()
					&& !self
						.previews
						.contains_key(&self.entries[*index].manifest.id)
			}) {
			// One settling frame lets a newly visible card replace a previously visible thumbnail.
			ui.ctx().request_repaint();
		}
		if entries.is_empty() && !placeholder {
			egui::Frame::new()
				.fill(colors.raised)
				.corner_radius(CARD_RADIUS)
				.stroke(egui::Stroke::new(1.0, colors.border))
				.inner_margin(28)
				.show(ui, |ui| {
					ui.set_width((ui.available_width() - 58.0).max(1.0));
					ui.vertical_centered(|ui| {
						let (rect, _) =
							ui.allocate_exact_size(egui::Vec2::splat(46.0), egui::Sense::hover());
						ui.painter()
							.circle_filled(rect.center(), 23.0, colors.sidebar);
						icons::paint(
							ui.painter(),
							if query.is_empty() {
								icons::Icon::Sparkle
							} else {
								icons::Icon::Search
							},
							egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(22.0)),
							colors.muted,
						);
						ui.add_space(12.0);
						ui.label(
							design::semibold(
								ui,
								crate::i18n::translate_if_key(
									match (query.is_empty(), self.themes) {
										(false, _) => "extensions-ui-settings-no-matches",
										(true, true) => "extensions-ui-settings-no-themes-yet",
										(true, false) => "extensions-ui-settings-no-extensions-yet",
									},
								),
								17.0,
							)
							.color(colors.text_strong),
						);
						ui.add_space(3.0);
						ui.label(
							egui::RichText::new(crate::i18n::translate_if_key(
								if query.is_empty() {
									"extensions-ui-settings-refresh-the-catalog-or-import-a-creator-s-package-to"
								} else {
									"extensions-ui-settings-try-a-different-name-or-creator"
								},
							))
							.size(13.0)
							.color(colors.muted),
						);
					});
				});
		}
		self.preview_modal(ui.ctx());
		self.details_modal(ui.ctx(), &mut enable, &mut disable);
		if let Some(entry) = enable {
			self.offer_import(entry);
		}
		if let Some(id) = disable {
			self.remove_runtime(&id);
			self.queue(ui.ctx(), ExtensionRequest::Disable { id });
		}
		if let Some(id) = self.pending_settings.take() {
			self.open_settings(ui.ctx(), state, &id);
		}
		self.consent_modal(ui.ctx(), &colors);
	}
	/// Plugin catalog: enabled plugins first, then the rest, as compact cards without images.
	fn plugin_catalog(
		&mut self,
		ui: &mut egui::Ui,
		colors: &design::Palette,
		entries: &[usize],
		placeholder: bool,
		enable: &mut Option<ExtensionEntry>,
		disable: &mut Option<String>,
	) {
		let gap = 12.0;
		let columns = if ui.available_width() >= 900.0 {
			3
		} else if ui.available_width() >= 520.0 {
			2
		} else {
			1
		};
		let width = ((ui.available_width() - gap * (columns - 1) as f32) / columns as f32).max(1.0);
		if placeholder {
			let rows = crate::skeleton::visible_count(ui, PLUGIN_CARD + gap, 4);
			catalog_placeholder(
				ui,
				false,
				(columns, rows),
				egui::vec2(width, PLUGIN_CARD),
				gap,
			);
			return;
		}
		let (on, off): (Vec<usize>, Vec<usize>) = entries.iter().copied().partition(|index| {
			let entry = &self.entries[*index];
			entry.enabled || entry.cleanup_pending
		});
		for (title, group) in [
			("extensions-ui-card-body-enabled", on),
			("extensions-ui-section-available", off),
		] {
			if group.is_empty() {
				continue;
			}
			ui.horizontal(|ui| {
				ui.spacing_mut().item_spacing.x = 8.0;
				ui.label(
					design::semibold(ui, crate::i18n::translate(title), 15.0)
						.color(colors.text_strong),
				);
				badge(
					ui,
					&group.len().to_string(),
					colors.muted,
					design::mix(colors.raised, colors.text, 0.08),
				);
			});
			ui.add_space(10.0);
			ui.vertical(|ui| {
				ui.spacing_mut().item_spacing.y = gap;
				for row in group.chunks(columns) {
					let row_rect = egui::Rect::from_min_size(
						ui.cursor().min,
						egui::vec2(ui.available_width(), PLUGIN_CARD),
					);
					if !ui.is_rect_visible(row_rect) {
						ui.allocate_space(row_rect.size());
						continue;
					}
					ui.horizontal_top(|ui| {
						ui.spacing_mut().item_spacing.x = gap;
						for index in row {
							let entry = self.entries[*index].clone();
							ui.push_id(&entry.manifest.id, |ui| {
								self.plugin_card(ui, colors, &entry, width, enable, disable);
							});
						}
					});
				}
			});
			ui.add_space(24.0);
		}
	}

	/// One plugin: icon, name, creator and a switch on top, then tags and the description.
	/// The card opens the details dialog; the switch enables (after review) or disables.
	fn plugin_card(
		&mut self,
		ui: &mut egui::Ui,
		colors: &design::Palette,
		entry: &ExtensionEntry,
		width: f32,
		enable: &mut Option<ExtensionEntry>,
		disable: &mut Option<String>,
	) {
		let (rect, card) =
			ui.allocate_exact_size(egui::vec2(width, PLUGIN_CARD), egui::Sense::click());
		if !ui.is_rect_visible(rect) {
			return;
		}
		let name = &entry.manifest.name;
		card.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
		let switched = entry.enabled || entry.cleanup_pending;
		let running = entry.enabled && !entry.cleanup_pending;
		let hot = card.hovered() || card.has_focus();
		let painter = ui.painter();
		painter.rect(
			rect,
			CARD_RADIUS,
			if hot {
				design::mix(colors.raised, colors.text, 0.04)
			} else {
				colors.raised
			},
			egui::Stroke::new(
				1.0,
				if card.has_focus() {
					colors.accent
				} else if hot {
					design::mix(colors.border, colors.text, 0.18)
				} else {
					colors.border
				},
			),
			egui::StrokeKind::Inside,
		);
		let inner = rect.shrink(16.0);
		let tile = egui::Rect::from_min_size(inner.min, egui::Vec2::splat(40.0));
		paint_plugin_icon(ui, tile, entry, colors, running);

		let switch = egui::Rect::from_min_size(
			egui::pos2(inner.right() - 36.0, tile.center().y - 10.0),
			egui::vec2(36.0, 20.0),
		);
		let gear = (running && plugin_has_settings(&entry.manifest)).then(|| {
			egui::Rect::from_center_size(
				egui::pos2(switch.left() - 20.0, tile.center().y),
				egui::Vec2::splat(28.0),
			)
		});
		let text_left = tile.right() + 12.0;
		let text_width =
			(gear.map_or(switch.left(), |gear| gear.left()) - 8.0 - text_left).max(20.0);
		let title = one_line(
			ui,
			name,
			egui::FontId::new(15.0, design::semibold_family(ui.ctx())),
			colors.text_strong,
			text_width,
		);
		let creator = one_line(
			ui,
			&format!(
				"{} {} · v{}",
				crate::i18n::translate("extensions-ui-card-body-by"),
				entry.manifest.author,
				entry.manifest.version
			),
			egui::FontId::proportional(12.0),
			colors.muted,
			text_width,
		);
		let painter = ui.painter();
		painter.galley(
			egui::pos2(text_left, tile.top() + 1.0),
			title,
			colors.text_strong,
		);
		painter.galley(
			egui::pos2(text_left, tile.top() + 22.0),
			creator,
			colors.muted,
		);

		// Status first so an update or pending cleanup is never pushed out by tags.
		let mut chips: Vec<(String, egui::Color32, egui::Color32)> = Vec::new();
		let tint = |color| design::mix(colors.raised, color, 0.16);
		if entry.cleanup_pending {
			chips.push((
				crate::i18n::translate("extensions-ui-card-body-cleanup-pending"),
				colors.warning,
				tint(colors.warning),
			));
		} else if entry.update_available {
			chips.push((
				crate::i18n::translate("extensions-ui-card-body-update"),
				colors.accent,
				tint(colors.accent),
			));
		}
		if !entry.reviewed {
			chips.push((
				crate::i18n::translate("extensions-ui-consent-modal-unreviewed"),
				colors.warning,
				tint(colors.warning),
			));
		}
		let neutral = design::mix(colors.raised, colors.text, 0.08);
		chips.extend(
			plugin_tags(&entry.manifest)
				.into_iter()
				.map(|tag| (crate::i18n::translate(tag), colors.text, neutral)),
		);
		let chips_top = tile.bottom() + 12.0;
		let mut x = inner.left();
		for (text, foreground, background) in chips {
			let galley = ui.painter().layout_no_wrap(
				text,
				egui::FontId::new(
					11.5,
					design::ink_family(ui, design::Weight::Regular, foreground, background),
				),
				foreground,
			);
			let size = galley.size() + egui::vec2(16.0, 7.0);
			if x + size.x > inner.right() {
				break;
			}
			let chip = egui::Rect::from_min_size(egui::pos2(x, chips_top), size);
			ui.painter().rect_filled(chip, size.y / 2.0, background);
			ui.painter()
				.galley(chip.center() - galley.size() / 2.0, galley, foreground);
			x += size.x + 6.0;
		}

		let description = if entry.description.is_empty() {
			crate::i18n::translate("extensions-ui-details-modal-no-description")
		} else {
			entry.description.clone()
		};
		let mut job = egui::text::LayoutJob::simple(
			description,
			egui::FontId::proportional(13.0),
			if entry.description.is_empty() {
				colors.muted
			} else {
				colors.text
			},
			inner.width(),
		);
		job.wrap.max_rows = 2;
		job.wrap.overflow_character = Some('…');
		let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
		ui.painter().galley(
			egui::pos2(inner.left(), chips_top + 34.0),
			galley,
			colors.text,
		);

		if let Some(gear) = gear {
			let response = ui.interact(gear, ui.scope_id().with("settings"), egui::Sense::click());
			let hot = response.hovered() || response.has_focus();
			if hot {
				ui.painter().rect_filled(gear, 7, colors.hover);
				ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
			}
			icons::paint(
				ui.painter(),
				icons::Icon::Gear,
				gear.shrink(6.0),
				if hot {
					colors.text_strong
				} else {
					colors.muted
				},
			);
			let label = crate::i18n::translate("extensions-ui-settings-open");
			response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
			if icons::immediate_tooltip(response, &label).clicked() {
				self.pending_settings = Some(entry.manifest.id.clone());
			}
		}

		let enabled = !self.busy;
		let response = ui.interact(
			switch.expand(4.0),
			ui.scope_id().with("switch"),
			if enabled {
				egui::Sense::click()
			} else {
				egui::Sense::hover()
			},
		);
		response.widget_info(|| {
			egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, switched, name)
		});
		paint_switch(
			ui,
			switch,
			response.id,
			switched,
			enabled,
			response.has_focus(),
		);
		if enabled && response.hovered() {
			ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
		}
		let response = response.on_hover_text(crate::i18n::translate(if entry.cleanup_pending {
			"extensions-ui-card-body-finish-removing-this-extension-and-its-local-data"
		} else if switched {
			"extensions-ui-details-modal-disable"
		} else {
			"extensions-ui-details-modal-review-enable"
		}));
		if response.clicked() {
			if switched {
				*disable = Some(entry.manifest.id.clone());
			} else {
				*enable = Some(entry.clone());
			}
		} else if card.clicked() {
			self.open_details(&entry.manifest.id);
		}
		if card.hovered() {
			ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
		}
	}

	fn export_storage_button(&mut self, ui: &mut egui::Ui, id: &str) {
		ui.add_space(12.0);
		if ui
			.add_enabled(
				!self.busy,
				egui::Button::new(crate::i18n::translate("extensions-ui-export-json")),
			)
			.clicked()
		{
			self.queue(
				ui.ctx(),
				ExtensionRequest::ExportStorage { id: id.to_owned() },
			);
		}
		crate::dialog::hint(ui, "extensions-ui-export-json-hint");
	}

	fn details_modal(
		&mut self,
		ctx: &egui::Context,
		enable: &mut Option<ExtensionEntry>,
		disable: &mut Option<String>,
	) {
		let Some(id) = self.details.clone() else {
			return;
		};
		let Some(entry) = self
			.entries
			.iter()
			.find(|entry| entry.manifest.id == id && entry.manifest.kind == ExtensionKind::Plugin)
			.cloned()
		else {
			self.details = None;
			return;
		};
		let colors = design::palette_for(ctx);
		let configurable =
			entry.enabled && !entry.cleanup_pending && plugin_has_settings(&entry.manifest);
		let mut settings = false;
		let mut close = false;
		let mut update = false;
		let subtitle = format!(
			"{} {} · v{}",
			crate::i18n::translate("extensions-ui-card-body-by"),
			entry.manifest.author,
			entry.manifest.version
		);
		let response = crate::dialog::Dialog::new("extension-details", &entry.manifest.name)
			.width(600.0)
			.show_with_toolbar(
				ctx,
				|d| {
					d.scroll(220.0, |ui| {
						// Room for the floating scroll bar beside the section frames.
						egui::Frame::new()
							.inner_margin(egui::Margin {
								right: 12,
								..egui::Margin::ZERO
							})
							.show(ui, |ui| {
								ui.spacing_mut().item_spacing.y = 0.0;
								ui.label(
									egui::RichText::new(&subtitle)
										.size(13.0)
										.color(colors.muted),
								);
								ui.add_space(16.0);
								if entry.cover_image.is_some() || entry.preview.is_some() {
									let radius = egui::CornerRadius::same(10);
									self.preview_image(ui, &entry, radius);
									ui.add_space(16.0);
								}
								ui.add(
									egui::Label::new(
										egui::RichText::new(if entry.description.is_empty() {
											crate::i18n::translate(
												"extensions-ui-details-modal-no-description",
											)
										} else {
											entry.description.clone()
										})
										.size(13.5)
										.color(
											if entry.description.is_empty() {
												colors.muted
											} else {
												colors.text
											},
										),
									)
									.wrap(),
								);
								ui.add_space(12.0);
								ui.horizontal_wrapped(|ui| {
									ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
									for tag in plugin_tags(&entry.manifest) {
										badge(
											ui,
											&crate::i18n::translate(tag),
											colors.text,
											design::mix(colors.raised, colors.text, 0.08),
										);
									}
								});
								if entry.enabled && entry.update_available {
									ui.add_space(14.0);
									egui::Frame::new()
										.fill(design::mix(colors.chat, colors.accent, 0.1))
										.stroke(egui::Stroke::new(
											1.0,
											design::mix(colors.border, colors.accent, 0.4),
										))
										.corner_radius(10)
										.inner_margin(egui::Margin::symmetric(14, 10))
										.show(ui, |ui| {
											ui.set_width(ui.available_width());
											ui.horizontal(|ui| {
												ui.label(
													egui::RichText::new(crate::i18n::translate(
														"extensions-ui-card-body-review-the-new-release-before-it-replaces-this-version",
													))
													.size(13.0)
													.color(colors.text_strong),
												);
												ui.with_layout(
													egui::Layout::right_to_left(
														egui::Align::Center,
													),
													|ui| {
														update = ui
															.add_enabled_ui(!self.busy, |ui| {
																card_button(
																	ui,
																	"extensions-ui-card-body-update",
																	egui::vec2(96.0, 30.0),
																	colors.accent,
																	egui::Stroke::NONE,
																	colors.accent_text,
																)
															})
															.inner
															.clicked();
													},
												);
											});
										});
								}

								let capabilities = &entry.manifest.capabilities;
								if (entry.enabled || entry.cleanup_pending)
									&& capabilities.contains(&Capability::Storage)
								{
									self.export_storage_button(ui, &id);
								}
								detail_section(
									ui,
									&colors,
									&crate::i18n::translate(
										"extensions-ui-details-modal-capabilities",
									),
									Some(capabilities.len()),
									|ui| {
										if capabilities.is_empty() {
											crate::dialog::hint(
												ui,
												"extensions-ui-details-modal-no-capabilities",
											);
											return;
										}
										for (index, capability) in capabilities.iter().enumerate() {
											if index > 0 {
												ui.add_space(8.0);
												let y = ui.cursor().top();
												ui.painter().hline(
													ui.max_rect().x_range(),
													y,
													egui::Stroke::new(1.0, colors.border),
												);
												ui.add_space(8.0);
											}
											ui.horizontal_top(|ui| {
												ui.spacing_mut().item_spacing.x = 10.0;
												let (icon, _) = ui.allocate_exact_size(
													egui::Vec2::splat(16.0),
													egui::Sense::hover(),
												);
												icons::paint(
													ui.painter(),
													icons::Icon::Lock,
													icon,
													colors.muted,
												);
												ui.add(
													egui::Label::new(
														egui::RichText::new(
															crate::i18n::translate_if_key(
																capability_label(*capability),
															),
														)
														.size(13.0)
														.color(colors.text),
													)
													.wrap(),
												);
											});
										}
									},
								);

								detail_section(
									ui,
									&colors,
									&crate::i18n::translate(
										"extensions-ui-details-modal-information",
									),
									None,
									|ui| {
										egui::Grid::new("plugin-information")
											.num_columns(2)
											.spacing(egui::vec2(20.0, 10.0))
											.min_col_width(110.0)
											.show(ui, |ui| {
												let key = |ui: &mut egui::Ui, label: &str| {
													ui.label(
														egui::RichText::new(
															crate::i18n::translate(label),
														)
														.size(12.5)
														.color(colors.muted),
													);
												};
												let value = |ui: &mut egui::Ui, text: &str| {
													ui.add(
														egui::Label::new(
															egui::RichText::new(text)
																.size(13.0)
																.color(colors.text_strong),
														)
														.truncate(),
													)
													.on_hover_text(text);
												};
												key(ui, "extensions-ui-details-modal-version");
												value(ui, &entry.manifest.version);
												ui.end_row();
												key(ui, "extensions-ui-details-modal-author");
												value(ui, &entry.manifest.author);
												ui.end_row();
												key(ui, "extensions-ui-details-modal-license");
												value(ui, &entry.manifest.license);
												ui.end_row();
												if entry.download_bytes > 0 {
													key(ui, "extensions-ui-details-modal-size");
													value(
														ui,
														&crate::attachments::format_size(
															entry.download_bytes,
														),
													);
													ui.end_row();
												}
												key(ui, "extensions-ui-details-modal-plugin-id");
												value(ui, &id);
												ui.end_row();
												if !entry.sha256.is_empty() {
													key(ui, "extensions-ui-details-modal-checksum");
													ui.add(
														egui::Label::new(
															egui::RichText::new(&entry.sha256)
																.monospace()
																.size(12.0)
																.color(colors.text),
														)
														.truncate(),
													)
													.on_hover_text(&entry.sha256);
													ui.end_row();
												}
												if !entry.manifest.source.is_empty() {
													key(ui, "extensions-ui-details-modal-source");
													let shown = entry
														.manifest
														.source
														.trim_start_matches("https://")
														.trim_end_matches('/');
													ui.hyperlink_to(shown, &entry.manifest.source)
														.on_hover_text(&entry.manifest.source);
													ui.end_row();
												}
											});
									},
								);
							});
					});
					d.footer(|ui| {
						if entry.cleanup_pending {
							if crate::dialog::action(
								ui,
								"extensions-ui-details-modal-retry-cleanup",
								crate::dialog::Action::Danger,
							)
							.clicked()
							{
								*disable = Some(id.clone());
							}
						} else if entry.enabled {
							if crate::dialog::action(
								ui,
								"extensions-ui-details-modal-disable",
								crate::dialog::Action::Danger,
							)
							.clicked()
							{
								*disable = Some(id.clone());
							}
						} else if ui
							.add_enabled_ui(!self.busy, |ui| {
								crate::dialog::action(
									ui,
									"extensions-ui-details-modal-review-enable",
									crate::dialog::Action::Primary,
								)
							})
							.inner
							.clicked()
						{
							*enable = Some(entry.clone());
						}
						settings = configurable
							&& crate::dialog::action(
								ui,
								"extensions-ui-settings-open",
								crate::dialog::Action::Neutral,
							)
							.clicked();
						close |= crate::dialog::action(
							ui,
							"extensions-ui-show-result-close",
							crate::dialog::Action::Neutral,
						)
						.clicked();
					});
				},
				|ui| {
					// State and review sit beside the title as plain facts, not tags.
					ui.spacing_mut().item_spacing.x = 6.0;
					let (state, color) = if entry.cleanup_pending {
						("extensions-ui-card-body-cleanup-pending", colors.warning)
					} else if entry.enabled {
						("extensions-ui-card-body-enabled", colors.positive)
					} else {
						("extensions-ui-status-disabled", colors.muted)
					};
					let (dot, _) =
						ui.allocate_exact_size(egui::Vec2::splat(8.0), egui::Sense::hover());
					ui.painter().circle_filled(dot.center(), 4.0, color);
					ui.label(
						egui::RichText::new(crate::i18n::translate(state))
							.size(13.0)
							.color(colors.text_strong),
					);
					ui.label(egui::RichText::new("·").size(13.0).color(colors.muted));
					let (icon, color, review) = if entry.reviewed {
						(
							icons::Icon::Verified,
							colors.positive,
							"extensions-ui-consent-modal-reviewed",
						)
					} else {
						(
							icons::Icon::ShieldWarning,
							colors.warning,
							"extensions-ui-consent-modal-unreviewed",
						)
					};
					let (rect, _) =
						ui.allocate_exact_size(egui::Vec2::splat(15.0), egui::Sense::hover());
					icons::paint(ui.painter(), icon, rect, color);
					ui.label(
						egui::RichText::new(crate::i18n::translate(review))
							.size(13.0)
							.color(colors.text_strong),
					);
					// Fill the toolbar so the close control stays at the dialog's edge.
					ui.add_space(ui.available_width());
				},
			);
		if update {
			let mut next = entry.clone();
			if let Some(manifest) = &entry.update_manifest {
				next.manifest = manifest.clone();
				next.reviewed = true;
			}
			*enable = Some(next);
		}
		if settings {
			self.pending_settings = Some(id.clone());
		}
		if close || response.close || enable.is_some() || disable.is_some() || settings {
			self.details = None;
		}
	}
	fn card_body(
		&mut self,
		ui: &mut egui::Ui,
		colors: &design::Palette,
		entry: &ExtensionEntry,
		enable: &mut Option<ExtensionEntry>,
		disable: &mut Option<String>,
	) {
		let active = self.active_theme.as_deref() == Some(entry.manifest.id.as_str());
		let mut update_requested = false;
		if self.themes {
			// Name with the status chip or update link at the right edge.
			ui.horizontal(|ui| {
				ui.spacing_mut().interact_size.y = 20.0;
				ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
					if entry.cleanup_pending {
						badge(
							ui,
							&crate::i18n::translate("extensions-ui-card-body-cleanup-pending"),
							colors.warning,
							design::mix(colors.raised, colors.warning, 0.16),
						);
					} else if entry.enabled && active {
						badge(
							ui,
							&crate::i18n::translate("extensions-ui-card-body-active"),
							colors.accent_text,
							colors.accent,
						);
					} else if entry.enabled && entry.update_available {
						update_requested = ui
							.add_enabled(
								!self.busy,
								egui::Button::new(
									egui::RichText::new(crate::i18n::translate(
										"extensions-ui-card-body-update",
									))
									.size(11.5)
									.color(colors.accent),
								)
								.frame(false),
							)
							.on_hover_text(crate::i18n::translate(
								"extensions-ui-card-body-review-the-new-release-before-it-replaces-this-version",
							))
							.clicked();
					}
					ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
						ui.add(
							egui::Label::new(
								design::semibold(ui, &entry.manifest.name, 16.0)
									.color(colors.text_strong),
							)
							.truncate(),
						);
					});
				});
			});
			ui.spacing_mut().item_spacing.y = 2.0;
			// Creator line; the destructive verb stays quiet at the right instead of
			// competing with the footer buttons.
			ui.horizontal(|ui| {
				ui.spacing_mut().interact_size.y = 18.0;
				ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
					if entry.enabled
						&& !entry.cleanup_pending
						&& ui
							.add_enabled_ui(!self.busy, |ui| {
								quiet_action(
									ui,
									"extensions-ui-card-body-remove",
									colors.muted,
									colors.danger,
								)
							})
							.inner
							.on_hover_text(crate::i18n::translate(
								"extensions-ui-card-body-remove-this-theme-and-delete-its-local-data",
							))
							.clicked()
					{
						*disable = Some(entry.manifest.id.clone());
					}
					ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
						ui.add(
							egui::Label::new(
								egui::RichText::new(format!(
									"{} {}",
									crate::i18n::translate("extensions-ui-card-body-by"),
									entry.manifest.author
								))
								.size(12.0)
								.color(colors.muted),
							)
							.truncate(),
						)
						.on_hover_text(&entry.manifest.author);
					});
				});
			});
		} else {
			ui.horizontal(|ui| {
				ui.label(design::eyebrow(
					ui,
					crate::i18n::translate("extensions-ui-card-body-plugin"),
					colors.muted,
				));
				ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
					ui.spacing_mut().item_spacing.x = 6.0;
					if entry.cleanup_pending {
						badge(
							ui,
							&crate::i18n::translate("extensions-ui-card-body-cleanup-pending"),
							colors.warning,
							design::mix(colors.raised, colors.warning, 0.16),
						);
					} else if entry.enabled {
						badge(
							ui,
							&crate::i18n::translate("extensions-ui-card-body-enabled"),
							colors.positive,
							design::mix(colors.raised, colors.positive, 0.16),
						);
						if entry.update_available {
							badge(
								ui,
								&crate::i18n::translate("extensions-ui-card-body-update"),
								colors.accent,
								design::mix(colors.raised, colors.accent, 0.2),
							);
						}
					}
				});
			});
			ui.add(
				egui::Label::new(
					design::semibold(ui, &entry.manifest.name, 17.0).color(colors.text_strong),
				)
				.truncate(),
			);
			ui.spacing_mut().item_spacing.y = 2.0;
			ui.add(
				egui::Label::new(
					egui::RichText::new(format!(
						"{} {}",
						crate::i18n::translate("extensions-ui-card-body-by"),
						entry.manifest.author
					))
					.size(12.0)
					.color(colors.muted),
				)
				.truncate(),
			)
			.on_hover_text(&entry.manifest.author);
			ui.spacing_mut().item_spacing.y = 8.0;
			let description = if entry.description.is_empty() {
				"Add a new tool to your conversations."
			} else {
				&entry.description
			};
			ui.allocate_ui(egui::vec2(ui.available_width(), 36.0), |ui| {
				let mut text = egui::text::LayoutJob::simple(
					description.into(),
					egui::FontId::proportional(13.0),
					colors.text,
					ui.available_width(),
				);
				text.wrap.max_rows = 2;
				ui.label(text);
			});
		}
		let body_height = if self.themes {
			theme_card_body(ui)
		} else {
			CARD_BODY
		};
		// The footer row is at least a control tall.
		let footer = ui.min_rect().top() + body_height
			- 24.0
			- FOOTER_HEIGHT.max(ui.spacing().interact_size.y);
		ui.add_space((footer - ui.cursor().top()).max(0.0));
		let neutral = design::mix(colors.raised, colors.text, 0.1);
		let outline = egui::Stroke::new(1.0, colors.border);
		ui.horizontal(|ui| {
			ui.spacing_mut().item_spacing.x = 8.0;
			if entry.cleanup_pending {
				if card_button(
					ui,
					"Retry cleanup",
					egui::vec2(ui.available_width(), FOOTER_HEIGHT),
					neutral,
					outline,
					colors.text_strong,
				)
				.on_hover_text(crate::i18n::translate(
					"extensions-ui-card-body-finish-removing-this-extension-and-its-local-data",
				))
				.clicked()
				{
					*disable = Some(entry.manifest.id.clone());
				}
				return;
			}
			if !entry.enabled {
				// Catalog themes can still be opened as a copy in the editor before installing.
				let customizable = self.themes && entry.theme_preview.is_some();
				let split = customizable || !self.themes;
				let width = if split {
					((ui.available_width() - 8.0) / 2.0).max(1.0)
				} else {
					ui.available_width().max(1.0)
				};
				if ui
					.add_enabled_ui(!self.busy, |ui| {
						card_button(
							ui,
							if self.themes {
								"Install theme"
							} else {
								"Review & enable"
							},
							egui::vec2(width, FOOTER_HEIGHT),
							if self.themes { neutral } else { colors.accent },
							if self.themes {
								outline
							} else {
								egui::Stroke::NONE
							},
							if self.themes {
								colors.text_strong
							} else {
								colors.accent_text
							},
						)
					})
					.inner
					.clicked()
				{
					*enable = Some(entry.clone());
				}
				if !self.themes
					&& card_button(
						ui,
						"extensions-ui-card-body-details",
						egui::vec2(width, FOOTER_HEIGHT),
						neutral,
						outline,
						colors.text_strong,
					)
					.clicked()
				{
					self.open_details(&entry.manifest.id);
				}
				if customizable
					&& ui
						.add_enabled_ui(!self.busy && self.theme_editor.is_none(), |ui| {
							card_button(
								ui,
								"extensions-ui-theme-preview-bar-customize",
								egui::vec2(ui.available_width().max(1.0), FOOTER_HEIGHT),
								colors.raised,
								outline,
								colors.text_strong,
							)
						})
						.inner
						.clicked()
				{
					self.queue(
						ui.ctx(),
						ExtensionRequest::EditTheme {
							id: entry.manifest.id.clone(),
							preview: false,
						},
					);
				}
				return;
			}
			if self.themes {
				// Apply first, customize second; both share the footer as equal halves.
				let customizable = entry.theme_preview.is_some();
				if !active {
					let width = if customizable {
						((ui.available_width() - 8.0) / 2.0).max(1.0)
					} else {
						ui.available_width().max(1.0)
					};
					if ui
						.add_enabled_ui(!self.busy, |ui| {
							card_button(
								ui,
								"Use theme",
								egui::vec2(width, FOOTER_HEIGHT),
								colors.accent,
								egui::Stroke::NONE,
								colors.accent_text,
							)
						})
						.inner
						.on_hover_text(crate::i18n::translate(
							"extensions-ui-card-body-apply-this-installed-theme-to-the-app",
						))
						.clicked()
					{
						self.queue(
							ui.ctx(),
							ExtensionRequest::SelectTheme {
								id: Some(entry.manifest.id.clone()),
							},
						);
					}
				}
				if customizable
					&& ui
						.add_enabled_ui(!self.busy && self.theme_editor.is_none(), |ui| {
							card_button(
								ui,
								if entry.local_theme {
									"Edit theme"
								} else {
									"extensions-ui-theme-preview-bar-customize"
								},
								egui::vec2(ui.available_width().max(1.0), FOOTER_HEIGHT),
								if active { neutral } else { colors.raised },
								outline,
								colors.text_strong,
							)
						})
						.inner
						.clicked()
				{
					self.queue(
						ui.ctx(),
						ExtensionRequest::EditTheme {
							id: entry.manifest.id.clone(),
							preview: false,
						},
					);
				}
				if update_requested {
					let mut update = entry.clone();
					if let Some(manifest) = &entry.update_manifest {
						update.manifest = manifest.clone();
						update.reviewed = true;
					}
					*enable = Some(update);
				}
				return;
			}
			let count = 2 + usize::from(entry.update_available);
			let each = ((ui.available_width() - 8.0 * (count - 1) as f32) / count as f32).max(1.0);
			if entry.update_available
				&& ui
					.add_enabled_ui(!self.busy, |ui| {
						card_button(
							ui,
							"extensions-ui-card-body-update",
							egui::vec2(each, FOOTER_HEIGHT),
							colors.accent,
							egui::Stroke::NONE,
							colors.accent_text,
						)
						.on_hover_text(crate::i18n::translate(
							"extensions-ui-card-body-review-the-new-release-before-it-replaces-this-version",
						))
					})
					.inner
					.clicked()
			{
				let mut update = entry.clone();
				if let Some(manifest) = &entry.update_manifest {
					update.manifest = manifest.clone();
					update.reviewed = true;
				}
				*enable = Some(update);
			}
			if card_button(
				ui,
				"extensions-ui-card-body-details",
				egui::vec2(each, FOOTER_HEIGHT),
				neutral,
				outline,
				colors.text_strong,
			)
			.clicked()
			{
				self.open_details(&entry.manifest.id);
			}
			if card_button(
				ui,
				"Disable",
				egui::vec2(ui.available_width().max(1.0), FOOTER_HEIGHT),
				neutral,
				outline,
				colors.text_strong,
			)
			.on_hover_text(crate::i18n::translate(
				"extensions-ui-card-body-removes-this-extension-and-deletes-its-local-data",
			))
			.clicked()
			{
				*disable = Some(entry.manifest.id.clone());
			}
		});
	}
	fn consent_modal(&mut self, ctx: &egui::Context, colors: &design::Palette) {
		let Some(mut consent) = self.consent.take() else {
			return;
		};
		let mut close = false;
		let entry = consent.entry.clone();
		let theme = entry.manifest.kind == ExtensionKind::Theme;
		let capabilities = &entry.manifest.capabilities;
		let response = crate::dialog::Dialog::new(
			"extension-consent",
			crate::i18n::translate_if_key(if theme {
				"extensions-ui-consent-modal-enable-this-theme"
			} else {
				"extensions-ui-consent-modal-enable-this-extension"
			}),
		)
		.subtitle(crate::i18n::translate(
			"extensions-ui-consent-modal-everything-it-may-touch-is-listed-below",
		))
		.width(500.0)
		.show(ctx, |d| {
			d.scroll(260.0, |ui| {
				ui.set_width(ui.available_width());
				ui.spacing_mut().item_spacing.y = 0.0;

				// Who made it and what it is, as plain lines instead of a row of pills.
				ui.horizontal_top(|ui| {
					ui.spacing_mut().item_spacing.x = 14.0;
					if theme && entry.theme_preview.is_some() {
						let (rect, _) =
							ui.allocate_exact_size(egui::vec2(96.0, 54.0), egui::Sense::hover());
						draw_native_preview(ui, rect, &entry, egui::CornerRadius::same(8));
					} else {
						let (rect, _) =
							ui.allocate_exact_size(egui::Vec2::splat(52.0), egui::Sense::hover());
						paint_plugin_icon(ui, rect, &entry, colors, false);
					}
					ui.vertical(|ui| {
						ui.spacing_mut().item_spacing.y = 4.0;
						// Wrapped rows take this height when created; keep the meta lines tight.
						ui.spacing_mut().interact_size.y = 18.0;
						ui.add(
							egui::Label::new(
								design::semibold(ui, &entry.manifest.name, 17.0)
									.color(colors.text_strong),
							)
							.truncate(),
						);
						ui.horizontal_wrapped(|ui| {
							ui.spacing_mut().item_spacing = egui::vec2(6.0, 2.0);
							let (icon, color, review) = if entry.reviewed {
								(
									icons::Icon::Verified,
									colors.positive,
									"extensions-ui-consent-modal-reviewed",
								)
							} else {
								(
									icons::Icon::ShieldWarning,
									colors.warning,
									"extensions-ui-consent-modal-unreviewed",
								)
							};
							let (rect, _) =
								ui.allocate_exact_size(egui::Vec2::splat(14.0), egui::Sense::hover());
							icons::paint(ui.painter(), icon, rect, color);
							ui.label(
								egui::RichText::new(crate::i18n::translate(review))
									.size(12.5)
									.color(colors.text_strong),
							);
							let muted = |ui: &mut egui::Ui, text: String| {
								ui.label(egui::RichText::new(text).size(12.5).color(colors.muted));
							};
							muted(ui, "·".into());
							muted(
								ui,
								format!(
									"{} {}",
									crate::i18n::translate("extensions-ui-consent-modal-by"),
									entry.manifest.author
								),
							);
							muted(ui, "·".into());
							muted(ui, format!("v{}", entry.manifest.version));
						});
						ui.horizontal_wrapped(|ui| {
							ui.spacing_mut().item_spacing = egui::vec2(6.0, 2.0);
							let muted = |ui: &mut egui::Ui, text: String| {
								ui.label(egui::RichText::new(text).size(12.5).color(colors.muted));
							};
							muted(ui, entry.manifest.license.clone());
							if entry.download_bytes > 0 {
								muted(ui, "·".into());
								muted(ui, crate::attachments::format_size(entry.download_bytes));
							}
							if !entry.manifest.source.is_empty() {
								muted(ui, "·".into());
								ui.hyperlink_to(
									egui::RichText::new(crate::i18n::translate(
										"extensions-ui-consent-modal-view-source",
									))
									.size(12.5),
									&entry.manifest.source,
								)
								.on_hover_text(&entry.manifest.source);
							}
						});
					});
				});

				if !entry.reviewed {
					ui.add_space(16.0);
					egui::Frame::new()
						.fill(design::mix(colors.chat, colors.warning, 0.1))
						.stroke(egui::Stroke::new(
							1.0,
							design::mix(colors.border, colors.warning, 0.45),
						))
						.corner_radius(10)
						.inner_margin(egui::Margin::symmetric(14, 12))
						.show(ui, |ui| {
							ui.set_width(ui.available_width());
							ui.horizontal_top(|ui| {
								ui.spacing_mut().item_spacing.x = 10.0;
								let (rect, _) = ui
									.allocate_exact_size(egui::Vec2::splat(18.0), egui::Sense::hover());
								icons::paint(
									ui.painter(),
									icons::Icon::ShieldWarning,
									rect,
									colors.warning,
								);
								ui.add(
									egui::Label::new(
										egui::RichText::new(crate::i18n::translate(
											"extensions-ui-consent-modal-unreviewed-package-its-source-has-not-been-reviewed-for-the",
										))
										.size(13.0)
										.color(colors.text_strong),
									)
									.wrap(),
								);
							});
						});
				}

				ui.add_space(22.0);
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing.x = 8.0;
					ui.label(
						design::semibold(
							ui,
							crate::i18n::translate("extensions-ui-details-modal-capabilities"),
							14.0,
						)
						.color(colors.text_strong),
					);
					if !capabilities.is_empty() {
						badge(
							ui,
							&capabilities.len().to_string(),
							colors.muted,
							design::mix(colors.raised, colors.text, 0.08),
						);
					}
				});
				ui.add_space(8.0);
				egui::Frame::new()
					.fill(colors.raised)
					.stroke(egui::Stroke::new(1.0, colors.border))
					.corner_radius(10)
					.inner_margin(egui::Margin::symmetric(14, 4))
					.show(ui, |ui| {
						ui.set_width(ui.available_width());
						if capabilities.is_empty() {
							ui.add_space(8.0);
							ui.horizontal_top(|ui| {
								ui.spacing_mut().item_spacing.x = 10.0;
								let (rect, _) = ui
									.allocate_exact_size(egui::Vec2::splat(16.0), egui::Sense::hover());
								icons::paint(ui.painter(), icons::Icon::Check, rect, colors.positive);
								ui.add(
									egui::Label::new(
										egui::RichText::new(crate::i18n::translate(
											"extensions-ui-consent-modal-no-access-to-conversations-or-composer-text",
										))
										.size(13.0)
										.color(colors.text),
									)
									.wrap(),
								);
							});
							ui.add_space(8.0);
							return;
						}
						for (index, capability) in capabilities.iter().enumerate() {
							if index > 0 {
								ui.painter().hline(
									ui.max_rect().x_range(),
									ui.cursor().top(),
									egui::Stroke::new(1.0, colors.border),
								);
							}
							let mut granted = consent.grants.contains(capability);
							if permission_row(ui, colors, &crate::i18n::translate_if_key(capability_label(*capability)), &mut granted) {
								if granted {
									consent.grants.push(*capability);
								} else {
									consent.grants.retain(|grant| grant != capability);
								}
							}
						}
					});
				ui.add_space(12.0);
				ui.add(
					egui::Label::new(
						egui::RichText::new(crate::i18n::translate(
							"extensions-ui-consent-modal-disabling-removes-the-extension-and-its-local-data-re-enabling",
						))
						.size(12.0)
						.color(colors.muted),
					)
					.wrap(),
				);
			});
			d.footer(|ui| {
				let granted = capabilities
					.iter()
					.filter(|capability| consent.grants.contains(capability))
					.count();
				let ready = granted == capabilities.len();
				let enable = ui
					.add_enabled_ui(ready && !self.busy, |ui| {
						crate::dialog::action(
							ui,
							"extensions-ui-consent-modal-enable",
							crate::dialog::Action::Primary,
						)
					})
					.inner;
				if !ready {
					enable.on_hover_text(crate::i18n::translate(
						"extensions-ui-consent-modal-allow-every-listed-permission-to-continue",
					));
				} else if enable.clicked() {
					self.queue(
						ctx,
						ExtensionRequest::Enable {
							id: entry.manifest.id.clone(),
							grants: consent.grants.clone(),
							sha256: entry.sha256.clone(),
							reviewed: entry.reviewed,
						},
					);
					close = true;
				}
				close |= crate::dialog::action(
					ui,
					"extensions-ui-consent-modal-cancel",
					crate::dialog::Action::Neutral,
				)
				.clicked();
				if !capabilities.is_empty() {
					// The footer lays out from the right, so this lands at its left edge.
					ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
						ui.label(
							egui::RichText::new(crate::i18n::translate_args(
								"extensions-ui-consent-modal-allowed-count",
								&[
									("granted", &granted.to_string()),
									("total", &capabilities.len().to_string()),
								],
							))
							.size(12.5)
							.color(if ready { colors.positive } else { colors.muted }),
						);
					});
				}
			});
		});
		if !close && !response.close {
			self.consent = Some(consent);
		}
	}
	pub(crate) fn reset_theme_shortcut(&mut self, ctx: &egui::Context) {
		if ctx.input_mut(|input| {
			input.consume_key(
				egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
				egui::Key::F12,
			)
		}) {
			self.reset_theme(ctx);
		}
	}
	pub(crate) fn reset_theme(&mut self, ctx: &egui::Context) {
		self.stop_theme_preview(ctx);
		self.theme_editor = None;
		design::set_background_image(ctx, None);
		let disable: Vec<_> = self
			.entries
			.iter()
			.filter(|entry| {
				(entry.enabled || entry.cleanup_pending)
					&& (entry.cleanup_pending
						|| (entry.manifest.kind == ExtensionKind::Plugin
							&& entry
								.manifest
								.capabilities
								.contains(&Capability::Appearance)))
			})
			.map(|entry| entry.manifest.id.clone())
			.collect();
		design::set_extension_theme(None);
		design::apply(ctx);
		if self.active_theme.is_some() {
			self.queue(ctx, ExtensionRequest::SelectTheme { id: None });
		}
		for id in disable {
			self.queue(ctx, ExtensionRequest::Disable { id });
		}
	}
	/// Shows the result window of the last foreground plugin action: its panel, proposed draft
	/// replacement and host effects, each applied only after the user confirms.
	/// The settings dialog while its page loads, failed to load, or when the plugin has only
	/// Serein's own placement option.
	fn settings_shell(&mut self, ctx: &egui::Context, state: &State) {
		let Some(view) = self.settings_view.as_ref() else {
			return;
		};
		let Some(entry) = self
			.entries
			.iter()
			.find(|entry| entry.manifest.id == view.id && entry.enabled && !entry.cleanup_pending)
			.cloned()
		else {
			self.settings_view = None;
			return;
		};
		let (page, loading, failed) = (view.page.clone(), view.loading, view.failed);
		let pages = settings_pages(&entry.manifest);
		let groupable = plugin_groupable(&entry.manifest);
		let colors = design::palette_for(ctx);
		let mut choice = None;
		let mut retry = false;
		let mut close = false;
		let response = crate::dialog::Dialog::new(
			"extension-settings",
			crate::i18n::translate_args(
				"extensions-ui-settings-title",
				&[("name", &entry.manifest.name)],
			),
		)
		.subtitle(format!(
			"{} {} · v{}",
			crate::i18n::translate("extensions-ui-card-body-by"),
			entry.manifest.author,
			entry.manifest.version
		))
		.width(520.0)
		.show(ctx, |d| {
			d.scroll(200.0, |ui| {
				ui.spacing_mut().item_spacing.y = 10.0;
				if pages.len() > 1 {
					choice = settings_tabs(ui, &colors, &pages, page.as_deref());
					ui.add_space(4.0);
				}
				if loading {
					ui.horizontal(|ui| {
						ui.spacing_mut().item_spacing.x = 10.0;
						ui.add(egui::Spinner::new().size(16.0).color(colors.muted));
						ui.label(
							egui::RichText::new(crate::i18n::translate(
								"extensions-ui-settings-loading",
							))
							.size(13.0)
							.color(colors.muted),
						);
					});
				} else if failed {
					crate::dialog::notice(
						ui,
						crate::dialog::Level::Error,
						&crate::i18n::translate("extensions-ui-settings-failed"),
					);
					retry = page.is_some()
						&& ui
							.add_enabled(
								!self.busy,
								egui::Button::new(crate::i18n::translate(
									"extensions-ui-settings-retry",
								)),
							)
							.clicked();
				} else if page.is_none() && !groupable {
					crate::dialog::hint(ui, "extensions-ui-details-modal-no-panel-actions");
				}
				if groupable {
					self.placement_section(ui, &colors, &entry.manifest.id);
				}
			});
			d.footer(|ui| {
				close = crate::dialog::action(
					ui,
					"extensions-ui-show-result-close",
					crate::dialog::Action::Neutral,
				)
				.clicked();
			});
		});
		if close || response.close {
			self.settings_view = None;
		} else if let Some(page) = choice.or(if retry { page } else { None }) {
			self.load_settings_page(ctx, state, page);
		}
	}
	/// Serein's own option for where the plugin's entries appear.
	fn placement_section(&mut self, ui: &mut egui::Ui, colors: &design::Palette, id: &str) {
		ui.add_space(14.0);
		ui.label(
			design::semibold(
				ui,
				crate::i18n::translate("extensions-ui-settings-placement"),
				14.0,
			)
			.color(colors.text_strong),
		);
		ui.add_space(6.0);
		egui::Frame::new()
			.fill(colors.raised)
			.stroke(egui::Stroke::new(1.0, colors.border))
			.corner_radius(10)
			.inner_margin(egui::Margin::symmetric(14, 2))
			.show(ui, |ui| {
				ui.set_width(ui.available_width());
				let mut loose = !self.grouped.contains(id);
				if design::switch(
					ui,
					"extensions-ui-card-body-ungrouped",
					Some("extensions-ui-card-body-ungrouped-hint"),
					&mut loose,
				)
				.changed()
				{
					if loose {
						self.grouped.remove(id);
					} else {
						self.keep_grouped(id.to_owned());
					}
					self.rebuild_actions();
				}
			});
	}
	pub(crate) fn show_result(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		changes: &mut Vec<Id>,
		editing: bool,
		avatars: &mut crate::avatars::Avatars,
		activity_status: (&str, bool),
	) -> Option<crate::extension_app::ConfirmedEffect> {
		if let Some(message) = self.error.take() {
			let mut dismissed = false;
			let response = crate::dialog::Dialog::new(
				"extension-error",
				crate::i18n::translate("extensions-ui-show-result-extension-error"),
			)
			.width(400.0)
			.show(ctx, |d| {
				d.content(|ui| {
					crate::dialog::notice(ui, crate::dialog::Level::Error, &message);
				});
				d.footer(|ui| {
					dismissed = crate::dialog::action(
						ui,
						"extensions-ui-show-result-dismiss",
						crate::dialog::Action::Primary,
					)
					.clicked();
				});
			});
			if !dismissed && !response.close {
				self.error = Some(message);
			}
		}
		let Some(mut result) = self.result.take() else {
			self.settings_shell(ctx, state);
			return None;
		};
		if !result.context.is_current(state) {
			self.notify(
				design::Level::Warning,
				"Result discarded because the conversation or draft changed.",
			);
			return None;
		}
		let mut applied = false;
		let mut confirmed = None;
		let mut action = None;
		let title = self
			.entries
			.iter()
			.find(|entry| entry.manifest.id == result.id)
			.map_or("Extension tool", |entry| entry.manifest.name.as_str())
			.to_owned();
		let rich = self.entries.iter().any(|entry| {
			entry.manifest.id == result.id
				&& entry
					.manifest
					.capabilities
					.contains(&Capability::RichPresence)
		});
		let mut close = false;
		// Inside a plugin's settings dialog the same panel renders with its pages as tabs and
		// Serein's own placement option below.
		let settings = self
			.settings_view
			.as_ref()
			.filter(|view| view.id == result.id)
			.map(|view| view.page.clone());
		let manifest = self
			.entries
			.iter()
			.find(|entry| entry.manifest.id == result.id)
			.map(|entry| entry.manifest.clone());
		let pages = manifest.as_ref().map(settings_pages).unwrap_or_default();
		let groupable = manifest.as_ref().is_some_and(plugin_groupable);
		let mut page_choice = None;
		let colors = design::palette_for(ctx);
		let response = crate::dialog::Dialog::new(
			if settings.is_some() {
				"extension-settings"
			} else {
				"extension-result"
			},
			if settings.is_some() {
				crate::i18n::translate_args("extensions-ui-settings-title", &[("name", &title)])
			} else {
				title.clone()
			},
		)
		.subtitle(match (&settings, &manifest) {
			(Some(_), Some(manifest)) => format!(
				"{} {} · v{}",
				crate::i18n::translate("extensions-ui-card-body-by"),
				manifest.author,
				manifest.version
			),
			_ if rich => "Create your activity, preview it, then apply when ready.".into(),
			_ => crate::i18n::translate(
				"extensions-ui-show-result-review-the-result-app-actions-and-draft-changes-need-your",
			),
		})
		.width(if rich { 820.0 } else { 520.0 })
		.show(ctx, |d| {
			d.scroll(if rich { 200.0 } else { 240.0 }, |ui| {
				if let Some(page) = &settings
					&& pages.len() > 1
				{
					page_choice = settings_tabs(ui, &colors, &pages, page.as_deref());
					ui.add_space(14.0);
				}
				if let Some(replacement) = &result.output.replacement {
					crate::dialog::label(ui, "extensions-ui-show-result-proposed-composer-text");
					let colors = crate::design::palette(ui);
					egui::Frame::new()
						.fill(colors.base)
						.stroke(egui::Stroke::new(1.0, colors.border))
						.corner_radius(8)
						.inner_margin(egui::Margin::symmetric(12, 10))
						.show(ui, |ui| {
							ui.set_width(ui.available_width());
							ui.add(egui::Label::new(replacement).wrap());
						});
					ui.add_space(10.0);
				}
				if let Some(effect) = result.output.effects.first() {
					crate::dialog::label(ui, "extensions-ui-show-result-proposed-app-action");
					ui.add(
						egui::Label::new(crate::extension_app::effect_description(effect)).wrap(),
					);
					ui.add_space(10.0);
				}
				if rich {
					ui.add_enabled_ui(!self.busy, |ui| {
						crate::rich_presence::editor(
							ui,
							&result.output.panel,
							&mut result.values,
							&mut action,
							avatars,
							state,
							activity_status,
						);
					});
					return;
				}
				render_elements(ui, &result.output.panel, &mut result.values, &mut action);
				if manifest
					.as_ref()
					.is_some_and(|m| m.capabilities.contains(&Capability::Storage))
				{
					self.export_storage_button(ui, &result.id);
				}
				if settings.is_some() && groupable {
					self.placement_section(ui, &colors, &result.id);
				}
			});
			d.footer(|ui| {
				if rich {
					crate::rich_presence::actions(ui, &result.output.panel, &mut action, self.busy);
				}
				if let Some(effect) = result.output.effects.first()
					&& crate::dialog::action(
						ui,
						crate::extension_app::effect_button(effect),
						crate::dialog::Action::Primary,
					)
					.clicked()
				{
					confirmed = Some(crate::extension_app::ConfirmedEffect {
						plugin: result.id.clone(),
						context: result.context.clone(),
						effect: effect.clone(),
					});
					applied = true;
				}
				if let Some(replacement) = result.output.replacement.clone() {
					ui.add_enabled_ui(!editing && result.context.draft.is_some(), |ui| {
						if crate::dialog::action(
							ui,
							"extensions-ui-show-result-apply-to-draft",
							crate::dialog::Action::Primary,
						)
						.clicked()
						{
							if apply_proposal(state, &result.context, &replacement) {
								if let Some(channel) = state.selected {
									changes.push(channel);
								}
								applied = true;
							} else {
								self.notify(
									design::Level::Warning,
									"The draft changed or the proposal exceeds the draft limit.",
								);
							}
						}
					});
				}
				close |= crate::dialog::action(
					ui,
					"extensions-ui-show-result-close",
					crate::dialog::Action::Neutral,
				)
				.clicked();
			});
		});
		if let Some(action) = action {
			self.queue(
				ctx,
				ExtensionRequest::Invoke {
					id: result.id.clone(),
					invocation: result_invocation(&result, action),
					context: result.context.clone(),
				},
			);
		}
		if let Some(page) = settings {
			if close || response.close {
				self.settings_view = None;
			} else if let Some(choice) = page_choice {
				self.load_settings_page(ctx, state, choice);
			} else if applied {
				// An applied change reloads the page so it shows what is now in effect.
				if let Some(page) = page {
					self.load_settings_page(ctx, state, page);
				}
			} else {
				self.result = Some(result);
			}
			return confirmed;
		}
		if !close && !response.close && !applied {
			self.result = Some(result);
		}
		confirmed
	}
}
/// Approximate heap and inline bytes a queued request holds, for the queue's memory budget.
fn request_bytes(request: &ExtensionRequest) -> usize {
	std::mem::size_of_val(request)
		+ match request {
			ExtensionRequest::PickThemeImage => 0,
			ExtensionRequest::PickThemeCover => 0,
			ExtensionRequest::EditTheme { id, .. } => id.len(),
			ExtensionRequest::SaveTheme { package } | ExtensionRequest::ExportTheme { package } => {
				package.background_image.len()
					+ package.cover_image.len()
					+ package.wasm.len()
					+ 16384
			}
			ExtensionRequest::PreviewTheme { theme, image } => {
				usize::from(theme.is_some()) * 16384
					+ image.as_ref().map_or(0, |image| image.pixels().len() * 4)
			}
			ExtensionRequest::RefreshCatalog | ExtensionRequest::Import => 0,
			ExtensionRequest::SelectTheme { id } => id.as_ref().map_or(0, String::len),
			ExtensionRequest::Enable {
				id, sha256, grants, ..
			} => id.len() + sha256.len() + grants.len() * std::mem::size_of::<Capability>(),
			ExtensionRequest::ExportStorage { id }
			| ExtensionRequest::Disable { id }
			| ExtensionRequest::Preview { id } => id.len(),
			ExtensionRequest::Invoke {
				id,
				invocation,
				context,
			} => {
				id.len()
					+ invocation.action.len()
					+ invocation.selected_media_bytes()
					+ invocation.app.as_ref().map_or(0, |app| {
						std::mem::size_of::<extensions::AppSnapshot>()
							+ app.bytes().unwrap_or(4 * extensions::MAX_IO_BYTES)
					})
					+ invocation.message_event.as_ref().map_or(0, |event| {
						std::mem::size_of::<extensions::MessageEvent>()
							+ event.channel_id.len()
							+ event.message_id.len()
							+ event.author_id.as_ref().map_or(0, String::len)
							+ event.content.as_ref().map_or(0, String::len)
					})
					+ [
						&invocation.selected_message,
						&invocation.composer,
						&invocation.storage,
						&context.draft,
					]
					.into_iter()
					.flatten()
					.map(String::len)
					.sum::<usize>()
					+ invocation
						.selected_message_ref
						.as_ref()
						.map_or(0, |reference| reference.bytes())
					+ invocation
						.menu_target
						.as_ref()
						.map_or(0, |target| target.bytes())
					+ invocation
						.values
						.iter()
						.map(|(key, value)| key.len() + value.len())
						.sum::<usize>()
			}
			ExtensionRequest::ActionResult {
				id,
				result,
				context,
			} => id.len() + result.request_id.len() + context.draft.as_ref().map_or(0, String::len),
		}
}

/// Draw a small native conversation using the package's real palette, without image IO.
fn draw_native_preview(
	ui: &egui::Ui,
	rect: egui::Rect,
	entry: &ExtensionEntry,
	radius: egui::CornerRadius,
) {
	let colors = entry.theme_preview.as_ref().map_or_else(
		|| design::palette(ui),
		|theme| design::theme_preview_palette(ui, theme),
	);
	let painter = ui.painter().with_clip_rect(rect);
	let at = |x: f32, y: f32| rect.min + egui::vec2(rect.width() * x, rect.height() * y);
	let panel = |x, y, w, h, color| {
		painter.rect_filled(
			egui::Rect::from_min_max(at(x, y), at(x + w, y + h)),
			3,
			color,
		);
	};
	let plate = |x: f32, y: f32, w: f32, h: f32, color, radius: egui::CornerRadius| {
		painter.rect_filled(
			egui::Rect::from_min_max(at(x, y), at(x + w, y + h)),
			radius,
			color,
		);
	};
	// Only the outer plates carry the card's rounding so the preview can sit flush.
	plate(0.0, 0.0, 1.0, 1.0, colors.base, radius);
	panel(0.08, 0.0, 0.22, 1.0, colors.sidebar);
	plate(
		0.30,
		0.0,
		0.70,
		1.0,
		colors.chat,
		egui::CornerRadius {
			nw: 0,
			ne: radius.ne,
			sw: 0,
			se: radius.se,
		},
	);
	// Below thumbnail width the glyphs would collide, so the layout reads as bars alone.
	let labelled = rect.width() >= 150.0;
	let font = egui::FontId::proportional((rect.width() / 29.0).clamp(9.0, 20.0));
	if labelled {
		painter.text(
			at(0.35, 0.09),
			egui::Align2::LEFT_CENTER,
			"# general",
			font.clone(),
			colors.text_strong,
		);
	} else {
		panel(0.35, 0.07, 0.22, 0.04, colors.text_strong);
	}
	for i in 0..3 {
		let y = 0.25 + i as f32 * 0.20;
		painter.circle_filled(at(0.355, y), rect.height() * 0.035, colors.accent);
		if labelled && rect.width() >= 500.0 {
			painter.text(
				at(0.41, y),
				egui::Align2::LEFT_CENTER,
				["Robin", "Alex", "You"][i],
				font.clone(),
				colors.text_strong,
			);
		} else {
			panel(0.41, y - 0.015, 0.18, 0.035, colors.text_strong);
		}
		panel(
			0.41,
			y + 0.06,
			if i == 1 { 0.42 } else { 0.31 },
			0.025,
			colors.muted,
		);
		panel(0.025, y, 0.025, 0.05, colors.accent);
		panel(0.115, y, 0.14, 0.025, colors.muted);
	}
	panel(0.33, 0.86, 0.64, 0.09, colors.raised);
	panel(0.89, 0.88, 0.05, 0.05, colors.accent);
}

/// Body height of a theme card: its name and creator rows are each a control tall, above the
/// footer button and 12px padding top and bottom.
fn theme_card_body(ui: &egui::Ui) -> f32 {
	let control = ui.spacing().interact_size.y;
	2.0 * control + 8.0 + FOOTER_HEIGHT.max(control) + 24.0
}

/// Placeholder catalog cards on the grid of [`ExtensionUi::settings`], each `cell` in size:
/// its preview area, the body text of a plugin or theme card and the footer button.
fn catalog_placeholder(
	ui: &mut egui::Ui,
	themes: bool,
	(columns, rows): (usize, usize),
	cell: egui::Vec2,
	gap: f32,
) {
	let size = egui::vec2(ui.available_width(), rows as f32 * (cell.y + gap) - gap);
	let control = ui.spacing().interact_size.y;
	crate::skeleton::custom(
		ui,
		&crate::i18n::translate("extensions-ui-toolbar-checking-for-packages-and-updates"),
		size,
		|painter, rect, fill| {
			for index in 0..columns * rows {
				let (row, column) = (index / columns, index % columns);
				let frame = egui::Rect::from_min_size(
					rect.min
						+ egui::vec2(column as f32 * (cell.x + gap), row as f32 * (cell.y + gap)),
					cell,
				);
				crate::skeleton::outline(painter, fill, frame, f32::from(CARD_RADIUS));
				let factor = crate::skeleton::width_factor(index);
				if !themes {
					// The plugin card of `plugin_card`: icon tile, name and creator, the
					// switch, a tag row and two description lines.
					let inner = frame.shrink(16.0);
					let tile = egui::Rect::from_min_size(inner.min, egui::Vec2::splat(40.0));
					crate::skeleton::block(painter, fill, tile, 10.0);
					let left = tile.right() + 12.0;
					let text = (inner.right() - 48.0 - left).max(1.0);
					crate::skeleton::bar(
						painter,
						fill,
						egui::pos2(left, tile.top() + 3.0),
						egui::vec2(text * 0.6 * factor, 14.0),
					);
					crate::skeleton::bar(
						painter,
						fill,
						egui::pos2(left, tile.top() + 25.0),
						egui::vec2(text * 0.45, 10.0),
					);
					crate::skeleton::block(
						painter,
						fill,
						egui::Rect::from_min_size(
							egui::pos2(inner.right() - 36.0, tile.center().y - 10.0),
							egui::vec2(36.0, 20.0),
						),
						10.0,
					);
					for (offset, width) in [(0.0, 64.0), (70.0, 54.0)] {
						crate::skeleton::block(
							painter,
							fill,
							egui::Rect::from_min_size(
								egui::pos2(inner.left() + offset, tile.bottom() + 12.0),
								egui::vec2(width, 21.0),
							),
							10.0,
						);
					}
					for (line, share) in [(0.0, 0.9 * factor), (18.0, 0.55)] {
						crate::skeleton::bar(
							painter,
							fill,
							egui::pos2(inner.left(), tile.bottom() + 50.0 + line),
							egui::vec2(inner.width() * share, 10.0),
						);
					}
					continue;
				}
				// Inside the 1px stroke: the 16:9 preview, then the body's 14px side padding.
				let card = frame.shrink(1.0);
				let preview = egui::Rect::from_min_size(
					card.min,
					egui::vec2(card.width(), card.width() * 9.0 / 16.0),
				);
				painter.rect_filled(
					preview,
					egui::CornerRadius {
						nw: CARD_RADIUS,
						ne: CARD_RADIUS,
						sw: 0,
						se: 0,
					},
					fill,
				);
				let left = card.left() + 14.0;
				let body = card.width() - 28.0;
				// Offset below the preview, height and width share of each line `card_body`
				// draws below its 12px top padding. Themes centre name and creator in a
				// control-tall row each; plugins centre their kind eyebrow in one, then stack
				// name, creator and description.
				let centred = |row: f32, height: f32| 12.0 + row + (control - height) * 0.5;
				let text = 12.0 + control + 6.0;
				let footer = FOOTER_HEIGHT.max(control);
				let lines: &[(f32, f32, f32)] = if themes {
					&[
						(centred(0.0, 14.0), 14.0, 0.6 * factor),
						(centred(control + 6.0, 10.0), 10.0, 0.35),
					]
				} else {
					&[
						(centred(0.0, 10.0), 10.0, 0.12),
						(text + 4.0, 14.0, 0.6 * factor),
						(text + 29.0, 10.0, 0.35),
						(text + 45.0, 10.0, 0.9 * factor),
					]
				};
				for &(top, height, share) in lines {
					crate::skeleton::bar(
						painter,
						fill,
						egui::pos2(left, preview.bottom() + top),
						egui::vec2(body * share, height),
					);
				}
				crate::skeleton::block(
					painter,
					fill,
					egui::Rect::from_min_size(
						egui::pos2(
							left,
							card.bottom() - 12.0 - footer + (footer - FOOTER_HEIGHT) * 0.5,
						),
						egui::vec2(body, FOOTER_HEIGHT),
					),
					8.0,
				);
			}
		},
	);
}

/// Card action button: fixed size, hover feedback and the shared button typography.
fn card_button(
	ui: &mut egui::Ui,
	label: &str,
	size: egui::Vec2,
	fill: egui::Color32,
	stroke: egui::Stroke,
	text: egui::Color32,
) -> egui::Response {
	let enabled = ui.is_enabled();
	paint_button(ui, label, size, fill, stroke, text, enabled)
}

fn paint_button(
	ui: &mut egui::Ui,
	label: &str,
	size: egui::Vec2,
	fill: egui::Color32,
	stroke: egui::Stroke,
	text: egui::Color32,
	enabled: bool,
) -> egui::Response {
	let label = crate::i18n::translate_if_key(label);
	let (rect, response) = ui.allocate_exact_size(
		size,
		if enabled {
			egui::Sense::click()
		} else {
			egui::Sense::hover()
		},
	);
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
	let fill = if !enabled {
		fill.gamma_multiply(0.5)
	} else if response.is_pointer_button_down_on() {
		fill.gamma_multiply(0.85)
	} else if response.hovered() {
		fill.linear_multiply(1.12)
	} else {
		fill
	};
	let text = if enabled {
		text
	} else {
		text.gamma_multiply(0.6)
	};
	let painter = ui.painter();
	painter.rect(rect, 8, fill, stroke, egui::StrokeKind::Inside);
	let galley = painter.layout_no_wrap(
		label,
		egui::FontId::new(
			13.5,
			design::ink_family(ui, design::Weight::Medium, text, fill),
		),
		text,
	);
	painter.galley(rect.center() - galley.size() / 2.0, galley, text);
	if enabled && response.hovered() {
		ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
	}
	response
}

/// Toolbar action: accent-filled for the page's main verb, bordered for the rest.
fn toolbar_button(
	ui: &mut egui::Ui,
	label: &str,
	primary: bool,
	enabled: bool,
	size: egui::Vec2,
	colors: &design::Palette,
) -> egui::Response {
	let (fill, stroke, text) = if primary {
		(colors.accent, egui::Stroke::NONE, colors.accent_text)
	} else {
		(
			colors.raised,
			egui::Stroke::new(1.0, colors.border),
			colors.text_strong,
		)
	};
	// No enabled-scope here: a child scope inside a wrapping toolbar row cannot wrap,
	// so it would widen the page instead of moving to the next row.
	paint_button(ui, label, size, fill, stroke, text, enabled)
}

/// Quiet inline verb: small muted text that takes `hover` colour and an underline when hot.
fn quiet_action(
	ui: &mut egui::Ui,
	label: &str,
	color: egui::Color32,
	hover: egui::Color32,
) -> egui::Response {
	let label = crate::i18n::translate_if_key(label);
	let galley = ui.painter().layout_no_wrap(
		label.to_owned(),
		egui::FontId::new(12.0, design::medium_family(ui.ctx())),
		color,
	);
	let (rect, response) =
		ui.allocate_exact_size(galley.size() + egui::vec2(8.0, 4.0), egui::Sense::click());
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &label));
	let enabled = ui.is_enabled();
	let hot = enabled && (response.hovered() || response.has_focus());
	let color = if !enabled {
		color.gamma_multiply(0.5)
	} else if hot {
		hover
	} else {
		color
	};
	let painter = ui.painter();
	let origin = rect.center() - galley.size() / 2.0;
	painter.galley_with_override_text_color(origin, galley.clone(), color);
	if hot {
		painter.hline(
			origin.x..=origin.x + galley.size().x,
			origin.y + galley.size().y + 1.0,
			egui::Stroke::new(1.0, color),
		);
		ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
	}
	response
}

/// Small rounded status chip used on cards and in the consent modal.
fn badge(ui: &mut egui::Ui, text: &str, foreground: egui::Color32, background: egui::Color32) {
	let galley = ui.painter().layout_no_wrap(
		text.to_owned(),
		egui::FontId::new(
			11.0,
			design::ink_family(ui, design::Weight::Regular, foreground, background),
		),
		foreground,
	);
	let (rect, _) =
		ui.allocate_exact_size(galley.size() + egui::vec2(16.0, 6.0), egui::Sense::hover());
	ui.painter().rect_filled(rect, 7, background);
	ui.painter()
		.galley(rect.center() - galley.size() / 2.0, galley, foreground);
}

/// The plugin's own glyph (its first action icon) or its initial on a rounded tile, tinted with
/// the accent while the plugin runs.
fn paint_plugin_icon(
	ui: &egui::Ui,
	rect: egui::Rect,
	entry: &ExtensionEntry,
	colors: &design::Palette,
	running: bool,
) {
	let (fill, stroke, glyph) = if running {
		(
			design::mix(colors.raised, colors.accent, 0.16),
			design::mix(colors.border, colors.accent, 0.35),
			colors.accent,
		)
	} else {
		(
			design::mix(colors.raised, colors.text, 0.06),
			colors.border,
			colors.text,
		)
	};
	let painter = ui.painter();
	painter.rect(
		rect,
		rect.width() * 0.25,
		fill,
		egui::Stroke::new(1.0, stroke),
		egui::StrokeKind::Inside,
	);
	let svg = entry
		.manifest
		.actions
		.iter()
		.find_map(|action| action.icon.as_deref());
	if let Some(texture) = svg.and_then(|svg| icon_texture(ui.ctx(), &Arc::from(svg))) {
		painter.image(
			texture.id(),
			rect.shrink(rect.width() * 0.27),
			full_uv(),
			glyph,
		);
		return;
	}
	let initial: String = entry
		.manifest
		.name
		.chars()
		.find(|c| c.is_alphanumeric())
		.into_iter()
		.flat_map(char::to_uppercase)
		.collect();
	painter.text(
		rect.center(),
		egui::Align2::CENTER_CENTER,
		initial,
		egui::FontId::new(rect.height() * 0.42, design::semibold_family(ui.ctx())),
		glyph,
	);
}

/// One permission in the consent dialog: a lock, its description and a switch. The whole row
/// toggles; returns whether it changed this frame.
fn permission_row(
	ui: &mut egui::Ui,
	colors: &design::Palette,
	label: &str,
	granted: &mut bool,
) -> bool {
	let width = ui.available_width();
	let text_left = 16.0 + 12.0;
	let text_width = (width - text_left - 36.0 - 16.0).max(40.0);
	let galley = ui.painter().layout(
		label.to_owned(),
		egui::FontId::proportional(13.5),
		colors.text_strong,
		text_width,
	);
	let height = galley.size().y.max(20.0) + 24.0;
	let (rect, mut response) =
		ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
	if response.clicked() {
		*granted = !*granted;
		response.mark_changed();
	}
	response.widget_info(|| {
		egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *granted, label)
	});
	if response.hovered() {
		ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
	}
	let center = rect.center().y;
	icons::paint(
		ui.painter(),
		icons::Icon::Lock,
		egui::Rect::from_center_size(
			egui::pos2(rect.left() + 8.0, center),
			egui::Vec2::splat(16.0),
		),
		if *granted {
			colors.accent
		} else {
			colors.muted
		},
	);
	ui.painter().galley(
		egui::pos2(rect.left() + text_left, center - galley.size().y / 2.0),
		galley,
		colors.text_strong,
	);
	let switch = egui::Rect::from_min_size(
		egui::pos2(rect.right() - 36.0, center - 10.0),
		egui::vec2(36.0, 20.0),
	);
	paint_switch(
		ui,
		switch,
		response.id,
		*granted,
		ui.is_enabled(),
		response.has_focus(),
	);
	response.changed()
}

/// Compact on/off pill for catalog cards; the knob slides over the animation time.
fn paint_switch(
	ui: &egui::Ui,
	rect: egui::Rect,
	id: egui::Id,
	on: bool,
	enabled: bool,
	focused: bool,
) {
	let colors = design::palette(ui);
	let t = ui.ctx().animate_bool_with_time_and_easing(
		id.with("switch"),
		on,
		ui.style().animation_time * 1.25,
		egui::emath::easing::cubic_out,
	);
	let mut fill = colors.base.lerp_to_gamma(colors.accent, t);
	if !enabled {
		fill = fill.gamma_multiply(0.4);
	}
	let radius = rect.height() / 2.0;
	let painter = ui.painter();
	painter.rect_filled(rect, radius, fill);
	painter.rect_stroke(
		rect,
		radius,
		egui::Stroke::new(1.0, colors.border.lerp_to_gamma(fill, t)),
		egui::StrokeKind::Inside,
	);
	let knob = egui::pos2(
		egui::lerp((rect.left() + radius)..=(rect.right() - radius), t),
		rect.center().y,
	);
	painter.circle_filled(knob, radius - 3.0, egui::Color32::WHITE);
	if focused {
		painter.rect_stroke(
			rect.expand(3.0),
			radius + 3.0,
			egui::Stroke::new(2.0, colors.accent),
			egui::StrokeKind::Outside,
		);
	}
}

/// `text` on one line, cut with an ellipsis at `width`.
fn one_line(
	ui: &egui::Ui,
	text: &str,
	font: egui::FontId,
	color: egui::Color32,
	width: f32,
) -> Arc<egui::Galley> {
	let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
	job.wrap = egui::text::TextWrapping::truncate_at_width(width);
	ui.fonts_mut(|fonts| fonts.layout_job(job))
}

/// The pages of a plugin's settings dialog: its panel actions, by ID and label.
fn settings_pages(manifest: &Manifest) -> Vec<(String, String)> {
	manifest
		.actions
		.iter()
		.filter(|action| action.surface == Surface::Panel)
		.map(|action| (action.id.clone(), action.label.clone()))
		.collect()
}

/// Segmented page switcher for the settings dialog; returns a page picked this frame.
fn settings_tabs(
	ui: &mut egui::Ui,
	colors: &design::Palette,
	pages: &[(String, String)],
	current: Option<&str>,
) -> Option<String> {
	let mut choice = None;
	egui::Frame::new()
		.fill(colors.base)
		.stroke(egui::Stroke::new(1.0, colors.border))
		.corner_radius(10)
		.inner_margin(3)
		.show(ui, |ui| {
			ui.horizontal_wrapped(|ui| {
				ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
				for (id, label) in pages {
					let selected = current == Some(id.as_str());
					let galley = ui.painter().layout_no_wrap(
						label.clone(),
						egui::FontId::new(13.0, design::medium_family(ui.ctx())),
						colors.text,
					);
					let (rect, response) = ui.allocate_exact_size(
						galley.size() + egui::vec2(24.0, 14.0),
						egui::Sense::click(),
					);
					response.widget_info(|| {
						egui::WidgetInfo::selected(egui::Role::Tab, true, selected, label)
					});
					let hot = response.hovered() || response.has_focus();
					if selected {
						ui.painter().rect(
							rect,
							8,
							colors.raised,
							egui::Stroke::new(1.0, colors.border),
							egui::StrokeKind::Inside,
						);
					} else if hot {
						ui.painter().rect_filled(rect, 8, colors.hover);
					}
					let color = if selected || hot {
						colors.text_strong
					} else {
						colors.muted
					};
					ui.painter()
						.galley(rect.center() - galley.size() / 2.0, galley, color);
					if hot && !selected {
						ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
					}
					if response.clicked() && !selected {
						choice = Some(id.clone());
					}
				}
			});
		});
	choice
}

/// Whether the plugin places entries the user can keep grouped under its name.
fn plugin_groupable(manifest: &Manifest) -> bool {
	manifest.actions.iter().any(|action| {
		matches!(action.surface, Surface::Message | Surface::Composer)
			|| action.surface.is_context_menu()
	})
}

/// Whether the details dialog has settings or tools for this plugin.
fn plugin_has_settings(manifest: &Manifest) -> bool {
	plugin_groupable(manifest)
		|| manifest
			.actions
			.iter()
			.any(|action| action.surface == Surface::Panel)
}

/// Up to three catalog tags derived from what the plugin requests and where its actions
/// appear. Manifests carry no tags of their own, so these stay descriptive, not curated.
fn plugin_tags(manifest: &Manifest) -> Vec<&'static str> {
	use Capability as C;
	let has = |set: &[Capability]| manifest.capabilities.iter().any(|cap| set.contains(cap));
	let surface =
		|test: fn(Surface) -> bool| manifest.actions.iter().any(|action| test(action.surface));
	let candidates = [
		(
			"extensions-ui-tag-appearance",
			has(&[
				C::Appearance,
				C::InterfaceTweaks,
				C::InterfaceUi,
				C::StartScreen,
			]),
		),
		(
			"extensions-ui-tag-voice",
			has(&[
				C::VoiceState,
				C::VoiceControl,
				C::VoiceConnect,
				C::AudioSettings,
				C::MediaControl,
				C::CameraControl,
			]),
		),
		(
			"extensions-ui-tag-messages",
			has(&[
				C::MessageEvents,
				C::SelectedMessage,
				C::MessageAlternatives,
				C::LocalMessages,
				C::MessageSend,
				C::MessageManage,
				C::DeletedMessages,
				C::MessageContent,
				C::MessageDetails,
				C::Timeline,
			]) || surface(|s| s == Surface::Message),
		),
		(
			"extensions-ui-tag-composer",
			has(&[C::Composer, C::ComposerStatus]) || surface(|s| s == Surface::Composer),
		),
		(
			"extensions-ui-tag-servers",
			has(&[
				C::GuildDirectory,
				C::MemberDetails,
				C::ServerControl,
				C::RoleControl,
				C::ModerationControl,
				C::GuildFolders,
				C::ChannelControl,
			]),
		),
		(
			"extensions-ui-tag-friends",
			has(&[C::Relationships, C::RelationshipControl, C::Presence]),
		),
		(
			"extensions-ui-tag-notifications",
			has(&[
				C::NotificationSettings,
				C::BackgroundEffects,
				C::LocalNotices,
			]),
		),
		("extensions-ui-tag-activity", has(&[C::RichPresence])),
		("extensions-ui-tag-network", has(&[C::ExternalNavigation])),
		(
			"extensions-ui-tag-menus",
			has(&[C::ContextMenus]) || surface(Surface::is_context_menu),
		),
	];
	let mut tags: Vec<_> = candidates
		.into_iter()
		.filter_map(|(tag, applies)| applies.then_some(tag))
		.take(3)
		.collect();
	if tags.is_empty() {
		tags.push("extensions-ui-tag-utility");
	}
	tags
}

/// Titled block in the plugin details dialog, with an optional count beside the title.
fn detail_section(
	ui: &mut egui::Ui,
	colors: &design::Palette,
	title: &str,
	count: Option<usize>,
	add: impl FnOnce(&mut egui::Ui),
) {
	ui.add_space(22.0);
	ui.horizontal(|ui| {
		ui.spacing_mut().item_spacing.x = 8.0;
		ui.label(design::semibold(ui, title, 14.0).color(colors.text_strong));
		if let Some(count) = count {
			badge(
				ui,
				&count.to_string(),
				colors.muted,
				design::mix(colors.raised, colors.text, 0.08),
			);
		}
	});
	ui.add_space(8.0);
	egui::Frame::new()
		.fill(colors.raised)
		.stroke(egui::Stroke::new(1.0, colors.border))
		.corner_radius(10)
		.inner_margin(egui::Margin::symmetric(14, 12))
		.show(ui, |ui| {
			ui.set_width(ui.available_width());
			add(ui);
		});
}

/// User-facing description of what granting a capability allows.
fn capability_label(capability: Capability) -> &'static str {
	match capability {
		Capability::RichPresence => "Publish custom activity while activity sharing is enabled",
		Capability::ImageSharing => "Enable explicit emoji and sticker image attachment selection",
		Capability::Appearance => "Customize app colors, typography and control styling",
		Capability::MessageEvents => "Read live message events and text in the active conversation",
		Capability::SelectedMessage => "Read the message I choose for an action",
		Capability::ContextMenus => "Add actions to user, channel, server and role menus",
		Capability::InterfaceTweaks => "Change how parts of the interface look or behave",
		Capability::InterfaceUi => "Replace the main panes with the plugin's own list of rows",
		Capability::StartScreen => {
			"Replace the start screen's logo and text with the plugin's images and text, on this device before sign-in"
		}
		Capability::LocalMessages => "Show a private message preview in the current conversation",
		Capability::BackgroundEffects => {
			"Change my notification and mute settings without asking each time"
		}
		Capability::MessageAlternatives => {
			"Show alternative text with a switch back; with message events, read text coming into view in the open conversation"
		}
		Capability::Composer => "Read my draft and propose text changes",
		Capability::ComposerStatus => {
			"Read draft changes and display short status text beside the composer"
		}
		Capability::Storage => "Store up to 1 MiB of local data for this account",
		Capability::AppContext => "Read my account and current conversation details",
		Capability::AccountProfile => "Read my loaded profile, including biography and pronouns",
		Capability::GuildDirectory => "Read my loaded server names and identifiers",
		Capability::ChannelDetails => "Read current channel metadata, recipients and permissions",
		Capability::DataEvents => {
			"Receive changes to separately granted account and conversation data"
		}
		Capability::MessageContent => {
			"Read loaded embed text, stickers and message reference metadata"
		}
		Capability::ForumData => "Read loaded forum and thread summaries",
		Capability::ConversationActivity => {
			"Read current typing users and loaded pins; observe reactions"
		}
		Capability::ChannelMetadata => {
			"Read loaded channel topics, categories, thread details and permissions"
		}
		Capability::MemberDetails => "Read loaded server members, roles and server profiles",
		Capability::ChannelDirectory => "Read the list of loaded, readable conversations",
		Capability::MessageDetails => {
			"Read loaded message replies, mentions, attachment metadata and reactions"
		}
		Capability::AttachmentUrls => "extensions-ui-access-media-urls",
		Capability::MediaPicker => "extensions-ui-access-media-picker",
		Capability::AttachmentActions => "extensions-ui-access-media-stars",
		Capability::Relationships => "Read my loaded friends, requests, blocked and ignored users",
		Capability::Timeline => "Read loaded messages in the active conversation",
		Capability::Members => "Read loaded members of the active conversation",
		Capability::Presence => "Read loaded user presence status",
		Capability::VoiceState => {
			"Read call state and the people in voice channels I can see, with names, mute, deafen and speaking"
		}
		Capability::ReadState => "Read unread and mention counts in the active conversation",
		Capability::LocalSettings => "Read local reading settings and propose changes for approval",
		Capability::NotificationSettings => {
			"Read local sound and notification settings and propose changes for approval"
		}
		Capability::MessageSend => "Propose sending messages for approval",
		Capability::MessageManage => "Propose editing, deleting or pinning messages for approval",
		Capability::ReactionsControl => "Propose adding or removing my reactions for approval",
		Capability::ReadStateControl => "Propose marking conversations read or unread for approval",
		Capability::ThreadsControl => {
			"Propose creating and managing threads or forum posts for approval"
		}
		Capability::ChannelControl => {
			"Propose channel, category, group conversation and mute changes for approval"
		}
		Capability::ServerControl => {
			"Propose server settings, invites, emoji and membership changes for approval"
		}
		Capability::RoleControl => "Propose server role changes for approval",
		Capability::ModerationControl => {
			"Propose member role, nickname, kick and prune actions for approval"
		}
		Capability::MediaControl => {
			"Propose camera, screen-share and local media-device changes for approval"
		}
		Capability::ActionFeedback => {
			"Receive whether a confirmed app action was accepted by Serein"
		}
		Capability::DataQueries => {
			"Request and read bounded search, pin, thread, member, profile and GIF results"
		}
		Capability::MessagingSettings => {
			"Read and propose account messaging privacy changes for approval"
		}
		Capability::GuildFolders => "Read and propose server-folder changes for approval",
		Capability::RelationshipControl => {
			"Propose friend, block, nickname and note changes for approval"
		}
		Capability::AccountControl => {
			"Read own presence and activity-sharing preferences; propose account changes for approval"
		}
		Capability::AudioSettings => {
			"Read audio preferences; propose audio settings, participant and stream volume changes for approval"
		}
		Capability::VoiceConnect => "Propose joining, ringing or declining calls for approval",
		Capability::CameraControl => "Propose enabling or disabling my camera for approval",
		Capability::Navigation => "Propose opening conversations, profiles, search and app views",
		Capability::LocalNotices => "Propose local notices for approval",
		Capability::ClipboardWrite => "Propose clipboard text for approval",
		Capability::VoiceControl => {
			"Propose call mute/deafen, leaving or watching a stream for approval"
		}
		Capability::AppEvents => "Receive app lifecycle and navigation events while enabled",
		Capability::DeletedMessages => {
			"Keep loaded deleted messages in session memory while enabled"
		}
		Capability::ExternalNavigation => {
			"Propose opening an external HTTPS link in the browser for approval"
		}
	}
}
pub(crate) fn render_elements(
	ui: &mut egui::Ui,
	elements: &[Element],
	values: &mut BTreeMap<String, String>,
	action: &mut Option<String>,
) {
	for element in elements {
		match element {
			Element::ActivityPreview { presence } => {
				crate::rich_presence::summary(ui, presence);
			}
			Element::Text { text } => {
				ui.add(egui::Label::new(text).wrap());
			}
			Element::Heading { text } => {
				ui.add(egui::Label::new(egui::RichText::new(text).heading()).wrap());
			}
			Element::Separator => {
				ui.separator();
			}
			Element::Row { children } => {
				ui.horizontal_wrapped(|ui| render_elements(ui, children, values, action));
			}
			Element::Button { id, label } => {
				if ui.push_id(id, |ui| ui.button(label)).inner.clicked() {
					*action = Some(id.clone());
				}
			}
			Element::TextInput { id, label, value } => {
				let value = values.entry(id.clone()).or_insert_with(|| value.clone());
				let label = ui.label(label);
				ui.add(
					egui::TextEdit::singleline(value)
						.align(egui::Align2::LEFT_CENTER)
						.id_salt(id)
						.char_limit(1024)
						.desired_width(ui.available_width().min(320.0)),
				)
				.labelled_by(label.id);
			}
			Element::Checkbox { id, label, checked } => {
				let value = values
					.entry(id.clone())
					.or_insert_with(|| checked.to_string());
				let mut checked = value == "true";
				if ui
					.push_id(id, |ui| ui.checkbox(&mut checked, label))
					.inner
					.changed()
				{
					*value = checked.to_string();
				}
			}
			Element::Select {
				id,
				label,
				options,
				value,
			} => {
				let selected = values.entry(id.clone()).or_insert_with(|| value.clone());
				let label = ui.label(label);
				crate::design::Select::from_id_salt(id)
					.selected_text(selected.as_str())
					.show_ui(ui, |ui| {
						for option in options {
							ui.selectable_value(selected, option.clone(), option);
						}
					})
					.response
					.labelled_by(label.id);
			}
			Element::Slider {
				id,
				label,
				min,
				max,
				value,
			} => {
				let stored = values
					.entry(id.clone())
					.or_insert_with(|| value.to_string());
				let mut value = stored.parse::<i32>().unwrap_or(*value).clamp(*min, *max);
				if ui
					.push_id(id, |ui| {
						ui.add(egui::Slider::new(&mut value, *min..=*max).text(label))
					})
					.inner
					.changed()
				{
					*stored = value.to_string();
				}
			}
		}
	}
}
pub(crate) fn insert_media_link(state: &mut State, text: &str) -> bool {
	let context = ExtensionContext::capture(state, true);
	let mut draft = context.draft.clone().unwrap_or_default();
	if draft
		.chars()
		.next_back()
		.is_some_and(|c| !c.is_whitespace())
	{
		draft.push(' ');
	}
	draft.push_str(text);
	apply_proposal(state, &context, &draft)
}

fn apply_proposal(state: &mut State, context: &ExtensionContext, replacement: &str) -> bool {
	let Some(channel) = state.selected else {
		return false;
	};
	let old_bytes = state.drafts.get(&channel).map_or(0, String::len);
	if context.draft.is_none()
		|| !context.is_current(state)
		|| replacement.chars().count() > state.content_limit()
		|| state
			.draft_bytes()
			.saturating_sub(old_bytes)
			.saturating_add(replacement.len())
			> MAX_DRAFT_BYTES
	{
		return false;
	}
	if replacement.is_empty() {
		state.drafts.remove(&channel);
	} else {
		state.drafts.insert(channel, replacement.to_owned());
	}
	true
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn app_snapshot_payloads_are_bounded_before_ui_queueing() {
		let ctx = egui::Context::default();
		let state = test_support::demo_state();
		let mut shop = ExtensionUi::default();
		let oversized = extensions::AppSnapshot {
			context: Some(extensions::AppContextSnapshot {
				connected: true,
				user: Some(extensions::UserSnapshot {
					id: "1".into(),
					name: "x".repeat(extensions::MAX_APP_SNAPSHOT_BYTES),
				}),
				channel: None,
			}),
			..Default::default()
		};
		shop.queue(
			&ctx,
			ExtensionRequest::Invoke {
				id: "synthetic.app".into(),
				invocation: Invocation {
					app: Some(Box::new(oversized)),
					..Default::default()
				},
				context: ExtensionContext::capture(&state, false),
			},
		);
		assert!(shop.requests.is_empty());
	}

	#[test]
	fn result_drops_private_snapshot_but_keeps_invocation_call_identity() {
		let mut state = test_support::call_demo_state();
		let context = ExtensionContext::capture(&state, false);
		let invocation = Invocation {
			app: Some(Box::new(extensions::AppSnapshot::default())),
			storage: Some("private local state".into()),
			selected_embed_ref: Some(Box::new(extensions::SelectedEmbedRef {
				channel_id: "10".into(),
				message_id: "20".into(),
				embed_index: 0,
				slot: extensions::EmbedMediaSlot::Image,
				url: Some("https://cdn.discordapp.com/attachments/10/20/file.png?ex=1".into()),
			})),
			..Default::default()
		};
		state.voice.active.as_mut().unwrap().request += 1;
		let mut shop = ExtensionUi::default();
		shop.present_output(
			"synthetic.app".into(),
			invocation,
			context.clone(),
			Output::default(),
			&state,
		);
		let result = shop.result.as_ref().unwrap();
		assert!(result.invocation.app.is_none());
		assert!(result.invocation.storage.is_none());
		assert!(
			result_invocation(result, "open".into())
				.selected_embed_ref
				.is_none()
		);
		assert_eq!(result.context.voice_request, context.voice_request);
		assert_ne!(
			result.context.voice_request,
			ExtensionContext::capture(&state, false).voice_request
		);
	}

	#[test]
	fn media_picker_load_more_merges_pages_and_drops_stale_ones() {
		let state = test_support::demo_state();
		let context = ExtensionContext::capture(&state, true);
		let item = |id: &str| extensions::MediaPickerItem {
			id: id.into(),
			value: "https://cdn.discordapp.com/attachments/1/2/f.png".into(),
			label: id.into(),
			subtitle: String::new(),
			kind: extensions::MediaPickerKind::Image,
			preview: None,
		};
		let picker = |items: Vec<extensions::MediaPickerItem>, cursor: Option<&str>| {
			extensions::MediaPicker {
				items,
				send_action: "send-selected".into(),
				copy_action: "copy-selected".into(),
				open_action: None,
				remove_action: None,
				load_more_action: Some("picker-load-more".into()),
				next_cursor: cursor.map(str::to_owned),
				truncated: cursor.is_some(),
			}
		};
		let mut shop = ExtensionUi::default();
		shop.open_media_picker(
			"media-favorites",
			picker(vec![item("a"), item("b")], Some("2")),
			&context,
		);
		// No item matches yet. Search must still reach the next page, once.
		let ctx = egui::Context::default();
		shop.media_picker.as_mut().unwrap().search = "c".into();
		for _ in 0..2 {
			ctx.run_ui(Default::default(), |_| {
				shop.media_picker(&ctx, &state, &mut crate::avatars::Avatars::default(), false);
			})
			.drop_without_applying_deltas();
		}
		assert_eq!(shop.requests.len(), 1);
		let Some(ExtensionRequest::Invoke {
			context: page,
			invocation,
			..
		}) = shop.requests.pop()
		else {
			panic!("no page request")
		};
		assert_eq!(invocation.values["media-cursor"], "2");
		shop.open_media_picker(
			"media-favorites",
			picker(vec![item("b"), item("c")], None),
			&page,
		);
		let merged = shop.media_picker.as_ref().unwrap();
		assert_eq!(
			merged
				.picker
				.items
				.iter()
				.map(|item| item.id.as_str())
				.collect::<Vec<_>>(),
			["a", "b", "c"]
		);
		assert!(merged.loading_more.is_none());
		assert!(merged.picker.next_cursor.is_none());

		// A late response cannot reopen the picker or merge into a new one.
		shop.media_picker = None;
		shop.open_media_picker("media-favorites", picker(vec![item("d")], None), &page);
		assert!(shop.media_picker.is_none());
		shop.open_media_picker(
			"media-favorites",
			picker(vec![item("a")], Some("1")),
			&context,
		);
		shop.open_media_picker("media-favorites", picker(vec![item("late")], None), &page);
		let active = shop.media_picker.as_mut().unwrap();
		assert_eq!(active.picker.items.len(), 1);
		active.loading_more = page.media_page;
		active.pages = MAX_PICKER_PAGES - 1;
		shop.open_media_picker("media-favorites", picker(vec![item("b")], Some("2")), &page);
		assert!(
			shop.media_picker
				.as_ref()
				.unwrap()
				.picker
				.next_cursor
				.is_none()
		);
	}

	#[test]
	fn picker_keeps_the_selection_while_editing_and_inserts_when_allowed() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let state = test_support::demo_state();
		let context = ExtensionContext::capture(&state, true);
		let mut shop = ExtensionUi::default();
		shop.open_media_picker(
			"media-favorites",
			extensions::MediaPicker {
				items: vec![extensions::MediaPickerItem {
					id: "1".into(),
					value: "https://cdn.discordapp.com/attachments/1/2/shot.png".into(),
					label: "shot.png".into(),
					subtitle: String::new(),
					kind: extensions::MediaPickerKind::Image,
					preview: None,
				}],
				send_action: "send-selected".into(),
				copy_action: "copy-selected".into(),
				open_action: None,
				remove_action: None,
				load_more_action: None,
				next_cursor: None,
				truncated: false,
			},
			&context,
		);
		let mut avatars = crate::avatars::Avatars::default();
		let button = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
			pos,
			button: egui::PointerButton::Primary,
			pressed,
			modifiers: egui::Modifiers::NONE,
		};
		let run = |shop: &mut ExtensionUi,
		           avatars: &mut crate::avatars::Avatars,
		           events: Vec<egui::Event>,
		           editing: bool| {
			let mut inserted = None;
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(800.0, 600.0),
					)),
					events,
					..Default::default()
				},
				|_ui| {
					inserted = shop.media_picker(&ctx, &state, avatars, editing);
				},
			);
			// The picker lives in its own Area, outside the accesskit root
			// tree; locate the tile from its painted label instead. Area and
			// frame shapes nest inside `Shape::Vec`, so walk recursively.
			fn find_label(shape: &egui::Shape) -> Option<egui::Pos2> {
				match shape {
					egui::Shape::Text(text) if text.galley.text() == "shot.png" => {
						let label = egui::Rect::from_min_size(text.pos, text.galley.rect.size());
						// The label sits directly below the square tile.
						Some(label.center() + egui::vec2(0.0, -40.0))
					}
					egui::Shape::Vec(inner) => inner.iter().find_map(find_label),
					_ => None,
				}
			}
			let tile = output
				.shapes
				.iter()
				.find_map(|clipped| find_label(&clipped.shape));
			output.drop_without_applying_deltas();
			(inserted, tile)
		};
		// The Area needs one warm-up frame before its shapes exist.
		run(&mut shop, &mut avatars, Vec::new(), true);
		let (_, tile) = run(&mut shop, &mut avatars, Vec::new(), true);
		let center = tile.expect("picker tile rendered");
		let click =
			|shop: &mut ExtensionUi, avatars: &mut crate::avatars::Avatars, editing: bool| {
				run(
					shop,
					avatars,
					vec![egui::Event::PointerMoved(center), button(center, true)],
					editing,
				);
				run(shop, avatars, vec![button(center, false)], editing).0
			};
		// While editing, the click neither inserts nor closes the picker.
		assert_eq!(click(&mut shop, &mut avatars, true), None);
		let picker = shop.media_picker.as_ref().expect("picker stays open");
		assert!(picker.unavailable);
		// Once insertion is allowed, the same click inserts and closes.
		assert_eq!(
			click(&mut shop, &mut avatars, false).as_deref(),
			Some("https://cdn.discordapp.com/attachments/1/2/shot.png")
		);
		assert!(shop.media_picker.is_none());
	}

	/// The composer renders before the bridge clears statuses, so the UI checks the context.
	#[test]
	fn composer_status_is_hidden_outside_the_draft_that_produced_it() {
		let mut state = test_support::demo_state();
		let channel = state.selected.unwrap();
		let draft = "synthetic draft";
		state.drafts.insert(channel, draft.into());
		let context = ExtensionContext::capture(&state, true);
		let mut shop = ExtensionUi::default();
		shop.set_composer_status("synthetic.words", Some("2 words".into()), &context);
		let generation = state.generation;
		assert_eq!(
			shop.composer_status(generation, channel, draft).as_deref(),
			Some("2 words")
		);
		// Same text in another channel, an edited draft or a new session must not show it.
		assert!(
			shop.composer_status(generation, Id(channel.0 + 1), draft)
				.is_none()
		);
		assert!(
			shop.composer_status(generation, channel, "edited draft")
				.is_none()
		);
		assert!(
			shop.composer_status(generation + 1, channel, draft)
				.is_none()
		);
	}

	#[test]
	fn stale_result_is_rejected_before_it_replaces_the_current_panel() {
		let mut state = test_support::demo_state();
		let context = ExtensionContext::panel(&state);
		let invocation = Invocation {
			action: "open".into(),
			..Default::default()
		};
		let mut shop = ExtensionUi::default();
		shop.present_output(
			"synthetic.words".into(),
			invocation.clone(),
			context.clone(),
			Output {
				panel: vec![Element::Heading {
					text: "Current settings".into(),
				}],
				..Default::default()
			},
			&state,
		);
		state.generation += 1;
		shop.present_output(
			"synthetic.words".into(),
			invocation,
			context,
			Output {
				panel: vec![Element::Heading {
					text: "Stale settings".into(),
				}],
				..Default::default()
			},
			&state,
		);
		let result = shop.result.as_ref().expect("current panel is retained");
		assert!(matches!(
			result.output.panel.as_slice(),
			[Element::Heading { text }] if text == "Current settings"
		));
		assert!(
			shop.notices
				.back()
				.is_some_and(|(_, text)| text.contains("discarded"))
		);
	}

	fn entry() -> ExtensionEntry {
		ExtensionEntry {
			cover_image: None,
			local_theme: false,
			description: String::new(),
			theme_preview: None,
			preview: None,
			manifest: Manifest {
				api_version: 1,
				id: "synthetic.words".into(),
				name: "Synthetic word tools".into(),
				version: "1.0.0".into(),
				author: "Offline fixture".into(),
				license: "MIT".into(),
				source: "https://example.com/source".into(),
				kind: ExtensionKind::Plugin,
				capabilities: vec![Capability::Composer],
				actions: vec![],
			},
			reviewed: false,
			sha256: "a".repeat(64),
			download_bytes: 4096,
			enabled: false,
			cleanup_pending: false,
			update_available: false,
			update_manifest: None,
			attachment_marks: Default::default(),
			embed_marks: Default::default(),
		}
	}

	#[test]
	fn reissued_message_alternative_preserves_reader_choice_and_disable_clears_it() {
		let mut shop = ExtensionUi::default();
		let mut plugin = entry();
		plugin.enabled = true;
		plugin
			.manifest
			.capabilities
			.push(Capability::MessageAlternatives);
		let id = plugin.manifest.id.clone();
		shop.set_entries(vec![plugin.clone()]);
		let item = extensions::MessageAlternative {
			channel_id: "10".into(),
			message_id: "20".into(),
			text: "Alternative".into(),
			note: "Synthetic translation".into(),
			show: true,
		};
		let mut message = test_support::message(20, Id(10));
		message.content = "Original".into();
		let original: Arc<str> = Arc::from(message.content.as_str());
		shop.set_message_alternatives(&id, [(Id(20), Id(10), original.clone(), item.clone())]);
		assert!(shop.alternatives[&Id(20)].show);
		shop.toggle_message_alternative(Id(20));
		message.revision += 1; // e.g. a reaction
		assert!(shop.alternatives[&Id(20)].matches(&message));
		shop.set_message_alternatives(&id, [(Id(20), Id(10), original, item.clone())]);
		assert!(!shop.alternatives[&Id(20)].show);
		message.content = "Edited".into();
		assert!(!shop.alternatives[&Id(20)].matches(&message));
		let edited = Arc::from(message.content.as_str());
		shop.set_message_alternatives(&id, [(Id(20), Id(10), edited, item)]);
		assert!(shop.alternatives[&Id(20)].show);
		plugin.enabled = false;
		shop.set_entries(vec![plugin]);
		assert!(shop.alternatives.is_empty());
	}

	#[test]
	fn alternative_cache_reports_only_evicted_messages() {
		let mut shop = ExtensionUi::default();
		let mut plugin = entry();
		plugin.enabled = true;
		plugin
			.manifest
			.capabilities
			.push(Capability::MessageAlternatives);
		let plugin_id = plugin.manifest.id.clone();
		shop.set_entries(vec![plugin]);
		let item = |number: u64| {
			(
				Id(number),
				Id(10),
				Arc::from("Original"),
				extensions::MessageAlternative {
					channel_id: "10".into(),
					message_id: number.to_string(),
					text: "Alternative".into(),
					note: "Synthetic translation".into(),
					show: true,
				},
			)
		};
		let first = 20;
		let next = first + MAX_ALTERNATIVES_KEPT as u64;
		assert!(
			shop.set_message_alternatives(&plugin_id, (first..next).map(item))
				.is_empty()
		);
		assert!(
			shop.set_message_alternatives(&plugin_id, [item(first)])
				.is_empty()
		);
		assert_eq!(
			shop.set_message_alternatives(&plugin_id, [item(next)]),
			[Id(first)]
		);
		assert!(!shop.alternatives.contains_key(&Id(first)));
		assert!(shop.alternatives.contains_key(&Id(first + 1)));
		assert!(shop.alternatives.contains_key(&Id(next)));
	}

	#[test]
	fn alternative_rendered_between_messages_is_included_in_cross_row_copy() {
		let ctx = egui::Context::default();
		crate::select::install(&ctx);
		let alternative = AlternativeView {
			plugin: Arc::from("translation"),
			plugin_name: Arc::from("Translation"),
			note: Arc::from("Translated"),
			text: Arc::from("Visible alternative"),
			show: true,
			channel: Id(1),
			original: Arc::from("Hidden original"),
		};
		let ends = std::cell::Cell::new([egui::Pos2::ZERO; 2]);
		let frame = |events: Vec<egui::Event>| {
			let input = egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(220.0, 400.0),
				)),
				events,
				..Default::default()
			};
			let output = ctx.run_ui(input, |ui| {
				let mut positions = ends.get();
				for (item, text) in [(1, "Before"), (2, ""), (3, "After")] {
					let mut surface =
						crate::select::Surface::new(ui, ("row", item)).ordered(item, 2);
					if item == 2 {
						alternative.paint(ui, &mut surface);
					} else {
						let (pos, galley, response) =
							egui::Label::new(text).selectable(false).layout_in_ui(ui);
						let right = if item == 1 {
							0.1
						} else {
							galley.size().x + 1.0
						};
						positions[usize::from(item == 3)] =
							pos + egui::vec2(right, galley.size().y / 2.0);
						surface.run(ui, &response, pos, galley, Vec::new());
					}
					surface.finish(ui);
				}
				ends.set(positions);
			});
			let text = output
				.platform_output
				.commands
				.iter()
				.find_map(|command| match command {
					egui::OutputCommand::CopyText(text) => Some(text.clone()),
					_ => None,
				});
			output.drop_without_applying_deltas();
			text
		};
		frame(vec![]);
		let [from, to] = ends.get();
		let pointer = |pos, pressed| {
			vec![
				egui::Event::PointerMoved(pos),
				egui::Event::PointerButton {
					pos,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: egui::Modifiers::NONE,
				},
			]
		};
		frame(pointer(from, true));
		frame(vec![egui::Event::PointerMoved(to)]);
		frame(pointer(to, false));
		assert_eq!(
			frame(vec![egui::Event::Copy]).as_deref(),
			Some("Before\nVisible alternative\nAfter"),
		);
	}

	#[test]
	fn details_invokes_only_declared_panel_actions_and_routes_typed_values() {
		let ctx = egui::Context::default();
		let state = test_support::demo_state();
		let mut shop = ExtensionUi::default();
		let mut plugin = entry();
		plugin.enabled = true;
		let action = |id: &str, surface| extensions::Action {
			id: id.into(),
			label: format!("{id} action"),
			surface,
			icon: None,
			placement: None,
			menu: None,
			toggle: false,
			icon_on: None,
			needs_draft: false,
		};
		plugin.manifest.actions = vec![
			action("open", Surface::Panel),
			action("activate", Surface::Activation),
			action("compose", Surface::Composer),
		];
		plugin.manifest.capabilities.push(Capability::MediaPicker);
		let composer = MenuAction::new(&plugin, &plugin.manifest.actions[2], true);
		shop.set_entries(vec![plugin]);
		let mut state = state;
		let channel = state.selected.unwrap();
		state.drafts.insert(channel, "x".repeat(80 * 1024));
		shop.invoke_composer(&ctx, &state, &composer, false);
		let Some(ExtensionRequest::Invoke {
			invocation,
			context,
			..
		}) = shop.requests.pop()
		else {
			panic!("no composer request")
		};
		assert!(invocation.composer.is_none());
		assert_eq!(context.draft.as_ref(), state.drafts.get(&channel));
		state.drafts.remove(&channel);

		shop.open_details("synthetic.words");
		for action in ["activate", "compose", "missing"] {
			shop.invoke_panel(&ctx, &state, "synthetic.words".into(), action.into());
			assert!(shop.requests.is_empty(), "{action} was not offered");
			assert_eq!(shop.details.as_deref(), Some("synthetic.words"));
		}
		shop.entries[0].enabled = false;
		shop.invoke_panel(&ctx, &state, "synthetic.words".into(), "open".into());
		assert!(shop.requests.is_empty(), "disabled plugins stay inert");
		shop.entries[0].enabled = true;
		shop.invoke_panel(&ctx, &state, "synthetic.words".into(), "open".into());
		assert!(shop.details.is_none());
		let [
			ExtensionRequest::Invoke {
				id,
				invocation,
				context,
			},
		] = shop.requests.as_slice()
		else {
			panic!("one declared panel invocation")
		};
		assert_eq!(id, "synthetic.words");
		assert_eq!(invocation.action, "open");
		assert!(invocation.values.is_empty());
		assert!(context.app_wide);
		assert_eq!(context.generation, state.generation);

		shop.present_output(
			id.clone(),
			invocation.clone(),
			context.clone(),
			Output::default(),
			&state,
		);
		let result = shop.result.as_mut().unwrap();
		result.values.insert("mode".into(), "URL".into());
		result.values.insert("enabled".into(), "true".into());
		result.values.insert("size".into(), "18".into());
		let followup = result_invocation(result, "apply".into());
		assert_eq!(followup.action, "apply");
		assert_eq!(followup.values.get("mode").map(String::as_str), Some("URL"));
		assert_eq!(
			followup.values.get("enabled").map(String::as_str),
			Some("true")
		);
		assert_eq!(followup.values.get("size").map(String::as_str), Some("18"));
		assert!(followup.storage.is_none());
	}

	#[test]
	fn details_offers_an_empty_state_and_follows_plugin_reload_and_disable() {
		let ctx = egui::Context::default();
		let mut shop = ExtensionUi::default();
		let mut plugin = entry();
		plugin.enabled = true;
		plugin.reviewed = true;
		plugin.description = "Offline package description".into();
		shop.set_entries(vec![plugin.clone()]);
		shop.open_details(&plugin.manifest.id);
		frame(&ctx, &mut shop, 320.0, vec![]);
		let labels = frame(&ctx, &mut shop, 320.0, vec![]);
		assert!(
			labels.iter().any(|(text, _)| *text == plugin.description),
			"missing {}",
			plugin.description
		);
		// Package metadata is a key/value grid: each value sits on its key's row.
		for (key, value) in [
			(
				"extensions-ui-details-modal-author",
				&plugin.manifest.author,
			),
			(
				"extensions-ui-details-modal-version",
				&plugin.manifest.version,
			),
			(
				"extensions-ui-details-modal-license",
				&plugin.manifest.license,
			),
			("extensions-ui-details-modal-plugin-id", &plugin.manifest.id),
		] {
			let key = crate::i18n::translate(key);
			let row = labels
				.iter()
				.find(|(text, _)| *text == key)
				.unwrap_or_else(|| panic!("missing {key}"))
				.1;
			assert!(
				labels.iter().any(|(text, rect)| text == value
					&& rect.left() > row.right()
					&& (rect.center().y - row.center().y).abs() < 4.0),
				"missing {key}: {value}"
			);
		}
		plugin.description = "Reloaded package description".into();
		shop.set_entries(vec![plugin.clone()]);
		assert_eq!(shop.details.as_deref(), Some("synthetic.words"));
		frame(&ctx, &mut shop, 320.0, vec![]);
		let labels = frame(&ctx, &mut shop, 320.0, vec![]);
		click(
			&ctx,
			&mut shop,
			320.0,
			&labels,
			&crate::i18n::translate("extensions-ui-details-modal-disable"),
		);
		assert!(matches!(
			shop.requests.as_slice(),
			[ExtensionRequest::Disable { id }] if id == "synthetic.words"
		));
		assert!(shop.details.is_none(), "disable closes its details");
		shop.open_details(&plugin.manifest.id);
		shop.set_entries(vec![]);
		assert!(shop.details.is_none(), "removed plugin closes its details");
	}

	#[test]
	fn plugins_use_their_placement_unless_kept_grouped() {
		let icon = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 8 8\"><rect width=\"8\" height=\"8\"/></svg>";
		let mut plugin = entry();
		plugin.enabled = true;
		plugin.manifest.capabilities = vec![Capability::SelectedMessage, Capability::Composer];
		plugin.manifest.actions = vec![
			extensions::Action {
				id: "translate".into(),
				label: "Translate".into(),
				surface: Surface::Message,
				icon: Some(icon.into()),
				placement: None,
				menu: None,
				toggle: false,
				icon_on: None,
				needs_draft: false,
			},
			extensions::Action {
				id: "hover".into(),
				label: "Translate".into(),
				surface: Surface::Message,
				icon: None,
				placement: Some(Placement::Toolbar),
				menu: None,
				toggle: false,
				icon_on: None,
				needs_draft: false,
			},
			extensions::Action {
				id: "silent".into(),
				label: "Silent typing".into(),
				surface: Surface::Composer,
				icon: Some(icon.into()),
				placement: Some(Placement::Bar),
				menu: None,
				toggle: true,
				icon_on: None,
				needs_draft: false,
			},
		];
		let mut shop = ExtensionUi::default();
		shop.set_entries(vec![plugin]);
		let slots: Vec<_> = shop
			.message_actions
			.iter()
			.map(|a| (a.action.as_str(), a.slot))
			.collect();
		assert_eq!(
			slots,
			[
				("translate", Some(Placement::AfterCopy)),
				// A toolbar button needs an icon; without one it falls back to the menu.
				("hover", Some(Placement::AfterCopy)),
			]
		);
		assert_eq!(shop.composer_actions[0].slot, Some(Placement::Bar));
		assert!(shop.composer_actions[0].toggle);
		shop.set_grouped(["synthetic.words".to_string()].into());
		assert!(
			shop.message_actions
				.iter()
				.chain(shop.composer_actions.iter())
				.all(|a| a.slot.is_none()),
			"a plugin kept grouped shows its entries under its name"
		);
		let toggle = shop.composer_actions[0].clone();
		let ctx = egui::Context::default();
		let state = test_support::demo_state();
		for expected in [true, false] {
			shop.invoke_composer(&ctx, &state, &toggle, false);
			let Some(ExtensionRequest::Invoke { invocation, .. }) = shop.requests.pop() else {
				panic!("grouped toggle did not queue an invocation");
			};
			assert_eq!(invocation.values["on"], expected.to_string());
			let key = (toggle.plugin.clone(), toggle.action.clone());
			assert_eq!(shop.toggles.contains(&key), expected);
			// A click the desktop drops never reaches the plugin: the state goes back.
			shop.revert_composer_toggle(&toggle.plugin, &invocation);
			assert_eq!(shop.toggles.contains(&key), !expected);
			// Delivered after all: keep the state this click set for the next iteration.
			if expected {
				shop.toggles.insert(key);
			} else {
				shop.toggles.remove(&key);
			}
		}
		shop.invoke_composer(&ctx, &state, &toggle, false);
		assert!(!shop.toggles.is_empty());
		shop.reset_composer_toggles();
		assert!(
			shop.toggles.is_empty(),
			"new runtime does not replay toggle actions"
		);
		assert!(rasterize_icon(icon).is_some(), "the plugin's SVG renders");
		assert!(
			rasterize_icon("<svg").is_none(),
			"a broken SVG falls back to the label"
		);
		// `<image>` hrefs never load: neither embedded data nor local paths reach the glyph.
		let nested = "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" viewBox=\"0 0 8 8\"><image width=\"8\" height=\"8\" xlink:href=\"data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSI4IiBoZWlnaHQ9IjgiPjxyZWN0IHdpZHRoPSI4IiBoZWlnaHQ9IjgiLz48L3N2Zz4=\"/></svg>";
		let glyph = rasterize_icon(nested).expect("the outer SVG parses");
		assert!(
			glyph.pixels().iter().all(|pixel| pixel.a() == 0),
			"an icon's image hrefs are not resolved"
		);
	}
	/// Runs one frame that publishes context actions and draws `target`'s plugin entries, and
	/// returns the drawn text with its screen rectangles.
	fn context_frame(
		ctx: &egui::Context,
		shop: &mut ExtensionUi,
		state: &State,
		events: Vec<egui::Event>,
		target: &extensions::MenuTarget,
	) -> Vec<(String, egui::Rect)> {
		menu_frame(ctx, shop, state, events, |ui| {
			context_menu_items(ui, target.clone())
		})
	}

	/// Runs one frame that publishes context actions and then draws `menu`, and returns the
	/// drawn text with its screen rectangles.
	fn menu_frame(
		ctx: &egui::Context,
		shop: &mut ExtensionUi,
		state: &State,
		events: Vec<egui::Event>,
		mut menu: impl FnMut(&mut egui::Ui),
	) -> Vec<(String, egui::Rect)> {
		let input = egui::RawInput {
			screen_rect: Some(egui::Rect::from_min_size(
				egui::Pos2::ZERO,
				egui::vec2(800.0, 600.0),
			)),
			events,
			..Default::default()
		};
		let mut output = ctx.run_ui(input, |ui| {
			shop.context_menus(ui.ctx(), state);
			menu(ui);
		});
		output.textures_delta.clear();
		let mut texts = Vec::new();
		for clipped in &output.shapes {
			let mut stack = vec![&clipped.shape];
			while let Some(shape) = stack.pop() {
				match shape {
					egui::Shape::Text(text) => {
						texts.push((text.galley.job.text.clone(), text.visual_bounding_rect()))
					}
					egui::Shape::Vec(shapes) => stack.extend(shapes),
					_ => {}
				}
			}
		}
		texts
	}

	fn press_at(at: egui::Pos2) -> Vec<egui::Event> {
		[true, false]
			.into_iter()
			.map(|pressed| egui::Event::PointerButton {
				pos: at,
				button: egui::PointerButton::Primary,
				pressed,
				modifiers: Default::default(),
			})
			.collect()
	}

	/// Checks that a menu choice runs with the session it was made in, and is dropped when
	/// the account or connection changed before it was dispatched.
	#[test]
	fn context_menu_choice_is_bound_to_the_session_that_made_it() {
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
		let mut shop = ExtensionUi::default();
		let mut enabled = entry();
		enabled.enabled = true;
		enabled.manifest.capabilities = vec![Capability::ContextMenus];
		enabled.manifest.actions = vec![extensions::Action {
			id: "copy".into(),
			label: "Copy link".into(),
			surface: Surface::Server,
			icon: None,
			placement: None,
			menu: None,
			toggle: false,
			icon_on: None,
			needs_draft: false,
		}];
		shop.set_entries(vec![enabled]);
		let target = extensions::MenuTarget::Server {
			guild_id: "10".into(),
		};
		// Each pass publishes the menu, draws the entry and clicks it when asked, then the
		// next pass dispatches the choice.
		let choose = |shop: &mut ExtensionUi, state: &State| {
			let mut at = None;
			for click in [false, true] {
				let events = at.map(press_at).filter(|_| click).unwrap_or_default();
				ctx.run_ui(
					egui::RawInput {
						events,
						..Default::default()
					},
					|ui| {
						shop.context_menus(ui.ctx(), state);
						context_menu_entries(ui, &target);
						at = Some(ui.min_rect().left_top() + egui::vec2(20.0, 10.0));
					},
				)
				.drop_without_applying_deltas();
			}
		};
		choose(&mut shop, &state);
		ctx.run_ui(Default::default(), |ui| {
			shop.context_menus(ui.ctx(), &state)
		})
		.drop_without_applying_deltas();
		let [ExtensionRequest::Invoke { context, .. }] = shop.requests.as_slice() else {
			panic!("one invocation queued: {}", shop.requests.len())
		};
		assert_eq!(context.generation, state.generation);
		shop.requests.clear();
		// A choice made before the session changed is not run for the new one.
		choose(&mut shop, &state);
		state.generation += 1;
		ctx.run_ui(Default::default(), |ui| {
			shop.context_menus(ui.ctx(), &state)
		})
		.drop_without_applying_deltas();
		assert!(shop.requests.is_empty(), "stale choice dropped");
		assert!(
			shop.notices
				.back()
				.is_some_and(|(_, text)| text.contains("discarded"))
		);
	}

	/// Checks that only enabled plugins' actions for the clicked menu are listed and that choosing
	/// one invokes the plugin once with the menu's target.
	#[test]
	fn context_menu_lists_enabled_actions_for_its_target_and_invokes_with_ids() {
		let ctx = egui::Context::default();
		let state = test_support::demo_state();
		let mut shop = ExtensionUi::default();
		let action = |id: &str, label: &str, surface| extensions::Action {
			id: id.into(),
			label: label.into(),
			surface,
			icon: None,
			placement: None,
			menu: None,
			toggle: false,
			icon_on: None,
			needs_draft: false,
		};
		let mut enabled = entry();
		enabled.enabled = true;
		enabled.manifest.capabilities = vec![Capability::ContextMenus];
		enabled.manifest.actions = vec![
			action("copy", "Copy link", Surface::User),
			action("server", "Server only", Surface::Server),
		];
		let mut disabled = entry();
		disabled.manifest.id = "synthetic.off".into();
		disabled.manifest.capabilities = vec![Capability::ContextMenus];
		disabled.manifest.actions = vec![action("off", "Disabled thing", Surface::User)];
		shop.set_entries(vec![enabled, disabled]);
		// Kept grouped, the plugin's entries sit in the "Extensions" submenu.
		shop.set_grouped(["synthetic.words".to_string()].into());
		let extensions_label = crate::i18n::translate("timeline-message-actions-extensions");
		let user = extensions::MenuTarget::User {
			user_id: "11".into(),
			guild_id: Some("22".into()),
			channel_id: None,
		};
		let channel = extensions::MenuTarget::Channel {
			channel_id: "33".into(),
			guild_id: None,
		};
		// Entries are published during the first frame and read by menus from then on.
		context_frame(&ctx, &mut shop, &state, vec![], &channel);
		let texts = context_frame(&ctx, &mut shop, &state, vec![], &channel);
		assert!(
			!texts.iter().any(|(text, _)| *text == extensions_label),
			"no submenu without an action for this menu"
		);
		let texts = context_frame(&ctx, &mut shop, &state, vec![], &user);
		let (_, submenu) = texts
			.iter()
			.find(|(text, _)| *text == extensions_label)
			.expect("enabled user action adds the submenu");
		let mut texts = context_frame(&ctx, &mut shop, &state, press_at(submenu.center()), &user);
		for _ in 0..3 {
			if texts.iter().any(|(text, _)| text == "Synthetic word tools") {
				break;
			}
			texts = context_frame(&ctx, &mut shop, &state, vec![], &user);
		}
		// Grouped plugins sit under their own name inside "Extensions".
		let (_, plugin) = texts
			.iter()
			.find(|(text, _)| text == "Synthetic word tools")
			.expect("Extensions lists the plugin by name")
			.clone();
		texts = context_frame(&ctx, &mut shop, &state, press_at(plugin.center()), &user);
		for _ in 0..3 {
			if texts.iter().any(|(text, _)| text == "Copy link") {
				break;
			}
			texts = context_frame(&ctx, &mut shop, &state, vec![], &user);
		}
		let (label, item) = texts
			.iter()
			.find(|(text, _)| text == "Copy link")
			.expect("the plugin's submenu lists the user action")
			.clone();
		assert!(
			!texts
				.iter()
				.any(|(text, _)| text.ends_with("Server only") || text.ends_with("Disabled thing")),
			"only enabled actions for the clicked menu are listed"
		);
		assert_eq!(label, "Copy link");
		assert!(shop.requests.is_empty());
		context_frame(&ctx, &mut shop, &state, press_at(item.center()), &user);
		context_frame(&ctx, &mut shop, &state, vec![], &user);
		let [ExtensionRequest::Invoke { id, invocation, .. }] = shop.requests.as_slice() else {
			panic!("one invocation queued: {:?}", shop.requests.len())
		};
		assert_eq!(id, "synthetic.words");
		assert_eq!(invocation.action, "copy");
		assert_eq!(invocation.menu_target.as_deref(), Some(&user));
		// The choice is consumed: later frames do not invoke again.
		context_frame(&ctx, &mut shop, &state, vec![], &user);
		assert_eq!(shop.requests.len(), 1);
	}

	/// Checks that a DM row's menu lists plugin user and channel actions for that DM, and that
	/// a user action receives the DM's IDs rather than those of the open server channel.
	#[test]
	fn dm_row_menu_targets_the_clicked_dm_not_the_open_conversation() {
		let ctx = egui::Context::default();
		let state = test_support::demo_state();
		let dm = state
			.channels
			.iter()
			.find(|c| c.guild.is_none() && c.kind == 1)
			.expect("demo has a one-to-one DM");
		assert_ne!(state.selected, Some(dm.id), "a server channel is open");
		let user = dm.recipients[0].clone();
		let mut shop = ExtensionUi::default();
		let mut enabled = entry();
		enabled.enabled = true;
		enabled.manifest.capabilities = vec![Capability::ContextMenus];
		enabled.manifest.actions = vec![
			extensions::Action {
				id: "copy".into(),
				label: "Copy link".into(),
				surface: Surface::User,
				icon: None,
				placement: None,
				menu: None,
				toggle: false,
				icon_on: None,
				needs_draft: false,
			},
			extensions::Action {
				id: "archive".into(),
				label: "Archive DM".into(),
				surface: Surface::Channel,
				icon: None,
				placement: None,
				menu: None,
				toggle: false,
				icon_on: None,
				needs_draft: false,
			},
		];
		shop.set_entries(vec![enabled]);
		// Kept grouped, the plugin's entries sit in the "Extensions" submenu.
		shop.set_grouped(["synthetic.words".to_string()].into());
		let (mut profile, mut action) = (crate::profiles::ProfileSession::default(), None);
		let mut frame = |shop: &mut ExtensionUi, events| {
			menu_frame(&ctx, shop, &state, events, |ui| {
				crate::user_menu::contents(
					ui,
					&state,
					&user,
					crate::user_menu::Place::Conversation(dm.id),
					&mut profile,
					&mut action,
					None,
				)
			})
		};
		frame(&mut shop, vec![]);
		let texts = frame(&mut shop, vec![]);
		let extensions_label = crate::i18n::translate("timeline-message-actions-extensions");
		let (_, submenu) = texts
			.iter()
			.find(|(text, _)| *text == extensions_label)
			.expect("DM row offers the plugin submenu")
			.clone();
		let mut texts = frame(&mut shop, press_at(submenu.center()));
		for _ in 0..3 {
			if texts.iter().any(|(text, _)| text == "Synthetic word tools") {
				break;
			}
			texts = frame(&mut shop, vec![]);
		}
		for heading in [
			"extensions-ui-menu-group-user",
			"extensions-ui-menu-group-conversation",
		] {
			let heading = crate::i18n::translate(heading);
			assert!(
				texts.iter().any(|(text, _)| *text == heading),
				"{heading} heads its group"
			);
		}
		// One plugin submenu under each group: user actions, then the DM's channel actions.
		let mut plugins: Vec<egui::Rect> = texts
			.iter()
			.filter(|(text, _)| text == "Synthetic word tools")
			.map(|(_, rect)| *rect)
			.collect();
		plugins.sort_by(|a, b| a.top().total_cmp(&b.top()));
		assert_eq!(
			plugins.len(),
			2,
			"channel actions for the DM sit beside user actions"
		);
		let mut texts = frame(&mut shop, press_at(plugins[0].center()));
		for _ in 0..3 {
			if texts.iter().any(|(text, _)| text == "Copy link") {
				break;
			}
			texts = frame(&mut shop, vec![]);
		}
		let (_, item) = texts
			.iter()
			.find(|(text, _)| text == "Copy link")
			.expect("user action listed")
			.clone();
		frame(&mut shop, press_at(item.center()));
		frame(&mut shop, vec![]);
		let [ExtensionRequest::Invoke { invocation, .. }] = shop.requests.as_slice() else {
			panic!("one invocation queued: {:?}", shop.requests.len())
		};
		assert_eq!(
			invocation.menu_target.as_deref(),
			Some(&extensions::MenuTarget::User {
				user_id: user.id.to_string(),
				guild_id: None,
				channel_id: Some(dm.id.to_string()),
			})
		);
		// The channel action, chosen separately, targets the clicked DM too.
		shop.requests.clear();
		frame(&mut shop, vec![]);
		let texts = frame(&mut shop, vec![]);
		let (_, submenu) = texts
			.iter()
			.find(|(text, _)| *text == extensions_label)
			.expect("DM row still offers the plugin submenu")
			.clone();
		let mut texts = frame(&mut shop, press_at(submenu.center()));
		for _ in 0..3 {
			if texts
				.iter()
				.filter(|(text, _)| text == "Synthetic word tools")
				.count()
				== 2
			{
				break;
			}
			texts = frame(&mut shop, vec![]);
		}
		let mut plugins: Vec<egui::Rect> = texts
			.iter()
			.filter(|(text, _)| text == "Synthetic word tools")
			.map(|(_, rect)| *rect)
			.collect();
		plugins.sort_by(|a, b| a.top().total_cmp(&b.top()));
		let mut texts = frame(&mut shop, press_at(plugins[1].center()));
		for _ in 0..3 {
			if texts.iter().any(|(text, _)| text.ends_with("Archive DM")) {
				break;
			}
			texts = frame(&mut shop, vec![]);
		}
		let (_, item) = texts
			.iter()
			.find(|(text, _)| text.ends_with("Archive DM"))
			.expect("channel action listed")
			.clone();
		frame(&mut shop, press_at(item.center()));
		frame(&mut shop, vec![]);
		let [ExtensionRequest::Invoke { invocation, .. }] = shop.requests.as_slice() else {
			panic!("one invocation queued: {:?}", shop.requests.len())
		};
		assert_eq!(invocation.action, "archive");
		assert_eq!(
			invocation.menu_target.as_deref(),
			Some(&extensions::MenuTarget::Channel {
				channel_id: dm.id.to_string(),
				guild_id: None,
			})
		);
	}

	/// Checks that profile role chips open a menu only while a plugin offers a role action, and
	/// that choosing it sends the role's IDs, name and color.
	#[test]
	fn role_chips_open_plugin_role_actions_only_when_offered() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut state = test_support::chat_demo_state();
		let mut snapshot = test_support::permission_snapshot(&state);
		let guild = snapshot.guilds[0].id;
		snapshot.guilds[0]
			.roles
			.as_mut()
			.unwrap()
			.push(model::permissions::Role {
				name: "Moderator".into(),
				color: 0x3498db,
				secondary_color: None,
				tertiary_color: None,
				position: 1,
				hoist: false,
				managed: false,
				id: Id(77),
				bits: 0,
			});
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::Permissions(client_core::permissions::Event::Snapshot(
				snapshot,
			)),
		});
		let profile = model::GuildProfile {
			guild,
			roles: vec![Id(77)],
			nick: None,
			avatar: None,
			banner: None,
			bio: String::new(),
			pronouns: String::new(),
			joined_at: None,
		};
		ctx.enable_accesskit();
		let mut shop = ExtensionUi::default();
		// Accessibility nodes of the latest frame: role and label.
		let nodes = std::cell::RefCell::new(Vec::new());
		let frame = |shop: &mut ExtensionUi, events: Vec<egui::Event>| {
			let input = egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(400.0, 300.0),
				)),
				events,
				..Default::default()
			};
			let mut output = ctx.run_ui(input, |ui| {
				shop.context_menus(ui.ctx(), &state);
				let theme = crate::profiles::Theme::new(&crate::design::palette(ui), None);
				crate::profiles::role_chips(ui, &theme, &state, Id(42), &profile);
			});
			output.textures_delta.clear();
			*nodes.borrow_mut() = output
				.platform_output
				.accesskit_update
				.as_ref()
				.map(|update| {
					update
						.nodes
						.iter()
						.map(|(_, node)| (node.role(), node.label().unwrap_or_default().to_owned()))
						.collect()
				})
				.unwrap_or_default();
			let mut texts = Vec::new();
			for clipped in &output.shapes {
				let mut stack = vec![&clipped.shape];
				while let Some(shape) = stack.pop() {
					match shape {
						egui::Shape::Text(text) => {
							texts.push((text.galley.job.text.clone(), text.visual_bounding_rect()))
						}
						egui::Shape::Vec(shapes) => stack.extend(shapes),
						_ => {}
					}
				}
			}
			texts
		};
		let secondary = |at: egui::Pos2| {
			[true, false]
				.into_iter()
				.map(|pressed| egui::Event::PointerButton {
					pos: at,
					button: egui::PointerButton::Secondary,
					pressed,
					modifiers: Default::default(),
				})
				.collect::<Vec<_>>()
		};
		let chip = |texts: &[(String, egui::Rect)]| {
			texts
				.iter()
				.find(|(text, _)| text == "Moderator")
				.expect("role chip is drawn")
				.1
				.center()
		};
		let extensions_label = crate::i18n::translate("timeline-message-actions-extensions");
		let chip_label = format!("Moderator, #3498DB, {extensions_label}");
		let chip_id = egui::Id::unique(("profile-role-chip", guild, Id(42), Id(77)));
		// Without a role action the chip keeps its plain hover behavior: no menu and no button.
		let texts = frame(&mut shop, vec![]);
		frame(&mut shop, secondary(chip(&texts)));
		assert!(!egui::Popup::is_any_open(&ctx), "no menu opens");
		frame(&mut shop, vec![]);
		assert!(!egui::Popup::is_any_open(&ctx), "no menu opens later");
		assert!(
			!nodes
				.borrow()
				.iter()
				.any(|(role, _)| *role == egui::Role::Button),
			"a plain chip is not announced as a button"
		);
		let mut offered = entry();
		offered.enabled = true;
		offered.manifest.capabilities = vec![Capability::ContextMenus];
		offered.manifest.actions = vec![extensions::Action {
			id: "copy-color".into(),
			label: "Copy role color".into(),
			surface: Surface::Role,
			icon: None,
			placement: None,
			menu: None,
			toggle: false,
			icon_on: None,
			needs_draft: false,
		}];
		shop.set_entries(vec![offered]);
		frame(&mut shop, vec![]);
		let texts = frame(&mut shop, vec![]);
		assert!(
			nodes
				.borrow()
				.iter()
				.any(|(role, label)| *role == egui::Role::Button && *label == chip_label),
			"the offered chip is a button named after the role: {:?}",
			nodes.borrow()
		);
		let menu_open = |shop: &mut ExtensionUi, mut texts: Vec<(String, egui::Rect)>| {
			for _ in 0..3 {
				if texts
					.iter()
					.any(|(text, _)| text.ends_with("Copy role color"))
				{
					break;
				}
				texts = frame(shop, vec![]);
			}
			texts
		};
		let texts = frame(&mut shop, secondary(chip(&texts)));
		let texts = menu_open(&mut shop, texts);
		let item = texts
			.iter()
			.find(|(text, _)| text.ends_with("Copy role color"))
			.expect("role menu lists the action")
			.1
			.center();
		frame(&mut shop, press_at(item));
		frame(&mut shop, vec![]);
		let [ExtensionRequest::Invoke { invocation, .. }] = shop.requests.as_slice() else {
			panic!("one invocation queued: {}", shop.requests.len())
		};
		let expected = extensions::MenuTarget::Role {
			guild_id: guild.to_string(),
			role_id: "77".into(),
			user_id: Some("42".into()),
			name: "Moderator".into(),
			color: 0x3498db,
		};
		assert_eq!(invocation.action, "copy-color");
		assert_eq!(invocation.menu_target.as_deref(), Some(&expected));
		shop.requests.clear();
		// The chip is a button, so a primary click, Enter or Space while focused, and a screen
		// reader's click all open the same menu without running an action.
		let key = |key: egui::Key| {
			[true, false]
				.into_iter()
				.map(|pressed| egui::Event::Key {
					key,
					physical_key: None,
					pressed,
					repeat: false,
					modifiers: Default::default(),
				})
				.collect::<Vec<_>>()
		};
		let accessible_click = vec![egui::Event::AccessKitActionRequest(
			egui::accesskit::ActionRequest {
				action: egui::accesskit::Action::Click,
				target_tree: egui::accesskit::TreeId::ROOT,
				target_node: chip_id.accesskit_id(),
				data: None,
			},
		)];
		// `true`: the keyboard focus is first moved onto the chip; `false`: it stays elsewhere,
		// as when a screen reader clicks a control the user never tabbed to.
		for (input, activation, focused) in [
			("primary click", None, false),
			("Enter", Some(key(egui::Key::Enter)), true),
			("Space", Some(key(egui::Key::Space)), true),
			("screen reader click", Some(accessible_click.clone()), true),
			(
				"unfocused screen reader click",
				Some(accessible_click),
				false,
			),
		] {
			for _ in 0..3 {
				if !egui::Popup::is_any_open(&ctx) {
					break;
				}
				frame(&mut shop, key(egui::Key::Escape));
			}
			assert!(
				!egui::Popup::is_any_open(&ctx),
				"{input}: menu closed first"
			);
			let texts = frame(&mut shop, vec![]);
			if focused {
				ctx.memory_mut(|memory| memory.request_focus(chip_id));
				frame(&mut shop, vec![]);
			} else {
				ctx.memory_mut(|memory| memory.surrender_focus(chip_id));
				frame(&mut shop, vec![]);
				assert!(
					!ctx.memory(|memory| memory.has_focus(chip_id)),
					"{input}: the chip is not focused"
				);
			}
			let events = activation.unwrap_or_else(|| press_at(chip(&texts)));
			let texts = frame(&mut shop, events);
			let texts = menu_open(&mut shop, texts);
			assert!(
				texts
					.iter()
					.any(|(text, _)| text.ends_with("Copy role color")),
				"{input} opens the role menu"
			);
			frame(&mut shop, vec![]);
			assert!(
				shop.requests.is_empty(),
				"{input}: opening the menu does not invoke the action"
			);
		}
		// Choosing the action from a menu opened by a primary click sends the same target.
		let texts = frame(&mut shop, vec![]);
		let item = texts
			.iter()
			.find(|(text, _)| text.ends_with("Copy role color"))
			.expect("role menu stays open")
			.1
			.center();
		frame(&mut shop, press_at(item));
		frame(&mut shop, vec![]);
		let [ExtensionRequest::Invoke { invocation, .. }] = shop.requests.as_slice() else {
			panic!("one invocation queued: {}", shop.requests.len())
		};
		assert_eq!(invocation.action, "copy-color");
		assert_eq!(invocation.menu_target.as_deref(), Some(&expected));
	}

	#[test]
	fn catalog_refresh_preserves_only_unchanged_reviewed_consent() {
		let mut shop = ExtensionUi::default();
		let mut available = entry();
		available.reviewed = true;
		let mut updated = available.manifest.clone();
		updated.version = "2.0.0".into();
		available.update_manifest = Some(updated.clone());
		let mut proposed = available.clone();
		proposed.manifest = updated;
		shop.offer_import(proposed.clone());
		shop.consent.as_mut().unwrap().grants = vec![Capability::Composer];
		shop.set_entries(vec![available.clone()]);
		assert_eq!(
			shop.consent.as_ref().unwrap().grants,
			vec![Capability::Composer]
		);
		for change in 0..4 {
			shop.offer_import(proposed.clone());
			let mut changed = available.clone();
			match change {
				0 => changed.sha256 = "b".repeat(64),
				1 => changed
					.update_manifest
					.as_mut()
					.unwrap()
					.capabilities
					.clear(),
				2 => changed.cleanup_pending = true,
				_ => {}
			}
			shop.set_entries(if change == 3 { vec![] } else { vec![changed] });
			assert!(shop.consent.is_none());
		}
		shop.offer_import(entry());
		shop.set_entries(vec![]);
		assert!(
			shop.consent.is_some(),
			"unrelated refresh preserves a local import"
		);
	}

	fn frame(
		ctx: &egui::Context,
		extensions: &mut ExtensionUi,
		width: f32,
		events: Vec<egui::Event>,
	) -> Vec<(String, egui::Rect)> {
		fn collect(shape: &egui::Shape, labels: &mut Vec<(String, egui::Rect)>) {
			match shape {
				egui::Shape::Text(text) => {
					labels.push((text.galley.job.text.clone(), text.visual_bounding_rect()))
				}
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						collect(shape, labels);
					}
				}
				_ => {}
			}
		}
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(width, 1000.0),
				)),
				events,
				focused: true,
				..Default::default()
			},
			|ui| {
				if extensions.previewing_theme() {
					extensions.theme_preview_bar(ui, 0.0);
				} else {
					extensions.settings(ui, &State::default());
				}
			},
		);
		let mut labels = vec![];
		for shape in &output.shapes {
			collect(&shape.shape, &mut labels);
		}
		output.drop_without_applying_deltas();
		labels
	}
	fn click(
		ctx: &egui::Context,
		extensions: &mut ExtensionUi,
		width: f32,
		labels: &[(String, egui::Rect)],
		label: &str,
	) {
		let pos = labels
			.iter()
			.find(|(text, _)| text == label)
			.unwrap_or_else(|| panic!("Missing {label}"))
			.1
			.center();
		for pressed in [true, false] {
			frame(
				ctx,
				extensions,
				width,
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
	#[test]
	fn consent_requires_explicit_grant_and_cleanup_stays_available() {
		for width in [320.0, 900.0] {
			for theme in [egui::ThemePreference::Dark, egui::ThemePreference::Light] {
				let ctx = egui::Context::default();
				ctx.set_theme(theme);
				let mut extensions = ExtensionUi::default();
				extensions.set_entries(vec![entry()]);
				extensions.offer_import(entry());
				frame(&ctx, &mut extensions, width, vec![]);
				let labels = frame(&ctx, &mut extensions, width, vec![]);
				extensions.requests.clear();
				click(&ctx, &mut extensions, width, &labels, "Enable");
				assert!(
					extensions.requests.is_empty(),
					"Permission must be granted before enable"
				);
				click(
					&ctx,
					&mut extensions,
					width,
					&labels,
					capability_label(Capability::Composer),
				);
				let labels = frame(&ctx, &mut extensions, width, vec![]);
				click(&ctx, &mut extensions, width, &labels, "Enable");
				assert!(
					matches!(extensions.requests.as_slice(), [ExtensionRequest::Enable { grants, sha256, reviewed, .. }] if grants == &[Capability::Composer] && sha256 == &"a".repeat(64) && !reviewed)
				);

				extensions.requests.clear();
				extensions.offer_import(entry());
				let labels = frame(&ctx, &mut extensions, width, vec![]);
				click(&ctx, &mut extensions, width, &labels, "Cancel");
				let mut reviewed_entry = entry();
				reviewed_entry.reviewed = true;
				reviewed_entry.sha256 = "b".repeat(64);
				extensions.set_entries(vec![reviewed_entry]);
				let labels = frame(&ctx, &mut extensions, width, vec![]);
				// Re-enabling a reviewed plugin goes through its details dialog.
				click(
					&ctx,
					&mut extensions,
					width,
					&labels,
					"Synthetic word tools",
				);
				frame(&ctx, &mut extensions, width, vec![]);
				let labels = frame(&ctx, &mut extensions, width, vec![]);
				click(&ctx, &mut extensions, width, &labels, "Review & enable");
				let labels = frame(&ctx, &mut extensions, width, vec![]);
				click(
					&ctx,
					&mut extensions,
					width,
					&labels,
					capability_label(Capability::Composer),
				);
				let labels = frame(&ctx, &mut extensions, width, vec![]);
				click(&ctx, &mut extensions, width, &labels, "Enable");
				assert!(
					matches!(extensions.requests.as_slice(), [ExtensionRequest::Enable { sha256, reviewed: true, .. }] if sha256 == &"b".repeat(64))
				);
				extensions.requests.clear();
				let mut pending = entry();
				pending.cleanup_pending = true;
				extensions.set_entries(vec![pending]);
				extensions.busy = true;
				frame(&ctx, &mut extensions, width, vec![]);
				let labels = frame(&ctx, &mut extensions, width, vec![]);
				click(
					&ctx,
					&mut extensions,
					width,
					&labels,
					"Synthetic word tools",
				);
				frame(&ctx, &mut extensions, width, vec![]);
				let labels = frame(&ctx, &mut extensions, width, vec![]);
				click(&ctx, &mut extensions, width, &labels, "Retry cleanup");
				assert!(matches!(
					extensions.requests.as_slice(),
					[ExtensionRequest::Disable { .. }]
				));
			}
		}
	}

	#[test]
	fn shop_previews_load_visible_cards_once_and_evict_with_metadata() {
		for width in [320.0, 900.0] {
			let ctx = egui::Context::default();
			let mut shop = ExtensionUi::default();
			shop.preview_themes(true);
			let entries: Vec<_> = (0..30)
				.map(|i| {
					let mut entry = entry();
					entry.manifest.kind = ExtensionKind::Theme;
					entry.manifest.id = format!("plugin-{i}");
					entry.preview = Some(extensions::Preview {
						url: "https://example.com/preview.png".into(),
						sha256: "a".repeat(64),
						download_bytes: 123,
					});
					entry
				})
				.collect();
			shop.set_entries(entries.clone());
			frame(&ctx, &mut shop, width, vec![]);
			shop.requests.clear();
			frame(&ctx, &mut shop, width, vec![]);
			assert!(
				shop.previews.len() < entries.len(),
				"offscreen cards must not fetch images"
			);
			shop.requests.clear();
			frame(&ctx, &mut shop, width, vec![]);
			assert!(
				shop.requests.is_empty(),
				"pending previews must be deduplicated"
			);
			for entry in &entries {
				shop.preview_clock += 2;
				shop.preview_fixture_image(
					entry.manifest.id.clone(),
					egui::ColorImage::filled([640, 360], egui::Color32::BLUE),
				);
			}
			assert_eq!(shop.previews.len(), MAX_PREVIEWS);
			assert_eq!(
				shop.previews
					.values()
					.filter_map(|preview| preview.image.as_ref())
					.map(|image| image.pixels().len() * 4)
					.sum::<usize>(),
				22_118_400
			);
			shop.receive_preview(
				"plugin-19".into(),
				Some(egui::ColorImage::filled([641, 1], egui::Color32::BLUE)),
			);
			assert!(shop.previews["plugin-19"].image.is_none());
			let mut changed = entries;
			for entry in &mut changed {
				entry.preview.as_mut().unwrap().sha256 = "b".repeat(64);
			}
			shop.set_entries(changed);
			assert!(shop.previews.is_empty());
			shop.query = "missing creator".into();
			let labels = frame(&ctx, &mut shop, width, vec![]);
			assert!(labels.iter().any(|(text, _)| text == "No matches"));
			assert!(shop.previews.is_empty());
		}

		{
			let ctx = egui::Context::default();
			let mut shop = ExtensionUi::default();
			shop.preview_themes(true);
			shop.set_entries(
				(0..20)
					.map(|i| {
						let mut entry = entry();
						entry.manifest.kind = ExtensionKind::Theme;
						entry.manifest.id = format!("plugin-{i}");
						entry.preview = Some(extensions::Preview {
							url: "https://example.com/image.png".into(),
							sha256: "a".repeat(64),
							download_bytes: 123,
						});
						entry
					})
					.collect(),
			);
			for _ in 0..5 {
				ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(900.0, 8000.0),
						)),
						..Default::default()
					},
					|ui| shop.settings(ui, &State::default()),
				)
				.drop_without_applying_deltas();
				for request in std::mem::take(&mut shop.requests) {
					if let ExtensionRequest::Preview { id } = request {
						shop.receive_preview(
							id,
							Some(egui::ColorImage::filled([1, 1], egui::Color32::BLUE)),
						);
					}
				}
			}
			let retained: Vec<_> = shop.previews.keys().cloned().collect();
			assert_eq!(retained.len(), 20, "every visible card keeps its thumbnail");
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 8000.0),
					)),
					..Default::default()
				},
				|ui| shop.settings(ui, &State::default()),
			)
			.drop_without_applying_deltas();
			assert!(shop.requests.is_empty());
			shop.receive_preview(
				"plugin-19".into(),
				Some(egui::ColorImage::filled([1, 1], egui::Color32::BLUE)),
			);
			assert_eq!(
				shop.previews.keys().cloned().collect::<Vec<_>>(),
				retained,
				"late offscreen images cannot evict visible previews"
			);
		}
	}

	#[test]
	fn queued_actions_and_closed_results_are_bounded() {
		let mut extensions = ExtensionUi::default();
		for _ in 0..10 {
			extensions.queue(&egui::Context::default(), ExtensionRequest::RefreshCatalog);
		}
		assert_eq!(extensions.requests.len(), 4);
		assert!(!extensions.notices.is_empty());
		extensions.reset_runtime();
		assert!(extensions.requests.is_empty());
		extensions.queue(
			&egui::Context::default(),
			ExtensionRequest::Invoke {
				id: "test".into(),
				invocation: Invocation {
					composer: Some("x".repeat(4 * extensions::MAX_IO_BYTES)),
					..Default::default()
				},
				context: ExtensionContext::capture(&State::default(), false),
			},
		);
		assert!(extensions.requests.is_empty());
	}
	#[test]
	fn proposal_requires_unchanged_account_conversation_and_draft() {
		let mut state = State {
			selected: Some(Id(1)),
			..Default::default()
		};
		state.drafts.insert(Id(1), "original".into());
		let context = ExtensionContext::capture(&state, true);
		state.generation += 1;
		assert!(!apply_proposal(&mut state, &context, "changed"));
		state.generation -= 1;
		state.selected = Some(Id(2));
		assert!(!apply_proposal(&mut state, &context, "changed"));
		state.selected = Some(Id(1));
		state.drafts.insert(Id(1), "new draft".into());
		assert!(!apply_proposal(&mut state, &context, "changed"));
		state.drafts.insert(Id(1), "original".into());
		assert!(!apply_proposal(
			&mut state,
			&context,
			&"x".repeat(client_core::MAX_CONTENT + 1)
		));
		assert!(apply_proposal(&mut state, &context, "changed"));
		assert_eq!(state.drafts[&Id(1)], "changed");
		let link = "https://example.org/song.mp3";
		state.drafts.insert(
			Id(2),
			"a".repeat(MAX_DRAFT_BYTES - "changed".len() - link.len()),
		);
		assert!(!insert_media_link(&mut state, link));
		assert_eq!(state.drafts[&Id(1)], "changed");
		state.drafts.remove(&Id(2));
		assert!(insert_media_link(&mut state, link));
		assert_eq!(state.drafts[&Id(1)], format!("changed {link}"));
		state.drafts.insert(Id(1), "x".repeat(3000));
		state.premium_type = 2;
		assert!(insert_media_link(&mut state, link));
		assert!(state.drafts[&Id(1)].ends_with(link));
	}
}
