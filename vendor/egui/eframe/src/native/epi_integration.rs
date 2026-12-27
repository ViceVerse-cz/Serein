//! Common tools used by [`super::glow_integration`] and [`super::wgpu_integration`].

use web_time::Instant;

use std::{path::PathBuf, sync::Arc};
use winit::event_loop::ActiveEventLoop;

use raw_window_handle::{HasDisplayHandle as _, HasWindowHandle as _};

use egui::{DeferredViewportUiCallback, ViewportBuilder, ViewportId};
use egui_winit::{EventResponse, WindowSettings};

use crate::epi;

const MAX_DEFERRED_INPUT_ITEMS: usize = 256;
// Preserve one paste at Serein's 16-megapixel clipboard limit during a brief redraw delay.
const MAX_DEFERRED_INPUT_PAYLOAD: usize = 64 * 1024 * 1024;

/// The state a deferred event leaves in egui, which a later event of the same kind replaces.
///
/// A touch and the scroll gesture each have two: the event that starts them and the latest
/// other one. egui ignores a move of a touch it saw no start of, and only the end of a scroll
/// gesture clears its queued distance, so neither may displace the other.
#[derive(PartialEq, Eq, Hash)]
enum Settled {
    Key(egui::Key),
    Button(usize),
    Touch { device: u64, id: u64, start: bool },
    FocusLost,
    Modifiers,
    PointerGone,
    Wheel { start: bool },
    Ime,
}

/// The state `event` settles, and whether it ends it (a release) instead of starting it.
///
/// Dropping the last such event would leave egui latched: a held key, modifier, button or
/// touch, a scroll gesture that never ends, or a composition that is never cleared.
fn settles(event: &egui::Event) -> Option<(Settled, bool)> {
    use egui::{Event, ImeEvent, TouchPhase};

    let ended = |phase: &TouchPhase| matches!(phase, TouchPhase::End | TouchPhase::Cancel);
    Some(match event {
        Event::Key { key, pressed, .. } => (Settled::Key(*key), !pressed),
        Event::PointerButton {
            button, pressed, ..
        } => (Settled::Button(*button as usize), !pressed),
        Event::Touch {
            device_id,
            id,
            phase,
            ..
        } => (
            Settled::Touch {
                device: device_id.0,
                id: id.0,
                start: *phase == TouchPhase::Start,
            },
            ended(phase),
        ),
        // Regained focus is in `RawInput::focused`; only the loss resets keys and modifiers.
        Event::WindowFocused(false) => (Settled::FocusLost, true),
        Event::ModifiersChanged(modifiers) => (Settled::Modifiers, modifiers.is_none()),
        Event::PointerGone => (Settled::PointerGone, true),
        // Moves only carry scroll distance. The other phases set whether a gesture is active.
        Event::MouseWheel { phase, .. } if *phase != TouchPhase::Move => (
            Settled::Wheel {
                start: *phase == TouchPhase::Start,
            },
            ended(phase),
        ),
        Event::Ime(ImeEvent::Preedit { text, .. }) => (Settled::Ime, text.is_empty()),
        Event::Ime(ImeEvent::Commit(_)) => (Settled::Ime, true),
        _ => return None,
    })
}

/// Clears a composition without inserting text.
fn composition_cancel() -> egui::Event {
    egui::Event::Ime(egui::ImeEvent::Preedit {
        text: String::new(),
        active_range_chars: None,
    })
}

