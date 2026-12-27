//! Local speaking detection for display rings and the outgoing notification; never gates or changes transmitted audio.
// ponytail: a -45 dBFS level threshold detects sound, not speech; use VAD if noise lights it up.
pub(crate) fn hold(energy: f32, previous: u8) -> u8 {
	if energy.is_finite() && energy > 960.0 * 0.000_031_623 {
		10 // 200 ms at the transport's 20 ms cadence.
	} else {
		previous.saturating_sub(1)
	}
}

/// Finite RMS level for the local preview meter, clamped to its display range.
pub(crate) fn level_db(frame: &[f32; 960]) -> f32 {
	let energy: f32 = frame
		.iter()
		.filter(|s| s.is_finite())
		.map(|s| s.clamp(-1.0, 1.0).powi(2))
		.sum();
	(10.0 * (energy / 960.0).max(1e-10).log10()).clamp(-100.0, 0.0)
}

/// Manual sensitivity with 3 dB hysteresis, 200 ms release and a 5 ms click-free ramp.
#[derive(Default)]
pub(crate) struct InputGate {
	remaining: u8,
	gain: f32,
}
impl InputGate {
	pub fn apply(&mut self, frame: &mut [f32; 960], threshold: Option<i16>) -> bool {
		let Some(threshold) = threshold else {
			self.gain = 1.0;
			self.remaining = 0;
			return true;
		};
		let closing = self.remaining > 0;
		let threshold = f32::from(threshold.clamp(-80, 0)) - if closing { 3.0 } else { 0.0 };
		if level_db(frame) > threshold {
			self.remaining = 10;
		} else {
			self.remaining = self.remaining.saturating_sub(1);
		}
		let open = self.remaining > 0;
		let audible = open || self.gain > 0.0;
		for sample in frame {
			self.gain = (self.gain + if open { 1.0 / 240.0 } else { -1.0 / 240.0 }).clamp(0.0, 1.0);
			*sample *= self.gain;
		}
		audible
	}
}

/// Voice WebSocket notification owed for the local microphone.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Announcement {
	Start,
	Stop,
}

/// Silence packets after the microphone stops mid-speech, draining the receivers.
const SILENCE_PACKETS: u8 = 5;

/// The local microphone's speaking notification, one 20 ms tick at a time. Other
/// participants keep the last notification until a new one arrives, so while frames keep
/// arriving it follows detected voice activity or held Push to Talk rather than their mere
/// presence: an open microphone, or a noise floor inside the sensitivity gate's 3 dB
/// release margin, keeps frames flowing in silence.
#[derive(Default)]
pub(crate) struct Speaking {
	set: bool,
	/// A microphone frame went out last tick.
	flowing: bool,
	silence: u8,
}
impl Speaking {
	/// A silence packet is owed this tick although no microphone frame is being sent.
	pub fn tail(&self) -> bool {
		self.silence > 0
	}
	/// Start of a tick with a microphone frame to transmit (`active`), the held local
	/// activity count and whether Push to Talk is held.
	pub fn tick(&mut self, active: bool, activity: u8, push_to_talk: bool) -> Option<Announcement> {
		let voiced = push_to_talk || activity > 0;
		if active && voiced && !self.set {
			self.set = true;
			return Some(Announcement::Start);
		}
		if !active && self.flowing && self.silence == 0 {
			self.silence = SILENCE_PACKETS;
		} else if active && !voiced && self.set && self.silence == 0 {
			self.set = false;
			return Some(Announcement::Stop);
		}
		None
	}
	/// The tick's packet went out. True when a silence tail just ended the notification.
	pub fn sent(&mut self, active: bool) -> bool {
		self.flowing = active;
		if active {
			self.silence = 0;
			return false;
		}
		self.silence = self.silence.saturating_sub(1);
		self.silence == 0 && std::mem::take(&mut self.set)
	}
}

