//! Credential-free, viewport-driven static avatars. No tokens enter this worker.
use eframe::egui;
use image::ImageEncoder;
use model::Id;
use rasterlottie::{Animation as Lottie, RenderConfig, Renderer, Rgba8};
use sha2::{Digest, Sha256};
use std::{
	collections::{BinaryHeap, HashMap, VecDeque},
	fs::{self, OpenOptions},
	io::{self, Cursor, Read, Write},
	path::{Path, PathBuf},
	sync::{
		Arc, LazyLock, Mutex,
		atomic::{AtomicBool, AtomicU64, Ordering},
		mpsc,
	},
	time::{Duration, Instant, SystemTime},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc as async_mpsc, watch};
use ui::{Lane, Motion, Rendition, Size};

const MAX_ENCODED: usize = 2 * 1024 * 1024;
const MAX_ANIMATED_ENCODED: usize = 16 * 1024 * 1024;
const MAX_MEDIA_ENCODED: usize = 32 * 1024 * 1024;
const ANIMATION_CANVAS: u32 = 2048;
// GIF decoding can hold a persistent canvas, a frame and a composited canvas.
const ANIMATION_ALLOC: u64 = 3 * 2048 * 2048 * 4;
const QUEUED: usize = 1024;
const RESULT_BYTES: usize = 68 * 1024 * 1024;
fn is_animated_key(key: &str) -> bool {
	key.starts_with("anim:")
		|| Cosmetic::parse(key).is_some_and(Cosmetic::animated)
		|| ui::is_hover_animated_key(key)
}
fn encoded_limit(key: &str) -> usize {
	if let Some(cosmetic) = Cosmetic::parse(key) {
		cosmetic.budget().encoded
	} else if key.starts_with("badge-art:") {
		badge_art_budget().encoded
	} else if let Some(rendition) = Rendition::parse(key) {
		media_encoded(&rendition)
	} else if is_animated_key(key) {
		MAX_ANIMATED_ENCODED
	} else if key.starts_with("gif:") {
		// Provider previews are full clips even when only their first frame is shown.
		MAX_ANIMATED_ENCODED
	} else {
		MAX_ENCODED
	}
}
fn lottie_key(key: &str) -> bool {
	key.starts_with("embed:sticker-") && key.ends_with("-3")
}
fn media_encoded(rendition: &Rendition) -> usize {
	let (width, height) = match rendition.size {
		Size::Exact { width, height } => (width, height),
		Size::Longest(edge) => (edge.get(), edge.get()),
	};
	match rendition.motion {
		Motion::Animated => MAX_ANIMATED_ENCODED,
		Motion::Still if ui::is_motion_video(rendition.source.as_str()) => MAX_ANIMATED_ENCODED,
		Motion::Still => {
			(width as usize * height as usize * 3).clamp(MAX_ENCODED, MAX_MEDIA_ENCODED)
		}
	}
}
fn decode_edge(key: &str) -> u32 {
	if let Some((edge, _)) = ui::sharp_avatar_parts(key) {
		return edge;
	}
	// Animated emoji fall through to the still emoji edge, which keeps their frames small.
	if (key.starts_with("anim:") && !key.starts_with("anim:emoji-"))
		|| key.starts_with("embed:")
		|| key.starts_with("gif:")
		|| key.starts_with("spotify-")
		|| key.starts_with("banner-")
		|| key.starts_with("splash-")
		|| key.starts_with("member-banner-")
	{
		ui::EMBED_EDGE
	} else if key.starts_with("badge-art:") {
		256
	} else {
		128
	}
}

#[derive(Clone, Copy)]
struct Budget {
	fit: u32,
	encoded: usize,
	canvas: u32,
	alloc: u64,
	frames: Option<FrameBudget>,
}

#[derive(Clone, Copy)]
struct FrameBudget {
	fit: u32,
	bytes: usize,
	count: usize,
	shrinks: u32,
}

impl Budget {
	/// Allocates decode and canvas memory bounds for unrenditioned avatars and embeds.
	fn legacy(edge: u32) -> Self {
		let embed = edge >= ui::EMBED_EDGE;
		Self {
			fit: edge,
			encoded: if embed {
				MAX_ANIMATED_ENCODED
			} else {
				MAX_AVATAR_ENCODED
			},
			canvas: if embed { 1024 } else { 256 },
			alloc: if embed { 8 * 1024 * 1024 } else { 1024 * 1024 },
			frames: None,
		}
	}
}

impl FrameBudget {
	/// Bounded frame and memory budget for animated avatars and previews.
	fn legacy(edge: u32) -> Self {
		Self {
			fit: edge.min(ui::EMBED_EDGE),
			bytes: 12 * 1024 * 1024,
			count: 80,
			shrinks: 0,
		}
	}
}

/// Determines the memory and dimension bounds for decoding the image identified by `key`.
/// Collectible artwork. Every route is unofficial client behavior; see
/// docs/discord-compatibility.md.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Cosmetic {
	Decoration { animated: bool },
	Nameplate,
	AnimatedNameplate,
	Effect,
	EffectStill,
	FrameLayer,
}

impl Cosmetic {
	fn parse(key: &str) -> Option<Self> {
		if let Some(asset) = key.strip_prefix("decoration-") {
			return Some(Self::Decoration {
				animated: asset.starts_with("a_"),
			});
		}
		if key.starts_with("nameplate-anim-") {
			return Some(Self::AnimatedNameplate);
		}
		if key.starts_with("nameplate-") {
			return Some(Self::Nameplate);
		}
		if key.starts_with("effect-still-") {
			return Some(Self::EffectStill);
		}
		if key.starts_with("effect-") {
			return Some(Self::Effect);
		}
		key.starts_with("frame-").then_some(Self::FrameLayer)
	}
	fn animated(self) -> bool {
		matches!(
			self,
			Self::Decoration { animated: true } | Self::AnimatedNameplate | Self::Effect
		)
	}
	fn url(key: &str) -> Option<String> {
		const CDN: &str = "https://cdn.discordapp.com";
		match Self::parse(key)? {
			Self::Decoration { animated } => {
				let asset = key.strip_prefix("decoration-")?;
				model::valid_avatar_hash(asset).then(|| {
					format!(
						"{CDN}/avatar-decoration-presets/{asset}.png?size=240&passthrough={animated}"
					)
				})
			}
			Self::AnimatedNameplate => {
				let sku: Id = key.strip_prefix("nameplate-anim-")?.parse().ok()?;
				(sku.0 != 0).then(|| format!("{CDN}/media/v1/collectibles-shop/{sku}/animated"))
			}
			Self::Nameplate => {
				let asset = key.strip_prefix("nameplate-")?;
				if !model::valid_nameplate_asset(asset) {
					return None;
				}
				let mut url = url::Url::parse(&format!("{CDN}/assets/collectibles")).ok()?;
				url.path_segments_mut()
					.ok()?
					.extend(asset.trim_end_matches('/').split('/'))
					.push("static.png");
				Some(url.into())
			}
			Self::Effect | Self::EffectStill => {
				let value = key
					.strip_prefix("effect-still-")
					.or_else(|| key.strip_prefix("effect-"))?;
				let (tag, hash) = value.split_once('-')?;
				let asset = model::EffectAsset {
					shop: tag == "s",
					hash: hash.to_owned(),
				};
				(matches!(tag, "c" | "s") && asset.valid()).then(|| {
					if asset.shop {
						format!("{CDN}/media/v1/collectibles-shop/{hash}")
					} else {
						format!("{CDN}/assets/content/{hash}")
					}
				})
			}
			Self::FrameLayer => {
				let (sku, layer) = key.strip_prefix("frame-")?.split_once('-')?;
				let sku: Id = sku.parse().ok()?;
				let layer: Id = layer.parse().ok()?;
				(sku.0 != 0 && layer.0 != 0)
					.then(|| format!("{CDN}/media/v1/collectibles-shop/{sku}/{layer}/static"))
			}
		}
	}
	/// Effects are 450 x 880 APNG layers of about 30 frames; frame layers are authored for
	/// a 1200-unit card, so they keep more width than other still artwork.
	fn budget(self) -> Budget {
		let (fit, encoded, frames) = match self {
			Self::Decoration { .. } => (256, 4 * 1024 * 1024, 16 * 1024 * 1024),
			Self::Nameplate => (ui::EMBED_EDGE, 8 * 1024 * 1024, 0),
			Self::EffectStill => (ui::EFFECT_EDGE, 8 * 1024 * 1024, 0),
			Self::AnimatedNameplate => (ui::EMBED_EDGE, MAX_ANIMATED_ENCODED, 16 * 1024 * 1024),
			Self::Effect => (ui::EFFECT_EDGE, MAX_ANIMATED_ENCODED, 24 * 1024 * 1024),
			Self::FrameLayer => (ui::FRAME_EDGE, 8 * 1024 * 1024, 0),
		};
		Budget {
			fit,
			encoded,
			canvas: 4096,
			alloc: 64 * 1024 * 1024,
			frames: self.animated().then_some(FrameBudget {
				fit,
				bytes: frames,
				count: 120,
				shrinks: 1,
			}),
		}
	}
}

/// Badge catalog art is often a large PNG; it is decoded within bounds and scaled down.
fn badge_art_budget() -> Budget {
	Budget {
		fit: 256,
		encoded: 4 * 1024 * 1024,
		canvas: 4096,
		alloc: 64 * 1024 * 1024,
		frames: None,
	}
}

fn budget(key: &str) -> Budget {
	if let Some(cosmetic) = Cosmetic::parse(key) {
		return cosmetic.budget();
	}
	if key.starts_with("badge-art:") {
		return badge_art_budget();
	}
	if ui::is_wide_art_key(key) {
		return Budget {
			fit: ui::FRAME_EDGE,
			encoded: 8 * 1024 * 1024,
			canvas: 4096,
			alloc: 64 * 1024 * 1024,
			frames: None,
		};
	}
	let Some(rendition) = Rendition::parse(key) else {
		let edge = decode_edge(key);
		return Budget {
			frames: is_animated_key(key).then(|| FrameBudget::legacy(edge)),
			..Budget::legacy(edge)
		};
	};
	let longest = rendition.size.longest();
	match rendition.motion {
		Motion::Still => Budget {
			fit: longest,
			encoded: media_encoded(&rendition),
			canvas: 8192,
			alloc: 128 * 1024 * 1024,
			frames: None,
		},
		Motion::Animated => Budget {
			fit: longest,
			encoded: MAX_ANIMATED_ENCODED,
			canvas: ANIMATION_CANVAS,
			alloc: ANIMATION_ALLOC,
			frames: Some(FrameBudget {
				fit: longest,
				bytes: rendition.lane.frame_bytes(),
				count: ui::MAX_FRAMES,
				shrinks: 2,
			}),
		},
	}
}
const MAX_AVATAR_ENCODED: usize = 512 * 1024;
const MAX_LOTTIE_ENCODED: usize = 512 * 1024;
const MAX_APPLICATION_METADATA: usize = 64 * 1024;
// Default budgets; the owner chooses others in Settings › Storage.
#[cfg(test)]
const MAX_DISK: u64 = 1024 * 1024 * 1024;
#[cfg(test)]
const MAX_FILES: usize = 4096;
#[cfg(test)]
const RETENTION: Duration = Duration::from_secs(90 * 24 * 60 * 60);
const CACHE_ERROR: &str = "Images could not be cached; they remain available in memory";
pub type Cleanup = mpsc::Receiver<Result<(), &'static str>>;

pub struct AvatarResult {
	id: u64,
	pub key: String,
	pub image: Option<egui::ColorImage>,
	pub frames: ui::GifFrames,
	pub error: Option<&'static str>,
	pub stage: DecodeStage,
	pub animated: bool,
	// Stays charged until the UI has consumed or discarded the complete result.
	_reservation: Option<OwnedSemaphorePermit>,
}

impl AvatarResult {
	fn bytes(&self) -> usize {
		// egui hides the buffer's capacity; every decoder here builds an exactly sized one.
		let pixels = |image: &egui::ColorImage| size_of_val(image.pixels());
		size_of::<Self>()
			+ self.key.capacity()
			+ self.image.as_ref().map_or(0, pixels)
			+ self.frames.capacity() * size_of::<(Duration, Arc<egui::ColorImage>)>()
			+ self
				.frames
				.iter()
				.map(|(_, image)| {
					pixels(image) + size_of::<egui::ColorImage>() + 2 * size_of::<usize>()
				})
				.sum::<usize>()
	}
}

#[derive(Clone)]
struct ResultSender {
	send: async_mpsc::Sender<AvatarResult>,
	bytes: Arc<Semaphore>,
	wake: egui::Context,
}

fn result_channel(wake: egui::Context) -> (ResultSender, async_mpsc::Receiver<AvatarResult>) {
	let (send, receive) = async_mpsc::channel(128);
	(
		ResultSender {
			send,
			bytes: Arc::new(Semaphore::new(RESULT_BYTES)),
			wake,
		},
		receive,
	)
}

impl ResultSender {
	async fn send(&self, mut result: AvatarResult) -> bool {
		if result.bytes() > RESULT_BYTES {
			// A future decoder change must not wait forever for an impossible reservation.
			result.image = None;
			result.frames = Vec::new();
			result.error = Some("Decoded image exceeds the memory limit");
		}
		let bytes = result.bytes();
		if bytes > RESULT_BYTES {
			return false;
		}
		let permit = tokio::select! {
			_ = self.send.closed() => return false,
			permit = self.bytes.clone().acquire_many_owned(bytes as u32) => permit,
		};
		let Ok(permit) = permit else { return false };
		result._reservation = Some(permit);
		if self.send.send(result).await.is_err() {
			return false;
		}
		self.wake.request_repaint();
		true
	}

	fn preview(&self, mut result: AvatarResult) -> bool {
		let bytes = result.bytes();
		if bytes > RESULT_BYTES {
			return false;
		}
		let Ok(permit) = self.bytes.clone().try_acquire_many_owned(bytes as u32) else {
			return false;
		};
		result._reservation = Some(permit);
		// Previews are optional; decoding and shutdown must never wait for a stopped UI.
		if self.send.try_send(result).is_err() {
			return false;
		}
		self.wake.request_repaint();
		true
	}
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DecodeStage {
	Preview,
	Settled,
	Cancelled,
}

struct WorkRequest {
	id: u64,
	key: String,
	animate: bool,
	cancel: Arc<AtomicBool>,
}

type InflightMap = HashMap<String, Vec<(u64, Arc<AtomicBool>)>>;

pub struct AvatarWorker {
	requests: async_mpsc::Sender<WorkRequest>,
	results: async_mpsc::Receiver<AvatarResult>,
	next_id: AtomicU64,
	inflight: Mutex<InflightMap>,
	wake: egui::Context,
	cancel: watch::Sender<bool>,
	clear: Arc<AtomicBool>,
	cleanup: Option<Cleanup>,
	bundled_only: bool,
	limits: watch::Sender<model::CachePreferences>,
	clear_partition: async_mpsc::Sender<model::CachePartition>,
	usage: watch::Receiver<Option<Usage>>,
}
/// Disk use of the media and shared-artwork caches, in that order.
pub type Usage = [model::CacheUsage; 2];
/// Shared artwork lives below the account's media cache, so one removal clears both.
const ARTWORK_DIR: &str = "artwork";
impl AvatarWorker {
	pub fn start(
		runtime: &tokio::runtime::Runtime,
		account: Id,
		ctx: egui::Context,
		limits: model::CachePreferences,
	) -> Result<Self, &'static str> {
		let root = local_store::data_dir()
			.ok()
			.map(|root| root.join("avatars").join(account.to_string()));
		Self::start_inner(runtime, root, ctx, false, limits)
	}
	#[cfg(test)]
	fn start_at(
		runtime: &tokio::runtime::Runtime,
		root: Option<PathBuf>,
		ctx: egui::Context,
	) -> Result<Self, &'static str> {
		Self::start_inner(runtime, root, ctx, false, Default::default())
	}
	pub fn start_bundled(
		runtime: &tokio::runtime::Runtime,
		ctx: egui::Context,
	) -> Result<Self, &'static str> {
		Self::start_inner(runtime, None, ctx, true, Default::default())
	}
	fn start_inner(
		runtime: &tokio::runtime::Runtime,
		root: Option<PathBuf>,
		ctx: egui::Context,
		bundled_only: bool,
		limits: model::CachePreferences,
	) -> Result<Self, &'static str> {
		let (requests, receive) = async_mpsc::channel(1024);
		let (send, results) = result_channel(ctx.clone());
		let wake = ctx.clone();
		let (cancel, cancelled) = watch::channel(false);
		let (limits, watched_limits) = watch::channel(limits);
		let (clear_partition, clears) = async_mpsc::channel(4);
		let (publish, usage) = watch::channel(None);
		let clear = Arc::new(AtomicBool::new(false));
		let cleanup_flag = clear.clone();
		let (done, cleanup) = mpsc::sync_channel(1);
		let handle = runtime.handle().clone();
		std::thread::Builder::new()
			.name("avatar-cache".into())
			.spawn(move || {
				handle.block_on(run(
					root.as_deref(),
					receive,
					send,
					cancelled,
					bundled_only,
					Control {
						limits: watched_limits,
						clears,
						usage: publish,
						wake: ctx.clone(),
					},
				));
				let result = if cleanup_flag.load(Ordering::Acquire) && !bundled_only {
					clear_directory(root.as_deref())
				} else {
					Ok(())
				};
				let _ = done.send(result);
				ctx.request_repaint();
			})
			.map_err(|_| "Could not start image worker")?;
		Ok(Self {
			requests,
			results,
			next_id: AtomicU64::new(0),
			inflight: Mutex::new(HashMap::new()),
			wake,
			cancel,
			clear,
			cleanup: Some(cleanup),
			bundled_only,
			limits,
			clear_partition,
			usage,
		})
	}
	/// Applies new disk budgets; the worker evicts down to them before its next read.
	pub fn set_limits(&self, limits: model::CachePreferences) {
		self.limits.send_if_modified(|current| {
			let changed = *current != limits;
			*current = limits;
			changed
		});
	}
	/// Empties one partition without stopping image loading. False only while the worker's
	/// queue is full, so the caller keeps the request and retries; a stopped worker or the
	/// bundled demo worker has nothing to clear.
	#[must_use]
	pub fn clear_partition(&self, partition: model::CachePartition) -> bool {
		self.bundled_only
			|| !matches!(
				self.clear_partition.try_send(partition),
				Err(async_mpsc::error::TrySendError::Full(_))
			)
	}
	/// Latest measured disk use, or `None` before the caches were opened.
	pub fn usage(&self) -> Option<Usage> {
		*self.usage.borrow()
	}
	#[cfg(test)]
	pub fn request(&self, key: String) -> bool {
		self.request_with_animation(key, true)
	}
	pub fn request_with_animation(&self, key: String, animate: bool) -> bool {
		let allowed = ui::emoji::bundled_svg(&key).is_some()
			|| (!self.bundled_only && cdn_url(&key).is_some());
		if !allowed {
			return false;
		}
		let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
		let cancel = Arc::new(AtomicBool::new(false));
		if let Ok(mut inflight) = self.inflight.lock() {
			inflight
				.entry(key.clone())
				.or_default()
				.push((id, cancel.clone()));
		}
		let ok = self
			.requests
			.try_send(WorkRequest {
				id,
				key: key.clone(),
				animate,
				cancel,
			})
			.is_ok();
		if !ok && let Ok(mut inflight) = self.inflight.lock() {
			remove_inflight(&mut inflight, &key, id);
		}
		ok
	}
	pub fn cancel(&self, key: &str) {
		if let Ok(inflight) = self.inflight.lock()
			&& let Some(entries) = inflight.get(key)
		{
			for (_, flag) in entries {
				flag.store(true, Ordering::Release);
			}
		}
	}
	pub fn has_inflight(&self, key: &str) -> bool {
		self.inflight
			.lock()
			.is_ok_and(|inflight| inflight.contains_key(key))
	}
	pub fn poll(&mut self) -> Option<AvatarResult> {
		let result = self.results.try_recv().ok()?;
		if result.stage != DecodeStage::Preview
			&& let Ok(mut inflight) = self.inflight.lock()
		{
			remove_inflight(&mut inflight, &result.key, result.id);
		}
		if !self.results.is_empty() {
			self.wake.request_repaint();
		}
		Some(result)
	}
	/// Completion follows the last decode/write. Recreate the account worker only afterwards.
	pub fn shutdown_and_clear(self) -> Cleanup {
		self.finish(true)
	}
	pub fn shutdown(self) -> Cleanup {
		self.finish(false)
	}
	fn finish(mut self, clear: bool) -> Cleanup {
		self.clear.store(clear, Ordering::Release);
		self.cancel.send_replace(true);
		self.cleanup
			.take()
			.expect("worker owns its cleanup receiver")
	}
}
impl Drop for AvatarWorker {
	fn drop(&mut self) {
		self.cancel.send_replace(true);
	}
}

