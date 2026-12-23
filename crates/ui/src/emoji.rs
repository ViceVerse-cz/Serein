//! Bundled Twemoji: inline art in rows of 64 emoji, uploaded as they are drawn, and bounded
//! scalable artwork decoded by the media worker.
use egui::{Context, Image, TextureHandle};
use image::ImageDecoder;
use std::{
	sync::{Arc, Mutex, OnceLock},
	time::{Duration, Instant},
};

/// Little-endian u32 offsets, then one lossless WebP per row of cells.
const ROWS: &[u8] = include_bytes!("../../../assets/twemoji/rows.bin");
const ROW_COUNT: usize = 63;
const ROW_HEADER: usize = (ROW_COUNT + 1) * 4;
const COLUMNS: usize = 64;
const CELL: usize = 32;
/// Decoding a row takes about 2 ms, so a pass that needs many, such as the first one of the emoji
/// picker, leaves the rest blank for the passes right after it.
const ROWS_PER_PASS: usize = 2;
/// A row not drawn for this long gives its 256 KiB texture back.
const IDLE_ROW: Duration = Duration::from_secs(60);
const INDEX: &str = include_str!("../../../assets/twemoji/index.tsv");
const VECTORS: &[u8] = include_bytes!("../../../assets/twemoji/vectors.bin");
const VECTOR_COUNT: usize = 4009;
const VECTOR_HEADER: usize = (VECTOR_COUNT + 1) * 4;

/// Parse only bounded local artwork keys. No URL or filesystem input is accepted.
pub fn bundled_svg(key: &str) -> Option<(&'static [u8], u32)> {
	if key.len() > 64 {
		return None;
	}
	let (cell, edge) = key.strip_prefix("emoji-unicode-")?.split_once('-')?;
	let cell = cell.parse::<usize>().ok()?;
	let edge = edge.parse::<u32>().ok()?;
	if cell >= VECTOR_COUNT || !matches!(edge, 64 | 128 | 256) {
		return None;
	}
	let offset = |index| {
		Some(u32::from_le_bytes(VECTORS.get(index * 4..index * 4 + 4)?.try_into().ok()?) as usize)
	};
	let start = offset(cell)?;
	let end = offset(cell + 1)?;
	if start >= end || end - start > 65536 {
		return None;
	}
	Some((
		VECTORS.get(VECTOR_HEADER + start..VECTOR_HEADER + end)?,
		edge,
	))
}

/// Call outside rendering. Individual trusted SVGs have a 64 KiB expansion/window limit.
pub fn decode_bundled_svg(source: &[u8]) -> Option<Vec<u8>> {
	use std::io::Read;
	if source.is_empty() || source.len() > 65536 {
		return None;
	}
	let decoder =
		ruzstd::decoding::StreamingDecoder::new_with_max_window_size(source, 65536).ok()?;
	let mut svg = Vec::new();
	decoder.take(65537).read_to_end(&mut svg).ok()?;
	(svg.len() <= 65536).then_some(svg)
}

static ENTRIES: OnceLock<Vec<(&'static str, usize)>> = OnceLock::new();

fn entries() -> &'static [(&'static str, usize)] {
	ENTRIES.get_or_init(|| {
		INDEX
			.lines()
			.map(|line| {
				let (text, index) = line.split_once('\t').expect("bundled emoji index");
				(text, index.parse().expect("bundled atlas cell"))
			})
			.collect()
	})
}

// The bundled RGBA8 row decodes directly into its final pixel allocation. Color32's
// safe byte view is converted from straight alpha before the image reaches egui.
fn decode_row(row: usize) -> Option<egui::ColorImage> {
	let offset = |index: usize| {
		let bytes = ROWS.get(index * 4..index * 4 + 4)?.try_into().ok()?;
		Some(ROW_HEADER + u32::from_le_bytes(bytes) as usize)
	};
	if row >= ROW_COUNT {
		return None;
	}
	let source = ROWS.get(offset(row)?..offset(row + 1)?)?;
	let decoder = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(source)).ok()?;
	let size = [COLUMNS * CELL, CELL];
	if decoder.color_type() != image::ColorType::Rgba8
		|| decoder.dimensions() != (size[0] as u32, size[1] as u32)
	{
		return None;
	}
	let mut image = egui::ColorImage::filled(size, egui::Color32::TRANSPARENT);
	decoder.read_image(image.as_raw_mut()).ok()?;
	for pixel in image.pixels_mut() {
		let [r, g, b, a] = pixel.to_array();
		*pixel = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
	}
	Some(image)
}

