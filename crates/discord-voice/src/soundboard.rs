//! Local playback of decoded soundboard clips, mixed into the call's 20 ms frames.
//!
//! The desktop host fetches and decodes sounds off every realtime thread, then pushes
//! bounded mono 48 kHz PCM here. The transport pops one frame per tick and mixes it
//! ahead of the speaker-volume limiter, so deafen, output volume and the limiter all
//! apply exactly as they do to participant audio.
use std::sync::{
	Arc, Mutex,
	atomic::{AtomicUsize, Ordering},
};

/// Concurrent clips; further plays wait for room instead of growing a backlog.
pub const MAX_CLIPS: usize = 4;

struct Clip {
	pcm: Arc<[f32]>,
	gain: f32,
	pos: usize,
}
#[derive(Default)]
struct Inner {
	clips: Vec<Clip>,
}
/// Shared clip queue between the desktop host (producer) and the transport (consumer).
#[derive(Clone, Default)]
pub struct Soundboard {
	inner: Arc<Mutex<Inner>>,
	/// Clip count mirror so the transport's per-tick pop stays lock-free while idle.
	count: Arc<AtomicUsize>,
}
impl Soundboard {
	/// Queues one decoded clip. Returns false for empty/oversized input, a non-finite
	/// gain, or a full queue; the caller simply drops the sound in those cases.
	pub fn push(&self, pcm: Arc<[f32]>, gain: f32) -> bool {
		if pcm.is_empty() || pcm.len() > model::MAX_SOUND_SAMPLES || !gain.is_finite() || gain < 0.0
		{
			return false;
		}
		let Ok(mut inner) = self.inner.lock() else {
			return false;
		};
		if inner.clips.len() >= MAX_CLIPS {
			return false;
		}
		inner.clips.push(Clip {
			pcm,
			gain: gain.min(2.0),
			pos: 0,
		});
		self.count.store(inner.clips.len(), Ordering::Relaxed);
		true
	}
	/// Mixes the next 20 ms from every queued clip and advances them.
	pub fn pop_frame(&self) -> Option<crate::Frame> {
		if self.count.load(Ordering::Relaxed) == 0 {
			return None;
		}
		let Ok(mut inner) = self.inner.lock() else {
			return None;
		};
		if inner.clips.is_empty() {
			self.count.store(0, Ordering::Relaxed);
			return None;
		}
		let mut output = [0.0; 960];
		for clip in &mut inner.clips {
			let count = (clip.pcm.len() - clip.pos).min(output.len());
			for (mixed, sample) in output.iter_mut().zip(&clip.pcm[clip.pos..clip.pos + count]) {
				if sample.is_finite() {
					*mixed += sample * clip.gain;
				}
			}
			clip.pos += count;
		}
		inner.clips.retain(|clip| clip.pos < clip.pcm.len());
		self.count.store(inner.clips.len(), Ordering::Relaxed);
		Some(output)
	}
	/// Drops every queued clip (stalls and deafen: a stale sound must not burst out
	/// when playback resumes).
	pub fn clear(&self) {
		if let Ok(mut inner) = self.inner.lock() {
			inner.clips.clear();
			self.count.store(0, Ordering::Relaxed);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn clip(samples: Vec<f32>) -> Arc<[f32]> {
		Arc::from(samples)
	}

	#[test]
	fn clips_mix_advance_and_expire_within_bounds() {
		let board = Soundboard::default();
		assert!(board.pop_frame().is_none());
		assert!(!board.push(clip(vec![]), 1.0));
		assert!(!board.push(clip(vec![0.1; model::MAX_SOUND_SAMPLES + 1]), 1.0));
		assert!(!board.push(clip(vec![0.1; 96]), f32::NAN));
		assert!(board.push(clip(vec![0.5; 960]), 0.5));
		assert!(board.push(clip(vec![0.25; 1920]), 1.0));
		let first = board.pop_frame().unwrap();
		assert!(first.iter().all(|s| (s - 0.5).abs() < 1e-6));
		let second = board.pop_frame().unwrap();
		assert!(second.iter().all(|s| (s - 0.25).abs() < 1e-6));
		assert!(board.pop_frame().is_none());
		// A full queue refuses new clips rather than growing.
		for _ in 0..MAX_CLIPS {
			assert!(board.push(clip(vec![0.1; 960]), 1.0));
		}
		assert!(!board.push(clip(vec![0.1; 960]), 1.0));
		board.clear();
		assert!(board.pop_frame().is_none());
	}
}
