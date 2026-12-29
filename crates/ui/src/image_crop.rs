//! Square framing of a chosen picture: the geometry, and the dialog that edits it. The geometry
//! works in source pixels and stage fractions, so it needs neither a window nor the decoded image.
use crate::{design, dialog, i18n::translate};
use egui::{Color32, Pos2, Rect, Stroke, Vec2, vec2};
use model::Id;
use std::sync::Arc;

/// Zoom range of the framing: 1 shows the largest square that fits the picture.
const MAX_ZOOM: f32 = 2.0;

/// A chosen picture waiting to be framed. The encoded bytes are bounded by the picker.
pub struct CropSource {
	pub bytes: Arc<[u8]>,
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

/// The picker request, its picture and the part of it to encode.
pub type CropRequest = ((u64, Id, u64), Arc<[u8]>, Crop);

pub(crate) enum CropAction {
	Apply(CropRequest),
	Cancel,
}

/// Part of the stage edge that one arrow key press moves the picture.
const KEY_STEP: f32 = 0.02;

/// Height of the dialog's header and footer, which stay in view while the rest scrolls.
const CHROME: f32 = 200.0;

/// Modal that frames one chosen picture. It stays open, locked, while the result is encoded.
pub(crate) struct CropDialog {
	request: (u64, Id, u64),
	bytes: Arc<[u8]>,
	texture: egui::TextureHandle,
	framing: Framing,
	applying: bool,
}

impl CropDialog {
	pub fn new(ctx: &egui::Context, request: (u64, Id, u64), source: CropSource) -> Self {
		Self {
			request,
			bytes: source.bytes,
			texture: ctx.load_texture("avatar-crop", source.preview, egui::TextureOptions::LINEAR),
			framing: Framing::new(source.size),
			applying: false,
		}
	}

	pub fn show(&mut self, ctx: &egui::Context) -> Option<CropAction> {
		let (mut apply, mut cancel) = (false, false);
		let response = dialog::Dialog::new("avatar-crop", translate("avatar-crop-title"))
			.width(400.0)
			.show(ctx, |d| {
				// The hint and zoom row need the rest; a short window scrolls to them instead.
				let edge = (d.scroll_height(CHROME) - 140.0).clamp(140.0, 320.0);
				d.scroll(CHROME, |ui| {
					ui.add_enabled_ui(!self.applying, |ui| {
						self.stage(ui, edge.min(ui.available_width()));
						dialog::hint(ui, "avatar-crop-hint");
						ui.add_space(4.0);
						self.zoom_row(ui);
					});
				});
				d.footer(|ui| {
					ui.add_enabled_ui(!self.applying, |ui| {
						apply = dialog::action(ui, "screen-live-apply", dialog::Action::Primary)
							.clicked();
					});
					cancel =
						dialog::action(ui, "profile-edit-show-cancel", dialog::Action::Neutral)
							.clicked();
					if self.applying {
						ui.add(egui::Spinner::new().size(14.0));
					}
				});
			});
		if cancel || response.close {
			return Some(CropAction::Cancel);
		}
		apply.then(|| {
			self.applying = true;
			CropAction::Apply((self.request, self.bytes.clone(), self.framing.crop()))
		})
	}

	/// The picture under its circle mask. Dragging and the arrow keys move it, scrolling zooms.
	fn stage(&mut self, ui: &mut egui::Ui, edge: f32) {
		let (rect, response) = ui
			.vertical_centered(|ui| {
				ui.allocate_exact_size(Vec2::splat(edge), egui::Sense::click_and_drag())
			})
			.inner;
		let response = response.on_hover_cursor(egui::CursorIcon::Grab);
		response.widget_info(|| {
			egui::WidgetInfo::labeled(
				egui::Role::Image,
				ui.is_enabled(),
				translate("avatar-crop-hint"),
			)
		});
		keep_arrow_keys(ui, response.id);
		if ui.is_enabled() {
			if response.clicked() || response.drag_started() {
				response.request_focus();
			}
			if response.dragged_by(egui::PointerButton::Primary) {
				self.framing.pan(response.drag_delta() / edge);
				ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
			}
			if response.has_focus() {
				let steps = ui.input(|i| {
					let presses = |key| i.num_presses(key) as f32;
					vec2(
						presses(egui::Key::ArrowRight) - presses(egui::Key::ArrowLeft),
						presses(egui::Key::ArrowDown) - presses(egui::Key::ArrowUp),
					)
				});
				if steps != Vec2::ZERO {
					self.framing.pan(steps * KEY_STEP);
				}
			}
			if let Some(pointer) = response.hover_pos() {
				let factor = ui.input_mut(|i| {
					let factor = (i.smooth_scroll_delta.y * 0.005).exp() * i.zoom_delta();
					// Taken here, so the dialog around the picture does not scroll as well.
					i.smooth_scroll_delta = Vec2::ZERO;
					factor
				});
				if factor != 1.0 {
					self.framing.zoom_to(
						self.framing.zoom() * factor,
						(pointer - rect.center()) / edge,
					);
				}
			}
		}
		let colors = design::palette(ui);
		let painter = ui.painter_at(rect);
		painter.rect_filled(rect, 0, colors.base);
		painter.image(self.texture.id(), rect, self.framing.uv(), Color32::WHITE);
		// A ring from the circle out to the corners dims what the avatar's circle hides. egui draws
		// a circle's stroke outside its radius.
		let radius = edge * 0.5;
		let ring = radius * (std::f32::consts::SQRT_2 - 1.0) + 1.0;
		painter.circle_stroke(
			rect.center(),
			radius,
			Stroke::new(ring, Color32::from_black_alpha(150)),
		);
		painter.circle_stroke(
			rect.center(),
			radius - 2.0,
			Stroke::new(2.0, Color32::WHITE),
		);
		if response.has_focus() {
			ui.painter().rect_stroke(
				rect,
				0,
				Stroke::new(2.0, colors.accent),
				egui::StrokeKind::Inside,
			);
		}
	}

