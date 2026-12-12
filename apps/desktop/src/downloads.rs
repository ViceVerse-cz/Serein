//! Explicit attachment downloads and media clipboard copies. One job; no credentials, URL logs, or automatic saves.
use model::Attachment;
use std::{
	fs::{self, File, OpenOptions},
	io::{Seek, SeekFrom, Write},
	path::{Path, PathBuf},
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
	},
	time::{Duration, Instant},
};
use tokio::sync::{Notify, watch};

const MAX_BYTES: u64 = 1024 * 1024 * 1024;
const DOWNLOAD_EDGE: u32 = 2048;
/// A filtered network resets some fresh connections. Nothing reaches the destination before a
/// response arrives, so a bounded request retry is safe and usually lands on a clean connection.
const DOWNLOAD_ATTEMPTS: u32 = 3;
const RETRY_DELAY: Duration = Duration::from_millis(150);
/// Mid-transfer resumes per download job. Each re-request either continues the
/// `.partial` file by range or restarts it when the server ignores the range.
const RESUME_ATTEMPTS: u32 = 3;
/// A transfer silent this long counts as interrupted and is resumed, so a
/// half-open connection cannot hold a large download forever.
const TRANSFER_IDLE: Duration = Duration::from_secs(30);
/// Copied images share the composer's pasted-image budget, so a 4K or 5K screenshot can be
/// copied from a message as well as pasted. Four RGBA copies cover decode, conversion and the
/// clipboard payload.
const MAX_COPY_ALLOC: u64 = 4 * ui::MAX_PASTE_PIXELS as u64;
const COPY_PIXELS_EXCEEDED: &str =
	"Copy images with at most 16 million pixels; save larger images instead";
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Status {
	#[default]
	Idle,
	Choosing,
	Downloading {
		received: u64,
		total: u64,
	},
	Saved,
	Copied,
	Cancelled,
	Failed(&'static str),
}
struct Job {
	cancelled: Arc<AtomicBool>,
	wake_cancel: Arc<Notify>,
	status: watch::Receiver<Status>,
	done: Arc<AtomicBool>,
}
#[derive(Default)]
pub struct Downloads {
	job: Option<Job>,
	status: Status,
	clipboard_owner: Option<std::sync::mpsc::SyncSender<()>>,
	clipboard_thread: Option<std::thread::JoinHandle<()>>,
	clipboard_done: Arc<AtomicBool>,
	copy_cleanup_failed: Arc<AtomicBool>,
}
impl Downloads {
	pub fn start(
		&mut self,
		attachment: Attachment,
		runtime: &tokio::runtime::Handle,
		context: &eframe::egui::Context,
		parent: Arc<winit::window::Window>,
	) -> Result<(), &'static str> {
		let url = original_url(&attachment)
			.ok_or("Attachment download unavailable")
			.inspect_err(|&error| self.status = Status::Failed(error))?;
		self.start_job(attachment, url, runtime, context, Some(parent))
	}
	pub fn start_copy(
		&mut self,
		attachment: Attachment,
		runtime: &tokio::runtime::Handle,
		context: &eframe::egui::Context,
	) -> Result<(), &'static str> {
		if !attachment.is_image() && !attachment.is_video() {
			self.status = Status::Failed("Copy supports images and videos");
			return Err("Copy supports images and videos");
		}
		let url = original_url(&attachment)
			.ok_or("Attachment download unavailable")
			.inspect_err(|&error| self.status = Status::Failed(error))?;
		self.start_job(attachment, url, runtime, context, None)
	}
	pub fn start_embed(
		&mut self,
		media: model::EmbedMedia,
		copy: bool,
		runtime: &tokio::runtime::Handle,
		context: &eframe::egui::Context,
		parent: Arc<winit::window::Window>,
	) -> Result<(), &'static str> {
		let (url, filename, content_type) = embed_download_target(&media, copy)
			.ok_or("Embedded image download unavailable")
			.inspect_err(|&error| self.status = Status::Failed(error))?;
		// Private transfer metadata: zero means a bounded length from the selected source.
		// Public attachment entry points still require valid nonzero original metadata.
		let image = Attachment {
			id: model::Id(0),
			filename,
			description: None,
			content_type: Some(content_type.into()),
			size: 0,
			media: model::EmbedMedia::default(),
			spoiler: false,
			duration_ms: None,
			waveform: Vec::new(),
		};
		self.start_job(image, url, runtime, context, (!copy).then_some(parent))
	}
	fn start_job(
		&mut self,
		attachment: Attachment,
		url: url::Url,
		runtime: &tokio::runtime::Handle,
		context: &eframe::egui::Context,
		parent: Option<Arc<winit::window::Window>>,
	) -> Result<(), &'static str> {
		self.poll();
		if self.is_active() {
			return Err("A download or clipboard cleanup is already active");
		}
		// Construct on the native UI thread; Cocoa reads its application/window here.
		let copying = parent.is_none();
		let dialog = parent
			.map(|parent| platform::save::attachment_destination(parent, &attachment.filename));
		let (previous, owner) = if copying {
			// ponytail: one retained copy; stage two only if failed-copy clipboard continuity is needed.
			self.clipboard_owner.take();
			let previous = self.clipboard_thread.take();
			let (send, receive) = std::sync::mpsc::sync_channel(0);
			self.clipboard_owner = Some(send);
			(previous, Some(receive))
		} else {
			(None, None)
		};
		let clipboard_done = copying.then(|| {
			let done = Arc::new(AtomicBool::new(false));
			self.clipboard_done = done.clone();
			done
		});
		let copy_cleanup_failed = self.copy_cleanup_failed.clone();
		let cancelled = Arc::new(AtomicBool::new(false));
		let wake_cancel = Arc::new(Notify::new());
		let done = Arc::new(AtomicBool::new(false));
		let initial = if copying {
			Status::Downloading {
				received: 0,
				total: attachment.size,
			}
		} else {
			Status::Choosing
		};
		let (send, receive) = watch::channel(initial.clone());
		self.status = initial;
		self.job = Some(Job {
			cancelled: cancelled.clone(),
			wake_cancel: wake_cancel.clone(),
			status: receive,
			done: done.clone(),
		});
		let runtime = runtime.clone();
		let context = context.clone();
		// One dedicated owner keeps all file work and cleanup away from the render/runtime threads.
		let spawn = std::thread::Builder::new()
			.name("serein-download".into())
			.spawn(move || {
				if let Some(previous) = previous {
					let _ = previous.join();
				}
				let mut copied = None;
				let mut clipboard = None;
				let publish = |status| {
					send.send_replace(status);
					context.request_repaint();
				};
				let result = runtime.block_on(async {
					// rfd dispatches native work to Cocoa/Windows/the desktop portal. Keep the
					// single slot until the dialog closes even if cancelled: no accumulating dialogs.
					let path = if let Some(dialog) = dialog {
						dialog.await
					} else {
						copied = Some(CopyFile::create(
							&attachment.filename,
							copy_cleanup_failed.clone(),
						)?);
						copied.as_ref().map(|file| file.path.clone())
					};
					if cancelled.load(Ordering::Acquire) {
						return Err("Cancelled");
					}
					let Some(path) = path else {
						return Err("Cancelled");
					};
					let client = client_core::fingerprint::client_builder()
						.redirect(wreq::redirect::Policy::none())
						.connect_timeout(Duration::from_secs(15))
						.read_timeout(Duration::from_secs(30))
						.timeout(Duration::from_secs(300))
						.build()
						.map_err(|_| "Download unavailable")?;
					download(
						&client,
						url,
						&path,
						attachment.size,
						!copying,
						&cancelled,
						&wake_cancel,
						&publish,
					)
					.await?;
					if copying {
						clipboard = Some(copy_media(&path, attachment.is_image(), &cancelled)?);
						if attachment.is_image() {
							copied.take();
						}
					}
					Ok(())
				});
				let copied_ok = copying && result.is_ok();
				if !copied_ok {
					copied.take();
				}
				publish(match result {
					Ok(()) if copying => Status::Copied,
					Ok(()) => Status::Saved,
					Err("Cancelled") => Status::Cancelled,
					Err(error) => Status::Failed(error),
				});
				done.store(true, Ordering::Release);
				context.request_repaint();
				if copied_ok && let Some(owner) = owner {
					// Linux owns the selection while this clipboard object lives; video paste
					// needs its one bounded file until the next copy or session cancellation.
					let _ = owner.recv();
				}
				if let (Some(clipboard), Some(file)) = (clipboard.as_mut(), copied.as_ref())
					&& clear_copied_file(clipboard, &file.path).is_err()
				{
					copy_cleanup_failed.store(true, Ordering::Release);
				}
				drop(clipboard);
				drop(copied);
				if let Some(done) = clipboard_done {
					done.store(true, Ordering::Release);
				}
				context.request_repaint();
			});
		if spawn.is_err() {
			self.job = None;
			self.status = Status::Failed("Download worker unavailable");
			return Err("Download worker unavailable");
		}
		if copying {
			self.clipboard_thread = spawn.ok();
		}
		Ok(())
	}
	pub fn poll(&mut self) -> &Status {
		if let Some(job) = &self.job {
			let done = job.done.load(Ordering::Acquire);
			self.status = job.status.borrow().clone();
			if done {
				self.job = None;
			}
		}
		if self.status == Status::Copied && self.clipboard_owner.is_none() {
			self.status = Status::Cancelled;
		}
		if self.copy_cleanup_failed.swap(false, Ordering::AcqRel) {
			self.status = Status::Failed("Could not release clipboard temporary media");
		}
		&self.status
	}
	pub fn is_active(&self) -> bool {
		self.job.is_some()
			|| (self.clipboard_owner.is_none()
				&& self.clipboard_thread.is_some()
				&& !self.clipboard_done.load(Ordering::Acquire))
	}
	pub fn dismiss(&mut self) {
		self.poll();
		if !self.is_active() {
			self.status = Status::Idle;
		}
	}
	pub fn cancel(&mut self) {
		self.clipboard_owner.take();
		if let Some(job) = &self.job {
			job.cancelled.store(true, Ordering::Release);
			job.wake_cancel.notify_one();
		}
		self.poll();
	}
}
/// Save targets keep the original format for Discord-hosted media; clipboard copies and
/// external embeds fall back to the bounded proxy PNG rendition.
fn embed_download_target(
	media: &model::EmbedMedia,
	copy: bool,
) -> Option<(url::Url, String, &'static str)> {
	if !copy && let Some(found) = discord_original(media) {
		return Some(found);
	}
	let url = [media.proxy_url.as_deref(), media.url.as_deref()]
		.into_iter()
		.flatten()
		.find_map(|source| {
			crate::avatars::embed_url(source, DOWNLOAD_EDGE)
				.and_then(|url| url::Url::parse(&url).ok())
		})?;
	Some((url, "image.png".into(), "image/png"))
}