fn remove_inflight(inflight: &mut InflightMap, key: &str, id: u64) {
	if let Some(entries) = inflight.get_mut(key) {
		entries.retain(|(entry_id, _)| *entry_id != id);
		if entries.is_empty() {
			inflight.remove(key);
		}
	}
}

fn clear_directory(root: Option<&Path>) -> Result<(), &'static str> {
	let root = root.ok_or("Could not locate cached images for removal")?;
	match fs::remove_dir_all(root) {
		Ok(()) => Ok(()),
		Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
		Err(_) => Err("Could not remove cached images; files may remain on disk"),
	}
}

fn is_direct_gif_url(url: &str) -> bool {
	if model::valid_gif_url(url) && url.split('?').next().is_some_and(|p| p.ends_with(".gif")) {
		return true;
	}
	let Ok(parsed) = url::Url::parse(url) else {
		return false;
	};
	if parsed.scheme() != "https"
		|| !parsed.username().is_empty()
		|| parsed.password().is_some()
		|| parsed.port().is_some()
		|| parsed.fragment().is_some()
	{
		return false;
	}
	let Some(host) = parsed.host_str() else {
		return false;
	};
	if !matches!(host, "cdn.discordapp.com" | "media.discordapp.net") {
		return false;
	}
	let path = parsed.path();
	if !path.ends_with(".gif") {
		return false;
	}
	if path.starts_with("/attachments/") {
		let mut parts = path.trim_start_matches('/').split('/');
		parts.next();
		parts.next().is_some_and(|id| id.parse::<Id>().is_ok())
			&& parts.next().is_some_and(|id| id.parse::<Id>().is_ok())
			&& parts.next().is_some_and(|name| !name.is_empty())
			&& parts.next().is_none()
	} else if path.starts_with("/stickers/") || path.starts_with("/emojis/") {
		let mut parts = path.trim_start_matches('/').split('/');
		parts.next();
		parts
			.next()
			.and_then(|file| file.strip_suffix(".gif"))
			.is_some_and(|id| id.parse::<Id>().is_ok())
			&& parts.next().is_none()
	} else {
		let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
		matches!(parts.as_slice(), ["avatars" | "icons" | "banners", id, hash]
			if id.parse::<Id>().is_ok() && hash.strip_suffix(".gif").is_some_and(model::valid_avatar_hash))
			|| matches!(parts.as_slice(), ["guilds", guild, "users", user, "avatars" | "banners", hash]
				if guild.parse::<Id>().is_ok() && user.parse::<Id>().is_ok()
					&& hash.strip_suffix(".gif").is_some_and(model::valid_avatar_hash))
	}
}

// Build, rather than accept, URLs. Even malformed service metadata cannot choose a host/path.
fn cdn_url(key: &str) -> Option<String> {
	if key.starts_with("media:") {
		return media_urls(&Rendition::parse(key)?).map(|urls| urls.primary);
	}
	if Cosmetic::parse(key).is_some() {
		return Cosmetic::url(key);
	}
	if let Some(value) = key
		.strip_prefix("anim:sticker-")
		.or_else(|| key.strip_prefix("embed:sticker-"))
	{
		let (id, format) = value.split_once('-')?;
		let id: Id = id.parse().ok()?;
		if id.0 == 0 {
			return None;
		}
		return match format {
			"1" | "2" => Some(format!("https://cdn.discordapp.com/stickers/{id}.png")),
			"4" => Some(format!(
				"https://media.discordapp.net/stickers/{id}.gif?lossless=true"
			)),
			"3" if key.starts_with("embed:") => {
				Some(format!("https://cdn.discordapp.com/stickers/{id}.json"))
			}
			_ => None,
		};
	}
	if let Some(value) = key.strip_prefix("role-icon-") {
		let (role, hash) = value.split_once('-')?;
		let role: Id = role.parse().ok()?;
		return (role.0 != 0 && model::valid_avatar_hash(hash))
			.then(|| format!("https://cdn.discordapp.com/role-icons/{role}/{hash}.png?size=128"));
	}
	if let Some(source) = key.strip_prefix("game:") {
		return model::valid_discord_media_url(source)
			.then(|| {
				proxy_url(
					source,
					Size::Exact {
						width: 256,
						height: 256,
					},
					ProxyFormat::LosslessWebp,
				)
			})
			.flatten();
	}
	if let Some(value) = key.strip_prefix("application-icon-") {
		let (application, hash) = value.split_once('-')?;
		let application: Id = application.parse().ok()?;
		return model::valid_avatar_hash(hash).then(|| {
			format!("https://cdn.discordapp.com/app-icons/{application}/{hash}.png?size=128")
		});
	}
	if let Some(value) = key.strip_prefix("group-icon-") {
		let (channel, hash) = value.split_once('-')?;
		let channel: Id = channel.parse().ok()?;
		return model::valid_avatar_hash(hash).then(|| {
			format!("https://cdn.discordapp.com/channel-icons/{channel}/{hash}.png?size=128")
		});
	}
	if let Some(id) = key.strip_prefix("spotify-") {
		return model::ActivityImage::Spotify(id.into())
			.valid()
			.then(|| format!("https://i.scdn.co/image/{id}"));
	}
	if let Some(id) = key.strip_prefix("app-icon-") {
		let id: Id = id.parse().ok()?;
		return Some(format!("{}/applications/{id}/rpc", discord_api::api_base()));
	}
	if let Some(value) = key.strip_prefix("activity-") {
		let (application, asset) = value.split_once('-')?;
		let application: Id = application.parse().ok()?;
		let asset: Id = asset.parse().ok()?;
		return Some(format!(
			"https://cdn.discordapp.com/app-assets/{application}/{asset}.png?size=128"
		));
	}
	if let Some(id) = key.strip_prefix("emoji-") {
		let id: Id = id.parse().ok()?;
		return Some(format!(
			"https://cdn.discordapp.com/emojis/{id}.png?size=64"
		));
	}
	// Animated custom emoji; GIF is a documented custom emoji format in the CDN reference.
	if let Some(id) = key.strip_prefix("anim:emoji-") {
		let id: Id = id.parse().ok()?;
		return (id.0 != 0).then(|| format!("https://cdn.discordapp.com/emojis/{id}.gif?size=64"));
	}
	// A sharper still avatar is the same picture asked for at a larger size.
	if let Some((edge, avatar)) = ui::sharp_avatar_parts(key) {
		let url = cdn_url(avatar)?;
		return Some(format!("{}{edge}", url.strip_suffix("128")?));
	}
	if let Some(value) = key.strip_prefix("banner-") {
		let (id, hash) = value.split_once('-')?;
		let id: Id = id.parse().ok()?;
		let ext = if hash.starts_with("a_") { "gif" } else { "png" };
		return model::valid_avatar_hash(hash)
			.then(|| format!("https://cdn.discordapp.com/banners/{id}/{hash}.{ext}?size=512"));
	}
	if let Some(value) = key.strip_prefix("splash-") {
		let (guild, hash) = value.split_once('-')?;
		let guild: Id = guild.parse().ok()?;
		return model::valid_avatar_hash(hash)
			.then(|| format!("https://cdn.discordapp.com/splashes/{guild}/{hash}.png?size=512"));
	}
	// Server Guide artwork (unofficial routes, observed in Discord's client on 2026-12-22).
	for (prefix, route, size) in [
		("home-header-", "home-headers", 1024),
		("discovery-splash-", "discovery-splashes", 1024),
		("resource-icon-", "resource-channels", 64),
		("task-icon-", "new-member-actions", 64),
	] {
		if let Some(value) = key.strip_prefix(prefix) {
			let (id, hash) = value.split_once('-')?;
			let id: Id = id.parse().ok()?;
			return model::valid_avatar_hash(hash).then(|| {
				format!("https://cdn.discordapp.com/{route}/{id}/{hash}.png?size={size}")
			});
		}
	}
	if let Some(value) = key.strip_prefix("member-banner-") {
		let (guild, value) = value.split_once('-')?;
		let (user, hash) = value.split_once('-')?;
		let guild: Id = guild.parse().ok()?;
		let user: Id = user.parse().ok()?;
		let ext = if hash.starts_with("a_") { "gif" } else { "png" };
		return model::valid_avatar_hash(hash).then(|| {
			format!(
				"https://cdn.discordapp.com/guilds/{guild}/users/{user}/banners/{hash}.{ext}?size=512"
			)
		});
	}
	if let Some(value) = key.strip_prefix("member-avatar-") {
		let (guild, value) = value.split_once('-')?;
		let (user, hash) = value.split_once('-')?;
		let guild: Id = guild.parse().ok()?;
		let user: Id = user.parse().ok()?;
		let ext = if hash.starts_with("a_") { "gif" } else { "png" };
		return model::valid_avatar_hash(hash).then(|| {
			format!(
				"https://cdn.discordapp.com/guilds/{guild}/users/{user}/avatars/{hash}.{ext}?size=128"
			)
		});
	}
	if let Some(source) = key.strip_prefix("anim:") {
		return (model::valid_gif_preview(source)
			&& (source.ends_with(".gif") || source.ends_with(".webp")))
		.then(|| source.to_owned());
	}
	if let Some(source) = key.strip_prefix("embed:") {
		return embed_url(source, ui::EMBED_EDGE);
	}
	// Provider previews arrive only inside a service GIF result; the address is used verbatim.
	if let Some(source) = key.strip_prefix("gif:") {
		return model::valid_gif_preview(source).then(|| source.to_owned());
	}
	// Catalog artwork arrives as full Discord CDN addresses inside a requested badge catalog.
	if let Some(url) = key.strip_prefix("badge-art:") {
		return model::badges::valid_badge_url(url).then(|| url.to_owned());
	}
	// Profile badge and server-tag artwork names arrive only inside a requested profile.
	if let Some(icon) = key.strip_prefix("badge-") {
		return model::valid_badge_icon(icon)
			.then(|| format!("https://cdn.discordapp.com/badge-icons/{icon}.png?size=64"));
	}
	if let Some(value) = key.strip_prefix("clan-") {
		let (guild, hash) = value.split_once('-')?;
		let guild: Id = guild.parse().ok()?;
		return model::valid_avatar_hash(hash)
			.then(|| format!("https://cdn.discordapp.com/clan-badges/{guild}/{hash}.png?size=64"));
	}
	if let Some(icon) = key.strip_prefix("guild-") {
		let (id, hash) = icon.split_once('-')?;
		let id: Id = id.parse().ok()?;
		return model::valid_avatar_hash(hash)
			.then(|| format!("https://cdn.discordapp.com/icons/{id}/{hash}.png?size=128"));
	}
	if let Some(index) = key.strip_prefix("default-") {
		return (index.len() == 1 && matches!(index.as_bytes()[0], b'0'..=b'5'))
			.then(|| format!("https://cdn.discordapp.com/embed/avatars/{index}.png"));
	}
	let (id, hash) = key.split_once('-')?;
	let id: Id = id.parse().ok()?;
	let digest = hash.strip_prefix("a_").unwrap_or(hash);
	let ext = if hash.starts_with("a_") { "gif" } else { "png" };
	(digest.len() == 32 && digest.bytes().all(|b| b.is_ascii_hexdigit()))
		.then(|| format!("https://cdn.discordapp.com/avatars/{id}/{hash}.{ext}?size=128"))
}

/// Every value is unofficial proxy behavior.
#[derive(Clone, Copy)]
enum ProxyFormat {
	/// Observed in official client URLs, not documented.
	LosslessWebp,
	/// Unverified for attachments.
	AnimatedWebp,
	Gif,
}

impl ProxyFormat {
	fn query(self) -> &'static [(&'static str, &'static str)] {
		match self {
			Self::LosslessWebp => &[("format", "webp"), ("quality", "lossless")],
			Self::AnimatedWebp => &[("format", "webp"), ("animated", "true")],
			Self::Gif => &[("format", "gif")],
		}
	}
}

struct MediaUrls {
	primary: String,
	fallback: Option<String>,
}

fn media_urls(rendition: &Rendition) -> Option<MediaUrls> {
	let source = rendition.source.as_str();
	let size = rendition.size;
	let path = source.split(['?', '#']).next().unwrap_or(source);
	// Reconstruct a bounded CDN request, dropping any caller-provided query.
	// A preview's size must not cap the texture used on high-density displays.
	if let Some(file) = path.strip_prefix("https://cdn.discordapp.com/emojis/") {
		let (id, extension) = file.split_once('.')?;
		if id.starts_with('0') || !id.bytes().all(|b| b.is_ascii_digit()) {
			return None;
		}
		let id: Id = id.parse().ok()?;
		if !matches!(extension, "png" | "gif" | "webp") {
			return None;
		}
		let side = size.longest().next_power_of_two().clamp(128, 256);
		let animated = if extension == "webp" && rendition.motion == Motion::Animated {
			"&animated=true"
		} else {
			""
		};
		return Some(MediaUrls {
			primary: format!(
				"https://cdn.discordapp.com/emojis/{id}.{extension}?size={side}&lossless=true{animated}"
			),
			fallback: None,
		});
	}
	let has_extension = |name: &str| {
		path.rsplit_once('.')
			.is_some_and(|(_, extension)| extension.eq_ignore_ascii_case(name))
	};
	let webp = has_extension("webp");
	let avif = has_extension("avif");
	let provider = (model::valid_gif_url(source) && path.ends_with(".gif"))
		|| (model::valid_gif_preview(source)
			&& (path.ends_with(".gif") || path.ends_with(".webp")));
	let (primary, fallback) = match rendition.motion {
		Motion::Still
			if path.starts_with("https://cdn.discordapp.com/streams/")
				|| path.starts_with("https://media.discordapp.net/streams/") =>
		{
			(proxy_base(source).map(String::from), None)
		}
		// Discord's media proxy serves a clip too, and its still is the clip's first
		// frame rather than a webp of a video the image pipeline cannot read.
		Motion::Still if path.starts_with("https://images-ext-") && ui::is_motion_video(source) => {
			(motion_video_source(source), None)
		}
		// Provider media cannot go through Discord's proxy; a clip's still is its first frame.
		Motion::Still if proxy_base(source).is_none() => (
			motion_video_source(source).or(provider.then(|| source.to_owned())),
			None,
		),
		Motion::Still => (
			proxy_url(source, size, ProxyFormat::LosslessWebp),
			proxy_base(source).and_then(|mut original| {
				if !original.path().starts_with("/attachments/") {
					return None;
				}
				original.set_host(Some("cdn.discordapp.com")).ok()?;
				Some(original.into())
			}),
		),
		Motion::Animated if let Some(video) = motion_video_source(source) => (Some(video), None),
		Motion::Animated if provider => (Some(source.to_owned()), None),
		Motion::Animated if webp => (
			proxy_url(source, size, ProxyFormat::AnimatedWebp),
			proxy_url(source, size, ProxyFormat::Gif),
		),
		// The decoder reads no AVIF, so neither a GIF rendition nor the original is a fallback.
		Motion::Animated if avif => (proxy_url(source, size, ProxyFormat::AnimatedWebp), None),
		Motion::Animated => {
			let proxy = proxy_url(source, size, ProxyFormat::Gif);
			let original = direct_gif(source, size);
			// Avoid a second palette conversion on GIFs uploaded as artwork.
			if rendition.lane == Lane::Inline
				&& path.contains("/attachments/")
				&& path
					.rsplit('/')
					.next()
					.and_then(|file| file.strip_suffix(".gif"))
					.and_then(|stem| {
						stem.strip_prefix("sticker-")
							.or_else(|| stem.strip_prefix("emoji-"))
					})
					.is_some_and(|id| {
						id.bytes().all(|b| b.is_ascii_digit())
							&& id.parse::<u64>().is_ok_and(|n| n != 0)
					})
				&& original.is_some()
			{
				(original, proxy)
			} else {
				(proxy, original)
			}
		}
	};
	#[cfg(target_os = "windows")]
	if rendition.lane == Lane::Viewer
		&& let Some(original) = fallback.clone()
	{
		return Some(MediaUrls {
			primary: original,
			fallback: primary,
		});
	}
	match primary {
		Some(primary) => Some(MediaUrls { primary, fallback }),
		None => fallback.map(|primary| MediaUrls {
			primary,
			fallback: None,
		}),
	}
}

fn motion_video_source(source: &str) -> Option<String> {
	if !ui::is_motion_video(source) {
		return None;
	}
	let url = url::Url::parse(source).ok()?;
	if url.scheme() != "https"
		|| !url.username().is_empty()
		|| url.password().is_some()
		|| url.port().is_some()
	{
		return None;
	}
	let host = url.host_str()?;
	let allowed = model::valid_gif_url(source)
		|| model::valid_gif_video_source(source)
		|| matches!(
			host,
			"cdn.discordapp.com"
				| "media.discordapp.net"
				| "images-ext-1.discordapp.net"
				| "images-ext-2.discordapp.net"
		);
	allowed.then(|| source.to_owned())
}

fn direct_gif(source: &str, size: Size) -> Option<String> {
	let mut url = url::Url::parse(source).ok()?;
	if url.host_str() == Some("media.discordapp.net") {
		url.set_host(Some("cdn.discordapp.com")).ok()?;
	}
	if !url.path().starts_with("/attachments/") {
		let side = size.longest().next_power_of_two().clamp(16, 4096);
		url.query_pairs_mut().append_pair("size", &side.to_string());
	}
	let url = String::from(url);
	is_direct_gif_url(&url).then_some(url)
}

fn proxy_url(source: &str, size: Size, format: ProxyFormat) -> Option<String> {
	let url = proxy_base(source)?;
	Some(match size {
		Size::Exact { width, height } => proxy_query(url, format.query(), width, Some(height)),
		Size::Longest(edge) => proxy_query(url, format.query(), edge.get(), None),
	})
}

pub(crate) fn embed_url(source: &str, edge: u32) -> Option<String> {
	let url = proxy_base(source)?;
	let dimension = |name| {
		url.query_pairs()
			.find(|(key, _)| key == name)
			.and_then(|(_, value)| value.parse::<u32>().ok())
			.filter(|value| *value > 0)
	};
	let format = &[("format", "png")];
	Some(
		match dimension("width")
			.zip(dimension("height"))
			.map(|(width, height)| ui::fit_edge(width, height, edge))
		{
			Some((width, height)) => proxy_query(url, format, width, Some(height)),
			None => proxy_query(url, format, edge, None),
		},
	)
}

fn proxy_query(
	mut url: url::Url,
	format: &[(&str, &str)],
	width: u32,
	height: Option<u32>,
) -> String {
	// Profile CDN assets require `size` for the source resolution; width/height alone
	// can upscale the default thumbnail. proxy_base has already validated this path.
	let profile_asset = matches!(
		url.path().split('/').nth(1),
		Some("avatars" | "banners" | "icons" | "guilds")
	);
	let query: Vec<_> = url
		.query_pairs()
		.filter(|(key, _)| {
			!(profile_asset && key == "size")
				&& !matches!(
					key.as_ref(),
					"format" | "width" | "height" | "quality" | "animated" | "fit"
				)
		})
		.map(|(key, value)| (key.into_owned(), value.into_owned()))
		.collect();
	url.set_query(None);
	{
		let mut pairs = url.query_pairs_mut();
		pairs
			.extend_pairs(query)
			.extend_pairs(format.iter().copied())
			.append_pair("width", &width.to_string());
		if profile_asset {
			let side = width
				.max(height.unwrap_or(width))
				.clamp(16, 4096)
				.next_power_of_two();
			pairs.append_pair("size", &side.to_string());
		}
		if let Some(height) = height {
			pairs.append_pair("height", &height.to_string());
		}
	}
	url.into()
}

/// An embed video's proxied file: only Discord's media proxy (`/external/`) or attachment
/// paths on Discord hosts, never the third-party origin itself.
pub(crate) fn embed_video_url(source: &str) -> Option<url::Url> {
	proxy_base(source).filter(|url| {
		url.path().starts_with("/external/") || url.path().starts_with("/attachments/")
	})
}

