//! Volume curve and output limiter for remote speech and stream audio.
//!
//! The slider curve matches Discord's published `@discordapp/perceptual` defaults: 0-100% spans
//! -50..0 dB and 100-200% adds up to +6 dB. Boosted voices can exceed full scale, so the mixed
//! frame passes a peak limiter instead of a per-sample clamp, which would square off waveforms.
use super::presentation::Lead;
use crate::{Frame, PlaybackFrame};

/// Amplitude for a 0-200% volume slider value.
pub(crate) fn gain(percent: u16) -> f32 {
	if percent == 0 {
		return 0.0;
	}
	let percent = f32::from(percent.min(200));
	let db = if percent > 100.0 {
		(percent - 100.0) / 100.0 * 6.0
	} else {
		percent / 100.0 * 50.0 - 50.0
	};
	10f32.powf(db / 20.0)
}

/// Moves a gain across one 20 ms frame instead of stepping it, which would click while a
/// volume slider is dragged. The first frame after a reset starts at the requested gain.
#[derive(Default)]
pub(crate) struct Ramp(Option<f32>);
impl Ramp {
	pub fn reset(&mut self) {
		self.0 = None;
	}
	/// Gain for sample `index` of the frame; call `finish` once the frame is done.
	pub fn at(&self, target: f32, index: usize) -> f32 {
		let start = self.0.unwrap_or(target);
		start + (target - start) * (index + 1) as f32 / 960.0
	}
	/// True before the first frame and once the gain has settled at zero.
	pub fn is_silent(&self) -> bool {
		self.0.is_none_or(|gain| gain == 0.0)
	}
	pub fn finish(&mut self, target: f32) {
		self.0 = Some(target);
	}
	pub fn apply(&mut self, frame: &mut Frame, target: f32) {
		for (index, sample) in frame.iter_mut().enumerate() {
			*sample *= self.at(target, index);
		}
		self.finish(target);
	}
}

pub(crate) const BLOCK: usize = 48;
const BLOCKS: usize = 960 / BLOCK;
const CEILING: f32 = 0.98;
// About 80 ms to recover from a peak, short enough that speech after a shout is not ducked.
const RELEASE: f32 = 0.0124;
// Stricter ceiling (~-3.1 dBFS) and slower ~250 ms recovery when anti-earrape mode is enabled.
const ANTI_EARRAPE_CEILING: f32 = 0.70;
const ANTI_EARRAPE_RELEASE: f32 = 0.004;
// RMS ceiling (~-12 dBFS) for anti-earrape mode: tames sustained loud noise and compressed blasts
// that stay under the peak ceiling.
const ANTI_EARRAPE_RMS_CEILING: f32 = 0.25;
// Square-wave / heavily clipped blast detector (peak / rms < 1.35 while loud; sine is 1.414, speech ~3–6).
const SQUARE_WAVE_CREST: f32 = 1.35;
const SQUARE_WAVE_RMS_FLOOR: f32 = 0.20;
const SQUARE_WAVE_RMS_CEILING: f32 = 0.18;
// Gentle ~8 kHz one-pole low-pass coefficient at 48 kHz to soften piercing square-wave harmonics
// when anti-earrape mode is enabled.
const ANTI_EARRAPE_LPF_ALPHA: f32 = 0.65;
// Subtle 10% headroom trim in anti-earrape mode so normal calls sit slightly safer below full scale.
const ANTI_EARRAPE_HEADROOM: f32 = 0.90;
// Even with anti-earrape turned off, extreme peaks (> ~+6 dBFS) or extreme sustained RMS
// (e.g. full-scale square waves) are pulled down to the stricter ceiling.
const SAFETY_PEAK_TRIGGER: f32 = 2.0;
const SAFETY_RMS_TRIGGER: f32 = 0.55;
// Clamp decoded PCM before squaring or filtering so huge finite floats (e.g. 1e30 from a hostile
// decoder) cannot overflow RMS to Inf or permanently poison the biquad state with NaN.
const MAX_INPUT_SAMPLE: f32 = 4.0;
// Maximum sample-to-sample step at 48 kHz in anti-earrape mode. Normal speech (< ~3 kHz at 0.3)
// stays below ~0.12/sample, while instant polarity flips / Nyquist clicks are smoothed out.
const MAX_SLEW_PER_SAMPLE: f32 = 0.25;

