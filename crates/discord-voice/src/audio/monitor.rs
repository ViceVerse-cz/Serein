//! Local-only sidetone. Separate from remote playback and outgoing capture.
use crate::Frame;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Epoch(pub u64, pub u64, pub u64);

pub(super) struct Packet {
	pub epoch: Epoch,
	pub samples: Frame,
}

/// Only one bounded consumer owns monitor samples. Epoch changes clear the
/// resampler without touching the remote audio queue or its presentation clock.
pub(super) struct Monitor {
	epoch: Option<Epoch>,
	input: rtrb::Consumer<Packet>,
	frame: Frame,
	index: usize,
	previous: f32,
	next: f32,
	phase: f64,
	step: f64,
}
impl Monitor {
	pub fn new(rate: u32, input: rtrb::Consumer<Packet>) -> Self {
		Self {
			epoch: None,
			input,
			frame: [0.0; 960],
			index: 960,
			previous: 0.0,
			next: 0.0,
			phase: 1.0,
			step: 48_000.0 / f64::from(rate),
		}
	}
	pub fn set_epoch(&mut self, epoch: Option<Epoch>) {
		if self.epoch != epoch {
			self.epoch = epoch;
			self.frame.fill(0.0);
			self.index = self.frame.len();
			self.previous = 0.0;
			self.next = 0.0;
			self.phase = 1.0;
		}
		if epoch.is_none() {
			for _ in 0..8 {
				if self.input.pop().is_err() {
					break;
				}
			}
		}
	}
	fn pull(&mut self) -> f32 {
		if self.index == self.frame.len() {
			self.frame.fill(0.0);
			for _ in 0..8 {
				let Ok(packet) = self.input.pop() else {
					break;
				};
				if Some(packet.epoch) == self.epoch {
					self.frame = packet.samples;
					break;
				}
			}
			self.index = 0;
		}
		let sample = self.frame[self.index];
		self.index += 1;
		finite(sample)
	}
	pub fn sample(&mut self) -> f32 {
		if self.epoch.is_none() {
			return 0.0;
		}
		while self.phase >= 1.0 {
			self.previous = self.next;
			self.next = self.pull();
			self.phase -= 1.0;
		}
		let sample = self.previous + (self.next - self.previous) * self.phase as f32;
		self.phase += self.step;
		sample
	}
}
fn finite(value: f32) -> f32 {
	if value.is_finite() {
		value.clamp(-1.0, 1.0)
	} else {
		0.0
	}
}
/// Preserve the existing call waveform exactly when monitoring is off. Use
/// available headroom for sidetone, avoiding clipping without a second delay.
pub(super) fn mix(remote: f32, local: f32) -> f32 {
	let remote = finite(remote);
	remote + finite(local) * (1.0 - remote.abs())
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn disabling_or_restarting_monitor_rejects_old_frames_without_muting_call() {
		let (mut send, receive) = rtrb::RingBuffer::new(8);
		let mut monitor = Monitor::new(48_000, receive);
		let first = Epoch(1, 2, 3);
		let next = Epoch(3, 2, 3);
		monitor.set_epoch(Some(first));
		send.push(Packet {
			epoch: first,
			samples: [0.5; 960],
		})
		.ok()
		.unwrap();
		assert_eq!(monitor.sample(), 0.0);
		assert_eq!(mix(0.25, monitor.sample()), 0.625);
		monitor.set_epoch(None);
		assert_eq!(mix(0.25, monitor.sample()), 0.25);
		// A producer that raced with stop may deliver an old frame after the new start.
		send.push(Packet {
			epoch: first,
			samples: [0.5; 960],
		})
		.ok()
		.unwrap();
		send.push(Packet {
			epoch: next,
			samples: [-0.25; 960],
		})
		.ok()
		.unwrap();
		monitor.set_epoch(Some(next));
		assert_eq!(monitor.sample(), 0.0);
		assert_eq!(monitor.sample(), -0.25);
		assert_eq!(mix(1.0, 0.9), 1.0);
		assert_eq!(mix(-1.0, -0.9), -1.0);
		assert_eq!(mix(0.25, f32::NAN), 0.25);
	}
	#[test]
	fn resampling_consumes_only_current_device_epoch() {
		let (mut send, receive) = rtrb::RingBuffer::new(8);
		let mut monitor = Monitor::new(44_100, receive);
		let previous = Epoch(1, 2, 3);
		let current = Epoch(1, 2, 4);
		monitor.set_epoch(Some(previous));
		send.push(Packet {
			epoch: previous,
			samples: [0.75; 960],
		})
		.ok()
		.unwrap();
		assert!(monitor.sample() == 0.0);
		assert!(monitor.sample() > 0.0);
		monitor.set_epoch(Some(current));
		send.push(Packet {
			epoch: previous,
			samples: [0.75; 960],
		})
		.ok()
		.unwrap();
		send.push(Packet {
			epoch: current,
			samples: [-0.25; 960],
		})
		.ok()
		.unwrap();
		for _ in 0..880 {
			assert!(monitor.sample() <= 0.0);
		}
		monitor.set_epoch(None);
		assert_eq!(monitor.sample(), 0.0);
	}
}
