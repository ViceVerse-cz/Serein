//! Audio for the owned lane: Symphonia decodes AAC, Vorbis, FLAC, MP3 and ALAC, libopus
//! decodes Opus, and plain PCM is converted here. Output is stereo `f32` at the track's
//! rate, timed on a sample clock anchored to the container's timestamps.
use super::Packet;
use crate::video::{INVALID, UNSUPPORTED, mp4, webm};
use symphonia::core::{
	audio::{Channels, Position},
	codecs::audio::{
		AudioCodecId, AudioCodecParameters, AudioDecoder, AudioDecoderOptions,
		well_known::{CODEC_ID_AAC, CODEC_ID_ALAC, CODEC_ID_FLAC, CODEC_ID_MP3, CODEC_ID_VORBIS},
	},
	packet::Packet as CodecPacket,
	units::{Duration, Timestamp},
};

/// Longest decoded packet: FLAC's largest block.
const MAX_FRAMES: usize = 65_536;
/// Longest Opus packet: 120 ms at 48 kHz.
const OPUS_FRAMES: usize = 5760;
/// The sample clock follows decoded audio; a container timestamp this far from it is a gap
/// or a seek, and re-anchors the clock.
const DRIFT: f64 = 0.1;

/// Presentation time and stereo frames of one decoded packet.
pub(super) type Decoded = (f64, Vec<[f32; 2]>);

pub(super) enum Config {
	/// MPEG-4 AAC with its AudioSpecificConfig.
	Aac {
		config: Vec<u8>,
	},
	/// Mono or stereo Opus with its Q8 dB output gain.
	Opus {
		gain: i16,
	},
	/// The three Xiph-laced Vorbis headers.
	Vorbis {
		headers: Vec<u8>,
	},
	/// The 34-byte STREAMINFO block.
	Flac {
		stream_info: Vec<u8>,
	},
	Mp3,
	/// The ALAC magic cookie.
	Alac {
		cookie: Vec<u8>,
	},
	Pcm {
		float: bool,
		big_endian: bool,
		/// Bytes per sample.
		bytes: usize,
	},
}

pub(super) struct Track {
	pub config: Config,
	pub sample_rate: u32,
	pub channels: u16,
	/// Seconds of decoder delay included in every timestamp; the audio before it is dropped.
	pub delay: f64,
}

impl Track {
	pub(super) fn from_webm(track: &webm::AudioTrack) -> Result<Self, &'static str> {
		let private = &track.private;
		let (mut sample_rate, mut channels, mut delay) =
			(track.sample_rate, track.channels, track.codec_delay);
		let config = match track.codec {
			webm::Codec::Opus => {
				// OpusHead: version, channels, pre-skip, input rate, gain, mapping family.
				if private.len() < 19 || &private[..8] != b"OpusHead" || private[18] != 0 {
					return Err(UNSUPPORTED);
				}
				channels = u16::from(private[9]);
				sample_rate = 48_000;
				if delay <= 0.0 {
					delay = f64::from(u16::from_le_bytes([private[10], private[11]])) / 48_000.0;
				}
				Config::Opus {
					gain: i16::from_le_bytes([private[16], private[17]]),
				}
			}
			webm::Codec::Vorbis => Config::Vorbis {
				headers: private.clone(),
			},
			webm::Codec::Aac => {
				if private.len() < 2 || private.len() > 64 {
					return Err(UNSUPPORTED);
				}
				let config = mp4::aac_core(private).unwrap_or_else(|| private.clone());
				if let Some((rate, count)) = mp4::audio_specific_config(&config) {
					sample_rate = rate;
					channels = count;
				}
				Config::Aac { config }
			}
			// `fLaC`, one metadata block header, then STREAMINFO.
			webm::Codec::Flac => Config::Flac {
				stream_info: private
					.strip_prefix(b"fLaC")
					.and_then(|blocks| blocks.get(4..38))
					.ok_or(UNSUPPORTED)?
					.to_vec(),
			},
			webm::Codec::Mp3 => Config::Mp3,
			webm::Codec::Alac => Config::Alac {
				cookie: private.get(..24).ok_or(UNSUPPORTED)?.to_vec(),
			},
			webm::Codec::PcmInt(big_endian) if matches!(track.bit_depth, 16 | 24 | 32) => {
				Config::Pcm {
					float: false,
					big_endian,
					bytes: usize::from(track.bit_depth / 8),
				}
			}
			webm::Codec::PcmFloat if track.bit_depth == 32 => Config::Pcm {
				float: true,
				big_endian: false,
				bytes: 4,
			},
			_ => return Err(UNSUPPORTED),
		};
		Ok(Self {
			config,
			sample_rate,
			channels,
			delay,
		})
	}
}

