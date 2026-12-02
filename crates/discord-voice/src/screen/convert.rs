//! One-pass letterboxed BGRA scaling and BT.601 limited-range 4:2:0 conversion.
//!
//! Screen sources rarely match the stream preset (a 1440p monitor streamed at 1080p), so
//! scaling, color conversion and chroma packing happen together in integer arithmetic,
//! split into row bands across a few threads, and written straight into the encoder's
//! input buffer. Coefficients match openh264's converter, so both encoders look the same.
use super::{RawFrame, validate_frame};

/// Destination chroma layout after the full-size luma plane.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chroma {
	/// NV12: one interleaved UV plane (Media Foundation input).
	#[cfg_attr(target_os = "macos", allow(dead_code))]
	Interleaved,
	/// I420: separate U then V planes (openh264 input).
	Planar,
}

/// Bilinear source tap: byte offsets of the two neighbours and the 8-bit blend weight.
#[derive(Clone, Copy)]
struct Tap {
	near: usize,
	far: usize,
	weight: u32,
}

/// Destination axis mapping into a source axis, with letterbox bounds.
struct Axis {
	taps: Vec<Tap>,
	start: usize,
	end: usize,
}

impl Axis {
	fn new(source: usize, scaled: usize, destination: usize, step: usize) -> Self {
		let start = (destination - scaled) / 2;
		Self {
			taps: taps(source, scaled, step),
			start,
			end: start + scaled,
		}
	}

	fn tap(&self, index: usize) -> Option<Tap> {
		(self.start..self.end)
			.contains(&index)
			.then(|| self.taps[index - self.start])
	}
}

/// One bilinear tap per destination index, spanning the whole source axis.
fn taps(source: usize, count: usize, step: usize) -> Vec<Tap> {
	(0..count)
		.map(|index| {
			let position = ((index as f64 + 0.5) * source as f64 / count as f64 - 0.5)
				.clamp(0.0, (source - 1) as f64);
			let near = position as usize;
			Tap {
				near: near * step,
				far: (near + 1).min(source - 1) * step,
				weight: ((position - near as f64) * 256.0) as u32,
			}
		})
		.collect()
}

/// Shares the conversion across at most four threads, including the encoder worker.
pub(crate) struct Workers {
	bands: usize,
	#[cfg(target_os = "windows")]
	pool: Option<rayon::ThreadPool>,
}

impl Workers {
	pub(crate) fn new() -> Self {
		let bands = std::thread::available_parallelism()
			.map_or(1, |count| count.get())
			.clamp(1, 4);
		Self {
			bands,
			#[cfg(target_os = "windows")]
			pool: (bands > 1)
				.then(|| {
					rayon::ThreadPoolBuilder::new()
						.num_threads(bands - 1)
						.thread_name(|index| format!("screen-color-{index}"))
						.build()
						.ok()
				})
				.flatten(),
		}
	}

	fn run(&self, mut jobs: Vec<impl FnOnce() + Send>) {
		let local = jobs.pop();
		#[cfg(target_os = "windows")]
		if let Some(pool) = &self.pool {
			// Run the last band on the encoder and join every reader/writer before unmapping.
			pool.in_place_scope(|scope| {
				for job in jobs {
					scope.spawn(move |_| job());
				}
				if let Some(job) = local {
					job();
				}
			});
			return;
		}
		std::thread::scope(|scope| {
			for job in jobs {
				scope.spawn(job);
			}
			if let Some(job) = local {
				job();
			}
		});
	}
}

