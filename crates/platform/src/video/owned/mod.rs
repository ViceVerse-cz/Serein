//! The owned lane: this crate's bounded MP4 and WebM demuxers feeding decoders Serein
//! brings itself, for what the operating system's player cannot open. Video goes through
//! VideoToolbox on macOS (H.264, HEVC, VP9, hardware AV1), rav1d for AV1 and OpenH264 for
//! H.264 elsewhere; audio through Symphonia and libopus. The interface is the system
//! decoders': bounded pictures and stereo PCM pulled one sample at a time.
mod audio;
mod av1;
mod h264;
#[cfg(target_os = "macos")]
mod vt;

use super::{
	Color, INVALID, Info, Layout, MAX_BYTES, MAX_LIVE_PIXELS, Picture, ReadSeek, Sample, TOO_LARGE,
	UNSUPPORTED, mp4, picture::pack_plane, webm,
};
use std::{collections::VecDeque, io::SeekFrom};

/// Largest source picture the software decoders accept: twice the playback surface, which
/// they then halve. VideoToolbox scales larger sources itself.
const MAX_SOURCE_PIXELS: u64 = 2 * MAX_LIVE_PIXELS;
/// Decoded pictures waiting to be handed out; decoders release a few at once when they
/// reorder or reach the end of the stream.
const MAX_READY: usize = 32;
const MAX_AUDIO_PACKET: usize = webm::MAX_AUDIO_BLOCK;
/// Opus needs 80 ms of decoded audio before a seek target to converge.
const OPUS_PRE_ROLL: f64 = 0.08;

/// One compressed sample in decode order.
// Decode times and the HEVC and VP9 configurations are consumed by VideoToolbox only.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct Packet {
	pts: f64,
	/// Decode time, where the container records one.
	dts: Option<f64>,
	key: bool,
	/// The timestamp was derived from a laced block rather than stored.
	laced: bool,
	data: Vec<u8>,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
enum VideoConfig {
	H264 {
		nal_length: u8,
		parameter_sets: Vec<Vec<u8>>,
	},
	Hevc {
		nal_length: u8,
		parameter_sets: Vec<Vec<u8>>,
	},
	/// An `av1C` record, or nothing when the container carried none.
	Av1 { record: Vec<u8> },
	/// A `vpcC` record with its version and flags.
	Vp9 { record: Vec<u8> },
}

struct Tracks {
	video: VideoConfig,
	width: u32,
	height: u32,
	rotation: u16,
	audio: Option<audio::Track>,
	duration: f64,
	/// Seconds a picture may present before it decodes; zero or negative.
	#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
	lead: f64,
}

/// A decoded picture on its way out.
enum Held {
	Packed(Picture),
	#[cfg(target_os = "macos")]
	Surface(super::Surface),
}

struct Mp4 {
	source: Box<dyn ReadSeek>,
	movie: mp4::Movie,
	video_cursor: usize,
	audio_cursor: usize,
}

