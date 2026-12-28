use super::{Animation, Avatars, GifFrames, REQUESTS, RETRY, paint_texture};
use egui::{Color32, ColorImage, TextureHandle};
use std::{
	collections::HashMap,
	fmt,
	sync::Arc,
	time::{Duration, Instant},
};

/// Powers of two up to 256, then about sqrt(2) apart, so a texture is minified by at most ~1.41x.
/// egui-wgpu textures have no mip chain, and larger ratios alias.
const LADDER: [u32; 12] = [
	32, 64, 128, 256, 368, 512, 720, 1024, 1440, 2048, 2880, 4096,
];
pub(crate) const MEDIA_MAX_WIDTH: f32 = 550.0;
pub(crate) const MEDIA_MAX_HEIGHT: f32 = 350.0;
const MAX_SOURCE: usize = 2048;
pub const MAX_FRAMES: usize = 240;
const SIZING: [&str; 7] = [
	"width", "height", "size", "format", "quality", "animated", "fit",
];
const INLINE_STILL_BYTES: usize = 96 * 1024 * 1024;
const INLINE_STILLS: usize = 384;
const INLINE_FRAME_BYTES: usize = 128 * 1024 * 1024;
const INLINE_ANIMATIONS: usize = 96;
const VIEWER_BYTES: usize = 128 * 1024 * 1024;
const SLOTS: usize = 2048;
const CANONICAL: usize = 4096;
const HELD: usize = 4;
const ATTEMPTS: usize = 8;
const FADE: Duration = Duration::from_millis(150);
const CROWDED_RETRY: Duration = Duration::from_secs(30);
const DIM: f32 = 48.0;
const SPOILER_BLUR_EDGE: usize = 24;
// Keep recent scroll-back cheap without retaining a day's inline image textures.
const IDLE_TEXTURES: Duration = Duration::from_secs(60);

/// Downscales an image to a tiny bounded grid and runs two separable box-blur passes so
/// GPU bilinear filtering presents a smooth, unrecognizable blurred spoiler preview.
pub(crate) fn blur_for_spoiler(image: &ColorImage) -> ColorImage {
	let [src_w, src_h] = image.resolution();
	if src_w == 0 || src_h == 0 {
		return ColorImage::filled([1, 1], Color32::TRANSPARENT);
	}
	let (dst_w, dst_h) = fit_edge(src_w as u32, src_h as u32, SPOILER_BLUR_EDGE as u32);
	let (dst_w, dst_h) = (dst_w as usize, dst_h as usize);
	let src = image.pixels();
	let mut pixels = vec![Color32::TRANSPARENT; dst_w * dst_h];
	for y in 0..dst_h {
		let y0 = y * src_h / dst_h;
		let y1 = ((y + 1) * src_h / dst_h).max(y0 + 1).min(src_h);
		for x in 0..dst_w {
			let x0 = x * src_w / dst_w;
			let x1 = ((x + 1) * src_w / dst_w).max(x0 + 1).min(src_w);
			let (mut r, mut g, mut b, mut a, mut count) = (0u64, 0u64, 0u64, 0u64, 0u64);
			for sy in y0..y1 {
				let row = sy * src_w;
				for sx in x0..x1 {
					let [pr, pg, pb, pa] = src[row + sx].to_array();
					r += u64::from(pr);
					g += u64::from(pg);
					b += u64::from(pb);
					a += u64::from(pa);
					count += 1;
				}
			}
			let count = count.max(1);
			pixels[y * dst_w + x] = Color32::from_rgba_premultiplied(
				(r / count) as u8,
				(g / count) as u8,
				(b / count) as u8,
				(a / count) as u8,
			);
		}
	}
	let mut scratch = vec![Color32::TRANSPARENT; dst_w * dst_h];
	for _ in 0..2 {
		for y in 0..dst_h {
			let row = y * dst_w;
			for x in 0..dst_w {
				let (mut r, mut g, mut b, mut a) = (0u32, 0u32, 0u32, 0u32);
				for dx in -2isize..=2 {
					let sx = (x as isize + dx).clamp(0, dst_w as isize - 1) as usize;
					let [pr, pg, pb, pa] = pixels[row + sx].to_array();
					r += u32::from(pr);
					g += u32::from(pg);
					b += u32::from(pb);
					a += u32::from(pa);
				}
				scratch[row + x] = Color32::from_rgba_premultiplied(
					(r / 5) as u8,
					(g / 5) as u8,
					(b / 5) as u8,
					(a / 5) as u8,
				);
			}
		}
		for y in 0..dst_h {
			for x in 0..dst_w {
				let (mut r, mut g, mut b, mut a) = (0u32, 0u32, 0u32, 0u32);
				for dy in -2isize..=2 {
					let sy = (y as isize + dy).clamp(0, dst_h as isize - 1) as usize;
					let [pr, pg, pb, pa] = scratch[sy * dst_w + x].to_array();
					r += u32::from(pr);
					g += u32::from(pg);
					b += u32::from(pb);
					a += u32::from(pa);
				}
				pixels[y * dst_w + x] = Color32::from_rgba_premultiplied(
					(r / 5) as u8,
					(g / 5) as u8,
					(b / 5) as u8,
					(a / 5) as u8,
				);
			}
		}
	}
	ColorImage::new([dst_w, dst_h], pixels)
}

/// Scale `width`×`height` so the longer side is at most `edge`, never upscaling.
pub fn fit_edge(width: u32, height: u32, edge: u32) -> (u32, u32) {
	let longest = u64::from(width.max(height)).max(u64::from(edge));
	(
		(u64::from(width) * u64::from(edge) / longest).max(1) as u32,
		(u64::from(height) * u64::from(edge) / longest).max(1) as u32,
	)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Edge(u32);

impl Edge {
	pub fn for_target(needed_px: f32, native_longest: Option<u32>) -> Self {
		let rung = LADDER
			.into_iter()
			.find(|rung| *rung as f32 >= needed_px)
			.unwrap_or(LADDER[LADDER.len() - 1]);
		Self(native_longest.map_or(rung, |native| rung.min(native.max(1))))
	}
	pub fn get(self) -> u32 {
		self.0
	}
}

/// What the proxy is asked for. `Exact` keeps metadata aspect; `Longest` when it has no size.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Size {
	Exact { width: u32, height: u32 },
	Longest(Edge),
}

impl Size {
	pub fn new(edge: Edge, native: Option<[u32; 2]>) -> Self {
		match native {
			Some([width, height]) => {
				let (width, height) = fit_edge(width, height, edge.0);
				Self::Exact { width, height }
			}
			None => Self::Longest(edge),
		}
	}
	pub fn longest(self) -> u32 {
		match self {
			Self::Exact { width, height } => width.max(height),
			Self::Longest(edge) => edge.0,
		}
	}
	fn parse(text: &str) -> Option<Self> {
		let side = |text: &str| {
			text.parse::<u32>()
				.ok()
				.filter(|side| (1..=LADDER[LADDER.len() - 1]).contains(side))
		};
		match text.strip_prefix('e') {
			Some(edge) => Some(Self::Longest(Edge(side(edge)?))),
			None => {
				let (width, height) = text.split_once('x')?;
				Some(Self::Exact {
					width: side(width)?,
					height: side(height)?,
				})
			}
		}
	}
}

impl fmt::Display for Size {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Exact { width, height } => write!(f, "{width}x{height}"),
			Self::Longest(edge) => write!(f, "e{}", edge.0),
		}
	}
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Motion {
	Still,
	Animated,
}

/// Which working set pays for the pixels and which worker queue fetches them first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Lane {
	Inline,
	Viewer,
}

impl Lane {
	/// Decoded frame budget for one animation in this lane.
	pub const fn frame_bytes(self) -> usize {
		match self {
			Self::Inline => 40 * 1024 * 1024,
			Self::Viewer => 96 * 1024 * 1024,
		}
	}
}

/// Canonical identity of one picture: signatures kept in order, sizing and format removed.
/// Host and path trust stays in the desktop worker.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Source(Arc<str>);

impl Source {
	pub(crate) fn canonical(raw: &str) -> Option<Self> {
		if raw.len() > MAX_SOURCE {
			return None;
		}
		if model::valid_gif_url(raw) || model::valid_gif_preview(raw) {
			return Some(Self(raw.into()));
		}
		let Ok(mut url) = url::Url::parse(raw) else {
			return Some(Self(raw.into()));
		};
		if url.query().is_some() {
			let kept: Vec<(String, String)> = url
				.query_pairs()
				.filter(|(key, _)| !SIZING.contains(&key.as_ref()))
				.map(|(key, value)| (key.into_owned(), value.into_owned()))
				.collect();
			url.set_query(None);
			if !kept.is_empty() {
				url.query_pairs_mut().extend_pairs(kept);
			}
		}
		let text = String::from(url);
		(text.len() <= MAX_SOURCE).then(|| Self(text.into()))
	}
	pub fn as_str(&self) -> &str {
		&self.0
	}
}

/// One requested picture. The only producer and parser of `media:` keys.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Rendition {
	pub source: Source,
	pub motion: Motion,
	pub size: Size,
	pub lane: Lane,
}

