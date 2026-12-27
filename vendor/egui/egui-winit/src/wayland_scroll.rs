//! Kinetic scrolling for Wayland pixel gestures that have a start and a stop.

use std::collections::VecDeque;

use egui::{
    Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, Vec2, style::KineticScrollStyle,
};
use winit::event::{Ime, Touch, TouchPhase as WinitTouchPhase, WindowEvent};

const SAMPLE_WINDOW: f64 = 0.080;
const MAX_SAMPLES: usize = 8;
const SAMPLE_INTERVAL: f64 = 0.008;
// GTK 3 divides Wayland axis values by 10; Firefox's pixel-mode gain is 40.
const FINGER_SCROLL_GAIN: f32 = 4.0;

#[derive(Default)]
pub(crate) struct WaylandScroll {
    tracking: bool,
    after_discrete_wheel: bool,
    awaiting_finger_move: bool,
    samples: VecDeque<(f64, Vec2)>,
    coast: Option<Coast>,
}

struct Coast {
    last_step: f64,
    velocity: Vec2,
}

impl WaylandScroll {
    pub(crate) fn on_scroll(
        &mut self,
        now: f64,
        unit: MouseWheelUnit,
        delta: Vec2,
        phase: TouchPhase,
        modifiers: Modifiers,
        events: &mut Vec<Event>,
    ) {
        let pixel = unit == MouseWheelUnit::Point && modifiers == Modifiers::NONE;
        // winit reports End when either axis stops. A second stop must not
        // cancel the coast or clear a wheel notch that arrived in between.
        if pixel
            && phase == TouchPhase::End
            && (self.is_coasting() || self.after_discrete_wheel)
            && delta == Vec2::ZERO
        {
            return;
        }
        // winit leaves its pointer phase at Moved after a wheel notch, so the first
        // pixel Move after a Line Move can be the start of a finger gesture.
        // A modified pixel Move consumes the duplicate-stop guard but can still
        // be followed by the first unmodified Move without a Start.
        self.after_discrete_wheel = false;
        let awaiting_finger_move = std::mem::take(&mut self.awaiting_finger_move);
        if pixel
            && (phase == TouchPhase::Start || (awaiting_finger_move && phase == TouchPhase::Move))
        {
            // After one axis stops, winit calls the remaining axis's next
            // event Start. Reuse only the recent stop as a timing anchor.
            let anchor = self.samples.back().copied().filter(|(time, previous)| {
                !self.tracking
                    && now - time <= SAMPLE_WINDOW / 2.0
                    && ((delta.x == 0.0 && previous.y * delta.y > 0.0)
                        || (delta.y == 0.0 && previous.x * delta.x > 0.0))
            });
            self.interrupt(false);
            self.samples.extend(anchor);
            self.tracking = true;
        }
        if !pixel || !self.tracking {
            // A modified Move belongs to the same gesture, but its zoom or
            // horizontal movement must not contribute to release velocity.
            let point_move = unit == MouseWheelUnit::Point && phase == TouchPhase::Move;
            self.interrupt(point_move);
            self.after_discrete_wheel = unit == MouseWheelUnit::Line && phase == TouchPhase::Move;
            self.awaiting_finger_move =
                self.after_discrete_wheel || (point_move && awaiting_finger_move);
            events.push(Event::MouseWheel {
                unit,
                delta,
                phase,
                source: MouseWheelSource::Unknown,
                modifiers,
            });
            return;
        }
        let delta = delta * FINGER_SCROLL_GAIN;
        if phase == TouchPhase::Cancel || !delta.is_finite() {
            self.interrupt(false);
            return;
        }
        if delta != Vec2::ZERO {
            // Start and End can carry movement too. Emit it once, in arrival order.
            events.push(movement(delta, MouseWheelSource::WaylandFinger));
            while self.samples.len() >= MAX_SAMPLES
                || self
                    .samples
                    .front()
                    .is_some_and(|(time, _)| now - time > SAMPLE_WINDOW)
            {
                self.samples.pop_front();
            }
            self.samples.push_back((now, delta));
        }

        if phase == TouchPhase::End {
            let mut velocity = Vec2::ZERO;
            if let (Some((first, _)), Some((last, _))) = (self.samples.front(), self.samples.back())
                && now - last <= SAMPLE_WINDOW / 2.0
            {
                // The first sample's delta happened before the measured interval.
                let mut distance = Vec2::ZERO;
                let mut elapsed = 0.0;
                let mut previous = *first;
                for &(time, movement) in self.samples.iter().skip(1) {
                    // winit gives us no device timestamps. Treat sub-2 ms dispatch
                    // gaps as a queued burst, retaining normal 240 Hz timing.
                    let gap = time - previous;
                    elapsed += if gap < 0.002 { SAMPLE_INTERVAL } else { gap };
                    distance += movement;
                    previous = time;
                }
                let estimate = distance / elapsed.max(SAMPLE_INTERVAL) as f32;
                if estimate.is_finite() {
                    velocity = estimate;
                }
            }
            self.tracking = false;
            let split_stop =
                (delta.x == 0.0 && delta.y != 0.0 && self.samples.iter().any(|(_, d)| d.x != 0.0))
                    || (delta.y == 0.0
                        && delta.x != 0.0
                        && self.samples.iter().any(|(_, d)| d.y != 0.0));
            self.samples.clear();
            // Only a split stop retains a sample outside active tracking.
            // The other axis can resume even if the coast has already stopped.
            if split_stop {
                self.samples.push_back((now, delta));
            }
            if velocity != Vec2::ZERO {
                self.coast = Some(Coast {
                    last_step: now,
                    velocity,
                });
            }
        }
    }