fn bound_deferred_input(input: &mut egui::RawInput, mut remaining_payload: usize) {
    use egui::{Event, ImeEvent, TouchPhase, accesskit::ActionData};

    if !input.focused && input.viewport().visible() == Some(false) {
        // A parked window can be absent for hours. Retire stale input while still delivering
        // what ends a state to the first painted pass, so held keys, modifiers, buttons, touches,
        // scroll gestures and compositions can settle. Text committed meanwhile is stale too, and
        // whatever is focused when the window returns must not receive it: only cancel.
        input.events.retain_mut(|event| {
            if let Event::Ime(ImeEvent::Commit(_)) = event {
                *event = composition_cancel();
            }
            settles(event).is_some_and(|(_, ends)| ends)
        });
        input.events.dedup();
        input.hovered_files = Vec::new();
        input.dropped_files = Vec::new();
    }

    fn keep_recent<T>(items: &mut Vec<T>) {
        if items.len() > MAX_DEFERRED_INPUT_ITEMS {
            items.drain(..items.len() - MAX_DEFERRED_INPUT_ITEMS);
        }
        if items.capacity() > MAX_DEFERRED_INPUT_ITEMS {
            items.shrink_to(MAX_DEFERRED_INPUT_ITEMS);
        }
    }

    let mut excess = input.events.len().saturating_sub(MAX_DEFERRED_INPUT_ITEMS);
    if excess > 0 {
        // Trim the oldest events, but keep the last event of each state: a dropped release
        // would otherwise leave its key, modifier, button, touch, scroll or composition latched.
        //
        // Bound: outside touches there are fewer states than the item cap (one per egui key and
        // pointer button, plus six), so those events are never trimmed. Touches have no such
        // limit, so past the cap they give way: first their moves (a touch stays live where it
        // started), then the oldest starts and ends.
        let mut seen = std::collections::HashSet::new();
        let mut ranks: Vec<u8> = input
            .events
            .iter()
            .rev()
            .map(|event| {
                let last = settles(event).is_some_and(|(state, _)| seen.insert(state));
                match event {
                    _ if !last => 0,
                    Event::Touch {
                        phase: TouchPhase::Move,
                        ..
                    } => 1,
                    Event::Touch { .. } => 2,
                    _ => 3,
                }
            })
            .collect();
        ranks.reverse();
        for trimmed in 0..3 {
            for rank in &mut ranks {
                if excess > 0 && *rank == trimmed {
                    *rank = u8::MAX;
                    excess -= 1;
                }
            }
        }
        let mut ranks = ranks.into_iter();
        input.events.retain(|_| ranks.next() != Some(u8::MAX));
    }
    keep_recent(&mut input.events);
    keep_recent(&mut input.hovered_files);
    keep_recent(&mut input.dropped_files);

    let mut fits = |bytes| {
        if let Some(remaining) = remaining_payload.checked_sub(bytes) {
            remaining_payload = remaining;
            true
        } else {
            false
        }
    };
    let payload = |event: &Event| match event {
        Event::Paste(text)
        | Event::Text(text)
        | Event::MiddleClickPaste { text, .. }
        | Event::Ime(ImeEvent::Preedit { text, .. } | ImeEvent::Commit(text)) => text.capacity(),
        Event::PasteImage(image) => core::mem::size_of_val(image.pixels()),
        Event::AccessKitActionRequest(request) => match &request.data {
            Some(ActionData::Value(value)) => value.len(),
            _ => 0,
        },
        _ => 0,
    };
    // A pasted file path arrives just before the image copied beside it, and the app attaches
    // the image. Charge the image first, so a full budget drops the path instead of the image.
    // Any other text followed by an image is a paste of its own and is charged in order.
    // Adjacency is a heuristic: an unrelated path paste directly before an image looks the same.
    let mut image_fits = None;
    let mut fitting = Vec::with_capacity(input.events.len());
    for (index, event) in input.events.iter().enumerate() {
        fitting.push(match image_fits.take() {
            Some(fit) => fit,
            None => {
                if let Event::Paste(text) = event
                    && egui_winit::is_file_reference(text)
                    && let Some(image @ Event::PasteImage(_)) = input.events.get(index + 1)
                {
                    image_fits = Some(fits(payload(image)));
                }
                fits(payload(event))
            }
        });
    }
    let mut fitting = fitting.into_iter();
    input.events.retain_mut(|event| {
        let kept = fitting.next().unwrap_or(false);
        if !kept && let Event::Ime(ImeEvent::Preedit { .. } | ImeEvent::Commit(_)) = event {
            // The composition still has to end, so its text gives way to a cancel.
            *event = composition_cancel();
            return true;
        }
        kept
    });
    input.hovered_files.retain(|file| {
        fits(
            file.path
                .as_ref()
                .map_or(0, PathBuf::capacity)
                .saturating_add(file.mime.capacity()),
        )
    });
    input
        .dropped_files
        .retain(|file| fits(file.path().as_os_str().len()));
}