fn proxy_base(source: &str) -> Option<url::Url> {
	if source.len() > 2048 || source.bytes().any(|b| b.is_ascii_control() || b == b'\\') {
		return None;
	}
	let mut url = url::Url::parse(source).ok()?;
	if url.scheme() != "https"
		|| !url.username().is_empty()
		|| url.password().is_some()
		|| url.port().is_some()
		|| url.fragment().is_some()
	{
		return None;
	}
	let host = url.host_str()?;
	let path = url.path();
	let valid_path = if path.starts_with("/attachments/") {
		let mut parts = path.trim_start_matches('/').split('/');
		parts.next();
		parts.next()?.parse::<Id>().is_ok()
			&& parts.next()?.parse::<Id>().is_ok()
			&& parts.next().is_some_and(|name| !name.is_empty())
			&& parts.next().is_none()
	} else if path.starts_with("/external/") {
		let mut parts = path.trim_start_matches('/').split('/');
		parts.next();
		let hash = parts.next().is_some_and(|hash| {
			(16..=256).contains(&hash.len())
				&& hash
					.bytes()
					.all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
		});
		let mut scheme = parts.next();
		if scheme.is_some_and(|part| {
			part.get(..3)
				.is_some_and(|part| part.eq_ignore_ascii_case("%3f"))
		}) {
			scheme = parts.next();
		}
		hash && matches!(scheme, Some("https" | "http"))
			&& parts.next().is_some_and(|domain| !domain.is_empty())
	} else {
		let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
		matches!(parts.as_slice(), ["avatars" | "icons" | "banners", id, hash]
            if id.parse::<Id>().is_ok() && hash.rsplit_once('.').is_some_and(|(hash, _)| model::valid_avatar_hash(hash)))
			|| matches!(parts.as_slice(), ["guilds", guild, "users", user, "avatars" | "banners", hash]
                if guild.parse::<Id>().is_ok() && user.parse::<Id>().is_ok()
                    && hash.rsplit_once('.').is_some_and(|(hash, _)| model::valid_avatar_hash(hash)))
			|| matches!(parts.as_slice(), ["embed", "avatars", index]
                if matches!(*index, "0.png" | "1.png" | "2.png" | "3.png" | "4.png" | "5.png"))
			|| matches!(parts.as_slice(), ["streams", key, hash]
				if valid_stream_key(key)
					&& hash.strip_suffix(".png").unwrap_or(hash).len() >= 16
					&& hash.strip_suffix(".png").unwrap_or(hash).len() <= 128
					&& hash.strip_suffix(".png").unwrap_or(hash).bytes().all(|byte| byte.is_ascii_hexdigit()))
	};
	if !valid_path
		|| !matches!(
			host,
			"cdn.discordapp.com"
				| "media.discordapp.net"
				| "images-ext-1.discordapp.net"
				| "images-ext-2.discordapp.net"
		) {
		return None;
	}
	if host == "cdn.discordapp.com" && !path.starts_with("/streams/") {
		url.set_host(Some("media.discordapp.net")).ok()?;
	}
	Some(url)
}

/// An audio link's proxied file: only Discord's media proxy (`/external/`) or attachment paths
/// on Discord hosts, never the third-party origin itself.
pub(crate) fn embed_audio_url(source: &str) -> Option<url::Url> {
	proxy_base(source).filter(|url| {
		url.path().starts_with("/external/") || url.path().starts_with("/attachments/")
	})
}

fn valid_stream_key(key: &str) -> bool {
	let mut parts = key.split(':');
	parts.next() == Some("guild")
		&& parts.next().is_some_and(|id| id.parse::<Id>().is_ok())
		&& parts.next().is_some_and(|id| id.parse::<Id>().is_ok())
		&& parts.next().is_some_and(|id| id.parse::<Id>().is_ok())
		&& parts.next().is_none()
}

fn application_icon_url(key: &str, bytes: &[u8]) -> Option<String> {
	if bytes.len() > MAX_APPLICATION_METADATA {
		return None;
	}
	let application: Id = key.strip_prefix("app-icon-")?.parse().ok()?;
	let metadata: discord_protocol::presence::ApplicationIcon =
		discord_protocol::decode(bytes).ok()?;
	let icon = metadata.icon?;
	(metadata.id == application && icon.len() == 32 && icon.bytes().all(|b| b.is_ascii_hexdigit()))
		.then(|| format!("https://cdn.discordapp.com/app-icons/{application}/{icon}.png?size=128"))
}

fn disk_key(key: &str) -> Option<String> {
	if Rendition::parse(key).is_some_and(|rendition| {
		url::Url::parse(rendition.source.as_str())
			.is_ok_and(|url| url.path().starts_with("/streams/"))
	}) {
		return None;
	}
	let url = cdn_url(key)?;
	if lottie_key(key) {
		return Some(format!(
			"embed-{:x}",
			Sha256::digest(format!("{url}#raster320"))
		));
	}
	if key.starts_with("anim:")
		|| key.starts_with("embed:")
		|| key.starts_with("media:")
		|| key.starts_with("gif:")
		|| key.starts_with("game:")
		|| key.starts_with("nameplate-")
		|| key.starts_with("badge-art:")
	{
		Some(format!("embed-{:x}", Sha256::digest(url.as_bytes())))
	} else {
		Some(key.to_owned())
	}
}

/// Small artwork reused across conversations gets its own disk budget, so a burst of large
/// media cannot evict the emoji, badges and decorations shown in almost every view.
fn partition(key: &str) -> model::CachePartition {
	const ARTWORK: [&str; 8] = [
		"emoji-",
		"badge-",
		"clan-",
		"role-icon-",
		"guild-",
		"default-",
		"decoration-",
		"nameplate-",
	];
	// Hover-only nameplate animations and badge catalog art are large and rarely replayed.
	if ARTWORK.iter().any(|prefix| key.starts_with(prefix))
		&& !key.starts_with("nameplate-anim-")
		&& !key.starts_with("badge-art:")
		&& !key.starts_with("emoji-unicode-")
	{
		model::CachePartition::Artwork
	} else {
		model::CachePartition::Media
	}
}

fn partition_root(root: &Path, partition: model::CachePartition) -> PathBuf {
	match partition {
		model::CachePartition::Media => root.to_owned(),
		model::CachePartition::Artwork => root.join(ARTWORK_DIR),
	}
}

/// Cached PNG only; OS alerts never start an image download or block on disk from rendering.
pub(crate) fn notification_image_path(account: Id, key: &str) -> Option<String> {
	let name = disk_key(key)?;
	if name.len() > 160 {
		return None;
	}
	let root = local_store::data_dir()
		.ok()?
		.join("avatars")
		.join(account.to_string());
	partition_root(&root, partition(key))
		.join(format!("{name}.png"))
		.to_str()
		.map(str::to_owned)
}

/// Moves shared artwork cached before the artwork partition existed, once, so upgrading
/// does not download every emoji and badge again. Hashed names cannot be classified and
/// simply age out of the media cache.
fn adopt_artwork(root: &Path) -> io::Result<()> {
	let artwork = root.join(ARTWORK_DIR);
	if artwork.exists() || !root.exists() {
		return Ok(());
	}
	fs::create_dir_all(&artwork)?;
	for entry in fs::read_dir(root)? {
		let entry = entry?;
		let name = entry.file_name();
		let Some(key) = name.to_str().and_then(|name| name.strip_suffix(".png")) else {
			continue;
		};
		if entry.file_type()?.is_file() && partition(key) == model::CachePartition::Artwork {
			fs::rename(entry.path(), artwork.join(&name))?;
		}
	}
	Ok(())
}

struct Control {
	limits: watch::Receiver<model::CachePreferences>,
	clears: async_mpsc::Receiver<model::CachePartition>,
	usage: watch::Sender<Option<Usage>>,
	/// Storage settings show usage as soon as a removal or new budget settles.
	wake: egui::Context,
}
impl Control {
	fn publish(&self, disks: &[Option<Disk>; 2]) {
		let usage = match disks {
			[Some(media), Some(artwork)] => Some([media.usage(), artwork.usage()]),
			_ => None,
		};
		let changed = self.usage.send_if_modified(|current| {
			let changed = *current != usage;
			*current = usage;
			changed
		});
		if changed {
			self.wake.request_repaint();
		}
	}
}

fn open_disks(root: Option<&Path>, limits: model::CachePreferences) -> [Option<Disk>; 2] {
	let Some(root) = root else {
		return [None, None];
	};
	let _ = adopt_artwork(root);
	let open = |partition, limit| {
		Disk::open_with(partition_root(root, partition), limit, limits.retention()).ok()
	};
	[
		open(model::CachePartition::Media, limits.media_limit()),
		open(model::CachePartition::Artwork, limits.artwork_limit()),
	]
}

#[derive(Default)]
struct Queues {
	viewer_still: VecDeque<WorkRequest>,
	viewer_anim: VecDeque<WorkRequest>,
	artwork: VecDeque<WorkRequest>,
	inline_still: VecDeque<WorkRequest>,
	inline_anim: VecDeque<WorkRequest>,
}

impl Queues {
	fn len(&self) -> usize {
		self.viewer_still.len()
			+ self.viewer_anim.len()
			+ self.artwork.len()
			+ self.inline_still.len()
			+ self.inline_anim.len()
	}

	fn is_empty(&self) -> bool {
		self.len() == 0
	}

	fn push(&mut self, req: WorkRequest) {
		let anim = req.animate && budget(&req.key).frames.is_some();
		if Rendition::parse(&req.key).is_some_and(|rendition| rendition.lane == Lane::Viewer) {
			if anim {
				self.viewer_anim.push_back(req);
			} else {
				self.viewer_still.push_back(req);
			}
		} else if partition(&req.key) == model::CachePartition::Artwork && !anim {
			// Animated decorations decode every frame; they must not delay server icons.
			self.artwork.push_back(req);
		} else if anim {
			self.inline_anim.push_back(req);
		} else {
			self.inline_still.push_back(req);
		}
	}

	fn pop_cancelled(&mut self) -> Option<WorkRequest> {
		for queue in [
			&mut self.viewer_still,
			&mut self.viewer_anim,
			&mut self.artwork,
			&mut self.inline_still,
			&mut self.inline_anim,
		] {
			if queue
				.front()
				.is_some_and(|req| req.cancel.load(Ordering::Acquire))
			{
				return queue.pop_front();
			}
		}
		None
	}

	fn pop_next(&mut self, allow_animation: bool) -> Option<WorkRequest> {
		if allow_animation {
			self.viewer_still
				.pop_front()
				.or_else(|| self.viewer_anim.pop_front())
				.or_else(|| self.artwork.pop_front())
				.or_else(|| self.inline_still.pop_front())
				.or_else(|| self.inline_anim.pop_front())
		} else {
			self.viewer_still
				.pop_front()
				.or_else(|| self.artwork.pop_front())
				.or_else(|| self.inline_still.pop_front())
		}
	}
}

async fn run(
	root: Option<&Path>,
	mut requests: async_mpsc::Receiver<WorkRequest>,
	results: ResultSender,
	mut cancelled: watch::Receiver<bool>,
	bundled_only: bool,
	mut control: Control,
) {
	let limits = *control.limits.borrow_and_update();
	let mut disks = open_disks(root, limits);
	control.publish(&disks);
	// Rebuilt for new jobs after the network route changes; running jobs keep theirs.
	let mut client = client_core::network_bypass::RoutedClient::default();
	let mut routed_client = move || {
		client
			.get(|route| {
				client_core::network_bypass::apply_route(wreq::Client::builder(), route)
					.https_only(true)
					.redirect(wreq::redirect::Policy::none())
					.timeout(Duration::from_secs(15))
					.connect_timeout(Duration::from_secs(5))
					// Keep one warm connection per concurrent job so bursts skip new TLS handshakes.
					.pool_max_idle_per_host(JOBS)
					.build()
			})
			.ok()
	};
	let mut cooldown = Instant::now();
	// Eight bounded loads overlap; each downloads and decodes off this loop, which owns the disk.
	let mut jobs = tokio::task::JoinSet::new();
	// Cap active animation jobs to the animation decode concurrency limit so animations waiting
	// for ANIMATION_DECODE_SLOTS never occupy JOBS capacity reserved for still jobs.
	let max_animation_jobs = animation_decode_slots().min(JOBS);
	let mut active_animations = 0usize;
	// Each partition's clear generation. Every job carries the generation it began in, so a
	// download started before a clear still reaches the UI but is not written back to disk.
	let mut cleared = [0u64; 2];
	// Opened pictures first, then small shared artwork, then everything else in order.
	let mut queues = Queues::default();
	loop {
		while !*cancelled.borrow()
			&& let Some(req) = queues.pop_cancelled()
		{
			let sent = tokio::select! {
				biased;
				_ = cancelled.changed() => false,
				sent = results.send(AvatarResult {
					id: req.id,
					key: req.key,
					image: None,
					frames: Vec::new(),
					error: None,
					stage: DecodeStage::Cancelled,
					animated: false,
					_reservation: None,
				}) => sent,
			};
			if !sent {
				jobs.abort_all();
				return;
			}
		}
		while jobs.len() < JOBS
			&& !*cancelled.borrow()
			&& let Some(req) = queues.pop_next(active_animations < max_animation_jobs)
		{
			if req.cancel.load(Ordering::Acquire) {
				let sent = tokio::select! {
					biased;
					_ = cancelled.changed() => false,
					sent = results.send(AvatarResult {
						id: req.id,
						key: req.key,
						image: None,
						frames: Vec::new(),
						error: None,
						stage: DecodeStage::Cancelled,
						animated: false,
						_reservation: None,
					}) => sent,
				};
				if !sent {
					jobs.abort_all();
					return;
				}
				continue;
			}
			let WorkRequest {
				id,
				key,
				animate,
				cancel: job_cancel,
			} = req;
			if let Some((source, edge)) = ui::emoji::bundled_svg(&key) {
				jobs.spawn(async move {
					let image =
						bounded_decode(DECODE_SLOTS.clone(), move || rasterize_emoji(source, edge))
							.await
							.ok()
							.flatten();
					// Bundled shapes are never written to disk.
					let loaded = Loaded {
						id,
						key,
						fetched: None,
						image,
						frames: Vec::new(),
						error: None,
						until: Instant::now(),
						animated: false,
						cancelled: false,
					};
					(u64::MAX, false, loaded)
				});
				continue;
			}
			let urls = (!bundled_only).then(|| job_urls(&key)).flatten();
			let Some(MediaUrls { primary, fallback }) = urls else {
				let sent = tokio::select! {
					biased;
					_ = cancelled.changed() => false,
					sent = results.send(AvatarResult {
						id,
						key,
						image: None,
						frames: Vec::new(),
						error: None,
						stage: DecodeStage::Settled,
						animated: false,
						_reservation: None,
					}) => sent,
				};
				if !sent {
					jobs.abort_all();
					return;
				}
				continue;
			};
			let persistent = disk_key(&key).is_some();
			let disk = &disks[partition(&key) as usize];
			let error = (persistent && disk.is_none()).then_some(CACHE_ERROR);
			// The job reads its cached copy, so a large stored clip never stalls dispatch.
			let cache = disk.as_ref().filter(|_| persistent).map(Disk::reader);
			let generation = cleared[partition(&key) as usize];
			let mut job_budget = budget(&key);
			if !animate {
				job_budget.frames = None;
			}
			let is_animation = job_budget.frames.is_some();
			if is_animation {
				active_animations += 1;
			}
			let job = load(Job {
				id,
				budget: job_budget,
				key,
				url: primary,
				fallback,
				cache,
				error,
				client: (!bundled_only).then(&mut routed_client).flatten(),
				cooldown,
				early: results.clone(),
				cancel: job_cancel,
			});
			jobs.spawn(async move { (generation, is_animation, job.await) });
		}
		let loaded = tokio::select! {
			biased;
			_ = cancelled.changed() => break,
			completed = jobs.join_next(), if !jobs.is_empty() => {
				let Some(Ok(loaded)) = completed else { break };
				loaded
			},
			req = requests.recv(), if queues.len() < QUEUED => {
				let Some(req) = req else { break };
				if *cancelled.borrow() { break; }
				queues.push(req);
				continue;
			},
			changed = control.limits.changed() => {
				if changed.is_err() { break; }
				let limits = *control.limits.borrow_and_update();
				let [media, artwork] = &mut disks;
				for (disk, limit) in [(media, limits.media_limit()), (artwork, limits.artwork_limit())] {
					if let Some(cache) = disk.as_mut()
						&& cache.set_limits(limit, limits.retention()).is_err()
					{
						*disk = None;
					}
				}
				control.publish(&disks);
				continue;
			},
			partition = control.clears.recv() => {
				let Some(partition) = partition else { break };
				cleared[partition as usize] += 1;
				let disk = &mut disks[partition as usize];
				if let Some(cache) = disk.as_mut()
					&& cache.clear().is_err()
				{
					*disk = None;
				}
				control.publish(&disks);
				continue;
			},
		};
		let (
			generation,
			was_animation,
			Loaded {
				id,
				key,
				fetched,
				image,
				frames,
				mut error,
				until,
				animated,
				cancelled: job_cancelled,
			},
		) = loaded;
		if was_animation {
			active_animations = active_animations.saturating_sub(1);
		}
		cooldown = cooldown.max(until);
		if *cancelled.borrow() {
			break;
		}
		if !job_cancelled
			&& generation == cleared[partition(&key) as usize]
			&& disk_key(&key).is_some()
			&& let (Some(disk), Some(bytes)) = (&mut disks[partition(&key) as usize], &fetched)
		{
			if disk.write(&key, bytes).is_err() {
				error = Some(CACHE_ERROR);
			}
			control.publish(&disks);
		}
		// Decoded results can wait for the UI; the encoded source is no longer needed.
		drop(fetched);
		let stage = if job_cancelled {
			DecodeStage::Cancelled
		} else {
			DecodeStage::Settled
		};
		tokio::select! {
			biased;
			_ = cancelled.changed() => break,
			result = results.send(AvatarResult {
			id,
			key,
			image,
			frames,
			error,
			stage,
			animated,
			_reservation: None,
		}) => if !result { break },
		}
		if jobs.is_empty() && queues.is_empty() {
			platform::memory::release_freed_memory();
		}
	}
	jobs.abort_all();
}

fn rasterize_emoji(source: &[u8], edge: u32) -> Option<egui::ColorImage> {
	if !matches!(edge, 64 | 128 | 256) {
		return None;
	}
	let svg = ui::emoji::decode_bundled_svg(source)?;
	let options = resvg::usvg::Options {
		image_href_resolver: resvg::usvg::ImageHrefResolver {
			resolve_data: Box::new(|_, _, _| None),
			resolve_string: Box::new(|_, _| None),
		},
		..Default::default()
	};
	let tree = resvg::usvg::Tree::from_data(&svg, &options).ok()?;
	let mut pixels = resvg::tiny_skia::Pixmap::new(edge, edge)?;
	let padding = edge as f32 / 32.0;
	let scale = (edge as f32 - padding * 2.0) / tree.size().width().max(tree.size().height());
	let transform = resvg::tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, padding, padding);
	resvg::render(&tree, transform, &mut pixels.as_mut());
	Some(egui::ColorImage::new(
		[edge as usize, edge as usize],
		pixels
			.data()
			.as_chunks::<4>()
			.0
			.iter()
			.map(|p| egui::Color32::from_rgba_premultiplied(p[0], p[1], p[2], p[3]))
			.collect(),
	))
}

fn job_urls(key: &str) -> Option<MediaUrls> {
	match Rendition::parse(key) {
		Some(rendition) => media_urls(&rendition),
		None => cdn_url(key).map(|primary| MediaUrls {
			primary,
			fallback: None,
		}),
	}
}

const JOBS: usize = 4;
// Blocking decoders outlive an aborted async waiter. Share admission across
// worker/account replacements and retain each permit in the actual decoder.
static DECODE_SLOTS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(JOBS)));
fn animation_decode_slots() -> usize {
	std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 2))
}

// Cap multi-frame animation decodes separately so a burst of clips leaves CPU headroom for UI,
// audio, and still images.
static ANIMATION_DECODE_SLOTS: LazyLock<Arc<Semaphore>> =
	LazyLock::new(|| Arc::new(Semaphore::new(animation_decode_slots())));

async fn bounded_decode<T: Send + 'static>(
	slots: Arc<Semaphore>,
	decode: impl FnOnce() -> T + Send + 'static,
) -> Result<T, tokio::task::JoinError> {
	let permit = slots.acquire_owned().await.expect("decode slots stay open");
	tokio::task::spawn_blocking(move || {
		let _permit = permit;
		decode()
	})
	.await
}

