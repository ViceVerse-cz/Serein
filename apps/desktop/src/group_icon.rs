//! One explicit icon selection; bounded local decoding never uploads or retains a file path.
use eframe::egui;
use image::GenericImageView;
use model::Id;
use std::{
	io::{Cursor, Read},
	path::{Path, PathBuf},
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
		mpsc,
	},
};
use ui::image_crop::{Crop, CropSource};

type Scope = (u64, Id, u64);
type Prepared = (String, egui::ColorImage);
type Selected<T = Prepared> = Result<Option<T>, &'static str>;
const MAX_INPUT: usize = 8 * 1024 * 1024;
const MAX_ICON_PNG: usize = 256 * 1024;
/// Longest side of the picture shown while it is being framed.
const FRAMING_EDGE: u32 = 1024;
struct Choosing<T> {
	scope: Scope,
	result: mpsc::Receiver<Selected<T>>,
	cancelled: Arc<AtomicBool>,
}
/// One picture job at a time. `T` is what it prepares: an encoded icon, or a source to frame.
pub struct GroupIcon<T = Prepared> {
	choosing: Option<Choosing<T>>,
}
impl<T> Default for GroupIcon<T> {
	fn default() -> Self {
		Self { choosing: None }
	}
}
impl GroupIcon {
	pub fn start(
		&mut self,
		scope: Scope,
		runtime: &tokio::runtime::Handle,
		context: &egui::Context,
		parent: Arc<winit::window::Window>,
		title: &'static str,
		output_edge: u32,
	) -> Result<(), &'static str> {
		self.check_idle()?;
		let dialog = platform::save::icon_source(parent, title);
		self.run(scope, runtime, context, dialog, move |path: PathBuf| {
			read(&path, output_edge)
		});
		Ok(())
	}
	/// Encodes the framed part of a picture. It replaces an earlier crop that is still running,
	/// because that one's framing was cancelled.
	pub fn start_crop(
		&mut self,
		scope: Scope,
		runtime: &tokio::runtime::Handle,
		context: &egui::Context,
		bytes: Arc<[u8]>,
		framed: Crop,
		output_edge: u32,
	) {
		self.cancel();
		let input = std::future::ready(Some(bytes));
		self.run(scope, runtime, context, input, move |bytes: Arc<[u8]>| {
			crop(&bytes, framed, output_edge)
		});
	}
	pub fn poll(&mut self, state: &client_core::State) -> Option<(Scope, Selected)> {
		self.poll_scoped(state.generation, |id| state.is_group_dm(id))
	}
	pub fn poll_server(&mut self, state: &client_core::State) -> Option<(Scope, Selected)> {
		self.poll_scoped(state.generation, |id| {
			state.server_settings.guild == Some(id) && state.can_manage_guild(id)
		})
	}
}
impl GroupIcon<CropSource> {
	/// Picks a picture and prepares it for framing instead of cropping it right away.
	pub fn start_source(
		&mut self,
		scope: Scope,
		runtime: &tokio::runtime::Handle,
		context: &egui::Context,
		parent: Arc<winit::window::Window>,
		title: &'static str,
	) -> Result<(), &'static str> {
		self.check_idle()?;
		let dialog = platform::save::icon_source(parent, title);
		self.run(scope, runtime, context, dialog, |path: PathBuf| {
			framing_source(read_file(&path)?)
		});
		Ok(())
	}
}
impl<T: Send + 'static> GroupIcon<T> {
	/// Waits for `input`, then runs `prepare` on it away from the UI thread.
	fn run<I: Send + 'static>(
		&mut self,
		scope: Scope,
		runtime: &tokio::runtime::Handle,
		context: &egui::Context,
		input: impl Future<Output = Option<I>> + Send + 'static,
		prepare: impl FnOnce(I) -> Result<T, &'static str> + Send + 'static,
	) {
		let (send, result) = mpsc::sync_channel(1);
		let cancelled = Arc::new(AtomicBool::new(false));
		let flag = cancelled.clone();
		let context = context.clone();
		runtime.spawn(async move {
			let result = match input.await {
				Some(input) if !flag.load(Ordering::Acquire) => {
					let decode_flag = flag.clone();
					tokio::task::spawn_blocking(move || {
						if decode_flag.load(Ordering::Acquire) {
							Ok(None)
						} else {
							prepare(input).map(Some)
						}
					})
					.await
					.unwrap_or(Err("Image preparation interrupted; choose it again"))
				}
				_ => Ok(None),
			};
			let _ = send.send(if flag.load(Ordering::Acquire) {
				Ok(None)
			} else {
				result
			});
			context.request_repaint();
		});
		self.choosing = Some(Choosing {
			scope,
			result,
			cancelled,
		});
	}
}
impl<T> GroupIcon<T> {
	fn check_idle(&self) -> Result<(), &'static str> {
		if self.choosing.is_some() {
			return Err("Close the previous image picker first");
		}
		Ok(())
	}
	pub fn cancel(&self) {
		if let Some(choosing) = &self.choosing {
			choosing.cancelled.store(true, Ordering::Release);
		}
	}
	pub(crate) fn poll_scoped(
		&mut self,
		generation: u64,
		valid: impl FnOnce(Id) -> bool,
	) -> Option<(Scope, Selected<T>)> {
		let choosing = self.choosing.as_ref()?;
		if choosing.scope.0 != generation || !valid(choosing.scope.1) {
			self.cancel();
		}
		let result = match choosing.result.try_recv() {
			Ok(result) => result,
			Err(mpsc::TryRecvError::Empty) => return None,
			Err(mpsc::TryRecvError::Disconnected) => {
				Err("Image preparation interrupted; choose it again")
			}
		};
		let choosing = self.choosing.take()?;
		(!choosing.cancelled.load(Ordering::Acquire)).then_some((choosing.scope, result))
	}
}
impl<T> Drop for GroupIcon<T> {
	fn drop(&mut self) {
		self.cancel();
	}
}