#[cfg_attr(target_os = "ios", allow(dead_code, unused_variables, unused_mut))]
pub fn viewport_builder(
    egui_zoom_factor: f32,
    event_loop: &ActiveEventLoop,
    native_options: &mut epi::NativeOptions,
    window_settings: &mut Option<WindowSettings>,
) -> ViewportBuilder {
    profiling::function_scope!();

    let mut viewport_builder = native_options.viewport.clone();

    // On some Linux systems, a window size larger than the monitor causes crashes,
    // and on Windows the window does not appear at all.
    let clamp_size_to_monitor_size = viewport_builder.clamp_size_to_monitor_size.unwrap_or(true);

    // Always use the default window size / position on iOS. Trying to restore the previous position
    // causes the window to be shown too small.
    #[cfg(not(target_os = "ios"))]
    let inner_size_points = if let Some(window_settings) = window_settings {
        // Restore pos/size from previous session

        if clamp_size_to_monitor_size {
            window_settings.clamp_size_to_sane_values(largest_monitor_point_size(
                egui_zoom_factor,
                event_loop,
            ));
        }
        window_settings.clamp_position_to_monitors(egui_zoom_factor, event_loop);

        viewport_builder =
            window_settings.initialize_viewport_builder(egui_zoom_factor, viewport_builder);
        Some(window_settings.inner_size_points())
    } else {
        if let Some(pos) = viewport_builder.position {
            viewport_builder = viewport_builder.with_position(pos);
        }

        if clamp_size_to_monitor_size && let Some(initial_window_size) = viewport_builder.inner_size
        {
            let initial_window_size = egui::NumExt::at_most(
                initial_window_size,
                largest_monitor_point_size(egui_zoom_factor, event_loop),
            );
            viewport_builder = viewport_builder.with_inner_size(initial_window_size);
        }

        viewport_builder.inner_size
    };

    #[cfg(not(target_os = "ios"))]
    if native_options.centered {
        profiling::scope!("center");
        if let Some(monitor) = event_loop
            .primary_monitor()
            .or_else(|| event_loop.available_monitors().next())
        {
            let monitor_size = monitor
                .size()
                .to_logical::<f32>(egui_zoom_factor as f64 * monitor.scale_factor());
            let inner_size = inner_size_points.unwrap_or(egui::Vec2 { x: 800.0, y: 600.0 });
            if 0.0 < monitor_size.width && 0.0 < monitor_size.height {
                let x = (monitor_size.width - inner_size.x) * 0.5;
                let y = (monitor_size.height - inner_size.y) * 0.5;
                viewport_builder = viewport_builder.with_position([x, y]);
            }
        }
    }

    match core::mem::take(&mut native_options.window_builder) {
        Some(hook) => hook(viewport_builder),
        None => viewport_builder,
    }
}

pub fn apply_window_settings(
    window: &winit::window::Window,
    window_settings: Option<WindowSettings>,
) {
    profiling::function_scope!();
    if let Some(window_settings) = window_settings {
        window_settings.initialize_window(window);
    }
}

#[cfg(not(target_os = "ios"))]
fn largest_monitor_point_size(egui_zoom_factor: f32, event_loop: &ActiveEventLoop) -> egui::Vec2 {
    profiling::function_scope!();
    let mut max_size = egui::Vec2::ZERO;

    let available_monitors = {
        profiling::scope!("available_monitors");
        event_loop.available_monitors()
    };

    for monitor in available_monitors {
        let size = monitor
            .size()
            .to_logical::<f32>(egui_zoom_factor as f64 * monitor.scale_factor());
        let size = egui::vec2(size.width, size.height);
        max_size = max_size.max(size);
    }

    if max_size == egui::Vec2::ZERO {
        egui::Vec2::splat(16000.0)
    } else {
        max_size
    }
}

// ----------------------------------------------------------------------------

/// For loading/saving app state and/or egui memory to disk.
pub fn create_storage(_app_name: &str) -> Option<Box<dyn epi::Storage>> {
    #[cfg(feature = "persistence")]
    if let Some(storage) = super::file_storage::FileStorage::from_app_id(_app_name) {
        return Some(Box::new(storage));
    }
    None
}

