//! Quick open and close motion for everything that floats: menus, submenus, dropdowns, dialogs
//! and popouts grow out of where they were opened and fade away when they close. It only moves
//! painted shapes at the end of a pass, so layout, hit testing and keyboard focus never wait.
use egui::{
	Context, LayerId, Order, Pos2, Rect, Shape, Vec2,
	emath::{TSTransform, easing::cubic_out},
	layers::{PaintList, ShapeIdx},
};
use std::collections::HashMap;

/// Closing copies are skipped for layers with more shapes than this.
const MAX_CLOSING: usize = 4_096;

/// egui's own `animation_time`; [`set_reduced`] swaps it for zero, which turns off every
/// animation built on it.
const ANIMATION_TIME: f32 = 1.0 / 12.0;

/// Call each pass: resetting egui's memory restores the default style.
pub(super) fn set_reduced(ctx: &Context, reduced: bool) {
	let time = if reduced { 0.0 } else { ANIMATION_TIME };
	if ctx.global_style().animation_time != time {
		ctx.all_styles_mut(|style| style.animation_time = time);
	}
}

pub(super) fn reduced(ctx: &Context) -> bool {
	ctx.global_style().animation_time <= 0.0
}

/// `seconds` for a fixed-length animation, or none while motion is reduced.
pub(super) fn time(ctx: &Context, seconds: f32) -> f32 {
	if reduced(ctx) { 0.0 } else { seconds }
}

/// How long opening takes: `animation_time` stretched to a readable but quick length.
fn open_time(ctx: &Context) -> f64 {
	f64::from(ctx.global_style().animation_time) * 1.3
}
fn close_time(ctx: &Context) -> f64 {
	f64::from(ctx.global_style().animation_time) * 0.9
}

pub(super) fn install(ctx: &Context) {
	ctx.add_plugin(Motion::default());
}

struct Shown {
	since: f64,
	/// The point the layer grows from.
	origin: Pos2,
	size: f32,
	/// What it painted last, for the closing fade.
	painted: PaintList,
}

struct Closing {
	layer: LayerId,
	since: f64,
	shown: Shown,
}

#[derive(Default)]
struct Motion {
	shown: HashMap<LayerId, Shown>,
	closing: Vec<Closing>,
}

/// A few points of travel at the far edge, whatever the layer's size.
fn scaled(shown: &Shown, amount: f32) -> TSTransform {
	let scale = 1.0 - (24.0 / shown.size.max(1.0)).min(0.07) * amount;
	TSTransform::from_translation(shown.origin.to_vec2())
		* TSTransform::from_scaling(scale)
		* TSTransform::from_translation(-shown.origin.to_vec2())
}

/// A dialog's dimmed backdrop: it fades but keeps covering the window.
fn is_backdrop(shape: &Shape, window: Rect) -> bool {
	matches!(shape, Shape::Rect(rect) if rect.rect.contains_rect(window))
}

fn transform(list: &mut PaintList, start: usize, motion: TSTransform, window: Rect) {
	for index in start..list.next_idx().0 {
		list.mutate_shape(ShapeIdx(index), |clipped| {
			if !is_backdrop(&clipped.shape, window) {
				clipped.clip_rect = motion.mul_rect(clipped.clip_rect);
				clipped.transform_after_tessellation =
					motion * clipped.transform_after_tessellation;
			}
		});
	}
}

impl egui::Plugin for Motion {
	fn debug_name(&self) -> &'static str {
		"Open and close motion"
	}
	fn on_end_pass(&mut self, ui: &mut egui::Ui) {
		let ctx = ui.ctx();
		// A discarded pass is never seen, and other windows have no menus of their own.
		if ctx.will_discard() || ctx.viewport_id() != egui::ViewportId::ROOT {
			return;
		}
		let (now, pointer) = ctx.input(|input| (input.time, input.pointer.latest_pos()));
		let (open_time, close_time) = (open_time(ctx), close_time(ctx));
		if open_time <= 0.0 {
			self.shown.clear();
			self.closing.clear();
			return;
		}
		let window = ctx.content_rect();
		let layers = ctx.memory(|memory| memory.areas().visible_layer_ids());
		let mut before = std::mem::take(&mut self.shown);
		let mut moving = false;
		for layer in layers {
			if layer.order != Order::Foreground {
				continue;
			}
			// A layer that only measured itself this pass painted placeholders.
			let Some(painted) = ctx.graphics(|graphics| {
				graphics
					.get(layer)
					.filter(|list| {
						list.all_entries()
							.any(|clipped| !matches!(clipped.shape, Shape::Noop))
					})
					.cloned()
			}) else {
				continue;
			};
			let shown = match before.remove(&layer) {
				Some(shown) => Shown { painted, ..shown },
				None => {
					self.closing.retain(|closing| closing.layer != layer);
					let rect = ctx.memory(|memory| memory.area_rect(layer.id));
					let rect = rect.unwrap_or(window);
					let dialog = painted
						.all_entries()
						.any(|clipped| is_backdrop(&clipped.shape, window));
					Shown {
						since: now,
						origin: match pointer {
							Some(pointer) if !dialog => rect.clamp(pointer),
							_ => rect.center(),
						},
						size: rect.width().max(rect.height()),
						painted,
					}
				}
			};
			let progress = ((now - shown.since) / open_time) as f32;
			if progress < 1.0 {
				moving = true;
				let motion = scaled(&shown, 1.0 - cubic_out(progress.max(0.0)));
				ctx.graphics_mut(|graphics| transform(graphics.entry(layer), 0, motion, window));
			}
			self.shown.insert(layer, shown);
		}
		self.closing
			.extend(before.into_iter().filter_map(|(layer, shown)| {
				let list = &shown.painted;
				// A callback draws live media that may be gone already.
				(list.next_idx().0 <= MAX_CLOSING
					&& !list
						.all_entries()
						.any(|clipped| matches!(clipped.shape, Shape::Callback(_))))
				.then_some(Closing {
					layer,
					since: now,
					shown,
				})
			}));
		self.closing
			.retain(|closing| now - closing.since < close_time);
		for closing in &self.closing {
			moving = true;
			let progress = ((now - closing.since) / close_time) as f32;
			let start = ctx.graphics_mut(|graphics| graphics.entry(closing.layer).next_idx().0);
			let mut painter = ctx.layer_painter(closing.layer);
			painter.set_opacity(1.0 - progress);
			for clipped in closing.shown.painted.all_entries() {
				painter
					.with_clip_rect(clipped.clip_rect)
					.add(clipped.shape.clone());
			}
			let motion = scaled(&closing.shown, 0.5 * progress);
			ctx.graphics_mut(|graphics| {
				transform(graphics.entry(closing.layer), start, motion, window);
			});
		}
		if moving {
			ctx.request_repaint();
		}
	}
}

