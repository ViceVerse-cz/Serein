//! One bounded decoder and reorder window per remote speaker heard recently.
use crate::{Frame, crypto::MAX_MEMBERS, jitter::Jitter};
use opus2::{Channels, Decoder};
use std::collections::BTreeMap;

pub(crate) const SOURCE_BUDGET_EXCEEDED: &str = "Voice source budget exceeded";
/// Voices decoded at once. A larger call reuses the decoder of whoever was quiet the longest.
const MAX_DECODERS: usize = 63;
/// Playout ticks (200 ms) without audio before a speaker may lose the decoder to another.
const IDLE_TICKS: u16 = 10;
/// Consecutive malformed Opus decode failures before resetting a speaker's decoder state.
/// Resetting the counter before `Decoder::new` intentionally throttles retries to once per
/// 8 failed packets so a failure under resource pressure does not spin allocations per packet.
const MAX_CONSECUTIVE_DECODE_ERRORS: u8 = 8;

struct Speaker {
	user: u64,
	ssrc: u32,
	decoder: Decoder,
	jitter: Jitter,
	pcm: Box<[f32; 5760]>,
	offset: usize,
	length: usize,
	activity: u8,
	/// Playout ticks since this speaker last had audio.
	idle: u16,
	/// Consecutive Opus decode failures for this speaker; reset on a valid decode.
	decode_errors: u8,
	gain: crate::limiter::Ramp,
	/// Per-speaker limiter so one loud/abusive user only ducks themselves, not the whole call.
	limiter: crate::limiter::Limiter,
}
#[derive(Default)]
pub(crate) struct Mixer {
	/// The announced user of every audio SSRC, with or without a decoder.
	sources: BTreeMap<u32, u64>,
	speakers: Vec<Speaker>,
}
impl Mixer {
	pub fn announce(&mut self, user: u64, ssrc: u32) -> Result<(), &'static str> {
		match self.sources.get(&ssrc) {
			Some(owner) if *owner == user => return Ok(()),
			Some(_) => return Err("Voice SSRC belongs to another participant"),
			None => {}
		}
		self.remove(user);
		if self.sources.len() >= MAX_MEMBERS {
			return Err(SOURCE_BUDGET_EXCEEDED);
		}
		self.sources.insert(ssrc, user);
		Ok(())
	}
	pub fn remove(&mut self, user: u64) {
		self.sources.retain(|_, owner| *owner != user);
		self.speakers.retain(|s| s.user != user);
	}
	pub fn user(&self, ssrc: u32) -> Option<u64> {
		self.sources.get(&ssrc).copied()
	}
	pub fn push(&mut self, ssrc: u32, sequence: u16, opus: Vec<u8>) {
		if let Some(speaker) = self.speaker(ssrc) {
			speaker.jitter.push(sequence, opus);
		}
	}
	/// The announced speaker's decoder, opened on their first packet. `None` when every decoder
	/// is busy with someone audible.
	fn speaker(&mut self, ssrc: u32) -> Option<&mut Speaker> {
		if let Some(index) = self.speakers.iter().position(|s| s.ssrc == ssrc) {
			return self.speakers.get_mut(index);
		}
		let user = self.user(ssrc)?;
		if self.speakers.len() >= MAX_DECODERS {
			let (index, quietest) = self
				.speakers
				.iter()
				.enumerate()
				.max_by_key(|(_, speaker)| speaker.idle)?;
			if quietest.idle < IDLE_TICKS {
				return None;
			}
			self.speakers.swap_remove(index);
		}
		self.speakers.push(Speaker {
			user,
			ssrc,
			decoder: Decoder::new(48_000, Channels::Mono).ok()?,
			jitter: Jitter::default(),
			pcm: Box::new([0.0; 5760]),
			offset: 0,
			length: 0,
			activity: 0,
			idle: 0,
			decode_errors: 0,
			gain: crate::limiter::Ramp::default(),
			limiter: crate::limiter::Limiter::default(),
		});
		self.speakers.last_mut()
	}
	pub fn clear(&mut self) {
		for speaker in &mut self.speakers {
			speaker.jitter.clear();
			speaker.pcm.fill(0.0);
			speaker.offset = 0;
			speaker.length = 0;
			speaker.activity = 0;
			speaker.decode_errors = 0;
			speaker.gain.reset();
			speaker.limiter.reset();
		}
	}
	pub fn speaking(&self) -> impl Iterator<Item = u64> + '_ {
		self.speakers
			.iter()
			.filter(|s| s.activity > 0)
			.map(|s| s.user)
	}
	/// Mix one 20ms frame, preserving up to 120ms packets without bursting playback queues.
	#[cfg(test)]
	pub fn pop(&mut self) -> (Option<Frame>, bool) {
		self.pop_with_volumes(&[], false)
	}
	pub fn pop_with_volumes(
		&mut self,
		volumes: &[(u64, u16)],
		anti_earrape: bool,
	) -> (Option<Frame>, bool) {
		let mut output = [0.0; 960];
		let mut active = false;
		let mut heard = false;
		for speaker in &mut self.speakers {
			let gain = crate::limiter::gain(
				volumes
					.iter()
					.take(64)
					.find(|(user, _)| *user == speaker.user)
					.map_or(100, |(_, percent)| *percent),
			);
			let mut frame = [0.0; 960];
			let mut energy = 0.0;
			let mut filled = 0;
			let mut decoded = 0;
			while filled < output.len() {
				if speaker.offset == speaker.length {
					// The shortest supported packet is 2.5ms: at most eight decodes per tick.
					if decoded == 8 {
						break;
					}
					let Some(opus) = speaker.jitter.pop() else {
						break;
					};
					decoded += 1;
					let limit = if opus.is_empty() {
						// Preserve the lost packet duration; long concealment drains over 20ms ticks.
						speaker
							.decoder
							.get_last_packet_duration()
							.unwrap_or(960)
							.clamp(120, 5760) as usize
					} else {
						speaker.pcm.len()
					};
					let length =
						match speaker
							.decoder
							.decode_float(&opus, &mut speaker.pcm[..limit], false)
						{
							Ok(length) if length <= limit => {
								speaker.decode_errors = 0;
								length
							}
							_ => {
								speaker.decode_errors = speaker.decode_errors.saturating_add(1);
								if speaker.decode_errors >= MAX_CONSECUTIVE_DECODE_ERRORS {
									speaker.decode_errors = 0;
									speaker.pcm.fill(0.0);
									speaker.offset = 0;
									speaker.length = 0;
									speaker.limiter.reset();
									if let Ok(fresh) = Decoder::new(48_000, Channels::Mono) {
										speaker.decoder = fresh;
									}
								}
								continue;
							}
						};
					speaker.offset = 0;
					speaker.length = length;
					heard |= !opus.is_empty() && opus != davey::OPUS_SILENCE_PACKET;
				}
				let count = (output.len() - filled).min(speaker.length - speaker.offset);
				for (index, (dst, sample)) in frame[filled..filled + count]
					.iter_mut()
					.zip(&speaker.pcm[speaker.offset..speaker.offset + count])
					.enumerate()
				{
					if sample.is_finite() {
						*dst = sample * speaker.gain.at(gain, filled + index);
						energy += sample * sample;
					}
				}
				speaker.offset += count;
				filled += count;
			}
			speaker.gain.finish(gain);
			if filled > 0 {
				if anti_earrape {
					speaker.limiter.apply(&mut frame, true);
				} else {
					speaker.limiter.bypass(&mut frame);
				}
				for (mixed, sample) in output.iter_mut().zip(frame) {
					*mixed += sample;
				}
				active = true;
			} else if anti_earrape || speaker.limiter.was_protected() {
				if let Some(tail) = speaker.limiter.finish(true) {
					for (mixed, sample) in output.iter_mut().zip(tail) {
						*mixed += sample;
					}
					active = true;
				}
			} else {
				speaker.limiter.reset();
			}
			speaker.idle = if filled == 0 {
				speaker.idle.saturating_add(1)
			} else {
				0
			};
			speaker.activity = crate::activity::hold(energy, speaker.activity);
		}
		// Boosted or simultaneous speakers may exceed full scale; the transport limiter bounds it.
		(active.then_some(output), heard)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use opus2::{Application, Encoder};
	fn opus(frequency: f32) -> Vec<u8> {
		let mut encoder = Encoder::new(48_000, Channels::Mono, Application::Voip).unwrap();
		let pcm: Frame = std::array::from_fn(|i| (i as f32 * frequency).sin() * 0.2);
		let mut encoded = [0; 1275];
		let length = encoder.encode_float(&pcm, &mut encoded).unwrap();
		encoded[..length].to_vec()
	}
	#[test]
	fn independent_streams_mix_on_one_clock_and_release_on_leave() {
		let mut together = Mixer::default();
		let mut alice = Mixer::default();
		let mut bob = Mixer::default();
		for (user, ssrc, single, frequency) in [(1, 11, &mut alice, 0.03), (2, 22, &mut bob, 0.08)]
		{
			together.announce(user, ssrc).unwrap();
			single.announce(user, ssrc).unwrap();
			// Same sequence from separate SSRCs must never collide or share decoder state.
			let packet = opus(frequency);
			together.push(ssrc, 7, packet.clone());
			single.push(ssrc, 7, packet);
		}
		assert!(together.announce(3, 11).is_err());
		for _ in 0..2 {
			assert!(together.pop().0.is_none());
			assert!(alice.pop().0.is_none());
			assert!(bob.pop().0.is_none());
		}
		let mixed = together.pop().0.unwrap();
		let a = alice.pop().0.unwrap();
		let b = bob.pop().0.unwrap();
		assert!(a.iter().any(|s| s.abs() > 0.01));
		assert!(b.iter().any(|s| s.abs() > 0.01));
		for i in 0..960 {
			assert!((mixed[i] - (a[i] + b[i])).abs() < 0.0001);
		}
		together.remove(1);
		assert_eq!(together.user(11), None);
		together.clear();
		assert!(together.pop().0.is_none());

		// Everyone in a 250-person call can be heard, with a bounded number of decoders.
		let mut crowd = Mixer::default();
		for user in 1..=250u32 {
			crowd.announce(u64::from(user), user).unwrap();
		}
		for user in 1..=250u32 {
			crowd.push(user, 1, opus(0.03));
			if user % 50 == 0 {
				for _ in 0..30 {
					crowd.pop();
				}
			}
			assert_eq!(crowd.speakers.last().unwrap().user, u64::from(user));
			assert!(crowd.speakers.len() <= MAX_DECODERS);
		}
		// A decoder in use is never taken: the extra voice is skipped instead.
		let mut busy = Mixer::default();
		for user in 1..=64u32 {
			busy.announce(u64::from(user), user).unwrap();
			busy.push(user, 1, opus(0.03));
		}
		assert_eq!(busy.speakers.len(), MAX_DECODERS);
		assert!(busy.speakers.iter().all(|speaker| speaker.user != 64));

		{
			let mut mixer = Mixer::default();
			for (user, ssrc) in [(1, 11), (2, 22)] {
				mixer.announce(user, ssrc).unwrap();
				mixer.speaker(ssrc).unwrap();
			}
			for (volumes, expected) in [
				(vec![], 0.3),
				(vec![(1, 0)], 0.2),
				(vec![(1, 50), (2, 200)], 0.40468),
				(vec![(1, 200), (2, 0)], 0.19953),
				(vec![(1, 0), (2, 0)], 0.0),
				(vec![(99, 0)], 0.3),
				(vec![(1, u16::MAX)], 0.39953),
			] {
				// A volume change glides over one frame instead of stepping, then holds.
				for ramp in [true, false] {
					for speaker in &mut mixer.speakers {
						speaker.pcm.fill(speaker.user as f32 * 0.1);
						speaker.offset = 0;
						speaker.length = 960;
					}
					let frame = mixer.pop_with_volumes(&volumes, false).0.unwrap();
					assert!((frame[959] - expected).abs() < 0.0001);
					if ramp {
						assert!(
							frame
								.windows(2)
								.all(|pair| (pair[1] - pair[0]).abs() < 0.001)
						);
					} else {
						assert!(frame.iter().all(|s| (*s - expected).abs() < 0.0001));
					}
					assert_eq!(mixer.speaking().count(), 2);
				}
			}
		}
	}
	#[test]
	fn short_packets_fill_realtime_ticks_without_silence_or_reorder_starvation() {
		for samples in [120, 240, 480, 960, 2880] {
			let mut mixer = Mixer::default();
			mixer.announce(1, 11).unwrap();
			let mut encoder = Encoder::new(48_000, Channels::Mono, Application::Audio).unwrap();
			let mut reference = Decoder::new(48_000, Channels::Mono).unwrap();
			let mut expected = std::collections::VecDeque::new();
			let mut sequence = 0;
			let mut played = 0;
			for tick in 0..18 {
				// Packets arrive at their actual duration, before the shared 20ms playout tick.
				let packets = if samples <= 960 {
					960 / samples
				} else {
					usize::from(tick % 3 == 0)
				};
				for _ in 0..packets {
					let pcm: Vec<_> = (0..samples)
						.map(|index| {
							((usize::from(sequence) * samples + index) as f32 * 0.037).sin() * 0.2
						})
						.collect();
					let mut encoded = [0; 1275];
					let len = encoder.encode_float(&pcm, &mut encoded).unwrap();
					let packet = &encoded[..len];
					let mut decoded = [0.0; 5760];
					let length = reference.decode_float(packet, &mut decoded, false).unwrap();
					assert_eq!(length, samples);
					expected.extend(decoded[..length].iter().copied());
					mixer.push(11, sequence, packet.to_vec());
					sequence = sequence.wrapping_add(1);
				}
				if let Some(frame) = mixer.pop().0 {
					played += 1;
					for actual in frame {
						let expected = expected
							.pop_front()
							.expect("playout cannot outrun received PCM");
						assert!(
							(actual - expected).abs() < 0.0001,
							"duration={samples} tick={tick}"
						);
					}
				}
			}
			assert!(
				played >= 16,
				"duration={samples}: short packets must not starve"
			);
		}
	}

	#[test]
	fn packet_loss_preserves_short_and_long_packet_timing() {
		for samples in [240, 2880, 5760] {
			let mut mixer = Mixer::default();
			mixer.announce(1, 11).unwrap();
			let mut encoder = Encoder::new(48_000, Channels::Mono, Application::Audio).unwrap();
			encoder.set_bitrate(opus2::Bitrate::Bits(32_000)).unwrap();
			let mut reference = Decoder::new(48_000, Channels::Mono).unwrap();
			let mut expected = Vec::new();
			for sequence in 0..4 {
				let mut encoded = [0; 1275];
				let input: Vec<f32> = (0..samples.min(2880))
					.map(|i| (i as f32 * 0.037).sin() * 0.2)
					.collect();
				let mut len = encoder.encode_float(&input, &mut encoded).unwrap();
				if samples == 5760 {
					// A valid 120ms Opus packet can aggregate two matching 60ms packets.
					let packet = encoded[..len].to_vec();
					len = opus2::Repacketizer::new()
						.unwrap()
						.combine(&[&packet, &packet], &mut encoded)
						.unwrap();
				}
				let mut decoded = vec![0.0; samples];
				let packet = if sequence == 1 {
					&[][..]
				} else {
					&encoded[..len]
				};
				assert_eq!(
					reference.decode_float(packet, &mut decoded, false).unwrap(),
					samples
				);
				expected.extend(decoded);
				if sequence != 1 {
					mixer.push(11, sequence, packet.to_vec());
				}
			}
			assert!(mixer.pop().0.is_none());
			assert!(mixer.pop().0.is_none());
			for expected in expected.as_chunks::<960>().0 {
				let frame = mixer.pop().0.expect("one 20ms frame per playout tick");
				for (actual, expected) in frame.iter().zip(expected) {
					assert!(
						(actual - expected).abs() < 0.0001,
						"packet duration={samples}"
					);
				}
			}
		}
	}

	#[test]
	fn anti_earrape_isolates_loud_speaker_without_ducking_quiet_speaker() {
		let mut together = Mixer::default();
		let mut quiet_only = Mixer::default();
		let mut loud_only = Mixer::default();
		for (user, ssrc) in [(1, 11), (2, 22)] {
			together.announce(user, ssrc).unwrap();
			together.speaker(ssrc).unwrap();
		}
		quiet_only.announce(1, 11).unwrap();
		quiet_only.speaker(11).unwrap();
		loud_only.announce(2, 22).unwrap();
		loud_only.speaker(22).unwrap();

		let mut diff_max = 0.0_f32;
		for tick in 0..8 {
			for (i, sample) in together.speakers[0].pcm[..960].iter_mut().enumerate() {
				let v = ((tick * 960 + i) as f32 * 0.03).sin() * 0.2;
				*sample = v;
				quiet_only.speakers[0].pcm[i] = v;
			}
			for (i, sample) in together.speakers[1].pcm[..960].iter_mut().enumerate() {
				let v = if (tick * 960 + i) % 24 < 12 {
					1.0
				} else {
					-1.0
				};
				*sample = v;
				loud_only.speakers[0].pcm[i] = v;
			}
			for speaker in together
				.speakers
				.iter_mut()
				.chain(quiet_only.speakers.iter_mut())
				.chain(loud_only.speakers.iter_mut())
			{
				speaker.offset = 0;
				speaker.length = 960;
			}
			let mixed = together.pop_with_volumes(&[], true).0.unwrap();
			let quiet = quiet_only.pop_with_volumes(&[], true).0.unwrap();
			let loud = loud_only.pop_with_volumes(&[], true).0.unwrap();
			for i in 0..960 {
				diff_max = diff_max.max((mixed[i] - (quiet[i] + loud[i])).abs());
			}
		}
		assert!(diff_max < 1e-5, "per-speaker isolation drifted: {diff_max}");
	}
}
