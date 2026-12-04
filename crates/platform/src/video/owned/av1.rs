//! AV1 through rav1d, the Rust port of dav1d, called over its `dav1d_*` C interface. The
//! decoder is bounded by a frame-size limit, a fixed thread count and a fixed frame delay;
//! film grain is applied by the decoder and deep pictures are reduced to eight bits here.
#![allow(unsafe_code)]

use super::{Planes, Source};
use crate::video::{
	Color, INVALID, MAX_BYTES, MAX_LIVE_PIXELS, Matrix, Picture, TOO_LARGE, UNSUPPORTED,
};
use rav1d::{
	include::dav1d::{
		data::Dav1dData,
		dav1d::{Dav1dContext, Dav1dLogger, Dav1dSettings},
		headers::{
			DAV1D_MC_IDENTITY, DAV1D_PIXEL_LAYOUT_I400, DAV1D_PIXEL_LAYOUT_I420,
			DAV1D_PIXEL_LAYOUT_I422, DAV1D_PIXEL_LAYOUT_I444, Dav1dPixelLayout,
			Dav1dSequenceHeader,
		},
		picture::Dav1dPicture,
	},
	src::lib::{
		dav1d_close, dav1d_data_create, dav1d_data_unref, dav1d_default_settings, dav1d_flush,
		dav1d_get_picture, dav1d_open, dav1d_parse_sequence_header, dav1d_picture_unref,
		dav1d_send_data,
	},
};
use std::{mem::MaybeUninit, ptr::NonNull};

/// Frames decoded in parallel, and so the pictures the decoder holds back.
const FRAME_DELAY: i32 = 2;
const MAX_THREADS: usize = 4;
/// Bytes one frame may take inside the decoder: a playback-surface (4K) frame as 10-bit
/// 4:2:0 or 8-bit 4:4:4, or a frame of twice that area as 8-bit 4:2:0, about 24 MiB. The
/// decoder keeps up to eight reference frames, the frames in flight and a film-grain copy
/// of its output, so its pictures stay near 300 MiB in the worst case. Deeper or less
/// subsampled streams at these sizes are refused before any frame is allocated; the
/// frame-size limit alone would admit 12-bit 4:4:4 at about 100 MiB a frame.
const MAX_FRAME_BYTES: u64 = 3 * MAX_LIVE_PIXELS;
/// Tries at handing one temporal unit to a decoder that is still busy with the last one.
const SEND_ATTEMPTS: usize = 8;
/// `-EAGAIN`: the decoder wants its pictures collected, or more data, before continuing.
const AGAIN: i32 = if cfg!(target_os = "macos") { -35 } else { -11 };

pub(in crate::video) struct Decoder {
	context: Option<Dav1dContext>,
	/// The container's sequence header OBUs, sent before the first frame after open or seek.
	headers: Vec<u8>,
	primed: bool,
}
// SAFETY: The context is rav1d's thread-safe handle (an `Arc` behind the C interface) and
// is only used through `&mut self`.
unsafe impl Send for Decoder {}

impl Drop for Decoder {
	fn drop(&mut self) {
		// SAFETY: `context` came from `dav1d_open` and is closed exactly once.
		unsafe { dav1d_close(NonNull::new(&mut self.context)) };
	}
}

