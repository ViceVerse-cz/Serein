use local_store::AppPreferences;

pub const MIN_WINDOW_SIZE: [u32; 2] = [600, 520];
pub const DEFAULT_WINDOW_SIZE: [u32; 2] = [1120, 760];

#[derive(Default)]
pub struct Settings {
	pub current: AppPreferences,
	pub loaded: bool,
	pub state: crate::toggle_setting::Settings,
	/// Snapshot last handed to the storage worker, and what it last acknowledged.
	/// A failed write keeps its value uncommitted here, so the next `save` retries
	/// it even when nothing else changed, without overwriting a newer edit.
	pending: Option<AppPreferences>,
	committed: Option<AppPreferences>,
	/// Consecutive worker/sync write failures, driving `retry_after` backoff.
	sync_failures: u32,
	retry_after: Option<std::time::Instant>,
}

/// The rules as they may be persisted: valid ones only, in order, within the
/// count and total-size bounds. A half-typed rule (empty search text) is simply
/// not saved yet instead of blocking every other preference save, and a saved
/// row that somehow carries invalid rules loses them rather than the lot.
fn bounded_text_replace_rules(rules: &[model::TextReplaceRule]) -> Vec<model::TextReplaceRule> {
	let mut kept = Vec::new();
	let mut bytes = 0usize;
	for rule in rules.iter().filter(|rule| rule.valid()) {
		if kept.len() >= model::MAX_TEXT_REPLACE_RULES
			|| bytes + rule.bytes() > model::MAX_TEXT_REPLACE_TOTAL_BYTES
		{
			break;
		}
		bytes += rule.bytes();
		kept.push(rule.clone());
	}
	kept
}