#[allow(clippy::allow_attributes, clippy::unnecessary_wraps)]
pub fn create_storage_with_file(_file: impl Into<PathBuf>) -> Option<Box<dyn epi::Storage>> {
    #[cfg(feature = "persistence")]
    return Some(Box::new(
        super::file_storage::FileStorage::from_ron_filepath(_file),
    ));
    #[cfg(not(feature = "persistence"))]
    None
}

// ----------------------------------------------------------------------------

/// Stands in for the system font provider when the `system_fonts` feature is off.
///
/// It never finds a font, but tells you once why nothing was even looked for,
/// so missing CJK/Arabic/emoji glyphs don't look like an egui bug.
#[cfg(not(feature = "system_fonts"))]
#[derive(Default)]
struct MissingSystemFontsWarning {
    warned: core::sync::atomic::AtomicBool,
}

#[cfg(not(feature = "system_fonts"))]
impl egui::FontProvider for MissingSystemFontsWarning {
    fn font_for(&self, request: &egui::FallbackRequest<'_>) -> Option<egui::FontInsert> {
        use core::sync::atomic::Ordering::Relaxed;
        if !self.warned.swap(true, Relaxed) {
            log::info!(
                "No font has {:?}. \
                 Enable the `system_fonts` feature in `eframe`, \
                 add a font with `egui::Context::add_font`, \
                 or set `NativeOptions::system_font_fallback` to `false` to silence this.",
                request.cluster
            );
        }
        None
    }
}

// ----------------------------------------------------------------------------

/// Everything needed to make a winit-based integration for [`epi`].
///
/// Only one instance per app (not one per viewport).
pub struct EpiIntegration {
    pub frame: epi::Frame,
    last_auto_save: Instant,
    pub beginning: Instant,
    is_first_frame: bool,

    /// Whether the root builder permits the automatic reveal after the first painted frame.
    show_root_after_first_frame: bool,
    pub egui_ctx: egui::Context,

    /// Input that we have received, but not yet given to egui,
    /// because we haven't run any pass since (see [`Self::update_logic_only`]).
    pending_raw_input: egui::RawInput,

    pending_full_output: egui::FullOutput,

    /// When set, it is time to close the native window.
    close: bool,

    can_drag_window: bool,
    #[cfg(feature = "persistence")]
    persist_window: bool,

    /// Settings the root window was restored with, for the parts applied when it is first shown.
    restored_window_settings: Option<WindowSettings>,

    /// Normal (non-maximized) geometry of the root window, as last saved.
    #[cfg(feature = "persistence")]
    normal_geometry: Option<egui_winit::WindowGeometry>,

    app_icon_setter: super::app_icon::AppTitleIconSetter,
}

impl EpiIntegration {
    #[allow(clippy::allow_attributes, clippy::too_many_arguments)]
    pub fn new(
        egui_ctx: egui::Context,
        window: &Arc<winit::window::Window>,
        app_name: &str,
        native_options: &crate::NativeOptions,
        storage: Option<Box<dyn epi::Storage>>,
        #[cfg(feature = "glow")] gl: Option<std::sync::Arc<glow::Context>>,
        #[cfg(feature = "glow")] glow_register_native_texture: Option<
            Box<dyn FnMut(glow::Texture) -> egui::TextureId>,
        >,
        #[cfg(feature = "wgpu_no_default_features")] wgpu_render_state: Option<
            egui_wgpu::RenderState,
        >,
    ) -> Self {
        let frame = epi::Frame {
            info: epi::IntegrationInfo { cpu_usage: None },
            storage,
            #[cfg(feature = "glow")]
            gl,
            #[cfg(feature = "glow")]
            glow_register_native_texture,
            #[cfg(feature = "wgpu_no_default_features")]
            // We only care about the surface config if we are using wgpu
            wgpu_surface_config: wgpu_render_state
                .is_some()
                .then_some(native_options.wgpu_options.surface),
            #[cfg(feature = "wgpu_no_default_features")]
            wgpu_render_state,
            window: Some(Arc::clone(window)),
            raw_display_handle: window.display_handle().map(|h| h.as_raw()),
            raw_window_handle: window.window_handle().map(|h| h.as_raw()),
            activation_token: None,
            paint_only_requester: None,
            embedded_views: crate::EmbeddedViews::new(window.window_handle().map(|h| h.as_raw())),
        };

        let icon = native_options
            .viewport
            .icon
            .clone()
            .unwrap_or_else(|| std::sync::Arc::new(load_default_egui_icon()));

        let app_icon_setter = super::app_icon::AppTitleIconSetter::new(
            native_options
                .viewport
                .title
                .clone()
                .unwrap_or_else(|| app_name.to_owned()),
            Some(icon),
        );

        if native_options.system_font_fallback {
            egui_ctx.add_font_provider(cfg_select! {
                feature = "system_fonts" => {
                    Arc::new(egui_system_font_provider::SystemFontProvider::new())
                }
                _ => Arc::new(MissingSystemFontsWarning::default()),
            });
        }

        let restored_window_settings = load_window_settings(frame.storage());
        #[cfg(feature = "persistence")]
        let normal_geometry = restored_window_settings
            .map(|settings| settings.normal_geometry())
            .or_else(|| {
                // Nothing saved yet, so use the window's own geometry, unless it starts maximized:
                (!window.is_maximized() && window.fullscreen().is_none()).then(|| {
                    egui_winit::WindowGeometry::from_window(egui_ctx.zoom_factor(), window)
                })
            });

        Self {
            frame,
            last_auto_save: Instant::now(),
            pending_raw_input: Default::default(),
            pending_full_output: Default::default(),
            close: false,
            can_drag_window: false,
            #[cfg(feature = "persistence")]
            persist_window: native_options.persist_window,
            restored_window_settings,
            #[cfg(feature = "persistence")]
            normal_geometry,
            app_icon_setter,
            beginning: Instant::now()
                .checked_sub(web_time::Duration::from_secs_f64(egui_ctx.time()))
                .unwrap_or_else(Instant::now),
            is_first_frame: true,
            show_root_after_first_frame: native_options.viewport.visible != Some(false),
            egui_ctx,
        }
    }

