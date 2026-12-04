//! Bounded Matroska / WebM demuxer for the probe and the owned lane. Only the small header
//! elements (EBML header, SeekHead, Info, Tracks, Cues) are read into memory, each under a
//! fixed cap; media bytes stay in the caller's seekable stream and are read one block at a
//! time. Every element size is checked against its parent and the stream length before it
//! is used, counts are capped, nesting is fixed by the code and nothing allocates from a
//! size field alone. Encrypted or compressed tracks are rejected.
use super::{INVALID, MAX_BYTES, MAX_SECONDS, ReadSeek, TOO_LONG, UNSUPPORTED};
use std::{collections::VecDeque, io::SeekFrom};

/// Largest SeekHead, Info or Tracks element read into memory.
const MAX_HEADER_ELEMENT: u64 = 1024 * 1024;
/// Largest Cues element read into memory; a bigger index is ignored and seeks scan instead.
const MAX_CUES_ELEMENT: u64 = 4 * 1024 * 1024;
const MAX_CUES: usize = 65_536;
/// Top-level elements walked before the first Cluster.
const MAX_TOP_LEVEL: usize = 256;
const MAX_TRACKS: usize = 32;
const MAX_CODEC_PRIVATE: usize = 256 * 1024;
/// Elements one read may step over (other tracks' blocks, skipped metadata) before failing.
const MAX_STEPS: usize = 1 << 20;
/// Tail window searched for the last Cluster of a file that records no duration.
const TAIL_WINDOW: u64 = 512 * 1024;
const MAX_LACES: usize = 256;
/// Largest audio block, laced frames included; video blocks share the sample cap.
pub(super) const MAX_AUDIO_BLOCK: usize = 1024 * 1024;
/// Elements walked to find the duration of a file that records none, at open.
const DURATION_STEPS: usize = 1 << 16;
const MAX_GROUP_CHILDREN: usize = 16;

const EBML: u32 = 0x1a45_dfa3;
const DOC_TYPE: u32 = 0x4282;
const SEGMENT: u32 = 0x1853_8067;
const SEEK_HEAD: u32 = 0x114d_9b74;
const SEEK: u32 = 0x4dbb;
const SEEK_ID: u32 = 0x53ab;
const SEEK_POSITION: u32 = 0x53ac;
const INFO: u32 = 0x1549_a966;
const TIMESTAMP_SCALE: u32 = 0x2a_d7b1;
const DURATION: u32 = 0x4489;
const TRACKS: u32 = 0x1654_ae6b;
const TRACK_ENTRY: u32 = 0xae;
const TRACK_NUMBER: u32 = 0xd7;
const TRACK_TYPE: u32 = 0x83;
const CODEC_ID: u32 = 0x86;
const CODEC_PRIVATE: u32 = 0x63a2;
const DEFAULT_DURATION: u32 = 0x23_e383;
const CODEC_DELAY: u32 = 0x56aa;
const CONTENT_ENCODINGS: u32 = 0x6d80;
const BLOCK_ADDITION_MAPPING: u32 = 0x41e4;
const BLOCK_ADD_ID_TYPE: u32 = 0x41e7;
const BLOCK_ADD_ID_EXTRA_DATA: u32 = 0x41ed;
const VIDEO: u32 = 0xe0;
const PIXEL_WIDTH: u32 = 0xb0;
const PIXEL_HEIGHT: u32 = 0xba;
const ALPHA_MODE: u32 = 0x53c0;
const COLOUR: u32 = 0x55b0;
const MATRIX_COEFFICIENTS: u32 = 0x55b1;
const BITS_PER_CHANNEL: u32 = 0x55b2;
const RANGE: u32 = 0x55b9;
const TRANSFER: u32 = 0x55ba;
const PRIMARIES: u32 = 0x55bb;
const AUDIO: u32 = 0xe1;
const SAMPLING_FREQUENCY: u32 = 0xb5;
const CHANNELS: u32 = 0x9f;
const BIT_DEPTH: u32 = 0x6264;
const CUES: u32 = 0x1c53_bb6b;
const CUE_POINT: u32 = 0xbb;
const CUE_TIME: u32 = 0xb3;
const CUE_TRACK_POSITIONS: u32 = 0xb7;
const CUE_TRACK: u32 = 0xf7;
const CUE_CLUSTER_POSITION: u32 = 0xf1;
const CLUSTER: u32 = 0x1f43_b675;
const TIMESTAMP: u32 = 0xe7;
const SIMPLE_BLOCK: u32 = 0xa3;
const BLOCK_GROUP: u32 = 0xa0;
const BLOCK: u32 = 0xa1;
const REFERENCE_BLOCK: u32 = 0xfb;
const TAGS: u32 = 0x1254_c367;
const CHAPTERS: u32 = 0x1043_a770;
const ATTACHMENTS: u32 = 0x1941_a469;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Codec {
	Vp8,
	Vp9,
	Av1,
	H264,
	Hevc,
	Mpeg4Part2,
	Opus,
	Vorbis,
	Aac,
	Flac,
	Mp3,
	Alac,
	Ac3,
	Eac3,
	/// Integer PCM; `true` is big-endian.
	PcmInt(bool),
	PcmFloat,
	Other,
}

impl Codec {
	fn from_id(id: &[u8]) -> Self {
		match id {
			b"V_VP8" => Self::Vp8,
			b"V_VP9" => Self::Vp9,
			b"V_AV1" => Self::Av1,
			b"V_MPEG4/ISO/AVC" => Self::H264,
			b"V_MPEGH/ISO/HEVC" => Self::Hevc,
			b"V_MPEG4/ISO/SP" | b"V_MPEG4/ISO/ASP" | b"V_MPEG4/ISO/AP" | b"V_MPEG4/MS/V3" => {
				Self::Mpeg4Part2
			}
			b"A_OPUS" => Self::Opus,
			b"A_VORBIS" => Self::Vorbis,
			b"A_AAC" => Self::Aac,
			b"A_FLAC" => Self::Flac,
			b"A_MPEG/L3" => Self::Mp3,
			b"A_ALAC" => Self::Alac,
			b"A_AC3" => Self::Ac3,
			b"A_EAC3" => Self::Eac3,
			b"A_PCM/INT/LIT" => Self::PcmInt(false),
			b"A_PCM/INT/BIG" => Self::PcmInt(true),
			b"A_PCM/FLOAT/IEEE" => Self::PcmFloat,
			_ => Self::Other,
		}
	}
}

/// Matroska `Colour` fields, in ISO/IEC 23001-8 code points; zero is unset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Colour {
	pub matrix: u8,
	pub bits: u8,
	/// 1 limited, 2 full.
	pub range: u8,
	pub transfer: u8,
	pub primaries: u8,
}

#[derive(Clone, Debug)]
pub(super) struct VideoTrack {
	pub number: u64,
	pub codec: Codec,
	pub private: Vec<u8>,
	pub width: u32,
	pub height: u32,
	pub colour: Colour,
	pub alpha: bool,
	/// Dolby Vision profile from a `dvcC`/`dvvC` block-addition mapping.
	pub dolby_vision: Option<u8>,
	/// Seconds per frame, zero when the muxer did not say.
	pub frame_seconds: f64,
}

#[derive(Clone, Debug)]
pub(super) struct AudioTrack {
	pub number: u64,
	pub codec: Codec,
	pub private: Vec<u8>,
	pub sample_rate: u32,
	pub channels: u16,
	pub bit_depth: u16,
	/// Seconds of decoder delay included in every block timestamp.
	pub codec_delay: f64,
	pub frame_seconds: f64,
}

#[derive(Clone, Debug)]
pub(super) struct Header {
	/// `true` for the WebM subset, `false` for general Matroska.
	pub webm: bool,
	/// Seconds, zero when the file does not record it.
	pub duration: f64,
	pub video: Option<VideoTrack>,
	pub audio: Option<AudioTrack>,
	/// Nanoseconds per block timestamp tick.
	scale: u64,
	/// First byte after the Segment header; SeekHead and Cues positions count from here.
	segment: u64,
	end: u64,
	first_cluster: Option<u64>,
	cues: Option<u64>,
}