struct Job {
	id: u64,
	key: String,
	url: String,
	fallback: Option<String>,
	budget: Budget,
	cache: Option<DiskReader>,
	error: Option<&'static str>,
	client: Option<wreq::Client>,
	cooldown: Instant,
	/// Animated sources post their first frame here while the remaining frames decode.
	early: ResultSender,
	cancel: Arc<AtomicBool>,
}
struct Loaded {
	id: u64,
	key: String,
	/// Downloaded source that decoded; the worker stores it on disk.
	fetched: Option<Vec<u8>>,
	image: Option<egui::ColorImage>,
	frames: ui::GifFrames,
	error: Option<&'static str>,
	until: Instant,
	animated: bool,
	cancelled: bool,
}

impl Loaded {
	fn cancelled(id: u64, key: String, until: Instant) -> Self {
		Self {
			id,
			key,
			fetched: None,
			image: None,
			frames: Vec::new(),
			error: None,
			until,
			animated: false,
			cancelled: true,
		}
	}
}

async fn load(job: Job) -> Loaded {
	let Job {
		id,
		key,
		url,
		fallback,
		budget,
		cache,
		mut error,
		client,
		cooldown,
		early,
		cancel,
	} = job;
	if cancel.load(Ordering::Acquire) {
		return Loaded::cancelled(id, key, cooldown);
	}
	let cached = match cache {
		Some(cache) => {
			let name = key.clone();
			match tokio::task::spawn_blocking(move || cache.read(&name)).await {
				Ok(Ok(bytes)) => bytes,
				_ => {
					error = Some(CACHE_ERROR);
					None
				}
			}
		}
		None => None,
	};
	let animated = budget.frames.is_some();
	let mut until = cooldown;
	let mut early = animated.then_some(early);
	let mut stale = None;
	if let Some(bytes) = cached {
		if cancel.load(Ordering::Acquire) {
			return Loaded::cancelled(id, key, until);
		}
		let clip = is_isobmff(&bytes);
		let (image, frames, _, cancelled) = decode_blocking(
			id,
			&key,
			bytes,
			false,
			budget,
			early.clone(),
			cancel.clone(),
		)
		.await;
		if cancelled || cancel.load(Ordering::Acquire) {
			return Loaded::cancelled(id, key, until);
		}
		// A single stored frame is fetched again: a static rendition may share its cache name.
		// A cached clip is already the full source; fetching it again cannot improve decoding.
		if image.is_some() && (!animated || frames.len() >= 2 || clip) {
			return Loaded {
				id,
				key,
				fetched: None,
				image,
				frames,
				error,
				until,
				animated,
				cancelled: false,
			};
		}
		if image.is_some() {
			early = None;
		}
		stale = image;
	}
	let (mut image, mut frames, mut fetched) = (None, Vec::new(), None);
	if let Some(client) = &client
		&& Instant::now() >= cooldown
	{
		for url in std::iter::once(url).chain(fallback) {
			if cancel.load(Ordering::Acquire) {
				return Loaded::cancelled(id, key, until);
			}
			let Some(bytes) = fetch(client, &key, url, &mut until).await else {
				continue;
			};
			let cancelled;
			(image, frames, fetched, cancelled) = decode_blocking(
				id,
				&key,
				bytes,
				lottie_key(&key),
				budget,
				early.clone(),
				cancel.clone(),
			)
			.await;
			if cancelled || cancel.load(Ordering::Acquire) {
				return Loaded::cancelled(id, key, until);
			}
			if image.is_some() {
				break;
			}
		}
	}
	if cancel.load(Ordering::Acquire) {
		return Loaded::cancelled(id, key, until);
	}
	let fetched = fetched.filter(|_| image.is_some());
	let image = image.or(stale);
	Loaded {
		id,
		key,
		fetched,
		image,
		frames,
		error,
		until,
		animated,
		cancelled: false,
	}
}

async fn fetch(
	client: &wreq::Client,
	key: &str,
	url: String,
	until: &mut Instant,
) -> Option<Vec<u8>> {
	let url = if key.starts_with("app-icon-") {
		let metadata = download(client, &url, until, MAX_APPLICATION_METADATA).await?;
		application_icon_url(key, &metadata)?
	} else {
		url
	};
	let limit = if lottie_key(key) {
		MAX_LOTTIE_ENCODED
	} else {
		encoded_limit(key)
	};
	download(client, &url, until, limit).await
}

/// Decode on a blocking thread so loads decode in parallel. Returns the stored bytes too:
/// a fetched Lottie source is replaced by its rendered PNG.
async fn decode_blocking(
	id: u64,
	key: &str,
	bytes: Vec<u8>,
	lottie: bool,
	budget: Budget,
	early: Option<ResultSender>,
	cancel: Arc<AtomicBool>,
) -> (
	Option<egui::ColorImage>,
	ui::GifFrames,
	Option<Vec<u8>>,
	bool,
) {
	let key = key.to_owned();
	let slots = if budget.frames.is_some() {
		ANIMATION_DECODE_SLOTS.clone()
	} else {
		DECODE_SLOTS.clone()
	};
	bounded_decode(slots, move || {
		if cancel.load(Ordering::Acquire) {
			return (None, Vec::new(), None, true);
		}
		let Some(bytes) = (if lottie {
			render_lottie(&bytes)
		} else {
			Some(bytes)
		}) else {
			return (None, Vec::new(), None, false);
		};
		let Some(frame_budget) = budget.frames else {
			return (decode(&bytes, &budget), Vec::new(), Some(bytes), false);
		};
		let preview = std::sync::Mutex::new(None);
		let post = |image: &egui::ColorImage| {
			if cancel.load(Ordering::Relaxed) {
				return;
			}
			// Keep the opening frame if decoding the rest fails, without opening the clip again.
			if is_isobmff(&bytes) {
				*preview.lock().expect("preview decode owns its mutex") = Some(image.clone());
			}
			if let Some(results) = &early {
				results.preview(AvatarResult {
					id,
					key: key.clone(),
					image: Some(image.clone()),
					frames: Vec::new(),
					error: None,
					stage: DecodeStage::Preview,
					animated: false,
					_reservation: None,
				});
			}
		};
		let mut frames =
			decode_animation_with_cancel(&bytes, &frame_budget, &cancel, post).unwrap_or_default();
		if cancel.load(Ordering::Acquire) {
			return (None, Vec::new(), None, true);
		}
		// A profile effect layer that plays its file once keeps the last frame for the rest of
		// its duration, as browsers do, instead of jumping back to the first frame.
		if Cosmetic::parse(&key) == Some(Cosmetic::Effect)
			&& apng_plays(&bytes).is_some_and(|plays| plays > 0)
			&& let Some((delay, _)) = frames.last_mut()
		{
			*delay = Duration::from_secs(60 * 60);
		}
		let image = frames
			.first()
			.map(|(_, image)| image.as_ref().clone())
			.or_else(|| preview.into_inner().ok().flatten())
			.or_else(|| {
				// A failed clip already tried to produce its first frame within the decode deadline.
				if is_isobmff(&bytes) {
					None
				} else {
					decode(&bytes, &budget)
				}
			});
		(image, frames, Some(bytes), false)
	})
	.await
	.unwrap_or((None, Vec::new(), None, false))
}

/// Render one bounded static preview; the resulting PNG is what enters the disk cache.
fn render_lottie(bytes: &[u8]) -> Option<Vec<u8>> {
	if bytes.len() > MAX_LOTTIE_ENCODED {
		return None;
	}
	let source = std::str::from_utf8(bytes).ok()?;
	let animation = Lottie::from_json_str(source).ok()?;
	if animation.width == 0
		|| animation.height == 0
		|| animation.width > 1024
		|| animation.height > 1024
	{
		return None;
	}
	let scale = 320.0 / animation.width.max(animation.height) as f32;
	let frame = Renderer::default()
		.render_frame(
			&animation,
			animation.in_point,
			RenderConfig::new(Rgba8::TRANSPARENT, scale),
		)
		.ok()?;
	let mut pixels = frame.pixels;
	for pixel in pixels.as_chunks_mut::<4>().0 {
		let alpha = u16::from(pixel[3]);
		if alpha == 0 {
			pixel[..3].fill(0);
		} else if alpha < 255 {
			for channel in &mut pixel[..3] {
				*channel = ((u16::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
			}
		}
	}
	let mut png = Vec::new();
	image::codecs::png::PngEncoder::new(&mut png)
		.write_image(
			&pixels,
			frame.width,
			frame.height,
			image::ExtendedColorType::Rgba8,
		)
		.ok()?;
	(png.len() <= MAX_ENCODED).then_some(png)
}

async fn download(
	client: &wreq::Client,
	url: &str,
	cooldown: &mut Instant,
	limit: usize,
) -> Option<Vec<u8>> {
	if Instant::now() < *cooldown {
		return None;
	}
	let response = client_core::fingerprint::discord_request(client.get(url), url)
		.send()
		.await
		.ok()?;
	if response.status() == wreq::StatusCode::TOO_MANY_REQUESTS {
		let seconds = response
			.headers()
			.get(wreq::header::RETRY_AFTER)
			.and_then(|value| value.to_str().ok())
			.and_then(|value| value.parse::<f64>().ok())
			.filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
			.unwrap_or(60.0);
		// A nonsensical delay suspends this session's CDN requests, rather than retrying early.
		*cooldown = Instant::now()
			.checked_add(Duration::try_from_secs_f64(seconds.max(1.0)).unwrap_or(Duration::MAX))
			.unwrap_or_else(|| Instant::now() + Duration::from_secs(100 * 365 * 24 * 60 * 60));
		return None;
	}
	if !response.status().is_success()
		|| response
			.content_length()
			.is_some_and(|length| length > limit as u64)
	{
		return None;
	}
	let mut bytes =
		Vec::with_capacity(response.content_length().unwrap_or(4096).min(limit as u64) as usize);
	let mut response_body = std::pin::pin!(response.bytes_stream());
	while let Some(chunk) = futures_util::StreamExt::next(&mut response_body)
		.await
		.transpose()
		.ok()?
	{
		if bytes.len().checked_add(chunk.len())? > limit {
			return None;
		}
		bytes.extend_from_slice(&chunk);
	}
	Some(bytes)
}

fn decode(bytes: &[u8], budget: &Budget) -> Option<egui::ColorImage> {
	if bytes.len() > budget.encoded {
		return None;
	}
	if platform::heic::is_heic(bytes) {
		let (width, height, rgba) =
			platform::heic::decode(bytes, budget.canvas, budget.alloc, budget.fit)?;
		let image = resize_to(image::RgbaImage::from_raw(width, height, rgba)?, budget.fit);
		return Some(egui::ColorImage::from_rgba_unmultiplied(
			[image.width() as usize, image.height() as usize],
			image.as_raw(),
		));
	}
	if is_isobmff(bytes) {
		return std::thread::scope(|scope| {
			scope
				.spawn(|| first_video_frame(bytes, budget.fit))
				.join()
				.ok()
				.flatten()
		});
	}
	// Provider previews can be GIF/JPEG/WebP; decode only the first frame, within limits.
	let mut reader = image::ImageReader::new(Cursor::new(bytes))
		.with_guessed_format()
		.ok()?;
	let mut limits = image::Limits::default();
	limits.max_image_width = Some(budget.canvas);
	limits.max_image_height = Some(budget.canvas);
	limits.max_alloc = Some(budget.alloc);
	reader.limits(limits.clone());
	let mut decoder = reader.into_decoder().ok()?;
	// `into_decoder` checks dimensions but, unlike `ImageReader::decode`, does not
	// reserve the output allocation. Preserve that reservation before either path.
	use image::ImageDecoder;
	limits.reserve(decoder.total_bytes()).ok()?;
	decoder.set_limits(limits).ok()?;
	let (width, height) = decoder.dimensions();
	if decoder.color_type() == image::ColorType::Rgba8
		&& width <= budget.fit
		&& height <= budget.fit
	{
		// CDN renditions already at their target size need one full-image allocation.
		// Decode into Color32's safe byte view, then premultiply with bounded scratch.
		let mut image = egui::ColorImage::filled(
			[width as usize, height as usize],
			egui::Color32::TRANSPARENT,
		);
		decoder.read_image(image.as_raw_mut()).ok()?;
		for chunk in image.as_raw_mut().chunks_mut(64 * 1024) {
			let converted = egui::ColorImage::from_rgba_unmultiplied([chunk.len() / 4, 1], chunk);
			chunk.copy_from_slice(converted.as_raw());
		}
		return Some(image);
	}
	let mut image = image::DynamicImage::from_decoder(decoder).ok()?;
	if image.width() > budget.fit || image.height() > budget.fit {
		image = image.resize(
			budget.fit,
			budget.fit,
			image::imageops::FilterType::Lanczos3,
		);
	}
	let image = image.into_rgba8();
	Some(egui::ColorImage::from_rgba_unmultiplied(
		[image.width() as usize, image.height() as usize],
		image.as_raw(),
	))
}

fn resize_to(image: image::RgbaImage, fit: u32) -> image::RgbaImage {
	let (src_w, src_h) = image.dimensions();
	let (width, height) = ui::fit_edge(src_w, src_h, fit);
	if (width, height) == (src_w, src_h) {
		return image;
	}
	let mut premul = image.as_raw().to_vec();
	for px in premul.as_chunks_mut::<4>().0 {
		let a = u16::from(px[3]);
		if a == 0 {
			*px = [0, 0, 0, 0];
		} else if a < 255 {
			px[0] = ((u16::from(px[0]) * a + 127) / 255) as u8;
			px[1] = ((u16::from(px[1]) * a + 127) / 255) as u8;
			px[2] = ((u16::from(px[2]) * a + 127) / 255) as u8;
		}
	}
	let Some(mut scaled) = ui::downscale_rgba(src_w, src_h, &premul, width, height) else {
		return image;
	};
	for px in scaled.as_chunks_mut::<4>().0 {
		let a = u16::from(px[3]);
		if a == 0 {
			*px = [0, 0, 0, 0];
		} else if a < 255 {
			px[0] = ((u16::from(px[0]) * 255 + a / 2) / a).min(255) as u8;
			px[1] = ((u16::from(px[1]) * 255 + a / 2) / a).min(255) as u8;
			px[2] = ((u16::from(px[2]) * 255 + a / 2) / a).min(255) as u8;
		}
	}
	image::RgbaImage::from_raw(width, height, scaled).unwrap_or(image)
}

fn shrink_color_image(image: &egui::ColorImage, fit: u32) -> egui::ColorImage {
	let [src_w, src_h] = image.resolution();
	let (dst_w, dst_h) = ui::fit_edge(src_w as u32, src_h as u32, fit);
	if (dst_w as usize, dst_h as usize) == (src_w, src_h) {
		return image.clone();
	}
	let Some(scaled) = ui::downscale_rgba(src_w as u32, src_h as u32, image.as_raw(), dst_w, dst_h)
	else {
		return image.clone();
	};
	egui::ColorImage::from_rgba_premultiplied([dst_w as usize, dst_h as usize], &scaled)
}

fn shrink_frames<T>(frames: &mut [(T, Arc<egui::ColorImage>)], fit: u32) -> usize {
	let mut total = 0;
	for (_, image) in frames.iter_mut() {
		*image = Arc::new(shrink_color_image(image, fit));
		total += image.pixels().len() * 4;
	}
	total
}

/// The opening picture of a clip: the still for provider video Discord cannot proxy, and for a
/// clip too long to decode whole.
fn first_video_frame(bytes: &[u8], fit: u32) -> Option<egui::ColorImage> {
	let started = Instant::now();
	let bytes: Arc<[u8]> = bytes.into();
	let mut decoder = open_preview_decoder(bytes, started)?;
	while started.elapsed() < Duration::from_secs(3) {
		match decoder.poll_video() {
			Ok(std::task::Poll::Pending) => {
				let _ = decoder.poll_audio();
				std::thread::sleep(Duration::from_millis(2));
			}
			Ok(std::task::Poll::Ready(Some(platform::video::Sample::Video {
				picture, ..
			}))) => {
				let (width, height, rgba) = picture.to_rgba()?;
				let pixels = (width as usize).checked_mul(height as usize)?;
				if width == 0 || height == 0 || rgba.len() != pixels.checked_mul(4)? {
					return None;
				}
				let image = resize_to(image::RgbaImage::from_raw(width, height, rgba)?, fit);
				return Some(egui::ColorImage::from_rgba_unmultiplied(
					[image.width() as usize, image.height() as usize],
					image.as_raw(),
				));
			}
			Ok(std::task::Poll::Ready(Some(_))) => {}
			Ok(std::task::Poll::Ready(None)) | Err(_) => return None,
		}
	}
	None
}

fn open_preview_decoder(bytes: Arc<[u8]>, started: Instant) -> Option<platform::video::Decoder> {
	let source = Box::new(Cursor::new(bytes));
	#[cfg(target_os = "linux")]
	let decoder = platform::video::Decoder::open_until(source, started + Duration::from_secs(3));
	#[cfg(not(target_os = "linux"))]
	let decoder = platform::video::Decoder::open(source);
	decoder
		.ok()
		.filter(|_| started.elapsed() < Duration::from_secs(3))
}

fn decode_motion_video_with_cancel(
	bytes: &[u8],
	budget: &FrameBudget,
	cancel: &AtomicBool,
	first: impl Fn(&egui::ColorImage),
) -> Option<ui::GifFrames> {
	let started = Instant::now();
	let mut fit = budget.fit;
	let mut shrinks = budget.shrinks;
	let mut posted = false;
	let bytes: Arc<[u8]> = bytes.into();
	let mut decoder = open_preview_decoder(bytes, started)?;
	let duration = decoder.info().duration;
	let mut frames: Vec<(f64, Arc<egui::ColorImage>)> = Vec::new();
	let mut total = 0usize;
	let mut stride = 1usize;
	let mut index = 0usize;
	loop {
		// A partial clip would loop with a visible jump; the embed falls back to its GIF instead.
		if cancel.load(Ordering::Relaxed)
			|| index >= 600
			|| started.elapsed() > Duration::from_secs(3)
		{
			return None;
		}
		match decoder.poll_video() {
			Ok(std::task::Poll::Pending) => {
				let _ = decoder.poll_audio();
				std::thread::sleep(Duration::from_millis(2));
			}
			Ok(std::task::Poll::Ready(Some(platform::video::Sample::Video { pts, picture }))) => {
				if !index.is_multiple_of(stride) {
					#[cfg(target_os = "linux")]
					decoder.recycle(picture);
					index += 1;
					continue;
				}
				// Clip frames are resized and cached once, so the CPU conversion stays.
				let (width, height, rgba) = picture.to_rgba()?;
				#[cfg(target_os = "linux")]
				decoder.recycle(picture);
				let pixels = (width as usize).checked_mul(height as usize)?;
				if width == 0 || height == 0 || rgba.len() != pixels.checked_mul(4)? {
					return None;
				}
				let image = image::RgbaImage::from_raw(width, height, rgba)?;
				let image = resize_to(image, fit);
				let mut stored = Arc::new(egui::ColorImage::from_rgba_unmultiplied(
					[image.width() as usize, image.height() as usize],
					image.as_raw(),
				));
				let mut frame_bytes = stored.pixels().len() * 4;
				// accept_frames also keeps one playback texture the size of this frame.
				while total + 2 * frame_bytes > budget.bytes && shrinks > 0 {
					shrinks -= 1;
					fit = ((fit as f32 * 0.707) as u32).max(1);
					stored = Arc::new(shrink_color_image(&stored, fit));
					frame_bytes = stored.pixels().len() * 4;
					total = shrink_frames(&mut frames, fit);
				}
				if frames.len() >= budget.count || total + 2 * frame_bytes > budget.bytes {
					frames = frames.chunks(2).map(|pair| pair[0].clone()).collect();
					total = frames
						.iter()
						.map(|(_, image)| image.pixels().len() * 4)
						.sum();
					stride *= 2;
				}
				if !posted {
					first(&stored);
					posted = true;
				}
				total += frame_bytes;
				frames.push((pts, stored));
				index += 1;
			}
			Ok(std::task::Poll::Ready(Some(_))) => {}
			Ok(std::task::Poll::Ready(None)) => break,
			Err(_) => return None,
		}
	}
	if frames.len() < 2 {
		return None;
	}
	let mut timed = Vec::with_capacity(frames.len());
	for pair in frames.windows(2) {
		timed.push((frame_delay(pair[1].0 - pair[0].0), pair[0].1.clone()));
	}
	let (pts, image) = frames.last()?;
	let tail = if duration.is_finite() && duration > *pts {
		frame_delay(duration - *pts)
	} else {
		timed
			.last()
			.map(|(delay, _)| *delay)
			.unwrap_or_else(|| Duration::from_millis(50))
	};
	timed.push((tail, image.clone()));
	Some(timed)
}

fn is_isobmff(bytes: &[u8]) -> bool {
	bytes.len() >= 12
		&& matches!(
			&bytes[4..8],
			b"ftyp" | b"moov" | b"mdat" | b"free" | b"skip" | b"wide"
		)
}

fn frame_delay(seconds: f64) -> Duration {
	let millis = if seconds.is_finite() {
		(seconds * 1000.0).round() as u64
	} else {
		50
	};
	Duration::from_millis(millis.clamp(20, 10_000))
}

#[cfg(test)]
fn decode_animation(
	bytes: &[u8],
	budget: &FrameBudget,
	first: impl Fn(&egui::ColorImage) + Send,
) -> Option<ui::GifFrames> {
	decode_animation_with_cancel(bytes, budget, &AtomicBool::new(false), first)
}

fn decode_animation_with_cancel(
	bytes: &[u8],
	budget: &FrameBudget,
	cancel: &AtomicBool,
	first: impl Fn(&egui::ColorImage) + Send,
) -> Option<ui::GifFrames> {
	if bytes.len() > MAX_ANIMATED_ENCODED || cancel.load(Ordering::Relaxed) {
		return None;
	}
	if is_isobmff(bytes) {
		return std::thread::scope(|scope| {
			scope
				.spawn(move || decode_motion_video_with_cancel(bytes, budget, cancel, first))
				.join()
				.ok()
				.flatten()
		});
	}
	let started = Instant::now();
	let mut fit = budget.fit;
	let mut shrinks = budget.shrinks;
	let mut posted = false;
	let mut frames: ui::GifFrames = Vec::new();
	let mut total = 0;
	let mut stride = 1;
	for (index, frame) in animation_frames(bytes)?.enumerate() {
		// A partial clip would loop with a visible jump; keep the still first frame instead.
		// The deadline waits for two frames so one slow resize of a short GIF still animates.
		if cancel.load(Ordering::Relaxed)
			|| index == 600
			|| (frames.len() >= 2 && started.elapsed() > Duration::from_secs(3))
		{
			return None;
		}
		let frame = frame.ok()?;
		let (numerator, denominator) = frame.delay().numer_denom_ms();
		let delay = Duration::from_millis(
			(u64::from(numerator) / u64::from(denominator.max(1))).clamp(20, 10_000),
		);
		if !index.is_multiple_of(stride) {
			frames.last_mut()?.0 += delay;
			continue;
		}
		let image = resize_to(frame.into_buffer(), fit);
		let mut stored = Arc::new(egui::ColorImage::from_rgba_unmultiplied(
			[image.width() as usize, image.height() as usize],
			image.as_raw(),
		));
		let mut frame_bytes = stored.pixels().len() * 4;
		// accept_frames also keeps one playback texture the size of this frame.
		while total + 2 * frame_bytes > budget.bytes && shrinks > 0 {
			shrinks -= 1;
			fit = ((fit as f32 * 0.707) as u32).max(1);
			stored = Arc::new(shrink_color_image(&stored, fit));
			frame_bytes = stored.pixels().len() * 4;
			total = shrink_frames(&mut frames, fit);
		}
		if frames.len() >= budget.count || total + 2 * frame_bytes > budget.bytes {
			frames = frames
				.chunks(2)
				.map(|pair| {
					(
						pair.iter().map(|(delay, _)| *delay).sum(),
						pair[0].1.clone(),
					)
				})
				.collect();
			total = frames
				.iter()
				.map(|(_, image)| image.pixels().len() * 4)
				.sum();
			stride *= 2;
		}
		if !posted {
			first(&stored);
			posted = true;
		}
		total += frame_bytes;
		frames.push((delay, stored));
	}
	Some(frames)
}

/// The APNG play count from `acTL`, where 0 means forever; `None` for other images.
fn apng_plays(bytes: &[u8]) -> Option<u32> {
	let mut chunks = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n")?;
	while let [a, b, c, d, kind @ ..] = chunks
		&& kind.len() >= 8
	{
		let length = u32::from_be_bytes([*a, *b, *c, *d]) as usize;
		let (name, data) = kind.split_at(4);
		match name {
			b"acTL" => return Some(u32::from_be_bytes(data.get(4..8)?.try_into().ok()?)),
			b"IDAT" => return None,
			_ => chunks = data.get(length.checked_add(4)?..)?,
		}
	}
	None
}

fn animation_frames(bytes: &[u8]) -> Option<image::Frames<'_>> {
	use image::{AnimationDecoder, ImageDecoder};
	let mut limits = image::Limits::default();
	limits.max_image_width = Some(ANIMATION_CANVAS);
	limits.max_image_height = Some(ANIMATION_CANVAS);
	limits.max_alloc = Some(ANIMATION_ALLOC);
	Some(match image::guess_format(bytes).ok()? {
		image::ImageFormat::Gif => {
			let mut decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).ok()?;
			decoder.set_limits(limits).ok()?;
			decoder.into_frames()
		}
		image::ImageFormat::WebP => {
			let mut decoder = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)).ok()?;
			decoder.set_limits(limits).ok()?;
			decoder.into_frames()
		}
		image::ImageFormat::Png => {
			let mut decoder = image::codecs::png::PngDecoder::new(Cursor::new(bytes)).ok()?;
			decoder.set_limits(limits).ok()?;
			decoder.apng().ok()?.into_frames()
		}
		_ => return None,
	})
}