fn discord_original(media: &model::EmbedMedia) -> Option<(url::Url, String, &'static str)> {
	for source in [media.url.as_deref(), media.proxy_url.as_deref()]
		.into_iter()
		.flatten()
	{
		let Ok(url) = url::Url::parse(source) else {
			continue;
		};
		if url.scheme() != "https"
			|| !matches!(
				url.host_str(),
				Some("cdn.discordapp.com" | "media.discordapp.net")
			)
			|| !url.username().is_empty()
			|| url.password().is_some()
			|| url.port().is_some()
			|| url.fragment().is_some()
		{
			continue;
		}
		let owned = url.clone();
		let segments: Vec<&str> = owned.path_segments()?.collect();
		let file = *segments.last()?;
		let (stem, extension) = file.rsplit_once('.')?;
		let mime = match extension.to_ascii_lowercase().as_str() {
			"gif" => "image/gif",
			"webp" => "image/webp",
			"avif" => "image/avif",
			"png" => "image/png",
			"jpg" | "jpeg" => "image/jpeg",
			"json" => "application/json",
			_ => continue,
		};
		let valid = match segments.as_slice() {
			["stickers" | "emojis", _] => stem.parse::<model::Id>().is_ok_and(|id| id.0 != 0),
			["attachments", channel, id, _] => {
				channel.parse::<model::Id>().is_ok() && id.parse::<model::Id>().is_ok()
			}
			["attachments", channel, message, id, _] => {
				channel.parse::<model::Id>().is_ok()
					&& message.parse::<model::Id>().is_ok()
					&& id.parse::<model::Id>().is_ok()
			}
			_ => false,
		};
		if valid {
			return Some((url, file.to_owned(), mime));
		}
	}
	None
}

impl Drop for Downloads {
	fn drop(&mut self) {
		self.cancel();
	}
}

/// Temporary copy storage; one owner, one file up to MAX_BYTES. A forced termination
/// can leave this OS-temp directory behind, like interrupted explicit downloads.
struct CopyFile {
	root: PathBuf,
	path: PathBuf,
	cleanup_failed: Arc<AtomicBool>,
}
impl CopyFile {
	fn create(filename: &str, cleanup_failed: Arc<AtomicBool>) -> Result<Self, &'static str> {
		let mut random = [0u8; 16];
		getrandom::fill(&mut random).map_err(|_| "Temporary file unavailable")?;
		let suffix: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
		let root = std::env::temp_dir().join(format!("serein-clipboard-{suffix}"));
		#[allow(unused_mut)] // Unix permissions require the mutable builder.
		let mut directory = fs::DirBuilder::new();
		#[cfg(unix)]
		{
			use std::os::unix::fs::DirBuilderExt;
			directory.mode(0o700);
		}
		directory
			.create(&root)
			.map_err(|_| "Cannot create clipboard temporary directory")?;
		let path = root.join(platform::save::safe_filename(filename));
		Ok(Self {
			root,
			path,
			cleanup_failed,
		})
	}
}
impl Drop for CopyFile {
	fn drop(&mut self) {
		if let Err(error) = fs::remove_file(&self.path)
			&& error.kind() != std::io::ErrorKind::NotFound
		{
			self.cleanup_failed.store(true, Ordering::Release);
		}
		if fs::remove_dir(&self.root).is_err() {
			self.cleanup_failed.store(true, Ordering::Release);
		}
	}
}

/// Invalidate our file reference before deletion, without clearing a newer clipboard.
fn clear_copied_file(clipboard: &mut arboard::Clipboard, path: &Path) -> Result<(), &'static str> {
	match clipboard.get().file_list() {
		Ok(paths) if paths.len() == 1 && paths[0] == path => {
			clipboard.clear().map_err(|_| "Could not clear copied file")
		}
		Ok(_) | Err(arboard::Error::ContentNotAvailable) => Ok(()),
		Err(_) => Err("Could not check copied file"),
	}
}

fn copy_size_allowed(width: u32, height: u32) -> bool {
	width > 0 && height > 0 && u64::from(width) * u64::from(height) <= ui::MAX_PASTE_PIXELS as u64
}

fn clipboard_image(path: &Path) -> Result<image::RgbaImage, &'static str> {
	use image::ImageDecoder;
	let mut reader = image::ImageReader::open(path)
		.and_then(|reader| reader.with_guessed_format())
		.map_err(|_| "Could not read copied image")?;
	// Pixels bound the copy budget, not the edge length: a 5K screenshot is wider than the
	// old 4096 px edge limit but still fits the shared 16 million pixel budget.
	let mut limits = image::Limits::default();
	limits.max_alloc = Some(MAX_COPY_ALLOC);
	reader.limits(limits);
	let decoder = reader
		.into_decoder()
		.map_err(|_| "Image cannot be copied within the decode limit")?;
	let (width, height) = decoder.dimensions();
	if !copy_size_allowed(width, height) {
		return Err(COPY_PIXELS_EXCEEDED);
	}
	image::DynamicImage::from_decoder(decoder)
		.map(|image| image.into_rgba8())
		.map_err(|_| "Image could not be decoded")
}
fn copy_media(
	path: &Path,
	image: bool,
	cancelled: &AtomicBool,
) -> Result<arboard::Clipboard, &'static str> {
	let pixels = if image {
		Some(clipboard_image(path)?)
	} else {
		None
	};
	if cancelled.load(Ordering::Acquire) {
		return Err("Cancelled");
	}
	let mut clipboard = arboard::Clipboard::new().map_err(|_| "Clipboard unavailable")?;
	if let Some(pixels) = pixels {
		clipboard.set_image(arboard::ImageData {
			width: pixels.width() as usize,
			height: pixels.height() as usize,
			bytes: std::borrow::Cow::Borrowed(pixels.as_raw()),
		})
	} else {
		clipboard.set().file_list(&[path])
	}
	.map_err(|_| "Could not copy media to clipboard")?;
	Ok(clipboard)
}