	fn zoom_row(&mut self, ui: &mut egui::Ui) {
		let label = translate("reading-zoom-row-zoom");
		ui.horizontal(|ui| {
			ui.label(design::medium(ui, &label, 14.0).color(design::palette(ui).text));
			ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
				ui.add_enabled_ui(!self.framing.is_default(), |ui| {
					if design::text_action(ui, "design-save-bar-reset").clicked() {
						self.framing.reset();
					}
				});
			});
		});
		let mut percent = (self.framing.zoom() * 100.0).round() as u16;
		let slider = design::slider(ui, &mut percent, 100..=(MAX_ZOOM * 100.0) as u16, "%");
		if slider.changed() {
			self.framing.zoom_to(f32::from(percent) / 100.0, Vec2::ZERO);
		}
		keep_arrow_keys(ui, slider.id);
		if slider.gained_focus() {
			slider.scroll_to_me(None);
		}
		// The shared slider names itself after its value, which it also reports as a number.
		ui.ctx()
			.accesskit_node_builder(slider.id, |node| node.set_label(label));
	}
}

/// Lets a focused widget use the arrow keys instead of moving focus with them.
fn keep_arrow_keys(ui: &egui::Ui, id: egui::Id) {
	let pressed = ui.input(|i| {
		[
			egui::Key::ArrowUp,
			egui::Key::ArrowDown,
			egui::Key::ArrowLeft,
			egui::Key::ArrowRight,
		]
		.into_iter()
		.any(|key| i.key_pressed(key))
	});
	ui.memory_mut(|memory| {
		// The filter below works from the frame after focus arrives, so stop an earlier move here.
		if pressed && memory.has_focus(id) {
			memory.move_focus(egui::FocusDirection::None);
		}
		memory.set_focus_lock_filter(
			id,
			egui::EventFilter {
				horizontal_arrows: true,
				vertical_arrows: true,
				..Default::default()
			},
		);
	});
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::MessagingUi;
	use client_core::{Command, State};
	use egui::{Event, Key, Modifiers};

	/// One pass of the profile editor. Also returns whether Escape was left for Settings.
	fn frame(
		ctx: &egui::Context,
		view: &mut MessagingUi,
		state: &mut State,
		screen: Vec2,
		events: Vec<Event>,
	) -> (Vec<Command>, Vec<(String, Rect)>, bool) {
		fn texts(shape: &egui::Shape, labels: &mut Vec<(String, Rect)>) {
			match shape {
				egui::Shape::Text(text) => labels.push((
					text.galley.job.text.clone(),
					text.galley.rect.translate(text.pos.to_vec2()),
				)),
				// Only the circle mask is this large.
				egui::Shape::Circle(circle) if circle.radius > 60.0 => {
					labels.push(("picture".into(), circle.visual_bounding_rect()));
				}
				egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, labels)),
				_ => {}
			}
		}
		let mut commands = vec![];
		let mut escape_left = false;
		let mut output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen)),
				events,
				..Default::default()
			},
			|ui| {
				view.settings
					.editor
					.show(ui, state, &mut view.avatars, &mut commands);
				escape_left |= ui.input(|i| i.key_pressed(Key::Escape));
			},
		);
		output.textures_delta.clear();
		let mut labels = vec![];
		for shape in &output.shapes {
			texts(&shape.shape, &mut labels);
		}
		(commands, labels, escape_left)
	}

	fn locate(
		ctx: &egui::Context,
		view: &mut MessagingUi,
		state: &mut State,
		screen: Vec2,
		label: &str,
	) -> Pos2 {
		// The first pass lets a dialog that just opened or closed settle.
		frame(ctx, view, state, screen, vec![]);
		let (_, labels, _) = frame(ctx, view, state, screen, vec![]);
		labels
			.iter()
			.find(|(text, _)| text == label)
			.unwrap_or_else(|| panic!("no {label} in {labels:?}"))
			.1
			.center()
	}

	fn click(
		ctx: &egui::Context,
		view: &mut MessagingUi,
		state: &mut State,
		screen: Vec2,
		label: &str,
	) -> Vec<Command> {
		let pos = locate(ctx, view, state, screen, label);
		let mut commands = vec![];
		for pressed in [true, false] {
			let button = Event::PointerButton {
				pos,
				button: egui::PointerButton::Primary,
				pressed,
				modifiers: Modifiers::NONE,
			};
			let events = vec![Event::PointerMoved(pos), button];
			commands.extend(frame(ctx, view, state, screen, events).0);
		}
		commands
	}

	fn press(key: Key) -> Event {
		Event::Key {
			key,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: Modifiers::NONE,
		}
	}

	#[test]
	fn only_the_applied_framing_changes_the_draft() {
		let ctx = egui::Context::default();
		let screen = vec2(720.0, 1100.0);
		let mut view = MessagingUi::default();
		let mut state = test_support::demo_state();
		let load = frame(&ctx, &mut view, &mut state, screen, vec![]).0.pop();
		let Some(Command::EditProfile { user, request, .. }) = load else {
			panic!("profile load expected");
		};
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::ProfileEdited {
				user,
				request,
				result: Ok(Box::new(crate::profiles::synthetic(
					state.user.as_ref().unwrap(),
					None,
				))),
			},
		});
		let source = || CropSource {
			bytes: Arc::from([1, 2, 3]),
			size: [400, 200],
			preview: egui::ColorImage::filled([4, 2], Color32::RED),
		};
		let encoded = |data: &str| {
			let uri = format!("data:image/png;base64,{data}");
			let preview = egui::ColorImage::filled([2, 2], Color32::RED);
			Ok(Some((uri, preview)))
		};

		click(&ctx, &mut view, &mut state, screen, "Change");
		let first = view.take_profile_picture_request().unwrap();
		view.frame_profile_picture(&ctx, first, Ok(Some(source())));
		// A click on the picture is enough for the arrow keys to move it, even at once: Down has
		// nowhere to move this one, and must not hand the next key to the zoom slider below.
		click(&ctx, &mut view, &mut state, screen, "picture");
		for key in [Key::ArrowDown, Key::ArrowRight] {
			frame(&ctx, &mut view, &mut state, screen, vec![press(key)]);
		}
		// The smallest window at 150% zoom. The wheel zooms the picture without scrolling the
		// dialog, and Apply can still be clicked.
		let short = vec2(400.0, 347.0);
		let picture = locate(&ctx, &mut view, &mut state, short, "picture");
		let events = vec![Event::PointerMoved(picture)];
		frame(&ctx, &mut view, &mut state, short, events);
		for points in [120.0, -20.0] {
			let wheel = Event::MouseWheel {
				unit: egui::MouseWheelUnit::Point,
				delta: vec2(0.0, points),
				phase: egui::TouchPhase::Move,
				source: egui::MouseWheelSource::Unknown,
				modifiers: Modifiers::NONE,
			};
			frame(&ctx, &mut view, &mut state, short, vec![wheel]);
			frame(&ctx, &mut view, &mut state, short, vec![]);
		}
		assert_eq!(
			locate(&ctx, &mut view, &mut state, short, "picture"),
			picture
		);
		click(&ctx, &mut view, &mut state, short, "Apply");
		let (request, bytes, crop) = view.take_profile_crop_request().unwrap();
		assert_eq!((request, &*bytes), (first, [1, 2, 3].as_slice()));
		assert!(crop.edge < 200, "not zoomed: {crop:?}");
		assert!(crop.x + crop.edge / 2 < 199, "not moved: {crop:?}");
		view.accept_profile_picture(&ctx, first, encoded("AAAA"));

		// Escape closes the dialog alone, and nothing that arrives later replaces the draft.
		click(&ctx, &mut view, &mut state, screen, "Change");
		let second = view.take_profile_picture_request().unwrap();
		view.frame_profile_picture(&ctx, second, Ok(Some(source())));
		click(&ctx, &mut view, &mut state, screen, "Apply");
		let escape = press(Key::Escape);
		let (_, _, escape_left) = frame(&ctx, &mut view, &mut state, screen, vec![escape]);
		assert!(!escape_left, "Settings would close too");
		assert!(view.take_profile_crop_request().is_none());
		view.accept_profile_picture(&ctx, second, encoded("BBBB"));
		view.frame_profile_picture(&ctx, second, Ok(Some(source())));

		// The first picture is waiting to be saved, but not while another one is framed.
		click(&ctx, &mut view, &mut state, screen, "Change");
		let third = view.take_profile_picture_request().unwrap();
		view.frame_profile_picture(&ctx, third, Ok(Some(source())));
		assert!(click(&ctx, &mut view, &mut state, screen, "Save changes").is_empty());
		view.accept_profile_picture(&ctx, third, Ok(None));
		let saved = click(&ctx, &mut view, &mut state, screen, "Save changes").pop();
		let Some(Command::EditProfile {
			changes: Some(changes),
			..
		}) = saved
		else {
			panic!("save expected");
		};
		assert_eq!(
			changes.avatar,
			Some(Some("data:image/png;base64,AAAA".into()))
		);
	}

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
