//! Software H.264 through the bundled OpenH264, for systems without a decoder of their own.
//! It decodes the 8-bit 4:2:0 progressive profiles; anything else fails as unsupported.
use super::{Planes, Source};
use crate::video::{Color, INVALID, MAX_BYTES, Picture, UNSUPPORTED};
use openh264::{
	decoder::{DecodedYUV, DecoderConfig, Flush},
	formats::YUVSource,
};

/// Presentation times waiting for their picture; deeper reordering is a damaged stream.
const MAX_PENDING: usize = 32;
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
		let mut rest = unit;
		while !rest.is_empty() {
			let (length, body) = rest.split_at_checked(self.nal_length).ok_or(INVALID)?;
			let length = length
				.iter()
				.fold(0_usize, |length, byte| (length << 8) | usize::from(*byte));
			let (nal, next) = body.split_at_checked(length).ok_or(INVALID)?;
			self.scratch.extend_from_slice(&START_CODE);
			self.scratch.extend_from_slice(nal);
			rest = next;
		}
		if self.scratch.len() > MAX_BYTES + self.headers.len() || self.pending.len() == MAX_PENDING
		{
			return Err(INVALID);
		}
		let at = self.pending.partition_point(|queued| *queued <= pts);
		self.pending.insert(at, pts);
		let decoded = self.inner.decode(&self.scratch).map_err(|_| INVALID)?;
		if let Some(decoded) = decoded {
			out.push((self.pending.remove(0), picture(&decoded)?));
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