/// Direct Form II Transposed biquad filter used for the ITU-R BS.1770 K-weighting sidechain.
#[derive(Clone, Copy, Default)]
struct Biquad {
	b0: f32,
	b1: f32,
	b2: f32,
	a1: f32,
	a2: f32,
	z1: f32,
	z2: f32,
}
impl Biquad {
	const fn new(b0: f32, b1: f32, b2: f32, a1: f32, a2: f32) -> Self {
		Self {
			b0,
			b1,
			b2,
			a1,
			a2,
			z1: 0.0,
			z2: 0.0,
		}
	}
	#[inline]
	fn process(&mut self, input: f32) -> f32 {
		let output = self.b0 * input + self.z1;
		self.z1 = self.b1 * input - self.a1 * output + self.z2;
		self.z2 = self.b2 * input - self.a2 * output;
		output
	}
	fn reset(&mut self) {
		self.z1 = 0.0;
		self.z2 = 0.0;
	}
}

/// ITU-R BS.1770-4 K-weighting pre-filter at 48 kHz (sidechain only).
/// Stage 1 boosts upper-mid/high frequencies (~+4 dB above 1.5 kHz) where the human ear is most
/// sensitive; Stage 2 (RLB high-pass) rolls off low rumble so bass doesn't falsely trigger ducking.
#[derive(Clone, Copy)]
struct KWeighting {
	shelf: Biquad,
	highpass: Biquad,
}
impl Default for KWeighting {
	fn default() -> Self {
		Self {
			shelf: Biquad::new(
				1.535_124_9,
				-2.691_696_2,
				1.198_392_8,
				-1.690_659_3,
				0.732_480_8,
			),
			highpass: Biquad::new(1.0, -2.0, 1.0, -1.990_047_5, 0.990_072_25),
		}
	}
}
impl KWeighting {
	#[inline]
	fn process(&mut self, sample: f32) -> f32 {
		self.highpass.process(self.shelf.process(sample))
	}
	fn reset(&mut self) {
		self.shelf.reset();
		self.highpass.reset();
	}
}

