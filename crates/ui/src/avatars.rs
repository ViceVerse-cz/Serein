//! Visible-avatar requests and a small texture working set. Disk/network work lives outside egui.
mod cosmetics;
pub(crate) mod media;

use egui::emath::GuiRounding;
use egui::{ColorImage, TextureHandle};
use model::User;
use std::{
	collections::{HashMap, HashSet},
	sync::Arc,
	time::{Duration, Instant},
};

pub(crate) use media::{Quality, Surface, blur_for_spoiler};

pub type GifFrames = Vec<(Duration, std::sync::Arc<ColorImage>)>;
const ANIMATIONS: usize = 128;
const ANIMATION_BYTES: usize = 128 * 1024 * 1024;
const ANIMATION_INTERVAL: Duration = Duration::from_millis(16);
/// Decoded frames unplayed for this long are released; the still stays, and the frames are decoded
/// again from the disk cache once the artwork would play. Off-screen GIFs and hover-only avatars
/// otherwise held their full RGBA frame sets until a whole pool filled.
pub(crate) const IDLE_FRAMES: Duration = Duration::from_secs(5);
const RELEASED: usize = 2048;
struct Animation {
	frames: GifFrames,
	texture: Option<TextureHandle>,
	total: Duration,
	started: Instant,
	played: Instant,
	next_upload: Instant,
	/// Pass on which `texture` was first created; later same-size frames update in place.
	created_pass: u64,
	/// Most recent UI pass on which `advance` painted this animation.
	painted_pass: u64,
	frame: usize,
	bytes: usize,
}

// Emoji artwork has its own working set so media cannot evict it.
const EMOJI_TEXTURES: usize = 1024;
const EMOJI_TEXTURE_BYTES: usize = 16 * 1024 * 1024;
const TEXTURES: usize = 512;
const TEXTURE_BYTES: usize = 64 * 1024 * 1024;
const IDLE_TEXTURES: Duration = Duration::from_secs(60);
const SOURCE_EDGE: usize = 128;
const SOURCE_BYTES: usize = 48 * 1024 * 1024;
const FIT_BYTES: usize = 16 * 1024 * 1024;
const FITS_PER_IMAGE: usize = 4;
/// Longest edge for string-keyed artwork: stickers, picker previews, banners and activity art.
pub const EMBED_EDGE: u32 = 512;
/// Longest edge for profile frame layers, which span a whole card.
pub const FRAME_EDGE: u32 = 1024;
/// Longest edge for profile effect layers (Discord canvas is 450 x 880).
pub const EFFECT_EDGE: u32 = 1024;
const REQUESTS: usize = 128;
const RETRY: Duration = Duration::from_secs(5);
/// A load unanswered for this long (beyond the 15 s HTTP timeout plus 5 s connect) is treated as
/// failed for painting, so a stranded request shows fallback art rather than loading forever.
const STALLED: Duration = Duration::from_secs(30);
/// Most image loads tracked at once; [`Avatars::request`] refuses new keys beyond it.
const ATTEMPTS: usize = 2048;

struct Fit {
	edge: u32,
	frame: Option<usize>,
	created_pass: u64,
	painted_pass: u64,
	texture: TextureHandle,
}

struct AvatarKey {
	avatar: Option<String>,
	discriminator: u16,
	demo: bool,
	key: std::sync::Arc<str>,
	used: u64,
}

#[derive(Default)]
pub(crate) struct Avatars {
	pub animate_gifs: bool,
	/// Hidden cosmetics are neither painted nor requested.
	pub cosmetics: model::CosmeticPreferences,
	avatar_animation: bool,
	/// `--demo-loading`: synthetic artwork is withheld, so demo images stay in their loading state.
	#[cfg(any(test, feature = "demo"))]
	pub hold_demo_images: bool,
	animations: HashMap<String, Animation>,
	no_animations: HashSet<String>,
	/// Animated keys whose frames were released or declined; they reload only when they would play.
	released: HashSet<String>,
	/// Hover-only artwork that wanted to play while its frames were missing.
	wanted: HashSet<String>,
	/// Profile effect layers with a decode in flight, so readiness neither repeats the request
	/// nor waits on frames that were discarded without one.
	effect_decoding: HashSet<String>,
	/// Effect layers already decoded again once; losing their frames again (an effect larger
	/// than the animation pool) shows them as stills instead of decoding in a loop.
	effect_reloaded: HashSet<String>,
	textures: HashMap<String, (Instant, TextureHandle)>,
	emoji_textures: HashMap<String, (Instant, TextureHandle)>,
	sources: HashMap<String, Arc<ColorImage>>,
	source_bytes: usize,
	fits: HashMap<String, Vec<Fit>>,
	fit_bytes: usize,
	emoji_bytes: usize,
	avatar_keys: HashMap<model::Id, AvatarKey>,
	clock: u64,
	bytes: usize,
	pub revision: u64,
	attempts: HashMap<String, (Instant, bool)>,
	/// Keys whose last load failed. Their fallback art stays up through retries instead of
	/// flickering back to the loading placeholder; a successful load clears the mark.
	failed: HashSet<String>,
	/// Sharper avatars whose load failed while on screen, with the frame they were last painted.
	/// They keep the usual picture until they leave the screen, then may be asked for again.
	sharp_held: HashMap<String, u64>,
	requests: Vec<String>,
	paint_only: bool,
	last_pass: Option<u64>,
	next_paint_only: Option<Duration>,
	active_animations: Vec<String>,
	freed_bytes: usize,
	frame_id: u64,
	viewport_pending: HashMap<String, u64>,
	cancelled_requests: Vec<String>,
	media: media::MediaLibrary,
}

impl Animation {
	fn elapsed_at(&self, now: Instant) -> Option<Duration> {
		let total_nanos = self.total.as_nanos();
		(total_nanos > 0).then(|| {
			let elapsed =
				(now.saturating_duration_since(self.started).as_nanos() % total_nanos) as u64;
			Duration::from_nanos(elapsed)
		})
	}
	fn frame_at(&self, mut elapsed: Duration) -> (usize, Duration) {
		let mut target_index = self.frames.len().saturating_sub(1);
		let mut frame_remaining = Duration::ZERO;
		for (index, (delay, _)) in self.frames.iter().enumerate() {
			if elapsed < *delay {
				target_index = index;
				frame_remaining = *delay - elapsed;
				break;
			}
			elapsed -= *delay;
		}
		(target_index, frame_remaining.max(Duration::from_millis(1)))
	}
	/// Advances during a normal UI pass. When `paint_only` is enabled and the GPU texture
	/// already exists from an earlier pass, returns the next frame delay instead of requesting
	/// a full UI repaint.
	fn advance(
		&mut self,
		ctx: &egui::Context,
		paint_only: bool,
	) -> (Option<TextureHandle>, Option<Duration>) {
		let now = Instant::now();
		let Some(elapsed) = self.elapsed_at(now) else {
			return (None, None);
		};
		self.painted_pass = ctx.cumulative_pass_nr();
		self.seek_at(ctx, now, elapsed, paint_only)
	}
	/// Shows the frame at `elapsed` into the clip, which must be shorter than `total`.
	fn seek(&mut self, ctx: &egui::Context, elapsed: Duration) -> Option<TextureHandle> {
		self.seek_at(ctx, Instant::now(), elapsed, false).0
	}
	fn seek_at(
		&mut self,
		ctx: &egui::Context,
		now: Instant,
		elapsed: Duration,
		paint_only: bool,
	) -> (Option<TextureHandle>, Option<Duration>) {
		let pass = ctx.cumulative_pass_nr();
		self.played = now;
		let (target_index, mut next_delay) = self.frame_at(elapsed);
		if self.frame != target_index {
			if now < self.next_upload {
				next_delay = (self.next_upload - now).max(Duration::from_millis(1));
			} else {
				let image = &self.frames[target_index].1;
				if let Some(texture) = &mut self.texture {
					// Reuse the allocated GPU texture and bind group when dimensions match.
					if texture.resolution() == image.resolution() && pass > self.created_pass {
						texture.set_partial([0, 0], image.clone(), egui::TextureOptions::LINEAR);
					} else {
						texture.set(image.clone(), egui::TextureOptions::LINEAR);
						self.created_pass = pass;
					}
				} else {
					self.texture = Some(ctx.load_texture(
						"service-animation",
						image.clone(),
						egui::TextureOptions::LINEAR,
					));
					self.created_pass = pass;
				}
				self.frame = target_index;
				self.next_upload = now + ANIMATION_INTERVAL;
			}
		}

		if paint_only && self.texture.is_some() && pass > self.created_pass {
			(self.texture.clone(), Some(next_delay))
		} else {
			ctx.request_repaint_after(next_delay);
			(self.texture.clone(), None)
		}
	}
	/// Updates the existing GPU texture in place without running a UI pass.
	/// Returns `None` if a full pass is required (e.g. texture not yet created or size changed).
	fn paint_only(
		&mut self,
		now: Instant,
		update: &mut impl FnMut(egui::TextureId, &ColorImage) -> bool,
	) -> Option<Duration> {
		let elapsed = self.elapsed_at(now)?;
		self.played = now;
		let (target_index, next_delay) = self.frame_at(elapsed);
		if self.frame != target_index {
			if now < self.next_upload {
				return Some((self.next_upload - now).max(Duration::from_millis(1)));
			}
			let texture = self.texture.as_ref()?;
			let image = &self.frames[target_index].1;
			if texture.resolution() != image.resolution() || !update(texture.id(), image) {
				return None;
			}
			self.frame = target_index;
			self.next_upload = now + ANIMATION_INTERVAL;
		}
		Some(next_delay)
	}
}

fn paint_texture(
	ui: &egui::Ui,
	texture: &TextureHandle,
	rect: egui::Rect,
	radius: u8,
	cover: bool,
	tint: egui::Color32,
) -> egui::Rect {
	let rect = rect.round_to_pixels(ui.pixels_per_point());
	let source = texture.resolution_vec2();
	let image = egui::Image::new(texture).tint(tint);
	if cover {
		let scale = (rect.width() / source.x).max(rect.height() / source.y);
		let uv_size = rect.size() / (source * scale);
		image
			.uv(egui::Rect::from_center_size(egui::pos2(0.5, 0.5), uv_size))
			.corner_radius(egui::CornerRadius {
				nw: radius,
				ne: radius,
				sw: 0,
				se: 0,
			})
			.paint_at(ui, rect);
		rect
	} else {
		let scale = (rect.width() / source.x).min(rect.height() / source.y);
		let fitted = egui::Rect::from_center_size(rect.center(), source * scale);
		image.corner_radius(radius).paint_at(ui, fitted);
		fitted
	}
}

/// The centred part of a `source`-sized image that covers `size` without distortion.
pub(crate) fn cover_uv(source: egui::Vec2, size: egui::Vec2) -> egui::Rect {
	let scale = (size.x / source.x).max(size.y / source.y);
	egui::Rect::from_center_size(egui::pos2(0.5, 0.5), size / (source * scale))
}

/// Playback key for an animated custom emoji, or `None` when it should show its still.
fn animated_emoji_key(id: model::Id, play: bool) -> Option<String> {
	(play && id.0 != 0).then(|| format!("anim:emoji-{id}"))
}

/// Playback key for a provider preview that can animate.
fn animated_preview_key(preview: &str) -> Option<String> {
	(preview.ends_with(".gif") || preview.ends_with(".webp")).then(|| format!("anim:{preview}"))
}

/// Full-width server artwork: the Server Guide header and the discovery splash.
pub fn is_wide_art_key(key: &str) -> bool {
	key.starts_with("home-header-") || key.starts_with("discovery-splash-")
}

/// Whether `key` names hover-gated animated profile or avatar artwork.
pub fn is_hover_animated_key(key: &str) -> bool {
	// Decorations and nameplates animate while hovered, like the avatar beside them.
	if let Some(asset) = key.strip_prefix("decoration-") {
		return asset.starts_with("a_");
	}
	if key.starts_with("nameplate-anim-") {
		return true;
	}
	if let Some(value) = key.strip_prefix("banner-") {
		return value
			.split_once('-')
			.is_some_and(|(_, hash)| hash.starts_with("a_"));
	}
	if let Some(value) = key.strip_prefix("member-banner-") {
		let mut parts = value.split('-');
		return parts.nth(2).is_some_and(|hash| hash.starts_with("a_"));
	}
	if let Some(value) = key.strip_prefix("member-avatar-") {
		let mut parts = value.split('-');
		return parts.nth(2).is_some_and(|hash| hash.starts_with("a_"));
	}
	if let Some((id, hash)) = key.split_once('-')
		&& id.parse::<model::Id>().is_ok()
	{
		return hash.starts_with("a_");
	}
	false
}

/// Whether `key` names a user or server avatar picture that does not move.
fn is_still_avatar_key(key: &str) -> bool {
	let avatar = key.starts_with("member-avatar-")
		|| key
			.split_once('-')
			.is_some_and(|(id, _)| id.parse::<model::Id>().is_ok());
	avatar
		&& key
			.rsplit_once('-')
			.is_some_and(|(_, hash)| !hash.starts_with("a_"))
}

/// Edge of the sharper avatar picture worth loading for `physical` drawn pixels, in the power of
/// two sizes Discord serves. `None` while the usual 128 px picture already covers them.
fn sharp_edge(physical: f32) -> Option<u32> {
	let edge = (physical.ceil() as u32)
		.min(EMBED_EDGE)
		.next_power_of_two()
		.clamp(16, EMBED_EDGE);
	(edge as usize > SOURCE_EDGE).then_some(edge)
}

fn sharp_key(key: &str, edge: u32) -> String {
	format!("sharp-avatar-{edge}-{key}")
}

/// The edge and plain avatar key inside the key of a sharper avatar picture.
pub fn sharp_avatar_parts(key: &str) -> Option<(u32, &str)> {
	let (edge, avatar) = key.strip_prefix("sharp-avatar-")?.split_once('-')?;
	let size: u32 = edge.parse().ok()?;
	(size.to_string() == edge
		&& size.is_power_of_two()
		&& (16..=EMBED_EDGE).contains(&size)
		&& is_still_avatar_key(avatar))
	.then_some((size, avatar))
}