pub(crate) fn hold_at(energy: f32, previous: u8, threshold: i16) -> u8 {
	if energy.is_finite()
		&& energy > 960.0 * 10.0_f32.powf(f32::from(threshold.clamp(-80, 0)) / 10.0)
	{
		10
	} else {
		previous.saturating_sub(1)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Notifications for one transport tick, which sends at most one packet.
	fn transport_tick(
		speaking: &mut Speaking,
		active: bool,
		activity: u8,
		held: bool,
	) -> Vec<Announcement> {
		let mut owed: Vec<Announcement> =
			speaking.tick(active, activity, held).into_iter().collect();
		if (active || speaking.tail()) && speaking.sent(active) {
			owed.push(Announcement::Stop);
		}
		owed
	}

	#[test]
	fn speaking_ends_while_an_open_microphone_keeps_sending() {
		// The notification used to follow the presence of microphone frames, so a
		// microphone without a sensitivity gate left other participants' rings lit.
		let mut speaking = Speaking::default();
		let mut owed = Vec::new();
		// Speech, the 200 ms activity hold, then silence.
		for activity in [10, 9, 2, 1, 0, 0, 0, 0, 0] {
			owed.extend(transport_tick(&mut speaking, true, activity, false));
		}
		// Held Push to Talk announces speaking in silence until it is released.
		for held in [true, true, false, false] {
			owed.extend(transport_tick(&mut speaking, true, 0, held));
		}
		// Muting afterwards still drains the silence tail, without another notification.
		for _ in 0..SILENCE_PACKETS {
			owed.extend(transport_tick(&mut speaking, false, 0, false));
		}
		assert!(!speaking.tail());
		owed.extend(transport_tick(&mut speaking, true, 10, false));
		assert_eq!(
			owed,
			[
				Announcement::Start,
				Announcement::Stop,
				Announcement::Start,
				Announcement::Stop,
				Announcement::Start,
			]
		);
	}

	#[test]
	fn capture_stopping_mid_speech_sends_five_silence_packets_first() {
		let mut speaking = Speaking::default();
		assert_eq!(
			transport_tick(&mut speaking, true, 10, false),
			[Announcement::Start]
		);
		// Mute, Push to Talk release, a closed sensitivity gate or a capture stall.
		let mut ended = Vec::new();
		for _ in 0..SILENCE_PACKETS {
			assert_eq!(speaking.tick(false, 0, false), None);
			assert!(speaking.tail());
			ended.push(speaking.sent(false));
		}
		assert_eq!(ended, [false, false, false, false, true]);
		// A drained tail must not re-arm itself.
		assert_eq!(speaking.tick(false, 0, false), None);
		assert!(!speaking.tail());
	}

	#[test]
	fn frames_resuming_mid_tail_cancel_it_without_a_notification() {
		let mut speaking = Speaking::default();
		assert_eq!(
			transport_tick(&mut speaking, true, 10, false),
			[Announcement::Start]
		);
		// Capture stalls two silence packets into the tail.
		for _ in 0..2 {
			assert!(transport_tick(&mut speaking, false, 0, false).is_empty());
		}
		assert!(speaking.tail());
		// Voiced frames resume before the tail drains: no Stop, no duplicate Start,
		// and the tail is cancelled rather than left to suppress the next Stop.
		assert!(transport_tick(&mut speaking, true, 10, false).is_empty());
		assert!(!speaking.tail());
		// A later capture stop still drains a full tail and only then stops.
		for _ in 0..SILENCE_PACKETS - 1 {
			assert!(transport_tick(&mut speaking, false, 0, false).is_empty());
		}
		assert_eq!(
			transport_tick(&mut speaking, false, 0, false),
			[Announcement::Stop]
		);
		// Silent frames resuming mid-tail likewise cancel it; the Stop follows on
		// the next tick, once the cleared tail no longer suppresses it.
		assert_eq!(
			transport_tick(&mut speaking, true, 10, false),
			[Announcement::Start]
		);
		for _ in 0..2 {
			assert!(transport_tick(&mut speaking, false, 0, false).is_empty());
		}
		assert!(transport_tick(&mut speaking, true, 0, false).is_empty());
		assert!(!speaking.tail());
		assert_eq!(
			transport_tick(&mut speaking, true, 0, false),
			[Announcement::Stop]
		);
	}
}