    /// If `true`, it is time to close the native window.
    pub fn should_close(&self) -> bool {
        self.close
    }

    pub fn on_window_event(
        &mut self,
        window: &winit::window::Window,
        egui_winit: &mut egui_winit::State,
        event: &winit::event::WindowEvent,
    ) -> EventResponse {
        profiling::function_scope!(egui_winit::short_window_event_description(event));

        use winit::event::{ElementState, MouseButton, WindowEvent};

        if let WindowEvent::MouseInput {
            button: MouseButton::Left,
            state: ElementState::Pressed,
            ..
        } = event
        {
            self.can_drag_window = true;
        }

        egui_winit.on_window_event(window, event)
    }

    pub fn pre_update(&mut self) {
        self.app_icon_setter.update();
    }

    /// Run user code - this can create immediate viewports, so hold no locks over this!
    ///
    /// If `viewport_ui_cb` is None, we are in the root viewport and will call
    /// [`crate::App::logic`] and [`crate::App::ui`].
    ///
    /// Only call this when the ui will actually be shown;
    /// use [`Self::update_logic_only`] otherwise.
    pub fn update(
        &mut self,
        app: &mut dyn epi::App,
        viewport_ui_cb: Option<&DeferredViewportUiCallback>,
        raw_input: egui::RawInput,
    ) -> egui::FullOutput {
        let raw_input = self.prepare_raw_input(app, raw_input);

        let close_requested = raw_input.viewport().close_requested();

        let is_root_viewport = viewport_ui_cb.is_none();

        let mut full_output = self.egui_ctx.run_ui(raw_input, |ui| {
            if let Some(viewport_ui_cb) = viewport_ui_cb {
                // Child viewport
                profiling::scope!("viewport_callback");
                viewport_ui_cb(ui);
            } else {
                {
                    profiling::scope!("App::logic");
                    app.logic(ui.ctx(), &mut self.frame);
                }
                {
                    profiling::scope!("App::ui");
                    app.ui(ui, &mut self.frame);
                }
            }
        });

        if is_root_viewport {
            profiling::scope!("App::output_hook");
            app.output_hook(&self.egui_ctx, &mut full_output);
        }

        if is_root_viewport && close_requested {
            let canceled = full_output.viewport_output[&ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::CancelClose);
            self.handle_close_request(canceled);
        }

        self.pending_full_output.append(full_output);
        core::mem::take(&mut self.pending_full_output)
    }