impl Rendition {
	pub fn key(&self) -> String {
		let lane = match self.lane {
			Lane::Inline => 'i',
			Lane::Viewer => 'v',
		};
		let motion = match self.motion {
			Motion::Still => 's',
			Motion::Animated => 'a',
		};
		format!(
			"media:{lane}{motion}:{}:{}",
			self.size,
			self.source.as_str()
		)
	}
	/// Re-canonicalizes the source, so a key built elsewhere cannot smuggle sizing params.
	pub fn parse(key: &str) -> Option<Self> {
		let (class, rest) = key.strip_prefix("media:")?.split_once(':')?;
		let (size, source) = rest.split_once(':')?;
		let (lane, motion) = match class.as_bytes() {
			[lane, motion] => (*lane, *motion),
			_ => return None,
		};
		Some(Self {
			lane: match lane {
				b'i' => Lane::Inline,
				b'v' => Lane::Viewer,
				_ => return None,
			},
			motion: match motion {
				b's' => Motion::Still,
				b'a' => Motion::Animated,
				_ => return None,
			},
			size: Size::parse(size)?,
			source: Source::canonical(source)?,
		})
	}
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Surface {
	Inline,
	Banner,
	Viewer,
	/// A covering picker tile; its caller paints the loading and failed placeholders.
	Tile,
}

impl Surface {
	fn lane(self) -> Lane {
		match self {
			Self::Viewer => Lane::Viewer,
			Self::Inline | Self::Banner | Self::Tile => Lane::Inline,
		}
	}
	fn point_limit(self) -> f32 {
		match self {
			Self::Viewer => 4096.0,
			Self::Inline | Self::Banner | Self::Tile => 512.0,
		}
	}
	fn allows_upscale(self) -> bool {
		matches!(self, Self::Viewer)
	}
	fn covers(self) -> bool {
		matches!(self, Self::Banner | Self::Tile)
	}
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Quality {
	Placeholder { failed: bool },
	Upgrading,
	Degraded,
	Full,
}

enum StandIn {
	ThumbHash,
	Label,
}

pub(crate) struct Shown {
	pub response: egui::Response,
	pub quality: Quality,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Learned {
	#[default]
	Unknown,
	Still,
	/// A gifv clip the platform decoder cannot play; the embed falls back to its GIF or poster.
	Unplayable,
}

#[derive(Clone, Copy)]
enum Attempt {
	Pending,
	Failed(Instant),
	Rejected,
	/// Frames arrived while every other animation in the pool was on screen; the still plays
	/// in their place until a retry finds room.
	Crowded(Instant),
}

enum Pixels {
	Still(TextureHandle),
	Playing {
		still: TextureHandle,
		animation: Animation,
	},
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pool {
	Stills,
	Frames,
	Viewer,
}

impl Pool {
	fn limits(self) -> (usize, usize) {
		match self {
			Self::Stills => (INLINE_STILL_BYTES, INLINE_STILLS),
			Self::Frames => (INLINE_FRAME_BYTES, INLINE_ANIMATIONS),
			Self::Viewer => (VIEWER_BYTES, usize::MAX),
		}
	}
}

struct Held {
	motion: Motion,
	size: Size,
	lane: Lane,
	pixels: Pixels,
	arrived: Instant,
	painted: Instant,
	used: u64,
	painted_pass: u64,
	/// The last pass the viewer painted this rendition; it keeps viewer frames in the viewer
	/// pool while the chat behind it paints the same rendition.
	viewer_pass: u64,
}

impl Held {
	fn playing(&self) -> bool {
		matches!(self.pixels, Pixels::Playing { .. })
	}
	fn bytes(&self) -> usize {
		match &self.pixels {
			Pixels::Still(still) => still.byte_size(),
			Pixels::Playing { still, animation } => still.byte_size() + animation.bytes,
		}
	}
	fn pool(&self) -> Pool {
		match (self.lane, &self.pixels) {
			(Lane::Viewer, _) => Pool::Viewer,
			(Lane::Inline, Pixels::Still(_)) => Pool::Stills,
			(Lane::Inline, Pixels::Playing { .. }) => Pool::Frames,
		}
	}
}

#[derive(Default)]
struct Slot {
	held: Vec<Held>,
	attempts: Vec<(Motion, Size, Attempt)>,
	learned: Learned,
	/// The decoded media had more than one frame, so it is a clip even when no frames
	/// are held right now. Kept across animation toggles, unlike `learned`.
	animated: bool,
	/// Whether a spoiler preview has asked for a tiny blurred texture of this source.
	wants_blur: bool,
	/// Tiny (<=24px) blurred texture painted for concealed spoiler images without ThumbHash.
	blurred: Option<TextureHandle>,
	used: u64,
}

impl Slot {
	fn index(&self, motion: Motion, size: Size) -> Option<usize> {
		self.held
			.iter()
			.position(|held| held.motion == motion && held.size == size)
	}
	fn attempt(&self, motion: Motion, size: Size) -> Option<Attempt> {
		self.attempts
			.iter()
			.find(|(m, s, _)| *m == motion && *s == size)
			.map(|(_, _, attempt)| *attempt)
	}
	fn pending(&self, motion: Motion, size: Size) -> bool {
		matches!(self.attempt(motion, size), Some(Attempt::Pending))
	}
	fn record(&mut self, motion: Motion, size: Size, attempt: Attempt) {
		if let Some(entry) = self
			.attempts
			.iter_mut()
			.find(|(m, s, _)| *m == motion && *s == size)
		{
			entry.2 = attempt;
			return;
		}
		if self.attempts.len() >= ATTEMPTS {
			// A dropped pending entry would discard its result on arrival; drop settled ones first.
			let oldest = self
				.attempts
				.iter()
				.position(|(.., attempt)| !matches!(attempt, Attempt::Pending))
				.unwrap_or(0);
			self.attempts.remove(oldest);
		}
		self.attempts.push((motion, size, attempt));
	}
	fn forget(&mut self, motion: Motion, size: Size) {
		self.attempts.retain(|(m, s, _)| *m != motion || *s != size);
	}
	fn carried_start(&self, size: Size, now: Instant) -> Instant {
		self.held
			.iter()
			.filter(|held| held.size != size)
			.filter_map(|held| match &held.pixels {
				Pixels::Playing { animation, .. } => Some((held.size.longest(), animation.started)),
				Pixels::Still(_) => None,
			})
			.max_by_key(|(longest, _)| *longest)
			.map_or(now, |(_, started)| started)
	}
}

struct Choice {
	base: Option<usize>,
	fade: Option<(usize, f32)>,
	quality: Quality,
	request: bool,
}

fn choose(slot: &Slot, motion: Motion, size: Size, now: Instant) -> Choice {
	let wanted = size.longest();
	let candidates = || {
		slot.held
			.iter()
			.enumerate()
			.filter(move |(_, held)| held.motion == motion)
	};
	let moving = motion == Motion::Animated && candidates().any(|(_, held)| held.playing());
	let ranked = || candidates().filter(move |(_, held)| !moving || held.playing());
	let longest = |(_, held): &(usize, &Held)| held.size.longest();
	let sharp = ranked()
		.filter(|(_, held)| held.size.longest() >= wanted)
		.min_by_key(longest);
	if let Some((index, held)) = sharp.filter(|(_, held)| motion == Motion::Still || held.playing())
	{
		let below = ranked()
			.filter(|(_, other)| other.size.longest() < held.size.longest())
			.max_by_key(longest)
			.map(|(index, _)| index);
		let progress =
			now.saturating_duration_since(held.arrived).as_secs_f32() / FADE.as_secs_f32();
		return match below.filter(|_| progress < 1.0) {
			Some(below) => Choice {
				base: Some(below),
				fade: Some((index, progress)),
				quality: Quality::Full,
				request: false,
			},
			None => Choice {
				base: Some(index),
				fade: None,
				quality: Quality::Full,
				request: false,
			},
		};
	}
	let shown = sharp
		.or_else(|| ranked().max_by_key(longest))
		.map(|(index, _)| index);
	let (failed, request) = match slot.attempt(motion, size) {
		Some(Attempt::Pending) => (false, false),
		Some(Attempt::Rejected) => (true, false),
		Some(Attempt::Failed(at)) if now.saturating_duration_since(at) < RETRY => (true, false),
		Some(Attempt::Crowded(at)) if now.saturating_duration_since(at) < CROWDED_RETRY => {
			(false, false)
		}
		_ => (false, true),
	};
	Choice {
		base: shown,
		fade: None,
		quality: match (shown, failed) {
			(Some(_), false) => Quality::Upgrading,
			(Some(_), true) => Quality::Degraded,
			(None, failed) => Quality::Placeholder { failed },
		},
		request,
	}
}

#[derive(Default)]
pub(crate) struct MediaLibrary {
	slots: HashMap<Source, Slot>,
	canonical: HashMap<Box<str>, Option<Source>>,
	clock: u64,
	swept_pass: u64,
	viewer_painted: bool,
	/// Renditions the chat took back from the viewer this frame, rebalanced at its end.
	returned: Vec<(Source, Motion, Size)>,
	active_animations: Vec<Source>,
}

impl MediaLibrary {
	fn source(&mut self, raw: &str) -> Option<Source> {
		if let Some(source) = self.canonical.get(raw) {
			return source.clone();
		}
		if self.canonical.len() >= CANONICAL {
			self.canonical.clear();
		}
		let source = Source::canonical(raw);
		self.canonical.insert(raw.into(), source.clone());
		source
	}

	fn slot(&mut self, source: &Source) -> &mut Slot {
		if !self.slots.contains_key(source)
			&& self.slots.len() >= SLOTS
			&& let Some(oldest) = self
				.slots
				.iter()
				.min_by_key(|(_, slot)| slot.used)
				.map(|(source, _)| source.clone())
		{
			self.slots.remove(&oldest);
		}
		self.clock += 1;
		let slot = self.slots.entry(source.clone()).or_default();
		slot.used = self.clock;
		slot
	}

	fn want(
		&mut self,
		source: &Source,
		may_animate: bool,
		size: Size,
		lane: Lane,
		now: Instant,
	) -> (Rendition, Choice) {
		let slot = self.slot(source);
		// Temporary failures show a still during backoff, then retry this rendition.
		let animation_failed = matches!(
			slot.attempt(Motion::Animated, size),
			Some(Attempt::Failed(at)) if now.saturating_duration_since(at) < RETRY
		);
		let motion = if may_animate && slot.learned == Learned::Unknown && !animation_failed {
			Motion::Animated
		} else {
			Motion::Still
		};
		let mut choice = choose(slot, motion, size, now);
		// Crowding is an inline-pool verdict; the viewer plays from its own budget.
		if lane == Lane::Viewer
			&& choice.quality != Quality::Full
			&& matches!(slot.attempt(motion, size), Some(Attempt::Crowded(_)))
		{
			choice.request = true;
		}
		if motion == Motion::Animated && choice.base.is_none() {
			choice.base = choose(slot, Motion::Still, size, now).base;
			if choice.base.is_some() {
				choice.quality = Quality::Upgrading;
			}
		}
		(
			Rendition {
				source: source.clone(),
				motion,
				size,
				lane,
			},
			choice,
		)
	}