impl Settings {
	pub fn from_preferences(value: Result<AppPreferences, local_store::StoreError>) -> Self {
		let mut settings = Self {
			loaded: value.is_ok(),
			current: value.unwrap_or_default(),
			..Self::default()
		};
		settings.state.failed = !settings.loaded;
		if settings.loaded {
			settings.pending = Some(settings.current.clone());
			settings.committed = settings.pending.clone();
		}
		settings
	}
	/// The store already holds `current`: a revert to the committed snapshot
	/// needs no write, so drop the stale dirty/failure state (and snapshot).
	fn reconcile_committed(&mut self) {
		if !self.state.saving
			&& self.committed.is_some()
			&& self.committed.as_ref() == Some(&self.current)
		{
			self.state.dirty = false;
			self.state.failed = false;
			self.sync_failures = 0;
			self.retry_after = None;
			if self.pending != self.committed {
				self.pending = self.committed.clone();
			}
		}
	}
	/// Whether an automatic retry may run yet; a new snapshot bypasses this.
	pub fn retry_ready(&self) -> bool {
		self.retry_after
			.is_none_or(|deadline| std::time::Instant::now() >= deadline)
	}
	/// How long until the next automatic retry is due, if one is scheduled.
	pub fn retry_delay(&self) -> Option<std::time::Duration> {
		self.retry_after
			.map(|deadline| deadline.saturating_duration_since(std::time::Instant::now()))
	}
	fn note_sync_failure(&mut self) {
		self.state.failed = true;
		self.sync_failures = self.sync_failures.saturating_add(1);
		let shift = self.sync_failures.saturating_sub(1).min(5);
		self.retry_after =
			Some(std::time::Instant::now() + std::time::Duration::from_millis(250 << shift));
	}
	pub fn save(&mut self, cache: Option<&crate::cache::Cache>, generation: u64) -> bool {
		// Never replace an unread preference row with startup defaults after a read failure.
		if !self.loaded {
			self.state.failed = true;
			return false;
		}
		if !self.state.dirty || self.state.saving {
			return false;
		}
		if !self.current.is_valid() {
			// Window geometry changes without `observe`; the remembered folder gives way to it too.
			// `pending` keeps the exact handed-over snapshot until its result arrives.
			self.current.save_folder = None;
		}
		self.reconcile_committed();
		if !self.state.dirty {
			return false;
		}
		// Back off after failed writes; a newer snapshot retries immediately.
		// Queue rejections never arm this, so a full queue still retries next frame.
		if !self.retry_ready() && self.pending.as_ref() == Some(&self.current) {
			return false;
		}
		let accepted = cache.is_some_and(|cache| {
			cache.queue(
				generation,
				model::Id(0),
				crate::cache::Operation::SaveAppPreferences(Box::new(self.current.clone())),
			)
		});
		if accepted {
			self.pending = Some(self.current.clone());
		}
		// A full cache queue must not turn a device preference into a session-only change.
		self.state.dirty = !accepted;
		self.state.saving = accepted;
		self.state.failed = !accepted;
		accepted
	}
	/// Keeps the folder of the last saved attachment, unless the preferences could not be
	/// stored with it.
	pub fn remember_save_folder(&mut self, folder: String) {
		if self.current.save_folder.as_ref() == Some(&folder) {
			// A repeat save to the same folder retries a write that never committed.
			if self.committed.as_ref().is_some_and(|committed| {
				committed.save_folder.as_ref() == Some(&folder) && committed == &self.current
			}) {
				return;
			}
			if self.current.is_valid() {
				self.state.dirty = true;
				self.sync_failures = 0;
				self.retry_after = None;
			}
			return;
		}
		let previous = self.current.save_folder.replace(folder);
		if self.current.is_valid() {
			self.state.dirty = true;
			self.sync_failures = 0;
			self.retry_after = None;
		} else {
			self.current.save_folder = previous;
		}
	}
	/// Whether the latest snapshot still needs a (re)try: edited since the last
	/// save, or handed over but never acknowledged as stored.
	/// Whether the handed-over snapshot is known to be stored and still current.
	pub fn durable(&self) -> bool {
		self.loaded
			&& !self.state.saving
			&& self.pending.is_some()
			&& self.pending == self.committed
			&& self.committed.as_ref() == Some(&self.current)
	}
	/// Whether a write is in flight, edited since the last save, or handed over
	/// but never acknowledged as stored.
	pub fn awaiting_save(&self) -> bool {
		self.loaded && (self.state.saving || self.state.dirty || self.pending != self.committed)
	}
	pub fn uncommitted(&self) -> bool {
		self.loaded
			&& !self.state.saving
			&& (self.state.dirty || self.pending.is_some() && self.committed != self.pending)
	}
	/// Records a storage outcome for the snapshot `Settings::save` last handed over.
	/// Failure leaves that snapshot uncommitted and dirty, so a later save retries
	/// it unless a newer edit has already superseded it.
	pub fn acknowledge_save(&mut self, result: &Result<(), local_store::StoreError>) {
		self.state.saving = false;
		self.state.failed = result.is_err();
		match self.pending.clone() {
			Some(pending) if result.is_ok() => {
				self.committed = Some(pending.clone());
				self.sync_failures = 0;
				self.retry_after = None;
				if self.current == pending {
					self.state.dirty = false;
				}
			}
			Some(_) => {
				self.state.dirty = true;
				self.note_sync_failure();
			}
			None => {}
		}
	}
	/// Writes the current preferences synchronously, for when no later frame will
	/// run (window close / exit). Returns whether anything was stored.
	pub fn save_sync(&mut self) -> bool {
		// Never race the worker: its older snapshot may land after this write.
		if self.state.saving {
			return false;
		}
		if !self.loaded {
			self.state.failed = true;
			return false;
		}
		self.reconcile_committed();
		if self.committed.as_ref() == Some(&self.current) {
			return true;
		}
		if !self.current.is_valid() {
			self.current.save_folder = None;
		}
		if !self.current.is_valid() {
			self.note_sync_failure();
			return false;
		}
		let stored = local_store::LocalStore::open_default()
			.and_then(|store| store.save_app_preferences(&self.current.clone()))
			.is_ok();
		if stored {
			self.pending = Some(self.current.clone());
			self.committed = self.pending.clone();
			self.state.dirty = false;
			self.state.failed = false;
			self.sync_failures = 0;
			self.retry_after = None;
		} else {
			self.note_sync_failure();
		}
		stored
	}
	/// Marks changed, valid device preferences for asynchronous persistence.
	pub fn observe(&mut self, ui: &ui::MessagingUi) {
		let mut value = AppPreferences {
			window_geometry: self.current.window_geometry,
			save_folder: self.current.save_folder.clone(),
			language: ui.language.preference().map(str::to_owned),
			notifications_enabled: ui.notifications_enabled,
			auto_update: ui.updates.auto_update,
			update_nightly: ui.updates.nightly,
			notification_options: ui.notification_options,
			show_hidden_channels: ui.show_hidden_channels,
			text_sizes: ui.text_sizes,
			hide_nitro_emojis: ui.hide_nitro_emojis,
			convert_emoticons: ui.convert_emoticons,
			send_time_timestamps: ui.send_time_timestamps,
			text_replace_rules: bounded_text_replace_rules(&ui.text_replace_rules),
			text_replace_on_edits: ui.text_replace_on_edits,
			unindent_code_blocks: ui.unindent_code_blocks,
			username_display: ui.username_display,
			reduce_motion: ui.reduce_motion,
			dm_call_heights: ui.dm_call_heights,
			show_device_indicator: ui.show_device_indicator,
			hide_blocked_messages: ui.hide_blocked_messages,
			hide_ignored_messages: ui.hide_ignored_messages,
			hide_chat_server_tags: ui.hide_chat_server_tags,
			spoiler_media_style: ui.spoiler_media_style,
			preload_on_hover: ui.preload_on_hover,
			auto_idle: ui.auto_idle,
			hide_title_bar: ui.hide_title_bar,
			hide_window_decorations: ui.hide_window_decorations,
			custom_title_bar: ui.custom_title_bar,
			show_server_list: !ui.hide_server_list,
			gpu_preference: ui.gpu_preference,
			graphics_api: ui.graphics_api,
			steady_refresh_rate: ui.steady_refresh_rate,
			steady_refresh_prompted: ui.steady_refresh_prompted,
			primary_color: ui.primary_color,
			transparency_blur: ui.transparency_blur,
			transparency: ui.transparency,
			blur: ui.blur,
			voice_noise_suppression: ui.voice_processing.effective().suppression
				!= model::voice_settings::NoiseSuppression::Off,
			voice_processing: Some(ui.voice_processing),
			voice_microphone_quality: ui.voice_microphone_quality,
			voice_push_to_talk: ui.voice_push_to_talk,
			confirm_call_switch: !ui.skip_call_switch_confirmation,
			voice_muted: ui.voice_muted,
			voice_deafened: ui.voice_deafened,
			voice_input: ui.voice_input.clone(),
			voice_output: ui.voice_output.clone(),
			input_percent: ui.voice_gain.input_percent,
			output_percent: ui.voice_gain.output_percent,
			keybinds: ui.keybinds.clone(),
			expanded_folders: ui.expanded_folders.clone(),
			user_volumes: ui.voice_user_volume_overrides(),
			muted_users: ui.voice_user_mutes().to_vec(),
			cosmetics: ui.cosmetics,
			image_cache: ui.image_cache,
			time_format: ui.time_format,
			diagnostics_log: ui.diagnostics_log,
			setup_done: !ui.setup_pending,
			network_bypass: ui.network_bypass.clone(),
			grouped_plugins: ui.extensions.grouped().iter().cloned().collect(),
			plugin_bar_left: ui.extensions.bar_left,
		};
		if value != self.current {
			self.state.touched = true;
			if !value.is_valid() {
				// The remembered folder gives way to an edit that needs its space in the row.
				// `pending` keeps the exact handed-over snapshot until its result arrives.
				value.save_folder = None;
			}
			self.state.failed = !value.is_valid();
			if value.is_valid() {
				self.current = value;
				self.state.dirty = true;
				self.reconcile_committed();
			}
		}
	}
	/// Restores saved device preferences, including the opt-in composer conversion.
	pub fn apply(&self, ui: &mut ui::MessagingUi) {
		let value = &self.current;
		ui.language = ui::i18n::Language::from_preference(value.language.as_deref());
		ui::i18n::set_current(ui.language);
		ui.notifications_enabled = value.notifications_enabled;
		ui.updates.auto_update = value.auto_update;
		ui.updates.nightly = value.update_nightly;
		ui.notification_options = value.notification_options;
		ui.show_hidden_channels = value.show_hidden_channels;
		ui.text_sizes = value.text_sizes;
		ui.hide_nitro_emojis = value.hide_nitro_emojis;
		ui.convert_emoticons = value.convert_emoticons;
		ui.send_time_timestamps = value.send_time_timestamps;
		ui.text_replace_rules = bounded_text_replace_rules(&value.text_replace_rules);
		ui.text_replace_on_edits = value.text_replace_on_edits;
		ui.unindent_code_blocks = value.unindent_code_blocks;
		ui.username_display = value.username_display;
		ui.reduce_motion = value.reduce_motion;
		ui.dm_call_heights = value.dm_call_heights;
		ui.show_device_indicator = value.show_device_indicator;
		ui.hide_blocked_messages = value.hide_blocked_messages;
		ui.hide_ignored_messages = value.hide_ignored_messages;
		ui.hide_chat_server_tags = value.hide_chat_server_tags;
		ui.spoiler_media_style = value.spoiler_media_style;
		ui.preload_on_hover = value.preload_on_hover;
		ui.auto_idle = value.auto_idle;
		ui.hide_title_bar = value.hide_title_bar;
		ui.hide_window_decorations = value.hide_window_decorations;
		ui.custom_title_bar = value.custom_title_bar;
		ui.hide_server_list = !value.show_server_list;
		ui.gpu_preference = value.gpu_preference;
		ui.graphics_api = value.graphics_api;
		ui.steady_refresh_rate = value.steady_refresh_rate;
		// Like setup below: unreadable preferences must not ask again on every launch.
		ui.steady_refresh_prompted = !self.loaded || value.steady_refresh_prompted;
		ui.primary_color = value.primary_color;
		ui.transparency_blur = value.transparency_blur;
		ui.transparency = value.transparency;
		ui.blur = value.blur;
		ui.voice_processing = value.voice_processing.unwrap_or_else(|| {
			model::voice_settings::VoiceProcessing::from_legacy(value.voice_noise_suppression)
		});
		ui.voice_microphone_quality = value.voice_microphone_quality;
		ui.voice_push_to_talk = value.voice_push_to_talk;
		ui.skip_call_switch_confirmation = !value.confirm_call_switch;
		ui.voice_muted = value.voice_muted;
		ui.voice_deafened = value.voice_deafened;
		ui.voice_input.clone_from(&value.voice_input);
		ui.voice_output.clone_from(&value.voice_output);
		ui.voice_gain.input_percent = value.input_percent;
		ui.voice_gain.output_percent = value.output_percent;
		ui.keybinds = value.keybinds.clone();
		ui.expanded_folders.clone_from(&value.expanded_folders);
		ui.set_voice_user_volume_overrides(&value.user_volumes);
		ui.set_voice_user_mutes(&value.muted_users);
		ui.cosmetics = value.cosmetics;
		ui.image_cache = value.image_cache;
		ui.time_format = value.time_format;
		ui.diagnostics_log = value.diagnostics_log;
		ui.network_bypass = value.network_bypass.clone();
		ui.network_draft = value.network_bypass.clone();
		ui.extensions
			.set_grouped(value.grouped_plugins.iter().cloned().collect());
		ui.extensions.bar_left = value.plugin_bar_left;
		// Unreadable preferences fall back to defaults; never nag with setup on every launch.
		ui.setup_pending = self.loaded && !value.setup_done;
		ui::local_time::set_format(ui.time_format, ui.language);
	}
}