fn read(path: &Path, output_edge: u32) -> Result<(String, egui::ColorImage), &'static str> {
	decode(&read_file(path)?, output_edge)
}

fn read_file(path: &Path) -> Result<Vec<u8>, &'static str> {
	let metadata =
		std::fs::symlink_metadata(path).map_err(|_| "Could not open the chosen image")?;
	if !metadata.is_file() || metadata.file_type().is_symlink() {
		return Err("Choose a regular image file");
	}
	if metadata.len() == 0 || metadata.len() > MAX_INPUT as u64 {
		return Err("Choose an image up to 8 MB");
	}
	let file = std::fs::File::open(path).map_err(|_| "Could not open the chosen image")?;
	let mut bytes = Vec::with_capacity(metadata.len() as usize);
	file.take(MAX_INPUT as u64 + 1)
		.read_to_end(&mut bytes)
		.map_err(|_| "Could not read the chosen image")?;
	Ok(bytes)
}

/// Prepares a chosen picture for framing. The file's own bytes are kept instead of the decoded
/// pixels, which can be eight times larger, and [`crop`] decodes them again.
fn framing_source(bytes: Vec<u8>) -> Result<CropSource, &'static str> {
	let image = decode_pixels(&bytes)?;
	let size = [image.width(), image.height()];
	let preview = if size[0].max(size[1]) > FRAMING_EDGE {
		image.thumbnail(FRAMING_EDGE, FRAMING_EDGE)
	} else {
		image
	};
	Ok(CropSource {
		bytes: bytes.into(),
		size,
		preview: preview_pixels(preview),
	})
}

/// Encodes the framed part of a picture exactly like an unframed icon.
fn crop(
	bytes: &[u8],
	crop: Crop,
	output_edge: u32,
) -> Result<(String, egui::ColorImage), &'static str> {
	let image = decode_pixels(bytes)?;
	if !crop.fits([image.width(), image.height()]) {
		return Err("Could not prepare the icon");
	}
	icon(encode_png(
		&image,
		[crop.x, crop.y, crop.edge, crop.edge],
		output_edge,
		MAX_ICON_PNG,
	)?)
}