/// Textures of the rows drawn lately, with when each was last drawn. A chat uses a handful of
/// the 63 rows, so drawing them on demand keeps most of 16 MiB off the GPU.
struct Rows {
	textures: [Option<(TextureHandle, Instant)>; ROW_COUNT],
	/// Rows this pass still may decode, and whether it wanted more.
	budget: usize,
	short: bool,
}

impl Rows {
	/// `None` when the row does not exist, or has to wait for the next pass.
	fn texture(&mut self, ctx: &Context, row: usize, now: Instant) -> Option<egui::TextureId> {
		let slot = self.textures.get_mut(row)?;
		if slot.is_none() {
			if self.budget == 0 {
				self.short = true;
				return None;
			}
			self.budget -= 1;
			let texture = ctx.load_texture(
				"Twemoji 17.0.3",
				decode_row(row)?,
				egui::TextureOptions::LINEAR,
			);
			*slot = Some((texture, now));
		}
		let (texture, used) = slot.as_mut()?;
		*used = now;
		Some(texture.id())
	}
	/// Whether the pass left emoji blank, so another one must follow.
	fn end_pass(&mut self, now: Instant) -> bool {
		for slot in &mut self.textures {
			slot.take_if(|(_, used)| now.saturating_duration_since(*used) >= IDLE_ROW);
		}
		self.budget = ROWS_PER_PASS;
		std::mem::take(&mut self.short)
	}
}

fn rows(ctx: &Context) -> Option<Arc<Mutex<Rows>>> {
	ctx.data(|data| data.get_temp(egui::Id::unique("twemoji")))
}

/// Enables Twemoji art for `ctx`; rows are decoded when first drawn.
pub fn install(ctx: &Context) {
	entries();
	if ready(ctx) {
		return;
	}
	let rows = Arc::new(Mutex::new(Rows {
		textures: [const { None }; ROW_COUNT],
		budget: ROWS_PER_PASS,
		short: false,
	}));
	// Only the context's data owns the rows: a session reset clears it and installs new ones.
	let released = Arc::downgrade(&rows);
	ctx.data_mut(|data| data.insert_temp(egui::Id::unique("twemoji"), rows));
	// After the pass, so a row drawn in it counts as used. An idle window requests no wake for
	// this: the next pass releases the rows.
	ctx.on_end_pass(
		"Twemoji rows",
		Arc::new(move |ui| {
			let short = released.upgrade().is_some_and(|rows| {
				rows.lock()
					.is_ok_and(|mut rows| rows.end_pass(Instant::now()))
			});
			if short {
				ui.ctx().request_repaint();
			}
		}),
	);
}

pub(crate) fn ready(ctx: &Context) -> bool {
	rows(ctx).is_some()
}

pub(crate) fn inline_size(ui: &egui::Ui) -> f32 {
	egui::TextStyle::Body.resolve(ui.style()).size * 1.6
}

/// A blank glyph with real advance width keeps inline objects intact across row breaks.
pub(crate) fn inline_format(ui: &egui::Ui, width: f32, height: f32) -> egui::TextFormat {
	let mut font_id = egui::FontId::monospace(height);
	let space = ui.fonts_mut(|fonts| fonts.glyph_width(&font_id, ' '));
	font_id.size *= width / space.max(f32::EPSILON);
	egui::TextFormat {
		font_id,
		color: egui::Color32::TRANSPARENT,
		line_height: Some(height),
		..Default::default()
	}
}

/// Byte ranges of the emoji in a display name that Twemoji can draw, with their atlas cells.
/// Empty (and allocation-free) for names without non-ASCII characters.
pub(crate) fn name_spans(text: &str) -> Vec<(std::ops::Range<usize>, usize)> {
	use unicode_segmentation::UnicodeSegmentation as _;
	if text.is_ascii() {
		return Vec::new();
	}
	text.grapheme_indices(true)
		.filter_map(|(start, grapheme)| Some((start..start + grapheme.len(), lookup(grapheme)?)))
		.collect()
}

