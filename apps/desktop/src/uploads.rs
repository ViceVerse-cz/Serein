//! One bounded attachment batch selection or upload; paths never enter UI state or diagnostics.
use client_core::Command;
use discord_api::upload::{Source, Status};
use eframe::egui;
use model::Id;
use std::sync::{
	Arc,
	atomic::{AtomicBool, AtomicUsize, Ordering},
	mpsc,
};
use tokio::sync::watch;

pub struct UploadRequest {
	pub command: Command,
	pub source: Vec<Source>,
	pub progress: watch::Sender<Status>,
	pub cancel: watch::Sender<bool>,
}

type Selected = (Source, Option<egui::ColorImage>);
/// One full-size decode of a staged image: its key, the result channel, and the flag that drops
/// the result once the viewer closes.
type Viewing = (
	u64,
	mpsc::Receiver<Option<Arc<egui::ColorImage>>>,
	Arc<AtomicBool>,
);
/// Held by the running viewer decode; ending it frees the slot and wakes the viewer.
struct ViewSlot(Arc<AtomicBool>, egui::Context);
impl Drop for ViewSlot {
	fn drop(&mut self) {
		self.0.store(false, Ordering::Release);
		self.1.request_repaint();
	}
}
struct Choosing {
	result: mpsc::Receiver<Result<Option<Vec<Selected>>, &'static str>>,
	cancelled: Arc<AtomicBool>,
	/// Files this selection is preparing; zero while a native picker is still open.
	files: Arc<AtomicUsize>,
}
/// One chosen file with its composer thumbnail; `key` survives removals while a thumbnail
/// is still decoding for it.
struct Chosen {
	key: u64,
	source: Source,
	preview: Option<Arc<egui::ColorImage>>,
}
/// Longest edge of the composer thumbnail; the full decode stays bounded by `image::Limits`.
const PREVIEW_EDGE: u32 = 320;
/// Longest edge of the full-size preview of one staged image, decoded only while it is shown.
/// It matches the decode limit, so only `PREVIEW_ALLOC` and the GPU's texture side shrink it.
const VIEW_EDGE: u32 = 8192;
const PREVIEW_ALLOC: u64 = 64 * 1024 * 1024;
/// Largest file read whole for a composer thumbnail; larger selections keep the generic card
/// instead of loading up to the upload limit (and a second copy) just to draw 320 px.
const PREVIEW_SOURCE_BYTES: u64 = PREVIEW_ALLOC;
/// Longest a full-size viewer waits for its file. A stalled path must not hold the single
/// viewer slot after the viewer closes, or the next staged image never starts decoding.
const VIEW_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// At most this many viewer reads run at once. A stalled read keeps its permit until the
/// blocking read itself returns, not until the viewer stops waiting for it.
static VIEW_READS: std::sync::LazyLock<tokio::sync::Semaphore> =
	std::sync::LazyLock::new(|| tokio::sync::Semaphore::new(2));
const SHARE_BYTES: usize = 8 * 1024 * 1024;
/// Conversations left with staged files that keep them for the next visit.
const PARKED_CONVERSATIONS: usize = 8;
/// In-memory bytes (pasted data and thumbnails) all parked selections may keep together.
const PARKED_BYTES: u64 = 64 * 1024 * 1024;
const EMOJI_EDGE: u32 = model::ImageShare::EMOJI_EDGE;
const STICKER_EDGE: u32 = 320;
const ARTWORK_FRAMES: usize = 240;

fn apng_delay(delay: image::Delay) -> (u16, u16) {
	let (numerator, denominator) = delay.numer_denom_ms();
	let (mut numerator, mut denominator) = (u64::from(numerator), u64::from(denominator) * 1000);
	let (mut a, mut b) = (numerator, denominator);
	while b != 0 {
		(a, b) = (b, a % b);
	}
	numerator /= a.max(1);
	denominator /= a.max(1);
	while numerator > u64::from(u16::MAX) || denominator > u64::from(u16::MAX) {
		numerator = numerator.div_ceil(2);
		denominator = denominator.div_ceil(2);
	}
	(numerator as u16, denominator.max(1) as u16)
}

fn image_share_source(
	asset: model::ImageShare,
) -> Option<(String, String, image::ImageFormat, image::ImageFormat)> {
	use model::ImageShare;
	let (id, kind, source_extension, output_extension) = match asset {
		ImageShare::Emoji { id, animated } => {
			let extension = if animated { "gif" } else { "png" };
			(id, "emoji", extension, extension)
		}
		ImageShare::Sticker {
			id,
			format_type: 1 | 3,
		} => (id, "sticker", "png", "png"),
		ImageShare::Sticker { id, format_type: 2 } => (id, "sticker", "png", "gif"),
		ImageShare::Sticker { id, format_type: 4 } => (id, "sticker", "gif", "gif"),
		_ => return None,
	};
	let format = |extension| {
		if extension == "gif" {
			image::ImageFormat::Gif
		} else {
			image::ImageFormat::Png
		}
	};
	Some((
		asset.url()?,
		format!("{kind}-{id}.{output_extension}"),
		format(source_extension),
		format(output_extension),
	))
}

async fn download_image_share(url: &str, cancelled: &AtomicBool) -> Result<Vec<u8>, &'static str> {
	let client = client_core::fingerprint::client_builder()
		.https_only(true)
		.redirect(wreq::redirect::Policy::none())
		.timeout(std::time::Duration::from_secs(15))
		.connect_timeout(std::time::Duration::from_secs(5))
		.build()
		.map_err(|_| "Could not prepare image download")?;
	if cancelled.load(Ordering::Acquire) {
		return Err("Image selection cancelled");
	}
	let response = client
		.get(url)
		.send()
		.await
		.map_err(|_| "Could not download this image")?;
	if !response.status().is_success()
		|| response
			.content_length()
			.is_some_and(|size| size > SHARE_BYTES as u64)
	{
		return Err("Image unavailable or larger than 8 MiB");
	}
	let mut bytes = Vec::with_capacity(
		response
			.content_length()
			.unwrap_or(4096)
			.min(SHARE_BYTES as u64) as usize,
	);
	let mut response_body = std::pin::pin!(response.bytes_stream());
	while let Some(chunk) = futures_util::StreamExt::next(&mut response_body)
		.await
		.transpose()
		.map_err(|_| "Image download interrupted")?
	{
		if cancelled.load(Ordering::Acquire) {
			return Err("Image selection cancelled");
		}
		if chunk.len() > SHARE_BYTES - bytes.len() {
			return Err("Image is larger than 8 MiB");
		}
		bytes.extend_from_slice(&chunk);
	}
	Ok(bytes)
}