impl Avatars {
	/// Expand playback to a hovered row or an open profile, still gated by settings and focus.
	pub fn with_avatar_animation<R>(
		&mut self,
		active: bool,
		draw: impl FnOnce(&mut Self) -> R,
	) -> R {
		let previous = std::mem::replace(&mut self.avatar_animation, active);
		let result = draw(self);
		self.avatar_animation = previous;
		result
	}
	#[cfg(test)]
	pub(crate) fn texture_id(&self, key: &str) -> Option<egui::TextureId> {
		self.textures
			.get(key)
			.or_else(|| self.emoji_textures.get(key))
			.map(|(_, texture)| texture.id())
			.or_else(|| self.media.texture_id(&media::Rendition::parse(key)?))
	}
	pub fn set_animation(&mut self, enabled: bool) {
		if self.animate_gifs == enabled {
			return;
		}
		self.animate_gifs = enabled;
		self.no_animations.clear();
		self.released.clear();
		self.wanted.clear();
		self.effect_decoding.clear();
		self.effect_reloaded.clear();
		let mut freed = self.media.set_animation(enabled);
		// Turning the setting on drops what hovering loaded too, so every preview starts over.
		self.active_animations.clear();
		self.next_paint_only = None;
		for animation in self.animations.values() {
			freed = freed.saturating_add(animation.bytes);
		}
		self.animations.clear();
		self.textures.retain(|key, (_, texture)| {
			if key.starts_with("anim:") {
				let tex_bytes = texture.byte_size();
				self.bytes -= tex_bytes;
				freed = freed.saturating_add(tex_bytes);
				false
			} else {
				true
			}
		});
		self.attempts.retain(|key, _| !key.starts_with("anim:"));
		self.requests.retain(|key| !key.starts_with("anim:"));
		self.freed_bytes = self.freed_bytes.saturating_add(freed);
	}
	pub fn accept_animation(&mut self, key: String, frames: GifFrames) {
		self.effect_decoding.remove(&key);
		self.viewport_pending.remove(&key);
		if key.starts_with("media:") {
			// Only a rendition still pending as animated takes frames, which with Animate GIFs
			// off means one a hover or the viewer asked for.
			if let Some(rendition) = media::Rendition::parse(&key) {
				self.media.accept_frames(rendition, frames);
			}
			return;
		}
		if !(self.animate_gifs || key.starts_with("anim:"))
			|| !self.textures.contains_key(&key)
			|| frames.len() < 2
			|| frames.len() > 200
		{
			if frames.len() < 2 {
				self.released.remove(&key);
				if self.no_animations.len() >= 2048 {
					self.no_animations.clear();
				}
				self.no_animations.insert(key);
			}
			return;
		}
		self.no_animations.remove(&key);
		// The worker decodes an animated avatar's frames with its still. Hover-only artwork keeps
		// them only when it is about to play; otherwise they would sit unused in the pool.
		if is_hover_animated_key(&key) && !self.wanted.remove(&key) {
			self.release(key);
			return;
		}
		self.released.remove(&key);
		let total: Duration = frames.iter().map(|(delay, _)| *delay).sum();
		if total.is_zero() {
			return;
		}
		// Reserve the playback texture too; the shared still stays unchanged for other widgets.
		let frame_bytes = || frames.iter().map(|(_, image)| image.pixels().len() * 4);
		let bytes = frame_bytes().sum::<usize>() + frame_bytes().max().unwrap_or(0);
		let edge = if key.starts_with("effect-") {
			EFFECT_EDGE as usize
		} else {
			EMBED_EDGE as usize
		};
		if bytes > ANIMATION_BYTES
			|| frames.iter().any(|(delay, image)| {
				*delay < Duration::from_millis(20)
					|| image.resolution()[0] > edge
					|| image.resolution()[1] > edge
			}) {
			return;
		}
		while self.animations.len() >= ANIMATIONS
			|| self.animations.values().map(|a| a.bytes).sum::<usize>() + bytes > ANIMATION_BYTES
		{
			let Some(oldest) = self
				.animations
				.keys()
				.min_by_key(|key| self.textures.get(*key).map(|v| v.0))
				.cloned()
			else {
				break;
			};
			self.animations.remove(&oldest);
		}
		self.animations.insert(
			key,
			Animation {
				frames,
				texture: None,
				total,
				started: Instant::now(),
				played: Instant::now(),
				next_upload: Instant::now(),
				created_pass: u64::MAX,
				painted_pass: u64::MAX,
				frame: usize::MAX,
				bytes,
			},
		);
	}
	fn release(&mut self, key: String) {
		if self.released.len() >= RELEASED {
			self.released.clear();
		}
		self.released.insert(key);
	}
	/// Whether the worker should decode animation frames for `key` on this request. Chat media
	/// and picker previews ask for an animated rendition only when they mean to play it,
	/// including on hover with Animate GIFs off.
	pub fn wants_animation(&self, key: &str) -> bool {
		if key.starts_with("media:")
			&& let Some(rendition) = media::Rendition::parse(key)
		{
			return self.animate_gifs || rendition.motion == media::Motion::Animated;
		}
		key.starts_with("anim:")
			|| self.animate_gifs && (!is_hover_animated_key(key) || self.wanted.contains(key))
	}
	/// Marks a hover-only animated key as deferred (still-only) without marking it non-animated.
	pub fn defer_animation(&mut self, key: String) {
		self.viewport_pending.remove(&key);
		if is_hover_animated_key(&key) && self.textures.contains_key(&key) {
			self.release(key);
		}
	}
	pub fn take_cancelled_requests(&mut self) -> Vec<String> {
		std::mem::take(&mut self.cancelled_requests)
	}
	pub fn cancel_pending(&mut self, key: &str) {
		self.viewport_pending.remove(key);
		self.wanted.remove(key);
		self.effect_decoding.remove(key);
		if key.starts_with("media:") {
			if let Some(rendition) = media::Rendition::parse(key) {
				self.media.cancel_pending(rendition);
			}
			return;
		}
		if self.attempts.get(key).is_some_and(|(_, failed)| !*failed) {
			self.attempts.remove(key);
		}
		if self.textures.contains_key(key)
			&& !self.animations.contains_key(key)
			&& !self.no_animations.contains(key)
		{
			self.release(key.to_owned());
		}
	}
	fn want_animation(&mut self, key: &str) {
		if self.wanted.len() >= REQUESTS {
			self.wanted.clear();
		}
		self.wanted.insert(key.to_owned());
	}
	fn touch_viewport_pending(&mut self, key: &str) {
		if let Some(last_seen) = self.viewport_pending.get_mut(key) {
			*last_seen = self.frame_id;
		}
	}
	fn track_viewport_pending(&mut self, key: String) {
		if self.viewport_pending.len() >= ATTEMPTS {
			self.viewport_pending.clear();
		}
		self.viewport_pending.insert(key, self.frame_id);
	}
	fn request_viewport_key(&mut self, key: String) {
		self.track_viewport_pending(key.clone());
		self.requests.push(key);
	}
	fn request_viewport(&mut self, key: String) {
		let had = self.requests.len();
		self.request(key.clone());
		if self.requests.len() > had {
			self.track_viewport_pending(key);
		} else {
			self.touch_viewport_pending(&key);
		}
	}
	/// Drained once per frame after the UI pass.
	pub fn take_requests(&mut self) -> Vec<String> {
		let viewer_freed = self.media.end_frame();
		self.freed_bytes = self.freed_bytes.saturating_add(viewer_freed);
		self.release_idle(Instant::now());
		let current = self.frame_id;
		let mut stale = Vec::new();
		self.viewport_pending.retain(|key, last_seen| {
			if current.saturating_sub(*last_seen) >= 3 {
				stale.push(key.clone());
				false
			} else {
				true
			}
		});
		self.sharp_held
			.retain(|_, last_seen| current.saturating_sub(*last_seen) < 3);
		self.frame_id = self.frame_id.saturating_add(1);
		if self.cancelled_requests.len() + stale.len() > ATTEMPTS {
			self.cancelled_requests.clear();
		}
		self.cancelled_requests.extend(stale);
		std::mem::take(&mut self.requests)
	}
	/// Entries and bytes each working set charges against its own budget.
	pub(crate) fn usage(&self) -> [(&'static str, usize, usize); 8] {
		let [stills, animations, viewer] = self.media.usage();
		[
			("artwork textures", self.textures.len(), self.bytes),
			(
				"emoji textures",
				self.emoji_textures.len(),
				self.emoji_bytes,
			),
			(
				"fitted textures",
				self.fits.values().map(Vec::len).sum(),
				self.fit_bytes,
			),
			("decoded sources", self.sources.len(), self.source_bytes),
			(
				"artwork animations",
				self.animations.len(),
				self.animations.values().map(|a| a.bytes).sum(),
			),
			stills,
			animations,
			viewer,
		]
	}
	/// Releases idle decoded frames and artwork textures; visible artwork refreshes its deadline.
	pub(super) fn release_idle(&mut self, now: Instant) {
		let mut freed = 0usize;
		let idle: Vec<String> = self
			.animations
			.iter()
			.filter(|(_, animation)| now.saturating_duration_since(animation.played) >= IDLE_FRAMES)
			.map(|(key, _)| key.clone())
			.collect();
		for key in idle {
			if let Some(animation) = self.animations.remove(&key) {
				freed = freed.saturating_add(animation.bytes);
			}
			self.release(key);
		}
		if self.wanted.len() > REQUESTS {
			self.wanted.clear();
		}
		for (textures, bytes) in [
			(&mut self.textures, &mut self.bytes),
			(&mut self.emoji_textures, &mut self.emoji_bytes),
		] {
			textures.retain(|key, (used, texture)| {
				if now.saturating_duration_since(*used) < IDLE_TEXTURES {
					return true;
				}
				let tex_bytes = texture.byte_size();
				*bytes -= tex_bytes;
				freed = freed.saturating_add(tex_bytes);
				self.revision += 1;
				if let Some(animation) = self.animations.remove(key) {
					freed = freed.saturating_add(animation.bytes);
				}
				self.released.remove(key);
				self.wanted.remove(key);
				if let Some(image) = self.sources.remove(key) {
					let src_bytes = image.pixels().len() * 4;
					self.source_bytes = self.source_bytes.saturating_sub(src_bytes);
					freed = freed.saturating_add(src_bytes);
				}
				if let Some(fits) = self.fits.remove(key) {
					for fit in fits {
						let fit_bytes = fit.texture.byte_size();
						self.fit_bytes = self.fit_bytes.saturating_sub(fit_bytes);
						freed = freed.saturating_add(fit_bytes);
					}
				}
				false
			});
		}
		freed = freed.saturating_add(self.media.release_idle(now));
		self.freed_bytes = self.freed_bytes.saturating_add(freed);
	}
	pub(crate) fn sync_pass(&mut self, pass: u64) {
		if self.last_pass != Some(pass) {
			self.last_pass = Some(pass);
			self.next_paint_only = None;
			self.active_animations.clear();
			self.media.clear_active();
		}
	}
	pub(crate) fn begin_pass(&mut self, pass: u64, paint_only: bool) {
		self.paint_only = paint_only;
		self.sync_pass(pass);
	}
	pub(crate) fn record_paint_only_delay(&mut self, delay: Option<Duration>) {
		if let Some(delay) = delay {
			self.next_paint_only = Some(self.next_paint_only.map_or(delay, |cur| cur.min(delay)));
		}
	}
	pub(crate) fn take_paint_only_delay(&mut self) -> Option<Duration> {
		self.next_paint_only.take()
	}
	pub(crate) fn take_freed_bytes(&mut self) -> usize {
		std::mem::take(&mut self.freed_bytes)
	}
	/// Both lists fill only from actual playback, which includes a hovered GIF while
	/// Animate GIFs is off.
	pub(crate) fn has_active_animations(&self) -> bool {
		self.paint_only
			&& (!self.active_animations.is_empty() || self.media.has_active_animations())
	}
	pub(crate) fn paint_only_animations(
		&mut self,
		ctx: &egui::Context,
		mut update: impl FnMut(egui::TextureId, &ColorImage) -> bool,
	) -> (bool, Option<Duration>) {
		let Some(completed_pass) = ctx.cumulative_pass_nr().checked_sub(1) else {
			return (true, None);
		};
		if self.last_pass != Some(completed_pass) {
			self.sync_pass(completed_pass);
			return (true, None);
		}
		if !self.has_active_animations() {
			return (true, None);
		}
		if !ctx.input(|input| input.focused) {
			return (false, None);
		}
		let now = Instant::now();
		let mut next: Option<Duration> = None;
		for key in &self.active_animations {
			let Some(animation) = self.animations.get_mut(key) else {
				continue;
			};
			if animation.painted_pass != completed_pass {
				continue;
			}
			let prev_frame = animation.frame;
			let Some(delay) = animation.paint_only(now, &mut update) else {
				return (false, None);
			};
			if let Some((used, _)) = self.textures.get_mut(key) {
				*used = now;
			}
			if animation.frame != prev_frame
				&& let Some(fits) = self.fits.get_mut(key)
			{
				let image = &animation.frames[animation.frame].1;
				for fit in fits {
					if fit.frame.is_some() && fit.painted_pass == completed_pass {
						let scaled = crate::resample::downscale(image, fit.edge);
						if fit.texture.resolution() != scaled.resolution()
							|| !update(fit.texture.id(), &scaled)
						{
							return (false, None);
						}
						fit.frame = Some(animation.frame);
					}
				}
			}
			next = Some(next.map_or(delay, |cur| cur.min(delay)));
		}
		let (media_ok, media_next) =
			self.media
				.paint_only_animations(completed_pass, now, &mut update);
		if !media_ok {
			return (false, None);
		}
		if let Some(delay) = media_next {
			next = Some(next.map_or(delay, |cur| cur.min(delay)));
		}
		(true, next)
	}
	pub(super) fn next_idle_release(&self) -> Option<Instant> {
		self.animations
			.values()
			.map(|animation| animation.played + IDLE_FRAMES)
			.chain(self.media.next_release())
			.chain(
				self.textures
					.values()
					.chain(self.emoji_textures.values())
					.map(|(used, _)| *used + IDLE_TEXTURES),
			)
			.min()
	}
	/// Next idle frame/artwork release or request stall; the host wakes then to trim an idle
	/// window, or to swap a stalled image's loading placeholder for its fallback art.
	pub fn next_release(&self) -> Option<Instant> {
		let now = Instant::now();
		self.next_idle_release()
			.into_iter()
			.chain(
				self.attempts
					.values()
					.filter(|(_, failed)| !failed)
					.map(|(at, _)| *at + STALLED)
					.filter(|stall| *stall > now),
			)
			.min()
	}
	fn request(&mut self, key: String) {
		let now = Instant::now();
		self.attempts
			.retain(|_, (at, failed)| !*failed || now.duration_since(*at) < RETRY);
		if key.len() <= 2054
			&& self.attempts.len() < ATTEMPTS
			&& self.requests.len() < REQUESTS
			&& self
				.attempts
				.get(&key)
				.is_none_or(|(at, failed)| *failed && now.duration_since(*at) >= RETRY)
		{
			self.attempts.insert(key.clone(), (now, false));
			self.requests.push(key);
		}
	}
	/// Whether `key`'s image is still on its way: not loaded (in `textures`; emoji textures are not
	/// consulted), not failed, and either requested within [`STALLED`] or about to be requested.
	/// Image paths paint a neutral placeholder meanwhile, since fallback art would claim there is
	/// no image. [`Self::next_release`] wakes the host when a request stalls, as nothing else may
	/// repaint by then.
	fn awaiting_image(&self, key: &str) -> bool {
		if self.textures.contains_key(key) || self.failed.contains(key) {
			return false;
		}
		match self.attempts.get(key) {
			Some((at, false)) => at.elapsed() < STALLED,
			Some((_, true)) => false,
			// `request` refuses new keys while every slot is taken, so this one would never load.
			None => self.attempts.len() < ATTEMPTS,
		}
	}
	/// Whether demo artwork is withheld, so `demo` images show their loading state too.
	fn holding_demo_images(&self) -> bool {
		#[cfg(any(test, feature = "demo"))]
		return self.hold_demo_images;
		#[cfg(not(any(test, feature = "demo")))]
		false
	}
	/// Paints the loading shape while `key`'s image is on its way; false when fallback art should
	/// paint instead.
	fn paint_loading(
		&self,
		ui: &egui::Ui,
		key: &str,
		demo: bool,
		rect: egui::Rect,
		radius: f32,
	) -> bool {
		let loading = (!demo || self.holding_demo_images()) && self.awaiting_image(key);
		if loading {
			crate::skeleton::block(ui.painter(), crate::skeleton::fill(ui), rect, radius);
		}
		loading
	}
	fn forget_raster(&mut self, key: &str) {
		if let Some(image) = self.sources.remove(key) {
			self.source_bytes = self.source_bytes.saturating_sub(image.pixels().len() * 4);
		}
		if let Some(fits) = self.fits.remove(key) {
			for fit in fits {
				self.fit_bytes = self.fit_bytes.saturating_sub(fit.texture.byte_size());
			}
		}
	}
	fn remember_source(&mut self, key: &str, image: &ColorImage) {
		let edge = image.resolution()[0].max(image.resolution()[1]);
		// A sharper avatar keeps its source too, so `coverage` can still shrink it for small views.
		if key.starts_with("emoji-")
			|| edge == 0
			|| (edge > SOURCE_EDGE && sharp_avatar_parts(key).is_none())
		{
			return;
		}
		let bytes = image.pixels().len() * 4;
		if let Some(old) = self.sources.insert(key.to_owned(), Arc::new(image.clone())) {
			self.source_bytes = self.source_bytes.saturating_sub(old.pixels().len() * 4);
		}
		self.source_bytes += bytes;
		while self.source_bytes > SOURCE_BYTES {
			let Some(drop_key) = self
				.sources
				.keys()
				.find(|stored| stored.as_str() != key)
				.cloned()
			else {
				break;
			};
			if let Some(old) = self.sources.remove(&drop_key) {
				self.source_bytes = self.source_bytes.saturating_sub(old.pixels().len() * 4);
			}
		}
	}
	fn raster_pixels(&self, key: &str, animated: bool) -> Option<Arc<ColorImage>> {
		if animated {
			let animation = self.animations.get(key)?;
			return animation
				.frames
				.get(animation.frame)
				.map(|(_, image)| Arc::clone(image));
		}
		self.sources.get(key).map(Arc::clone)
	}
	fn coverage(
		&mut self,
		ctx: &egui::Context,
		key: &str,
		full: &TextureHandle,
		animated: bool,
		rect: egui::Rect,
	) -> TextureHandle {
		let physical = rect.width().max(rect.height()) * ctx.pixels_per_point();
		let source = full.resolution()[0].max(full.resolution()[1]) as u32;
		let Some(edge) = crate::resample::fitted_edge(source, physical) else {
			return full.clone();
		};
		let pass = ctx.cumulative_pass_nr();
		let frame = animated
			.then(|| self.animations.get(key).map(|animation| animation.frame))
			.flatten();
		if let Some(fit) = self.fits.get_mut(key).and_then(|fits| {
			fits.iter_mut()
				.find(|fit| fit.edge == edge && fit.frame == frame)
		}) {
			fit.painted_pass = pass;
			return fit.texture.clone();
		}
		let Some(pixels) = self.raster_pixels(key, animated) else {
			return full.clone();
		};
		let image = crate::resample::downscale(&pixels, edge);
		self.store_fit(ctx, key, edge, frame, image)
	}
	fn store_fit(
		&mut self,
		ctx: &egui::Context,
		key: &str,
		edge: u32,
		frame: Option<usize>,
		image: ColorImage,
	) -> TextureHandle {
		let pass = ctx.cumulative_pass_nr();
		if self.fit_bytes > FIT_BYTES {
			self.fits.clear();
			self.fit_bytes = 0;
		}
		let has_slot = self.fits.get(key).is_some_and(|fits| {
			fits.iter()
				.any(|fit| fit.edge == edge && fit.frame.is_some() == frame.is_some())
		});
		if has_slot {
			let (texture, before, after, recreated) = {
				let fits = self.fits.get_mut(key).expect("fit slot");
				let slot = fits
					.iter_mut()
					.find(|fit| fit.edge == edge && fit.frame.is_some() == frame.is_some())
					.expect("fit slot");
				let before = slot.texture.byte_size();
				let recreated = if slot.texture.resolution() == image.resolution()
					&& pass > slot.created_pass
				{
					slot.texture
						.set_partial([0, 0], image, egui::TextureOptions::LINEAR);
					false
				} else {
					slot.texture.set(image, egui::TextureOptions::LINEAR);
					slot.created_pass = pass;
					true
				};
				slot.frame = frame;
				slot.painted_pass = pass;
				(
					slot.texture.clone(),
					before,
					slot.texture.byte_size(),
					recreated,
				)
			};
			self.fit_bytes = self.fit_bytes.saturating_sub(before) + after;
			if frame.is_some() && recreated {
				ctx.request_repaint_after(self.next_paint_only.unwrap_or(ANIMATION_INTERVAL));
			}
			return texture;
		}
		let dropped = {
			let fits = self.fits.entry(key.to_owned()).or_default();
			if fits.len() >= FITS_PER_IMAGE {
				Some(fits.remove(0).texture.byte_size())
			} else {
				None
			}
		};
		if let Some(dropped) = dropped {
			self.fit_bytes = self.fit_bytes.saturating_sub(dropped);
		}
		let texture = ctx.load_texture("fitted-image", image, egui::TextureOptions::LINEAR);
		self.fit_bytes += texture.byte_size();
		self.fits.entry(key.to_owned()).or_default().push(Fit {
			edge,
			frame,
			created_pass: pass,
			painted_pass: pass,
			texture: texture.clone(),
		});
		if frame.is_some() {
			ctx.request_repaint_after(self.next_paint_only.unwrap_or(ANIMATION_INTERVAL));
		}
		texture
	}
	pub fn accept(&mut self, ctx: &egui::Context, key: String, image: Option<ColorImage>) {
		if key.starts_with("media:") {
			if let Some(rendition) = media::Rendition::parse(&key) {
				let animated_still = rendition.motion == media::Motion::Animated && image.is_some();
				if self.media.accept_still(ctx, rendition, image) {
					self.revision += 1;
				}
				if !animated_still {
					self.viewport_pending.remove(&key);
				}
			}
			return;
		}
		if !self.attempts.contains_key(&key) {
			return;
		}
		// The frame the key was last painted, kept for the hold on a failed sharper avatar.
		let last_painted = if !is_hover_animated_key(&key) && !key.starts_with("anim:") {
			self.viewport_pending.remove(&key)
		} else {
			self.viewport_pending.get(&key).copied()
		};
		let limit = if key.starts_with("frame-") || is_wide_art_key(&key) {
			FRAME_EDGE as usize
		} else if key.starts_with("effect-") {
			EFFECT_EDGE as usize
		} else if key.starts_with("decoration-") || key.starts_with("badge-art:") {
			256
		} else if key.starts_with("anim:")
			|| key.starts_with("nameplate-")
			|| key.starts_with("embed:")
			|| key.starts_with("gif:")
			|| key.starts_with("spotify-")
			|| key.starts_with("banner-")
			|| key.starts_with("splash-")
			|| key.starts_with("member-banner-")
		{
			EMBED_EDGE as usize
		} else if key.starts_with("emoji-unicode-") {
			256
		} else if let Some((edge, _)) = sharp_avatar_parts(&key) {
			edge as usize
		} else {
			128
		};
		let Some(image) = image.filter(|image| {
			image.resolution()[0] > 0
				&& image.resolution()[1] > 0
				&& image.resolution()[0] <= limit
				&& image.resolution()[1] <= limit
				&& image.pixels().len() == image.resolution()[0] * image.resolution()[1]
		}) else {
			// A failed or rejected load ends any decode an effect layer was waiting for.
			self.viewport_pending.remove(&key);
			self.effect_decoding.remove(&key);
			if let Some(attempt) = self.attempts.get_mut(&key) {
				*attempt = (Instant::now(), true);
			}
			if self.failed.len() >= ATTEMPTS {
				self.failed.clear();
			}
			self.failed.insert(key.clone());
			// The hold starts at the frame the sharper avatar was last painted, not the frame
			// the failure arrived, so a card that was closed by then retries when reopened.
			if key.starts_with("sharp-avatar-")
				&& let Some(last_painted) = last_painted
			{
				if self.sharp_held.len() >= ATTEMPTS {
					self.sharp_held.clear();
				}
				self.sharp_held.insert(key.clone(), last_painted);
			}
			if self.no_animations.len() >= 2048 {
				self.no_animations.clear();
			}
			self.no_animations.insert(key);
			return;
		};
		self.attempts.remove(&key);
		self.failed.remove(&key);
		self.sharp_held.remove(&key);
		self.forget_raster(&key);
		self.remember_source(&key, &image);
		let (textures, bytes, limit, byte_limit) = if key.starts_with("emoji-") {
			(
				&mut self.emoji_textures,
				&mut self.emoji_bytes,
				EMOJI_TEXTURES,
				EMOJI_TEXTURE_BYTES,
			)
		} else {
			(&mut self.textures, &mut self.bytes, TEXTURES, TEXTURE_BYTES)
		};
		if let Some((_, old)) = textures.remove(&key) {
			*bytes -= old.byte_size();
		}
		while textures.len() >= limit || *bytes + image.pixels().len() * 4 > byte_limit {
			let oldest = textures
				.iter()
				.min_by_key(|(_, (age, _))| *age)
				.map(|(key, _)| key.clone())
				.expect("texture cache over budget");
			self.animations.remove(&oldest);
			if let Some(image) = self.sources.remove(&oldest) {
				self.source_bytes = self.source_bytes.saturating_sub(image.pixels().len() * 4);
			}
			if let Some(fits) = self.fits.remove(&oldest) {
				for fit in fits {
					self.fit_bytes = self.fit_bytes.saturating_sub(fit.texture.byte_size());
				}
			}
			*bytes -= textures
				.remove(&oldest)
				.expect("oldest texture")
				.1
				.byte_size();
		}
		let texture = ctx.load_texture("service-image", image, egui::TextureOptions::LINEAR);
		*bytes += texture.byte_size();
		self.revision += 1;
		textures.insert(key, (Instant::now(), texture));
	}
	/// Read-only admission hint; this never queues an image request or changes recency.
	pub(crate) fn custom_image_cached(&self, id: model::Id) -> bool {
		self.emoji_textures.contains_key(&format!("emoji-{id}"))
	}
	pub(crate) fn unicode_image(
		&mut self,
		ctx: &egui::Context,
		cell: usize,
		size: f32,
	) -> Option<egui::Image<'static>> {
		let physical = size * ctx.pixels_per_point();
		if !physical.is_finite() || physical <= 30.0 {
			return None;
		}
		let edge = if physical <= 64.0 {
			64
		} else if physical <= 128.0 {
			128
		} else {
			256
		};
		let key = format!("emoji-unicode-{cell}-{edge}");
		if let Some(entry) = self.emoji_textures.get_mut(&key) {
			entry.0 = Instant::now();
			Some(egui::Image::new(&entry.1).fit_to_exact_size(egui::Vec2::splat(size)))
		} else {
			self.request(key);
			None
		}
	}
	pub(crate) fn custom_image(
		&mut self,
		_ctx: &egui::Context,
		id: model::Id,
		size: f32,
		demo: bool,
	) -> Option<egui::Image<'static>> {
		let key = format!("emoji-{id}");
		#[cfg(any(test, feature = "demo"))]
		if demo && matches!(id.0, 9001 | 9002) && !self.emoji_textures.contains_key(&key) {
			let mut image = ColorImage::filled([32, 32], egui::Color32::TRANSPARENT);
			for y in 3..29 {
				for x in 3..29 {
					if (x + y + id.0 as usize) % 10 < 7 {
						image.pixels_mut()[y * 32 + x] = if id.0 == 9001 {
							egui::Color32::from_rgb(55, 180, 165)
						} else {
							egui::Color32::from_rgb(240, 150, 70)
						};
					}
				}
			}
			self.attempts.insert(key.clone(), (Instant::now(), false));
			self.accept(_ctx, key.clone(), Some(image));
		}
		if let Some(entry) = self.emoji_textures.get_mut(&key) {
			entry.0 = Instant::now();
			let image = egui::Image::new(&entry.1).fit_to_exact_size(egui::Vec2::splat(size));
			Some(image)
		} else {
			if !demo {
				self.request(key);
			}
			None
		}
	}
	/// Custom emoji artwork. Animated emoji (`<a:name:id>`) play their GIF while GIF animation
	/// is on, using the shared bounded animation pool; otherwise, and after the animated
	/// artwork fails, they show the still PNG.
	pub(crate) fn custom_emoji(
		&mut self,
		ctx: &egui::Context,
		id: model::Id,
		animated: bool,
		size: f32,
		demo: bool,
	) -> Option<egui::Image<'static>> {
		if let Some(key) = animated_emoji_key(id, animated && self.animate_gifs && !demo)
			&& !self.no_animations.contains(&key)
		{
			self.touch_viewport_pending(&key);
			let frame = self.advance_animation(ctx, &key, false);
			// Frames evicted from the shared pool come back while the emoji is visible.
			if frame.is_none()
				&& self.textures.contains_key(&key)
				&& !self.animations.contains_key(&key)
				&& !self.released.contains(&key)
			{
				self.request_viewport(key.clone());
			}
			if let Some(entry) = self.textures.get_mut(&key) {
				entry.0 = Instant::now();
				return Some(
					egui::Image::new(frame.as_ref().unwrap_or(&entry.1))
						.fit_to_exact_size(egui::Vec2::splat(size)),
				);
			}
			self.request_viewport(key);
			// A still cached earlier bridges the download without fetching it as well.
			return self
				.emoji_textures
				.get_mut(&format!("emoji-{id}"))
				.map(|entry| {
					entry.0 = Instant::now();
					egui::Image::new(&entry.1).fit_to_exact_size(egui::Vec2::splat(size))
				});
		}
		self.custom_image(ctx, id, size, demo)
	}
	fn sticker_key(
		&mut self,
		_ctx: &egui::Context,
		id: model::Id,
		format_type: u8,
		_demo: bool,
	) -> String {
		let prefix = if self.animate_gifs && matches!(format_type, 2 | 4) {
			"anim"
		} else {
			"embed"
		};
		let key = format!("{prefix}:sticker-{id}-{format_type}");
		#[cfg(any(test, feature = "demo"))]
		if _demo && !self.textures.contains_key(&key) {
			// Original synthetic mascot, generated locally; never downloaded service artwork.
			let mut image = ColorImage::filled([128, 128], egui::Color32::TRANSPARENT);
			let tint = [
				egui::Color32::from_rgb(103, 192, 177),
				egui::Color32::from_rgb(250, 181, 98),
				egui::Color32::from_rgb(172, 155, 241),
			][id.0 as usize % 3];
			for y in 0..128_i32 {
				for x in 0..128_i32 {
					let body = (x - 64).pow(2) + (y - 65).pow(2) < 46 * 46;
					let ears = (x - 35).pow(2) + (y - 28).pow(2) < 17 * 17
						|| (x - 93).pow(2) + (y - 28).pow(2) < 17 * 17;
					if body || ears {
						let eye = (x - 47).pow(2) + (y - 59).pow(2) < 5 * 5
							|| (x - 81).pow(2) + (y - 59).pow(2) < 5 * 5;
						let smile = (52..=76).contains(&x) && (80..=84).contains(&y);
						image.pixels_mut()[(y * 128 + x) as usize] = if eye || smile {
							egui::Color32::from_rgb(35, 39, 48)
						} else {
							tint
						};
					}
				}
			}
			self.attempts.insert(key.clone(), (Instant::now(), false));
			self.accept(_ctx, key.clone(), Some(image));
		}
		key
	}
	/// Composer and named artwork links share the same bounded native image cache.
	pub(crate) fn share_image(
		&mut self,
		ctx: &egui::Context,
		asset: model::ImageShare,
		size: f32,
		demo: bool,
	) -> Option<egui::Image<'static>> {
		match asset {
			model::ImageShare::Emoji { id, animated } => {
				self.custom_emoji(ctx, id, animated, size, demo)
			}
			model::ImageShare::Sticker { id, format_type } => {
				let key = self.sticker_key(ctx, id, format_type, demo);
				self.touch_viewport_pending(&key);
				let animated = self.advance_animation(ctx, &key, false);
				if let Some(entry) = self.textures.get_mut(&key) {
					entry.0 = Instant::now();
					Some(
						egui::Image::new(animated.as_ref().unwrap_or(&entry.1))
							.fit_to_exact_size(egui::Vec2::splat(size)),
					)
				} else {
					if !demo {
						if let Some((attempted, _)) = self.attempts.get(&key) {
							ctx.request_repaint_after(
								RETRY
									.saturating_sub(attempted.elapsed())
									.max(Duration::from_secs(1)),
							);
						}
						self.request_viewport(key);
					}
					None
				}
			}
		}
	}
	/// Layout reads cached artwork without refreshing expiry or requesting clipped assets.
	pub(crate) fn lookup_share_image(
		&mut self,
		ctx: &egui::Context,
		asset: model::ImageShare,
		size: f32,
		demo: bool,
	) -> Option<egui::Image<'static>> {
		// Demo artwork is generated locally, with no network or worker requests.
		if demo {
			return self.share_image(ctx, asset, size, true);
		}
		let texture = match asset {
			model::ImageShare::Emoji { id, .. } => self.emoji_textures.get(&format!("emoji-{id}")),
			model::ImageShare::Sticker { id, format_type } => {
				let key = self.sticker_key(ctx, id, format_type, false);
				self.textures.get(&key)
			}
		};
		texture.map(|(_, texture)| {
			egui::Image::new(texture).fit_to_exact_size(egui::Vec2::splat(size))
		})
	}

	/// Visible composer artwork stays warm without advancing unused animation frames.
	pub(crate) fn touch_share_image(
		&mut self,
		ctx: &egui::Context,
		asset: model::ImageShare,
		demo: bool,
	) {
		let (key, emoji) = match asset {
			model::ImageShare::Emoji { id, .. } => (format!("emoji-{id}"), true),
			model::ImageShare::Sticker { id, format_type } => {
				(self.sticker_key(ctx, id, format_type, false), false)
			}
		};
		let textures = if emoji {
			&mut self.emoji_textures
		} else {
			&mut self.textures
		};
		if let Some((used, _)) = textures.get_mut(&key) {
			*used = Instant::now();
		} else if !demo {
			if let Some((attempted, failed)) = self.attempts.get(&key)
				&& *failed
			{
				ctx.request_repaint_after(
					RETRY
						.saturating_sub(attempted.elapsed())
						.max(Duration::from_secs(1)),
				);
			}
			self.request(key);
		}
	}

	/// Transparent, clickable sticker artwork using the shared bounded media working set.
	pub(crate) fn sticker_image(
		&mut self,
		ui: &mut egui::Ui,
		sticker: &model::Sticker,
		size: egui::Vec2,
		demo: bool,
	) -> egui::Response {
		self.sticker_tile(ui, sticker, size, 0.0, demo)
	}
	/// A sticker `inset` into its cell, which lights up under the pointer or keyboard focus.
	pub(crate) fn sticker_tile(
		&mut self,
		ui: &mut egui::Ui,
		sticker: &model::Sticker,
		size: egui::Vec2,
		inset: f32,
		demo: bool,
	) -> egui::Response {
		let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
		response.widget_info(|| {
			egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &sticker.name)
		});
		if !ui.is_rect_visible(rect) {
			return response;
		}
		if inset > 0.0 && (response.contains_pointer() || response.has_focus()) {
			ui.painter()
				.rect_filled(rect, 8, crate::design::palette(ui).hover);
		}
		if !self.paint_sticker(ui, sticker, rect.shrink(inset), demo) {
			response.clone().on_hover_text(crate::i18n::translate(
				"avatars-sticker-image-image-unavailable",
			));
		}
		response
	}
	/// Paints a sticker, or its placeholder while it loads; false once it cannot be shown.
	pub(crate) fn paint_sticker(
		&mut self,
		ui: &mut egui::Ui,
		sticker: &model::Sticker,
		rect: egui::Rect,
		demo: bool,
	) -> bool {
		let key = self.sticker_key(ui.ctx(), sticker.id, sticker.format_type, demo);
		self.touch_viewport_pending(&key);
		if self.paint(ui, &key, rect, 0) {
			return true;
		}
		let failed = self.attempts.get(&key).is_some_and(|(_, failed)| *failed);
		let supported = sticker.id.0 != 0 && matches!(sticker.format_type, 1..=4);
		let placeholder = rect.shrink(rect.width().min(rect.height()) * 0.08);
		ui.painter()
			.rect_filled(placeholder, 8, crate::design::palette(ui).raised);
		if !demo && supported {
			// Retry uses the shared bounded cooldown, including when the pointer is idle.
			if let Some((attempted, _)) = self.attempts.get(&key) {
				ui.ctx().request_repaint_after(
					RETRY
						.saturating_sub(attempted.elapsed())
						.max(Duration::from_secs(1)),
				);
			}
			self.request_viewport(key);
		}
		!failed && supported
	}
	/// Whether GIFs play by themselves right now: Animate GIFs is on and the window has focus.
	/// With it off, a GIF still plays while hovered or opened.
	pub(crate) fn gifs_playing(&self, ctx: &egui::Context) -> bool {
		self.animate_gifs && ctx.input(|input| input.focused)
	}
	/// Whether a GIF that is `hovered` (or opened) plays because of that: Animate GIFs is off
	/// and the window has focus. Chat media and the GIF picker share this rule.
	pub(crate) fn plays_on_hover(&self, ctx: &egui::Context, hovered: bool) -> bool {
		hovered && !self.animate_gifs && ctx.input(|input| input.focused)
	}
	/// Picker preview texture; a small GIF preview plays, never the full-size original.
	/// Synthetic previews are painted locally.
	pub(crate) fn gif_texture(
		&mut self,
		ctx: &egui::Context,
		gif: &model::Gif,
		hovered: bool,
		demo: bool,
	) -> Option<(egui::TextureId, [usize; 2])> {
		if !model::valid_gif_preview(&gif.preview) {
			return None;
		}
		self.synthetic_gif(ctx, gif, demo);
		self.preview_texture(ctx, &gif.preview, hovered, demo)
	}
	/// Loads a picker preview for a later frame without playing it.
	pub(crate) fn warm_gif(&mut self, ctx: &egui::Context, gif: &model::Gif, demo: bool) {
		if model::valid_gif_preview(&gif.preview) {
			self.synthetic_gif(ctx, gif, demo);
			self.warm_preview(&gif.preview, demo);
		}
	}
	#[cfg_attr(not(any(test, feature = "demo")), allow(unused_variables))]
	fn synthetic_gif(&mut self, ctx: &egui::Context, gif: &model::Gif, demo: bool) {
		#[cfg(any(test, feature = "demo"))]
		if demo && gif.preview.contains("/synthetic/") {
			let key = self.preview_key(&gif.preview);
			if !self.textures.contains_key(&key) {
				self.attempts.insert(key.clone(), (Instant::now(), false));
				self.accept(ctx, key, Some(synthetic_gif(gif)));
			}
		}
	}
	/// Loads provider artwork for a later frame without playing it, so a closed picker
	/// neither advances animations nor schedules repaints.
	pub(crate) fn warm_preview(&mut self, preview: &str, demo: bool) {
		let key = self.preview_key(preview);
		if let Some(entry) = self.textures.get_mut(&key) {
			entry.0 = Instant::now();
		} else if !demo {
			self.request(key);
		}
	}
	fn preview_key(&self, preview: &str) -> String {
		animated_preview_key(preview)
			.filter(|_| self.animate_gifs)
			.unwrap_or_else(|| format!("gif:{preview}"))
	}
	/// Provider artwork such as a GIF category tile; it plays when animation is enabled, or
	/// while `hovered` when it is not.
	pub(crate) fn preview_texture(
		&mut self,
		ctx: &egui::Context,
		preview: &str,
		hovered: bool,
		demo: bool,
	) -> Option<(egui::TextureId, [usize; 2])> {
		let key = self.preview_key(preview);
		// The still loads first, so the clip then comes from the disk cache.
		let animated_texture =
			if !demo && self.plays_on_hover(ctx, hovered) && self.textures.contains_key(&key) {
				animated_preview_key(preview).and_then(|key| self.play_hovered_preview(ctx, key))
			} else {
				self.advance_animation(ctx, &key, false)
			};
		if let Some(entry) = self.textures.get_mut(&key) {
			entry.0 = Instant::now();
			let texture = animated_texture.as_ref().unwrap_or(&entry.1);
			let texture = (texture.id(), texture.resolution());
			Some(texture)
		} else {
			if !demo {
				self.request(key);
			}
			None
		}
	}
	/// Plays a preview over its still while Animate GIFs is off. `None` until its frames arrive;
	/// they are cancelled or released like any other artwork once the pointer leaves.
	fn play_hovered_preview(&mut self, ctx: &egui::Context, key: String) -> Option<TextureHandle> {
		if let Some(entry) = self.textures.get_mut(&key) {
			entry.0 = Instant::now();
			self.touch_viewport_pending(&key);
			self.play_animation(ctx, &key)
		} else {
			self.request_viewport(key);
			None
		}
	}
	/// Paints the profile banner (or its accent color) into `rect`; corners follow the card.
	pub fn paint_banner(
		&mut self,
		ui: &mut egui::Ui,
		profile: &model::UserProfile,
		rect: egui::Rect,
		corner: egui::CornerRadius,
		demo: bool,
	) {
		// A profile theme decides the banner, as on Discord; the legacy accent is a fallback.
		let color = crate::profiles::shown_theme_colors(ui.ctx(), profile)
			.map(crate::profiles::Theme::banner)
			.or(profile
				.accent_color
				.map(|rgb| egui::Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)))
			.unwrap_or(crate::design::palette(ui).accent.gamma_multiply(0.4));
		let key = profile.banner_key();
		// The colour is the banner of profiles without an image, not of one still loading.
		let backdrop = if (!demo || self.holding_demo_images())
			&& key.as_ref().is_some_and(|key| self.awaiting_image(key))
		{
			crate::skeleton::fill(ui)
		} else {
			color
		};
		ui.painter().rect_filled(rect, corner, backdrop);
		if ui.is_rect_visible(rect)
			&& let Some(key) = key
			&& let Some(texture) = self.banner_texture(ui.ctx(), key, true, color, demo)
		{
			egui::Image::new(&texture)
				.uv(cover_uv(texture.resolution_vec2(), rect.size()))
				.corner_radius(corner)
				.paint_at(ui, rect);
		}
	}
	/// The server banner under `key`, requested when missing; an animated one plays only while
	/// `hovered`. `Err` says whether it is still loading, so its space can wait for it.
	pub fn guild_banner(
		&mut self,
		ctx: &egui::Context,
		key: String,
		hovered: bool,
		color: egui::Color32,
		demo: bool,
	) -> Result<TextureHandle, bool> {
		let loading = (!demo || self.holding_demo_images()) && self.awaiting_image(&key);
		self.banner_texture(ctx, key, hovered, color, demo)
			.ok_or(loading)
	}
	/// The banner image under `key`, or its playing frame while `play`; requests it when
	/// missing. `color` tints the synthetic demo image.
	fn banner_texture(
		&mut self,
		ctx: &egui::Context,
		key: String,
		play: bool,
		color: egui::Color32,
		demo: bool,
	) -> Option<TextureHandle> {
		#[cfg(not(any(test, feature = "demo")))]
		let _ = color;
		let is_animated = is_hover_animated_key(&key);
		if play || !self.textures.contains_key(&key) {
			self.touch_viewport_pending(&key);
		}
		if play
			&& self.animate_gifs
			&& is_animated
			&& !self.animations.contains_key(&key)
			&& !self.no_animations.contains(&key)
			&& !self.released.contains(&key)
			&& !demo
		{
			self.request_viewport(key.clone());
		}
		let animated_texture = self.advance_animation(ctx, &key, play);
		#[cfg(any(test, feature = "demo"))]
		if demo && !self.hold_demo_images && !self.textures.contains_key(&key) {
			let mut image = ColorImage::filled([128, 48], color);
			let stripe = color.lerp_to_gamma(egui::Color32::WHITE, 0.16);
			for y in 0..48 {
				for x in 0..128 {
					if (x + y) % 48 < 12 {
						image.pixels_mut()[y * 128 + x] = stripe;
					}
				}
			}
			self.attempts.insert(key.clone(), (Instant::now(), false));
			self.accept(ctx, key.clone(), Some(image));
		}
		if let Some(entry) = self.textures.get_mut(&key) {
			entry.0 = Instant::now();
			Some(animated_texture.unwrap_or_else(|| entry.1.clone()))
		} else {
			if !demo {
				self.request(key);
			}
			None
		}
	}
	/// Small square artwork (badge or server tag). Paints a loading disc while the image is in
	/// flight, and a raised disc when there is no image or it failed or stalled.
	pub fn show_icon(
		&mut self,
		ui: &mut egui::Ui,
		key: Option<String>,
		size: f32,
		demo: bool,
		label: &str,
	) -> egui::Response {
		let (rect, response) =
			ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
		if ui.is_rect_visible(rect) {
			let colors = crate::design::palette(ui);
			if let Some(key) = key {
				#[cfg(any(test, feature = "demo"))]
				if demo && !self.hold_demo_images && !self.textures.contains_key(&key) {
					// Original synthetic emblem; never bundled third-party badge artwork.
					let seed = key
						.bytes()
						.fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
					let tint = egui::Color32::from_rgb(
						90 + (seed % 120) as u8,
						120 + ((seed >> 8) % 100) as u8,
						150 + ((seed >> 16) % 90) as u8,
					);
					let mut image = ColorImage::filled([32, 32], egui::Color32::TRANSPARENT);
					for y in 0..32_i32 {
						for x in 0..32_i32 {
							let d = (x - 16).pow(2) + (y - 16).pow(2);
							if d < 196 {
								image.pixels_mut()[(y * 32 + x) as usize] =
									if d < 36 { egui::Color32::WHITE } else { tint };
							}
						}
					}
					self.attempts.insert(key.clone(), (Instant::now(), false));
					self.accept(ui.ctx(), key.clone(), Some(image));
				}
				if !self.paint(ui, &key, rect, (size * 0.25) as u8) {
					let disc =
						egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(size * 0.8));
					if !self.paint_loading(ui, &key, demo, disc, size * 0.4) {
						ui.painter()
							.circle_filled(rect.center(), size * 0.4, colors.raised);
					}
					if !demo {
						self.request(key);
					}
				}
			} else {
				ui.painter()
					.circle_filled(rect.center(), size * 0.4, colors.raised);
				ui.painter().circle_stroke(
					rect.center(),
					size * 0.4,
					egui::Stroke::new(1.0, colors.border),
				);
			}
		}
		response
			.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, ui.is_enabled(), label));
		response
	}
	/// Portrait game cover for the profile board, cropped to fill; a rounded tile until loaded.
	pub fn show_cover(
		&mut self,
		ui: &mut egui::Ui,
		key: Option<String>,
		size: egui::Vec2,
		demo: bool,
		label: &str,
	) -> egui::Response {
		let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
		if ui.is_rect_visible(rect) {
			let colors = crate::design::palette(ui);
			#[cfg(any(test, feature = "demo"))]
			if demo
				&& !self.hold_demo_images
				&& let Some(key) = &key
				&& !self.textures.contains_key(key)
			{
				// Original synthetic two-tone artwork; never bundled third-party covers.
				let seed = key
					.bytes()
					.fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
				let top = egui::Color32::from_rgb(
					60 + (seed % 140) as u8,
					70 + ((seed >> 8) % 120) as u8,
					110 + ((seed >> 16) % 120) as u8,
				);
				let mut image = ColorImage::filled([24, 32], top);
				for y in 0..32 {
					let shade = top.lerp_to_gamma(egui::Color32::BLACK, y as f32 / 48.0);
					for x in 0..24 {
						image.pixels_mut()[y * 24 + x] = shade;
					}
				}
				self.attempts.insert(key.clone(), (Instant::now(), false));
				self.accept(ui.ctx(), key.clone(), Some(image));
			}
			if !key
				.as_ref()
				.is_some_and(|key| self.paint_fitted(ui, key, rect, 8, true))
			{
				// The controller glyph marks a game without cover art, not one still loading.
				if !key
					.as_ref()
					.is_some_and(|key| self.paint_loading(ui, key, demo, rect, 8.0))
				{
					ui.painter().rect_filled(rect, 8, colors.hover);
					crate::icons::paint(
						ui.painter(),
						crate::icons::Icon::GameController,
						egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(28.0)),
						colors.muted,
					);
				}
				if let Some(key) = key
					&& !demo
				{
					self.request(key);
				}
			}
		}
		response
			.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, ui.is_enabled(), label));
		response
	}
	pub fn show_profile_avatar(
		&mut self,
		ui: &mut egui::Ui,
		profile: &model::UserProfile,
		size: f32,
		demo: bool,
	) -> egui::Response {
		self.profile_avatar(ui, profile, size, demo, true)
	}
	pub fn show_profile_avatar_plain(
		&mut self,
		ui: &mut egui::Ui,
		profile: &model::UserProfile,
		size: f32,
		demo: bool,
	) -> egui::Response {
		self.profile_avatar(ui, profile, size, demo, false)
	}
	fn profile_avatar(
		&mut self,
		ui: &mut egui::Ui,
		profile: &model::UserProfile,
		size: f32,
		demo: bool,
		clickable: bool,
	) -> egui::Response {
		if profile.guild.as_ref().is_none_or(|g| g.avatar.is_none()) {
			return if clickable {
				self.show(ui, &profile.user, size, demo)
			} else {
				self.show_plain(ui, &profile.user, size, demo)
			};
		}
		let sense = if clickable {
			egui::Sense::click()
		} else {
			egui::Sense::hover()
		};
		let (_, response) = ui.allocate_exact_size(egui::Vec2::splat(size), sense);
		let response = if clickable {
			response.on_hover_text(&profile.user.name)
		} else {
			response
		};
		if ui.is_rect_visible(response.rect) {
			let key = profile.avatar_key();
			#[cfg(any(test, feature = "demo"))]
			if demo && !self.hold_demo_images && !self.textures.contains_key(&key) {
				let image = ColorImage::filled([32, 32], crate::design::palette(ui).accent);
				self.attempts.insert(key.clone(), (Instant::now(), false));
				self.accept(ui.ctx(), key.clone(), Some(image));
			}
			let rect = ui
				.layout()
				.align_size_within_rect(egui::Vec2::splat(size), response.rect);
			if !self.paint_avatar(ui, &key, rect, (size * 0.5) as u8, demo) {
				if !self.paint_loading(ui, &key, demo, rect, size * 0.5) {
					crate::design::paint_avatar(ui, &profile.user.name, size, response.rect);
				}
				if !demo {
					self.request(key);
				}
			}
			self.paint_decoration(ui, &profile.user, size, rect, demo);
		}
		response.widget_info(|| {
			egui::WidgetInfo::labeled(
				egui::Role::Image,
				ui.is_enabled(),
				crate::i18n::translate("avatars-show-profile-avatar-server-profile-picture"),
			)
		});
		response
	}
	fn advance_animation(
		&mut self,
		ctx: &egui::Context,
		key: &str,
		hovered: bool,
	) -> Option<TextureHandle> {
		if !self.animate_gifs
			|| !ctx.input(|input| input.focused)
			|| !(hovered || self.avatar_animation || !is_hover_animated_key(key))
		{
			return None;
		}
		self.play_animation(ctx, key)
	}
	/// The current frame of `key`, asking again for frames that were released.
	fn play_animation(&mut self, ctx: &egui::Context, key: &str) -> Option<TextureHandle> {
		let pass = ctx.cumulative_pass_nr();
		self.sync_pass(pass);
		if let Some(animation) = self.animations.get_mut(key) {
			let (texture, delay) = animation.advance(ctx, self.paint_only);
			if delay.is_some() && !self.active_animations.iter().any(|k| k == key) {
				self.active_animations.push(key.to_owned());
			}
			self.record_paint_only_delay(delay);
			return texture;
		}
		if is_hover_animated_key(key) {
			self.want_animation(key);
		}
		if self.released.contains(key)
			&& self.textures.contains_key(key)
			&& !self.no_animations.contains(key)
		{
			self.request_viewport(key.to_owned());
		}
		None
	}
	fn paint(&mut self, ui: &mut egui::Ui, key: &str, rect: egui::Rect, radius: u8) -> bool {
		self.paint_fitted(ui, key, rect, radius, false)
	}
	/// Paints an avatar. One drawn larger than its 128 px picture, such as on a profile card,
	/// asks for a sharper one once the usual picture has loaded, and the usual picture stays up
	/// until that arrives. Animated avatars keep the usual picture so their frames stay within
	/// the frame budget.
	fn paint_avatar(
		&mut self,
		ui: &mut egui::Ui,
		key: &str,
		rect: egui::Rect,
		radius: u8,
		demo: bool,
	) -> bool {
		if !demo
			&& is_still_avatar_key(key)
			&& let Some(edge) =
				sharp_edge(rect.width().max(rect.height()) * ui.ctx().pixels_per_point())
		{
			let sharp = sharp_key(key, edge);
			if self.paint(ui, &sharp, rect, radius) {
				// Keep the usual picture in memory as the fallback, as painting it did before,
				// so a scale change that needs another sharper size still has a picture to show.
				if let Some(entry) = self.textures.get_mut(key) {
					entry.0 = Instant::now();
				}
				return true;
			}
			// The usual picture claims a request slot first; the sharper one is only an upgrade.
			if !self.textures.contains_key(key) {
				return self.paint(ui, key, rect, radius);
			}
			// A sharper load that failed while on screen is not asked for again while it stays
			// there. A frame without it means the card closed, so opening it again retries.
			let frame = self.frame_id;
			let held = self
				.sharp_held
				.get_mut(&sharp)
				.filter(|last_seen| last_seen.saturating_add(1) >= frame);
			if let Some(last_seen) = held {
				*last_seen = frame;
			} else {
				self.sharp_held.remove(&sharp);
				// A retry inside the cooldown is refused; wake up when it ends, or the card
				// keeps the usual picture until something else repaints.
				if let Some((attempted, true)) = self.attempts.get(&sharp) {
					ui.ctx().request_repaint_after(
						RETRY
							.saturating_sub(attempted.elapsed())
							.max(Duration::from_secs(1)),
					);
				}
				self.request_viewport(sharp);
			}
		}
		self.paint(ui, key, rect, radius)
	}
	/// Paints a decoded ThumbHash placeholder into `rect`; decoding happens once per hash.
	fn paint_placeholder(
		&mut self,
		ui: &mut egui::Ui,
		hash: &[u8],
		rect: egui::Rect,
		radius: u8,
		cover: bool,
	) -> bool {
		if hash.is_empty() || hash.len() > model::MAX_PLACEHOLDER_BYTES {
			return false;
		}
		let mut key = String::with_capacity(6 + hash.len() * 2);
		key.push_str("thumb:");
		for byte in hash {
			use std::fmt::Write;
			let _ = write!(key, "{byte:02x}");
		}
		if !self.textures.contains_key(&key) {
			if self.attempts.get(&key).is_some_and(|(_, failed)| *failed) {
				return false;
			}
			self.attempts.insert(key.clone(), (Instant::now(), false));
			self.accept(ui.ctx(), key.clone(), crate::thumbhash::decode(hash));
		}
		self.paint_fitted(ui, &key, rect, radius, cover)
	}
	fn paint_fitted(
		&mut self,
		ui: &mut egui::Ui,
		key: &str,
		rect: egui::Rect,
		radius: u8,
		cover: bool,
	) -> bool {
		let mut animated_texture = None;
		if ui.is_rect_visible(rect) {
			self.touch_viewport_pending(key);
			let hovered = ui.rect_contains_pointer(rect);
			let hover_only = is_hover_animated_key(key);
			let want_frames = !hover_only || hovered || self.avatar_animation;
			let need_initial_still = hover_only && !self.textures.contains_key(key);
			let want_animation_request = key.starts_with("anim:") || (hover_only && want_frames);
			if self.animate_gifs
				&& (need_initial_still || want_animation_request)
				&& !self.animations.contains_key(key)
				&& !self.no_animations.contains(key)
				&& !self.released.contains(key)
			{
				self.request_viewport(key.to_string());
			}
			animated_texture = self.advance_animation(ui.ctx(), key, hovered);
		}
		let animated = animated_texture.is_some();
		let full = {
			let Some(entry) = self.textures.get_mut(key) else {
				return false;
			};
			if ui.is_rect_visible(rect) {
				entry.0 = Instant::now();
			}
			animated_texture.unwrap_or_else(|| entry.1.clone())
		};
		let texture = self.coverage(ui.ctx(), key, &full, animated, rect);
		paint_texture(ui, &texture, rect, radius, cover, egui::Color32::WHITE);
		true
	}
	pub fn show_group(
		&mut self,
		ui: &mut egui::Ui,
		channel: &model::Channel,
		size: f32,
		demo: bool,
	) -> egui::Response {
		self.group_avatar(ui, channel, size, demo, true)
	}
	pub fn show_group_rail(
		&mut self,
		ui: &mut egui::Ui,
		channel: &model::Channel,
		size: f32,
		demo: bool,
	) -> egui::Response {
		self.group_avatar(ui, channel, size, demo, false)
	}
	fn group_avatar(
		&mut self,
		ui: &mut egui::Ui,
		channel: &model::Channel,
		size: f32,
		demo: bool,
		hover_name: bool,
	) -> egui::Response {
		let (rect, response) =
			ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::click());
		let colors = crate::design::palette(ui);
		let mut painted = false;
		if ui.is_rect_visible(rect)
			&& let Some(hash) = channel
				.icon
				.as_deref()
				.filter(|hash| model::valid_avatar_hash(hash))
		{
			let key = format!("group-icon-{}-{hash}", channel.id);
			painted = self.paint(ui, &key, rect, (size / 2.0) as u8);
			if !painted {
				// The generic group icon would claim the group has no picture of its own.
				painted = self.paint_loading(ui, &key, demo, rect, size / 2.0);
				if !demo {
					self.request(key);
				}
			}
		}
		if !painted && channel.icon.is_none() && !channel.recipients.is_empty() {
			let users = &channel.recipients;
			let diameter = if users.len() > 1 { size * 0.66 } else { size };
			for (index, user) in users.iter().take(2).enumerate() {
				let corner = if index == 0 {
					rect.left_top()
				} else {
					rect.right_bottom() - egui::Vec2::splat(diameter)
				};
				let avatar = egui::Rect::from_min_size(corner, egui::Vec2::splat(diameter));
				if index == 1 {
					ui.painter().circle_filled(
						avatar.center(),
						diameter * 0.5 + size * 0.04,
						colors.sidebar,
					);
				}
				self.paint_user(ui, user, diameter, avatar, demo);
			}
			painted = true;
		}
		if !painted {
			ui.painter()
				.circle_filled(rect.center(), size / 2.0, colors.raised);
			crate::icons::paint(
				ui.painter(),
				crate::icons::Icon::People,
				rect.shrink(size * 0.22),
				colors.muted,
			);
		}
		response.widget_info(|| {
			egui::WidgetInfo::labeled(
				egui::Role::Button,
				ui.is_enabled(),
				crate::i18n::translate_args("avatars-group-label", &[("name", &channel.name)]),
			)
		});
		if hover_name {
			response.on_hover_text(&channel.name)
		} else {
			response
		}
	}
	pub fn show_guild_rail(
		&mut self,
		ui: &mut egui::Ui,
		guild: &model::Guild,
		selected: bool,
		demo: bool,
	) -> egui::Response {
		self.guild_avatar(
			ui,
			guild,
			selected,
			demo,
			crate::notifications::RAIL_TILE,
			false,
		)
	}
	pub fn paint_guild(
		&mut self,
		ui: &mut egui::Ui,
		guild: &model::Guild,
		rect: egui::Rect,
		demo: bool,
		radius: u8,
	) {
		self.paint_guild_face(ui, guild, rect, demo, 0.0, radius);
	}
	pub fn show_guild_sized(
		&mut self,
		ui: &mut egui::Ui,
		guild: &model::Guild,
		selected: bool,
		demo: bool,
		size: f32,
	) -> egui::Response {
		self.guild_avatar(ui, guild, selected, demo, size, true)
	}

	/// A small guild tile for the plugin interface dock: the rail's animated face at a chosen
	/// size, with the plugin's dock label for the hover name instead of the guild name.
	pub fn show_guild_dock(
		&mut self,
		ui: &mut egui::Ui,
		guild: &model::Guild,
		selected: bool,
		demo: bool,
		size: f32,
		label: &str,
	) -> egui::Response {
		let response = self.guild_avatar(ui, guild, selected, demo, size, false);
		crate::design::rail_name(&response, label);
		response
	}

	/// An inert dock tile (a plugin without the declared click action): the same face,
	/// static, with no clicks, focus, hover name or hover highlight.
	pub fn paint_guild_dock(
		&mut self,
		ui: &mut egui::Ui,
		guild: &model::Guild,
		selected: bool,
		demo: bool,
		size: f32,
	) -> egui::Response {
		let (rect, response) =
			ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
		if ui.is_rect_visible(rect) {
			let squircle = size * 0.29;
			self.paint_guild_face(ui, guild, rect, demo, f32::from(selected), squircle as u8);
		}
		response
	}
	fn guild_avatar(
		&mut self,
		ui: &mut egui::Ui,
		guild: &model::Guild,
		selected: bool,
		demo: bool,
		size: f32,
		hover_name: bool,
	) -> egui::Response {
		let (rect, response) =
			ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::click_and_drag());
		let highlight = selected || response.hovered() || response.has_focus();
		let squircle = size * 0.29;
		// Only the rail animates; settings previews and drag previews keep the static squircle.
		if hover_name || !ui.is_rect_visible(rect) {
			self.paint_guild_face(ui, guild, rect, demo, f32::from(highlight), squircle as u8);
		} else {
			let time = crate::notifications::rail_motion(ui);
			let lit = ui.ctx().animate_bool_with_time_and_easing(
				response.id.with("rail-morph"),
				highlight,
				time,
				egui::emath::easing::cubic_out,
			);
			let pressed = response.is_pointer_button_down_on()
				&& !ui.input(|input| input.pointer.is_decidedly_dragging());
			let press = ui.ctx().animate_bool_with_time(
				response.id.with("rail-press"),
				pressed,
				time * 0.5,
			);
			let face =
				egui::Rect::from_center_size(rect.center(), rect.size() * (1.0 - 0.05 * press));
			// Rests rounder and morphs to the squircle when hovered or selected, like Discord.
			let radius = egui::lerp(size * 0.4..=squircle, lit).round() as u8;
			self.paint_guild_face(ui, guild, face, demo, lit, radius);
		}
		response.widget_info(|| {
			egui::WidgetInfo::selected(
				egui::Role::Button,
				ui.is_enabled(),
				selected,
				crate::i18n::translate_args("avatars-server-label", &[("name", &guild.name)]),
			)
		});
		if hover_name {
			response.on_hover_text(&guild.name)
		} else {
			response
		}
	}
	fn paint_guild_face(
		&mut self,
		ui: &mut egui::Ui,
		guild: &model::Guild,
		rect: egui::Rect,
		demo: bool,
		highlight: f32,
		radius: u8,
	) {
		// The rail is not virtualized; skip initials layout for scrolled-out servers.
		if !ui.is_rect_visible(rect) {
			return;
		}
		let size = rect.width().min(rect.height());
		let initials_size = (size * 0.5).clamp(7.0, 16.0);
		let short: String = guild
			.name
			.split_whitespace()
			.filter_map(|word| word.chars().next())
			.take(2)
			.collect();
		let colors = crate::design::palette(ui);
		let mut painted = false;
		if let Some(key) = guild.icon_key() {
			#[cfg(any(test, feature = "demo"))]
			if demo && !self.hold_demo_images && !self.textures.contains_key(&key) {
				let seed = key
					.bytes()
					.fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
				let fill = egui::Color32::from_rgb(
					70 + (seed % 140) as u8,
					90 + ((seed >> 8) % 120) as u8,
					110 + ((seed >> 16) % 100) as u8,
				);
				let mut image = ColorImage::filled([32, 32], fill);
				for row in [8, 14, 20] {
					for y in row..row + 3 {
						for x in 7..25 {
							image.pixels_mut()[y * 32 + x] = egui::Color32::WHITE;
						}
					}
				}
				self.attempts.insert(key.clone(), (Instant::now(), false));
				self.accept(ui.ctx(), key.clone(), Some(image));
			}
			painted = self.paint(ui, &key, rect, radius);
			if !painted {
				// Initials are the look of servers without an icon, not of one still loading.
				painted = self.paint_loading(ui, &key, demo, rect, radius.into());
				if !demo {
					self.request(key);
				}
			}
		}
		if !painted {
			ui.painter().rect_filled(
				rect,
				radius,
				colors.raised.lerp_to_gamma(colors.accent, highlight),
			);
			ui.painter().text(
				rect.center(),
				egui::Align2::CENTER_CENTER,
				short,
				egui::FontId::new(initials_size, crate::design::medium_family(ui.ctx())),
				colors.text.lerp_to_gamma(colors.accent_text, highlight),
			);
		}
	}
	pub fn show_gif_embed(
		&mut self,
		ui: &mut egui::Ui,
		embed: &model::Embed,
		gif: Option<&model::Gif>,
		size: egui::Vec2,
		demo: bool,
	) -> egui::Response {
		let poster = embed
			.image
			.as_ref()
			.filter(|image| crate::media_proxy::preview_media(image))
			.or_else(|| {
				embed
					.thumbnail
					.as_ref()
					.filter(|image| crate::media_proxy::preview_media(image))
			});
		let clip = embed.video.as_ref().and_then(|video| {
			let url = [video.url.as_deref(), video.proxy_url.as_deref()]
				.into_iter()
				.flatten()
				.find(|url| crate::media_proxy::is_clip_source(url))?;
			Some(model::EmbedMedia {
				url: Some(url.to_owned()),
				proxy_url: video
					.proxy_url
					.clone()
					.filter(|proxy| crate::media_proxy::is_clip_source(proxy)),
				width: if video.width > 0 {
					video.width
				} else {
					poster.map(|poster| poster.width).unwrap_or(0)
				},
				height: if video.height > 0 {
					video.height
				} else {
					poster.map(|poster| poster.height).unwrap_or(0)
				},
				placeholder: if video.placeholder.is_empty() {
					poster
						.map(|poster| poster.placeholder.clone())
						.unwrap_or_default()
				} else {
					video.placeholder.clone()
				},
				animated: false,
			})
		});
		// Keep a clip's opening frame even if the animation decoder rejected it.
		// Filter the moving copy independently; neither URL may bypass admission.
		let video = clip.as_ref().and_then(|clip| {
			let url = clip.url.as_deref().filter(|url| self.media.playable(url));
			let proxy = clip
				.proxy_url
				.as_deref()
				.filter(|url| self.media.playable(url));
			Some(model::EmbedMedia {
				url: Some(url.or(proxy)?.to_owned()),
				proxy_url: proxy.map(str::to_owned),
				..clip.clone()
			})
		});
		// A favorite's saved Discord attachment link lacks the expiring signature and is
		// refused; the embed's own media is the same GIF, freshly signed, and plays as is.
		let original = gif
			.filter(|gif| !model::valid_discord_media_url(&gif.url))
			.and_then(|gif| {
				let play_url = [Some(gif.url.as_str()), Some(gif.preview.as_str())]
					.into_iter()
					.flatten()
					.find(|u| {
						let path = u.split(['?', '#']).next().unwrap_or(u);
						let lower = path.to_ascii_lowercase();
						lower.ends_with(".gif") || lower.ends_with(".webp")
					})?;
				Some(model::EmbedMedia {
					url: Some(play_url.to_owned()),
					proxy_url: (!model::valid_gif_preview(play_url)).then(|| gif.preview.clone()),
					width: gif.width,
					height: gif.height,
					placeholder: poster
						.map(|poster| poster.placeholder.clone())
						.unwrap_or_default(),
					animated: false,
				})
			});
		let moving = video.as_ref().or(original.as_ref());
		let still = poster.or(clip.as_ref());
		// With Animate GIFs off the poster shows, and the clip plays while it is hovered.
		let (media, motion) = if self.animate_gifs {
			(moving.or(still), None)
		} else {
			(still.or(moving), moving)
		};
		self.show_media_with(
			ui,
			media.unwrap_or(&model::EmbedMedia::default()),
			motion,
			self.animate_gifs.then_some(still).flatten(),
			size,
			demo,
			Surface::Inline,
		)
		.response
	}
	pub(crate) fn paint_user(
		&mut self,
		ui: &mut egui::Ui,
		user: &User,
		size: f32,
		rect: egui::Rect,
		demo: bool,
	) {
		if ui.is_rect_visible(rect) {
			self.clock += 1;
			let avatar = user
				.avatar
				.as_deref()
				.filter(|hash| model::valid_avatar_hash(hash));
			let valid = self.avatar_keys.get(&user.id).is_some_and(|entry| {
				entry.avatar.as_deref() == avatar
					&& entry.discriminator == user.discriminator
					&& entry.demo == demo
			});
			if !valid {
				if self.avatar_keys.len() >= TEXTURES {
					let oldest = *self
						.avatar_keys
						.iter()
						.min_by_key(|(_, entry)| entry.used)
						.expect("avatar key cache")
						.0;
					self.avatar_keys.remove(&oldest);
				}
				let key = if demo {
					format!("preview-{}", user.id)
				} else {
					user.avatar_key()
				};
				self.avatar_keys.insert(
					user.id,
					AvatarKey {
						avatar: avatar.map(str::to_owned),
						discriminator: user.discriminator,
						demo,
						key: key.into(),
						used: self.clock,
					},
				);
			}
			let entry = self.avatar_keys.get_mut(&user.id).expect("avatar key");
			entry.used = self.clock;
			let key = entry.key.clone();
			#[cfg(any(test, feature = "demo"))]
			if demo && !self.hold_demo_images && !self.textures.contains_key(key.as_ref()) {
				// Original, synthetic silhouettes exercise the image path without network or assets.
				let background = if user.id.0.is_multiple_of(2) {
					egui::Color32::from_rgb(63, 99, 111)
				} else {
					egui::Color32::from_rgb(103, 86, 124)
				};
				let foreground = egui::Color32::from_rgb(224, 237, 227);
				let mut image = ColorImage::filled([32, 32], background);
				for y in 0..32_i32 {
					for x in 0..32_i32 {
						if (x - 16).pow(2) + (y - 11).pow(2) < 36
							|| (x - 16).pow(2) + (y - 31).pow(2) < 121
						{
							image.pixels_mut()[(y * 32 + x) as usize] = foreground;
						}
					}
				}
				self.attempts
					.insert(key.to_string(), (Instant::now(), false));
				self.accept(ui.ctx(), key.to_string(), Some(image));
			}
			self.touch_viewport_pending(&key);
			if !self.paint_avatar(ui, &key, rect, (size * 0.5) as u8, demo) {
				// Initials stand in only once the picture (custom or default) failed or stalled.
				if !self.paint_loading(ui, &key, demo, rect, size * 0.5) {
					crate::design::paint_avatar(ui, &user.name, size, rect);
				}
				if !demo {
					self.request_viewport(key.to_string());
				}
			}
			self.paint_decoration(ui, user, size, rect, demo);
		}
	}
	pub fn show(
		&mut self,
		ui: &mut egui::Ui,
		user: &User,
		size: f32,
		demo: bool,
	) -> egui::Response {
		self.user_avatar(ui, user, size, demo, true, true)
	}
	/// Avatar that never opens a profile: rows that already own their click keep it quiet.
	pub fn show_plain(
		&mut self,
		ui: &mut egui::Ui,
		user: &User,
		size: f32,
		demo: bool,
	) -> egui::Response {
		self.user_avatar(ui, user, size, demo, false, true)
	}
	/// Hover-only avatar without a tooltip, for rows whose own label already names the user.
	pub fn show_quiet(
		&mut self,
		ui: &mut egui::Ui,
		user: &User,
		size: f32,
		demo: bool,
	) -> egui::Response {
		self.user_avatar(ui, user, size, demo, false, false)
	}
	pub fn show_rail(
		&mut self,
		ui: &mut egui::Ui,
		user: &User,
		size: f32,
		demo: bool,
	) -> egui::Response {
		self.user_avatar(ui, user, size, demo, true, false)
	}
	fn user_avatar(
		&mut self,
		ui: &mut egui::Ui,
		user: &User,
		size: f32,
		demo: bool,
		opens_profile: bool,
		hover_name: bool,
	) -> egui::Response {
		let (_, response) = ui.allocate_exact_size(
			egui::Vec2::splat(size),
			if opens_profile {
				egui::Sense::click()
			} else {
				egui::Sense::hover()
			},
		);
		let response = if hover_name {
			response.on_hover_text(&user.name)
		} else {
			response
		};
		let rect = ui
			.layout()
			.align_size_within_rect(egui::Vec2::splat(size), response.rect);
		self.paint_user(ui, user, size, rect, demo);
		response.widget_info(|| {
			if opens_profile {
				egui::WidgetInfo::labeled(
					egui::Role::Button,
					ui.is_enabled(),
					crate::i18n::translate_args("avatars-view-profile", &[("name", &user.name)]),
				)
			} else {
				egui::WidgetInfo::labeled(egui::Role::Image, ui.is_enabled(), &user.name)
			}
		});
		response
	}
}