pub fn restore_window_geometry(
	window: &winit::window::Window,
	geometry: local_store::WindowGeometry,
) {
	let saved_monitor = geometry.position.and_then(|position| {
		window.available_monitors().find(|monitor| {
			let origin = monitor.position();
			let size = monitor.size();
			i64::from(position[0]) >= i64::from(origin.x)
				&& i64::from(position[1]) >= i64::from(origin.y)
				&& i64::from(position[0]) < i64::from(origin.x) + i64::from(size.width)
				&& i64::from(position[1]) < i64::from(origin.y) + i64::from(size.height)
		})
	});
	let position = saved_monitor.as_ref().and(geometry.position);
	let Some(monitor) = saved_monitor
		.or_else(|| window.current_monitor())
		.or_else(|| window.available_monitors().next())
	else {
		return;
	};
	let origin = monitor.position();
	let available = monitor.size();
	if available.width == 0 || available.height == 0 {
		return;
	}
	// Move onto the saved monitor first so Windows applies its DPI change before fitting.
	let movable = window.outer_position().is_ok();
	if let (Some(position), true) = (position, movable) {
		window.set_outer_position(winit::dpi::PhysicalPosition::new(position[0], position[1]));
	}
	let scale_factor = if position.is_some() {
		monitor.scale_factor()
	} else {
		window.scale_factor()
	};
	let inner = window.inner_size();
	let outer = window.outer_size();
	let frame = [
		outer.width.saturating_sub(inner.width),
		outer.height.saturating_sub(inner.height),
	];
	// Wayland may not have reported its configured size before the first frame.
	let requested = winit::dpi::LogicalSize::new(geometry.size[0], geometry.size[1])
		.to_physical::<u32>(scale_factor);
	let minimum = window_minimum(available, frame, scale_factor);
	let position = position.or_else(|| {
		window
			.outer_position()
			.ok()
			.map(|position| [position.x, position.y])
	});
	let (position, size) = fit_window_geometry(
		position.unwrap_or([origin.x, origin.y]),
		[
			requested.width.saturating_add(frame[0]),
			requested.height.saturating_add(frame[1]),
		],
		[origin.x, origin.y],
		[available.width, available.height],
		[
			minimum.width.saturating_add(frame[0]),
			minimum.height.saturating_add(frame[1]),
		],
	);
	let size = winit::dpi::PhysicalSize::new(
		size[0].saturating_sub(frame[0]).max(1),
		size[1].saturating_sub(frame[1]).max(1),
	);
	// A newly smaller display must also be allowed to shrink below the usual minimum.
	window.set_min_inner_size(Some(minimum));
	let _ = window.request_inner_size(size);
	if movable {
		window.set_outer_position(winit::dpi::PhysicalPosition::new(position[0], position[1]));
	}
	// Linux maximizes from the viewport builder. macOS and Windows maximize only after placing the
	// normal geometry, since moving a maximized window resets it.
	if geometry.maximized {
		#[cfg(target_os = "windows")]
		egui_winit::set_maximized(window, true); // Keeps the still-hidden window from flashing.
		#[cfg(target_os = "macos")]
		window.set_maximized(true);
	}
}