/// Lets `content` glide in from `offset` while it fades in, whenever `id` was not on screen in
/// the previous pass, unless it is `settled` from the start. `under` covers the room it glides
/// through.
pub(super) fn glide<R>(
	ui: &mut egui::Ui,
	id: egui::Id,
	offset: Vec2,
	under: egui::Color32,
	settled: bool,
	content: impl FnOnce(&mut egui::Ui) -> egui::InnerResponse<R>,
) -> egui::InnerResponse<R> {
	let ctx = ui.ctx().clone();
	let (now, pass) = (ctx.input(|input| input.time), ctx.cumulative_pass_nr());
	let since = ctx.data_mut(|data| {
		let fresh = if settled { f64::NEG_INFINITY } else { now };
		let slot = data.get_temp_mut_or_insert_with(id, || (pass, fresh));
		if pass > slot.0 + 1 {
			slot.1 = fresh;
		}
		slot.0 = pass;
		slot.1
	});
	let duration = open_time(&ctx);
	if now - since >= duration {
		return content(ui);
	}
	let shown = cubic_out(((now - since) / duration).clamp(0.0, 1.0) as f32);
	let floor = ui.painter().add(Shape::Noop);
	let start = ctx.graphics_mut(|graphics| graphics.entry(ui.layer_id()).next_idx());
	let opacity = ui.opacity();
	ui.multiply_opacity(shown);
	let inner = content(ui);
	ui.set_opacity(opacity);
	if under.a() == 255 {
		ui.painter()
			.set(floor, Shape::rect_filled(inner.response.rect, 0, under));
	}
	ctx.graphics_mut(|graphics| {
		let list = graphics.entry(ui.layer_id());
		list.transform_after_rounding_range(
			start,
			list.next_idx(),
			TSTransform::from_translation(offset * (1.0 - shown)),
		);
	});
	ctx.request_repaint();
	inner
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Shapes painted by the menu's layer in a pass at `time`.
	fn pass(ctx: &Context, time: f64, open: bool) -> usize {
		let mut output = ctx.run_ui(
			egui::RawInput {
				time: Some(time),
				screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0))),
				..Default::default()
			},
			|ui| {
				if open {
					egui::Area::new(egui::Id::unique("menu"))
						.order(Order::Foreground)
						.show(ui.ctx(), |ui| ui.label("Row"));
				}
			},
		);
		output.textures_delta.clear();
		output
			.shapes
			.iter()
			.filter(|clipped| matches!(clipped.shape, Shape::Text(_)))
			.count()
	}

	#[test]
	fn a_closed_layer_fades_once_and_leaves_nothing_behind() {
		let ctx = Context::default();
		install(&ctx);
		for time in [0.0, 0.05, 1.0] {
			pass(&ctx, time, true);
		}
		assert_eq!(pass(&ctx, 1.02, true), 1);
		assert_eq!(pass(&ctx, 1.04, false), 1, "the closing copy");
		// Opening it again replaces the copy instead of painting both.
		assert_eq!(pass(&ctx, 1.06, true), 1);
		assert_eq!(pass(&ctx, 1.08, false), 1);
		assert_eq!(pass(&ctx, 2.0, false), 0);
		assert_eq!(pass(&ctx, 2.1, false), 0);
		// Reduced motion closes at once.
		set_reduced(&ctx, true);
		assert_eq!(pass(&ctx, 3.0, true), 1);
		assert_eq!(pass(&ctx, 3.01, true), 1);
		assert_eq!(pass(&ctx, 3.02, false), 0);
	}
}
