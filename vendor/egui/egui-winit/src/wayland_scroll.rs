//! Kinetic scrolling for Wayland pixel gestures that have a start and a stop.

use std::collections::VecDeque;

use egui::{
    Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, Vec2, style::KineticScrollStyle,
};
use winit::event::{Ime, Touch, TouchPhase as WinitTouchPhase, WindowEvent};

const SAMPLE_WINDOW: f64 = 0.080;
const MAX_SAMPLES: usize = 8;
// GTK 3 divides Wayland axis values by 10; Firefox's pixel-mode gain is 40.
const FINGER_SCROLL_GAIN: f32 = 4.0;

#[derive(Default)]
pub(crate) struct WaylandScroll {
    tracking: bool,
    after_discrete_wheel: bool,
    samples: VecDeque<(f64, Vec2)>,
    pending_release_delta: Vec2,
    pending_release_end: bool,
    newer_wheel_action: bool,
    coast: Option<Coast>,
}

struct Coast {
    last_step: f64,
    velocity: Vec2,
}

impl WaylandScroll {
    pub(crate) fn is_tracking(&self) -> bool {
        self.tracking
    }

    pub(crate) fn note_untracked_scroll(&mut self, unit: MouseWheelUnit, phase: TouchPhase) {
        self.after_discrete_wheel = unit == MouseWheelUnit::Line && phase == TouchPhase::Move;
        if matches!(phase, TouchPhase::Start | TouchPhase::Move) {
            self.newer_wheel_action = true;
            self.pending_release_end = false;
        }
    }

    /// Scale a finger gesture's delta, or keep the wheel action open by swallowing its stop.
    pub(crate) fn update(&mut self, phase: TouchPhase, now: f64, delta: Vec2) -> Option<Vec2> {
        // winit leaves its pointer phase at Moved after a wheel notch, so the first
        // pixel Move after a Line Move can be the start of a finger gesture.
        let after_discrete_wheel = std::mem::take(&mut self.after_discrete_wheel);
        if phase == TouchPhase::Start || (after_discrete_wheel && phase == TouchPhase::Move) {
            self.tracking = true;
            self.samples.clear();
            self.coast = None;
            self.pending_release_end = false;
            self.newer_wheel_action = false;
        }
        let delta = if self.tracking {
            delta * FINGER_SCROLL_GAIN
        } else {
            delta
        };
        if self.tracking && delta != Vec2::ZERO && delta.is_finite() {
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
                && last > first
                && now - last <= SAMPLE_WINDOW / 2.0
            {
                // The first sample's delta happened before the measured interval.
                let distance = self
                    .samples
                    .iter()
                    .skip(1)
                    .fold(Vec2::ZERO, |distance, (_, delta)| distance + *delta);
                let estimate = distance / (last - first).max(0.008) as f32;
                if estimate.is_finite() {
                    velocity = estimate;
                }
            }
            if self.tracking && (velocity != Vec2::ZERO || delta != Vec2::ZERO) && delta.is_finite()
            {
                self.pending_release_delta += delta;
                self.coast = Some(Coast {
                    last_step: now,
                    velocity,
                });
            }
            self.tracking = false;
            self.samples.clear();
            return self.coast.is_none().then_some(delta);
        }
        if phase == TouchPhase::Cancel {
            self.interrupt(false);
        }
        Some(delta)
    }

    pub(crate) fn has_pending_motion(&self) -> bool {
        self.coast.is_some() || self.pending_release_delta != Vec2::ZERO || self.pending_release_end
    }