/// X11 window managers ignore maximize requests for a window that is not yet shown.
pub fn maximize_after_show(window: &winit::window::Window) -> bool {
	#[cfg(target_os = "linux")]
	{
		use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
		matches!(
			window.window_handle().map(|h| h.as_raw()),
			Ok(RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_))
		)
	}
	#[cfg(not(target_os = "linux"))]
	{
		let _ = window;
		false
	}
}

/// The window operations the minimum update needs. The trait lets a regression test present the
/// output's integer scale beside the surface's fractional scale without a real winit window.
pub(crate) trait MinimumWindow {
	fn inner_size(&self) -> winit::dpi::PhysicalSize<u32>;
	fn outer_size(&self) -> winit::dpi::PhysicalSize<u32>;
	fn scale_factor(&self) -> f64;
	fn set_min_inner_size(&self, size: Option<winit::dpi::PhysicalSize<u32>>);
}

impl MinimumWindow for winit::window::Window {
	fn inner_size(&self) -> winit::dpi::PhysicalSize<u32> {
		winit::window::Window::inner_size(self)
	}

	fn outer_size(&self) -> winit::dpi::PhysicalSize<u32> {
		winit::window::Window::outer_size(self)
	}

	fn scale_factor(&self) -> f64 {
		winit::window::Window::scale_factor(self)
	}

	fn set_min_inner_size(&self, size: Option<winit::dpi::PhysicalSize<u32>>) {
		winit::window::Window::set_min_inner_size(self, size);
	}
}

/// The monitor data the minimum needs. The scale stays visible so the regression test can show
/// that the output's integer scale is not the one winit applies.
pub(crate) trait MinimumMonitor {
	fn size(&self) -> winit::dpi::PhysicalSize<u32>;

	/// The output's integer scale. The minimum ignores it because winit converts with the
	/// surface's scale; the regression test sets it so a revert to the monitor scale fails.
	#[allow(dead_code)]
	fn scale_factor(&self) -> f64;
}

impl MinimumMonitor for winit::monitor::MonitorHandle {
	fn size(&self) -> winit::dpi::PhysicalSize<u32> {
		winit::monitor::MonitorHandle::size(self)
	}

	fn scale_factor(&self) -> f64 {
		winit::monitor::MonitorHandle::scale_factor(self)
	}
}

pub(crate) fn update_window_minimum(
	window: &impl MinimumWindow,
	monitor: &impl MinimumMonitor,
	applied: &mut Option<winit::dpi::PhysicalSize<u32>>,
) {
	let available = monitor.size();
	if available.width == 0 || available.height == 0 {
		return;
	}
	let inner = window.inner_size();
	let outer = window.outer_size();
	// The minimum is physical in the window's own scale space, because winit converts it back to
	// surface coordinates with the window's scale factor. Wayland fractional scaling reports the
	// output's integer scale (e.g. 2) separately from the surface's fractional scale (e.g. 1.1),
	// so using the monitor's would turn a 600x520 point minimum into 1091x945 and stop tiling.
	let minimum = window_minimum(
		available,
		[
			outer.width.saturating_sub(inner.width),
			outer.height.saturating_sub(inner.height),
		],
		window.scale_factor(),
	);
	// Windows applies a minimum synchronously and invalidates the whole window, so a redundant
	// call forces a frame; this runs whenever the window rectangle changes, including a drag.
	if *applied == Some(minimum) {
		return;
	}
	window.set_min_inner_size(Some(minimum));
	*applied = Some(minimum);
}

/// The user's own window placement while a plugin sizes the window: a start screen's `window`
/// while that screen shows, otherwise the shown interface layout's `size`.
#[derive(Default)]
pub struct PluginWindowSize {
	/// The placement from before the first plugin size took over.
	normal: Option<Placement>,
	/// The plugin size last applied, in logical pixels.
	applied: Option<winit::dpi::LogicalSize<u32>>,
	/// The monitor size and window scale that size was clamped and centred for; a
	/// different display invalidates `applied` so an unchanged request re-applies.
	display: (Option<winit::dpi::PhysicalSize<u32>>, f64),
}

#[derive(Clone, Copy)]
struct Placement {
	/// The user's own normal size; absent when none was ever saved, so restore only
	/// re-maximizes.
	size: Option<winit::dpi::PhysicalSize<u32>>,
	position: Option<winit::dpi::PhysicalPosition<i32>>,
	maximized: bool,
}

impl PluginWindowSize {
	/// Whether a plugin sizes the window: its placement is not saved and the usual minimum
	/// size waits until the user's own placement returns.
	pub fn active(&self) -> bool {
		self.normal.is_some()
	}