impl Decoder {
	/// `headers` are the `configOBUs` of an `av1C` record, possibly empty.
	pub(in crate::video) fn new(headers: &[u8]) -> Result<Self, &'static str> {
		let threads = std::thread::available_parallelism().map_or(1, |cores| cores.get());
		let mut settings = MaybeUninit::<Dav1dSettings>::uninit();
		let mut context = None;
		// SAFETY: `dav1d_default_settings` initializes the whole struct before it is read;
		// `context` and `settings` are live locals for the call. A logger without a
		// callback is how the interface disables logging.
		let status = unsafe {
			dav1d_default_settings(NonNull::new_unchecked(settings.as_mut_ptr()));
			let mut settings = settings.assume_init();
			settings.n_threads = threads.min(MAX_THREADS) as i32;
			settings.max_frame_delay = FRAME_DELAY;
			settings.apply_grain = 1;
			settings.frame_size_limit = super::MAX_SOURCE_PIXELS as u32;
			settings.logger = Dav1dLogger::new(None, None);
			dav1d_open(NonNull::new(&mut context), NonNull::new(&mut settings))
		};
		if status.0 != 0 || context.is_none() {
			return Err(UNSUPPORTED);
		}
		Ok(Self {
			context,
			headers: headers.to_vec(),
			primed: false,
		})
	}

	/// Drops every picture in flight; decoding resumes at the next keyframe.
	pub(in crate::video) fn reset(&mut self) {
		if let Some(context) = self.context {
			// SAFETY: `context` is the open decoder.
			unsafe { dav1d_flush(context) };
		}
		self.primed = false;
	}

	/// Sends one temporal unit; pictures that became ready are appended in display order.
	pub(in crate::video) fn decode(
		&mut self,
		pts: f64,
		unit: &[u8],
		out: &mut Vec<(f64, Picture)>,
	) -> Result<(), &'static str> {
		let headers = if self.primed { 0 } else { self.headers.len() };
		let len = headers + unit.len();
		if unit.is_empty() || len > MAX_BYTES {
			return Err(INVALID);
		}
		// Every sequence header the decoder is about to see is held to the memory bound.
		if headers > 0 {
			check_sequences(&self.headers)?;
		}
		check_sequences(unit)?;
		let mut data = Dav1dData::default();
		// SAFETY: `dav1d_data_create` returns a buffer of `len` bytes owned by `data`, which
		// is filled completely below. `data` is unreferenced on every path out of the loop:
		// by the decoder once consumed, or explicitly on failure.
		unsafe {
			let buffer = dav1d_data_create(NonNull::new(&mut data), len);
			if buffer.is_null() {
				return Err(INVALID);
			}
			let buffer = std::slice::from_raw_parts_mut(buffer, len);
			buffer[..headers].copy_from_slice(&self.headers[..headers]);
			buffer[headers..].copy_from_slice(unit);
			// The timestamp is opaque to the decoder and comes back with the picture.
			data.m.timestamp = pts.to_bits() as i64;
			self.primed = true;
			// The decoder refuses data while it still holds part of the previous unit or an
			// uncollected picture; taking a picture lets it continue.
			for _ in 0..SEND_ATTEMPTS {
				let status = dav1d_send_data(self.context, NonNull::new(&mut data)).0;
				if status != 0 && status != AGAIN {
					break;
				}
				// One picture per send: asking again would wait for frames still decoding.
				let collected = self.picture(out);
				if status == 0 || collected.is_err() {
					dav1d_data_unref(NonNull::new(&mut data));
					return collected;
				}
			}
			dav1d_data_unref(NonNull::new(&mut data));
			Err(INVALID)
		}
	}

	/// Collects the pictures still in flight at the end of the stream.
	pub(in crate::video) fn finish(
		&mut self,
		out: &mut Vec<(f64, Picture)>,
	) -> Result<(), &'static str> {
		for _ in 0..=FRAME_DELAY {
			let before = out.len();
			self.picture(out)?;
			if out.len() == before {
				break;
			}
		}
		Ok(())
	}

	/// Takes at most one finished picture.
	fn picture(&mut self, out: &mut Vec<(f64, Picture)>) -> Result<(), &'static str> {
		let mut picture = Dav1dPicture::default();
		// SAFETY: `picture` is a zeroed output slot. On success it holds references that keep
		// its planes and headers alive until `dav1d_picture_unref` below.
		unsafe {
			let status = dav1d_get_picture(self.context, NonNull::new(&mut picture)).0;
			if status == AGAIN {
				return Ok(());
			}
			if status != 0 {
				return Err(INVALID);
			}
			let pts = f64::from_bits(picture.m.timestamp as u64);
			let converted = convert(&picture);
			dav1d_picture_unref(NonNull::new(&mut picture));
			out.push((pts, converted?));
		}
		Ok(())
	}
}

/// Bytes of one decoded frame as the decoder stores it; `deep` is more than eight bits.
pub(super) fn frame_bytes(width: u64, height: u64, layout: Dav1dPixelLayout, deep: bool) -> u64 {
	// Chroma samples per luma sample, in halves.
	let chroma = match layout {
		DAV1D_PIXEL_LAYOUT_I400 => 0,
		DAV1D_PIXEL_LAYOUT_I420 => 1,
		DAV1D_PIXEL_LAYOUT_I422 => 2,
		_ => 4,
	};
	width
		.saturating_mul(height)
		.saturating_mul(2 + chroma)
		.saturating_mul(if deep { 2 } else { 1 })
		/ 2
}

