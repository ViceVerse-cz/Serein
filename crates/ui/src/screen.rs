//! Screen selection is a local intent; the desktop owns capture and stream credentials.
use client_core::{
	State,
	screen::{
		AudioApp, AudioFilter, MAX_AUDIO_APPS, QualityLimit, Resolution, Settings, Source,
		SourceId, VaScaling, offered_frame_rates, offered_resolutions, picture,
	},
	voice::Phase,
};
use model::Id;
use std::borrow::Cow;

pub enum Request {
	Preview(Settings),
	Start(Settings),
	Reconfigure(Settings),
	Stop,
}

/// The source and quality of this device's current share.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LiveShare {
	/// `None` when the platform picker exposes only a placeholder source name.
	pub title: Option<String>,
	pub height: u32,
	pub fps: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ShareSelection {
	audio: bool,
	audio_filter: AudioFilter,
	cursor: bool,
	source: Option<SourceId>,
	resolution: Resolution,
	fps: u32,
}

pub struct ScreenUi {
	pub privacy_paused: bool,
	/// The outgoing source can still capture this dialog.
	pub capturing_display: bool,
	pub staging: Option<Settings>,
	pub private_preview: Option<egui::TextureHandle>,
	pub context: Option<(u64, Id, u64)>,
	pub open: bool,
	pub sources: Vec<Source>,
	pub selected: Option<SourceId>,
	pub refresh_requested: bool,
	pub request: Option<Request>,
	pub busy: bool,
	/// The previous capture worker is still retiring; a new share must wait for it.
	pub restarting: bool,
	/// Capture has produced a frame for this device's live share.
	pub sharing: bool,
	/// Kept apart from the dialog so later picker changes do not relabel a running share.
	pub(crate) started: Option<LiveShare>,
	/// Owned when it carries a run-time detail such as a Windows error code.
	pub status: Cow<'static, str>,
	pub capture_status: Option<&'static str>,
	pub supported: bool,
	pub preview: Option<egui::TextureHandle>,
	/// The share is running and the local picture is intentionally not updating.
	pub preview_paused: bool,
	limit: QualityLimit,
	resolution: Resolution,
	/// Selection the current resolution was chosen for. `None` until sources arrive.
	quality_for: Option<SourceId>,
	/// The applied selections while the live dialog is open or its request is in flight.
	previous_selection: Option<ShareSelection>,
	fps: u32,
	cursor: bool,
	audio: bool,
	audio_filter: AudioFilter,
	pub audio_apps: Vec<AudioApp>,
}
impl Default for ScreenUi {
	fn default() -> Self {
		Self {
			context: None,
			privacy_paused: false,
			capturing_display: false,
			staging: None,
			private_preview: None,
			open: false,
			sources: Vec::new(),
			selected: None,
			refresh_requested: false,
			request: None,
			busy: false,
			restarting: false,
			sharing: false,
			started: None,
			status: Cow::Borrowed(""),
			capture_status: None,
			supported: false,
			preview: None,
			preview_paused: false,
			limit: QualityLimit::new(0, Some(0)),
			resolution: Resolution::Source,
			quality_for: None,
			previous_selection: None,
			fps: 30,
			cursor: true,
			audio: false,
			audio_filter: AudioFilter::Source,
			audio_apps: Vec::new(),
		}
	}
}
impl ScreenUi {
	pub(crate) fn edit_settings(&mut self) {
		if self.sharing && self.started.is_some() && !self.open && self.previous_selection.is_none()
		{
			self.previous_selection = Some(self.selection());
			self.open = true;
			self.refresh_requested = true;
		}
	}

	pub(crate) fn applying_settings(&self) -> bool {
		self.previous_selection.is_some() && !self.open
	}

	fn selection(&self) -> ShareSelection {
		ShareSelection {
			audio: self.audio,
			audio_filter: self.audio_filter,
			cursor: self.cursor,
			source: self.selected,
			resolution: self.resolution,
			fps: self.fps,
		}
	}

	pub fn finish_settings_change(&mut self, applied: Option<Settings>) {
		let Some(previous) = self.previous_selection.take() else {
			return;
		};
		if let Some(settings) = applied {
			let title = self.selected_source().map(|source| source.name.clone());
			if let Some(share) = &mut self.started {
				if Some(settings.source) != previous.source {
					share.title = title;
				}
				share.height = settings.height;
				share.fps = settings.fps;
			}
		} else {
			self.selected = previous.source;
			self.quality_for = previous.source;
			self.resolution = previous.resolution;
			self.fps = previous.fps;
			self.audio = previous.audio;
			self.audio_filter = previous.audio_filter;
			self.cursor = previous.cursor;
		}
	}