	/// Gives the window the logical size a plugin asks for, clamped to its monitor and
	/// centered there, again whenever the request changes or the monitor size or scale it
	/// was clamped for does. The user's own size, position and maximized state are kept
	/// from when the first request takes over and restored once none asks. A minimized
	/// window defers takeover until it is restored, and a maximized one never records the
	/// maximized geometry as the user's own: the saved normal placement is restored
	/// instead, and without one restore just re-maximizes.
	pub fn sync(
		&mut self,
		window: &winit::window::Window,
		requested: Option<winit::dpi::LogicalSize<u32>>,
		minimum: &mut Option<winit::dpi::PhysicalSize<u32>>,
		saved: Option<local_store::WindowGeometry>,
	) {
		let Some(requested) = requested else {
			self.applied = None;
			self.display = (None, 0.0);
			let Some(normal) = self.normal.take() else {
				return;
			};
			window.set_min_inner_size(None::<winit::dpi::PhysicalSize<u32>>);
			// The user may have maximized the plugin-sized window; their own placement decides.
			if window.is_maximized() && !normal.maximized {
				window.set_maximized(false);
			}
			if let Some(size) = normal.size {
				let _ = window.request_inner_size(size);
			}
			if let Some(position) = normal.position {
				window.set_outer_position(position);
			}
			// Maximize after placing the normal geometry, which moving a maximized window resets.
			if normal.maximized {
				window.set_maximized(true);
			}
			*minimum = None;
			if let Some(monitor) = window.current_monitor() {
				update_window_minimum(window, &monitor, minimum);
			}
			return;
		};
		let monitor = window.current_monitor().filter(|monitor| {
			let available = monitor.size();
			available.width > 0 && available.height > 0
		});
		// A monitor size or scale change invalidates the applied size, so the clamp,
		// minimum and centring below re-run for an unchanged request on the new display.
		let display = (
			monitor.as_ref().map(|monitor| monitor.size()),
			window.scale_factor(),
		);
		if self.applied == Some(requested) && self.display != display {
			self.applied = None;
		}
		if self.applied == Some(requested) {
			return;
		}
		if window.is_minimized() == Some(true) {
			// Geometry measured while minimized is unusable; take over once restored.
			self.applied = None;
			return;
		}
		self.applied = Some(requested);
		self.display = display;
		if self.normal.is_none() {
			let (size, position) = if window.is_maximized() {
				// Never capture geometry measured while maximized: the saved placement is
				// the user's own normal one; without it restore just re-maximizes.
				let scale = window.scale_factor();
				let size = saved
					.filter(|geometry| geometry.is_valid())
					.map(|geometry| {
						winit::dpi::LogicalSize::new(geometry.size[0], geometry.size[1])
							.to_physical::<u32>(scale)
					});
				let position = saved
					.filter(|geometry| geometry.is_valid())
					.and_then(|geometry| {
						geometry
							.position
							.map(|[x, y]| winit::dpi::PhysicalPosition::new(x, y))
					});
				(size, position)
			} else {
				(Some(window.inner_size()), window.outer_position().ok())
			};
			self.normal = Some(Placement {
				size,
				position,
				maximized: window.is_maximized(),
			});
		}
		if window.is_maximized() {
			window.set_maximized(false);
		}
		let (inner, outer) = (window.inner_size(), window.outer_size());
		let frame = [
			outer.width.saturating_sub(inner.width),
			outer.height.saturating_sub(inner.height),
		];
		let mut size = requested.to_physical::<u32>(window.scale_factor());
		if let Some(monitor) = &monitor {
			let available = monitor.size();
			size.width = size
				.width
				.min(available.width.saturating_sub(frame[0]).max(1));
			size.height = size
				.height
				.min(available.height.saturating_sub(frame[1]).max(1));
		}
		window.set_min_inner_size(Some(size));
		let _ = window.request_inner_size(size);
		if let Some(monitor) = monitor
			&& window.outer_position().is_ok()
		{
			let (origin, available) = (monitor.position(), monitor.size());
			let width = size.width.saturating_add(frame[0]);
			let height = size.height.saturating_add(frame[1]);
			window.set_outer_position(winit::dpi::PhysicalPosition::new(
				origin.x + (available.width.saturating_sub(width) / 2) as i32,
				origin.y + (available.height.saturating_sub(height) / 2) as i32,
			));
		}
	}
}

/// A placement must stay put this long before it is saved; a drag samples a new one per frame.
pub const GEOMETRY_REST_DELAY: std::time::Duration = std::time::Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observation {
	/// The saved placement already matches the sample.
	Saved,
	/// The placement has not yet stayed unchanged for the rest interval.
	Pending,
	/// The placement stayed unchanged for the rest interval and can be saved.
	Commit,
}

/// Saves a window placement only after a full interval without a sampled change.
#[derive(Default)]
pub struct GeometryRest {
	pending: Option<(local_store::WindowGeometry, std::time::Instant)>,
	/// When a frame should sample the pending placement again, as of this frame's observation.
	/// [`Self::begin_frame`] clears it, so a frame that samples nothing cannot re-arm it.
	wake: Option<std::time::Duration>,
}

impl GeometryRest {
	/// Starts a frame's sampling: only an observation in this frame schedules the next wake.
	pub fn begin_frame(&mut self) {
		self.wake = None;
	}
	/// Observe placement at a monotonic time; early frames do not shorten the rest interval.
	pub fn observe(
		&mut self,
		sampled: local_store::WindowGeometry,
		saved: Option<local_store::WindowGeometry>,
		now: std::time::Instant,
	) -> Observation {
		self.wake = None;
		if saved == Some(sampled) {
			self.pending = None;
			return Observation::Saved;
		}
		if let Some((pending, changed_at)) = self.pending
			&& pending == sampled
		{
			let rested = now.saturating_duration_since(changed_at);
			if rested < GEOMETRY_REST_DELAY {
				self.wake = Some(GEOMETRY_REST_DELAY - rested);
				return Observation::Pending;
			}
			self.pending = None;
			return Observation::Commit;
		}
		self.pending = Some((sampled, now));
		self.wake = Some(GEOMETRY_REST_DELAY);
		Observation::Pending
	}
	/// How long until a frame should sample the pending placement again. Every pass of the
	/// observing frame may request it, since a discarded pass's request is ignored.
	pub fn wake(&self) -> Option<std::time::Duration> {
		self.wake
	}
	/// Keep the latest normal placement when a maximize event interrupts its rest interval.
	pub fn maximized_geometry(
		&self,
		saved: Option<local_store::WindowGeometry>,
	) -> local_store::WindowGeometry {
		let normal = self.pending.map(|(geometry, _)| geometry).or(saved);
		local_store::WindowGeometry {
			maximized: true,
			..normal.unwrap_or(local_store::WindowGeometry {
				size: DEFAULT_WINDOW_SIZE,
				position: None,
				maximized: true,
			})
		}
	}

	/// The last sample, for a window that closes or hides before it could rest.
	pub fn take_pending(&mut self) -> Option<local_store::WindowGeometry> {
		self.wake = None;
		self.pending.take().map(|(geometry, _)| geometry)
	}
}

fn window_minimum(
	available: winit::dpi::PhysicalSize<u32>,
	frame: [u32; 2],
	scale_factor: f64,
) -> winit::dpi::PhysicalSize<u32> {
	let minimum = winit::dpi::LogicalSize::new(MIN_WINDOW_SIZE[0], MIN_WINDOW_SIZE[1])
		.to_physical::<u32>(scale_factor);
	winit::dpi::PhysicalSize::new(
		minimum
			.width
			.min(available.width.saturating_sub(frame[0]).max(1)),
		minimum
			.height
			.min(available.height.saturating_sub(frame[1]).max(1)),
	)
}

