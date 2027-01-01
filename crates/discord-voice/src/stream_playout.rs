//! Bridge stream/call ticks without cutting PCM during ordinary scheduling bursts.
use crate::PlaybackFrame;
use client_core::voice::MAX_WATCHED_STREAMS;
use std::{collections::VecDeque, sync::mpsc::Receiver};

pub(crate) type Sources = [Option<Receiver<PlaybackFrame>>; MAX_WATCHED_STREAMS];

#[derive(Default)]
pub(crate) struct Bridges([Playout; MAX_WATCHED_STREAMS]);

impl Bridges {
	pub fn frames<'a>(
		&'a mut self,
		sources: &'a Sources,
		volumes: [Option<(u64, u16)>; MAX_WATCHED_STREAMS],
		stalled: bool,
	) -> impl Iterator<Item = PlaybackFrame> + 'a {
		self.0.iter_mut().zip(sources).zip(volumes).filter_map(
			move |((playout, source), volume)| {
				let (owner, gain) = volume.unzip();
				if playout.owner != owner {
					playout.pending.clear();
					playout.started = false;
					playout.gain.reset();
					playout.owner = owner;
				}
				playout.next(
					source.as_ref()?,
					gain.unwrap_or(0),
					owner.is_some(),
					stalled,
				)
			},
		)
	}

	pub fn clear(&mut self, sources: &Sources) {
		for (playout, source) in self.0.iter_mut().zip(sources) {
			if let Some(source) = source {
				let _ = playout.next(source, 0, false, false);
			}
		}
	}

	pub fn take_stats(&mut self) -> [u64; 2] {
		self.0
			.iter_mut()
			.map(Playout::take_stats)
			.fold([0, 0], |[drops, underruns], [d, u]| {
				[drops + d, underruns + u]
			})
	}
}

