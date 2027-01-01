//! Prepare local sidetone on the device worker, before PCM reaches CPAL.
use crate::Frame;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Epoch(pub u64, pub u64, pub u64);

pub(super) struct Packet {
	pub epoch: Epoch,
	pub samples: Frame,
}

/// Worker-only speaker gain/limiting for sidetone. Each capture epoch owns its
/// own ramp and delayed block so canceled microphone samples cannot reappear.
#[derive(Default)]
pub(super) struct Processor {
	epoch: Option<Epoch>,
	gain: crate::limiter::Ramp,
	limiter: crate::limiter::Limiter,
}
impl Processor {
	pub fn reset(&mut self) {
		self.epoch = None;
		self.gain.reset();
		self.limiter.reset();
	}
	pub fn prepare(&mut self, epoch: Epoch, mut samples: Frame, gain: f32) -> Packet {
		if self.epoch != Some(epoch) {
			self.reset();
			self.epoch = Some(epoch);
		}
		self.gain.apply(&mut samples, gain);
		self.limiter.apply(&mut samples);
		Packet { epoch, samples }
	}
}

/// A bounded prepared block, with a fallback that preserves remote playback
/// immediately on Stop, including blocks already queued on the device.
#[derive(Debug)]
pub(super) struct Prepared {
	pub epoch: Epoch,
	pub mixed: Frame,
	pub local: Frame,
}
impl Prepared {
	pub fn new(remote: &Frame, packet: Packet) -> Self {
		let mut local = packet.samples;
		let mut mixed = [0.0; 960];
		for ((mixed, local), remote) in mixed.iter_mut().zip(&mut local).zip(remote) {
			*local = finite(*local);
			let remote = finite(*remote);
			*mixed = remote + *local * (1.0 - remote.abs());
		}
		Self {
			epoch: packet.epoch,
			mixed,
			local,
		}
	}
}
fn finite(value: f32) -> f32 {
	if value.is_finite() {
		value.clamp(-1.0, 1.0)
	} else {
		0.0
	}
}

/// Keep at most eight 20 ms local blocks. Never replay an old capture epoch.
pub(super) struct Pending {
	frames: std::collections::VecDeque<Packet>,
}
impl Pending {
	pub fn new() -> Self {
		Self {
			frames: std::collections::VecDeque::with_capacity(8),
		}
	}
	pub fn push(&mut self, packet: Packet) {
		if self.frames.len() == 8 {
			self.frames.pop_front();
		}
		self.frames.push_back(packet);
	}
	pub fn take(&mut self, epoch: Option<Epoch>) -> Option<Packet> {
		while let Some(packet) = self.frames.pop_front() {
			if Some(packet.epoch) == epoch {
				return Some(packet);
			}
		}
		None
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn prepared_mix_is_bounded_and_keeps_remote_fallback() {
		let remote = [0.25; 960];
		let epoch = Epoch(1, 2, 3);
		let mixed = Prepared::new(
			&remote,
			Packet {
				epoch,
				samples: [0.5; 960],
			},
		);
		assert_eq!(mixed.mixed, [0.625; 960]);
		assert_eq!(mixed.local, [0.5; 960]);
		assert_eq!(remote, [0.25; 960]);
		assert_eq!(
			Prepared::new(
				&[1.0; 960],
				Packet {
					epoch,
					samples: [0.8; 960]
				}
			)
			.mixed,
			[1.0; 960]
		);
		assert_eq!(
			Prepared::new(
				&remote,
				Packet {
					epoch,
					samples: [f32::NAN; 960]
				}
			)
			.mixed,
			remote
		);
	}
	#[test]
	fn pending_discards_old_epoch_and_bounds_burst() {
		let mut pending = Pending::new();
		let first = Epoch(1, 2, 3);
		let second = Epoch(3, 2, 3);
		pending.push(Packet {
			epoch: first,
			samples: [0.5; 960],
		});
		assert!(pending.take(Some(second)).is_none());
		for i in 0..10 {
			pending.push(Packet {
				epoch: second,
				samples: [i as f32; 960],
			});
		}
		assert_eq!(pending.take(Some(second)).unwrap().samples, [2.0; 960]);
		assert!(pending.take(None).is_none());
		assert!(pending.take(Some(second)).is_none());
	}
}