/// Fit `frame` into `width`x`height` 4:2:0 `output` (exactly `width * height * 3 / 2` bytes).
pub(crate) fn bgra_to_yuv420(
	workers: &Workers,
	frame: &RawFrame,
	width: usize,
	height: usize,
	chroma: Chroma,
	output: &mut [u8],
) -> Result<(), &'static str> {
	validate_frame(frame)?;
	// Both sides are even, so the 4:2:0 size is exact. A size that overflows matches no buffer.
	let picture_len = width
		.checked_mul(height)
		.and_then(|pixels| pixels.checked_mul(3))
		.map(|bytes| bytes / 2);
	if width == 0
		|| height == 0
		|| !width.is_multiple_of(2)
		|| !height.is_multiple_of(2)
		|| picture_len != Some(output.len())
	{
		return Err("Invalid screen encoder picture size");
	}
	let (source_width, source_height) = (frame.width as usize, frame.height as usize);
	let scaling = ((source_width, source_height) != (width, height)).then(|| {
		let scale = (width as f64 / source_width as f64).min(height as f64 / source_height as f64);
		let scaled_width = ((source_width as f64 * scale).round() as usize).clamp(1, width);
		let scaled_height = ((source_height as f64 * scale).round() as usize).clamp(1, height);
		(
			Axis::new(source_width, scaled_width, width, 4),
			Axis::new(source_height, scaled_height, height, frame.stride),
		)
	});
	let scaling = scaling.as_ref();

	let (mut luma, chroma_planes) = output.split_at_mut(width * height);
	let bands = workers.bands.min(height / 64).max(1);
	// Even row counts keep every chroma row inside one band.
	let band_rows = height.div_ceil(bands).next_multiple_of(2);
	let (mut u, mut v): (&mut [u8], &mut [u8]) = match chroma {
		Chroma::Interleaved => (chroma_planes, &mut []),
		Chroma::Planar => chroma_planes.split_at_mut(width * height / 4),
	};
	let mut jobs = Vec::with_capacity(bands);
	let mut first = 0;
	while first < height {
		let count = band_rows.min(height - first);
		let (band_luma, rest) = luma.split_at_mut(count * width);
		luma = rest;
		let chroma_bytes = count / 2 * width / 2;
		let band_chroma = match chroma {
			Chroma::Interleaved => {
				let (band, rest) = std::mem::take(&mut u).split_at_mut(chroma_bytes * 2);
				u = rest;
				Out::Interleaved(band)
			}
			Chroma::Planar => {
				let (band_u, rest_u) = std::mem::take(&mut u).split_at_mut(chroma_bytes);
				let (band_v, rest_v) = std::mem::take(&mut v).split_at_mut(chroma_bytes);
				(u, v) = (rest_u, rest_v);
				Out::Planar(band_u, band_v)
			}
		};
		let band = Band {
			width,
			first,
			luma: band_luma,
			chroma: band_chroma,
		};
		jobs.push(move || match scaling {
			Some((columns, rows)) => band.run_scaled(&frame.data, columns, rows),
			None => band.run_unscaled(frame),
		});
		first += count;
	}
	workers.run(jobs);
	Ok(())
}

/// A captured picture as a platform handed it over: BGRA rows at the source size, padded to
/// a longer stride when the capture buffer is.
#[cfg(any(test, target_os = "windows"))]
pub(crate) struct Picture<'a> {
	pub(crate) data: &'a [u8],
	pub(crate) width: u32,
	pub(crate) height: u32,
	pub(crate) stride: usize,
}

#[cfg(any(test, target_os = "windows"))]
impl Picture<'_> {
	/// A tightly strided BGRA copy at `width`x`height`, scaled with the taps above. Capture
	/// reduces a source over the sharing budget here, before the frame queue, so the queue,
	/// the local preview and the encoder keep that budget.
	pub(crate) fn scaled(&self, width: u32, height: u32) -> Result<Vec<u8>, &'static str> {
		const INVALID: &str = "Screen capture returned an unsupported frame size";
		let (source_width, source_height) = (self.width as usize, self.height as usize);
		let (Some(row_bytes), Some(picture_row), Some(source_len)) = (
			source_width.checked_mul(4),
			(width as usize).checked_mul(4),
			self.stride.checked_mul(source_height),
		) else {
			return Err(INVALID);
		};
		let Some(picture_len) = picture_row.checked_mul(height as usize) else {
			return Err(INVALID);
		};
		if source_width == 0
			|| source_height == 0
			|| picture_row == 0
			|| picture_len == 0
			|| self.stride < row_bytes
			|| source_len > self.data.len()
		{
			return Err(INVALID);
		}
		let columns = taps(source_width, width as usize, 4);
		let rows = taps(source_height, height as usize, self.stride);
		let mut picture = vec![0; picture_len];
		let bands = std::thread::available_parallelism()
			.map_or(1, |count| count.get())
			.clamp(1, 4)
			.min(height as usize / 64)
			.max(1);
		let band_rows = (height as usize).div_ceil(bands);
		std::thread::scope(|scope| {
			let mut rest = picture.as_mut_slice();
			let mut first = 0;
			while first < height as usize {
				let count = band_rows.min(height as usize - first);
				let (band, tail) = rest.split_at_mut(count * picture_row);
				rest = tail;
				let job = Scale {
					source: self.data,
					columns: &columns,
					rows: &rows,
					width: width as usize,
					first,
					out: band,
				};
				if first + count >= height as usize {
					job.run();
				} else {
					scope.spawn(move || job.run());
				}
				first += count;
			}
		});
		Ok(picture)
	}
}

