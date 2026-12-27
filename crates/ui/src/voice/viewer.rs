//! Per-watch controls. Every view borrows the same desktop texture and audio mix.
use super::{Id, MessagingUi, StageFocus, State, fit_rect};
use crate::i18n::translate;
use egui::{Color32, Rect, Ui, Vec2};

#[derive(Default, PartialEq, Clone, Copy)]
enum Window {
	#[default]
	Inline,
	Detached,
	Floating,
}

#[derive(Default)]
pub(crate) struct StreamView {
	user: Option<Id>,
	window: Window,
	fps: Option<u32>,
	visible: bool,
	was_visible: bool,
	primary: bool,
	stats: bool,
	inline: Framing,
	detached: Framing,
}

#[derive(Default)]
struct Framing {
	zoom: f32,
	pan: Vec2,
	portrait: Option<bool>,
}

impl Framing {
	fn paint(
		&mut self,
		ui: &mut Ui,
		rect: Rect,
		user: Id,
		texture: egui::load::SizedTexture,
	) -> Rect {
		let content = fit_rect(rect, texture.size);
		let portrait = texture.size.y > texture.size.x;
		if self.portrait != Some(portrait) {
			self.portrait = Some(portrait);
			self.zoom = 1.0;
			self.pan = Vec2::ZERO;
		}
		if ui.rect_contains_pointer(rect)
			&& let Some(pointer) = ui.input(|i| i.pointer.hover_pos())
		{
			let factor = ui.input_mut(|i| {
				let factor = (i.smooth_scroll_delta.y * 0.005).exp() * i.zoom_delta();
				i.smooth_scroll_delta = Vec2::ZERO;
				factor
			});
			let next = (self.zoom * factor).clamp(1.0, 8.0);
			let offset = pointer - rect.center();
			self.pan = offset - (offset - self.pan) * (next / self.zoom);
			self.zoom = next;
		}
		if self.zoom > 1.0 {
			let drag = ui.interact(
				rect,
				ui.scope_id().with(("stream-pan", user)),
				egui::Sense::drag(),
			);
			self.pan += drag.drag_delta();
			let size = content.size() * self.zoom;
			let bound = ((size - rect.size()) * 0.5).max(Vec2::ZERO);
			self.pan = self.pan.clamp(-bound, bound);
			let image = Rect::from_center_size(rect.center() + self.pan, size);
			ui.painter().with_clip_rect(rect).image(
				texture.id,
				image,
				Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
				Color32::WHITE,
			);
			image.intersect(rect)
		} else {
			self.pan = Vec2::ZERO;
			ui.put(
				content,
				egui::Image::from_texture((texture.id, content.size())).corner_radius(8),
			);
			content
		}
	}
}

impl MessagingUi {
	fn stream_slot(&self, user: Id) -> Option<usize> {
		self.voice_streams
			.iter()
			.position(|s| s.streamer == Some(user))
	}

	/// Upload cadence, independent of decoder reference frames and negotiated quality.
	pub fn stream_fps_limit(&self, user: Id) -> Option<u32> {
		let slot = self.stream_slot(user)?;
		let view = &self.stream_views[slot];
		if view.user != Some(user) || self.voice_streams[slot].texture.is_none() {
			return None;
		}
		if !view.visible {
			return Some(0);
		}
		if let Some(fps) = view.fps {
			return Some(fps);
		}
		if view.primary {
			return None;
		}
		if self.stream_views.iter().any(|v| v.primary) {
			return Some(15);
		}
		(self.stream_views.iter().filter(|v| v.visible).count() > 1).then_some(30)
	}

	/// Root-only texture updates cannot present immediate child viewports.
	pub fn has_stream_window(&self) -> bool {
		self.stream_views
			.iter()
			.any(|v| v.window != Window::Inline && v.visible)
	}

