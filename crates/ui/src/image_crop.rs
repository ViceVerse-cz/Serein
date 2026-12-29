//! Square framing of a chosen picture. The geometry works in source pixels and stage
//! fractions, so it needs neither a window nor the decoded image.
use egui::{Pos2, Rect, Vec2, vec2};

/// Zoom range of the framing: 1 shows the largest square that fits the picture.
const MAX_ZOOM: f32 = 2.0;

/// A chosen picture waiting to be framed. The encoded bytes are bounded by the picker.
pub struct CropSource {
	pub bytes: std::sync::Arc<[u8]>,
	/// Full size in pixels; `preview` may be smaller.
	pub size: [u32; 2],
	pub preview: egui::ColorImage,
}

/// A square region of a picture, in its own pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crop {
	pub x: u32,
	pub y: u32,
	pub edge: u32,
}

impl Crop {
	/// The largest centred square, which is what an untouched picture is cropped to.
	pub fn centered([width, height]: [u32; 2]) -> Self {
		let edge = width.min(height);
		Self {
			x: (width - edge) / 2,
			y: (height - edge) / 2,
			edge,
		}
	}

	/// Whether the region is not empty and lies inside a picture of this size.
	pub fn fits(self, [width, height]: [u32; 2]) -> bool {
		self.edge > 0
			&& self.edge <= width.min(height)
			&& self.x <= width - self.edge
			&& self.y <= height - self.edge
	}
}

/// The part of a picture shown in a square stage. It always covers the stage completely.
#[derive(Clone, Debug, PartialEq)]
pub struct Framing {
	size: [u32; 2],
	zoom: f32,
	/// Source pixel under the middle of the stage.
	center: Pos2,
}

impl Framing {
	pub fn new(size: [u32; 2]) -> Self {
		let size = size.map(|side| side.max(1));
		Self {
			size,
			zoom: 1.0,
			center: (extent(size) * 0.5).to_pos2(),
		}
	}

	pub fn zoom(&self) -> f32 {
		self.zoom
	}

	/// Whether applying this gives the same crop as not framing the picture at all.
	pub fn is_default(&self) -> bool {
		*self == Self::new(self.size)
	}

	pub fn reset(&mut self) {
		*self = Self::new(self.size);
	}

	/// Source pixels across the stage.
	fn side(&self) -> f32 {
		self.size[0].min(self.size[1]) as f32 / self.zoom
	}

	/// Changes the zoom while the source pixel under `anchor` stays put. `anchor` is measured
	/// from the middle of the stage, as a fraction of its edge.
	pub fn zoom_to(&mut self, zoom: f32, anchor: Vec2) {
		if !zoom.is_finite() {
			return;
		}
		let before = self.side();
		self.zoom = zoom.clamp(1.0, MAX_ZOOM);
		self.move_to(self.center + anchor * (before - self.side()));
	}

	/// Moves the picture by a fraction of the stage edge, stopping at the picture's own edges.
	pub fn pan(&mut self, delta: Vec2) {
		self.move_to(self.center - delta * self.side());
	}

	fn move_to(&mut self, center: Pos2) {
		let margin = Vec2::splat(self.side() * 0.5);
		self.center = center.clamp(margin.to_pos2(), (extent(self.size) - margin).to_pos2());
	}

	/// The visible square as texture coordinates.
	pub fn uv(&self) -> Rect {
		let visible = Rect::from_center_size(self.center, Vec2::splat(self.side()));
		let size = extent(self.size);
		Rect::from_min_max(
			(visible.min.to_vec2() / size).to_pos2(),
			(visible.max.to_vec2() / size).to_pos2(),
		)
	}

	/// The visible square in whole source pixels.
	pub fn crop(&self) -> Crop {
		let edge = (self.side().round() as u32).clamp(1, self.size[0].min(self.size[1]));
		// Rounds down, like the integer division in `Crop::centered`.
		let start = |center: f32, side: u32| {
			((center - edge as f32 * 0.5).floor().max(0.0) as u32).min(side - edge)
		};
		Crop {
			x: start(self.center.x, self.size[0]),
			y: start(self.center.y, self.size[1]),
			edge,
		}
	}
}

