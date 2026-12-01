//! Software H.264 through the bundled OpenH264, for systems without a decoder of their own.
//! It decodes the 8-bit 4:2:0 progressive profiles; anything else fails as unsupported.
use super::{Planes, Source};
use crate::video::{Color, INVALID, MAX_BYTES, Matrix, Picture, UNSUPPORTED, mp4::Bits};
use openh264::{
	decoder::{DecodedYUV, DecoderConfig, Flush},
	formats::YUVSource,
};

/// Presentation times that may wait for their picture: H.264's deepest reorder buffer plus
/// the frame being decoded. A time beyond that belongs to an access unit that produced no
/// picture (damaged, or not a picture at all) and is dropped.
const MAX_PENDING: usize = 17;
const START_CODE: [u8; 4] = [0, 0, 0, 1];

pub(in crate::video) struct Decoder {
	inner: openh264::decoder::Decoder,
	nal_length: usize,
	/// SPS and PPS in Annex B form, sent with every keyframe.
	headers: Vec<u8>,
	/// Presentation times of the frames sent, ascending. The decoder returns pictures in
	/// display order but not their timestamps, so each picture takes the earliest one.
	pending: Vec<f64>,
	scratch: Vec<u8>,
	/// Matrix code and range from the newest sequence parameter set that describes them.
	/// OpenH264 does not report either with its pictures.
	color: Option<(u8, bool)>,
}

fn open() -> Result<openh264::decoder::Decoder, &'static str> {
	// Flushing after every frame would release B-frames before their turn.
	let config = DecoderConfig::new().flush_after_decode(Flush::NoFlush);
	openh264::decoder::Decoder::with_api_config(openh264::OpenH264API::from_source(), config)
		.map_err(|_| UNSUPPORTED)
}

impl Decoder {
	pub(in crate::video) fn new(
		nal_length: u8,
		parameter_sets: &[Vec<u8>],
	) -> Result<Self, &'static str> {
		let mut headers = Vec::new();
		let mut color = None;
		for set in parameter_sets {
			headers.extend_from_slice(&START_CODE);
			headers.extend_from_slice(set);
			color = sps_color(set).or(color);
		}
		Ok(Self {
			inner: open()?,
			nal_length: usize::from(nal_length),
			headers,
			pending: Vec::new(),
			scratch: Vec::new(),
			color,
		})
	}

	/// The decoder has no flush that keeps it usable, so a seek starts a fresh one.
	pub(in crate::video) fn reset(&mut self) -> Result<(), &'static str> {
		self.inner = open()?;
		self.pending.clear();
		Ok(())
	}

	/// Decodes one length-prefixed access unit.
	pub(in crate::video) fn decode(
		&mut self,
		pts: f64,
		key: bool,
		unit: &[u8],
		out: &mut Vec<(f64, Picture)>,
	) -> Result<(), &'static str> {
		self.scratch.clear();
		if key {
			self.scratch.extend_from_slice(&self.headers);
		}
		let limit = MAX_BYTES + self.headers.len();
		// Only an access unit with a coded slice can become a picture.
		let mut slices = false;
		let mut rest = unit;
		while !rest.is_empty() {
			let (length, body) = rest.split_at_checked(self.nal_length).ok_or(INVALID)?;
			let length = length
				.iter()
				.fold(0_usize, |length, byte| (length << 8) | usize::from(*byte));
			let (nal, next) = body.split_at_checked(length).ok_or(INVALID)?;
			// Start codes are longer than short length prefixes: bound the growth as it
			// happens, not after a sample of empty units has been expanded.
			if self.scratch.len() + START_CODE.len() + nal.len() > limit {
				return Err(INVALID);
			}
			match nal.first().map(|header| header & 0x1f) {
				Some(1..=5) => slices = true,
				// A parameter set sent in the stream replaces the container's.
				// One without a signal description means the defaults again.
				Some(7) => self.color = sps_color(nal),
				_ => {}
			}
			self.scratch.extend_from_slice(&START_CODE);
			self.scratch.extend_from_slice(nal);
			rest = next;
		}
		if slices {
			let at = self.pending.partition_point(|queued| *queued <= pts);
			self.pending.insert(at, pts);
		}
		let decoded = self.inner.decode(&self.scratch).map_err(|_| INVALID)?;
		if let Some(decoded) = decoded
			&& !self.pending.is_empty()
		{
			out.push((self.pending.remove(0), picture(&decoded, self.color)?));
		}
		if self.pending.len() > MAX_PENDING {
			self.pending.remove(0);
		}
		Ok(())
	}

	/// Releases the pictures still held for reordering at the end of the stream.
	pub(in crate::video) fn finish(
		&mut self,
		out: &mut Vec<(f64, Picture)>,
	) -> Result<(), &'static str> {
		for decoded in self.inner.flush_remaining().map_err(|_| INVALID)? {
			if self.pending.is_empty() {
				break;
			}
			out.push((self.pending.remove(0), picture(&decoded, self.color)?));
		}
		Ok(())
	}
}