/// One compressed frame in decode order.
pub(super) struct Frame {
	pub pts: f64,
	pub key: bool,
	/// A later frame of a laced block; its timestamp is derived, not stored.
	pub laced: bool,
	pub data: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
	Video,
	Audio,
}

/// Value of an EBML variable-length integer with its length marker removed, and its byte
/// length.
fn vint(bytes: &[u8]) -> Option<(u64, usize)> {
	let first = *bytes.first()?;
	let len = first.leading_zeros() as usize + 1;
	if len > 8 {
		return None;
	}
	let bytes = bytes.get(..len)?;
	let mut value = u64::from(first) & (0xff_u64 >> len);
	for byte in &bytes[1..] {
		value = (value << 8) | u64::from(*byte);
	}
	Some((value, len))
}

/// One element header: (id with its marker, body size unless unknown, header length).
fn element(bytes: &[u8]) -> Option<(u32, Option<u64>, usize)> {
	let first = *bytes.first()?;
	let id_len = first.leading_zeros() as usize + 1;
	if id_len > 4 {
		return None;
	}
	let id = bytes
		.get(..id_len)?
		.iter()
		.fold(0_u32, |id, byte| (id << 8) | u32::from(*byte));
	let (size, size_len) = vint(bytes.get(id_len..)?)?;
	// Every data bit set means the size is unknown.
	let unknown = size == (1_u64 << (7 * size_len)) - 1;
	Some((id, (!unknown).then_some(size), id_len + size_len))
}

/// Iterates sibling elements inside a parent body held in memory. A malformed or
/// unknown-size child ends iteration.
struct Elements<'a> {
	bytes: &'a [u8],
	at: usize,
}
impl<'a> Elements<'a> {
	fn new(bytes: &'a [u8]) -> Self {
		Self { bytes, at: 0 }
	}
}
impl<'a> Iterator for Elements<'a> {
	type Item = (u32, &'a [u8]);
	fn next(&mut self) -> Option<Self::Item> {
		let (id, size, header) = element(self.bytes.get(self.at..)?)?;
		let start = self.at + header;
		let end = start.checked_add(usize::try_from(size?).ok()?)?;
		let body = self.bytes.get(start..end)?;
		self.at = end;
		Some((id, body))
	}
}

fn unsigned(body: &[u8]) -> Result<u64, &'static str> {
	if body.len() > 8 {
		return Err(INVALID);
	}
	Ok(body
		.iter()
		.fold(0_u64, |value, byte| (value << 8) | u64::from(*byte)))
}

fn float(body: &[u8]) -> Result<f64, &'static str> {
	match body.len() {
		0 => Ok(0.0),
		4 => Ok(f64::from(f32::from_be_bytes(
			body.try_into().map_err(|_| INVALID)?,
		))),
		8 => Ok(f64::from_be_bytes(body.try_into().map_err(|_| INVALID)?)),
		_ => Err(INVALID),
	}
}

/// Up to 32 bytes at `at`, never past `end`.
fn peek(source: &mut dyn ReadSeek, at: u64, end: u64) -> Result<([u8; 32], usize), &'static str> {
	let mut bytes = [0_u8; 32];
	let len = end.saturating_sub(at).min(32) as usize;
	source.seek(SeekFrom::Start(at)).map_err(|_| INVALID)?;
	source.read_exact(&mut bytes[..len]).map_err(|_| INVALID)?;
	Ok((bytes, len))
}

fn read_body(
	source: &mut dyn ReadSeek,
	at: u64,
	size: u64,
	limit: u64,
) -> Result<Vec<u8>, &'static str> {
	if size > limit {
		return Err(INVALID);
	}
	let mut bytes = vec![0; size as usize];
	source.seek(SeekFrom::Start(at)).map_err(|_| INVALID)?;
	source.read_exact(&mut bytes).map_err(|_| INVALID)?;
	Ok(bytes)
}

/// Reads the EBML header and the Segment's Info and Tracks. `length` is the stream length.
pub(super) fn read_header(source: &mut dyn ReadSeek, length: u64) -> Result<Header, &'static str> {
	let (bytes, len) = peek(source, 0, length)?;
	let (id, size, header) = element(&bytes[..len]).ok_or(UNSUPPORTED)?;
	if id != EBML {
		return Err(UNSUPPORTED);
	}
	let size = size.ok_or(INVALID)?;
	let mut at = header as u64;
	if at.checked_add(size).is_none_or(|end| end > length) {
		return Err(INVALID);
	}
	let ebml = read_body(source, at, size, 4096)?;
	let doc_type = Elements::new(&ebml)
		.find_map(|(id, body)| (id == DOC_TYPE).then_some(body))
		.ok_or(UNSUPPORTED)?;
	let webm = match doc_type.split(|byte| *byte == 0).next() {
		Some(b"webm") => true,
		Some(b"matroska") => false,
		_ => return Err(UNSUPPORTED),
	};
	at += size;
	// Only Void elements may sit between the EBML header and the Segment, and only a few.
	let mut voids = 0;
	let (segment, end) = loop {
		voids += 1;
		if voids > MAX_TOP_LEVEL {
			return Err(INVALID);
		}
		let (bytes, len) = peek(source, at, length)?;
		let (id, size, header) = element(&bytes[..len]).ok_or(INVALID)?;
		let body = at + header as u64;
		if id == SEGMENT {
			let end = match size {
				Some(size) => body
					.checked_add(size)
					.filter(|end| *end <= length)
					.ok_or(INVALID)?,
				None => length,
			};
			break (body, end);
		}
		if id != 0xec {
			return Err(UNSUPPORTED);
		}
		at = body
			.checked_add(size.ok_or(INVALID)?)
			.filter(|end| *end <= length)
			.ok_or(INVALID)?;
	};
	let mut out = Header {
		webm,
		duration: 0.0,
		video: None,
		audio: None,
		scale: 1_000_000,
		segment,
		end,
		first_cluster: None,
		cues: None,
	};
	let mut ticks = 0.0;
	// Where the SeekHead says Info and Tracks are, until the walk has met them.
	let mut referenced = [None, None];
	let mut at = segment;
	for _ in 0..MAX_TOP_LEVEL {
		if at >= end {
			break;
		}
		let (bytes, len) = peek(source, at, end)?;
		let Some((id, size, header)) = element(&bytes[..len]) else {
			break;
		};
		let body = at + header as u64;
		if id == CLUSTER {
			out.first_cluster = Some(at);
			break;
		}
		let size = size.ok_or(INVALID)?;
		let next = body
			.checked_add(size)
			.filter(|next| *next <= end)
			.ok_or(INVALID)?;
		match id {
			SEEK_HEAD => {
				let bytes = read_body(source, body, size, MAX_HEADER_ELEMENT)?;
				for (_, seek) in Elements::new(&bytes).filter(|(id, _)| *id == SEEK) {
					let mut target = None;
					let mut position = None;
					for (id, body) in Elements::new(seek) {
						match id {
							SEEK_ID => target = Some(body),
							SEEK_POSITION => position = Some(unsigned(body)?),
							_ => {}
						}
					}
					let at = position
						.and_then(|position| segment.checked_add(position))
						.filter(|at| *at < end);
					if target == Some(&CUES.to_be_bytes()[..]) {
						out.cues = at;
					} else if target == Some(&INFO.to_be_bytes()[..]) {
						referenced[0] = at;
					} else if target == Some(&TRACKS.to_be_bytes()[..]) {
						referenced[1] = at;
					}
				}
			}
			INFO => {
				referenced[0] = None;
				info(
					&read_body(source, body, size, MAX_HEADER_ELEMENT)?,
					&mut out,
					&mut ticks,
				)?;
			}
			TRACKS => {
				referenced[1] = None;
				tracks(
					&read_body(source, body, size, MAX_HEADER_ELEMENT)?,
					&mut out,
				)?;
			}
			CUES => out.cues = Some(at),
			_ => {}
		}
		at = next;
	}
	// Info and Tracks may follow the first Cluster when the SeekHead points at them.
	for (wanted, at) in [INFO, TRACKS].into_iter().zip(referenced) {
		let Some(at) = at else {
			continue;
		};
		let (bytes, len) = peek(source, at, end)?;
		let (id, size, header) = element(&bytes[..len]).ok_or(INVALID)?;
		let body = at + header as u64;
		let size = size.ok_or(INVALID)?;
		if id != wanted || body.checked_add(size).is_none_or(|next| next > end) {
			return Err(INVALID);
		}
		let bytes = read_body(source, body, size, MAX_HEADER_ELEMENT)?;
		if wanted == INFO {
			info(&bytes, &mut out, &mut ticks)?;
		} else {
			tracks(&bytes, &mut out)?;
		}
	}
	// A tick longer than a second or a zero scale cannot describe video timing.
	if out.scale == 0 || out.scale > 1_000_000_000 {
		return Err(INVALID);
	}
	let duration = ticks * out.scale as f64 / 1e9;
	if !duration.is_finite() || duration < 0.0 {
		return Err(INVALID);
	}
	if duration > MAX_SECONDS {
		return Err(TOO_LONG);
	}
	out.duration = duration;
	Ok(out)
}