/// Offline fixture artwork: a soft two-tone gradient with a highlight, sized like the GIF.
#[cfg(any(test, feature = "demo"))]
fn synthetic_gif(gif: &model::Gif) -> ColorImage {
	let seed = gif.id.bytes().fold(7usize, |acc, b| {
		acc.wrapping_mul(31).wrapping_add(b as usize)
	});
	let width = 256usize;
	let height = ((256.0 * gif.height as f32 / gif.width.max(1) as f32) as usize).clamp(64, 512);
	let hue = ((seed % 97) as f32 * 0.618_034) % 1.0;
	let a = egui::ecolor::Hsva::new(hue, 0.62, 0.78, 1.0).to_rgba_premultiplied();
	let b = egui::ecolor::Hsva::new((hue + 0.12) % 1.0, 0.58, 0.42, 1.0).to_rgba_premultiplied();
	let (cx, cy) = (
		0.3 + (seed % 5) as f32 * 0.1,
		0.35 + (seed % 3) as f32 * 0.12,
	);
	let mut image = ColorImage::filled([width, height], egui::Color32::BLACK);
	for y in 0..height {
		for x in 0..width {
			let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
			let t = ((u + v) * 0.5).clamp(0.0, 1.0);
			let mut rgb = [0.0f32; 3];
			for (i, channel) in rgb.iter_mut().enumerate() {
				*channel = a[i] * (1.0 - t) + b[i] * t;
			}
			let d = ((u - cx).powi(2) + ((v - cy) * height as f32 / width as f32).powi(2)).sqrt();
			let glow = (1.0 - d / 0.5).clamp(0.0, 1.0).powi(2) * 0.3;
			let band = (((u * 3.0 - v * 2.0) * std::f32::consts::PI).sin() * 0.5 + 0.5) * 0.06;
			image.pixels_mut()[y * width + x] = egui::Color32::from_rgb(
				((rgb[0] + glow + band) * 255.0).min(255.0) as u8,
				((rgb[1] + glow + band) * 255.0).min(255.0) as u8,
				((rgb[2] + glow + band) * 255.0).min(255.0) as u8,
			);
		}
	}
	image
}