	fn texture(
		&mut self,
		source: &Source,
		index: usize,
		ctx: &egui::Context,
		playing: bool,
		paint_only: bool,
		lane: Lane,
	) -> (Option<TextureHandle>, Option<Duration>) {
		let pass = ctx.cumulative_pass_nr();
		self.clock += 1;
		let Some(held) = self
			.slots
			.get_mut(source)
			.and_then(|s| s.held.get_mut(index))
		else {
			return (None, None);
		};
		held.used = self.clock;
		held.painted = Instant::now();
		held.painted_pass = pass;
		let mut returned = None;
		if lane == Lane::Viewer {
			held.viewer_pass = pass;
		} else if held.viewer_pass.saturating_add(1) < pass && held.lane == Lane::Viewer {
			// The viewer closed over a rendition the chat still shows; the chat takes it back.
			held.lane = Lane::Inline;
			returned = Some((held.motion, held.size));
		}
		let result = match &mut held.pixels {
			Pixels::Still(still) => (Some(still.clone()), None),
			Pixels::Playing { still, animation } => {
				if playing {
					let (tex, delay) = animation.advance(ctx, paint_only);
					(Some(tex.unwrap_or_else(|| still.clone())), delay)
				} else {
					(Some(still.clone()), None)
				}
			}
		};
		if result.1.is_some() && !self.active_animations.contains(source) {
			self.active_animations.push(source.clone());
		}
		if let Some((motion, size)) = returned {
			self.returned.push((source.clone(), motion, size));
		}
		result
	}

	pub(super) fn clear_active(&mut self) {
		self.active_animations.clear();
	}

	pub(super) fn set_animation(&mut self, enabled: bool) -> usize {
		let mut freed = 0usize;
		if !enabled {
			self.active_animations.clear();
		}
		for slot in self.slots.values_mut() {
			slot.learned = Learned::Unknown;
			slot.attempts
				.retain(|(.., attempt)| !matches!(attempt, Attempt::Rejected));
			if !enabled {
				slot.held.retain(|held| {
					if held.motion == Motion::Still {
						true
					} else {
						freed = freed.saturating_add(held.bytes());
						false
					}
				});
				slot.attempts
					.retain(|(motion, ..)| *motion == Motion::Still);
			}
		}
		freed
	}

	pub(super) fn cancel_pending(&mut self, rendition: Rendition) {
		if let Some(slot) = self.slots.get_mut(&rendition.source)
			&& slot.pending(rendition.motion, rendition.size)
		{
			slot.forget(rendition.motion, rendition.size);
		}
	}

	pub(super) fn accept_still(
		&mut self,
		ctx: &egui::Context,
		rendition: Rendition,
		image: Option<ColorImage>,
	) -> bool {
		let Rendition {
			source,
			motion,
			size,
			lane,
		} = rendition;
		let Some(slot) = self.slots.get_mut(&source) else {
			return false;
		};
		if !slot.pending(motion, size) {
			return false;
		}
		let limit = size.longest() as usize;
		let Some(image) = image.filter(|image| {
			image.resolution()[0] > 0
				&& image.resolution()[1] > 0
				&& image.resolution()[0] <= limit
				&& image.resolution()[1] <= limit
				&& image.pixels().len() == image.resolution()[0] * image.resolution()[1]
		}) else {
			if motion == Motion::Animated && is_motion_video(source.as_str()) {
				// Retrying cannot help a clip this decoder rejects, and it is not cached on disk.
				slot.learned = Learned::Unplayable;
				slot.forget(motion, size);
			} else if is_motion_video(source.as_str()) {
				// A rejected clip still must not download and start a decoder on every backoff.
				slot.record(motion, size, Attempt::Rejected);
			} else {
				slot.record(motion, size, Attempt::Failed(Instant::now()));
			}
			return true;
		};
		if motion == Motion::Still {
			slot.forget(motion, size);
		}
		if slot.wants_blur && slot.blurred.is_none() {
			slot.blurred = Some(ctx.load_texture(
				"spoiler-blur",
				blur_for_spoiler(&image),
				egui::TextureOptions::LINEAR,
			));
			slot.wants_blur = false;
		}
		let texture = ctx.load_texture("service-image", image, egui::TextureOptions::LINEAR);
		self.clock += 1;
		let used = self.clock;
		let pool = match slot.index(motion, size) {
			Some(index) => {
				let held = &mut slot.held[index];
				match &mut held.pixels {
					Pixels::Still(still) | Pixels::Playing { still, .. } => *still = texture,
				}
				held.used = used;
				held.painted = Instant::now();
				held.pool()
			}
			None => {
				if slot.held.len() >= HELD
					&& let Some(oldest) = slot
						.held
						.iter()
						.enumerate()
						.min_by_key(|(_, held)| held.used)
						.map(|(index, _)| index)
				{
					slot.held.remove(oldest);
				}
				let held = Held {
					motion,
					size,
					lane,
					pixels: Pixels::Still(texture),
					arrived: Instant::now(),
					painted: Instant::now(),
					used,
					painted_pass: self.swept_pass,
					viewer_pass: 0,
				};
				let pool = held.pool();
				slot.held.push(held);
				pool
			}
		};
		self.evict(pool, (&source, motion, size));
		true
	}

	pub(super) fn accept_frames(&mut self, rendition: Rendition, frames: GifFrames) {
		let Rendition {
			source,
			motion,
			size,
			lane,
		} = rendition;
		let swept = self.swept_pass;
		let Some(slot) = self.slots.get_mut(&source) else {
			return;
		};
		if motion != Motion::Animated || !slot.pending(motion, size) {
			return;
		}
		slot.forget(motion, size);
		let Some(index) = slot.index(motion, size) else {
			return;
		};
		let video = is_motion_video(source.as_str());
		if frames.len() < 2 {
			// A clip that cannot play whole still shows its opening frame where nothing else can.
			slot.learned = if video {
				Learned::Unplayable
			} else {
				Learned::Still
			};
			if slot.index(Motion::Still, size).is_some() {
				slot.held.remove(index);
			} else {
				slot.held[index].motion = Motion::Still;
			}
			return;
		}
		let now = Instant::now();
		let total: Duration = frames.iter().map(|(delay, _)| *delay).sum();
		let frame_bytes = || frames.iter().map(|(_, image)| image.pixels().len() * 4);
		let bytes = frame_bytes().sum::<usize>() + frame_bytes().max().unwrap_or(0);
		let limit = size.longest() as usize;
		if total.is_zero()
			|| frames.len() > MAX_FRAMES
			|| bytes > lane.frame_bytes()
			|| frames.iter().any(|(delay, image)| {
				*delay < Duration::from_millis(20)
					|| image.resolution()[0] > limit
					|| image.resolution()[1] > limit
			}) {
			// The decoder applies the same budget, so a retry would be rejected again.
			slot.held.remove(index);
			slot.learned = if video {
				Learned::Unplayable
			} else {
				Learned::Still
			};
			return;
		}
		slot.animated = true;
		let started = slot.carried_start(size, now);
		let held = &mut slot.held[index];
		let still = match &held.pixels {
			Pixels::Still(still) | Pixels::Playing { still, .. } => still.clone(),
		};
		held.pixels = Pixels::Playing {
			still,
			animation: Animation {
				frames,
				texture: None,
				total,
				started,
				played: now,
				next_upload: now,
				created_pass: u64::MAX,
				painted_pass: u64::MAX,
				frame: usize::MAX,
				bytes,
			},
		};
		held.arrived = now;
		// Frames the viewer asked for count against its budget, even when the chat shares them.
		if lane == Lane::Viewer {
			held.lane = Lane::Viewer;
			held.viewer_pass = swept;
		}
		let pool = held.pool();
		self.evict(pool, (&source, motion, size));
	}

	fn evict(&mut self, pool: Pool, keep: (&Source, Motion, Size)) {
		let (byte_limit, count_limit) = pool.limits();
		let mut demoted = false;
		loop {
			let (mut bytes, mut count) = (0, 0);
			// Offscreen first: paint order alone makes the top of the screen look oldest.
			let mut oldest: Option<((bool, u64), &Source, usize)> = None;
			for (source, slot) in &self.slots {
				for (index, held) in slot.held.iter().enumerate() {
					if held.pool() != pool {
						continue;
					}
					bytes += held.bytes();
					count += 1;
					let kept = source == keep.0 && held.motion == keep.1 && held.size == keep.2;
					// A newcomer's other size of the same picture is replaced first, so a sharper
					// rendition after a resize never waits behind the blurrier one it supersedes.
					let rank = (
						source != keep.0 && held.painted_pass.saturating_add(1) >= self.swept_pass,
						held.used,
					);
					if !kept && oldest.is_none_or(|(oldest, ..)| rank < oldest) {
						oldest = Some((rank, source, index));
					}
				}
			}
			if bytes <= byte_limit && count <= count_limit {
				break;
			}
			let target = match oldest {
				Some(((visible, _), source, index)) if pool != Pool::Frames || !visible => {
					Some((source.clone(), index))
				}
				// Every other animation is on screen, so the newcomer waits as a still.
				_ if pool == Pool::Frames => self
					.slots
					.get(keep.0)
					.and_then(|slot| slot.index(keep.1, keep.2))
					.filter(|&index| self.slots[keep.0].held[index].pool() == pool)
					.map(|index| (keep.0.clone(), index)),
				_ => None,
			};
			let Some((source, index)) = target else {
				break;
			};
			let Some(slot) = self.slots.get_mut(&source) else {
				break;
			};
			if pool != Pool::Frames {
				slot.held.remove(index);
				continue;
			}
			// Dropping frames keeps the still, so a GIF never falls back to its placeholder.
			let held = &mut slot.held[index];
			if let Pixels::Playing { still, .. } = &held.pixels {
				held.pixels = Pixels::Still(still.clone());
			}
			if source == *keep.0 && held.motion == keep.1 && held.size == keep.2 {
				slot.record(keep.1, keep.2, Attempt::Crowded(Instant::now()));
			}
			demoted = true;
		}
		if demoted {
			self.evict(Pool::Stills, keep);
		}
	}

