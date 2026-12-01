//! Software H.264 through the bundled OpenH264, for systems without a decoder of their own.
//! It decodes the 8-bit 4:2:0 progressive profiles; anything else fails as unsupported.
use super::{Planes, Source};
use crate::video::{Color, INVALID, MAX_BYTES, Picture, UNSUPPORTED};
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
		for set in parameter_sets {
			headers.extend_from_slice(&START_CODE);
			headers.extend_from_slice(set);
		}
		Ok(Self {
			inner: open()?,
			nal_length: usize::from(nal_length),
			headers,
			pending: Vec::new(),
			scratch: Vec::new(),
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
			self.scratch.extend_from_slice(&START_CODE);
			self.scratch.extend_from_slice(nal);
			rest = next;
		}
		let at = self.pending.partition_point(|queued| *queued <= pts);
		self.pending.insert(at, pts);
		let decoded = self.inner.decode(&self.scratch).map_err(|_| INVALID)?;
		if let Some(decoded) = decoded {
			out.push((self.pending.remove(0), picture(&decoded)?));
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
			out.push((self.pending.remove(0), picture(&decoded)?));
		}
		Ok(())
	}
}

fn picture(decoded: &DecodedYUV<'_>) -> Result<Picture, &'static str> {
	let (width, height) = decoded.dimensions();
	let (luma, cb, cr) = decoded.strides();
	if width == 0 || height == 0 {
		return Err(INVALID);
	}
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
		// OpenH264 does not report the stream's colour description.
		Color::untagged(u32::try_from(height).map_err(|_| INVALID)?, false),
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
	/// pictures took earlier times and decoding failed once the queue filled.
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
		assert!(out.is_empty());
		// The oldest times went first: what is left is the newest.
		assert_eq!(decoder.pending.first(), Some(&83.0));
	}
}