pub(crate) fn original_url(attachment: &Attachment) -> Option<url::Url> {
	if !model::valid_attachments(std::slice::from_ref(attachment))
		|| attachment.size == 0
		|| attachment.size > MAX_BYTES
	{
		return None;
	}
	let mut url = url::Url::parse(attachment.media.url.as_deref()?).ok()?;
	// Discord media attachment links identify the same original CDN object.
	// Keep the signed path/query; never fetch a proxy rendition with a different size.
	if url.host_str() == Some("media.discordapp.net") {
		url.set_host(Some("cdn.discordapp.com")).ok()?;
	}
	let path: Vec<_> = url.path_segments()?.collect();
	// Both CDN path forms are in use; forwarded files keep their source message IDs.
	let (channel, id, filename) = match path.as_slice() {
		["attachments", channel, id, filename] => (channel, id, filename),
		["attachments", channel, message, id, filename] if message.parse::<model::Id>().is_ok() => {
			(channel, id, filename)
		}
		_ => return None,
	};
	(url.scheme() == "https"
		&& url.host_str() == Some("cdn.discordapp.com")
		&& url.port_or_known_default() == Some(443)
		&& url.username().is_empty()
		&& url.password().is_none()
		&& url.fragment().is_none()
		&& channel.parse::<model::Id>().is_ok()
		&& *id == attachment.id.to_string()
		&& !filename.is_empty()
		&& !filename.contains('\\')
		&& !["%2f", "%5c"]
			.iter()
			.any(|escape| filename.to_ascii_lowercase().contains(escape))
		&& url.query_pairs().all(|(name, value)| match name.as_ref() {
			"ex" | "is" | "hm" => true,
			// Observed storage selectors from issue #556; preserve them in the signed URL.
			// Unknown selectors and rendition parameters still fail admission.
			"backend" => matches!(value.as_ref(), "b2" | "b3"),
			_ => false,
		}))
	.then_some(url)
}

struct Partial<'a> {
	cleanup_failed: &'a AtomicBool,
	path: PathBuf,
	file: Option<File>,
}
impl<'a> Partial<'a> {
	fn create(destination: &Path, cleanup_failed: &'a AtomicBool) -> Result<Self, &'static str> {
		let parent = destination.parent().ok_or("Invalid save destination")?;
		let mut random = [0u8; 16];
		getrandom::fill(&mut random).map_err(|_| "Temporary file unavailable")?;
		let random: String = random.iter().map(|b| format!("{b:02x}")).collect();
		let path = parent.join(format!(".serein-{random}.partial"));
		let mut options = OpenOptions::new();
		options.write(true).create_new(true);
		#[cfg(unix)]
		{
			use std::os::unix::fs::OpenOptionsExt;
			options.mode(0o600);
		}
		let file = options
			.open(&path)
			.map_err(|_| "Cannot create download file")?;
		Ok(Self {
			path,
			file: Some(file),
			cleanup_failed,
		})
	}
	fn restart(&mut self) -> Result<(), &'static str> {
		let file = self.file.as_mut().expect("partial file");
		file.set_len(0)
			.map_err(|_| "Could not write attachment; check available disk space")?;
		file.seek(SeekFrom::Start(0))
			.map_err(|_| "Could not write attachment; check available disk space")?;
		Ok(())
	}
	fn commit(
		mut self,
		destination: &Path,
		existed: bool,
		cancelled: &AtomicBool,
	) -> Result<(), &'static str> {
		self.file
			.take()
			.expect("partial file")
			.sync_all()
			.map_err(|_| "Could not finish download")?;
		if cancelled.load(Ordering::Acquire) {
			return Err("Cancelled");
		}
		if existed {
			// Native Save dialog explicitly confirms replacement. Rename never truncates
			// the old file on an interrupted network transfer.
			fs::rename(&self.path, destination).map_err(|_| "Could not replace selected file")?;
		} else {
			// Atomic no-clobber publication: a file created meanwhile must survive.
			platform::save::publish_new(&self.path, destination).map_err(|error| {
				if error.kind() == std::io::ErrorKind::AlreadyExists {
					"A file appeared at the destination; choose another name or confirm replacement"
				} else {
					"Could not finish saving attachment; check folder permissions and disk space"
				}
			})?;
		}
		Ok(())
	}
}
impl Drop for Partial<'_> {
	fn drop(&mut self) {
		self.file.take();
		if let Err(error) = fs::remove_file(&self.path)
			&& error.kind() != std::io::ErrorKind::NotFound
		{
			self.cleanup_failed.store(true, Ordering::Release);
		}
	}
}
/// Stream an attachment or embedded image to a destination file with size guards and atomic commit.
///
/// Validates response status, `identity` encoding, and bounds (`MAX_BYTES`). When present, a valid response `Content-Length`
/// supersedes metadata size; otherwise metadata size is used. Chunks are streamed through a
/// temporary `.partial` sibling file and committed atomically once the exact expected byte
/// count is verified. An interrupted transfer resumes by range within the same
/// job for a bounded number of attempts, restarting from the first byte when
/// the server ignores the range, so a large file need not start over on a drop.
/// Requests the attachment, retrying a connection the network dropped before any byte reached the
/// destination. A fresh connection is what a filtered network resets, so a retry is not a duplicate.
/// Whether a response carries no non-identity content encoding.
fn identity(headers: &wreq::header::HeaderMap) -> bool {
	!headers
		.get(wreq::header::CONTENT_ENCODING)
		.is_some_and(|encoding| encoding != "identity")
}

/// Whether a `206` response continues exactly the requested range of `total`.
fn resumed_range(headers: &wreq::header::HeaderMap, start: u64, total: u64) -> bool {
	headers
		.get(wreq::header::CONTENT_RANGE)
		.and_then(|value| value.to_str().ok())
		.is_some_and(|value| {
			let Some((range, whole)) = value
				.strip_prefix("bytes ")
				.and_then(|rest| rest.split_once('/'))
			else {
				return false;
			};
			let Some((first, last)) = range.split_once('-') else {
				return false;
			};
			first.parse::<u64>() == Ok(start)
				&& last.parse::<u64>().ok() == total.checked_sub(1)
				&& whole.parse::<u64>() == Ok(total)
		})
}

async fn request(
	client: &wreq::Client,
	url: &url::Url,
	range: Option<(u64, u64)>,
	cancelled: &AtomicBool,
	wake_cancel: &Notify,
) -> Result<wreq::Response, &'static str> {
	let mut attempt = 0;
	loop {
		attempt += 1;
		if cancelled.load(Ordering::Acquire) {
			return Err("Cancelled");
		}
		let mut outgoing =
			client_core::fingerprint::discord_request(client.get(url.as_str()), url.as_str())
				.header(wreq::header::ACCEPT_ENCODING, "identity");
		if let Some((start, total)) = range {
			outgoing = outgoing.header(wreq::header::RANGE, format!("bytes={start}-{}", total - 1));
		}
		let sent = tokio::select! {
			biased;
			_ = wake_cancel.notified() => return Err("Cancelled"),
			response = outgoing.send() => response,
		};
		match sent {
			Ok(response) => return Ok(response),
			Err(_) if attempt < DOWNLOAD_ATTEMPTS => {
				// The retry opens a new connection; a reset connection is never reused.
				tokio::select! {
					biased;
					_ = wake_cancel.notified() => return Err("Cancelled"),
					_ = tokio::time::sleep(RETRY_DELAY) => {}
				}
			}
			Err(_) => return Err("Attachment download failed"),
		}
	}
}