	/// Once per frame after painting: a closed viewer releases its full-size pixels at once.
	pub(super) fn end_frame(&mut self) -> usize {
		let mut freed = 0usize;
		let mut returned = std::mem::take(&mut self.returned);
		if !std::mem::take(&mut self.viewer_painted) {
			for (source, slot) in &mut self.slots {
				slot.held.retain_mut(|held| {
					if held.lane == Lane::Inline {
						true
					} else if held.painted_pass > held.viewer_pass {
						// The chat painted it after the viewer did, so it stays on screen.
						held.lane = Lane::Inline;
						returned.push((source.clone(), held.motion, held.size));
						true
					} else {
						freed = freed.saturating_add(held.bytes());
						false
					}
				});
			}
		}
		// Rebalanced only now, so no eviction shifts the indices a paint is still using.
		for (source, motion, size) in returned {
			let pool = self
				.slots
				.get(&source)
				.and_then(|slot| Some(slot.held[slot.index(motion, size)?].pool()));
			if let Some(pool) = pool {
				self.evict(pool, (&source, motion, size));
			}
		}
		freed
	}

	/// Inline animations not played for `IDLE_FRAMES` (scrolled away, or shown in an unfocused
	/// window) fall back to their still, freeing the decoded frames and playback texture. The
	/// frames are requested again once the rendition can play. Entire inline renditions expire
	/// after a minute without painting, even when the still pool has not filled.
	pub(super) fn release_idle(&mut self, now: Instant) -> usize {
		let mut freed = 0usize;
		for slot in self.slots.values_mut() {
			slot.held.retain_mut(|held| {
				if held.lane != Lane::Inline {
					return true;
				}
				if now.saturating_duration_since(held.painted) >= IDLE_TEXTURES {
					freed = freed.saturating_add(held.bytes());
					return false;
				}
				if let Pixels::Playing { still, animation } = &held.pixels
					&& now.saturating_duration_since(animation.played) >= super::IDLE_FRAMES
				{
					freed = freed.saturating_add(animation.bytes);
					held.pixels = Pixels::Still(still.clone());
				}
				true
			});
		}
		freed
	}
	pub(super) fn has_active_animations(&self) -> bool {
		!self.active_animations.is_empty()
	}
	pub(super) fn paint_only_animations(
		&mut self,
		pass: u64,
		now: Instant,
		update: &mut impl FnMut(egui::TextureId, &ColorImage) -> bool,
	) -> (bool, Option<Duration>) {
		let mut next: Option<Duration> = None;
		for source in &self.active_animations {
			let Some(slot) = self.slots.get_mut(source) else {
				continue;
			};
			for held in &mut slot.held {
				if let Pixels::Playing { animation, .. } = &mut held.pixels
					&& animation.painted_pass == pass
				{
					let Some(delay) = animation.paint_only(now, update) else {
						return (false, None);
					};
					held.painted = now;
					next = Some(next.map_or(delay, |cur| cur.min(delay)));
				}
			}
		}
		(true, next)
	}
	pub(super) fn next_release(&self) -> Option<Instant> {
		let now = Instant::now();
		// A crowded GIF retries on a pass, so an otherwise idle window wakes for it too.
		let retries = self
			.slots
			.values()
			.flat_map(|slot| &slot.attempts)
			.filter_map(|(.., attempt)| match attempt {
				Attempt::Crowded(at) => Some(*at + CROWDED_RETRY).filter(|retry| *retry > now),
				_ => None,
			});
		self.slots
			.values()
			.flat_map(|slot| &slot.held)
			.filter(|held| held.lane == Lane::Inline)
			.map(|held| match &held.pixels {
				Pixels::Playing { animation, .. } => {
					(animation.played + super::IDLE_FRAMES).min(held.painted + IDLE_TEXTURES)
				}
				Pixels::Still(_) => held.painted + IDLE_TEXTURES,
			})
			.chain(retries)
			.min()
	}

	/// Whether this media decoded into a multi-frame animation. A webp extension alone
	/// cannot say, so the favorite star asks only once the clip has played.
	pub(super) fn animates(&mut self, media: &model::EmbedMedia) -> bool {
		let Some((raw, true)) = pick(media, true) else {
			return false;
		};
		self.source(raw)
			.is_some_and(|source| self.slots.get(&source).is_some_and(|slot| slot.animated))
	}

	/// False once this clip failed to decode, so a gifv embed can use its GIF or poster instead.
	pub(super) fn playable(&mut self, raw: &str) -> bool {
		self.source(raw).is_none_or(|source| {
			self.slots
				.get(&source)
				.is_none_or(|slot| slot.learned != Learned::Unplayable)
		})
	}

	fn sweep(&mut self, pass: u64) {
		if self.swept_pass == pass {
			return;
		}
		self.swept_pass = pass;
		for slot in self.slots.values_mut() {
			slot.held
				.retain(|held| held.lane == Lane::Inline || held.painted_pass + 1 >= pass);
		}
	}

	#[cfg(any(test, feature = "demo"))]
	fn accept_demo(&mut self, ctx: &egui::Context, rendition: &Rendition) {
		let (width, height) = match rendition.size {
			Size::Exact { width, height } => (width as usize, height as usize),
			Size::Longest(edge) => {
				let (width, height) = fit_edge(320, 180, edge.0);
				(width as usize, height as usize)
			}
		};
		let mut image = ColorImage::filled([width, height], Color32::from_rgb(40, 50, 70));
		for y in 0..height {
			for x in 0..width {
				let (u, v) = (x * 320 / width, y * 180 / height);
				image.pixels_mut()[y * width + x] = if u < 8 || v < 8 || u >= 312 || v >= 172 {
					Color32::WHITE
				} else if u % 40 < 4 || v % 40 < 4 {
					Color32::from_rgb(80, 180, 160)
				} else {
					Color32::from_rgb(40, 50, 70)
				};
			}
		}
		self.slot(&rendition.source)
			.record(rendition.motion, rendition.size, Attempt::Pending);
		self.accept_still(ctx, rendition.clone(), Some(image));
	}
	/// Renditions and accounted bytes per pool: inline stills, inline animations, viewer.
	pub(super) fn usage(&self) -> [(&'static str, usize, usize); 3] {
		let mut usage = [
			("media stills", 0, 0),
			("media animations", 0, 0),
			("media viewer", 0, 0),
		];
		for held in self.slots.values().flat_map(|slot| &slot.held) {
			let entry = &mut usage[match held.pool() {
				Pool::Stills => 0,
				Pool::Frames => 1,
				Pool::Viewer => 2,
			}];
			entry.1 += 1;
			entry.2 += held.bytes();
		}
		usage
	}
}

#[cfg(test)]
impl MediaLibrary {
	fn find(&self, rendition: &Rendition) -> Option<&Held> {
		let slot = self.slots.get(&rendition.source)?;
		slot.held.get(slot.index(rendition.motion, rendition.size)?)
	}
	pub(super) fn texture_id(&self, rendition: &Rendition) -> Option<egui::TextureId> {
		match &self.find(rendition)?.pixels {
			Pixels::Still(still) | Pixels::Playing { still, .. } => Some(still.id()),
		}
	}
	pub(super) fn animation(&mut self, rendition: &Rendition) -> Option<&mut Animation> {
		let slot = self.slots.get_mut(&rendition.source)?;
		let index = slot.index(rendition.motion, rendition.size)?;
		match &mut slot.held[index].pixels {
			Pixels::Playing { animation, .. } => Some(animation),
			Pixels::Still(_) => None,
		}
	}
	pub(super) fn bytes(&self) -> usize {
		self.slots
			.values()
			.flat_map(|slot| &slot.held)
			.map(Held::bytes)
			.sum()
	}
}

pub fn is_motion_video(url: &str) -> bool {
	let path = url.split(['?', '#']).next().unwrap_or(url);
	path.rsplit_once('.').is_some_and(|(_, extension)| {
		extension.eq_ignore_ascii_case("mp4")
			|| extension.eq_ignore_ascii_case("mov")
			|| extension.eq_ignore_ascii_case("m4v")
	})
}

/// Service dimensions of `media`, when it reports both.
fn native_size(media: &model::EmbedMedia) -> Option<[u32; 2]> {
	(media.width > 0 && media.height > 0).then(|| [media.width.min(16384), media.height.min(16384)])
}

fn pick(media: &model::EmbedMedia, animate: bool) -> Option<(&str, bool)> {
	fn path(url: &str) -> &str {
		url.split('?').next().unwrap_or(url)
	}
	// A clip plays its own frames, and its first frame is its still otherwise. The
	// original host may be unfetchable while Discord's proxy is not, so the fetchable
	// one wins when the payload carries both. A still keeps preferring the proxy, which
	// outlives an expired attachment signature.
	let candidates = if animate {
		[media.url.as_deref(), media.proxy_url.as_deref()]
	} else {
		[media.proxy_url.as_deref(), media.url.as_deref()]
	};
	if let Some(video) = candidates
		.into_iter()
		.flatten()
		.find(|url| crate::media_proxy::is_clip_source(url))
	{
		return Some((video, animate));
	}
	let original_gif = media.url.as_deref().filter(|url| {
		let p = path(url);
		animate
			&& crate::media_proxy::is_preview_source(url)
			&& (crate::media_proxy::provider_image(url)
				|| url.starts_with("https://cdn.discordapp.com/")
				|| url.starts_with("https://media.discordapp.net/"))
			&& (p.ends_with(".gif") || p.ends_with(".webp"))
	});
	let raw = original_gif
		.or(media
			.proxy_url
			.as_deref()
			.filter(|url| !is_motion_video(url) && crate::media_proxy::is_preview_source(url)))
		.or(media
			.url
			.as_deref()
			.filter(|url| !is_motion_video(url) && crate::media_proxy::is_preview_source(url)))?;
	// No AVIF decoder exists here, so an AVIF animates only when Discord flags it animated and
	// its proxy renders that as animated WebP. An unflagged AVIF stays a still.
	let may_animate = animate
		&& path(raw).rsplit_once('.').is_some_and(|(_, extension)| {
			extension.eq_ignore_ascii_case("gif")
				|| extension.eq_ignore_ascii_case("webp")
				|| (media.animated && extension.eq_ignore_ascii_case("avif"))
		});
	Some((raw, may_animate))
}

#[cfg(test)]
mod retention_tests {
	use super::*;