/// The matrix code and full-range flag of a sequence parameter set, when its VUI carries
/// a video signal description. A set without one, or one this cannot follow, is `None`.
fn sps_color(nal: &[u8]) -> Option<(u8, bool)> {
	// Drop the NAL header and the emulation-prevention bytes (the 3 of 00 00 03).
	let mut payload = Vec::with_capacity(nal.len());
	for (index, byte) in nal.iter().enumerate().skip(1) {
		if *byte != 3 || index < 3 || nal[index - 2..index] != [0, 0] {
			payload.push(*byte);
		}
	}
	let mut bits = Bits::new(&payload);
	// Exp-Golomb: unsigned, and signed mapped from it.
	fn ue(bits: &mut Bits<'_>) -> Option<u32> {
		let mut zeros = 0;
		while bits.read(1)? == 0 {
			zeros += 1;
			if zeros > 31 {
				return None;
			}
		}
		Some((1_u32 << zeros) - 1 + bits.read(zeros)?)
	}
	fn se(bits: &mut Bits<'_>) -> Option<i32> {
		let value = ue(bits)?;
		Some(if value % 2 == 1 {
			value.div_ceil(2) as i32
		} else {
			-((value / 2) as i32)
		})
	}
	let profile = bits.read(8)?;
	bits.read(16)?;
	ue(&mut bits)?;
	if matches!(
		profile,
		100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
	) {
		let chroma = ue(&mut bits)?;
		if chroma == 3 {
			bits.read(1)?;
		}
		ue(&mut bits)?;
		ue(&mut bits)?;
		bits.read(1)?;
		if bits.read(1)? == 1 {
			for list in 0..if chroma == 3 { 12 } else { 8 } {
				if bits.read(1)? == 0 {
					continue;
				}
				let (mut last, mut next) = (8_i32, 8_i32);
				for _ in 0..if list < 6 { 16 } else { 64 } {
					if next != 0 {
						next = (last + se(&mut bits)?).rem_euclid(256);
					}
					if next != 0 {
						last = next;
					}
				}
			}
		}
	}
	ue(&mut bits)?;
	match ue(&mut bits)? {
		0 => {
			ue(&mut bits)?;
		}
		1 => {
			bits.read(1)?;
			se(&mut bits)?;
			se(&mut bits)?;
			for _ in 0..ue(&mut bits)?.min(255) {
				se(&mut bits)?;
			}
		}
		_ => {}
	}
	ue(&mut bits)?;
	bits.read(1)?;
	ue(&mut bits)?;
	ue(&mut bits)?;
	if bits.read(1)? == 0 {
		bits.read(1)?;
	}
	bits.read(1)?;
	if bits.read(1)? == 1 {
		for _ in 0..4 {
			ue(&mut bits)?;
		}
	}
	// VUI: aspect ratio, overscan, then the video signal description.
	if bits.read(1)? == 0 {
		return None;
	}
	if bits.read(1)? == 1 && bits.read(8)? == 255 {
		bits.read(32)?;
	}
	if bits.read(1)? == 1 {
		bits.read(1)?;
	}
	if bits.read(1)? == 0 {
		return None;
	}
	bits.read(3)?;
	let full_range = bits.read(1)? == 1;
	let matrix = if bits.read(1)? == 1 {
		bits.read(16)?;
		bits.read(8)? as u8
	} else {
		2
	};
	Some((matrix, full_range))
}

