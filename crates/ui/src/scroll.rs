use crate::design;
use egui::{AsIdSalt, IdSalt, Pos2, Rect, ScrollArea, Shape, Stroke, pos2};

const TOUCHPAD_STATE_KEY: &str = "serein-touchpad-scroll-state";
const WHEEL_LATCH_KEY: &str = "serein-wheel-modifier-latch";

#[derive(Clone, Copy, Default)]
struct TouchpadState {
	last_active: Option<f64>,
	accumulator: egui::Vec2,
	/// Where the pointer was when the queued movement arrived. egui gives wheel movement to the
	/// hovered scroll area, so the queue belongs to whatever sits under this point.
	origin: Option<Pos2>,
	/// The frame that last took a smoothed step. A discarded pass reruns the frame.
	stepped_frame: Option<u64>,
	/// The frame whose step drew on movement queued by earlier frames, with that frame's own
	/// new movement. The step can empty the queue and still carry the old swipe.
	carried: Option<(u64, egui::Vec2)>,
	/// The queue holds mouse-wheel notches, smoothed here the way egui smooths them. egui's own
	/// queue may still hold an old swipe, or a notch from before a zoom, so its output stays
	/// suppressed.
	notch: bool,
	/// The scroll area that took the queue's movement, its outer rect and its geometric room.
	receiver: Option<Receiver>,
}

#[derive(Clone, Copy)]
struct Receiver {
	id: egui::Id,
	rect: Rect,
	can_scroll_back: egui::Vec2b,
	can_scroll_forward: egui::Vec2b,
	/// For each input axis, the scroll axis it moves in the receiving area.
	scroll_axis: [usize; 2],
}

/// Before a scroll area has taken any of the queue, how far the pointer may drift before the
/// queued movement stops belonging to the area under it.
const QUEUE_ORIGIN_SLOP: f32 = 4.0;

/// egui's wheel modifier latch. Between a gesture's `TouchPhase::Start` and `End`, a released
/// modifier still applies and a newly pressed one joins, so zoom and axis follow egui's choice.
#[derive(Clone, Copy, Default, PartialEq)]
struct WheelLatch {
	modifiers: egui::Modifiers,
	/// The open gesture's latest event time and source.
	touch: Option<(f64, egui::MouseWheelSource)>,
}

/// Apply once before rendering the app's scroll areas. Zoom gestures remain unchanged.
pub fn apply_preferences(ctx: &egui::Context, preferences: model::ReadingPreferences) {
	if !preferences.is_valid() {
		return;
	}
	let options = ctx.options(|options| options.input_options);
	let key = egui::Id::unique(TOUCHPAD_STATE_KEY);
	let (time, viewport, dt) = ctx.input(|i| (i.time, i.viewport_rect().size(), i.stable_dt));
	let page_height = viewport.y;
	let mut state: TouchpadState = ctx.data(|d| d.get_temp(key)).unwrap_or_default();
	// Every path reads the frame's wheel events once, so the latch sees each event exactly once.
	let latch_key = egui::Id::unique(WHEEL_LATCH_KEY);
	let before: WheelLatch = ctx.data(|d| d.get_temp(latch_key)).unwrap_or_default();
	let mut latch = before;
	let (incoming, paged, zoomed, zooming, cancelled) = ctx.input(|input| {
		let (incoming, paged, zoom) =
			instant_wheel_delta(&input.raw.events, options, viewport, time, &mut latch);
		let zooming = zoom == Some(true)
			|| (latch.touch.is_some() && latch.modifiers.matches_any(options.zoom_modifier));
		let cancelled = input.raw.events.iter().any(|event| {
			matches!(
				event,
				egui::Event::MouseWheel {
					phase: egui::TouchPhase::Cancel,
					..
				}
			)
		});
		(incoming, paged, zoom.is_some(), zooming, cancelled)
	});
	if latch != before {
		ctx.data_mut(|d| d.insert_temp(latch_key, latch));
	}

	let has_high_res_event = ctx.input(|input| {
		input.raw.events.iter().any(|event| match event {
			egui::Event::MouseWheel {
				unit,
				delta,
				source,
				// A gesture's start and end events carry no movement to classify.
				phase: egui::TouchPhase::Move,
				..
			} => match source {
				egui::MouseWheelSource::Trackpad | egui::MouseWheelSource::Momentum => true,
				// A mouse whose driver eases the wheel also sends points; egui leaves those alone.
				egui::MouseWheelSource::Wheel => false,
				// Windows reports a precision touchpad as an unknown source.
				egui::MouseWheelSource::Unknown => {
					*unit == egui::MouseWheelUnit::Point
						|| delta.x.fract().abs() > 0.0001
						|| delta.y.fract().abs() > 0.0001
				}
			},
			_ => false,
		})
	});

	let has_any_wheel = ctx.input(|input| {
		input
			.raw
			.events
			.iter()
			.any(|event| matches!(event, egui::Event::MouseWheel { .. }))
	});
	// A wheel the platform names is a new discrete action, not more of a touchpad gesture: it
	// ends the gesture and its queue, and keeps egui's smoothing. Right after a gesture egui
	// may still hold the swipe's movement and would add it to the notch, so the notch is
	// smoothed here instead.
	let (known_wheel, eased_wheel) = ctx.input(|input| {
		let mut wheel_units = input.raw.events.iter().filter_map(|event| match event {
			egui::Event::MouseWheel {
				source: egui::MouseWheelSource::Wheel,
				phase: egui::TouchPhase::Move,
				unit,
				..
			} => Some(*unit),
			_ => None,
		});
		match wheel_units.next() {
			Some(first) => (
				!has_high_res_event,
				first == egui::MouseWheelUnit::Point
					&& wheel_units.all(|unit| unit == egui::MouseWheelUnit::Point),
			),
			None => (false, false),
		}
	});
	if known_wheel {
		if state.last_active.is_some() {
			if !state.notch {
				state.accumulator = egui::Vec2::ZERO;
				state.notch = true;
			}
			state.last_active = Some(time);
		} else {
			state = TouchpadState::default();
			ctx.data_mut(|d| d.remove_temp::<TouchpadState>(key));
		}
	} else if has_high_res_event {
		if state.notch {
			state.accumulator = egui::Vec2::ZERO;
			state.notch = false;
		}
		state.last_active = Some(time);
	} else if let Some(last) = state.last_active
		&& time - last < 0.35
		&& has_any_wheel
	{
		state.last_active = Some(time);
	}

	let is_scrolling = ctx.input(|i| i.is_scrolling());
	// A zoom that starts while a swipe is still queued must not keep scrolling, and neither may
	// a cancelled gesture: egui drops its own pending wheel movement on `Cancel`.
	if zoomed || cancelled {
		state.accumulator = egui::Vec2::ZERO;
	}
	// egui already queued a mouse notch that came before the zoom in this batch and would keep
	// scrolling it. Its output stays suppressed; only movement after the zoom is smoothed here.
	if zoomed && preferences.smooth_scrolling && !has_high_res_event {
		state.notch = true;
		state.last_active = Some(time);
	}
	let touchpad_active = state.last_active.is_some_and(|last| time - last < 0.35)
		|| state.accumulator.length() > 0.5;
	// egui keeps smoothing the old gesture after the marker expires. A new wheel event can
	// already report `is_scrolling()`, so it starts its own action instead of draining.
	let queue_draining = !has_any_wheel
		&& state
			.last_active
			.is_some_and(|last| time - last >= 0.35 && is_scrolling);

	if state.last_active.is_some() && !touchpad_active && !queue_draining {
		state.last_active = None;
		state.accumulator = egui::Vec2::ZERO;
		ctx.data_mut(|d| d.remove_temp::<TouchpadState>(key));
	}

	if ctx.input(|i| i.pointer.any_pressed()) {
		state.accumulator = egui::Vec2::ZERO;
	}
	let hover = ctx.input(|i| i.pointer.hover_pos());
	// The scroll area that took the previous frame's movement owns the rest of the queue.
	let frame = ctx.cumulative_frame_nr();
	let taker = egui::scroll_area::WheelConsumer::load(ctx).filter(|c| c.frame + 1 == frame);
	if let Some(taker) = taker {
		if !state.notch
			&& state
				.receiver
				.is_some_and(|receiver| receiver.id != taker.id)
		{
			// Another scroll area, such as an embed inside the first one, took the movement.
			state.accumulator = egui::Vec2::ZERO;
		}
		state.receiver = Some(Receiver {
			id: taker.id,
			rect: taker.rect,
			can_scroll_back: taker.can_scroll_back,
			can_scroll_forward: taker.can_scroll_forward,
			scroll_axis: taker.scroll_axis,
		});
	}
	// Notches follow egui, whose smoothing goes to whatever is hovered: only a swipe queue
	// belongs to the place it started.
	let left = match state.receiver {
		Some(receiver) => !hover.is_some_and(|hover| receiver.rect.contains(hover)),
		None => !match (hover, state.origin) {
			(Some(hover), Some(origin)) => hover.distance(origin) <= QUEUE_ORIGIN_SLOP,
			(hover, origin) => hover == origin,
		},
	};
	if !state.notch && left {
		// The pointer moved to what may be another scroll area. Neither it nor a new swipe
		// there may receive the old swipe's remaining movement.
		state.accumulator = egui::Vec2::ZERO;
	}
	// Carried movement only belongs to the area that took the last step. Where that area has
	// no room left in the queued direction, its step would fall through to an enclosing area,
	// so drop just that scroll axis's carried movement. Apply the receiver's input-axis
	// mapping, such as a dock scrolling horizontally for a vertical swipe, and keep this
	// frame's own input eligible to chain.
	if !state.notch
		&& let Some(receiver) = state.receiver
	{
		let mut mapped = [0.0; 2];
		for axis in 0..2 {
			mapped[receiver.scroll_axis[axis]] += state.accumulator[axis];
		}
		let mut drop = [false; 2];
		for axis in 0..2 {
			let queued = mapped[axis];
			let room = if queued > 0.0 {
				receiver.can_scroll_back[axis]
			} else if queued < 0.0 {
				receiver.can_scroll_forward[axis]
			} else {
				true
			};
			drop[axis] = !room;
		}
		for axis in 0..2 {
			if drop[receiver.scroll_axis[axis]] {
				state.accumulator[axis] = 0.0;
			}
		}
	}
	if state.accumulator == egui::Vec2::ZERO {
		// A new swipe belongs to whichever area takes it.
		state.receiver = None;
	}
	if incoming != egui::Vec2::ZERO {
		state.origin = hover;
	}

	let speed = f32::from(preferences.scroll_speed_percent) / 100.0;
	let delta = if zooming {
		egui::Vec2::ZERO
	} else if touchpad_active {
		if incoming.y != 0.0
			&& state.accumulator.y != 0.0
			&& incoming.y.signum() != state.accumulator.y.signum()
		{
			state.accumulator.y = 0.0;
		}
		if incoming.x != 0.0
			&& state.accumulator.x != 0.0
			&& incoming.x.signum() != state.accumulator.x.signum()
		{
			state.accumulator.x = 0.0;
		}
		let queued = state.accumulator != egui::Vec2::ZERO;
		state.carried = queued.then_some((ctx.cumulative_frame_nr(), incoming));
		// A driver-eased wheel needs no smoothing; egui would apply it at once.
		let eased = if state.notch && eased_wheel {
			incoming
		} else {
			egui::Vec2::ZERO
		};
		// Like egui, a smoothed notch scrolls at most a page per event; unsmoothed, it all lands.
		let queue = if state.notch && preferences.smooth_scrolling {
			paged
		} else {
			incoming
		};
		state.accumulator += queue - eased;
		// Smoothing spreads one gesture across frames, so the queue is bounded.
		// With smoothing off the whole event is delivered below and must not be clipped.
		if preferences.smooth_scrolling {
			let bound = |extent: f32| (extent * 2.0).clamp(1200.0, 2400.0);
			let max_backlog = bound(page_height);
			if state.notch {
				// Notches already hold each axis to its own page, so bound each axis by its
				// own extent too: a wide spin must not shorten the vertical movement.
				let max = egui::vec2(bound(viewport.x), max_backlog);
				state.accumulator = state.accumulator.clamp(-max, max);
			} else if state.accumulator.length() > max_backlog {
				state.accumulator = state.accumulator.normalized() * max_backlog;
			}
		}

		// Frame time scales the cap at any refresh rate; a long stall still counts as 50 ms.
		let dt_clamped = dt.clamp(1.0 / 1000.0, 0.05);
		let step = if !preferences.smooth_scrolling {
			let d = state.accumulator;
			state.accumulator = egui::Vec2::ZERO;
			d
		} else {
			let len = state.accumulator.length();
			// For small or slow touchpad scrolls, deliver 100% immediately for crisp 1:1 tactile feel.
			// A queued remainder keeps the per-frame cap, which is below this threshold above 60 Hz.
			// Divide the thresholds by the speed factor so the applied delta respects them at every
			// speed setting, and the per-frame cap still bounds the timeline overscan.
			let viewport_cap = page_height * 0.45 / speed;
			let immediate = (120.0 / speed).min(viewport_cap);
			if state.stepped_frame == Some(frame) {
				egui::Vec2::ZERO
			} else if state.notch {
				// egui's wheel smoothing: 90% in 0.1 s, and the last point at once.
				let t = egui::emath::exponential_smooth_factor(0.90, 0.1, dt.min(0.1));
				let mut d = state.accumulator * t;
				for axis in 0..2 {
					if state.accumulator[axis].abs() < 1.0 {
						d[axis] = state.accumulator[axis];
					}
				}
				state.accumulator -= d;
				state.stepped_frame = Some(frame);
				d
			} else if len <= immediate && !queued {
				let d = state.accumulator;
				state.accumulator = egui::Vec2::ZERO;
				d
			} else {
				let frame_ratio = (dt_clamped / (1.0 / 60.0)).min(1.5);
				let max_step = (page_height * 0.25).clamp(120.0, 160.0) * frame_ratio / speed;
				let decay = 1.0 - (-dt_clamped / 0.05).exp();
				let step_len = (len * decay)
					.max(120.0 / speed)
					.min(max_step)
					.min(viewport_cap)
					.min(len);
				let d = state.accumulator.normalized() * step_len;
				state.accumulator -= d;
				state.stepped_frame = Some(frame);
				d
			}
		};

		if state.accumulator.length() > 0.5 {
			ctx.request_repaint();
		}

		step + eased
	} else if queue_draining {
		incoming
	} else {
		state.accumulator = egui::Vec2::ZERO;
		if preferences.smooth_scrolling {
			ctx.input(|i| i.smooth_scroll_delta())
		} else {
			incoming
		}
	};

	if touchpad_active || queue_draining {
		ctx.data_mut(|d| d.insert_temp(key, state));
	}

	ctx.input_mut(|input| {
		input.smooth_scroll_delta = delta * speed;
	});
}