	pub(crate) fn launch(&mut self, state: &State) {
		let Some(call) = &state.voice.active else {
			return;
		};
		if self.busy {
			self.request = Some(Request::Stop);
			return;
		}
		if self.restarting {
			return;
		}
		self.audio = false;
		self.audio_filter = AudioFilter::Source;
		self.audio_apps.clear();
		self.context = Some((state.generation, call.channel, call.request));
		self.open = true;
		self.selected = None;
		self.quality_for = None;
		self.sources.clear();
		if state.demo {
			self.sources = if cfg!(target_os = "macos") {
				vec![Source {
					id: SourceId::SystemPicker,
					name: crate::i18n::translate("screen-macos-system-picker"),
					width: 0,
					height: 0,
					refresh_hz: 0,
				}]
			} else {
				vec![
					Source {
						id: SourceId::Display(1),
						name: "Display 1 · Synthetic preview".into(),
						width: 2560,
						height: 1440,
						refresh_hz: 165,
					},
					Source {
						id: SourceId::Window(2),
						name: "Project notes · Synthetic window".into(),
						width: 1280,
						height: 720,
						refresh_hz: 60,
					},
				]
			};
			self.selected = self.sources.first().map(|source| source.id);
			self.status = "Offline preview · no screen is captured".into();
		} else {
			self.refresh_requested = true;
			self.status = "Looking for screens and windows…".into();
		}
	}
	fn selected_source(&self) -> Option<&Source> {
		self.sources
			.iter()
			.find(|source| Some(source.id) == self.selected)
	}

	fn geometry(&self) -> (u32, u32, u32) {
		self.selected_source().map_or((0, 0, 0), |source| {
			(source.width, source.height, source.refresh_hz)
		})
	}

	/// Whether the selected source is sized only after the system picker.
	fn sized_after_pick(&self) -> bool {
		self.selected_source()
			.is_some_and(|source| source.id.sized_after_pick())
	}

	/// A private preview over a lowered limit goes back to the choices.
	fn set_limit(&mut self, limit: QualityLimit) {
		self.limit = limit;
		if self.staging.is_some() && !(limit.allows(self.resolution) && limit.allows_fps(self.fps))
		{
			self.staging = None;
			self.private_preview = None;
		}
	}

	fn resolutions(&self) -> impl Iterator<Item = Resolution> + use<> {
		let (width, height, _) = self.geometry();
		let limit = self.limit;
		offered_resolutions(width, height, self.sized_after_pick())
			.filter(move |resolution| limit.allows(*resolution))
	}

	fn frame_rates(&self) -> impl Iterator<Item = u32> + use<> {
		let limit = self.limit;
		offered_frame_rates(self.geometry().2).filter(move |fps| limit.allows_fps(*fps))
	}

	fn align_quality(&mut self) {
		let offered: Vec<_> = self.resolutions().collect();
		if offered.is_empty() {
			return;
		}
		if self.quality_for.is_none() && self.quality_for != self.selected {
			self.resolution = preferred_resolution(&offered);
		}
		self.quality_for = self.selected;
		if !offered.contains(&self.resolution) {
			self.resolution = preferred_resolution(&offered);
		}
		let rates: Vec<_> = self.frame_rates().collect();
		if !rates.contains(&self.fps) {
			self.fps = rates
				.into_iter()
				.rev()
				.find(|fps| *fps <= self.fps)
				.unwrap_or(30);
		}
	}

