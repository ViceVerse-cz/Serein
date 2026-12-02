use super::*;
use crate::video::Decoder as Lanes;
#[cfg(target_os = "macos")]
use crate::video::Lane;
use std::io::Cursor;

#[cfg(target_os = "macos")]
const VP9_WEBM: &[u8] =
	include_bytes!("../../../../../apps/desktop/tests/fixtures/video-vp9-opus.webm");
const AV1_WEBM: &[u8] =
	include_bytes!("../../../../../apps/desktop/tests/fixtures/video-av1-opus.webm");
const AV1_MP4: &[u8] =
	include_bytes!("../../../../../apps/desktop/tests/fixtures/video-av1-aac.mp4");
const H264_MOV: &[u8] = include_bytes!("../../../../../apps/desktop/tests/fixtures/video.mov");

fn open(bytes: &'static [u8], hardware: bool) -> Decoder {
	Decoder::open_with(Box::new(Cursor::new(bytes)), hardware).unwrap()
}

/// Every picture of a 320x180 clip as (time, packed picture), checked for order and shape.
fn pictures(decoder: &mut Decoder) -> Vec<(f64, Picture)> {
	let mut out: Vec<(f64, Picture)> = Vec::new();
	while let Some(sample) = decoder.read_video().unwrap() {
		let (pts, picture) = match sample {
			Sample::Video { pts, picture } => (pts, picture),
			#[cfg(target_os = "macos")]
			Sample::Surface { pts, surface } => (pts, surface.to_picture().unwrap()),
			Sample::Audio { .. } => panic!("audio from the video track"),
		};
		assert!(picture.is_valid());
		assert_eq!((picture.width, picture.height), (320, 180));
		assert!(out.last().is_none_or(|(last, _)| pts > *last), "{pts}");
		out.push((pts, picture));
	}
	out
}

/// All decoded audio, with the time of its first frame.
fn audio(decoder: &mut Decoder) -> (f64, Vec<[f32; 2]>) {
	let (mut first, mut all) = (None, Vec::new());
	while let Some(Sample::Audio { pts, frames }) = decoder.read_audio().unwrap() {
		let expected = *first.get_or_insert(pts) + all.len() as f64 / 48_000.0;
		assert!((pts - expected).abs() < 0.002, "{pts} after {expected}");
		all.extend(frames);
	}
	(first.unwrap(), all)
}

/// Mean absolute luma difference between two pictures of the same size.
#[cfg(target_os = "macos")]
fn luma_difference(a: &Picture, b: &Picture) -> f64 {
	let pixels = (a.width * a.height) as usize;
	assert_eq!((a.width, a.height), (b.width, b.height));
	let sum: u64 = a.data[..pixels]
		.iter()
		.zip(&b.data[..pixels])
		.map(|(a, b)| u64::from(a.abs_diff(*b)))
		.sum();
	sum as f64 / pixels as f64
}

/// The fixtures carry a 440 Hz tone: a decoder running at the wrong rate, or dropping the
/// wrong number of start-up samples, shows up in the length and in the pitch.
fn assert_tone(first: f64, frames: &[[f32; 2]]) {
	assert!(first.abs() < 0.001, "{first}");
	assert!(
		(94_000..=98_000).contains(&frames.len()),
		"{}",
		frames.len()
	);
	let second = &frames[24_000..72_000];
	let crossings = second
		.windows(2)
		.filter(|pair| pair[0][0] < 0.0 && pair[1][0] >= 0.0)
		.count();
	assert!((438..=442).contains(&crossings), "{crossings}");
	assert!(second.iter().any(|frame| frame[0].abs() > 0.05));
}

#[test]
fn av1_decodes_and_seeks_in_software_from_webm_and_mp4() {
	for bytes in [AV1_WEBM, AV1_MP4] {
		let mut decoder = open(bytes, false);
		let info = decoder.info();
		assert_eq!(
			(info.width, info.height, info.sample_rate),
			(320, 180, 48_000)
		);
		assert!((1.9..2.1).contains(&info.duration));
		let frames = pictures(&mut decoder);
		assert_eq!(frames.len(), 48);
		assert_eq!(frames[0].1.layout, Layout::I420);
		// A test pattern, not a flat or zeroed picture.
		let (_, _, rgba) = frames[0].1.to_rgba().unwrap();
		assert!(
			rgba.as_chunks::<4>()
				.0
				.iter()
				.any(|pixel| pixel[0] != pixel[1])
		);
		let (first, pcm) = audio(&mut decoder);
		assert_tone(first, &pcm);
		// Decoding restarts at the keyframe before the target and runs to the end again.
		decoder.seek(1.5).unwrap();
		let after = pictures(&mut decoder);
		assert!((0.9..=1.01).contains(&after[0].0), "{}", after[0].0);
		assert_eq!(after.len(), 24);
		assert!(after.last().unwrap().1 == frames.last().unwrap().1);
		let Some(Sample::Audio { pts, .. }) = decoder.read_audio().unwrap() else {
			panic!("no audio after seek");
		};
		assert!(pts <= 1.5, "{pts}");
		assert!(decoder.seek(f64::NAN).is_err() && decoder.seek(3.0).is_err());
	}
}