/// Drops a queued swipe and this frame's step from it, so a scroll area that replaces the
/// one under a resting pointer does not receive the old swipe's remaining movement. This
/// frame's own new movement stays queued for the new scroll area.
pub fn drop_queued_swipe(ctx: &egui::Context) {
	let key = egui::Id::unique(TOUCHPAD_STATE_KEY);
	let frame = ctx.cumulative_frame_nr();
	let Some(mut state) = ctx.data(|d| d.get_temp::<TouchpadState>(key)) else {
		return;
	};
	let Some((_, fresh)) = state.carried.filter(|(carried, _)| *carried == frame) else {
		return;
	};
	state.accumulator = fresh;
	state.carried = None;
	state.receiver = None;
	ctx.data_mut(|d| d.insert_temp(key, state));
	ctx.input_mut(|input| input.smooth_scroll_delta = egui::Vec2::ZERO);
}

fn instant_wheel_delta(
	events: &[egui::Event],
	options: egui::InputOptions,
	viewport: egui::Vec2,
	time: f64,
	latch: &mut WheelLatch,
) -> (egui::Vec2, egui::Vec2, Option<bool>) {
	let mut total = egui::Vec2::ZERO;
	// What egui would not scroll: it limits each line event to a page.
	let mut excess = egui::Vec2::ZERO;
	// `None` without zoom events, otherwise whether the batch's last wheel event zooms.
	// Movement before a zoom is dropped; ordinary movement after its end still scrolls.
	let mut zoom = None;
	let zoom_modifier = options.zoom_modifier;
	for event in events {
		if matches!(event, egui::Event::Zoom(_)) {
			// A native pinch is no wheel event, but it still ends the swipe before it.
			total = egui::Vec2::ZERO;
			excess = egui::Vec2::ZERO;
			zoom.get_or_insert(false);
			continue;
		}
		let egui::Event::MouseWheel {
			unit,
			delta,
			phase,
			modifiers,
			source,
		} = event
		else {
			continue;
		};
		// A gesture whose `End` never arrives times out like egui's (resting finger or not).
		if let Some((last, touch_source)) = latch.touch {
			let timeout = if touch_source == egui::MouseWheelSource::Trackpad {
				1.0
			} else {
				0.15
			};
			if time - last > timeout {
				*latch = WheelLatch::default();
			}
		}
		if *phase != egui::TouchPhase::Move && modifiers.matches_any(zoom_modifier) {
			total = egui::Vec2::ZERO;
			excess = egui::Vec2::ZERO;
			zoom = Some(true);
		}
		match phase {
			egui::TouchPhase::Start => {
				*latch = WheelLatch {
					modifiers: *modifiers,
					touch: Some((time, *source)),
				};
				continue;
			}
			egui::TouchPhase::End => {
				*latch = WheelLatch::default();
				continue;
			}
			egui::TouchPhase::Cancel => {
				// egui drops the cancelled gesture's movement, including this frame's.
				*latch = WheelLatch::default();
				total = egui::Vec2::ZERO;
				excess = egui::Vec2::ZERO;
				continue;
			}
			egui::TouchPhase::Move => {}
		}
		if let Some(touch) = &mut latch.touch {
			*touch = (time, *source);
			latch.modifiers |= *modifiers;
		} else {
			latch.modifiers = *modifiers;
		}
		let modifiers = latch.modifiers;
		if modifiers.matches_any(zoom_modifier) {
			total = egui::Vec2::ZERO;
			excess = egui::Vec2::ZERO;
			zoom = Some(true);
			continue;
		}
		if zoom.is_some() {
			zoom = Some(false);
		}
		let (mut delta, mut over) = match unit {
			egui::MouseWheelUnit::Point if *source == egui::MouseWheelSource::Unknown => {
				(*delta * LINUX_TOUCHPAD_SCALE, egui::Vec2::ZERO)
			}
			egui::MouseWheelUnit::Point => (*delta, egui::Vec2::ZERO),
			egui::MouseWheelUnit::Line => {
				let full = options.line_scroll_speed * *delta;
				(full, full - full.clamp(-viewport, viewport))
			}
			egui::MouseWheelUnit::Page => (viewport.y * *delta, egui::Vec2::ZERO),
		};
		let horizontal = modifiers.matches_any(options.horizontal_scroll_modifier);
		let vertical = modifiers.matches_any(options.vertical_scroll_modifier);
		if horizontal && !vertical {
			delta = egui::vec2(delta.x + delta.y, 0.0);
			over = egui::vec2(over.x + over.y, 0.0);
		}
		if !horizontal && vertical {
			delta = egui::vec2(0.0, delta.x + delta.y);
			over = egui::vec2(0.0, over.x + over.y);
		}
		total += delta;
		excess += over;
	}
	(total, total - excess, zoom)
}
/// Wayland reports touchpad scrolling as unaccelerated finger travel, with no coasting after
/// the fingers lift, so 1:1 feels far slower than on macOS or Windows. Chromium's unscaled
/// Wayland touchpad path multiplies it by 2.5. Other platforms already accelerate it.
pub const LINUX_TOUCHPAD_SCALE: f32 = if cfg!(target_os = "linux") { 2.5 } else { 1.0 };