	fn settings(&self, va_scaling: VaScaling) -> Option<Settings> {
		let source = self.selected_source()?;
		let (width, height) = picture(
			self.resolution,
			source.width,
			source.height,
			source.id.sized_after_pick(),
		)?;
		if self.list_audio_apps()
			&& !self
				.audio_apps
				.iter()
				.any(|app| self.audio_filter.allows(app.id))
		{
			return None;
		}
		let settings = Settings {
			source: source.id,
			width,
			height,
			fps: self.fps,
			cursor: self.cursor,
			va_scaling,
			audio: self.audio,
			audio_filter: self.audio_filter,
		};
		settings.valid().then_some(settings)
	}
	pub(super) fn show(&mut self, ctx: &egui::Context, state: &State, va_scaling: VaScaling) {
		let guild = state.voice.active.as_ref().and_then(|call| call.guild);
		let boost_level = guild.map(|id| {
			state
				.guild(id)
				.and_then(|guild| guild.premium_tier)
				.unwrap_or(0)
		});
		self.set_limit(QualityLimit::new(state.premium_type, boost_level));
		let current = state
			.voice
			.active
			.as_ref()
			.filter(|c| c.phase != Phase::Failed)
			.map(|c| (state.generation, c.channel, c.request));
		if self.context.is_some() && current != self.context {
			self.previous_selection = None;
			self.staging = None;
			self.private_preview = None;
			self.privacy_paused = false;
			self.audio_apps.clear();
			self.audio_filter = AudioFilter::Source;
			self.audio = false;
			self.preview = None;
			self.open = false;
			self.sources.clear();
			self.selected = None;
			self.quality_for = None;
			self.request = None;
			self.refresh_requested = false;
			self.sharing = false;
			self.started = None;
		}
		if self.previous_selection.is_some() && !self.sharing {
			self.finish_settings_change(None);
			self.open = false;
		}
		if !self.open {
			return;
		}
		let live = self.previous_selection.is_some();
		let mut cancel = false;
		let mut confirm = false;
		let mut back = false;
		let response = crate::dialog::Dialog::new(
			"screen-share-settings",
			crate::i18n::translate(if self.staging.is_some() {
				"screen-private-preview"
			} else if live {
				"screen-live-stream-settings"
			} else {
				"screen-show-share-your-screen"
			}),
		)
		.width(540.0)
		.show(ctx, |dialog| {
			dialog.scroll(410.0, |ui| {
				if live {
					ui.strong(crate::i18n::translate(if self.privacy_paused {
						"screen-private-paused"
					} else {
						"screen-private-current"
					}));
					if !self.privacy_paused
						&& let Some(title) =
							self.started.as_ref().and_then(|share| share.title.as_ref())
					{
						ui.label(title);
					}
				}
				if let Some(settings) = self.staging {
					if let Some(texture) = &self.private_preview {
						ui.add(
							egui::Image::new(texture)
								.max_size(egui::vec2(ui.available_width(), 250.))
								.maintain_aspect_ratio(true),
						);
					} else {
						ui.spinner();
						// A display can still be live while direct capture starts.
						return;
					}
					ui.label(format!(
						"{} × {} · {} fps",
						settings.width, settings.height, settings.fps
					));
					if settings.audio {
						ui.strong(crate::i18n::translate(match settings.audio_filter {
							AudioFilter::Source => {
								if cfg!(target_os = "windows") {
									"screen-body-share-the-shared-apps-sound-or-other-apps-for-a-screen"
								} else if cfg!(target_os = "macos") {
									"screen-body-send-what-your-mac-plays-along-with-the-screen-serein"
								} else {
									"screen-body-share-sound-from-other-apps-even-when-sharing-one-window"
								}
							}
							AudioFilter::System => "screen-body-share-system-audio",
							AudioFilter::Apps(_) => "screen-audio-apps",
						}));
						if cfg!(target_os = "windows")
							&& matches!(settings.audio_filter, AudioFilter::Apps(_))
						{
							ui.label(crate::i18n::translate("screen-audio-process-tree"));
						}
						if self.capturing_display {
							return;
						}
						for app in &self.audio_apps {
							if matches!(settings.audio_filter, AudioFilter::Apps(_))
								&& settings.audio_filter.allows(app.id)
							{
								ui.label(&app.name);
							}
						}
					} else {
						ui.label(crate::i18n::translate("screen-private-silent"));
					}
				} else {
					self.body(ui, state);
				}
			});
			dialog.footer(|ui| {
				let allowed = !state.demo
					&& self.supported
					&& !self.restarting
					&& (live || !self.busy)
					&& state.voice.active.as_ref().is_some_and(|call| {
						matches!(call.phase, Phase::Connected | Phase::Waiting)
							&& if live {
								state.has_stream_access(call.channel)
							} else {
								state.can_stream(call.channel)
							}
					})
					&& if self.staging.is_some() {
						self.private_preview.is_some()
					} else {
						self.settings(va_scaling).is_some()
					};
				ui.add_enabled_ui(allowed, |ui| {
					confirm = crate::dialog::action(
						ui,
						if self.staging.is_none() {
							"screen-private-preview"
						} else if live {
							"screen-live-apply"
						} else {
							"screen-show-share-screen"
						},
						crate::dialog::Action::Primary,
					)
					.clicked();
				});
				if self.staging.is_some() {
					back = crate::dialog::action(
						ui,
						"screen-private-back",
						crate::dialog::Action::Neutral,
					)
					.clicked();
				}
				cancel =
					crate::dialog::action(ui, "screen-show-cancel", crate::dialog::Action::Neutral)
						.clicked();
			});
		});
		if cancel || response.close {
			self.finish_settings_change(None);
			self.open = false;
		} else if back {
			self.staging = None;
			self.private_preview = None;
		} else if confirm {
			if let Some(settings) = self.staging {
				if live {
					self.request = Some(Request::Reconfigure(settings));
				} else {
					self.started = self.selected_source().map(|source| LiveShare {
						title: (!matches!(source.id, SourceId::SystemPicker | SourceId::Portal))
							.then(|| source.name.clone()),
						height: settings.height,
						fps: settings.fps,
					});
					self.request = Some(Request::Start(settings));
				}
				self.open = false;
			} else if let Some(settings) = self.settings(va_scaling) {
				self.request = Some(Request::Preview(settings));
			}
		}
	}

