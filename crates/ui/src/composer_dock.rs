//! Messages that pass behind the composer. The composer is laid out first, so its shapes are lifted
//! over the timeline, whose own shapes may then paint a little below their viewport. Only painting
//! changes: the overlap keeps taking clicks for the composer.
use crate::design;
use egui::{Color32, Mesh, Pos2, Rect, Shape, layers::ShapeIdx, pos2, vec2};

/// Space around the composer, the same as around the account card.
pub(crate) const MARGIN: egui::Margin = egui::Margin {
	left: 8,
	right: 8,
	top: 0,
	bottom: 8,
};
/// Messages are gone by the middle of a one-line composer.
const OVERLAP: f32 = 24.0;
const RADIUS: f32 = 8.0;

pub(crate) struct Dock {
	composer: std::ops::Range<usize>,
	panel: Rect,
}

fn next(ui: &egui::Ui) -> usize {
	ui.ctx()
		.graphics_mut(|graphics| graphics.entry(ui.layer_id()).next_idx().0)
}

impl Dock {
	/// Lays out the composer's panel; the caller then draws its timeline above it.
	pub fn show(ui: &mut egui::Ui, panel: impl FnOnce(&mut egui::Ui) -> Rect) -> Self {
		let start = next(ui);
		let panel = panel(ui);
		Self {
			composer: start..next(ui),
			panel,
		}
	}

	/// Call after the timeline.
	pub fn finish(self, ui: &egui::Ui) {
		// Where the desktop or an image shows through, nothing can cover the messages without
		// tinting it as well, so there they end at the composer's edge.
		let Some(backdrop) = design::ConversationBackdrop::of(ui) else {
			return;
		};
		let top = self.panel.top();
		let bottom = top + OVERLAP.min(self.panel.height());
		let end = next(ui);
		let composer = ui.ctx().graphics_mut(|graphics| {
			let list = graphics.entry(ui.layer_id());
			for index in self.composer.end..end {
				list.mutate_shape(ShapeIdx(index), |shape| {
					// A scroll area's clip reaches a few points past its own edge.
					if (shape.clip_rect.bottom() - top).abs() <= 4.0 {
						shape.clip_rect.max.y = bottom;
					}
				});
			}
			let mut composer = Vec::with_capacity(self.composer.len());
			for index in self.composer {
				list.mutate_shape(ShapeIdx(index), |shape| {
					composer.push(shape.clone());
					shape.shape = Shape::Noop;
				});
			}
			composer
		});
		let painter = ui.painter().with_clip_rect(self.panel);
		painter.add(fade(
			Rect::from_min_max(self.panel.min, pos2(self.panel.right(), bottom)),
			backdrop,
		));
		// Under a gradient theme the composer's own fill is a tint, so it gets the surface it
		// would otherwise have been painted on.
		painter.add(rounded(self.panel - MARGIN, backdrop, &painter));
		ui.ctx().graphics_mut(|graphics| {
			let list = graphics.entry(ui.layer_id());
			for shape in composer {
				let index = list.add(shape.clip_rect, Shape::Noop);
				list.mutate_shape(index, |slot| *slot = shape);
			}
		});
	}
}

/// The conversation surface over `rect`, from nothing at its top to solid at its bottom. Stacked
/// strips approximate a smooth ease, since a straight ramp reads as an edge where it starts.
pub(crate) fn fade(rect: Rect, backdrop: design::ConversationBackdrop) -> Shape {
	const STEPS: u32 = 12;
	let mut mesh = Mesh::default();
	for step in 0..=STEPS {
		let t = step as f32 / STEPS as f32;
		let y = rect.top() + rect.height() * t;
		for x in [rect.left(), rect.right()] {
			let point = pos2(x, y);
			let color = backdrop.at(point);
			mesh.colored_vertex(point, color.gamma_multiply(t * t * (3.0 - 2.0 * t)));
		}
		if step > 0 {
			let base = (step - 1) * 2;
			mesh.add_triangle(base, base + 1, base + 3);
			mesh.add_triangle(base, base + 3, base + 2);
		}
	}
	Shape::mesh(mesh)
}

fn rounded(rect: Rect, backdrop: design::ConversationBackdrop, painter: &egui::Painter) -> Shape {
	const STEPS: u32 = 8;
	let feather = 0.5 / painter.pixels_per_point();
	let mut mesh = Mesh::default();
	mesh.colored_vertex(rect.center(), backdrop.at(rect.center()));
	let mut point = |center: Pos2, toward: egui::Vec2| {
		let edge = center + toward * RADIUS;
		let inner = edge - toward * feather;
		mesh.colored_vertex(inner, backdrop.at(inner));
		mesh.colored_vertex(edge + toward * feather, Color32::TRANSPARENT);
	};
	let inset = rect.shrink(RADIUS);
	for (quarter, center) in [
		inset.right_bottom(),
		inset.left_bottom(),
		inset.left_top(),
		inset.right_top(),
	]
	.into_iter()
	.enumerate()
	{
		for step in 0..=STEPS {
			let angle = std::f32::consts::FRAC_PI_2 * (quarter as f32 + step as f32 / STEPS as f32);
			point(center, vec2(angle.cos(), angle.sin()));
		}
	}
	let points = 4 * (STEPS + 1);
	for index in 0..points {
		let (here, after) = (1 + 2 * index, 1 + 2 * ((index + 1) % points));
		mesh.add_triangle(0, here, after);
		mesh.add_triangle(here, here + 1, after + 1);
		mesh.add_triangle(here, after + 1, after);
	}
	Shape::mesh(mesh)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The timeline is laid out after the composer, so painting it below its viewport must neither
	/// cover the composer nor take its clicks.
	#[test]
	fn messages_paint_behind_the_composer_but_never_over_it() {
		let ctx = egui::Context::default();
		let (row, input) = (
			Color32::from_rgb(200, 10, 10),
			Color32::from_rgb(10, 200, 10),
		);
		let mut top = 0.0;
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))),
				..Default::default()
			},
			|ui| {
				let dock = Dock::show(ui, |ui| {
					egui::Panel::bottom("composer")
						.exact_size(56.0)
						.frame(egui::Frame::new().inner_margin(MARGIN))
						.show(ui, |ui| ui.painter().rect_filled(ui.max_rect(), 8, input))
						.response
						.rect
				});
				let view = ui.available_rect_before_wrap();
				top = view.bottom();
				ui.painter()
					.with_clip_rect(view)
					.rect_filled(view.expand(100.0), 0, row);
				dock.finish(ui);
			},
		);
		let painted = |color: Color32| {
			output
				.shapes
				.iter()
				.position(
					|clipped| matches!(&clipped.shape, Shape::Rect(rect) if rect.fill == color),
				)
				.unwrap()
		};
		assert!(painted(row) < painted(input));
		let reach = output.shapes[painted(row)].clip_rect.bottom();
		assert!(reach > top && reach < 300.0, "{reach} past {top}");
		output.drop_without_applying_deltas();
	}
}