#[derive(Default)]
pub(crate) struct Playout {
	owner: Option<u64>,
	pending: VecDeque<PlaybackFrame>,
	started: bool,
	stats: [u64; 2],
	gain: crate::limiter::Ramp,
}
impl Playout {
	pub fn take_stats(&mut self) -> [u64; 2] {
		std::mem::take(&mut self.stats)
	}
	pub fn next(
		&mut self,
		source: &Receiver<PlaybackFrame>,
		volume: u16,
		enabled: bool,
		stalled: bool,
	) -> Option<PlaybackFrame> {
		// Both channels are bounded to eight 20 ms frames. Start with 40 ms of
		// headroom so independently scheduled transport ticks can catch up without
		// cutting an entire PCM frame or inserting silence. Device feedback includes
		// this bridge delay when video follows audio. Real stalls still flush.
		for _ in 0..8 {
			let Ok(frame) = source.try_recv() else { break };
			if self
				.owner
				.is_some_and(|request| request != frame.watch_request)
			{
				continue;
			}
			if self.pending.len() == 8 {
				self.pending.pop_front();
				self.stats[0] += 1;
			}
			self.pending.push_back(frame);
		}
		// Turning the volume to zero fades the playing frame out first; the next tick
		// flushes. Disabled or stalled playback flushes at once.
		let muted = volume == 0 && self.gain.is_silent();
		if !enabled || stalled || muted {
			self.pending.clear();
			self.started = false;
			// After a fade to zero, keep the gain there so raising the volume fades in.
			if !muted {
				self.gain.reset();
			}
			return None;
		}
		// A queued stream may have been stopped, switched or rekeyed since arrival.
		self.pending.retain(|frame| {
			frame
				.presentation
				.as_ref()
				.is_none_or(crate::Presentation::is_current)
		});
		if !self.started && self.pending.len() < 3 {
			return None;
		}
		let Some(mut frame) = self.pending.pop_front() else {
			self.stats[1] += u64::from(self.started);
			self.started = false;
			self.gain.reset();
			return None;
		};
		self.started = true;
		for sample in &mut frame.samples {
			if !sample.is_finite() {
				*sample = 0.0;
			}
		}
		self.gain
			.apply(&mut frame.samples, crate::limiter::gain(volume));
		Some(frame)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn slot_reuse_cannot_unmute_a_retiring_watch() {
		let (send, receive) = std::sync::mpsc::sync_channel(8);
		let mut sources = std::array::from_fn(|_| None);
		sources[0] = Some(receive);
		let mut bridges = Bridges::default();
		let mut gains = [None; MAX_WATCHED_STREAMS];
		let queue = |watch_request, sample| {
			for _ in 0..3 {
				send.send(PlaybackFrame {
					watch_request,
					..PlaybackFrame::from([sample; 960])
				})
				.unwrap();
			}
		};
		gains[0] = Some((7, 0));
		queue(7, 0.8);
		assert!(bridges.frames(&sources, gains, false).next().is_none());
		gains[0] = Some((8, 100));
		queue(7, 0.8);
		queue(8, 0.2);
		assert_eq!(
			bridges
				.frames(&sources, gains, false)
				.next()
				.unwrap()
				.samples[0],
			0.2
		);
	}
	#[test]
	fn retired_stream_frames_do_not_delay_or_mix_with_the_replacement() {
		let clock = std::sync::Arc::new(crate::presentation::Clock::default());
		let (send, receive) = std::sync::mpsc::sync_channel(8);
		let mut playout = Playout::default();
		for _ in 0..3 {
			send.send(PlaybackFrame {
				samples: [0.8; 960],
				presentation: Some(clock.stamp(std::time::Instant::now())),
				monitor_tick: None,
				watch_request: 0,
				mixed: false,
				extra_presentations: Default::default(),
				lead: crate::presentation::Lead::Same,
			})
			.unwrap();
		}
		assert_eq!(
			playout.next(&receive, 100, true, false).unwrap().samples[0],
			0.8
		);
		clock.reset();
		assert!(playout.next(&receive, 100, true, false).is_none());
		for _ in 0..3 {
			send.send([0.2; 960].into()).unwrap();
		}
		assert_eq!(
			playout.next(&receive, 100, true, false).unwrap().samples[0],
			0.2
		);
		// Muting a playing stream fades it across one frame before it stops, and
		// unmuting fades it back in.
		let fade = playout.next(&receive, 0, true, false).unwrap().samples;
		assert!(fade[0] > 0.19 && fade[959] == 0.0);
		send.send([0.2; 960].into()).unwrap();
		assert!(playout.next(&receive, 0, true, false).is_none());
		for _ in 0..3 {
			send.send([0.2; 960].into()).unwrap();
		}
		let back = playout.next(&receive, 100, true, false).unwrap().samples;
		assert!(back[0] < 0.01 && back[959] == 0.2);
	}
	#[test]
	fn scheduler_bursts_preserve_sample_order_and_a_continuous_output_cadence() {
		let (send, receive) = std::sync::mpsc::sync_channel(8);
		let mut playout = Playout::default();
		let mut expected = 0;
		for tick in 0..100u32 {
			let first = if tick % 10 == 7 { tick - 2 } else { tick };
			if !(5..7).contains(&(tick % 10)) {
				for n in first..=tick {
					send.send(([n as f32 / 100.0; 960]).into()).unwrap();
				}
			}
			let frame = playout.next(&receive, 100, true, false);
			if let Some(frame) = frame {
				assert_eq!((frame.samples[0] * 100.0).round() as u32, expected);
				expected += 1;
			} else {
				assert!(tick < 2, "a sub-stall scheduling burst interrupted PCM");
			}
		}
		assert!(playout.next(&receive, 0, false, false).is_none());
		assert!(playout.pending.is_empty());
		send.send([0.2; 960].into()).unwrap();
		assert!(playout.next(&receive, 100, true, true).is_none());
		assert!(playout.pending.is_empty());
	}
}