fn synthetic_share(format: image::ImageFormat) -> Result<Vec<u8>, &'static str> {
	#[cfg(any(test, feature = "demo"))]
	{
		let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
			32,
			32,
			image::Rgba([103, 192, 177, 255]),
		));
		let mut bytes = std::io::Cursor::new(Vec::new());
		image
			.write_to(&mut bytes, format)
			.map_err(|_| "Could not prepare synthetic image")?;
		Ok(bytes.into_inner())
	}
	#[cfg(not(any(test, feature = "demo")))]
	{
		let _ = format;
		Err("Synthetic image sharing requires a demo build")
	}
}
fn compact_artwork(
	bytes: &[u8],
	format: image::ImageFormat,
	output_format: image::ImageFormat,
	edge: u32,
	cancelled: &AtomicBool,
) -> Result<Vec<u8>, &'static str> {
	use image::{AnimationDecoder, ImageDecoder};
	let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes));
	reader.set_format(format);
	let mut limits = image::Limits::default();
	limits.max_image_width = Some(4096);
	limits.max_image_height = Some(4096);
	limits.max_alloc = Some(PREVIEW_ALLOC);
	reader.limits(limits.clone());
	let (width, height) = reader
		.into_dimensions()
		.map_err(|_| "Could not inspect this artwork safely")?;
	if format == output_format && width <= edge && height <= edge {
		return Ok(bytes.to_vec());
	}
	let resize = |frames: image::Frames<'_>| -> Result<Vec<image::Frame>, &'static str> {
		let started = std::time::Instant::now();
		let mut resized = Vec::new();
		let mut retained_bytes = 0;
		for (index, frame) in frames.enumerate() {
			if cancelled.load(Ordering::Acquire)
				|| index == ARTWORK_FRAMES
				|| started.elapsed() > std::time::Duration::from_secs(3)
			{
				return Err("Artwork animation is too large to prepare safely");
			}
			let frame = frame.map_err(|_| "Could not decode this artwork safely")?;
			let delay = frame.delay();
			let pixels = frame.into_buffer();
			let pixels = if width.max(height) > edge {
				image::DynamicImage::ImageRgba8(pixels)
					.thumbnail(edge, edge)
					.into_rgba8()
			} else {
				pixels
			};
			retained_bytes += pixels.as_raw().len() as u64;
			if retained_bytes > PREVIEW_ALLOC {
				return Err("Artwork animation is too large to prepare safely");
			}
			resized.push(image::Frame::from_parts(pixels, 0, 0, delay));
		}
		(!resized.is_empty())
			.then_some(resized)
			.ok_or("Artwork animation has no frames")
	};
	let mut output = Vec::new();
	match (format, output_format) {
		(image::ImageFormat::Gif, image::ImageFormat::Gif) => {
			let mut decoder = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes))
				.map_err(|_| "Could not decode this artwork safely")?;
			decoder
				.set_limits(limits)
				.map_err(|_| "Artwork animation is too large to prepare safely")?;
			let frames = resize(decoder.into_frames())?;
			let mut encoder = image::codecs::gif::GifEncoder::new(&mut output);
			encoder
				.set_repeat(image::codecs::gif::Repeat::Infinite)
				.and_then(|()| encoder.encode_frames(frames))
				.map_err(|_| "Could not resize this artwork")?;
		}
		(image::ImageFormat::Png, image::ImageFormat::Gif) => {
			let mut decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(bytes))
				.map_err(|_| "Could not decode this artwork safely")?;
			decoder
				.set_limits(limits)
				.map_err(|_| "Artwork animation is too large to prepare safely")?;
			let frames = if decoder
				.is_apng()
				.map_err(|_| "Could not inspect this artwork safely")?
			{
				resize(
					decoder
						.apng()
						.map_err(|_| "Could not decode this artwork safely")?
						.into_frames(),
				)?
			} else {
				vec![image::Frame::new(
					image::DynamicImage::from_decoder(decoder)
						.map_err(|_| "Could not decode this artwork safely")?
						.thumbnail(edge.min(width), edge.min(height))
						.into_rgba8(),
				)]
			};
			let mut encoder = image::codecs::gif::GifEncoder::new(&mut output);
			encoder
				.set_repeat(image::codecs::gif::Repeat::Infinite)
				.and_then(|()| encoder.encode_frames(frames))
				.map_err(|_| "Could not resize this artwork")?;
		}
		(image::ImageFormat::Png, image::ImageFormat::Png) => {
			let mut decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(bytes))
				.map_err(|_| "Could not decode this artwork safely")?;
			decoder
				.set_limits(limits)
				.map_err(|_| "Artwork animation is too large to prepare safely")?;
			if decoder
				.is_apng()
				.map_err(|_| "Could not inspect this artwork safely")?
			{
				let frames = resize(
					decoder
						.apng()
						.map_err(|_| "Could not decode this artwork safely")?
						.into_frames(),
				)?;
				let (width, height) = frames[0].buffer().dimensions();
				let mut encoder = png::Encoder::new(&mut output, width, height);
				encoder.set_color(png::ColorType::Rgba);
				encoder.set_depth(png::BitDepth::Eight);
				encoder
					.set_animated(frames.len() as u32, 0)
					.map_err(|_| "Could not resize this artwork")?;
				let mut writer = encoder
					.write_header()
					.map_err(|_| "Could not resize this artwork")?;
				for frame in frames {
					let (numerator, denominator) = apng_delay(frame.delay());
					writer
						.set_frame_delay(numerator, denominator)
						.and_then(|()| writer.write_image_data(frame.buffer().as_raw()))
						.map_err(|_| "Could not resize this artwork")?;
				}
				writer
					.finish()
					.map_err(|_| "Could not resize this artwork")?;
			} else {
				let image = image::DynamicImage::from_decoder(decoder)
					.map_err(|_| "Could not decode this artwork safely")?
					.thumbnail(edge, edge);
				image
					.write_to(&mut std::io::Cursor::new(&mut output), format)
					.map_err(|_| "Could not resize this artwork")?;
			}
		}
		_ => return Err("Unsupported artwork image format"),
	}
	if output.is_empty() || output.len() > SHARE_BYTES {
		return Err("Resized artwork is larger than 8 MiB");
	}
	Ok(output)
}
/// Ten random lowercase letters and digits for an anonymised file name.
fn random_stem() -> String {
	const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
	let mut random = [0u8; 10];
	if getrandom::fill(&mut random).is_err() {
		// Without system randomness the name still must not reveal the original.
		return "attachment".into();
	}
	random
		.iter()
		.map(|byte| char::from(ALPHABET[usize::from(*byte) % ALPHABET.len()]))
		.collect()
}
fn previewable(filename: &str) -> bool {
	filename.rsplit_once('.').is_some_and(|(_, extension)| {
		matches!(
			extension.to_ascii_lowercase().as_str(),
			"png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "heif"
		)
	})
}
/// Downscaled pixels for the composer card, decoded on a blocking worker, never in a frame.
async fn preview(source: &Source) -> Option<egui::ColorImage> {
	if !previewable(source.filename()) {
		return None;
	}
	let bytes = source.preview_bytes(PREVIEW_SOURCE_BYTES).await?;
	tokio::task::spawn_blocking(move || decode_preview(&bytes, PREVIEW_EDGE))
		.await
		.ok()
		.flatten()
}
/// Pixels of one staged image for the full-size viewer, at most `edge` per side and never
/// enlarged; only requested while it is open. A closed viewer stops before the read and decode.
async fn view(source: &Source, edge: u32, cancelled: &Arc<AtomicBool>) -> Option<egui::ColorImage> {
	if !previewable(source.filename()) || cancelled.load(Ordering::Acquire) {
		return None;
	}
	let bytes = tokio::time::timeout(VIEW_READ_TIMEOUT, async {
		let permit = VIEW_READS.acquire().await.ok()?;
		source
			.preview_bytes_holding(PREVIEW_SOURCE_BYTES, permit)
			.await
	})
	.await
	.ok()??;
	if cancelled.load(Ordering::Acquire) {
		return None;
	}
	let cancelled = cancelled.clone();
	tokio::task::spawn_blocking(move || {
		if cancelled.load(Ordering::Acquire) {
			return None;
		}
		let image = decode_image(&bytes, edge)?;
		// The RGBA copy stays within `PREVIEW_ALLOC` too, whatever the source's channels.
		let (width, height) = (u64::from(image.width()), u64::from(image.height()));
		let budget = PREVIEW_ALLOC / 4;
		let edge = if width * height > budget {
			let scale = (budget as f64 / (width * height) as f64).sqrt();
			edge.min((width.max(height) as f64 * scale) as u32)
		} else {
			edge
		};
		let image = if image.width() > edge || image.height() > edge {
			image.thumbnail(edge, edge)
		} else {
			image
		};
		Some(color_image(&image.into_rgba8()))
	})
	.await
	.ok()
	.flatten()
}
fn decode_preview(bytes: &[u8], edge: u32) -> Option<egui::ColorImage> {
	Some(color_image(
		&decode_image(bytes, edge)?
			.thumbnail(edge, edge)
			.into_rgba8(),
	))
}
fn color_image(image: &image::RgbaImage) -> egui::ColorImage {
	egui::ColorImage::from_rgba_unmultiplied(
		[image.width() as usize, image.height() as usize],
		image.as_raw(),
	)
}
/// Bounded decode; HEIC already arrives at most `edge` per side.
fn decode_image(bytes: &[u8], edge: u32) -> Option<image::DynamicImage> {
	if platform::heic::is_heic(bytes) {
		let (width, height, rgba) = platform::heic::decode(bytes, 8192, PREVIEW_ALLOC, edge)?;
		return Some(image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(
			width, height, rgba,
		)?));
	}
	let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
		.with_guessed_format()
		.ok()?;
	let mut limits = image::Limits::default();
	limits.max_image_width = Some(8192);
	limits.max_image_height = Some(8192);
	limits.max_alloc = Some(PREVIEW_ALLOC);
	reader.limits(limits);
	reader.decode().ok()
}
/// Files staged in a conversation the user navigated away from, restored only to its scope.
struct Parked {
	scope: (u64, Id),
	selected: Vec<Chosen>,
	previewing: Vec<(u64, mpsc::Receiver<Option<egui::ColorImage>>)>,
}
impl Parked {
	/// Session memory this selection keeps; a still-decoding thumbnail counts at its largest.
	fn bytes(&self) -> u64 {
		let thumbnail = |image: &egui::ColorImage| image.pixels().len() as u64 * 4;
		self.selected
			.iter()
			.map(|chosen| {
				chosen.source.resident_bytes() + chosen.preview.as_deref().map_or(0, thumbnail)
			})
			.sum::<u64>()
			+ self.previewing.len() as u64 * u64::from(PREVIEW_EDGE * PREVIEW_EDGE * 4)
	}
}
struct Uploading {
	progress: watch::Receiver<Status>,
	cancel: watch::Sender<bool>,
	cancelling: bool,
	/// The pending message this upload sends, when it is a message.
	nonce: Option<String>,
	/// The session and channel the files were sent from.
	scope: (u64, Id),
}
struct ExternalUploading {
	result: mpsc::Receiver<Result<String, model::public_upload::Error>>,
	progress: watch::Receiver<Status>,
	cancel: watch::Sender<bool>,
	generation: u64,
	key: Option<u64>,
}
#[derive(Default)]
pub struct Uploads {
	/// Rename files to random names as they are attached (`anonymous_upload_names`).
	pub anonymise_names: bool,
	external: Option<ExternalUploading>,
	public_result: Option<Result<String, model::public_upload::Error>>,
	image_draft: Option<String>,
	scope: Option<(u64, Id)>,
	selected: Vec<Chosen>,
	next_key: u64,
	/// Thumbnails still decoding for pasted files, by `Chosen::key`; at most `MAX_FILES`.
	previewing: Vec<(u64, mpsc::Receiver<Option<egui::ColorImage>>)>,
	/// The one staged image the full-size viewer is waiting for, by `Chosen::key`, with the
	/// flag that drops its result once the viewer closes.
	view: Option<Viewing>,
	/// Its decoded pixels, or `None` once decoding showed they cannot be produced.
	view_image: Option<(u64, Option<Arc<egui::ColorImage>>)>,
	/// Set while a viewer decode runs, cancelled or not, so reopening never stacks a second.
	view_busy: Arc<AtomicBool>,
	/// At most two attempts per file while the viewer stays open.
	view_attempts: Option<(u64, u8)>,
	/// Selections still being inspected and decoded; at most `MAX_FILES`. Later selections
	/// join the composer while earlier ones (or the previous message's upload) still run.
	choosing: Vec<Choosing>,
	/// Oldest first; at most `PARKED_CONVERSATIONS` selections and `PARKED_BYTES` in memory.
	parked: Vec<Parked>,
	uploading: Option<Uploading>,
	/// Progress of the batch in flight, and only ever a running state: terminal failures
	/// leave through `notice`, so nothing here outlives the work it describes.
	last: Option<Status>,
	/// One problem, announced once. Drained by the caller into a toast.
	notice: Option<&'static str>,
}
impl Uploads {
	#[allow(clippy::too_many_arguments)]
	pub fn start_external(
		&mut self,
		index: usize,
		key: Option<u64>,
		generation: u64,
		channel: Id,
		filename: &str,
		bytes: u64,
		host: model::public_upload::Host,
		runtime: &tokio::runtime::Handle,
		context: &egui::Context,
		demo: bool,
	) -> Result<(), model::public_upload::Error> {
		if self.busy() {
			return Err(model::public_upload::Error::Busy);
		}
		if !demo && self.scope != Some((generation, channel)) {
			return Err(model::public_upload::Error::ConversationChanged);
		}
		let chosen = self.selected.get(index);
		if !demo && (key.is_none() || chosen.map(|chosen| chosen.key) != key) {
			return Err(model::public_upload::Error::SelectionChanged);
		}
		if chosen.is_some_and(|chosen| {
			chosen.source.filename() != filename || chosen.source.size() != bytes
		}) {
			return Err(model::public_upload::Error::SelectionChanged);
		}
		let key = chosen.map(|chosen| chosen.key);
		let source = chosen.map(|chosen| chosen.source.clone());
		if !demo && source.is_none() {
			return Err(model::public_upload::Error::MissingSelection);
		}
		let (updates, progress) = watch::channel(Status::Preparing);
		let (cancel, cancelled) = watch::channel(false);
		let (send, result) = mpsc::sync_channel(1);
		let context = context.clone();
		runtime.spawn(async move {
			let result = if demo {
				Ok(format!("{}offline-preview.png", host.link_prefix()))
			} else if let Some(source) = source {
				discord_api::upload::external::upload(host, source, updates, cancelled).await
			} else {
				Err(model::public_upload::Error::MissingSelection)
			};
			let _ = send.send(result);
			context.request_repaint();
		});
		self.external = Some(ExternalUploading {
			result,
			progress,
			cancel,
			generation,
			key,
		});
		Ok(())
	}
	pub fn selection_keys(&self) -> Vec<u64> {
		self.selected.iter().map(|chosen| chosen.key).collect()
	}
	pub fn spoilers(&self) -> Vec<bool> {
		self.selected
			.iter()
			.map(|chosen| chosen.source.spoiler())
			.collect()
	}
	pub fn set_spoiler(&mut self, key: u64, spoiler: bool) {
		// A message already sent holds no staged file, so its transfer never blocks editing.
		if !self.busy_apart_from_transfer()
			&& let Some(chosen) = self.selected.iter_mut().find(|chosen| chosen.key == key)
		{
			chosen.source.set_spoiler(spoiler);
		}
	}
	pub fn public_selection_key(&self, index: usize) -> Option<u64> {
		self.selected.get(index).map(|chosen| chosen.key)
	}
	/// Starts the full-size decode of one staged image; a repeat for the same file is free.
	pub fn request_view(
		&mut self,
		index: usize,
		runtime: &tokio::runtime::Handle,
		context: &egui::Context,
	) {
		let Some(chosen) = self.selected.get(index) else {
			return;
		};
		let key = chosen.key;
		let retry = self
			.view_image
			.as_ref()
			.is_some_and(|(current, image)| *current == key && image.is_none())
			&& self
				.view_attempts
				.is_some_and(|(current, attempts)| current == key && attempts < 2);
		if retry {
			self.view_image = None;
		}
		let showing = self
			.view_image
			.as_ref()
			.is_some_and(|(current, _)| *current == key)
			|| self
				.view
				.as_ref()
				.is_some_and(|(current, ..)| *current == key);
		if showing {
			return;
		}
		// A decode that is still running for another file drops its result and stops there.
		if let Some((_, _, cancelled)) = self.view.take() {
			cancelled.store(true, Ordering::Release);
		}
		self.view_image = None;
		// One viewer decode at a time: the blocking decode cannot be interrupted, so a new one
		// waits for the abandoned one, whose end repaints and brings this request back.
		if self.view_busy.swap(true, Ordering::AcqRel) {
			return;
		}
		let attempts = self
			.view_attempts
			.filter(|(current, _)| *current == key)
			.map_or(0, |(_, attempts)| attempts);
		self.view_attempts = Some((key, attempts + 1));
		let slot = ViewSlot(self.view_busy.clone(), context.clone());
		let edge = VIEW_EDGE
			.min(u32::try_from(context.input(|input| input.max_texture_side)).unwrap_or(u32::MAX));
		let source = chosen.source.clone();
		let (send, result) = mpsc::sync_channel(1);
		let cancelled = Arc::new(AtomicBool::new(false));
		let flag = cancelled.clone();
		runtime.spawn(async move {
			let image = view(&source, edge, &flag).await;
			if !flag.load(Ordering::Acquire) {
				let _ = send.send(image.map(Arc::new));
			}
			// Repaint only after delivery, so a frame cannot poll before the result arrives.
			drop(slot);
		});
		self.view = Some((key, result, cancelled));
	}
	/// Drops the decode of a closed viewer; pixels leave with it.
	pub fn cancel_view(&mut self) {
		if let Some((_, _, cancelled)) = self.view.take() {
			cancelled.store(true, Ordering::Release);
		}
		self.view_image = None;
		self.view_attempts = None;
	}
	/// Polls the pending decode and reports the pixels for `index` once they are known.
	pub fn view_image(&mut self, index: usize) -> Option<Option<Arc<egui::ColorImage>>> {
		let key = self.selected.get(index)?.key;
		if let Some((current, receiver, _)) = &self.view
			&& *current == key
			&& let Ok(image) = receiver.try_recv()
		{
			self.view = None;
			self.view_image = Some((key, image));
		}
		self.view_image
			.as_ref()
			.filter(|(current, _)| *current == key)
			.map(|(_, image)| image.clone())
	}
	pub fn take_public_result(&mut self) -> Option<Result<String, model::public_upload::Error>> {
		self.public_result.take()
	}
	pub fn public_progress(&self) -> Option<(u64, u64)> {
		self.external
			.as_ref()
			.and_then(|upload| match *upload.progress.borrow() {
				Status::Uploading { sent, total } => Some((sent, total)),
				_ => None,
			})
	}
	pub fn cancel_public(&mut self) {
		if let Some(upload) = &self.external {
			upload.cancel.send_replace(true);
		}
	}
	/// Explicit Send authorizes one bounded batch; picking artwork only edits the draft.
	#[allow(clippy::too_many_arguments)]
	pub fn start_image_share(
		&mut self,
		generation: u64,
		channel: Id,
		(assets, draft): (Vec<model::ImageShare>, String),
		runtime: &tokio::runtime::Handle,
		context: &egui::Context,
		demo: bool,
	) -> Result<(), &'static str> {
		if self.busy() {
			return Err("Wait for the current attachment operation to finish");
		}
		if !self.selected.is_empty() {
			return Err("Send or remove existing attachments before sending artwork alone");
		}
		if assets.is_empty() || assets.len() > discord_api::upload::MAX_FILES || draft.len() > 8192
		{
			return Err("Send up to 10 emoji or sticker images per message");
		}
		let sources = assets
			.into_iter()
			.map(image_share_source)
			.collect::<Option<Vec<_>>>()
			.ok_or("Unsupported emoji or sticker artwork")?;
		let count = sources.len();
		let cancelled = Arc::new(AtomicBool::new(false));
		let flag = cancelled.clone();
		let (send, result) = mpsc::sync_channel(1);
		let context = context.clone();
		runtime.spawn(async move {
			let result = async {
				let mut selected = Vec::with_capacity(sources.len());
				let mut total = 0;
				for (url, mut filename, format, mut output_format) in sources {
					let bytes = if demo {
						synthetic_share(format)?
					} else {
						download_image_share(&url, &flag).await?
					};
					if flag.load(Ordering::Acquire) {
						return Ok(None);
					}
					let prepare_flag = flag.clone();
					let prepared = tokio::task::spawn_blocking(move || {
						if bytes.is_empty()
							|| bytes.len() > SHARE_BYTES
							|| image::guess_format(&bytes).ok() != Some(format)
						{
							return Err("Unsupported or invalid image data");
						}
						let emoji = filename.starts_with("emoji-");
						// A restored PNG link may no longer have catalog metadata identifying APNG.
						if !emoji
							&& output_format == image::ImageFormat::Png
							&& image::codecs::png::PngDecoder::new(std::io::Cursor::new(&bytes))
								.map_err(|_| "Could not inspect this artwork safely")?
								.is_apng()
								.map_err(|_| "Could not inspect this artwork safely")?
						{
							output_format = image::ImageFormat::Gif;
							filename = filename.replace(".png", ".gif");
						}
						let edge = if emoji { EMOJI_EDGE } else { STICKER_EDGE };
						let bytes =
							compact_artwork(&bytes, format, output_format, edge, &prepare_flag)?;
						let thumbnail = decode_preview(&bytes, PREVIEW_EDGE)
							.ok_or("Could not decode this image safely")?;
						Ok((Source::image_bytes(filename, bytes)?, Some(thumbnail)))
					})
					.await
					.map_err(|_| "Image preparation interrupted")??;
					total += prepared.0.size();
					if total > SHARE_BYTES as u64 {
						return Err("Selected artwork must total at most 8 MiB");
					}
					selected.push(prepared);
				}
				Ok((!flag.load(Ordering::Acquire)).then_some(selected))
			}
			.await;
			let _ = send.send(result);
			context.request_repaint();
		});
		self.scope = Some((generation, channel));
		self.last = None;
		self.choosing.push(Choosing {
			result,
			cancelled,
			files: Arc::new(AtomicUsize::new(count)),
		});
		self.image_draft = Some(draft);
		Ok(())
	}
	pub fn image_send(
		&mut self,
		state: &mut client_core::State,
		can_attach: bool,
	) -> Option<client_core::Command> {
		if !can_attach {
			self.image_draft = None;
		}
		if self.busy() {
			return None;
		}
		let draft = self.image_draft.take()?;
		if self.scope != state.selected.map(|channel| (state.generation, channel))
			|| self.selected.is_empty()
		{
			return None;
		}
		let names: Vec<_> = self
			.selected
			.iter()
			.map(|chosen| chosen.source.filename())
			.collect();
		let command = state.prepare_image_send(&names)?;
		let channel = state.selected?;
		// A newer draft typed during preparation belongs to the next message.
		if state.drafts.get(&channel) == Some(&draft) {
			state.drafts.remove(&channel);
		}
		Some(command)
	}
	pub fn select_pasted(
		&mut self,
		generation: u64,
		channel: Id,
		source: Vec<Source>,
		runtime: &tokio::runtime::Handle,
		context: &egui::Context,
	) -> Result<(), &'static str> {
		if !self.accepting() {
			return Err("Wait for the current attachment operation to finish");
		}
		if self.selected.len() + self.loading() + source.len() > discord_api::upload::MAX_FILES {
			return Err("Attach up to 10 files per message");
		}
		self.admit(&source)?;
		self.scope = Some((generation, channel));
		self.clear_finished_progress();
		for source in source {
			let key = self.push(source, None);
			if previewable(self.selected.last().map_or("", |c| c.source.filename())) {
				let (send, receive) = mpsc::sync_channel(1);
				let context = context.clone();
				let copy = self.selected.last().map(|c| c.source.clone());
				runtime.spawn(async move {
					let thumbnail = match copy {
						Some(source) => preview(&source).await,
						None => None,
					};
					let _ = send.send(thumbnail);
					context.request_repaint();
				});
				self.previewing.push((key, receive));
			}
		}
		Ok(())
	}
	pub fn start_choose(
		&mut self,
		generation: u64,
		channel: Id,
		runtime: &tokio::runtime::Handle,
		context: &egui::Context,
		parent: Arc<winit::window::Window>,
	) -> Result<(), &'static str> {
		// One native picker at a time; loading selections may continue behind it.
		if !self.accepting()
			|| self
				.choosing
				.iter()
				.any(|choosing| choosing.files.load(Ordering::Acquire) == 0)
		{
			return Err("Wait for the current attachment operation to finish");
		}
		// Construct on the native UI thread; await and inspect outside rendering.
		let dialog = platform::save::attachment_source(parent);
		self.start_selection(generation, channel, runtime, context, 0, dialog);
		Ok(())
	}
	pub fn start_choose_single(
		&mut self,
		generation: u64,
		channel: Id,
		runtime: &tokio::runtime::Handle,
		context: &egui::Context,
		parent: Arc<winit::window::Window>,
	) -> Result<(), &'static str> {
		if !self.accepting()
			|| self
				.choosing
				.iter()
				.any(|choosing| choosing.files.load(Ordering::Acquire) == 0)
		{
			return Err("Wait for the current attachment operation to finish");
		}
		let dialog = platform::save::attachment_source_single(parent);
		self.start_selection(generation, channel, runtime, context, 0, dialog);
		Ok(())
	}
	pub fn start_drop(
		&mut self,
		generation: u64,
		channel: Id,
		runtime: &tokio::runtime::Handle,
		context: &egui::Context,
		files: Vec<egui::DroppedFileHandle>,
	) -> Result<(), &'static str> {
		if !self.accepting() {
			return Err("Wait for the current attachment operation to finish");
		}
		if files.is_empty()
			|| files.len() + self.selected.len() + self.loading() > discord_api::upload::MAX_FILES
		{
			return Err("Attach up to 10 files per message");
		}
		let mut paths = Vec::with_capacity(files.len());
		for file in files {
			let path = file.path();
			if !path.is_absolute() || path.as_os_str().as_encoded_bytes().len() > 4096 {
				return Err("Drop a local file with a supported path");
			}
			paths.push(path.to_owned());
		}
		let count = paths.len();
		self.start_selection(generation, channel, runtime, context, count, async move {
			Some(paths)
		});
		Ok(())
	}
	fn start_selection(
		&mut self,
		generation: u64,
		channel: Id,
		runtime: &tokio::runtime::Handle,
		context: &egui::Context,
		known: usize,
		selection: impl std::future::Future<Output = Option<Vec<std::path::PathBuf>>> + Send + 'static,
	) {
		let cancelled = Arc::new(AtomicBool::new(false));
		let flag = cancelled.clone();
		let files = Arc::new(AtomicUsize::new(known));
		let count = files.clone();
		let (send, result) = mpsc::sync_channel(1);
		let context = context.clone();
		runtime.spawn(async move {
			let result = async {
				let path = selection.await;
				if flag.load(Ordering::Acquire) {
					return Ok(None);
				}
				let Some(paths) = path else {
					return Ok(None);
				};
				if paths.is_empty() || paths.len() > discord_api::upload::MAX_FILES {
					return Err("Attach up to 10 files per message");
				}
				count.store(paths.len(), Ordering::Release);
				context.request_repaint();
				let mut selected = Vec::with_capacity(paths.len());
				let mut total = 0;
				for path in paths {
					let source = Source::inspect(path).await?;
					total += source.size();
					if total > discord_api::upload::MAX_TOTAL_BYTES {
						return Err(
							"Attachments must total at most 1 GB; account limits may be lower",
						);
					}
					let thumbnail = preview(&source).await;
					selected.push((source, thumbnail));
				}
				Ok(Some(selected))
			}
			.await;
			let _ = send.send(result);
			context.request_repaint();
		});
		self.scope = Some((generation, channel));
		self.clear_finished_progress();
		self.choosing.push(Choosing {
			result,
			cancelled,
			files,
		});
	}
	/// Composer navigation: parks the files staged in the conversation being left and restores
	/// the destination's, so a selection only ever returns to the scope it was staged in.
	/// A message upload already sent keeps running; a forum post upload, picks and previews are
	/// dropped, and a lost session or account cancels everything. `keep` rejects parked
	/// conversations that are gone or no longer viewable.
	pub fn follow_conversation(
		&mut self,
		generation: u64,
		channel: Option<Id>,
		allowed: bool,
		keep: impl Fn(Id) -> bool,
	) {
		let target = channel.filter(|_| allowed).map(|id| (generation, id));
		// A forum post with files is cancelled on leaving, as before: once created it would
		// pull the user back to the new post. Only a message upload keeps running.
		if self
			.uploading
			.as_ref()
			.is_some_and(|uploading| uploading.nonce.is_none() && Some(uploading.scope) != target)
		{
			self.cancel_transfer();
		}
		if !self.parked.is_empty() {
			self.parked
				.retain(|parked| allowed && parked.scope.0 == generation && keep(parked.scope.1));
		}
		if self.scope == target {
			return;
		}
		// Take the destination's files first so parking the source cannot evict them.
		let restore = target
			.and_then(|target| self.parked.iter().position(|parked| parked.scope == target))
			.map(|index| self.parked.remove(index));
		if let Some(scope) = self.scope {
			if allowed && scope.0 == generation && keep(scope.1) && !self.selected.is_empty() {
				self.park(scope);
			}
			if allowed && scope.0 == generation {
				self.drop_staged();
			} else {
				self.remove();
			}
			self.scope = None;
		}
		if let Some(parked) = restore {
			self.scope = Some(parked.scope);
			self.selected = parked.selected;
			self.previewing = parked.previewing;
		}
	}
	fn park(&mut self, scope: (u64, Id)) {
		let parked = Parked {
			scope,
			selected: std::mem::take(&mut self.selected),
			previewing: std::mem::take(&mut self.previewing),
		};
		if parked.bytes() > PARKED_BYTES {
			self.notice =
				Some("Attachments removed: too large to keep after leaving the conversation");
			return;
		}
		self.parked.retain(|other| other.scope != scope);
		self.parked.push(parked);
		let mut evicted = false;
		while self.parked.len() > PARKED_CONVERSATIONS
			|| self.parked.iter().map(Parked::bytes).sum::<u64>() > PARKED_BYTES
		{
			self.parked.remove(0);
			evicted = true;
		}
		if evicted {
			self.notice = Some("Attachments staged in an earlier conversation were removed");
		}
	}
	/// Drops every parked selection, as when the account session ends.
	pub fn forget_parked(&mut self) {
		self.parked.clear();
	}
	pub fn revalidate_scope(&mut self, generation: u64, channel: Option<Id>, allowed: bool) {
		// A message upload outlives its scope after navigation, so a lost session or gateway
		// cancels it even when nothing is staged.
		if !allowed {
			self.cancel_transfer();
		}
		let Some(scope) = self.scope else {
			return;
		};
		if !allowed || scope.0 != generation {
			self.remove();
		} else if Some(scope.1) != channel {
			self.drop_staged();
		}
	}
	pub fn poll(
		&mut self,
		generation: u64,
		channel: Option<Id>,
		allowed: bool,
		context: &egui::Context,
	) {
		self.revalidate_scope(generation, channel, allowed);
		if let Some(upload) = &self.external {
			let result = match upload.result.try_recv() {
				Ok(result) => Some(result),
				Err(mpsc::TryRecvError::Disconnected) => {
					Some(Err(model::public_upload::Error::Interrupted))
				}
				Err(mpsc::TryRecvError::Empty) => None,
			};
			if let Some(result) = result {
				let upload = self.external.take().unwrap();
				if upload.generation == generation {
					if result.is_ok()
						&& let Some(key) = upload.key
					{
						self.selected.retain(|chosen| chosen.key != key);
						self.previewing
							.retain(|(preview_key, _)| *preview_key != key);
					}
					self.public_result = Some(result);
				}
			}
		}
		// Each selection joins the composer as soon as it is ready; admission rechecks bounds.
		let mut index = 0;
		while let Some(choosing) = self.choosing.get(index) {
			let result = match choosing.result.try_recv() {
				Ok(result) => result,
				Err(mpsc::TryRecvError::Disconnected) => Err("Attachment selection interrupted"),
				Err(mpsc::TryRecvError::Empty) => {
					index += 1;
					continue;
				}
			};
			let cancelled = choosing.cancelled.load(Ordering::Acquire);
			self.choosing.remove(index);
			self.clear_finished_progress();
			if cancelled {
				continue;
			}
			match result {
				Ok(Some(selected)) => {
					let sources: Vec<_> =
						selected.iter().map(|(source, _)| source.clone()).collect();
					match self.admit(&sources) {
						Ok(()) => {
							for (source, thumbnail) in selected {
								self.push(source, thumbnail);
							}
						}
						Err(error) => self.notice = Some(error),
					}
				}
				Ok(None) => {}
				Err(error) => self.notice = Some(error),
			}
		}
		self.previewing
			.retain(|(key, receive)| match receive.try_recv() {
				Ok(thumbnail) => {
					if let Some(chosen) = self.selected.iter_mut().find(|c| c.key == *key) {
						chosen.preview = thumbnail.map(Arc::new);
					}
					false
				}
				Err(mpsc::TryRecvError::Disconnected) => false,
				Err(mpsc::TryRecvError::Empty) => true,
			});
		if let Some(uploading) = &mut self.uploading {
			let status = uploading.progress.borrow_and_update().clone();
			let closed = uploading.progress.has_changed().is_err();
			if closed {
				// A stream that ends mid-flight is a failure to announce, not a state to hold.
				let (reached, problem) = match status {
					Status::Sending => (
						None,
						Some("Message outcome unknown; check the conversation before retrying"),
					),
					Status::Preparing | Status::Uploading { .. } | Status::Verifying
						if uploading.cancelling =>
					{
						(Some(Status::Cancelled), None)
					}
					Status::Preparing | Status::Uploading { .. } | Status::Verifying => {
						(None, Some("Attachment upload interrupted"))
					}
					Status::Failed(error) => (None, Some(error)),
					terminal => (Some(terminal), None),
				};
				self.last = reached;
				if problem.is_some() {
					self.notice = problem;
				}
			} else {
				self.last = Some(status);
			}
			// Cancellation retains this slot until the actual network worker releases its sender.
			if closed {
				self.uploading = None;
			}
		}
		if self.busy() {
			context.request_repaint_after(std::time::Duration::from_millis(100));
		}
	}
	fn push(&mut self, mut source: Source, preview: Option<egui::ColorImage>) -> u64 {
		// Emoji and sticker artwork names are Serein's own, never the user's.
		let artwork = ["emoji-", "sticker-"]
			.iter()
			.any(|prefix| source.filename().starts_with(prefix));
		if self.anonymise_names && !artwork {
			source.anonymise(&random_stem());
		}
		let key = self.next_key;
		self.next_key += 1;
		self.selected.push(Chosen {
			key,
			source,
			preview: preview.map(Arc::new),
		});
		key
	}
	fn admit(&self, sources: &[Source]) -> Result<(), &'static str> {
		if sources.is_empty()
			|| self.selected.len() + sources.len() > discord_api::upload::MAX_FILES
		{
			return Err("Attach up to 10 files per message");
		}
		if self
			.selected
			.iter()
			.map(|chosen| &chosen.source)
			.chain(sources)
			.map(Source::size)
			.sum::<u64>()
			> discord_api::upload::MAX_TOTAL_BYTES
		{
			return Err("Attachments must total at most 1 GB; account limits may be lower");
		}
		Ok(())
	}
	pub fn files(&self) -> Vec<(String, u64)> {
		self.selected
			.iter()
			.map(|c| (c.source.filename().to_owned(), c.source.size()))
			.collect()
	}
	pub fn sync_tray(&self, tray: &mut ui::MessagingUi) {
		tray.attachment_files = self.files();
		tray.attachment = tray.attachment_files.first().cloned();
		tray.attachment_previews = self.previews();
		tray.attachment_keys = self.selection_keys();
		tray.attachment_spoilers = self.spoilers();
	}

	pub fn remove_from_tray(
		&mut self,
		index: usize,
		key: u64,
		tray: &mut ui::MessagingUi,
		demo: bool,
	) {
		if self.selection().is_some()
			|| !demo
				&& !(tray.attachment_keys.is_empty()
					&& tray.attachment_files.len() == tray.attachment_previews.len()
					&& tray.attachment_files.len() == tray.attachment_spoilers.len())
		{
			if self
				.selected
				.get(index)
				.is_some_and(|chosen| chosen.key == key)
			{
				self.remove_at(index);
			}
			if demo {
				self.sync_tray(tray);
			}
			return;
		}

		// Synthetic fixtures can stage files directly in the tray, with or without keys.
		if !tray.attachment_keys.is_empty()
			&& tray.attachment_keys.get(index).copied() != Some(key)
		{
			return;
		}
		if index < tray.attachment_files.len() {
			tray.attachment_files.remove(index);
		}
		if !tray.attachment_keys.is_empty() && index < tray.attachment_keys.len() {
			tray.attachment_keys.remove(index);
		}
		tray.attachment = tray.attachment_files.first().cloned();
		if index < tray.attachment_previews.len() {
			tray.attachment_previews.remove(index);
		}
		if index < tray.attachment_spoilers.len() {
			tray.attachment_spoilers.remove(index);
		}
	}

	pub fn remove_at(&mut self, index: usize) {
		if !self.busy_apart_from_transfer() && index < self.selected.len() {
			let removed = self.selected.remove(index);
			self.previewing.retain(|(key, _)| *key != removed.key);
			self.cancel_view();
		}
	}

	pub fn selection(&self) -> Option<(&str, u64)> {
		self.selected
			.first()
			.map(|c| (c.source.filename(), c.source.size()))
	}
	/// One thumbnail slot per file in `files()` order; non-images and pending decodes are `None`.
	pub fn previews(&self) -> Vec<Option<Arc<egui::ColorImage>>> {
		self.selected.iter().map(|c| c.preview.clone()).collect()
	}
	pub fn busy(&self) -> bool {
		!self.choosing.is_empty() || self.uploading.is_some() || self.external.is_some()
	}
	/// `busy` without the message upload, for a channel other than the one it was sent from.
	pub fn busy_apart_from_transfer(&self) -> bool {
		!self.choosing.is_empty() || self.external.is_some()
	}
	/// Whether another file selection may start. Loading selections and the previous
	/// message's upload do not block it; sending waits for both through `busy`.
	pub fn accepting(&self) -> bool {
		self.external.is_none()
			&& self.image_draft.is_none()
			&& self.choosing.len() < discord_api::upload::MAX_FILES
	}
	/// Files still being inspected or decoded before they join the composer.
	pub fn loading(&self) -> usize {
		self.choosing
			.iter()
			.filter(|choosing| !choosing.cancelled.load(Ordering::Acquire))
			.map(|choosing| choosing.files.load(Ordering::Acquire))
			.sum()
	}
	/// A new selection drops a finished batch's progress, never an upload still in flight.
	fn clear_finished_progress(&mut self) {
		if self.uploading.is_none() {
			self.last = None;
		}
	}
	pub fn has_unsent(&self) -> bool {
		!self.selected.is_empty() || !self.parked.is_empty() || self.busy()
	}
	pub fn transfer_progress(&self) -> (Option<(u64, u64)>, bool) {
		match self.last {
			Some(Status::Uploading { sent, total }) => (Some((sent, total)), false),
			Some(Status::Sending | Status::Finished) => (None, true),
			_ => (None, false),
		}
	}
	/// Takes the pending problem, if any. Progress is not reported here: the timeline's
	/// own pending row carries it, and a toast is for what went wrong, not what is going.
	pub fn take_notice(&mut self) -> Option<&'static str> {
		self.notice.take()
	}
	pub fn remove(&mut self) {
		self.selected.clear();
		self.previewing.clear();
		self.cancel_view();
		self.cancel();
		self.last = None;
	}
	/// Clears staged and loading files but lets a message upload already sent finish, so
	/// leaving a channel never cancels a send the user made there.
	pub fn drop_staged(&mut self) {
		self.selected.clear();
		self.previewing.clear();
		self.cancel_view();
		self.cancel_picks();
		self.clear_finished_progress();
	}
	pub fn cancel(&mut self) {
		self.cancel_picks();
		self.cancel_transfer();
	}
	/// The open channel no longer allows attachments. File picks stop, and so does a forum post
	/// upload, as before. A message upload keeps going: Discord refuses it if the permission is
	/// really gone, and the row fails.
	pub fn attach_denied(&mut self) {
		self.cancel_picks();
		if self
			.uploading
			.as_ref()
			.is_some_and(|uploading| uploading.nonce.is_none())
		{
			self.cancel_transfer();
		}
	}
	/// Cancels public uploads, image drafts and file picks in progress, never the message upload.
	pub fn cancel_picks(&mut self) {
		self.cancel_public();
		self.image_draft = None;
		for choosing in &self.choosing {
			choosing.cancelled.store(true, Ordering::Release);
		}
	}
	/// Cancels only the message upload in flight, keeping files being added for the next one.
	pub fn cancel_transfer(&mut self) {
		if let Some(uploading) = &mut self.uploading {
			uploading.cancelling = true;
			uploading.cancel.send_replace(true);
		}
	}
	pub fn take_source(&mut self, generation: u64, channel: Id) -> Option<Vec<Source>> {
		if self.scope != Some((generation, channel)) || self.busy() {
			return None;
		}
		self.previewing.clear();
		(!self.selected.is_empty()).then(|| {
			std::mem::take(&mut self.selected)
				.into_iter()
				.map(|c| c.source)
				.collect()
		})
	}
	pub fn begin_upload(
		&mut self,
		progress: watch::Receiver<Status>,
		cancel: watch::Sender<bool>,
	) -> Result<(), &'static str> {
		let Some(scope) = self
			.scope
			.filter(|_| !self.busy() && self.selected.is_empty())
		else {
			cancel.send_replace(true);
			return Err("Attachment operation already active or no selection scope");
		};
		self.last = Some(progress.borrow().clone());
		self.uploading = Some(Uploading {
			progress,
			cancel,
			cancelling: false,
			nonce: None,
			scope,
		});
		Ok(())
	}
	/// Names the pending message the upload just begun will send.
	/// Whether an upload (not picker/preview work) is currently running.
	pub fn uploading_now(&self) -> bool {
		self.uploading.is_some()
	}
	/// The interaction nonce this upload belongs to, when known.
	pub fn upload_nonce(&self) -> Option<&str> {
		self.uploading
			.as_ref()
			.and_then(|uploading| uploading.nonce.as_deref())
	}
	/// Whether the upload in flight was sent from a channel other than `selected`. Only the
	/// composer it was sent from waits for it.
	pub fn sent_from_elsewhere(&self, generation: u64, selected: Option<Id>) -> bool {
		self.uploading.as_ref().is_some_and(|uploading| {
			Some(uploading.scope) != selected.map(|channel| (generation, channel))
		})
	}
	pub fn sends(&mut self, nonce: &str) {
		if let Some(uploading) = &mut self.uploading {
			uploading.nonce = Some(nonce.to_owned());
		}
	}
	/// The pending message whose upload is waiting on a user-solved challenge.
	pub fn verifying(&self) -> Option<&str> {
		let uploading = self.uploading.as_ref()?;
		(self.last == Some(Status::Verifying) && !uploading.cancelling)
			.then_some(uploading.nonce.as_deref())?
	}
}
impl Drop for Uploads {
	fn drop(&mut self) {
		self.cancel_view();
		self.cancel();
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn indexed_demo_removal_keeps_the_remaining_tray_entries() {
		let mut uploads = Uploads::default();
		let mut tray = ui::MessagingUi::default();
		let preview = egui::ColorImage::filled([1, 1], egui::Color32::WHITE);
		let key = uploads.push(
			Source::image_bytes("emoji-1.png".into(), vec![1]).unwrap(),
			Some(preview.clone()),
		);
		let second = uploads.push(Source::pasted_text("second".into()).unwrap(), None);
		uploads.set_spoiler(key, true);
		uploads.sync_tray(&mut tray);
		uploads.remove_from_tray(1, second, &mut tray, true);
		assert_eq!(tray.attachment_files, [("emoji-1.png".into(), 1)]);
		assert_eq!(tray.attachment, tray.attachment_files.first().cloned());
		assert_eq!(tray.attachment_keys, [key]);
		assert_eq!(tray.attachment_previews[0].as_deref(), Some(&preview));
		assert_eq!(tray.attachment_spoilers, [true]);
		uploads.remove_from_tray(0, key, &mut tray, true);
		assert!(tray.attachment.is_none() && tray.attachment_keys.is_empty());

		tray.attachment_files = vec![("first.png".into(), 1), ("second.txt".into(), 2)];
		tray.attachment = tray.attachment_files.first().cloned();
		tray.attachment_keys = vec![10, 20];
		tray.attachment_previews = vec![Some(Arc::new(preview.clone())), None];
		tray.attachment_spoilers = vec![true, false];
		uploads.remove_from_tray(1, 20, &mut tray, true);
		assert_eq!(tray.attachment_files, [("first.png".into(), 1)]);
		assert_eq!(tray.attachment, tray.attachment_files.first().cloned());
		assert_eq!(tray.attachment_previews.len(), 1);
		assert_eq!(tray.attachment_previews[0].as_deref(), Some(&preview));
		assert_eq!(tray.attachment_spoilers, [true]);
		uploads.remove_from_tray(0, 10, &mut tray, true);
		assert!(tray.attachment.is_none() && tray.attachment_files.is_empty());
		assert!(tray.attachment_previews.is_empty() && tray.attachment_spoilers.is_empty());
	}

	#[tokio::test]
	async fn thumbnails_never_read_selections_larger_than_the_decode_budget() {
		let dir = std::env::temp_dir().join(format!("serein-preview-cap-{}", std::process::id()));
		std::fs::create_dir_all(&dir).unwrap();
		let path = dir.join("large.png");
		// Sparse: no disk is written, and a capped preview must not read it either.
		let file = std::fs::File::create(&path).unwrap();
		file.set_len(PREVIEW_SOURCE_BYTES + 1).unwrap();
		drop(file);
		let source = Source::inspect(path).await.unwrap();
		assert!(source.preview_bytes(PREVIEW_SOURCE_BYTES).await.is_none());
		assert!(preview(&source).await.is_none());
		std::fs::remove_dir_all(dir).unwrap();
	}

	fn viewer_source(width: u32, height: u32) -> Source {
		let mut png = Vec::new();
		image::RgbaImage::new(width, height)
			.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
			.unwrap();
		Source::pasted_png(png).unwrap()
	}

	#[tokio::test]
	async fn the_viewer_preserves_source_detail_and_honors_the_texture_limit() {
		let cancelled = Arc::new(AtomicBool::new(false));
		for (width, height, edge, expected) in [
			(3, 2, VIEW_EDGE, [3, 2]),
			(400, 300, VIEW_EDGE, [400, 300]),
			(400, 300, 200, [200, 150]),
		] {
			let image = view(&viewer_source(width, height), edge, &cancelled)
				.await
				.unwrap();
			assert_eq!(image.resolution(), expected);
		}
	}

	#[tokio::test]
	async fn cancelled_viewer_releases_its_slot_and_can_deliver_again() {
		let mut uploads = Uploads::default();
		uploads.push(viewer_source(400, 300), None);
		let context = egui::Context::default();
		let runtime = tokio::runtime::Handle::current();
		uploads.request_view(0, &runtime, &context);
		let (_, receiver, cancelled) = uploads.view.as_mut().unwrap();
		let original = std::mem::replace(receiver, mpsc::sync_channel(1).1);
		let cancelled = cancelled.clone();
		uploads.cancel_view();
		assert!(cancelled.load(Ordering::Acquire));
		uploads.request_view(0, &runtime, &context);
		assert!(uploads.view.is_none());
		// The current-thread runtime has not polled the task; cancelling prevents its read.
		assert!(
			tokio::task::spawn_blocking(move || original.recv())
				.await
				.unwrap()
				.is_err()
		);
		assert!(!uploads.view_busy.load(Ordering::Acquire));
		uploads.request_view(0, &runtime, &context);
		let (_, result, _) = uploads.view.take().unwrap();
		let image = tokio::task::spawn_blocking(move || {
			let image = result.recv();
			assert!(result.recv().is_err());
			image
		})
		.await
		.unwrap()
		.unwrap()
		.unwrap();
		assert_eq!(image.resolution(), [400, 300]);
		assert!(!uploads.view_busy.load(Ordering::Acquire));
	}

	#[tokio::test]
	async fn viewer_failures_retry_once_and_teardown_cancels_pending_work() {
		let mut uploads = Uploads::default();
		uploads.push(Source::pasted_png(vec![1]).unwrap(), None);
		let context = egui::Context::default();
		let runtime = tokio::runtime::Handle::current();
		for attempt in 1..=2 {
			uploads.request_view(0, &runtime, &context);
			let (key, result, _) = uploads.view.take().unwrap();
			let image = tokio::task::spawn_blocking(move || {
				let image = result.recv();
				assert!(result.recv().is_err());
				image
			})
			.await
			.unwrap()
			.unwrap();
			assert!(image.is_none());
			uploads.view_image = Some((key, image));
			assert_eq!(uploads.view_attempts, Some((key, attempt)));
		}
		uploads.request_view(0, &runtime, &context);
		assert!(uploads.view.is_none());
		uploads.cancel_view();
		uploads.request_view(0, &runtime, &context);
		let flag = uploads.view.as_ref().unwrap().2.clone();
		drop(uploads);
		assert!(flag.load(Ordering::Acquire));
	}

	#[tokio::test]
	async fn public_host_consent_matches_selection_and_completion_is_session_scoped() {
		let context = egui::Context::default();
		let runtime = tokio::runtime::Handle::current();
		let mut uploads = Uploads::default();
		uploads.scope = Some((7, Id(1)));
		uploads.push(Source::pasted_png(vec![1]).unwrap(), None);
		assert!(
			uploads
				.start_external(
					0,
					Some(0),
					7,
					Id(1),
					"other-file.png",
					1,
					model::public_upload::Host::default(),
					&runtime,
					&context,
					true
				)
				.is_err()
		);
		assert!(
			uploads
				.start_external(
					0,
					Some(0),
					8,
					Id(1),
					"pasted-image.png",
					1,
					model::public_upload::Host::default(),
					&runtime,
					&context,
					false
				)
				.is_err()
		);
		uploads.selected[0].key = 1;
		uploads.selected[0].source = Source::pasted_png(vec![2]).unwrap();
		assert!(
			uploads
				.start_external(
					0,
					Some(0),
					7,
					Id(1),
					"pasted-image.png",
					1,
					model::public_upload::Host::default(),
					&runtime,
					&context,
					false
				)
				.is_err()
		);
		uploads
			.start_external(
				0,
				Some(0),
				7,
				Id(1),
				"pasted-image.png",
				1,
				model::public_upload::Host::default(),
				&runtime,
				&context,
				true,
			)
			.unwrap();
		assert!(uploads.busy());
		assert!(uploads.take_source(7, Id(1)).is_none());
		for _ in 0..8 {
			tokio::task::yield_now().await;
		}
		uploads.poll(7, Some(Id(2)), true, &context);
		assert!(!uploads.busy());
		assert!(
			uploads
				.take_public_result()
				.unwrap()
				.unwrap()
				.contains("offline-preview")
		);
		assert!(uploads.selection().is_none());
		uploads
			.start_external(
				0,
				Some(0),
				7,
				Id(1),
				"synthetic.png",
				1,
				model::public_upload::Host::default(),
				&runtime,
				&context,
				true,
			)
			.unwrap();
		for _ in 0..8 {
			tokio::task::yield_now().await;
		}
		uploads.poll(8, Some(Id(1)), true, &context);
		assert!(uploads.take_public_result().is_none());
	}
	#[test]
	fn public_cancellation_keeps_the_slot_until_worker_finishes() {
		let mut uploads = Uploads::default();
		uploads.scope = Some((1, Id(1)));
		let key = uploads.push(Source::pasted_png(vec![1]).unwrap(), None);
		let (send, result) = mpsc::sync_channel(1);
		let (_updates, progress) = watch::channel(Status::Preparing);
		let (cancel, requested) = watch::channel(false);
		uploads.external = Some(ExternalUploading {
			result,
			progress,
			cancel,
			generation: 1,
			key: Some(key),
		});
		uploads.cancel_public();
		assert!(*requested.borrow());
		uploads.poll(1, Some(Id(1)), true, &egui::Context::default());
		assert!(uploads.busy());
		send.send(Err(model::public_upload::Error::Cancelled))
			.unwrap();
		uploads.poll(1, Some(Id(1)), true, &egui::Context::default());
		assert!(!uploads.busy());
		assert!(uploads.selection().is_some());
		assert!(uploads.take_public_result().unwrap().is_err());
	}

	#[tokio::test]
	async fn image_sharing_stages_bounded_artwork_and_cancels_on_navigation() {
		let context = egui::Context::default();
		let runtime = tokio::runtime::Handle::current();
		let mut uploads = Uploads::default();
		let asset = model::ImageShare::Sticker {
			id: Id(7),
			format_type: 2,
		};
		assert_eq!(
			image_share_source(asset).unwrap().0,
			"https://cdn.discordapp.com/stickers/7.png"
		);
		assert_eq!(image_share_source(asset).unwrap().1, "sticker-7.gif");
		assert_eq!(
			image_share_source(model::ImageShare::Sticker {
				id: Id(7),
				format_type: 3
			})
			.unwrap()
			.0,
			"https://media.discordapp.net/stickers/7.png?passthrough=false"
		);
		assert_eq!(
			image_share_source(model::ImageShare::Sticker {
				id: Id(7),
				format_type: 4
			})
			.unwrap()
			.0,
			"https://media.discordapp.net/stickers/7.gif"
		);
		assert_eq!(
			image_share_source(model::ImageShare::Emoji {
				id: Id(7),
				animated: true
			})
			.unwrap()
			.0,
			"https://cdn.discordapp.com/emojis/7.gif?size=48"
		);
		for invalid in [
			model::ImageShare::Emoji {
				id: Id(0),
				animated: false,
			},
			model::ImageShare::Sticker {
				id: Id(7),
				format_type: 5,
			},
		] {
			assert!(
				uploads
					.start_image_share(
						1,
						Id(2),
						(vec![invalid], String::new()),
						&runtime,
						&context,
						true
					)
					.is_err()
			);
		}
		async fn settle(uploads: &mut Uploads, context: &egui::Context, channel: Id) {
			tokio::time::timeout(std::time::Duration::from_secs(5), async {
				while uploads.busy() {
					uploads.poll(1, Some(channel), true, context);
					tokio::task::yield_now().await;
				}
			})
			.await
			.unwrap();
		}
		let mut state = test_support::demo_state();
		let channel = state.selected.unwrap();
		state.generation = 1;
		state.drafts.insert(channel, "Keep typing".into());
		for asset in [
			asset,
			model::ImageShare::Emoji {
				id: Id(9),
				animated: true,
			},
		] {
			uploads
				.start_image_share(
					1,
					channel,
					(vec![asset], String::new()),
					&runtime,
					&context,
					true,
				)
				.unwrap();
			assert!(uploads.image_send(&mut state, true).is_none());
			settle(&mut uploads, &context, channel).await;
			assert!(uploads.take_notice().is_none());
			assert!(
				matches!(uploads.image_send(&mut state, true), Some(client_core::Command::Send { content, .. }) if content.is_empty())
			);
			assert!(uploads.image_send(&mut state, true).is_none());
			assert_eq!(state.drafts[&channel], "Keep typing");
			assert!(uploads.previews().iter().all(Option::is_some));
			assert_eq!(uploads.take_source(1, channel).unwrap().len(), 1);
		}
		uploads
			.start_image_share(
				1,
				channel,
				(vec![asset], String::new()),
				&runtime,
				&context,
				true,
			)
			.unwrap();
		settle(&mut uploads, &context, channel).await;
		assert!(uploads.image_send(&mut state, false).is_none());
		assert!(uploads.image_send(&mut state, true).is_none());
		uploads.remove();

		uploads
			.start_image_share(
				1,
				Id(2),
				(vec![asset], String::new()),
				&runtime,
				&context,
				true,
			)
			.unwrap();
		uploads.revalidate_scope(1, Some(Id(3)), true);
		settle(&mut uploads, &context, Id(3)).await;
		assert!(uploads.selection().is_none());
		for _ in 0..discord_api::upload::MAX_FILES {
			uploads.push(
				Source::image_bytes("emoji-7.png".into(), vec![1]).unwrap(),
				None,
			);
		}
		assert!(
			uploads
				.start_image_share(
					1,
					Id(3),
					(vec![asset], String::new()),
					&runtime,
					&context,
					true
				)
				.is_err()
		);
	}
	fn stage(uploads: &mut Uploads, generation: u64, channel: Id, bytes: usize) {
		uploads.scope = Some((generation, channel));
		uploads.push(Source::pasted_text("x".repeat(bytes)).unwrap(), None);
	}

	#[test]
	fn staged_files_follow_their_conversation_and_never_reach_another() {
		let (a, b) = (Id(1), Id(2));
		let mut uploads = Uploads::default();
		stage(&mut uploads, 1, a, 3);
		stage(&mut uploads, 1, a, 4);
		let keys = uploads.selection_keys();
		uploads.set_spoiler(keys[1], true);
		assert_eq!(uploads.spoilers(), [false, true]);
		uploads.follow_conversation(1, Some(b), true, |_| true);
		assert!(uploads.files().is_empty() && uploads.has_unsent());
		assert!(uploads.take_source(1, a).is_none());
		assert!(uploads.take_source(1, b).is_none());
		stage(&mut uploads, 1, b, 5);
		uploads.follow_conversation(1, Some(a), true, |_| true);
		assert_eq!(
			uploads
				.files()
				.iter()
				.map(|(_, size)| *size)
				.collect::<Vec<_>>(),
			[3, 4]
		);
		assert!(uploads.take_source(1, b).is_none());
		// Home parks too; returning to either conversation restores only its own files.
		uploads.follow_conversation(1, None, true, |_| true);
		assert!(uploads.files().is_empty());
		uploads.follow_conversation(1, Some(b), true, |_| true);
		assert_eq!(uploads.files(), [("message.txt".to_owned(), 5)]);
		uploads.follow_conversation(1, Some(a), true, |_| true);
		uploads.remove_at(0);
		uploads.set_spoiler(keys[0], false); // A stale action cannot change the remaining file.
		let sources = uploads.take_source(1, a).unwrap();
		assert_eq!(sources.len(), 1);
		assert_eq!(sources[0].size(), 4);
		assert!(sources[0].spoiler());
		assert!(uploads.take_notice().is_none());
		uploads.follow_conversation(1, Some(b), true, |_| true);
		assert_eq!(uploads.take_source(1, b).unwrap().len(), 1);
		assert!(uploads.parked.is_empty() && !uploads.has_unsent());
	}

	/// Begins a message upload from files staged in `channel`, as the send path does.
	fn start_upload(
		uploads: &mut Uploads,
		channel: Id,
	) -> (watch::Sender<Status>, watch::Receiver<bool>) {
		stage(uploads, 1, channel, 3);
		assert!(uploads.take_source(1, channel).is_some());
		let (progress, receive) = watch::channel(Status::Uploading { sent: 1, total: 3 });
		let (cancel, cancelled) = watch::channel(false);
		assert!(uploads.begin_upload(receive, cancel).is_ok());
		uploads.sends("n1");
		(progress, cancelled)
	}

	#[test]
	fn a_message_upload_survives_navigation_but_not_a_lost_session() {
		let context = egui::Context::default();
		let (a, b) = (Id(1), Id(2));
		let mut uploads = Uploads::default();
		let (progress, cancelled) = start_upload(&mut uploads, a);
		assert!(!uploads.sent_from_elsewhere(1, Some(a)));
		// The app runs both every frame while the user moves to another channel.
		uploads.follow_conversation(1, Some(b), true, |_| true);
		uploads.poll(1, Some(b), true, &context);
		assert!(!*cancelled.borrow());
		assert!(uploads.busy());
		assert!(uploads.sent_from_elsewhere(1, Some(b)));
		// Files staged in the other channel stay editable, and discarding them keeps the send.
		stage(&mut uploads, 1, b, 4);
		let key = uploads.selection_keys()[0];
		uploads.set_spoiler(key, true);
		assert_eq!(uploads.spoilers(), [true]);
		uploads.remove_at(0);
		assert!(uploads.files().is_empty());
		stage(&mut uploads, 1, b, 4);
		uploads.drop_staged();
		assert!(uploads.files().is_empty() && !*cancelled.borrow() && uploads.busy());
		progress.send_replace(Status::Finished);
		drop(progress);
		uploads.poll(1, Some(b), true, &context);
		assert!(!uploads.busy());
		assert_eq!(uploads.take_notice(), None);

		let mut uploads = Uploads::default();
		let (_progress, cancelled) = start_upload(&mut uploads, a);
		uploads.follow_conversation(1, Some(a), false, |_| true);
		assert!(*cancelled.borrow());

		// The session is lost after the user has already moved to another channel.
		let mut uploads = Uploads::default();
		let (_progress, cancelled) = start_upload(&mut uploads, a);
		uploads.follow_conversation(1, Some(b), true, |_| true);
		uploads.poll(1, Some(b), true, &context);
		assert!(!*cancelled.borrow());
		uploads.follow_conversation(1, Some(b), false, |_| true);
		uploads.poll(1, Some(b), false, &context);
		assert!(*cancelled.borrow());

		// A forum post names no pending message: it is still cancelled on leaving its channel,
		// and the destination stays usable while that cancellation completes.
		let mut uploads = Uploads::default();
		stage(&mut uploads, 1, a, 3);
		assert!(uploads.take_source(1, a).is_some());
		let (_progress, receive) = watch::channel(Status::Uploading { sent: 1, total: 3 });
		let (cancel, cancelled) = watch::channel(false);
		assert!(uploads.begin_upload(receive, cancel).is_ok());
		uploads.follow_conversation(1, Some(a), true, |_| true);
		assert!(!*cancelled.borrow());
		uploads.follow_conversation(1, Some(b), true, |_| true);
		assert!(*cancelled.borrow());
		assert!(uploads.sent_from_elsewhere(1, Some(b)));

		// Losing attach permission in the open forum stops its post, but not a message upload.
		let mut uploads = Uploads::default();
		stage(&mut uploads, 1, a, 3);
		assert!(uploads.take_source(1, a).is_some());
		let (_progress, receive) = watch::channel(Status::Uploading { sent: 1, total: 3 });
		let (cancel, cancelled) = watch::channel(false);
		assert!(uploads.begin_upload(receive, cancel).is_ok());
		uploads.attach_denied();
		assert!(*cancelled.borrow());
		let mut uploads = Uploads::default();
		let (_progress, cancelled) = start_upload(&mut uploads, a);
		uploads.attach_denied();
		assert!(!*cancelled.borrow());
	}

	#[test]
	fn parked_files_drop_on_session_change_disconnect_or_lost_access() {
		let (a, b) = (Id(1), Id(2));
		let mut uploads = Uploads::default();
		stage(&mut uploads, 1, a, 3);
		uploads.follow_conversation(1, Some(b), true, |_| true);
		uploads.follow_conversation(2, Some(a), true, |_| true);
		assert!(uploads.files().is_empty() && uploads.parked.is_empty());
		assert!(uploads.take_source(2, a).is_none());

		stage(&mut uploads, 2, a, 3);
		uploads.follow_conversation(2, Some(b), true, |_| true);
		uploads.follow_conversation(2, Some(b), false, |_| true);
		assert!(uploads.parked.is_empty());

		stage(&mut uploads, 2, a, 3);
		uploads.follow_conversation(2, Some(b), true, |_| true);
		uploads.follow_conversation(2, Some(a), true, |channel| channel != a);
		assert!(uploads.files().is_empty() && uploads.parked.is_empty());

		stage(&mut uploads, 2, a, 3);
		uploads.follow_conversation(2, Some(b), true, |_| true);
		uploads.forget_parked();
		uploads.follow_conversation(2, Some(a), true, |_| true);
		assert!(uploads.files().is_empty() && !uploads.has_unsent());
	}

	#[test]
	fn returning_swaps_parked_files_without_evicting_the_destination() {
		let half = PARKED_BYTES as usize / 2 + 1;
		let (a, b) = (Id(1), Id(2));
		let mut uploads = Uploads::default();
		stage(&mut uploads, 1, a, half);
		uploads.follow_conversation(1, Some(b), true, |_| true);
		stage(&mut uploads, 1, b, half);
		uploads.follow_conversation(1, Some(a), true, |_| true);
		assert_eq!(uploads.scope, Some((1, a)));
		assert_eq!(uploads.files(), [("message.txt".to_owned(), half as u64)]);
		uploads.follow_conversation(1, Some(b), true, |_| true);
		assert_eq!(uploads.scope, Some((1, b)));
		assert_eq!(uploads.files(), [("message.txt".to_owned(), half as u64)]);
		assert_eq!(uploads.parked.len(), 1);
		assert!(uploads.take_notice().is_none());
	}

	#[test]
	fn leaving_an_inaccessible_conversation_never_evicts_parked_files() {
		let mut uploads = Uploads::default();
		for channel in 1..=PARKED_CONVERSATIONS as u64 {
			stage(&mut uploads, 1, Id(channel), 1);
			uploads.follow_conversation(1, Some(Id(channel + 1)), true, |_| true);
		}
		let lost = Id(PARKED_CONVERSATIONS as u64 + 1);
		stage(&mut uploads, 1, lost, 1);
		assert!(uploads.take_notice().is_none());
		uploads.follow_conversation(1, None, true, |id| id != lost);
		assert_eq!(uploads.parked.len(), PARKED_CONVERSATIONS);
		assert!(
			uploads
				.parked
				.iter()
				.any(|parked| parked.scope == (1, Id(1)))
		);
		assert!(uploads.parked.iter().all(|parked| parked.scope.1 != lost));
		assert!(uploads.files().is_empty());
		assert!(uploads.take_notice().is_none());
	}

	#[test]
	fn parked_files_are_bounded_by_conversations_and_memory() {
		let mut uploads = Uploads::default();
		for channel in 1..=PARKED_CONVERSATIONS as u64 + 1 {
			stage(&mut uploads, 1, Id(channel), 1);
			uploads.follow_conversation(1, Some(Id(channel + 1)), true, |_| true);
		}
		assert_eq!(uploads.parked.len(), PARKED_CONVERSATIONS);
		assert!(
			uploads
				.parked
				.iter()
				.all(|parked| parked.scope != (1, Id(1)))
		);
		assert!(uploads.take_notice().is_some());
		uploads.forget_parked();

		let half = PARKED_BYTES as usize / 2 + 1;
		stage(&mut uploads, 1, Id(1), half);
		uploads.follow_conversation(1, Some(Id(2)), true, |_| true);
		stage(&mut uploads, 1, Id(2), half);
		uploads.follow_conversation(1, Some(Id(3)), true, |_| true);
		assert_eq!(uploads.parked.len(), 1);
		assert_eq!(uploads.parked[0].scope, (1, Id(2)));
		assert!(uploads.take_notice().is_some());

		// A selection larger than the whole budget is removed, keeping older parked files.
		stage(&mut uploads, 1, Id(3), PARKED_BYTES as usize + 1);
		uploads.follow_conversation(1, Some(Id(4)), true, |_| true);
		assert_eq!(uploads.parked.len(), 1);
		assert!(uploads.take_notice().is_some());
		uploads.follow_conversation(1, Some(Id(3)), true, |_| true);
		assert!(uploads.files().is_empty());

		// Thumbnails count, and decodes still running count at their largest.
		let mut parked = Parked {
			scope: (1, Id(5)),
			selected: vec![Chosen {
				key: 0,
				source: Source::pasted_text("x".into()).unwrap(),
				preview: Some(Arc::new(egui::ColorImage::filled(
					[2, 3],
					egui::Color32::WHITE,
				))),
			}],
			previewing: Vec::new(),
		};
		assert_eq!(parked.bytes(), 1 + 24);
		parked.previewing.push((0, mpsc::sync_channel(1).1));
		assert_eq!(
			parked.bytes(),
			1 + 24 + u64::from(PREVIEW_EDGE * PREVIEW_EDGE * 4)
		);
	}

	#[test]
	fn artwork_uploads_are_resized_without_dropping_animation() {
		use image::AnimationDecoder;
		let cancelled = AtomicBool::new(false);
		let mut still = std::io::Cursor::new(Vec::new());
		image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
			320,
			160,
			image::Rgba([255, 0, 0, 255]),
		))
		.write_to(&mut still, image::ImageFormat::Png)
		.unwrap();
		let still = compact_artwork(
			still.get_ref(),
			image::ImageFormat::Png,
			image::ImageFormat::Png,
			EMOJI_EDGE,
			&cancelled,
		)
		.unwrap();
		assert_eq!(
			image::load_from_memory_with_format(&still, image::ImageFormat::Png)
				.unwrap()
				.into_rgba8()
				.dimensions(),
			(EMOJI_EDGE, EMOJI_EDGE / 2)
		);