    /// Let the app tick its logic without showing any ui,
    /// because the window is minimized or occluded.
    ///
    /// No egui pass is run, so all ui state is left untouched:
    /// the app will find everything where it left it once the window is visible again.
    ///
    /// Only call this for the root viewport: only it has [`crate::App::logic`].
    pub fn update_logic_only(
        &mut self,
        app: &mut dyn epi::App,
        raw_input: egui::RawInput,
    ) -> egui::LogicOutput {
        let mut raw_input = self.prepare_raw_input(app, raw_input);

        let close_requested = raw_input.viewport().close_requested();

        let logic_output = self.egui_ctx.run_logic(&raw_input, |ctx| {
            profiling::scope!("App::logic");
            app.logic(ctx, &mut self.frame);
        });

        // No pass consumed the input. Keep a bounded batch for the next painted pass.
        bound_deferred_input(&mut raw_input, MAX_DEFERRED_INPUT_PAYLOAD);
        self.pending_raw_input = raw_input;

        if close_requested {
            let canceled = logic_output
                .viewport_commands
                .get(&ViewportId::ROOT)
                .is_some_and(|commands| commands.contains(&egui::ViewportCommand::CancelClose));
            self.handle_close_request(canceled);
        }

        logic_output
    }

    /// Prepend any input we couldn't give to egui earlier, set the time, and run the app hook.
    fn prepare_raw_input(
        &mut self,
        app: &mut dyn epi::App,
        new_input: egui::RawInput,
    ) -> egui::RawInput {
        let mut raw_input = core::mem::take(&mut self.pending_raw_input);
        // Native hover input is a snapshot, including an empty list when a drag has left.
        raw_input.hovered_files.clear();
        raw_input.append(new_input); // The new input wins where they overlap

        raw_input.time = Some(self.beginning.elapsed().as_secs_f64());

        app.raw_input_hook(&self.egui_ctx, &mut raw_input);

        raw_input
    }

    fn handle_close_request(&mut self, canceled: bool) {
        if canceled {
            log::debug!("Closing of root viewport canceled with ViewportCommand::CancelClose");
        } else {
            log::debug!("Closing root viewport (ViewportCommand::CancelClose was not sent)");
            self.close = true;
        }
    }

    pub fn report_frame_time(&mut self, seconds: f32) {
        self.frame.info.cpu_usage = Some(seconds);
    }

    pub fn pending_first_show(&self) -> bool {
        self.is_first_frame && self.show_root_after_first_frame
    }

    pub fn post_rendering(&mut self, window: &winit::window::Window) {
        profiling::function_scope!();
        if core::mem::take(&mut self.is_first_frame) && self.show_root_after_first_frame {
            if let Some(window_settings) = &self.restored_window_settings {
                window_settings.before_first_show(window);
            }
            // We keep hidden until we've painted something. See https://github.com/emilk/egui/pull/2279
            window.set_visible(true);
            if let Some(window_settings) = &self.restored_window_settings {
                window_settings.after_first_show(window);
            }
        }
    }

    // ------------------------------------------------------------------------
    // Persistence stuff:

    pub fn maybe_autosave(
        &mut self,
        app: &mut dyn epi::App,
        window: Option<&winit::window::Window>,
    ) {
        let now = Instant::now();
        if now - self.last_auto_save > app.auto_save_interval() {
            self.save(app, window);
            self.last_auto_save = now;
        }
    }

    pub fn save(&mut self, app: &mut dyn epi::App, window: Option<&winit::window::Window>) {
        #[cfg(not(feature = "persistence"))]
        let _ = (self, app, window);

        #[cfg(feature = "persistence")]
        if let Some(storage) = self.frame.storage_mut() {
            profiling::function_scope!();

            if let Some(window) = window
                && self.persist_window
            {
                profiling::scope!("native_window");
                let window_settings = WindowSettings::from_window(
                    self.egui_ctx.zoom_factor(),
                    window,
                    self.normal_geometry,
                );
                self.normal_geometry = Some(window_settings.normal_geometry());
                epi::set_value(storage, STORAGE_WINDOW_KEY, &window_settings);
            }
            if app.persist_egui_memory() {
                profiling::scope!("egui_memory");
                self.egui_ctx
                    .memory(|mem| epi::set_value(storage, STORAGE_EGUI_MEMORY_KEY, mem));
            }
            {
                profiling::scope!("App::save");
                app.save(storage);
            }

            profiling::scope!("Storage::flush");
            storage.flush();
        }
    }
}