/// Chromium / Discord default: 3 wheel lines times 40 px. winit reports one notch as `LineDelta` 1.0.
pub const DISCORD_LINE_SCROLL_SPEED: f32 = 120.0;

/// Chromium's middle-click autoscroll shape (`autoscroll_controller.cc`): a dead zone, then
/// the full distance from the origin raised to a power. The dead zone is a gate, not subtracted.
pub const DEAD_ZONE: f32 = 15.0;
const CURVE: f32 = 2.2;
const GAIN: f32 = 0.11;
const CEILING: f32 = 48_000.0;

/// The middle button over one frame, delivered outside egui's pointer state.
///
/// egui starts a text selection on `any_pressed()` while a selectable label is hovered, and
/// keeps extending it while any button is down. Middle counts. The window layer never gives
/// egui the button; it arrives here instead.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Middle {
	/// Position of the frame's first press, if it pressed.
	pub pressed: Option<Pos2>,
	/// Down at the end of the frame.
	pub down: bool,
}

/// Mouse 4 / mouse 5 edge presses for this frame, delivered outside egui's pointer state.
///
/// Label selection uses `any_pressed()`, so these buttons must not enter egui.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct SidePress {
	pub back: bool,
	pub forward: bool,
}

#[derive(Clone, Copy, Default)]
enum Drive {
	#[default]
	Idle,
	Driving {
		aim: Aim,
		hold: Hold,
	},
}

#[derive(Clone, Copy)]
struct Aim {
	origin: Pos2,
	cursor: Pos2,
	target: egui::Id,
}

#[derive(Clone, Copy)]
enum Hold {
	Button { wandered: bool },
	Latched,
}

#[derive(Default)]
pub struct Session {
	drive: Drive,
	middle: Middle,
	frame: Option<u64>,
	bound: bool,
	last_offset: Option<(egui::Id, f32)>,
	ignore_press: bool,
	/// The egui scroll area an unbound drive moves.
	area: Option<egui::Id>,
	/// This frame's scroll for that area, kept until an area takes it.
	pending: f32,
	/// The frame whose press landed beside a bound list, which leaves its margin alone.
	beside_bound: Option<u64>,
}

/// Scroll speed in points per second for a cursor `offset` points from the drive origin.
/// Signed like `offset`. Dead zone is a gate, not subtracted.
pub fn speed(offset: f32) -> f32 {
	let distance = offset.abs();
	if distance <= DEAD_ZONE {
		return 0.0;
	}
	offset.signum() * (GAIN * distance.powf(CURVE)).min(CEILING)
}

impl Session {
	/// Feed the frame's middle button before any `bind`/`attach`. Never fed means never pressed.
	pub fn middle(&mut self, middle: Middle) {
		self.middle = middle;
	}

	/// True while a drive needs the cursor position, including outside the window.
	pub fn tracking(&self) -> bool {
		matches!(self.drive, Drive::Driving { .. })
	}

	pub fn holding(&self) -> bool {
		!matches!(self.drive, Drive::Idle)
	}

	/// End any drive now, dropping this frame's middle button too: feeding an empty
	/// button instead would latch a held drive that no later press can stop.
	pub fn cancel(&mut self) {
		self.idle();
		self.middle = Middle::default();
	}

	/// Call once per frame after `middle` and before the app's scroll areas run. A press that no
	/// `bind` claims drives the egui scroll area under its origin, as Chromium's autoscroll does
	/// for any scrollable element; see `clear_if_unbound`.
	pub fn anchor(&mut self, ctx: &egui::Context) {
		match self.drive {
			Drive::Idle => {
				// Probe: a scroll area under the press claims the empty anchor.
				if let Some(pos) = self.middle.pressed {
					ctx.input_mut(|input| {
						input.scroll_anchor = Some(egui::ScrollAnchor {
							pos,
							..Default::default()
						});
					});
				}
			}
			Drive::Driving { aim, .. } if aim.target == anywhere() => {
				// A discarded pass runs this again in the same frame, with the middle button
				// already consumed: step and move once per frame.
				let frame = ctx.cumulative_frame_nr();
				let first = self.frame != Some(frame);
				self.frame = Some(frame);
				self.bound = true;
				if first {
					self.ignore_press = self.step(ctx);
				}
				let Drive::Driving { aim, .. } = self.drive else {
					return;
				};
				// A discarded pass without the area leaves the scroll for the next pass.
				if first {
					let dt = ctx.input(|input| input.stable_dt).min(0.05);
					self.pending = -speed(aim.cursor.y - aim.origin.y) * dt;
				}
				ctx.input_mut(|input| {
					input.scroll_anchor = Some(egui::ScrollAnchor {
						pos: aim.origin,
						delta: egui::vec2(0.0, self.pending),
						target: self.area,
						..Default::default()
					});
				});
			}
			Drive::Driving { .. } => {}
		}
	}

	pub fn bind(&mut self, ui: &egui::Ui, target: egui::Id, area: Rect) -> f32 {
		let frame = ui.ctx().cumulative_frame_nr();
		if self.frame != Some(frame) {
			self.frame = Some(frame);
			self.bound = false;
			self.ignore_press = self.step(ui.ctx());
		}
		if !self.ignore_press {
			self.try_start(ui, target, area);
		}
		if self.middle.pressed.is_some_and(|pos| {
			area.distance_to_pos(pos) <= egui::ScrollAnchor::NEAREST
				&& ui.ctx().layer_id_at(pos) == Some(ui.layer_id())
		}) {
			self.beside_bound = Some(frame);
		}
		match self.drive {
			Drive::Driving { aim, .. } if aim.target == target => {
				self.bound = true;
				let dt = ui.input(|input| input.stable_dt).min(0.05);
				-speed(aim.cursor.y - aim.origin.y) * dt
			}
			_ => 0.0,
		}
	}

	pub fn attach(
		&mut self,
		ui: &egui::Ui,
		salt: impl AsIdSalt + Copy,
		builder: ScrollArea,
	) -> ScrollArea {
		let builder = builder.id_salt(salt);
		let target = ui.make_persistent_id(IdSalt::new(salt));
		let area = ui.available_rect_before_wrap().intersect(ui.clip_rect());
		let delta = self.bind(ui, target, area);
		if delta == 0.0 {
			if !self.holding() {
				self.last_offset = None;
			}
			return builder;
		}
		let Some(state) = egui::scroll_area::State::load(ui.ctx(), target) else {
			return builder;
		};
		let next = (state.clamped_offset().y - delta).max(0.0);
		if (next - state.clamped_offset().y).abs() < f32::EPSILON {
			return builder;
		}
		if let Some((id, last)) = self.last_offset
			&& id == target
			&& clamped_away(last, state.clamped_offset().y, next)
		{
			return builder;
		}
		self.last_offset = Some((target, next));
		ui.ctx().request_repaint();
		builder.vertical_scroll_offset(next)
	}

	pub fn paint(&self, ctx: &egui::Context) {
		let origin = match self.drive {
			Drive::Driving { aim, .. } => aim.origin,
			Drive::Idle => return,
		};
		let colors = design::palette_for(ctx);
		let painter = ctx.layer_painter(egui::LayerId::new(
			egui::Order::Foreground,
			egui::Id::unique("serein-autoscroll"),
		));
		painter.circle_filled(origin, 12.0, colors.raised);
		painter.circle_stroke(origin, 12.0, Stroke::new(1.0, colors.muted));
		let tip = 3.6;
		let gap = 1.6;
		painter.add(Shape::convex_polygon(
			vec![
				pos2(origin.x, origin.y - gap - tip),
				pos2(origin.x - tip, origin.y - gap),
				pos2(origin.x + tip, origin.y - gap),
			],
			colors.text,
			Stroke::NONE,
		));
		painter.add(Shape::convex_polygon(
			vec![
				pos2(origin.x, origin.y + gap + tip),
				pos2(origin.x - tip, origin.y + gap),
				pos2(origin.x + tip, origin.y + gap),
			],
			colors.text,
			Stroke::NONE,
		));
		ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
	}

	pub fn clear_if_unbound(&mut self, ctx: &egui::Context) {
		let frame = ctx.cumulative_frame_nr();
		let stopped = self.frame == Some(frame) && self.ignore_press;
		// The area under the press, or beside it when the press lands in a margin. A bound list
		// keeps its own margin: the chat's history loading only runs through `bind`.
		let beside_bound = self.beside_bound == Some(frame);
		let area = |input: &egui::InputState| {
			let anchor = input.scroll_anchor?;
			anchor
				.target
				.or(anchor.nearest.filter(|_| !beside_bound).map(|(id, _)| id))
		};
		if matches!(self.drive, Drive::Idle)
			&& !stopped
			&& let Some(origin) = self.middle.pressed
			&& let Some(area) = ctx.input(|input| {
				area(input).filter(|_| {
					!input.pointer.any_down()
						&& input
							.scroll_anchor
							.is_some_and(|anchor| anchor.pos == origin)
				})
			}) {
			self.area = Some(area);
			self.start(origin, anywhere());
			self.frame = Some(frame);
			return;
		}
		if self.frame != Some(frame) || !self.bound {
			self.drive = Drive::Idle;
			self.last_offset = None;
			return;
		}
		if let Drive::Driving { aim, .. } = self.drive
			&& aim.target == anywhere()
		{
			self.follow_area(ctx);
		}
	}