	/// Source list, then the capture options that the plan and the server include.
	fn body(&mut self, ui: &mut egui::Ui, state: &State) {
		self.source_controls(ui, state);
		self.quality_controls(ui);
		self.capture_controls(ui);
	}

	fn source_controls(&mut self, ui: &mut egui::Ui, state: &State) {
		let colors = crate::design::palette(ui);
		ui.horizontal(|ui| {
			ui.label(crate::design::eyebrow(
				ui,
				crate::i18n::translate("screen-body-screen-or-window"),
				colors.muted,
			));
			ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
				if ui
					.add_enabled_ui(
						!state.demo && (!cfg!(target_os = "linux") || self.list_audio_apps()),
						|ui| {
							crate::design::text_action(
								ui,
								&crate::i18n::translate("screen-body-refresh"),
							)
						},
					)
					.inner
					.clicked()
				{
					if self.previous_selection.is_none() {
						self.selected = None;
						self.quality_for = None;
						self.sources.clear();
					}
					self.refresh_requested = true;
					self.status = "Looking for screens and windows…".into();
				}
			});
		});
		ui.add_space(6.0);
		egui::ScrollArea::vertical()
			.id_salt("screen-sources")
			.max_height(196.0)
			.show(ui, |ui| self.source_list(ui));
		self.align_quality();
		ui.add_space(14.0);
	}

	fn quality_controls(&mut self, ui: &mut egui::Ui) {
		let colors = crate::design::palette(ui);
		ui.horizontal_wrapped(|ui| {
			if ui
				.button(crate::i18n::translate("screen-private-motion"))
				.clicked()
			{
				self.resolution = Resolution::Preset {
					width: 1280,
					height: 720,
				};
				self.fps = 60;
			}
			if ui
				.button(crate::i18n::translate("screen-private-detail"))
				.clicked()
			{
				self.resolution = self.resolutions().last().unwrap_or(self.resolution);
				self.fps = 30;
			}
		});
		self.align_quality();
		ui.label(crate::design::eyebrow(
			ui,
			crate::i18n::translate("screen-body-quality"),
			colors.muted,
		));
		ui.add_space(6.0);
		ui.horizontal_wrapped(|ui| {
			ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
			for resolution in self.resolutions() {
				let label = match resolution {
					Resolution::Source => "screen-body-source".to_owned(),
					Resolution::Preset { height, .. } => format!("{height}p"),
				};
				if segment(ui, &label, self.resolution == resolution).clicked() {
					self.resolution = resolution;
				}
			}
		});
		ui.add_space(8.0);
		ui.label(crate::design::eyebrow(
			ui,
			crate::i18n::translate("screen-body-frame-rate"),
			colors.muted,
		));
		ui.add_space(6.0);
		ui.horizontal_wrapped(|ui| {
			ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
			for fps in self.frame_rates() {
				if segment(ui, &format!("{fps} fps"), self.fps == fps).clicked() {
					self.fps = fps;
				}
			}
		});
		ui.add_space(4.0);
		ui.add(
			egui::Label::new(
				egui::RichText::new(crate::i18n::translate(
					"screen-body-quality-follows-your-plan",
				))
				.size(12.0)
				.color(colors.muted),
			)
			.wrap(),
		);
	}

	pub fn selected_audio_apps(&self) -> Option<AudioFilter> {
		self.list_audio_apps().then_some(self.audio_filter)
	}

	pub fn list_audio_apps(&self) -> bool {
		self.audio && matches!(self.audio_filter, AudioFilter::Apps(_))
	}

	fn audio_controls(&mut self, ui: &mut egui::Ui) {
		use crate::i18n::translate;
		let previous = self.audio_filter;
		ui.horizontal_wrapped(|ui| {
			ui.selectable_value(
				&mut self.audio_filter,
				AudioFilter::Source,
				translate("screen-audio-default"),
			);
			ui.selectable_value(
				&mut self.audio_filter,
				AudioFilter::System,
				translate("screen-body-share-system-audio"),
			);
			if ui
				.selectable_label(self.list_audio_apps(), translate("screen-audio-apps"))
				.clicked()
			{
				if !self.list_audio_apps() {
					self.audio_filter = AudioFilter::Apps([0; MAX_AUDIO_APPS]);
				}
				self.refresh_requested = true;
			}
		});
		let AudioFilter::Apps(ids) = &mut self.audio_filter else {
			if previous != self.audio_filter {
				self.audio_apps.clear();
			}
			return;
		};
		if cfg!(target_os = "windows") {
			ui.label(translate("screen-audio-process-tree"));
		}
		// Apps mode can be selected after Desktop has already polled this frame.
		if self.capturing_display {
			ui.spinner();
			ui.ctx().request_repaint();
			return;
		}
		if self.audio_apps.is_empty() {
			ui.label(translate("screen-audio-no-apps"));
			return;
		}
		if ui
			.small_button(translate("screen-audio-select-all"))
			.clicked()
		{
			ids.fill(0);
			for (id, app) in ids.iter_mut().zip(&self.audio_apps) {
				*id = app.id;
			}
		}
		for app in &self.audio_apps {
			let mut selected = ids.contains(&app.id);
			if ui
				.push_id(app.id, |ui| ui.checkbox(&mut selected, &app.name))
				.inner
				.changed()
			{
				for id in &mut *ids {
					if *id == app.id || !self.audio_apps.iter().any(|item| item.id == *id) {
						*id = 0;
					}
				}
				if selected && let Some(slot) = ids.iter_mut().find(|id| **id == 0) {
					*slot = app.id;
				}
			}
		}
	}

	fn capture_controls(&mut self, ui: &mut egui::Ui) {
		let colors = crate::design::palette(ui);
		ui.add_space(10.0);
		crate::design::switch(
			ui,
			"screen-body-show-cursor",
			Some("screen-body-include-the-pointer-in-the-shared-video"),
			&mut self.cursor,
		);
		if self.supported {
			ui.add_space(6.0);
			crate::design::switch(
				ui,
				"screen-audio-share",
				(self.audio_filter == AudioFilter::Source).then_some(
					if cfg!(target_os = "macos") {
						"screen-body-send-what-your-mac-plays-along-with-the-screen-serein"
					} else if cfg!(target_os = "windows") {
						"screen-body-share-the-shared-apps-sound-or-other-apps-for-a-screen"
					} else {
						"screen-body-share-sound-from-other-apps-even-when-sharing-one-window"
					},
				),
				&mut self.audio,
			);
			if self.audio {
				self.audio_controls(ui);
			}
		}
		ui.add_space(4.0);
		ui.add(
			egui::Label::new(
				egui::RichText::new(crate::i18n::translate(
					"screen-body-your-call-microphone-keeps-its-current-settings",
				))
				.size(12.0)
				.color(colors.muted),
			)
			.wrap(),
		);
		if !self.status.is_empty() {
			ui.add_space(10.0);
			egui::Frame::new()
				.fill(colors.base)
				.corner_radius(8)
				.inner_margin(egui::Margin::symmetric(12, 10))
				.show(ui, |ui| {
					ui.set_width(ui.available_width());
					ui.add(
						egui::Label::new(
							egui::RichText::new(&*self.status)
								.size(12.0)
								.color(colors.muted),
						)
						.wrap(),
					);
				});
		}
	}

	/// Selectable source rows; the caller bounds the height so options stay visible.
	fn source_list(&mut self, ui: &mut egui::Ui) {
		let colors = crate::design::palette(ui);
		if self.sources.is_empty() {
			egui::Frame::new()
				.fill(colors.base)
				.corner_radius(8)
				.inner_margin(egui::Margin::symmetric(12, 14))
				.show(ui, |ui| {
					ui.set_width(ui.available_width());
					ui.add(
						egui::Label::new(
							egui::RichText::new(crate::i18n::translate(
								"screen-source-list-no-screens-or-windows-are-available-yet",
							))
							.size(13.0)
							.color(colors.muted),
						)
						.wrap(),
					);
				});
		}
		for source in &self.sources {
			let selected = self.selected == Some(source.id);
			let (rect, response) = ui
				.allocate_exact_size(egui::vec2(ui.available_width(), 48.0), egui::Sense::click());
			let fill = if selected {
				colors.accent.gamma_multiply(0.18)
			} else if response.hovered() || response.has_focus() {
				colors.hover
			} else {
				colors.base
			};
			ui.painter().rect_filled(rect, 8, fill);
			if selected {
				ui.painter().rect_stroke(
					rect,
					8,
					egui::Stroke::new(1.0, colors.accent),
					egui::StrokeKind::Inside,
				);
			}
			let display = matches!(source.id, SourceId::Display(_) | SourceId::X11Desktop);
			crate::icons::paint(
				ui.painter(),
				if display {
					crate::icons::Icon::Television
				} else {
					crate::icons::Icon::ScreenShare
				},
				egui::Rect::from_center_size(
					egui::pos2(rect.left() + 26.0, rect.center().y),
					egui::Vec2::splat(20.0),
				),
				if selected {
					colors.accent
				} else {
					colors.muted
				},
			);
			let text_left = rect.left() + 46.0;
			let text_width = (rect.right() - 36.0 - text_left).max(40.0);
			let source_name = if source.id == SourceId::SystemPicker {
				crate::i18n::translate("screen-macos-system-picker")
			} else {
				source.name.clone()
			};
			let name = ui.painter().layout(
				source_name.clone(),
				egui::FontId::new(14.0, crate::design::medium_family(ui.ctx())),
				colors.text_strong,
				text_width,
			);
			let kind = ui.painter().layout_no_wrap(
				match source.id {
					SourceId::Display(_) | SourceId::X11Desktop => {
						crate::i18n::translate("screen-source-kind-screen")
					}
					SourceId::Window(_) => crate::i18n::translate("general-window"),
					SourceId::SystemPicker => {
						crate::i18n::translate("screen-macos-system-picker-kind")
					}
					#[allow(unreachable_patterns)] // Portal may be absent outside Linux.
					_ => crate::i18n::translate("screen-source-kind-system-dialog"),
				},
				egui::FontId::proportional(11.0),
				colors.muted,
			);
			let total = name.size().y + kind.size().y;
			let mut y = rect.center().y - total * 0.5;
			ui.painter()
				.galley(egui::pos2(text_left, y), name, colors.text_strong);
			y += total - kind.size().y;
			ui.painter()
				.galley(egui::pos2(text_left, y), kind, colors.muted);
			if selected {
				crate::icons::paint(
					ui.painter(),
					crate::icons::Icon::Check,
					egui::Rect::from_center_size(
						egui::pos2(rect.right() - 20.0, rect.center().y),
						egui::Vec2::splat(16.0),
					),
					colors.accent,
				);
			}
			response.widget_info(|| {
				egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, &source_name)
			});
			if response.clicked() {
				self.selected = Some(source.id);
			}
			ui.add_space(4.0);
		}
	}
}