impl Mp4 {
	fn read(&mut self, entry: mp4::SampleEntry, limit: usize) -> Result<Vec<u8>, &'static str> {
		let size = entry.size as usize;
		if size == 0 || size > limit {
			return Err(INVALID);
		}
		self.source
			.seek(SeekFrom::Start(entry.offset))
			.map_err(|_| INVALID)?;
		let mut bytes = vec![0; size];
		self.source.read_exact(&mut bytes).map_err(|_| INVALID)?;
		Ok(bytes)
	}

	fn video(&mut self) -> Result<Option<Packet>, &'static str> {
		let track = &self.movie.video.track;
		let Some(entry) = track.samples.get(self.video_cursor).copied() else {
			return Ok(None);
		};
		let (pts, dts) = (
			track.seconds(entry.pts),
			track.seconds(i64::try_from(entry.dts).map_err(|_| INVALID)?),
		);
		self.video_cursor += 1;
		Ok(Some(Packet {
			pts,
			dts: Some(dts),
			key: entry.sync,
			laced: false,
			data: self.read(entry, MAX_BYTES)?,
		}))
	}

	fn audio(&mut self) -> Result<Option<Packet>, &'static str> {
		let Some(track) = &self.movie.audio else {
			return Ok(None);
		};
		let Some(entry) = track.track.samples.get(self.audio_cursor).copied() else {
			return Ok(None);
		};
		let pts = track.track.seconds(entry.pts);
		self.audio_cursor += 1;
		Ok(Some(Packet {
			pts,
			dts: None,
			key: true,
			laced: false,
			data: self.read(entry, MAX_AUDIO_PACKET)?,
		}))
	}

	/// Decoding restarts at the last keyframe at or before the target; the caller drops or
	/// previews what precedes it.
	fn seek(&mut self, seconds: f64, pre_roll: f64) {
		self.seek_video(seconds);
		if let Some(track) = &self.movie.audio {
			let ticks = track.track.ticks((seconds - pre_roll).max(0.0));
			self.audio_cursor = track
				.track
				.samples
				.iter()
				.rposition(|sample| sample.pts <= ticks)
				.unwrap_or(0);
		}
	}

	fn seek_video(&mut self, seconds: f64) {
		let video = &self.movie.video.track;
		let ticks = video.ticks(seconds);
		self.video_cursor = video
			.samples
			.iter()
			.rposition(|sample| sample.sync && sample.pts <= ticks)
			.unwrap_or(0);
	}

	fn tracks(&self) -> Result<Tracks, &'static str> {
		let video = match &self.movie.video.track.codec {
			mp4::VideoCodec::H264 {
				nal_length,
				parameter_sets,
			} => VideoConfig::H264 {
				nal_length: *nal_length,
				parameter_sets: parameter_sets.clone(),
			},
			mp4::VideoCodec::Hevc {
				nal_length,
				parameter_sets,
			} => VideoConfig::Hevc {
				nal_length: *nal_length,
				parameter_sets: parameter_sets.clone(),
			},
			mp4::VideoCodec::Av1 { config } => VideoConfig::Av1 {
				record: config.clone(),
			},
			mp4::VideoCodec::Vp9 { config } => VideoConfig::Vp9 {
				record: config.clone(),
			},
		};
		let audio = self.movie.audio.as_ref().map(|track| {
			let (config, delay) = match &track.track.codec {
				mp4::AudioCodec::Aac { config } => (
					audio::Config::Aac {
						config: config.clone(),
					},
					0.0,
				),
				// The samples before the pre-skip point are decoded and dropped; an edit
				// list moves the timeline by the same amount.
				mp4::AudioCodec::Opus { pre_skip, gain } => (
					audio::Config::Opus { gain: *gain },
					f64::from(*pre_skip) / 48_000.0,
				),
				mp4::AudioCodec::Mp3 => (audio::Config::Mp3, 0.0),
				mp4::AudioCodec::Flac { stream_info } => (
					audio::Config::Flac {
						stream_info: stream_info.clone(),
					},
					0.0,
				),
				mp4::AudioCodec::Alac { cookie } => (
					audio::Config::Alac {
						cookie: cookie.clone(),
					},
					0.0,
				),
			};
			audio::Track {
				config,
				sample_rate: track.sample_rate,
				channels: track.channels,
				delay,
			}
		});
		Ok(Tracks {
			video,
			width: self.movie.video.width,
			height: self.movie.video.height,
			rotation: self.movie.video.rotation as u16,
			audio,
			duration: self.movie.duration,
			lead: self
				.movie
				.video
				.track
				.seconds(self.movie.video.track.lead()),
		})
	}
}