#[test]
fn h264_decodes_in_display_order_in_software() {
	let mut software = open(H264_MOV, false);
	let frames = pictures(&mut software);
	// libx264 defaults use B-frames: 72 pictures have to come out reordered, each with the
	// presentation time of the frame it shows.
	assert_eq!(frames.len(), 72);
	let (_, pcm) = audio(&mut software);
	assert!(pcm.len() >= 140_000, "{}", pcm.len());
	software.seek(1.0).unwrap();
	assert!(pictures(&mut software).len() >= 48);
	#[cfg(target_os = "macos")]
	{
		// VideoToolbox reports real timestamps; the same pictures must sit at the same times.
		let toolbox = pictures(&mut open(H264_MOV, true));
		assert_eq!(toolbox.len(), frames.len());
		for ((pts, picture), (toolbox_pts, toolbox_picture)) in frames.iter().zip(&toolbox) {
			assert!((pts - toolbox_pts).abs() < 1e-5, "{pts} and {toolbox_pts}");
			let difference = luma_difference(picture, toolbox_picture);
			assert!(difference < 2.0, "{difference} at {pts}");
		}
	}
}

/// Whether VideoToolbox has its VP9 decoder here; virtual machines may not. Without it
/// the track is refused, since nothing bundled decodes VP9.
#[cfg(target_os = "macos")]
fn vp9_available() -> bool {
	match Decoder::open_with(Box::new(Cursor::new(VP9_WEBM)), true) {
		Ok(_) => true,
		Err(error) => {
			assert_eq!(error, UNSUPPORTED);
			false
		}
	}
}

#[cfg(target_os = "macos")]
#[test]
fn vp9_webm_decodes_and_seeks_through_videotoolbox() {
	if !vp9_available() {
		return;
	}
	let mut decoder = open(VP9_WEBM, true);
	decoder.surfaces(true);
	let info = decoder.info();
	assert_eq!(
		(info.width, info.height, info.sample_rate),
		(320, 180, 48_000)
	);
	// Hidden reference frames inside VP9 superframes produce no picture of their own.
	let frames = pictures(&mut decoder);
	assert_eq!(frames.len(), 48);
	assert!((frames[1].0 - 1.0 / 24.0).abs() < 0.002);
	let (_, _, rgba) = frames[0].1.to_rgba().unwrap();
	assert!(
		rgba.as_chunks::<4>()
			.0
			.iter()
			.any(|pixel| pixel[0] != pixel[1])
	);
	let (first, pcm) = audio(&mut decoder);
	assert_tone(first, &pcm);
	decoder.seek(1.5).unwrap();
	let after = pictures(&mut decoder);
	assert!((0.9..=1.01).contains(&after[0].0), "{}", after[0].0);
	assert!(after.last().unwrap().1 == frames.last().unwrap().1);
}

/// Where VideoToolbox decodes AV1 in hardware, it and rav1d must agree picture by picture.
#[cfg(target_os = "macos")]
#[test]
fn hardware_and_software_av1_show_the_same_pictures() {
	if !crate::video::apple::hardware_av1() {
		return;
	}
	for bytes in [AV1_WEBM, AV1_MP4] {
		let software = pictures(&mut open(bytes, false));
		let hardware = pictures(&mut open(bytes, true));
		assert_eq!(software.len(), hardware.len());
		for ((pts, picture), (hardware_pts, hardware_picture)) in software.iter().zip(&hardware) {
			assert!((pts - hardware_pts).abs() < 1e-5);
			let difference = luma_difference(picture, hardware_picture);
			assert!(difference < 1.0, "{difference} at {pts}");
		}
	}
}