	/// After the scroll areas ran: an unbound drive ends once its area no longer takes the
	/// anchor in a pass that is kept, and asks for another frame only while the area moved.
	fn follow_area(&mut self, ctx: &egui::Context) {
		let claimed = ctx.input(|input| input.scroll_anchor.is_some_and(|anchor| anchor.claimed));
		let Some((area, offset)) = self.area.filter(|_| claimed).and_then(|area| {
			egui::scroll_area::State::load(ctx, area).map(|state| (area, state.clamped_offset().y))
		}) else {
			// A discarded pass may lay out without the area, and a held button cannot restart
			// the drive in the pass that follows.
			if !ctx.will_discard() {
				self.idle();
			}
			return;
		};
		self.pending = 0.0;
		if self.last_offset != Some((area, offset)) {
			self.last_offset = Some((area, offset));
			ctx.request_repaint();
		}
	}

	fn step(&mut self, ctx: &egui::Context) -> bool {
		let Drive::Driving { mut aim, hold } = self.drive else {
			return false;
		};
		let middle = std::mem::take(&mut self.middle);
		let (focused, egui_pressed, escape, wheel, hover) = ctx.input(|input| {
			(
				input.focused,
				input.pointer.any_pressed(),
				input.key_pressed(egui::Key::Escape),
				input.smooth_scroll_delta() != egui::Vec2::ZERO,
				input.pointer.hover_pos(),
			)
		});
		aim.cursor = hover.unwrap_or(aim.cursor);

		if !focused || escape || wheel || egui_pressed {
			self.idle();
			return egui_pressed;
		}
		match hold {
			Hold::Button { wandered } => {
				let wandered = wandered || (aim.cursor.y - aim.origin.y).abs() > DEAD_ZONE;
				if middle.down {
					self.drive = Drive::Driving {
						aim,
						hold: Hold::Button { wandered },
					};
				} else if wandered {
					self.idle();
				} else {
					self.drive = Drive::Driving {
						aim,
						hold: Hold::Latched,
					};
				}
			}
			Hold::Latched => {
				if middle.pressed.is_some() {
					self.idle();
					return true;
				}
				self.drive = Drive::Driving {
					aim,
					hold: Hold::Latched,
				};
			}
		}
		false
	}

	fn idle(&mut self) {
		self.drive = Drive::Idle;
		self.last_offset = None;
	}

	fn try_start(&mut self, ui: &egui::Ui, target: egui::Id, area: Rect) {
		if !matches!(self.drive, Drive::Idle) {
			return;
		}
		// A window or popup over the area takes the press, not the area under it.
		let Some(pos) = self
			.middle
			.pressed
			.filter(|pos| area.contains(*pos) && ui.ctx().layer_id_at(*pos) == Some(ui.layer_id()))
		else {
			return;
		};
		if ui.input(|input| input.pointer.any_down()) {
			return;
		}
		self.start(pos, target);
	}

	/// A click already released in its own frame latches, as a quick click does. The step an
	/// earlier drive left unused is dropped, so the new area starts still.
	fn start(&mut self, origin: Pos2, target: egui::Id) {
		let hold = if self.middle.down {
			Hold::Button { wandered: false }
		} else {
			Hold::Latched
		};
		self.drive = Drive::Driving {
			aim: Aim {
				origin,
				cursor: origin,
				target,
			},
			hold,
		};
		self.bound = true;
		self.pending = 0.0;
	}
}

/// The drive target of a press no `bind` claimed.
fn anywhere() -> egui::Id {
	egui::Id::unique("serein-autoscroll-anywhere")
}