fn preferred_resolution(offered: &[Resolution]) -> Resolution {
	if cfg!(target_os = "linux") {
		offered
			.iter()
			.copied()
			.find(|item| matches!(item, Resolution::Preset { height: 720, .. }))
			.unwrap_or(offered[offered.len() - 1])
	} else {
		// Source when the size is known, otherwise the largest preset (listed last).
		offered[offered.len() - 1]
	}
}

/// Compact segmented choice used by the quality and frame-rate rows.
fn segment(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
	let label = crate::i18n::translate_if_key(label);
	let colors = crate::design::palette(ui);
	// The galley keeps the colour it is laid out in, so it must be the one painted.
	let color = if selected {
		colors.accent_text
	} else {
		colors.text_strong
	};
	let galley = ui.painter().layout_no_wrap(
		label.to_owned(),
		egui::FontId::new(
			13.0,
			if selected {
				crate::design::ink_family(
					ui,
					crate::design::Weight::Medium,
					colors.accent_text,
					colors.accent,
				)
			} else {
				crate::design::medium_family(ui.ctx())
			},
		),
		color,
	);
	let (rect, response) = ui.allocate_exact_size(
		egui::vec2(galley.size().x + 24.0, 32.0),
		egui::Sense::click(),
	);
	let fill = if selected {
		colors.accent
	} else if response.hovered() || response.has_focus() {
		colors.hover
	} else {
		colors.base
	};
	ui.painter().rect_filled(rect, 8, fill);
	ui.painter().galley(
		egui::pos2(
			rect.center().x - galley.size().x * 0.5,
			rect.center().y - galley.size().y * 0.5,
		),
		galley,
		color,
	);
	response.widget_info(|| {
		egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, &label)
	});
	response
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn live_source_selection_commits_only_after_capture_accepts_it() {
		let display = SourceId::Display(1);
		let window = SourceId::Window(2);
		let sources = [
			(display, "Display", 1920, 1080),
			(window, "Window", 1280, 720),
		]
		.into_iter()
		.map(|(id, name, width, height)| Source {
			id,
			name: name.into(),
			width,
			height,
			refresh_hz: 60,
		})
		.collect();
		let mut picker = ScreenUi {
			sources,
			selected: Some(display),
			sharing: true,
			started: Some(LiveShare {
				title: Some("Display".into()),
				height: 1080,
				fps: 30,
			}),
			..Default::default()
		};
		picker.edit_settings();
		picker.selected = Some(window);
		picker.fps = 60;
		picker.open = false;
		assert!(picker.applying_settings());
		assert_eq!(
			picker.started.as_ref().unwrap().title.as_deref(),
			Some("Display")
		);
		picker.finish_settings_change(None);
		assert_eq!(picker.selected, Some(display));
		assert_eq!(picker.fps, 30);

		picker.edit_settings();
		picker.selected = Some(window);
		picker.fps = 60;
		let scaling = VaScaling {
			amd_single_pass: true,
			force_non_amd: true,
		};
		let settings = picker.settings(scaling).unwrap();
		assert_eq!(settings.va_scaling, scaling);
		picker.open = false;
		picker.finish_settings_change(Some(settings));
		let share = picker.started.unwrap();
		assert_eq!(share.title.as_deref(), Some("Window"));
		assert_eq!((share.height, share.fps), (720, 60));
	}

	#[test]
	fn stale_source_cannot_start_capture() {
		let mut picker = ScreenUi {
			selected: Some(SourceId::Window(7)),
			..Default::default()
		};
		assert!(picker.settings(VaScaling::default()).is_none());
		picker.sources.push(Source {
			id: SourceId::Window(7),
			name: "Synthetic window".into(),
			width: 1920,
			height: 1080,
			refresh_hz: 60,
		});
		assert!(picker.settings(VaScaling::default()).is_some());
		picker.sources.clear();
		assert!(picker.settings(VaScaling::default()).is_none());
	}

	#[test]
	fn quality_row_runs_from_480p_to_source_for_any_source_size() {
		let heights = |offered: &[Resolution]| -> Vec<u32> {
			offered
				.iter()
				.map(|resolution| match resolution {
					Resolution::Source => 0,
					Resolution::Preset { height, .. } => *height,
				})
				.collect()
		};
		// Like Discord, every choice is offered even for a smaller source.
		let offered: Vec<_> = offered_resolutions(1280, 720, false).collect();
		assert_eq!(heights(&offered), [480, 720, 1080, 1440, 2160, 0]);
		assert_eq!(
			preferred_resolution(&offered),
			if cfg!(target_os = "linux") {
				Resolution::Preset {
					width: 1280,
					height: 720,
				}
			} else {
				Resolution::Source
			}
		);
		// The Linux portal is sized after the pick, so it offers them all too.
		let portal: Vec<_> = offered_resolutions(0, 0, true).collect();
		assert_eq!(heights(&portal), [480, 720, 1080, 1440, 2160, 0]);
		// Other unknown sizes (macOS picker, whole X11 desktop) keep the 1080p cap.
		let unknown: Vec<_> = offered_resolutions(0, 0, false).collect();
		assert_eq!(heights(&unknown), [480, 720, 1080]);
	}

	#[test]
	fn presets_bound_the_picture_without_upscaling() {
		let preset = |width, height| Resolution::Preset { width, height };
		// A 1080p window shared at 1440p or 2160p keeps its native size.
		assert_eq!(
			picture(preset(2560, 1440), 1920, 1080, false),
			Some((1920, 1080))
		);
		assert_eq!(
			picture(preset(3840, 2160), 1919, 1081, false),
			Some((1918, 1080))
		);
		// A larger source is scaled into the preset at its own aspect ratio, so neither an
		// ultrawide display nor a portrait window is letterboxed into 16:9 (issue #1050).
		assert_eq!(
			picture(preset(1920, 1080), 2560, 1440, false),
			Some((1920, 1080))
		);
		assert_eq!(
			picture(preset(1920, 1080), 5120, 1440, false),
			Some((1920, 540))
		);
		assert_eq!(
			picture(preset(1920, 1080), 1080, 2400, false),
			Some((486, 1080))
		);
		// Scaled edges round to the nearest even pixel, and a sliver stays encodable.
		assert_eq!(
			picture(preset(854, 480), 1920, 1080, false),
			Some((854, 480))
		);
		assert_eq!(picture(preset(854, 480), 1024, 16, false), Some((854, 16)));
		assert_eq!(
			picture(Resolution::Source, 2560, 1440, false),
			Some((2560, 1440))
		);
		// The portal sends the bound; the worker narrows it to the picked display.
		assert_eq!(picture(Resolution::Source, 0, 0, true), Some((3840, 2160)));
		assert_eq!(picture(preset(2560, 1440), 0, 0, true), Some((2560, 1440)));
		assert_eq!(picture(preset(2560, 1440), 0, 0, false), None);
		assert_eq!(picture(Resolution::Source, 0, 0, false), None);
		let bound = Settings {
			source: SourceId::Portal,
			width: 3840,
			height: 2160,
			fps: 30,
			cursor: true,
			va_scaling: Default::default(),
			audio: false,
			audio_filter: Default::default(),
		};
		let picked = bound.fitted_to(2560, 1440);
		assert_eq!((picked.width, picked.height), (2560, 1440));
		assert!(picked.bit_rate() < bound.bit_rate());
		// A picked display larger than the bound keeps its shape; an unknown one keeps the bound.
		let ultrawide = bound.fitted_to(5120, 1440);
		assert_eq!((ultrawide.width, ultrawide.height), (3840, 1080));
		let full_hd = Settings {
			width: 1920,
			height: 1080,
			..bound
		};
		let fitted = full_hd.fitted_to(3440, 1440);
		assert_eq!((fitted.width, fitted.height), (1920, 804));
		assert_eq!(bound.fitted_to(0, 0).width, 3840);
	}

	#[test]
	fn retiring_share_blocks_new_picker_until_cleanup_finishes() {
		let state = test_support::voice_demo_state();
		let mut picker = ScreenUi {
			restarting: true,
			..Default::default()
		};
		picker.launch(&state);
		assert!(!picker.open && picker.context.is_none() && picker.request.is_none());
		picker.restarting = false;
		picker.launch(&state);
		assert!(picker.open && picker.context.is_some());
	}

	#[test]
	fn quality_stays_within_the_plan_and_the_server_boosts() {
		let display = Source {
			id: SourceId::Display(1),
			name: "Display".into(),
			width: 3840,
			height: 2160,
			refresh_hz: 165,
		};
		let picker = |premium_type, boost_level| ScreenUi {
			selected: Some(display.id),
			quality_for: Some(display.id),
			sources: vec![display.clone()],
			limit: QualityLimit::new(premium_type, boost_level),
			resolution: Resolution::Source,
			fps: 120,
			..Default::default()
		};
		let (base, level_1, level_2) = ((720, 30), (720, 60), (1080, 60));
		for (premium_type, limits) in [
			(0, [base, base, level_1, level_2, level_2]),
			(1, [(1080, 60); 5]),
			(2, [(2160, 60); 5]),
			(3, [level_2, base, level_1, level_2, level_2]),
		] {
			for (boost_level, (height, fps)) in [None, Some(0), Some(1), Some(2), Some(3)]
				.into_iter()
				.zip(limits)
			{
				let case = (premium_type, boost_level);
				let mut picker = picker(premium_type, boost_level);
				let best = picker.resolutions().last().unwrap();
				assert_eq!(
					picture(best, 3840, 2160, false).unwrap().1,
					height,
					"{case:?}"
				);
				picker.align_quality();
				let kept = picker.settings(VaScaling::default()).unwrap();
				assert!(kept.height <= height, "{case:?}");
				assert_eq!(kept.fps, fps, "{case:?}");
			}
		}
		// The server loses its Boost level while the private preview is open.
		let mut picker = picker(0, Some(2));
		picker.align_quality();
		picker.staging = picker.settings(VaScaling::default());
		picker.set_limit(QualityLimit::new(0, Some(2)));
		assert!(picker.staging.is_some());
		picker.set_limit(QualityLimit::new(0, Some(0)));
		assert!(picker.staging.is_none());
	}

	#[test]
	fn system_picker_offers_every_choice_and_starts_with_the_bound() {
		let mut picker = ScreenUi {
			limit: QualityLimit::new(2, None),
			selected: Some(SourceId::Portal),
			sources: vec![Source {
				id: SourceId::Portal,
				name: "Choose in the system picker".into(),
				width: 0,
				height: 0,
				refresh_hz: 0,
			}],
			..Default::default()
		};
		picker.align_quality();
		picker.resolution = Resolution::Source;
		let settings = picker.settings(VaScaling::default()).unwrap();
		assert_eq!((settings.width, settings.height), (3840, 2160));
		picker.resolution = Resolution::Preset {
			width: 2560,
			height: 1440,
		};
		let settings = picker.settings(VaScaling::default()).unwrap();
		assert_eq!((settings.width, settings.height), (2560, 1440));
	}
}