#[cfg(test)]
mod tests {
	#[test]
	fn idle_artwork_expires_without_evicting_visible_images_and_reloads() {
		let ctx = egui::Context::default();
		let mut messaging = crate::MessagingUi::default();
		let avatars = &mut messaging.avatars;
		for key in ["visible", "hidden", "emoji-1", "emoji-2"] {
			avatars.request(key.into());
			avatars.take_requests();
			avatars.accept(
				&ctx,
				key.into(),
				Some(ColorImage::filled([64, 64], egui::Color32::WHITE)),
			);
		}
		let now = Instant::now();
		for (used, _) in avatars
			.textures
			.values_mut()
			.chain(avatars.emoji_textures.values_mut())
		{
			*used = now - IDLE_TEXTURES;
		}
		assert_eq!(avatars.next_release(), Some(now));
		assert_eq!(
			messaging.release_hidden_artwork(now - Duration::from_millis(1)),
			Some(now)
		);
		let avatars = &mut messaging.avatars;
		assert_eq!(avatars.textures.len() + avatars.emoji_textures.len(), 4);
		ctx.run_ui(Default::default(), |ui| {
			let visible = egui::Rect::from_min_size(ui.min_rect().min, egui::vec2(64.0, 64.0));
			assert!(avatars.paint(ui, "visible", visible, 0));
			let hidden = visible.translate(egui::vec2(100_000.0, 100_000.0));
			assert!(avatars.paint(ui, "hidden", hidden, 0));
		})
		.drop_without_applying_deltas();
		assert!(
			avatars
				.custom_image(&ctx, model::Id(1), 20.0, false)
				.is_some()
		);
		// The window stops rendering here. A logic-only wake must still retire the
		// unpainted textures and leave a deadline for the ones painted just before it hid.
		let next = messaging.release_hidden_artwork(now);
		let avatars = &mut messaging.avatars;
		assert!(avatars.texture_id("visible").is_some());
		assert!(avatars.texture_id("emoji-1").is_some());
		assert!(avatars.texture_id("hidden").is_none());
		assert!(avatars.texture_id("emoji-2").is_none());
		assert_eq!(avatars.bytes, 64 * 64 * 4);
		assert_eq!(avatars.emoji_bytes, 64 * 64 * 4);
		assert!(avatars.take_freed_bytes() >= 2 * 64 * 64 * 4);
		assert!(next.is_some_and(|at| at > now));
		avatars.request("hidden".into());
		assert_eq!(avatars.take_requests(), vec!["hidden"]);
		avatars.accept(
			&ctx,
			"hidden".into(),
			Some(ColorImage::filled([64, 64], egui::Color32::WHITE)),
		);
		assert!(avatars.texture_id("hidden").is_some());
	}