fn decode(bytes: &[u8], output_edge: u32) -> Result<(String, egui::ColorImage), &'static str> {
	decode_image(bytes, output_edge, true)
}

pub(crate) fn decode_image(
	bytes: &[u8],
	output_edge: u32,
	square: bool,
) -> Result<(String, egui::ColorImage), &'static str> {
	icon(decode_png(bytes, output_edge, square, MAX_ICON_PNG)?)
}

fn icon(
	(png, preview): (Vec<u8>, egui::ColorImage),
) -> Result<(String, egui::ColorImage), &'static str> {
	let uri = discord_protocol::group_actions::icon_data_uri(&png)
		.ok_or("Prepared icon exceeds 256 KB; choose a simpler image")?;
	Ok((uri, preview))
}

pub(crate) fn decode_png(
	bytes: &[u8],
	output_edge: u32,
	square: bool,
	max_output: usize,
) -> Result<(Vec<u8>, egui::ColorImage), &'static str> {
	let image = decode_pixels(bytes)?;
	let size = [image.width(), image.height()];
	let region = if square {
		let Crop { x, y, edge } = Crop::centered(size);
		[x, y, edge, edge]
	} else {
		[0, 0, size[0], size[1]]
	};
	encode_png(&image, region, output_edge, max_output)
}

fn decode_pixels(bytes: &[u8]) -> Result<image::DynamicImage, &'static str> {
	if bytes.len() > MAX_INPUT {
		return Err("Choose an image up to 8 MB");
	}
	let mut reader = image::ImageReader::new(Cursor::new(bytes))
		.with_guessed_format()
		.map_err(|_| "Choose a PNG, JPEG, GIF or WebP image")?;
	let mut limits = image::Limits::default();
	limits.max_image_width = Some(4096);
	limits.max_image_height = Some(4096);
	limits.max_alloc = Some(64 * 1024 * 1024);
	reader.limits(limits);
	reader
		.decode()
		.map_err(|_| "Image is unsupported or too large; use at most 4096 × 4096 pixels")
}

/// Shrinks one region of `image`, given as x, y, width and height, and encodes it.
fn encode_png(
	image: &image::DynamicImage,
	[x, y, width, height]: [u32; 4],
	output_edge: u32,
	max_output: usize,
) -> Result<(Vec<u8>, egui::ColorImage), &'static str> {
	let crop = image.view(x, y, width, height);
	let image = image::DynamicImage::ImageRgba8(image::imageops::thumbnail(
		&*crop,
		crop.width().min(output_edge.clamp(1, 512)),
		crop.height().min(output_edge.clamp(1, 512)),
	));
	let mut png = Cursor::new(Vec::new());
	image
		.write_to(&mut png, image::ImageFormat::Png)
		.map_err(|_| "Could not prepare the icon")?;
	if png.get_ref().len() > max_output {
		return Err("Prepared image is too large; choose a simpler image");
	}
	Ok((png.into_inner(), preview_pixels(image)))
}