fn info(bytes: &[u8], out: &mut Header, ticks: &mut f64) -> Result<(), &'static str> {
	for (id, body) in Elements::new(bytes) {
		match id {
			TIMESTAMP_SCALE => out.scale = unsigned(body)?,
			DURATION => *ticks = float(body)?,
			_ => {}
		}
	}
	Ok(())
}

fn tracks(bytes: &[u8], out: &mut Header) -> Result<(), &'static str> {
	for (_, entry) in Elements::new(bytes)
		.filter(|(id, _)| *id == TRACK_ENTRY)
		.take(MAX_TRACKS)
	{
		match track(entry)? {
			Some(Track::Video(track)) if out.video.is_none() => out.video = Some(track),
			Some(Track::Audio(track)) if out.audio.is_none() => out.audio = Some(track),
			_ => {}
		}
	}
	Ok(())
}

enum Track {
	Video(VideoTrack),
	Audio(AudioTrack),
}

fn track(entry: &[u8]) -> Result<Option<Track>, &'static str> {
	let (mut number, mut kind, mut codec) = (0, 0, Codec::Other);
	let mut private = Vec::new();
	let (mut default_duration, mut codec_delay) = (0, 0);
	let (mut video, mut audio) = (None, None);
	let mut dolby_vision = None;
	let mut encoded = false;
	for (id, body) in Elements::new(entry) {
		match id {
			BLOCK_ADDITION_MAPPING => {
				let (mut kind, mut extra) = (0, None);
				for (id, body) in Elements::new(body) {
					match id {
						BLOCK_ADD_ID_TYPE => kind = unsigned(body)?,
						BLOCK_ADD_ID_EXTRA_DATA => extra = Some(body),
						_ => {}
					}
				}
				// The record's third byte holds the profile in its top seven bits.
				if [*b"dvcC", *b"dvvC"].contains(&(kind as u32).to_be_bytes())
					&& let Some(byte) = extra.and_then(|extra| extra.get(2))
				{
					dolby_vision = Some(byte >> 1);
				}
			}
			TRACK_NUMBER => number = unsigned(body)?,
			TRACK_TYPE => kind = unsigned(body)?,
			CODEC_ID => {
				codec = Codec::from_id(body.split(|byte| *byte == 0).next().unwrap_or(body))
			}
			CODEC_PRIVATE => {
				if body.len() > MAX_CODEC_PRIVATE {
					return Err(INVALID);
				}
				private = body.to_vec();
			}
			DEFAULT_DURATION => default_duration = unsigned(body)?,
			CODEC_DELAY => codec_delay = unsigned(body)?,
			CONTENT_ENCODINGS => encoded = true,
			VIDEO => video = Some(body),
			AUDIO => audio = Some(body),
			_ => {}
		}
	}
	// Delays beyond ten seconds are not codec delays.
	let seconds = |nanoseconds: u64| {
		if nanoseconds > 10_000_000_000 {
			Err(INVALID)
		} else {
			Ok(nanoseconds as f64 / 1e9)
		}
	};
	let frame_seconds = seconds(default_duration).unwrap_or(0.0);
	// Tracks that are not played (subtitles, for one) may be stored any way they like.
	if number == 0 || !matches!(kind, 1 | 2) {
		return Ok(None);
	}
	// Compressed or encrypted audio and video payloads are never decoded.
	if encoded {
		return Err(UNSUPPORTED);
	}
	match (kind, video, audio) {
		(1, Some(video), _) => {
			let (mut width, mut height, mut alpha) = (0, 0, false);
			let mut colour = Colour::default();
			for (id, body) in Elements::new(video) {
				match id {
					PIXEL_WIDTH => width = unsigned(body)?,
					PIXEL_HEIGHT => height = unsigned(body)?,
					ALPHA_MODE => alpha = unsigned(body)? != 0,
					COLOUR => {
						for (id, body) in Elements::new(body) {
							let value = || unsigned(body).map(|value| value.min(255) as u8);
							match id {
								MATRIX_COEFFICIENTS => colour.matrix = value()?,
								BITS_PER_CHANNEL => colour.bits = value()?,
								RANGE => colour.range = value()?,
								TRANSFER => colour.transfer = value()?,
								PRIMARIES => colour.primaries = value()?,
								_ => {}
							}
						}
					}
					_ => {}
				}
			}
			Ok(Some(Track::Video(VideoTrack {
				number,
				codec,
				private,
				width: u32::try_from(width).map_err(|_| INVALID)?,
				height: u32::try_from(height).map_err(|_| INVALID)?,
				colour,
				alpha,
				dolby_vision,
				frame_seconds,
			})))
		}
		(2, _, Some(audio)) => {
			let (mut rate, mut channels, mut bit_depth) = (8000.0, 1, 0);
			for (id, body) in Elements::new(audio) {
				match id {
					SAMPLING_FREQUENCY => rate = float(body)?,
					CHANNELS => channels = unsigned(body)?,
					BIT_DEPTH => bit_depth = unsigned(body)?,
					_ => {}
				}
			}
			if !(1.0..=384_000.0).contains(&rate) {
				return Err(INVALID);
			}
			Ok(Some(Track::Audio(AudioTrack {
				number,
				codec,
				private,
				sample_rate: rate.round() as u32,
				channels: u16::try_from(channels).map_err(|_| INVALID)?,
				bit_depth: u16::try_from(bit_depth).map_err(|_| INVALID)?,
				codec_delay: seconds(codec_delay)?,
				frame_seconds,
			})))
		}
		_ => Ok(None),
	}
}

/// A position in the Segment while walking its Clusters.
#[derive(Clone, Copy)]
struct Walk {
	at: u64,
	/// End of the current Cluster; the Segment end when the Cluster has no size.
	cluster_end: u64,
	in_cluster: bool,
	sized: bool,
	cluster_time: u64,
}

struct Block {
	track: u64,
	/// Timestamp in ticks; blocks before zero are clamped.
	time: u64,
	key: bool,
	lacing: u8,
	data_at: u64,
	data_len: u64,
}

impl Block {
	/// Parses the head of a block whose body spans `at..end`; `head` holds its first bytes.
	/// `key` is the SimpleBlock flag; a BlockGroup decides it from its references instead.
	fn parse(walk: &Walk, head: &[u8], at: u64, end: u64) -> Result<Self, &'static str> {
		let (track, track_len) = vint(head).ok_or(INVALID)?;
		let relative = head
			.get(track_len..track_len + 2)
			.map(|bytes| i16::from_be_bytes([bytes[0], bytes[1]]))
			.ok_or(INVALID)?;
		let flags = *head.get(track_len + 2).ok_or(INVALID)?;
		let data_at = at + track_len as u64 + 3;
		if data_at > end {
			return Err(INVALID);
		}
		Ok(Self {
			track,
			time: walk.cluster_time.saturating_add_signed(i64::from(relative)),
			key: flags & 0x80 != 0,
			lacing: (flags >> 1) & 3,
			data_at,
			data_len: end - data_at,
		})
	}
}