	#[test]
	fn pick_prefers_playable_webp_over_still_proxy() {
		let media = model::EmbedMedia {
			url: Some("https://static.klipy.com/ii/synthetic/a1.webp".into()),
			proxy_url: Some("https://images-ext-1.discordapp.net/external/synthetic-proxy-hash/https/static.klipy.com/still.png".into()),
			width: 320,
			height: 240,
			..Default::default()
		};
		let picked = pick(&media, true).expect("playable webp selected");
		assert_eq!(picked.0, "https://static.klipy.com/ii/synthetic/a1.webp");
		assert!(picked.1);
	}

	fn load(library: &mut MediaLibrary, ctx: &egui::Context, index: usize) -> Rendition {
		let source = library
			.source(&format!(
				"https://cdn.discordapp.com/attachments/1/{index}/photo.png"
			))
			.unwrap();
		let (rendition, _) = library.want(
			&source,
			false,
			Size::Exact {
				width: 512,
				height: 288,
			},
			Lane::Inline,
			Instant::now(),
		);
		library
			.slot(&source)
			.record(rendition.motion, rendition.size, Attempt::Pending);
		assert!(library.accept_still(
			ctx,
			rendition.clone(),
			Some(ColorImage::filled([512, 288], Color32::WHITE))
		));
		rendition
	}

	/// A clip on a host the worker refuses arrives with Discord's proxy beside it.
	#[test]
	fn a_clip_from_an_unfetchable_host_is_drawn_through_discords_proxy() {
		let clip = model::EmbedMedia {
			url: Some("https://www.example.org/reels/synthetic/clip.mp4".into()),
			proxy_url: Some(
				"https://images-ext-1.discordapp.net/external/synthetic-proxy-hash/https/www.example.org/reels/synthetic/clip.mp4"
					.into(),
			),
			width: 640,
			height: 1136,
			..Default::default()
		};
		assert_eq!(
			pick(&clip, true),
			clip.proxy_url.as_deref().map(|url| (url, true))
		);
		assert_eq!(
			pick(&clip, false),
			clip.proxy_url.as_deref().map(|url| (url, false)),
			"A still of a clip is its first frame"
		);
		let rejected = model::EmbedMedia {
			proxy_url: None,
			..clip.clone()
		};
		for animate in [false, true] {
			assert_eq!(pick(&rejected, animate), None);
			let with_poster = model::EmbedMedia {
				proxy_url: Some("https://media.discordapp.net/attachments/1/2/poster.png".into()),
				..rejected.clone()
			};
			assert_eq!(
				pick(&with_poster, animate),
				with_poster.proxy_url.as_deref().map(|url| (url, false))
			);
		}
		let attachment = model::EmbedMedia {
			url: Some("https://cdn.discordapp.com/attachments/1/2/clip.mp4".into()),
			proxy_url: clip.proxy_url.clone(),
			..clip
		};
		assert_eq!(
			pick(&attachment, true),
			attachment.url.as_deref().map(|url| (url, true))
		);
		assert_eq!(
			pick(&attachment, false),
			attachment.proxy_url.as_deref().map(|url| (url, false)),
			"A still of an attachment clip keeps going through the proxy"
		);
		let forwarded = model::EmbedMedia {
			url: Some("https://cdn.discordapp.com/attachments/1/2/3/clip.mp4?hm=signed".into()),
			proxy_url: None,
			..attachment
		};
		assert_eq!(
			pick(&forwarded, true),
			forwarded.url.as_deref().map(|url| (url, true))
		);
		for malformed in [
			"https://cdn.discordapp.com/attachments/1/not-an-id/3/clip.mp4",
			"https://cdn.discordapp.com/attachments/1/2/3/4/clip.mp4",
		] {
			let invalid = model::EmbedMedia {
				url: Some(malformed.into()),
				..forwarded.clone()
			};
			assert_eq!(pick(&invalid, true), None);
		}
	}

	/// An AVIF cannot be decoded here, so only the IS_ANIMATED flag may ask for its animation.
	#[test]
	fn an_avif_animates_only_when_flagged_animated() {
		let avif = model::EmbedMedia {
			url: Some(
				"https://cdn.discordapp.com/attachments/1/2/synthetic.avif?ex=1&is=2&hm=3".into(),
			),
			proxy_url: Some(
				"https://media.discordapp.net/attachments/1/2/synthetic.avif?ex=1&is=2&hm=3".into(),
			),
			width: 320,
			height: 240,
			..Default::default()
		};
		assert_eq!(pick(&avif, true).map(|(_, animate)| animate), Some(false));
		let flagged = model::EmbedMedia {
			animated: true,
			..avif
		};
		assert_eq!(pick(&flagged, true).map(|(_, animate)| animate), Some(true));
		assert_eq!(
			pick(&flagged, false).map(|(_, animate)| animate),
			Some(false)
		);
	}

	#[test]
	fn a_gif_whose_animation_fails_falls_back_to_its_still() {
		let ctx = egui::Context::default();
		let mut library = MediaLibrary::default();
		let source = library
			.source("https://cdn.discordapp.com/attachments/1/2/large.gif?ex=1&is=2&hm=3")
			.unwrap();
		let size = Size::Exact {
			width: 435,
			height: 350,
		};
		let (animated, choice) = library.want(&source, true, size, Lane::Inline, Instant::now());
		assert_eq!(animated.motion, Motion::Animated);
		assert!(choice.request);
		library
			.slot(&source)
			.record(Motion::Animated, size, Attempt::Pending);
		assert!(library.accept_still(&ctx, animated, None));
		let (still, choice) = library.want(&source, true, size, Lane::Inline, Instant::now());
		assert_eq!(still.motion, Motion::Still);
		assert!(choice.request, "The still is requested right away");
	}

	#[test]
	fn offscreen_still_expires_and_can_be_requested_again() {
		let ctx = egui::Context::default();
		let mut library = MediaLibrary::default();
		let rendition = load(&mut library, &ctx, 1);
		ctx.tex_manager().write().take_delta().clear();
		let painted = library.find(&rendition).unwrap().painted;
		assert_eq!(library.next_release(), Some(painted + IDLE_TEXTURES));
		library.release_idle(painted + IDLE_TEXTURES - Duration::from_millis(1));
		assert!(library.texture_id(&rendition).is_some());
		library.release_idle(painted + IDLE_TEXTURES);
		assert_eq!(library.bytes(), 0);
		assert!(library.next_release().is_none());
		let mut delta = ctx.tex_manager().write().take_delta();
		assert_eq!(delta.free.len(), 1);
		delta.clear();
		let (_, choice) = library.want(
			&rendition.source,
			false,
			rendition.size,
			Lane::Inline,
			Instant::now(),
		);
		assert!(choice.request);
		assert!(choice.base.is_none());
		load(&mut library, &ctx, 1);
		assert!(library.texture_id(&rendition).is_some());
	}

	#[test]
	fn painting_refreshes_the_still_deadline_and_viewer_is_exempt() {
		let ctx = egui::Context::default();
		let mut library = MediaLibrary::default();
		let visible = load(&mut library, &ctx, 1);
		let hidden = load(&mut library, &ctx, 2);
		let viewer = load(&mut library, &ctx, 3);
		let now = Instant::now();
		for slot in library.slots.values_mut() {
			for held in &mut slot.held {
				held.painted = now - IDLE_TEXTURES;
			}
		}
		library.slots.get_mut(&viewer.source).unwrap().held[0].lane = Lane::Viewer;
		drop(library.texture(&visible.source, 0, &ctx, false, false, Lane::Inline));
		library.release_idle(Instant::now());
		assert!(library.texture_id(&visible).is_some());
		assert!(library.texture_id(&hidden).is_none());
		assert!(library.texture_id(&viewer).is_some());
		assert_eq!(
			library.next_release(),
			Some(library.find(&visible).unwrap().painted + IDLE_TEXTURES)
		);
		library.release_idle(Instant::now() + IDLE_TEXTURES);
		assert!(library.texture_id(&visible).is_none());
		assert!(library.texture_id(&viewer).is_some());
		assert!(library.next_release().is_none());
		assert!(library.end_frame() >= 512 * 288 * 4);
		assert_eq!(
			library.bytes(),
			0,
			"Closed viewers still release immediately"
		);
	}