		let mut animated_png = Vec::new();
		{
			let mut encoder = png::Encoder::new(&mut animated_png, 320, 160);
			encoder.set_color(png::ColorType::Rgba);
			encoder.set_depth(png::BitDepth::Eight);
			encoder.set_animated(2, 0).unwrap();
			let mut writer = encoder.write_header().unwrap();
			for color in [[0, 255, 0, 255], [0, 0, 255, 255]] {
				writer.set_frame_delay(1, 10).unwrap();
				writer
					.write_image_data(
						image::RgbaImage::from_pixel(320, 160, image::Rgba(color)).as_raw(),
					)
					.unwrap();
			}
			writer.finish().unwrap();
		}
		let animated_png = compact_artwork(
			&animated_png,
			image::ImageFormat::Png,
			image::ImageFormat::Gif,
			STICKER_EDGE,
			&cancelled,
		)
		.unwrap();
		let decoder =
			image::codecs::gif::GifDecoder::new(std::io::Cursor::new(animated_png)).unwrap();
		let frames = decoder.into_frames().collect_frames().unwrap();
		assert_eq!(frames.len(), 2);
		assert_eq!(frames[0].buffer().dimensions(), (320, 160));

		let mut animated_gif = Vec::new();
		{
			let mut encoder = image::codecs::gif::GifEncoder::new(&mut animated_gif);
			for color in [[255, 255, 0, 255], [255, 0, 255, 255]] {
				encoder
					.encode_frame(image::Frame::from_parts(
						image::RgbaImage::from_pixel(320, 160, image::Rgba(color)),
						0,
						0,
						image::Delay::from_numer_denom_ms(100, 1),
					))
					.unwrap();
			}
		}
		for edge in [STICKER_EDGE, EMOJI_EDGE] {
			let prepared_gif = compact_artwork(
				&animated_gif,
				image::ImageFormat::Gif,
				image::ImageFormat::Gif,
				edge,
				&cancelled,
			)
			.unwrap();
			if edge == STICKER_EDGE {
				assert_eq!(prepared_gif, animated_gif);
			}
			let decoder =
				image::codecs::gif::GifDecoder::new(std::io::Cursor::new(prepared_gif)).unwrap();
			let frames = decoder.into_frames().collect_frames().unwrap();
			assert_eq!(frames.len(), 2);
			assert!(
				frames
					.iter()
					.all(|frame| frame.buffer().dimensions() == (edge, edge / 2))
			);
		}
	}

	#[tokio::test]
	async fn file_drop_is_bounded_scoped_selection_and_never_reads_handle_bytes() {
		struct SyntheticDrop(std::path::PathBuf);
		impl std::fmt::Debug for SyntheticDrop {
			fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
				f.write_str("SyntheticDrop([REDACTED])")
			}
		}
		impl egui::DroppedFile for SyntheticDrop {
			fn path(&self) -> &std::path::Path {
				&self.0
			}
			fn bytes(&self) -> Result<Vec<u8>, String> {
				panic!("Drop admission must never read whole-file bytes")
			}
		}
		async fn settle(uploads: &mut Uploads, context: &egui::Context, channel: Id) {
			tokio::time::timeout(std::time::Duration::from_secs(5), async {
				while uploads.busy() {
					uploads.poll(1, Some(channel), true, context);
					tokio::task::yield_now().await;
				}
			})
			.await
			.unwrap();
		}
		let context = egui::Context::default();
		let runtime = tokio::runtime::Handle::current();
		let mut uploads = Uploads::default();
		let path = std::env::temp_dir().join(format!(
			"serein-drop-{}-{}.txt",
			std::process::id(),
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		let handle =
			|path: std::path::PathBuf| -> egui::DroppedFileHandle { Arc::new(SyntheticDrop(path)) };
		for files in [
			vec![],
			(0..11).map(|_| handle(path.clone())).collect(),
			vec![handle(std::path::PathBuf::new())],
			vec![handle("memory-only.txt".into())],
			vec![handle(std::env::temp_dir().join("x".repeat(4097)))],
		] {
			assert!(
				uploads
					.start_drop(1, Id(2), &runtime, &context, files)
					.is_err()
			);
			assert!(!uploads.busy());
		}
		let mut file = tokio::fs::OpenOptions::new()
			.write(true)
			.create_new(true)
			.open(&path)
			.await
			.unwrap();
		tokio::io::AsyncWriteExt::write_all(&mut file, b"synthetic drop")
			.await
			.unwrap();
		tokio::io::AsyncWriteExt::flush(&mut file).await.unwrap();
		drop(file);
		assert!(
			uploads
				.start_drop(1, Id(2), &runtime, &context, vec![handle(path.clone())])
				.is_ok()
		);
		// A drop while the first one still loads joins the composer instead of being refused;
		// sending waits for both, and loading files count toward the 10-file bound.
		assert!(
			uploads
				.start_drop(1, Id(2), &runtime, &context, vec![handle(path.clone())])
				.is_ok()
		);
		assert!(uploads.accepting());
		assert!(uploads.take_source(1, Id(2)).is_none());
		assert!(
			uploads
				.start_drop(
					1,
					Id(2),
					&runtime,
					&context,
					(0..10 - uploads.loading() - uploads.files().len() + 1)
						.map(|_| handle(path.clone()))
						.collect(),
				)
				.is_err()
		);
		settle(&mut uploads, &context, Id(2)).await;
		assert_eq!(uploads.loading(), 0);
		assert_eq!(
			uploads.selection(),
			Some((path.file_name().unwrap().to_str().unwrap(), 14))
		);
		assert_eq!(uploads.files().len(), 2);
		uploads.remove_at(1);
		assert!(
			uploads
				.start_drop(1, Id(2), &runtime, &context, vec![handle(path.clone())])
				.is_ok()
		);
		settle(&mut uploads, &context, Id(2)).await;
		assert_eq!(uploads.files().len(), 2);
		uploads.remove_at(1);
		assert_eq!(uploads.files().len(), 1);
		assert!(uploads.selection().is_some());
		assert!(uploads.take_source(1, Id(3)).is_none());
		uploads.remove();
		assert!(
			uploads
				.start_drop(1, Id(2), &runtime, &context, vec![handle(path.clone())])
				.is_ok()
		);
		// A result inspected before or after navigation must never enter the new conversation.
		uploads.poll(1, Some(Id(3)), true, &context);
		settle(&mut uploads, &context, Id(3)).await;
		assert!(uploads.selection().is_none());
		tokio::fs::remove_file(path).await.unwrap();
	}
	#[test]
	fn cancelled_chooser_and_upload_keep_the_single_slot_until_the_worker_finishes() {
		let context = egui::Context::default();
		let (send, result) = mpsc::sync_channel(1);
		let cancelled = Arc::new(AtomicBool::new(false));
		let mut uploads = Uploads {
			anonymise_names: false,
			external: None,
			public_result: None,
			image_draft: None,
			scope: Some((1, Id(2))),
			choosing: vec![Choosing {
				result,
				cancelled: cancelled.clone(),
				files: Arc::new(AtomicUsize::new(1)),
			}],
			selected: vec![],
			next_key: 0,
			previewing: vec![],
			view: None,
			view_image: None,
			view_busy: Arc::default(),
			view_attempts: None,
			parked: vec![],
			uploading: None,
			last: None,
			notice: None,
		};
		uploads.poll(2, Some(Id(2)), true, &context);
		assert!(cancelled.load(Ordering::Acquire));
		assert!(uploads.busy());
		assert!(send.send(Ok(None)).is_ok());
		uploads.poll(2, Some(Id(2)), true, &context);
		assert!(!uploads.busy());
		assert!(uploads.selection().is_none());

		uploads.scope = Some((2, Id(2)));
		let (progress, receive) = watch::channel(Status::Sending);
		let (cancel, cancellation) = watch::channel(false);
		assert!(uploads.begin_upload(receive, cancel).is_ok());
		uploads.poll(2, Some(Id(2)), false, &context);
		assert!(*cancellation.borrow());
		assert!(uploads.busy());
		drop(progress);
		uploads.poll(2, Some(Id(3)), true, &context);
		assert!(!uploads.busy());
		assert!(uploads.take_notice().unwrap().contains("outcome unknown"));

		let (progress, receive) = watch::channel(Status::Preparing);
		let (cancel, _) = watch::channel(false);
		assert!(uploads.begin_upload(receive, cancel).is_ok());
		// Files for the next message may be added while this one uploads.
		assert!(uploads.accepting() && uploads.busy());
		progress.send_replace(Status::Finished);
		uploads.poll(2, Some(Id(2)), true, &context);
		assert!(uploads.busy());
		drop(progress);
		uploads.poll(2, Some(Id(2)), true, &context);
		assert!(!uploads.busy());
		assert_eq!(uploads.take_notice(), None);
	}
}