    pub(crate) fn step(
        &mut self,
        now: f64,
        style: KineticScrollStyle,
        direct_scroll_queued: bool,
        modified_scroll_queued: bool,
    ) -> Option<(Vec2, TouchPhase, MouseWheelSource)> {
        // A queued modified scroll event (e.g. Ctrl+wheel for zoom) must keep its
        // modifier context. Defer all release/coast events to a later frame.
        if modified_scroll_queued {
            return None;
        }

        // Pending release movement is physical, not momentum. Deliver it in the
        // same frame as direct finger movement so deltas combine correctly (e.g.
        // an outward release and an inward flick at a boundary cancel out).
        let delta = std::mem::take(&mut self.pending_release_delta);
        if delta != Vec2::ZERO {
            // egui clears movement on End or Cancel. Schedule a closing End on
            // the next step unless a newer wheel action, a queued direct finger
            // gesture, or an active coast has superseded it.
            let newer_wheel_action = std::mem::take(&mut self.newer_wheel_action);
            if !self.tracking
                && !newer_wheel_action
                && !direct_scroll_queued
                && !self
                    .coast
                    .as_ref()
                    .is_some_and(|coast| coast.velocity != Vec2::ZERO)
            {
                self.coast = None;
                self.pending_release_end = true;
            }
            return Some((delta, TouchPhase::Move, MouseWheelSource::Unknown));
        }
        self.newer_wheel_action = false;

        // Direct finger events and momentum in one frame make egui treat the last
        // event's source as authoritative, which can discard an inward flick.
        if direct_scroll_queued {
            return None;
        }

        if self.pending_release_end {
            self.pending_release_end = false;
            return Some((Vec2::ZERO, TouchPhase::End, MouseWheelSource::Momentum));
        }

        let mut coast = self.coast.take()?;
        let dt = (now - coast.last_step) as f32;
        let delta = egui::vec2(
            style.coast_step(&mut coast.velocity.x, dt),
            style.coast_step(&mut coast.velocity.y, dt),
        );
        if coast.velocity == Vec2::ZERO && delta == Vec2::ZERO {
            return Some((Vec2::ZERO, TouchPhase::End, MouseWheelSource::Momentum));
        }
        // If velocity reached zero this frame, emit its last movement before End.
        coast.last_step = now;
        self.coast = Some(coast);
        Some((delta, TouchPhase::Move, MouseWheelSource::Momentum))
    }

    pub(crate) fn interrupt(&mut self, keep_gesture: bool) -> bool {
        if !keep_gesture {
            self.tracking = false;
            self.samples.clear();
        }
        self.coast.take().is_some()
    }
}

/// Whether to preserve a finger gesture when an event interrupts coasting.
pub(crate) fn keep_gesture_on_interrupt(event: &WindowEvent) -> Option<bool> {
    match event {
        WindowEvent::KeyboardInput { .. }
        | WindowEvent::Ime(Ime::Commit(_))
        | WindowEvent::MouseInput { .. } => Some(true),
        WindowEvent::CursorMoved { .. }
        | WindowEvent::CursorLeft { .. }
        | WindowEvent::Focused(false)
        | WindowEvent::Occluded(true)
        | WindowEvent::Touch(Touch {
            phase: WinitTouchPhase::Started,
            ..
        })
        | WindowEvent::ModifiersChanged(_) => Some(false),
        _ => None,
    }
}

pub(crate) fn has_queued_direct_scroll(events: &[Event]) -> bool {
    events.iter().any(|event| {
        matches!(
            event,
            Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                phase: TouchPhase::Start | TouchPhase::Move,
                source: MouseWheelSource::Unknown,
                ..
            }
        )
    })
}

pub(crate) fn has_queued_modified_scroll(events: &[Event]) -> bool {
    events.iter().any(|event| {
        matches!(
            event,
            Event::MouseWheel {
                modifiers,
                ..
            } if *modifiers != Modifiers::NONE
        )
    })
}