	/// More visible GIFs than the frame pool holds kept evicting each other whole, so the
	/// earliest painted (top of the chat) dropped to the placeholder and reloaded in a loop.
	#[test]
	fn a_full_frame_pool_keeps_every_visible_gif_on_screen() {
		let ctx = egui::Context::default();
		let mut library = MediaLibrary::default();
		let size = Size::Exact {
			width: 64,
			height: 64,
		};
		let play = |library: &mut MediaLibrary, index: usize| {
			let source = library
				.source(&format!(
					"https://cdn.discordapp.com/attachments/1/{index}/card.gif"
				))
				.unwrap();
			let (rendition, _) = library.want(&source, true, size, Lane::Inline, Instant::now());
			assert_eq!(rendition.motion, Motion::Animated);
			library
				.slot(&source)
				.record(rendition.motion, size, Attempt::Pending);
			let frame = || Arc::new(ColorImage::filled([64, 64], Color32::WHITE));
			assert!(library.accept_still(&ctx, rendition.clone(), Some((*frame()).clone())));
			library.accept_frames(
				rendition.clone(),
				vec![
					(Duration::from_millis(100), frame()),
					(Duration::from_millis(100), frame()),
				],
			);
			rendition
		};
		let cards: Vec<_> = (0..=INLINE_ANIMATIONS)
			.map(|index| play(&mut library, index))
			.collect();
		let playing = |library: &MediaLibrary| {
			cards
				.iter()
				.filter(|card| library.find(card).is_some_and(Held::playing))
				.count()
		};
		for card in &cards {
			assert!(
				library.texture_id(card).is_some(),
				"No visible GIF loses its still"
			);
			let (_, choice) = library.want(&card.source, true, size, Lane::Inline, Instant::now());
			assert!(choice.base.is_some());
			assert!(
				!choice.request,
				"A crowded GIF does not decode again at once"
			);
		}
		assert_eq!(playing(&library), INLINE_ANIMATIONS);
		let retry =
			match library.slots[&cards.last().unwrap().source].attempt(Motion::Animated, size) {
				Some(Attempt::Crowded(at)) => at + CROWDED_RETRY,
				_ => panic!("the newcomer waits as crowded"),
			};
		let later = Instant::now() + IDLE_TEXTURES * 10;
		for held in library.slots.values_mut().flat_map(|slot| &mut slot.held) {
			held.painted = later;
			if let Pixels::Playing { animation, .. } = &mut held.pixels {
				animation.played = later;
			}
		}
		assert_eq!(
			library.next_release(),
			Some(retry),
			"An idle window wakes for the crowded retry"
		);

		// Scrolling the first card away lets the crowded one play once it retries.
		library.swept_pass = 10;
		for card in &cards[1..] {
			library.slots.get_mut(&card.source).unwrap().held[0].painted_pass = 10;
		}
		let crowded = cards.last().unwrap();
		library
			.slot(&crowded.source)
			.record(Motion::Animated, size, Attempt::Pending);
		let frame = || Arc::new(ColorImage::filled([64, 64], Color32::WHITE));
		library.accept_frames(
			crowded.clone(),
			vec![
				(Duration::from_millis(100), frame()),
				(Duration::from_millis(100), frame()),
			],
		);
		assert!(library.find(crowded).is_some_and(Held::playing));
		assert!(!library.find(&cards[0]).is_some_and(Held::playing));
		assert!(
			library.texture_id(&cards[0]).is_some(),
			"The offscreen GIF keeps its still"
		);

		// A sharper size of a visible GIF replaces its own blurrier size, not a neighbour.
		let resized = Size::Exact {
			width: 128,
			height: 128,
		};
		let (sharp, _) = library.want(
			&cards[2].source,
			true,
			resized,
			Lane::Inline,
			Instant::now(),
		);
		library
			.slot(&cards[2].source)
			.record(Motion::Animated, resized, Attempt::Pending);
		let big = || Arc::new(ColorImage::filled([128, 128], Color32::WHITE));
		assert!(library.accept_still(&ctx, sharp.clone(), Some((*big()).clone())));
		library.accept_frames(
			sharp.clone(),
			vec![
				(Duration::from_millis(100), big()),
				(Duration::from_millis(100), big()),
			],
		);
		assert!(library.find(&sharp).is_some_and(Held::playing));
		assert!(!library.find(&cards[2]).is_some_and(Held::playing));
		let (_, choice) = library.want(
			&cards[2].source,
			true,
			resized,
			Lane::Viewer,
			Instant::now(),
		);
		assert!(
			!choice.request,
			"The playing resized GIF is not marked crowded"
		);
		// A stale crowded marker on the smaller size must not re-decode what the larger one covers.
		library.slot(&cards[2].source).record(
			Motion::Animated,
			size,
			Attempt::Crowded(Instant::now()),
		);
		let (_, choice) = library.want(&cards[2].source, true, size, Lane::Viewer, Instant::now());
		assert!(
			!choice.request,
			"A playing larger rendition already satisfies the viewer"
		);
		assert!(
			cards[3..]
				.iter()
				.all(|card| library.find(card).is_some_and(Held::playing))
		);

		// Opening a crowded GIF in the viewer plays it at once, from the shared rendition.
		let opened = play(&mut library, 1000);
		assert!(!library.find(&opened).is_some_and(Held::playing));
		let (viewer, choice) =
			library.want(&opened.source, true, size, Lane::Viewer, Instant::now());
		assert!(
			choice.request,
			"Inline crowding does not hold the viewer back"
		);
		library
			.slot(&opened.source)
			.record(Motion::Animated, size, Attempt::Pending);
		let before = playing(&library);
		library.accept_frames(
			viewer.clone(),
			vec![
				(Duration::from_millis(100), frame()),
				(Duration::from_millis(100), frame()),
			],
		);
		let held = library.find(&viewer).unwrap();
		assert!(held.playing());
		assert!(
			held.pool() == Pool::Viewer,
			"The viewer plays from its own budget"
		);
		assert_eq!(
			playing(&library),
			before,
			"No chat GIF stops for the viewer"
		);

		// Closing the viewer while the chat paints the same rendition keeps it on screen.
		while ctx.cumulative_pass_nr() <= library.swept_pass {
			ctx.run_ui(egui::RawInput::default(), |_| {})
				.textures_delta
				.clear();
		}
		let index = library.slots[&opened.source]
			.index(Motion::Animated, size)
			.unwrap();
		drop(library.texture(&opened.source, index, &ctx, true, false, Lane::Inline));
		library.end_frame();
		assert!(
			library.texture_id(&viewer).is_some(),
			"Closing the viewer does not drop a GIF the chat still shows"
		);
		assert!(library.find(&viewer).unwrap().lane == Lane::Inline);

		// Once the viewer stops painting it, the chat takes it back within the frame budget.
		while ctx.cumulative_pass_nr() <= library.swept_pass + 1 {
			ctx.run_ui(egui::RawInput::default(), |_| {})
				.textures_delta
				.clear();
		}
		let index = library.slots[&opened.source]
			.index(Motion::Animated, size)
			.unwrap();
		drop(library.texture(&opened.source, index, &ctx, true, false, Lane::Inline));
		library.end_frame();
		assert!(library.find(&viewer).unwrap().lane == Lane::Inline);
		let frames = library
			.slots
			.values()
			.flat_map(|slot| &slot.held)
			.filter(|held| held.pool() == Pool::Frames)
			.count();
		assert!(frames <= INLINE_ANIMATIONS);
	}

	/// The chat taking a rendition back from the viewer mid-fade must not evict a sibling before
	/// the paint has both textures, since that would shift the index of the sharper one.
	#[test]
	fn a_returned_viewer_rendition_keeps_both_fade_textures() {
		let ctx = egui::Context::default();
		let mut library = MediaLibrary::default();
		let square = |side: u32| Size::Exact {
			width: side,
			height: side,
		};
		let accept = |library: &mut MediaLibrary, index: usize, side: u32, lane: Lane| {
			let source = library
				.source(&format!(
					"https://cdn.discordapp.com/attachments/1/{index}/photo.png"
				))
				.unwrap();
			let (rendition, _) = library.want(&source, false, square(side), lane, Instant::now());
			library
				.slot(&source)
				.record(rendition.motion, rendition.size, Attempt::Pending);
			let image = ColorImage::filled([side as usize; 2], Color32::WHITE);
			assert!(library.accept_still(&ctx, rendition.clone(), Some(image)));
			rendition
		};
		let small = accept(&mut library, 0, 64, Lane::Inline);
		let shared = accept(&mut library, 0, 128, Lane::Viewer);
		let sharp = accept(&mut library, 0, 256, Lane::Inline);
		for index in 1..=INLINE_STILLS - 2 {
			accept(&mut library, index, 1, Lane::Inline);
		}
		while ctx.cumulative_pass_nr() < 2 {
			ctx.run_ui(egui::RawInput::default(), |_| {})
				.textures_delta
				.clear();
		}

		let source = &sharp.source;
		let arrived = library.find(&sharp).unwrap().arrived;
		let (_, choice) = library.want(source, false, sharp.size, Lane::Inline, arrived);
		let (fade, _) = choice.fade.expect("the sharper rendition fades in");
		let sharp_texture = library.texture_id(&sharp);
		let (base, _) = library.texture(
			source,
			choice.base.unwrap(),
			&ctx,
			false,
			false,
			Lane::Inline,
		);
		let (over, _) = library.texture(source, fade, &ctx, false, false, Lane::Inline);
		assert_eq!(base.map(|t| t.id()), library.texture_id(&shared));
		assert!(sharp_texture.is_some());
		assert_eq!(over.map(|t| t.id()), sharp_texture);

		library.end_frame();
		assert!(
			library.find(&small).is_none(),
			"The still pool is rebalanced once painting is done"
		);
		assert!(library.find(&shared).is_some() && library.find(&sharp).is_some());
	}

	#[test]
	#[ignore = "release retained-texture workload; no window, network or account"]
	fn still_memory_workload() {
		let ctx = egui::Context::default();
		let mut library = MediaLibrary::default();
		for index in 0..160 {
			load(&mut library, &ctx, index);
			// Consume uploads as a renderer would; pending upload pixels are a separate cost.
			ctx.tex_manager().write().take_delta().clear();
		}
		let peak = library.bytes();
		// Navigate to a text-only view, then advance the maintenance clock by a minute.
		library.release_idle(Instant::now() + Duration::from_secs(61));
		println!(
			"still memory workload: peak_bytes={peak} settled_bytes={}",
			library.bytes()
		);
	}
}

impl Avatars {
	/// Synchronized favorite whose media is a clip or a Discord-hosted file: it plays like a
	/// gifv embed, covering its picker tile. False while nothing is painted yet.
	pub(crate) fn paint_gif_media(
		&mut self,
		ui: &mut egui::Ui,
		gif: &model::Gif,
		rect: egui::Rect,
		demo: bool,
	) -> bool {
		if model::valid_discord_media_url(&gif.preview)
			&& let Ok(url) = url::Url::parse(&gif.preview)
			&& url.path().starts_with("/attachments/")
			&& !url.query_pairs().any(|(key, _)| key == "hm")
		{
			// Synced attachment favorites lost their signature; requests cannot refresh it.
			return false;
		}
		// Synced favorites without dimensions carry a 1×1 layout placeholder, not a size.
		let native = (gif.width > 1 || gif.height > 1).then_some([gif.width, gif.height]);
		let [width, height] = native.unwrap_or_default();
		let media = model::EmbedMedia {
			url: Some(gif.preview.clone()),
			width,
			height,
			..Default::default()
		};
		!matches!(
			self.paint_media(ui, &media, None, None, rect, native, demo, Surface::Tile),
			Quality::Placeholder { .. }
		)
	}