    pub(crate) fn is_coasting(&self) -> bool {
        self.coast.is_some()
    }

    pub(crate) fn step(&mut self, now: f64, style: KineticScrollStyle, events: &mut Vec<Event>) {
        // A direct movement must reset egui's edge bounce before momentum starts.
        if events.iter().any(|e| {
            matches!(
                e,
                Event::MouseWheel {
                    source: MouseWheelSource::WaylandFinger,
                    ..
                }
            )
        }) {
            return;
        }
        let Some(coast) = &mut self.coast else { return };
        if style.decay_time <= 0.0 {
            self.coast = None;
            return;
        }
        // At a zero cutoff, subnormal velocities can round back to themselves forever.
        let style = KineticScrollStyle {
            stop_distance: style.stop_distance.max(f32::EPSILON),
            ..style
        };
        let dt = (now - coast.last_step) as f32;
        let delta = egui::vec2(
            style
                .coast_step(&mut coast.velocity.x, dt)
                .unwrap_or_default(),
            style
                .coast_step(&mut coast.velocity.y, dt)
                .unwrap_or_default(),
        );
        coast.last_step = now;
        if delta != Vec2::ZERO {
            events.push(movement(delta, MouseWheelSource::WaylandMomentum));
        }
        if coast.velocity == Vec2::ZERO {
            self.coast = None;
        }
    }

    pub(crate) fn interrupt(&mut self, keep_gesture: bool) {
        if !keep_gesture {
            self.tracking = false;
            self.samples.clear();
        }
        self.coast = None;
    }
}

fn movement(delta: Vec2, source: MouseWheelSource) -> Event {
    Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta,
        phase: TouchPhase::Move,
        source,
        modifiers: Modifiers::NONE,
    }
}