/// A VideoToolbox session that opens but refuses the first packet hands the track to the
/// bundled decoder, which starts it over; a refusal after pictures were shown is an error.
#[cfg(target_os = "macos")]
#[test]
fn software_takes_over_when_videotoolbox_refuses_the_first_packet() {
	// A Mac without hardware AV1, or a virtual machine without VideoToolbox's VP9 decoder
	// (CI runners), opens these on the bundled decoders or not at all; only tracks that
	// VideoToolbox really took can be handed over.
	let toolbox = |bytes: &'static [u8]| {
		Decoder::open_with(Box::new(Cursor::new(bytes)), true)
			.ok()
			.filter(|decoder| matches!(decoder.video, Video::Toolbox(_)))
	};
	for bytes in [AV1_WEBM, AV1_MP4, H264_MOV] {
		let Some(mut decoder) = toolbox(bytes) else {
			continue;
		};
		let expected = pictures(&mut open(bytes, false));
		decoder.fail_toolbox = Some(0);
		let taken_over = pictures(&mut decoder);
		assert_eq!(taken_over.len(), expected.len());
		assert!(taken_over[0].1 == expected[0].1 && taken_over[0].0 == expected[0].0);
		let mut decoder = toolbox(bytes).unwrap();
		assert!(decoder.read_video().unwrap().is_some());
		decoder.fail_toolbox = Some(0);
		assert_eq!(decoder.read_video().err(), Some(UNSUPPORTED));
		// A refusal right after a seek restarts at the keyframe for the target, not at the
		// start of the clip. The H.264 fixture has a single keyframe and cannot show it.
		if bytes != H264_MOV {
			let mut decoder = toolbox(bytes).unwrap();
			decoder.seek(1.5).unwrap();
			decoder.fail_toolbox = Some(0);
			let after = pictures(&mut decoder);
			assert!((0.9..=1.01).contains(&after[0].0), "{}", after[0].0);
			assert_eq!(after.len(), 24);
		}
	}
	// Regression: a packet VideoToolbox accepted without releasing a picture (the first of
	// a B-frame stream) used up the fallback, so a refusal of the next one ended playback.
	if let Some(mut decoder) = toolbox(H264_MOV) {
		let expected = pictures(&mut open(H264_MOV, false));
		decoder.fail_toolbox = Some(1);
		let taken_over = pictures(&mut decoder);
		assert_eq!(taken_over.len(), expected.len());
		assert!(taken_over[0].1 == expected[0].1);
	}
	// Nothing bundled decodes VP9: a refusal of the first packet is reported as it is.
	if let Some(mut decoder) = toolbox(VP9_WEBM) {
		decoder.fail_toolbox = Some(0);
		assert_eq!(decoder.read_video().err(), Some(UNSUPPORTED));
	}
}

/// The decoder's own frames are bounded by bytes, not only by area: deep or unsubsampled
/// streams are refused at sizes where 8-bit 4:2:0 is still decoded and halved.
#[test]
fn av1_frame_memory_is_bounded_by_depth_and_subsampling() {
	use rav1d::include::dav1d::headers::{DAV1D_PIXEL_LAYOUT_I420, DAV1D_PIXEL_LAYOUT_I444};
	let limit = 3 * MAX_LIVE_PIXELS;
	let bytes = av1::frame_bytes;
	assert!(bytes(3840, 2160, DAV1D_PIXEL_LAYOUT_I420, true) <= limit);
	assert!(bytes(3840, 2160, DAV1D_PIXEL_LAYOUT_I444, false) <= limit);
	assert!(bytes(5120, 2880, DAV1D_PIXEL_LAYOUT_I420, false) <= limit);
	assert!(bytes(3840, 2160, DAV1D_PIXEL_LAYOUT_I444, true) > limit);
	assert!(bytes(5120, 2880, DAV1D_PIXEL_LAYOUT_I420, true) > limit);
}