	pub(crate) fn show_stream_windows(&mut self, ctx: &egui::Context, state: &State) {
		for slot in 0..self.voice_streams.len() {
			let user = self.voice_streams[slot]
				.streamer
				.filter(|id| state.voice.active.as_ref().is_some_and(|c| c.watches(*id)));
			let view = &mut self.stream_views[slot];
			if view.user != user {
				*view = StreamView {
					user,
					..Default::default()
				};
				self.stream_gain[slot] = None;
			}
			view.was_visible = view.visible;
			view.visible = false;
			view.primary = false;
			let Some(user) = user else {
				continue;
			};
			let mode = view.window;
			if mode == Window::Inline {
				continue;
			}
			let floating = mode == Window::Floating;
			let builder = egui::ViewportBuilder::default()
				.with_title(translate(if floating {
					"watch-floating"
				} else {
					"watch-detached"
				}))
				.with_min_inner_size([240., 135.])
				.with_inner_size(if floating { [384., 216.] } else { [960., 540.] });
			let builder = if floating {
				builder.with_always_on_top()
			} else {
				builder
			};
			let id = egui::ViewportId::from_hash_of(("watch", user, floating));
			ctx.show_viewport_immediate(id, builder, |ui, _| {
				if ui.input(|i| i.viewport().close_requested()) {
					self.stream_views[slot].window = Window::Inline;
					return;
				}
				let rect = ui.available_rect_before_wrap();
				ui.painter().rect_filled(rect, 0, Color32::BLACK);
				if let Some(texture) = self.voice_streams[slot].texture {
					self.stream_picture(ui, rect, user, texture, !floating);
				} else {
					ui.put(rect, egui::Spinner::new());
				}
				self.stream_menu_button(ui, rect, user);
			});
		}
	}

	pub(super) fn stream_picture(
		&mut self,
		ui: &mut Ui,
		rect: Rect,
		user: Id,
		texture: egui::load::SizedTexture,
		overlay: bool,
	) -> Rect {
		let Some(slot) = self.stream_slot(user) else {
			return rect;
		};
		let view = &mut self.stream_views[slot];

		let detached = ui.ctx().viewport_id() != egui::ViewportId::ROOT;
		if !ui.input(|i| i.viewport().minimized.unwrap_or(false)) {
			// A fully hidden stream has no video-driven wakeups. Publish the
			// visibility transition to the desktop even if the user stops interacting.
			if !view.was_visible && !view.visible {
				ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
			}
			view.visible = true;

			view.primary |=
				overlay || (!detached && self.voice_focus == Some(StageFocus::Stream(user)));
		}
		let frame = if detached {
			&mut view.detached
		} else {
			&mut view.inline
		};
		let content = frame.paint(ui, rect, user, texture);
		if view.stats {
			ui.ctx().request_repaint_after_for(
				std::time::Duration::from_secs(1),
				egui::ViewportId::ROOT,
			);
			let (fps, bps, drops) = self.stream_metrics[slot];
			let mut stats = format!("{} × {}", texture.size.x, texture.size.y);
			if fps != 0 || bps != 0 || drops != 0 {
				stats.push_str(&format!(
					" · {fps} fps · {} kb/s · {} {drops}",
					bps / 1000,
					translate("watch-dropped")
				));
			}
			// Keep the stats inside the safe drawing area and below the stream menu,
			// while anchoring and wrapping them from the fitted video area.
			let safe_content = content.intersect(ui.ctx().content_rect());
			let painter = ui
				.painter()
				.with_clip_rect(rect.intersect(ui.ctx().content_rect()));
			let galley = painter.layout(
				stats,
				egui::FontId::monospace(12.),
				Color32::WHITE,
				(safe_content.width() - 24.).max(1.),
			);
			let pos = safe_content.left_top() + egui::vec2(12., 48.);
			painter.rect_filled(
				Rect::from_min_size(pos, galley.size()).expand(4.),
				4,
				Color32::from_black_alpha(190),
			);
			painter.galley(pos, galley, Color32::WHITE);
		}
		content
	}

	pub(super) fn stream_menu_button(&mut self, ui: &mut Ui, rect: Rect, user: Id) {
		if rect.width() < 100. || rect.height() < 68. {
			return;
		}
		let button = ui.put(
			Rect::from_min_size(rect.left_top() + Vec2::splat(8.), Vec2::splat(30.)),
			egui::Button::new(egui::RichText::new("•••").color(Color32::WHITE))
				.fill(Color32::from_black_alpha(180)),
		);
		let label = translate("watch-controls");
		button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
		let button = button.on_hover_text(label);
		crate::menu::dropdown_keep(&button, |ui| self.stream_menu(ui, user));
	}