fn webm_tracks(demuxer: &mut webm::Demuxer) -> Result<Tracks, &'static str> {
	let header = demuxer.header().clone();
	let track = header.video.as_ref().ok_or(UNSUPPORTED)?;
	let video = match track.codec {
		webm::Codec::Vp9 => {
			// WebM rarely stores the configuration; the first frame's header has it.
			let first = demuxer.next(webm::Kind::Video)?.ok_or(INVALID)?;
			demuxer.rewind(webm::Kind::Video);
			VideoConfig::Vp9 {
				record: vp9_record(&first.data, track).ok_or(UNSUPPORTED)?,
			}
		}
		webm::Codec::Av1 => VideoConfig::Av1 {
			record: track.private.clone(),
		},
		webm::Codec::H264 => match mp4::parse_avcc(&track.private)? {
			mp4::VideoCodec::H264 {
				nal_length,
				parameter_sets,
			} => VideoConfig::H264 {
				nal_length,
				parameter_sets,
			},
			_ => return Err(UNSUPPORTED),
		},
		webm::Codec::Hevc => match mp4::parse_hvcc(&track.private)? {
			mp4::VideoCodec::Hevc {
				nal_length,
				parameter_sets,
			} => VideoConfig::Hevc {
				nal_length,
				parameter_sets,
			},
			_ => return Err(UNSUPPORTED),
		},
		_ => return Err(UNSUPPORTED),
	};
	let audio = match &header.audio {
		Some(track) => Some(audio::Track::from_webm(track)?),
		None => None,
	};
	Ok(Tracks {
		video,
		width: track.width,
		height: track.height,
		rotation: 0,
		audio,
		duration: header.duration,
		lead: 0.0,
	})
}

/// Builds the `vpcC` record VideoToolbox configures VP9 from, out of a keyframe's
/// uncompressed header and the track's colour description.
fn vp9_record(frame: &[u8], track: &webm::VideoTrack) -> Option<Vec<u8>> {
	let mut bits = mp4::Bits::new(frame);
	if bits.read(2)? != 2 {
		return None;
	}
	let profile = bits.read(1)? | (bits.read(1)? << 1);
	if profile == 3 {
		bits.read(1)?;
	}
	// Not a repeated frame; a keyframe; shown or not; error resilience; the sync code.
	if bits.read(1)? != 0 || bits.read(1)? != 0 {
		return None;
	}
	bits.read(2)?;
	if bits.read(24)? != 0x49_8342 {
		return None;
	}
	let depth = if profile >= 2 {
		if bits.read(1)? == 1 { 12 } else { 10 }
	} else {
		8
	};
	let space = bits.read(3)?;
	// 4:2:0 unless a 4:4:4-capable profile says otherwise; sRGB is always 4:4:4.
	let (full_range, subsampling) = if space == 7 {
		(true, 3)
	} else {
		let full_range = bits.read(1)? == 1;
		let subsampling = if profile & 1 == 1 {
			match (bits.read(1)?, bits.read(1)?) {
				(1, 1) => 1,
				(1, 0) => 2,
				_ => 3,
			}
		} else {
			1
		};
		(full_range, subsampling)
	};
	// (primaries, transfer, matrix) for the stream's colour space; the container's own
	// description wins where it is set.
	let (mut primaries, mut transfer, mut matrix) = match space {
		1 | 3 => (6, 6, 6),
		2 => (1, 1, 1),
		4 => (7, 7, 7),
		5 => (9, 14, 9),
		7 => (1, 13, 0),
		_ => (2, 2, 2),
	};
	let colour = track.colour;
	for (target, value) in [
		(&mut primaries, colour.primaries),
		(&mut transfer, colour.transfer),
		(&mut matrix, colour.matrix),
	] {
		if value != 0 && value != 2 {
			*target = value;
		}
	}
	let pixels = u64::from(track.width) * u64::from(track.height);
	let level = [
		(552_960, 30),
		(983_040, 31),
		(2_228_224, 40),
		(8_912_896, 50),
	]
	.into_iter()
	.find_map(|(limit, level)| (pixels <= limit).then_some(level))
	.unwrap_or(60);
	Some(vec![
		1,
		0,
		0,
		0,
		profile as u8,
		level,
		(depth << 4) | (subsampling << 1) | u8::from(full_range),
		primaries,
		transfer,
		matrix,
		0,
		0,
	])
}

enum Demux {
	Mp4(Mp4),
	Webm(webm::Demuxer),
}