/// A name's blank slot glyph, as laid out by [`inline_format`]: its line height is shorter than
/// its font's height while ordinary spaces' is not.
fn is_slot(glyph: &egui::epaint::text::Glyph) -> bool {
	glyph.chr == ' ' && glyph.line_height < glyph.font_height
}

/// Paints the Twemoji art over the slots that `spans` left in `galley` (placed at `pos`). A slot
/// elided by truncation is simply absent from the galley, so no emoji is drawn past the cut.
pub(crate) fn paint_name_slots(
	ui: &egui::Ui,
	galley: &egui::Galley,
	pos: egui::Pos2,
	text: &str,
	spans: &[(std::ops::Range<usize>, usize)],
	size: f32,
) {
	let mut spans = spans.iter();
	for placed in &galley.rows {
		for glyph in placed.glyphs.iter().filter(|glyph| is_slot(glyph)) {
			let Some((range, cell)) = spans.next() else {
				return;
			};
			let center = pos
				+ placed.pos.to_vec2()
				+ egui::vec2(glyph.pos.x + glyph.advance_width * 0.5, placed.size.y * 0.5);
			let rect = egui::Rect::from_center_size(center, egui::Vec2::splat(size));
			if ui.is_rect_visible(rect)
				&& let Some(image) = image_cell(ui.ctx(), &text[range.clone()], *cell, size)
			{
				image.paint_at(ui, rect);
			}
		}
	}
}

pub(crate) fn lookup(text: &str) -> Option<usize> {
	// Explicit text presentation must stay text. Do not partially match unknown sequences.
	if text.is_ascii() || text.contains('\u{fe0e}') || text.len() > 128 {
		return None;
	}
	let mut normalized = [0; 128];
	let key = if text.contains('\u{fe0f}') {
		let mut len = 0;
		for c in text.chars().filter(|c| *c != '\u{fe0f}') {
			len += c.encode_utf8(&mut normalized[len..]).len();
		}
		std::str::from_utf8(&normalized[..len]).expect("normalized UTF-8")
	} else {
		text
	};
	entries()
		.binary_search_by_key(&key, |(name, _)| *name)
		.ok()
		.map(|index| entries()[index].1)
}

/// Mark text-default symbols that Twemoji draws as emoji (✌, ❤) with U+FE0F, so font fallback
/// colours them in plain-text names as messages do. Emoji-default and explicit text forms stay.
pub(crate) fn presentation(text: &str) -> std::borrow::Cow<'_, str> {
	use unicode_segmentation::UnicodeSegmentation as _;
	let bare = |grapheme: &str| {
		grapheme.chars().nth(1).is_none()
			&& !egui::epaint::text::has_emoji_presentation(grapheme)
			&& lookup(grapheme).is_some()
	};
	if text.is_ascii() || !text.graphemes(true).any(bare) {
		return std::borrow::Cow::Borrowed(text);
	}
	let mut marked = String::with_capacity(text.len() + 3);
	for grapheme in text.graphemes(true) {
		marked.push_str(grapheme);
		if bare(grapheme) {
			marked.push('\u{fe0f}');
		}
	}
	std::borrow::Cow::Owned(marked)
}

pub(crate) fn image(ctx: &Context, text: &str, size: f32) -> Option<Image<'static>> {
	image_cell(ctx, text, lookup(text)?, size)
}

/// The art of one cell, for this pass only: a kept image may name a row released since.
pub(crate) fn image_cell(
	ctx: &Context,
	text: &str,
	cell: usize,
	size: f32,
) -> Option<Image<'static>> {
	let rows = rows(ctx)?;
	let texture = rows
		.lock()
		.ok()?
		.texture(ctx, cell / COLUMNS, Instant::now());
	let Some(texture) = texture else {
		return Some(blank(ctx, size).alt_text(text));
	};
	let left = (cell % COLUMNS) as f32 / COLUMNS as f32;
	let uv = egui::Rect::from_min_max(
		egui::pos2(left, 0.0),
		egui::pos2(left + 1.0 / COLUMNS as f32, 1.0),
	);
	Some(
		Image::new((texture, egui::Vec2::splat(size)))
			.uv(uv)
			.alt_text(text),
	)
}