	pub(crate) fn decoded_longest_side(&mut self, media: &model::EmbedMedia) -> Option<u32> {
		self.largest_held(media)
			.map(|[width, height]| width.max(height))
	}

	/// Service dimensions when present, otherwise the largest decoded rendition.
	pub(crate) fn media_dimensions(&mut self, media: &model::EmbedMedia) -> Option<[u32; 2]> {
		if media.width > 0 && media.height > 0 {
			return Some([media.width.min(16384), media.height.min(16384)]);
		}
		self.largest_held(media)
	}

	fn largest_held(&mut self, media: &model::EmbedMedia) -> Option<[u32; 2]> {
		let (raw, _) = pick(media, self.animate_gifs)?;
		let source = self.media.source(raw)?;
		self.media
			.slots
			.get(&source)?
			.held
			.iter()
			.map(|held| {
				let texture = match &held.pixels {
					Pixels::Still(still) | Pixels::Playing { still, .. } => still,
				};
				let [width, height] = texture.resolution();
				[width as u32, height as u32]
			})
			.max_by_key(|[width, height]| u64::from(*width) * u64::from(*height))
	}

	/// Whether this picture turned out to animate. Used for webp attachments, whose
	/// extension does not tell a still from a clip.
	pub(crate) fn media_animates(&mut self, media: &model::EmbedMedia) -> bool {
		self.media.animates(media)
	}

	pub(crate) fn show_media(
		&mut self,
		ui: &mut egui::Ui,
		media: &model::EmbedMedia,
		max_size: egui::Vec2,
		demo: bool,
		surface: Surface,
	) -> Shown {
		self.show_media_with(ui, media, None, None, max_size, demo, surface)
	}

	/// Like `show_media`, with `motion` naming separate media that plays the same picture,
	/// such as a GIF embed's clip behind its poster. With Animate GIFs off, a hovered or
	/// opened picture plays from `motion` (or from `media` itself when `None`).
	/// `fallback` contributes cached stills only while the primary source loads.
	#[allow(clippy::too_many_arguments)]
	pub(crate) fn show_media_with(
		&mut self,
		ui: &mut egui::Ui,
		media: &model::EmbedMedia,
		motion: Option<&model::EmbedMedia>,
		fallback: Option<&model::EmbedMedia>,
		max_size: egui::Vec2,
		demo: bool,
		surface: Surface,
	) -> Shown {
		let viewer = surface == Surface::Viewer;
		let bound = surface.point_limit();
		let max_size = egui::vec2(
			max_size.x.min(ui.available_width()).clamp(1.0, bound),
			max_size.y.clamp(1.0, bound),
		);
		let native = native_size(media);
		let original = self
			.media_dimensions(media)
			.map_or(egui::vec2(320.0, 180.0), |[width, height]| {
				egui::vec2(width as f32, height as f32)
			});
		let scale = (max_size.x / original.x).min(max_size.y / original.y).min(
			if surface.allows_upscale() || native.is_none() {
				f32::INFINITY
			} else {
				1.0
			},
		);
		let size = if surface.covers() {
			max_size
		} else {
			(original * scale).max(egui::vec2(1.0, 1.0))
		};
		let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
		let quality = if ui.is_rect_visible(rect) {
			self.paint_media(ui, media, motion, fallback, rect, native, demo, surface)
		} else {
			Quality::Placeholder { failed: false }
		};
		let label = if viewer && quality == Quality::Upgrading {
			"Embedded image, loading full quality"
		} else {
			"Embedded image"
		};
		response
			.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, ui.is_enabled(), label));
		Shown { response, quality }
	}

	/// Renders a concealed spoiler image at its normal inline size using a blurred preview
	/// (ThumbHash when present, otherwise a tiny blurred still) and a click-to-reveal overlay.
	pub(crate) fn show_spoiler_media(
		&mut self,
		ui: &mut egui::Ui,
		media: &model::EmbedMedia,
		max_size: egui::Vec2,
		demo: bool,
		surface: Surface,
	) -> egui::Response {
		let bound = surface.point_limit();
		let max_size = egui::vec2(
			max_size.x.min(ui.available_width()).clamp(1.0, bound),
			max_size.y.clamp(1.0, bound),
		);
		let native = (media.width > 0 && media.height > 0)
			.then(|| [media.width.min(16384), media.height.min(16384)]);
		let original = self
			.media_dimensions(media)
			.map_or(egui::vec2(320.0, 180.0), |[width, height]| {
				egui::vec2(width as f32, height as f32)
			});
		let scale = (max_size.x / original.x).min(max_size.y / original.y).min(
			if surface.allows_upscale() || native.is_none() {
				f32::INFINITY
			} else {
				1.0
			},
		);
		let size = if surface.covers() {
			max_size
		} else {
			(original * scale).max(egui::vec2(1.0, 1.0))
		};
		let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
		if ui.is_rect_visible(rect) {
			let cover = surface.covers();
			let radius = if cover { 8 } else { 5 };
			let painted = self.paint_placeholder(ui, &media.placeholder, rect, radius, cover)
				|| self.paint_blurred_source(ui, media, rect, native, radius, cover, demo);
			if !painted {
				let colors = crate::design::palette(ui);
				ui.painter().rect_filled(rect, radius, colors.canvas);
			}
			crate::attachments::paint_spoiler_overlay(
				ui,
				rect,
				radius,
				response.hovered() || response.has_focus(),
			);
		}
		let hint = crate::i18n::translate("attachments-reveal-spoiler-hint");
		response.widget_info(|| {
			egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), hint.clone())
		});
		response
			.on_hover_cursor(egui::CursorIcon::PointingHand)
			.on_hover_text(hint)
	}

	#[allow(clippy::too_many_arguments)]
	fn paint_blurred_source(
		&mut self,
		ui: &mut egui::Ui,
		media: &model::EmbedMedia,
		rect: egui::Rect,
		native: Option<[u32; 2]>,
		radius: u8,
		cover: bool,
		demo: bool,
	) -> bool {
		let Some((raw, _)) = pick(media, false) else {
			return false;
		};
		let Some(source) = self.media.source(raw) else {
			return false;
		};
		let pass = ui.ctx().cumulative_pass_nr();
		self.media.sweep(pass);
		if let Some(blurred) = self.media.slot(&source).blurred.clone() {
			paint_texture(ui, &blurred, rect, radius, cover, Color32::WHITE);
			return true;
		}
		let size = Size::new(
			Edge::for_target(64.0, native.map(|[width, height]| width.max(height))),
			native,
		);
		let rendition = Rendition {
			source: source.clone(),
			motion: Motion::Still,
			size,
			lane: Lane::Inline,
		};
		self.media.slot(&source).wants_blur = true;
		#[cfg(any(test, feature = "demo"))]
		if demo {
			self.media.accept_demo(ui.ctx(), &rendition);
			if let Some(blurred) = self.media.slot(&source).blurred.clone() {
				paint_texture(ui, &blurred, rect, radius, cover, Color32::WHITE);
				return true;
			}
		}
		let now = Instant::now();
		let attempt = self.media.slot(&source).attempt(Motion::Still, size);
		let should_request = match attempt {
			Some(Attempt::Pending | Attempt::Rejected) => false,
			Some(Attempt::Failed(at)) => now.saturating_duration_since(at) >= RETRY,
			Some(Attempt::Crowded(at)) => now.saturating_duration_since(at) >= CROWDED_RETRY,
			None => true,
		};
		if !demo
			&& (!self.viewport_pending.is_empty()
				|| matches!(attempt, Some(Attempt::Pending))
				|| should_request)
		{
			let key = rendition.key();
			self.touch_viewport_pending(&key);
			if should_request && self.requests.len() < REQUESTS {
				self.request_viewport_key(key);
				self.media
					.slot(&source)
					.record(Motion::Still, size, Attempt::Pending);
			}
		}
		false
	}

