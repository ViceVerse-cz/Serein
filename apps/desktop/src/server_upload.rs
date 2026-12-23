//! One bounded local file job for server settings: a sound or background image. Choosing a
//! file only prepares it; nothing is uploaded until the settings page saves.
use eframe::egui;
use model::{Id, server_tools::MAX_SOUND_BYTES};
use std::{
	io::{Cursor, Read},
	path::Path,
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
		mpsc,
	},
};
use ui::{ServerFile, ServerFileData, i18n::translate};

type Scope = (u64, Id, u64);
type Selected = Result<Option<ServerFileData>, &'static str>;
const MAX_IMAGE_INPUT: usize = 16 * 1024 * 1024;

struct Choosing {
	scope: Scope,
	kind: ServerFile,
	result: mpsc::Receiver<Selected>,
	cancelled: Arc<AtomicBool>,
}
#[derive(Default)]
pub struct ServerUpload {
	choosing: Option<Choosing>,
}
impl ServerUpload {
	pub fn start(
		&mut self,
		scope: Scope,
		kind: ServerFile,
		runtime: &tokio::runtime::Handle,
		context: &egui::Context,
		parent: Arc<winit::window::Window>,
	) -> Result<(), &'static str> {
		if self.choosing.is_some() {
			return Err("server-file-picker-busy");
		}
		let dialog: std::pin::Pin<Box<dyn Future<Output = Option<std::path::PathBuf>> + Send>> =
			match kind {
				ServerFile::Sound => Box::pin(platform::save::sound_source(
					parent,
					translate("server-soundboard-picker-title"),
					translate("server-soundboard-sounds"),
				)),
				ServerFile::Banner => Box::pin(platform::save::icon_source(
					parent,
					translate("server-boost-banner-picker-title"),
				)),
				ServerFile::Splash => Box::pin(platform::save::icon_source(
					parent,
					translate("server-boost-splash-picker-title"),
				)),
			};
		let (send, result) = mpsc::sync_channel(1);
		let cancelled = Arc::new(AtomicBool::new(false));
		let flag = cancelled.clone();
		let context = context.clone();
		runtime.spawn(async move {
			let result = match dialog.await {
				Some(path) if !flag.load(Ordering::Acquire) => {
					tokio::task::spawn_blocking(move || read(&path, kind).map(Some))
						.await
						.unwrap_or(Err("server-file-preparation-interrupted"))
				}
				_ => Ok(None),
			};
			let _ = send.send(result);
			context.request_repaint();
		});
		self.choosing = Some(Choosing {
			scope,
			kind,
			result,
			cancelled,
		});
		Ok(())
	}
	pub fn poll(
		&mut self,
		generation: u64,
		valid: impl FnOnce(Id) -> bool,
	) -> Option<(Scope, ServerFile, Selected)> {
		let job = self.choosing.as_ref()?;
		if job.scope.0 != generation || !valid(job.scope.1) {
			job.cancelled.store(true, Ordering::Release);
		}
		let result = match job.result.try_recv() {
			Ok(result) => result,
			Err(mpsc::TryRecvError::Empty) => return None,
			Err(mpsc::TryRecvError::Disconnected) => {
				Err("server-file-preparation-interrupted")
			}
		};
		let job = self.choosing.take()?;
		(!job.cancelled.load(Ordering::Acquire)).then_some((job.scope, job.kind, result))
	}
}
impl Drop for ServerUpload {
	fn drop(&mut self) {
		if let Some(job) = &self.choosing {
			job.cancelled.store(true, Ordering::Release);
		}
	}
}

fn read(path: &Path, kind: ServerFile) -> Result<ServerFileData, &'static str> {
	let (limit, too_large) = match kind {
		ServerFile::Sound => (MAX_SOUND_BYTES, "server-soundboard-error-size"),
		_ => (MAX_IMAGE_INPUT, "server-boost-error-size"),
	};
	let metadata = std::fs::symlink_metadata(path).map_err(|_| "server-file-open-error")?;
	if !metadata.is_file() || metadata.len() == 0 {
		return Err("server-file-regular-required");
	}
	if metadata.len() > limit as u64 {
		return Err(too_large);
	}
	let mut bytes = Vec::with_capacity(metadata.len() as usize);
	std::fs::File::open(path)
		.map_err(|_| "server-file-open-error")?
		.take(limit as u64 + 1)
		.read_to_end(&mut bytes)
		.map_err(|_| "server-file-read-error")?;
	if bytes.len() > limit {
		return Err(too_large);
	}
	if kind == ServerFile::Sound {
		let uri = discord_protocol::server_tools::sound_data_uri(&bytes)
			.ok_or("server-soundboard-error-format")?;
		let name = path
			.file_stem()
			.and_then(|name| name.to_str())
			.unwrap_or_default()
			.chars()
			.filter(|character| !character.is_control())
			.take(32)
			.collect();
		return Ok(ServerFileData {
			uri,
			name,
			preview: None,
		});
	}
	background(&bytes)
}

/// Scales a background to at most 1920 × 1080 and stores it as a JPEG.
fn background(bytes: &[u8]) -> Result<ServerFileData, &'static str> {
	let mut reader = image::ImageReader::new(Cursor::new(bytes))
		.with_guessed_format()
		.map_err(|_| "server-file-image-format")?;
	let mut limits = image::Limits::default();
	limits.max_image_width = Some(8192);
	limits.max_image_height = Some(8192);
	limits.max_alloc = Some(256 * 1024 * 1024);
	reader.limits(limits);
	let mut image = reader
		.decode()
		.map_err(|_| "server-file-image-decode-error")?;
	if image.width() > 1920 || image.height() > 1080 {
		image = image.thumbnail(1920, 1080);
	}
	let image = image.into_rgb8();
	let mut jpeg = Vec::new();
	image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 88)
		.encode_image(&image)
		.map_err(|_| "server-file-image-prepare-error")?;
	let uri =
		discord_protocol::server_tools::jpeg_data_uri(&jpeg).ok_or("server-boost-error-size")?;
	let preview = image::DynamicImage::ImageRgb8(image)
		.thumbnail(640, 360)
		.into_rgb8();
	Ok(ServerFileData {
		uri,
		name: String::new(),
		preview: Some(egui::ColorImage::from_rgb(
			[preview.width() as usize, preview.height() as usize],
			preview.as_raw(),
		)),
	})
}