	#[test]
	fn cached_composer_artwork_refreshes_when_painted() {
		let ctx = egui::Context::default();
		let mut avatars = Avatars::default();
		avatars.request("emoji-1".into());
		avatars.accept(
			&ctx,
			"emoji-1".into(),
			Some(ColorImage::filled([64, 64], egui::Color32::WHITE)),
		);
		let mut layout = crate::composer_text::Layout::default();
		let mut text =
			"<:synthetic:1> [sticker](https://media.discordapp.net/stickers/2.gif)".to_owned();
		avatars.set_animation(true);
		avatars.request("anim:sticker-2-4".into());
		avatars.accept(
			&ctx,
			"anim:sticker-2-4".into(),
			Some(ColorImage::filled([64, 64], egui::Color32::WHITE)),
		);
		avatars.accept_animation(
			"anim:sticker-2-4".into(),
			vec![
				(
					Duration::from_millis(100),
					std::sync::Arc::new(ColorImage::filled([64, 64], egui::Color32::WHITE)),
				),
				(
					Duration::from_millis(100),
					std::sync::Arc::new(ColorImage::filled([64, 64], egui::Color32::BLACK)),
				),
			],
		);
		avatars.take_requests();
		let now = Instant::now();
		let played = now - IDLE_FRAMES;
		avatars
			.animations
			.get_mut("anim:sticker-2-4")
			.unwrap()
			.played = played;
		ctx.run_ui(Default::default(), |ui| {
			let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, width| {
				layout.galley(
					ui,
					buffer.as_str(),
					width,
					&[],
					&[],
					&[],
					false,
					&mut avatars,
					false,
				)
			};
			let edit = egui::TextEdit::multiline(&mut text)
				.layouter(&mut layouter)
				.show(ui);
			avatars.emoji_textures.get_mut("emoji-1").unwrap().0 = now - IDLE_TEXTURES;
			avatars.textures.get_mut("anim:sticker-2-4").unwrap().0 = now - IDLE_TEXTURES;
			layout.paint(ui, &edit, &mut avatars);
		})
		.drop_without_applying_deltas();
		assert_eq!(avatars.animations["anim:sticker-2-4"].played, played);
		avatars.release_idle(now);
		assert!(avatars.texture_id("emoji-1").is_some());
		assert!(avatars.texture_id("anim:sticker-2-4").is_some());
		assert!(!avatars.animations.contains_key("anim:sticker-2-4"));
		assert!(avatars.take_requests().is_empty());
	}

	#[test]
	fn clipped_composer_rebuilds_neither_refresh_nor_reload_artwork() {
		let ctx = egui::Context::default();
		let mut avatars = Avatars::default();
		for key in ["emoji-1", "embed:sticker-2-1"] {
			avatars.request(key.into());
			avatars.take_requests();
			avatars.accept(
				&ctx,
				key.into(),
				Some(ColorImage::filled([64, 64], egui::Color32::WHITE)),
			);
		}
		let now = Instant::now();
		for (used, _) in avatars
			.textures
			.values_mut()
			.chain(avatars.emoji_textures.values_mut())
		{
			*used = now - IDLE_TEXTURES;
		}
		let mut layout = crate::composer_text::Layout::default();
		let mut text =
			"<:synthetic:1> [sticker](https://cdn.discordapp.com/stickers/2.png)".to_owned();
		for _ in 0..3 {
			avatars.revision += 1; // Unrelated arrivals force the long draft to relayout.
			ctx.run_ui(Default::default(), |ui| {
				ui.set_clip_rect(egui::Rect::NOTHING);
				let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, width| {
					layout.galley(
						ui,
						buffer.as_str(),
						width,
						&[],
						&[],
						&[],
						false,
						&mut avatars,
						false,
					)
				};
				let edit = egui::TextEdit::multiline(&mut text)
					.layouter(&mut layouter)
					.show(ui);
				layout.paint(ui, &edit, &mut avatars);
			})
			.drop_without_applying_deltas();
			avatars.release_idle(now);
			assert_eq!(avatars.bytes + avatars.emoji_bytes, 0);
			assert!(
				avatars.take_requests().is_empty(),
				"clipped layout must not reload expired artwork"
			);
		}
		// A cached layout returning to the viewport must request the missing artwork.
		ctx.run_ui(Default::default(), |ui| {
			let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, width| {
				layout.galley(
					ui,
					buffer.as_str(),
					width,
					&[],
					&[],
					&[],
					false,
					&mut avatars,
					false,
				)
			};
			let edit = egui::TextEdit::multiline(&mut text)
				.layouter(&mut layouter)
				.show(ui);
			layout.paint(ui, &edit, &mut avatars);
		})
		.drop_without_applying_deltas();
		let mut requests = avatars.take_requests();
		requests.sort();
		assert_eq!(requests, ["embed:sticker-2-1", "emoji-1"]);
	}

	#[test]
	fn clipped_timeline_artwork_expires_without_reloading() {
		for (text, key) in [
			("<:synthetic:1>", "emoji-1".to_owned()),
			(
				"[sticker](https://cdn.discordapp.com/stickers/2.png)",
				"embed:sticker-2-1".to_owned(),
			),
			(
				"🙂",
				format!("emoji-unicode-{}-64", crate::emoji::lookup("🙂").unwrap()),
			),
		] {
			let ctx = egui::Context::default();
			let mut avatars = Avatars::default();
			avatars.request(key.clone());
			avatars.take_requests();
			avatars.accept(
				&ctx,
				key.clone(),
				Some(ColorImage::filled([64, 64], egui::Color32::WHITE)),
			);
			let now = Instant::now();
			for (used, _) in avatars
				.textures
				.values_mut()
				.chain(avatars.emoji_textures.values_mut())
			{
				*used = now - IDLE_TEXTURES;
			}
			for _ in 0..2 {
				ctx.run_ui(Default::default(), |ui| {
					crate::design::jumbo_emoji(ui);
					ui.set_clip_rect(egui::Rect::from_min_size(
						ui.min_rect().min,
						egui::vec2(100.0, 0.0),
					));
					ui.add_space(100.0);
					crate::markdown::Formatted::parse(text).show_with_images(
						ui,
						&mut None,
						&mut None,
						&[],
						None,
						&mut crate::profiles::ProfileSession::default(),
						(&mut avatars, false, &[]),
						crate::design::MessageCardSurface::Opaque,
					);
				})
				.drop_without_applying_deltas();
				avatars.release_idle(now);
				assert_eq!(avatars.bytes + avatars.emoji_bytes, 0);
				assert!(avatars.take_requests().is_empty());
			}
		}
	}

	#[test]
	#[ignore = "release idle-artwork workload; synthetic textures, no network or window"]
	fn idle_artwork_workload() {
		let ctx = egui::Context::default();
		let mut avatars = Avatars::default();
		for index in 0..932 {
			let key = if index < 512 {
				format!("avatar-{index}")
			} else {
				format!("emoji-{index}")
			};
			avatars.request(key.clone());
			avatars.accept(
				&ctx,
				key,
				Some(ColorImage::filled([64, 64], egui::Color32::WHITE)),
			);
		}
		assert_eq!(avatars.textures.len(), REQUESTS);
		assert_eq!(avatars.emoji_textures.len(), 0);
		let peak = avatars.bytes + avatars.emoji_bytes;
		avatars.release_idle(Instant::now() + Duration::from_secs(61));
		println!(
			"idle-artwork: peak_bytes={peak} settled_bytes={} textures={}",
			avatars.bytes + avatars.emoji_bytes,
			avatars.textures.len() + avatars.emoji_textures.len()
		);
	}

	#[test]
	fn animated_custom_emoji_play_with_gifs_and_fall_back_to_the_still() {
		let ctx = egui::Context::default();
		let id = model::Id(42);
		assert_eq!(
			animated_emoji_key(id, true).as_deref(),
			Some("anim:emoji-42")
		);
		assert_eq!(animated_emoji_key(id, false), None);
		assert_eq!(animated_emoji_key(model::Id(0), true), None);
		let mut images = Avatars::default();
		// Static emoji, and animated ones with GIF animation off, use the still artwork.
		for (still, animated, enabled) in [(41, false, true), (42, true, false)] {
			images.set_animation(enabled);
			let still = model::Id(still);
			assert!(
				images
					.custom_emoji(&ctx, still, animated, 20.0, false)
					.is_none()
			);
			assert_eq!(images.take_requests(), vec![format!("emoji-{still}")]);
		}
		images.accept(
			&ctx,
			"emoji-42".into(),
			Some(ColorImage::filled([64, 64], egui::Color32::WHITE)),
		);
		images.set_animation(true);
		// The cached still bridges the animated download without another still request.
		let still = images.texture_id("emoji-42");
		let image = images.custom_emoji(&ctx, id, true, 20.0, false).unwrap();
		let texture = |image: &egui::Image<'_>, ctx: &egui::Context| match image.source(ctx) {
			egui::ImageSource::Texture(texture) => Some(texture.id),
			_ => None,
		};
		assert_eq!(texture(&image, &ctx), still);
		assert_eq!(images.take_requests(), vec!["anim:emoji-42"]);
		images.accept(
			&ctx,
			"anim:emoji-42".into(),
			Some(ColorImage::filled([64, 64], egui::Color32::RED)),
		);
		images.accept_animation(
			"anim:emoji-42".into(),
			vec![
				(
					Duration::from_millis(100),
					std::sync::Arc::new(ColorImage::filled([64, 64], egui::Color32::RED)),
				),
				(
					Duration::from_millis(100),
					std::sync::Arc::new(ColorImage::filled([64, 64], egui::Color32::BLUE)),
				),
			],
		);
		assert!(images.animations.contains_key("anim:emoji-42"));
		let mut played = None;
		ctx.run_ui(
			egui::RawInput {
				focused: true,
				..Default::default()
			},
			|ui| {
				played = images
					.custom_emoji(ui.ctx(), id, true, 20.0, false)
					.and_then(|image| texture(&image, ui.ctx()));
			},
		)
		.drop_without_applying_deltas();
		let frames = images.animations["anim:emoji-42"]
			.texture
			.as_ref()
			.map(|t| t.id());
		assert!(played.is_some() && played == frames);
		assert!(images.take_requests().is_empty());
		// Frames evicted by the shared pool are fetched again while the emoji stays visible.
		images.animations.remove("anim:emoji-42");
		assert!(images.custom_emoji(&ctx, id, true, 20.0, false).is_some());
		assert_eq!(images.take_requests(), vec!["anim:emoji-42"]);