#[test]
fn open_routes_each_fixture_to_a_lane_that_plays_it() {
	let lane = |bytes: &'static [u8]| {
		let mut decoder = Lanes::open(Box::new(Cursor::new(bytes))).unwrap();
		let started = std::time::Instant::now();
		// The Linux system lane decodes on its own threads and reports `Pending` meanwhile.
		loop {
			match decoder.poll_video().unwrap() {
				std::task::Poll::Ready(sample) => {
					assert!(sample.is_some());
					break;
				}
				std::task::Poll::Pending => {
					assert!(started.elapsed().as_secs() < 20, "no picture");
					let _ = decoder.poll_audio();
					std::thread::sleep(std::time::Duration::from_millis(1));
				}
			}
		}
		decoder.lane()
	};
	// macOS: the system lane is a player, so every pull decoder is the owned lane, for the
	// attachments routed to the system player too.
	#[cfg(target_os = "macos")]
	{
		if vp9_available() {
			assert_eq!(lane(VP9_WEBM), Lane::Owned);
		}
		assert_eq!(lane(AV1_WEBM), Lane::Owned);
		assert_eq!(lane(AV1_MP4), Lane::Owned);
		assert_eq!(lane(H264_MOV), Lane::Owned);
		let route = |bytes: &'static [u8]| crate::video::plan(&mut Cursor::new(bytes)).unwrap().1;
		// Plain H.264 with mono AAC is owned first; AV1 in MP4 is the system player's
		// where the Mac decodes it in hardware.
		assert_eq!(route(H264_MOV), crate::video::Route::Owned);
		if crate::video::apple::hardware_av1() {
			assert_eq!(route(AV1_MP4), crate::video::Route::System);
		}
		assert_eq!(route(VP9_WEBM), crate::video::Route::Owned);
	}
	// Elsewhere the lane depends on the installed decoders; AV1 and H.264 play either way.
	#[cfg(not(target_os = "macos"))]
	{
		lane(AV1_WEBM);
		lane(AV1_MP4);
		lane(H264_MOV);
	}
	assert_eq!(
		Lanes::open(Box::new(Cursor::new(b"OggS\0\x02\0\0\0\0\0\0".as_slice()))).err(),
		Some(crate::video::route::CONTAINER)
	);
}

#[test]
fn deep_and_oversized_planes_are_reduced_to_bounded_eight_bit_pictures() {
	// 10-bit samples round to 8 bits: 1023 -> 255, 514 -> 129 (128.5 rounds up), 2 -> 1.
	let deep: Vec<u8> = [1023_u16, 514, 2, 0]
		.iter()
		.flat_map(|sample| sample.to_ne_bytes())
		.collect();
	let plane = |data, stride, width, height| Source {
		data,
		stride,
		width,
		height,
	};
	let mut out = Vec::new();
	append(&mut out, &plane(&deep, 4, 2, 2), 2, (1, 1), (2, 2)).unwrap();
	assert_eq!(out, [255, 129, 1, 0]);
	// A 4x2 plane with row padding averaged 2:1 on both axes; the odd edge is clamped.
	let wide = [10, 20, 30, 50, 99, 30, 40, 50, 70, 99];
	out.clear();
	append(&mut out, &plane(&wide, 5, 4, 2), 0, (2, 2), (2, 1)).unwrap();
	assert_eq!(out, [25, 50]);
	out.clear();
	append(&mut out, &plane(&wide, 5, 3, 2), 0, (2, 2), (2, 1)).unwrap();
	assert_eq!(out, [25, 40]);
	// A plane shorter than its stride and rows claim is refused, not read past.
	assert!(append(&mut out, &plane(&wide[..8], 5, 4, 2), 0, (1, 1), (4, 2)).is_none());
	// Sources up to twice the playback surface are halved; larger ones are refused.
	assert_eq!(reduction(3840, 2160), Ok(1));
	assert_eq!(reduction(5120, 2880), Ok(2));
	assert_eq!(reduction(64_000, 16), Err(TOO_LARGE));
	let luma = vec![16; 5120 * 2880];
	let chroma = vec![128; 2560 * 1440];
	let picture = pack(
		Planes {
			luma: plane(&luma, 5120, 5120, 2880),
			chroma: Some((
				plane(&chroma, 2560, 2560, 1440),
				plane(&chroma, 2560, 2560, 1440),
				(2, 2),
			)),
			depth: 8,
		},
		Color::WEBRTC,
	)
	.unwrap();
	assert_eq!((picture.width, picture.height), (2560, 1440));
	assert!(picture.is_valid() && picture.data[0] == 16);
}