impl Demux {
	fn video(&mut self) -> Result<Option<Packet>, &'static str> {
		match self {
			Self::Mp4(mp4) => mp4.video(),
			Self::Webm(webm) => Ok(webm.next(webm::Kind::Video)?.map(Packet::from)),
		}
	}

	fn audio(&mut self) -> Result<Option<Packet>, &'static str> {
		match self {
			Self::Mp4(mp4) => mp4.audio(),
			// The demuxer caps audio blocks before it reads them.
			Self::Webm(webm) => Ok(webm.next(webm::Kind::Audio)?.map(Packet::from)),
		}
	}

	/// Returns the video track to the keyframe for `seconds`; audio keeps its place.
	#[cfg(target_os = "macos")]
	fn restart_video(&mut self, seconds: f64) -> Result<(), &'static str> {
		match self {
			Self::Mp4(mp4) => mp4.seek_video(seconds),
			Self::Webm(webm) => webm.seek_video(seconds)?,
		}
		Ok(())
	}
}

impl From<webm::Frame> for Packet {
	fn from(frame: webm::Frame) -> Self {
		Self {
			pts: frame.pts,
			dts: None,
			key: frame.key,
			laced: frame.laced,
			data: frame.data,
		}
	}
}

enum Video {
	Av1(av1::Decoder),
	H264(h264::Decoder),
	#[cfg(target_os = "macos")]
	Toolbox(vt::Decoder),
}

pub struct Decoder {
	demux: Demux,
	video: Video,
	audio: Option<audio::Decoder>,
	info: Info,
	rotation: u16,
	/// Pictures in presentation order, ready to hand out.
	ready: VecDeque<(f64, Held)>,
	scratch: Vec<(f64, Picture)>,
	video_done: bool,
	audio_done: bool,
	/// Where the video track last started from: zero, or the last seek target.
	#[cfg(target_os = "macos")]
	position: f64,
	/// What a software decoder needs to take over from VideoToolbox, until a first picture
	/// shows that VideoToolbox decodes the stream.
	#[cfg(target_os = "macos")]
	software: Option<(VideoConfig, u32, u32)>,
	/// Makes a VideoToolbox decode fail, as an unsupported profile would, after this many
	/// have succeeded.
	#[cfg(all(test, target_os = "macos"))]
	pub(super) fail_toolbox: Option<u32>,
}