/// Lookahead peak limiter with one 1 ms block of delay. Gain is interpolated between block
/// boundaries and every boundary already accounts for both neighbouring blocks, so no sample
/// overshoots the ceiling and gain never steps within a waveform.
pub(crate) struct Limiter {
	delayed: [f32; BLOCK],
	delayed_peak: f32,
	delayed_rms: f32,
	delayed_is_square: bool,
	gain: f32,
	lpf_state: f32,
	prev_out: f32,
	last_anti_earrape: bool,
	k_weight: KWeighting,
}
impl Default for Limiter {
	fn default() -> Self {
		Self {
			delayed: [0.0; BLOCK],
			delayed_peak: 0.0,
			delayed_rms: 0.0,
			delayed_is_square: false,
			gain: 1.0,
			lpf_state: 0.0,
			prev_out: 0.0,
			last_anti_earrape: false,
			k_weight: KWeighting::default(),
		}
	}
}
impl Limiter {
	pub fn reset(&mut self) {
		*self = Self::default();
	}
	/// True when the limiter holds buffered state from enabled protection mode.
	pub fn was_protected(&self) -> bool {
		self.last_anti_earrape
	}
	/// Zero-delay bypass path for disabled protection mode. If protection was active on the
	/// previous frame, crossfades across `BLOCK` samples from the retained delayed output into
	/// the zero-delay input to avoid a phase-jump click, then stays bit-exact zero-delay.
	/// Always tracks the last emitted sample so re-enabling protection starts continuously.
	pub fn bypass(&mut self, frame: &mut Frame) {
		if self.last_anti_earrape {
			let delayed = self.delayed;
			let start = self.gain;
			if !self.lpf_state.is_finite() || !self.prev_out.is_finite() {
				self.lpf_state = 0.0;
				self.prev_out = 0.0;
			}
			for (index, (sample, old_in)) in frame[..BLOCK].iter_mut().zip(delayed).enumerate() {
				let t = (index + 1) as f32 / BLOCK as f32;
				let old = self.shape_sample(old_in * start, true);
				let new = if sample.is_finite() { *sample } else { 0.0 };
				// Leave boosted samples unclipped here so Output's peak backstop limits
				// the whole frame smoothly instead of creating a hard-clip step at sample BLOCK.
				*sample = old * (1.0 - t) + new * t;
			}
		}
		self.reset();
		if let Some(&last) = frame.last()
			&& last.is_finite()
		{
			let clamped = last.clamp(-1.0, 1.0);
			self.lpf_state = clamped;
			self.prev_out = clamped;
		}
	}
	#[inline]
	fn shape_sample(&mut self, mut value: f32, anti_earrape: bool) -> f32 {
		if anti_earrape {
			value *= ANTI_EARRAPE_HEADROOM;
			self.lpf_state += ANTI_EARRAPE_LPF_ALPHA * (value - self.lpf_state);
			value = self.lpf_state;
			let delta = value - self.prev_out;
			if delta.abs() > MAX_SLEW_PER_SAMPLE {
				value = self.prev_out + delta.signum() * MAX_SLEW_PER_SAMPLE;
			}
			self.prev_out = value;
			value.clamp(-1.0, 1.0)
		} else {
			let clamped = value.clamp(-1.0, 1.0);
			self.lpf_state = clamped;
			self.prev_out = clamped;
			clamped
		}
	}
	/// Ends playback after the last frame: the 1 ms still delayed fades out instead of
	/// being dropped mid-waveform, keeping enabled filtering and slew limiting active.
	pub fn finish(&mut self, anti_earrape: bool) -> Option<Frame> {
		let has_filter_tail =
			anti_earrape && (self.lpf_state.abs() > 1e-6 || self.prev_out.abs() > 1e-6);
		if self.delayed_peak == 0.0 && !has_filter_tail {
			self.reset();
			return None;
		}
		if !self.lpf_state.is_finite() || !self.prev_out.is_finite() {
			self.lpf_state = 0.0;
			self.prev_out = 0.0;
		}
		let mut frame = [0.0; 960];
		let mut start = self.gain;
		if anti_earrape && !self.last_anti_earrape && self.delayed_peak > ANTI_EARRAPE_CEILING {
			start = start.min(ANTI_EARRAPE_CEILING / self.delayed_peak);
		}
		for (index, (out, sample)) in frame.iter_mut().zip(self.delayed).enumerate() {
			let gain = start * (1.0 - (index + 1) as f32 / BLOCK as f32);
			*out = self.shape_sample(sample * gain, anti_earrape);
		}
		if anti_earrape {
			// Drain residual LPF and slew-rate state smoothly to zero inside the tail frame.
			for out in &mut frame[BLOCK..2 * BLOCK] {
				*out = self.shape_sample(0.0, true);
			}
		}
		self.reset();
		Some(frame)
	}
	pub fn apply(&mut self, frame: &mut Frame, anti_earrape: bool) {
		for sample in frame.iter_mut() {
			if !sample.is_finite() {
				*sample = 0.0;
			} else {
				*sample = sample.clamp(-MAX_INPUT_SAMPLE, MAX_INPUT_SAMPLE);
			}
		}
		let (ceiling, release) = if anti_earrape {
			(ANTI_EARRAPE_CEILING, ANTI_EARRAPE_RELEASE)
		} else {
			(CEILING, RELEASE)
		};
		let target = |peak: f32, rms: f32, is_square: bool| {
			let peak_gain = if !anti_earrape && peak > SAFETY_PEAK_TRIGGER {
				ANTI_EARRAPE_CEILING / peak
			} else if peak > ceiling {
				ceiling / peak
			} else {
				1.0
			};
			let rms_gain = if anti_earrape {
				if rms > SQUARE_WAVE_RMS_FLOOR && is_square {
					(SQUARE_WAVE_RMS_CEILING / rms).min(1.0)
				} else if rms > ANTI_EARRAPE_RMS_CEILING {
					ANTI_EARRAPE_RMS_CEILING / rms
				} else {
					1.0
				}
			} else if rms > SAFETY_RMS_TRIGGER {
				(ANTI_EARRAPE_RMS_CEILING / rms).min(1.0)
			} else {
				1.0
			};
			peak_gain.min(rms_gain)
		};
		let mut peaks = [0.0; BLOCKS + 1];
		let mut rms_blocks = [0.0; BLOCKS + 1];
		peaks[0] = self.delayed_peak;
		rms_blocks[0] = self.delayed_rms;
		if !anti_earrape {
			self.k_weight.reset();
		} else if !self.lpf_state.is_finite()
			|| !self.prev_out.is_finite()
			|| !self.k_weight.shelf.z1.is_finite()
			|| !self.k_weight.shelf.z2.is_finite()
			|| !self.k_weight.highpass.z1.is_finite()
			|| !self.k_weight.highpass.z2.is_finite()
		{
			self.lpf_state = 0.0;
			self.prev_out = 0.0;
			self.k_weight.reset();
		}
		// Evaluate crest factor across the whole 20 ms frame (raw unweighted samples) so low
		// voice fundamentals (100–250 Hz, which look flat over 1 ms) never false-trigger the
		// square-wave detector, while true square waves and DC offsets still trigger cleanly.
		let mut frame_peak = 0.0_f32;
		let mut frame_raw_sq = 0.0_f32;
		for ((peak, rms), block) in peaks[1..]
			.iter_mut()
			.zip(rms_blocks[1..].iter_mut())
			.zip(frame.as_chunks::<BLOCK>().0)
		{
			let (block_peak, raw_sq, weighted_sq) =
				block
					.iter()
					.fold((0.0_f32, 0.0_f32, 0.0_f32), |(p, r, w), s| {
						let weighted = if anti_earrape {
							self.k_weight.process(*s)
						} else {
							*s
						};
						(p.max(s.abs()), r + s * s, w + weighted * weighted)
					});
			*peak = block_peak;
			frame_peak = frame_peak.max(block_peak);
			frame_raw_sq += raw_sq;
			let raw_rms = (raw_sq / BLOCK as f32).sqrt();
			let weighted_rms = (weighted_sq / BLOCK as f32).sqrt();
			// Use max(raw_rms, weighted_rms) so pure DC offsets / sub-bass rail locks
			// (which BS.1770 high-pass attenuates) cannot bypass RMS/square-wave limiting.
			*rms = raw_rms.max(weighted_rms);
		}
		let frame_raw_rms = (frame_raw_sq / frame.len() as f32).sqrt();
		let frame_is_square =
			frame_raw_rms > SQUARE_WAVE_RMS_FLOOR && frame_peak / frame_raw_rms < SQUARE_WAVE_CREST;
		let input = *frame;
		let delayed = self.delayed;
		let mut start = self.gain;
		if anti_earrape && !self.last_anti_earrape {
			// Revalidate the delayed block's starting gain when switching to the stricter mode.
			start = start.min(target(peaks[0], rms_blocks[0], self.delayed_is_square));
		}
		self.last_anti_earrape = anti_earrape;
		for block in 0..BLOCKS {
			// Output block `block` is input block `block - 1`, i.e. the delayed one for block 0.
			let source = if block == 0 {
				&delayed[..]
			} else {
				&input[(block - 1) * BLOCK..block * BLOCK]
			};
			let is_square_curr = if block == 0 {
				self.delayed_is_square
			} else {
				frame_is_square
			};
			let end = (start + (1.0 - start) * release)
				.min(target(peaks[block], rms_blocks[block], is_square_curr))
				.min(target(
					peaks[block + 1],
					rms_blocks[block + 1],
					frame_is_square,
				));
			for (index, (out, sample)) in frame[block * BLOCK..(block + 1) * BLOCK]
				.iter_mut()
				.zip(source)
				.enumerate()
			{
				let gain = start + (end - start) * (index + 1) as f32 / BLOCK as f32;
				*out = self.shape_sample(sample * gain, anti_earrape);
			}
			start = end;
		}
		self.gain = start;
		self.delayed.copy_from_slice(&input[960 - BLOCK..]);
		self.delayed_peak = peaks[BLOCKS];
		self.delayed_rms = rms_blocks[BLOCKS];
		self.delayed_is_square = frame_is_square;
	}
	/// Final-mix peak backstop for `Output::process`. Avoids double-filtering, shared RMS
	/// ducking across isolated sources, and waveform state carryover past the 1 ms `Lead`
	/// block, while still bounding boosted output peaks (and extreme blasts when off).
	pub fn apply_peak_backstop(&mut self, frame: &mut Frame, anti_earrape: bool) {
		for sample in frame.iter_mut() {
			if !sample.is_finite() {
				*sample = 0.0;
			} else {
				*sample = sample.clamp(-MAX_INPUT_SAMPLE, MAX_INPUT_SAMPLE);
			}
		}
		let ceiling = if anti_earrape {
			ANTI_EARRAPE_CEILING
		} else {
			CEILING
		};
		let target = |peak: f32, raw_rms: f32| {
			let peak_gain = if !anti_earrape && peak > SAFETY_PEAK_TRIGGER {
				ANTI_EARRAPE_CEILING / peak
			} else if peak > ceiling {
				ceiling / peak
			} else {
				1.0
			};
			let rms_gain = if !anti_earrape && raw_rms > SAFETY_RMS_TRIGGER {
				(ANTI_EARRAPE_RMS_CEILING / raw_rms).min(1.0)
			} else {
				1.0
			};
			peak_gain.min(rms_gain)
		};
		let mut peaks = [0.0; BLOCKS + 1];
		let mut raw_rms_blocks = [0.0; BLOCKS + 1];
		peaks[0] = self.delayed_peak;
		raw_rms_blocks[0] = self.delayed_rms;
		for ((peak, raw), block) in peaks[1..]
			.iter_mut()
			.zip(raw_rms_blocks[1..].iter_mut())
			.zip(frame.as_chunks::<BLOCK>().0)
		{
			let (block_peak, raw_sq) = block
				.iter()
				.fold((0.0_f32, 0.0_f32), |(p, r), s| (p.max(s.abs()), r + s * s));
			*peak = block_peak;
			*raw = (raw_sq / BLOCK as f32).sqrt();
		}
		let input = *frame;
		let mut start = self.gain;
		if anti_earrape && !self.last_anti_earrape {
			start = start.min(target(peaks[0], raw_rms_blocks[0]));
		}
		self.last_anti_earrape = anti_earrape;
		for block in 0..BLOCKS {
			let source = if block == 0 {
				&self.delayed[..]
			} else {
				&input[(block - 1) * BLOCK..block * BLOCK]
			};
			let end = (start + (1.0 - start) * RELEASE)
				.min(target(peaks[block], raw_rms_blocks[block]))
				.min(target(peaks[block + 1], raw_rms_blocks[block + 1]));
			for (index, (out, sample)) in frame[block * BLOCK..(block + 1) * BLOCK]
				.iter_mut()
				.zip(source)
				.enumerate()
			{
				let gain = start + (end - start) * (index + 1) as f32 / BLOCK as f32;
				*out = (sample * gain).clamp(-1.0, 1.0);
			}
			start = end;
		}
		self.gain = start;
		self.delayed.copy_from_slice(&input[960 - BLOCK..]);
		self.delayed_peak = peaks[BLOCKS];
		self.delayed_rms = raw_rms_blocks[BLOCKS];
		self.delayed_is_square = false;
	}
}