/// AAC may use a media clock different from the PCM sample rate: halving the track's clock
/// and every sample delta leaves presentation times, and so the decoded audio, unchanged.
#[test]
fn aac_media_clock_may_differ_from_the_sample_rate() {
	let mut bytes = H264_MOV.to_vec();
	let mdhd = bytes.windows(4).rposition(|tag| tag == b"mdhd").unwrap();
	let clock = mdhd + 16;
	assert_eq!(&bytes[clock..clock + 4], &48_000_u32.to_be_bytes());
	bytes[clock..clock + 4].copy_from_slice(&24_000_u32.to_be_bytes());
	let stts = bytes.windows(4).rposition(|tag| tag == b"stts").unwrap();
	let count = u32::from_be_bytes(bytes[stts + 8..stts + 12].try_into().unwrap());
	for index in 0..count as usize {
		let at = stts + 16 + index * 8;
		let delta = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
		bytes[at..at + 4].copy_from_slice(&(delta / 2).to_be_bytes());
	}
	let mut decoder = Decoder::open_with(Box::new(Cursor::new(bytes)), false).unwrap();
	assert_eq!(decoder.info().sample_rate, 48_000);
	let (first, pcm) = audio(&mut decoder);
	assert!(first.abs() < 0.001 && pcm.len() >= 140_000, "{}", pcm.len());
}

/// Regression: with negative composition offsets a picture can present before the decode
/// time of a later packet, and the reorder buffers released pictures too early. Shifting
/// every offset of the B-frame fixture down by the largest one keeps its order and makes
/// most offsets negative.
#[cfg(target_os = "macos")]
#[test]
fn negative_composition_offsets_keep_display_order() {
	let mut bytes = H264_MOV.to_vec();
	let ctts = bytes.windows(4).position(|tag| tag == b"ctts").unwrap();
	let count = u32::from_be_bytes(bytes[ctts + 8..ctts + 12].try_into().unwrap()) as usize;
	let offset = |bytes: &[u8], index: usize| {
		let at = ctts + 16 + index * 8;
		i32::from_be_bytes(bytes[at..at + 4].try_into().unwrap())
	};
	let largest = (0..count).map(|index| offset(&bytes, index)).max().unwrap();
	assert!(largest > 0 && (0..count).any(|index| offset(&bytes, index) < largest));
	bytes[ctts + 4] = 1;
	for index in 0..count {
		let at = ctts + 16 + index * 8;
		let shifted = offset(&bytes, index) - largest;
		bytes[at..at + 4].copy_from_slice(&shifted.to_be_bytes());
	}
	// The owned lane's VideoToolbox path; `pictures` checks the order.
	let mut owned = Decoder::open_with(Box::new(Cursor::new(bytes.clone())), true).unwrap();
	assert_eq!(pictures(&mut owned).len(), 72);
}

/// An OBU size may be padded to eight LEB128 bytes however small the value is.
#[test]
fn av1_obu_sizes_may_use_up_to_eight_bytes() {
	// A temporal delimiter with an empty payload: size 0 in one, six and eight bytes.
	assert_eq!(av1::check_sequences(&[0x12, 0x00]), Ok(()));
	assert_eq!(
		av1::check_sequences(&[0x12, 0x80, 0x80, 0x80, 0x80, 0x80, 0x00]),
		Ok(())
	);
	let eight = [0x12, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x00];
	assert_eq!(av1::check_sequences(&eight), Ok(()));
	let nine = [0x12, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x00];
	assert_eq!(av1::check_sequences(&nine), Err(INVALID));
	// A size past the end of the unit is refused, as is one beyond 32 bits.
	assert_eq!(av1::check_sequences(&[0x12, 0x05, 0x00]), Err(INVALID));
	let wide = [0x12, 0x80, 0x80, 0x80, 0x80, 0x10];
	assert_eq!(av1::check_sequences(&wide), Err(INVALID));
}

/// A decoder asked for surfaces hands over the same pictures at the same times as one
/// that packs them: the zero-copy path may not change what is shown.
#[cfg(target_os = "macos")]
#[test]
fn surfaces_carry_the_packed_pictures() {
	let (mut packed, mut surfaces) = (open(H264_MOV, true), open(H264_MOV, true));
	surfaces.surfaces(true);
	for _ in 0..6 {
		let Some(Sample::Video { pts, picture }) = packed.read_video().unwrap() else {
			panic!("no packed picture");
		};
		let Some(Sample::Surface {
			pts: surface_pts,
			surface,
		}) = surfaces.read_video().unwrap()
		else {
			panic!("no surface");
		};
		assert_eq!(surface_pts, pts);
		assert_eq!(surface.display_size(), picture.display_size());
		assert!(surface.to_picture().unwrap() == picture);
	}
}

