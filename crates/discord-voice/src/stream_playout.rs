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
		volume: u16,
		stalled: bool,
		anti_earrape: bool,
	) -> impl Iterator<Item = PlaybackFrame> + 'a {
		self.0
			.iter_mut()
			.zip(sources)
			.filter_map(move |(playout, source)| {
				playout.next(source.as_ref()?, volume, true, stalled, anti_earrape)
			})
	}

	pub fn clear(&mut self, sources: &Sources) {
		for (playout, source) in self.0.iter_mut().zip(sources) {
			if let Some(source) = source {
				let _ = playout.next(source, 0, false, false, false);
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
	pending: VecDeque<PlaybackFrame>,
	started: bool,
	stats: [u64; 2],
	gain: crate::limiter::Ramp,
	/// Source-local anti-earrape limiter for this watched stream so loud streams do not duck
	/// unrelated call speakers via shared RMS limiting.
	limiter: crate::limiter::Limiter,
	last_presentation: Option<crate::Presentation>,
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
		anti_earrape: bool,
	) -> Option<PlaybackFrame> {
		// Both channels are bounded to eight 20 ms frames. Start with 40 ms of
		// headroom so independently scheduled transport ticks can catch up without
		// cutting an entire PCM frame or inserting silence. Device feedback includes
		// this bridge delay when video follows audio. Real stalls still flush.
		for _ in 0..8 {
			let Ok(frame) = source.try_recv() else { break };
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
			self.limiter.reset();
			self.last_presentation = None;
			// After a fade to zero, keep the gain there so raising the volume fades in.
			if !muted {
				self.gain.reset();
			}
			return None;
		}
		// Reset source-local filter state immediately if the previous stream retired so no
		// waveform residue can cross into a replacement stream.
		if self
			.last_presentation
			.as_ref()
			.is_some_and(|tag| !tag.is_current())
		{
			self.limiter.reset();
			self.last_presentation = None;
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
			// Advance the tail timestamp by one 20 ms frame while preserving clock/generation so
			// playback feedback stays aligned with the audio timeline instead of adding +20 ms drift.
			let presentation = self.last_presentation.take().map(|mut tag| {
				tag.at += std::time::Duration::from_millis(20);
				tag
			});
			let tail = if anti_earrape || self.limiter.was_protected() {
				self.limiter.finish(true)
			} else {
				self.limiter.reset();
				None
			};
			return tail.map(|samples| PlaybackFrame {
				presentation,
				..PlaybackFrame::from(samples)
			});
		};
		self.started = true;
		for sample in &mut frame.samples {
			if !sample.is_finite() {
				*sample = 0.0;
			}
		}
		self.gain
			.apply(&mut frame.samples, crate::limiter::gain(volume));
		if anti_earrape {
			self.limiter.apply(&mut frame.samples, true);
		} else {
			self.limiter.bypass(&mut frame.samples);
		}
		self.last_presentation = frame.presentation.clone();
		Some(frame)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn retired_stream_frames_do_not_delay_or_mix_with_the_replacement() {
		let clock = std::sync::Arc::new(crate::presentation::Clock::default());
		let (send, receive) = std::sync::mpsc::sync_channel(8);
		let mut playout = Playout::default();
		for _ in 0..3 {
			send.send(PlaybackFrame {
				samples: [0.8; 960],
				presentation: Some(clock.stamp(std::time::Instant::now())),
				mixed: false,
				second_presentation: None,
				lead: crate::presentation::Lead::Same,
			})
			.unwrap();
		}
		assert_eq!(
			playout
				.next(&receive, 100, true, false, false)
				.unwrap()
				.samples[0],
			0.8
		);
		clock.reset();
		assert!(playout.next(&receive, 100, true, false, false).is_none());
		for _ in 0..3 {
			send.send([0.2; 960].into()).unwrap();
		}
		assert_eq!(
			playout
				.next(&receive, 100, true, false, false)
				.unwrap()
				.samples[0],
			0.2
		);
		// Muting a playing stream fades it across one frame before it stops, and
		// unmuting fades it back in.
		let fade = playout
			.next(&receive, 0, true, false, false)
			.unwrap()
			.samples;
		assert!(fade[0] > 0.19 && fade[959] == 0.0);
		send.send([0.2; 960].into()).unwrap();
		assert!(playout.next(&receive, 0, true, false, false).is_none());
		for _ in 0..3 {
			send.send([0.2; 960].into()).unwrap();
		}
		let back = playout
			.next(&receive, 100, true, false, false)
			.unwrap()
			.samples;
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
			let frame = playout.next(&receive, 100, true, false, false);
			if let Some(frame) = frame {
				assert_eq!((frame.samples[0] * 100.0).round() as u32, expected);
				expected += 1;
			} else {
				assert!(tick < 2, "a sub-stall scheduling burst interrupted PCM");
			}
		}
		assert!(playout.next(&receive, 0, false, false, false).is_none());
		assert!(playout.pending.is_empty());
		send.send([0.2; 960].into()).unwrap();
		assert!(playout.next(&receive, 100, true, true, false).is_none());
		assert!(playout.pending.is_empty());
	}
	#[test]
	fn anti_earrape_protects_loud_stream_and_resets_state_on_rekey() {
		let clock = std::sync::Arc::new(crate::presentation::Clock::default());
		let (send, receive) = std::sync::mpsc::sync_channel(8);
		let mut playout = Playout::default();
		let square: [f32; 960] = std::array::from_fn(|i| if i % 24 < 12 { 1.0 } else { -1.0 });
		for _ in 0..4 {
			send.send(PlaybackFrame {
				samples: square,
				presentation: Some(clock.stamp(std::time::Instant::now())),
				mixed: false,
				second_presentation: None,
				lead: crate::presentation::Lead::Same,
			})
			.unwrap();
		}
		let first = playout.next(&receive, 100, true, false, true).unwrap();
		let second = playout.next(&receive, 100, true, false, true).unwrap();
		assert!(first.samples.iter().all(|s| s.abs() <= 0.70 + 1e-6));
		let rms = (second.samples.iter().map(|s| s * s).sum::<f32>() / 960.0).sqrt();
		assert!(rms <= 0.23, "loud stream was not ducked: rms={rms}");

		// Retiring the stream must clear the source limiter so zero residue enters the next stream.
		clock.reset();
		assert!(playout.next(&receive, 100, true, false, true).is_none());
		for _ in 0..3 {
			send.send([0.0; 960].into()).unwrap();
		}
		let silence = playout.next(&receive, 100, true, false, true).unwrap();
		assert!(silence.samples.iter().all(|s| *s == 0.0));
	}
	#[test]
	fn anti_earrape_drains_tail_on_stream_underrun() {
		let clock = std::sync::Arc::new(crate::presentation::Clock::default());
		let (send, receive) = std::sync::mpsc::sync_channel(8);
		let mut playout = Playout::default();
		let base = std::time::Instant::now();
		for idx in 0..3u64 {
			send.send(PlaybackFrame {
				samples: [0.3; 960],
				presentation: Some(clock.stamp(base + std::time::Duration::from_millis(idx * 20))),
				mixed: false,
				second_presentation: None,
				lead: crate::presentation::Lead::Same,
			})
			.unwrap();
		}
		let mut last_frame = None;
		for _ in 0..3 {
			last_frame = Some(playout.next(&receive, 100, true, false, true).unwrap());
		}
		let last_tag = last_frame.unwrap().presentation.unwrap();
		let played_at = base + std::time::Duration::from_millis(40);
		last_tag.played(played_at);
		// Queue is now empty (ordinary underrun, stream not retired): drain the buffered tail.
		let tail = playout
			.next(&receive, 100, true, false, true)
			.expect("buffered tail should drain on underrun");
		let tail_tag = tail.presentation.expect("tail preserves presentation tag");
		assert!(tail_tag.is_current());
		assert_eq!(
			tail_tag.at,
			last_tag.at + std::time::Duration::from_millis(20)
		);
		// Playing the tail 20 ms later must not shift the settled clock deadline.
		let tail_played_at = played_at + std::time::Duration::from_millis(20);
		tail_tag.played(tail_played_at);
		assert_eq!(tail_tag.deadline(tail_played_at), tail_tag.at);
		assert!(tail.samples[0].abs() > 0.0);
		assert!(tail.samples[2 * crate::limiter::BLOCK - 1].abs() < 1e-4);
		assert!(playout.next(&receive, 100, true, false, true).is_none());
	}
}