/// Speaker volume, the limiter and its end-of-playback tail for one call's playback.
#[derive(Default)]
pub(crate) struct Output {
	gain: Ramp,
	limiter: Limiter,
	// Owner of the delayed block, i.e. of the next frame's first millisecond.
	delayed: Lead,
}
impl Output {
	pub fn reset(&mut self) {
		*self = Self::default();
	}
	/// Applies `volume` (0-200%) and runs the peak backstop on the mixed frame. Source-level
	/// anti-earrape filtering runs per speaker/stream before mixing so overlapping voices do
	/// not duck each other or carry filter residue past the 1 ms `Lead` boundary. With no
	/// frame, returns the faded tail.
	pub fn process(
		&mut self,
		frame: Option<PlaybackFrame>,
		volume: u16,
		anti_earrape: bool,
	) -> Option<PlaybackFrame> {
		let lead = std::mem::take(&mut self.delayed);
		let Some(mut frame) = frame else {
			self.gain.reset();
			return self.limiter.finish(false).map(|samples| PlaybackFrame {
				lead,
				..PlaybackFrame::from(samples)
			});
		};
		self.gain
			.apply(&mut frame.samples, f32::from(volume.min(200)) / 100.0);
		self.limiter
			.apply_peak_backstop(&mut frame.samples, anti_earrape);
		self.delayed = match &frame.presentation {
			Some(tag) if !frame.mixed => Lead::Stream(tag.clone()),
			_ => Lead::Call,
		};
		frame.lead = lead;
		Some(frame)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn boosted_speech_is_limited_smoothly_and_quiet_speech_passes_unchanged() {
		assert_eq!(gain(100), 1.0);
		assert!((gain(200) - 1.995).abs() < 0.001);
		assert!((gain(50) - 0.0562).abs() < 0.0001);
		assert_eq!(gain(0), 0.0);
		assert_eq!(gain(u16::MAX), gain(200));

		// Normal speech, a shout at 4x full scale, then speech that must recover to unity gain.
		let amplitude = |n: usize| if (9600..19200).contains(&n) { 4.0 } else { 0.5 };
		let source = |n: usize| {
			if n % 960 == 7 {
				0.0
			} else {
				(n as f32 * 0.031).sin() * amplitude(n)
			}
		};
		let mut limiter = Limiter::default();
		let mut previous = (0, 1.0);
		for frame in 0..30 {
			let mut output: Frame = std::array::from_fn(|i| source(frame * 960 + i));
			output[7] = f32::NAN;
			limiter.apply(&mut output, false);
			for (i, out) in output.iter().enumerate() {
				assert!(out.abs() <= CEILING + 1e-6, "frame={frame} sample={i}");
				let Some(n) = (frame * 960 + i).checked_sub(BLOCK) else {
					continue;
				};
				if n < 9600 - BLOCK {
					assert!(
						(out - source(n)).abs() < 1e-6,
						"quiet speech changed at {n}"
					);
				}
				if source(n).abs() > 0.05 {
					let gain = out / source(n);
					let limit = 0.02 * (n - previous.0) as f32;
					assert!((gain - previous.1).abs() <= limit, "gain stepped at {n}");
					previous = (n, gain);
				}
			}
		}
		assert!(limiter.gain > 0.9, "gain did not recover: {}", limiter.gain);
		// The delayed millisecond fades out when playback ends instead of being cut.
		let tail = limiter.finish(false).expect("speech was still delayed");
		assert!(tail[0].abs() > 0.0 && tail[47] == 0.0 && tail[48..].iter().all(|s| *s == 0.0));
		assert!(tail.iter().all(|s| s.abs() <= CEILING));
		assert!(limiter.finish(false).is_none());
		limiter.reset();
		let mut silent = [0.0; 960];
		limiter.apply(&mut silent, false);
		assert!(silent.iter().all(|s| *s == 0.0));
	}

	#[test]
	fn rekeyed_stream_samples_stay_marked_across_the_limiter_delay() {
		let clock = std::sync::Arc::new(crate::presentation::Clock::default());
		let stream = || PlaybackFrame {
			presentation: Some(clock.stamp(std::time::Instant::now())),
			..PlaybackFrame::from([0.5; 960])
		};
		let call = || Some(PlaybackFrame::from([0.25; 960]));
		let owner = |frame: &PlaybackFrame| match &frame.lead {
			Lead::Stream(tag) => Some(tag.is_current()),
			Lead::Call => None,
			Lead::Same => panic!("transport frames name their first millisecond"),
		};
		let mut output = Output::default();
		output.process(call(), 100, false);
		// A stream frame starts with the call's delayed millisecond, which must survive a rekey.
		let first = output.process(Some(stream()), 100, false).unwrap();
		assert_eq!(owner(&first), None);
		// The tail and a following call frame both start with stream audio; a rekey after
		// they were produced must still reach them.
		let tail = output.process(None, 100, false).unwrap();
		output.process(Some(stream()), 100, false);
		let next = output.process(call(), 100, false).unwrap();
		clock.reset();
		assert_eq!(owner(&tail), Some(false));
		assert_eq!(owner(&next), Some(false));
		assert_eq!(owner(&output.process(None, 100, false).unwrap()), None);
	}

	#[test]
	fn anti_earrape_caps_loud_spikes_below_stricter_ceiling() {
		let mut limiter = Limiter::default();
		for frame in 0..10 {
			let mut output: Frame =
				std::array::from_fn(|i| ((frame * 960 + i) as f32 * 0.05).sin() * 4.0);
			limiter.apply(&mut output, true);
			for (i, sample) in output.iter().enumerate() {
				assert!(
					sample.abs() <= ANTI_EARRAPE_CEILING + 1e-6,
					"frame={frame} sample={i} value={sample}"
				);
			}
		}
	}

	#[test]
	fn disabled_mode_still_catches_extreme_earrape_spikes() {
		let mut limiter = Limiter::default();
		for frame in 0..10 {
			let mut output: Frame =
				std::array::from_fn(|i| ((frame * 960 + i) as f32 * 0.05).sin() * 4.0);
			limiter.apply(&mut output, false);
			for (i, sample) in output.iter().enumerate() {
				assert!(
					sample.abs() <= ANTI_EARRAPE_CEILING + 1e-6,
					"frame={frame} sample={i} value={sample}"
				);
			}
		}
	}

	#[test]
	fn anti_earrape_ducks_square_waves_below_rms_floor() {
		let mut limiter = Limiter::default();
		let mut last_rms = 1.0_f32;
		for frame in 0..10 {
			let mut output: Frame = std::array::from_fn(|i| {
				if (frame * 960 + i) % 24 < 12 {
					0.69
				} else {
					-0.69
				}
			});
			limiter.apply(&mut output, true);
			last_rms = (output.iter().map(|s| s * s).sum::<f32>() / output.len() as f32).sqrt();
		}
		assert!(last_rms <= SQUARE_WAVE_RMS_CEILING + 0.05, "rms={last_rms}");
	}

	#[test]
	fn k_weighting_ducks_piercing_high_mid_tone_harder_than_low_tone() {
		let measure = |freq_hz: f32| {
			let mut limiter = Limiter::default();
			let mut last_rms = 0.0_f32;
			for frame in 0..10 {
				let mut output: Frame = std::array::from_fn(|i| {
					let t = (frame * 960 + i) as f32 / 48_000.0;
					(2.0 * std::f32::consts::PI * freq_hz * t).sin() * 0.5
				});
				limiter.apply(&mut output, true);
				last_rms = (output.iter().map(|s| s * s).sum::<f32>() / output.len() as f32).sqrt();
			}
			last_rms
		};
		let low_rms = measure(200.0);
		let screech_rms = measure(3_500.0);
		assert!(
			screech_rms < low_rms * 0.80,
			"screech={screech_rms} low={low_rms}"
		);
	}

	#[test]
	fn dc_offset_and_huge_finite_floats_are_contained() {
		let mut dc_lim = Limiter::default();
		let mut last_dc_rms = 1.0_f32;
		for _ in 0..10 {
			let mut dc: Frame = [1.0; 960];
			dc_lim.apply(&mut dc, true);
			last_dc_rms = (dc.iter().map(|s| s * s).sum::<f32>() / dc.len() as f32).sqrt();
		}
		assert!(
			last_dc_rms <= SQUARE_WAVE_RMS_CEILING + 0.05,
			"dc={last_dc_rms}"
		);

		let mut overflow_lim = Limiter::default();
		let mut huge: Frame = [1e30_f32; 960];
		overflow_lim.apply(&mut huge, true);
		assert!(
			huge.iter()
				.all(|s| s.is_finite() && s.abs() <= ANTI_EARRAPE_CEILING + 1e-6)
		);
	}

	#[test]
	fn slew_rate_limiter_tames_instant_polarity_flips() {
		let mut lim = Limiter::default();
		// Alternating full-scale polarity flips (24 kHz Nyquist click attack).
		let mut frame: Frame = std::array::from_fn(|i| if i % 2 == 0 { 1.0 } else { -1.0 });
		lim.apply(&mut frame, true);
		for pair in frame.windows(2) {
			let step = (pair[1] - pair[0]).abs();
			assert!(step <= MAX_SLEW_PER_SAMPLE + 1e-5, "step={step}");
		}
	}

	#[test]
	fn toggling_protection_on_revalidates_delayed_gain_and_stays_continuous() {
		let mut lim = Limiter::default();
		// Disabled frame ending with samples 912..924 at 0.9 (RMS 0.45, below disabled triggers).
		let mut disabled = [0.0; 960];
		disabled[912..924].fill(0.9);
		disabled[911] = 0.4;
		lim.apply(&mut disabled, false);
		let last_disabled = disabled[959];

		// Enabling protection must not overshoot 0.70 or jump from 0.0 at the boundary.
		let mut enabled = [0.0; 960];
		lim.apply(&mut enabled, true);
		assert!(
			(enabled[0] - last_disabled).abs() <= MAX_SLEW_PER_SAMPLE + 1e-5,
			"boundary step: last={last_disabled} first={}",
			enabled[0]
		);
		for (i, sample) in enabled.iter().enumerate() {
			assert!(
				sample.abs() <= ANTI_EARRAPE_CEILING + 1e-6,
				"sample={i} value={sample}"
			);
		}
	}

	#[test]
	fn enabled_finish_smooths_and_slew_limits_sparse_impulse_tail() {
		let mut lim = Limiter::default();
		let mut frame = [0.0; 960];
		// Sparse impulse in the final delayed block.
		frame[912] = 0.7;
		lim.apply(&mut frame, true);
		let tail = lim.finish(true).expect("delayed tail present");
		assert!(
			tail[0].abs() <= MAX_SLEW_PER_SAMPLE + 1e-5,
			"tail[0]={}",
			tail[0]
		);
		for pair in tail.windows(2) {
			let step = (pair[1] - pair[0]).abs();
			assert!(step <= MAX_SLEW_PER_SAMPLE + 1e-5, "step={step}");
		}
		assert!(tail[2 * BLOCK - 1].abs() < 1e-4);
	}

	#[test]
	fn output_backstop_bounds_boosted_volume_without_shared_rms_ducking() {
		let mut output = Output::default();
		// Moderate multi-speaker sum (peak 0.55, RMS 0.39 > 0.25) must NOT be RMS-ducked at
		// Output when anti-earrape is on (sources are already protected individually).
		let mut steady_peak = 0.0_f32;
		for f in 0..5 {
			let frame = PlaybackFrame::from(std::array::from_fn(|i| {
				((f * 960 + i) as f32 * 0.03).sin() * 0.55
			}));
			let out = output.process(Some(frame), 100, true).unwrap();
			if f == 4 {
				steady_peak = out.samples.iter().fold(0.0_f32, |p, s| p.max(s.abs()));
			}
		}
		assert!((steady_peak - 0.55).abs() < 0.01, "peak={steady_peak}");

		// Boosting speaker volume to 200% must still stay within the 0.70 peak ceiling.
		for f in 0..5 {
			let frame = PlaybackFrame::from(std::array::from_fn(|i| {
				((f * 960 + i) as f32 * 0.03).sin() * 0.55
			}));
			let out = output.process(Some(frame), 200, true).unwrap();
			for sample in out.samples {
				assert!(
					sample.abs() <= ANTI_EARRAPE_CEILING + 1e-6,
					"sample={sample}"
				);
			}
		}
	}

	#[test]
	fn bypass_crossfades_from_delayed_protected_output_without_phase_click() {
		let mut lim = Limiter::default();
		// 500 Hz sine phased so sample 911 is at positive peak (+0.2).
		let phase =
			std::f32::consts::FRAC_PI_2 - 2.0 * std::f32::consts::PI * 500.0 * 911.0 / 48_000.0;
		let sample_at = |n: usize| {
			(2.0 * std::f32::consts::PI * 500.0 * n as f32 / 48_000.0 + phase).sin() * 0.2
		};
		let mut first: Frame = std::array::from_fn(sample_at);
		lim.apply(&mut first, true);
		let last_enabled = first[959];

		// Switching to bypass crossfades cleanly instead of jumping directly to sample 960.
		let mut transition: Frame = std::array::from_fn(|i| sample_at(960 + i));
		lim.bypass(&mut transition);
		assert!(
			(transition[0] - last_enabled).abs() < 0.05,
			"boundary click: last={last_enabled} first={}",
			transition[0]
		);
		assert!(
			transition
				.windows(2)
				.all(|pair| (pair[1] - pair[0]).abs() < 0.05)
		);

		// Once settled in bypass, frames pass through bit-exact with zero delay.
		let expected: Frame = std::array::from_fn(|i| sample_at(1920 + i));
		let mut settled = expected;
		lim.bypass(&mut settled);
		assert_eq!(settled, expected);

		// Boosted bypass transitions do not hard-clip the first BLOCK samples to [-1, 1].
		let mut boosted_lim = Limiter::default();
		let mut protected = [0.5; 960];
		boosted_lim.apply(&mut protected, true);
		let mut boosted = [1.8; 960];
		boosted_lim.bypass(&mut boosted);
		assert!((boosted[BLOCK - 1] - 1.8).abs() < 1e-5);
		assert!((boosted[BLOCK] - boosted[BLOCK - 1]).abs() < 1e-5);
	}
}