/// A rotated track keeps its planes in coded orientation and reports the upright size; a
/// file without sound and one whose sound ends early both play their pictures.
#[cfg(target_os = "macos")]
#[test]
fn rotated_silent_and_short_audio_movies_decode() {
	// Rotate only the fixture's video-track matrix, keeping the same compressed samples.
	let mut portrait = H264_MOV.to_vec();
	let track = portrait
		.windows(4)
		.enumerate()
		.find_map(|(offset, tag)| {
			(tag == b"tkhd"
				&& offset >= 4
				&& offset + 88 <= portrait.len()
				&& portrait[offset + 80..offset + 84] == (320_u32 << 16).to_be_bytes())
			.then(|| offset - 4)
		})
		.unwrap();
	let matrix = [0_i32, 65536, 0, -65536, 0, 0, 0, 0, 1 << 30];
	for (word, value) in portrait[track + 48..track + 84]
		.as_chunks_mut::<4>()
		.0
		.iter_mut()
		.zip(matrix)
	{
		word.copy_from_slice(&value.to_be_bytes());
	}
	let mut decoder = Decoder::open_with(Box::new(Cursor::new(portrait)), true).unwrap();
	assert_eq!((decoder.info().width, decoder.info().height), (180, 320));
	let Some(Sample::Video { picture, .. }) = decoder.read_video().unwrap() else {
		panic!("missing portrait picture");
	};
	assert_eq!(
		(picture.width, picture.height, picture.rotation),
		(320, 180, 90)
	);
	assert_eq!(picture.display_size(), (180, 320));

	let silent = include_bytes!("../../../../../apps/desktop/tests/fixtures/video-silent.mov");
	let mut decoder = open(silent, true);
	assert_eq!(decoder.info().sample_rate, 0);
	assert!(decoder.read_audio().unwrap().is_none());
	assert!(decoder.read_video().unwrap().is_some());
	let short = include_bytes!("../../../../../apps/desktop/tests/fixtures/video-short-audio.mov");
	let mut decoder = open(short, true);
	let mut frames = 0;
	while let Some(Sample::Audio { frames: pcm, .. }) = decoder.read_audio().unwrap() {
		frames += pcm.len();
	}
	assert!((20_000..30_000).contains(&frames), "{frames}");
	assert!(decoder.read_video().unwrap().is_some());
}

/// AV1 coded as RGB (identity matrix) is refused before decoding: this lane outputs YCbCr
/// only and would show the planes with the wrong colours.
#[test]
fn av1_identity_matrix_streams_are_refused() {
	// A reduced still-picture sequence header, profile 1 (4:4:4), 64x64, with a colour
	// description of BT.709 primaries, the given transfer and matrix codes.
	let sequence = |transfer: u8, matrix: u8| {
		let mut bits = String::new();
		// Profile, still picture, reduced header, level.
		bits += "001";
		bits += "1";
		bits += "1";
		bits += "00000";
		// Size field widths (8 bits each), then width and height minus one.
		bits += "0111";
		bits += "0111";
		bits += "00111111";
		bits += "00111111";
		// 128x128 superblocks, filter intra, intra edge, superres, CDEF, restoration.
		bits += "000000";
		// High bit depth off, colour description present.
		bits += "01";
		bits += "00000001";
		bits += &format!("{transfer:08b}{matrix:08b}");
		// sRGB with identity implies full range and 4:4:4; anything else states its range.
		if !(transfer == 13 && matrix == 0) {
			bits += "0";
		}
		// Separate chroma quantizers, film grain, then the trailing one bit.
		bits += "001";
		while !bits.len().is_multiple_of(8) {
			bits += "0";
		}
		let payload: Vec<u8> = bits
			.as_bytes()
			.chunks(8)
			.map(|byte| u8::from_str_radix(std::str::from_utf8(byte).unwrap(), 2).unwrap())
			.collect();
		// OBU header: sequence header with a size field.
		[&[0x0a, payload.len() as u8][..], &payload].concat()
	};
	assert_eq!(av1::check_sequences(&sequence(13, 0)), Err(UNSUPPORTED));
	// The same header with a YCbCr matrix parses and passes, so the refusal above is the
	// matrix and not a header the parser turned down.
	assert_eq!(av1::check_sequences(&sequence(1, 1)), Ok(()));
	let mut decoder = av1::Decoder::new(&[]).unwrap();
	let mut out = Vec::new();
	assert_eq!(
		decoder.decode(0.0, &sequence(13, 0), &mut out),
		Err(UNSUPPORTED)
	);
}