/// What a job needs to read one cached file off the worker loop; the loop keeps the accounting.
struct DiskReader {
	root: PathBuf,
	retention: Duration,
}
impl DiskReader {
	fn read(&self, key: &str) -> io::Result<Option<Vec<u8>>> {
		let name = disk_key(key).ok_or(io::ErrorKind::InvalidInput)?;
		let path = self.root.join(format!("{name}.png"));
		let file = match OpenOptions::new().read(true).write(true).open(&path) {
			Ok(file) => file,
			Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
			Err(error) => return Err(error),
		};
		let metadata = file.metadata()?;
		if metadata.len() > encoded_limit(key) as u64
			|| SystemTime::now()
				.duration_since(metadata.modified()?)
				.unwrap_or_default()
				>= self.retention
		{
			return Ok(None);
		}
		let mut bytes = Vec::with_capacity(metadata.len() as usize);
		(&file)
			.take(encoded_limit(key) as u64 + 1)
			.read_to_end(&mut bytes)?;
		if bytes.len() > encoded_limit(key) {
			return Ok(None);
		}
		file.set_modified(SystemTime::now())?;
		Ok(Some(bytes))
	}
}
struct Disk {
	root: PathBuf,
	bytes: u64,
	files: usize,
	last_prune: Instant,
	limit: model::DiskLimit,
	retention: Duration,
}
impl Disk {
	#[cfg(test)]
	fn open(root: PathBuf) -> io::Result<Self> {
		Self::open_with(
			root,
			model::DiskLimit {
				bytes: MAX_DISK,
				files: MAX_FILES,
			},
			RETENTION,
		)
	}
	fn open_with(root: PathBuf, limit: model::DiskLimit, retention: Duration) -> io::Result<Self> {
		fs::create_dir_all(&root)?;
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
		}
		let mut disk = Self {
			root,
			bytes: 0,
			files: 0,
			last_prune: Instant::now(),
			limit,
			retention,
		};
		disk.prune(0, 0)?;
		Ok(disk)
	}
	fn usage(&self) -> model::CacheUsage {
		model::CacheUsage {
			bytes: self.bytes,
			files: self.files,
		}
	}
	/// Smaller budgets or retention evict immediately; larger ones apply to later writes.
	fn set_limits(&mut self, limit: model::DiskLimit, retention: Duration) -> io::Result<()> {
		self.limit = limit;
		self.retention = retention;
		self.prune(0, 0)
	}
	/// Removes this partition's images but not nested partitions.
	fn clear(&mut self) -> io::Result<()> {
		for entry in fs::read_dir(&self.root)? {
			let entry = entry?;
			if entry.file_type()?.is_file() {
				fs::remove_file(entry.path())?;
			}
		}
		self.bytes = 0;
		self.files = 0;
		Ok(())
	}
	fn reader(&self) -> DiskReader {
		DiskReader {
			root: self.root.clone(),
			retention: self.retention,
		}
	}
	fn write(&mut self, key: &str, bytes: &[u8]) -> io::Result<()> {
		if cdn_url(key).is_none() || bytes.len() > encoded_limit(key) {
			return Err(io::ErrorKind::InvalidInput.into());
		}
		let name = disk_key(key).ok_or(io::ErrorKind::InvalidInput)?;
		let path = self.root.join(format!("{name}.png"));
		if self.bytes + bytes.len() as u64 > self.limit.bytes
			|| self.files + 1 > self.limit.files
			|| self.last_prune.elapsed() >= Duration::from_secs(24 * 60 * 60)
		{
			self.prune(bytes.len() as u64, 1)?;
		}
		let previous = fs::metadata(&path).ok().map(|m| m.len());
		static SEQUENCE: AtomicU64 = AtomicU64::new(0);
		let temp = self.root.join(format!(
			"{}.{}.part",
			std::process::id(),
			SEQUENCE.fetch_add(1, Ordering::Relaxed)
		));
		let result = (|| {
			let mut options = OpenOptions::new();
			options.write(true).create_new(true);
			#[cfg(unix)]
			{
				use std::os::unix::fs::OpenOptionsExt;
				options.mode(0o600);
			}
			let mut file = options.open(&temp)?;
			file.write_all(bytes)?;
			drop(file);
			#[cfg(windows)]
			if path.exists() {
				fs::remove_file(&path)?;
			}
			fs::rename(&temp, &path)
		})();
		if result.is_err() {
			let _ = fs::remove_file(&temp);
		}
		result?;
		self.bytes = self.bytes.saturating_sub(previous.unwrap_or(0)) + bytes.len() as u64;
		self.files += usize::from(previous.is_none());
		Ok(())
	}
	fn prune(&mut self, reserve_bytes: u64, reserve_files: usize) -> io::Result<()> {
		// Keep only 32 eviction candidates in RAM even if a pre-existing directory is enormous.
		loop {
			let mut oldest = BinaryHeap::new();
			self.bytes = 0;
			self.files = 0;
			for entry in fs::read_dir(&self.root)? {
				let entry = entry?;
				let metadata = entry.metadata()?;
				if !metadata.is_file() {
					continue;
				}
				let modified = metadata.modified()?;
				if entry
					.path()
					.extension()
					.is_some_and(|extension| extension == "part")
					|| SystemTime::now()
						.duration_since(modified)
						.unwrap_or_default()
						>= self.retention
				{
					fs::remove_file(entry.path())?;
					continue;
				}
				self.bytes = self.bytes.saturating_add(metadata.len());
				self.files += 1;
				oldest.push((modified, entry.path(), metadata.len()));
				if oldest.len() > 32 {
					oldest.pop();
				}
			}
			if self.bytes + reserve_bytes <= self.limit.bytes
				&& self.files + reserve_files <= self.limit.files
			{
				break;
			}
			for (_, path, bytes) in oldest.into_sorted_vec() {
				fs::remove_file(path)?;
				self.bytes = self.bytes.saturating_sub(bytes);
				self.files -= 1;
				if self.bytes + reserve_bytes <= self.limit.bytes
					&& self.files + reserve_files <= self.limit.files
				{
					break;
				}
			}
		}
		self.last_prune = Instant::now();
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	#[tokio::test]
	async fn decoder_slots_follow_running_closures_after_waiter_abort() {
		let slots = Arc::new(Semaphore::new(1));
		let (started, ready) = tokio::sync::oneshot::channel();
		let (release, finish) = mpsc::channel();
		let retired = tokio::spawn(bounded_decode(slots.clone(), move || {
			started.send(()).unwrap();
			finish.recv_timeout(Duration::from_secs(5)).unwrap();
		}));
		tokio::time::timeout(Duration::from_secs(5), ready)
			.await
			.unwrap()
			.unwrap();
		retired.abort();
		assert!(retired.await.unwrap_err().is_cancelled());
		assert!(slots.try_acquire().is_err());
		let mut replacement = tokio::spawn(bounded_decode(slots.clone(), || 42));
		assert!(
			tokio::time::timeout(Duration::from_millis(20), &mut replacement)
				.await
				.is_err()
		);
		release.send(()).unwrap();
		assert_eq!(
			tokio::time::timeout(Duration::from_secs(5), replacement)
				.await
				.unwrap()
				.unwrap()
				.unwrap(),
			42
		);
		assert_eq!(slots.available_permits(), 1);
	}

	#[tokio::test]
	async fn cancelled_decoder_admission_drops_queued_work() {
		struct Pending(Arc<AtomicBool>);
		impl Drop for Pending {
			fn drop(&mut self) {
				self.0.store(true, Ordering::Release);
			}
		}
		let slots = Arc::new(Semaphore::new(JOBS));
		let occupied = slots.clone().acquire_many_owned(JOBS as u32).await.unwrap();
		let dropped = Arc::new(AtomicBool::new(false));
		let pending = Pending(dropped.clone());
		let mut queued = tokio::spawn(bounded_decode(slots.clone(), move || {
			drop(pending);
			42
		}));
		assert!(
			tokio::time::timeout(Duration::from_millis(20), &mut queued)
				.await
				.is_err()
		);
		queued.abort();
		assert!(queued.await.unwrap_err().is_cancelled());
		assert!(dropped.load(Ordering::Acquire));
		drop(occupied);
		assert_eq!(slots.available_permits(), JOBS);
	}

	// Exact pre-optimization decoder, retained only as a pixel/limit and RSS comparator.
	fn legacy_decode(bytes: &[u8], budget: &Budget) -> Option<egui::ColorImage> {
		if bytes.len() > budget.encoded {
			return None;
		}
		// Provider previews can be GIF/JPEG/WebP; decode only the first frame, within limits.
		let mut reader = image::ImageReader::new(Cursor::new(bytes))
			.with_guessed_format()
			.ok()?;
		let mut limits = image::Limits::default();
		limits.max_image_width = Some(budget.canvas);
		limits.max_image_height = Some(budget.canvas);
		limits.max_alloc = Some(budget.alloc);
		reader.limits(limits);
		let mut image = reader.decode().ok()?;
		if image.width() > budget.fit || image.height() > budget.fit {
			image = image.resize(
				budget.fit,
				budget.fit,
				image::imageops::FilterType::Lanczos3,
			);
		}
		let image = image.into_rgba8();
		Some(egui::ColorImage::from_rgba_unmultiplied(
			[image.width() as usize, image.height() as usize],
			image.as_raw(),
		))
	}

	#[test]
	fn offline_emoji_worker_rejects_network_requests() {
		let runtime = tokio::runtime::Runtime::new().unwrap();
		let mut worker =
			super::AvatarWorker::start_bundled(&runtime, egui::Context::default()).unwrap();
		assert!(!worker.request("emoji-9001".into()));
		assert!(!worker.request("1-01234567890123456789012345678901".into()));
		assert!(worker.request("emoji-unicode-0-128".into()));
		let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
		let result = loop {
			if let Some(result) = worker.poll() {
				break result;
			}
			assert!(
				std::time::Instant::now() < deadline,
				"bundled worker did not finish"
			);
			std::thread::sleep(std::time::Duration::from_millis(5));
		};
		assert_eq!(result.key, "emoji-unicode-0-128");
		assert_eq!(result.image.unwrap().resolution(), [128, 128]);
		assert!(result.error.is_none());
		assert!(
			worker
				.shutdown()
				.recv_timeout(std::time::Duration::from_secs(5))
				.unwrap()
				.is_ok()
		);
	}
	#[test]
	fn direct_image_decode_preserves_pixels_formats_and_resize() {
		let rgba = image::RgbaImage::from_fn(256, 67, |x, y| {
			image::Rgba([x as u8, (255 - x) as u8, (y * 83) as u8, x as u8])
		});
		let rgba = image::DynamicImage::ImageRgba8(rgba);
		let gray = image::DynamicImage::ImageLuma8(image::GrayImage::from_fn(256, 3, |x, _| {
			image::Luma([x as u8])
		}));
		let wide = image::DynamicImage::ImageRgba16(image::ImageBuffer::from_fn(256, 3, |x, y| {
			image::Rgba([x as u16 * 257, 32768, y as u16 * 20000, x as u16 * 257])
		}));
		for (source, format) in [
			(rgba.clone(), image::ImageFormat::Png),
			(rgba.clone(), image::ImageFormat::WebP),
			(rgba.clone(), image::ImageFormat::Gif),
			(
				image::DynamicImage::ImageRgb8(rgba.to_rgb8()),
				image::ImageFormat::Png,
			),
			(
				image::DynamicImage::ImageRgb8(rgba.to_rgb8()),
				image::ImageFormat::Jpeg,
			),
			(gray, image::ImageFormat::Png),
			(wide, image::ImageFormat::Png),
		] {
			let mut bytes = Cursor::new(Vec::new());
			source.write_to(&mut bytes, format).unwrap();
			for fit in [128, 256, 512] {
				let budget = Budget {
					fit,
					..Budget::legacy(512)
				};
				let expected = legacy_decode(bytes.get_ref(), &budget).unwrap();
				assert_eq!(
					decode(bytes.get_ref(), &budget).unwrap(),
					expected,
					"{format:?}, fit={fit}"
				);
			}
		}
	}

	#[test]
	fn direct_image_decode_preserves_rejection_limits() {
		let bytes = png(16, 16);
		let base = Budget::legacy(512);
		for budget in [
			Budget {
				encoded: bytes.len() - 1,
				..base
			},
			Budget { canvas: 15, ..base },
			Budget {
				alloc: 16 * 16 * 4 - 1,
				..base
			},
		] {
			assert!(legacy_decode(&bytes, &budget).is_none());
			assert!(decode(&bytes, &budget).is_none());
		}
		for malformed in [b"invalid image".as_slice(), &bytes[..bytes.len() / 2]] {
			assert!(legacy_decode(malformed, &base).is_none());
			assert!(decode(malformed, &base).is_none());
		}
	}

	/// Run the emitted test executable directly under `/usr/bin/time -l`; use release
	/// builds for timing comparisons. Fixture generation is excluded from peak RSS.
	/// Set SEREIN_IMAGE_DECODE_FIXTURE to a prebuilt synthetic 4096x4096 RGBA PNG,
	/// and SEREIN_IMAGE_DECODE_LEGACY=1 only for the original decoder comparison.
	#[test]
	#[ignore = "isolated large-image RSS workload; requires a prebuilt synthetic PNG fixture"]
	fn image_decode_memory_workload() {
		let path = std::env::var_os("SEREIN_IMAGE_DECODE_FIXTURE")
			.expect("set SEREIN_IMAGE_DECODE_FIXTURE to a synthetic 4096x4096 RGBA PNG");
		let bytes = fs::read(path).unwrap();
		let budget =
			budget("media:vs:4096x4096:https://cdn.discordapp.com/attachments/1/2/synthetic.png");
		let legacy = std::env::var_os("SEREIN_IMAGE_DECODE_LEGACY").is_some();
		let decode = if legacy { legacy_decode } else { decode };
		let started = Instant::now();
		let image = decode(&bytes, &budget).expect("synthetic image decodes");
		assert_eq!(image.resolution(), [4096, 4096]);
		assert_eq!(image.pixels().len(), 4096 * 4096);
		std::hint::black_box(&image);
		println!(
			"image_decode_memory_workload legacy={legacy}, elapsed_ms={:.3}, retained_pixel_bytes={}",
			started.elapsed().as_secs_f64() * 1000.0,
			size_of_val(image.pixels())
		);
	}

	fn queued_image(edge: usize) -> AvatarResult {
		AvatarResult {
			id: 0,
			key: "synthetic".into(),
			image: Some(egui::ColorImage::filled([edge, edge], egui::Color32::RED)),
			frames: Vec::new(),
			error: None,
			stage: DecodeStage::Settled,
			animated: false,
			_reservation: None,
		}
	}

	#[tokio::test]
	async fn decoded_result_budget_covers_consumption_and_cancellation() {
		use std::future::Future;
		let (sender, mut receive) = result_channel(egui::Context::default());
		let charge = queued_image(2).bytes();
		let reserved = sender
			.bytes
			.clone()
			.acquire_many_owned((RESULT_BYTES - charge) as u32)
			.await
			.unwrap();
		assert!(sender.send(queued_image(2)).await);
		let held = receive.try_recv().unwrap();
		// Dequeueing alone does not free pixels still being handed to the UI.
		assert_eq!(sender.bytes.available_permits(), 0);
		assert!(!sender.preview(queued_image(2)));
		{
			let mut pending = std::pin::pin!(sender.send(queued_image(2)));
			assert!(
				pending
					.as_mut()
					.poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
					.is_pending()
			);
			drop(held);
			assert!(pending.await);
		}
		let held = receive.try_recv().unwrap();
		{
			let mut cancelled = std::pin::pin!(sender.send(queued_image(2)));
			assert!(
				cancelled
					.as_mut()
					.poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
					.is_pending()
			);
		}
		// Cancelling a waiting send leaks no reservation; a disconnected UI also wakes it.
		assert_eq!(sender.bytes.available_permits(), 0);
		let mut closed = std::pin::pin!(sender.send(queued_image(2)));
		assert!(
			closed
				.as_mut()
				.poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
				.is_pending()
		);
		drop(receive);
		assert!(!closed.await);
		drop(held);
		drop(reserved);
		assert_eq!(sender.bytes.available_permits(), RESULT_BYTES);

		// Frames must consume the byte budget even without a separate still image.
		let (sender, mut receive) = result_channel(egui::Context::default());
		let frame = Arc::new(egui::ColorImage::filled([1024, 1024], egui::Color32::RED));
		let animated = || {
			let mut result = queued_image(0);
			result.image = None;
			result
				.frames
				.push((Duration::from_millis(100), frame.clone()));
			result
		};
		let reserved = sender
			.bytes
			.clone()
			.acquire_many_owned((RESULT_BYTES - 2 * 1024 * 1024) as u32)
			.await
			.unwrap();
		assert!(!sender.preview(animated()));
		let mut pending = std::pin::pin!(sender.send(animated()));
		assert!(
			pending
				.as_mut()
				.poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
				.is_pending()
		);
		drop(reserved);
		assert!(pending.await);
		assert_eq!(receive.try_recv().unwrap().frames.len(), 1);
		assert_eq!(sender.bytes.available_permits(), RESULT_BYTES);
	}

	#[tokio::test]
	async fn decoded_results_reject_oversize_and_repaint_remaining_work() {
		let ctx = egui::Context::default();
		let (sender, results) = result_channel(ctx.clone());
		let (requests, _) = async_mpsc::channel(1);
		let (cancel, _) = watch::channel(false);
		let mut worker = AvatarWorker {
			requests,
			results,
			next_id: AtomicU64::new(0),
			inflight: Mutex::new(HashMap::new()),
			wake: ctx.clone(),
			cancel,
			clear: Arc::new(AtomicBool::new(false)),
			cleanup: None,
			bundled_only: false,
			limits: watch::channel(Default::default()).0,
			clear_partition: async_mpsc::channel(1).0,
			usage: watch::channel(None).1,
		};
		// Smallest square whose pixels exceed the whole result budget.
		let oversized = queued_image((RESULT_BYTES / 4).isqrt() + 1);
		assert!(sender.send(oversized).await);
		assert!(sender.send(queued_image(2)).await);
		for _ in 0..3 {
			let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
			output.textures_delta.clear();
		}
		assert!(!ctx.has_requested_repaint());
		let result = worker.poll().unwrap();
		assert!(result.image.is_none());
		assert!(result.frames.is_empty());
		assert!(result.error.is_some());
		assert!(matches!(result.stage, DecodeStage::Settled));
		assert!(ctx.has_requested_repaint());
		drop(result);
		drop(worker.poll().unwrap());
		assert_eq!(sender.bytes.available_permits(), RESULT_BYTES);
		// Item pressure also drops optional previews and returns their byte reservation.
		for _ in 0..128 {
			assert!(sender.preview(queued_image(1)));
		}
		let available = sender.bytes.available_permits();
		assert!(!sender.preview(queued_image(1)));
		assert_eq!(sender.bytes.available_permits(), available);
		drop(worker);
		assert_eq!(sender.bytes.available_permits(), RESULT_BYTES);
	}

	#[tokio::test]
	#[ignore = "synthetic paused-consumer memory workload; allocates up to 512 MiB"]
	async fn decoded_result_queue_workload() {
		use std::future::Future;
		// Explicit comparator reproduces the old item-only admission using the same results.
		let legacy = std::env::var_os("SEREIN_IMAGE_QUEUE_LEGACY").is_some();
		let (sender, mut receive) = result_channel(egui::Context::default());
		for _ in 0..128 {
			let result = queued_image(1024);
			if legacy {
				assert!(sender.send.send(result).await.is_ok());
			} else {
				let mut send = std::pin::pin!(sender.send(result));
				match send
					.as_mut()
					.poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
				{
					std::task::Poll::Ready(true) => {}
					std::task::Poll::Pending => break,
					std::task::Poll::Ready(false) => panic!("synthetic result rejected"),
				}
			}
		}
		let items = receive.len();
		let mut pixels = 0;
		let mut charged = 0;
		while let Ok(result) = receive.try_recv() {
			pixels += result.image.as_ref().unwrap().pixels().len() * 4;
			charged += result.bytes();
		}
		eprintln!(
			"image_queue legacy={legacy} items={items} pixel_bytes={pixels} estimated_bytes={charged}"
		);
		assert_eq!(
			items,
			if legacy {
				128
			} else {
				RESULT_BYTES / queued_image(1024).bytes()
			}
		);
		assert!(legacy || charged <= RESULT_BYTES);
	}

	#[tokio::test]
	async fn decoded_result_budget_admits_full_viewer_still_and_animation() {
		let (sender, mut receive) = result_channel(egui::Context::default());
		assert!(sender.send(queued_image(4096)).await);
		let still = receive.try_recv().unwrap();
		assert!(still.error.is_none());
		assert_eq!(still.image.as_ref().unwrap().resolution(), [4096, 4096]);
		drop(still);
		assert_eq!(sender.bytes.available_permits(), RESULT_BYTES);

		let mut animation = queued_image(0);
		animation.image = None;
		animation.frames.push((
			Duration::from_millis(100),
			Arc::new(egui::ColorImage::filled([4096, 3072], egui::Color32::BLUE)),
		));
		assert!(sender.send(animation).await);
		let received = receive.try_recv().unwrap();
		assert!(received.error.is_none());
		assert_eq!(received.frames.len(), 1);
		drop(received);
		assert_eq!(sender.bytes.available_permits(), RESULT_BYTES);
	}

	#[test]
	fn apng_sticker_frames_preserve_pixels_and_delays() {
		// Synthetic 1x1 APNG: opaque red for 100 ms, then opaque green for 200 ms.
		let bytes = [
			137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1,
			8, 6, 0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 8, 97, 99, 84, 76, 0, 0, 0, 2, 0, 0, 0, 0,
			243, 141, 147, 112, 0, 0, 0, 26, 102, 99, 84, 76, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1,
			0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 10, 0, 0, 90, 127, 48, 208, 0, 0, 0, 13, 73, 68, 65,
			84, 120, 156, 99, 248, 207, 192, 240, 31, 0, 5, 0, 1, 255, 137, 153, 61, 29, 0, 0, 0,
			26, 102, 99, 84, 76, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1,
			0, 5, 0, 0, 202, 80, 157, 57, 0, 0, 0, 17, 102, 100, 65, 84, 0, 0, 0, 2, 120, 156, 99,
			96, 248, 207, 240, 31, 0, 4, 1, 1, 255, 98, 231, 233, 156, 0, 0, 0, 0, 73, 69, 78, 68,
			174, 66, 96, 130,
		];
		let frames = super::decode_animation(&bytes, &FrameBudget::legacy(160), |_| {}).unwrap();
		assert_eq!(frames.len(), 2);
		assert_eq!(frames[0].0, std::time::Duration::from_millis(100));
		assert_eq!(frames[1].0, std::time::Duration::from_millis(200));
		assert_eq!(frames[0].1.resolution(), [1, 1]);
		assert_eq!(frames[0].1.pixels()[0], eframe::egui::Color32::RED);
		assert_eq!(frames[1].1.pixels()[0], eframe::egui::Color32::GREEN);
		assert!(
			super::decode_animation(&bytes[..100], &FrameBudget::legacy(160), |_| {}).is_none()
		);
	}

	#[test]
	fn sticker_urls_and_decode_budgets_are_scoped() {
		let old = "media:ia:256x256:https://cdn.discordapp.com/emojis/123.gif?size=48&name=wave";
		assert_eq!(
			super::cdn_url(old).as_deref(),
			Some("https://cdn.discordapp.com/emojis/123.gif?size=256&lossless=true")
		);
		assert!(super::cdn_url(&old.replace("123.gif", "123/4.gif")).is_none());
		assert!(super::cdn_url(&old.replace("123.gif", "123.svg")).is_none());
		let gif = "media:ia:256x256:https://media.discordapp.net/attachments/12/34/sticker-56.gif?ex=123&width=80";
		assert_eq!(
			super::cdn_url(gif).as_deref(),
			Some("https://cdn.discordapp.com/attachments/12/34/sticker-56.gif?ex=123")
		);
		for prefix in ["embed", "anim"] {
			for format in [1, 2, 4] {
				let key = format!("{prefix}:sticker-7-{format}");
				let expected = if format == 4 {
					"https://media.discordapp.net/stickers/7.gif?lossless=true"
				} else {
					"https://cdn.discordapp.com/stickers/7.png"
				};
				assert_eq!(super::cdn_url(&key).as_deref(), Some(expected));
				assert_eq!(super::decode_edge(&key), ui::EMBED_EDGE);
				assert!(super::disk_key(&key).unwrap().starts_with("embed-"));
			}
		}
		assert_eq!(
			super::cdn_url("embed:sticker-7-3").as_deref(),
			Some("https://cdn.discordapp.com/stickers/7.json")
		);
		for key in [
			"anim:sticker-7-3",
			"embed:sticker-0-1",
			"embed:sticker-7-5",
			"embed:sticker-7-1?x=1",
			"embed:sticker-../7-1",
			"embed:sticker-https://example.com-1",
		] {
			assert!(super::cdn_url(key).is_none(), "{key}");
		}
		assert!(
			super::decode_animation(
				&vec![0; super::MAX_ANIMATED_ENCODED + 1],
				&FrameBudget::legacy(160),
				|_| {}
			)
			.is_none()
		);
	}

	#[test]
	fn lottie_sticker_renders_to_a_bounded_cached_png() {
		let source = br#"{"v":"5.7.6","fr":30,"ip":0,"op":30,"w":320,"h":320,"layers":[{"ty":4,"ip":0,"op":30,"st":0,"ks":{"o":{"a":0,"k":100},"r":{"a":0,"k":0},"p":{"a":0,"k":[160,160]},"a":{"a":0,"k":[0,0]},"s":{"a":0,"k":[100,100]}},"shapes":[{"ty":"el","p":{"a":0,"k":[0,0]},"s":{"a":0,"k":[200,200]}},{"ty":"fl","c":{"a":0,"k":[0.2,0.6,1,1]},"o":{"a":0,"k":100},"r":1}]}]}"#;
		let png = super::render_lottie(source).expect("supported Lottie preview");
		assert!(png.len() <= super::MAX_ENCODED);
		assert_eq!(
			super::decode(&png, &Budget::legacy(ui::EMBED_EDGE))
				.unwrap()
				.resolution(),
			[320, 320]
		);
		assert!(super::render_lottie(&vec![b' '; super::MAX_LOTTIE_ENCODED + 1]).is_none());
	}
	#[test]
	fn role_icon_urls_are_confined_to_the_role_cdn_path() {
		assert_eq!(
			super::cdn_url("role-icon-7-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").as_deref(),
			Some(
				"https://cdn.discordapp.com/role-icons/7/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png?size=128"
			)
		);
		for key in [
			"role-icon-0-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
			"role-icon-7-../private",
			"role-icon-7-a.png?token=secret",
			"role-icon-7-https://example.com",
		] {
			assert!(super::cdn_url(key).is_none());
		}

		{
			for hash in [
				"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
				"a_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
			] {
				assert_eq!(
					super::cdn_url(&format!("application-icon-7-{hash}")),
					Some(format!(
						"https://cdn.discordapp.com/app-icons/7/{hash}.png?size=128"
					))
				);
			}
			assert_eq!(
				super::cdn_url("group-icon-7-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").as_deref(),
				Some(
					"https://cdn.discordapp.com/channel-icons/7/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png?size=128"
				)
			);
			for key in [
				"application-icon-0-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
				"application-icon-7-../private",
				"application-icon-7-a.png?token=secret",
				"application-icon-7-https://example.com",
				"application-icon-7-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
				"group-icon-0-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
				"group-icon-7-../private",
				"group-icon-7-a.png?token=secret",
				"group-icon-7-https://example.com",
				"group-icon-7-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
			] {
				assert!(super::cdn_url(key).is_none());
			}
		}

		{
			assert_eq!(
				super::cdn_url("activity-7-8").as_deref(),
				Some("https://cdn.discordapp.com/app-assets/7/8.png?size=128")
			);
			assert_eq!(
				super::cdn_url("app-icon-7").as_deref(),
				Some("https://discord.com/api/v9/applications/7/rpc")
			);
			for key in [
				"activity-0-8",
				"activity-7-0",
				"activity-7-../8",
				"activity-7-8?size=8192",
				"activity-7-https://example.com",
				"app-icon-0",
				"app-icon-7/rpc",
				"app-icon-7?token=secret",
			] {
				assert!(super::cdn_url(key).is_none());
			}
			assert_eq!(
				super::application_icon_url(
					"app-icon-7",
					br#"{"id":"7","icon":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","name":"Ignored"}"#
				)
				.as_deref(),
				Some(
					"https://cdn.discordapp.com/app-icons/7/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png?size=128"
				)
			);
			for bytes in [
				br#"{"id":"8","icon":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#.as_slice(),
				br#"{"id":"7","icon":null}"#,
				br#"{"id":"7"}"#,
				br#"{"id":"7","icon":"../../private"}"#,
				br#"{"id":"7","icon":"https://example.com/icon.png"}"#,
				br#"{"id":"7","icon":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/"}"#,
			] {
				assert!(super::application_icon_url("app-icon-7", bytes).is_none());
			}
			assert!(
				super::application_icon_url(
					"app-icon-7",
					&vec![b' '; super::MAX_APPLICATION_METADATA + 1]
				)
				.is_none()
			);
		}

		{
			assert_eq!(
				super::cdn_url("emoji-9001").as_deref(),
				Some("https://cdn.discordapp.com/emojis/9001.png?size=64")
			);
			for key in [
				"emoji-0",
				"emoji-../9001",
				"emoji-9001?size=8192",
				"emoji-https://example.com",
				"emoji-9001/foo",
			] {
				assert!(super::cdn_url(key).is_none());
			}
			assert_eq!(
				super::cdn_url("anim:emoji-9001").as_deref(),
				Some("https://cdn.discordapp.com/emojis/9001.gif?size=64")
			);
			assert!(super::is_animated_key("anim:emoji-9001"));
			assert_eq!(super::decode_edge("anim:emoji-9001"), 128);
			assert!(super::budget("anim:emoji-9001").frames.is_some());
			for key in [
				"anim:emoji-0",
				"anim:emoji-../9001",
				"anim:emoji-9001?size=8192",
				"anim:emoji-https://example.com/x.gif",
			] {
				assert!(super::cdn_url(key).is_none(), "{key}");
			}
		}

		{
			let source = "https://cdn.discordapp.com/streams/guild:1:2:3/0123456789abcdef.png";
			assert!(embed_url(source, 512).is_some());
			let key = format!("media:is:e512:{source}");
			assert_eq!(job_urls(&key).unwrap().primary, source);
			assert!(disk_key(&key).is_none());
			assert!(
				embed_url(
					"https://cdn.discordapp.com/streams/guild:1:2:3/../token.png",
					512,
				)
				.is_none()
			);
		}
	}

	#[test]
	fn gif_animation_decodes_full_size_and_partial_frames() {
		let mut bytes = Vec::new();
		{
			let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
			for (width, color) in [(2048, [255, 0, 0, 255]), (2047, [0, 255, 0, 255])] {
				encoder
					.encode_frame(image::Frame::from_parts(
						image::RgbaImage::from_pixel(width, 2048, image::Rgba(color)),
						0,
						0,
						image::Delay::from_numer_denom_ms(100, 1),
					))
					.unwrap();
			}
		}
		let frames = super::decode_animation(&bytes, &FrameBudget::legacy(128), |_| {}).unwrap();
		assert_eq!(frames.len(), 2);
		assert!(frames.iter().all(|(delay, image)| {
			*delay == Duration::from_millis(100) && image.resolution() == [128, 128]
		}));
		assert_ne!(frames[0].1.pixels()[0], frames[1].1.pixels()[0]);
	}

	#[test]
	fn gif_animation_preserves_long_loop_with_bounded_frames() {
		let mut bytes = Vec::new();
		{
			let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
			for index in 0..100 {
				encoder
					.encode_frame(image::Frame::from_parts(
						// Exercise temporal compaction without spending the decode deadline resizing 100 frames.
						image::RgbaImage::from_pixel(16, 16, image::Rgba([index, 0, 255, 255])),
						0,
						0,
						image::Delay::from_numer_denom_ms(100, 1),
					))
					.unwrap();
			}
		}
		let frames = super::decode_animation(&bytes, &FrameBudget::legacy(160), |_| {}).unwrap();
		assert!(frames.len() > 1 && frames.len() <= 80);
		assert_eq!(
			frames
				.iter()
				.map(|(delay, _)| *delay)
				.sum::<std::time::Duration>(),
			std::time::Duration::from_secs(10)
		);
		assert!(
			frames
				.iter()
				.map(|(_, image)| image.pixels().len() * 4)
				.sum::<usize>()
				<= 8 * 1024 * 1024
		);
		assert!(super::cdn_url("anim:https://media.tenor.com/x/tenor.gif").is_some());
		assert!(super::cdn_url("anim:https://static.klipy.com/x.gif").is_some());
		assert!(super::cdn_url("anim:https://evil.example/x.gif").is_none());
	}

	#[test]
	fn gif_frames_decode_with_timing_and_reject_invalid_data() {
		let mut bytes = Vec::new();
		{
			let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
			for color in [[255, 0, 0, 255], [0, 255, 0, 255]] {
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
		let frames = super::decode_animation(&bytes, &FrameBudget::legacy(160), |_| {}).unwrap();
		assert_eq!(frames.len(), 2);
		assert_eq!(frames[0].0, std::time::Duration::from_millis(100));
		assert_eq!(frames[0].1.resolution(), [160, 80]);
		assert_ne!(frames[0].1.pixels()[0], frames[1].1.pixels()[0]);
		assert!(super::decode_animation(b"not a GIF", &FrameBudget::legacy(160), |_| {}).is_none());
		assert!(
			super::decode_animation(
				&vec![0; super::MAX_ENCODED + 1],
				&FrameBudget::legacy(160),
				|_| {}
			)
			.is_none()
		);
	}

	#[test]
	fn shared_artwork_has_its_own_budget_and_is_adopted_once() {
		use model::CachePartition::{Artwork, Media};
		for key in [
			"emoji-41771983423143937",
			"badge-0123456789abcdef0123456789abcdef",
			"clan-7-0123456789abcdef0123456789abcdef",
			"role-icon-7-0123456789abcdef0123456789abcdef",
			"guild-7-0123456789abcdef0123456789abcdef",
			"default-3",
			"decoration-a_fed43ab12698df65902ba06727e20c0e",
			"nameplate-nameplates/x/",
		] {
			assert_eq!(partition(key), Artwork, "{key}");
		}
		for key in [
			"7-0123456789abcdef0123456789abcdef",
			"banner-7-0123456789abcdef0123456789abcdef",
			"nameplate-anim-12",
			"emoji-unicode-0-64",
			"frame-30-31",
			"anim:https://media.discordapp.net/x.gif",
		] {
			assert_eq!(partition(key), Media, "{key}");
		}
		let root = std::env::temp_dir().join(format!(
			"serein-artwork-test-{}-{}",
			std::process::id(),
			SystemTime::now()
				.duration_since(SystemTime::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		fs::create_dir_all(&root).unwrap();
		for name in ["emoji-5.png", "default-1.png", "7-0123.png", "embed-ab.png"] {
			fs::write(root.join(name), [1, 2, 3]).unwrap();
		}
		adopt_artwork(&root).unwrap();
		let artwork = root.join(ARTWORK_DIR);
		assert!(artwork.join("emoji-5.png").exists() && artwork.join("default-1.png").exists());
		assert!(root.join("7-0123.png").exists() && root.join("embed-ab.png").exists());
		// Later starts leave files in place, even ones that would classify as artwork.
		fs::write(root.join("emoji-6.png"), [1]).unwrap();
		adopt_artwork(&root).unwrap();
		assert!(root.join("emoji-6.png").exists());
		fs::remove_file(root.join("emoji-6.png")).unwrap();
		let limits = model::CachePreferences::default();
		let [Some(mut media), Some(mut shared)] = open_disks(Some(&root), limits) else {
			panic!("both partitions open");
		};
		// The media partition counts only its own files, not the nested artwork directory.
		assert_eq!(media.usage().files, 2);
		assert_eq!(shared.usage().files, 2);
		// A smaller budget evicts at once; clearing one partition keeps the other.
		media
			.set_limits(model::DiskLimit { bytes: 3, files: 1 }, limits.retention())
			.unwrap();
		assert_eq!(media.usage().files, 1);
		media.clear().unwrap();
		assert_eq!(media.usage(), model::CacheUsage::default());
		assert!(artwork.join("emoji-5.png").exists());
		shared.clear().unwrap();
		assert_eq!(fs::read_dir(&artwork).unwrap().count(), 0);
		// Shorter retention removes images that were not shown within it.
		fs::write(root.join("7-0123.png"), [1]).unwrap();
		OpenOptions::new()
			.write(true)
			.open(root.join("7-0123.png"))
			.unwrap()
			.set_modified(SystemTime::now() - Duration::from_secs(8 * 86_400))
			.unwrap();
		media
			.set_limits(limits.media_limit(), Duration::from_secs(7 * 86_400))
			.unwrap();
		assert_eq!(media.usage().files, 0);
		clear_directory(Some(&root)).unwrap();
	}

	#[test]
	fn cosmetic_urls_budgets_and_cache_names_are_confined() {
		let hash = "149abd61a0e8a52895ef4e06e05dcba352a11fb76089554b3d726cec8bc1c981";
		for (key, url) in [
			(
				"decoration-a_fed43ab12698df65902ba06727e20c0e".to_owned(),
				"https://cdn.discordapp.com/avatar-decoration-presets/a_fed43ab12698df65902ba06727e20c0e.png?size=240&passthrough=true".to_owned(),
			),
			(
				"decoration-fed43ab12698df65902ba06727e20c0e".to_owned(),
				"https://cdn.discordapp.com/avatar-decoration-presets/fed43ab12698df65902ba06727e20c0e.png?size=240&passthrough=false".to_owned(),
			),
			(
				"nameplate-nameplates/buffering.../1541529803809755246/".to_owned(),
				"https://cdn.discordapp.com/assets/collectibles/nameplates/buffering.../1541529803809755246/static.png".to_owned(),
			),
			(
				"nameplate-nameplates/it’s & fine/".to_owned(),
				"https://cdn.discordapp.com/assets/collectibles/nameplates/it%E2%80%99s%20&%20fine/static.png".to_owned(),
			),
			(
				"nameplate-anim-12".to_owned(),
				"https://cdn.discordapp.com/media/v1/collectibles-shop/12/animated".to_owned(),
			),
			(
				format!("effect-c-{hash}"),
				format!("https://cdn.discordapp.com/assets/content/{hash}"),
			),
			(
				format!("effect-still-s-{hash}"),
				format!("https://cdn.discordapp.com/media/v1/collectibles-shop/{hash}"),
			),
			(
				"frame-30-31".to_owned(),
				"https://cdn.discordapp.com/media/v1/collectibles-shop/30/31/static".to_owned(),
			),
		] {
			assert_eq!(cdn_url(&key).as_deref(), Some(url.as_str()), "{key}");
		}
		for bad in [
			"decoration-../x",
			"nameplate-nameplates/../avatars/",
			"nameplate-anim-0",
			"effect-x-aaaa",
			"effect-c-../../x",
			"frame-0-1",
			"frame-1-../2",
		] {
			assert!(cdn_url(bad).is_none(), "{bad}");
		}
		assert!(is_animated_key(
			"decoration-a_fed43ab12698df65902ba06727e20c0e"
		));
		assert!(!is_animated_key(
			"decoration-fed43ab12698df65902ba06727e20c0e"
		));
		assert!(is_animated_key(&format!("effect-c-{hash}")));
		assert!(!is_animated_key(&format!("effect-still-c-{hash}")));
		assert!(!is_animated_key("frame-30-31"));
		assert!(budget(&format!("effect-c-{hash}")).frames.is_some());
		assert_eq!(budget(&format!("effect-c-{hash}")).fit, ui::EFFECT_EDGE);
		assert_eq!(
			budget(&format!("effect-still-c-{hash}")).fit,
			ui::EFFECT_EDGE
		);
		// Large catalog PNGs are decoded and scaled, not rejected by the icon canvas.
		let art = budget("badge-art:https://cdn.discordapp.com/assets/content/a.png");
		assert!(art.canvas >= 2048 && art.fit == 256 && art.frames.is_none());
		// They use the media partition and lane, not the small-artwork budget.
		assert_eq!(
			partition("badge-art:https://cdn.discordapp.com/assets/content/a.png"),
			model::CachePartition::Media
		);
		assert_eq!(budget("frame-30-31").fit, ui::FRAME_EDGE);
		// Folder names are hashed before they reach the disk cache.
		assert!(
			disk_key("nameplate-nameplates/x/")
				.unwrap()
				.starts_with("embed-")
		);
		assert_eq!(disk_key("frame-30-31").as_deref(), Some("frame-30-31"));
	}

	use super::*;
	use tokio::io::{AsyncReadExt, AsyncWriteExt};

	fn png(width: u32, height: u32) -> Vec<u8> {
		let image = image::RgbaImage::from_pixel(width, height, image::Rgba([70, 150, 120, 255]));
		let mut encoded = Cursor::new(Vec::new());
		image
			.write_to(&mut encoded, image::ImageFormat::Png)
			.unwrap();
		encoded.into_inner()
	}

	#[test]
	fn external_proxy_urls_accept_encoded_source_queries() {
		assert!(embed_url(
			"https://images-ext-1.discordapp.net/external/abcdefghijklmnopqrstuvwxyzABCDEFG/%3Fv%3D4/https/avatars.githubusercontent.com/u/67194087",
			32,
		)
		.is_some());

		// The gateway projection must preserve the same opaque source encodings the loader
		// already accepts for message embeds, for both the cover and the corner badge.
		let paths = [
			"external/abcdefghijklmnopqrstuvwxyzABCDEFG/https/example.com/cover%2Epng",
			"external/abcdefghijklmnopqrstuvwxyzABCDEFG/%3Fsource%3Dalbum%2Fcover/https/example.com/art.png",
			"external/abcdefghijklmnopqrstuvwxyzABCDEFG/https/example.com/covers%2Ftrack.png",
		];
		for path in paths {
			let wire = serde_json::json!({
				"user_id":"2", "status":"online", "activities":[{
					"type":2, "name":"Synthetic music", "application_id":"10",
					"assets":{"large_image":format!("mp:{path}"),"small_image":"mp:external/abcdefghijklmnopqrstuvwxyzABCDEFG/https/example.com/badge%2Epng"}
				}]
			});
			let presence =
				discord_protocol::presence::decode(&serde_json::to_vec(&wire).unwrap()).unwrap();
			let model::Patch::Value(activities) = presence.activities else {
				panic!("activity projection")
			};
			let image = activities[0].image.as_ref().unwrap();
			assert_eq!(image, &model::ActivityImage::Proxy(path.into()));
			let url = url::Url::parse(&cdn_url(&image.key()).expect("proxy artwork is loadable"))
				.unwrap();
			assert_eq!(url.host_str(), Some("media.discordapp.net"));
			assert_eq!(url.path(), format!("/{path}"));
			assert_eq!(
				activities[0].small_image,
				Some(model::ActivityImage::Proxy(
					"external/abcdefghijklmnopqrstuvwxyzABCDEFG/https/example.com/badge%2Epng"
						.into()
				))
			);
		}
	}

	#[test]
	fn bounded_images_cache_reopen_eviction_and_cancelled_cleanup() {
		assert!(cdn_url("../token").is_none());
		assert_eq!(
			cdn_url("banner-1-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap(),
			"https://cdn.discordapp.com/banners/1/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png?size=512"
		);
		assert_eq!(
			cdn_url("member-banner-2-1-a_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap(),
			"https://cdn.discordapp.com/guilds/2/users/1/banners/a_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.gif?size=512"
		);
		assert_eq!(
			cdn_url("member-avatar-2-1-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap(),
			"https://cdn.discordapp.com/guilds/2/users/1/avatars/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png?size=128"
		);
		assert!(cdn_url("member-banner-2-0-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").is_none());
		assert_eq!(
			cdn_url("sharp-avatar-256-1-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap(),
			"https://cdn.discordapp.com/avatars/1/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png?size=256"
		);
		assert_eq!(
			cdn_url("sharp-avatar-512-member-avatar-2-1-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap(),
			"https://cdn.discordapp.com/guilds/2/users/1/avatars/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png?size=512"
		);
		let hash = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
		for bad in [
			format!("sharp-avatar-200-1-{hash}"),
			format!("sharp-avatar-1024-1-{hash}"),
			format!("sharp-avatar-8-1-{hash}"),
			format!("sharp-avatar-+256-1-{hash}"),
			format!("sharp-avatar-0256-1-{hash}"),
			format!("sharp-avatar-256-1-{hash}/"),
			format!("sharp-avatar-256-1-a_{hash}"),
			format!("sharp-avatar-256-member-avatar-2-1-a_{hash}"),
			format!("sharp-avatar-256-banner-1-{hash}"),
			"sharp-avatar-256-default-1".to_owned(),
			format!("sharp-avatar-256-sharp-avatar-256-1-{hash}"),
		] {
			assert!(cdn_url(&bad).is_none(), "{bad}");
		}
		assert_eq!(
			cdn_url("badge-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap(),
			"https://cdn.discordapp.com/badge-icons/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png?size=64"
		);
		assert_eq!(
			cdn_url("clan-7-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap(),
			"https://cdn.discordapp.com/clan-badges/7/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png?size=64"
		);
		assert!(cdn_url("badge-../evil").is_none());
		assert!(cdn_url("clan-0-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").is_none());
		assert!(cdn_url("banner-1-../../invalid").is_none());
		assert!(cdn_url("default-6").is_none());
		assert!(cdn_url("0-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").is_none());
		assert!(cdn_url("1-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/").is_none());
		assert_eq!(
			cdn_url("1-a_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap(),
			"https://cdn.discordapp.com/avatars/1/a_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.gif?size=128"
		);
		assert_eq!(
			cdn_url("1-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap(),
			"https://cdn.discordapp.com/avatars/1/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png?size=128"
		);
		assert_eq!(
			cdn_url("guild-1-a_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").unwrap(),
			"https://cdn.discordapp.com/icons/1/a_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png?size=128"
		);
		for source in [
			"http://media.discordapp.net/attachments/1/2/image.png",
			"https://media.discordapp.net.evil.test/attachments/1/2/image.png",
			"https://user@media.discordapp.net/attachments/1/2/image.png",
			"https://media.discordapp.net:444/attachments/1/2/image.png",
			"https://127.0.0.1/attachments/1/2/image.png",
			"https://media.discordapp.net/attachments/1/2/image.png#fragment",
			"https://cdn.discordapp.com/api/v10/users/@me",
			"https://media.discordapp.net/attachments/../api",
			"https://images-ext-1.discordapp.net/external/short/https/example.com/a.png",
		] {
			assert!(
				embed_url(source, ui::EMBED_EDGE).is_none(),
				"Unsafe or unsupported test URL was accepted"
			);
		}
		// Embed videos stream only through Discord's proxy, never from the linked origin.
		assert!(embed_video_url(
			"https://images-ext-1.discordapp.net/external/abcdefghijklmnopqrstuvwxyz/%3Fm%3DDASHPlaylist.mpd%26v%3D1/https/packaged-media.example/abc/pb/m2-res_1080p.mp4",
		)
		.is_some());
		for source in [
			"https://packaged-media.example/abc/pb/m2-res_1080p.mp4?m=DASHPlaylist.mpd",
			"https://cdn.discordapp.com/avatars/1/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png",
			"https://images-ext-1.discordapp.net.evil.test/external/abcdefghijklmnop/https/a/b.mp4",
		] {
			assert!(embed_video_url(source).is_none(), "{source}");
		}
		// Audio links stream only through Discord's proxy, never from the linked origin.
		assert!(embed_audio_url(
			"https://media.discordapp.net/external/abcdefghijklmnopqrstuvwxyz/https/cdn.example.com/a/mix.mp3",
		)
		.is_some());
		for source in [
			"https://cdn.example.com/a/mix.mp3",
			"https://cdn.discordapp.com/avatars/1/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png",
			"https://media.discordapp.net.evil.test/external/abcdefghijklmnop/https/a/b.mp3",
		] {
			assert!(embed_audio_url(source).is_none(), "{source}");
		}
		assert!(embed_url(
			"https://cdn.discordapp.com/guilds/1/users/2/avatars/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png?size=2048",
			2048,
		).is_some());
		assert!(
			embed_url(
				"https://cdn.discordapp.com/guilds/1/users/2/avatars/invalid.png",
				2048,
			)
			.is_none()
		);
		let embed_key = "embed:https://cdn.discordapp.com/attachments/1/2/image.png?ex=abc&is=def&hm=synthetic&format=webp&width=4096&height=1024&fit=cover";
		let transformed = cdn_url(embed_key).unwrap();
		assert!(transformed.starts_with("https://media.discordapp.net/attachments/1/2/image.png?"));
		assert!(transformed.ends_with("format=png&width=512&height=128"));
		assert!(transformed.contains("hm=synthetic"));
		assert!(!transformed.contains("4096"));
		assert!(!transformed.contains("fit=cover"));
		assert_ne!(
			disk_key(embed_key).unwrap(),
			format!("embed-{:x}", Sha256::digest(embed_key.as_bytes()))
		);
		assert_eq!(disk_key(embed_key).unwrap().len(), 70);
		assert!(
			disk_key(embed_key)
				.unwrap()
				.bytes()
				.all(|b| b.is_ascii_hexdigit() || matches!(b, b'm' | b'-'))
		);
		assert!(
			embed_url(
				"https://images-ext-1.discordapp.net/external/abcdefghijklmnop/https/example.com/image.jpg",
				ui::EMBED_EDGE,
			)
			.is_some()
		);
		let media_key = "media:vs:2048x512:https://cdn.discordapp.com/attachments/1/2/image.png?ex=abc&is=def&hm=synthetic";
		let urls = media_urls(&Rendition::parse(media_key).unwrap()).unwrap();
		// Windows viewers prefer the original so system codecs can decode HEIC.
		let transformed = if cfg!(windows) {
			assert!(
				urls.primary
					.starts_with("https://cdn.discordapp.com/attachments/1/2/image.png?")
			);
			urls.fallback.unwrap()
		} else {
			assert_eq!(cdn_url(media_key).as_deref(), Some(urls.primary.as_str()));
			urls.primary
		};
		assert!(transformed.starts_with("https://media.discordapp.net/attachments/1/2/image.png?"));
		assert!(transformed.ends_with("format=webp&quality=lossless&width=2048&height=512"));
		assert_ne!(disk_key(media_key).unwrap(), disk_key(embed_key).unwrap());
		let legacy = Budget::legacy;
		assert!(decode(&png(1025, 1), &legacy(512)).is_none());
		assert_eq!(
			decode(&png(1024, 512), &legacy(512)).unwrap().resolution(),
			[512, 256]
		);
		let media = budget("media:vs:2048x1024:https://cdn.discordapp.com/attachments/1/2/a.png");
		assert_eq!(
			decode(&png(1024, 512), &media).unwrap().resolution(),
			[1024, 512]
		);
		assert!(decode(&png(8193, 1), &media).is_none());
		assert!(decode(&vec![0; MAX_ENCODED + 1], &legacy(128)).is_none());
		assert!(decode(b"not an image", &legacy(128)).is_none());
		assert!(decode(&png(257, 1), &legacy(128)).is_none());
		// A sharper avatar decodes at the edge it asked for, which the 128 px budget would refuse.
		for edge in [256, 512] {
			let key = format!("sharp-avatar-{edge}-1-{hash}");
			assert_eq!(decode_edge(&key), edge);
			assert_eq!(
				decode(&png(edge, edge), &budget(&key))
					.unwrap()
					.resolution(),
				[edge as usize; 2]
			);
		}
		let bytes = png(256, 256);
		assert_eq!(
			decode(&bytes, &legacy(128)).unwrap().resolution(),
			[128, 128]
		);
		let root = std::env::temp_dir().join(format!(
			"serein-avatar-test-{}-{}",
			std::process::id(),
			SystemTime::now()
				.duration_since(SystemTime::UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		let account_a = root.join("1");
		let account_b = root.join("2");
		let mut disk = Disk::open(account_a.clone()).unwrap();
		disk.write("default-0", &bytes).unwrap();
		disk.write(embed_key, &bytes).unwrap();
		disk.write("embed:sticker-7-3", &bytes).unwrap();
		disk.write("app-icon-7", &bytes).unwrap();
		assert!(fs::read_dir(&account_a).unwrap().all(|entry| {
			!entry
				.unwrap()
				.file_name()
				.to_string_lossy()
				.contains("synthetic")
		}));
		drop(disk);
		let mut disk = Disk::open(account_a.clone()).unwrap();
		assert_eq!(disk.reader().read("default-0").unwrap().unwrap(), bytes);
		assert_eq!(disk.reader().read(embed_key).unwrap().unwrap(), bytes);
		assert_eq!(
			disk.reader().read("embed:sticker-7-3").unwrap().unwrap(),
			bytes
		);
		assert_eq!(disk.reader().read("app-icon-7").unwrap().unwrap(), bytes);
		assert!(
			Disk::open(account_b.clone())
				.unwrap()
				.reader()
				.read("default-0")
				.unwrap()
				.is_none()
		);
		let sparse = OpenOptions::new()
			.write(true)
			.create_new(true)
			.open(account_b.join("oversized.png"))
			.unwrap();
		sparse.set_len(MAX_DISK + 1).unwrap();
		drop(sparse);
		assert_eq!(Disk::open(account_b.clone()).unwrap().bytes, 0);
		let old = account_a.join("default-0.png");
		OpenOptions::new()
			.write(true)
			.open(old)
			.unwrap()
			.set_modified(SystemTime::now() - RETENTION - Duration::from_secs(1))
			.unwrap();
		disk.prune(0, 0).unwrap();
		assert!(disk.reader().read("default-0").unwrap().is_none());
		fs::remove_file(account_a.join(format!("{}.png", disk_key(embed_key).unwrap()))).unwrap();
		fs::remove_file(account_a.join(format!("{}.png", disk_key("embed:sticker-7-3").unwrap())))
			.unwrap();
		fs::remove_file(account_a.join("app-icon-7.png")).unwrap();
		drop(disk);
		// Eviction and full directory deletion are disk workloads, not a worker-cancellation
		// deadline: deleting 4096 files can exceed five seconds on a Windows CI filesystem.
		let eviction = root.join("eviction");
		let mut disk = Disk::open(eviction.clone()).unwrap();
		for index in 0..MAX_FILES + 1 {
			fs::write(eviction.join(format!("synthetic-{index}.png")), []).unwrap();
		}
		disk.prune(0, 0).unwrap();
		assert_eq!(disk.files, MAX_FILES);
		disk.write("default-0", &bytes).unwrap();
		assert_eq!(disk.files, MAX_FILES);
		drop(disk);
		clear_directory(Some(&eviction)).unwrap();
		assert!(!eviction.exists());
		// A valid cached image keeps the shutdown fixture entirely offline and tiny.
		let mut disk = Disk::open(account_a.clone()).unwrap();
		disk.write("default-0", &bytes).unwrap();
		assert_eq!(disk.files, 1);
		drop(disk);
		let runtime = tokio::runtime::Runtime::new().unwrap();
		let mut worker =
			AvatarWorker::start_at(&runtime, Some(account_a.clone()), egui::Context::default())
				.unwrap();
		assert!(worker.request("default-0".into()));
		let result = runtime.block_on(async {
			tokio::time::timeout(Duration::from_secs(5), worker.results.recv())
				.await
				.unwrap()
				.unwrap()
		});
		assert_eq!(result.image.unwrap().resolution(), [128, 128]);
		assert!(result.error.is_none());
		// Fill the result channel, then cancel: shutdown must not wait on the renderer.
		for _ in 0..32 {
			assert!(worker.request("default-0".into()));
		}
		runtime.block_on(async {
			tokio::time::timeout(Duration::from_secs(5), async {
				while worker.results.len() < 2 {
					tokio::time::sleep(Duration::from_millis(1)).await;
				}
			})
			.await
			.unwrap();
		});
		worker
			.shutdown_and_clear()
			.recv_timeout(Duration::from_secs(5))
			.unwrap()
			.unwrap();
		assert!(!account_a.exists());
		assert!(account_b.exists());
		fs::remove_dir_all(root).unwrap();
	}

	#[tokio::test]
	async fn synthetic_download_limits_redirects_and_retry_delay() {
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let address = listener.local_addr().unwrap();
		let bytes = png(2, 2);
		let expected = bytes.clone();
		let server = tokio::spawn(async move {
			for response in [
                [format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", bytes.len()).into_bytes(), bytes].concat(),
                format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", MAX_ENCODED + 1).into_bytes(),
                [b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec(), format!("{:x}\r\n", MAX_ENCODED + 1).into_bytes(), vec![0; MAX_ENCODED + 1], b"\r\n0\r\n\r\n".to_vec()].concat(),
                b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/private\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
                {
                    let metadata = br#"{"id":"7","icon":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#;
                    [format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", metadata.len()).into_bytes(), metadata.to_vec()].concat()
                },
                format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", MAX_APPLICATION_METADATA + 1).into_bytes(),
                [b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec(), format!("{:x}\r\n", MAX_APPLICATION_METADATA + 1).into_bytes(), vec![0; MAX_APPLICATION_METADATA + 1], b"\r\n0\r\n\r\n".to_vec()].concat(),
                b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 123.5\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = vec![0; 4096];
                let length = stream.read(&mut request).await.unwrap();
                let request = String::from_utf8_lossy(&request[..length]).to_ascii_lowercase();
                assert!(!request.contains("authorization:"));
                assert!(!request.contains("cookie:"));
                let _ = stream.write_all(&response).await;
            }
		});
		// Only this private test seam accepts HTTP; production constructs fixed HTTPS CDN URLs.
		let client = wreq::Client::builder()
			.no_proxy()
			.redirect(wreq::redirect::Policy::none())
			.timeout(Duration::from_secs(2))
			.build()
			.unwrap();
		let mut cooldown = Instant::now();
		let url = format!("http://{address}/synthetic.png");
		assert_eq!(
			download(&client, &url, &mut cooldown, MAX_ENCODED)
				.await
				.unwrap(),
			expected
		);
		assert!(
			download(&client, &url, &mut cooldown, MAX_ENCODED)
				.await
				.is_none()
		);
		assert!(
			download(&client, &url, &mut cooldown, MAX_ENCODED)
				.await
				.is_none()
		);
		let metadata_url = format!("http://{address}/applications/7/rpc");
		let limit = MAX_APPLICATION_METADATA;
		// The metadata path also refuses redirects.
		assert!(
			download(&client, &metadata_url, &mut cooldown, limit)
				.await
				.is_none()
		);
		let metadata = download(&client, &metadata_url, &mut cooldown, limit)
			.await
			.unwrap();
		assert_eq!(
			application_icon_url("app-icon-7", &metadata).as_deref(),
			Some(
				"https://cdn.discordapp.com/app-icons/7/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png?size=128"
			)
		);
		// Oversized declared length, oversized streamed body, then a rate limit.
		for _ in 0..3 {
			assert!(
				download(&client, &metadata_url, &mut cooldown, limit)
					.await
					.is_none()
			);
		}
		assert!(cooldown.duration_since(Instant::now()) > Duration::from_secs(120));
		server.await.unwrap();
		let retry_at = cooldown;
		assert!(
			download(&client, &metadata_url, &mut cooldown, limit)
				.await
				.is_none()
		);
		assert_eq!(cooldown, retry_at);
	}
}

#[cfg(all(debug_assertions, feature = "demo"))]
pub(crate) fn debug_heic_check() {
	ui::debug_heic_layout_check();
	let suffixless = Rendition::parse(
		"media:is:e512:https://media.discordapp.net/attachments/1/2/Attachment?ex=abc&hm=def",
	)
	.unwrap();
	assert_eq!(
		media_urls(&suffixless).unwrap().fallback.as_deref(),
		Some("https://cdn.discordapp.com/attachments/1/2/Attachment?ex=abc&hm=def")
	);
	let external = Rendition::parse(
		"media:is:e512:https://images-ext-1.discordapp.net/external/abcdefghijklmnop/https/example.com/photo.png",
	)
	.unwrap();
	assert!(media_urls(&external).unwrap().fallback.is_none());

	for (filename, content_type, image) in [
		("shelf-christmas-decoration.heic", None, true),
		("photo.HEIC", Some("application/octet-stream"), true),
		("photo.heif", Some("image/heif"), true),
		("Attachment", Some("image/heic"), true),
		("photo.heic.exe", Some("application/octet-stream"), false),
		("photo.heic", Some("audio/wav"), false),
		("photo.heic", Some("video/mp4"), false),
	] {
		let message = serde_json::json!({
			"id": "1", "channel_id": "2", "author": {"id": "3", "username": "Synthetic"},
			"attachments": [{"id": "4", "filename": filename, "content_type": content_type,
				"size": 1380000, "url": "https://cdn.discordapp.com/attachments/2/4/photo.heic"}]
		});
		let message = discord_protocol::decode::<discord_protocol::MessageDto>(
			message.to_string().as_bytes(),
		)
		.unwrap()
		.into_model();
		assert_eq!(
			message.attachments[0].is_image(),
			image,
			"{filename} / {content_type:?}"
		);
		assert_eq!(message.attachments[0].media.width, 0);
		assert_eq!(message.attachments[0].media.height, 0);
	}
	let heic = b"\x00\x00\x00\x18ftypmif1\x00\x00\x00\x00heicmif1";
	assert!(platform::heic::is_heic(heic));
	for len in 0..heic.len() {
		assert!(!platform::heic::is_heic(&heic[..len]));
	}
	assert!(!platform::heic::is_heic(
		b"\x00\x00\x00\x10ftypavif\x00\x00\x00\x00"
	));
	assert!(decode(heic, &Budget::legacy(256)).is_none());
	let rendition = Rendition::parse(
		"media:is:e512:https://cdn.discordapp.com/attachments/1/2/photo.HEIC?ex=abc&hm=def",
	)
	.unwrap();
	let urls = media_urls(&rendition).unwrap();
	assert_eq!(budget(&rendition.key()).canvas, 8192);
	#[cfg(target_os = "windows")]
	{
		let viewer = Rendition {
			lane: Lane::Viewer,
			..rendition.clone()
		};
		let urls = media_urls(&viewer).unwrap();
		assert!(urls.primary.contains("cdn.discordapp.com") && !urls.primary.contains("format="));
		assert!(urls.fallback.unwrap().contains("format=webp"));
	}

	assert!(urls.primary.contains("format=webp"));
	assert_eq!(
		urls.fallback.as_deref(),
		Some("https://cdn.discordapp.com/attachments/1/2/photo.HEIC?ex=abc&hm=def")
	);
}

#[cfg(all(debug_assertions, feature = "demo"))]
pub(crate) fn debug_profile_resolution_check() {
	let cover = cdn_url(
		"game:https://images-ext-1.discordapp.net/external/aaaaaaaaaaaaaaaa/https/example.com/cover.jpg",
	)
	.unwrap();
	assert!(cover.starts_with("https://images-ext-1.discordapp.net/external/"));
	assert!(cover.contains("width=256"));
	assert!(
		disk_key(
			"game:https://images-ext-1.discordapp.net/external/aaaaaaaaaaaaaaaa/https/example.com/cover.jpg"
		)
		.unwrap()
		.starts_with("embed-")
	);
	for key in [
		"game:http://127.0.0.1/cover.jpg",
		"game:https://images-ext-1.discordapp.net.evil.test/external/a/https/b/c",
	] {
		assert!(cdn_url(key).is_none());
	}
	println!("Profile game artwork uses the bounded credential-free media worker.");
	for path in [
		"avatars/1/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png",
		"banners/1/a_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.gif",
		"guilds/2/users/1/avatars/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png",
		"guilds/2/users/1/banners/a_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.gif",
	] {
		for motion in ['s', 'a'] {
			let key = format!("media:v{motion}:1440x720:https://cdn.discordapp.com/{path}");
			let rendition = Rendition::parse(&key).unwrap();
			let url = media_urls(&rendition).unwrap().primary;
			let url = url::Url::parse(&url).unwrap();
			assert_eq!(
				url.query_pairs().find(|(key, _)| key == "size").unwrap().1,
				"2048"
			);
			assert!(disk_key(&key).is_some());
		}
	}
	let attachment = Rendition::parse(
		"media:vs:1024x512:https://cdn.discordapp.com/attachments/1/2/image.png?ex=abc&hm=def",
	)
	.unwrap();
	let url = media_urls(&attachment).unwrap().primary;
	assert!(!url.contains("size="));
	assert!(url.contains("ex=abc&hm=def"));
	println!(
		"Profile avatar/banner renditions request source resolution; attachment signatures preserved."
	);
}

#[test]
fn provider_clip_stills_fetch_the_clip_and_unknown_hosts_stay_unfetched() {
	let still = |source: &str| {
		media_urls(&Rendition::parse(&format!("media:is:320x240:{source}")).unwrap())
			.map(|urls| (urls.primary, urls.fallback))
	};
	for source in [
		"https://static.klipy.com/ii/synthetic/a1.mp4",
		"https://media.tenor.com/synthetic/clip.mp4",
		"https://static.klipy.com/ii/synthetic/a1.webp",
	] {
		assert_eq!(still(source), Some((source.to_owned(), None)));
	}
	assert!(still("https://example.com/clip.mp4").is_none());
	// Discord's proxy serves the clip itself; a webp of it is not a picture the decoder reads.
	let proxied =
		"https://images-ext-1.discordapp.net/external/synthetic/https/example.org/clip.mp4";
	assert_eq!(still(proxied), Some((proxied.to_owned(), None)));
	assert!(is_isobmff(b"\0\0\0\x18ftypmp42"));
	assert!(decode(b"\0\0\0\x18ftypmp42 not a clip", &budget("gif:x")).is_none());
}

#[test]
fn an_animated_avif_goes_through_the_proxy_as_animated_webp_without_a_gif_fallback() {
	let source = "https://cdn.discordapp.com/attachments/1/2/synthetic.avif?ex=abc&is=def&hm=ghi";
	let animated =
		media_urls(&Rendition::parse(&format!("media:ia:320x240:{source}")).unwrap()).unwrap();
	assert!(
		animated
			.primary
			.starts_with("https://media.discordapp.net/attachments/1/2/synthetic.avif?")
	);
	assert!(
		animated
			.primary
			.ends_with("format=webp&animated=true&width=320&height=240")
	);
	assert!(animated.fallback.is_none());
}

#[test]
fn still_only_request_skips_animation_frames_and_cancel_aborts_pending_work() {
	let dir = tempfile_dir("still_and_cancel");
	let key = "decoration-a_0123456789abcdef0123456789abcdef";
	// Synthetic 2-frame 1x1 APNG.
	let apng = [
		137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6,
		0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 8, 97, 99, 84, 76, 0, 0, 0, 2, 0, 0, 0, 0, 243, 141,
		147, 112, 0, 0, 0, 26, 102, 99, 84, 76, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0,
		0, 0, 0, 0, 1, 0, 10, 0, 0, 90, 127, 48, 208, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99,
		248, 207, 192, 240, 31, 0, 5, 0, 1, 255, 137, 153, 61, 29, 0, 0, 0, 26, 102, 99, 84, 76, 0,
		0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 5, 0, 0, 202, 80, 157,
		57, 0, 0, 0, 17, 102, 100, 65, 84, 0, 0, 0, 2, 120, 156, 99, 96, 248, 207, 240, 31, 0, 4,
		1, 1, 255, 98, 231, 233, 156, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
	];
	let mut artwork = Disk::open(partition_root(&dir, partition(key))).unwrap();
	artwork.write(key, &apng).unwrap();
	drop(artwork);
	let runtime = tokio::runtime::Runtime::new().unwrap();
	let mut worker =
		AvatarWorker::start_at(&runtime, Some(dir.clone()), egui::Context::default()).unwrap();
	assert!(worker.request_with_animation(key.into(), false));
	let deadline = Instant::now() + Duration::from_secs(5);
	let result = loop {
		if let Some(result) = worker.poll() {
			break result;
		}
		assert!(Instant::now() < deadline);
		std::thread::sleep(Duration::from_millis(5));
	};
	assert_eq!(result.stage, DecodeStage::Settled);
	assert!(!result.animated);
	assert!(result.image.is_some());
	assert!(result.frames.is_empty());

	assert!(worker.request_with_animation(key.into(), true));
	worker.cancel(key);
	let deadline = Instant::now() + Duration::from_secs(5);
	let cancelled = loop {
		if let Some(result) = worker.poll()
			&& result.stage != DecodeStage::Preview
		{
			break result;
		}
		assert!(Instant::now() < deadline);
		std::thread::sleep(Duration::from_millis(5));
	};
	assert!(matches!(
		cancelled.stage,
		DecodeStage::Cancelled | DecodeStage::Settled
	));
	worker
		.shutdown()
		.recv_timeout(Duration::from_secs(5))
		.unwrap()
		.unwrap();
	let _ = fs::remove_dir_all(dir);
}

#[cfg(test)]
fn tempfile_dir(label: &str) -> PathBuf {
	let dir = std::env::temp_dir().join(format!("serein-{label}-{}", std::process::id()));
	let _ = fs::remove_dir_all(&dir);
	fs::create_dir_all(&dir).unwrap();
	dir
}

#[tokio::test]
async fn overlapping_requests_preserve_per_job_cancellation_across_poll() {
	let ctx = egui::Context::default();
	let (sender, results) = result_channel(ctx.clone());
	let (requests, mut receive) = async_mpsc::channel(4);
	let (cancel, _) = watch::channel(false);
	let mut worker = AvatarWorker {
		requests,
		results,
		next_id: AtomicU64::new(0),
		inflight: Mutex::new(HashMap::new()),
		wake: ctx,
		cancel,
		clear: Arc::new(AtomicBool::new(false)),
		cleanup: None,
		bundled_only: false,
		limits: watch::channel(Default::default()).0,
		clear_partition: async_mpsc::channel(1).0,
		usage: watch::channel(None).1,
	};
	let key = "123-a_0123456789abcdef0123456789abcdef";
	assert!(worker.request_with_animation(key.into(), false));
	assert!(worker.request_with_animation(key.into(), true));
	let first = receive.try_recv().unwrap();
	let second = receive.try_recv().unwrap();
	assert_ne!(first.id, second.id);
	// Settling the first load removes only its registration; the second stays cancellable.
	assert!(
		sender
			.send(AvatarResult {
				id: first.id,
				key: key.into(),
				image: None,
				frames: Vec::new(),
				error: None,
				stage: DecodeStage::Settled,
				animated: false,
				_reservation: None,
			})
			.await
	);
	let polled = worker.poll().unwrap();
	assert_eq!(polled.id, first.id);
	assert!(!second.cancel.load(Ordering::Acquire));
	worker.cancel(key);
	assert!(second.cancel.load(Ordering::Acquire));
	assert!(
		sender
			.send(AvatarResult {
				id: second.id,
				key: key.into(),
				image: None,
				frames: Vec::new(),
				error: None,
				stage: DecodeStage::Cancelled,
				animated: false,
				_reservation: None,
			})
			.await
	);
	assert_eq!(worker.poll().unwrap().id, second.id);
	assert!(worker.inflight.lock().unwrap().is_empty());
}

#[tokio::test]
async fn load_returns_cancelled_when_flagged_without_fetch() {
	let (early, _) = result_channel(egui::Context::default());
	let cancel = Arc::new(AtomicBool::new(false));
	// Populate a single-frame cached image so `stale` is non-None and cooldown skips network.
	let dir = tempfile_dir("post_fetch_cancel");
	let key = "decoration-a_0123456789abcdef0123456789abcdef";
	let mut disk = Disk::open(partition_root(&dir, partition(key))).unwrap();
	let mut png_bytes = Cursor::new(Vec::new());
	image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
		2,
		2,
		image::Rgba([1, 2, 3, 255]),
	))
	.write_to(&mut png_bytes, image::ImageFormat::Png)
	.unwrap();
	disk.write(key, png_bytes.get_ref()).unwrap();
	let cache = Some(disk.reader());
	let cancel_for_preview = cancel.clone();
	// Trigger cancellation when the single-frame cache decode is skipped due to cooldown.
	let loaded = load(Job {
		id: 7,
		key: key.into(),
		url: cdn_url(key).unwrap(),
		fallback: None,
		budget: budget(key),
		cache,
		error: None,
		client: None,
		cooldown: Instant::now() + Duration::from_secs(60),
		early,
		cancel: cancel_for_preview,
	})
	.await;
	// Without cancellation, the cached still falls through as `stale`.
	assert!(!loaded.cancelled);
	assert!(loaded.image.is_some());

	// Now cancel after cache decode completes by flagging before returning terminal result:
	// with `client: None` and `cancel` already flipped while waiting, `load` returns cancelled.
	cancel.store(true, Ordering::Release);
	let (early2, _) = result_channel(egui::Context::default());
	let cancelled = load(Job {
		id: 8,
		key: key.into(),
		url: cdn_url(key).unwrap(),
		fallback: None,
		budget: budget(key),
		cache: Some(disk.reader()),
		error: None,
		client: None,
		cooldown: Instant::now() + Duration::from_secs(60),
		early: early2,
		cancel,
	})
	.await;
	assert!(cancelled.cancelled);
	assert!(cancelled.fetched.is_none());
	assert!(cancelled.image.is_none());
	assert!(cancelled.frames.is_empty());
	drop(disk);
	let _ = fs::remove_dir_all(dir);
}

#[test]
fn queues_keep_still_capacity_when_animation_admission_is_full() {
	let mut queues = Queues::default();
	let make = |id, key: &str, animate| WorkRequest {
		id,
		key: key.into(),
		animate,
		cancel: Arc::new(AtomicBool::new(false)),
	};
	let anim_key = "anim:emoji-42";
	let still_key = "emoji-42";
	let viewer_still = "media:vs:64x64:https://cdn.discordapp.com/attachments/1/2/a.png";
	let viewer_anim = "media:va:64x64:https://cdn.discordapp.com/attachments/1/2/a.gif";
	let cancelled_anim = make(1, anim_key, true);
	cancelled_anim.cancel.store(true, Ordering::Release);
	queues.push(cancelled_anim);
	queues.push(make(2, viewer_anim, true));
	queues.push(make(3, still_key, false));
	queues.push(make(4, viewer_still, false));

	// Cancelled animations drain immediately even when animation slots are full.
	assert_eq!(queues.pop_cancelled().unwrap().id, 1);
	// When animation admission is full (`allow_animation = false`), still jobs proceed.
	assert_eq!(queues.pop_next(false).unwrap().id, 4);
	assert_eq!(queues.pop_next(false).unwrap().id, 3);
	assert!(queues.pop_next(false).is_none());
	// Once an animation slot opens (`allow_animation = true`), queued animations run.
	assert_eq!(queues.pop_next(true).unwrap().id, 2);
}

#[test]
fn resize_to_premultiplies_straight_alpha_and_handles_zero_alpha() {
	// Left column opaque red, right column transparent green (non-zero RGB with alpha 0).
	let mut src = image::RgbaImage::new(2, 2);
	src.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
	src.put_pixel(0, 1, image::Rgba([255, 0, 0, 255]));
	src.put_pixel(1, 0, image::Rgba([0, 255, 0, 0]));
	src.put_pixel(1, 1, image::Rgba([0, 255, 0, 0]));
	let out = resize_to(src, 1);
	assert_eq!(out.dimensions(), (1, 1));
	// Premultiplied downscale prevents transparent green from bleeding into opaque red.
	assert_eq!(out.get_pixel(0, 0).0, [255, 0, 0, 128]);

	// Fully transparent pixels with non-zero RGB normalize to [0, 0, 0, 0].
	let zero = image::RgbaImage::from_pixel(2, 2, image::Rgba([120, 200, 40, 0]));
	let out_zero = resize_to(zero, 1);
	assert_eq!(out_zero.get_pixel(0, 0).0, [0, 0, 0, 0]);
}