/// Walks the OBUs of `data` and refuses a sequence header whose frames would exceed
/// [`MAX_FRAME_BYTES`]. Each header is checked on its own: the decoder applies them in
/// order, so one acceptable header must not vouch for another in the same unit.
pub(super) fn check_sequences(data: &[u8]) -> Result<(), &'static str> {
	let mut rest = data;
	while let Some(&first) = rest.first() {
		// Header byte: forbidden bit, type (4), extension flag, has-size flag, reserved.
		let mut header = 1 + usize::from(first & 4 != 0);
		let size = if first & 2 != 0 {
			// LEB128 size of the payload: at most eight bytes, however small the value,
			// and a value that fits 32 bits.
			let mut size = 0_u64;
			let mut shift = 0;
			loop {
				let byte = *rest.get(header).ok_or(INVALID)?;
				header += 1;
				size |= u64::from(byte & 0x7f) << shift;
				shift += 7;
				if byte & 0x80 == 0 {
					break;
				}
				if shift == 56 {
					return Err(INVALID);
				}
			}
			u32::try_from(size).map_err(|_| INVALID)? as usize
		} else {
			rest.len().saturating_sub(header)
		};
		let end = header.checked_add(size).ok_or(INVALID)?;
		let obu = rest.get(..end).ok_or(INVALID)?;
		if (first >> 3) & 0xf == 1 {
			let mut sequence = std::mem::MaybeUninit::<Dav1dSequenceHeader>::uninit();
			// SAFETY: `obu` is a live slice; the header is written only on success and is
			// plain data read back after that success.
			let parsed = unsafe {
				let status = dav1d_parse_sequence_header(
					NonNull::new(sequence.as_mut_ptr()),
					NonNull::new(obu.as_ptr().cast_mut()),
					obu.len(),
				);
				(status.0 == 0).then(|| sequence.assume_init())
			};
			// A header the parser refuses is refused by the decoder as well.
			if let Some(sequence) = parsed {
				// Identity coefficients mean the planes are G, B and R; this lane only
				// outputs YCbCr and would show them with the wrong colours.
				if sequence.mtrx == DAV1D_MC_IDENTITY {
					return Err(UNSUPPORTED);
				}
				let bytes = frame_bytes(
					u64::try_from(sequence.max_width).map_err(|_| INVALID)?,
					u64::try_from(sequence.max_height).map_err(|_| INVALID)?,
					sequence.layout,
					sequence.hbd != 0,
				);
				if bytes > MAX_FRAME_BYTES {
					return Err(TOO_LARGE);
				}
			}
		}
		rest = &rest[end..];
	}
	Ok(())
}

/// Copies a decoded picture into packed 8-bit I420.
///
/// # Safety
/// `picture` must be a live picture returned by `dav1d_get_picture`.
unsafe fn convert(picture: &Dav1dPicture) -> Result<Picture, &'static str> {
	let (width, height) = (
		u32::try_from(picture.p.w).map_err(|_| INVALID)?,
		u32::try_from(picture.p.h).map_err(|_| INVALID)?,
	);
	let depth = u32::try_from(picture.p.bpc).map_err(|_| INVALID)?;
	if !(8..=12).contains(&depth) || width == 0 || height == 0 {
		return Err(INVALID);
	}
	// Chroma plane divisors per layout; monochrome has no chroma planes.
	let chroma = match picture.p.layout {
		DAV1D_PIXEL_LAYOUT_I400 => None,
		DAV1D_PIXEL_LAYOUT_I420 => Some((2, 2)),
		DAV1D_PIXEL_LAYOUT_I422 => Some((2, 1)),
		DAV1D_PIXEL_LAYOUT_I444 => Some((1, 1)),
		_ => return Err(UNSUPPORTED),
	};
	let sample = if depth > 8 { 2 } else { 1 };
	let (w, h) = (width as usize, height as usize);
	let plane = |index: usize, stride: isize, w: usize, h: usize| {
		let stride = usize::try_from(stride).map_err(|_| INVALID)?;
		let data = picture.data[index].ok_or(INVALID)?;
		let len = stride
			.checked_mul(h - 1)
			.and_then(|len| len.checked_add(w * sample))
			.filter(|len| stride >= w * sample && *len <= 4 * MAX_BYTES)
			.ok_or(INVALID)?;
		// SAFETY: The decoder allocated at least `stride` bytes for each of the plane's
		// rows, and the picture is referenced for the lifetime of this borrow.
		let data = unsafe { std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), len) };
		Ok::<_, &'static str>(Source {
			data,
			stride,
			width: w,
			height: h,
		})
	};
	let luma = plane(0, picture.stride[0], w, h)?;
	let chroma = match chroma {
		Some((x, y)) => {
			let (cw, ch) = (w.div_ceil(x), h.div_ceil(y));
			Some((
				plane(1, picture.stride[1], cw, ch)?,
				plane(2, picture.stride[1], cw, ch)?,
				(x, y),
			))
		}
		None => None,
	};
	// SAFETY: The sequence header is referenced by the picture.
	let (matrix, full_range) = picture
		.seq_hdr
		.map(|header| unsafe { (header.as_ref().mtrx, header.as_ref().color_range != 0) })
		.unwrap_or((2, false));
	// ISO/IEC 23091-2 matrix coefficients.
	let color = match matrix {
		1 => Color {
			matrix: Matrix::Bt709,
			full_range,
		},
		4..=6 => Color {
			matrix: Matrix::Bt601,
			full_range,
		},
		7 => Color {
			matrix: Matrix::Smpte240m,
			full_range,
		},
		9 | 10 => Color {
			matrix: Matrix::Bt2020,
			full_range,
		},
		_ => Color::untagged(height, full_range),
	};
	super::pack(
		Planes {
			luma,
			chroma,
			depth,
		},
		color,
	)
}