#[allow(clippy::too_many_arguments)]
async fn download(
	client: &wreq::Client,
	url: url::Url,
	destination: &Path,
	expected: u64,
	allow_replace: bool,
	cancelled: &AtomicBool,
	wake_cancel: &Notify,
	publish: &impl Fn(Status),
) -> Result<(), &'static str> {
	if expected > MAX_BYTES {
		return Err("Attachment must be nonempty and at most 1 GiB");
	}
	let metadata = fs::symlink_metadata(destination);
	let existed = match metadata {
		Ok(meta) if meta.is_file() && allow_replace => true,
		Ok(_) => return Err("Destination exists or is not a regular file"),
		Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
		Err(_) => return Err("Cannot access save destination"),
	};
	if cancelled.load(Ordering::Acquire) {
		return Err("Cancelled");
	}
	let response = request(client, &url, None, cancelled, wake_cancel).await?;
	if response.status() != wreq::StatusCode::OK {
		return Err("Attachment unavailable; reload the conversation and try again");
	}
	if response
		.headers()
		.get(wreq::header::CONTENT_ENCODING)
		.is_some_and(|encoding| encoding != "identity")
	{
		return Err("Unexpected attachment encoding; reload the conversation");
	}
	let expected = if expected == 0 {
		// Only the validated embedded-image entry point supplies an unknown size.
		if !response
			.headers()
			.get(wreq::header::CONTENT_TYPE)
			.and_then(|value| value.to_str().ok())
			.is_some_and(|value| {
				let mime = value.split(';').next().unwrap_or("").trim();
				[
					"image/png",
					"image/gif",
					"image/webp",
					"image/jpeg",
					"image/avif",
					"application/json",
				]
				.iter()
				.any(|ok| mime.eq_ignore_ascii_case(ok))
			}) {
			return Err("Embedded image did not return a supported image");
		}
		response
			.headers()
			.get(wreq::header::CONTENT_LENGTH)
			.and_then(|value| value.to_str().ok())
			.and_then(|value| value.parse::<u64>().ok())
			.filter(|length| (1..=MAX_BYTES).contains(length))
			.ok_or("Embedded image needs a nonempty Content-Length of at most 1 GiB")?
	} else if let Some(length) = response.content_length() {
		if length == 0 || length > MAX_BYTES {
			return Err("Attachment must be nonempty and at most 1 GiB");
		}
		length
	} else {
		expected
	};
	let response = response;
	let cleanup_failed = AtomicBool::new(false);
	let mut partial = Partial::create(destination, &cleanup_failed)?;
	let result = async move {
		let mut current = response;
		let mut received = 0u64;
		let mut repaint = Instant::now();
		let mut resumes = RESUME_ATTEMPTS;
		publish(Status::Downloading {
			received,
			total: expected,
		});
		loop {
			let mut response_body = std::pin::pin!(current.bytes_stream());
			let mut failure = None;
			loop {
				if cancelled.load(Ordering::Acquire) {
					return Err("Cancelled");
				}
				let chunk = tokio::select! {
					biased;
					_ = wake_cancel.notified() => return Err("Cancelled"),
					_ = tokio::time::sleep(TRANSFER_IDLE) => Err("Attachment transfer interrupted"),
					chunk = futures_util::StreamExt::next(&mut response_body) => {
						chunk.transpose().map_err(|_| "Attachment transfer interrupted")
					}
				};
				let chunk = match chunk {
					Ok(Some(chunk)) => chunk,
					Ok(None) => break,
					Err(error) => {
						failure = Some(error);
						break;
					}
				};
				received = received
					.checked_add(chunk.len() as u64)
					.ok_or("Attachment exceeds download limit")?;
				if received > expected || received > MAX_BYTES {
					return Err("Attachment exceeds download limit");
				}
				// wreq supplies transport chunks; split disk writes without retaining a file buffer.
				for block in chunk.chunks(32 * 1024) {
					if cancelled.load(Ordering::Acquire) {
						return Err("Cancelled");
					}
					partial
						.file
						.as_mut()
						.expect("partial file")
						.write_all(block)
						.map_err(|_| "Could not write attachment; check available disk space")?;
				}
				if repaint.elapsed() >= Duration::from_millis(100) {
					publish(Status::Downloading {
						received,
						total: expected,
					});
					repaint = Instant::now();
				}
			}
			if failure.is_none() && received == expected {
				if cancelled.load(Ordering::Acquire) {
					return Err("Cancelled");
				}
				return partial.commit(destination, existed, cancelled);
			}
			let transfer_error = failure.unwrap_or("Attachment transfer incomplete");
			if resumes == 0 {
				return Err(transfer_error);
			}
			resumes -= 1;
			tokio::select! {
				biased;
				_ = wake_cancel.notified() => return Err("Cancelled"),
				_ = tokio::time::sleep(RETRY_DELAY) => {}
			}
			if cancelled.load(Ordering::Acquire) {
				return Err("Cancelled");
			}
			// Continue the partial file by range when the server honors it; a
			// server that ignores the range (or answers unusably) restarts the
			// transfer from the first byte instead of appending a mismatched body.
			let ranged = received > 0;
			match request(
				client,
				&url,
				ranged.then_some((received, expected)),
				cancelled,
				wake_cancel,
			)
			.await
			{
				Ok(next)
					if ranged
						&& next.status() == wreq::StatusCode::PARTIAL_CONTENT
						&& identity(next.headers())
						&& next
							.content_length()
							.is_none_or(|length| length == expected - received)
						&& resumed_range(next.headers(), received, expected) =>
				{
					current = next;
				}
				Ok(next) if next.status() == wreq::StatusCode::OK && identity(next.headers()) => {
					if ranged {
						partial.restart()?;
						received = 0;
					}
					current = next;
				}
				Ok(_) => {
					if !ranged {
						return Err(transfer_error);
					}
					partial.restart()?;
					received = 0;
					current = match request(client, &url, None, cancelled, wake_cancel).await {
						Ok(next)
							if next.status() == wreq::StatusCode::OK
								&& identity(next.headers()) =>
						{
							next
						}
						Ok(_) => {
							return Err(
								"Attachment unavailable; reload the conversation and try again",
							);
						}
						Err("Cancelled") => return Err("Cancelled"),
						Err(_) => return Err(transfer_error),
					};
				}
				Err("Cancelled") => return Err("Cancelled"),
				Err(_) => return Err(transfer_error),
			}
			publish(Status::Downloading {
				received,
				total: expected,
			});
		}
	}
	.await;
	if cleanup_failed.load(Ordering::Acquire) {
		Err(if result.is_ok() {
			"Attachment saved, but its temporary file could not be removed"
		} else {
			"Download stopped, but its temporary file could not be removed"
		})
	} else {
		result
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use tokio::io::{AsyncReadExt, AsyncWriteExt};
	#[test]
	fn cancelling_copy_cannot_restore_a_late_copied_status() {
		let (owner, _keep_alive) = std::sync::mpsc::sync_channel(0);
		let (status, receive) = watch::channel(Status::Downloading {
			received: 0,
			total: 1,
		});
		let done = Arc::new(AtomicBool::new(false));
		let mut downloads = Downloads {
			clipboard_owner: Some(owner),
			job: Some(Job {
				cancelled: Arc::new(AtomicBool::new(false)),
				wake_cancel: Arc::new(Notify::new()),
				status: receive,
				done: done.clone(),
			}),
			status: Status::Idle,
			clipboard_thread: None,
			clipboard_done: Arc::new(AtomicBool::new(false)),
			copy_cleanup_failed: Arc::new(AtomicBool::new(false)),
		};
		downloads.cancel();
		status.send_replace(Status::Copied);
		done.store(true, Ordering::Release);
		assert_eq!(downloads.poll(), &Status::Cancelled);
		assert!(!downloads.is_active());
		downloads.status = Status::Copied;
		downloads.cancel();
		assert_eq!(downloads.poll(), &Status::Cancelled);
	}

	#[test]
	fn copied_images_decode_with_limits_and_temporary_files_are_removed() {
		let failed = Arc::new(AtomicBool::new(false));
		let file = CopyFile::create("../../CON.png", failed.clone()).unwrap();
		assert_eq!(file.path.parent(), Some(file.root.as_path()));
		let root = file.root.clone();
		image::RgbaImage::from_pixel(2, 1, image::Rgba([20, 40, 60, 255]))
			.save_with_format(&file.path, image::ImageFormat::Png)
			.unwrap();
		let pixels = clipboard_image(&file.path).unwrap();
		assert_eq!(pixels.dimensions(), (2, 1));
		assert_eq!(pixels.as_raw(), &[20, 40, 60, 255, 20, 40, 60, 255]);
		// A 4.2 megapixel image used to be refused; copied images now share the paste budget.
		image::RgbaImage::new(4096, 1025)
			.save_with_format(&file.path, image::ImageFormat::Png)
			.unwrap();
		assert_eq!(
			clipboard_image(&file.path).unwrap().dimensions(),
			(4096, 1025)
		);
		fs::write(&file.path, b"not an image").unwrap();
		assert!(clipboard_image(&file.path).is_err());
		assert!(copy_media(&file.path, false, &AtomicBool::new(true)).is_err());
		drop(file);
		assert!(!root.exists());
		assert!(!failed.load(Ordering::Acquire));
	}

	#[test]
	fn copied_images_use_the_same_pixel_budget_as_pasted_images() {
		assert!(copy_size_allowed(1920, 1080));
		assert!(copy_size_allowed(4096, 1025));
		assert!(copy_size_allowed(5120, 2880));
		assert!(!copy_size_allowed(4097, 4097));
		assert!(!copy_size_allowed(0, 10));
		assert!(!copy_size_allowed(65535, 65535));
	}

	#[test]
	#[ignore = "Explicit native check: replaces the system clipboard with synthetic media"]
	fn native_media_clipboard_roundtrip() {
		let failed = Arc::new(AtomicBool::new(false));
		let file = CopyFile::create("synthetic.png", failed.clone()).unwrap();
		image::RgbaImage::from_pixel(2, 1, image::Rgba([20, 40, 60, 255]))
			.save_with_format(&file.path, image::ImageFormat::Png)
			.unwrap();
		let cancelled = AtomicBool::new(false);
		let mut clipboard = copy_media(&file.path, true, &cancelled).unwrap();
		let pixels = clipboard.get_image().unwrap();
		assert_eq!((pixels.width, pixels.height), (2, 1));
		assert_eq!(pixels.bytes.as_ref(), &[20, 40, 60, 255, 20, 40, 60, 255]);
		drop(clipboard);
		let video = CopyFile::create("synthetic.mp4", failed.clone()).unwrap();
		fs::write(&video.path, b"synthetic video file clipboard payload").unwrap();
		let mut clipboard = copy_media(&video.path, false, &cancelled).unwrap();
		assert_eq!(
			clipboard.get().file_list().unwrap(),
			vec![video.path.clone()]
		);
		clear_copied_file(&mut clipboard, &video.path).unwrap();
		assert!(matches!(
			clipboard.get().file_list(),
			Err(arboard::Error::ContentNotAvailable)
		));
		clipboard.set_text("synthetic newer clipboard").unwrap();
		clear_copied_file(&mut clipboard, &video.path).unwrap();
		assert_eq!(clipboard.get_text().unwrap(), "synthetic newer clipboard");
		clipboard.clear().unwrap();
		drop(clipboard);
		drop(video);
		drop(file);
		assert!(!failed.load(Ordering::Acquire));
	}

	fn attachment() -> Attachment {
		Attachment { duration_ms: None, waveform: Vec::new(), id: model::Id(2), filename: "synthetic image.png".into(), description: None,
            content_type: Some("image/png".into()), size: 1024, spoiler: false,
            media: model::EmbedMedia { url: Some("https://cdn.discordapp.com/attachments/1/2/synthetic%20image.png?ex=123&is=123&hm=abc".into()), ..Default::default() } }
	}
	async fn endpoint(
		body: Vec<u8>,
		chunked: bool,
		truncated: bool,
	) -> (url::Url, tokio::task::JoinHandle<()>) {
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let url = url::Url::parse(&format!(
			"http://{}/attachment",
			listener.local_addr().unwrap()
		))
		.unwrap();
		let task = tokio::spawn(async move {
			let (mut socket, _) = listener.accept().await.unwrap();
			let mut request = Vec::new();
			let mut byte = [0u8; 1];
			while !request.ends_with(b"\r\n\r\n") && request.len() < 8192 {
				socket.read_exact(&mut byte).await.unwrap();
				request.push(byte[0]);
			}
			let headers = String::from_utf8(request).unwrap().to_ascii_lowercase();
			assert!(
				!headers.contains("authorization:") && !headers.contains("proxy-authorization:")
			);
			assert!(headers.contains("accept-encoding: identity"));
			let header = if chunked {
				"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".into()
			} else {
				format!(
					"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
					body.len() + usize::from(truncated)
				)
			};
			if socket.write_all(header.as_bytes()).await.is_err() {
				return;
			}
			for block in body.chunks(1024) {
				if chunked
					&& socket
						.write_all(format!("{:x}\r\n", block.len()).as_bytes())
						.await
						.is_err()
				{
					return;
				}
				if socket.write_all(block).await.is_err() {
					return;
				}
				if chunked && socket.write_all(b"\r\n").await.is_err() {
					return;
				}
			}
			if chunked {
				let _ = socket.write_all(b"0\r\n\r\n").await;
			}
		});
		(url, task)
	}
	#[tokio::test]
	async fn invalid_copy_admission_updates_visible_failure() {
		let mut downloads = Downloads::default();
		let mut image = attachment();
		image.size = 0;
		assert!(
			downloads
				.start_copy(
					image.clone(),
					&tokio::runtime::Handle::current(),
					&eframe::egui::Context::default()
				)
				.is_err()
		);
		assert_eq!(
			downloads.poll(),
			&Status::Failed("Attachment download unavailable")
		);
		image.size = 1024;
		image.media.url = Some("https://untrusted.example/image.png".into());
		assert!(
			downloads
				.start_copy(
					image,
					&tokio::runtime::Handle::current(),
					&eframe::egui::Context::default()
				)
				.is_err()
		);
		assert_eq!(
			downloads.poll(),
			&Status::Failed("Attachment download unavailable")
		);
		assert!(!downloads.is_active());
	}

	#[tokio::test]
	async fn embedded_image_download_requires_bounded_png_length() {
		let failed = Arc::new(AtomicBool::new(false));
		let file = CopyFile::create("image.png", failed.clone()).unwrap();
		let client = wreq::Client::builder()
			.no_proxy()
			.redirect(wreq::redirect::Policy::none())
			.timeout(Duration::from_secs(5))
			.build()
			.unwrap();
		let cancelled = AtomicBool::new(false);
		let wake = Notify::new();
		let mut body = std::io::Cursor::new(Vec::new());
		image::RgbaImage::from_pixel(2, 1, image::Rgba([20, 40, 60, 255]))
			.write_to(&mut body, image::ImageFormat::Png)
			.unwrap();
		let body = body.into_inner();
		let (url, server) = endpoint(body.clone(), false, false).await;
		download(
			&client,
			url,
			&file.path,
			0,
			false,
			&cancelled,
			&wake,
			&|_| {},
		)
		.await
		.unwrap();
		server.await.unwrap();
		assert_eq!(fs::read(&file.path).unwrap(), body);
		// A header is mandatory; a truncated declared body cannot replace a saved file.
		for (chunked, truncated) in [(true, false), (false, true)] {
			let (url, server) = endpoint(body.clone(), chunked, truncated).await;
			assert!(
				download(
					&client,
					url,
					&file.path,
					0,
					true,
					&cancelled,
					&wake,
					&|_| {}
				)
				.await
				.is_err()
			);
			server.await.unwrap();
			assert_eq!(fs::read(&file.path).unwrap(), body);
		}
		for headers in [
			"Content-Length: 0\r\nContent-Type: image/png\r\n",
			"Content-Length: 16777217\r\nContent-Type: image/png\r\n",
			"Content-Length: 10\r\nContent-Type: image/jpeg\r\n",
			"Content-Length: 10\r\n",
		] {
			let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
			let url = url::Url::parse(&format!("http://{}/image", listener.local_addr().unwrap()))
				.unwrap();
			let server = tokio::spawn(async move {
				let (mut socket, _) = listener.accept().await.unwrap();
				let mut request = [0; 8192];
				let _ = socket.read(&mut request).await.unwrap();
				socket
					.write_all(
						format!("HTTP/1.1 200 OK\r\n{headers}Connection: close\r\n\r\n").as_bytes(),
					)
					.await
					.unwrap();
			});
			assert!(
				download(
					&client,
					url,
					&file.path,
					0,
					true,
					&cancelled,
					&wake,
					&|_| {}
				)
				.await
				.is_err()
			);
			server.await.unwrap();
			assert_eq!(fs::read(&file.path).unwrap(), body);
			assert_eq!(fs::read_dir(&file.root).unwrap().count(), 1);
		}
		drop(file);
		assert!(!failed.load(Ordering::Acquire));
	}

	#[test]
	fn media_video_links_resolve_to_the_signed_original() {
		let mut video = attachment();
		video.filename = "synthetic.MOV".into();
		video.content_type = Some("video/quicktime".into());
		let query = "ex=123&is=123&hm=abc";
		for host in ["cdn.discordapp.com", "media.discordapp.net"] {
			video.media.url = Some(format!(
				"https://{host}/attachments/1/2/synthetic.MOV?{query}"
			));
			let original = original_url(&video).unwrap();
			assert!(video.is_video());
			assert_eq!(
				original.as_str(),
				format!("https://cdn.discordapp.com/attachments/1/2/synthetic.MOV?{query}")
			);
		}
		for url in [
			"https://media.discordapp.net.evil.test/attachments/1/2/synthetic.MOV",
			"http://media.discordapp.net/attachments/1/2/synthetic.MOV",
			"https://user@media.discordapp.net/attachments/1/2/synthetic.MOV",
			"https://media.discordapp.net:444/attachments/1/2/synthetic.MOV",
			"https://media.discordapp.net/attachments/1/99/synthetic.MOV",
			"https://media.discordapp.net/attachments/1/2/synthetic.MOV?format=webp",
			"https://media.discordapp.net/attachments/1/2/%2fapi",
			"https://media.discordapp.net/attachments/1/2/synthetic.MOV#fragment",
		] {
			video.media.url = Some(url.into());
			assert!(original_url(&video).is_none());
		}
	}
	#[test]
	fn storage_backend_selectors_preserve_original_attachment_urls() {
		let mut file = attachment();
		for (filename, content_type) in [
			("2026-10-03_150804_compressed.mp4", "video/mp4"),
			("voice-message.ogg", "audio/ogg"),
			("synthetic.bin", "application/octet-stream"),
		] {
			file.filename = filename.into();
			file.content_type = Some(content_type.into());
			for host in ["cdn.discordapp.com", "media.discordapp.net"] {
				for ids in ["1/2", "1/3/2"] {
					for backend in ["b2", "b3"] {
						let path = format!(
							"attachments/{ids}/{filename}?backend={backend}&ex=123&is=123&hm=abc"
						);
						file.media.url = Some(format!("https://{host}/{path}"));
						assert_eq!(
							original_url(&file).unwrap().as_str(),
							format!("https://cdn.discordapp.com/{path}")
						);
					}
				}
			}
		}
	}

	#[test]
	fn embed_saves_keep_original_format_but_copies_use_proxy_png() {
		let sticker = model::EmbedMedia {
			url: Some(
				"https://media.discordapp.net/stickers/1039992459209490513.webp?size=160&animated=true&name=SHIGGY"
					.into(),
			),
			..Default::default()
		};
		let (url, filename, mime) = super::embed_download_target(&sticker, false).unwrap();
		assert_eq!(url.path(), "/stickers/1039992459209490513.webp");
		assert_eq!(filename, "1039992459209490513.webp");
		assert_eq!(mime, "image/webp");

		let (url, filename, mime) = super::embed_download_target(&sticker, true).unwrap();
		assert_eq!(filename, "image.png");
		assert_eq!(mime, "image/png");
		assert!(
			url.query().unwrap_or_default().contains("format=png"),
			"{url}"
		);

		let emoji = model::EmbedMedia {
			url: Some("https://cdn.discordapp.com/emojis/999.gif?size=48".into()),
			..Default::default()
		};
		let (url, filename, mime) = super::embed_download_target(&emoji, false).unwrap();
		assert_eq!(url.path(), "/emojis/999.gif");
		assert_eq!(filename, "999.gif");
		assert_eq!(mime, "image/gif");

		let attachment = model::EmbedMedia {
			url: Some(
				"https://cdn.discordapp.com/attachments/1/2/photo.gif?ex=123&is=123&hm=abc".into(),
			),
			..Default::default()
		};
		let (url, filename, mime) = super::embed_download_target(&attachment, false).unwrap();
		assert_eq!(url.path(), "/attachments/1/2/photo.gif");
		assert_eq!(filename, "photo.gif");
		assert_eq!(mime, "image/gif");

		let external = model::EmbedMedia {
			url: Some("https://media.tenor.com/abc.gif".into()),
			proxy_url: Some(
				"https://images-ext-1.discordapp.net/external/aaaaaaaaaaaaaaaa/https/media.tenor.com/abc.gif"
					.into(),
			),
			..Default::default()
		};
		let (url, filename, mime) = super::embed_download_target(&external, false).unwrap();
		assert_eq!(filename, "image.png");
		assert_eq!(mime, "image/png");
		assert!(url.host_str().unwrap().contains("discordapp.net"), "{url}");

		let evil = model::EmbedMedia {
			url: Some("https://cdn.discordapp.com.evil.test/stickers/7.webp".into()),
			..Default::default()
		};
		assert!(super::embed_download_target(&evil, false).is_none());
	}

	#[test]
	fn storage_backend_selectors_keep_query_and_size_guards() {
		let mut file = attachment();
		let source = "https://cdn.discordapp.com/attachments/1/2/synthetic.png";
		for query in [
			"backend",
			"backend=",
			"backend=b4",
			"backend=B2",
			"backend=https%3A%2F%2Fevil.test",
			"backend=b2%26width%3D1",
			"backend=b2&backend=unknown",
			"backend=b2&format=webp",
			"backend=b2&width=640",
			"backend=b2&height=480",
			"backend=b2&size=512",
			"backend=b2&quality=80",
		] {
			file.media.url = Some(format!("{source}?ex=123&is=123&hm=abc&{query}"));
			assert!(original_url(&file).is_none(), "{query}");
		}
		file.media.url = Some(format!("{source}?backend=b2&hm={}", "a".repeat(2048)));
		assert!(original_url(&file).is_none());
		file.media.url = Some(format!("{source}?backend=b2&ex=123&is=123&hm=abc"));
		for size in [0, MAX_BYTES + 1] {
			file.size = size;
			assert!(original_url(&file).is_none());
		}
		file.size = MAX_BYTES;
		assert!(original_url(&file).is_some());
	}

	#[test]
	fn message_scoped_attachment_paths_keep_admission_guards() {
		let mut file = attachment();
		file.filename = "voice-message.ogg".into();
		file.content_type = Some("audio/ogg".into());
		for host in ["cdn.discordapp.com", "media.discordapp.net"] {
			for path in [
				"attachments/1/0/2/voice-message.ogg",
				"attachments/1/message/2/voice-message.ogg",
				"attachments/1/18446744073709551616/2/voice-message.ogg",
				"attachments/1/%33/2/voice-message.ogg",
				"attachments/1/3/99/voice-message.ogg",
				"attachments/1/2/3/voice-message.ogg",
				"attachments/1/3/2/extra/voice-message.ogg",
				"attachments/0/3/2/voice-message.ogg",
				"attachments/1/3/2/",
				"attachments/1/3/2/%2Fvoice-message.ogg",
				"attachments/1/3/2/voice-message%5C.ogg",
				"attachments/1/3/2/voice-message.ogg?width=1",
				"attachments/1/3/2/voice-message.ogg#fragment",
			] {
				file.media.url = Some(format!("https://{host}/{path}"));
				assert!(original_url(&file).is_none(), "{host}/{path}");
			}
		}
		for origin in [
			"http://cdn.discordapp.com",
			"https://cdn.discordapp.com.evil.test",
			"https://user@cdn.discordapp.com",
			"https://cdn.discordapp.com:444",
			"https://127.0.0.1",
		] {
			file.media.url = Some(format!("{origin}/attachments/1/3/2/voice-message.ogg"));
			assert!(original_url(&file).is_none(), "{origin}");
		}
	}

	/// Verify explicit download admission guards, transfer limits, cancellation cleanup, and atomic destination commit.
	#[tokio::test]
	async fn explicit_download_stream_limits_cancel_and_atomic_replacement() {
		let mut image = attachment();
		assert!(original_url(&image).is_some());
		// Admission depends on a bounded original CDN target, not an image MIME type.
		image.filename = "synthetic file.bin".into();
		image.media.url = Some(
			"https://cdn.discordapp.com/attachments/1/2/synthetic%20file.bin?ex=123&is=123&hm=abc"
				.into(),
		);
		for kind in [
			Some("application/pdf"),
			Some("application/octet-stream"),
			None,
		] {
			image.content_type = kind.map(str::to_owned);
			assert!(!image.is_image());
			assert!(original_url(&image).is_some());
		}
		for size in [0, MAX_BYTES + 1] {
			image.size = size;
			assert!(original_url(&image).is_none());
		}
		image.size = MAX_BYTES;
		assert!(original_url(&image).is_some());
		image.size = 1024;
		for url in [
			"http://cdn.discordapp.com/attachments/1/2/a.png",
			"https://cdn.discordapp.com.evil.test/attachments/1/2/a.png",
			"https://user@cdn.discordapp.com/attachments/1/2/a.png",
			"https://cdn.discordapp.com:444/attachments/1/2/a.png",
			"https://cdn.discordapp.com/attachments/1/99/a.png",
			"https://cdn.discordapp.com/attachments/1/2/a.png?width=1",
			"https://cdn.discordapp.com/attachments/1/2/%2fapi",
			"https://cdn.discordapp.com/attachments/1/2/a.png#fragment",
			"https://127.0.0.1/attachments/1/2/a.png",
		] {
			image.media.url = Some(url.into());
			assert!(original_url(&image).is_none());
		}
		let root =
			std::env::temp_dir().join(format!("serein-download-tests-{}", std::process::id()));
		fs::create_dir_all(&root).unwrap();
		let destination = root.join("chosen.bin");
		let client = wreq::Client::builder()
			.no_proxy()
			.redirect(wreq::redirect::Policy::none())
			.timeout(Duration::from_secs(5))
			.build()
			.unwrap();
		let cancelled = AtomicBool::new(false);
		let wake = Notify::new();
		// Preserve arbitrary binary bytes (including NUL and invalid UTF-8) without decoding.
		let content: Vec<u8> = (0..=255).cycle().take(64 * 1024).collect();
		let (url, task) = endpoint(content.clone(), false, false).await;
		download(
			&client,
			url,
			&destination,
			content.len() as u64,
			false,
			&cancelled,
			&wake,
			&|_| {},
		)
		.await
		.unwrap();
		task.await.unwrap();
		assert_eq!(fs::read(&destination).unwrap(), content);
		// A failed or oversized stream cannot truncate the existing destination.
		for (chunked, truncated, expected) in
			[(true, false, 1024), (false, true, content.len() as u64 + 1)]
		{
			let (url, task) = endpoint(content.clone(), chunked, truncated).await;
			assert!(
				download(
					&client,
					url,
					&destination,
					expected,
					true,
					&cancelled,
					&wake,
					&|_| {}
				)
				.await
				.is_err()
			);
			task.await.unwrap();
			assert_eq!(fs::read(&destination).unwrap(), content);
			assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
		}
		// Explicit overwrite publishes only the complete new file.
		let replacement = vec![91; 8192];
		let (url, task) = endpoint(replacement.clone(), false, false).await;
		download(
			&client,
			url,
			&destination,
			replacement.len() as u64,
			true,
			&cancelled,
			&wake,
			&|_| {},
		)
		.await
		.unwrap();
		task.await.unwrap();
		assert_eq!(fs::read(&destination).unwrap(), replacement);
		// Cancellation after partial creation leaves the previous file and no partial sibling.
		let (url, task) = endpoint(content.clone(), false, false).await;
		assert_eq!(
			download(
				&client,
				url,
				&destination,
				content.len() as u64,
				true,
				&cancelled,
				&wake,
				&|_| {
					cancelled.store(true, Ordering::Release);
					wake.notify_one();
				}
			)
			.await,
			Err("Cancelled")
		);
		task.await.unwrap();
		assert_eq!(fs::read(&destination).unwrap(), replacement);
		assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
		cancelled.store(false, Ordering::Release);
		let wake = Notify::new();
		// An unrelated file appearing during a new save is never overwritten.
		fs::remove_file(&destination).unwrap();
		let (url, task) = endpoint(content.clone(), false, false).await;
		assert!(
			download(
				&client,
				url,
				&destination,
				content.len() as u64,
				false,
				&cancelled,
				&wake,
				&|_| {
					fs::write(&destination, b"unrelated").unwrap();
				}
			)
			.await
			.is_err()
		);
		task.await.unwrap();
		assert_eq!(fs::read(&destination).unwrap(), b"unrelated");
		assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
		// A stalled HTTP body is interrupted by cancellation, not the long request timeout.
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let url = url::Url::parse(&format!(
			"http://{}/stalled",
			listener.local_addr().unwrap()
		))
		.unwrap();
		let server = tokio::spawn(async move {
			let (mut socket, _) = listener.accept().await.unwrap();
			let mut request = [0; 8192];
			let _ = socket.read(&mut request).await.unwrap();
			socket
				.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1024\r\n\r\n")
				.await
				.unwrap();
			std::future::pending::<()>().await;
		});
		let cancelled = Arc::new(AtomicBool::new(false));
		let wake = Arc::new(Notify::new());
		let flag = cancelled.clone();
		let notify = wake.clone();
		let cancel = tokio::spawn(async move {
			tokio::time::sleep(Duration::from_millis(50)).await;
			flag.store(true, Ordering::Release);
			notify.notify_one();
		});
		assert_eq!(
			tokio::time::timeout(
				Duration::from_secs(2),
				download(
					&client,
					url,
					&destination,
					1024,
					true,
					&cancelled,
					&wake,
					&|_| {}
				)
			)
			.await
			.unwrap(),
			Err("Cancelled")
		);
		cancel.await.unwrap();
		server.abort();
		assert_eq!(fs::read(&destination).unwrap(), b"unrelated");
		assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
		// Filesystem cleanup failures are signalled rather than silently reported as success.
		let cleanup_failed = AtomicBool::new(false);
		let mut partial = Partial::create(&destination, &cleanup_failed).unwrap();
		let partial_path = partial.path.clone();
		partial.file.take();
		fs::remove_file(&partial_path).unwrap();
		fs::create_dir(&partial_path).unwrap();
		drop(partial);
		assert!(cleanup_failed.load(Ordering::Acquire));
		fs::remove_dir(&partial_path).unwrap();
		fs::remove_dir_all(root).unwrap();
	}

	/// Verify that attachment downloads succeed when response `Content-Length` differs from metadata size within `MAX_BYTES`.
	#[tokio::test]
	async fn attachment_download_accepts_cdn_content_length_differing_from_metadata_size() {
		let root = std::env::temp_dir().join(format!(
			"serein-download-test-mismatch-{}",
			std::process::id()
		));
		fs::create_dir_all(&root).unwrap();
		let destination = root.join("mismatch.bin");
		let client = wreq::Client::builder()
			.no_proxy()
			.redirect(wreq::redirect::Policy::none())
			.timeout(Duration::from_secs(5))
			.build()
			.unwrap();
		let cancelled = AtomicBool::new(false);
		let wake = Notify::new();
		let content: Vec<u8> = (0..=255).cycle().take(32 * 1024).collect();
		// When Discord CDN returns a Content-Length that differs from the message
		// metadata size (e.g. EXIF stripped, recompressed, or client metadata drift),
		// download succeeds as long as Content-Length is within MAX_BYTES.
		for metadata_size in [content.len() as u64 + 1024, content.len() as u64 - 1024] {
			let (url, task) = endpoint(content.clone(), false, false).await;
			download(
				&client,
				url,
				&destination,
				metadata_size,
				true,
				&cancelled,
				&wake,
				&|_| {},
			)
			.await
			.expect("download accepts CDN Content-Length within MAX_BYTES");
			task.await.unwrap();
			assert_eq!(fs::read(&destination).unwrap(), content);
		}
		let _ = fs::remove_dir_all(&root);
	}

	/// Verify chunked transfer fallback to metadata size, zero-length rejection, and `MAX_BYTES` enforcement.
	#[tokio::test]
	async fn attachment_download_validates_content_length_bounds_and_fallback() {
		let root = std::env::temp_dir().join(format!(
			"serein-download-test-bounds-{}",
			std::process::id()
		));
		fs::create_dir_all(&root).unwrap();
		let destination = root.join("bounds.bin");
		let client = wreq::Client::builder()
			.no_proxy()
			.redirect(wreq::redirect::Policy::none())
			.timeout(Duration::from_secs(5))
			.build()
			.unwrap();
		let cancelled = AtomicBool::new(false);
		let wake = Notify::new();
		let content: Vec<u8> = (0..=255).cycle().take(16 * 1024).collect();

		// 1. Missing Content-Length header (chunked transfer) falls back to metadata size.
		// When received bytes match metadata size, download succeeds.
		let (url, task) = endpoint(content.clone(), true, false).await;
		download(
			&client,
			url,
			&destination,
			content.len() as u64,
			true,
			&cancelled,
			&wake,
			&|_| {},
		)
		.await
		.expect("download succeeds when chunked body matches metadata size fallback");
		task.await.unwrap();
		assert_eq!(fs::read(&destination).unwrap(), content);

		// If chunked body does not match metadata size, transfer fails and cleans up.
		fs::remove_file(&destination).unwrap();
		let (url, task) = endpoint(content.clone(), true, false).await;
		assert_eq!(
			download(
				&client,
				url,
				&destination,
				content.len() as u64 + 1024,
				true,
				&cancelled,
				&wake,
				&|_| {},
			)
			.await,
			Err("Attachment transfer incomplete")
		);
		task.await.unwrap();
		assert!(!destination.exists());
		assert_eq!(fs::read_dir(&root).unwrap().count(), 0);

		// 2. Zero-byte Content-Length is rejected without creating or committing partial files.
		let (url, task) = endpoint(Vec::new(), false, false).await;
		assert_eq!(
			download(
				&client,
				url,
				&destination,
				1024,
				true,
				&cancelled,
				&wake,
				&|_| {},
			)
			.await,
			Err("Attachment must be nonempty and at most 1 GiB")
		);
		task.await.unwrap();
		assert!(!destination.exists());
		assert_eq!(fs::read_dir(&root).unwrap().count(), 0);

		// 3. Content-Length exceeding MAX_BYTES is rejected before writing chunks to disk.
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let url = url::Url::parse(&format!(
			"http://{}/oversized",
			listener.local_addr().unwrap()
		))
		.unwrap();
		let server = tokio::spawn(async move {
			let (mut socket, _) = listener.accept().await.unwrap();
			let mut request = [0u8; 8192];
			let _ = socket.read(&mut request).await.unwrap();
			let _ = socket
				.write_all(
					format!(
						"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
						MAX_BYTES + 1
					)
					.as_bytes(),
				)
				.await;
		});
		assert_eq!(
			download(
				&client,
				url,
				&destination,
				1024,
				true,
				&cancelled,
				&wake,
				&|_| {},
			)
			.await,
			Err("Attachment must be nonempty and at most 1 GiB")
		);
		server.await.unwrap();
		assert!(!destination.exists());
		assert_eq!(fs::read_dir(&root).unwrap().count(), 0);

		let _ = fs::remove_dir_all(&root);
	}

	/// A filtered network resets fresh connections; one dropped request must not lose the save.
	#[tokio::test]
	async fn a_reset_request_is_retried_before_the_download_fails() {
		let root =
			std::env::temp_dir().join(format!("serein-download-retry-{}", std::process::id()));
		fs::create_dir_all(&root).unwrap();
		let destination = root.join("retried.bin");
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let url = url::Url::parse(&format!(
			"http://{}/retried",
			listener.local_addr().unwrap()
		))
		.unwrap();
		let content = b"synthetic retried attachment bytes".to_vec();
		let body = content.clone();
		let server = tokio::spawn(async move {
			// The first connection dies after its request, as a filtered network drops a fresh
			// TLS handshake; only the retried connection is answered.
			let (mut first, _) = listener.accept().await.unwrap();
			let mut request = [0u8; 4096];
			let _ = first.read(&mut request).await.unwrap();
			drop(first);
			let (mut second, _) = listener.accept().await.unwrap();
			let mut request = [0u8; 4096];
			let _ = second.read(&mut request).await.unwrap();
			second
				.write_all(
					format!(
						"HTTP/1.1 200 OK
Content-Type: application/octet-stream
Content-Length: {}
Connection: close

",
						body.len()
					)
					.as_bytes(),
				)
				.await
				.unwrap();
			second.write_all(&body).await.unwrap();
		});
		let client = wreq::Client::builder()
			.no_proxy()
			.redirect(wreq::redirect::Policy::none())
			.timeout(Duration::from_secs(5))
			.build()
			.unwrap();
		let cancelled = AtomicBool::new(false);
		let wake = Notify::new();
		download(
			&client,
			url,
			&destination,
			content.len() as u64,
			false,
			&cancelled,
			&wake,
			&|_| {},
		)
		.await
		.unwrap();
		server.await.unwrap();
		assert_eq!(fs::read(&destination).unwrap(), content);
		let _ = fs::remove_dir_all(&root);
	}

	/// A transfer dropped mid-file resumes by range instead of starting over or failing.
	#[tokio::test]
	async fn an_interrupted_transfer_resumes_by_range() {
		let root =
			std::env::temp_dir().join(format!("serein-download-resume-{}", std::process::id()));
		fs::create_dir_all(&root).unwrap();
		let destination = root.join("resumed.bin");
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let url = url::Url::parse(&format!(
			"http://{}/resumed",
			listener.local_addr().unwrap()
		))
		.unwrap();
		let content: Vec<u8> = (0..=255).cycle().take(16 * 1024).collect();
		let half = content.len() / 2;
		let served = content.clone();
		let server = tokio::spawn(async move {
			// The first response drops halfway: its headers promise the whole file.
			let (mut first, _) = listener.accept().await.unwrap();
			let mut request = [0u8; 8192];
			let _ = first.read(&mut request).await.unwrap();
			first
				.write_all(
					format!(
						"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
						served.len()
					)
					.as_bytes(),
				)
				.await
				.unwrap();
			first.write_all(&served[..half]).await.unwrap();
			drop(first);
			// The resume asks for the rest by range; answer with exactly that range.
			let (mut second, _) = listener.accept().await.unwrap();
			let mut request = Vec::new();
			let mut byte = [0u8; 1];
			while !request.ends_with(b"\r\n\r\n") && request.len() < 8192 {
				second.read_exact(&mut byte).await.unwrap();
				request.push(byte[0]);
			}
			let headers = String::from_utf8(request).unwrap().to_ascii_lowercase();
			assert!(
				headers.contains(&format!("range: bytes={half}-{}", served.len() - 1)),
				"{headers}"
			);
			second
				.write_all(
					format!(
						"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {half}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
						served.len() - 1,
						served.len(),
						served.len() - half
					)
					.as_bytes(),
				)
				.await
				.unwrap();
			second.write_all(&served[half..]).await.unwrap();
		});
		let client = wreq::Client::builder()
			.no_proxy()
			.redirect(wreq::redirect::Policy::none())
			.timeout(Duration::from_secs(5))
			.build()
			.unwrap();
		let cancelled = AtomicBool::new(false);
		let wake = Notify::new();
		download(
			&client,
			url,
			&destination,
			content.len() as u64,
			false,
			&cancelled,
			&wake,
			&|_| {},
		)
		.await
		.expect("download resumes and completes");
		server.await.unwrap();
		assert_eq!(fs::read(&destination).unwrap(), content);
		assert_eq!(
			fs::read_dir(&root).unwrap().count(),
			1,
			"no partial file remains"
		);
		let _ = fs::remove_dir_all(&root);
	}
}