enum Out<'a> {
	Interleaved(&'a mut [u8]),
	Planar(&'a mut [u8], &'a mut [u8]),
}

impl Out<'_> {
	fn write_pair<T: Copy>(
		&mut self,
		pair: usize,
		output: &mut [u8],
		top: &[T],
		bottom: &[T],
		to_rgb: impl Fn(T) -> Rgb,
	) {
		let width = top.len();
		let (top_luma, bottom_luma) = output.split_at_mut(width);
		for (output, &pixel) in top_luma.iter_mut().zip(top) {
			*output = luma(to_rgb(pixel));
		}
		for (output, &pixel) in bottom_luma.iter_mut().zip(bottom) {
			*output = luma(to_rgb(pixel));
		}
		let values = top
			.as_chunks::<2>()
			.0
			.iter()
			.zip(bottom.as_chunks::<2>().0)
			.map(|(top, bottom)| block_chroma(top.map(&to_rgb), bottom.map(&to_rgb)));
		self.write_row(pair, width / 2, values);
	}

	fn write_row(&mut self, row: usize, width: usize, values: impl Iterator<Item = (u8, u8)>) {
		let start = row * width;
		let end = start + width;
		match self {
			Self::Interleaved(uv) => {
				let pixels = uv[2 * start..2 * end].as_chunks_mut::<2>().0;
				for (pixel, (u, v)) in pixels.iter_mut().zip(values) {
					*pixel = [u, v];
				}
			}
			Self::Planar(u, v) => {
				for ((u, v), (next_u, next_v)) in
					u[start..end].iter_mut().zip(&mut v[start..end]).zip(values)
				{
					*u = next_u;
					*v = next_v;
				}
			}
		}
	}
}

type Rgb = [u32; 3];

struct Band<'a> {
	width: usize,
	first: usize,
	luma: &'a mut [u8],
	chroma: Out<'a>,
}

impl Band<'_> {
	/// Same-size captures need neither bilinear taps nor intermediate RGB rows.
	fn run_unscaled(mut self, frame: &RawFrame) {
		let width = self.width;
		let sources = frame.data[self.first * frame.stride..].chunks_exact(2 * frame.stride);
		for (pair, (source, output)) in sources
			.zip(self.luma.chunks_exact_mut(2 * width))
			.enumerate()
		{
			let (top, bottom) = source.split_at(frame.stride);
			let top = top[..4 * width].as_chunks::<4>().0;
			let bottom = bottom[..4 * width].as_chunks::<4>().0;
			self.chroma.write_pair(pair, output, top, bottom, rgb);
		}
	}

	fn run_scaled(mut self, source: &[u8], columns: &Axis, rows: &Axis) {
		let width = self.width;
		let mut top = vec![[0u32; 3]; width];
		let mut bottom = vec![[0u32; 3]; width];
		for (pair, output) in self.luma.chunks_exact_mut(2 * width).enumerate() {
			let row = self.first + pair * 2;
			sample(source, columns, rows, row, &mut top);
			sample(source, columns, rows, row + 1, &mut bottom);
			self.chroma
				.write_pair(pair, output, &top, &bottom, |rgb| rgb);
		}
	}
}

/// One destination row as RGB, black outside the letterboxed picture.
fn sample(source: &[u8], columns: &Axis, rows: &Axis, row: usize, out: &mut [Rgb]) {
	let Some(y) = rows.tap(row) else {
		out.fill([0; 3]);
		return;
	};
	out[..columns.start].fill([0; 3]);
	out[columns.end..].fill([0; 3]);
	let (near, far) = (&source[y.near..], &source[y.far..]);
	for (rgb, x) in out[columns.start..columns.end]
		.iter_mut()
		.zip(&columns.taps)
	{
		for (channel, value) in rgb.iter_mut().enumerate() {
			// BGRA: red is byte 2, green 1, blue 0.
			let byte = 2 - channel;
			let lerp = |line: &[u8]| {
				let a = u32::from(line[x.near + byte]);
				if x.weight == 0 {
					return a << 8;
				}
				a * (256 - x.weight) + u32::from(line[x.far + byte]) * x.weight
			};
			let upper = lerp(near);
			*value = if y.weight == 0 {
				(upper + 128) >> 8
			} else {
				(upper * (256 - y.weight) + lerp(far) * y.weight + 32_768) >> 16
			};
		}
	}
}