#[cfg(all(debug_assertions, feature = "demo"))]
pub(crate) fn debug_heic_check() {
	#[cfg(target_os = "windows")]
	{
		let fixture = include_bytes!("../tests/fixtures/heic-large.heic");
		let pixels = decode_preview(fixture, PREVIEW_EDGE)
			.expect("synthetic HEIC must decode with installed HEIF/HEVC codecs");
		assert_eq!(pixels.resolution(), [320, 213]);
		assert!(pixels.pixels().len() * 4 < PREVIEW_ALLOC as usize);
		println!(
			"WIC thumbnail first pixel: {:?}",
			pixels.pixels()[0].to_array()
		);
		for pixel in pixels.pixels().iter().step_by(1000) {
			for (actual, expected) in pixel.to_array().into_iter().zip([64, 128, 192, 255]) {
				assert!(actual.abs_diff(expected) <= 4, "{actual} != {expected}");
			}
		}
		let (width, height, rgba) = platform::heic::decode(fixture, 8192, 128 * 1024 * 1024, 8192)
			.expect("full-size WIC conversion");
		assert_eq!((width, height), (6000, 4000));
		assert_eq!(rgba.len(), 6000 * 4000 * 4);
		assert_eq!(rgba[3], 255);
		assert!(platform::heic::decode(fixture, 8192, PREVIEW_ALLOC, 8192).is_none());
		assert!(platform::heic::decode(fixture, 1024, PREVIEW_ALLOC, 320).is_none());
		assert!(platform::heic::decode(fixture, 8192, 100, 320).is_none());
	}

	assert!(previewable("photo.HEIC"));
	assert!(previewable("photo.heif"));
	assert!(decode_preview(b"\x00\x00\x00\x10ftypheic\x00\x00\x00\x00", PREVIEW_EDGE).is_none());
}