enum Step {
	End,
	Cluster(u64),
	Time,
	Block(Block),
	Other,
}

/// Each track reads through its own cursor, skipping the other track's blocks without
/// reading them, so neither track has to queue the other's packets.
struct Cursor {
	walk: Walk,
	laced: VecDeque<Frame>,
	/// After a seek, skip to the next keyframe.
	need_key: bool,
}

pub(super) struct Demuxer {
	source: Box<dyn ReadSeek>,
	header: Header,
	first_cluster: u64,
	/// (ticks, absolute Cluster position) of video keyframes; loaded by the first seek.
	cues: Option<Vec<(u64, u64)>>,
	cursors: [Cursor; 2],
}

impl Demuxer {
	pub(super) fn open(mut source: Box<dyn ReadSeek>) -> Result<Self, &'static str> {
		let length = source.seek(SeekFrom::End(0)).map_err(|_| INVALID)?;
		let header = read_header(source.as_mut(), length)?;
		let first_cluster = header.first_cluster.ok_or(UNSUPPORTED)?;
		let cursor = || Cursor {
			walk: Walk::at(first_cluster),
			laced: VecDeque::new(),
			need_key: false,
		};
		let mut demuxer = Self {
			source,
			header,
			first_cluster,
			cues: None,
			cursors: [cursor(), cursor()],
		};
		if demuxer.header.duration <= 0.0 {
			demuxer.header.duration = demuxer.tail_duration()?;
		}
		Ok(demuxer)
	}

	pub(super) fn header(&self) -> &Header {
		&self.header
	}

	fn seconds(&self, ticks: u64) -> f64 {
		ticks as f64 * self.header.scale as f64 / 1e9
	}

	fn number(&self, kind: Kind) -> Option<u64> {
		match kind {
			Kind::Video => self.header.video.as_ref().map(|track| track.number),
			Kind::Audio => self.header.audio.as_ref().map(|track| track.number),
		}
	}

	/// Advances `walk` over one element.
	fn step(&mut self, walk: &mut Walk) -> Result<Step, &'static str> {
		let end = self.header.end;
		if walk.in_cluster && walk.at >= walk.cluster_end {
			walk.in_cluster = false;
		}
		let bound = if walk.in_cluster {
			walk.cluster_end
		} else {
			end
		};
		if walk.at >= bound {
			return Ok(Step::End);
		}
		let (bytes, len) = peek(self.source.as_mut(), walk.at, bound)?;
		// A header cut off by the end of the stream ends the file like a clean EOF would.
		let Some((id, size, header)) = element(&bytes[..len]) else {
			return if bound == end {
				Ok(Step::End)
			} else {
				Err(INVALID)
			};
		};
		let start = walk.at;
		let body = start + header as u64;
		if id == CLUSTER {
			// A sized Cluster cannot hold another one.
			if walk.in_cluster && walk.sized {
				return Err(INVALID);
			}
			walk.cluster_end = match size {
				Some(size) => body
					.checked_add(size)
					.filter(|next| *next <= end)
					.ok_or(INVALID)?,
				None => end,
			};
			walk.sized = size.is_some();
			walk.in_cluster = true;
			walk.cluster_time = 0;
			walk.at = body;
			return Ok(Step::Cluster(start));
		}
		// Every other element needs a size that fits its parent.
		let next = body
			.checked_add(size.ok_or(INVALID)?)
			.filter(|next| *next <= bound)
			.ok_or(INVALID)?;
		if matches!(
			id,
			CUES | TAGS | SEEK_HEAD | INFO | TRACKS | CHAPTERS | ATTACHMENTS
		) {
			// A top-level element ends a Cluster of unknown size.
			if walk.in_cluster && walk.sized {
				return Err(INVALID);
			}
			walk.in_cluster = false;
			walk.at = next;
			return Ok(Step::Other);
		}
		walk.at = next;
		if !walk.in_cluster {
			return Ok(Step::Other);
		}
		match id {
			TIMESTAMP => {
				if next - body > 8 {
					return Err(INVALID);
				}
				walk.cluster_time = unsigned(&bytes[header..header + (next - body) as usize])?;
				Ok(Step::Time)
			}
			SIMPLE_BLOCK => Ok(Step::Block(Block::parse(
				walk,
				&bytes[header..len],
				body,
				next,
			)?)),
			BLOCK_GROUP => {
				let mut found = None;
				let mut key = true;
				let mut at = body;
				for _ in 0..MAX_GROUP_CHILDREN {
					if at >= next {
						break;
					}
					let (bytes, len) = peek(self.source.as_mut(), at, next)?;
					let (id, size, header) = element(&bytes[..len]).ok_or(INVALID)?;
					let child = at + header as u64;
					let child_end = child
						.checked_add(size.ok_or(INVALID)?)
						.filter(|child_end| *child_end <= next)
						.ok_or(INVALID)?;
					match id {
						BLOCK if found.is_none() => {
							found =
								Some(Block::parse(walk, &bytes[header..len], child, child_end)?);
						}
						REFERENCE_BLOCK => key = false,
						_ => {}
					}
					at = child_end;
				}
				// A group with children left unread might still hold a reference.
				if at < next {
					return Err(INVALID);
				}
				match found {
					Some(mut block) => {
						block.key = key;
						Ok(Step::Block(block))
					}
					None => Ok(Step::Other),
				}
			}
			_ => Ok(Step::Other),
		}
	}

	/// The next frame of one track in decode order, or `None` at the end of the file.
	pub(super) fn next(&mut self, kind: Kind) -> Result<Option<Frame>, &'static str> {
		let Some(number) = self.number(kind) else {
			return Ok(None);
		};
		let index = kind as usize;
		for _ in 0..MAX_STEPS {
			if let Some(frame) = self.cursors[index].laced.pop_front() {
				return Ok(Some(frame));
			}
			let mut walk = self.cursors[index].walk;
			let step = self.step(&mut walk)?;
			self.cursors[index].walk = walk;
			let block = match step {
				Step::End => return Ok(None),
				Step::Block(block) if block.track == number => block,
				_ => continue,
			};
			if self.cursors[index].need_key && !block.key {
				continue;
			}
			self.cursors[index].need_key = false;
			let limit = match kind {
				Kind::Video => MAX_BYTES,
				Kind::Audio => MAX_AUDIO_BLOCK,
			};
			let bytes = read_body(
				self.source.as_mut(),
				block.data_at,
				block.data_len,
				limit as u64,
			)?;
			let step = match kind {
				Kind::Video => self.header.video.as_ref().map(|track| track.frame_seconds),
				Kind::Audio => self.header.audio.as_ref().map(|track| track.frame_seconds),
			}
			.unwrap_or(0.0);
			let pts = self.seconds(block.time);
			if pts > MAX_SECONDS {
				return Err(INVALID);
			}
			for (lace, data) in delace(bytes, block.lacing)?.into_iter().enumerate() {
				self.cursors[index].laced.push_back(Frame {
					pts: pts + step * lace as f64,
					key: block.key,
					laced: lace > 0,
					data,
				});
			}
		}
		Err(INVALID)
	}

	/// Returns one track to the first Cluster.
	pub(super) fn rewind(&mut self, kind: Kind) {
		let cursor = &mut self.cursors[kind as usize];
		cursor.walk = Walk::at(self.first_cluster);
		cursor.laced.clear();
		cursor.need_key = false;
	}

	/// Moves the video track to the Cluster holding the last indexed video keyframe at or
	/// before `seconds`; without a usable index, to the one a bounded scan finds. The audio
	/// track starts `pre_roll` seconds earlier by the same rule, so a decoder that needs
	/// warm-up has audio to discard before the target.
	pub(super) fn seek(&mut self, seconds: f64, pre_roll: f64) -> Result<(), &'static str> {
		let starts = self.locate(seconds, pre_roll)?;
		for (kind, at) in [Kind::Video, Kind::Audio].into_iter().zip(starts) {
			self.start(kind, at);
		}
		Ok(())
	}

	/// [`Self::seek`] for the video track alone; audio keeps its place.
	#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
	pub(super) fn seek_video(&mut self, seconds: f64) -> Result<(), &'static str> {
		let [at, _] = self.locate(seconds, 0.0)?;
		self.start(Kind::Video, at);
		Ok(())
	}

	fn start(&mut self, kind: Kind, at: u64) {
		let cursor = &mut self.cursors[kind as usize];
		cursor.walk = Walk::at(at);
		cursor.laced.clear();
		cursor.need_key = kind == Kind::Video;
	}

	/// The Clusters the video and the audio track start from for a seek.
	fn locate(&mut self, seconds: f64, pre_roll: f64) -> Result<[u64; 2], &'static str> {
		if !seconds.is_finite() || seconds < 0.0 || !pre_roll.is_finite() {
			return Err(INVALID);
		}
		let ticks = |seconds: f64| (seconds.max(0.0) * 1e9 / self.header.scale as f64) as u64;
		let targets = [ticks(seconds), ticks(seconds - pre_roll.max(0.0))];
		if self.cues.is_none() {
			self.cues = Some(self.read_cues().unwrap_or_default());
		}
		let cues = self.cues.as_deref().unwrap_or_default();
		let indexed = targets.map(|target| {
			cues.iter()
				.rev()
				.find(|(time, _)| *time <= target)
				.map_or(self.first_cluster, |(_, at)| *at)
		});
		// An index entry that does not lead to a Cluster would end the video at once.
		let usable =
			!cues.is_empty() && self.starts_cluster(indexed[0]) && self.starts_cluster(indexed[1]);
		Ok(if usable { indexed } else { self.scan(targets) })
	}

	fn starts_cluster(&mut self, at: u64) -> bool {
		peek(self.source.as_mut(), at, self.header.end)
			.ok()
			.and_then(|(bytes, len)| element(&bytes[..len]))
			.is_some_and(|(id, _, _)| id == CLUSTER)
	}

	fn read_cues(&mut self) -> Result<Vec<(u64, u64)>, &'static str> {
		let (Some(at), Some(video)) = (self.header.cues, self.number(Kind::Video)) else {
			return Ok(Vec::new());
		};
		let end = self.header.end;
		let (bytes, len) = peek(self.source.as_mut(), at, end)?;
		let (id, size, header) = element(&bytes[..len]).ok_or(INVALID)?;
		let body = at + header as u64;
		let size = size.ok_or(INVALID)?;
		if id != CUES || body.checked_add(size).is_none_or(|next| next > end) {
			return Err(INVALID);
		}
		let bytes = read_body(self.source.as_mut(), body, size, MAX_CUES_ELEMENT)?;
		let mut cues = Vec::new();
		for (_, point) in Elements::new(&bytes).filter(|(id, _)| *id == CUE_POINT) {
			let mut time = None;
			let mut cluster = None;
			for (id, body) in Elements::new(point) {
				match id {
					CUE_TIME => time = Some(unsigned(body)?),
					CUE_TRACK_POSITIONS => {
						let (mut track, mut position) = (0, None);
						for (id, body) in Elements::new(body) {
							match id {
								CUE_TRACK => track = unsigned(body)?,
								CUE_CLUSTER_POSITION => position = Some(unsigned(body)?),
								_ => {}
							}
						}
						if track == video {
							cluster = position;
						}
					}
					_ => {}
				}
			}
			let (Some(time), Some(cluster)) = (time, cluster) else {
				continue;
			};
			let at = self
				.header
				.segment
				.checked_add(cluster)
				.filter(|at| *at >= self.first_cluster && *at < end)
				.ok_or(INVALID)?;
			if cues.len() == MAX_CUES {
				return Err(INVALID);
			}
			cues.push((time, at));
		}
		cues.sort_unstable();
		Ok(cues)
	}

	/// Bounded walk for files without a usable index: for each target, the last Cluster
	/// holding a video keyframe at or before it; `targets[1]` is the earlier one. A Cluster
	/// is left as soon as its keyframe is found; one without a keyframe is walked to its
	/// end and passed over, because decoding cannot start inside it.
	fn scan(&mut self, targets: [u64; 2]) -> [u64; 2] {
		let video = self.number(Kind::Video);
		let mut walk = Walk::at(self.first_cluster);
		let (mut best, mut current) = ([self.first_cluster; 2], None);
		for _ in 0..MAX_STEPS {
			match self.step(&mut walk) {
				Ok(Step::Cluster(at)) => current = Some(at),
				// A block may sit up to 32,768 ticks before its Cluster's timestamp.
				Ok(Step::Time) if walk.cluster_time > targets[0].saturating_add(32_768) => break,
				Ok(Step::Block(block)) if Some(block.track) == video => {
					if block.time > targets[0] {
						break;
					}
					// The Cluster stays a candidate until one of its blocks is a keyframe.
					if block.key
						&& let Some(at) = current.take()
					{
						best[0] = at;
						if block.time <= targets[1] {
							best[1] = at;
						}
						if walk.sized {
							walk.at = walk.cluster_end;
						}
					}
				}
				Ok(Step::End) | Err(_) => break,
				Ok(_) => {}
			}
		}
		best
	}

	/// Streamed files record no duration: take the last video timestamp from the final
	/// Cluster found in a bounded window at the end of the file, or failing that from a
	/// bounded walk over the whole file.
	fn tail_duration(&mut self) -> Result<f64, &'static str> {
		let video = self.number(Kind::Video).ok_or(UNSUPPORTED)?;
		let end = self.header.end;
		let start = end.saturating_sub(TAIL_WINDOW).max(self.first_cluster);
		let window = read_body(self.source.as_mut(), start, end - start, TAIL_WINDOW)?;
		let marker = CLUSTER.to_be_bytes();
		let candidates: Vec<u64> = window
			.windows(4)
			.enumerate()
			.rev()
			.filter(|(_, bytes)| *bytes == marker)
			.map(|(offset, _)| start + offset as u64)
			.take(64)
			.collect();
		drop(window);
		let mut steps = 0;
		'candidates: for candidate in candidates {
			let mut walk = Walk::at(candidate);
			let mut last = None;
			loop {
				steps += 1;
				if steps > DURATION_STEPS {
					break 'candidates;
				}
				match self.step(&mut walk) {
					Ok(Step::End) => break,
					Ok(Step::Block(block)) if block.track == video => {
						last = last.max(Some(block.time));
					}
					Ok(_) => {}
					// The marker bytes were payload, not an element.
					Err(_) => continue 'candidates,
				}
			}
			if let Some(last) = last {
				return self.duration_after(last);
			}
		}
		self.walked_duration(video)
	}

	/// The duration of a file whose last Cluster starts before the tail window, or whose
	/// tail holds no video. Sized Clusters are hopped and only the last one is read block
	/// by block; unsized ones have to be walked. When the step budget runs out first, or
	/// the file is damaged part-way, the duration is extrapolated from the bytes covered:
	/// an estimate keeps the attachment playable, and playback still ends with its frames.
	fn walked_duration(&mut self, video: u64) -> Result<f64, &'static str> {
		let end = self.header.end;
		let mut walk = Walk::at(self.first_cluster);
		let (mut last, mut cluster, mut hopped) = (None::<u64>, self.first_cluster, None);
		let mut hop = true;
		for _ in 0..DURATION_STEPS {
			match self.step(&mut walk) {
				Ok(Step::Cluster(at)) => cluster = at,
				Ok(Step::Time) => {
					last = last.max(Some(walk.cluster_time));
					if hop && walk.sized {
						hopped = Some(cluster);
						walk.at = walk.cluster_end;
					}
				}
				Ok(Step::Block(block)) if block.track == video => {
					hopped = None;
					last = last.max(Some(block.time));
				}
				Ok(Step::End) => match hopped.take() {
					// The last Cluster was hopped: go back and read its blocks.
					Some(at) => {
						walk = Walk::at(at);
						hop = false;
					}
					None => return self.duration_after(last.ok_or(UNSUPPORTED)?),
				},
				Ok(_) => {}
				Err(_) => break,
			}
		}
		let covered = walk.at.saturating_sub(self.first_cluster).max(1) as f64;
		let share = (end - self.first_cluster) as f64 / covered;
		let seconds = self.seconds(last.ok_or(UNSUPPORTED)?) * share.max(1.0);
		if seconds > MAX_SECONDS {
			return Err(TOO_LONG);
		}
		Ok(seconds.max(1.0 / 30.0))
	}

	/// The duration of a file whose last video frame starts at `last` ticks.
	fn duration_after(&self, last: u64) -> Result<f64, &'static str> {
		let frame = self
			.header
			.video
			.as_ref()
			.map_or(0.0, |track| track.frame_seconds);
		let duration = self.seconds(last) + if frame > 0.0 { frame } else { 1.0 / 30.0 };
		if duration > MAX_SECONDS {
			return Err(TOO_LONG);
		}
		Ok(duration)
	}
}