fn picture(decoded: &DecodedYUV<'_>, color: Option<(u8, bool)>) -> Result<Picture, &'static str> {
	let (width, height) = decoded.dimensions();
	let (luma, cb, cr) = decoded.strides();
	if width == 0 || height == 0 {
		return Err(INVALID);
	}
	let full_range = color.is_some_and(|(_, full_range)| full_range);
	let untagged = Color::untagged(u32::try_from(height).map_err(|_| INVALID)?, full_range);
	// ISO/IEC 23091-2 matrix codes; limited range and the size-based guess are the fallback.
	let color = Color {
		matrix: match color.map(|(matrix, _)| matrix) {
			Some(1) => Matrix::Bt709,
			Some(5 | 6) => Matrix::Bt601,
			Some(7) => Matrix::Smpte240m,
			Some(9) => Matrix::Bt2020,
			_ => untagged.matrix,
		},
		full_range,
	};
	let (cw, ch) = (width.div_ceil(2), height.div_ceil(2));
	let plane = |data, stride, width, height| Source {
		data,
		stride,
		width,
		height,
	};
	super::pack(
		Planes {
			luma: plane(decoded.y(), luma, width, height),
			chroma: Some((
				plane(decoded.u(), cb, cw, ch),
				plane(decoded.v(), cr, cw, ch),
				(2, 2),
			)),
			depth: 8,
		},
		color,
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Regression: with one-byte length prefixes a sample of empty units grew fourfold in
	/// start codes before its size was checked.
	#[test]
	fn empty_units_cannot_expand_a_sample_past_the_limit() {
		let mut decoder = Decoder::new(1, &[]).unwrap();
		let mut out = Vec::new();
		let unit = vec![0; MAX_BYTES];
		assert_eq!(decoder.decode(0.0, false, &unit, &mut out), Err(INVALID));
		assert!(decoder.scratch.len() <= MAX_BYTES);
		// A length that runs past the sample is refused as well.
		assert_eq!(
			decoder.decode(0.0, false, &[5, 1, 2], &mut out),
			Err(INVALID)
		);
	}

	/// Regression: an access unit without a picture left its time queued for good, so later
	/// pictures took earlier times and decoding failed once the queue filled. A unit
	/// without a coded slice queues no time at all.
	#[test]
	fn access_units_without_pictures_do_not_fill_the_time_queue() {
		let mut decoder = Decoder::new(4, &[]).unwrap();
		let mut out = Vec::new();
		// An access unit delimiter alone.
		let delimiter = [0, 0, 0, 2, 0x09, 0xf0];
		for index in 0..100 {
			let _ = decoder.decode(f64::from(index), false, &delimiter, &mut out);
			assert!(decoder.pending.len() <= MAX_PENDING);
		}
		// Nothing with a coded slice was sent, so no time waits for a picture.
		assert!(out.is_empty() && decoder.pending.is_empty());
	}

	/// The colour description comes from the sequence parameter set: a full-range BT.709
	/// stream decoded as limited range would lose its darkest and lightest detail.
	#[test]
	fn sequence_parameter_sets_carry_range_and_matrix() {
		// libx264 High profile, 320x180, `-color_range pc -colorspace bt709`.
		let full_range = [
			0x67, 0x64, 0x00, 0x0c, 0xac, 0xd9, 0x41, 0x41, 0x9f, 0x9f, 0x01, 0x6e, 0x04, 0x04,
			0x02, 0x80, 0x00, 0x00, 0x03, 0x00, 0x80, 0x00, 0x00, 0x18, 0x07, 0x8a, 0x14, 0xcb,
		];
		assert_eq!(sps_color(&full_range), Some((1, true)));
		// Cut short, it is unknown rather than a guess or a panic.
		assert_eq!(sps_color(&full_range[..12]), None);
		assert_eq!(sps_color(&[]), None);
		let mut decoder = Decoder::new(4, &[full_range.to_vec()]).unwrap();
		assert_eq!(decoder.color, Some((1, true)));
		// A parameter set sent in the stream without a signal description brings back the
		// defaults; it must not keep the earlier set's full range.
		let fixture = include_bytes!("../../../../../apps/desktop/tests/fixtures/video.mov");
		let movie = crate::video::mp4::parse(
			&mut std::io::Cursor::new(fixture.as_slice()),
			fixture.len() as u64,
		)
		.unwrap();
		let crate::video::mp4::VideoCodec::H264 { parameter_sets, .. } = movie.video.track.codec
		else {
			panic!("not H.264");
		};
		let plain = &parameter_sets[0];
		assert_eq!(sps_color(plain), None);
		let unit = [&(plain.len() as u32).to_be_bytes()[..], plain].concat();
		let _ = decoder.decode(0.0, false, &unit, &mut Vec::new());
		assert_eq!(decoder.color, None);
	}
}