impl Decoder {
	pub fn open(source: Box<dyn ReadSeek>) -> Result<Self, &'static str> {
		Self::open_with(source, true)
	}

	/// `hardware: false` keeps to the bundled software decoders, as on a system without
	/// VideoToolbox.
	pub(super) fn open_with(
		mut source: Box<dyn ReadSeek>,
		hardware: bool,
	) -> Result<Self, &'static str> {
		let mut magic = [0_u8; 4];
		source.seek(SeekFrom::Start(0)).map_err(|_| INVALID)?;
		source.read_exact(&mut magic).map_err(|_| INVALID)?;
		let (demux, tracks) = if magic == [0x1a, 0x45, 0xdf, 0xa3] {
			let mut demuxer = webm::Demuxer::open(source)?;
			let tracks = webm_tracks(&mut demuxer)?;
			(Demux::Webm(demuxer), tracks)
		} else {
			let length = source.seek(SeekFrom::End(0)).map_err(|_| INVALID)?;
			let movie = mp4::parse(source.as_mut(), length)?;
			let mp4 = Mp4 {
				source,
				movie,
				video_cursor: 0,
				audio_cursor: 0,
			};
			let tracks = mp4.tracks()?;
			(Demux::Mp4(mp4), tracks)
		};
		if !tracks.duration.is_finite() || tracks.duration <= 0.0 {
			return Err(INVALID);
		}
		let (video, fitted) = open_video(&tracks, hardware)?;
		#[cfg(target_os = "macos")]
		let software = matches!(video, Video::Toolbox(_)).then_some((
			tracks.video,
			tracks.width,
			tracks.height,
		));
		let audio = match &tracks.audio {
			Some(track) => Some(audio::Decoder::new(track)?),
			None => None,
		};
		let (width, height) = if matches!(tracks.rotation, 90 | 270) {
			(fitted.1, fitted.0)
		} else {
			fitted
		};
		let info = Info {
			width,
			height,
			duration: tracks.duration,
			sample_rate: audio.as_ref().map_or(0, audio::Decoder::sample_rate),
			channels: tracks.audio.as_ref().map_or(0, |track| track.channels),
		};
		Ok(Self {
			demux,
			video,
			audio_done: audio.is_none(),
			audio,
			info,
			rotation: tracks.rotation,
			ready: VecDeque::new(),
			scratch: Vec::new(),
			video_done: false,
			#[cfg(target_os = "macos")]
			position: 0.0,
			#[cfg(target_os = "macos")]
			software,
			#[cfg(all(test, target_os = "macos"))]
			fail_toolbox: None,
		})
	}

	pub fn info(&self) -> Info {
		self.info
	}

	/// Asks for pictures as [`Sample::Surface`] where VideoToolbox decodes them; the
	/// software decoders always pack their planes.
	#[cfg(target_os = "macos")]
	pub fn surfaces(&mut self, enabled: bool) {
		if let Video::Toolbox(decoder) = &self.video {
			decoder.surfaces(enabled);
		}
	}

	pub fn seek(&mut self, seconds: f64) -> Result<(), &'static str> {
		if !seconds.is_finite() || seconds < 0.0 || seconds > self.info.duration {
			return Err(INVALID);
		}
		let pre_roll = self.audio.as_ref().map_or(0.0, audio::Decoder::pre_roll);
		match &mut self.demux {
			Demux::Mp4(mp4) => mp4.seek(seconds, pre_roll),
			Demux::Webm(webm) => webm.seek(seconds, pre_roll)?,
		}
		#[cfg(target_os = "macos")]
		{
			self.position = seconds;
		}
		match &mut self.video {
			Video::Av1(decoder) => decoder.reset(),
			Video::H264(decoder) => decoder.reset()?,
			#[cfg(target_os = "macos")]
			Video::Toolbox(decoder) => decoder.reset()?,
		}
		if let Some(audio) = &mut self.audio {
			audio.reset();
		}
		self.ready.clear();
		self.video_done = false;
		self.audio_done = self.audio.is_none();
		Ok(())
	}

	pub fn read_video(&mut self) -> Result<Option<Sample>, &'static str> {
		loop {
			if let Some((pts, picture)) = self.ready.pop_front() {
				#[cfg(target_os = "macos")]
				{
					self.software = None;
				}
				return Ok(Some(match picture {
					Held::Packed(picture) => Sample::Video { pts, picture },
					#[cfg(target_os = "macos")]
					Held::Surface(surface) => Sample::Surface { pts, surface },
				}));
			}
			if self.video_done {
				return Ok(None);
			}
			let packet = self.demux.video()?;
			self.video_done = packet.is_none();
			let rotation = self.rotation;
			let decoded = match (&mut self.video, &packet) {
				(Video::Av1(decoder), Some(packet)) => {
					decoder.decode(packet.pts, &packet.data, &mut self.scratch)
				}
				(Video::Av1(decoder), None) => decoder.finish(&mut self.scratch),
				(Video::H264(decoder), Some(packet)) => {
					decoder.decode(packet.pts, packet.key, &packet.data, &mut self.scratch)
				}
				(Video::H264(decoder), None) => decoder.finish(&mut self.scratch),
				#[cfg(target_os = "macos")]
				(Video::Toolbox(decoder), packet) => decoder.decode(packet.as_ref(), &mut self.ready),
			};
			#[cfg(all(test, target_os = "macos"))]
			let decoded = match self.fail_toolbox {
				Some(0) => {
					self.fail_toolbox = None;
					Err(UNSUPPORTED)
				}
				Some(left) => {
					self.fail_toolbox = Some(left - 1);
					decoded
				}
				None => decoded,
			};
			// A VideoToolbox session can open and still refuse the stream's first packets
			// (a profile the hardware lacks). Before any picture has been shown, the bundled
			// decoder for the codec starts the track over from the keyframe for the current
			// position; the first error stands otherwise.
			#[cfg(target_os = "macos")]
			if let Err(error) = decoded
				&& let Some((config, width, height)) = self.software.take()
			{
				let (video, _) = open_software(&config, width, height).map_err(|_| error)?;
				self.video = video;
				self.demux.restart_video(self.position)?;
				self.ready.clear();
				self.video_done = false;
				continue;
			}
			decoded?;
			self.ready
				.extend(self.scratch.drain(..).map(|(pts, mut picture)| {
					picture.rotation = rotation;
					(pts, Held::Packed(picture))
				}));
			if self.ready.len() > MAX_READY {
				return Err(INVALID);
			}
		}
	}

	pub fn read_audio(&mut self) -> Result<Option<Sample>, &'static str> {
		let Some(audio) = &mut self.audio else {
			return Ok(None);
		};
		while !self.audio_done {
			let Some(packet) = self.demux.audio()? else {
				self.audio_done = true;
				break;
			};
			// A packet wholly inside the codec's start-up delay decodes to nothing.
			if let Some((pts, frames)) = audio.decode(&packet)? {
				return Ok(Some(Sample::Audio { pts, frames }));
			}
		}
		Ok(None)
	}
}