enum Kind {
	Symphonia(Box<dyn AudioDecoder>),
	Opus(opus2::Decoder),
	Pcm {
		float: bool,
		big_endian: bool,
		bytes: usize,
	},
}

pub(super) struct Decoder {
	kind: Kind,
	rate: u32,
	channels: usize,
	delay: f64,
	/// Where the next decoded frame belongs, once a packet has anchored the clock.
	clock: Option<f64>,
	packets: u64,
	scratch: Vec<f32>,
}

impl Decoder {
	pub(super) fn new(track: &Track) -> Result<Self, &'static str> {
		if !(8000..=96_000).contains(&track.sample_rate) || !(1..=2).contains(&track.channels) {
			return Err(UNSUPPORTED);
		}
		let symphonia = |codec: AudioCodecId, extra: Option<&[u8]>| {
			let positions = Position::from_count(u32::from(track.channels)).ok_or(UNSUPPORTED)?;
			let mut parameters = AudioCodecParameters::new();
			parameters
				.for_codec(codec)
				.with_sample_rate(track.sample_rate)
				.with_channels(Channels::Positioned(positions));
			if let Some(extra) = extra {
				parameters.with_extra_data(extra.into());
			}
			let mut options = AudioDecoderOptions::default();
			options.gapless = false;
			symphonia::default::get_codecs()
				.make_audio_decoder(&parameters, &options)
				.map(Kind::Symphonia)
				.map_err(|_| UNSUPPORTED)
		};
		let kind = match &track.config {
			Config::Aac { config } => symphonia(CODEC_ID_AAC, Some(config))?,
			Config::Vorbis { headers } => symphonia(CODEC_ID_VORBIS, Some(headers))?,
			Config::Flac { stream_info } => symphonia(CODEC_ID_FLAC, Some(stream_info))?,
			Config::Alac { cookie } => symphonia(CODEC_ID_ALAC, Some(cookie))?,
			Config::Mp3 => symphonia(CODEC_ID_MP3, None)?,
			Config::Opus { gain } => {
				if track.sample_rate != 48_000 {
					return Err(UNSUPPORTED);
				}
				let mut decoder = opus2::Decoder::new(
					48_000,
					if track.channels == 1 {
						opus2::Channels::Mono
					} else {
						opus2::Channels::Stereo
					},
				)
				.map_err(|_| UNSUPPORTED)?;
				decoder
					.set_gain(i32::from(*gain))
					.map_err(|_| UNSUPPORTED)?;
				Kind::Opus(decoder)
			}
			Config::Pcm {
				float,
				big_endian,
				bytes,
			} => Kind::Pcm {
				float: *float,
				big_endian: *big_endian,
				bytes: *bytes,
			},
		};
		Ok(Self {
			kind,
			rate: track.sample_rate,
			channels: usize::from(track.channels),
			delay: track.delay,
			clock: None,
			packets: 0,
			scratch: Vec::new(),
		})
	}

	pub(super) fn sample_rate(&self) -> u32 {
		self.rate
	}

	/// Seconds of audio to decode ahead of a seek target.
	pub(super) fn pre_roll(&self) -> f64 {
		if matches!(self.kind, Kind::Opus(_)) {
			super::OPUS_PRE_ROLL
		} else {
			0.0
		}
	}

	/// Forgets decoder history after a seek.
	pub(super) fn reset(&mut self) {
		match &mut self.kind {
			Kind::Symphonia(decoder) => decoder.reset(),
			Kind::Opus(decoder) => {
				let _ = decoder.reset_state();
			}
			Kind::Pcm { .. } => {}
		}
		self.clock = None;
	}

	/// Decodes one packet to (presentation time, stereo frames). `None` when the packet
	/// produced nothing to play: decoder start-up, or audio before the timeline's zero.
	pub(super) fn decode(&mut self, packet: &Packet) -> Result<Option<Decoded>, &'static str> {
		if packet.data.is_empty() {
			return Err(INVALID);
		}
		let channels = self.channels;
		self.scratch.clear();
		match &mut self.kind {
			Kind::Symphonia(decoder) => {
				let codec_packet = CodecPacket::new(
					0,
					Timestamp::new(self.packets as i64),
					Duration::new(1),
					packet.data.as_slice(),
				);
				self.packets += 1;
				let decoded = decoder.decode(&codec_packet).map_err(|_| INVALID)?;
				if decoded.frames() > 0
					&& (decoded.spec().rate() != self.rate
						|| decoded.spec().channels().count() != channels
						|| decoded.frames() > MAX_FRAMES)
				{
					return Err(UNSUPPORTED);
				}
				self.scratch.resize(decoded.samples_interleaved(), 0.0);
				decoded.copy_to_slice_interleaved(&mut self.scratch);
			}
			Kind::Opus(decoder) => {
				self.scratch.resize(OPUS_FRAMES * channels, 0.0);
				let frames = decoder
					.decode_float(&packet.data, &mut self.scratch, false)
					.map_err(|_| INVALID)?;
				self.scratch.truncate(frames * channels);
			}
			Kind::Pcm {
				float,
				big_endian,
				bytes,
			} => {
				let (float, big_endian, bytes) = (*float, *big_endian, *bytes);
				if !packet.data.len().is_multiple_of(bytes * channels) {
					return Err(INVALID);
				}
				self.scratch
					.extend(packet.data.chunks_exact(bytes).map(|sample| {
						// Left-align into 32 bits, most significant byte first.
						let mut wide = [0_u8; 4];
						for (index, byte) in sample.iter().enumerate() {
							let at = if big_endian { index } else { bytes - 1 - index };
							wide[at] = *byte;
						}
						if float {
							f32::from_be_bytes(wide)
						} else {
							i32::from_be_bytes(wide) as f32 / 2_147_483_648.0
						}
					}));
			}
		}
		let mut frames: Vec<[f32; 2]> = self
			.scratch
			.chunks_exact(channels)
			.map(|frame| {
				let left = frame[0];
				let right = if channels == 2 { frame[1] } else { left };
				[left, right].map(|sample| {
					if sample.is_finite() {
						sample.clamp(-1.0, 1.0)
					} else {
						0.0
					}
				})
			})
			.collect();
		if frames.is_empty() {
			return Ok(None);
		}
		let rate = f64::from(self.rate);
		let stored = packet.pts - self.delay;
		let start = match self.clock {
			Some(clock) if packet.laced || (clock - stored).abs() < DRIFT => clock,
			_ => stored,
		};
		self.clock = Some(start + frames.len() as f64 / rate);
		if start >= 0.0 {
			return Ok(Some((start, frames)));
		}
		// The timeline starts inside this packet, or after it.
		let skip = (-start * rate).round() as usize;
		if skip >= frames.len() {
			return Ok(None);
		}
		frames.drain(..skip);
		Ok(Some((start + skip as f64 / rate, frames)))
	}
}