#[cfg(any(test, target_os = "windows"))]
struct Scale<'a> {
	source: &'a [u8],
	columns: &'a [Tap],
	rows: &'a [Tap],
	width: usize,
	first: usize,
	out: &'a mut [u8],
}

#[cfg(any(test, target_os = "windows"))]
impl Scale<'_> {
	fn run(self) {
		for (index, out) in self.out.chunks_exact_mut(self.width * 4).enumerate() {
			let y = self.rows[self.first + index];
			let (near, far) = (&self.source[y.near..], &self.source[y.far..]);
			for (column, pixel) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
				let x = self.columns[column];
				for (channel, value) in pixel.iter_mut().enumerate() {
					let lerp = |line: &[u8]| {
						let a = u32::from(line[x.near + channel]);
						if x.weight == 0 {
							return a << 8;
						}
						a * (256 - x.weight) + u32::from(line[x.far + channel]) * x.weight
					};
					let upper = lerp(near);
					*value = if y.weight == 0 {
						((upper + 128) >> 8) as u8
					} else {
						((upper * (256 - y.weight) + lerp(far) * y.weight + 32_768) >> 16) as u8
					};
				}
			}
		}
	}
}

fn rgb([b, g, r, _]: [u8; 4]) -> Rgb {
	[u32::from(r), u32::from(g), u32::from(b)]
}

fn block_chroma([a, b]: [Rgb; 2], [c, d]: [Rgb; 2]) -> (u8, u8) {
	chroma(std::array::from_fn(|i| (a[i] + b[i] + c[i] + d[i] + 2) / 4))
}