fn extent([width, height]: [u32; 2]) -> Vec2 {
	vec2(width as f32, height as f32)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn untouched_framing_is_the_centred_crop() {
		for (size, expected) in [
			([512, 320], (96, 0, 320)),
			([320, 512], (0, 96, 320)),
			// An odd remainder rounds down on either axis.
			([5, 4], (0, 0, 4)),
			([4, 7], (0, 1, 4)),
			([4096, 1], (2047, 0, 1)),
			([1, 1], (0, 0, 1)),
		] {
			let (x, y, edge) = expected;
			let expected = Crop { x, y, edge };
			assert_eq!(Crop::centered(size), expected);
			let mut framing = Framing::new(size);
			assert_eq!(framing.crop(), expected, "{size:?}");
			framing.zoom_to(1.7, vec2(0.5, -0.5));
			framing.pan(vec2(0.3, 0.3));
			framing.reset();
			assert_eq!(framing.crop(), expected, "{size:?} after reset");
		}
	}

	#[test]
	fn crop_stays_inside_the_picture() {
		for size in [[4096, 4095], [640, 7], [3, 3], [1, 4096], [1, 1]] {
			for zoom in [0.0, 1.0, 1.37, 2.0, f32::INFINITY, f32::NAN, 9.0] {
				for direction in [vec2(9e9, -9e9), vec2(-9e9, 9e9), vec2(0.13, 0.41)] {
					let mut framing = Framing::new(size);
					framing.pan(direction);
					framing.zoom_to(zoom, vec2(0.5, 0.5));
					framing.pan(direction);
					assert!((1.0..=MAX_ZOOM).contains(&framing.zoom()));
					assert!(framing.crop().fits(size), "{size:?} {zoom} {framing:?}");
					let uv = framing.uv();
					assert!(uv.min.x > -1e-3 && uv.min.y > -1e-3, "{uv:?}");
					assert!(uv.max.x < 1.001 && uv.max.y < 1.001, "{uv:?}");
					// Zooming back out must pull the square off the edge it was pushed against.
					framing.zoom_to(1.0, Vec2::ZERO);
					assert!(framing.crop().fits(size), "{size:?} {framing:?}");
				}
			}
		}
		// Dragging the picture right and down shows its top left corner.
		let mut framing = Framing::new([400, 200]);
		framing.zoom_to(2.0, Vec2::ZERO);
		framing.pan(vec2(5.0, 5.0));
		assert_eq!(
			framing.crop(),
			Crop {
				x: 0,
				y: 0,
				edge: 100
			}
		);
	}

	#[test]
	fn zoom_keeps_the_pixel_under_the_pointer() {
		let mut framing = Framing::new([1000, 1000]);
		let anchor = vec2(0.25, -0.1);
		let under = |framing: &Framing| {
			let uv = framing.uv();
			uv.center() + anchor * uv.size()
		};
		let before = under(&framing);
		framing.zoom_to(1.6, anchor);
		assert!((under(&framing) - before).length() < 1e-4);
		framing.zoom_to(1.2, anchor);
		assert!((under(&framing) - before).length() < 1e-4);
	}

	#[test]
	fn a_crop_outside_the_picture_is_rejected() {
		let crop = |x, y, edge| Crop { x, y, edge };
		assert!(crop(2, 0, 4).fits([6, 4]));
		assert!(!crop(3, 0, 4).fits([6, 4]));
		assert!(!crop(0, 1, 4).fits([6, 4]));
		assert!(!crop(0, 0, 5).fits([6, 4]));
		assert!(!crop(0, 0, 0).fits([6, 4]));
		assert!(!crop(u32::MAX, 0, 2).fits([6, 4]));
	}
}