pub(crate) fn button(ctx: &Context, emoji: &str, text: String) -> egui::Button<'static> {
	if let Some(image) = image(ctx, emoji, 18.0) {
		egui::Button::image_and_text(image, text).image_tint_follows_text_color(false)
	} else {
		egui::Button::new(format!("{emoji} {text}"))
	}
}

pub(crate) fn blank(ctx: &Context, size: f32) -> Image<'static> {
	let id = egui::Id::unique("emoji-blank");
	let texture = ctx.data(|data| data.get_temp::<TextureHandle>(id));
	let texture = texture.unwrap_or_else(|| {
		let texture = ctx.load_texture(
			"emoji-blank",
			egui::ColorImage::filled([1, 1], egui::Color32::TRANSPARENT),
			egui::TextureOptions::LINEAR,
		);
		ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
		texture
	});
	Image::new(&texture).fit_to_exact_size(egui::Vec2::splat(size))
}

/// Message markup for a reaction's emoji: `<:name:id>` for custom emoji (reactions do not
/// say whether one is animated, so the static form) and the character for standard ones.
pub(crate) fn reaction_markup(emoji: &model::ReactionEmoji) -> Option<String> {
	match (emoji.id, emoji.name.as_deref()) {
		(Some(id), Some(name)) => Some(format!("<:{name}:{}>", id.0)),
		(None, Some(name)) => Some(name.to_owned()),
		_ => None,
	}
}

/// The `copy_emoji_markup` tweak's context menu on an emoji picker cell: copies `markup`.
pub(crate) fn copy_markup_menu(response: &egui::Response, markup: &str) {
	if !crate::interface_tweaks::on(&response.ctx, extensions::InterfaceTweak::CopyEmojiMarkup) {
		return;
	}
	crate::menu::show(egui::Popup::context_menu(response), |ui| {
		if crate::menu::Item::key("emoji-copy-markup")
			.icon(crate::icons::Icon::Copy)
			.pick(ui)
		{
			ui.ctx().copy_text(markup.to_owned());
		}
	});
}

/// Whether custom emoji markup is the animated `<a:name:id>` form.
pub(crate) fn custom_animated(text: &str) -> bool {
	text.starts_with("<a:") && custom_prefix(text).is_some()
}