/// Fit the complete physical outer rectangle, not just its top-left corner.
fn fit_window_geometry(
	mut position: [i32; 2],
	mut size: [u32; 2],
	origin: [i32; 2],
	available: [u32; 2],
	minimum: [u32; 2],
) -> ([i32; 2], [u32; 2]) {
	for axis in 0..2 {
		size[axis] = size[axis].max(minimum[axis]).min(available[axis].max(1));
		let minimum = i64::from(origin[axis]);
		let maximum = (minimum + i64::from(available[axis].max(1)) - i64::from(size[axis]))
			.min(i64::from(i32::MAX));
		position[axis] = i64::from(position[axis]).clamp(minimum, maximum) as i32;
	}
	(position, size)
}

#[cfg(any(test, all(debug_assertions, feature = "demo")))]
#[cfg_attr(test, test)]
pub fn debug_window_geometry_check() {
	use local_store::{LocalStore, WindowGeometry};
	assert_eq!(
		fit_window_geometry([1850, 1000], [3000, 2000], [0, 0], [1920, 1080], [1, 1]),
		([0, 0], [1920, 1080])
	);
	assert_eq!(
		fit_window_geometry([-100, 900], [1200, 800], [-1920, 0], [1920, 1080], [1, 1]),
		([-1200, 280], [1200, 800])
	);
	assert_eq!(
		fit_window_geometry([-1800, 80], [1000, 700], [-1920, 0], [1920, 1080], [1, 1]),
		([-1800, 80], [1000, 700])
	);
	assert_eq!(
		fit_window_geometry([0, 0], [229, 70], [0, 0], [1920, 1080], MIN_WINDOW_SIZE),
		([0, 0], MIN_WINDOW_SIZE)
	);
	assert_eq!(
		fit_window_geometry([0, 0], [229, 70], [0, 0], [560, 480], MIN_WINDOW_SIZE),
		([0, 0], [560, 480])
	);
	let mut random = [0_u8; 16];
	getrandom::fill(&mut random).unwrap();
	let directory = std::env::temp_dir().join(format!("serein-window-geometry-{random:02x?}"));
	std::fs::create_dir(&directory).unwrap();
	let path = directory.join("preferences.sqlite3");
	let store = LocalStore::open(&path).unwrap();
	assert!(store.app_preferences().unwrap().window_geometry.is_none());
	for position in [None, Some([-1920, 80])] {
		let size = winit::dpi::PhysicalSize::new(1800, 1200).to_logical::<u32>(1.5);
		let geometry = WindowGeometry {
			size: [size.width, size.height],
			position,
			maximized: position.is_some(),
		};
		let mut settings = Settings::default();
		settings.current.window_geometry = Some(geometry);
		let mut ui = ui::MessagingUi::default();
		settings.apply(&mut ui);
		ui.notifications_enabled = false;
		settings.observe(&ui);
		assert_eq!(settings.current.window_geometry, Some(geometry));
		store.save_app_preferences(&settings.current).unwrap();
		let reopened = LocalStore::open(&path).unwrap();
		assert_eq!(
			reopened.app_preferences().unwrap().window_geometry,
			Some(geometry)
		);
		for invalid in [
			WindowGeometry {
				size: [0, 800],
				..geometry
			},
			WindowGeometry {
				size: [16385, 800],
				..geometry
			},
			WindowGeometry {
				position: Some([i32::MAX, 0]),
				..geometry
			},
		] {
			settings.current.window_geometry = Some(invalid);
			assert!(store.save_app_preferences(&settings.current).is_err());
		}
		assert_eq!(
			reopened.app_preferences().unwrap().window_geometry,
			Some(geometry)
		);
	}
	// Older records were saved only while not maximized.
	let small: WindowGeometry =
		serde_json::from_str(r#"{"size":[640,480],"position":null}"#).unwrap();
	assert!(!small.maximized);
	let preferences = AppPreferences {
		window_geometry: Some(small),
		..AppPreferences::default()
	};
	store.save_app_preferences(&preferences).unwrap();
	assert_eq!(
		LocalStore::open(&path)
			.unwrap()
			.app_preferences()
			.unwrap()
			.window_geometry,
		Some(small)
	);
	drop(store);
	std::fs::remove_file(path).unwrap();
	std::fs::remove_dir(directory).unwrap();
	println!(
		"Offline window geometry check passed: minimum size, small display, X11 coordinates, native scale, maximized state, older records, preference preservation, SQLite reopen and bounds."
	);
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn startup_defaults_do_not_overwrite_pending_saved_preferences() {
		let mut settings = Settings::default();
		let defaults = AppPreferences::default();
		let mut ui = ui::MessagingUi::default();
		ui.notifications_enabled = defaults.notifications_enabled;
		ui.hide_nitro_emojis = defaults.hide_nitro_emojis;
		ui.transparency = defaults.transparency;
		ui.blur = defaults.blur;
		ui.preload_on_hover = defaults.preload_on_hover;
		ui.auto_idle = defaults.auto_idle;
		ui.custom_title_bar = defaults.custom_title_bar;
		ui.setup_pending = !defaults.setup_done;
		settings.observe(&ui);
		assert!(
			!settings.state.touched,
			"startup defaults must not count as a user edit"
		);
		assert!(!settings.state.dirty);

		settings.current.language = Some("cs".into());
		settings.current.notification_options.current_channel = true;
		settings.current.graphics_api = model::GraphicsApi::OpenGl;
		settings.loaded = true;
		settings.apply(&mut ui);
		ui.native_title_bar_required = true;
		settings.observe(&ui);
		assert_eq!(ui.language, ui::i18n::Language::Czech);
		assert!(ui.notification_options.current_channel);
		assert_eq!(ui.graphics_api, model::GraphicsApi::OpenGl);
		assert!(!ui.hide_title_bar);
		assert!(!settings.current.hide_title_bar);
		assert!(!settings.state.touched);
		assert!(!settings.state.dirty);
		ui.graphics_api = model::GraphicsApi::Vulkan;
		settings.observe(&ui);
		assert_eq!(settings.current.graphics_api, model::GraphicsApi::Vulkan);
		assert!(settings.state.dirty);
	}

	#[test]
	fn save_folder_survives_ui_changes_and_never_blocks_other_preferences() {
		let mut settings = Settings {
			loaded: true,
			..Default::default()
		};
		settings.remember_save_folder("/mnt/pictures".into());
		assert!(settings.state.dirty);
		let mut ui = ui::MessagingUi::default();
		settings.apply(&mut ui);
		ui.notifications_enabled = !ui.notifications_enabled;
		settings.observe(&ui);
		let saved = Some("/mnt/pictures");
		assert_eq!(settings.current.save_folder.as_deref(), saved);

		settings.remember_save_folder("x".repeat(1025));
		assert_eq!(settings.current.save_folder.as_deref(), saved);
		assert!(settings.current.is_valid());

		// Escaped control characters take six bytes each in the stored row.
		let folder = "\u{1}".repeat(1000);
		settings.remember_save_folder(folder.clone());
		assert_eq!(settings.current.save_folder, Some(folder));
		ui.extensions
			.set_grouped((0..64).map(|id| format!("{id:0128}")).collect());
		let mut crowded = settings.current.clone();
		crowded.grouped_plugins = ui.extensions.grouped().iter().cloned().collect();
		let row = serde_json::to_string(&crowded).unwrap().len();
		assert!(row > local_store::MAX_APP_PREFERENCES_BYTES);
		settings.observe(&ui);
		assert_eq!(settings.current.grouped_plugins, crowded.grouped_plugins);
		assert!(settings.current.save_folder.is_none());
		assert!(!settings.state.failed);

		// Window geometry can fill the row without passing `observe`.
		settings.current = crowded;
		settings.save(None, 0);
		assert!(settings.current.save_folder.is_none());
		assert!(settings.current.is_valid());
	}

	#[test]
	fn failed_save_stays_retryable_without_overwriting_newer_edits() {
		use std::sync::mpsc;
		let (send, _commands) = mpsc::sync_channel(16);
		let (_events, receive) = mpsc::sync_channel(16);
		let cache = crate::cache::Cache::for_test(send, receive);
		let mut settings = Settings {
			loaded: true,
			..Default::default()
		};
		settings.remember_save_folder("/mnt/pictures".into());
		assert!(settings.save(Some(&cache), 0));
		settings.acknowledge_save(&Err(local_store::StoreError::Unavailable));
		assert!(settings.state.dirty);
		assert!(settings.state.failed);
		assert!(settings.uncommitted());
		// Re-saving to the same folder asks for the retry the failure needs.
		settings.remember_save_folder("/mnt/pictures".into());
		assert!(settings.state.dirty);
		assert!(settings.save(Some(&cache), 0));

		// A newer edit supersedes the failed snapshot; its late failure must not
		// clear the newer edit or resurrect anything.
		settings.current.notifications_enabled = !settings.current.notifications_enabled;
		settings.state.dirty = true;
		settings.acknowledge_save(&Err(local_store::StoreError::Unavailable));
		assert!(settings.state.dirty);
		assert_eq!(
			settings.current.save_folder.as_deref(),
			Some("/mnt/pictures")
		);
		assert!(settings.save(Some(&cache), 0));
		settings.acknowledge_save(&Ok(()));
		assert!(!settings.state.dirty);
		assert!(!settings.state.failed);
		assert!(!settings.uncommitted());
		// Committed and unchanged: no further write is queued.
		assert!(!settings.save(Some(&cache), 0));
	}

	#[test]
	fn reverting_to_the_committed_snapshot_clears_dirty_and_backs_off_after_failure() {
		use std::sync::mpsc;
		let (send, _commands) = mpsc::sync_channel(16);
		let (_events, receive) = mpsc::sync_channel(16);
		let cache = crate::cache::Cache::for_test(send, receive);
		let mut settings = Settings::from_preferences(Ok(AppPreferences::default()));
		let mut ui = ui::MessagingUi::default();
		settings.apply(&mut ui);
		let notifications = ui.notifications_enabled;

		// A queue-rejected edit that is then reverted needs no write at all.
		ui.notifications_enabled = !notifications;
		settings.observe(&ui);
		assert!(settings.state.dirty);
		ui.notifications_enabled = notifications;
		settings.observe(&ui);
		assert!(!settings.state.dirty);
		assert!(settings.durable());
		assert!(!settings.save(Some(&cache), 0));

		// A failed write parks the retry; a new edit bypasses the park.
		ui.notifications_enabled = !notifications;
		settings.observe(&ui);
		assert!(settings.save(Some(&cache), 0));
		settings.acknowledge_save(&Err(local_store::StoreError::Unavailable));
		assert!(settings.state.failed);
		assert!(!settings.retry_ready());
		assert!(!settings.save(Some(&cache), 0));
		ui.hide_nitro_emojis = !ui.hide_nitro_emojis;
		settings.observe(&ui);
		assert!(settings.save(Some(&cache), 0));
	}

	#[test]
	fn hidden_server_list_restores_and_tracks_user_changes() {
		let mut settings = Settings {
			loaded: true,
			..Default::default()
		};
		// The UI keeps the inverse, so a default `MessagingUi` shows the rail.
		let mut ui = ui::MessagingUi::default();
		settings.apply(&mut ui);
		assert!(!ui.hide_server_list);
		settings.current.show_server_list = false;
		settings.apply(&mut ui);
		assert!(ui.hide_server_list);
		settings.observe(&ui);
		assert!(!settings.state.dirty);

		ui.hide_server_list = false;
		settings.observe(&ui);
		assert!(settings.current.show_server_list);
		assert!(settings.state.dirty);
	}

	#[test]
	fn nitro_emoji_suggestions_default_off_and_preserve_saved_choice() {
		let mut settings = Settings {
			loaded: true,
			..Default::default()
		};
		let mut ui = ui::MessagingUi::default();
		settings.apply(&mut ui);
		assert!(ui.hide_nitro_emojis);
		settings.observe(&ui);
		assert!(!settings.state.dirty);

		settings.current.hide_nitro_emojis = false;
		settings.apply(&mut ui);
		assert!(!ui.hide_nitro_emojis);
		settings.observe(&ui);
		assert!(!settings.state.dirty);

		ui.hide_nitro_emojis = true;
		settings.observe(&ui);
		assert!(settings.current.hide_nitro_emojis);
		assert!(settings.state.dirty);
	}

	#[test]
	fn blocked_and_ignored_filter_restores_and_tracks_user_changes() {
		let mut settings = Settings {
			loaded: true,
			..Default::default()
		};
		settings.current.hide_blocked_messages = true;
		settings.current.hide_ignored_messages = true;
		let mut ui = ui::MessagingUi::default();
		settings.apply(&mut ui);
		assert!(ui.hide_blocked_messages && ui.hide_ignored_messages);
		settings.observe(&ui);
		assert!(!settings.state.dirty);

		ui.hide_ignored_messages = false;
		settings.observe(&ui);
		assert!(settings.current.hide_blocked_messages);
		assert!(!settings.current.hide_ignored_messages);
		assert!(settings.state.dirty);
	}

	#[test]
	fn legacy_preferences_without_voice_settings_keep_suppression_disabled() {
		let current: AppPreferences = serde_json::from_str("{}").unwrap();
		assert!(!current.voice_noise_suppression);
		assert!(current.voice_processing.is_none());
		let settings = Settings {
			current,
			..Default::default()
		};
		let mut ui = ui::MessagingUi::default();
		settings.apply(&mut ui);
		assert_eq!(
			ui.voice_processing.effective().suppression,
			model::voice_settings::NoiseSuppression::Off
		);
	}

	struct TestWindow {
		inner: winit::dpi::PhysicalSize<u32>,
		outer: winit::dpi::PhysicalSize<u32>,
		scale: f64,
		minimum: std::cell::Cell<Option<winit::dpi::PhysicalSize<u32>>>,
	}

	impl MinimumWindow for TestWindow {
		fn inner_size(&self) -> winit::dpi::PhysicalSize<u32> {
			self.inner
		}

		fn outer_size(&self) -> winit::dpi::PhysicalSize<u32> {
			self.outer
		}

		fn scale_factor(&self) -> f64 {
			self.scale
		}

		fn set_min_inner_size(&self, size: Option<winit::dpi::PhysicalSize<u32>>) {
			self.minimum.set(size);
		}
	}

	struct TestMonitor {
		size: winit::dpi::PhysicalSize<u32>,
		scale: f64,
	}

	impl MinimumMonitor for TestMonitor {
		fn size(&self) -> winit::dpi::PhysicalSize<u32> {
			self.size
		}

		fn scale_factor(&self) -> f64 {
			self.scale
		}
	}

	#[test]
	fn fractional_surface_scale_keeps_the_minimum_in_points() {
		// Wayland reports the output's integer scale (2) apart from the surface's scale (1.1).
		// The minimum must convert with the surface scale, or winit turns the 600x520 point floor
		// into 1091x945 surface points and a tiled column cannot fit.
		let window = TestWindow {
			inner: winit::dpi::PhysicalSize::new(800, 600),
			outer: winit::dpi::PhysicalSize::new(800, 600),
			scale: 1.1,
			minimum: std::cell::Cell::new(None),
		};
		let monitor = TestMonitor {
			size: winit::dpi::PhysicalSize::new(1920, 1080),
			scale: 2.0,
		};
		let mut applied = None;
		update_window_minimum(&window, &monitor, &mut applied);
		assert_eq!(
			window.minimum.get(),
			Some(winit::dpi::PhysicalSize::new(660, 572))
		);
		assert_eq!(applied, Some(winit::dpi::PhysicalSize::new(660, 572)));
	}

	#[test]
	fn window_geometry_is_saved_only_after_it_rests() {
		let mut rest = GeometryRest::default();
		let now = std::time::Instant::now();
		let placed = local_store::WindowGeometry {
			size: [1120, 760],
			position: Some([100, 100]),
			maximized: false,
		};
		let mut moving = placed;
		for step in 0..8 {
			moving.position = Some([100 + step * 7, 100]);
			assert_eq!(rest.observe(moving, None, now), Observation::Pending);
		}
		assert_eq!(rest.observe(placed, Some(placed), now), Observation::Saved);
		assert_eq!(rest.take_pending(), None);

		assert_eq!(rest.observe(placed, None, now), Observation::Pending);
		assert_eq!(
			rest.observe(placed, None, now + GEOMETRY_REST_DELAY / 2),
			Observation::Pending
		);
		// Every pass of the observing frame may request the wake, so a discarded pass keeps it;
		// the next frame that samples nothing drops it.
		assert_eq!(rest.wake(), Some(GEOMETRY_REST_DELAY / 2));
		assert_eq!(rest.wake(), Some(GEOMETRY_REST_DELAY / 2));
		rest.begin_frame();
		assert_eq!(rest.wake(), None);
		assert_eq!(
			rest.observe(moving, None, now + GEOMETRY_REST_DELAY / 2),
			Observation::Pending
		);
		assert_eq!(
			rest.observe(moving, None, now + GEOMETRY_REST_DELAY),
			Observation::Pending
		);
		// A change restarts the interval, so the wake moves with it.
		assert_eq!(rest.wake(), Some(GEOMETRY_REST_DELAY / 2));
		assert_eq!(
			rest.observe(moving, None, now + GEOMETRY_REST_DELAY * 2),
			Observation::Commit
		);
		assert_eq!(rest.wake(), None);
		assert_eq!(rest.observe(placed, Some(placed), now), Observation::Saved);
		assert_eq!(rest.take_pending(), None);

		assert_eq!(rest.observe(moving, None, now), Observation::Pending);
		let maximized = rest.maximized_geometry(Some(placed));
		assert_eq!(
			maximized,
			local_store::WindowGeometry {
				maximized: true,
				..moving
			}
		);
		assert_eq!(
			rest.observe(maximized, Some(placed), now),
			Observation::Pending
		);
		assert_eq!(rest.maximized_geometry(Some(placed)), maximized);
		assert_eq!(
			rest.observe(maximized, Some(placed), now + GEOMETRY_REST_DELAY),
			Observation::Commit
		);
		assert_eq!(rest.take_pending(), None);
		assert_eq!(rest.observe(moving, None, now), Observation::Pending);
		assert_eq!(rest.take_pending(), Some(moving));
		assert_eq!(rest.take_pending(), None);
	}
}
