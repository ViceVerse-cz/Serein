//! Header probe: reads the container header and the codec configuration, nothing else, so a
//! lane can be chosen before any decoder is created. Pure Rust on every OS. MP4 reads the
//! bounded `moov` like the demuxer; WebM reads the EBML header, Info and Tracks. A file the
//! probe recognises but cannot fully parse is reported with [`VideoCodec::Other`] and left
//! to the lane that opens it to reject.
use super::{INVALID, ReadSeek, mp4, webm};
use std::io::SeekFrom;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Container {
	Mp4,
	QuickTime,
	WebM,
	Matroska,
	Ogg,
	Avi,
	MpegTs,
	Flv,
	Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoCodec {
	H264,
	Hevc,
	Av1,
	Vp9,
	Vp8,
	ProRes,
	Mpeg4Part2,
	/// Another codec, or one the probe could not determine.
	Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioCodec {
	None,
	Aac,
	Opus,
	Vorbis,
	Flac,
	Mp3,
	Ac3,
	Eac3,
	Alac,
	Pcm,
	Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer {
	Sdr,
	/// SMPTE ST 2084 (HDR10, Dolby Vision).
	Pq,
	/// ARIB STD-B67 hybrid log-gamma.
	Hlg,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Probe {
	pub container: Container,
	pub video: VideoCodec,
	/// H.264 `profile_idc`, HEVC general profile, AV1 `seq_profile` or VP9 profile.
	pub profile: u8,
	/// Bits per sample; 8 when the header does not say.
	pub bit_depth: u8,
	/// `false` for 4:2:2 and 4:4:4 where the header says so.
	pub subsampled: bool,
	pub transfer: Transfer,
	/// Dolby Vision profile, when the track is tagged as Dolby Vision.
	pub dolby_vision: Option<u8>,
	pub alpha: bool,
	pub audio: AudioCodec,
	/// Coded size before rotation; zero when unknown.
	pub width: u32,
	pub height: u32,
	/// Seconds; zero when the header does not record it.
	pub duration: f64,
	/// Audio channels as the MP4 sample entry counts them; zero when unknown or silent.
	pub channels: u16,
	/// BT.2020 primaries, where the MP4 colour box says so.
	pub wide_gamut: bool,
	/// An MP4 track has an edit list that does more than skip a short lead-in: several
	/// edits, an empty edit, or a start more than half a second into the media.
	pub edited: bool,
}

impl Probe {
	fn new(container: Container) -> Self {
		Self {
			container,
			video: VideoCodec::Other,
			profile: 0,
			bit_depth: 8,
			subsampled: true,
			transfer: Transfer::Sdr,
			dolby_vision: None,
			alpha: false,
			audio: AudioCodec::None,
			width: 0,
			height: 0,
			duration: 0.0,
			channels: 0,
			wide_gamut: false,
			edited: false,
		}
	}
}

/// Probes a stream of `length` bytes. Fails only when the stream cannot be read.
pub fn probe(source: &mut dyn ReadSeek, length: u64) -> Result<Probe, &'static str> {
	let mut head = [0_u8; 12];
	let len = length.min(12) as usize;
	source.seek(SeekFrom::Start(0)).map_err(|_| INVALID)?;
	source.read_exact(&mut head[..len]).map_err(|_| INVALID)?;
	let head = &head[..len];
	if head.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
		return Ok(probe_webm(source, length));
	}
	if matches!(
		head.get(4..8),
		Some(b"ftyp" | b"moov" | b"mdat" | b"free" | b"skip" | b"wide")
	) {
		let quicktime = head.get(4..8) != Some(b"ftyp") || head.get(8..12) == Some(b"qt  ");
		let mut probe = Probe::new(if quicktime {
			Container::QuickTime
		} else {
			Container::Mp4
		});
		if let Ok(moov) = mp4::read_moov(source, length) {
			probe_moov(&moov, &mut probe);
		}
		return Ok(probe);
	}
	let container = if head.starts_with(b"OggS") {
		Container::Ogg
	} else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"AVI ") {
		Container::Avi
	} else if head.starts_with(b"FLV") {
		Container::Flv
	} else if head.first() == Some(&0x47) && sync_byte_at(source, 188) {
		Container::MpegTs
	} else {
		Container::Unknown
	};
	Ok(Probe::new(container))
}

fn sync_byte_at(source: &mut dyn ReadSeek, at: u64) -> bool {
	let mut byte = [0_u8];
	source.seek(SeekFrom::Start(at)).is_ok()
		&& source.read_exact(&mut byte).is_ok()
		&& byte[0] == 0x47
}

fn transfer(code: u32) -> Transfer {
	match code {
		16 => Transfer::Pq,
		18 => Transfer::Hlg,
		_ => Transfer::Sdr,
	}
}

fn probe_moov(moov: &[u8], probe: &mut Probe) {
	let (mut video, mut audio) = (false, false);
	// Edit durations are in the movie's timescale, wherever its header sits among the tracks.
	let movie_timescale = mp4::find_box(moov, b"mvhd")
		.and_then(|mvhd| mp4::parse_header_times(mvhd).ok())
		.map_or(0, |(timescale, _)| timescale);
	for (kind, body) in mp4::Boxes::new(moov) {
		match &kind {
			b"mvhd" => {
				if let Ok((timescale, duration)) = mp4::parse_header_times(body)
					&& timescale > 0
				{
					probe.duration = duration as f64 / f64::from(timescale);
				}
			}
			b"trak" => {
				let Some(mdia) = mp4::find_box(body, b"mdia") else {
					continue;
				};
				probe.edited |= edited(body, mdia, movie_timescale);
				let handler = mp4::find_box(mdia, b"hdlr").and_then(|hdlr| hdlr.get(8..12));
				// The description the track's chunks name, as the demuxer resolves it.
				let entry = mp4::find_box(mdia, b"minf")
					.and_then(|minf| mp4::find_box(minf, b"stbl"))
					.and_then(|stbl| {
						let index = mp4::find_box(stbl, b"stsc").map_or(1, mp4::first_description);
						mp4::sample_description(mp4::find_box(stbl, b"stsd")?, index)
					});
				match (handler, entry) {
					(Some(b"vide"), Some((kind, entry))) if !video => {
						video = true;
						visual_entry(&kind, entry, probe);
					}
					(Some(b"soun"), Some((kind, entry))) if !audio => {
						audio = true;
						probe.audio = audio_entry(&kind, entry);
						probe.channels = audio_channels(entry);
					}
					_ => {}
				}
			}
			_ => {}
		}
	}
}

fn visual_entry(kind: &[u8; 4], entry: &[u8], probe: &mut Probe) {
	probe.width = mp4::read_u16(entry, 24).map_or(0, u32::from);
	probe.height = mp4::read_u16(entry, 26).map_or(0, u32::from);
	let children = entry.get(78..).unwrap_or(&[]);
	probe.video = match kind {
		b"avc1" | b"avc3" => VideoCodec::H264,
		b"hvc1" | b"hev1" | b"dvh1" | b"dvhe" => VideoCodec::Hevc,
		b"av01" => VideoCodec::Av1,
		b"vp09" => VideoCodec::Vp9,
		b"vp08" => VideoCodec::Vp8,
		b"apch" | b"apcn" | b"apcs" | b"apco" | b"ap4h" | b"ap4x" => VideoCodec::ProRes,
		b"mp4v" => VideoCodec::Mpeg4Part2,
		_ => VideoCodec::Other,
	};
	let record = |name: &[u8; 4]| mp4::find_box(children, name);
	match probe.video {
		VideoCodec::H264 => avcc(record(b"avcC").unwrap_or(&[]), probe),
		VideoCodec::Hevc => hvcc(record(b"hvcC").unwrap_or(&[]), probe),
		VideoCodec::Av1 => av1c(record(b"av1C").unwrap_or(&[]), probe),
		VideoCodec::Vp9 => {
			// Full-box header, profile, level, then depth (4), subsampling (3), range (1).
			// The colour primaries, transfer and matrix codes follow.
			if let Some(vpcc) = record(b"vpcC").filter(|vpcc| vpcc.len() >= 9) {
				probe.profile = vpcc[4];
				probe.bit_depth = vpcc[6] >> 4;
				probe.subsampled = (vpcc[6] >> 1) & 7 < 2;
				probe.transfer = transfer(u32::from(vpcc[8]));
			}
		}
		_ => {}
	}
	// `nclx` (ISO) and `nclc` (QuickTime): primaries, transfer, matrix as 16-bit codes.
	if let Some(colr) = record(b"colr")
		&& matches!(colr.get(..4), Some(b"nclx" | b"nclc"))
		&& let Ok(code) = mp4::read_u16(colr, 6)
	{
		probe.transfer = transfer(u32::from(code));
		probe.wide_gamut = mp4::read_u16(colr, 4) == Ok(9);
	}
	// Version (2), then profile in the top seven bits.
	if let Some(config) = record(b"dvcC").or_else(|| record(b"dvvC"))
		&& let Some(byte) = config.get(2)
	{
		probe.dolby_vision = Some(byte >> 1);
	} else if matches!(kind, b"dvh1" | b"dvhe") {
		probe.dolby_vision = Some(0);
	}
}

/// AVCDecoderConfigurationRecord: profile, and for the High profiles the trailing chroma
/// format and bit depth.
pub(super) fn avcc(avcc: &[u8], probe: &mut Probe) {
	let Some(&profile) = avcc.get(1) else {
		return;
	};
	probe.profile = profile;
	// High 10 and above allow more than eight bits; the extension below says how many.
	if matches!(profile, 110 | 122 | 244) {
		probe.bit_depth = 10;
	}
	let extension = (|| {
		let mut at = 6;
		for _ in 0..usize::from(avcc.get(5)? & 0x1f) {
			at += 2 + usize::from(mp4::read_u16(avcc, at).ok()?);
		}
		let count = usize::from(*avcc.get(at)?);
		at += 1;
		for _ in 0..count {
			at += 2 + usize::from(mp4::read_u16(avcc, at).ok()?);
		}
		avcc.get(at..at + 2)
	})();
	if let Some(extension) = extension
		&& matches!(profile, 100 | 110 | 122 | 144 | 244)
	{
		probe.subsampled = extension[0] & 3 <= 1;
		probe.bit_depth = (extension[1] & 7) + 8;
	}
}

/// HEVCDecoderConfigurationRecord: general profile, chroma format and luma bit depth.
pub(super) fn hvcc(hvcc: &[u8], probe: &mut Probe) {
	if let (Some(profile), Some(chroma), Some(depth)) = (hvcc.get(1), hvcc.get(16), hvcc.get(17)) {
		probe.profile = profile & 0x1f;
		probe.subsampled = chroma & 3 <= 1;
		probe.bit_depth = (depth & 7) + 8;
	}
}

/// AV1CodecConfigurationRecord: profile, then the depth and subsampling flags.
pub(super) fn av1c(av1c: &[u8], probe: &mut Probe) {
	if let (Some(profile), Some(flags)) = (av1c.get(1), av1c.get(2)) {
		probe.profile = profile >> 5;
		probe.bit_depth = match (flags & 0x40 != 0, flags & 0x20 != 0) {
			(false, _) => 8,
			(true, false) => 10,
			(true, true) => 12,
		};
		// Monochrome, or both chroma axes halved.
		probe.subsampled = flags & 0x10 != 0 || flags & 0x0c == 0x0c;
	}
}

/// Whether a track's edit list (`edts`/`elst`) changes what plays: anything but a single
/// edit at normal speed that starts within half a second of the media's beginning and
/// shows it to within half a second of its end. Those are the only edits the owned demuxer,
/// which plays every sample in order, may ignore. `movie_timescale` is the `mvhd`'s.
fn edited(trak: &[u8], mdia: &[u8], movie_timescale: u32) -> bool {
	/// Half a second, the lead-in and tail an ignored edit may hide.
	const SLACK: f64 = 0.5;
	let Some(elst) = mp4::find_box(trak, b"edts").and_then(|edts| mp4::find_box(edts, b"elst"))
	else {
		return false;
	};
	let (Some(&version), Ok(count)) = (elst.first(), mp4::read_u32(elst, 4)) else {
		return true;
	};
	let wide = |at: usize| {
		Some(
			(u64::from(mp4::read_u32(elst, at).ok()?) << 32)
				| u64::from(mp4::read_u32(elst, at + 4).ok()?),
		)
	};
	// Segment duration in movie ticks, media time in media ticks (-1 for an empty edit),
	// then the rate as 16.16 fixed point: 32-bit times in version 0, 64-bit in version 1.
	let edit = match (count, version) {
		(0, _) => return false,
		(1, 0) => (|| {
			Some((
				u64::from(mp4::read_u32(elst, 8).ok()?),
				i64::from(mp4::read_u32(elst, 12).ok()? as i32),
				mp4::read_u32(elst, 16).ok()?,
			))
		})(),
		(1, 1) => (|| Some((wide(8)?, wide(16)? as i64, mp4::read_u32(elst, 24).ok()?)))(),
		_ => return true,
	};
	let media = mp4::find_box(mdia, b"mdhd")
		.and_then(|mdhd| mp4::parse_header_times(mdhd).ok())
		.filter(|(timescale, _)| *timescale > 0);
	let (Some((segment, start, rate)), Some((timescale, duration))) = (edit, media) else {
		return true;
	};
	let timescale = f64::from(timescale);
	let start = start as f64 / timescale;
	if rate != 0x0001_0000 || !(0.0..=SLACK).contains(&start) {
		return true;
	}
	// A segment of zero runs to the end of the media.
	if segment == 0 {
		return false;
	}
	if movie_timescale == 0 {
		return true;
	}
	let shown = segment as f64 / f64::from(movie_timescale);
	shown + SLACK < duration as f64 / timescale - start
}

/// The channel count of a sound sample entry: 16-bit in versions 0 and 1, 32-bit in the
/// QuickTime version 2 layout.
fn audio_channels(entry: &[u8]) -> u16 {
	match mp4::read_u16(entry, 8) {
		Ok(0 | 1) => mp4::read_u16(entry, 16).unwrap_or(0),
		Ok(2) => mp4::read_u32(entry, 40).map_or(0, |count| count.min(u32::from(u16::MAX)) as u16),
		_ => 0,
	}
}

fn audio_entry(kind: &[u8; 4], entry: &[u8]) -> AudioCodec {
	match kind {
		b"mp4a" => {
			let children = match mp4::read_u16(entry, 8) {
				Ok(0) => entry.get(28..),
				Ok(1) => entry.get(44..),
				Ok(2) => entry.get(64..),
				_ => None,
			}
			.unwrap_or(&[]);
			let object_type = mp4::find_box(children, b"esds")
				.or_else(|| {
					mp4::find_box(children, b"wave").and_then(|wave| mp4::find_box(wave, b"esds"))
				})
				.and_then(|esds| mp4::decoder_config(esds).ok())
				.and_then(|config| config.first().copied());
			match object_type {
				Some(0x40 | 0x66 | 0x67 | 0x68) | None => AudioCodec::Aac,
				Some(0x69 | 0x6b) => AudioCodec::Mp3,
				Some(0xa5) => AudioCodec::Ac3,
				Some(0xa6) => AudioCodec::Eac3,
				Some(_) => AudioCodec::Other,
			}
		}
		b"Opus" => AudioCodec::Opus,
		b"fLaC" => AudioCodec::Flac,
		b".mp3" => AudioCodec::Mp3,
		b"ac-3" => AudioCodec::Ac3,
		b"ec-3" => AudioCodec::Eac3,
		b"alac" => AudioCodec::Alac,
		b"sowt" | b"twos" | b"lpcm" | b"in24" | b"in32" | b"fl32" | b"fl64" | b"ipcm" | b"fpcm" => {
			AudioCodec::Pcm
		}
		_ => AudioCodec::Other,
	}
}

fn probe_webm(source: &mut dyn ReadSeek, length: u64) -> Probe {
	let Ok(header) = webm::read_header(source, length) else {
		return Probe::new(Container::Matroska);
	};
	let mut probe = Probe::new(if header.webm {
		Container::WebM
	} else {
		Container::Matroska
	});
	probe.duration = header.duration;
	if let Some(video) = &header.video {
		probe.width = video.width;
		probe.height = video.height;
		probe.alpha = video.alpha;
		probe.dolby_vision = video.dolby_vision;
		probe.transfer = transfer(u32::from(video.colour.transfer));
		if video.colour.bits > 0 {
			probe.bit_depth = video.colour.bits;
		}
		probe.video = match video.codec {
			webm::Codec::H264 => {
				avcc(&video.private, &mut probe);
				VideoCodec::H264
			}
			webm::Codec::Hevc => {
				hvcc(&video.private, &mut probe);
				VideoCodec::Hevc
			}
			webm::Codec::Av1 => {
				av1c(&video.private, &mut probe);
				VideoCodec::Av1
			}
			webm::Codec::Vp9 => {
				// Optional feature records: id, length, value. 1 is the profile, 3 the depth.
				let mut features = video.private.as_slice();
				while let [id, 1, value, rest @ ..] = features {
					match id {
						1 => probe.profile = *value,
						3 => probe.bit_depth = *value,
						4 => probe.subsampled = *value < 2,
						_ => {}
					}
					features = rest;
				}
				VideoCodec::Vp9
			}
			webm::Codec::Vp8 => VideoCodec::Vp8,
			webm::Codec::Mpeg4Part2 => VideoCodec::Mpeg4Part2,
			_ => VideoCodec::Other,
		};
	}
	probe.audio = match header.audio.as_ref().map(|audio| audio.codec) {
		None => AudioCodec::None,
		Some(webm::Codec::Opus) => AudioCodec::Opus,
		Some(webm::Codec::Vorbis) => AudioCodec::Vorbis,
		Some(webm::Codec::Aac) => AudioCodec::Aac,
		Some(webm::Codec::Flac) => AudioCodec::Flac,
		Some(webm::Codec::Mp3) => AudioCodec::Mp3,
		Some(webm::Codec::Alac) => AudioCodec::Alac,
		Some(webm::Codec::Ac3) => AudioCodec::Ac3,
		Some(webm::Codec::Eac3) => AudioCodec::Eac3,
		Some(webm::Codec::PcmInt(_) | webm::Codec::PcmFloat) => AudioCodec::Pcm,
		Some(_) => AudioCodec::Other,
	};
	probe
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::io::Cursor;

	fn fixture(bytes: &[u8]) -> Probe {
		probe(&mut Cursor::new(bytes), bytes.len() as u64).unwrap()
	}

	/// What the macOS route reads beyond the codec: the fixture's mono sound and lead-in
	/// edit are plain; several edits, an empty edit, a late start, a trim, a speed change and
	/// a cut-off list are not.
	#[test]
	fn sound_channels_and_edit_lists_are_read_for_routing() {
		let movie = fixture(include_bytes!(
			"../../../../apps/desktop/tests/fixtures/video.mov"
		));
		assert_eq!((movie.audio, movie.channels), (AudioCodec::Aac, 1));
		assert!(!movie.edited && !movie.wide_gamut);

		let boxed = |kind: &[u8; 4], body: &[u8]| {
			let mut out = (body.len() as u32 + 8).to_be_bytes().to_vec();
			out.extend_from_slice(kind);
			out.extend_from_slice(body);
			out
		};
		// Version 0 `mdhd`: three seconds at a timescale of 1000. The movie's timescale is
		// 600, and `elst` entries are (duration in movie ticks, media time, rate).
		let mut mdhd = vec![0; 24];
		mdhd[12..16].copy_from_slice(&1000_u32.to_be_bytes());
		mdhd[16..20].copy_from_slice(&3000_u32.to_be_bytes());
		let mdia = boxed(b"mdhd", &mdhd);
		let list = |entries: &[(u32, i32, u32)], count: u32| {
			let mut elst = vec![0; 4];
			elst.extend(count.to_be_bytes());
			for (duration, start, rate) in entries {
				elst.extend(duration.to_be_bytes());
				elst.extend(start.to_be_bytes());
				elst.extend(rate.to_be_bytes());
			}
			edited(&boxed(b"edts", &boxed(b"elst", &elst)), &mdia, 600)
		};
		const NORMAL: u32 = 0x0001_0000;
		assert!(!edited(&[], &mdia, 600));
		assert!(!list(&[(1800, 0, NORMAL)], 1));
		assert!(!list(&[(1500, 500, NORMAL)], 1));
		assert!(!list(&[(0, 0, NORMAL)], 1));
		assert!(list(&[(1800, 501, NORMAL)], 1));
		assert!(list(&[(300, -1, NORMAL)], 1));
		assert!(list(&[(300, -1, NORMAL), (1800, 0, NORMAL)], 2));
		// One edit that shows only the first second, and one at double speed.
		assert!(list(&[(600, 0, NORMAL)], 1));
		assert!(list(&[(900, 0, 2 * NORMAL)], 1));
		// A count the box does not hold.
		assert!(list(&[], 1));
		// The same full edit in the 64-bit layout.
		let mut wide = vec![1, 0, 0, 0, 0, 0, 0, 1];
		for value in [1800_u64, 0] {
			wide.extend(value.to_be_bytes());
		}
		wide.extend(NORMAL.to_be_bytes());
		assert!(!edited(&boxed(b"edts", &boxed(b"elst", &wide)), &mdia, 600));
	}

	#[test]
	fn fixtures_are_recognised_by_container_codec_and_size() {
		let summary = |bytes: &[u8]| {
			let probe = fixture(bytes);
			assert_eq!((probe.width, probe.height), (320, 180));
			assert!(probe.subsampled && probe.transfer == Transfer::Sdr);
			assert!((1.9..3.1).contains(&probe.duration), "{}", probe.duration);
			(probe.container, probe.video, probe.audio, probe.bit_depth)
		};
		assert_eq!(
			summary(include_bytes!(
				"../../../../apps/desktop/tests/fixtures/video-vp9-opus.webm"
			)),
			(Container::WebM, VideoCodec::Vp9, AudioCodec::Opus, 8)
		);
		assert_eq!(
			summary(include_bytes!(
				"../../../../apps/desktop/tests/fixtures/video-av1-opus.webm"
			)),
			(Container::WebM, VideoCodec::Av1, AudioCodec::Opus, 8)
		);
		assert_eq!(
			summary(include_bytes!(
				"../../../../apps/desktop/tests/fixtures/video-av1-aac.mp4"
			)),
			(Container::Mp4, VideoCodec::Av1, AudioCodec::Aac, 8)
		);
		let mov = fixture(include_bytes!(
			"../../../../apps/desktop/tests/fixtures/video.mov"
		));
		assert_eq!(
			(mov.container, mov.video, mov.audio, mov.profile),
			(Container::QuickTime, VideoCodec::H264, AudioCodec::Aac, 100)
		);
	}

	#[test]
	fn configuration_records_report_depth_hdr_and_dolby_vision() {
		let mut probe = Probe::new(Container::Mp4);
		// High with empty SPS/PPS lists, then an extension naming 4:2:2 and 10-bit luma:
		// neither is what the profile alone implies.
		avcc(
			&[1, 100, 0, 40, 0xff, 0xe0, 0, 0xfe, 0xfa, 0xf8],
			&mut probe,
		);
		assert_eq!(
			(probe.profile, probe.bit_depth, probe.subsampled),
			(100, 10, false)
		);
		// High 10 without the extension falls back to the profile's depth.
		let mut probe = Probe::new(Container::Mp4);
		avcc(&[1, 110, 0, 40, 0xff, 0xe0, 0], &mut probe);
		assert_eq!(
			(probe.profile, probe.bit_depth, probe.subsampled),
			(110, 10, true)
		);
		// Main 4:4:4 12-bit AV1.
		av1c(&[0x81, 0x2d, 0x60, 0], &mut probe);
		assert_eq!(
			(probe.profile, probe.bit_depth, probe.subsampled),
			(1, 12, false)
		);
		// A Dolby Vision profile 5 HEVC entry with a PQ `colr`: 78 bytes of sample entry,
		// then its child boxes.
		let child = |name: &[u8; 4], body: &[u8]| {
			[&(body.len() as u32 + 8).to_be_bytes()[..], name, body].concat()
		};
		let mut hvcc = [0_u8; 23];
		(hvcc[0], hvcc[1], hvcc[16], hvcc[17]) = (1, 2, 0xfd, 0xfa);
		let mut entry = vec![0_u8; 78];
		entry[24..28].copy_from_slice(&[0x0f, 0, 0x08, 0x70]);
		entry.extend(child(b"hvcC", &hvcc));
		entry.extend(child(b"colr", b"nclx\x00\x09\x00\x10\x00\x09\x00"));
		entry.extend(child(b"dvcC", &[1, 0, 5 << 1, 0]));
		let mut probe = Probe::new(Container::Mp4);
		visual_entry(b"dvh1", &entry, &mut probe);
		assert_eq!(
			(probe.video, probe.profile, probe.bit_depth, probe.transfer),
			(VideoCodec::Hevc, 2, 10, Transfer::Pq)
		);
		assert_eq!(
			(probe.width, probe.height, probe.dolby_vision),
			(3840, 2160, Some(5))
		);
	}

	#[test]
	fn other_containers_and_damaged_headers_never_fail_the_probe() {
		assert_eq!(fixture(b"OggS\0\x02\0\0\0\0\0\0").container, Container::Ogg);
		assert_eq!(fixture(b"RIFF\x10\0\0\0AVI LIST").container, Container::Avi);
		assert_eq!(fixture(&[]).container, Container::Unknown);
		// An EBML magic or `ftyp` with nothing usable behind it keeps the container only.
		let broken = fixture(&[0x1a, 0x45, 0xdf, 0xa3, 0xff, 0xff]);
		assert_eq!(
			(broken.container, broken.video),
			(Container::Matroska, VideoCodec::Other)
		);
		let broken = fixture(b"\0\0\0\x10ftypisom\0\0\0\0\xff\xff\xff\xffmoov");
		assert_eq!(
			(broken.container, broken.video),
			(Container::Mp4, VideoCodec::Other)
		);
	}
}