	pub(super) fn stream_menu(&mut self, ui: &mut Ui, user: Id) {
		if let Some(slot) = self.stream_slot(user) {
			crate::menu::flush(ui);
			ui.label(translate("voice-watched-streams-audio"));
			self.stream_audio_controls(ui);
			ui.separator();
			self.stream_options(ui, user, slot);
			crate::menu::separator(ui);
		}
		if crate::menu::Item::key("voice-stop-watching")
			.icon(crate::icons::Icon::Close)
			.pick(ui)
		{
			self.watch_request = Some(super::WatchRequest::Stop(user));
		}
	}

	fn stream_options(&mut self, ui: &mut Ui, user: Id, slot: usize) {
		let view = &mut self.stream_views[slot];
		let (_, gain) = self.stream_gain[slot].get_or_insert((user, 100));
		ui.label(translate("voice-stream-tile-stream-audio"));
		crate::design::slider(ui, gain, 0..=100, "%");
		ui.separator();
		ui.label(translate("watch-rate"));
		ui.horizontal_wrapped(|ui| {
			ui.selectable_value(&mut view.fps, None, translate("gpu-automatic"));
			for fps in [15, 30, 60] {
				ui.selectable_value(&mut view.fps, Some(fps), fps.to_string());
			}
		});
		ui.checkbox(&mut view.stats, translate("watch-stats"));
		if ui.button(translate("watch-fit")).clicked() {
			view.inline = Framing::default();
			view.detached = Framing::default();
		}
		ui.separator();
		for (mode, key) in [
			(Window::Detached, "watch-detached"),
			(Window::Floating, "watch-floating"),
		] {
			if ui
				.selectable_label(view.window == mode, translate(key))
				.clicked()
			{
				view.window = if view.window == mode {
					Window::Inline
				} else {
					mode
				};
				ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
				ui.close();
			}
		}
		if ui.ctx().viewport_id() == egui::ViewportId::ROOT && self.voice_fullscreen.is_none() {
			for (native, key) in [(false, "watch-theater"), (true, "watch-fullscreen")] {
				let button = ui.button(translate(key));
				if button.clicked() {
					let prior = ui.input(|i| i.viewport().fullscreen.unwrap_or(false));
					self.voice_fullscreen =
						Some((StageFocus::Stream(user), ui.ctx().clone(), prior, button.id));
					if native {
						self.voice_fullscreen_request = Some(true);
					}
					ui.close();
				}
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn automatic_priority_yields_to_pins_but_hidden_and_replaced_views_do_not_inherit_them() {
		let mut ui = MessagingUi::default();
		let mut state = test_support::voice_demo_state();
		let ctx = egui::Context::default();
		for (slot, watch) in state
			.voice
			.active
			.as_mut()
			.unwrap()
			.watching
			.iter_mut()
			.enumerate()
		{
			let user = Some(Id(10 + slot as u64));
			*watch = user;
			ui.voice_streams[slot].streamer = user;
			ui.voice_streams[slot].texture = Some(egui::load::SizedTexture::new(
				egui::TextureId::Managed(slot as u64),
				[640., 360.],
			));
		}
		ui.show_stream_windows(&ctx, &state);
		for view in &mut ui.stream_views {
			view.visible = true;
		}
		let grid = ui.stream_fps_limit(Id(10));
		assert_eq!(grid, ui.stream_fps_limit(Id(13)));
		ui.stream_views[0].primary = true;
		assert_eq!(ui.stream_fps_limit(Id(10)), None);
		assert!(ui.stream_fps_limit(Id(13)).unwrap() < grid.unwrap());
		ui.stream_views[3].fps = Some(60);
		assert_eq!(ui.stream_fps_limit(Id(13)), Some(60));
		ui.stream_views[3].window = Window::Floating;
		assert!(ui.has_stream_window());
		ui.stream_views[3].visible = false;
		assert!(!ui.has_stream_window());
		assert_eq!(ui.stream_fps_limit(Id(13)), Some(0));
		state.voice.active.as_mut().unwrap().watching[3] = Some(Id(20));
		ui.voice_streams[3].streamer = Some(Id(20));
		ui.stream_gain[3] = Some((Id(13), 0));
		ui.show_stream_windows(&ctx, &state);
		assert_eq!(ui.stream_gain[3], None);
		ui.stream_views[3].visible = true;
		assert_eq!(ui.stream_fps_limit(Id(20)), None);
	}
}