fn clamped_away(requested: f32, current: f32, next: f32) -> bool {
	(requested - current).abs() > 0.5 && (next - current).signum() == (requested - current).signum()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_press_beside_a_bound_list_leaves_the_margin_to_it() {
		let press = pos2(230.0, 100.0);
		// A list on the left and, if `bound`, a bound list on the right, both 30 points away.
		let starts = |bound: bool| {
			let ctx = egui::Context::default();
			let mut session = Session::default();
			// A first frame without the press lays out the layers the press is tested against.
			for pressed in [None, Some(press)] {
				session.middle(Middle {
					pressed,
					down: pressed.is_some(),
				});
				ctx.run_ui(
					egui::RawInput {
						focused: true,
						screen_rect: Some(Rect::from_min_size(
							Pos2::ZERO,
							egui::vec2(400.0, 400.0),
						)),
						events: vec![egui::Event::PointerMoved(press)],
						..Default::default()
					},
					|ui| {
						session.anchor(ui.ctx());
						let left = Rect::from_min_max(Pos2::ZERO, pos2(200.0, 400.0));
						ui.scope_builder(egui::UiBuilder::new().max_rect(left), |ui| {
							ScrollArea::vertical()
								.id_salt("list")
								.auto_shrink(false)
								.show(ui, |ui| {
									for row in 0..200 {
										ui.label(format!("row {row}"));
									}
								});
						});
						if bound {
							let right = Rect::from_min_max(pos2(260.0, 0.0), pos2(400.0, 400.0));
							session.bind(ui, egui::Id::unique("chat"), right);
						}
						session.clear_if_unbound(ui.ctx());
					},
				)
				.drop_without_applying_deltas();
			}
			session.tracking()
		};
		assert!(starts(false), "a press in a margin drives the nearest list");
		assert!(!starts(true), "a bound list keeps its margin");
	}

	#[test]
	fn an_unbound_drive_survives_a_discarded_pass_and_ends_with_its_area() {
		let ctx = egui::Context::default();
		let mut session = Session::default();
		let origin = pos2(100.0, 100.0);
		// `show` says whether the list is laid out in the discarded and in the kept pass.
		let frame = |session: &mut Session, middle: Middle, hover: Pos2, show: [bool; 2]| {
			session.middle(middle);
			ctx.run_ui(
				egui::RawInput {
					focused: true,
					screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 400.0))),
					events: vec![egui::Event::PointerMoved(hover)],
					..Default::default()
				},
				|ui| {
					session.anchor(ui.ctx());
					if show[ui.ctx().current_pass_index()] {
						ScrollArea::vertical().id_salt("list").show(ui, |ui| {
							for row in 0..200 {
								ui.label(format!("row {row}"));
							}
						});
					}
					// A layout pass that asks for a discard runs this closure twice in one frame.
					if ui.ctx().current_pass_index() == 0 {
						ui.ctx().request_discard("test");
					}
					session.clear_if_unbound(ui.ctx());
				},
			)
			.drop_without_applying_deltas();
		};
		let held = Middle {
			pressed: None,
			down: true,
		};
		frame(
			&mut session,
			Middle {
				pressed: Some(origin),
				down: true,
			},
			origin,
			[true; 2],
		);
		assert!(session.tracking());
		let area = session.area.expect("the press found the list");
		frame(
			&mut session,
			held,
			origin + egui::vec2(0.0, 80.0),
			[true; 2],
		);
		assert!(
			session.tracking(),
			"the second pass must not end a held drive"
		);
		let offset =
			egui::scroll_area::State::load(&ctx, area).map(|state| state.clamped_offset().y);
		assert!(offset.is_some_and(|offset| offset > 0.0));
		frame(
			&mut session,
			held,
			origin + egui::vec2(0.0, 80.0),
			[false, true],
		);
		assert!(
			session.tracking(),
			"a discarded pass without the list must not end the drive"
		);
		let moved =
			egui::scroll_area::State::load(&ctx, area).map(|state| state.clamped_offset().y);
		assert!(moved > offset, "the kept pass applies the frame's scroll");
		// The list is gone: the drive ends instead of driving nothing.
		frame(
			&mut session,
			held,
			origin + egui::vec2(0.0, 80.0),
			[false; 2],
		);
		assert!(!session.tracking());
		// A click that comes up in its own frame latches, and the step the ended drive left
		// unused does not move the list on the press.
		frame(
			&mut session,
			Middle {
				pressed: Some(origin),
				down: false,
			},
			origin,
			[true; 2],
		);
		let still =
			egui::scroll_area::State::load(&ctx, area).map(|state| state.clamped_offset().y);
		assert_eq!(still, moved, "a new press starts still");
		frame(
			&mut session,
			Middle::default(),
			origin + egui::vec2(0.0, 80.0),
			[true; 2],
		);
		assert!(session.tracking(), "a released click stays latched");
	}

	#[test]
	fn cancelling_a_latched_drive_ends_it() {
		let mut session = Session::default();
		let origin = pos2(100.0, 100.0);
		// A released click latches, the state turning autoscroll off used to strand.
		session.middle(Middle {
			pressed: Some(origin),
			down: false,
		});
		session.start(origin, anywhere());
		assert!(session.tracking(), "a released click stays latched");
		session.cancel();
		assert!(!session.tracking());
		assert!(!session.holding());
	}

	#[test]
	fn wheel_record_reports_room_after_stick_to_end() {
		// A sideways wheel on the frame new rows push a bottom-stuck area down: the area ends
		// the frame at its new bottom, so it has no room left to scroll down.
		let ctx = egui::Context::default();
		let frame = |time: f64, rows: usize, events: Vec<egui::Event>| {
			let raw = egui::RawInput {
				time: Some(time),
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(400.0, 300.0),
				)),
				events,
				..Default::default()
			};
			ctx.run_ui(raw, |ui| {
				ScrollArea::both().stick_to_bottom(true).show(ui, |ui| {
					for row in 0..rows {
						ui.add(egui::Label::new(format!("{row} {}", "wide ".repeat(40))).extend());
					}
				});
			})
			.drop_without_applying_deltas();
		};
		let at = egui::Event::PointerMoved(egui::pos2(200.0, 150.0));
		for step in 0..3 {
			frame(f64::from(step) / 60.0, 40, vec![at.clone()]);
		}
		frame(
			3.0 / 60.0,
			60,
			vec![
				at,
				egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Point,
					delta: egui::vec2(-30.0, 0.0),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Wheel,
				},
			],
		);
		let taker = egui::scroll_area::WheelConsumer::load(&ctx).expect("the area took the wheel");
		assert!(
			taker.frame == ctx.cumulative_frame_nr() - 1
				&& !taker.can_scroll_forward.y
				&& taker.can_scroll_back.y,
			"room after sticking to the new bottom: {taker:?}"
		);
	}

	#[test]
	fn notched_mouse_wheel_uses_smooth_scroll_when_enabled() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut raw = egui::RawInput {
			time: Some(0.1),
			screen_rect: Some(egui::Rect::from_min_size(
				egui::Pos2::ZERO,
				egui::vec2(900.0, 600.0),
			)),
			events: vec![egui::Event::MouseWheel {
				unit: egui::MouseWheelUnit::Line,
				delta: egui::vec2(0.0, 1.0),
				modifiers: egui::Modifiers::NONE,
				phase: egui::TouchPhase::Move,
				source: egui::MouseWheelSource::Unknown,
			}],
			..Default::default()
		};
		let mut delta = egui::Vec2::ZERO;
		ctx.run_ui(raw.clone(), |ui| {
			apply_preferences(ui.ctx(), model::ReadingPreferences::default());
			delta = ui.input(|i| i.smooth_scroll_delta());
		})
		.drop_without_applying_deltas();
		// For a notched wheel, egui smooths 120px over frames (t ≈ 0.32), so frame 1 delta is ~38px
		assert!(delta.y > 20.0 && delta.y < 60.0);

		// With smooth_scrolling = false, instant_wheel_delta applies all 120px in frame 1
		let prefs_instant = model::ReadingPreferences {
			smooth_scrolling: false,
			..Default::default()
		};
		raw.time = Some(0.2);
		ctx.run_ui(raw, |ui| {
			apply_preferences(ui.ctx(), prefs_instant);
			delta = ui.input(|i| i.smooth_scroll_delta());
		})
		.drop_without_applying_deltas();
		assert_eq!(delta.y, 120.0);
	}

	#[test]
	fn multiple_notched_mouse_wheel_events_in_one_frame_preserve_smooth_scrolling() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let raw = egui::RawInput {
			time: Some(0.1),
			screen_rect: Some(egui::Rect::from_min_size(
				egui::Pos2::ZERO,
				egui::vec2(900.0, 600.0),
			)),
			events: vec![
				egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Line,
					delta: egui::vec2(0.0, 1.0),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Unknown,
				},
				egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Line,
					delta: egui::vec2(0.0, 1.0),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Unknown,
				},
			],
			..Default::default()
		};
		let mut delta = egui::Vec2::ZERO;
		ctx.run_ui(raw, |ui| {
			apply_preferences(ui.ctx(), model::ReadingPreferences::default());
			delta = ui.input(|i| i.smooth_scroll_delta());
		})
		.drop_without_applying_deltas();
		// Two integer 1.0 line notches delivered together must preserve smooth scrolling
		// (~76px, well under the 240px instant delta that would occur if misclassified as touchpad).
		assert!(delta.y > 40.0 && delta.y < 120.0);
		let key = egui::Id::unique(TOUCHPAD_STATE_KEY);
		assert!(ctx.data(|d| d.get_temp::<TouchpadState>(key)).is_none());
	}

	#[cfg(target_os = "linux")]
	#[test]
	fn wayland_touchpad_points_scroll_like_chromium() {
		// Wayland touchpad travel arrives as points from an unnamed source; a named trackpad
		// (macOS) is already accelerated by the platform.
		let moved = |source| {
			let ctx = egui::Context::default();
			let raw = egui::RawInput {
				time: Some(0.1),
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 600.0),
				)),
				events: vec![egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Point,
					delta: egui::vec2(0.0, 20.0),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source,
				}],
				..Default::default()
			};
			let mut delta = egui::Vec2::ZERO;
			ctx.run_ui(raw, |ui| {
				apply_preferences(ui.ctx(), model::ReadingPreferences::default());
				delta = ui.input(|i| i.smooth_scroll_delta());
			})
			.drop_without_applying_deltas();
			delta.y
		};
		assert_eq!(moved(egui::MouseWheelSource::Unknown), 50.0);
		assert_eq!(moved(egui::MouseWheelSource::Trackpad), 20.0);
	}

	#[test]
	fn touchpad_fractional_delta_bypasses_exponential_delay_queue() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let raw = egui::RawInput {
			time: Some(0.1),
			screen_rect: Some(egui::Rect::from_min_size(
				egui::Pos2::ZERO,
				egui::vec2(900.0, 600.0),
			)),
			events: vec![egui::Event::MouseWheel {
				unit: egui::MouseWheelUnit::Line,
				// Fractional delta characteristic of Windows Precision Touchpad
				delta: egui::vec2(0.0, 0.5),
				modifiers: egui::Modifiers::NONE,
				phase: egui::TouchPhase::Move,
				source: egui::MouseWheelSource::Unknown,
			}],
			..Default::default()
		};
		let mut delta = egui::Vec2::ZERO;
		ctx.run_ui(raw, |ui| {
			apply_preferences(ui.ctx(), model::ReadingPreferences::default());
			delta = ui.input(|i| i.smooth_scroll_delta());
		})
		.drop_without_applying_deltas();
		// 0.5 lines * 120px/line = 60px instant delta (not 0.32 * 60 ≈ 19px)
		assert_eq!(delta.y, 60.0);

		// Frame with no events during active touchpad gesture should be 0, not egui's queued lag
		let raw_idle = egui::RawInput {
			time: Some(0.15),
			screen_rect: Some(egui::Rect::from_min_size(
				egui::Pos2::ZERO,
				egui::vec2(900.0, 600.0),
			)),
			events: vec![],
			..Default::default()
		};
		ctx.run_ui(raw_idle, |ui| {
			apply_preferences(ui.ctx(), model::ReadingPreferences::default());
			delta = ui.input(|i| i.smooth_scroll_delta());
		})
		.drop_without_applying_deltas();
		assert_eq!(delta.y, 0.0);

		// The app idles past the touchpad marker, then a mouse notch arrives. egui already
		// counts it as scrolling, but it is a new action and keeps its smoothing.
		let notch = egui::RawInput {
			time: Some(0.6),
			screen_rect: Some(egui::Rect::from_min_size(
				egui::Pos2::ZERO,
				egui::vec2(900.0, 600.0),
			)),
			events: vec![egui::Event::MouseWheel {
				unit: egui::MouseWheelUnit::Line,
				delta: egui::vec2(0.0, 1.0),
				modifiers: egui::Modifiers::NONE,
				phase: egui::TouchPhase::Move,
				source: egui::MouseWheelSource::Unknown,
			}],
			..Default::default()
		};
		ctx.run_ui(notch, |ui| {
			apply_preferences(ui.ctx(), model::ReadingPreferences::default());
			delta = ui.input(|i| i.smooth_scroll_delta());
		})
		.drop_without_applying_deltas();
		assert!(
			delta.y > 0.0 && delta.y < 120.0,
			"the notch must be smoothed, moved {}",
			delta.y
		);

		// A notch the platform names as a mouse wheel, right after a touchpad gesture, is not
		// more of that gesture: it keeps its smoothing even inside the touchpad window.
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		for (time, unit, delta_y, source) in [
			(
				0.1,
				egui::MouseWheelUnit::Point,
				20.0,
				egui::MouseWheelSource::Trackpad,
			),
			(
				0.1 + 1.0 / 60.0,
				egui::MouseWheelUnit::Line,
				1.0,
				egui::MouseWheelSource::Wheel,
			),
		] {
			let raw = egui::RawInput {
				time: Some(time),
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 600.0),
				)),
				events: vec![egui::Event::MouseWheel {
					unit,
					delta: egui::vec2(0.0, delta_y),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source,
				}],
				..Default::default()
			};
			ctx.run_ui(raw, |ui| {
				apply_preferences(ui.ctx(), model::ReadingPreferences::default());
				delta = ui.input(|i| i.smooth_scroll_delta());
			})
			.drop_without_applying_deltas();
		}
		assert!(
			delta.y > 0.0 && delta.y < 120.0,
			"a mouse notch after a swipe must be smoothed, moved {}",
			delta.y
		);

		// egui still smooths a fast line swipe it queued; an opposite notch must not carry it.
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		for (time, delta_y, source) in [
			(0.1, 3.5, egui::MouseWheelSource::Unknown),
			(0.1 + 1.0 / 60.0, -1.0, egui::MouseWheelSource::Wheel),
		] {
			let raw = egui::RawInput {
				time: Some(time),
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 600.0),
				)),
				events: vec![egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Line,
					delta: egui::vec2(0.0, delta_y),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source,
				}],
				..Default::default()
			};
			ctx.run_ui(raw, |ui| {
				apply_preferences(ui.ctx(), model::ReadingPreferences::default());
				delta = ui.input(|i| i.smooth_scroll_delta());
			})
			.drop_without_applying_deltas();
		}
		assert!(
			delta.y < 0.0 && delta.y > -120.0,
			"an opposite notch must move by itself, smoothed, moved {}",
			delta.y
		);

		let run = |ctx: &egui::Context, time: f64, events: Vec<egui::Event>| {
			let raw = egui::RawInput {
				time: Some(time),
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(1200.0, 600.0),
				)),
				events,
				..Default::default()
			};
			let mut delta = egui::Vec2::ZERO;
			ctx.run_ui(raw, |ui| {
				apply_preferences(ui.ctx(), model::ReadingPreferences::default());
				delta = ui.input(|i| i.smooth_scroll_delta());
			})
			.drop_without_applying_deltas();
			delta
		};
		// A mouse whose driver eases the wheel sends points that egui applies at once.
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let eased = run(
			&ctx,
			0.1,
			vec![egui::Event::MouseWheel {
				unit: egui::MouseWheelUnit::Point,
				delta: egui::vec2(0.0, 300.0),
				modifiers: egui::Modifiers::NONE,
				phase: egui::TouchPhase::Move,
				source: egui::MouseWheelSource::Wheel,
			}],
		);
		assert_eq!(eased.y, 300.0, "a driver-eased wheel was queued as a swipe");

		// A notch before a pinch in the same batch never scrolls, not even from egui's queue.
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut moved = run(
			&ctx,
			0.1,
			vec![
				egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Line,
					delta: egui::vec2(0.0, 1.0),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Unknown,
				},
				egui::Event::Zoom(1.1),
			],
		);
		for frame in 1..60 {
			moved += run(&ctx, 0.1 + f64::from(frame) / 60.0, vec![]);
		}
		assert_eq!(
			moved,
			egui::Vec2::ZERO,
			"the notch before the pinch scrolled"
		);

		// Moving the mouse while a notch after a swipe is still smoothing does not cut it short.
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let at = |y: f32| egui::Event::PointerMoved(egui::pos2(450.0, y));
		let wheel = |delta_y: f32, source| egui::Event::MouseWheel {
			unit: egui::MouseWheelUnit::Line,
			delta: egui::vec2(0.0, delta_y),
			modifiers: egui::Modifiers::NONE,
			phase: egui::TouchPhase::Move,
			source,
		};
		run(
			&ctx,
			0.1,
			vec![at(300.0), wheel(0.5, egui::MouseWheelSource::Unknown)],
		);
		let notch = run(
			&ctx,
			0.1 + 1.0 / 60.0,
			vec![wheel(1.0, egui::MouseWheelSource::Wheel)],
		);
		let rest = run(&ctx, 0.1 + 2.0 / 60.0, vec![at(310.0)]);
		assert!(
			notch.y > 0.0 && rest.y > 0.0,
			"moving the mouse dropped the rest of the notch: {} then {}",
			notch.y,
			rest.y
		);

		// A free-spinning wheel right after a swipe scrolls at most a page on each axis, as in
		// egui: the window's height down and its width across.
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		run(&ctx, 0.1, vec![wheel(0.5, egui::MouseWheelSource::Unknown)]);
		let mut spun = run(
			&ctx,
			0.1 + 1.0 / 60.0,
			vec![egui::Event::MouseWheel {
				unit: egui::MouseWheelUnit::Line,
				delta: egui::vec2(20.0, 20.0),
				modifiers: egui::Modifiers::NONE,
				phase: egui::TouchPhase::Move,
				source: egui::MouseWheelSource::Wheel,
			}],
		);
		for frame in 2..120 {
			spun += run(&ctx, 0.1 + f64::from(frame) / 60.0, vec![]);
		}
		assert!(
			(spun.x - 1200.0).abs() < 1.0 && (spun.y - 600.0).abs() < 1.0,
			"a 20-line spin after a swipe moved {spun:?}, not one 1200x600pt page"
		);

		// A touchpad gesture's end in the same batch does not make a mouse notch a swipe.
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let ended = run(
			&ctx,
			0.1,
			vec![
				egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Point,
					delta: egui::Vec2::ZERO,
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::End,
					source: egui::MouseWheelSource::Trackpad,
				},
				wheel(1.0, egui::MouseWheelSource::Wheel),
			],
		);
		assert!(
			ended.y > 0.0 && ended.y < 120.0,
			"a notch beside a gesture end must be smoothed, moved {}",
			ended.y
		);
	}

	#[test]
	fn queued_swipe_stays_with_the_scroll_area_that_took_it() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		// Two side-by-side scroll areas with tall content; returns their offsets.
		let frame = |time: f64, events: Vec<egui::Event>| {
			let raw = egui::RawInput {
				time: Some(time),
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 600.0),
				)),
				events,
				..Default::default()
			};
			let mut offsets = [0.0; 2];
			ctx.run_ui(raw, |ui| {
				apply_preferences(ui.ctx(), model::ReadingPreferences::default());
				ui.horizontal_top(|ui| {
					for (side, offset) in offsets.iter_mut().enumerate() {
						ui.allocate_ui(egui::vec2(400.0, 500.0), |ui| {
							*offset = ScrollArea::vertical()
								.id_salt(("synthetic-side", side))
								.show(ui, |ui| ui.allocate_space(egui::vec2(380.0, 5000.0)))
								.state
								.clamped_offset()
								.y;
						});
					}
				});
			})
			.drop_without_applying_deltas();
			offsets
		};
		let swipe = egui::Event::MouseWheel {
			unit: egui::MouseWheelUnit::Line,
			delta: egui::vec2(0.0, -10.25),
			modifiers: egui::Modifiers::NONE,
			phase: egui::TouchPhase::Move,
			source: egui::MouseWheelSource::Unknown,
		};
		let at = |x: f32| egui::Event::PointerMoved(egui::pos2(x, 300.0));
		frame(0.1, vec![at(100.0)]);
		frame(0.1 + 1.0 / 60.0, vec![at(100.0), swipe.clone()]);
		let [first, _] = frame(0.1 + 2.0 / 60.0, vec![]);
		// A small move inside the area keeps the rest of the swipe going.
		let [moved, _] = frame(0.1 + 3.0 / 60.0, vec![at(110.0)]);
		assert!(
			moved > first,
			"a small move inside the area stopped the swipe at {first}"
		);
		// Moving onto the other area drops the rest: neither area takes it.
		let [left, right] = frame(0.1 + 4.0 / 60.0, vec![at(600.0)]);
		for n in 5..40 {
			let [still_left, still_right] = frame(0.1 + f64::from(n) / 60.0, vec![]);
			assert_eq!(
				(still_left, still_right),
				(left, right),
				"the rest of the swipe kept scrolling after the pointer left"
			);
		}
		assert_eq!(right, 0.0);
	}

	#[test]
	fn queued_swipe_stops_at_an_embeds_edge_before_chaining() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let frame = |time: f64, events: Vec<egui::Event>| {
			let raw = egui::RawInput {
				time: Some(time),
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 600.0),
				)),
				events,
				..Default::default()
			};
			let mut offsets = [0.0; 2];
			let mut child_rect = egui::Rect::NOTHING;
			ctx.run_ui(raw, |ui| {
				apply_preferences(ui.ctx(), model::ReadingPreferences::default());
				let parent = ScrollArea::vertical()
					.id_salt("synthetic-parent")
					.auto_shrink([false, false])
					.show(ui, |ui| {
						ui.add_space(200.0);
						let embed = ScrollArea::vertical()
							.id_salt("synthetic-embed")
							.max_width(300.0)
							.max_height(200.0)
							.stick_to_bottom(true)
							.show(ui, |ui| {
								ui.allocate_space(egui::vec2(300.0, 600.0));
							});
						child_rect = embed.inner_rect;
						offsets[1] = embed.state.clamped_offset().y;
						ui.add_space(5000.0);
					});
				offsets[0] = parent.state.clamped_offset().y;
			})
			.drop_without_applying_deltas();
			(offsets, child_rect)
		};
		let wheel = |delta_y: f32, source| egui::Event::MouseWheel {
			unit: egui::MouseWheelUnit::Point,
			delta: egui::vec2(0.0, delta_y),
			modifiers: egui::Modifiers::NONE,
			phase: egui::TouchPhase::Move,
			source,
		};
		let away = egui::Event::PointerMoved(egui::pos2(700.0, 400.0));
		let mut time = 0.1;
		frame(time, vec![away.clone()]);
		time += 1.0 / 60.0;
		let ([parent_before, child_before], _) = frame(
			time,
			vec![
				away.clone(),
				wheel(-120.0, egui::MouseWheelSource::Trackpad),
			],
		);
		assert!(
			parent_before > 0.0 && child_before > 0.0,
			"the parent and embed should both start scrolled: {parent_before}, {child_before}"
		);
		time += 1.0 / 60.0;
		let (_, child_rect) = frame(time, vec![away]);
		let at_child = egui::Event::PointerMoved(child_rect.center());
		let swipe = egui::Event::MouseWheel {
			unit: egui::MouseWheelUnit::Line,
			delta: egui::vec2(0.0, 10.25),
			modifiers: egui::Modifiers::NONE,
			phase: egui::TouchPhase::Move,
			source: egui::MouseWheelSource::Unknown,
		};
		time += 1.0 / 60.0;
		let mut child = child_before;
		for frame_events in [vec![at_child.clone(), swipe], vec![]]
			.into_iter()
			.chain((0..40).map(|_| vec![]))
		{
			time += 1.0 / 60.0;
			let ([parent, child_offset], _) = frame(time, frame_events);
			assert!(
				(parent - parent_before).abs() < 0.5,
				"the queued swipe chained out of the embed to the parent: {parent} vs {parent_before}"
			);
			child = child_offset;
		}
		assert_eq!(child, 0.0, "the swipe should have reached the embed's top");
		// Fresh input at the embed's top still chains to the parent.
		time += 1.0 / 60.0;
		let ([parent_after, child_after], _) = frame(
			time,
			vec![at_child, wheel(30.0, egui::MouseWheelSource::Trackpad)],
		);
		assert!(
			child_after.abs() < 0.5,
			"the embed cannot scroll further up: {child_after}"
		);
		assert!(
			(parent_before - parent_after - 30.0).abs() < 0.5,
			"fresh input at the edge must chain to the parent: {parent_after} from {parent_before}"
		);
	}

	#[test]
	fn queued_vertical_swipe_drains_a_horizontal_dock() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let frame = |time: f64, events: Vec<egui::Event>| {
			let raw = egui::RawInput {
				time: Some(time),
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 600.0),
				)),
				events,
				..Default::default()
			};
			let mut offset = 0.0;
			ctx.run_ui(raw, |ui| {
				apply_preferences(ui.ctx(), model::ReadingPreferences::default());
				ui.style_mut().always_scroll_the_only_direction = true;
				let area = ScrollArea::horizontal()
					.id_salt("synthetic-dock")
					.auto_shrink([false, false])
					.show(ui, |ui| {
						ui.allocate_space(egui::vec2(5_000.0, 200.0));
					});
				offset = area.state.clamped_offset().x;
			})
			.drop_without_applying_deltas();
			offset
		};
		let at = egui::Event::PointerMoved(egui::pos2(450.0, 300.0));
		frame(0.1, vec![at.clone()]);
		let swipe = egui::Event::MouseWheel {
			unit: egui::MouseWheelUnit::Line,
			delta: egui::vec2(0.0, -10.25),
			modifiers: egui::Modifiers::NONE,
			phase: egui::TouchPhase::Move,
			source: egui::MouseWheelSource::Unknown,
		};
		let first = frame(0.1 + 1.0 / 60.0, vec![at, swipe]);
		assert!(
			first > 0.0 && first < 1_200.0,
			"the first dock step moved {first}"
		);
		let mut offset = first;
		for n in 2..120 {
			let next = frame(0.1 + f64::from(n) / 60.0, vec![]);
			if next == offset {
				break;
			}
			offset = next;
		}
		assert!(
			(offset - 1_200.0).abs() < 0.5,
			"a vertical swipe over the dock drained {offset} of 1200 points horizontally"
		);
	}

	#[test]
	fn touchpad_fast_swipe_is_soft_clamped_per_frame() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let raw = egui::RawInput {
			time: Some(0.1),
			screen_rect: Some(egui::Rect::from_min_size(
				egui::Pos2::ZERO,
				egui::vec2(900.0, 600.0),
			)),
			// Rapid swipe delivering 10.25 lines = 1,230px in 1 frame
			events: vec![
				egui::Event::PointerMoved(egui::pos2(450.0, 300.0)),
				egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Line,
					delta: egui::vec2(0.0, 10.25),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Unknown,
				},
			],
			..Default::default()
		};
		let mut delta = egui::Vec2::ZERO;
		ctx.run_ui(raw, |ui| {
			apply_preferences(ui.ctx(), model::ReadingPreferences::default());
			delta = ui.input(|i| i.smooth_scroll_delta());
		})
		.drop_without_applying_deltas();
		// Frame 1 moves a bounded step, well short of the 1,230px swipe and half the viewport.
		assert!(
			delta.y > 0.0 && delta.y < 300.0,
			"frame 1 moved {}",
			delta.y
		);

		// Frame 2 with no new events continues smoothly from the accumulator, avoiding single-frame stalls.
		// A discarded pass reruns the frame, and the rerun must not take a second step.
		let frame_input = |time: f64, events: Vec<egui::Event>| egui::RawInput {
			time: Some(time),
			screen_rect: Some(egui::Rect::from_min_size(
				egui::Pos2::ZERO,
				egui::vec2(900.0, 600.0),
			)),
			events,
			..Default::default()
		};
		let mut passes = Vec::new();
		ctx.run_ui(frame_input(0.116, vec![]), |ui| {
			apply_preferences(ui.ctx(), model::ReadingPreferences::default());
			passes.push(ui.input(|i| i.smooth_scroll_delta()).y);
			if passes.len() == 1 {
				ui.ctx().request_discard("test rerun");
			}
		})
		.drop_without_applying_deltas();
		assert_eq!(passes.len(), 2);
		assert!(
			passes[0] > 0.0 && passes[0] < 300.0,
			"frame 2 moved {}",
			passes[0]
		);
		assert_eq!(passes[1], 0.0, "the rerun took another step");

		// The rest of the swipe belongs to the area under the pointer; moving away drops it.
		let mut delta3 = egui::Vec2::ZERO;
		ctx.run_ui(
			frame_input(
				0.132,
				vec![egui::Event::PointerMoved(egui::pos2(100.0, 300.0))],
			),
			|ui| {
				apply_preferences(ui.ctx(), model::ReadingPreferences::default());
				delta3 = ui.input(|i| i.smooth_scroll_delta());
			},
		)
		.drop_without_applying_deltas();
		assert_eq!(delta3, egui::Vec2::ZERO);
	}

	#[test]
	fn scroll_speed_percent_does_not_bypass_the_touchpad_frame_cap() {
		let step = |scroll_speed_percent| {
			let ctx = egui::Context::default();
			crate::design::apply(&ctx);
			let raw = egui::RawInput {
				time: Some(0.1),
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 600.0),
				)),
				events: vec![egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Line,
					delta: egui::vec2(0.0, 10.25),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Unknown,
				}],
				..Default::default()
			};
			let preferences = model::ReadingPreferences {
				scroll_speed_percent,
				..Default::default()
			};
			let mut delta = egui::Vec2::ZERO;
			ctx.run_ui(raw, |ui| {
				apply_preferences(ui.ctx(), preferences);
				delta = ui.input(|i| i.smooth_scroll_delta());
			})
			.drop_without_applying_deltas();
			delta.y
		};
		let (normal, fast) = (step(100), step(300));
		assert!(
			fast > 0.0 && fast <= normal + 0.5,
			"a 300% speed factor must not push one frame past the cap: {fast} vs {normal}"
		);
	}

	#[test]
	fn queued_touchpad_step_scales_with_refresh_rate_above_120hz() {
		let step_for_hz = |hz: f64| {
			let ctx = egui::Context::default();
			crate::design::apply(&ctx);
			let dt = 1.0 / hz;
			let frame = |time: f64, events: Vec<egui::Event>| {
				let raw = egui::RawInput {
					time: Some(time),
					predicted_dt: dt as f32,
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 600.0),
					)),
					events,
					..Default::default()
				};
				let mut delta = egui::Vec2::ZERO;
				ctx.run_ui(raw, |ui| {
					apply_preferences(ui.ctx(), model::ReadingPreferences::default());
					delta = ui.input(|i| i.smooth_scroll_delta());
				})
				.drop_without_applying_deltas();
				delta.y
			};
			// Prime egui's stable_dt with the target frame interval before the swipe.
			frame(0.1, vec![]);
			frame(0.1 + dt, vec![]);
			let first = frame(
				0.1 + dt * 2.0,
				vec![egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Line,
					delta: egui::vec2(0.0, 10.25),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Unknown,
				}],
			);
			// The queued remainder drains without new input and never exceeds the first step.
			let mut total = first;
			for n in 3..200 {
				let step = frame(0.1 + dt * f64::from(n), vec![]);
				if step == 0.0 {
					break;
				}
				assert!(
					step <= first + 0.5,
					"{hz} Hz frame {n} moved {step}, past the {first}pt cap"
				);
				total += step;
			}
			assert!(
				(total - 1200.0).abs() < 0.5,
				"{hz} Hz delivered {total} of the 1200pt queue"
			);
			first
		};
		let step_60 = step_for_hz(60.0);
		let step_120 = step_for_hz(120.0);
		let step_240 = step_for_hz(240.0);
		assert!(
			(step_60 - 150.0).abs() < 0.5,
			"60 Hz cap should stay 150pt, got {step_60}"
		);
		assert!(
			(step_120 - 75.0).abs() < 0.5,
			"120 Hz cap should stay 75pt, got {step_120}"
		);
		assert!(
			(step_240 - 37.5).abs() < 0.5,
			"240 Hz cap should scale to 37.5pt, got {step_240}"
		);
		// Faster than 240 Hz the cap keeps scaling, so the swipe's speed stays the same.
		let step_480 = step_for_hz(480.0);
		assert!(
			(step_480 - 18.75).abs() < 0.5,
			"480 Hz cap should scale to 18.75pt, got {step_480}"
		);
	}

	#[test]
	fn released_zoom_modifier_stays_latched_for_the_touchpad_gesture() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let wheel = |phase, modifiers| egui::Event::MouseWheel {
			unit: egui::MouseWheelUnit::Point,
			delta: egui::vec2(0.0, 30.0),
			modifiers,
			phase,
			source: egui::MouseWheelSource::Trackpad,
		};
		let frame = |time, events| {
			let raw = egui::RawInput {
				time: Some(time),
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 600.0),
				)),
				events,
				..Default::default()
			};
			let mut delta = egui::Vec2::ZERO;
			ctx.run_ui(raw, |ui| {
				apply_preferences(ui.ctx(), model::ReadingPreferences::default());
				delta = ui.input(|i| i.smooth_scroll_delta());
			})
			.drop_without_applying_deltas();
			delta
		};
		let zoom = egui::InputOptions::default().zoom_modifier;
		frame(
			0.1,
			vec![
				wheel(egui::TouchPhase::Start, zoom),
				wheel(egui::TouchPhase::Move, zoom),
			],
		);
		// egui keeps zooming after the modifier is released mid-gesture; nothing may scroll.
		let released = frame(
			0.116,
			vec![wheel(egui::TouchPhase::Move, egui::Modifiers::NONE)],
		);
		assert_eq!(released, egui::Vec2::ZERO);
		// The next gesture starts without the modifier and scrolls again.
		frame(
			0.2,
			vec![wheel(egui::TouchPhase::End, egui::Modifiers::NONE)],
		);
		let next = frame(
			0.216,
			vec![
				wheel(egui::TouchPhase::Start, egui::Modifiers::NONE),
				wheel(egui::TouchPhase::Move, egui::Modifiers::NONE),
			],
		);
		assert_eq!(next.y, 30.0);
	}

	#[test]
	fn touchpad_step_stays_within_a_short_viewport() {
		// 0.9 lines stays under the immediate threshold; 10.25 lines takes the capped path.
		for lines in [0.9, 10.25] {
			let ctx = egui::Context::default();
			crate::design::apply(&ctx);
			let raw = egui::RawInput {
				time: Some(0.1),
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 200.0),
				)),
				events: vec![egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Line,
					delta: egui::vec2(0.0, lines),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Unknown,
				}],
				..Default::default()
			};
			let mut delta = egui::Vec2::ZERO;
			ctx.run_ui(raw, |ui| {
				apply_preferences(ui.ctx(), model::ReadingPreferences::default());
				delta = ui.input(|i| i.smooth_scroll_delta());
			})
			.drop_without_applying_deltas();
			assert!(
				delta.y > 0.0 && delta.y <= 90.0,
				"{lines} lines moved a 200pt viewport by {}",
				delta.y
			);
		}
	}

	#[test]
	fn disabled_smoothing_keeps_a_large_wheel_event() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let raw = egui::RawInput {
			time: Some(0.1),
			screen_rect: Some(egui::Rect::from_min_size(
				egui::Pos2::ZERO,
				egui::vec2(900.0, 600.0),
			)),
			events: vec![egui::Event::MouseWheel {
				unit: egui::MouseWheelUnit::Line,
				delta: egui::vec2(0.0, 10.25),
				modifiers: egui::Modifiers::NONE,
				phase: egui::TouchPhase::Move,
				source: egui::MouseWheelSource::Unknown,
			}],
			..Default::default()
		};
		let mut delta = egui::Vec2::ZERO;
		ctx.run_ui(raw, |ui| {
			apply_preferences(
				ui.ctx(),
				model::ReadingPreferences {
					smooth_scrolling: false,
					..Default::default()
				},
			);
			delta = ui.input(|i| i.smooth_scroll_delta());
		})
		.drop_without_applying_deltas();
		assert_eq!(delta.y, 10.25 * 120.0);
	}

	#[test]
	fn queued_touchpad_swipe_stops_on_zoom_or_cancel() {
		let zoom = egui::InputOptions::default().zoom_modifier;
		let zoom_start = vec![
			egui::Event::MouseWheel {
				unit: egui::MouseWheelUnit::Point,
				delta: egui::vec2(0.0, 40.0),
				modifiers: zoom,
				phase: egui::TouchPhase::Start,
				source: egui::MouseWheelSource::Trackpad,
			},
			egui::Event::MouseWheel {
				unit: egui::MouseWheelUnit::Point,
				delta: egui::vec2(0.0, 40.0),
				modifiers: zoom,
				phase: egui::TouchPhase::Move,
				source: egui::MouseWheelSource::Trackpad,
			},
		];
		let cancel = vec![egui::Event::MouseWheel {
			unit: egui::MouseWheelUnit::Point,
			delta: egui::Vec2::ZERO,
			modifiers: egui::Modifiers::NONE,
			phase: egui::TouchPhase::Cancel,
			source: egui::MouseWheelSource::Unknown,
		}];
		// A swipe cancelled in the frame it moved must not restart the queue either.
		let mut moved_then_cancelled = vec![egui::Event::MouseWheel {
			unit: egui::MouseWheelUnit::Line,
			delta: egui::vec2(0.0, 10.25),
			modifiers: egui::Modifiers::NONE,
			phase: egui::TouchPhase::Move,
			source: egui::MouseWheelSource::Unknown,
		}];
		moved_then_cancelled.extend(cancel.clone());
		// A new swipe over another scroll area gets only its own movement.
		let elsewhere = vec![
			egui::Event::PointerMoved(egui::pos2(700.0, 300.0)),
			egui::Event::MouseWheel {
				unit: egui::MouseWheelUnit::Point,
				delta: egui::vec2(0.0, 10.0),
				modifiers: egui::Modifiers::NONE,
				phase: egui::TouchPhase::Move,
				source: egui::MouseWheelSource::Unknown,
			},
		];
		// Ordinary scrolling after a zoom ends in the same batch still scrolls, by itself.
		let mut zoom_then_scroll = zoom_start.clone();
		zoom_then_scroll.extend([
			egui::Event::MouseWheel {
				unit: egui::MouseWheelUnit::Point,
				delta: egui::Vec2::ZERO,
				modifiers: zoom,
				phase: egui::TouchPhase::End,
				source: egui::MouseWheelSource::Trackpad,
			},
			egui::Event::MouseWheel {
				unit: egui::MouseWheelUnit::Point,
				delta: egui::vec2(0.0, 30.0),
				modifiers: egui::Modifiers::NONE,
				phase: egui::TouchPhase::Move,
				source: egui::MouseWheelSource::Trackpad,
			},
		]);
		// A native pinch is a zoom event, not a wheel event; it ends the queue the same way.
		let pinch_then_scroll = vec![
			egui::Event::Zoom(1.1),
			egui::Event::MouseWheel {
				unit: egui::MouseWheelUnit::Point,
				delta: egui::vec2(0.0, 30.0),
				modifiers: egui::Modifiers::NONE,
				phase: egui::TouchPhase::Move,
				source: egui::MouseWheelSource::Trackpad,
			},
		];
		for (interrupt, switch, expected) in [
			(zoom_start, false, egui::Vec2::ZERO),
			(zoom_then_scroll, false, egui::vec2(0.0, 30.0)),
			(pinch_then_scroll, false, egui::vec2(0.0, 30.0)),
			(cancel, false, egui::Vec2::ZERO),
			(moved_then_cancelled, false, egui::Vec2::ZERO),
			(
				elsewhere,
				false,
				egui::vec2(0.0, 10.0 * LINUX_TOUCHPAD_SCALE),
			),
			// A keyboard channel switch replaces the timeline under a resting pointer.
			(Vec::new(), true, egui::Vec2::ZERO),
		] {
			queued_swipe_stops_after(interrupt, switch, expected);
		}

		// The frame that drains the last queued step can also switch channels.
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let key = egui::Id::unique(TOUCHPAD_STATE_KEY);
		let mut events = vec![egui::Event::MouseWheel {
			unit: egui::MouseWheelUnit::Line,
			delta: egui::vec2(0.0, 10.25),
			modifiers: egui::Modifiers::NONE,
			phase: egui::TouchPhase::Move,
			source: egui::MouseWheelSource::Unknown,
		}];
		let mut last_step = None;
		for frame in 0..60 {
			let raw = egui::RawInput {
				time: Some(0.1 + f64::from(frame) / 60.0),
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 600.0),
				)),
				events: std::mem::take(&mut events),
				..Default::default()
			};
			ctx.run_ui(raw, |ui| {
				apply_preferences(ui.ctx(), model::ReadingPreferences::default());
				let drained = ui.ctx().data(|d| {
					d.get_temp::<TouchpadState>(key)
						.is_some_and(|state| state.accumulator == egui::Vec2::ZERO)
				});
				let step = ui.input(|i| i.smooth_scroll_delta());
				if frame > 0 && drained && step != egui::Vec2::ZERO {
					drop_queued_swipe(ui.ctx());
					last_step = Some(ui.input(|i| i.smooth_scroll_delta()));
				}
			})
			.drop_without_applying_deltas();
			if last_step.is_some() {
				break;
			}
		}
		assert_eq!(last_step, Some(egui::Vec2::ZERO));

		// A keyboard channel switch with a fresh swipe keeps the fresh movement for the new
		// timeline, whose first step adopts the queue instead of losing it to the old receiver.
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let frame = |time: f64, switched: bool, switch_now: bool, events: Vec<egui::Event>| {
			let raw = egui::RawInput {
				time: Some(time),
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 600.0),
				)),
				events,
				..Default::default()
			};
			let mut offset = 0.0;
			ctx.run_ui(raw, |ui| {
				apply_preferences(ui.ctx(), model::ReadingPreferences::default());
				if switch_now {
					drop_queued_swipe(ui.ctx());
				}
				let area = ScrollArea::vertical().id_salt(("synthetic-timeline", switched));
				offset = area
					.show(ui, |ui| ui.allocate_space(egui::vec2(800.0, 5_000.0)))
					.state
					.clamped_offset()
					.y;
			})
			.drop_without_applying_deltas();
			offset
		};
		let wheel = |delta_y: f32| egui::Event::MouseWheel {
			unit: egui::MouseWheelUnit::Line,
			delta: egui::vec2(0.0, delta_y),
			modifiers: egui::Modifiers::NONE,
			phase: egui::TouchPhase::Move,
			source: egui::MouseWheelSource::Unknown,
		};
		let at = egui::Event::PointerMoved(egui::pos2(450.0, 300.0));
		let old = frame(0.1, false, false, vec![at.clone(), wheel(-10.25)]);
		assert!(old > 0.0, "the old timeline should scroll");
		let fresh = 5.25 * 120.0;
		assert_eq!(
			frame(0.1 + 1.0 / 60.0, true, true, vec![at, wheel(-5.25)]),
			0.0,
			"the switch frame holds the fresh swipe for the new timeline"
		);
		let mut offset = 0.0;
		for n in 2..120 {
			offset = frame(0.1 + f64::from(n) / 60.0, true, false, vec![]);
			if offset >= fresh - 0.5 {
				break;
			}
		}
		assert!(
			(offset - fresh).abs() < 0.5,
			"the new timeline received {offset} of the {fresh} fresh swipe"
		);
	}

	fn queued_swipe_stops_after(interrupt: Vec<egui::Event>, switch: bool, expected: egui::Vec2) {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let frame = |time: f64, events: Vec<egui::Event>, switch: bool| {
			let raw = egui::RawInput {
				time: Some(time),
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 600.0),
				)),
				events,
				..Default::default()
			};
			let mut delta = egui::Vec2::ZERO;
			ctx.run_ui(raw, |ui| {
				apply_preferences(ui.ctx(), model::ReadingPreferences::default());
				if switch {
					drop_queued_swipe(ui.ctx());
				}
				delta = ui.input(|i| i.smooth_scroll_delta());
			})
			.drop_without_applying_deltas();
			delta
		};
		let swipe = frame(
			0.1,
			vec![egui::Event::MouseWheel {
				unit: egui::MouseWheelUnit::Line,
				delta: egui::vec2(0.0, 10.25),
				modifiers: egui::Modifiers::NONE,
				phase: egui::TouchPhase::Move,
				source: egui::MouseWheelSource::Unknown,
			}],
			false,
		);
		assert!(
			swipe.y > 0.0 && swipe.y < 1_230.0,
			"the swipe must leave a queue, moved {}",
			swipe.y
		);
		assert_eq!(frame(0.12, interrupt, switch), expected);
		let idle = frame(0.14, vec![], false);
		assert_eq!(idle, egui::Vec2::ZERO);
	}
}