/// Picks the video decoder and the size its pictures will have.
fn open_video(tracks: &Tracks, hardware: bool) -> Result<(Video, (u32, u32)), &'static str> {
	#[cfg(target_os = "macos")]
	if hardware {
		// VideoToolbox has no software AV1 decoder, and none for a track without its record.
		let toolbox = match &tracks.video {
			VideoConfig::Av1 { record } => record.len() >= 4 && super::apple::hardware_av1(),
			_ => true,
		};
		if toolbox {
			match vt::Decoder::new(tracks) {
				Ok(decoder) => {
					let fitted = super::playback_dimensions(tracks.width, tracks.height)?;
					return Ok((Video::Toolbox(decoder), fitted));
				}
				// The bundled decoders still cover AV1 and H.264.
				Err(error)
					if matches!(
						tracks.video,
						VideoConfig::Hevc { .. } | VideoConfig::Vp9 { .. }
					) =>
				{
					return Err(error);
				}
				Err(_) => {}
			}
		}
	}
	let _ = hardware;
	open_software(&tracks.video, tracks.width, tracks.height)
}

/// The bundled decoder for a codec, and the size of its pictures.
fn open_software(
	config: &VideoConfig,
	width: u32,
	height: u32,
) -> Result<(Video, (u32, u32)), &'static str> {
	let pixels = u64::from(width) * u64::from(height);
	if pixels > MAX_SOURCE_PIXELS {
		return Err(TOO_LARGE);
	}
	let factor = reduction(width, height)?;
	let fitted = (width.div_ceil(factor), height.div_ceil(factor));
	let video = match config {
		// The record's first four bytes describe the stream; sequence header OBUs follow.
		VideoConfig::Av1 { record } => {
			Video::Av1(av1::Decoder::new(record.get(4..).unwrap_or(&[]))?)
		}
		VideoConfig::H264 {
			nal_length,
			parameter_sets,
		} => Video::H264(h264::Decoder::new(*nal_length, parameter_sets)?),
		VideoConfig::Hevc { .. } | VideoConfig::Vp9 { .. } => return Err(UNSUPPORTED),
	};
	Ok((video, fitted))
}

/// The whole-number factor that brings a source picture inside the playback surface.
fn reduction(width: u32, height: u32) -> Result<u32, &'static str> {
	if width == 0 || height == 0 {
		return Err(INVALID);
	}
	(1..=8)
		.find(|factor| {
			super::check_dimensions(width.div_ceil(*factor), height.div_ceil(*factor)).is_ok()
		})
		.ok_or(TOO_LARGE)
}

/// One plane as a decoder holds it: rows of `stride` bytes, samples of one byte, or two in
/// native order when the picture is deeper than eight bits.
struct Source<'a> {
	data: &'a [u8],
	stride: usize,
	width: usize,
	height: usize,
}

struct Planes<'a> {
	luma: Source<'a>,
	/// Cb, Cr and how many luma samples one chroma sample spans on each axis; `None` is a
	/// monochrome picture.
	chroma: Option<(Source<'a>, Source<'a>, (usize, usize))>,
	depth: u32,
}