pub(crate) fn push_direct_scroll(
    events: &mut Vec<Event>,
    phase: TouchPhase,
    delta: Vec2,
    source: MouseWheelSource,
) {
    let wheel = |phase, delta| Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta,
        phase,
        source,
        modifiers: Modifiers::NONE,
    };

    if phase == TouchPhase::Move || phase == TouchPhase::Start && delta != Vec2::ZERO {
        // egui times out Unknown gestures. Refresh its phase without restarting sample tracking.
        events.push(wheel(TouchPhase::Start, Vec2::ZERO));
        events.push(wheel(TouchPhase::Move, delta));
    } else {
        events.push(wheel(phase, delta));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::{
        dpi::PhysicalPosition,
        event::{DeviceId, ElementState, MouseButton},
    };

    #[test]
    fn a_flick_scales_and_coasts_but_an_unphased_wheel_is_unchanged() {
        let mut scroll = WaylandScroll::default();
        let delta = egui::vec2(0.0, -5.0);
        assert_eq!(scroll.update(TouchPhase::Move, 0.0, delta), Some(delta));
        assert!(scroll.update(TouchPhase::End, 0.01, Vec2::ZERO).is_some());

        assert!(scroll.update(TouchPhase::Start, 0.10, delta).is_some());
        assert!(scroll.update(TouchPhase::Move, 0.11, delta).is_some());
        assert!(scroll.update(TouchPhase::End, 0.20, Vec2::ZERO).is_some());

        let start = scroll.update(TouchPhase::Start, 0.30, delta).unwrap();
        let moved = scroll.update(TouchPhase::Move, 0.31, delta).unwrap();
        assert_eq!(start, delta * 4.0);
        assert_eq!(moved, start);
        assert!(scroll.update(TouchPhase::End, 0.32, Vec2::ZERO).is_none());
        let style = KineticScrollStyle::default();
        let first = scroll.step(0.33, style, false, false).unwrap().0;
        let next = scroll.step(0.34, style, false, false).unwrap().0;
        let mut release_speed = moved.y / 0.01;
        assert!((first.y - style.coast_step(&mut release_speed, 0.01)).abs() < 0.001);
        assert!(first.y < next.y && next.y < 0.0);
        assert!(scroll.interrupt(false));
        assert!(scroll.step(0.35, style, false, false).is_none());
    }

    #[test]
    fn a_touchpad_flick_after_a_wheel_notch_does_not_need_a_start_event() {
        let mut scroll = WaylandScroll::default();
        let delta = egui::vec2(0.0, -5.0);
        scroll.note_untracked_scroll(MouseWheelUnit::Line, TouchPhase::Move);
        assert!(!scroll.interrupt(false));

        assert_eq!(
            scroll.update(TouchPhase::Move, 0.0, delta),
            Some(delta * FINGER_SCROLL_GAIN)
        );
        assert_eq!(
            scroll.update(TouchPhase::Move, 0.01, delta),
            Some(delta * FINGER_SCROLL_GAIN)
        );
        assert!(scroll.update(TouchPhase::End, 0.02, Vec2::ZERO).is_none());
        let (movement, phase, _) = scroll
            .step(0.03, KineticScrollStyle::default(), false, false)
            .unwrap();
        assert_eq!(phase, TouchPhase::Move);
        assert!(movement.y < 0.0);
    }

    #[test]
    fn clicks_and_committed_text_stop_coasting_without_interrupting_a_finger_gesture() {
        let preedit = WindowEvent::Ime(Ime::Preedit("a".to_owned(), None));
        assert!(keep_gesture_on_interrupt(&preedit).is_none());
        for event in [
            WindowEvent::Ime(Ime::Commit("あ".to_owned())),
            WindowEvent::MouseInput {
                device_id: DeviceId::dummy(),
                state: ElementState::Pressed,
                button: MouseButton::Left,
            },
        ] {
            let mut scroll = WaylandScroll::default();
            let delta = egui::vec2(0.0, -5.0);
            let keep_gesture = keep_gesture_on_interrupt(&event).unwrap();
            let start = scroll.update(TouchPhase::Start, 0.0, delta);
            assert!(!scroll.interrupt(keep_gesture));
            assert_eq!(scroll.update(TouchPhase::Move, 0.01, delta), start);
            assert!(scroll.update(TouchPhase::End, 0.02, Vec2::ZERO).is_none());
            assert!(scroll.interrupt(keep_gesture));
            assert!(
                scroll
                    .step(0.03, KineticScrollStyle::default(), false, false)
                    .is_none()
            );
        }
    }

    #[test]
    fn touchscreen_press_stops_an_active_coast() {
        let mut scroll = WaylandScroll {
            coast: Some(Coast {
                last_step: 0.0,
                velocity: egui::vec2(0.0, -100.0),
            }),
            ..Default::default()
        };
        let event = WindowEvent::Touch(Touch {
            device_id: DeviceId::dummy(),
            phase: WinitTouchPhase::Started,
            location: PhysicalPosition::new(0.0, 0.0),
            force: None,
            id: 0,
        });
        let keep_gesture = keep_gesture_on_interrupt(&event).unwrap();
        assert!(scroll.interrupt(keep_gesture));
        assert!(
            scroll
                .step(0.01, KineticScrollStyle::default(), false, false)
                .is_none()
        );
    }

    #[test]
    fn final_coast_distance_is_delivered_before_end() {
        let velocity = egui::vec2(0.0, -2_000.0);
        let mut scroll = WaylandScroll {
            coast: Some(Coast {
                last_step: 0.0,
                velocity,
            }),
            ..Default::default()
        };
        let style = KineticScrollStyle {
            decay_time: 0.001,
            ..Default::default()
        };
        let remaining_distance = velocity * style.decay_time;
        assert_eq!(
            scroll.step(0.20, style, false, false),
            Some((
                remaining_distance,
                TouchPhase::Move,
                MouseWheelSource::Momentum
            ))
        );
        assert_eq!(
            scroll.step(0.21, style, false, false),
            Some((Vec2::ZERO, TouchPhase::End, MouseWheelSource::Momentum))
        );
        assert!(scroll.step(0.22, style, false, false).is_none());
    }

    #[test]
    fn movement_bundled_with_release_is_sent_before_momentum_or_end() {
        let delta = egui::vec2(0.0, -5.0);
        let style = KineticScrollStyle::default();
        for (start_delta, next_phase) in [(delta, TouchPhase::Move), (Vec2::ZERO, TouchPhase::End)]
        {
            let mut scroll = WaylandScroll::default();
            assert!(scroll.update(TouchPhase::Start, 0.0, start_delta).is_some());
            assert!(scroll.update(TouchPhase::End, 0.01, delta).is_none());
            assert_eq!(
                scroll.step(0.02, style, false, false),
                Some((
                    delta * FINGER_SCROLL_GAIN,
                    TouchPhase::Move,
                    MouseWheelSource::Unknown
                ))
            );
            let (_, phase, source) = scroll.step(0.03, style, false, false).unwrap();
            assert_eq!(phase, next_phase);
            assert_eq!(source, MouseWheelSource::Momentum);
        }
    }

    #[test]
    fn pending_release_movement_survives_cancellation_and_gesture_replacement() {
        let delta = egui::vec2(0.0, -5.0);
        let style = KineticScrollStyle::default();
        for interruption in [TouchPhase::Cancel, TouchPhase::Start] {
            let mut scroll = WaylandScroll::default();
            assert!(scroll.update(TouchPhase::Start, 0.0, delta).is_some());
            assert!(scroll.update(TouchPhase::End, 0.01, delta).is_none());
            let mut input = egui::RawInput::default();
            if interruption == TouchPhase::Cancel {
                assert!(scroll.interrupt(true));
            } else {
                assert!(scroll.update(TouchPhase::Start, 0.02, Vec2::ZERO).is_some());
            }
            push_direct_scroll(
                &mut input.events,
                interruption,
                Vec2::ZERO,
                MouseWheelSource::Unknown,
            );
            let (movement, phase, source) = scroll.step(0.03, style, false, false).unwrap();
            push_direct_scroll(&mut input.events, phase, movement, source);
            egui::Context::default()
                .run_ui(input, |ui| {
                    assert_eq!(
                        ui.input(|input| input.smooth_scroll_delta()),
                        delta * FINGER_SCROLL_GAIN
                    );
                })
                .drop_without_applying_deltas();
            if interruption == TouchPhase::Cancel {
                assert_eq!(
                    scroll.step(0.04, style, false, false),
                    Some((Vec2::ZERO, TouchPhase::End, MouseWheelSource::Momentum))
                );
            }
            assert!(scroll.step(0.05, style, false, false).is_none());
        }
    }

    #[test]
    fn queued_direct_scroll_defers_momentum_without_discarding_its_time() {
        let delta = egui::vec2(0.0, -5.0);
        let style = KineticScrollStyle::default();
        let mut scroll = WaylandScroll::default();
        assert!(scroll.update(TouchPhase::Start, 0.0, delta).is_some());
        assert!(scroll.update(TouchPhase::Move, 0.01, delta).is_some());
        assert!(scroll.update(TouchPhase::End, 0.02, Vec2::ZERO).is_none());
        assert!(scroll.has_pending_motion());

        let mut queued = Vec::new();
        push_direct_scroll(
            &mut queued,
            TouchPhase::Move,
            delta * FINGER_SCROLL_GAIN,
            MouseWheelSource::Unknown,
        );
        assert!(has_queued_direct_scroll(&queued));
        assert_eq!(scroll.step(0.04, style, true, false), None);

        let mut velocity = delta.y * FINGER_SCROLL_GAIN / 0.01;
        let expected_delta = style.coast_step(&mut velocity, 0.06);
        let (movement, phase, source) = scroll.step(0.08, style, false, false).unwrap();
        assert_eq!(phase, TouchPhase::Move);
        assert_eq!(source, MouseWheelSource::Momentum);
        assert!((movement.y - expected_delta).abs() < 0.001);
    }

    #[test]
    fn newer_line_wheel_action_survives_release_movement() {
        let ctx = egui::Context::default();
        let style = KineticScrollStyle::default();
        let gesture = egui::vec2(0.0, -5.0);
        let line_delta = egui::vec2(0.0, -1.0);
        let mut scroll = WaylandScroll::default();
        assert!(scroll.update(TouchPhase::Start, 0.0, gesture).is_some());
        assert!(scroll.update(TouchPhase::Move, 0.01, gesture).is_some());
        assert!(scroll.update(TouchPhase::End, 0.02, gesture).is_none());

        scroll.note_untracked_scroll(MouseWheelUnit::Line, TouchPhase::Move);
        let mut events = Vec::new();
        if scroll.interrupt(false) {
            push_direct_scroll(
                &mut events,
                TouchPhase::Cancel,
                Vec2::ZERO,
                MouseWheelSource::Momentum,
            );
        }
        events.push(Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: line_delta,
            phase: TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        });

        let mut total = Vec2::ZERO;
        let mut release = Vec2::ZERO;
        let mut time = 0.03;
        for frame in 0..80 {
            if frame == 0 {
                let queued_direct = has_queued_direct_scroll(&events);
                let (delta, phase, source) =
                    scroll.step(time, style, queued_direct, false).unwrap();
                release = delta;
                push_direct_scroll(&mut events, phase, delta, source);
            } else if let Some((delta, phase, source)) =
                scroll.step(time, style, has_queued_direct_scroll(&events), false)
            {
                push_direct_scroll(&mut events, phase, delta, source);
            }
            let input = egui::RawInput {
                time: Some(time),
                events: std::mem::take(&mut events),
                ..Default::default()
            };
            let mut frame_delta = None;
            ctx.run_ui(input, |ui| {
                if frame_delta.is_none() {
                    frame_delta = Some(ui.input(|input| input.smooth_scroll_delta()));
                }
            })
            .drop_without_applying_deltas();
            total += frame_delta.unwrap_or_default();
            time += 0.016;
        }

        assert_eq!(release, gesture * FINGER_SCROLL_GAIN);
        let line_speed = ctx.options(|options| options.input_options.line_scroll_speed);
        let expected = release + line_delta * line_speed;
        assert!(
            (total - expected).length() < 0.01,
            "got {total:?}, expected {expected:?}"
        );
    }

    #[test]
    fn resumed_finger_scroll_and_momentum_are_direct_after_an_input_timeout() {
        let ctx = egui::Context::default();
        let delta = egui::vec2(0.0, -20.0);
        for (time, phase, source, expected) in [
            (
                0.0,
                TouchPhase::Start,
                MouseWheelSource::Unknown,
                Vec2::ZERO,
            ),
            (0.2, TouchPhase::Move, MouseWheelSource::Unknown, delta),
            (0.4, TouchPhase::Move, MouseWheelSource::Momentum, delta),
        ] {
            let mut input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            push_direct_scroll(&mut input.events, phase, expected, source);
            ctx.run_ui(input, |ui| {
                assert_eq!(ui.input(|input| input.smooth_scroll_delta()), expected);
            })
            .drop_without_applying_deltas();
        }
    }

    #[test]
    fn faster_flicks_start_a_proportionally_faster_coast() {
        let first_coast_delta = |movement| {
            let mut scroll = WaylandScroll::default();
            let delta = egui::vec2(0.0, movement);
            assert!(scroll.update(TouchPhase::Start, 0.0, delta).is_some());
            assert!(scroll.update(TouchPhase::Move, 0.01, delta).is_some());
            assert!(scroll.update(TouchPhase::End, 0.02, Vec2::ZERO).is_none());
            scroll
                .step(0.03, KineticScrollStyle::default(), false, false)
                .unwrap()
                .0
                .y
        };

        assert!((first_coast_delta(-30.0) / first_coast_delta(-15.0) - 2.0).abs() < 0.001);
    }

    #[test]
    fn pending_release_movement_is_not_deferred_by_queued_direct_scroll() {
        let ctx = egui::Context::default();
        let style = KineticScrollStyle::default();
        let old_release = egui::vec2(0.0, 20.0);
        let new_gesture = egui::vec2(0.0, -20.0);
        let mut scroll = WaylandScroll::default();
        assert!(
            scroll
                .update(TouchPhase::Start, 0.0, old_release / FINGER_SCROLL_GAIN)
                .is_some()
        );
        assert!(
            scroll
                .update(TouchPhase::End, 0.01, old_release / FINGER_SCROLL_GAIN)
                .is_none()
        );

        let mut input = egui::RawInput {
            time: Some(0.02),
            ..Default::default()
        };
        push_direct_scroll(
            &mut input.events,
            TouchPhase::Move,
            new_gesture,
            MouseWheelSource::Unknown,
        );
        assert!(has_queued_direct_scroll(&input.events));

        // Even though direct scroll is queued, the physical release movement is
        // delivered now; only momentum is deferred.
        let (movement, phase, source) = scroll.step(0.02, style, true, false).unwrap();
        assert_eq!(movement, old_release);
        assert_eq!(phase, TouchPhase::Move);
        assert_eq!(source, MouseWheelSource::Unknown);
        push_direct_scroll(&mut input.events, phase, movement, source);

        let mut total = Vec2::ZERO;
        ctx.run_ui(input, |ui| {
            total = ui.input(|input| input.smooth_scroll_delta());
        })
        .drop_without_applying_deltas();
        assert!(
            total.length() < 0.01,
            "expected cancelling deltas, got {total:?}"
        );

        // Momentum from the old gesture is deferred to a later frame.
        assert!(scroll.has_pending_motion());
    }

    #[test]
    fn queued_direct_scroll_survives_coast_interrupt() {
        let ctx = egui::Context::default();
        let delta = egui::vec2(0.0, -10.0);
        let mut scroll = WaylandScroll::default();
        assert!(
            scroll
                .update(TouchPhase::Start, 0.0, delta / FINGER_SCROLL_GAIN)
                .is_some()
        );
        assert!(
            scroll
                .update(TouchPhase::Move, 0.01, delta / FINGER_SCROLL_GAIN)
                .is_some()
        );
        assert!(scroll.update(TouchPhase::End, 0.02, Vec2::ZERO).is_none());

        let mut input = egui::RawInput {
            time: Some(0.03),
            ..Default::default()
        };
        push_direct_scroll(
            &mut input.events,
            TouchPhase::Move,
            delta,
            MouseWheelSource::Unknown,
        );
        assert!(has_queued_direct_scroll(&input.events));

        // A coast interrupt (e.g. key press) takes the coast, but the Cancel
        // that would normally follow is skipped because direct scroll is queued.
        assert!(scroll.interrupt(true));
        assert!(
            scroll
                .step(0.03, KineticScrollStyle::default(), true, false)
                .is_none()
        );

        let mut total = Vec2::ZERO;
        ctx.run_ui(input, |ui| {
            total = ui.input(|input| input.smooth_scroll_delta());
        })
        .drop_without_applying_deltas();
        assert_eq!(total, delta);
    }

    #[test]
    fn line_wheel_after_queued_finger_scroll_uses_wheel_smoothing() {
        let ctx = egui::Context::default();
        let gesture = egui::vec2(0.0, -5.0);
        let line_delta = egui::vec2(0.0, -1.0);
        let mut scroll = WaylandScroll::default();
        assert!(
            scroll
                .update(TouchPhase::Start, 0.0, gesture / FINGER_SCROLL_GAIN)
                .is_some()
        );
        assert!(
            scroll
                .update(TouchPhase::Move, 0.01, gesture / FINGER_SCROLL_GAIN)
                .is_some()
        );
        assert!(scroll.update(TouchPhase::End, 0.02, Vec2::ZERO).is_none());

        // Direct finger scroll is queued, and a line-wheel notch arrives in the
        // same frame. Cancel is suppressed, but the line wheel must still use
        // normal wheel easing rather than being treated as smooth/inertial input.
        let mut events = Vec::new();
        push_direct_scroll(
            &mut events,
            TouchPhase::Move,
            gesture,
            MouseWheelSource::Unknown,
        );
        assert!(has_queued_direct_scroll(&events));
        scroll.note_untracked_scroll(MouseWheelUnit::Line, TouchPhase::Move);
        assert!(scroll.interrupt(false));
        events.push(Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: line_delta,
            phase: TouchPhase::Move,
            source: MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        });

        let mut time = 0.03;
        let mut first_frame_delta = Vec2::ZERO;
        let mut total = Vec2::ZERO;
        for frame in 0..80 {
            if frame == 0 {
                let queued_direct = has_queued_direct_scroll(&events);
                if let Some((delta, phase, source)) =
                    scroll.step(time, KineticScrollStyle::default(), queued_direct, false)
                {
                    push_direct_scroll(&mut events, phase, delta, source);
                }
            } else if let Some((delta, phase, source)) = scroll.step(
                time,
                KineticScrollStyle::default(),
                has_queued_direct_scroll(&events),
                false,
            ) {
                push_direct_scroll(&mut events, phase, delta, source);
            }
            let input = egui::RawInput {
                time: Some(time),
                events: std::mem::take(&mut events),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                let delta = ui.input(|input| input.smooth_scroll_delta());
                if frame == 0 {
                    first_frame_delta = delta;
                }
                total += delta;
            })
            .drop_without_applying_deltas();
            time += 0.016;
        }

        // The finger movement was applied immediately. The line wheel should use
        // normal wheel easing, so it must not all land in the first frame.
        let line_speed = ctx.options(|options| options.input_options.line_scroll_speed);
        let full_line_delta = line_delta * line_speed;
        assert!(
            (total - (gesture + full_line_delta)).length() < 0.01,
            "got {total:?}"
        );
        assert!(
            (first_frame_delta - gesture).abs().max_elem() < full_line_delta.abs().max_elem(),
            "first frame {first_frame_delta:?} included the full line notch {full_line_delta:?}"
        );
    }

    #[test]
    fn pending_release_is_deferred_when_modified_scroll_is_queued() {
        let ctx = egui::Context::default();
        let release = egui::vec2(0.0, -10.0);
        let zoom_delta = egui::vec2(0.0, -2.0);
        let mut scroll = WaylandScroll::default();
        assert!(
            scroll
                .update(TouchPhase::Start, 0.0, release / FINGER_SCROLL_GAIN)
                .is_some()
        );
        assert!(
            scroll
                .update(TouchPhase::End, 0.01, release / FINGER_SCROLL_GAIN)
                .is_none()
        );

        let mut events = Vec::new();
        events.push(Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: zoom_delta,
            phase: TouchPhase::Move,
            source: MouseWheelSource::Trackpad,
            modifiers: Modifiers::CTRL,
        });
        assert!(has_queued_modified_scroll(&events));

        // The modified scroll must keep its zoom context, so the release is
        // deferred to the next frame even though no direct finger scroll is queued.
        assert!(
            scroll
                .step(0.02, KineticScrollStyle::default(), false, true)
                .is_none()
        );

        let mut zoom_factor = 1.0;
        let mut first_frame_smooth = Vec2::ZERO;
        ctx.run_ui(
            egui::RawInput {
                time: Some(0.02),
                events: std::mem::take(&mut events),
                ..Default::default()
            },
            |ui| {
                first_frame_smooth = ui.input(|input| input.smooth_scroll_delta());
                zoom_factor = ui.input(|input| input.zoom_delta());
            },
        )
        .drop_without_applying_deltas();
        assert_ne!(zoom_factor, 1.0, "Ctrl+wheel should zoom");
        assert_eq!(first_frame_smooth, Vec2::ZERO);

        // The release is delivered on the next frame, after the zoom context is gone.
        let (movement, phase, source) = scroll
            .step(0.03, KineticScrollStyle::default(), false, false)
            .unwrap();
        assert_eq!(movement, release);
        assert_eq!(phase, TouchPhase::Move);
        assert_eq!(source, MouseWheelSource::Unknown);
    }
}