pub(crate) fn custom_prefix(text: &str) -> Option<(model::Id, usize)> {
	let body = text
		.strip_prefix("<:")
		.or_else(|| text.strip_prefix("<a:"))?;
	let end = body.as_bytes().iter().take(54).position(|b| *b == b'>')?;
	let (name, id) = body[..end].split_once(':')?;
	if !(2..=32).contains(&name.len())
		|| !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
	{
		return None;
	}
	Some((id.parse().ok()?, text.len() - body.len() + end + 1))
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Plain-text names colour ✌ like Discord does, without touching emoji or text forms.
	#[test]
	fn names_mark_text_default_twemoji_for_colour() {
		assert_eq!(presentation("✌ oznámení"), "✌\u{fe0f} oznámení");
		for unchanged in ["🛒-bazar", "✌\u{fe0f}", "✌\u{fe0e}", "✌🏻", "plain", "→ x"] {
			assert_eq!(presentation(unchanged), unchanged);
		}
	}
	#[test]
	fn animated_custom_markup_is_recognized() {
		assert!(custom_animated("<a:wave_animated:1169784511555452928>"));
		assert!(!custom_animated("<:wave:1169784511555452928>"));
		assert!(!custom_animated("<a:x:1>"), "names need two characters");
		assert!(!custom_animated("<a:wave:not-an-id>"));
		assert!(!custom_animated("\u{1f44b}"));
	}
	#[test]
	fn vector_artwork_keys_and_decompression_are_bounded() {
		for edge in [64, 128, 256] {
			let (source, parsed) = bundled_svg(&format!("emoji-unicode-0-{edge}")).unwrap();
			assert_eq!(parsed, edge);
			let svg = decode_bundled_svg(source).unwrap();
			assert!(svg.starts_with(b"<svg"));
			assert!(svg.len() <= 65536);
		}
		for key in [
			"emoji-unicode-4009-64",
			"emoji-unicode-0-4096",
			"emoji-unicode-../0-64",
			"emoji-unicode-0-64?url=x",
			"emoji-9001",
		] {
			assert!(bundled_svg(key).is_none(), "{key}");
		}
		assert!(decode_bundled_svg(b"not compressed svg").is_none());
		for cell in 0..VECTOR_COUNT {
			let (source, _) = bundled_svg(&format!("emoji-unicode-{cell}-64")).unwrap();
			assert!(decode_bundled_svg(source).is_some(), "cell {cell}");
		}
	}
	#[test]
	fn custom_markup_is_bounded_and_never_an_arbitrary_url() {
		for token in ["<:serein_wave:9001>", "<a:serein_party:9001>"] {
			assert_eq!(
				custom_prefix(&format!("{token} trailing")),
				Some((model::Id(9001), token.len()))
			);
		}
		for token in [
			"<:x:1>",
			"<:hello:0>",
			"<:hello:-1>",
			"<:hello:18446744073709551616>",
			"<:../x:1>",
			"<:hello:1/2>",
			"<a:hello:1",
			"<:hello:https://example.com>",
		] {
			assert!(custom_prefix(token).is_none(), "{token}");
		}
	}
	#[test]
	fn names_split_into_known_emoji_spans() {
		let name = "🇮🇹 Mario ⭐";
		let spans = name_spans(name);
		let found: Vec<_> = spans
			.iter()
			.map(|(range, _)| &name[range.clone()])
			.collect();
		assert_eq!(found, ["🇮🇹", "⭐"]);
		assert!(name_spans("Mario").is_empty());
		// Sequences Twemoji lacks stay text, as in chat (a lone 🇮 has its own Twemoji art).
		assert!(name_spans("Mario 👩\u{200d}🦀").is_empty());
	}

	#[test]
	fn rows_are_bounded_and_match_complete_sequences() {
		assert!(ROWS.len() <= 8 * 1024 * 1024);
		assert!((0..ROW_COUNT).all(|row| decode_row(row).is_some()));
		assert!(decode_row(ROW_COUNT).is_none());
		assert!(entries().len() <= 4096);
		assert!(entries().windows(2).all(|pair| pair[0].0 < pair[1].0));
		assert!(
			entries()
				.iter()
				.all(|(_, cell)| *cell < ROW_COUNT * COLUMNS)
		);
		for text in ["👍", "👍🏽", "❤️", "👩🏽‍💻", "🇨🇿", "1️⃣", "🏳️‍🌈", "🏳‍🌈", "👩‍⚕", "👨‍👩‍👧‍👦"]
		{
			assert!(lookup(text).is_some(), "missing {text}");
		}
		for text in ["hello", "1", "©\u{fe0e}", "👩\u{200d}🦀", "<:custom:123>"] {
			assert!(lookup(text).is_none(), "unexpected {text}");
		}
	}

	/// Only drawn rows hold textures, a pass decodes a few of them and asks for another one, and a
	/// row still drawn is never released under its image.
	#[test]
	fn rows_load_when_drawn_and_leave_when_idle() {
		let ctx = Context::default();
		install(&ctx);
		let rows = rows(&ctx).unwrap();
		let textures = || rows.lock().unwrap().textures.iter().flatten().count();
		let draw = |row: usize| image_cell(&ctx, "", row * COLUMNS, 20.0).is_some();
		assert_eq!(textures(), 0);
		assert!(draw(0) && draw(0));
		assert_eq!(textures(), 1);
		assert!((0..=ROWS_PER_PASS).all(draw));
		assert_eq!(textures(), ROWS_PER_PASS);
		assert!(rows.lock().unwrap().end_pass(Instant::now()));
		assert!(draw(ROWS_PER_PASS));
		assert_eq!(textures(), ROWS_PER_PASS + 1);
		let mut rows = rows.lock().unwrap();
		let later = Instant::now() + IDLE_ROW;
		rows.texture(&ctx, 1, later).unwrap();
		assert!(!rows.end_pass(later));
		assert!(rows.textures[0].is_none() && rows.textures[1].is_some());
	}
}