/// Device-free check that pasted content cannot steal pending drop reservations.
#[cfg(all(debug_assertions, feature = "demo"))]
pub(crate) fn debug_reservation_check(runtime: &tokio::runtime::Handle) {
	let (_send, result) = mpsc::sync_channel(1);
	let mut uploads = Uploads::default();
	uploads.choosing.push(Choosing {
		result,
		cancelled: Arc::new(AtomicBool::new(false)),
		files: Arc::new(AtomicUsize::new(discord_api::upload::MAX_FILES)),
	});
	let context = egui::Context::default();
	assert!(uploads.accepting());
	assert!(
		uploads
			.select_pasted(
				1,
				Id(2),
				vec![Source::pasted_text("synthetic".into()).unwrap()],
				runtime,
				&context
			)
			.is_err()
	);
	assert!(uploads.selected.is_empty());
	uploads.choosing[0]
		.files
		.store(discord_api::upload::MAX_FILES - 1, Ordering::Release);
	assert!(
		uploads
			.select_pasted(
				1,
				Id(2),
				vec![Source::pasted_text("synthetic".into()).unwrap()],
				runtime,
				&context
			)
			.is_ok()
	);
	assert_eq!(
		uploads.selected.len() + uploads.loading(),
		discord_api::upload::MAX_FILES
	);
}