impl Walk {
	fn at(at: u64) -> Self {
		Self {
			at,
			cluster_end: 0,
			in_cluster: false,
			sized: true,
			cluster_time: 0,
		}
	}
}

/// Splits a block payload into its frames. Every lace size is checked against the bytes
/// that are actually there.
fn delace(bytes: Vec<u8>, lacing: u8) -> Result<Vec<Vec<u8>>, &'static str> {
	if lacing == 0 {
		return Ok(vec![bytes]);
	}
	let count = usize::from(*bytes.first().ok_or(INVALID)?) + 1;
	if count > MAX_LACES {
		return Err(INVALID);
	}
	let mut at = 1;
	let mut sizes = Vec::with_capacity(count);
	match lacing {
		// Xiph: each size is a run of 255s closed by a smaller byte.
		1 => {
			for _ in 0..count - 1 {
				let mut size = 0_usize;
				loop {
					let byte = *bytes.get(at).ok_or(INVALID)?;
					at += 1;
					size += usize::from(byte);
					if byte != 255 {
						break;
					}
				}
				sizes.push(size);
			}
		}
		// EBML: the first size, then signed differences from the previous one.
		3 => {
			let mut size = 0_i64;
			for index in 0..count - 1 {
				let (value, len) = bytes.get(at..).and_then(vint).ok_or(INVALID)?;
				let value = i64::try_from(value).map_err(|_| INVALID)?;
				at += len;
				size = if index == 0 {
					value
				} else {
					size.checked_add(value - ((1_i64 << (7 * len - 1)) - 1))
						.ok_or(INVALID)?
				};
				sizes.push(usize::try_from(size).map_err(|_| INVALID)?);
			}
		}
		// Fixed: equal shares of the payload.
		_ => {
			let payload = bytes.len() - at;
			if !payload.is_multiple_of(count) {
				return Err(INVALID);
			}
			sizes.resize(count - 1, payload / count);
		}
	}
	let mut frames = Vec::with_capacity(count);
	for size in sizes {
		let end = at.checked_add(size).ok_or(INVALID)?;
		frames.push(bytes.get(at..end).ok_or(INVALID)?.to_vec());
		at = end;
	}
	frames.push(bytes.get(at..).ok_or(INVALID)?.to_vec());
	Ok(frames)
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::io::Cursor;

	const VP9: &[u8] =
		include_bytes!("../../../../apps/desktop/tests/fixtures/video-vp9-opus.webm");

	/// One element with the shortest size field that fits.
	fn el(id: u32, body: &[u8]) -> Vec<u8> {
		let mut out: Vec<u8> = id
			.to_be_bytes()
			.into_iter()
			.skip_while(|byte| *byte == 0)
			.collect();
		if body.len() < 127 {
			out.push(0x80 | body.len() as u8);
		} else {
			out.extend_from_slice(&(0x0100_0000_0000_0000_u64 | body.len() as u64).to_be_bytes());
		}
		out.extend_from_slice(body);
		out
	}

	/// A minimal file: one VP9 track (number 1) and the given Segment children after it.
	fn file(clusters: &[Vec<u8>]) -> Vec<u8> {
		let entry = [
			el(TRACK_NUMBER, &[1]),
			el(TRACK_TYPE, &[1]),
			el(CODEC_ID, b"V_VP9"),
			el(
				VIDEO,
				&[el(PIXEL_WIDTH, &[64]), el(PIXEL_HEIGHT, &[32])].concat(),
			),
		]
		.concat();
		let mut segment = [
			el(INFO, &el(DURATION, &1000_f32.to_be_bytes())),
			el(TRACKS, &el(TRACK_ENTRY, &entry)),
		]
		.concat();
		for cluster in clusters {
			segment.extend_from_slice(cluster);
		}
		[el(EBML, &el(DOC_TYPE, b"webm")), el(SEGMENT, &segment)].concat()
	}

	fn simple_block(flags: u8, payload: &[u8]) -> Vec<u8> {
		el(SIMPLE_BLOCK, &[&[0x81, 0, 0, flags][..], payload].concat())
	}

	fn frames(bytes: Vec<u8>) -> Result<Vec<Vec<u8>>, &'static str> {
		let mut demuxer = Demuxer::open(Box::new(Cursor::new(bytes)))?;
		let mut out = Vec::new();
		while let Some(frame) = demuxer.next(Kind::Video)? {
			out.push(frame.data);
		}
		Ok(out)
	}

	#[test]
	fn fixture_tracks_frames_and_cue_seek() {
		let mut demuxer = Demuxer::open(Box::new(Cursor::new(VP9))).unwrap();
		let header = demuxer.header().clone();
		assert!(header.webm);
		assert!((1.9..2.2).contains(&header.duration), "{}", header.duration);
		let video = header.video.unwrap();
		assert_eq!(
			(video.codec, video.width, video.height),
			(Codec::Vp9, 320, 180)
		);
		let audio = header.audio.unwrap();
		assert_eq!(
			(audio.codec, audio.sample_rate, audio.channels),
			(Codec::Opus, 48_000, 2)
		);
		assert!(audio.private.starts_with(b"OpusHead"));
		assert!((0.006..0.007).contains(&audio.codec_delay));
		// Each track reads independently and in order, whichever is asked first.
		let (mut videos, mut last) = (0, -1.0);
		while let Some(frame) = demuxer.next(Kind::Video).unwrap() {
			assert!(frame.pts > last && !frame.data.is_empty());
			assert!(videos > 0 || frame.key);
			last = frame.pts;
			videos += 1;
		}
		assert_eq!(videos, 48);
		let mut audios = 0;
		while let Some(frame) = demuxer.next(Kind::Audio).unwrap() {
			assert!(!frame.data.is_empty());
			audios += 1;
		}
		assert!(audios > 90, "{audios}");
		// The index leads to the keyframe at one second; the scan finds the same Cluster.
		demuxer.seek(1.5, 0.0).unwrap();
		let frame = demuxer.next(Kind::Video).unwrap().unwrap();
		assert!(
			frame.key && (0.9..=1.5).contains(&frame.pts),
			"{}",
			frame.pts
		);
		let target = (1.5 * 1e9 / demuxer.header.scale as f64) as u64;
		let indexed = demuxer
			.cues
			.as_ref()
			.unwrap()
			.iter()
			.rev()
			.find(|(time, _)| *time <= target)
			.unwrap()
			.1;
		assert_eq!(demuxer.scan([target; 2]), [indexed; 2]);
		assert!(demuxer.seek(f64::NAN, 0.0).is_err());
		// Audio that needs warm-up starts a keyframe Cluster earlier when the target sits
		// at the start of one; video still starts at its keyframe.
		demuxer.seek(1.0, 0.0).unwrap();
		let unwarmed = demuxer.next(Kind::Audio).unwrap().unwrap().pts;
		assert!((0.95..=1.01).contains(&unwarmed), "{unwarmed}");
		demuxer.seek(1.0, 0.08).unwrap();
		let warmed = demuxer.next(Kind::Audio).unwrap().unwrap().pts;
		assert!(warmed <= 0.92, "{warmed}");
		let frame = demuxer.next(Kind::Video).unwrap().unwrap();
		assert!(frame.key && (frame.pts - 1.0).abs() < 0.001);
	}

	#[test]
	fn lacing_splits_frames_and_rejects_sizes_past_the_payload() {
		// Xiph: three frames of 1, 2 and the remaining 3 bytes.
		let xiph = simple_block(0x82, &[2, 1, 2, 10, 20, 21, 30, 31, 32]);
		// EBML: 2 bytes, then one byte more (delta +1), then the remaining byte.
		let ebml = simple_block(0x86, &[2, 0x82, 0xc0, 1, 2, 3, 4, 5, 6]);
		let fixed = simple_block(0x84, &[1, 7, 8, 9, 10]);
		let cluster = el(CLUSTER, &[el(TIMESTAMP, &[0]), xiph, ebml, fixed].concat());
		assert_eq!(
			frames(file(&[cluster])).unwrap(),
			[
				vec![10],
				vec![20, 21],
				vec![30, 31, 32],
				vec![1, 2],
				vec![3, 4, 5],
				vec![6],
				vec![7, 8],
				vec![9, 10]
			]
		);
		for bad in [
			// A Xiph size larger than the payload, and a size run that never closes.
			simple_block(0x82, &[1, 200, 1, 2, 3]),
			simple_block(0x82, &[1, 255, 255]),
			// An EBML difference that drives the size below zero.
			simple_block(0x86, &[2, 0x81, 0x80, 1, 2, 3]),
			// Fixed lacing that does not divide the payload.
			simple_block(0x84, &[2, 1, 2, 3, 4]),
		] {
			let cluster = el(CLUSTER, &[el(TIMESTAMP, &[0]), bad].concat());
			assert_eq!(frames(file(&[cluster])), Err(INVALID));
		}
	}

	#[test]
	fn lying_sizes_and_truncated_files_fail_without_allocating_for_them() {
		let block = simple_block(0x80, &[1, 2, 3]);
		let cluster = el(CLUSTER, &[el(TIMESTAMP, &[0]), block.clone()].concat());
		let good = file(std::slice::from_ref(&cluster));
		assert_eq!(frames(good.clone()).unwrap(), [vec![1, 2, 3]]);
		// A block that claims a gigabyte inside a few bytes of Cluster.
		let mut huge = vec![0xa3, 0x01, 0, 0, 0, 0x40, 0, 0, 0];
		huge.extend_from_slice(&[0x81, 0, 0, 0x80, 1]);
		let lying = el(CLUSTER, &[el(TIMESTAMP, &[0]), huge].concat());
		assert_eq!(frames(file(&[lying])), Err(INVALID));
		// A block inside the stream but larger than any sample may be.
		let oversize = vec![0; MAX_BYTES + 1];
		let cluster = el(
			CLUSTER,
			&[el(TIMESTAMP, &[0]), simple_block(0x80, &oversize)].concat(),
		);
		assert_eq!(frames(file(&[cluster])), Err(INVALID));
		// A Segment or Tracks element that claims more than the stream holds.
		let mut cut = good.clone();
		cut.truncate(good.len() - 2);
		assert!(Demuxer::open(Box::new(Cursor::new(cut))).is_err());
		let tracks = good
			.windows(4)
			.position(|w| w == TRACKS.to_be_bytes())
			.unwrap();
		let mut lying = good.clone();
		lying[tracks + 4] = 0xff - 0x40;
		assert!(Demuxer::open(Box::new(Cursor::new(lying))).is_err());
		// An oversized CodecPrivate is refused before it is copied.
		assert_eq!(
			track(&el(CODEC_PRIVATE, &vec![0; MAX_CODEC_PRIVATE + 1])).err(),
			Some(INVALID)
		);
	}

	fn unsized_cluster(time: u8, children: Vec<u8>) -> Vec<u8> {
		[
			&CLUSTER.to_be_bytes()[..],
			&[0xff],
			&el(TIMESTAMP, &[time]),
			&children,
		]
		.concat()
	}

	/// A BlockGroup at five ticks into its Cluster; a reference makes it a delta frame.
	fn group(reference: bool, payload: &[u8]) -> Vec<u8> {
		group_at(5, reference, payload)
	}

	fn group_at(relative: i16, reference: bool, payload: &[u8]) -> Vec<u8> {
		let [high, low] = relative.to_be_bytes();
		let mut body = el(BLOCK, &[&[0x81, high, low, 0][..], payload].concat());
		if reference {
			body.extend_from_slice(&el(REFERENCE_BLOCK, &[0xff]));
		}
		el(BLOCK_GROUP, &body)
	}

	/// A streamed file: no duration, no index, a Segment without a size.
	fn streamed(clusters: &[Vec<u8>]) -> Vec<u8> {
		let mut bytes = file(&[]);
		let info = bytes
			.windows(4)
			.position(|w| w == INFO.to_be_bytes())
			.unwrap();
		bytes.splice(info..info + 5 + 7, []);
		let segment = bytes
			.windows(4)
			.position(|w| w == SEGMENT.to_be_bytes())
			.unwrap();
		bytes[segment + 4] = 0xff;
		for cluster in clusters {
			bytes.extend_from_slice(cluster);
		}
		bytes
	}

	#[test]
	fn unsized_clusters_block_groups_and_missing_duration() {
		let bytes = streamed(&[
			unsized_cluster(0, group(false, &[1])),
			unsized_cluster(100, [group(false, &[2]), group(true, &[3])].concat()),
		]);
		let mut demuxer = Demuxer::open(Box::new(Cursor::new(bytes))).unwrap();
		// Last block at 105 ms plus one assumed frame.
		assert!((0.13..0.14).contains(&demuxer.header().duration));
		let mut seen = Vec::new();
		while let Some(frame) = demuxer.next(Kind::Video).unwrap() {
			seen.push((
				frame.data[0],
				frame.key,
				(frame.pts * 1000.0).round() as u32,
			));
		}
		assert_eq!(seen, [(1, true, 5), (2, true, 105), (3, false, 105)]);
		// Without an index the scan lands on the second Cluster's keyframe.
		demuxer.seek(0.12, 0.0).unwrap();
		assert_eq!(demuxer.next(Kind::Video).unwrap().unwrap().data, [2]);
	}

	/// Regression: a streamed file whose last Cluster starts before the 512 KiB tail
	/// window was refused, which left WebM without a lane on macOS.
	#[test]
	fn duration_is_found_when_the_last_cluster_starts_before_the_tail_window() {
		let big = vec![7; 300 * 1024];
		let frames = [group(false, &big), group(true, &big), group(true, &big)].concat();
		for cluster in [
			unsized_cluster(100, frames.clone()),
			el(CLUSTER, &[el(TIMESTAMP, &[100]), frames].concat()),
		] {
			let bytes = streamed(&[unsized_cluster(0, group(false, &[1])), cluster]);
			let demuxer = Demuxer::open(Box::new(Cursor::new(bytes))).unwrap();
			assert!((0.13..0.14).contains(&demuxer.header().duration));
		}
	}

	/// Regression: a seek into a Cluster of delta frames found no keyframe and ended the
	/// video; decoding has to restart from the earlier Cluster that holds one.
	#[test]
	fn seek_without_an_index_restarts_at_the_last_keyframe_cluster() {
		let bytes = streamed(&[
			unsized_cluster(0, group(false, &[1])),
			unsized_cluster(100, group(true, &[2])),
			el(
				CLUSTER,
				&[el(TIMESTAMP, &[200]), group(true, &[3])].concat(),
			),
		]);
		let mut demuxer = Demuxer::open(Box::new(Cursor::new(bytes))).unwrap();
		demuxer.seek(0.35, 0.0).unwrap();
		let mut seen = Vec::new();
		while let Some(frame) = demuxer.next(Kind::Video).unwrap() {
			seen.push(frame.data[0]);
		}
		assert_eq!(seen, [1, 2, 3]);
	}

	/// Regression: a header the owned lane refuses for its own reason (here a duration over
	/// two hours) was reported on macOS as an unsupported codec.
	#[cfg(target_os = "macos")]
	#[test]
	fn a_refused_header_reaches_the_user_with_its_own_reason() {
		let mut bytes = file(&[el(
			CLUSTER,
			&[el(TIMESTAMP, &[0]), simple_block(0x80, &[1])].concat(),
		)]);
		let duration = bytes
			.windows(3)
			.position(|w| w == [0x44, 0x89, 0x84])
			.unwrap();
		bytes[duration + 3..duration + 7].copy_from_slice(&1e10_f32.to_be_bytes());
		assert_eq!(
			crate::video::open(Box::new(Cursor::new(bytes))).err(),
			Some(TOO_LONG)
		);
	}

	/// Regression: Void elements before the Segment were walked without a limit, one seek
	/// each, so a small file of padding cost millions of reads.
	#[test]
	fn padding_before_the_segment_is_bounded() {
		let padded = |voids: usize| {
			let good = file(&[el(
				CLUSTER,
				&[el(TIMESTAMP, &[0]), simple_block(0x80, &[1])].concat(),
			)]);
			let segment = good
				.windows(4)
				.position(|w| w == SEGMENT.to_be_bytes())
				.unwrap();
			let mut bytes = good[..segment].to_vec();
			bytes.extend([0xec, 0x80].repeat(voids));
			bytes.extend_from_slice(&good[segment..]);
			Demuxer::open(Box::new(Cursor::new(bytes))).map(|_| ())
		};
		assert_eq!(padded(3), Ok(()));
		assert_eq!(padded(MAX_TOP_LEVEL + 1), Err(INVALID));
	}

	/// Review regressions in the keyframe scan: a Cluster whose first video block is a
	/// delta frame lost its place as a candidate, and a Cluster timestamp past the target
	/// stopped the scan although its blocks sit before it.
	#[test]
	fn scan_finds_a_late_keyframe_in_a_cluster_stamped_after_the_target() {
		let bytes = streamed(&[
			unsized_cluster(0, group(false, &[1])),
			unsized_cluster(
				120,
				[group_at(-40, true, &[2]), group_at(-30, false, &[3])].concat(),
			),
		]);
		let mut demuxer = Demuxer::open(Box::new(Cursor::new(bytes))).unwrap();
		demuxer.seek(0.1, 0.0).unwrap();
		let frame = demuxer.next(Kind::Video).unwrap().unwrap();
		assert_eq!((frame.data, frame.key), (vec![3], true));
	}

	/// Tracks may follow the first Cluster when the SeekHead points at them, and an index
	/// entry that leads somewhere other than a Cluster must not end the video.
	#[test]
	fn seek_head_references_are_followed_and_bad_cues_fall_back_to_the_scan() {
		let entry = [
			el(TRACK_NUMBER, &[1]),
			el(TRACK_TYPE, &[1]),
			el(CODEC_ID, b"V_VP9"),
			el(
				VIDEO,
				&[el(PIXEL_WIDTH, &[64]), el(PIXEL_HEIGHT, &[32])].concat(),
			),
		]
		.concat();
		let tracks = el(TRACKS, &el(TRACK_ENTRY, &entry));
		let info = el(INFO, &el(DURATION, &1000_f32.to_be_bytes()));
		let clusters = [
			el(CLUSTER, &[el(TIMESTAMP, &[0]), group(false, &[1])].concat()),
			el(
				CLUSTER,
				&[el(TIMESTAMP, &[100]), group(false, &[2])].concat(),
			),
		]
		.concat();
		let seek = |id: u32, position: u16| {
			el(
				SEEK,
				&[
					el(SEEK_ID, &id.to_be_bytes()),
					el(SEEK_POSITION, &position.to_be_bytes()),
				]
				.concat(),
			)
		};
		// Positions count from the start of the Segment body; the SeekHead's own size does
		// not depend on the values in it.
		let head = |tracks_at: u16, cues_at: u16| {
			el(
				SEEK_HEAD,
				&[seek(TRACKS, tracks_at), seek(CUES, cues_at)].concat(),
			)
		};
		let tracks_at = (head(0, 0).len() + info.len() + clusters.len()) as u16;
		let cues_at = tracks_at + tracks.len() as u16;
		// The only cue claims the keyframe at 100 ticks is in the Tracks element.
		let cues = el(
			CUES,
			&el(
				CUE_POINT,
				&[
					el(CUE_TIME, &[100]),
					el(
						CUE_TRACK_POSITIONS,
						&[
							el(CUE_TRACK, &[1]),
							el(CUE_CLUSTER_POSITION, &tracks_at.to_be_bytes()),
						]
						.concat(),
					),
				]
				.concat(),
			),
		);
		let segment = [head(tracks_at, cues_at), info, clusters, tracks, cues].concat();
		let bytes = [el(EBML, &el(DOC_TYPE, b"webm")), el(SEGMENT, &segment)].concat();
		let mut demuxer = Demuxer::open(Box::new(Cursor::new(bytes))).unwrap();
		assert_eq!(demuxer.header().video.as_ref().unwrap().codec, Codec::Vp9);
		demuxer.seek(0.11, 0.0).unwrap();
		assert_eq!(demuxer.cues.as_ref().unwrap().len(), 1);
		assert_eq!(demuxer.next(Kind::Video).unwrap().unwrap().data, [2]);
	}

	#[test]
	fn nested_clusters_and_half_read_block_groups_are_refused() {
		// A sized Cluster cannot contain another Cluster.
		let inner = el(
			CLUSTER,
			&[el(TIMESTAMP, &[0]), simple_block(0x80, &[1])].concat(),
		);
		let outer = el(CLUSTER, &[el(TIMESTAMP, &[0]), inner].concat());
		assert_eq!(frames(file(&[outer])), Err(INVALID));
		// A reference hidden behind more children than are inspected must not leave the
		// block marked as a keyframe.
		let mut body = el(BLOCK, &[0x81, 0, 0, 0, 1]);
		body.extend([0xec, 0x80].repeat(MAX_GROUP_CHILDREN));
		body.extend_from_slice(&el(REFERENCE_BLOCK, &[0xff]));
		let cluster = el(
			CLUSTER,
			&[el(TIMESTAMP, &[0]), el(BLOCK_GROUP, &body)].concat(),
		);
		assert_eq!(frames(file(&[cluster])), Err(INVALID));
	}

	/// Regression: a compressed subtitle track made the whole file unplayable. Content
	/// encodings only matter on a track that would be decoded.
	#[test]
	fn encoded_tracks_are_refused_only_when_they_would_be_played() {
		let encodings = el(CONTENT_ENCODINGS, &[0xec, 0x80]);
		let subtitles = [
			el(TRACK_NUMBER, &[3]),
			el(TRACK_TYPE, &[17]),
			el(CODEC_ID, b"S_TEXT/UTF8"),
			encodings.clone(),
		]
		.concat();
		assert!(matches!(track(&subtitles), Ok(None)));
		let video = [
			el(TRACK_NUMBER, &[1]),
			el(TRACK_TYPE, &[1]),
			el(CODEC_ID, b"V_VP9"),
			el(
				VIDEO,
				&[el(PIXEL_WIDTH, &[64]), el(PIXEL_HEIGHT, &[32])].concat(),
			),
			encodings,
		]
		.concat();
		assert_eq!(track(&video).err(), Some(UNSUPPORTED));
	}

	/// A Dolby Vision configuration in a block-addition mapping reaches the track.
	#[test]
	fn dolby_vision_mapping_gives_the_profile() {
		let mapping = [
			el(BLOCK_ADD_ID_TYPE, b"dvcC"),
			el(BLOCK_ADD_ID_EXTRA_DATA, &[1, 0, 5 << 1, 0]),
		]
		.concat();
		let entry = [
			el(TRACK_NUMBER, &[1]),
			el(TRACK_TYPE, &[1]),
			el(CODEC_ID, b"V_MPEGH/ISO/HEVC"),
			el(
				VIDEO,
				&[el(PIXEL_WIDTH, &[64]), el(PIXEL_HEIGHT, &[32])].concat(),
			),
			el(BLOCK_ADDITION_MAPPING, &mapping),
		]
		.concat();
		let Ok(Some(Track::Video(track))) = track(&entry) else {
			panic!("no video track");
		};
		assert_eq!((track.codec, track.dolby_vision), (Codec::Hevc, Some(5)));
	}
}