fn load_default_egui_icon() -> egui::IconData {
    profiling::function_scope!();
    #[expect(clippy::unwrap_used)]
    crate::icon_data::from_png_bytes(&include_bytes!("../../data/icon.png")[..]).unwrap()
}

#[cfg(feature = "persistence")]
const STORAGE_EGUI_MEMORY_KEY: &str = "egui";

#[cfg(feature = "persistence")]
const STORAGE_WINDOW_KEY: &str = "window";

pub fn load_window_settings(_storage: Option<&dyn epi::Storage>) -> Option<WindowSettings> {
    profiling::function_scope!();
    #[cfg(feature = "persistence")]
    {
        epi::get_value(_storage?, STORAGE_WINDOW_KEY)
    }
    #[cfg(not(feature = "persistence"))]
    None
}

pub fn load_egui_memory(_storage: Option<&dyn epi::Storage>) -> Option<egui::Memory> {
    profiling::function_scope!();
    #[cfg(feature = "persistence")]
    {
        epi::get_value(_storage?, STORAGE_EGUI_MEMORY_KEY)
    }
    #[cfg(not(feature = "persistence"))]
    None
}

#[cfg(test)]
mod tests {
    use super::{MAX_DEFERRED_INPUT_ITEMS, bound_deferred_input};
    use egui::{Event, RawInput, ViewportEvent, ViewportId};

    #[test]
    fn hidden_ticks_keep_focus_loss_and_close_but_discard_stale_input() {
        let mut input = RawInput {
            focused: false,
            events: vec![Event::WindowFocused(false), Event::PointerGone],
            ..Default::default()
        };
        let viewport = input.viewports.entry(ViewportId::ROOT).or_default();
        viewport.occluded = Some(true);
        viewport.events.push(ViewportEvent::Close);

        for _ in 0..100 {
            input.events.extend(std::iter::repeat_n(
                Event::MouseMoved(egui::vec2(1.0, 2.0)),
                MAX_DEFERRED_INPUT_ITEMS,
            ));
            input.events.push(Event::Paste("old paste".into()));
            input
                .events
                .push(Event::Ime(egui::ImeEvent::Commit("stale".into())));
            input.hovered_files.push(egui::HoveredFile::default());
            bound_deferred_input(&mut input, 64);
        }

        // Text committed while parked is not replayed into whatever is focused on return.
        assert_eq!(
            input.events,
            [
                Event::WindowFocused(false),
                Event::PointerGone,
                super::composition_cancel()
            ]
        );
        assert!(input.hovered_files.is_empty());
        assert!(input.viewport().close_requested());
    }

    #[test]
    fn late_redraw_keeps_bounded_recent_input_including_focus_loss() {
        let mut input = RawInput::default();
        input.events.push(Event::WindowFocused(false));
        input.events.extend(std::iter::repeat_n(
            Event::MouseMoved(egui::vec2(1.0, 2.0)),
            MAX_DEFERRED_INPUT_ITEMS,
        ));
        input.events.push(Event::Paste("keep".into()));
        input.events.push(Event::Paste("too much".into()));
        input.events.push(Event::PointerGone);

        bound_deferred_input(&mut input, 4);

        assert_eq!(input.events.len(), MAX_DEFERRED_INPUT_ITEMS - 1);
        assert_eq!(input.events.first(), Some(&Event::WindowFocused(false)));
        assert_eq!(
            input.events[input.events.len() - 2],
            Event::Paste("keep".into())
        );
        assert_eq!(input.events.last(), Some(&Event::PointerGone));
    }