/// Packs a decoder's planes into 8-bit I420, averaging the picture down by a whole factor
/// when it is larger than the playback surface.
fn pack(planes: Planes<'_>, color: Color) -> Result<Picture, &'static str> {
	let (source_width, source_height) = (
		u32::try_from(planes.luma.width).map_err(|_| INVALID)?,
		u32::try_from(planes.luma.height).map_err(|_| INVALID)?,
	);
	if u64::from(source_width) * u64::from(source_height) > MAX_SOURCE_PIXELS {
		return Err(TOO_LARGE);
	}
	let factor = reduction(source_width, source_height)?;
	let (width, height) = (
		source_width.div_ceil(factor),
		source_height.div_ceil(factor),
	);
	let len = Layout::I420.len(width, height).ok_or(INVALID)?;
	if len > MAX_BYTES {
		return Err(INVALID);
	}
	let factor = factor as usize;
	let (w, h) = (width as usize, height as usize);
	let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
	let shift = planes.depth.saturating_sub(8);
	let mut data = Vec::with_capacity(len);
	append(&mut data, &planes.luma, shift, (factor, factor), (w, h)).ok_or(INVALID)?;
	match &planes.chroma {
		Some((cb, cr, (span_x, span_y))) => {
			// A chroma sample of the output spans two output pixels on each axis.
			let step = (factor * 2 / span_x, factor * 2 / span_y);
			append(&mut data, cb, shift, step, (cw, ch)).ok_or(INVALID)?;
			append(&mut data, cr, shift, step, (cw, ch)).ok_or(INVALID)?;
		}
		None => data.resize(len, 128),
	}
	let picture = Picture {
		width,
		height,
		layout: Layout::I420,
		color,
		rotation: 0,
		data,
	};
	picture.is_valid().then_some(picture).ok_or(INVALID)
}

/// Appends `size` output samples per row and column, each the average of a `step` block of
/// source samples reduced to eight bits. Blocks are clamped to the plane's edge.
fn append(
	out: &mut Vec<u8>,
	plane: &Source<'_>,
	shift: u32,
	step: (usize, usize),
	size: (usize, usize),
) -> Option<()> {
	let sample = if shift > 0 { 2 } else { 1 };
	let (width, height) = (plane.width, plane.height);
	if width == 0 || height == 0 || step.0 == 0 || step.1 == 0 {
		return None;
	}
	let row_bytes = width.checked_mul(sample)?;
	let needed = plane
		.stride
		.checked_mul(height - 1)?
		.checked_add(row_bytes)?;
	if plane.stride < row_bytes || plane.data.len() < needed {
		return None;
	}
	let rounding = (1_u32 << shift) >> 1;
	if step == (1, 1) && size == (width, height) {
		if shift == 0 {
			return pack_plane(out, plane.data, plane.stride, width, height);
		}
		for row in plane.data.chunks(plane.stride).take(height) {
			out.extend(row[..row_bytes].as_chunks::<2>().0.iter().map(|pair| {
				((u32::from(u16::from_ne_bytes(*pair)) + rounding) >> shift).min(255) as u8
			}));
		}
		return Some(());
	}
	let read = |x: usize, y: usize| {
		let at = y * plane.stride + x * sample;
		if sample == 2 {
			u32::from(u16::from_ne_bytes([plane.data[at], plane.data[at + 1]]))
		} else {
			u32::from(plane.data[at])
		}
	};
	for row in 0..size.1 {
		let top = (row * step.1).min(height - 1);
		let bottom = (top + step.1).min(height);
		for column in 0..size.0 {
			let left = (column * step.0).min(width - 1);
			let right = (left + step.0).min(width);
			let mut sum = 0_u32;
			for y in top..bottom {
				for x in left..right {
					sum += read(x, y);
				}
			}
			let count = ((bottom - top) * (right - left)) as u32;
			out.push((((sum + count / 2) / count + rounding) >> shift).min(255) as u8);
		}
	}
	Some(())
}

#[cfg(test)]
mod tests;