		// A failed animated download shows the still instead of retrying the GIF.
		let other = model::Id(43);
		assert!(
			images
				.custom_emoji(&ctx, other, true, 20.0, false)
				.is_none()
		);
		assert_eq!(images.take_requests(), vec!["anim:emoji-43"]);
		images.accept(&ctx, "anim:emoji-43".into(), None);
		assert!(
			images
				.custom_emoji(&ctx, other, true, 20.0, false)
				.is_none()
		);
		assert_eq!(images.take_requests(), vec!["emoji-43"]);

		// Demo artwork stays local.
		let mut demo = Avatars::default();
		demo.set_animation(true);
		assert!(
			demo.custom_emoji(&ctx, model::Id(9001), true, 20.0, true)
				.is_some()
		);
		assert!(demo.take_requests().is_empty());
	}

	#[test]
	fn stickers_obey_animation_preferences_and_demo_stays_offline() {
		let ctx = egui::Context::default();
		let sticker = model::Sticker {
			id: model::Id(7),
			name: "Synthetic wave".into(),
			description: String::new(),
			tags: String::new(),
			format_type: 2,
			guild_id: None,
			pack_id: None,
			available: true,
		};
		let mut images = super::Avatars::default();
		for (enabled, prefix) in [(false, "embed"), (true, "anim")] {
			images.set_animation(enabled);
			ctx.run_ui(Default::default(), |ui| {
				images.sticker_image(ui, &sticker, egui::Vec2::splat(160.0), false);
			})
			.drop_without_applying_deltas();
			assert_eq!(
				images.take_requests(),
				vec![format!("{prefix}:sticker-7-2")]
			);
			images.accept(&ctx, format!("{prefix}:sticker-7-2"), None);
			let output = ctx.run_ui(Default::default(), |ui| {
				images.sticker_image(ui, &sticker, egui::Vec2::splat(160.0), false);
			});
			assert!(
				!output
					.shapes
					.iter()
					.any(|shape| matches!(&shape.shape, egui::Shape::Text(_)))
			);
			output.drop_without_applying_deltas();
			assert!(images.take_requests().is_empty());
		}
		let mut demo = super::Avatars::default();
		ctx.run_ui(Default::default(), |ui| {
			demo.sticker_image(ui, &sticker, egui::Vec2::splat(160.0), true);
		})
		.drop_without_applying_deltas();
		assert!(demo.take_requests().is_empty());
		assert_eq!(demo.textures.len(), 1);
		assert_eq!(demo.bytes, 128 * 128 * 4);
	}
	use super::*;
	#[test]
	fn placeholder_paints_decoded_thumbhash_while_the_image_is_requested() {
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		let media = model::EmbedMedia {
			url: Some("https://cdn.discordapp.com/attachments/1/2/a.png".into()),
			width: 230,
			height: 320,
			placeholder: vec![
				0xd5, 0x07, 0x12, 0x1d, 0x04, 0x67, 0x87, 0x8f, 0x77, 0x57, 0x87, 0x48, 0x87, 0x87,
				0x97, 0x87, 0x58, 0x78, 0x90, 0x95, 0x08,
			],
			..Default::default()
		};
		let mut output = ctx.run_ui(Default::default(), |ui| {
			images.show_media(ui, &media, egui::vec2(320.0, 320.0), false, Surface::Inline);
		});
		output.textures_delta.clear();
		let key = "thumb:d507121d0467878f77578748878797875878909508";
		assert!(images.texture_id(key).is_some());
		assert_eq!(images.textures[key].1.resolution(), [23, 32]);
		// The real rendition is still requested; the placeholder only fills the wait.
		let requests = images.take_requests();
		assert!(
			requests
				.iter()
				.any(|request| request.starts_with("media:is:"))
		);
		assert!(!requests.iter().any(|request| request.starts_with("thumb:")));
		// Garbage never becomes a texture and is not retried every frame.
		let broken = model::EmbedMedia {
			placeholder: vec![0xff; 6],
			..media.clone()
		};
		for _ in 0..2 {
			let mut output = ctx.run_ui(Default::default(), |ui| {
				images.show_media(
					ui,
					&broken,
					egui::vec2(320.0, 320.0),
					false,
					Surface::Inline,
				);
			});
			output.textures_delta.clear();
		}
		assert_eq!(images.textures.len(), 1);
		assert!(images.attempts["thumb:ffffffffffff"].1);
	}
	#[test]
	fn avatars_and_server_icons_show_initials_only_without_or_after_failing_their_image() {
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		let hash = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
		let user = |id, avatar: Option<&str>| User {
			id: model::Id(id),
			name: "Synthetic Person".into(),
			avatar: avatar.map(Into::into),
			webhook: false,
			kind: Default::default(),
			discriminator: 0,
			username: None,
			primary_guild: None,
			cosmetics: None,
		};
		let (pictured, plain) = (user(1, Some(hash)), user(2, None));
		let guild = model::Guild {
			banner: None,
			default_message_notifications: None,
			stickers: None,
			emojis: None,
			id: model::Id(10),
			name: "Synthetic server".into(),
			icon: Some(hash.into()),
			premium_tier: None,
			premium_subscription_count: None,
			premium_progress_bar_enabled: None,
		};
		let initials = |images: &mut Avatars, paint: &dyn Fn(&mut Avatars, &mut egui::Ui)| {
			let output = ctx.run_ui(Default::default(), |ui| paint(images, ui));
			let painted = output
				.shapes
				.iter()
				.any(|shape| matches!(shape.shape, egui::Shape::Text(_)));
			output.drop_without_applying_deltas();
			painted
		};
		let person = |user: &User| {
			let user = user.clone();
			move |images: &mut Avatars, ui: &mut egui::Ui| {
				images.show_quiet(ui, &user, 32.0, false);
			}
		};
		let server = |images: &mut Avatars, ui: &mut egui::Ui| {
			images.show_guild_sized(ui, &guild, false, false, 48.0);
		};
		// While a picture downloads, custom or default, nothing claims a look it may not have.
		assert!(!initials(&mut images, &person(&pictured)));
		assert!(!initials(&mut images, &person(&plain)));
		assert!(!initials(&mut images, &server));
		let requests = images.take_requests();
		let default = plain.avatar_key();
		assert!(requests.contains(&pictured.avatar_key()));
		assert!(requests.contains(&default));
		assert!(requests.contains(&guild.icon_key().unwrap()));
		// Nothing else may repaint, so the host is woken when the requests would stall.
		assert!(
			images
				.next_release()
				.is_some_and(|at| at <= Instant::now() + STALLED)
		);
		// A failed download, even while it is retried, falls back to initials.
		for key in requests.into_iter().filter(|key| *key != default) {
			images.accept(&ctx, key, None);
		}
		images
			.attempts
			.values_mut()
			.for_each(|(at, _)| *at -= RETRY + Duration::from_secs(1));
		assert!(initials(&mut images, &person(&pictured)));
		assert!(initials(&mut images, &server));
		assert!(!images.take_requests().is_empty());
		assert!(initials(&mut images, &person(&pictured)));
		// A load that is never answered stops counting as loading; a late answer still shows.
		assert!(!initials(&mut images, &person(&plain)));
		images.attempts.get_mut(&default).unwrap().0 -= STALLED;
		assert!(initials(&mut images, &person(&plain)));
		images.accept(
			&ctx,
			default,
			Some(ColorImage::filled([32, 32], egui::Color32::WHITE)),
		);
		assert!(!initials(&mut images, &person(&plain)));
		// With every load slot held by an unanswered request, a new picture is never requested,
		// so it shows initials instead of waiting forever.
		for index in 0..ATTEMPTS - images.attempts.len() {
			images
				.attempts
				.insert(format!("stranded:{index}"), (Instant::now(), false));
		}
		let newcomer = user(3, Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"));
		assert!(initials(&mut images, &person(&newcomer)));
		assert!(!images.take_requests().contains(&newcomer.avatar_key()));
	}
	#[test]
	fn large_still_avatars_request_a_picture_that_covers_their_pixels() {
		let user = |avatar: &str| User {
			id: model::Id(1),
			name: "Synthetic Person".into(),
			avatar: Some(avatar.into()),
			webhook: false,
			kind: Default::default(),
			discriminator: 0,
			username: None,
			primary_guild: None,
			cosmetics: None,
		};
		// The edge of the extra picture requested after the usual 128 px one is already loaded.
		let requested = |user: &User, points: f32, scale: f32| {
			let ctx = egui::Context::default();
			ctx.set_pixels_per_point(scale);
			let mut images = Avatars::default();
			let key = user.avatar_key();
			images.request(key.clone());
			images.take_requests();
			images.accept(
				&ctx,
				key.clone(),
				Some(ColorImage::filled([128, 128], egui::Color32::WHITE)),
			);
			ctx.run_ui(Default::default(), |ui| {
				images.show(ui, user, points, false);
			})
			.drop_without_applying_deltas();
			let requests = images.take_requests();
			assert!(requests.len() <= 1, "{requests:?}");
			requests.first().map(|request| {
				let edge = request.strip_suffix(&key).expect("rendition of the avatar");
				edge.trim_end_matches('-')
					.rsplit('-')
					.next()
					.and_then(|edge| edge.parse::<u32>().ok())
					.expect("rendition names its edge")
			})
		};
		let still = user("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
		// 128 px is enough for an 80 pt card on a standard display.
		assert_eq!(requested(&still, 80.0, 1.0), None);
		// On a 2x display the same card spans 160 px, which 128 px would only stretch.
		let edge = requested(&still, 80.0, 2.0).expect("a sharper picture is requested");
		assert!(edge.is_power_of_two() && edge >= 160, "{edge}");
		// The request stays within what embeds already load.
		let huge = requested(&still, 120.0, 5.0).expect("a sharper picture is requested");
		assert!(huge <= EMBED_EDGE, "{huge}");
		// Animated avatars keep the usual picture, which fits their frame budget.
		assert_eq!(
			requested(&user("a_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), 80.0, 2.0),
			None
		);
	}

	#[test]
	fn sharp_avatar_loads_within_its_edge_and_is_requested_once() {
		let ctx = egui::Context::default();
		ctx.set_pixels_per_point(2.0);
		let mut images = Avatars::default();
		let user = User {
			id: model::Id(1),
			name: "Synthetic Person".into(),
			avatar: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
			webhook: false,
			kind: Default::default(),
			discriminator: 0,
			username: None,
			primary_guild: None,
			cosmetics: None,
		};
		let key = user.avatar_key();
		let sharp = sharp_key(&key, 256);
		let draw = |images: &mut Avatars| {
			ctx.run_ui(Default::default(), |ui| {
				images.show(ui, &user, 80.0, false);
			})
			.drop_without_applying_deltas();
			images.take_requests()
		};
		// The usual picture is asked for first, and only once.
		assert_eq!(draw(&mut images), std::slice::from_ref(&key));
		assert!(draw(&mut images).is_empty());
		let image = |edge| Some(ColorImage::filled([edge, edge], egui::Color32::WHITE));
		images.accept(&ctx, key, image(128));
		// Once it has loaded, the sharper picture is asked for, and only once.
		assert_eq!(draw(&mut images), std::slice::from_ref(&sharp));
		assert!(draw(&mut images).is_empty());
		// An answer larger than the edge asked for is refused.
		images.accept(&ctx, sharp.clone(), image(257));
		assert!(!images.textures.contains_key(&sharp));
		// Even after the retry cooldown, an open card does not ask again for a failed picture.
		images.attempts.clear();
		assert!(draw(&mut images).is_empty());
		// Closing the card for a single frame is enough for opening it again to retry.
		images.take_requests();
		assert_eq!(draw(&mut images), std::slice::from_ref(&sharp));
		images.accept(&ctx, sharp.clone(), image(256));
		assert!(images.textures.contains_key(&sharp));
		// Its source is kept, so small views can still shrink it from the sharper picture.
		assert!(images.sources.contains_key(&sharp));
		assert!(draw(&mut images).is_empty());

		// A sharper load that fails after the card closed does not hold it: reopening retries.
		let mut images = Avatars::default();
		assert_eq!(draw(&mut images), [user.avatar_key()]);
		images.accept(&ctx, user.avatar_key(), image(128));
		assert_eq!(draw(&mut images), std::slice::from_ref(&sharp));
		images.take_requests();
		images.accept(&ctx, sharp.clone(), image(257));
		images.attempts.clear();
		assert_eq!(draw(&mut images), std::slice::from_ref(&sharp));
	}

	#[test]
	fn favorited_attachment_gif_plays_from_the_embeds_signed_link() {
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		images.set_animation(true);
		let unsigned = "https://cdn.discordapp.com/attachments/1/2/synthetic.gif";
		let signed = format!("{unsigned}?ex=1&is=2&hm=3");
		// Saved favorites keep the address without its expiring signature.
		let gif = model::Gif {
			id: "favorite".into(),
			title: String::new(),
			url: unsigned.into(),
			preview: unsigned.into(),
			width: 720,
			height: 578,
		};
		let embed = model::Embed {
			kind: "image".into(),
			thumbnail: Some(model::EmbedMedia {
				url: Some(signed.clone()),
				proxy_url: Some(signed.replace("cdn.discordapp.com", "media.discordapp.net")),
				width: 720,
				height: 578,
				..Default::default()
			}),
			..Default::default()
		};
		ctx.run_ui(Default::default(), |ui| {
			images.show_gif_embed(ui, &embed, Some(&gif), egui::vec2(320.0, 320.0), false);
		})
		.drop_without_applying_deltas();
		let requests = images.take_requests();
		assert!(!requests.is_empty());
		assert!(
			requests.iter().all(|key| key.contains("hm=3")),
			"{requests:?}"
		);
	}

	#[test]
	fn gif_picker_requests_animation_advances_frames_and_respects_setting() {
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		images.set_animation(true);
		let gif = model::Gif {
			id: "test".into(),
			title: "Synthetic".into(),
			url: "https://static.klipy.com/synthetic/test.gif".into(),
			preview: "https://static.klipy.com/synthetic/preview.gif".into(),
			width: 2,
			height: 2,
		};
		let embed = model::Embed {
			kind: "gifv".into(),
			thumbnail: Some(model::EmbedMedia {
				url: Some(gif.preview.clone()),
				width: 2,
				height: 2,
				..Default::default()
			}),
			..Default::default()
		};
		let mut output = ctx.run_ui(Default::default(), |ui| {
			images.show_gif_embed(ui, &embed, Some(&gif), egui::vec2(320.0, 320.0), false);
		});
		output.textures_delta.clear();
		assert!(images.gif_texture(&ctx, &gif, false, false).is_none());
		let key = images.take_requests().pop().unwrap();
		assert_eq!(key, format!("anim:{}", gif.preview));
		let first = ColorImage::filled([2, 2], egui::Color32::RED);
		images.accept(&ctx, key.clone(), Some(first.clone()));
		images.accept_animation(
			key.clone(),
			vec![
				(Duration::from_secs(1), std::sync::Arc::new(first)),
				(
					Duration::from_secs(1),
					std::sync::Arc::new(ColorImage::filled([2, 2], egui::Color32::BLUE)),
				),
			],
		);
		images.animations.get_mut(&key).unwrap().started =
			Instant::now() - Duration::from_millis(1500);
		let mut output = ctx.run_ui(
			egui::RawInput {
				focused: true,
				..Default::default()
			},
			|_ui| {
				assert!(images.gif_texture(&ctx, &gif, false, false).is_some());
			},
		);
		output.textures_delta.clear();
		assert_eq!(images.animations[&key].frame, 1);
		// A different source frame cannot upload again before the existing deadline.
		let animation = images.animations.get_mut(&key).unwrap();
		animation.started = Instant::now();
		animation.next_upload = Instant::now() + ANIMATION_INTERVAL;
		let deadline = animation.next_upload;
		images.gif_texture(&ctx, &gif, false, false);
		assert_eq!(images.animations[&key].frame, 1);
		assert_eq!(images.animations[&key].next_upload, deadline);
		images.set_animation(false);
		assert!(images.animations.is_empty());
		assert!(images.gif_texture(&ctx, &gif, false, false).is_none());
		assert_eq!(images.take_requests(), vec![format!("gif:{}", gif.preview)]);
	}

	#[test]
	fn media_keys_preserve_signed_queries_and_rendition_dimensions() {
		let source = "https://cdn.discordapp.com/attachments/1/2/a.png?ex=abc&is=def&hm=a%2fb%2Bc+d&width=99&%68eight=88&width=1&tag=x&tag=y&empty=&quality=lossless";
		let media = model::EmbedMedia {
			url: Some(source.into()),
			width: 4096,
			height: 1024,
			..Default::default()
		};
		let canonical = "https://cdn.discordapp.com/attachments/1/2/a.png?ex=abc&is=def&hm=a%2Fb%2Bc+d&tag=x&tag=y&empty=";
		let keys = media_requests(&media, false, Surface::Viewer);
		assert_eq!(keys, [format!("media:vs:128x32:{canonical}")]);
		assert_eq!(
			media_requests(&media, false, Surface::Inline),
			[format!("media:is:128x32:{canonical}")]
		);
		let renewed = model::EmbedMedia {
			url: Some(source.replace("ex=abc", "ex=renewed")),
			..media.clone()
		};
		assert_ne!(keys, media_requests(&renewed, false, Surface::Viewer));
		for (width, height) in [(0, 1024), (4096, 0)] {
			let unknown = model::EmbedMedia {
				width,
				height,
				..media.clone()
			};
			// Unknown dimensions request the largest rendition instead of a thumbnail.
			assert_eq!(
				media_requests(&unknown, false, Surface::Viewer),
				[format!("media:vs:e4096:{canonical}")]
			);
		}
		let small = model::EmbedMedia {
			width: 64,
			height: 32,
			..media
		};
		assert_eq!(
			media_requests(&small, false, Surface::Viewer),
			[format!("media:vs:64x32:{canonical}")]
		);

		{
			let original = "https://media.tenor.com/synthetic/clip.gif";
			let proxy = "https://media.discordapp.net/attachments/1/2/clip.WeBp?hm=signed";
			let mut media = model::EmbedMedia {
				url: Some(original.into()),
				proxy_url: Some(proxy.into()),
				width: 1024,
				height: 512,
				..Default::default()
			};
			assert_eq!(
				media_requests(&media, true, Surface::Viewer),
				[format!("media:va:128x64:{original}")]
			);
			// With Animate GIFs off the viewer keeps the proxy still and, because it was
			// opened, also asks for the original to play over it.
			assert_eq!(
				media_requests(&media, false, Surface::Viewer),
				[
					format!("media:vs:128x64:{proxy}"),
					format!("media:va:128x64:{original}")
				]
			);
			// A non-provider original never overrides the service proxy.
			media.url = Some("https://example.test/clip.gif".into());
			assert_eq!(
				media_requests(&media, true, Surface::Viewer),
				[format!("media:va:128x64:{proxy}")]
			);
			media.proxy_url = Some(proxy.replace(".WeBp", ".GIF"));
			assert_eq!(
				media_requests(&media, true, Surface::Viewer),
				[format!(
					"media:va:128x64:{}",
					media.proxy_url.as_deref().unwrap()
				)]
			);
			// Unsupported source URLs never enqueue work, including bad credentials and syntax.
			media.proxy_url =
				Some("https://user:pass@media.discordapp.net/attachments/1/2/a.png".into());
			assert!(media_requests(&media, false, Surface::Inline).is_empty());
			media.proxy_url = Some("not a URL".into());
			assert!(media_requests(&media, false, Surface::Inline).is_empty());
			let prefix = "https://media.discordapp.net/attachments/1/2/";
			media.proxy_url = Some(format!("{prefix}{}", "a".repeat(2048 - prefix.len())));
			let bound = 2048 + "media:is:4096x4096:".len();
			media.width = 0;
			assert!(media_requests(&media, false, Surface::Inline)[0].len() <= bound);
			media.width = 1024;
			assert!(media_requests(&media, false, Surface::Inline)[0].len() <= bound);
			media.proxy_url.as_mut().unwrap().push('a');
			assert!(media_requests(&media, false, Surface::Viewer).is_empty());
			media.url = None;
			media.proxy_url = None;
			assert!(media_requests(&media, true, Surface::Viewer).is_empty());
		}
	}

	fn media_requests(media: &model::EmbedMedia, animate: bool, surface: Surface) -> Vec<String> {
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		images.set_animation(animate);
		let mut frame = || {
			ctx.run_ui(Default::default(), |ui| {
				images.show_media(ui, media, egui::vec2(100.0, 80.0), false, surface);
			})
			.drop_without_applying_deltas();
			images.take_requests()
		};
		let requests = frame();
		assert!(
			frame().is_empty(),
			"Pending media must not be requested again"
		);
		requests
	}

	#[test]
	fn media_viewer_uses_cached_thumbnail_until_large_pixels_arrive() {
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		let media = model::EmbedMedia {
			url: Some("https://cdn.discordapp.com/attachments/1/2/a.png?hm=signed".into()),
			width: 4096,
			height: 2048,
			..Default::default()
		};
		let frame = |images: &mut Avatars, surface: Surface, size: egui::Vec2| {
			let mut quality = None;
			let output = ctx.run_ui(Default::default(), |ui| {
				quality = Some(images.show_media(ui, &media, size, false, surface).quality);
			});
			(output, quality)
		};
		let (output, quality) = frame(&mut images, Surface::Inline, egui::vec2(40.0, 40.0));
		output.drop_without_applying_deltas();
		assert_eq!(quality, Some(Quality::Placeholder { failed: false }));
		let chat = images.take_requests();
		assert_eq!(
			chat,
			[format!("media:is:64x32:{}", media.url.as_ref().unwrap())]
		);
		images.accept(
			&ctx,
			chat[0].clone(),
			Some(ColorImage::filled([2, 1], egui::Color32::WHITE)),
		);
		let chat_texture = images.texture_id(&chat[0]).unwrap();
		let (output, quality) = frame(&mut images, Surface::Viewer, egui::vec2(100.0, 80.0));
		assert_eq!(quality, Some(Quality::Upgrading));
		assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
			egui::Shape::Rect(rect) if rect.fill_texture_id() == chat_texture)));
		output.drop_without_applying_deltas();
		let viewer = images.take_requests();
		assert_eq!(
			viewer,
			[format!("media:vs:128x64:{}", media.url.as_ref().unwrap())]
		);
		images.accept(
			&ctx,
			viewer[0].clone(),
			Some(ColorImage::filled([4, 2], egui::Color32::WHITE)),
		);
		let texture = images.texture_id(&viewer[0]).unwrap();
		let (output, quality) = frame(&mut images, Surface::Viewer, egui::vec2(100.0, 80.0));
		assert_eq!(quality, Some(Quality::Full));
		assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
			egui::Shape::Rect(rect) if rect.fill_texture_id() == texture)));
		output.drop_without_applying_deltas();
		assert!(images.take_requests().is_empty());
		assert!(images.textures.is_empty());
		assert_eq!(images.media.bytes(), (2 + 8) * 4);
	}

	#[test]
	fn webp_attachment_is_known_to_animate_only_once_its_frames_arrive() {
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		images.set_animation(true);
		let media = model::EmbedMedia {
			url: Some("https://cdn.discordapp.com/attachments/1/2/clip.webp?hm=signed".into()),
			width: 64,
			height: 32,
			..Default::default()
		};
		assert!(!images.media_animates(&media), "nothing decoded yet");
		ctx.run_ui(Default::default(), |ui| {
			images.show_media(ui, &media, egui::vec2(64.0, 32.0), false, Surface::Inline);
		})
		.drop_without_applying_deltas();
		let key = images.take_requests().pop().expect("webp frame request");
		assert!(key.contains(":ia:"), "the webp is asked to animate: {key}");
		images.accept(
			&ctx,
			key.clone(),
			Some(ColorImage::filled([2, 1], egui::Color32::WHITE)),
		);
		let frame = |color| std::sync::Arc::new(ColorImage::filled([2, 1], color));
		images.accept_animation(
			key,
			vec![
				(Duration::from_secs(1), frame(egui::Color32::RED)),
				(Duration::from_secs(1), frame(egui::Color32::BLUE)),
			],
		);
		assert!(
			images.media_animates(&media),
			"two decoded frames make it a clip"
		);
		let gif = crate::embeds::gif_for_media(&media, None, images.media_animates(&media))
			.expect("an animated webp attachment can be favorited");
		assert_eq!(gif.preview, media.url.clone().unwrap());
		let still = model::EmbedMedia {
			url: Some("https://cdn.discordapp.com/attachments/1/2/photo.webp".into()),
			width: 64,
			height: 32,
			..Default::default()
		};
		assert!(
			!images.media_animates(&still),
			"a static webp keeps its still"
		);
		assert!(crate::embeds::gif_for_media(&still, None, false).is_none());
	}

	#[test]
	fn inline_gif_frames_release_when_unplayed_and_reload_once_playable() {
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		images.set_animation(true);
		let media = model::EmbedMedia {
			url: Some("https://cdn.discordapp.com/attachments/1/2/a.gif?hm=signed".into()),
			width: 64,
			height: 32,
			..Default::default()
		};
		let paint = |images: &mut Avatars, focused: bool| {
			ctx.run_ui(
				egui::RawInput {
					focused,
					..Default::default()
				},
				|ui| {
					images.show_media(ui, &media, egui::vec2(64.0, 32.0), false, Surface::Inline);
				},
			)
			.drop_without_applying_deltas();
		};
		let deliver = |images: &mut Avatars, key: &str| {
			let frame = |color| std::sync::Arc::new(ColorImage::filled([2, 1], color));
			images.accept(
				&ctx,
				key.to_owned(),
				Some(ColorImage::filled([2, 1], egui::Color32::RED)),
			);
			images.accept_animation(
				key.to_owned(),
				vec![
					(Duration::from_secs(1), frame(egui::Color32::RED)),
					(Duration::from_secs(1), frame(egui::Color32::BLUE)),
				],
			);
		};
		paint(&mut images, true);
		let key = images.take_requests().pop().unwrap();
		let rendition = media::Rendition::parse(&key).unwrap();
		deliver(&mut images, &key);
		assert!(images.media.animation(&rendition).is_some());
		let playing = images.media.bytes();
		images.release_idle(Instant::now());
		assert!(
			images.media.animation(&rendition).is_some(),
			"Recently played frames stay"
		);
		assert!(images.next_release().is_some());
		// Still on screen, but an unfocused window paints without playing it.
		paint(&mut images, false);
		images.release_idle(Instant::now() + IDLE_FRAMES);
		assert!(images.media.animation(&rendition).is_none());
		assert!(images.media.bytes() < playing);
		assert!(images.texture_id(&key).is_some(), "The still is kept");
		assert!(
			images.next_release().is_some(),
			"The still has its own expiry"
		);
		paint(&mut images, false);
		assert!(
			images.take_requests().is_empty(),
			"Frames are not decoded again while they cannot play"
		);
		// Focus (or scrolling back) shows the still and asks the disk cache for frames again.
		paint(&mut images, true);
		assert_eq!(images.take_requests(), vec![key.clone()]);
		deliver(&mut images, &key);
		assert!(images.media.animation(&rendition).is_some());

		// Animate GIFs off: the proxy still shows, and hovering plays the original over it.
		images.set_animation(false);
		let gif = model::EmbedMedia {
			url: Some("https://cdn.discordapp.com/attachments/1/3/b.gif?hm=signed".into()),
			proxy_url: Some("https://media.discordapp.net/attachments/1/3/b.gif?hm=signed".into()),
			width: 64,
			height: 32,
			..Default::default()
		};
		let rect = std::cell::Cell::new(egui::Rect::NOTHING);
		let hover = |images: &mut Avatars, at: Option<egui::Pos2>, focused: bool| {
			ctx.run_ui(
				egui::RawInput {
					focused,
					events: at.map(egui::Event::PointerMoved).into_iter().collect(),
					..Default::default()
				},
				|ui| {
					// Paint-only passes, so playback is visible as an active animation.
					images.begin_pass(ui.ctx().cumulative_pass_nr(), true);
					rect.set(
						images
							.show_media(ui, &gif, egui::vec2(64.0, 32.0), false, Surface::Inline)
							.response
							.rect,
					);
				},
			)
			.drop_without_applying_deltas();
		};
		let away = Some(egui::pos2(500.0, 500.0));
		hover(&mut images, away, true);
		let still = images.take_requests().pop().unwrap();
		assert!(still.starts_with("media:is:") && still.contains("media.discordapp.net"));
		assert!(!images.wants_animation(&still));
		images.accept(
			&ctx,
			still.clone(),
			Some(ColorImage::filled([2, 1], egui::Color32::GREEN)),
		);
		hover(&mut images, Some(rect.get().center()), false);
		assert!(
			images.take_requests().is_empty(),
			"An unfocused window does not play on hover"
		);
		hover(&mut images, Some(rect.get().center()), true);
		let moving = images.take_requests().pop().unwrap();
		assert!(moving.starts_with("media:ia:") && moving.contains("cdn.discordapp.com"));
		assert!(images.wants_animation(&moving));
		deliver(&mut images, &moving);
		let moving_rendition = media::Rendition::parse(&moving).unwrap();
		assert!(images.media.animation(&moving_rendition).is_some());
		// The first hovered pass uploads the frame; from the next one it plays in place.
		for _ in 0..2 {
			hover(&mut images, Some(rect.get().center()), true);
		}
		assert!(images.has_active_animations(), "The hovered GIF plays");
		// Moving away shows the still again; unplayed frames are freed and the still stays.
		for _ in 0..3 {
			hover(&mut images, away, true);
			assert!(images.take_requests().is_empty());
		}
		assert!(!images.has_active_animations());
		images.release_idle(Instant::now() + IDLE_FRAMES);
		assert!(images.media.animation(&moving_rendition).is_none());
		assert!(images.texture_id(&still).is_some());
	}

	#[test]
	fn hover_only_avatar_frames_load_on_hover_and_release_when_idle() {
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		images.set_animation(true);
		let key = "123-a_0123456789abcdef0123456789abcdef".to_owned();
		let rect = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(32.0, 32.0));
		let paint = |images: &mut Avatars, hovered: bool| {
			ctx.run_ui(
				egui::RawInput {
					focused: true,
					events: vec![egui::Event::PointerMoved(if hovered {
						rect.center()
					} else {
						egui::pos2(500.0, 500.0)
					})],
					..Default::default()
				},
				|ui| {
					images.paint(ui, &key, rect, 4);
				},
			)
			.drop_without_applying_deltas();
		};
		let deliver = |images: &mut Avatars| {
			let frame = |color| std::sync::Arc::new(ColorImage::filled([2, 2], color));
			images.accept(
				&ctx,
				key.clone(),
				Some(ColorImage::filled([2, 2], egui::Color32::RED)),
			);
			images.accept_animation(
				key.clone(),
				vec![
					(Duration::from_secs(1), frame(egui::Color32::RED)),
					(Duration::from_secs(1), frame(egui::Color32::BLUE)),
				],
			);
		};
		paint(&mut images, false);
		assert_eq!(images.take_requests(), vec![key.clone()]);
		assert!(
			!images.wants_animation(&key),
			"Un-hovered avatar requests still-only decode"
		);
		images.accept(
			&ctx,
			key.clone(),
			Some(ColorImage::filled([2, 2], egui::Color32::RED)),
		);
		images.defer_animation(key.clone());
		assert!(
			images.animations.is_empty(),
			"An avatar that is not hovered keeps only its still"
		);
		assert!(images.texture_id(&key).is_some());
		paint(&mut images, false);
		assert!(
			images.take_requests().is_empty(),
			"Deferred frames are not decoded again until they would play"
		);
		paint(&mut images, true);
		assert!(images.wants_animation(&key));
		assert_eq!(images.take_requests(), vec![key.clone()]);
		deliver(&mut images);
		assert!(images.animations.contains_key(&key));
		images.release_idle(Instant::now() + IDLE_FRAMES);
		assert!(images.animations.is_empty());
		paint(&mut images, false);
		assert!(images.take_requests().is_empty());
	}

	#[test]
	fn offscreen_pending_inline_requests_cancel_and_reload_when_visible() {
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		images.set_animation(true);
		let media = model::EmbedMedia {
			url: Some(
				"https://cdn.discordapp.com/attachments/1/2/fast-scroll.gif?hm=signed".into(),
			),
			width: 64,
			height: 32,
			..Default::default()
		};
		let paint = |images: &mut Avatars, visible: bool| {
			ctx.run_ui(
				egui::RawInput {
					focused: true,
					..Default::default()
				},
				|ui| {
					if !visible {
						ui.set_clip_rect(egui::Rect::NOTHING);
					}
					images.show_media(ui, &media, egui::vec2(64.0, 32.0), false, Surface::Inline);
				},
			)
			.drop_without_applying_deltas();
		};
		paint(&mut images, true);
		let key = images.take_requests().pop().expect("inline media request");
		assert!(images.take_cancelled_requests().is_empty());
		// Survives two off-screen frames and cancels on the third without marking it failed.
		for _ in 0..2 {
			paint(&mut images, false);
			assert!(images.take_requests().is_empty());
			assert!(images.take_cancelled_requests().is_empty());
		}
		paint(&mut images, false);
		assert!(images.take_requests().is_empty());
		assert_eq!(images.take_cancelled_requests(), vec![key.clone()]);
		images.cancel_pending(&key);
		// Returning to the viewport re-requests the cancelled item cleanly.
		paint(&mut images, true);
		assert_eq!(images.take_requests(), vec![key]);
	}

	#[test]
	fn banner_initial_load_survives_unhover_while_cached_banner_gates_frames_on_play() {
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		images.set_animation(true);
		let key = "banner-123-a_0123456789abcdef0123456789abcdef".to_owned();
		let paint = |images: &mut Avatars, hovered: bool| {
			ctx.run_ui(
				egui::RawInput {
					focused: true,
					..Default::default()
				},
				|ui| {
					let _ = images.guild_banner(
						ui.ctx(),
						key.clone(),
						hovered,
						egui::Color32::GRAY,
						false,
					);
				},
			)
			.drop_without_applying_deltas();
		};
		// Hovering starts initial load with viewport tracking.
		paint(&mut images, true);
		assert_eq!(images.take_requests(), vec![key.clone()]);
		// Leaving hover while still visible must not cancel the initial still load.
		for _ in 0..4 {
			paint(&mut images, false);
			assert!(images.take_requests().is_empty());
			assert!(images.take_cancelled_requests().is_empty());
		}
		// Once the still is cached and deferred, unhovered paints do not request frames.
		images.accept(
			&ctx,
			key.clone(),
			Some(ColorImage::filled([8, 4], egui::Color32::BLUE)),
		);
		images.defer_animation(key.clone());
		paint(&mut images, false);
		assert!(images.take_requests().is_empty());
		// Hovering queues animation frames; leaving hover for 3 frames cancels the frame decode.
		paint(&mut images, true);
		assert_eq!(images.take_requests(), vec![key.clone()]);
		assert!(images.wants_animation(&key));
		for _ in 0..2 {
			paint(&mut images, false);
			assert!(images.take_requests().is_empty());
			assert!(images.take_cancelled_requests().is_empty());
		}
		paint(&mut images, false);
		assert!(images.take_requests().is_empty());
		assert_eq!(images.take_cancelled_requests(), vec![key]);
	}

	#[test]
	fn animated_profile_avatar_and_banner_viewer_requests_anim_and_plays() {
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		images.set_animation(true);
		let avatar_media = model::EmbedMedia {
			url: Some("https://cdn.discordapp.com/avatars/123/a_0123456789abcdef0123456789abcdef.gif?size=2048".into()),
			width: 2048,
			height: 2048,
			..Default::default()
		};
		let mut rect = egui::Rect::NOTHING;
		ctx.run_ui(Default::default(), |ui| {
			rect = images
				.show_media(
					ui,
					&avatar_media,
					egui::vec2(100.0, 80.0),
					false,
					Surface::Viewer,
				)
				.response
				.rect;
		})
		.drop_without_applying_deltas();
		let keys = images.take_requests();
		assert_eq!(
			keys,
			vec![
				"media:va:128x128:https://cdn.discordapp.com/avatars/123/a_0123456789abcdef0123456789abcdef.gif"
			]
		);
		let key = keys[0].clone();
		let rendition = media::Rendition::parse(&key).unwrap();
		let first = ColorImage::filled([2, 2], egui::Color32::RED);
		images.accept(&ctx, key.clone(), Some(first.clone()));
		images.accept_animation(
			key.clone(),
			vec![
				(Duration::from_secs(1), std::sync::Arc::new(first)),
				(
					Duration::from_secs(1),
					std::sync::Arc::new(ColorImage::filled([2, 2], egui::Color32::BLUE)),
				),
			],
		);
		images.media.animation(&rendition).unwrap().started =
			Instant::now() - Duration::from_millis(1500);
		ctx.run_ui(
			egui::RawInput {
				focused: true,
				events: vec![egui::Event::PointerMoved(rect.center())],
				..Default::default()
			},
			|ui| {
				images.show_media(
					ui,
					&avatar_media,
					egui::vec2(100.0, 80.0),
					false,
					Surface::Viewer,
				);
			},
		)
		.drop_without_applying_deltas();
		assert_eq!(images.media.animation(&rendition).unwrap().frame, 1);
	}

	#[test]
	fn gifv_falls_back_to_its_poster_when_the_clip_cannot_decode() {
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		images.set_animation(true);
		let poster = "https://media.discordapp.net/external/synthetic-proxy-hash/https/static.klipy.com/poster.png";
		let embed = model::Embed {
			kind: "gifv".into(),
			thumbnail: Some(model::EmbedMedia {
				url: Some(poster.into()),
				width: 64,
				height: 32,
				..Default::default()
			}),
			video: Some(model::EmbedMedia {
				url: Some("https://static.klipy.com/clip.mp4".into()),
				width: 64,
				height: 32,
				..Default::default()
			}),
			..Default::default()
		};
		let frame = |images: &mut Avatars| {
			ctx.run_ui(Default::default(), |ui| {
				images.show_gif_embed(ui, &embed, None, egui::vec2(320.0, 320.0), false);
			})
			.drop_without_applying_deltas();
			images.take_requests()
		};
		let clip = frame(&mut images);
		assert_eq!(
			clip,
			["media:ia:64x32:https://static.klipy.com/clip.mp4".to_owned()]
		);
		images.accept(&ctx, clip[0].clone(), None);
		let fallback = frame(&mut images);
		assert_eq!(fallback, [format!("media:is:64x32:{poster}")]);
		// The rejected clip is never requested again.
		assert!(!frame(&mut images).iter().any(|key| key.ends_with(".mp4")));

		// Animate GIFs off: the poster shows, and the clip plays only while hovered.
		let mut images = Avatars::default();
		images.set_animation(false);
		let at = |images: &mut Avatars, pointer: egui::Pos2| {
			ctx.run_ui(
				egui::RawInput {
					events: vec![egui::Event::PointerMoved(pointer)],
					..Default::default()
				},
				|ui| {
					images.show_gif_embed(ui, &embed, None, egui::vec2(320.0, 320.0), false);
				},
			)
			.drop_without_applying_deltas();
			images.take_requests()
		};
		assert_eq!(
			at(&mut images, egui::pos2(900.0, 900.0)),
			[format!("media:is:64x32:{poster}")]
		);
		assert_eq!(
			at(&mut images, egui::pos2(20.0, 20.0)),
			["media:ia:64x32:https://static.klipy.com/clip.mp4".to_owned()]
		);
	}

	#[test]
	fn posterless_gifv_keeps_the_opening_frame_after_animation_is_rejected() {
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		images.set_animation(true);
		let embed = model::Embed {
			kind: "gifv".into(),
			video: Some(model::EmbedMedia {
				url: Some("https://media.tenor.com/synthetic/clip.mp4".into()),
				width: 64,
				height: 32,
				..Default::default()
			}),
			..Default::default()
		};
		let frame = |images: &mut Avatars| {
			ctx.run_ui(Default::default(), |ui| {
				images.show_gif_embed(ui, &embed, None, egui::vec2(320.0, 320.0), false);
			})
		};
		frame(&mut images).drop_without_applying_deltas();
		let requests = images.take_requests();
		assert_eq!(
			requests,
			["media:ia:64x32:https://media.tenor.com/synthetic/clip.mp4"]
		);
		let key = requests[0].clone();
		let first = ColorImage::filled([2, 1], egui::Color32::RED);
		images.accept(&ctx, key.clone(), Some(first.clone()));
		let texture = images.texture_id(&key).expect("opening texture");
		images.accept_animation(key, vec![(Duration::from_secs(1), Arc::new(first))]);
		assert!(
			!images
				.media
				.playable("https://media.tenor.com/synthetic/clip.mp4")
		);
		let output = frame(&mut images);
		assert!(
			output.shapes.iter().any(|shape| matches!(&shape.shape,
			egui::Shape::Rect(rect) if rect.fill_texture_id() == texture)),
			"cached opening frame must still be painted"
		);
		output.drop_without_applying_deltas();
		assert!(
			images.take_requests().is_empty(),
			"a rejected animation must not be retried"
		);
	}

	#[test]
	fn gifv_keeps_original_opening_frame_while_proxy_loads() {
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		images.set_animation(true);
		let original = "https://media.tenor.com/synthetic/clip.mp4";
		let proxy = "https://images-ext-1.discordapp.net/external/synthetic-proxy-hash/https/media.tenor.com/synthetic/clip.mp4";
		let embed = model::Embed {
			kind: "gifv".into(),
			video: Some(model::EmbedMedia {
				url: Some(original.into()),
				proxy_url: Some(proxy.into()),
				width: 64,
				height: 32,
				..Default::default()
			}),
			..Default::default()
		};
		let frame = |images: &mut Avatars| {
			ctx.run_ui(Default::default(), |ui| {
				images.show_gif_embed(ui, &embed, None, egui::vec2(320.0, 320.0), false);
			})
		};
		let painted = |output: &egui::FullOutput, texture: egui::TextureId| {
			output.shapes.iter().any(|shape| {
				matches!(&shape.shape,
				egui::Shape::Rect(rect) if rect.fill_texture_id() == texture)
			})
		};
		frame(&mut images).drop_without_applying_deltas();
		let original_key = format!("media:ia:64x32:{original}");
		assert_eq!(images.take_requests(), std::slice::from_ref(&original_key));
		let opening = ColorImage::filled([2, 1], egui::Color32::RED);
		images.accept(&ctx, original_key.clone(), Some(opening.clone()));
		let original_texture = images.texture_id(&original_key).unwrap();
		images.accept_animation(
			original_key,
			vec![(Duration::from_secs(1), Arc::new(opening))],
		);
		let proxy_key = format!("media:ia:64x32:{proxy}");
		let output = frame(&mut images);
		assert!(
			painted(&output, original_texture),
			"original opening frame must remain visible while proxy loads"
		);
		output.drop_without_applying_deltas();
		assert_eq!(images.take_requests(), std::slice::from_ref(&proxy_key));
		let output = frame(&mut images);
		assert!(painted(&output, original_texture));
		output.drop_without_applying_deltas();
		assert!(
			images.take_requests().is_empty(),
			"pending proxy must not be requested again"
		);
		images.accept(
			&ctx,
			proxy_key.clone(),
			Some(ColorImage::filled([2, 1], egui::Color32::BLUE)),
		);
		let proxy_texture = images.texture_id(&proxy_key).unwrap();
		let output = frame(&mut images);
		assert!(painted(&output, proxy_texture));
		assert!(!painted(&output, original_texture));
		output.drop_without_applying_deltas();
		assert!(images.take_requests().is_empty());
	}

	#[test]
	fn gifv_keeps_an_animated_poster_opening_texture_while_clip_loads() {
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		images.set_animation(true);
		let poster = "https://media.tenor.com/synthetic/poster.gif";
		let clip = "https://media.tenor.com/synthetic/clip.mp4";
		let mut embed = model::Embed {
			kind: "gifv".into(),
			thumbnail: Some(model::EmbedMedia {
				url: Some(poster.into()),
				width: 64,
				height: 32,
				..Default::default()
			}),
			..Default::default()
		};
		let frame = |images: &mut Avatars, embed: &model::Embed| {
			ctx.run_ui(Default::default(), |ui| {
				images.begin_pass(ui.ctx().cumulative_pass_nr(), true);
				images.show_gif_embed(ui, embed, None, egui::vec2(320.0, 320.0), false);
			})
		};
		frame(&mut images, &embed).drop_without_applying_deltas();
		let requests = images.take_requests();
		let poster_key = format!("media:ia:64x32:{poster}");
		assert_eq!(requests, std::slice::from_ref(&poster_key));
		let first = ColorImage::filled([2, 1], egui::Color32::RED);
		images.accept(&ctx, poster_key.clone(), Some(first.clone()));
		let texture = images.texture_id(&poster_key).unwrap();
		images.accept_animation(
			poster_key,
			vec![
				(Duration::from_secs(1), Arc::new(first)),
				(
					Duration::from_secs(1),
					Arc::new(ColorImage::filled([2, 1], egui::Color32::BLUE)),
				),
			],
		);
		embed.video = Some(model::EmbedMedia {
			url: Some(clip.into()),
			width: 64,
			height: 32,
			..Default::default()
		});
		let output = frame(&mut images, &embed);
		let painted = output.shapes.iter().any(|shape| {
			matches!(&shape.shape,
			egui::Shape::Rect(rect) if rect.fill_texture_id() == texture)
		});
		output.drop_without_applying_deltas();
		assert!(
			painted,
			"animated poster's opening texture must remain while clip loads"
		);
		assert_eq!(images.take_requests(), [format!("media:ia:64x32:{clip}")]);
		assert!(!images.has_active_animations());
	}

	#[test]
	fn closing_the_viewer_releases_its_pixels_on_the_next_frame() {
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		let media = model::EmbedMedia {
			url: Some("https://cdn.discordapp.com/attachments/1/2/a.png".into()),
			width: 64,
			height: 32,
			..Default::default()
		};
		let frame = |images: &mut Avatars, viewer: bool| {
			ctx.run_ui(Default::default(), |ui| {
				if viewer {
					images.show_media(ui, &media, egui::vec2(100.0, 80.0), false, Surface::Viewer);
				}
			})
			.drop_without_applying_deltas();
			images.take_requests()
		};
		let key = frame(&mut images, true).pop().unwrap();
		images.accept(
			&ctx,
			key,
			Some(ColorImage::filled([64, 32], egui::Color32::WHITE)),
		);
		frame(&mut images, true);
		assert_eq!(images.media.bytes(), 64 * 32 * 4);
		frame(&mut images, false);
		assert_eq!(images.media.bytes(), 0);
	}

	/// Synthetic chat scroll past GIF embeds beside a member list of animated avatars, then a
	/// settled view. Prints retained decoded frame bytes and process RSS; no window, GPU, network
	/// or account access.
	#[test]
	#[ignore = "release memory workload; prints retained frame bytes and RSS"]
	fn animation_memory_workload() {
		let rss = || {
			let output = std::process::Command::new("ps")
				.args(["-o", "rss=", "-p", &std::process::id().to_string()])
				.output()
				.unwrap();
			String::from_utf8_lossy(&output.stdout)
				.trim()
				.parse::<f64>()
				.unwrap()
				/ 1024.0
		};
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		images.set_animation(true);
		// A typical provider GIF and Nitro avatar: 498x280 and 128x128, 40 frames at 50 ms.
		let gifs: Vec<_> = (0..12)
			.map(|index| model::EmbedMedia {
				url: Some(format!(
					"https://cdn.discordapp.com/attachments/1/{index}/clip.gif?hm=signed"
				)),
				width: 498,
				height: 280,
				..Default::default()
			})
			.collect();
		let avatars: Vec<String> = (0..60)
			.map(|index| format!("{}-a_{index:032x}", 1000 + index))
			.collect();
		let frames = |width: usize, height: usize| -> GifFrames {
			(0..40)
				.map(|index| {
					(
						Duration::from_millis(50),
						std::sync::Arc::new(ColorImage::filled(
							[width, height],
							egui::Color32::from_gray(index as u8),
						)),
					)
				})
				.collect()
		};
		let frame = |images: &mut Avatars, shown: &[usize], members: &[usize]| {
			ctx.run_ui(
				egui::RawInput {
					focused: true,
					..Default::default()
				},
				|ui| {
					for &index in shown {
						images.show_media(
							ui,
							&gifs[index],
							egui::vec2(498.0, 280.0),
							false,
							Surface::Inline,
						);
					}
					for &index in members {
						let rect = egui::Rect::from_min_size(
							egui::pos2(0.0, index as f32 * 40.0),
							egui::vec2(32.0, 32.0),
						);
						images.paint(ui, &avatars[index], rect, 16);
					}
				},
			)
			.drop_without_applying_deltas();
			for key in images.take_requests() {
				let (width, height, limit) = match media::Rendition::parse(&key) {
					Some(rendition) => (498, 280, rendition.size.longest() as usize),
					None => (128, 128, 128),
				};
				let (width, height) = (width.min(limit), height.min(limit));
				images.accept(
					&ctx,
					key.clone(),
					Some(ColorImage::filled([width, height], egui::Color32::GRAY)),
				);
				images.accept_animation(key, frames(width, height));
			}
		};
		let retained = |images: &Avatars| {
			(images.media.bytes() + images.animations.values().map(|a| a.bytes).sum::<usize>())
				as f64
				/ (1024.0 * 1024.0)
		};
		let start = rss();
		let mut peak = (0.0f64, 0.0f64);
		// Two embeds and twenty member rows are on screen at a time while scrolling.
		for step in 0..11 {
			let members: Vec<usize> = (step * 4..(step * 4 + 20).min(60)).collect();
			frame(&mut images, &[step, step + 1], &members);
			frame(&mut images, &[step, step + 1], &members);
			peak = (peak.0.max(retained(&images)), peak.1.max(rss()));
		}
		std::thread::sleep(Duration::from_secs(6));
		let settled: Vec<usize> = (40..60).collect();
		frame(&mut images, &[10, 11], &settled);
		println!(
			"animation memory workload: start_rss={start:.1}MiB peak_retained={:.1}MiB peak_rss={:.1}MiB settled_retained={:.1}MiB settled_rss={:.1}MiB",
			peak.0,
			peak.1,
			retained(&images),
			rss()
		);
	}

	#[test]
	fn pending_requests_survive_retry_and_capacity_until_resolved() {
		let ctx = egui::Context::default();
		let mut avatars = Avatars::default();
		let expired = Instant::now() - RETRY - Duration::from_secs(1);
		for i in 0..2048 {
			avatars.attempts.insert(i.to_string(), (expired, false));
		}
		avatars.request("0".into());
		avatars.request("new".into());
		assert!(avatars.take_requests().is_empty());
		assert_eq!(avatars.attempts.len(), 2048);
		avatars.accept(&ctx, "0".into(), None);
		assert!(avatars.attempts["0"].0 > expired);
		avatars.request("0".into());
		assert!(avatars.take_requests().is_empty());
		avatars.attempts.get_mut("0").unwrap().0 = expired;
		avatars.request("0".into());
		assert_eq!(avatars.take_requests(), vec!["0"]);
		avatars.accept(
			&ctx,
			"1".into(),
			Some(ColorImage::filled([1, 1], egui::Color32::WHITE)),
		);
		assert!(avatars.texture_id("1").is_some());
		avatars.request("new".into());
		assert_eq!(avatars.take_requests(), vec!["new"]);
	}

	#[test]
	fn texture_requests_and_decoded_memory_stay_bounded() {
		let ctx = egui::Context::default();
		let mut avatars = Avatars::default();
		for i in 0..256 {
			avatars.request(i.to_string());
		}
		assert_eq!(avatars.take_requests().len(), REQUESTS);
		assert_eq!(avatars.attempts.len(), REQUESTS);
		avatars.request("0".into());
		assert!(avatars.take_requests().is_empty());
		avatars.accept(
			&ctx,
			"0".into(),
			Some(ColorImage::filled([129, 128], egui::Color32::WHITE)),
		);
		assert!(avatars.textures.is_empty());
		for i in 0..TEXTURES * 2 {
			if i >= REQUESTS {
				avatars.request(i.to_string());
				avatars.take_requests();
			}
			avatars.accept(
				&ctx,
				i.to_string(),
				Some(ColorImage::filled([128, 128], egui::Color32::WHITE)),
			);
		}
		assert_eq!(avatars.textures.len(), TEXTURES);
		assert_eq!(
			avatars
				.textures
				.values()
				.map(|(_, texture)| texture.byte_size())
				.sum::<usize>(),
			TEXTURES * 128 * 128 * 4
		);
		avatars.request("effect-c-test".into());
		avatars.take_requests();
		avatars.accept(
			&ctx,
			"effect-c-test".into(),
			Some(ColorImage::filled([450, 880], egui::Color32::WHITE)),
		);
		assert!(avatars.texture_id("effect-c-test").is_some());
		avatars.accept(
			&ctx,
			"unsolicited".into(),
			Some(ColorImage::filled([128, 128], egui::Color32::WHITE)),
		);
		assert_eq!(avatars.textures.len(), TEXTURES);
		avatars.request("emoji-9001".into());
		avatars.take_requests();
		avatars.accept(
			&ctx,
			"emoji-9001".into(),
			Some(ColorImage::filled([64, 64], egui::Color32::WHITE)),
		);
		let emoji_texture = avatars.texture_id("emoji-9001").unwrap();
		for index in 0..80 {
			let key = format!("embed:synthetic-{index}");
			avatars.request(key.clone());
			avatars.accept(
				&ctx,
				key,
				Some(ColorImage::filled([512, 512], egui::Color32::WHITE)),
			);
		}
		assert_eq!(avatars.textures.len(), 64);
		assert_eq!(avatars.texture_id("emoji-9001"), Some(emoji_texture));
		assert_eq!(avatars.emoji_bytes, 64 * 64 * 4);
		avatars.take_requests();
		assert!(
			avatars
				.custom_image(&ctx, model::Id(9001), 20.0, false)
				.is_some()
		);
		assert!(avatars.take_requests().is_empty());
		assert_eq!(
			avatars
				.textures
				.values()
				.map(|(_, texture)| texture.byte_size())
				.sum::<usize>(),
			TEXTURE_BYTES
		);
		let mut preview = Avatars::default();
		let guild = model::Guild {
			banner: None,
			default_message_notifications: None,
			stickers: None,
			emojis: None,
			id: model::Id(10),
			name: "Synthetic server".into(),
			icon: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
			premium_tier: None,
			premium_subscription_count: None,
			premium_progress_bar_enabled: None,
		};
		let mut output = ctx.run_ui(Default::default(), |ui| {
			preview.show_guild_sized(ui, &guild, true, true, 48.0);
		});
		output.textures_delta.clear();
		assert!(preview.take_requests().is_empty());
		assert_eq!(preview.textures.len(), 1);
		assert_eq!(
			preview.textures[&guild.icon_key().unwrap()].1.resolution(),
			[32, 32]
		);
		avatars.request("x".repeat(2055));
		assert!(avatars.attempts.keys().all(|key| key.len() <= 2054));
	}

	#[test]
	fn effect_animation_keeps_full_resolution_frames() {
		let ctx = egui::Context::default();
		let mut avatars = Avatars::default();
		avatars.set_animation(true);
		avatars.request("effect-c-test".into());
		avatars.take_requests();
		avatars.accept(
			&ctx,
			"effect-c-test".into(),
			Some(ColorImage::filled([450, 880], egui::Color32::WHITE)),
		);
		let frames: crate::avatars::GifFrames = (0..2)
			.map(|_| {
				(
					std::time::Duration::from_millis(50),
					std::sync::Arc::new(ColorImage::filled([450, 880], egui::Color32::WHITE)),
				)
			})
			.collect();
		avatars.accept_animation("effect-c-test".into(), frames);
		assert!(avatars.animations.contains_key("effect-c-test"));
	}

	#[test]
	fn paint_only_animations_update_existing_texture_in_place_and_fallback_when_unfocused() {
		let ctx = egui::Context::default();
		let mut avatars = Avatars::default();
		avatars.set_animation(true);
		avatars.begin_pass(0, true);
		let key = "anim:emoji-42".to_owned();
		avatars.request(key.clone());
		avatars.take_requests();
		avatars.accept(
			&ctx,
			key.clone(),
			Some(ColorImage::filled([32, 32], egui::Color32::WHITE)),
		);
		let frames: crate::avatars::GifFrames = vec![
			(
				Duration::from_millis(40),
				Arc::new(ColorImage::filled([32, 32], egui::Color32::RED)),
			),
			(
				Duration::from_millis(40),
				Arc::new(ColorImage::filled([32, 32], egui::Color32::BLUE)),
			),
		];
		avatars.accept_animation(key.clone(), frames);

		let focused = egui::RawInput {
			focused: true,
			..Default::default()
		};
		// Pass 1 creates the GPU texture, so it schedules a normal pass rather than paint-only.
		ctx.run_ui(focused.clone(), |ui| {
			let _ = avatars.advance_animation(ui.ctx(), &key, false);
		})
		.drop_without_applying_deltas();
		assert!(avatars.take_paint_only_delay().is_none());
		assert!(!avatars.has_active_animations());

		// Pass 2 reuses the allocated texture and schedules paint-only instead of a full UI pass.
		ctx.run_ui(focused.clone(), |ui| {
			let _ = avatars.advance_animation(ui.ctx(), &key, false);
		})
		.drop_without_applying_deltas();
		assert!(avatars.take_paint_only_delay().is_some());
		assert!(avatars.has_active_animations());

		// Force the animation onto frame 1 and advance in place via paint_only_animations.
		{
			let anim = avatars.animations.get_mut(&key).unwrap();
			anim.started = Instant::now() - Duration::from_millis(50);
			anim.next_upload = Instant::now() - Duration::from_millis(1);
			anim.frame = 0;
		}
		let expected_id = avatars.animations[&key].texture.as_ref().unwrap().id();
		let mut updated = Vec::new();
		let (ok, next) = avatars.paint_only_animations(&ctx, |id, image| {
			updated.push((id, image.pixels()[0]));
			true
		});
		assert!(ok);
		assert!(next.is_some());
		assert_eq!(updated, vec![(expected_id, egui::Color32::BLUE)]);

		// Declining an in-place upload (e.g., renderer missing texture) falls back to a full pass.
		{
			let anim = avatars.animations.get_mut(&key).unwrap();
			anim.started = Instant::now() - Duration::from_millis(10);
			anim.next_upload = Instant::now() - Duration::from_millis(1);
			anim.frame = 1;
		}
		assert_eq!(
			avatars.paint_only_animations(&ctx, |_, _| false),
			(false, None)
		);

		// Unfocused windows fall back to a full pass so animations pause cleanly.
		ctx.run_ui(
			egui::RawInput {
				focused: false,
				..Default::default()
			},
			|ui| {
				// The animation was painted on this pass; focus is lost before the next frame.
				let pass = ui.ctx().cumulative_pass_nr();
				avatars.begin_pass(pass, true);
				avatars.active_animations.push(key.clone());
				avatars.animations.get_mut(&key).unwrap().painted_pass = pass;
			},
		)
		.drop_without_applying_deltas();
		assert_eq!(
			avatars.paint_only_animations(&ctx, |_, _| true),
			(false, None)
		);

		// A subsequent UI pass without the animation stops paint-only updates and frees kept state.
		ctx.run_ui(focused.clone(), |ui| {
			avatars.begin_pass(ui.ctx().cumulative_pass_nr(), true);
		})
		.drop_without_applying_deltas();
		assert!(!avatars.has_active_animations());
		let mut stale_updates = 0;
		assert_eq!(
			avatars.paint_only_animations(&ctx, |_, _| {
				stale_updates += 1;
				true
			}),
			(true, None)
		);
		assert_eq!(stale_updates, 0);

		// Downscaled (`coverage` / `Fit`) animations also update their fitted texture in place.
		let sticker_key = "anim:sticker-99-4".to_owned();
		avatars.request(sticker_key.clone());
		avatars.take_requests();
		avatars.accept(
			&ctx,
			sticker_key.clone(),
			Some(ColorImage::filled([256, 256], egui::Color32::WHITE)),
		);
		avatars.accept_animation(
			sticker_key.clone(),
			vec![
				(
					Duration::from_millis(40),
					Arc::new(ColorImage::filled([256, 256], egui::Color32::RED)),
				),
				(
					Duration::from_millis(40),
					Arc::new(ColorImage::filled([256, 256], egui::Color32::GREEN)),
				),
			],
		);
		let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(48.0, 48.0));
		for _ in 0..2 {
			ctx.run_ui(focused.clone(), |ui| {
				avatars.begin_pass(ui.ctx().cumulative_pass_nr(), true);
				assert!(avatars.paint(ui, &sticker_key, rect, 0));
			})
			.drop_without_applying_deltas();
		}
		assert!(avatars.take_paint_only_delay().is_some());
		let fit_id = avatars.fits[&sticker_key][0].texture.id();
		let full_id = avatars.animations[&sticker_key]
			.texture
			.as_ref()
			.unwrap()
			.id();
		{
			let anim = avatars.animations.get_mut(&sticker_key).unwrap();
			anim.started = Instant::now() - Duration::from_millis(50);
			anim.next_upload = Instant::now() - Duration::from_millis(1);
			anim.frame = 0;
		}
		let mut fitted_updates = Vec::new();
		let (ok, _) = avatars.paint_only_animations(&ctx, |id, image| {
			fitted_updates.push((id, image.resolution(), image.pixels()[0]));
			true
		});
		assert!(ok);
		assert!(fitted_updates.contains(&(full_id, [256, 256], egui::Color32::GREEN)));
		assert!(fitted_updates.contains(&(fit_id, [48, 48], egui::Color32::GREEN)));

		// Disabling animations reports freed animation bytes for prompt allocator trimming.
		let _ = avatars.take_freed_bytes();
		avatars.set_animation(false);
		assert!(avatars.take_freed_bytes() > 256 * 256 * 4);
	}
}