    #[test]
    fn trimmed_input_settles_held_state_and_keeps_a_new_touch_and_scroll_live() {
        use egui::{Modifiers, PointerButton, TouchDeviceId, TouchId, TouchPhase};

        let key = |pressed| Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::CTRL,
        };
        let button = |pressed| Event::PointerButton {
            pos: egui::Pos2::ZERO,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::CTRL,
        };
        let touch = |id, phase| Event::Touch {
            device_id: TouchDeviceId(1),
            id: TouchId(id),
            phase,
            pos: egui::Pos2::ZERO,
            force: None,
        };
        let wheel = |phase| Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::Vec2::ZERO,
            phase,
            source: egui::MouseWheelSource::Trackpad,
            modifiers: Modifiers::NONE,
        };

        // Everything is held when the window stops painting...
        let ctx = egui::Context::default();
        let held = vec![
            Event::ModifiersChanged(Modifiers::CTRL),
            key(true),
            button(true),
            touch(7, TouchPhase::Start),
            wheel(TouchPhase::Start),
            Event::Ime(egui::ImeEvent::Preedit {
                text: "ni".into(),
                active_range_chars: None,
            }),
        ];
        ctx.run_ui(
            RawInput {
                events: held,
                ..Default::default()
            },
            |_| {},
        )
        .drop_without_applying_deltas();
        assert!(ctx.input(|input| input.modifiers.ctrl && input.any_touches()));

        // ...and released, with a new touch and scroll gesture begun, before a burst of motion
        // pushes all of it past the item cap.
        let mut settled = vec![
            Event::ModifiersChanged(Modifiers::NONE),
            key(false),
            button(false),
            touch(7, TouchPhase::End),
            wheel(TouchPhase::End),
            touch(8, TouchPhase::Start),
            wheel(TouchPhase::Start),
            Event::Ime(egui::ImeEvent::Commit("你".into())),
        ];
        let mut input = RawInput::default();
        input.events.extend(settled.clone());
        input.events.extend(
            (0..MAX_DEFERRED_INPUT_ITEMS + 44)
                .map(|x| Event::PointerMoved(egui::pos2(x as f32, 0.0))),
        );
        input.events.push(touch(8, TouchPhase::Move));

        // No payload fits: the committed text gives way, but its composition still ends.
        bound_deferred_input(&mut input, 0);

        settled.pop();
        settled.push(super::composition_cancel());
        assert_eq!(input.events.len(), MAX_DEFERRED_INPUT_ITEMS);
        assert_eq!(input.events[..settled.len()], settled);

        ctx.run_ui(input, |_| {}).drop_without_applying_deltas();
        ctx.input(|input| {
            assert!(input.modifiers.is_none());
            assert!(input.keys_down.is_empty());
            assert!(!input.pointer.any_down());
            assert!(input.any_touches(), "the new touch kept its start");
        });
        let end = RawInput {
            events: vec![touch(8, TouchPhase::End)],
            ..Default::default()
        };
        ctx.run_ui(end, |_| {}).drop_without_applying_deltas();
        assert!(
            !ctx.input(|input| input.any_touches()),
            "the old touch ended"
        );
    }

    #[test]
    fn touches_past_the_item_cap_lose_moves_before_starts_and_never_a_key_release() {
        use egui::{TouchDeviceId, TouchId, TouchPhase};

        let release = Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let touches = MAX_DEFERRED_INPUT_ITEMS as u64 - 56;
        let touch = |id, phase| Event::Touch {
            device_id: TouchDeviceId(1),
            id: TouchId(id),
            phase,
            pos: egui::Pos2::ZERO,
            force: None,
        };
        let mut input = RawInput::default();
        input.events.push(release.clone());
        for phase in [TouchPhase::Start, TouchPhase::Move] {
            input.events.extend((0..touches).map(|id| touch(id, phase)));
        }

        bound_deferred_input(&mut input, 0);

        assert_eq!(input.events.len(), MAX_DEFERRED_INPUT_ITEMS);
        assert_eq!(input.events[0], release);
        for id in 0..touches {
            assert!(input.events.contains(&touch(id, TouchPhase::Start)));
        }
    }

    #[test]
    fn full_payload_budget_drops_a_path_for_its_image_but_not_unrelated_text() {
        let image = Event::PasteImage(std::sync::Arc::new(egui::ColorImage::filled(
            [2, 1],
            egui::Color32::WHITE,
        )));
        // The budget holds either payload of a pair, but not both.
        let kept = |text: &str| {
            let mut input = RawInput {
                events: vec![Event::Paste(text.into()), image.clone()],
                ..Default::default()
            };
            bound_deferred_input(&mut input, 12);
            input.events
        };

        assert_eq!(kept("file:///a"), [image.clone()]);
        assert_eq!(kept("some text"), [Event::Paste("some text".into())]);
    }
}
