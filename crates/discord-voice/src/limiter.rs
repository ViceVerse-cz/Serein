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
	gain: f32,
	lpf_state: f32,
	prev_out: f32,
	k_weight: KWeighting,
}
impl Default for Limiter {
	fn default() -> Self {
		Self {
			delayed: [0.0; BLOCK],
			delayed_peak: 0.0,
			delayed_rms: 0.0,
			gain: 1.0,
			lpf_state: 0.0,
			prev_out: 0.0,
			k_weight: KWeighting::default(),
		}
	}
}
impl Limiter {
	pub fn reset(&mut self) {
		*self = Self::default();
	}
	/// Ends playback after the last frame: the 1 ms still delayed fades out instead of
	/// being dropped mid-waveform.
	pub fn finish(&mut self) -> Option<Frame> {
		if self.delayed_peak == 0.0 {
			self.reset();
			return None;
		}
		let mut frame = [0.0; 960];
		let start = self.gain;
		for (index, (out, sample)) in frame.iter_mut().zip(self.delayed).enumerate() {
			let gain = start * (1.0 - (index + 1) as f32 / BLOCK as f32);
			*out = (sample * gain).clamp(-1.0, 1.0);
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
		let target = |peak: f32, rms: f32| {
			let peak_gain = if !anti_earrape && peak > SAFETY_PEAK_TRIGGER {
				ANTI_EARRAPE_CEILING / peak
			} else if peak > ceiling {
				ceiling / peak
			} else {
				1.0
			};
			let rms_gain = if anti_earrape {
				if rms > SQUARE_WAVE_RMS_FLOOR && peak / rms < SQUARE_WAVE_CREST {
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
			self.prev_out = 0.0;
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
		for ((peak, rms), block) in peaks[1..]
			.iter_mut()
			.zip(rms_blocks[1..].iter_mut())
			.zip(frame.as_chunks::<BLOCK>().0)
		{
			let (block_peak, raw_sq, weighted_sq) =
				block.iter().fold((0.0_f32, 0.0_f32, 0.0_f32), |(p, r, w), s| {
					let weighted = if anti_earrape {
						self.k_weight.process(*s)
					} else {
						*s
					};
					(p.max(s.abs()), r + s * s, w + weighted * weighted)
				});
			*peak = block_peak;
			let raw_rms = (raw_sq / BLOCK as f32).sqrt();
			let weighted_rms = (weighted_sq / BLOCK as f32).sqrt();
			// Use max(raw_rms, weighted_rms) so pure DC offsets / sub-bass rail locks
			// (which BS.1770 high-pass attenuates) cannot bypass RMS/square-wave limiting.
			*rms = raw_rms.max(weighted_rms);
		}
		let input = *frame;
		let mut start = self.gain;
		for block in 0..BLOCKS {
			// Output block `block` is input block `block - 1`, i.e. the delayed one for block 0.
			let source = if block == 0 {
				&self.delayed[..]
			} else {
				&input[(block - 1) * BLOCK..block * BLOCK]
			};
			let end = (start + (1.0 - start) * release)
				.min(target(peaks[block], rms_blocks[block]))
				.min(target(peaks[block + 1], rms_blocks[block + 1]));
			for (index, (out, sample)) in frame[block * BLOCK..(block + 1) * BLOCK]
				.iter_mut()
				.zip(source)
				.enumerate()
			{
				let gain = start + (end - start) * (index + 1) as f32 / BLOCK as f32;
				let mut value = sample * gain;
				if anti_earrape {
					value *= ANTI_EARRAPE_HEADROOM;
					self.lpf_state += ANTI_EARRAPE_LPF_ALPHA * (value - self.lpf_state);
					value = self.lpf_state;
					let delta = value - self.prev_out;
					if delta.abs() > MAX_SLEW_PER_SAMPLE {
						value = self.prev_out + delta.signum() * MAX_SLEW_PER_SAMPLE;
					}
					self.prev_out = value;
				}
				*out = value.clamp(-1.0, 1.0);
			}
			start = end;
		}
		self.gain = start;
		self.delayed.copy_from_slice(&input[960 - BLOCK..]);
		self.delayed_peak = peaks[BLOCKS];
		self.delayed_rms = rms_blocks[BLOCKS];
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
	/// Applies `volume` (0-200%) and limits the frame. With `anti_earrape` enabled, applies a
	/// stricter peak ceiling and slower recovery to tame sudden loud spikes. With no frame,
	/// returns the faded tail. Each frame records who owns its first millisecond, so playback
	/// can still discard a rekeyed stream's samples without dropping call audio next to them.
	pub fn process(
		&mut self,
		frame: Option<PlaybackFrame>,
		volume: u16,
		anti_earrape: bool,
	) -> Option<PlaybackFrame> {
		let lead = std::mem::take(&mut self.delayed);
		let Some(mut frame) = frame else {
			self.gain.reset();
			return self.limiter.finish().map(|samples| PlaybackFrame {
				lead,
				..PlaybackFrame::from(samples)
			});
		};
		self.gain
			.apply(&mut frame.samples, f32::from(volume.min(200)) / 100.0);
		self.limiter.apply(&mut frame.samples, anti_earrape);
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
		let tail = limiter.finish().expect("speech was still delayed");
		assert!(tail[0].abs() > 0.0 && tail[47] == 0.0 && tail[48..].iter().all(|s| *s == 0.0));
		assert!(tail.iter().all(|s| s.abs() <= CEILING));
		assert!(limiter.finish().is_none());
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
			let mut output: Frame = std::array::from_fn(|i| {
				((frame * 960 + i) as f32 * 0.05).sin() * 4.0
			});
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
			let mut output: Frame =
				std::array::from_fn(|i| if (frame * 960 + i) % 24 < 12 { 0.69 } else { -0.69 });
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
				last_rms =
					(output.iter().map(|s| s * s).sum::<f32>() / output.len() as f32).sqrt();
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
		assert!(last_dc_rms <= SQUARE_WAVE_RMS_CEILING + 0.05, "dc={last_dc_rms}");

		let mut overflow_lim = Limiter::default();
		let mut huge: Frame = [1e30_f32; 960];
		overflow_lim.apply(&mut huge, true);
		assert!(huge.iter().all(|s| s.is_finite() && s.abs() <= ANTI_EARRAPE_CEILING + 1e-6));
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
}