fn luma([r, g, b]: Rgb) -> u8 {
	(((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8
}

fn chroma([r, g, b]: Rgb) -> (u8, u8) {
	let (r, g, b) = (r as i32, g as i32, b as i32);
	let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
	let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
	(u.clamp(0, 255) as u8, v.clamp(0, 255) as u8)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn solid(width: u32, height: u32, stride: usize, bgra: [u8; 4]) -> RawFrame {
		let mut data = vec![0xee; stride * height as usize];
		for row in data.chunks_exact_mut(stride) {
			for pixel in row[..width as usize * 4].as_chunks_mut::<4>().0 {
				pixel.copy_from_slice(&bgra);
			}
		}
		RawFrame {
			width,
			height,
			stride,
			data,
		}
	}

	#[test]
	fn scales_letterboxes_and_matches_bt601_limited_range() {
		let workers = Workers::new();
		// Padded 4:3 red source into 16:9: red picture with black pillars, both layouts.
		let frame = solid(64, 48, 64 * 4 + 12, [0, 0, 255, 255]);
		for chroma in [Chroma::Interleaved, Chroma::Planar] {
			let (width, height) = (128, 72);
			let mut out = vec![0; width * height * 3 / 2];
			bgra_to_yuv420(&workers, &frame, width, height, chroma, &mut out).unwrap();
			let (y, uv) = out.split_at(width * height);
			assert_eq!(y[36 * width + 64], 82);
			assert_eq!(y[36 * width], 16);
			let (u, v) = match chroma {
				Chroma::Interleaved => (uv[18 * width + 64], uv[18 * width + 65]),
				Chroma::Planar => (uv[18 * 64 + 32], uv[width * height / 4 + 18 * 64 + 32]),
			};
			assert_eq!((u, v), (90, 240));
			let black = match chroma {
				Chroma::Interleaved => (uv[18 * width], uv[18 * width + 1]),
				Chroma::Planar => (uv[18 * 64], uv[width * height / 4 + 18 * 64]),
			};
			assert_eq!(black, (128, 128));
		}
		// Identity size keeps a sharp one-pixel edge.
		let mut frame = solid(4, 2, 16, [0, 0, 0, 255]);
		frame.data[4..8].copy_from_slice(&[255, 255, 255, 255]);
		let mut out = vec![0; 12];
		bgra_to_yuv420(&workers, &frame, 4, 2, Chroma::Planar, &mut out).unwrap();
		assert_eq!(&out[..4], &[16, 235, 16, 16]);
		assert!(bgra_to_yuv420(&workers, &frame, 3, 2, Chroma::Planar, &mut out).is_err());
		assert!(bgra_to_yuv420(&workers, &frame, 4, 2, Chroma::Planar, &mut out[..11]).is_err());
		// A size whose byte count overflows is rejected instead of wrapping to the buffer's.
		let huge = 1 << (usize::BITS - 1);
		assert!(bgra_to_yuv420(&workers, &frame, huge, 2, Chroma::Planar, &mut []).is_err());
	}

	#[test]
	fn banded_conversion_matches_scalar_sampling_with_padded_rows() {
		let workers = Workers::new();
		let (width, height) = (320, 180);
		for (source_width, source_height, scaled_width, layout) in [
			(320, 180, 320, Chroma::Planar),
			(320, 180, 320, Chroma::Interleaved),
			(333, 250, 240, Chroma::Interleaved),
		] {
			let mut frame = solid(
				source_width,
				source_height,
				source_width as usize * 4 + 20,
				[0; 4],
			);
			for (index, byte) in frame.data.iter_mut().enumerate() {
				*byte = (index * 31 % 251) as u8;
			}
			let mut banded = vec![0; width * height * 3 / 2];
			bgra_to_yuv420(&workers, &frame, width, height, layout, &mut banded).unwrap();
			let columns = Axis::new(source_width as usize, scaled_width, width, 4);
			let rows = Axis::new(source_height as usize, height, height, frame.stride);
			let mut single = vec![0; width * height * 3 / 2];
			let (luma, uv) = single.split_at_mut(width * height);
			let chroma = match layout {
				Chroma::Interleaved => Out::Interleaved(uv),
				Chroma::Planar => {
					let (u, v) = uv.split_at_mut(width * height / 4);
					Out::Planar(u, v)
				}
			};
			Band {
				width,
				first: 0,
				luma,
				chroma,
			}
			.run_scaled(&frame.data, &columns, &rows);
			assert!(banded == single);
		}
	}

	#[test]
	fn a_picture_over_the_budget_scales_into_a_tight_copy() {
		// Two padded rows of four grey pixels; a 2x1 picture averages each source pair.
		let values = [0u8, 40, 80, 120, 160, 200, 240, 255];
		let mut data = vec![0xee; 20 * 2];
		for (row, pixels) in data
			.as_chunks_mut::<20>()
			.0
			.iter_mut()
			.zip(values.as_chunks::<4>().0)
		{
			for (pixel, value) in row[..16].as_chunks_mut::<4>().0.iter_mut().zip(pixels) {
				pixel.copy_from_slice(&[*value, *value, *value, 255]);
			}
		}
		let picture = Picture {
			data: &data,
			width: 4,
			height: 2,
			stride: 20,
		};
		let scaled = picture.scaled(2, 1).unwrap();
		assert_eq!(scaled, [100, 100, 100, 255, 174, 174, 174, 255]);
		// The same size still drops the row padding for a tight copy.
		assert_eq!(
			&picture.scaled(4, 2).unwrap()[..8],
			&data[..8],
			"padding is removed, not copied"
		);

		// A gradient keeps every row in order, so a band never skips or repeats one.
		let mut rows = vec![0u8; 333 * 250 * 4];
		for (index, row) in rows.as_chunks_mut::<{ 333 * 4 }>().0.iter_mut().enumerate() {
			row.fill(index as u8);
		}
		let gradient = Picture {
			data: &rows,
			width: 333,
			height: 250,
			stride: 333 * 4,
		}
		.scaled(320, 180)
		.unwrap();
		let bands = gradient.as_chunks::<{ 320 * 4 }>().0;
		assert_eq!(bands.len(), 180);
		for row in bands {
			assert!(row.iter().all(|byte| *byte == row[0]));
		}
		let steps: Vec<u8> = bands.iter().map(|row| row[0]).collect();
		assert!(
			steps
				.windows(2)
				.all(|pair| pair[1] >= pair[0] && pair[1] - pair[0] <= 2),
			"scaled rows stay ordered"
		);

		let truncated = Picture {
			data: &data[..30],
			width: 4,
			height: 2,
			stride: 20,
		};
		assert!(truncated.scaled(2, 1).is_err());
		assert!(picture.scaled(0, 1).is_err());
		assert!(
			Picture {
				width: 4,
				stride: 15,
				..picture
			}
			.scaled(2, 1)
			.is_err()
		);
	}
}