/// Whether to preserve a finger gesture when an event interrupts coasting.
pub(crate) fn keep_gesture_on_interrupt(event: &WindowEvent) -> Option<bool> {
    match event {
        WindowEvent::KeyboardInput { .. }
        | WindowEvent::ModifiersChanged(_)
        | WindowEvent::Ime(Ime::Commit(_))
        | WindowEvent::MouseInput { .. } => Some(true),
        WindowEvent::CursorMoved { .. }
        | WindowEvent::CursorLeft { .. }
        | WindowEvent::Focused(false)
        | WindowEvent::Occluded(true)
        | WindowEvent::Touch(Touch {
            phase: WinitTouchPhase::Started,
            ..
        }) => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, RawInput, vec2};

    #[derive(Default)]
    struct Fixture {
        ctx: Context,
        scroll: WaylandScroll,
        events: Vec<Event>,
    }

    impl Fixture {
        fn pixel(&mut self, time: f64, phase: TouchPhase, y: f32) {
            self.scroll.on_scroll(
                time,
                MouseWheelUnit::Point,
                vec2(0.0, y),
                phase,
                Modifiers::NONE,
                &mut self.events,
            );
        }

        fn frame(&mut self, time: f64) -> (Vec2, f32, Option<MouseWheelSource>) {
            self.scroll
                .step(time, KineticScrollStyle::default(), &mut self.events);
            let input = RawInput {
                time: Some(time),
                events: std::mem::take(&mut self.events),
                ..Default::default()
            };
            let mut result = None;
            self.ctx
                .run_ui(input, |ui| {
                    result.get_or_insert_with(|| {
                        ui.input(|i| (i.smooth_scroll_delta(), i.zoom_delta(), i.scroll_source()))
                    });
                })
                .drop_without_applying_deltas();
            result.unwrap()
        }
    }

    #[test]
    fn wheel_and_zoom_match_a_standalone_wheel_through_the_entire_easing_tail() {
        for (unit, modifiers) in [
            (MouseWheelUnit::Line, Modifiers::NONE),
            (MouseWheelUnit::Line, Modifiers::CTRL),
            (MouseWheelUnit::Point, Modifiers::CTRL),
            (MouseWheelUnit::Line, Modifiers::SHIFT),
        ] {
            let mut mixed = Fixture::default();
            let mut wheel = Fixture::default();
            mixed.pixel(0.0, TouchPhase::Start, -2.0);
            mixed.pixel(0.01, TouchPhase::Move, -3.0);
            mixed.pixel(0.02, TouchPhase::End, -5.0);
            assert!(mixed.scroll.is_coasting());
            if modifiers != Modifiers::NONE {
                let change = WindowEvent::ModifiersChanged(Default::default());
                mixed
                    .scroll
                    .interrupt(keep_gesture_on_interrupt(&change).unwrap());
            }
            let delta = vec2(0.0, -1.0);
            mixed.scroll.on_scroll(
                0.025,
                unit,
                delta,
                TouchPhase::Move,
                modifiers,
                &mut mixed.events,
            );
            wheel.events.push(Event::MouseWheel {
                unit,
                delta,
                phase: TouchPhase::Move,
                source: MouseWheelSource::Unknown,
                modifiers,
            });
            assert!(!mixed.scroll.is_coasting());
            for frame in 0..40 {
                let time = 0.03 + f64::from(frame) * 0.016;
                let (scroll, zoom, _) = mixed.frame(time);
                let (expected, expected_zoom, _) = wheel.frame(time);
                let fingers = if frame == 0 {
                    vec2(0.0, -40.0)
                } else {
                    Vec2::ZERO
                };
                assert!(
                    (scroll - expected - fingers).length() < 0.001,
                    "frame {frame}: {scroll:?}"
                );
                assert!((zoom - expected_zoom).abs() < 0.00001);
                if frame == 1 && unit == MouseWheelUnit::Line {
                    if modifiers.ctrl {
                        assert!(zoom < 1.0);
                    } else {
                        assert!(scroll.length() > 0.0);
                    }
                }
            }
        }
    }

    #[test]
    fn queued_flick_defers_only_momentum_and_preserves_elapsed_time_and_speed() {
        let flick = |y: f32| {
            let mut f = Fixture::default();
            f.pixel(0.0, TouchPhase::Start, y);
            f.pixel(0.01, TouchPhase::Move, y);
            f.pixel(0.02, TouchPhase::End, 0.0);
            f.pixel(0.03, TouchPhase::End, 0.0);
            assert_eq!(
                f.frame(0.04),
                (vec2(0.0, y * 8.0), 1.0, Some(MouseWheelSource::Unknown))
            );
            let (delta, _, source) = f.frame(0.08);
            assert_eq!(source, Some(MouseWheelSource::Momentum));
            let decay = KineticScrollStyle::default().decay_time;
            let expected = y * 4.0 / 0.01 * decay * (1.0 - (-0.06 / decay).exp());
            assert!((delta.y - expected).abs() < 0.01);
            assert!(delta.y < f.frame(0.09).0.y);
            delta.y
        };
        assert!((flick(-30.0) / flick(-15.0) - 2.0).abs() < 0.001);
    }

    #[test]
    fn release_combines_with_replacement_and_survives_interruption() {
        for event in [
            WindowEvent::Ime(Ime::Commit("あ".to_owned())),
            WindowEvent::MouseInput {
                device_id: winit::event::DeviceId::dummy(),
                state: winit::event::ElementState::Pressed,
                button: winit::event::MouseButton::Left,
            },
        ] {
            let mut f = Fixture::default();
            let keep = keep_gesture_on_interrupt(&event).unwrap();
            f.pixel(0.0, TouchPhase::Start, 2.0);
            f.scroll.interrupt(keep);
            f.pixel(0.01, TouchPhase::End, 5.0);
            assert!(f.scroll.is_coasting());
            f.scroll.interrupt(keep);
            assert!(!f.scroll.is_coasting());
            f.pixel(0.02, TouchPhase::Start, -5.0);
            assert_eq!(f.frame(0.03).0, vec2(0.0, 8.0));
            assert_eq!(f.frame(0.04).0, Vec2::ZERO);
            f.pixel(0.25, TouchPhase::Move, -10.0);
            f.pixel(0.35, TouchPhase::End, 0.0);
            assert_eq!(f.frame(0.36).0, vec2(0.0, -40.0));
            assert!(!f.scroll.is_coasting());
        }
    }

    #[test]
    fn wheel_to_finger_transition_and_touchscreen_interruption() {
        let mut f = Fixture::default();
        f.pixel(0.0, TouchPhase::Move, -1.0);
        assert_eq!(f.frame(0.01).0.y, -1.0);
        f.scroll.on_scroll(
            0.02,
            MouseWheelUnit::Line,
            vec2(0.0, -1.0),
            TouchPhase::Move,
            Modifiers::NONE,
            &mut f.events,
        );
        f.frame(0.03);
        f.pixel(0.5, TouchPhase::Move, 5.0);
        f.pixel(0.51, TouchPhase::Move, 5.0);
        f.pixel(0.52, TouchPhase::End, 0.0);
        assert!(f.scroll.is_coasting());
        let touch = WindowEvent::Touch(Touch {
            device_id: winit::event::DeviceId::dummy(),
            phase: WinitTouchPhase::Started,
            location: winit::dpi::PhysicalPosition::new(0.0, 0.0),
            force: None,
            id: 0,
        });
        f.scroll
            .interrupt(keep_gesture_on_interrupt(&touch).unwrap());
        assert!(!f.scroll.is_coasting());
        assert!(f.frame(0.53).0.y > 0.0);
    }

    #[test]
    fn queued_burst_preserves_distance_without_multiplying_release_speed() {
        let flick = |spacing: f64| {
            let mut f = Fixture::default();
            f.pixel(0.0, TouchPhase::Start, -2.0);
            for n in 1..=5 {
                f.pixel(f64::from(n) * spacing, TouchPhase::Move, -2.0);
            }
            let last = 5.0 * spacing + spacing.max(0.001);
            f.pixel(last, TouchPhase::Move, -2.0);
            f.pixel(last + 0.001, TouchPhase::End, 0.0);
            assert_eq!(f.frame(last + 0.002).0, vec2(0.0, -56.0));
            f.frame(last + 0.017).0.y
        };
        let normal = flick(0.008);
        assert!(normal < 0.0);
        assert!((flick(0.00001) - normal).abs() < 0.001);
        assert!((flick(0.0) - normal).abs() < 0.001);
    }

    #[test]
    fn modified_moves_after_a_notch_allow_finger_resume_or_zoom_end() {
        for resume in [true, false] {
            let mut f = Fixture::default();
            for (time, unit, modifiers) in [
                (0.0, MouseWheelUnit::Line, Modifiers::NONE),
                (0.01, MouseWheelUnit::Point, Modifiers::CTRL),
                (0.02, MouseWheelUnit::Point, Modifiers::CTRL),
            ] {
                f.scroll.on_scroll(
                    time,
                    unit,
                    vec2(0.0, -1.0),
                    TouchPhase::Move,
                    modifiers,
                    &mut f.events,
                );
            }
            f.frame(0.025);
            if resume {
                f.pixel(0.03, TouchPhase::Move, -2.0);
                f.pixel(0.04, TouchPhase::Move, -3.0);
            }
            f.pixel(0.05, TouchPhase::End, 0.0);
            if resume {
                assert_eq!(f.frame(0.06).0, vec2(0.0, -20.0));
                assert_eq!(f.frame(0.07).2, Some(MouseWheelSource::Momentum));
            } else {
                assert!(matches!(
                    f.events.as_slice(),
                    [Event::MouseWheel {
                        phase: TouchPhase::End,
                        ..
                    }]
                ));
                assert!(!f.scroll.is_coasting());
            }
        }
    }

    #[test]
    fn split_axis_stop_only_continues_recent_same_direction_motion() {
        let split = |end_delta| {
            let mut f = Fixture::default();
            f.scroll.on_scroll(
                0.0,
                MouseWheelUnit::Point,
                vec2(2.0, -3.0),
                TouchPhase::Start,
                Modifiers::NONE,
                &mut f.events,
            );
            f.pixel(0.01, TouchPhase::End, end_delta);
            assert!(f.scroll.is_coasting());
            f.frame(0.012);
            f
        };
        let mut interrupted = split(-3.0);
        interrupted.scroll.interrupt(true);
        assert!(!interrupted.scroll.is_coasting());
        let mut finished = split(-0.0001);
        finished.frame(0.016);
        assert!(!finished.scroll.is_coasting());
        let mut cancelled = split(-3.0);
        cancelled.scroll.interrupt(false);
        for (mut f, start, y, continues) in [
            (split(-3.0), 0.02, -2.0, true),
            (interrupted, 0.02, -2.0, true),
            (finished, 0.02, -2.0, true),
            (cancelled, 0.02, -2.0, false),
            (split(-3.0), 0.02, 2.0, false),
            (split(-3.0), 0.2, -2.0, false),
        ] {
            f.pixel(start, TouchPhase::Start, y);
            f.pixel(start + 0.01, TouchPhase::End, 0.0);
            assert_eq!(f.frame(start + 0.015).0, vec2(0.0, y * 4.0));
            let (delta, _, source) = f.frame(start + 0.025);
            if continues {
                assert_eq!(source, Some(MouseWheelSource::Momentum));
                assert!(delta.y < 0.0 && delta.x == 0.0);
            } else {
                assert_eq!(delta, Vec2::ZERO);
            }
        }
    }

    #[test]
    fn ctrl_zoom_preserves_the_surrounding_finger_gesture() {
        let mut f = Fixture::default();
        let change = WindowEvent::ModifiersChanged(Default::default());
        let keep = keep_gesture_on_interrupt(&change).unwrap();
        f.pixel(0.0, TouchPhase::Start, -2.0);
        f.scroll.interrupt(keep);
        f.scroll.on_scroll(
            0.01,
            MouseWheelUnit::Point,
            vec2(0.0, 1.0),
            TouchPhase::Move,
            Modifiers::CTRL,
            &mut f.events,
        );
        let (delta, zoom, _) = f.frame(0.015);
        assert_eq!(delta, vec2(0.0, -8.0));
        assert!(zoom > 1.0);
        f.scroll.interrupt(keep);
        f.pixel(0.02, TouchPhase::Move, -3.0);
        f.pixel(0.03, TouchPhase::End, 0.0);
        assert_eq!(f.frame(0.04).0, vec2(0.0, -12.0));
        assert_eq!(f.frame(0.05).2, Some(MouseWheelSource::Momentum));
        f.scroll.interrupt(keep);
        assert!(!f.scroll.is_coasting());
    }

    #[test]
    fn zero_stop_distance_does_not_leave_a_stalled_coast() {
        let mut f = Fixture::default();
        f.scroll.coast = Some(Coast {
            last_step: 0.0,
            velocity: vec2(0.0, 1000.0),
        });
        let style = KineticScrollStyle {
            decay_time: 0.5,
            stop_distance: 0.0,
            ..Default::default()
        };
        for frame in 1..=4000 {
            f.scroll
                .step(f64::from(frame) * 0.016, style, &mut f.events);
            f.events.clear();
            if !f.scroll.is_coasting() {
                return;
            }
        }
        panic!("zero cutoff kept requesting repaints after decay stalled");
    }

    #[test]
    fn final_coast_distance_is_delivered_even_if_velocity_reaches_zero() {
        let mut f = Fixture::default();
        f.scroll.coast = Some(Coast {
            last_step: 0.0,
            velocity: vec2(0.0, -2000.0),
        });
        f.scroll.step(
            0.2,
            KineticScrollStyle {
                decay_time: 0.001,
                ..Default::default()
            },
            &mut f.events,
        );
        assert!(!f.scroll.is_coasting());
        assert_eq!(f.frame(0.2).0, vec2(0.0, -2.0));
        assert_eq!(f.frame(0.21).2, None);
    }
}