fn preview_pixels(image: image::DynamicImage) -> egui::ColorImage {
	let pixels = image.into_rgba8();
	egui::ColorImage::from_rgba_unmultiplied(
		[pixels.width() as usize, pixels.height() as usize],
		pixels.as_raw(),
	)
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn icon_decode_is_square_bounded_and_rejects_invalid_input() {
		let mut png = Cursor::new(Vec::new());
		image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
			512,
			320,
			image::Rgba([255, 0, 0, 255]),
		))
		.write_to(&mut png, image::ImageFormat::Png)
		.unwrap();
		let (uri, preview) = decode(png.get_ref(), 256).unwrap();
		assert_eq!(preview.resolution(), [256, 256]);
		assert!(uri.starts_with("data:image/png;base64,"));
		assert!(decode(b"invalid", 256).is_err());
		assert!(decode(&vec![0; MAX_INPUT + 1], 256).is_err());
		png = Cursor::new(Vec::new());
		image::DynamicImage::new_rgba8(4097, 1)
			.write_to(&mut png, image::ImageFormat::Png)
			.unwrap();
		assert!(decode(png.get_ref(), 256).is_err());
	}
	#[test]
	fn framed_crop_encodes_only_the_chosen_pixels() {
		// Left to right: a red, a clear and a blue square, each 64 pixels wide.
		let colors = [[255, 0, 0, 255], [0, 0, 0, 0], [0, 0, 255, 255]];
		let mut png = Cursor::new(Vec::new());
		image::DynamicImage::ImageRgba8(image::RgbaImage::from_fn(192, 64, |x, _| {
			image::Rgba(colors[x as usize / 64])
		}))
		.write_to(&mut png, image::ImageFormat::Png)
		.unwrap();
		let source = framing_source(png.into_inner()).unwrap();
		assert_eq!(source.size, [192, 64]);
		for (x, [r, g, b, a]) in [0, 64, 128].into_iter().zip(colors) {
			let (_, preview) = crop(&source.bytes, Crop { x, y: 0, edge: 64 }, 256).unwrap();
			// Smaller than the output size, so it is not enlarged.
			assert_eq!(preview.resolution(), [64, 64]);
			let expected = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
			assert!(preview.pixels().iter().all(|pixel| *pixel == expected));
		}
		// The untouched framing must stay identical to the crop every other icon gets.
		assert_eq!(
			crop(&source.bytes, Crop::centered(source.size), 256)
				.unwrap()
				.0,
			decode(&source.bytes, 256).unwrap().0
		);
		let outside = Crop {
			x: 129,
			y: 0,
			edge: 64,
		};
		assert!(crop(&source.bytes, outside, 256).is_err());
	}
	#[test]
	fn framing_keeps_the_real_size_of_a_large_picture_and_the_decode_limits() {
		let encode = |width, height| {
			let mut png = Cursor::new(Vec::new());
			image::DynamicImage::new_rgb8(width, height)
				.write_to(&mut png, image::ImageFormat::Png)
				.unwrap();
			png.into_inner()
		};
		let source = framing_source(encode(2048, 512)).unwrap();
		assert_eq!(source.size, [2048, 512]);
		assert_eq!(source.preview.resolution(), [1024, 256]);
		let oversized = encode(4097, 1);
		assert!(framing_source(oversized.clone()).is_err());
		let first = Crop {
			x: 0,
			y: 0,
			edge: 1,
		};
		assert!(crop(&oversized, first, 256).is_err());
		assert!(framing_source(vec![0; MAX_INPUT + 1]).is_err());
	}
	#[test]
	fn stale_picker_retains_single_slot_until_completion_and_discards_result() {
		let (send, result) = mpsc::sync_channel(1);
		let mut picker = GroupIcon {
			choosing: Some(Choosing {
				scope: (1, Id(1), 1),
				result,
				cancelled: Arc::new(AtomicBool::new(false)),
			}),
		};
		let state = client_core::State::default();
		assert!(picker.poll(&state).is_none());
		assert!(
			picker
				.choosing
				.as_ref()
				.unwrap()
				.cancelled
				.load(Ordering::Acquire)
		);
		send.send(Err("old result")).unwrap();
		assert!(picker.poll(&state).is_none());
		assert!(picker.choosing.is_none());
		let mut state = test_support::chat_demo_state();
		let mut group = state.channels[0].clone();
		group.id = Id(987);
		group.guild = None;
		group.kind = 3;
		state.channels.push(group);
		state.invalidate_navigation();
		let scope = (state.generation, Id(987), 2);
		let (send, result) = mpsc::sync_channel(1);
		picker.choosing = Some(Choosing {
			scope,
			result,
			cancelled: Arc::new(AtomicBool::new(false)),
		});
		send.send(Ok(None)).unwrap();
		let (received_scope, result) = picker.poll(&state).unwrap();
		assert_eq!(received_scope, scope);
		assert!(result.unwrap().is_none());
	}
}