	#[allow(clippy::too_many_arguments)]
	fn paint_media(
		&mut self,
		ui: &mut egui::Ui,
		media: &model::EmbedMedia,
		motion: Option<&model::EmbedMedia>,
		fallback: Option<&model::EmbedMedia>,
		rect: egui::Rect,
		native: Option<[u32; 2]>,
		demo: bool,
		surface: Surface,
	) -> Quality {
		let cover = surface.covers();
		let viewer = surface == Surface::Viewer;
		let radius = if cover { 8 } else { 5 };
		let Some((source, may_animate)) = pick(media, self.animate_gifs)
			.and_then(|(raw, may_animate)| Some((self.media.source(raw)?, may_animate)))
		else {
			if surface != Surface::Tile {
				self.paint_stand_in(ui, media, rect, radius, cover, demo, false);
			}
			return Quality::Placeholder { failed: true };
		};
		let now = Instant::now();
		let pass = ui.ctx().cumulative_pass_nr();
		self.media.sweep(pass);
		let ppp = ui.ctx().pixels_per_point();
		let size_for = |native: Option<[u32; 2]>, heic: bool| {
			if viewer && (heic || native.is_none()) {
				// Use the maximum existing rendition instead of treating a thumbnail as native size.
				return Size::Longest(Edge::for_target(4096.0, None));
			}
			let needed = match native {
				Some([width, height]) => {
					let (width, height) = (width as f32, height as f32);
					let (x, y) = (rect.width() / width, rect.height() / height);
					width.max(height) * if cover { x.max(y) } else { x.min(y) } * ppp
				}
				None => rect.size().max_elem() * ppp,
			};
			Size::new(
				Edge::for_target(needed, native.map(|[width, height]| width.max(height))),
				native,
			)
		};
		let heic = source
			.as_str()
			.split('?')
			.next()
			.and_then(|path| path.rsplit_once('.'))
			.is_some_and(|(_, ext)| {
				ext.eq_ignore_ascii_case("heic") || ext.eq_ignore_ascii_case("heif")
			});
		let size = size_for(native, heic);
		let lane = surface.lane();
		self.media.viewer_painted |= viewer;
		let (want, choice) = self
			.media
			.want(&source, may_animate && !demo, size, lane, now);
		#[cfg(any(test, feature = "demo"))]
		let choice = if demo && choice.quality != Quality::Full {
			self.media.accept_demo(ui.ctx(), &want);
			self.media.want(&source, false, size, lane, now).1
		} else {
			choice
		};
		let focused = ui.ctx().input(|input| input.focused);
		let playing = self.animate_gifs && focused;
		// A shown still waits for playback before asking for frames, so an unfocused window
		// does not decode frames that would only be released again unplayed.
		let deferred = want.motion == Motion::Animated && !playing && choice.base.is_some();
		if !self.viewport_pending.is_empty() || (choice.request && !deferred && !demo) {
			let key = want.key();
			if surface != Surface::Viewer {
				self.touch_viewport_pending(&key);
			}
			if choice.request && !deferred && !demo && self.requests.len() < REQUESTS {
				if surface == Surface::Viewer {
					self.requests.push(key);
				} else {
					self.request_viewport_key(key);
				}
				self.media
					.slot(&source)
					.record(want.motion, want.size, Attempt::Pending);
			}
		}
		// With Animate GIFs off, a hovered or opened GIF plays its animated rendition. The
		// still above stays exactly as it was and is painted until the frames arrive.
		let wanted =
			!demo && self.plays_on_hover(ui.ctx(), viewer || ui.rect_contains_pointer(rect));
		let alt = wanted
			.then(|| pick(motion.unwrap_or(media), true))
			.flatten()
			.filter(|(_, may_animate)| *may_animate)
			.and_then(|(raw, _)| self.media.source(raw))
			.map(|source| {
				let native = motion.map_or(native, native_size);
				self.media
					.want(&source, true, size_for(native, false), lane, now)
			})
			.filter(|(rendition, _)| rendition.motion == Motion::Animated);
		if let Some((rendition, alt_choice)) = &alt {
			let key = rendition.key();
			if !viewer {
				self.touch_viewport_pending(&key);
			}
			if alt_choice.request && self.requests.len() < REQUESTS {
				if viewer {
					self.requests.push(key);
				} else {
					self.request_viewport_key(key);
				}
				self.media.slot(&rendition.source).record(
					Motion::Animated,
					rendition.size,
					Attempt::Pending,
				);
			}
		}
		self.sync_pass(pass);
		let paint_only = self.paint_only;
		let mut next_delay: Option<Duration> = None;
		let mut texture = |index| {
			let (tex, delay) =
				self.media
					.texture(&source, index, ui.ctx(), playing, paint_only, lane);
			if let Some(delay) = delay {
				next_delay = Some(next_delay.map_or(delay, |cur| cur.min(delay)));
			}
			tex
		};
		let mut base = choice.base.and_then(&mut texture);
		let mut fade = choice
			.fade
			.and_then(|(index, progress)| Some((texture(index)?, progress)));
		let mut quality = choice.quality;
		if let Some((rendition, alt_choice)) = &alt {
			// Painted every pass, so the viewer keeps the entry its frames arrive into.
			let shown = alt_choice.base.and_then(|index| {
				let (texture, delay) =
					self.media
						.texture(&rendition.source, index, ui.ctx(), true, paint_only, lane);
				if let Some(delay) = delay {
					next_delay = Some(next_delay.map_or(delay, |cur| cur.min(delay)));
				}
				texture
			});
			if (alt_choice.quality == Quality::Full || base.is_none())
				&& let Some(shown) = shown
			{
				base = Some(shown);
				fade = None;
				quality = alt_choice.quality;
			}
		}
		// A different admitted moving source may still be loading. Reuse already
		// decoded opening textures without requesting another source or replacing the
		// primary request. Prefer the same display order as a normal still.
		if base.is_none()
			&& let Some(fallback) = fallback
		{
			for raw in [fallback.proxy_url.as_deref(), fallback.url.as_deref()]
				.into_iter()
				.flatten()
			{
				if !crate::media_proxy::is_preview_source(raw) {
					continue;
				}
				let Some(fallback_source) = self.media.source(raw) else {
					continue;
				};
				if fallback_source == source {
					continue;
				}
				let index = self.media.slots.get(&fallback_source).and_then(|slot| {
					choose(slot, Motion::Still, size, now)
						.base
						.or_else(|| choose(slot, Motion::Animated, size, now).base)
				});
				if let Some(index) = index {
					base = self
						.media
						.texture(&fallback_source, index, ui.ctx(), false, paint_only, lane)
						.0;
					if base.is_some() {
						quality = if matches!(quality, Quality::Placeholder { failed: true }) {
							Quality::Degraded
						} else {
							Quality::Upgrading
						};
						break;
					}
				}
			}
		}
		self.record_paint_only_delay(next_delay);
		let loading = matches!(
			quality,
			Quality::Upgrading | Quality::Placeholder { failed: false }
		);
		let dim = match fade {
			Some((_, progress)) => 1.0 - progress,
			None if loading => 1.0,
			None => 0.0,
		};
		let painted = match &base {
			Some(texture) => Some(paint_texture(
				ui,
				texture,
				rect,
				radius,
				cover,
				Color32::WHITE,
			)),
			None if surface == Surface::Tile => None,
			None => {
				let failed = quality == Quality::Placeholder { failed: true };
				match self.paint_stand_in(ui, media, rect, radius, cover, demo, failed) {
					StandIn::ThumbHash => Some(rect),
					StandIn::Label => None,
				}
			}
		};
		if viewer
			&& dim > 0.0
			&& let Some(painted) = painted
		{
			ui.painter().rect_filled(
				painted,
				radius,
				Color32::from_black_alpha((DIM * dim) as u8),
			);
		}
		if let Some((texture, progress)) = &fade {
			paint_texture(
				ui,
				texture,
				rect,
				radius,
				cover,
				Color32::WHITE.gamma_multiply(*progress),
			);
			ui.ctx().request_repaint();
		}
		quality
	}

	#[allow(clippy::too_many_arguments)]
	fn paint_stand_in(
		&mut self,
		ui: &mut egui::Ui,
		media: &model::EmbedMedia,
		rect: egui::Rect,
		radius: u8,
		cover: bool,
		demo: bool,
		failed: bool,
	) -> StandIn {
		let colors = crate::design::palette(ui);
		if self.paint_placeholder(ui, &media.placeholder, rect, radius, cover) {
			return StandIn::ThumbHash;
		}
		ui.painter().rect_filled(rect, 5, colors.canvas);
		#[cfg(any(test, feature = "demo"))]
		if demo {
			let ridge = vec![
				rect.left_bottom(),
				rect.left_center(),
				rect.center_top() + egui::vec2(0.0, rect.height() * 0.35),
				rect.right_bottom(),
			];
			ui.painter().add(egui::Shape::convex_polygon(
				ridge,
				colors.accent.gamma_multiply(0.4),
				egui::Stroke::NONE,
			));
			ui.painter().circle_filled(
				rect.min + rect.size() * egui::vec2(0.8, 0.25),
				rect.height() * 0.08,
				colors.accent,
			);
		}
		if rect.width() >= 100.0 && rect.height() >= 32.0 {
			ui.painter().text(
				rect.center(),
				egui::Align2::CENTER_CENTER,
				if demo {
					"Synthetic preview"
				} else if failed {
					"Preview unavailable"
				} else {
					"Image preview"
				},
				egui::FontId::proportional(11.0),
				colors.muted,
			);
		}
		StandIn::Label
	}
}

#[cfg(feature = "demo")]
pub fn debug_heic_layout_check() {
	let ctx = egui::Context::default();
	let mut images = Avatars::default();
	let media = model::EmbedMedia {
		url: Some("https://cdn.discordapp.com/attachments/1/2/photo.heic".into()),
		..Default::default()
	};
	let frame = |images: &mut Avatars, surface| {
		let mut rect = egui::Rect::NOTHING;
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(1000.0, 800.0),
				)),
				..Default::default()
			},
			|ui| {
				rect = images
					.show_media(ui, &media, egui::vec2(550.0, 350.0), false, surface)
					.response
					.rect;
			},
		);
		output.drop_without_applying_deltas();
		rect
	};
	frame(&mut images, Surface::Inline);
	let key = images.take_requests().pop().unwrap();
	images.accept(
		&ctx,
		key,
		Some(ColorImage::filled([300, 225], Color32::WHITE)),
	);
	let rect = frame(&mut images, Surface::Inline);
	assert!((rect.width() / rect.height() - 4.0 / 3.0).abs() < 0.01);
	assert!((rect.height() - 350.0).abs() < 0.01);
	assert_eq!(images.media_dimensions(&media), Some([300, 225]));
	images.take_requests();
	frame(&mut images, Surface::Viewer);
	let key = images.take_requests().pop().unwrap();
	assert!(key.starts_with("media:vs:e4096:"), "{key}");
	images.accept(
		&ctx,
		key,
		Some(ColorImage::filled([1024, 768], Color32::WHITE)),
	);
	assert_eq!(images.media_dimensions(&media), Some([1024, 768]));
	let rect = frame(&mut images, Surface::Viewer);
	assert!((rect.width() / rect.height() - 4.0 / 3.0).abs() < 0.01);
}

#[test]
fn blur_for_spoiler_bounds_dimensions_and_softens_sharp_edges() {
	let mut image = ColorImage::filled([128, 64], Color32::BLACK);
	for y in 0..64 {
		for x in 64..128 {
			image.pixels_mut()[y * 128 + x] = Color32::WHITE;
		}
	}
	let blurred = blur_for_spoiler(&image);
	assert_eq!(blurred.resolution(), [24, 12]);
	// The sharp black/white boundary at the middle must blend into intermediate grays.
	let center = blurred.pixels()[6 * 24 + 12];
	assert!(center.r() > 40 && center.r() < 215, "center={center:?}");
}
