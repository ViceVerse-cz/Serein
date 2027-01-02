//! Bounded native text formatting. No HTML renderer, image loader, or automatic URL access.
mod ansi;

use egui::{FontId, Stroke, TextFormat, text::LayoutJob};
use model::Id;
use pulldown_cmark::{CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};
use std::collections::HashMap;
use unicode_segmentation::UnicodeSegmentation;

/// Maximum rendered source bytes; metadata fingerprints use the same boundary.
pub(crate) const MAX_INPUT: usize = 8192;
/// Corners of the plate behind inline code, timestamps, mentions and revealed spoilers.
pub(crate) const INLINE_PLATE_RADIUS: egui::CornerRadius = egui::CornerRadius::same(4);
const MAX_EVENTS: usize = 512;
const MAX_DEPTH: usize = 16;
const MAX_LINKS: usize = 16;
const MAX_SPOILERS: u8 = 32;
const MAX_BLOCKS: usize = 32;
const PREVIEW_EMOJI_SIZE: f32 = 16.0;
/// Space on each side of a channel icon inside a reply preview pill.
const PREVIEW_ICON_GAP: f32 = 2.0;
const PREVIEW_TEXT_SIZE: f32 = 13.0;

pub(crate) struct PreviewEmoji {
	at: usize,
	/// Bytes of placeholder text standing in for `text`.
	len: usize,
	text: String,
	image: PreviewImage,
}

enum PreviewImage {
	Emoji(usize),
	Channel(crate::icons::Icon),
}

/// Longer than every name in the bundled shortcode table (the longest is 76 bytes).
const SHORTCODE_MAX: usize = 80;

fn shortcode_emoji(name: &str) -> Option<&'static str> {
	static TABLE: std::sync::OnceLock<HashMap<String, &'static str>> = std::sync::OnceLock::new();
	let table = TABLE.get_or_init(|| {
		let mut table = HashMap::new();
		for (emoji, primary, aliases) in crate::emoji_picker::discord_names() {
			for name in std::iter::once(*primary).chain(aliases.split(',')) {
				if !name.is_empty() {
					table.entry(name.to_ascii_lowercase()).or_insert(*emoji);
				}
			}
		}
		table
	});
	if name.bytes().any(|b| b.is_ascii_uppercase()) {
		table.get(&name.to_ascii_lowercase()).copied()
	} else {
		table.get(name).copied()
	}
}

const URL_WRAPPERS: [char; 9] = ['(', '[', '{', '"', '\'', '*', '_', '~', '|'];

fn strip_url_wrappers(word: &str) -> &str {
	word.trim_start_matches(URL_WRAPPERS)
}

fn starts_with_www(word: &str) -> bool {
	strip_url_wrappers(word)
		.get(..4)
		.is_some_and(|prefix| prefix.eq_ignore_ascii_case("www."))
}

/// Source-text prefix of the current whitespace-delimited word before `start`, so URL
/// detection survives pulldown-cmark splitting one word across decoded entities.
fn source_word_prefix(source: &str, start: usize) -> &str {
	let word_start = source[..start]
		.char_indices()
		.rfind(|(_, c)| c.is_whitespace())
		.map_or(0, |(index, space)| index + space.len_utf8());
	&source[word_start..start]
}

/// Expand `:name:` standard shortcodes in ordinary prose. Callers pass only non-code text.
/// A colon glued to a preceding word or `<` is left alone, which keeps `<:name:id>`,
/// `<a:name:id>`, `<t:100:R>`, `10:30` and URL paths intact; unknown names stay literal.
fn expand_shortcodes<'a>(text: &'a str, source: &str, start: usize) -> std::borrow::Cow<'a, str> {
	if !text.contains(':') {
		return text.into();
	}
	let prefix = source_word_prefix(source, start);
	let prefix_only_wrappers = strip_url_wrappers(prefix).is_empty();
	let bytes = text.as_bytes();
	let mut output = String::new();
	let mut copied = 0;
	let mut at = 0;
	// Start of the whitespace-delimited word holding the current colon, advanced
	// incrementally so long runs without whitespace stay linear.
	let mut word = 0;
	let mut scanned = 0;
	// Whether the current word holds a URL (`://` or leading `www.` in the word prefix).
	let mut url = prefix.contains("://") || starts_with_www(prefix);
	while let Some(offset) = text[at..].find(':') {
		let open = at + offset;
		at = open + 1;
		let name_len = bytes[at..]
			.iter()
			.take(SHORTCODE_MAX + 1)
			.take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'-'))
			.count();
		let close = at + name_len;
		if name_len == 0 || name_len > SHORTCODE_MAX || bytes.get(close) != Some(&b':') {
			continue;
		}
		if text[..open]
			.chars()
			.next_back()
			.is_some_and(|c| c.is_alphanumeric() || c == '<')
		{
			continue;
		}
		if let Some((index, space)) = text[scanned..open]
			.char_indices()
			.rfind(|(_, c)| c.is_whitespace())
		{
			word = scanned + index + space.len_utf8();
			url = false;
		}
		// Only the unscanned part of the word, plus two bytes for a `://` split at the seam.
		let mut from = word.max(scanned.saturating_sub(2));
		while !text.is_char_boundary(from) {
			from -= 1;
		}
		url |= text[from..open].contains("://");
		scanned = open;
		// A URL is literal text; skip any word that looks like one.
		if url || ((word > 0 || prefix_only_wrappers) && starts_with_www(&text[word..])) {
			continue;
		}
		let Some(emoji) = shortcode_emoji(&text[at..close]) else {
			continue;
		};
		output.push_str(&text[copied..open]);
		output.push_str(emoji);
		copied = close + 1;
		at = copied;
	}
	if copied == 0 {
		return text.into();
	}
	output.push_str(&text[copied..]);
	output.into()
}

/// True when the raw source escapes the token at `at` with an odd run of backslashes.
fn escaped(source: &str, at: usize) -> bool {
	source[..at]
		.bytes()
		.rev()
		.take_while(|b| *b == b'\\')
		.count()
		% 2
		== 1
}

/// Inline markdown delimiters that are legal URL characters. A bare URL is literal text, so
/// these must not open emphasis, underline, strikethrough or entities inside it. Backticks are
/// not legal URL characters (RFC 3986 requires `%60`); URLs overlapping code stay unprotected.
const URL_MARKUP: [char; 4] = ['_', '*', '~', '&'];
/// Delimiters a trailing run may use to close formatting begun before the URL.
const URL_CLOSERS: [char; 3] = ['_', '*', '~'];
/// Masking one trailing opener can turn a later URL's closer into an opener; re-check this often.
const URL_PROTECTION_ROUNDS: usize = 4;

/// Mask markup inside bare URLs. `None` means the bounded preliminary parse ran out of budget
/// and the message must use the literal fallback rather than unprotected Markdown.
fn protect_url_markup(input: &str) -> Option<std::borrow::Cow<'_, str>> {
	if !input.contains(URL_MARKUP) {
		return Some(input.into());
	}
	let mut candidates = Vec::new();
	let mut scanned = 0;
	for word in input.split_whitespace() {
		let start = scanned + input[scanned..].find(word).expect("word from source");
		scanned = start + word.len();
		if !word.contains(URL_MARKUP) {
			continue;
		}
		let candidate = word.trim_start_matches(['(', '[', '{', '*', '_', '~', '|']);
		let prefix = &word[..word.len() - candidate.len()];
		let closing: String = prefix
			.trim_start_matches(['(', '[', '{'])
			.chars()
			.rev()
			.collect();
		let candidate = candidate.strip_suffix(&closing).unwrap_or(candidate);
		if candidate.contains(URL_MARKUP)
			&& !candidate.contains('\\')
			&& let Some(target) = bare_url(candidate)
		{
			let start = start + prefix.len();
			candidates.push((start..start + target.len(), false));
		}
	}
	if candidates.is_empty() {
		return Some(input.into());
	}
	// Keep code, existing links (including masked labels), and HTML inert. Only a URL
	// beginning in ordinary text is eligible; reference definitions have no text event.
	for (count, (event, range)) in Parser::new_ext(input, Options::ENABLE_STRIKETHROUGH)
		.into_offset_iter()
		.enumerate()
	{
		if count >= MAX_EVENTS {
			return None;
		}
		match event {
			Event::Start(Tag::Link { .. } | Tag::Image { .. } | Tag::CodeBlock(_))
			| Event::Code(_)
			| Event::Html(_)
			| Event::InlineHtml(_) => {
				candidates.retain(|(url, _)| url.end <= range.start || url.start >= range.end);
			}
			Event::Text(_) => {
				for (url, eligible) in &mut candidates {
					*eligible |= range.contains(&url.start);
				}
			}
			_ => {}
		}
	}
	candidates.retain(|(_, eligible)| *eligible);
	if candidates.is_empty() {
		return Some(input.into());
	}
	let mut masked = input.as_bytes().to_vec();
	let mut closers = Vec::new();
	for (range, _) in &candidates {
		// Keep only the final delimiter run, plus punctuation after it, for closing
		// surrounding styles (`__a https://x/b__:`); mask every earlier delimiter.
		let url = &input[range.clone()];
		let unpunctuated =
			url.trim_end_matches(|c: char| c.is_ascii_punctuation() && !URL_MARKUP.contains(&c));
		let end = range.start + unpunctuated.trim_end_matches(URL_CLOSERS).len();
		if end < range.start + unpunctuated.len() {
			closers.push(end..range.start + unpunctuated.len());
		}
		for byte in &mut masked[range.start..end] {
			if URL_MARKUP.contains(&char::from(*byte)) {
				*byte = b'x';
			}
		}
	}
	// A kept run may close formatting begun before the URL, but must not open a style.
	// Masking one opener can re-pair later runs, so repeat; if that does not settle,
	// mask every kept run and leave the surrounding style unclosed.
	let mut settled = closers.is_empty();
	for _ in 0..URL_PROTECTION_ROUNDS {
		if settled {
			break;
		}
		settled = true;
		let provisional = std::str::from_utf8(&masked).expect("ASCII replacement preserves UTF-8");
		let mut openers = Vec::new();
		for (count, (event, range)) in Parser::new_ext(provisional, Options::ENABLE_STRIKETHROUGH)
			.into_offset_iter()
			.enumerate()
		{
			if count >= MAX_EVENTS {
				return None;
			}
			if matches!(
				event,
				Event::Start(Tag::Strong | Tag::Emphasis | Tag::Strikethrough)
			) && candidates.iter().any(|(url, _)| url.contains(&range.start))
			{
				openers.push(range.start);
			}
		}
		for start in openers {
			let delimiter = masked[start];
			for byte in &mut masked[start..] {
				if *byte != delimiter {
					break;
				}
				*byte = b'x';
				settled = false;
			}
		}
	}
	if !settled {
		for run in closers {
			masked[run].fill(b'x');
		}
	}
	// ASCII substitutions preserve source offsets; text events are restored before rendering.
	Some(
		String::from_utf8(masked)
			.expect("ASCII replacement preserves UTF-8")
			.into(),
	)
}

fn bare_url(word: &str) -> Option<&str> {
	let mut target = word.trim_end_matches(['.', ',', ';', '!', '?', ']', '}']);
	while target.ends_with(')') && target.matches(')').count() > target.matches('(').count() {
		target = &target[..target.len() - 1];
	}
	(target
		.get(..8)
		.is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
		|| target
			.get(..7)
			.is_some_and(|scheme| scheme.eq_ignore_ascii_case("http://")))
	.then_some(target)
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Style {
	strong: bool,
	italic: bool,
	underline: bool,
	code: bool,
	strike: bool,
	quote: bool,
	/// Discord heading level 1–3; zero for body text.
	heading: u8,
	/// Discord `-# ` subtext: smaller, quieter body text.
	small: bool,
	link: Option<usize>,
	/// Separate ranges that store the same URL. Zero means this span is not a link.
	link_occurrence: u32,
	/// Only bare URLs and angle autolinks get native message chips; masked labels stay text.
	message_link: bool,
	mention: Option<Id>,
	game: Option<Id>,
	role: Option<Id>,
	role_color: Option<u32>,
	mass_mention: bool,
	channel: Option<Id>,
	/// Discord `<t:seconds[:style]>` reference: rendered fresh each frame, never at parse time.
	timestamp: Option<(i64, u8)>,
	no_autolink: bool,
	spoiler: Option<u8>,
	/// Fenced code block index; the block widget replaces these spans when shown.
	block: Option<u8>,
	/// A list item's indent and bullet or number; the item's wrapped rows line up after it.
	list_marker: bool,
	/// The first blank line between a heading and its following list.
	compact_gap: bool,
}

fn uses_rtl_layout(paragraph: &[(String, Style)], revealed: u32) -> bool {
	paragraph.iter().any(|(text, style)| {
		style
			.spoiler
			.is_none_or(|region| revealed & (1_u32 << region) != 0)
			&& text.chars().any(|chr| {
				matches!(
					unicode_bidi::bidi_class(chr),
					unicode_bidi::BidiClass::R
						| unicode_bidi::BidiClass::AL
						| unicode_bidi::BidiClass::RLE
						| unicode_bidi::BidiClass::RLO
						| unicode_bidi::BidiClass::RLI
				)
			})
	})
}

/// Split styled text into Unicode BiDi runs in visual order. The text inside each run stays in
/// logical order so egui's shaper can still join Arabic-family scripts correctly.
fn bidi_spans(spans: &[(String, Style)]) -> Option<(Vec<(String, Style)>, bool)> {
	if spans.iter().all(|(text, _)| text.is_ascii()) {
		return None;
	}
	let text: String = spans.iter().map(|(text, _)| text.as_str()).collect();
	let bidi = unicode_bidi::BidiInfo::new(&text, None);
	if !bidi.has_rtl() {
		return None;
	}
	let right_aligned = bidi
		.paragraphs
		.iter()
		.find(|paragraph| {
			text[paragraph.range.clone()]
				.chars()
				.any(|c| !c.is_whitespace())
		})
		.is_some_and(|paragraph| paragraph.level.is_rtl());
	let mut styled = Vec::with_capacity(spans.len());
	let mut start = 0;
	for (value, style) in spans {
		let end = start + value.len();
		styled.push((start..end, *style));
		start = end;
	}
	let mut visual: Vec<(String, Style)> = Vec::with_capacity(spans.len());
	for paragraph in &bidi.paragraphs {
		let (levels, runs) = bidi.visual_runs(paragraph, paragraph.range.clone());
		for run in runs {
			let rtl = levels.get(run.start).is_some_and(|level| level.is_rtl());
			let mut parts: Vec<_> = styled
				.iter()
				.filter_map(|(range, style)| {
					let start = range.start.max(run.start);
					let end = range.end.min(run.end);
					(start < end).then_some((start..end, *style))
				})
				.collect();
			if rtl {
				parts.reverse();
			}
			for (range, style) in parts {
				let value = text[range].to_owned();
				if let Some((last, last_style)) = visual.last_mut()
					&& *last_style == style
				{
					last.push_str(&value);
				} else {
					visual.push((value, style));
				}
			}
		}
	}
	Some((visual, right_aligned))
}
/// Emoji artwork is taller than the body font, so any line carrying it grows. Knowing this at
/// parse time lets every widget on a line reserve that height before the first one is placed.
fn has_artwork(spans: &[(String, Style)]) -> bool {
	spans.iter().any(|(text, style)| {
		if style.code {
			return false;
		}
		let mut offset = 0;
		while offset < text.len() {
			if crate::emoji::custom_prefix(&text[offset..]).is_some() {
				return true;
			}
			let len = text[offset..]
				.graphemes(true)
				.next()
				.expect("remaining text")
				.len();
			if crate::emoji::lookup(&text[offset..offset + len]).is_some() {
				return true;
			}
			offset += len;
		}
		false
	})
}
/// Discord draws a message that carries nothing but emoji at roughly three times the body
/// size. More than a couple of dozen of them stay inline, as they do in the official client.
const MAX_JUMBO: usize = 27;
fn only_emoji(spans: &[(String, Style)], blocks: &[CodeBlock], mentions: usize) -> bool {
	if !blocks.is_empty() || mentions > 0 {
		return false;
	}
	let mut count = 0;
	for (text, style) in spans {
		if style.code
			|| style.block.is_some()
			|| style.link.is_some()
			|| style.timestamp.is_some()
			|| style.channel.is_some()
			|| style.mention.is_some()
			|| style.game.is_some()
			|| style.role.is_some()
			|| style.mass_mention
			|| style.heading > 0
			|| style.small
			|| style.quote
		{
			return false;
		}
		let mut offset = 0;
		while offset < text.len() {
			if let Some((_, len)) = crate::emoji::custom_prefix(&text[offset..]) {
				count += 1;
				offset += len;
				continue;
			}
			let cluster = text[offset..]
				.graphemes(true)
				.next()
				.expect("remaining text");
			if crate::emoji::lookup(cluster).is_some() {
				count += 1;
			} else if !cluster.chars().all(char::is_whitespace) {
				return false;
			}
			offset += cluster.len();
		}
	}
	(1..=MAX_JUMBO).contains(&count)
}
/// One fenced block: its display text plus highlighting computed once at parse time.
pub struct CodeBlock {
	/// Sanitised fence info word, shown when no known language matches it.
	tag: String,
	language: Option<crate::highlight::Language>,
	/// Exact text for copying.
	code: String,
	/// Tab-expanded text when it differs from `code`; egui has no tab stops.
	display: Option<String>,
	/// Highlighting of the displayed text, computed once at parse time.
	segments: Vec<crate::highlight::Segment>,
	/// Some only for an ANSI fence; ranges index the sanitized displayed text.
	ansi: Option<Vec<ansi::Run>>,
}
pub struct Formatted {
	spans: Vec<(String, Style)>,
	blocks: Vec<CodeBlock>,
	mention_count: usize,
	/// Set when any span renders artwork, whose line is taller than the body font.
	artwork: bool,
	/// Set when the whole message is emoji, which Discord draws at a larger size.
	jumbo: bool,
	pub links: Vec<String>,
	pub limited: bool,
	pub spoilers: bool,
	/// Last id handed out by `next_link_occurrence`. Not message content.
	link_occurrence: u32,
}

#[derive(Default)]
pub struct FormatCache {
	entries: HashMap<(Id, u16), (String, Formatted, u64)>,
	bytes: usize,
	clock: u64,
}
impl FormatCache {
	pub fn retain(&mut self, mut keep: impl FnMut(Id) -> bool) {
		self.entries.retain(|(id, _), (source, parsed, _)| {
			if keep(*id) {
				true
			} else {
				self.bytes -= source.capacity() + parsed.bytes();
				false
			}
		});
	}
	pub fn get(&mut self, id: Id, source: &str) -> &Formatted {
		self.get_part(id, 0, source)
	}
	pub fn get_part(&mut self, message: Id, part: u16, source: &str) -> &Formatted {
		self.get_part_styled(message, part, source, false)
	}
	/// Like `get_part`, but with every span bold, as embed field names render. The source is
	/// parsed unmodified, so its own markdown cannot unbalance injected `**` delimiters. A part
	/// id must always be requested with the same `strong` value.
	pub(crate) fn get_part_styled(
		&mut self,
		message: Id,
		part: u16,
		source: &str,
		strong: bool,
	) -> &Formatted {
		let id = (message, part);
		self.clock += 1;
		if self
			.entries
			.get(&id)
			.is_some_and(|(cached, _, _)| cached == source)
		{
			let entry = self.entries.get_mut(&id).expect("cached message");
			entry.2 = self.clock;
		} else {
			if let Some((source, parsed, _)) = self.entries.remove(&id) {
				self.bytes -= source.capacity() + parsed.bytes();
			}
			let mut end = source.len().min(64 * 1024);
			while !source.is_char_boundary(end) {
				end -= 1;
			}
			let mut parsed = Formatted::parse(source);
			if strong {
				for (_, style) in &mut parsed.spans {
					style.strong = true;
				}
			}
			let source = source[..end].to_owned();
			self.bytes += source.capacity() + parsed.bytes();
			self.entries.insert(id, (source, parsed, self.clock));
			while self.entries.len() > 512 || self.bytes > 1024 * 1024 {
				let oldest = *self
					.entries
					.iter()
					.min_by_key(|(_, entry)| entry.2)
					.expect("cache over budget")
					.0;
				let (source, parsed, _) = self.entries.remove(&oldest).expect("oldest entry");
				self.bytes -= source.capacity() + parsed.bytes();
			}
		}
		&self.entries.get(&id).expect("one bounded message fits").1
	}
}

/// The URL passed to the OS is exactly the normalized target displayed for confirmation.
pub fn external_url(input: &str) -> Option<String> {
	if input.len() > 2048 || input.chars().any(|c| c.is_control() || c == '\\') {
		return None;
	}
	let url = url::Url::parse(input).ok()?;
	(matches!(url.scheme(), "https" | "http")
		&& url.host_str().is_some()
		&& url.username().is_empty()
		&& url.password().is_none())
	.then(|| url.to_string())
}

pub(super) fn discord_url(channel: &model::Channel, message: Option<Id>) -> Option<String> {
	if channel.id.0 == 0 || message.is_some_and(|id| id.0 == 0) {
		return None;
	}
	let scope = match channel.guild {
		Some(guild) if guild.0 != 0 && !matches!(channel.kind, 1 | 3) => guild.to_string(),
		None if matches!(channel.kind, 1 | 3) => "@me".into(),
		_ => return None,
	};
	let mut url = format!("https://discord.com/channels/{scope}/{}", channel.id);
	if let Some(message) = message {
		url.push('/');
		url.push_str(&message.to_string());
	}
	Some(url)
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct ChatLink {
	pub guild: Option<Id>,
	pub channel: Id,
	pub message: Option<Id>,
}

/// Recognize the raw route, before URL parsing can remove dot segments or escaped dots.
/// Query/fragment text is preserved on the link but never changes the navigation identity.
pub(super) fn discord_chat_link(input: &str) -> Option<ChatLink> {
	if input.len() > 2048
		|| input
			.chars()
			.any(|chr| chr.is_control() || chr.is_whitespace() || chr == '\\')
	{
		return None;
	}
	let (scheme, rest) = input.split_once("://")?;
	if !scheme.eq_ignore_ascii_case("https") {
		return None;
	}
	let (authority, route) = rest.split_once('/')?;
	let host = authority.strip_suffix(":443").unwrap_or(authority);
	if ![
		"discord.com",
		"www.discord.com",
		"ptb.discord.com",
		"canary.discord.com",
		"discordapp.com",
		"www.discordapp.com",
		"ptb.discordapp.com",
		"canary.discordapp.com",
	]
	.iter()
	.any(|allowed| host.eq_ignore_ascii_case(allowed))
	{
		return None;
	}
	let path_end = route.find(['?', '#']).unwrap_or(route.len());
	let suffix = &route[path_end..];
	// Reject malformed escapes without decoding anything. Escaped bytes are allowed only
	// in the non-routing suffix, never in the authority or path.
	let mut escapes = suffix.bytes();
	while let Some(byte) = escapes.next() {
		if byte == b'%'
			&& !(escapes.next()?.is_ascii_hexdigit() && escapes.next()?.is_ascii_hexdigit())
		{
			return None;
		}
	}
	let route = &route[..path_end];
	let id = |value: &str| {
		if value.is_empty()
			|| value.len() > 20
			|| value.starts_with('0')
			|| !value.bytes().all(|byte| byte.is_ascii_digit())
		{
			return None;
		}
		value.parse::<u64>().ok().filter(|id| *id != 0).map(Id)
	};
	// Accept at most one trailing slash, not arbitrary extra empty path components.
	let mut path = route.strip_suffix('/').unwrap_or(route).split('/');
	if path.next()? != "channels" {
		return None;
	}
	let guild = match path.next()? {
		"@me" => None,
		value => Some(id(value)?),
	};
	let channel = id(path.next()?)?;
	let message = match path.next() {
		Some(value) => Some(id(value)?),
		None => None,
	};
	path.next().is_none().then_some(ChatLink {
		guild,
		channel,
		message,
	})
}

/// The right-click menu of a link.
pub(crate) fn link_menu(response: &egui::Response, url: &str) {
	crate::menu::show(egui::Popup::context_menu(response), |ui| copy_link(ui, url));
}

fn copy_link(ui: &mut egui::Ui, url: &str) {
	if crate::menu::Item::key("attachments-media-menu-copy-link")
		.icon(crate::icons::Icon::Link)
		.pick(ui)
	{
		ui.ctx().copy_text(url.to_owned());
	}
}

pub(super) fn confirm_external_link(
	ctx: &egui::Context,
	opening: &mut Option<String>,
	confirm_links: bool,
) {
	confirm_external_link_noting(ctx, opening, confirm_links, false);
}

/// Like [`confirm_external_link`]; `truncated` always asks first and says that only the start
/// of the text fits in the destination, so a shortened translation is never sent silently.
pub(super) fn confirm_external_link_noting(
	ctx: &egui::Context,
	opening: &mut Option<String>,
	confirm_links: bool,
	truncated: bool,
) {
	let Some(target) = opening.as_deref().and_then(external_url) else {
		*opening = None;
		return;
	};
	let discord = url::Url::parse(&target).is_ok_and(|url| {
		url.scheme() == "https"
			&& url.port().is_none()
			&& url.host_str().is_some_and(|host| {
				[
					"discord.com",
					"discord.gg",
					"discordapp.com",
					"discordapp.net",
				]
				.iter()
				.any(|domain| {
					host == *domain
						|| host
							.strip_suffix(domain)
							.is_some_and(|prefix| prefix.ends_with('.'))
				})
			})
	});
	if !truncated && (!confirm_links || discord) {
		ctx.open_url(egui::OpenUrl::new_tab(target));
		*opening = None;
		return;
	}
	let mut confirm = false;
	let mut cancel = false;
	let never_id = egui::Id::unique("confirm-external-link-never-ask");
	let mut never = ctx.data(|data| data.get_temp(never_id).unwrap_or(false));
	let response = crate::dialog::Dialog::new(
		"confirm-external-link",
		crate::i18n::translate("markdown-confirm-external-link-open-external-link"),
	)
	.subtitle(crate::i18n::translate(if truncated {
		"markdown-confirm-external-link-only-the-start-fits"
	} else {
		"markdown-confirm-external-link-this-destination-opens-in-your-default-browser"
	}))
	.width(460.0)
	.show(ctx, |d| {
		d.content(|ui| {
			let colors = crate::design::palette(ui);
			egui::Frame::new()
				.fill(colors.base)
				.stroke(egui::Stroke::new(1.0, colors.border))
				.corner_radius(8)
				.inner_margin(egui::Margin::symmetric(12, 10))
				.show(ui, |ui| {
					ui.set_width(ui.available_width());
					ui.add(
						egui::Label::new(egui::RichText::new(&target).monospace().size(13.0))
							.wrap()
							.selectable(true),
					);
				});
			// A shortened text always asks, so there is nothing to turn off here.
			if !truncated {
				ui.add_space(12.0);
				crate::design::check_label(
					ui,
					&mut never,
					&crate::i18n::translate("markdown-confirm-external-link-never-ask"),
				);
			}
		});
		d.footer(|ui| {
			confirm = crate::dialog::action(
				ui,
				"markdown-confirm-external-link-open-in-browser",
				crate::dialog::Action::Primary,
			)
			.clicked();
			cancel = crate::dialog::action(
				ui,
				"markdown-confirm-external-link-cancel",
				crate::dialog::Action::Neutral,
			)
			.clicked();
		});
	});
	cancel |= response.close;
	if confirm && !cancel {
		// Revalidate the exact normalized destination shown above before emitting an OS action.
		if let Some(url) = external_url(&target) {
			ctx.open_url(egui::OpenUrl::new_tab(url));
		}
		if never && !truncated {
			ctx.data_mut(|data| data.insert_temp(never_ask_id(), true));
		}
	}
	if confirm || cancel {
		*opening = None;
		never = false;
	}
	ctx.data_mut(|data| data.insert_temp(never_id, never));
}

fn never_ask_id() -> egui::Id {
	egui::Id::unique("external-links-never-ask")
}

/// Whether the reader opened a link with "Don't ask again" checked since the last call.
pub(super) fn take_never_ask(ctx: &egui::Context) -> bool {
	ctx.data_mut(|data| data.remove_temp(never_ask_id()))
		.unwrap_or(false)
}

/// Bounded literal fallback keeps the raw source verbatim, except that recognized
/// `ansi` fence bodies still have their controls stripped for previews and
/// accessibility. Ordinary fences and everything outside them stay unchanged.
fn sanitize_fenced_ansi(input: &str) -> String {
	if !input.contains("```") && !input.contains("~~~") {
		return input.to_owned();
	}
	fn first_run(bytes: &[u8], marker: u8, min: usize) -> Option<usize> {
		let mut i = 0;
		while i < bytes.len() {
			if bytes[i] != marker {
				i += 1;
				continue;
			}
			let start = i;
			while i < bytes.len() && bytes[i] == marker {
				i += 1;
			}
			if i - start >= min {
				return Some(start);
			}
		}
		None
	}
	fn leading(bytes: &[u8], mut i: usize, mut col: usize) -> (usize, usize) {
		while let Some(&b) = bytes.get(i) {
			match b {
				b' ' => {
					i += 1;
					col += 1;
				}
				b'\t' => {
					i += 1;
					col = (col / 4 + 1) * 4;
				}
				_ => break,
			}
		}
		(i, col)
	}
	fn list_marker_end(
		bytes: &[u8],
		at: usize,
		mut col: usize,
		in_paragraph: bool,
	) -> Option<(usize, usize)> {
		let mut i = at;
		match bytes.get(i)? {
			b'-' | b'+' | b'*' => {
				i += 1;
				col += 1;
			}
			b'0'..=b'9' => {
				let digits = i;
				let mut value = 0u32;
				while bytes.get(i).is_some_and(u8::is_ascii_digit) {
					value = value
						.saturating_mul(10)
						.saturating_add(u32::from(bytes[i] - b'0'));
					i += 1;
					col += 1;
				}
				if i - digits > 9
					|| !matches!(bytes.get(i), Some(b'.' | b')'))
					|| (in_paragraph && value != 1)
				{
					return None;
				}
				i += 1;
				col += 1;
			}
			_ => return None,
		}
		let marker_end = i;
		let marker_col = col;
		let (after, after_col) = leading(bytes, i, col);
		if after == marker_end {
			return None;
		}
		if after_col - marker_col > 4 {
			let col = if bytes.get(marker_end) == Some(&b'\t') {
				(marker_col / 4 + 1) * 4
			} else {
				marker_col + 1
			};
			Some((marker_end + 1, col))
		} else {
			Some((after, after_col))
		}
	}
	#[derive(Clone, Copy)]
	enum Container {
		Quote,
		Indent(usize),
	}
	struct Prefix {
		end: usize,
		indent: usize,
		base_indent: usize,
		quotes: usize,
		list_indent: Option<usize>,
		tokens: Vec<Container>,
	}
	fn opening_prefix(content: &str, in_paragraph: bool) -> Option<Prefix> {
		let bytes = content.as_bytes();
		let (_, base_indent) = leading(bytes, 0, 0);
		let mut pos = 0;
		let mut col = 0;
		let mut quotes = 0;
		let mut at_start = true;
		let mut quote_end_col = 0;
		let mut container_end_col = 0;
		let mut saw_list = false;
		let mut tokens = Vec::new();
		loop {
			let (i, icol) = leading(bytes, pos, col);
			if bytes.get(i) == Some(&b'>') {
				if at_start {
					let valid_indent = i <= 3 && bytes[..i].iter().all(|&b| b == b' ');
					if valid_indent && bytes[i..].starts_with(b">>> ") {
						pos = i + 4;
						col = icol + 4;
						quotes += 3;
						tokens.extend([Container::Quote; 3]);
						quote_end_col = col;
						container_end_col = col;
						at_start = false;
						continue;
					}
					if valid_indent && bytes[i..].starts_with(b"> ") {
						pos = i + 2;
						col = icol + 2;
						quotes += 1;
						tokens.push(Container::Quote);
						quote_end_col = col;
						container_end_col = col;
						at_start = false;
						continue;
					}
					return None;
				}
				if icol.saturating_sub(col) > 3 {
					return None;
				}
				pos = i + 1;
				col = icol + 1;
				if bytes.get(pos) == Some(&b' ') {
					pos += 1;
					col += 1;
				} else if bytes.get(pos) == Some(&b'\t') {
					pos += 1;
					col = (col / 4 + 1) * 4;
				}
				quotes += 1;
				tokens.push(Container::Quote);
				quote_end_col = col;
				container_end_col = col;
				continue;
			}
			if let Some((after, after_col)) = list_marker_end(bytes, i, icol, in_paragraph) {
				tokens.push(Container::Indent(after_col.saturating_sub(col)));
				pos = after;
				col = after_col;
				saw_list = true;
				at_start = false;
				container_end_col = col;
				continue;
			}
			let list_indent = saw_list.then_some(icol.saturating_sub(quote_end_col));
			return bytes.get(i).is_some().then_some(Prefix {
				end: i,
				indent: icol.saturating_sub(container_end_col),
				base_indent,
				quotes,
				list_indent,
				tokens,
			});
		}
	}
	fn line_end(bytes: &[u8], offset: usize) -> usize {
		let mut i = offset;
		while i < bytes.len() {
			if bytes[i] == b'\n' {
				return i + 1;
			}
			if bytes[i] == b'\r' {
				return if bytes.get(i + 1) == Some(&b'\n') {
					i + 2
				} else {
					i + 1
				};
			}
			i += 1;
		}
		bytes.len()
	}
	fn parse_ansi_body(text: &str) -> String {
		if !text.contains('\r') {
			return ansi::parse(text).text;
		}
		let mut normalized = String::with_capacity(text.len());
		let mut chars = text.chars().peekable();
		while let Some(ch) = chars.next() {
			if ch == '\r' {
				if chars.peek() == Some(&'\n') {
					chars.next();
				}
				normalized.push('\n');
			} else {
				normalized.push(ch);
			}
		}
		ansi::parse(&normalized).text
	}
	fn html_ranges(input: &str) -> Vec<(usize, usize)> {
		// `input` is already bounded to MAX_INPUT bytes (and 128 lines) by
		// `parse`, so scanning every event stays within that bound.
		Parser::new_ext(input, Options::ENABLE_STRIKETHROUGH)
			.into_offset_iter()
			.filter_map(|(event, range)| {
				matches!(event, Event::Start(Tag::HtmlBlock)).then_some((range.start, range.end))
			})
			.collect()
	}
	fn match_containers(content: &str, containers: &[Container]) -> Option<(usize, usize)> {
		let bytes = content.as_bytes();
		let mut pos = 0;
		let mut col = 0;
		let mut minimum = 0;
		for (index, token) in containers.iter().enumerate() {
			match *token {
				Container::Quote => {
					let start_col = col;
					let mut i = pos;
					let mut c = col;
					while let Some(&b) = bytes.get(i) {
						match b {
							b' ' if c - start_col < 3 => {
								i += 1;
								c += 1;
							}
							b'\t' if ((c / 4 + 1) * 4) - start_col <= 3 => {
								i += 1;
								c = (c / 4 + 1) * 4;
							}
							_ => break,
						}
					}
					if bytes.get(i) != Some(&b'>') {
						return None;
					}
					pos = i + 1;
					col = c + 1;
					if bytes.get(pos) == Some(&b' ') {
						pos += 1;
						col += 1;
					} else if bytes.get(pos) == Some(&b'\t') {
						pos += 1;
						col = (col / 4 + 1) * 4;
					}
					minimum = col;
				}
				Container::Indent(required) => {
					minimum += required;
					while col < minimum {
						match bytes.get(pos) {
							Some(b' ') => {
								pos += 1;
								col += 1;
							}
							Some(b'\t') => {
								pos += 1;
								col = (col / 4 + 1) * 4;
							}
							_ => {
								let only_indent = containers[index..]
									.iter()
									.all(|token| matches!(token, Container::Indent(_)));
								if only_indent && content[pos..].trim().is_empty() {
									return Some((content.len(), 0));
								}
								return None;
							}
						}
					}
				}
			}
		}
		let (i, col) = leading(bytes, pos, col);
		Some((i, col.saturating_sub(minimum)))
	}
	struct OpenFence {
		marker: u8,
		len: usize,
		ansi: bool,
		body_start: usize,
		containers: Vec<Container>,
	}
	let mut out: Option<String> = None;
	let mut copied = 0;
	let mut open: Option<OpenFence> = None;
	// Ordered container tokens for the active list item.
	let mut lists: Option<Vec<Container>> = None;
	let mut in_paragraph = false;
	let html = html_ranges(input);
	let mut offset = 0;
	while offset < input.len() {
		let line_end = line_end(input.as_bytes(), offset);
		let line = &input[offset..line_end];
		if open.is_none()
			&& html
				.iter()
				.any(|&(start, end)| offset < end && line_end > start)
		{
			in_paragraph = false;
			offset = line_end;
			continue;
		}
		let content = line
			.strip_suffix("\r\n")
			.or_else(|| line.strip_suffix('\n'))
			.or_else(|| line.strip_suffix('\r'))
			.unwrap_or(line);
		let bytes = content.as_bytes();
		let mut try_open = true;
		if let Some(state) = open.take() {
			let container = match_containers(content, &state.containers);
			if let Some((at_content, indent)) = container {
				try_open = false;
				let rest = &content[at_content..];
				let close = if state.marker == b'`' {
					first_run(rest.as_bytes(), state.marker, state.len).and_then(|run| {
						let inline = run > 0;
						(inline || indent <= 3).then_some((at_content + run, inline))
					})
				} else {
					let run = rest.bytes().take_while(|&b| b == state.marker).count();
					(run >= state.len
						&& indent <= 3
						&& rest[run..].bytes().all(|b| matches!(b, b' ' | b'\t')))
					.then_some((at_content, false))
				};
				if let Some((at, inline)) = close {
					if state.ansi {
						let end = if inline { offset + at } else { offset };
						let out = out.get_or_insert_with(|| String::with_capacity(input.len()));
						out.push_str(&input[copied..state.body_start]);
						out.push_str(&parse_ansi_body(&input[state.body_start..end]));
						copied = end;
					}
				} else {
					open = Some(state);
				}
			} else if state.ansi {
				let out = out.get_or_insert_with(|| String::with_capacity(input.len()));
				out.push_str(&input[copied..state.body_start]);
				out.push_str(&parse_ansi_body(&input[state.body_start..offset]));
				copied = offset;
			}
		}
		let mut line_is_list = false;
		if try_open {
			let was_in_list = lists.is_some();
			let prefix = opening_prefix(content, in_paragraph);
			let mut current_containers = None;
			if let Some(prefix) = &prefix {
				if prefix.list_indent.is_some() {
					line_is_list = true;
					lists = Some(prefix.tokens.clone());
					current_containers = Some((prefix.indent, prefix.tokens.clone()));
				} else if let Some(active) = lists.clone() {
					let active_quotes = active
						.iter()
						.filter(|token| matches!(token, Container::Quote))
						.count();
					let mut containers = active;
					let mut skipped = 0;
					for token in &prefix.tokens {
						if matches!(token, Container::Quote) && skipped < active_quotes {
							skipped += 1;
						} else {
							containers.push(*token);
						}
					}
					if let Some((_, indent)) = match_containers(content, &containers) {
						current_containers = Some((indent, containers.clone()));
						lists = Some(containers);
					} else {
						lists = None;
					}
				} else {
					current_containers = Some((prefix.indent, prefix.tokens.clone()));
				}
			} else if !content.trim().is_empty() {
				let quoted_blank = lists
					.as_ref()
					.is_some_and(|active| match_containers(content, active).is_some());
				if !quoted_blank {
					lists = None;
				}
			}
			if let Some(prefix) = prefix {
				let rest = &content[prefix.end..];
				if let Some(&marker) = rest.as_bytes().first().filter(|b| matches!(b, b'`' | b'~'))
				{
					let run = rest.bytes().take_while(|&b| b == marker).count();
					if run >= 3 && (marker != b'`' || !rest[run..].contains('`')) {
						let (allowed, containers) = if line_is_list {
							(
								(prefix.base_indent <= 3 || was_in_list) && prefix.indent <= 3,
								prefix.tokens.clone(),
							)
						} else if let Some((indent, containers)) = current_containers {
							(indent <= 3, containers)
						} else {
							(false, Vec::new())
						};
						if allowed {
							let ansi = rest[run..]
								.split_whitespace()
								.next()
								.is_some_and(|word| word.eq_ignore_ascii_case("ansi"));
							open = Some(OpenFence {
								marker,
								len: run,
								ansi,
								body_start: line_end,
								containers,
							});
						}
					}
				}
			}
		}
		if open.is_some() {
			in_paragraph = false;
		} else if try_open {
			in_paragraph = !content.trim().is_empty() && !line_is_list;
		} else {
			in_paragraph = false;
		}
		offset = line_end;
	}
	if let Some(state) = open
		&& state.ansi
	{
		let out = out.get_or_insert_with(|| String::with_capacity(input.len()));
		out.push_str(&input[copied..state.body_start]);
		out.push_str(&parse_ansi_body(&input[state.body_start..]));
		copied = input.len();
	}
	match out {
		Some(mut out) => {
			out.push_str(&input[copied..]);
			out
		}
		None => input.to_owned(),
	}
}

/// Insert a newline before a closing ``` that ends a line of fenced content and after one that
/// is followed by more text, so CommonMark sees the fence Discord would. A fence whose opening
/// line already holds the closing run (` ```one line``` `) is left for the code-span path.
fn normalize_fences(input: &str) -> std::borrow::Cow<'_, str> {
	let bytes = input.as_bytes();
	let mut out: Option<String> = None;
	let mut open = false;
	let mut i = 0;
	let mut copied = 0;
	while let Some(offset) = input[i..].find("```") {
		let at = i + offset;
		let mut run_end = at;
		while run_end < bytes.len() && bytes[run_end] == b'`' {
			run_end += 1;
		}
		let line_end = input[run_end..]
			.find('\n')
			.map_or(input.len(), |n| run_end + n);
		if !open {
			if input[run_end..line_end].contains("```") {
				// Single-line fence pair: skip past the closing run on this line.
				let close = run_end + input[run_end..line_end].find("```").unwrap_or(0);
				let mut close_end = close;
				while close_end < bytes.len() && bytes[close_end] == b'`' {
					close_end += 1;
				}
				i = close_end;
				continue;
			}
			open = true;
			i = line_end;
			continue;
		}
		let line_start = input[..at].rfind('\n').map_or(0, |n| n + 1);
		let own_line = input[line_start..at].trim().is_empty();
		let trailing = input[run_end..line_end].trim().is_empty();
		if !own_line || !trailing {
			let out = out.get_or_insert_with(|| String::with_capacity(input.len() + 8));
			if !own_line {
				out.push_str(&input[copied..at]);
				out.push('\n');
				copied = at;
			}
			if !trailing {
				out.push_str(&input[copied..run_end]);
				out.push('\n');
				copied = run_end;
			}
		}
		open = false;
		i = run_end;
	}
	match out {
		Some(mut out) => {
			out.push_str(&input[copied..]);
			std::borrow::Cow::Owned(out)
		}
		None => std::borrow::Cow::Borrowed(input),
	}
}

/// Discord quotes a line only for `> ` or `>>> ` (a space after the marker); CommonMark also
/// quotes `>text`. Escape such bare markers at line starts outside code so they stay
/// literal text. Only inserted backslashes differ from the input.
fn escape_bare_quotes(input: &str) -> std::borrow::Cow<'_, str> {
	if !input.contains('>') {
		return std::borrow::Cow::Borrowed(input);
	}
	let mut out: Option<String> = None;
	let mut copied = 0;
	let mut code = Parser::new_ext(input, Options::ENABLE_STRIKETHROUGH)
		.into_offset_iter()
		.filter_map(|(event, range)| {
			matches!(event, Event::Start(Tag::CodeBlock(_)) | Event::Code(_)).then_some(range)
		})
		.peekable();
	let mut start = 0;
	while start < input.len() {
		let end = input[start..].find('\n').map_or(input.len(), |n| start + n);
		let line = &input[start..end];
		let indent = line.len() - line.trim_start_matches(' ').len();
		let body = &line[indent..];
		if indent <= 3
			&& body.starts_with('>')
			&& !body.starts_with("> ")
			&& !body.starts_with(">>> ")
		{
			let at = start + indent;
			while code.peek().is_some_and(|range| range.end <= at) {
				code.next();
			}
			if !code.peek().is_some_and(|range| range.contains(&at)) {
				let out = out.get_or_insert_with(|| String::with_capacity(input.len() + 8));
				out.push_str(&input[copied..at]);
				out.push('\\');
				copied = at;
			}
		}
		start = end + 1;
	}
	match out {
		Some(mut out) => {
			out.push_str(&input[copied..]);
			std::borrow::Cow::Owned(out)
		}
		None => std::borrow::Cow::Borrowed(input),
	}
}

/// Text that can carry bold normalization, tagged with its enclosing link/image label.
struct TextRange {
	range: std::ops::Range<usize>,
	/// Start of the enclosing link/image label, or `None` for prose.
	context: Option<usize>,
}

/// CommonMark punctuation includes Unicode punctuation (P* categories), not just ASCII.
fn is_punctuation(c: char) -> bool {
	use unicode_general_category::GeneralCategory;
	c.is_ascii_punctuation()
		|| matches!(
			unicode_general_category::get_general_category(c),
			GeneralCategory::ConnectorPunctuation
				| GeneralCategory::DashPunctuation
				| GeneralCategory::OpenPunctuation
				| GeneralCategory::ClosePunctuation
				| GeneralCategory::InitialPunctuation
				| GeneralCategory::FinalPunctuation
				| GeneralCategory::OtherPunctuation
		)
}

/// Move trailing horizontal whitespace outside a Discord bold span before CommonMark parses it.
fn normalize_bold_whitespace(input: &str) -> std::borrow::Cow<'_, str> {
	if !input.contains(" **") && !input.contains("\t**") {
		return input.into();
	}
	let mut delimiters = input.match_indices("**");
	let Some(first) = delimiters.next() else {
		return input.into();
	};
	let Some(protected) = protect_url_markup(input) else {
		return input.into();
	};
	// Link labels emit text events, while URLs, reference definitions and code do not.
	let mut text: Vec<TextRange> = Vec::new();
	let mut implicit_reference_end = 0;
	let mut label_stack: Vec<usize> = Vec::new();
	let mut fenced = false;
	for (count, (event, range)) in Parser::new_ext(&protected, Options::ENABLE_STRIKETHROUGH)
		.into_offset_iter()
		.enumerate()
	{
		if count >= MAX_EVENTS {
			return input.into();
		}
		match event {
			Event::Start(Tag::Link { link_type, .. } | Tag::Image { link_type, .. }) => {
				label_stack.push(range.end);
				if matches!(link_type, LinkType::Shortcut | LinkType::Collapsed) {
					// In shorthand references the label doubles as the lookup key.
					implicit_reference_end = implicit_reference_end.max(range.end);
				}
			}
			Event::End(TagEnd::Link | TagEnd::Image) => {
				label_stack.pop();
			}
			Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_))) => fenced = true,
			Event::End(TagEnd::CodeBlock) => fenced = false,
			Event::Text(_) if !fenced && range.start >= implicit_reference_end => {
				let context = label_stack.last().copied();
				if let Some(previous) = text.last_mut()
					&& previous.range.end == range.start
					&& previous.context == context
				{
					previous.range.end = range.end;
				} else {
					text.push(TextRange { range, context });
				}
			}
			_ => {}
		}
	}
	let mut text = text.into_iter().peekable();
	let mut opener = None;
	let mut copied = 0;
	let mut output = String::new();
	for (at, _) in std::iter::once(first).chain(delimiters) {
		let before = input[..at].chars().next_back();
		let after = input[at + 2..].chars().next();
		if before == Some('*') || after == Some('*') || escaped(input, at) {
			continue;
		}
		while text.peek().is_some_and(|entry| entry.range.end <= at) {
			text.next();
		}
		let context = text
			.peek()
			.filter(|entry| entry.range.contains(&at) && at + 2 <= entry.range.end)
			.map(|entry| entry.context);
		if context.is_none() || &protected[at..at + 2] != "**" {
			continue;
		}
		let Some(context) = context else {
			continue;
		};
		if let Some((start, opener_context)) = opener.take()
			&& context == opener_context
		{
			let content: &str = &input[start..at];
			if !content.contains(['\n', '\r'])
				&& (before.is_some_and(|c| !c.is_whitespace())
					|| after.is_none_or(|c| c.is_whitespace() || is_punctuation(c)))
			{
				let trimmed = content.trim_end_matches([' ', '\t']);
				let mut ends = trimmed.chars().rev();
				let joins_run =
					ends.next() == Some('*') && ends.next().is_none_or(char::is_whitespace);
				if !trimmed.is_empty() && trimmed.len() < content.len() && !joins_run {
					output.push_str(&input[copied..start + trimmed.len()]);
					if escaped(input, start + trimmed.len()) {
						output.push('\\');
					}
					output.push_str("**");
					output.push_str(&content[trimmed.len()..]);
					copied = at + 2;
				}
				continue;
			}
		}
		if before.is_none_or(|c| c.is_whitespace() || is_punctuation(c))
			&& after.is_some_and(|c| !c.is_whitespace())
		{
			opener = Some((at + 2, context));
		}
	}
	if copied == 0 {
		input.into()
	} else {
		output.push_str(&input[copied..]);
		output.into()
	}
}

/// Everything one message body needs while its spans are laid out, so a quote can lay out its
/// own nested run without repeating the argument list.
#[derive(Clone, Copy)]
pub(crate) struct EditMarker(pub Option<i128>);

impl EditMarker {
	pub(crate) fn show(self, ui: &mut egui::Ui) -> egui::Response {
		let colors = crate::design::palette(ui);
		let label = crate::i18n::translate("timeline-show-with-scroll-edited");
		let font = egui::TextStyle::Small.resolve(ui.style());
		let galley = ui.fonts_mut(|fonts| fonts.layout_no_wrap(label.clone(), font, colors.muted));
		if ui.layout().main_wrap && galley.size().x > ui.available_size_before_wrap().x {
			ui.end_row();
		}
		let height = if ui.layout().is_horizontal() {
			ui.cursor().height().max(galley.size().y)
		} else {
			galley.size().y
		};
		let (rect, response) =
			ui.allocate_exact_size(egui::vec2(galley.size().x, height), egui::Sense::hover());
		let pos = egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0);
		ui.painter().galley(pos, galley, colors.muted);
		response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
		// The message row can own the pointer for selection or its hover toolbar.
		if ui.rect_contains_pointer(rect)
			&& let Some(edited) = self
				.0
				.and_then(|nanos| time::OffsetDateTime::from_unix_timestamp_nanos(nanos).ok())
		{
			response.show_tooltip_text(crate::local_time::full(edited));
		}
		response
	}
}

struct Render<'a> {
	opening: &'a mut Option<String>,
	users: &'a [model::User],
	source: Option<&'a crate::mentions::MentionSource<'a>>,
	profile: &'a mut crate::profiles::ProfileSession,
	channels: &'a [model::Channel],
	channel: &'a mut Option<Id>,
	guilds: &'a [model::Guild],
	roles: &'a [model::permissions::Role],
	images: &'a mut crate::avatars::Avatars,
	demo: bool,
	revealed: &'a mut u32,
	surface: &'a mut crate::select::Surface,
	query: &'a str,
	/// Row height reserved for artwork, so emoji and text share one baseline.
	line: Option<f32>,
	card_surface: crate::design::MessageCardSurface,
}

/// Whitespace, controls and zero-width characters: content with no visible text.
fn invisible(chr: char) -> bool {
	chr.is_whitespace()
		|| chr.is_control()
		|| matches!(chr, '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{feff}')
}

/// Text and background of a role or mass mention: the role's own color, like Discord.
/// Colored text is adjusted for contrast against the tinted pill, not the bare panel.
/// Uncolored roles use the mention palette.
fn mention_colors(ui: &egui::Ui, role_color: Option<u32>) -> (egui::Color32, egui::Color32) {
	let colors = crate::design::palette(ui);
	match role_color.filter(|rgb| *rgb != 0) {
		Some(rgb) => {
			let (background, behind) =
				crate::design::role_mention_fill(rgb, ui.visuals().panel_fill);
			(
				crate::design::role_name_color(rgb, behind, colors.mention_text),
				background,
			)
		}
		None => (colors.mention_text, colors.mention_bg),
	}
}

/// Colors a user reference from the mentioned member's live role data in this conversation.
fn user_mention_colors(
	ui: &egui::Ui,
	source: Option<&crate::mentions::MentionSource<'_>>,
	id: Id,
) -> (egui::Color32, egui::Color32) {
	let role_color = source
		.filter(|_| {
			crate::interface_tweaks::on(ui.ctx(), extensions::InterfaceTweak::UserMentionRoleColors)
		})
		.and_then(|source| source.state.live_member_name_color(source.channel, id));
	mention_colors(ui, role_color)
}

fn channel_reference_name<'a>(
	id: Id,
	channels: &'a [model::Channel],
	source: Option<&'a crate::mentions::MentionSource<'a>>,
) -> Option<&'a str> {
	source
		.and_then(|source| source.state.channel_reference_name(id))
		.or_else(|| {
			channels
				.iter()
				.find(|channel| {
					channel.id == id
						&& channel.guild.is_some()
						&& matches!(channel.kind, 0 | 5 | 10..=12 | 15 | 16)
				})
				.map(|channel| channel.name.as_str())
		})
}

/// Discord's quote rail and the gap between it and the quoted text.
const QUOTE_RAIL: i8 = 4;
const QUOTE_GAP: i8 = 8;

impl Formatted {
	/// Offline debug assertions for quote escaping and bounded literal fallbacks.
	#[cfg(all(debug_assertions, feature = "demo"))]
	pub fn debug_quote_regressions() {
		for source in [
			"~~~\n>text\n~~~",
			"```\n>text\n```",
			"~~~~\n~~~\n>text\n~~~~",
		] {
			assert_eq!(escape_bare_quotes(source), source);
			let parsed = Self::parse(source);
			assert_eq!(parsed.blocks.len(), 1);
			assert!(parsed.blocks[0].code.contains(">text"));
			assert!(!parsed.blocks[0].code.contains("\\>"));
		}
		let source = "```example```\n>text";
		assert_eq!(escape_bare_quotes(source), "```example```\n\\>text");
		let parsed = Self::parse(source);
		assert_eq!(parsed.blocks[0].code, "example");
		assert!(parsed.spans.iter().all(|(_, style)| !style.quote));
		assert!(
			parsed
				.spans
				.iter()
				.map(|(text, _)| text.as_str())
				.collect::<String>()
				.contains(">text")
		);
		for source in [
			format!(">raw\n{}", "*x* ".repeat(MAX_EVENTS + 64)),
			format!(">raw\n{}", "||x|| ".repeat(33)),
			format!(">raw\n||{}", "x".repeat(MAX_INPUT)),
		] {
			let parsed = Self::parse(&source);
			assert!(parsed.limited);
			assert_eq!(parsed.spans[0].0, source[..source.len().min(MAX_INPUT)]);
			assert_eq!(parsed.spoilers, source.contains("||"));
		}
	}

	pub fn parse(source: &str) -> Self {
		let mut end = source.len().min(MAX_INPUT);
		while !source.is_char_boundary(end) {
			end -= 1;
		}
		if let Some((line_end, _)) = source[..end].match_indices('\n').nth(127) {
			end = line_end;
		}
		// Discord closes a fence at the end of any line (` ```js\ncode``` `); CommonMark needs
		// the closing fence on its own line. Only inserted newlines differ from the source.
		let normalized = normalize_fences(&source[..end]);
		let normalized = escape_bare_quotes(&normalized);
		let normalized = normalize_bold_whitespace(&normalized);
		let input: &str = &normalized;
		let mut output = Self {
			spans: Vec::new(),
			blocks: Vec::new(),
			mention_count: 0,
			links: Vec::new(),
			limited: end < source.len(),
			spoilers: false,
			artwork: false,
			jumbo: false,
			link_occurrence: 0,
		};
		let mut stack = Vec::new();
		let mut style = Style::default();
		// Excess ANSI fences have no cached block; collect their bounded text once
		// so controls split across parser events are still sanitized.
		let mut overflow_ansi: Option<String> = None;
		// Spoiler scope is independent of Markdown's style stack: emphasis and
		// link boundaries may start or end inside a concealed region.
		let mut open_spoiler: Option<(usize, u8)> = None;
		let mut regions = 0;
		// Discord semantics that CommonMark lacks: `>>> ` quotes the rest of the message,
		// `> ` quotes exactly one line, `-# ` marks one line as subtext, and blank lines
		// between blocks are kept instead of collapsed.
		let mut quote_all = false;
		let mut quote_lazy = false;
		let mut subtext = false;
		let mut block_end = 0;
		let mut after_heading = false;
		let mut lists: Vec<Option<u64>> = Vec::new();
		let line_prefix = |at: usize| -> &str {
			let line_start = input[..at].rfind('\n').map_or(0, |i| i + 1);
			&input[line_start..at]
		};
		let literal = |text: &str, range: &std::ops::Range<usize>| {
			text == &input[range.clone()]
				&& input[..range.start]
					.bytes()
					.rev()
					.take_while(|b| *b == b'\\')
					.count()
					% 2
					== 0
		};
		let Some(parser_input) = protect_url_markup(input) else {
			return Self::limited_literal(&source[..end], source.contains("||"));
		};
		let protected = matches!(&parser_input, std::borrow::Cow::Owned(_));
		let mut events = Parser::new_ext(&parser_input, Options::ENABLE_STRIKETHROUGH)
			.into_offset_iter()
			.map(|(event, range)| {
				let event = match event {
					Event::Text(text)
						if protected && text.as_ref() == &parser_input[range.clone()] =>
					{
						Event::Text(input[range.clone()].into())
					}
					event => event,
				};
				(event, range)
			})
			.peekable();
		// Merge only unchanged source text. Entity/escape expansions stay separate and inert,
		// even when followed by an identical literal reference.
		let events = std::iter::from_fn(|| {
			let (event, mut range) = events.next()?;
			let event = match event {
				Event::Text(text) if literal(&text, &range) => {
					let mut joined = text.into_string();
					while let Some((Event::Text(next), next_range)) = events.peek() {
						if range.end != next_range.start || !literal(next, next_range) {
							break;
						}
						joined.push_str(next);
						range.end = next_range.end;
						events.next();
					}
					Event::Text(joined.into())
				}
				event => event,
			};
			Some((event, range))
		});
		for (count, (event, range)) in events.enumerate() {
			if count >= MAX_EVENTS || stack.len() > MAX_DEPTH {
				return Self::limited_literal(&source[..end], source.contains("||"));
			}
			style.spoiler = open_spoiler.map(|(_, region)| region);
			if quote_all {
				style.quote = true;
			} else if quote_lazy {
				style.quote = false;
			}
			style.small = subtext;
			if matches!(
				event,
				Event::Start(
					Tag::Paragraph
						| Tag::Heading { .. }
						| Tag::CodeBlock(_)
						| Tag::BlockQuote(_)
						| Tag::List(_)
						| Tag::Item
				) | Event::Rule
			) {
				// Source blank lines between blocks are kept. A block whose range excludes its
				// own line terminator (fenced code) contributes one newline that is not blank.
				if range.start > block_end && !output.spans.is_empty() {
					let mut blank = input[block_end..range.start].matches('\n').count();
					if blank > 0 && !input[..block_end].ends_with('\n') {
						blank -= 1;
					}
					// A blank line inside a `>>>` quote belongs to its rail, not to the text around it.
					let heading_to_list =
						after_heading && matches!(event, Event::Start(Tag::List(_)));
					for line in 0..blank {
						output.push(
							"\n",
							Style {
								quote: style.quote,
								compact_gap: heading_to_list && line == 0,
								..Style::default()
							},
						);
					}
				}
				after_heading = false;
				block_end = block_end.max(range.start);
			}
			match event {
				Event::Start(tag) => {
					stack.push(style);
					match tag {
						Tag::Strong if input[range.start..].starts_with("__") => {
							style.underline = true;
						}
						Tag::Strong => style.strong = true,
						Tag::Heading { level, .. } => {
							let level = level as u8;
							if level <= 3 {
								style.strong = true;
								style.heading = level;
							} else {
								// Discord has three heading levels; deeper markers stay literal.
								output.push(&"#".repeat(usize::from(level)), style);
								output.push(" ", style);
							}
						}
						Tag::Emphasis => style.italic = true,
						Tag::Strikethrough => style.strike = true,
						Tag::CodeBlock(CodeBlockKind::Fenced(info)) => {
							style.code = true;
							style.block = output.open_block(&info);
							overflow_ansi = (style.block.is_none()
								&& info
									.split_whitespace()
									.next()
									.is_some_and(|word| word.eq_ignore_ascii_case("ansi")))
							.then(String::new);
						}
						// Discord has no indented code blocks: four leading spaces stay prose.
						Tag::CodeBlock(CodeBlockKind::Indented) | Tag::Paragraph => {}
						Tag::BlockQuote(_) => {
							style.quote = true;
							if input[range.start..].starts_with(">>>") {
								quote_all = true;
							}
						}
						Tag::List(start) => lists.push(start),
						Tag::Item => {
							let indent = "  ".repeat(lists.len().saturating_sub(1));
							let marker = match lists.last_mut() {
								Some(Some(number)) => {
									let marker = format!("{indent}{number}. ");
									*number = number.saturating_add(1);
									marker
								}
								_ => format!("{indent}• "),
							};
							let list_marker = Style {
								list_marker: true,
								..style
							};
							output.push(&marker, list_marker);
						}
						Tag::Link {
							dest_url,
							link_type,
							..
						} => {
							style.no_autolink = true;
							style.link = output.add_link(&dest_url);
							style.message_link = link_type == LinkType::Autolink;
							style.link_occurrence = if style.link.is_some() {
								output.next_link_occurrence()
							} else {
								0
							};
						}
						Tag::Image { .. } => {
							style.no_autolink = true;
							output.push("[image: ", style);
						}
						_ => {}
					}
				}
				Event::End(tag) => {
					if matches!(tag, TagEnd::CodeBlock)
						&& let Some(raw) = overflow_ansi.take()
					{
						output.push(&ansi::parse(&raw).text, style);
					}
					match tag {
						TagEnd::Paragraph
						| TagEnd::Heading(_)
						| TagEnd::CodeBlock
						| TagEnd::BlockQuote(_)
						| TagEnd::Item => {
							// A fenced block, quote or loose list item can already end its line.
							if !(matches!(
								tag,
								TagEnd::CodeBlock | TagEnd::BlockQuote(_) | TagEnd::Item
							) && output.line_start())
							{
								output.push("\n", style);
							}
							if let Some(block) = style.block {
								output.close_block(block);
							}
							subtext = false;
							after_heading =
								matches!(tag, TagEnd::Heading(level) if level as u8 <= 3);
							let end = if matches!(tag, TagEnd::Item) {
								// The parser includes trailing blank lines in list item ranges.
								input[..range.end]
									.trim_end_matches([' ', '\t', '\r', '\n'])
									.len()
							} else {
								range.end
							};
							block_end = block_end.max(end);
						}
						TagEnd::List(_) => {
							lists.pop();
							let end = input[..range.end]
								.trim_end_matches([' ', '\t', '\r', '\n'])
								.len();
							block_end = block_end.max(end);
						}
						TagEnd::Image => output.push("]", style),
						_ => {}
					}
					if matches!(tag, TagEnd::BlockQuote(_)) {
						quote_lazy = false;
					}
					style = stack.pop().unwrap_or_default();
				}
				Event::Text(text) => {
					if let Some(raw) = &mut overflow_ansi {
						raw.push_str(&text);
						continue;
					}
					let mut range = range;
					let mut text: &str = &text;
					if !style.code
						&& text.starts_with("-# ")
						&& literal(text, &range)
						&& line_prefix(range.start)
							.chars()
							.all(|c| c == '>' || c == ' ')
					{
						subtext = true;
						style.small = true;
						text = &text[3..];
						range.start += 3;
					}
					if style.code || text != &input[range.clone()] {
						output.push(text, style);
						if let Some(block) = style.block {
							output.blocks[usize::from(block)].code.push_str(text);
						}
					} else {
						// A raw-equal Text event can begin with one escaped character
						// followed by ordinary source text. Keep that first character
						// inert without suppressing later literal spoiler delimiters.
						let escaped = if literal(text, &range) {
							0
						} else {
							text.chars().next().map_or(0, char::len_utf8)
						};
						output.push(&text[..escaped], style);
						let expanded =
							expand_shortcodes(&text[escaped..], input, range.start + escaped);
						if !output.push_spoiler_literal(
							&expanded,
							style,
							&mut open_spoiler,
							&mut regions,
						) {
							return Self::limited_literal(&source[..end], true);
						}
					}
				}
				Event::Html(text) | Event::InlineHtml(text) => {
					let inert = Style {
						no_autolink: true,
						..style
					};
					if literal(&text, &range) {
						if !output.push_spoiler_literal(
							&text,
							inert,
							&mut open_spoiler,
							&mut regions,
						) {
							return Self::limited_literal(&source[..end], true);
						}
					} else {
						output.push(&text, inert);
					}
				}
				// ` ```code``` ` on one line is a fence to Discord but a code span to CommonMark.
				Event::Code(text) if input[range.clone()].starts_with("```") => {
					let block = output.open_block("");
					let style = Style {
						code: true,
						block,
						..style
					};
					output.push(&text, style);
					if let Some(block) = block {
						output.blocks[usize::from(block)].code.push_str(&text);
						output.close_block(block);
					}
				}
				Event::Code(text) => output.push(
					&text,
					Style {
						code: true,
						..style
					},
				),
				Event::SoftBreak | Event::HardBreak => {
					subtext = false;
					if style.quote && !quote_all && !quote_lazy {
						// A `> ` quote covers one line; CommonMark's lazy continuation does not.
						quote_lazy = !input[range.end..].trim_start_matches(' ').starts_with('>');
					}
					output.push("\n", style);
				}
				Event::Rule => output.push("────────\n", style),
				_ => {}
			}
		}
		if let Some((opening, region)) = open_spoiler {
			if end < source.len() {
				// A closing delimiter may be outside our byte/line window.
				return Self::limited_literal(&source[..end], true);
			}
			// An unmatched opening delimiter is literal, including its contents.
			for (_, style) in &mut output.spans[opening..] {
				if style.spoiler == Some(region) {
					style.spoiler = None;
				}
			}
		}
		// Block endings separate content, but the final one must not add an empty chat line.
		for (text, style) in output.spans.iter_mut().rev() {
			text.truncate(text.trim_end_matches('\n').len());
			if !text.is_empty() || style.block.is_some() {
				break;
			}
		}
		output.artwork = has_artwork(&output.spans)
			|| output
				.links
				.iter()
				.any(|url| model::ImageShare::from_url(url).is_some());
		output.jumbo = only_emoji(&output.spans, &output.blocks, output.mention_count);
		output
	}

	/// Match artwork links painted by show_run. A label equal to the stored
	/// destination still needs its image preview.
	pub(crate) fn has_inline_emoji(&self, id: Id, revealed: u32) -> bool {
		if !self.artwork {
			return false;
		}
		// show_rtl paints link labels, so that paragraph still needs its preview.
		self.spans
			.chunk_by(|a, b| a.1.block.is_none() && b.1.block.is_none() && a.1.quote == b.1.quote)
			.any(|paragraph| {
				paragraph[0].1.block.is_none()
					&& paragraph
						.chunk_by(|a, b| a.1.link_occurrence == b.1.link_occurrence)
						.any(|run| {
							let style = run[0].1;
							let Some(index) = style.link else {
								return false;
							};
							let url = &self.links[index];
							let label = run.iter().flat_map(|(text, _)| text.bytes());
							!label.eq(url.bytes())
								&& matches!(
									model::ImageShare::from_url(url),
									Some(model::ImageShare::Emoji { id: found, .. }) if found == id
								)
						})
					&& !uses_rtl_layout(paragraph, revealed)
			})
	}

	pub fn missing_channel_reference(
		&self,
		state: &client_core::State,
		revealed: u32,
	) -> Option<Id> {
		self.spans.iter().find_map(|(_, style)| {
			style
				.channel
				.filter(|_| {
					style
						.spoiler
						.is_none_or(|region| revealed & 1 << region != 0)
				})
				.filter(|id| {
					state.channel(*id).is_none() && state.channel_reference_name(*id).is_none()
				})
		})
	}
	fn limited_literal(input: &str, concealed: bool) -> Self {
		let mut formatted = Self {
			spans: vec![(
				sanitize_fenced_ansi(input),
				Style {
					spoiler: concealed.then_some(0),
					..Default::default()
				},
			)],
			blocks: Vec::new(),
			mention_count: 0,
			links: Vec::new(),
			limited: true,
			spoilers: concealed,
			artwork: false,
			jumbo: false,
			link_occurrence: 0,
		};
		formatted.artwork = has_artwork(&formatted.spans);
		formatted.jumbo = only_emoji(&formatted.spans, &formatted.blocks, formatted.mention_count);
		formatted
	}
	fn push_spoiler_literal(
		&mut self,
		text: &str,
		mut style: Style,
		open: &mut Option<(usize, u8)>,
		regions: &mut u8,
	) -> bool {
		let mut consumed = 0;
		let mut search = 0;
		while let Some(offset) = text[search..].find("||") {
			let start = search + offset;
			search = start + 1;
			if text[..start]
				.bytes()
				.rev()
				.take_while(|byte| *byte == b'\\')
				.count()
				% 2
				!= 0
			{
				continue;
			}
			self.push_literal(&text[consumed..start], style);
			if let Some((opening, region)) = open.take() {
				// Spoilers hiding nothing visible (Discord's ping-hiding trick repeats
				// hundreds) merge with an adjacent empty one, so they use one region.
				let empty = self.spans[opening + 1..]
					.iter()
					.all(|(text, _)| text.chars().all(invisible));
				let merged = empty
					&& opening > 0
					&& self.spans[opening - 1].0.is_empty()
					&& self.spans[opening - 1].1.spoiler.is_some();
				if merged {
					self.spans.truncate(opening);
				} else {
					if empty {
						self.spans.truncate(opening + 1);
					}
					// Retain an empty marker so an empty paired region still has a reveal control.
					self.spans[opening].0.clear();
					self.spans[opening].1.spoiler = Some(region);
					// A region reused at the cap already counts.
					if region == *regions {
						*regions += 1;
					}
				}
				self.spoilers = true;
				style.spoiler = None;
			} else {
				// At the cap, a spoiler directly after an empty one may still merge into it,
				// so it provisionally shares that region instead of concealing everything.
				let region = if *regions < MAX_SPOILERS {
					*regions
				} else if let Some(previous) = self
					.spans
					.last()
					.and_then(|(text, previous)| previous.spoiler.filter(|_| text.is_empty()))
				{
					previous
				} else {
					return false;
				};
				let opening = self.spans.len();
				self.push("||", style);
				*open = Some((opening, region));
				style.spoiler = Some(region);
			}
			consumed = start + 2;
			search = consumed;
		}
		self.push_literal(&text[consumed..], style);
		true
	}
	fn push_literal(&mut self, text: &str, style: Style) {
		if style.no_autolink {
			self.push(text, style);
		} else {
			self.push_mentions(text, style, text);
		}
	}
	fn add_link(&mut self, target: &str) -> Option<usize> {
		let normalized = external_url(target)?;
		// Keep the original spelling whenever normalization could yield a chat route.
		// Otherwise a raw /../ or /%2e%2e/ attack becomes an internal link at click time.
		let url = if discord_chat_link(&normalized).is_some() {
			target.to_owned()
		} else {
			normalized
		};
		if let Some(index) = self.links.iter().position(|existing| *existing == url) {
			return Some(index);
		}
		if self.links.len() >= MAX_LINKS {
			return None;
		}
		self.links.push(url);
		Some(self.links.len() - 1)
	}
	fn next_link_occurrence(&mut self) -> u32 {
		self.link_occurrence = self.link_occurrence.saturating_add(1);
		self.link_occurrence
	}
	fn push_autolinks(&mut self, text: &str, style: Style) {
		let mut consumed = 0;
		let mut scanned = 0;
		for word in text.split_whitespace() {
			let start = scanned + text[scanned..].find(word).expect("word from source");
			scanned = start + word.len();
			let candidate = word.trim_start_matches(['(', '[', '{']);
			if let Some(target) = bare_url(candidate)
				&& let Some(link) = self.add_link(target)
			{
				let link_start = start + word.len() - candidate.len();
				self.push(&text[consumed..link_start], style);
				let link_occurrence = self.next_link_occurrence();
				self.push(
					target,
					Style {
						link: Some(link),
						link_occurrence,
						message_link: true,
						..style
					},
				);
				consumed = link_start + target.len();
			}
		}
		self.push(&text[consumed..], style);
	}
	fn push_mentions(&mut self, text: &str, style: Style, source: &str) {
		let mut consumed = 0;
		let mut raw_cursor = 0;
		for (start, _) in text.match_indices(['<', '@']) {
			if start < consumed {
				continue;
			}
			let reference = &text[start..];
			if let Some((seconds, kind, len)) = model::timestamp_prefix(reference) {
				let token = &text[start..start + len];
				let Some(raw_start) = source[raw_cursor..].find(token).map(|i| i + raw_cursor)
				else {
					continue;
				};
				raw_cursor = raw_start + len;
				if escaped(source, raw_start) {
					continue;
				}
				self.push_autolinks(&text[consumed..start], style);
				self.push(
					token,
					Style {
						timestamp: Some((seconds, kind)),
						..style
					},
				);
				consumed = start + len;
				continue;
			}
			let is_role = reference.starts_with("<@&");
			let is_game = reference.starts_with("<@$");
			let (id, len, is_channel, mass_mention) =
				if let Some(len) = model::mass_mention_prefix(reference) {
					(None, len, false, true)
				} else {
					let is_channel = reference.starts_with("<#");
					let Some((id, len)) = (if is_channel {
						model::channel_mention_prefix(reference)
					} else if is_role {
						model::role_mention_prefix(reference)
					} else if is_game {
						model::game_mention_prefix(reference)
					} else {
						model::user_mention_prefix(reference)
					}) else {
						continue;
					};
					(Some(id), len, is_channel, false)
				};
			if self.mention_count >= model::MAX_MENTIONS {
				self.limited = true;
				break;
			}
			let token = &text[start..start + len];
			let Some(raw_start) = source[raw_cursor..].find(token).map(|i| i + raw_cursor) else {
				continue;
			};
			raw_cursor = raw_start + len;
			if escaped(source, raw_start) {
				continue;
			}
			self.push_autolinks(&text[consumed..start], style);
			self.push(
				token,
				Style {
					mention: id.filter(|_| !is_channel && !is_role && !is_game),
					game: id.filter(|_| is_game),
					role: id.filter(|_| is_role),
					mass_mention,
					channel: id.filter(|_| is_channel),
					..style
				},
			);
			self.mention_count += 1;
			consumed = start + len;
		}
		self.push_autolinks(&text[consumed..], style);
	}
	/// True when the message is only emoji, so the caller can draw it at the larger size.
	pub fn jumbo(&self) -> bool {
		self.jumbo
	}
	#[cfg(test)]
	pub fn show(&self, ui: &mut egui::Ui, opening: &mut Option<String>) {
		let mut profile = crate::profiles::ProfileSession::default();
		self.show_mentions(ui, opening, &[], &mut profile);
	}
	#[cfg(test)]
	pub fn show_mentions(
		&self,
		ui: &mut egui::Ui,
		opening: &mut Option<String>,
		users: &[model::User],
		profile: &mut crate::profiles::ProfileSession,
	) {
		self.show_with_images(
			ui,
			opening,
			&mut None,
			users,
			None,
			profile,
			(&mut crate::avatars::Avatars::default(), true, &[]),
			crate::design::MessageCardSurface::Opaque,
		);
	}
	#[allow(clippy::too_many_arguments)]
	pub fn show_with_images(
		&self,
		ui: &mut egui::Ui,
		opening: &mut Option<String>,
		channel: &mut Option<Id>,
		users: &[model::User],
		source: Option<&crate::mentions::MentionSource<'_>>,
		profile: &mut crate::profiles::ProfileSession,
		media: (&mut crate::avatars::Avatars, bool, &[model::Guild]),
		card_surface: crate::design::MessageCardSurface,
	) {
		let (images, demo, guilds) = media;
		let mut revealed = u32::MAX;
		let mut surface = crate::select::Surface::new(ui, "body");
		self.show_references(
			ui,
			opening,
			users,
			source,
			profile,
			(&[], channel, guilds, &[]),
			(images, demo, &mut revealed),
			&mut surface,
			card_surface,
		);
		surface.finish(ui);
	}
	#[allow(clippy::too_many_arguments)]
	pub fn show_references(
		&self,
		ui: &mut egui::Ui,
		opening: &mut Option<String>,
		users: &[model::User],
		source: Option<&crate::mentions::MentionSource<'_>>,
		profile: &mut crate::profiles::ProfileSession,
		references: (
			&[model::Channel],
			&mut Option<Id>,
			&[model::Guild],
			&[model::permissions::Role],
		),
		media: (&mut crate::avatars::Avatars, bool, &mut u32),
		surface: &mut crate::select::Surface,
		card_surface: crate::design::MessageCardSurface,
	) {
		self.show_references_indented(
			ui,
			opening,
			users,
			source,
			profile,
			references,
			media,
			surface,
			card_surface,
			0.0,
		);
	}
	/// [`Self::show_references`] with a hanging indent for wrapped rows.
	#[allow(clippy::too_many_arguments)]
	pub(crate) fn show_references_indented(
		&self,
		ui: &mut egui::Ui,
		opening: &mut Option<String>,
		users: &[model::User],
		source: Option<&crate::mentions::MentionSource<'_>>,
		profile: &mut crate::profiles::ProfileSession,
		references: (
			&[model::Channel],
			&mut Option<Id>,
			&[model::Guild],
			&[model::permissions::Role],
		),
		media: (&mut crate::avatars::Avatars, bool, &mut u32),
		surface: &mut crate::select::Surface,
		card_surface: crate::design::MessageCardSurface,
		wrap_indent: f32,
	) {
		self.show_search_indented(
			ui,
			opening,
			users,
			source,
			profile,
			references,
			media,
			surface,
			"",
			card_surface,
			wrap_indent,
		);
	}
	#[allow(clippy::too_many_arguments)]
	pub fn show_search(
		&self,
		ui: &mut egui::Ui,
		opening: &mut Option<String>,
		users: &[model::User],
		source: Option<&crate::mentions::MentionSource<'_>>,
		profile: &mut crate::profiles::ProfileSession,
		references: (
			&[model::Channel],
			&mut Option<Id>,
			&[model::Guild],
			&[model::permissions::Role],
		),
		media: (&mut crate::avatars::Avatars, bool, &mut u32),
		surface: &mut crate::select::Surface,
		query: &str,
		card_surface: crate::design::MessageCardSurface,
	) {
		self.show_search_indented(
			ui,
			opening,
			users,
			source,
			profile,
			references,
			media,
			surface,
			query,
			card_surface,
			0.0,
		);
	}
	/// [`Self::show_search`] with a hanging indent for wrapped rows, for a pending
	/// compact row whose author header already sits on the body's first line.
	#[allow(clippy::too_many_arguments)]
	pub(crate) fn show_search_indented(
		&self,
		ui: &mut egui::Ui,
		opening: &mut Option<String>,
		users: &[model::User],
		source: Option<&crate::mentions::MentionSource<'_>>,
		profile: &mut crate::profiles::ProfileSession,
		references: (
			&[model::Channel],
			&mut Option<Id>,
			&[model::Guild],
			&[model::permissions::Role],
		),
		media: (&mut crate::avatars::Avatars, bool, &mut u32),
		surface: &mut crate::select::Surface,
		query: &str,
		card_surface: crate::design::MessageCardSurface,
		wrap_indent: f32,
	) {
		self.show_body(
			ui,
			opening,
			users,
			source,
			profile,
			references,
			media,
			surface,
			query,
			card_surface,
			None,
			wrap_indent,
		);
	}

	#[allow(clippy::too_many_arguments)]
	pub(crate) fn show_body(
		&self,
		ui: &mut egui::Ui,
		opening: &mut Option<String>,
		users: &[model::User],
		source: Option<&crate::mentions::MentionSource<'_>>,
		profile: &mut crate::profiles::ProfileSession,
		references: (
			&[model::Channel],
			&mut Option<Id>,
			&[model::Guild],
			&[model::permissions::Role],
		),
		media: (&mut crate::avatars::Avatars, bool, &mut u32),
		surface: &mut crate::select::Surface,
		query: &str,
		card_surface: crate::design::MessageCardSurface,
		edited: Option<EditMarker>,
		wrap_indent: f32,
	) {
		let (channels, channel, guilds, roles) = references;
		let (images, demo, revealed) = media;
		// Relative timestamps age without input; a coarse tick keeps them honest without a timer.
		if self
			.spans
			.iter()
			.any(|(_, style)| matches!(style.timestamp, Some((_, b'R'))))
		{
			ui.ctx()
				.request_repaint_after(crate::local_time::TIMESTAMP_REFRESH);
		}
		// Wrapping rows only grow around widgets placed after the tallest one, so a
		// mention before an emoji would keep the body line height and ride above the
		// picture. A zero-width reservation gives every widget on the line the artwork
		// height first; text is then centred in the same row everywhere.
		let line = self.artwork.then(|| crate::emoji::inline_size(ui));
		let mut render = Render {
			opening,
			users,
			source,
			profile,
			channels,
			channel,
			guilds,
			roles,
			images,
			demo,
			revealed,
			surface,
			query,
			line,
			card_surface,
		};
		self.show_run(ui, &self.spans, &mut render, false, edited, wrap_indent);
	}
	/// One wrapped paragraph flow. `quoted` marks the nested run inside a quote rail, where
	/// another rail would repeat the indent instead of ending it.
	fn show_run(
		&self,
		ui: &mut egui::Ui,
		spans: &[(String, Style)],
		render: &mut Render<'_>,
		quoted: bool,
		edited: Option<EditMarker>,
		indent: f32,
	) {
		// `indent` is the compact header's first-row width only: the body
		// was rebased to the row origin, so wrapped rows naturally start
		// at that origin (weakly under avatar/name) with no wrap_indent.
		let line = render.line;
		// Only the first inline run of the flow sits beside a compact header, so only
		// its wrapped rows fall back under it; later paragraphs start at the row edge.
		let mut indent = indent;
		ui.allocate_ui_with_layout(
			egui::vec2(ui.available_width(), 0.0),
			egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true),
			|ui| {
				ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
				ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
				// Reserve the compact header's first-row width before the first
				// content widget of any kind (text, mention, channel, spoiler,
				// forwarded label handled by caller): without it those draw at
				// the row origin under the author name.
				let mut spacer_taken = false;
				let take_spacer = |ui: &mut egui::Ui, taken: &mut bool, indent: f32| {
					if !*taken && indent > 0.0 {
						ui.allocate_space(egui::vec2(indent, 0.0));
						*taken = true;
					}
				};
				let reserve = |ui: &mut egui::Ui| {
					// A zero-width allocation never intersects egui's current row, so egui
					// restarts the row at the reservation's height. On a taller row (a heading)
					// that shrank it, and an inline item wrapping below rose into the heading.
					if let Some(height) = line
						&& ui.cursor().height() < height
					{
						ui.allocate_space(egui::vec2(0.0, height));
					}
				};
				let mut start = 0;
				let mut edited = edited;
				// First inline run sits beside a compact header that was rebased to the
				// row origin: reserve that header's width on the first row so text
				// starts after the name (and wraps below it on a long name via Label's
				// first-row indentation). Quote/code branches end the row themselves
				// and must not get this blank first row, so it is taken lazily.
				let first_row_spacer = indent;
				// A formatted LTR paragraph is classified once, rather than rescanning
				// its remaining suffix for every inline style or action.
				let mut ltr_until = 0;
				while start < spans.len() {
					// Discord's quote rail spans the whole block: a nested run keeps every
					// wrapped line inside the indent, and the rail is painted around it.
					if !quoted && spans[start].1.quote {
						let count = spans[start..]
							.iter()
							.take_while(|(_, style)| style.quote)
							.count();
						let mut quoted_spans = &spans[start..start + count];
						while quoted_spans.last().is_some_and(|(text, style)| {
							style.block.is_none() && text.trim_matches('\n').is_empty()
						}) {
							quoted_spans = &quoted_spans[..quoted_spans.len() - 1];
						}
						if !quoted_spans.is_empty() {
							let quote_marker = if start + count == spans.len() {
								edited.take()
							} else {
								None
							};
							// Keep the full block height before an emoji's zero-width reservation
							// or a wrapped label can reset this horizontal flow's current row.
							// Beside a compact header the quote drops below the name, like
							// Discord, instead of starting on the header line. end_row()
							// resets the cursor to the row's left edge, so indent via a
							// child offset from that edge instead of add_space before it.
							// Narrow fallback like the inline path: if the offset would
							// leave a sliver for rail+gap+text, drop it and start at the edge.
							let block_indent = 0.0f32;
							if !spacer_taken && first_row_spacer > 0.0 {
								// Reserve the header's height: the wrapping flow's first
								// row is empty here, so end_row alone would put the
								// quote on the header line over the name. `line` is the
								// artwork height only; fall back to the body row height.
								let height = line.unwrap_or_else(|| {
									ui.text_style_height(&egui::TextStyle::Body)
								});
								ui.allocate_space(egui::vec2(0.0, height));
								spacer_taken = true;
							}
							ui.end_row();
							let colors = crate::design::palette(ui);
							let max = ui.max_rect();
							let rect = egui::Rect::from_min_max(
								egui::pos2(max.left() + block_indent, ui.cursor().top()),
								max.right_bottom(),
							);
							let mut quote_ui = ui.new_child(
								egui::UiBuilder::new()
									.max_rect(rect)
									.layout(egui::Layout::top_down(egui::Align::Min)),
							);
							{
								let ui = &mut quote_ui;
								let width = ui.available_width();
								ui.set_width(width);
								let block = egui::Frame::new()
									.inner_margin(egui::Margin {
										left: QUOTE_RAIL + QUOTE_GAP,
										right: 0,
										top: 2,
										bottom: 2,
									})
									.show(ui, |ui| {
										self.show_run(
											ui,
											quoted_spans,
											render,
											true,
											quote_marker,
											0.0,
										);
									});
								let rect = block.response.rect;
								ui.painter().rect_filled(
									egui::Rect::from_min_size(
										rect.left_top(),
										egui::vec2(f32::from(QUOTE_RAIL), rect.height()),
									),
									2.0,
									colors.selected,
								);
							}
							ui.advance_cursor_after_rect(quote_ui.min_rect());
							ui.end_row();
						}
						start += count;
						continue;
					}
					if start >= ltr_until
						&& spans[start].1.block.is_none()
						&& (quoted || !spans[start].1.quote)
					{
						let count = spans[start..]
							.iter()
							.take_while(|(_, style)| {
								style.block.is_none() && (quoted || !style.quote)
							})
							.count();
						let paragraph = &spans[start..start + count];
						if uses_rtl_layout(paragraph, *render.revealed) {
							take_spacer(ui, &mut spacer_taken, first_row_spacer);
							reserve(ui);
							self.show_rtl(ui, paragraph, render);
							start += count;
							continue;
						}
						ltr_until = start + count;
					}
					let spoiler = spans[start].1.spoiler;
					if let Some(region) = spoiler
						&& *render.revealed & (1_u32 << region) == 0
					{
						// Hidden text never reaches labels, selection, tooltips, links,
						// mention actions, accessibility values or emoji image requests.
						let count = spans[start..]
							.iter()
							.take_while(|(_, style)| style.spoiler == spoiler)
							.count();
						// Like Discord, a concealed spoiler is a block the size of its text. The
						// text is only measured, never painted or exposed.
						// Ignore delimiters and invisible characters, which have no visible width.
						let hidden: String = spans[start..start + count]
							.iter()
							.flat_map(|(text, _)| text.chars())
							.filter(|chr| *chr != '|' && !invisible(*chr))
							.collect();
						let font = egui::TextStyle::Body.resolve(ui.style());
						let row = ui.fonts_mut(|fonts| fonts.row_height(&font));
						let measured = ui
							.fonts_mut(|fonts| {
								fonts.layout_no_wrap(hidden, font, egui::Color32::TRANSPARENT)
							})
							.size();
						let size = egui::vec2(
							measured
								.x
								.clamp(row * 0.5, ui.max_rect().width().max(row * 0.5)),
							measured.y.max(row),
						);
						take_spacer(ui, &mut spacer_taken, first_row_spacer);
						// Occupy the message's row height; the block itself is text height.
						let (slot, response) = ui.allocate_exact_size(
							egui::vec2(size.x, size.y.max(render.line.unwrap_or(0.0))),
							egui::Sense::click(),
						);
						let rect = egui::Rect::from_center_size(slot.center(), size);
						let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
						response.widget_info(|| {
							egui::WidgetInfo::labeled(
								egui::Role::Button,
								ui.is_enabled(),
								crate::i18n::translate("markdown-show-run-reveal-spoiler"),
							)
						});
						if ui.is_rect_visible(rect) {
							let muted = crate::design::palette(ui).muted;
							let fill =
								muted.gamma_multiply(if response.hovered() { 0.7 } else { 0.55 });
							ui.painter()
								.rect_filled(rect, crate::channel_pill::RADIUS, fill);
						}
						render.surface.keep(&response);
						if response.clicked() {
							*render.revealed |= 1_u32 << region;
						}
						start += count;
						continue;
					}
					if spans[start].0.is_empty() && spans[start].1.block.is_none() {
						start += 1;
						continue;
					}
					if let Some(id) = spans[start].1.channel {
						take_spacer(ui, &mut spacer_taken, first_row_spacer);
						reserve(ui);
						if let Some(pill) =
							crate::channel_pill::Pill::channel(id, render.channels, render.source)
						{
							let known = channel_reference_name(id, render.channels, render.source)
								.is_some();
							// Like Discord, selecting a channel reference copies `#name`.
							let copied = format!("#{}", pill.name);
							let response = pill
								.show(
									ui,
									render.images,
									render.demo,
									render.line,
									Some((&mut *render.surface, &copied)),
								)
								.on_hover_text(crate::i18n::translate(if known {
									"markdown-show-run-open-channel"
								} else {
									"markdown-show-run-load-channel"
								}));
							if response.clicked() {
								*render.channel = Some(id);
							}
						} else {
							// Like fenced code, this label brings its own galley: let the
							// block register it in reading order.
							let (galley_pos, galley, response) = egui::Label::new(&spans[start].0)
								.selectable(true)
								.layout_in_ui(ui);
							let response = response.on_hover_text(crate::i18n::translate(
								"markdown-show-run-channel-unavailable-or-unsupported-in-this-session",
							));
							render.surface.keep(&response);
							render.surface.embed(&response, galley_pos, galley);
						}
						start += 1;
						continue;
					}
					if let Some(id) = spans[start].1.game {
						take_spacer(ui, &mut spacer_taken, first_row_spacer);
						reserve(ui);
						let catalog = render.source.map(|s| &s.state.game_mentions);
						let label = game_label(catalog, id);
						let key = catalog
							.and_then(|games| games.find(id))
							.map_or_else(|| format!("app-icon-{id}"), model::GameMention::icon_key);
						let response = crate::channel_pill::game(
							ui,
							&label,
							key,
							render.images,
							render.demo,
							render.line,
							&mut *render.surface,
						);
						response.widget_info(|| {
							egui::WidgetInfo::labeled(
								egui::Role::Label,
								ui.is_enabled(),
								format!("{label}, game"),
							)
						});
						start += 1;
						continue;
					}
					if let Some(id) = spans[start].1.mention {
						take_spacer(ui, &mut spacer_taken, first_row_spacer);
						reserve(ui);
						let (color, background) = user_mention_colors(ui, render.source, id);
						let user = crate::mentions::find_user(id, render.users, render.source);
						let label = crate::mentions::mention_label(id, render.users, render.source);
						let response = crate::channel_pill::mention(
							ui,
							&label,
							color,
							background,
							egui::Sense::click(),
							render.line,
							Some(&mut *render.surface),
						)
						.on_hover_text(crate::i18n::translate(
							"markdown-show-run-open-user-profile",
						));
						response.widget_info(|| {
							egui::WidgetInfo::labeled(
								egui::Role::Link,
								ui.is_enabled(),
								format!("{label}, user profile"),
							)
						});
						if response.clicked() || response.contains_pointer() {
							let opened = user.cloned().unwrap_or(model::User {
								id,
								name: crate::i18n::translate_args(
									"markdown-user-fallback",
									&[("id", &id.to_string())],
								),
								avatar: None,
								webhook: false,
								kind: Default::default(),
								discriminator: 0,
								username: None,
								primary_guild: None,
								cosmetics: None,
							});
							render.profile.person_click(ui, &response, None, &opened);
						}
						start += 1;
						continue;
					}
					if spans[start].1.role.is_some() || spans[start].1.mass_mention {
						take_spacer(ui, &mut spacer_taken, first_row_spacer);
						reserve(ui);
						let style = spans[start].1;
						let role = style
							.role
							.and_then(|id| render.roles.iter().find(|role| role.id == id));
						let label = match style.role {
							Some(id) => format!(
								"@{}",
								role.map_or_else(
									|| format!("unknown-role ({id})"),
									|role| role.name.clone()
								)
							),
							None => spans[start].0.clone(),
						};
						let (color, background) =
							mention_colors(ui, role.map(|role| role.color).or(style.role_color));
						let response = crate::channel_pill::mention(
							ui,
							&label,
							color,
							background,
							egui::Sense::hover(),
							render.line,
							Some(&mut *render.surface),
						);
						response.widget_info(|| {
							egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), &label)
						});
						start += 1;
						continue;
					}
					if let Some(block) = spans[start].1.block {
						let count = spans[start..]
							.iter()
							.take_while(|(_, style)| style.block == Some(block))
							.count();
						// Fenced code is a block element inside this wrapping horizontal flow.
						// Explicit row boundaries make egui reserve its full painted height,
						// rather than placing the following paragraph back on the same row.
						// Beside a compact header the block drops below the name, like a quote,
						// instead of starting on the header line under the header text.
						// end_row() resets the cursor to the row's left edge, so the indent
						// is a child offset from that edge, not space added before it.
						let block_indent = 0.0f32;
						indent = 0.0;
						if !spacer_taken && first_row_spacer > 0.0 {
							let height = line
								.unwrap_or_else(|| ui.text_style_height(&egui::TextStyle::Body));
							ui.allocate_space(egui::vec2(0.0, height));
							spacer_taken = true;
						}
						ui.end_row();
						let code_rect = if block_indent > 0.0 {
							let top = ui.cursor().top();
							let rect = egui::Rect::from_min_max(
								egui::pos2(ui.max_rect().left() + block_indent, top),
								ui.max_rect().right_bottom(),
							);
							let mut child = ui.new_child(
								egui::UiBuilder::new()
									.max_rect(rect)
									.layout(egui::Layout::top_down(egui::Align::Min)),
							);
							let rect = Self::show_code_block(
								&mut child,
								&self.blocks[usize::from(block)],
								block,
								render.surface,
								render.card_surface,
							);
							ui.advance_cursor_after_rect(child.min_rect());
							rect
						} else {
							Self::show_code_block(
								ui,
								&self.blocks[usize::from(block)],
								block,
								render.surface,
								render.card_surface,
							)
						};
						ui.end_row();
						render.surface.exclude(code_rect);
						start += count;
						continue;
					}
					let target = spans[start].1.link;
					let link_occurrence = spans[start].1.link_occurrence;
					let native_message_link = spans[start].1.message_link;
					let count = spans[start..]
						.iter()
						.take_while(|(_, style)| {
							style.link == target
								&& style.link_occurrence == link_occurrence
								&& style.message_link == native_message_link
								&& style.spoiler == spoiler
								&& style.mention.is_none()
								&& style.game.is_none()
								&& style.role.is_none()
								&& !style.mass_mention
								&& style.channel.is_none()
								&& style.block.is_none()
								&& (quoted || !style.quote)
						})
						.count();
					// Block widgets (fenced code, a quote rail) already break the line: a
					// paragraph's trailing newline before one would otherwise add an empty row.
					let trimmed;
					let spans = if spans
						.get(start + count)
						.is_some_and(|(_, s)| s.block.is_some() || (!quoted && s.quote))
						&& spans[start + count - 1].0.ends_with('\n')
					{
						let mut copy = spans[start..start + count].to_vec();
						let last = &mut copy[count - 1].0;
						last.truncate(last.len() - 1);
						trimmed = copy;
						&trimmed[..]
					} else {
						&spans[start..start + count]
					};
					let resolved;
					let spans = if spans.iter().any(|(_, style)| style.timestamp.is_some()) {
						resolved = spans
							.iter()
							.map(|(text, style)| {
								if let Some((seconds, kind)) = style.timestamp {
									(
										crate::local_time::discord_timestamp(seconds, kind)
											.unwrap_or_else(|| text.clone()),
										*style,
									)
								} else {
									(text.clone(), *style)
								}
							})
							.collect::<Vec<_>>();
						&resolved[..]
					} else {
						spans
					};
					take_spacer(ui, &mut spacer_taken, first_row_spacer);
					reserve(ui);
					if let Some(index) = target {
						let url = &self.links[index];
						let label: String = spans.iter().map(|(text, _)| text.as_str()).collect();
						let message_link = native_message_link
							.then(|| discord_chat_link(url))
							.flatten();
						let pill = message_link.as_ref().map(|link| {
							crate::channel_pill::Pill::message(
								link,
								render.channels,
								render.guilds,
								render.source,
							)
						});
						let response = if let Some(asset) =
							model::ImageShare::from_url(url).filter(|_| label != *url)
						{
							Self::show_emoji(
								&[(label.clone(), Style::default())],
								ui,
								Some(url),
								false,
								render.images,
								render.demo,
								render.guilds,
								render.surface,
								render.query,
								render.line,
								Some(asset),
							)
							.on_hover_text(url)
						} else if let Some(pill) = &pill {
							let response = pill
								.show(
									ui,
									render.images,
									render.demo,
									render.line,
									Some((&mut *render.surface, url)),
								)
								.on_hover_text(url);
							link_menu(&response, url);
							response
						} else {
							Self::show_emoji(
								spans,
								ui,
								Some(url),
								self.jumbo,
								render.images,
								render.demo,
								render.guilds,
								render.surface,
								render.query,
								render.line,
								None,
							)
							.on_hover_text(url)
						};
						response.widget_info(|| {
							egui::WidgetInfo::labeled(
								egui::Role::Link,
								ui.is_enabled(),
								pill.as_ref()
									.map_or_else(|| label.clone(), |pill| pill.label()),
							)
						});
						if response.clicked() {
							*render.opening = Some(url.clone());
						}
					} else {
						Self::show_emoji(
							spans,
							ui,
							None,
							self.jumbo,
							render.images,
							render.demo,
							render.guilds,
							render.surface,
							render.query,
							render.line,
							None,
						);
					}
					start += count;
				}
				if let Some(marker) = edited {
					if !spans.is_empty() && ui.available_size_before_wrap().x >= 4.0 {
						ui.add_space(4.0);
					}
					marker.show(ui);
				}
			},
		);
	}
	/// Full-width framed block: optional language header with a copy control, then the
	/// highlighted, wrapped, selectable monospace text.
	fn show_code_block(
		ui: &mut egui::Ui,
		block: &CodeBlock,
		index: u8,
		surface: &mut crate::select::Surface,
		card_surface: crate::design::MessageCardSurface,
	) -> egui::Rect {
		let colors = crate::design::palette(ui);
		let code_colors = crate::design::code_colors(ui);
		let width = ui.max_rect().width();
		let body = egui::TextStyle::Body.resolve(ui.style());
		let mono = FontId::monospace((body.size * 0.9).round().max(11.0));
		let label = block
			.language
			.map(crate::highlight::Language::name)
			.filter(|_| !block.tag.is_empty())
			.map_or_else(|| block.tag.clone(), str::to_owned);
		let display = block.display.as_deref().unwrap_or(&block.code);
		let accessible_code = if block.ansi.is_some() {
			display
		} else {
			&block.code
		};
		let plain = [(0, display.len() as u32, crate::highlight::Token::Plain)];
		let segments: &[crate::highlight::Segment] = if block.segments.is_empty() {
			&plain
		} else {
			&block.segments
		};
		let id = ui.scope_id().with(("code-block", index));
		ui.allocate_ui_with_layout(
			egui::vec2(width, 0.0),
			egui::Layout::top_down(egui::Align::Min),
			|ui| {
				ui.set_width(width);
				ui.add_space(4.0);
				let frame = egui::Frame::new()
					.fill(card_surface.fill(ui, ui.visuals().code.bg_color))
					.stroke(Stroke::new(1.0, colors.border))
					.corner_radius(6)
					.inner_margin(egui::Margin::symmetric(10, 8));
				let response = frame.show(ui, |ui| {
					ui.set_width(ui.available_width());
					ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
					if !label.is_empty() {
						ui.horizontal(|ui| {
							ui.label(
								egui::RichText::new(&label)
									.small()
									.color(colors.muted)
									.family(crate::design::semibold_family(ui.ctx())),
							);
							ui.with_layout(
								egui::Layout::right_to_left(egui::Align::Center),
								|ui| {
									surface.keep(&Self::copy_button(ui, id, &block.code));
								},
							);
						});
						let separator = ui.available_rect_before_wrap();
						ui.painter().hline(
							separator.x_range(),
							separator.top(),
							Stroke::new(1.0, colors.border),
						);
						ui.add_space(2.0);
					}
					let mut job = LayoutJob::default();
					job.wrap.max_width = ui.available_width();
					if let Some(runs) = &block.ansi {
						Self::append_ansi(ui, &mut job, display, runs, &mono, colors.text);
					} else {
						for (start, end, token) in segments {
							job.append(
								&display[*start as usize..*end as usize],
								0.0,
								TextFormat {
									font_id: mono.clone(),
									color: code_colors.color(*token, colors.text),
									italics: *token == crate::highlight::Token::Comment,
									..Default::default()
								},
							);
						}
					}
					if display.is_empty() {
						job.append(" ", 0.0, TextFormat::simple(mono.clone(), colors.muted));
					}
					// Selection is registered by the surrounding block in `Surface::finish`,
					// so a drag through the code selects only what the pointer crossed.
					let (galley_pos, galley, response) = egui::Label::new(job)
						.wrap()
						.selectable(true)
						.layout_in_ui(ui);
					surface.embed(&response, galley_pos, galley);
					response.widget_info(|| {
						egui::WidgetInfo::labeled(
							egui::Role::Label,
							ui.is_enabled(),
							if label.is_empty() {
								crate::i18n::translate_args(
									"markdown-code-block-label",
									&[("code", accessible_code)],
								)
							} else {
								crate::i18n::translate_args(
									"markdown-code-block-label-language",
									&[("language", &label), ("code", accessible_code)],
								)
							},
						)
					});
				});
				if label.is_empty() {
					// No header to hold the control: float it over the corner while hovered.
					let rect = response.response.rect;
					let size = 24.0;
					let target = egui::Rect::from_min_size(
						rect.right_top() + egui::vec2(-size - 5.0, 5.0),
						egui::Vec2::splat(size),
					);
					let copied = Self::copied_recently(ui, id);
					if ui.rect_contains_pointer(rect) || copied {
						// The code text is painted later, with the block's selection, so the
						// floating control needs a layer of its own to stay on top of it.
						let mut child = ui.new_child(
							egui::UiBuilder::new()
								.max_rect(target)
								.layer_id(egui::LayerId::new(
									egui::Order::Middle,
									id.with("copy-layer"),
								))
								.layout(egui::Layout::left_to_right(egui::Align::Center)),
						);
						child.painter().rect_filled(target, 6, colors.raised);
						surface.keep(&Self::copy_button(&mut child, id, &block.code));
					}
				}
				ui.add_space(4.0);
			},
		)
		.response
		.rect
	}
	/// Reuse the selectable code LayoutJob; style runs are calculated at parse time.
	fn append_ansi(
		ui: &egui::Ui,
		job: &mut LayoutJob,
		display: &str,
		runs: &[ansi::Run],
		mono: &FontId,
		plain: egui::Color32,
	) {
		if runs.is_empty() {
			job.append(display, 0.0, TextFormat::simple(mono.clone(), plain));
			return;
		}
		let bold = FontId::new(mono.size, crate::fonts::ansi_bold_family(ui.ctx()));
		let dark = ui.visuals().dark_mode;
		let color = |value, background| {
			let [r, g, b] = ansi::rgb(value, background, dark);
			egui::Color32::from_rgb(r, g, b)
		};
		for run in runs {
			let style = run.style;
			let foreground = style.foreground.map_or(plain, |value| color(value, false));
			let background = style
				.background
				.map_or(egui::Color32::TRANSPARENT, |value| color(value, true));
			let decoration = |enabled| {
				if enabled {
					Stroke::new(1.0, foreground)
				} else {
					Stroke::NONE
				}
			};
			job.append(
				&display[run.start as usize..run.end as usize],
				0.0,
				TextFormat {
					font_id: if style.bold {
						bold.clone()
					} else {
						mono.clone()
					},
					color: foreground,
					background,
					expand_bg: 0.0,
					italics: style.italic,
					underline: decoration(style.underline),
					strikethrough: decoration(style.strike),
					..Default::default()
				},
			);
		}
	}
	fn copied_recently(ui: &egui::Ui, id: egui::Id) -> bool {
		let now = ui.input(|input| input.time);
		ui.data(|data| data.get_temp::<f64>(id))
			.is_some_and(|at| now - at < 1.5)
	}
	fn copy_button(ui: &mut egui::Ui, id: egui::Id, code: &str) -> egui::Response {
		let copied = Self::copied_recently(ui, id);
		let (icon, label) = if copied {
			(crate::icons::Icon::Check, "updates-update-settings-copied")
		} else {
			(crate::icons::Icon::Copy, "markdown-copy-code")
		};
		let response = crate::icons::button(ui, icon, 24.0, label);
		if response.clicked() {
			ui.ctx().copy_text(code.to_owned());
			let now = ui.input(|input| input.time);
			ui.data_mut(|data| data.insert_temp(id, now));
		}
		if copied {
			ui.ctx()
				.request_repaint_after(std::time::Duration::from_millis(200));
		}
		response
	}
	/// A whole bidi paragraph must include inline actions before visual ordering.
	fn show_rtl(&self, ui: &mut egui::Ui, spans: &[(String, Style)], render: &mut Render<'_>) {
		enum Action {
			None,
			Link(usize),
			Spoiler,
			User(Id),
			Channel(Id),
			Emoji,
		}
		struct Object {
			text: String,
			custom: Option<Id>,
			/// Twemoji cell, resolved only for a visible slot.
			cell: Option<usize>,
			fallback: Option<std::sync::Arc<egui::epaint::Galley>>,
			spoiler: Option<u8>,
		}
		let mut actions = Vec::new();
		let mut action_labels = Vec::new();
		let mut objects = Vec::new();
		let mut inputs = Vec::new();
		let size = crate::emoji::inline_size(ui);
		let mut hidden = None;
		for (text, style) in spans {
			if let Some(region) = style.spoiler
				&& *render.revealed & (1_u32 << region) == 0
			{
				if hidden == Some(region) {
					continue;
				}
				hidden = Some(region);
				let label = crate::i18n::translate("markdown-show-run-reveal-spoiler");
				let width = ui
					.painter()
					.layout_no_wrap(
						label.clone(),
						egui::TextStyle::Body.resolve(ui.style()),
						ui.visuals().text_color(),
					)
					.size()
					.x
					+ 12.0;
				let object = objects.len();
				objects.push(Object {
					text: label.clone(),
					custom: None,
					cell: None,
					fallback: None,
					spoiler: Some(region),
				});
				let action = actions.len();
				actions.push(Action::Spoiler);
				action_labels.push(label.clone());
				inputs.push(crate::rtl::Span {
					text: label,
					format: crate::emoji::inline_format(ui, width, size),
					action,
					object: Some(object),
					copy: false,
				});
				continue;
			}
			hidden = None;
			let mut style = *style;
			let resolved;
			let text = if let Some(id) = style.mention {
				resolved = crate::mentions::mention_label(id, render.users, render.source);
				style.mass_mention = true;
				&resolved
			} else if let Some(id) = style.channel {
				if let Some(name) = channel_reference_name(id, render.channels, render.source) {
					resolved = format!("#{name}");
					style.mass_mention = true;
					&resolved
				} else if render.channels.iter().all(|channel| channel.id != id) {
					resolved = "#unknown-channel".into();
					style.mass_mention = true;
					&resolved
				} else {
					// Known unsupported channel kinds retain their literal, inert token.
					style.channel = None;
					text
				}
			} else if let Some(id) = style.role {
				resolved = format!(
					"@{}",
					render
						.roles
						.iter()
						.find(|role| role.id == id)
						.map_or("unknown-role", |role| role.name.as_str())
				);
				style.mass_mention = true;
				style.role_color = render
					.roles
					.iter()
					.find(|role| role.id == id)
					.map(|role| role.color)
					.filter(|color| *color != 0);
				&resolved
			} else if let Some((seconds, kind)) = style.timestamp {
				resolved = crate::local_time::discord_timestamp(seconds, kind)
					.unwrap_or_else(|| text.clone());
				&resolved
			} else {
				text
			};
			let action = actions.len();
			actions.push(if let Some(link) = style.link {
				Action::Link(link)
			} else if let Some(id) = style.mention {
				Action::User(id)
			} else if let Some(id) = style.channel {
				Action::Channel(id)
			} else {
				Action::None
			});
			action_labels.push(text.clone());
			// Bare Discord message links keep the same channel jump pill as ordinary text.
			if let Some(link) = style.link
				&& text == &self.links[link]
				&& let Some(jump) = discord_chat_link(text).filter(|jump| jump.message.is_some())
			{
				let label = channel_reference_name(jump.channel, render.channels, render.source)
					.map_or_else(|| "#unknown-channel".into(), |name| format!("#{name}"));
				action_labels[action] = label.clone();
				let mut pill_style = style;
				pill_style.mass_mention = true;
				pill_style.strong = true;
				pill_style.link = None;
				let mut job = LayoutJob::default();
				job.append(&label, 0.0, Self::format(ui, &pill_style));
				let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
				let object = objects.len();
				inputs.push(crate::rtl::Span {
					text: text.clone(),
					format: crate::emoji::inline_format(ui, galley.size().x, galley.size().y),
					action,
					object: Some(object),
					copy: true,
				});
				objects.push(Object {
					text: label,
					custom: None,
					cell: None,
					fallback: Some(galley),
					spoiler: None,
				});
				continue;
			}
			let format = Self::format(ui, &style);
			let mut start = 0;
			let mut offset = 0;
			while offset < text.len() {
				let custom = (!style.code)
					.then(|| crate::emoji::custom_prefix(&text[offset..]))
					.flatten();
				let len = custom.map_or_else(
					|| {
						text[offset..]
							.graphemes(true)
							.next()
							.expect("remaining bounded text")
							.len()
					},
					|(_, len)| len,
				);
				let cluster = &text[offset..offset + len];
				let cell = if custom.is_none() && !style.code {
					crate::emoji::lookup(cluster)
				} else {
					None
				};
				if custom.is_some() || cell.is_some() {
					if start < offset {
						inputs.push(crate::rtl::Span {
							text: text[start..offset].into(),
							format: format.clone(),
							action,
							object: None,
							copy: true,
						});
					}
					let fallback = custom
						.filter(|(id, _)| !render.images.custom_image_cached(*id))
						.map(|_| {
							let name = cluster
								.trim_start_matches("<a:")
								.trim_start_matches("<:")
								.split(':')
								.next()
								.unwrap_or("emoji");
							ui.painter().layout_no_wrap(
								format!(":{name}:"),
								format.font_id.clone(),
								format.color,
							)
						});
					let slot_width = fallback
						.as_ref()
						.map_or(size, |label| label.size().x.max(size));
					let object = objects.len();
					objects.push(Object {
						text: cluster.into(),
						custom: custom.map(|(id, _)| id),
						cell,
						fallback,
						spoiler: None,
					});
					let emoji_action = if matches!(actions[action], Action::None) {
						let index = actions.len();
						actions.push(Action::Emoji);
						action_labels.push(cluster.into());
						index
					} else {
						action
					};
					inputs.push(crate::rtl::Span {
						text: cluster.into(),
						format: crate::emoji::inline_format(ui, slot_width, size),
						action: emoji_action,
						object: Some(object),
						copy: true,
					});
					start = offset + len;
				}
				offset += len;
			}
			if start < text.len() {
				inputs.push(crate::rtl::Span {
					text: text[start..].into(),
					format,
					action,
					object: None,
					copy: true,
				});
			}
		}
		let width = ui.available_width().max(1.0);
		let Some(layout) = crate::rtl::layout(ui.ctx(), &inputs, width) else {
			// The input/parser remains bounded. Do not expose hidden spans in a complexity fallback.
			ui.label(crate::i18n::translate("message-preview-limit"));
			return;
		};
		let (rect, response) = ui.allocate_exact_size(layout.size, egui::Sense::hover());
		response.widget_info(|| {
			egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), &layout.source)
		});
		let mut artwork = Vec::new();
		let mut targets: Vec<(usize, egui::Rect)> = Vec::new();
		let mut join_target = false;
		for (index, cell) in layout.cells.iter().enumerate() {
			let target = cell.rect.translate(rect.min.to_vec2());
			if !ui.is_rect_visible(target) {
				continue;
			}
			let action = &actions[cell.action];
			if let Some(object) = cell.object {
				let object = &objects[object];
				if let Some(region) = object.spoiler {
					let hit = ui.put(target, egui::Button::new(&object.text));
					render.surface.keep(&hit);
					if hit.clicked() {
						*render.revealed |= 1_u32 << region;
					}
				} else {
					let image = object.custom.map_or_else(
						|| crate::emoji::image_cell(ui.ctx(), &object.text, object.cell?, size),
						|id| render.images.custom_image(ui.ctx(), id, size, render.demo),
					);
					artwork.push(crate::select::Artwork {
						rect: target,
						image: image.clone(),
						fallback: object.fallback.clone(),
					});
					if matches!(action, Action::Emoji) {
						let hit = ui
							.interact(
								target,
								response.id.with(("rtl-emoji", index)),
								egui::Sense::click(),
							)
							.on_hover_text(&object.text);
						hit.widget_info(|| {
							egui::WidgetInfo::labeled(
								egui::Role::Button,
								ui.is_enabled(),
								crate::i18n::translate_args(
									"markdown-emoji-details",
									&[("name", &object.text)],
								),
							)
						});
						crate::emoji_details::show(ui, &hit, &object.text, image, render.guilds);
						render.surface.through(&hit);
					}
				}
			}
			if matches!(action, Action::None | Action::Spoiler | Action::Emoji) {
				join_target = false;
				continue;
			}
			if join_target
				&& let Some((last_action, last_rect)) =
					targets.last_mut().filter(|(last_action, last_rect)| {
						*last_action == cell.action
							&& (last_rect.center().y - target.center().y).abs() < 1.0
							&& target.left() <= last_rect.right() + 2.0
							&& target.right() >= last_rect.left() - 2.0
					}) {
				let _ = last_action;
				*last_rect = last_rect.union(target);
			} else {
				targets.push((cell.action, target));
			}
			join_target = true;
		}
		for (index, (action, target)) in targets.into_iter().enumerate() {
			let label = &action_labels[action];
			let action = &actions[action];
			let hit = ui
				.interact(
					target,
					response.id.with(("rtl-action", index)),
					egui::Sense::click(),
				)
				.on_hover_cursor(egui::CursorIcon::PointingHand);
			hit.widget_info(|| {
				egui::WidgetInfo::labeled(
					egui::Role::Link,
					ui.is_enabled(),
					match action {
						Action::User(_) => format!("{label}, user profile"),
						Action::Channel(_) => format!("{label}, open channel"),
						_ => label.clone(),
					},
				)
			});
			render.surface.through(&hit);
			match action {
				Action::Link(link) => {
					let url = &self.links[*link];
					let hit = hit.on_hover_text(url);
					link_menu(&hit, url);
					if hit.clicked() {
						*render.opening = Some(url.clone());
					}
				}
				Action::Channel(id) => {
					if hit.clicked() {
						*render.channel = Some(*id);
					}
				}
				Action::User(id) => {
					let user = crate::mentions::find_user(*id, render.users, render.source)
						.cloned()
						.unwrap_or(model::User {
							id: *id,
							name: crate::i18n::translate_args(
								"markdown-user-fallback",
								&[("id", &id.to_string())],
							),
							avatar: None,
							cosmetics: Default::default(),
							webhook: false,
							kind: Default::default(),
							discriminator: 0,
							username: None,
							primary_guild: None,
						});
					render.profile.person_click(ui, &hit, None, &user);
				}
				_ => {}
			}
		}
		let highlights = if render.query.is_empty() {
			Vec::new()
		} else {
			let matches: Vec<_> = layout
				.source
				.match_indices(render.query)
				.map(|(start, value)| start..start + value.len())
				.collect();
			layout
				.cells
				.iter()
				.filter(|cell| {
					let index = matches.partition_point(|range| range.end <= cell.source.start);
					!cell.source.is_empty()
						&& matches
							.get(index)
							.is_some_and(|range| range.start < cell.source.end)
				})
				.map(|cell| cell.rect.translate(rect.min.to_vec2()))
				.collect()
		};
		render
			.surface
			.mapped_run(ui, &response, rect.min, layout, artwork, highlights);
	}
	/// One galley per run: emoji occupy fixed-width slots inside the text layout, so rows
	/// holding artwork grow before any text on them is positioned. Separate widgets would
	/// leave text placed earlier on the row misaligned with text placed after the emoji.
	#[allow(clippy::too_many_arguments)]
	fn show_emoji(
		spans: &[(String, Style)],
		ui: &mut egui::Ui,
		url: Option<&str>,
		jumbo: bool,
		images: &mut crate::avatars::Avatars,
		demo: bool,
		guilds: &[model::Guild],
		surface: &mut crate::select::Surface,
		query: &str,
		line: Option<f32>,
		shared: Option<model::ImageShare>,
	) -> egui::Response {
		struct Inline {
			text: String,
			custom: Option<model::Id>,
			cell: Option<usize>,
			image: Option<egui::Image<'static>>,
		}
		/// Like `LayoutJob::append`, but never merges into a list marker: the merged section
		/// would carry the marker's wrap indent on to the paragraphs after the item.
		fn append_text(job: &mut LayoutJob, text: &str, format: egui::TextFormat) {
			if job
				.sections
				.last()
				.is_some_and(|section| section.wrap_indent > 0.0)
			{
				let from = job.text.len();
				job.text.push_str(text);
				job.sections.push(egui::text::LayoutSection::new(
					egui::text::ByteIndex(from)..egui::text::ByteIndex(job.text.len()),
					format,
				));
			} else {
				job.append(text, 0.0, format);
			}
		}
		let size = crate::emoji::inline_size(ui);
		let link = url.is_some();
		let body = egui::TextStyle::Body.resolve(ui.style());
		let mut job = LayoutJob::default();
		let source: String = spans.iter().map(|(text, _)| text.as_str()).collect();
		let bidi = if shared.is_none() {
			bidi_spans(spans)
		} else {
			None
		};
		let (spans, right_aligned) = bidi
			.as_ref()
			.map_or((spans, false), |(spans, right)| (spans.as_slice(), *right));
		job.halign = if right_aligned {
			egui::Align::RIGHT
		} else {
			egui::Align::LEFT
		};
		let mut inlines: Vec<Inline> = Vec::new();
		// Label overwrites the first section's leading space with the wrap indentation.
		job.append("", 0.0, Self::format(ui, &Style::default()));
		// A run that ends with blank lines (`\n\n` before the next paragraph) makes egui drop
		// the row's leading indent: the whole run is then shaped from the row start and stops
		// wrapping at the remaining width, which paints it over the run before it. Shape the
		// run without those trailing breaks and replay them as explicit row breaks below.
		let total: usize = spans.iter().map(|(text, _)| text.len()).sum();
		let trailing = spans
			.iter()
			.rev()
			.flat_map(|(text, _)| text.chars().rev())
			.take_while(|character| *character == '\n')
			.count();
		let kept = total.saturating_sub(trailing);
		// Each blank row keeps the height its newline had in the galley, so the paragraph gap
		// survives and selection still copies it as a blank line.
		let blank = spans.last().map_or(0.0, |(_, style)| {
			let format = Self::format(ui, style);
			let height = format
				.line_height
				.unwrap_or_else(|| ui.fonts_mut(|fonts| fonts.row_height(&format.font_id)));
			line.map_or(height, |line| height.max(line))
		});
		let mut written = 0;
		for (text, style) in spans {
			let format = Self::format(ui, style);
			let available = kept.saturating_sub(written).min(text.len());
			written += available;
			let text = &text[..available];
			if style.list_marker && bidi.is_none() && !text.is_empty() {
				// The item's wrapped rows start where its text does, as in Discord. The
				// section that starts a paragraph sets that paragraph's wrap indent.
				let width = ui
					.fonts_mut(|fonts| {
						fonts.layout_no_wrap(text.to_owned(), format.font_id.clone(), format.color)
					})
					.size()
					.x;
				let from = job.text.len();
				job.text.push_str(text);
				job.sections.push(egui::text::LayoutSection {
					wrap_indent: width,
					..egui::text::LayoutSection::new(
						egui::text::ByteIndex(from)..egui::text::ByteIndex(job.text.len()),
						format,
					)
				});
				continue;
			}
			let mut start = 0;
			let mut offset = 0;
			while offset < text.len() {
				let custom = (!style.code && shared.is_none())
					.then(|| crate::emoji::custom_prefix(&text[offset..]))
					.flatten();
				let len = shared.map_or_else(
					|| {
						custom.map_or_else(
							|| {
								text[offset..]
									.graphemes(true)
									.next()
									.expect("remaining text")
									.len()
							},
							|(_, len)| len,
						)
					},
					|_| text.len() - offset,
				);
				let cluster = &text[offset..offset + len];
				let cell = if custom.is_none() && !style.code && shared.is_none() {
					crate::emoji::lookup(cluster)
				} else {
					None
				};
				if cell.is_none() && custom.is_none() && shared.is_none() {
					offset += len;
					continue;
				}
				if offset > start {
					append_text(&mut job, &text[start..offset], format.clone());
				}
				// One blank glyph forms an unbroken inline slot; its
				// character is expanded to the wire text below so selection copies the original.
				job.append(" ", 0.0, crate::emoji::inline_format(ui, size, size));
				inlines.push(Inline {
					text: cluster.to_owned(),
					custom: custom.map(|(id, _)| id),
					cell,
					image: None,
				});
				offset += len;
				start = offset;
			}
			if start < text.len() {
				append_text(&mut job, &text[start..], format);
			}
		}
		if !query.is_empty() {
			let mut sections = Vec::new();
			for section in &job.sections {
				let mut start = section.byte_range.start;
				for (offset, matched) in job.text
					[section.byte_range.start.0..section.byte_range.end.0]
					.match_indices(query)
				{
					let from = section.byte_range.start + offset;
					let mut normal = section.clone();
					normal.byte_range = start..from;
					sections.push(normal);
					let mut highlighted = section.clone();
					highlighted.byte_range = from..from + matched.len();
					highlighted.format.background =
						egui::Color32::from_rgba_unmultiplied(200, 160, 30, 85);
					sections.push(highlighted);
					start = from + matched.len();
				}
				let mut tail = section.clone();
				tail.byte_range = start..section.byte_range.end;
				sections.push(tail);
			}
			job.sections = sections;
		}
		// In a message with inline artwork every row has the artwork's height, so text
		// centred in it lines up across separately laid out runs and pills. Underlines
		// and backgrounds follow a glyph's line height: those sections keep the text's
		// own height and are centred by the taller row instead.
		if let Some(line) = line {
			for section in &mut job.sections {
				let format = &mut section.format;
				if format.line_height.is_none()
					&& format.underline == Stroke::NONE
					&& format.background == egui::Color32::TRANSPARENT
					&& ui.fonts_mut(|fonts| fonts.row_height(&format.font_id)) < line
				{
					format.line_height = Some(line);
				}
			}
		}
		let label = egui::Label::new(job)
			.wrap()
			.halign(if right_aligned {
				egui::Align::RIGHT
			} else {
				egui::Align::LEFT
			})
			.selectable(false);
		let (pos, mut galley, mut response) = label.layout_in_ui(ui);
		let first_row_leading = galley.job.sections.first().map_or(0.0, |s| s.leading_space);
		let mut slots: Vec<(usize, egui::Rect)> = Vec::new();
		if !inlines.is_empty() {
			let wrap = galley.job.wrap.max_width;
			// Placeholders use a scaled font squeezed into the artwork line height. Text
			// may share that line height, but only ever to grow, never to shrink.
			let is_slot = |glyph: &egui::epaint::text::Glyph| {
				glyph.chr == ' ' && glyph.line_height < glyph.font_height
			};
			let galley_mut = std::sync::Arc::make_mut(&mut galley);
			let mut next = 0;
			for placed in &mut galley_mut.rows {
				if next >= inlines.len() || !placed.glyphs.iter().any(is_slot) {
					continue;
				}
				let row = std::sync::Arc::make_mut(&mut placed.row);
				let mut glyphs = Vec::with_capacity(row.glyphs.len());
				for glyph in &row.glyphs {
					if next >= inlines.len() || !is_slot(glyph) {
						glyphs.push(*glyph);
						continue;
					}
					let index = next;
					next += 1;
					let left = glyph.pos.x;
					slots.push((
						index,
						egui::Rect::from_min_size(
							pos + placed.pos.to_vec2() + egui::vec2(left, 0.0),
							egui::vec2(size, row.size.y),
						),
					));
					// One hit target: selection endpoints never split a sequence or markup.
					for chr in inlines[index].text.chars() {
						let mut slot = *glyph;
						slot.chr = chr;
						slot.pos.x = left;
						slot.advance_width = size;
						glyphs.push(slot);
					}
				}
				row.glyphs = glyphs;
			}
			// Selection and copy read the galley's text: expose exactly the original characters.
			galley_mut.job = std::sync::Arc::new(LayoutJob::simple(
				source,
				body,
				ui.visuals().text_color(),
				wrap,
			));
		}
		// Resolve artwork only after its slot is positioned inside the viewport.
		for (index, rect) in &slots {
			if !ui.is_rect_visible(*rect) || !rect.intersect(ui.clip_rect()).is_positive() {
				continue;
			}
			let inline = &mut inlines[*index];
			inline.image = match inline.custom {
				Some(id) => images.custom_emoji(
					ui.ctx(),
					id,
					crate::emoji::custom_animated(&inline.text),
					size,
					demo,
				),
				None => shared
					.and_then(|asset| images.share_image(ui.ctx(), asset, size, demo))
					.or_else(|| {
						inline.cell.and_then(|cell| {
							if jumbo && let Some(image) = images.unicode_image(ui.ctx(), cell, size)
							{
								return Some(image.alt_text(&inline.text));
							}
							crate::emoji::image_cell(ui.ctx(), &inline.text, cell, size)
						})
					}),
			};
		}
		let artwork = slots
			.iter()
			.map(|(index, rect)| crate::select::Artwork {
				rect: *rect,
				image: inlines[*index].image.clone(),
				fallback: None,
			})
			.collect();
		// Labels in wrapping layouts encode preceding widgets as leading space in their first
		// row. Surface's per-row selection bands must not cover that space (and steal
		// a drag from a message chip). Rebase the row without moving any painted glyphs
		// or cursor positions. An empty wrap row still starts after the previous widget.
		if let Some(first) = galley.rows.first() {
			let leading = first.glyphs.first().map_or_else(
				|| (first_row_leading - first.pos.x).max(0.0),
				|glyph| glyph.pos.x,
			);
			if leading > 0.0 {
				let galley = std::sync::Arc::make_mut(&mut galley);
				let first = &mut galley.rows[0];
				first.pos.x += leading;
				let row = std::sync::Arc::make_mut(&mut first.row);
				if !row.glyphs.is_empty() {
					row.size.x -= leading;
					for glyph in &mut row.glyphs {
						glyph.pos.x -= leading;
					}
					let offset = egui::vec2(-leading, 0.0);
					row.visuals.mesh.translate(offset);
					row.visuals.mesh_bounds = row.visuals.mesh_bounds.translate(offset);
				}
				galley.rect |= first.rect();
			}
		}
		if link {
			let id = response.id.with("link");
			// Wrapping leaves space for adjacent pills; a bounding rectangle would
			// steal their clicks. Only the first row participates in tab navigation.
			let mut hits: Option<egui::Response> = None;
			for (index, row) in galley.rows.iter().enumerate() {
				let rect = row.rect_without_leading_space().translate(pos.to_vec2());
				let sense = if index == 0 {
					egui::Sense::click()
				} else {
					egui::Sense::click() - egui::Sense::FOCUSABLE
				};
				let hit = ui.interact(rect, id.with(index), sense);
				surface.through(&hit);
				hits = Some(match hits {
					Some(response) => response.union(hit),
					None => hit,
				});
			}
			if let Some(hit) = hits {
				response = hit;
			}
		}
		// The selection band, not this layout response, is the run's accessible label.
		surface.run(ui, &response, pos, galley, artwork);
		// The first break ends the run's row; every further one is a blank row of its own.
		if trailing > 0 {
			ui.end_row();
			for _ in 1..trailing {
				ui.set_row_height(blank);
				ui.end_row();
			}
		}
		if ui.is_rect_visible(response.rect) {
			for (index, rect) in &slots {
				if !ui.is_rect_visible(*rect) {
					continue;
				}
				let inline = &inlines[*index];
				let image = inline.image.clone();
				if !link {
					let mut hit = ui
						.interact(
							*rect,
							response.id.with(("emoji", *index, &inline.text)),
							egui::Sense::click(),
						)
						.on_hover_cursor(egui::CursorIcon::PointingHand);
					if hit.hovered() {
						// Default emoji use a sharper raster than the inline atlas cell.
						let art = inline
							.cell
							.filter(|_| inline.custom.is_none() && shared.is_none())
							.and_then(|cell| {
								images.unicode_image(
									ui.ctx(),
									cell,
									crate::emoji_details::HOVER_ART,
								)
							})
							.or_else(|| image.clone());
						hit = crate::emoji_details::hover_card(
							hit,
							art,
							&crate::emoji_details::name(&inline.text, guilds),
							true,
						);
					}
					hit.widget_info(|| {
						egui::WidgetInfo::labeled(
							egui::Role::Button,
							ui.is_enabled(),
							crate::i18n::translate_args(
								"markdown-emoji-details",
								&[("name", &inline.text)],
							),
						)
					});
					crate::emoji_details::show(ui, &hit, &inline.text, image, guilds);
					surface.through(&hit);
				}
			}
			if link && response.hovered() {
				ui.set_cursor_icon(egui::CursorIcon::PointingHand);
			}
		}
		let slot_at = |point: egui::Pos2| {
			slots
				.iter()
				.find(|(_, rect)| rect.contains(point))
				.map(|(index, _)| *index)
		};
		// Emoji outside links have their own hover card; links keep only the name.
		if link && let Some(index) = response.hover_pos().and_then(slot_at) {
			response = response
				.on_hover_text_at_pointer(crate::emoji_details::name(&inlines[index].text, guilds));
		}
		let menu = response.id.with("emoji-menu");
		if response.secondary_clicked() {
			let target = response
				.interact_pointer_pos()
				.and_then(slot_at)
				.map(|index| inlines[index].text.clone());
			ui.data_mut(|data| data.insert_temp(menu, target));
		}
		let emoji = ui.data(|data| data.get_temp::<Option<String>>(menu).flatten());
		if url.is_some() || emoji.is_some() {
			crate::menu::show(egui::Popup::context_menu(&response).id(menu), |ui| {
				if let Some(url) = url {
					copy_link(ui, url);
				}
				if let Some(text) = emoji
					&& crate::menu::Item::key("markdown-show-emoji-copy-emoji").pick(ui)
				{
					ui.ctx().copy_text(text);
				}
			});
		}
		response
	}
	fn push(&mut self, text: &str, style: Style) {
		if !text.is_empty() {
			self.spans.push((text.to_owned(), style));
		}
	}
	/// Register a fenced block for `info`; beyond the block budget the text stays inline code.
	fn open_block(&mut self, info: &str) -> Option<u8> {
		if self.blocks.len() >= MAX_BLOCKS {
			return None;
		}
		let info_word = info.split_whitespace().next().unwrap_or_default();
		let tag: String = info_word
			.chars()
			.filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '#' | '-' | '_' | '.'))
			.take(24)
			.collect();
		self.blocks.push(CodeBlock {
			language: crate::highlight::Language::from_tag(&tag),
			tag,
			code: String::new(),
			display: None,
			segments: Vec::new(),
			ansi: info_word.eq_ignore_ascii_case("ansi").then(Vec::new),
		});
		Some((self.blocks.len() - 1) as u8)
	}
	fn close_block(&mut self, index: u8) {
		let block = &mut self.blocks[usize::from(index)];
		let trimmed = block.code.trim_end_matches(['\n', '\r']).len();
		block.code.truncate(trimmed);
		if block.ansi.is_some() {
			let parsed = ansi::parse(&block.code);
			// The same clean text replaces raw spans for reply previews and
			// accessible text. Keep the final row break owned by the fence.
			let start = self
				.spans
				.iter()
				.rposition(|(_, style)| style.block != Some(index))
				.map_or(0, |i| i + 1);
			if start < self.spans.len() {
				let newline = self
					.spans
					.last()
					.is_some_and(|(text, _)| text.ends_with('\n'));
				let style = self.spans[start].1;
				let mut visible = parsed.text.clone();
				if newline {
					visible.push('\n');
				}
				self.spans.truncate(start);
				self.spans.push((visible, style));
			}
			block.display = Some(parsed.text);
			block.ansi = Some(parsed.runs);
			return;
		}
		block.display = block
			.code
			.contains('\t')
			.then(|| block.code.replace('\t', "    "));
		let display = block.display.as_deref().unwrap_or(&block.code);
		block.segments = block
			.language
			.map(|language| crate::highlight::tokenize(language, display))
			.unwrap_or_default();
	}
	fn line_start(&self) -> bool {
		self.spans
			.iter()
			.rev()
			.find(|(text, _)| !text.is_empty())
			.is_none_or(|(text, _)| text.ends_with('\n'))
	}
	fn clean_custom_emojis(text: &str) -> String {
		let mut output = String::with_capacity(text.len());
		let mut offset = 0;
		while offset < text.len() {
			if let Some((_, len)) = crate::emoji::custom_prefix(&text[offset..]) {
				let token = &text[offset..offset + len];
				let body = token
					.strip_prefix("<:")
					.or_else(|| token.strip_prefix("<a:"))
					.unwrap_or("");
				if let Some(colon) = body.find(':') {
					let name = &body[..colon];
					output.push(':');
					output.push_str(name);
					output.push(':');
					offset += len;
					continue;
				}
			}
			let chr = text[offset..]
				.chars()
				.next()
				.expect("valid UTF-8 character");
			output.push(chr);
			offset += chr.len_utf8();
		}
		output
	}

	pub(crate) fn append_inline_preview(
		&self,
		job: &mut LayoutJob,
		ui: &egui::Ui,
		users: &[model::User],
		source: Option<&crate::mentions::MentionSource<'_>>,
		roles: &[model::permissions::Role],
		channels: &[model::Channel],
	) -> Vec<PreviewEmoji> {
		let colors = crate::design::palette(ui);
		let muted = TextFormat {
			font_id: FontId::proportional(PREVIEW_TEXT_SIZE),
			color: colors.muted,
			..Default::default()
		};
		let pill = TextFormat {
			font_id: FontId::proportional(PREVIEW_TEXT_SIZE),
			color: colors.mention_text,
			background: colors.mention_bg,
			background_corner_radius: INLINE_PLATE_RADIUS,
			..Default::default()
		};
		let mut remaining: usize = 120;
		let prefix_len = job.text.len();
		let mut truncated = false;
		let mut next_is_word = false;
		let mut emojis = Vec::new();
		for (text, style) in &self.spans {
			if text.is_empty() {
				continue;
			}
			if remaining == 0 {
				truncated = true;
				next_is_word = text.chars().next().is_some_and(|c| c.is_alphanumeric());
				break;
			}
			let destination = style
				.channel
				.and_then(|id| crate::channel_pill::Pill::channel(id, channels, source))
				.or_else(|| {
					style
						.link
						.filter(|_| style.message_link)
						.and_then(|index| self.links.get(index))
						.and_then(|url| discord_chat_link(url))
						.map(|link| {
							crate::channel_pill::Pill::message(
								&link,
								channels,
								source.map_or(&[], |source| &source.state.guilds),
								source,
							)
						})
				});
			let (display, format) = if let Some(id) = style.mention {
				let (color, background) = user_mention_colors(ui, source, id);
				(
					crate::mentions::mention_label(id, users, source),
					TextFormat {
						color,
						background,
						..pill.clone()
					},
				)
			} else if let Some(id) = style.game {
				(
					game_label(source.map(|s| &s.state.game_mentions), id),
					pill.clone(),
				)
			} else if let Some(id) = style.role {
				let name = roles
					.iter()
					.find(|role| role.id == id)
					.map_or_else(|| format!("unknown-role ({id})"), |role| role.name.clone());
				let style = Style {
					mass_mention: true,
					role_color: roles
						.iter()
						.find(|role| role.id == id)
						.map(|role| role.color)
						.filter(|color| *color != 0),
					..Default::default()
				};
				let mut format = Self::format(ui, &style);
				format.font_id = pill.font_id.clone();
				(format!("@{name}"), format)
			} else if let Some(channel) = destination {
				let prefix: String = channel.prefix().chars().take(remaining).collect();
				remaining -= prefix.chars().count();
				// The icon sits on plain spaces in the pill's own format, so the icon and
				// name share one background strip at text height.
				let space = ui.fonts_mut(|fonts| fonts.glyph_width(&pill.font_id, ' '));
				let slot = " ".repeat(
					((pill.font_id.size + 2.0 * PREVIEW_ICON_GAP) / space.max(1.0)).ceil() as usize,
				);
				emojis.push(PreviewEmoji {
					at: job.text.len(),
					len: slot.len(),
					text: prefix,
					image: PreviewImage::Channel(channel.icon),
				});
				job.append(&slot, 0.0, pill.clone());
				(channel.text(), pill.clone())
			} else if let Some((seconds, kind)) = style.timestamp {
				(
					crate::local_time::discord_timestamp(seconds, kind)
						.unwrap_or_else(|| text.clone()),
					muted.clone(),
				)
			} else if style.mass_mention {
				(text.clone(), pill.clone())
			} else {
				let normalized: String = text
					.chars()
					.map(|c| if matches!(c, '\n' | '\r') { ' ' } else { c })
					.collect();
				let display = if !style.code {
					Self::clean_custom_emojis(&normalized)
				} else {
					normalized
				};
				(display, muted.clone())
			};
			let mut cut_end = 0;
			let mut taken_chars = 0;
			let mut is_overflow = false;
			for (offset, cluster) in display.grapheme_indices(true) {
				let cluster_chars = cluster.chars().count();
				if taken_chars + cluster_chars > remaining {
					is_overflow = true;
					break;
				}
				taken_chars += cluster_chars;
				cut_end = offset + cluster.len();
			}
			let take = if is_overflow {
				truncated = true;
				next_is_word = display[cut_end..]
					.chars()
					.next()
					.is_some_and(|c| c.is_alphanumeric());
				remaining = 0;
				display[..cut_end].to_string()
			} else {
				remaining -= taken_chars;
				display
			};
			let mut start = 0;
			if !style.code {
				for (offset, cluster) in take.grapheme_indices(true) {
					let Some(cell) = crate::emoji::lookup(cluster) else {
						continue;
					};
					job.append(&take[start..offset], 0.0, format.clone());
					emojis.push(PreviewEmoji {
						at: job.text.len(),
						len: 1,
						text: cluster.into(),
						image: PreviewImage::Emoji(cell),
					});
					job.append(
						" ",
						0.0,
						crate::emoji::inline_format(ui, PREVIEW_EMOJI_SIZE, PREVIEW_EMOJI_SIZE),
					);
					start = offset + cluster.len();
				}
			}
			job.append(&take[start..], 0.0, format);
			if is_overflow {
				break;
			}
		}
		if truncated {
			let is_emoji_at = |idx: usize| emojis.iter().any(|e| e.at <= idx && idx < e.at + e.len);
			let ends_with_ws = job.text.len() > prefix_len
				&& !is_emoji_at(job.text.len() - 1)
				&& job.text.ends_with(char::is_whitespace);
			if next_is_word
				&& !ends_with_ws
				&& let Some(last_ws) = job.text[prefix_len..]
					.char_indices()
					.rfind(|&(idx, ch)| {
						let abs_idx = prefix_len + idx;
						ch.is_whitespace() && !is_emoji_at(abs_idx)
					})
					.map(|(idx, _)| prefix_len + idx)
				&& last_ws > prefix_len
			{
				job.text.truncate(last_ws);
			}
			let mut trimmed_len = job.text.len();
			while trimmed_len > prefix_len {
				let last_idx = trimmed_len - 1;
				if is_emoji_at(last_idx) {
					break;
				}
				if let Some(ch) = job.text[..trimmed_len].chars().next_back()
					&& ch.is_whitespace()
				{
					trimmed_len -= ch.len_utf8();
					continue;
				}
				break;
			}
			job.text.truncate(trimmed_len);
			let end = job.text.len();
			let end_idx = egui::text::ByteIndex(end);
			job.sections.retain_mut(|section| {
				if section.byte_range.start >= end_idx {
					false
				} else {
					if section.byte_range.end > end_idx {
						section.byte_range.end = end_idx;
					}
					true
				}
			});
			emojis.retain(|emoji| emoji.at + emoji.len <= end);
			job.append("…", 0.0, muted);
		}
		emojis
	}
	pub(crate) fn inline_preview_text(job: &LayoutJob, emojis: &[PreviewEmoji]) -> String {
		let mut text = job.text.clone();
		for emoji in emojis.iter().rev() {
			text.replace_range(emoji.at..emoji.at + emoji.len, &emoji.text);
		}
		text
	}
	pub(crate) fn paint_inline_preview_emojis(
		ui: &egui::Ui,
		galley_pos: egui::Pos2,
		galley: &egui::Galley,
		emojis: &[PreviewEmoji],
	) {
		let colors = crate::design::palette(ui);
		// Channel icons sit on ordinary spaces: place them by character offset.
		for emoji in emojis {
			let PreviewImage::Channel(icon) = emoji.image else {
				continue;
			};
			let index = galley
				.job
				.text
				.get(..emoji.at)
				.map_or(0, |text| text.chars().count());
			let cursor = galley
				.pos_from_cursor(egui::text::CCursor::new(index))
				.translate(galley_pos.to_vec2());
			let size = PREVIEW_TEXT_SIZE;
			let rect = egui::Rect::from_min_size(
				egui::pos2(
					cursor.left() + PREVIEW_ICON_GAP,
					cursor.center().y - size / 2.0,
				),
				egui::Vec2::splat(size),
			);
			crate::icons::paint(ui.painter(), icon, rect, colors.mention_text);
		}
		let emojis: Vec<_> = emojis
			.iter()
			.filter(|emoji| matches!(emoji.image, PreviewImage::Emoji(_)))
			.collect();
		let mut next = 0;
		for placed in &galley.rows {
			for glyph in &placed.glyphs {
				if next >= emojis.len()
					|| glyph.chr != ' '
					|| glyph.line_height != PREVIEW_EMOJI_SIZE
				{
					continue;
				}
				let rect = egui::Rect::from_min_size(
					galley_pos + placed.pos.to_vec2() + egui::vec2(glyph.pos.x, 0.0),
					egui::vec2(PREVIEW_EMOJI_SIZE, placed.row.size.y),
				);
				let emoji = &emojis[next];
				let rect = egui::Rect::from_center_size(
					rect.center(),
					egui::Vec2::splat(PREVIEW_EMOJI_SIZE),
				);
				if ui.is_rect_visible(rect)
					&& let PreviewImage::Emoji(cell) = emoji.image
					&& let Some(image) =
						crate::emoji::image_cell(ui.ctx(), &emoji.text, cell, PREVIEW_EMOJI_SIZE)
				{
					image.paint_at(ui, rect);
				}
				next += 1;
			}
		}
	}
	pub fn bytes(&self) -> usize {
		self.spans.capacity() * size_of::<(String, Style)>()
			+ self.spans.iter().map(|(s, _)| s.capacity()).sum::<usize>()
			+ self.blocks.capacity() * size_of::<CodeBlock>()
			+ self
				.blocks
				.iter()
				.map(|b| {
					b.tag.capacity()
						+ b.code.capacity()
						+ b.display.as_ref().map_or(0, String::capacity)
						+ b.segments.capacity() * size_of::<crate::highlight::Segment>()
						+ b.ansi
							.as_ref()
							.map_or(0, |runs| runs.capacity() * size_of::<ansi::Run>())
				})
				.sum::<usize>()
			+ self.links.capacity() * size_of::<String>()
			+ self.links.iter().map(String::capacity).sum::<usize>()
	}
	fn format(ui: &egui::Ui, style: &Style) -> TextFormat {
		let visuals = ui.visuals();
		let colors = crate::design::palette(ui);
		let body = egui::TextStyle::Body.resolve(ui.style());
		let mention = mention_colors(ui, style.role_color);
		let color = if style.mass_mention {
			mention.0
		} else if style.link.is_some() {
			visuals.hyperlink_color
		} else if style.strong {
			visuals.strong_text_color()
		} else if style.quote || style.small {
			visuals.weak_text_color()
		} else {
			visuals.text_color()
		};
		// Discord proportions: h1 1.5×, h2 1.25×, h3 1× (bold), subtext 0.8× body.
		let size = body.size
			* match style.heading {
				1 => 1.5,
				2 => 1.25,
				_ if style.small => 0.8,
				_ => 1.0,
			};
		TextFormat {
			valign: ui.text_valign(),
			line_height: style.compact_gap.then_some(body.size * 0.55),
			font_id: if style.code {
				FontId::monospace(size)
			} else if style.strong {
				// egui has no synthetic bold: emphasis comes from the bundled heavier face.
				FontId::new(size, crate::design::semibold_family(ui.ctx()))
			} else {
				FontId::new(size, body.family)
			},
			color,
			background: if style.mass_mention {
				mention.1
			} else if style.spoiler.is_some() {
				// Only revealed spoilers reach the formatter.
				colors.muted.gamma_multiply(0.15)
			} else if style.timestamp.is_some() || style.code {
				visuals.code.bg_color
			} else {
				egui::Color32::TRANSPARENT
			},
			background_corner_radius: INLINE_PLATE_RADIUS,
			italics: style.italic,
			strikethrough: if style.strike {
				Stroke::new(1.0, color)
			} else {
				Stroke::NONE
			},
			underline: if style.link.is_some() || style.underline {
				Stroke::new(1.0, color)
			} else {
				Stroke::NONE
			},
			..Default::default()
		}
	}
}

/// A game mention's catalog name, or the localized fallback while the catalog lacks it.
pub(crate) fn game_label(catalog: Option<&client_core::game_mentions::Catalog>, id: Id) -> String {
	catalog.and_then(|games| games.find(id)).map_or_else(
		|| crate::i18n::translate_args("markdown-unknown-game", &[("id", &id.to_string())]),
		|game| game.name.clone(),
	)
}

#[cfg(test)]
mod tests {
	#[test]
	fn unknown_game_mentions_use_the_translated_fallback() {
		// The core catalog's own fallback is English, so the UI must not call it for absent games.
		crate::i18n::set_current(crate::i18n::Language::Russian);
		let label = super::game_label(
			Some(&client_core::game_mentions::Catalog::default()),
			model::Id(7),
		);
		crate::i18n::set_current(crate::i18n::Language::English);
		assert!(!label.contains("Unknown game"), "{label}");
		assert!(label.contains('7'), "{label}");
	}

	#[test]
	fn edited_marker_follows_the_last_line_and_shows_edit_time_on_hover() {
		fn bounds(shape: &egui::Shape, label: &str) -> Option<egui::Rect> {
			match shape {
				egui::Shape::Text(text) if text.galley.job.text == label => {
					Some(text.galley.rect.translate(text.pos.to_vec2()))
				}
				egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| bounds(shape, label)),
				_ => None,
			}
		}
		for content in [
			"A **short** edited message.",
			"> A **short** edited message.",
		] {
			let ctx = egui::Context::default();
			ctx.all_styles_mut(|style| {
				style.interaction.tooltip_delay = 0.0;
				style.interaction.show_tooltips_only_when_still = false;
			});
			let parsed = super::Formatted::parse(content);
			let mut avatars = crate::avatars::Avatars::default();
			let mut draw = |time, events| {
				ctx.run_ui(
					egui::RawInput {
						time: Some(time),
						events,
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(540.0, 260.0),
						)),
						..Default::default()
					},
					|ui| {
						let mut surface = crate::select::Surface::new(ui, "body");
						parsed.show_body(
							ui,
							&mut None,
							&[],
							None,
							&mut crate::profiles::ProfileSession::default(),
							(&[], &mut None, &[], &[]),
							(&mut avatars, true, &mut 0),
							&mut surface,
							"",
							crate::design::MessageCardSurface::Conversation,
							Some(super::EditMarker(Some(0))),
							0.0,
						);
						surface.finish(ui);
					},
				)
			};
			let label = crate::i18n::translate("timeline-show-with-scroll-edited");
			let initial = draw(0.0, vec![]);
			let find = |label| {
				initial
					.shapes
					.iter()
					.find_map(|shape| bounds(&shape.shape, label))
			};
			let text = find("A short edited message.").expect("message");
			let edited = find(&label).expect("edited marker");
			assert!(edited.left() >= text.right());
			assert!((edited.center().y - text.center().y).abs() <= 1.0);
			initial.drop_without_applying_deltas();
			draw(1.0, vec![egui::Event::PointerMoved(edited.center())])
				.drop_without_applying_deltas();
			let hovered = draw(2.0, vec![]);
			let timestamp = crate::local_time::full(time::OffsetDateTime::UNIX_EPOCH);
			assert!(
				hovered
					.shapes
					.iter()
					.any(|shape| bounds(&shape.shape, &timestamp).is_some())
			);
			hovered.drop_without_applying_deltas();
		}
	}

	#[test]
	fn edited_marker_wraps_without_inheriting_the_previous_rows_height() {
		let ctx = egui::Context::default();
		let output = ctx.run_ui(egui::RawInput::default(), |ui| {
			ui.allocate_ui_with_layout(
				egui::vec2(160.0, 0.0),
				egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true),
				|ui| {
					ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
					let (_, previous) = ui.allocate_exact_size(
						egui::vec2(ui.available_width(), 80.0),
						egui::Sense::hover(),
					);
					let wrapped = super::EditMarker(None).show(ui);
					assert!(wrapped.rect.top() >= previous.rect.bottom());
					let font = egui::TextStyle::Small.resolve(ui.style());
					let line_height = ui.fonts_mut(|fonts| fonts.row_height(&font));
					assert!(wrapped.rect.height() < 2.0 * line_height);
				},
			);
		});
		output.drop_without_applying_deltas();
	}

	#[test]
	fn lists_keep_each_source_blank_line_once() {
		let render = |source| {
			super::Formatted::parse(source)
				.spans
				.into_iter()
				.map(|(text, _)| text)
				.collect::<String>()
		};
		assert_eq!(
			render("## Summary\n\n- With **bold**\n- Second item\n\nNext paragraph."),
			"Summary\n\n• With bold\n• Second item\n\nNext paragraph."
		);
		assert_eq!(
			render("Intro\n\n1. First\n\n2. Second\n\nClosing"),
			"Intro\n\n1. First\n\n2. Second\n\nClosing"
		);
		assert_eq!(
			render("Plain **bold** text\n\nNew paragraph"),
			"Plain bold text\n\nNew paragraph"
		);
		let compact_gaps = |source| {
			super::Formatted::parse(source)
				.spans
				.iter()
				.filter(|(_, style)| style.compact_gap)
				.count()
		};
		assert_eq!(compact_gaps("## Summary\n\n- First item"), 1);
		assert_eq!(compact_gaps("**Bold intro**\n\n- First item"), 0);
	}

	#[test]
	fn standard_shortcodes_expand_only_in_prose() {
		let text = |raw: &str| {
			super::Formatted::parse(raw)
				.spans
				.iter()
				.map(|(text, _)| text.as_str())
				.collect::<String>()
		};
		assert_eq!(
			text(":flag_fi: and :flag_us:!"),
			"\u{1f1eb}\u{1f1ee} and \u{1f1fa}\u{1f1f8}!"
		);
		assert_eq!(text("**:flag_fi:** bold"), "\u{1f1eb}\u{1f1ee} bold");
		assert_eq!(text(":x: failed"), "\u{274c} failed");
		// Adjacent shortcodes in one long word each expand, and a URL word stays literal throughout.
		assert_eq!(text(":x::x::x:"), "\u{274c}\u{274c}\u{274c}");
		assert_eq!(text("https://a.example/:x::x:"), "https://a.example/:x::x:");
		assert_eq!(text("WWW.example.com/:x:"), "WWW.example.com/:x:");
		assert_eq!(text("**WWW.example.com/:x:**"), "WWW.example.com/:x:");
		assert_eq!(
			text("www.example.com/?q=&amp;/:x: :flag_fi:"),
			"www.example.com/?q=&/:x: \u{1f1eb}\u{1f1ee}"
		);
		assert_eq!(
			text("**www.example.com/?q=&amp;/:x:**"),
			"www.example.com/?q=&/:x:"
		);
		// Multi-byte whitespace before a shortcode must not split a UTF-8 sequence.
		assert_eq!(text("a\u{a0}:flag_fi:"), "a\u{a0}\u{1f1eb}\u{1f1ee}");
		for raw in [
			"(www.example.com/:flag_fi:)",
			"`:flag_fi:`",
			"```\n:flag_fi:\n```",
			"https://example.com/a:flag_fi:b",
			"<https://example.com/:flag_fi:>",
			"\\:flag_fi:",
			":not_a_real_emoji_xyz:",
			"at 10:30:15 or <t:100:R>",
			"<:flag_axis:1412795573072822383>",
		] {
			assert!(
				!text(raw).contains('\u{1f1eb}') && !text(raw).contains('\u{1f4af}'),
				"{raw:?} expanded to {:?}",
				text(raw)
			);
		}
		// Embed field names render bold without injecting `**` around their own markdown.
		let mut cache = super::FormatCache::default();
		let name = cache.get_part_styled(model::Id(1), 32, "5* Rating :flag_fi:", true);
		assert_eq!(
			name.spans
				.iter()
				.map(|(text, _)| text.as_str())
				.collect::<String>(),
			"5* Rating \u{1f1eb}\u{1f1ee}"
		);
		assert!(name.spans.iter().all(|(_, style)| style.strong));
	}

	#[test]
	fn timestamps_resolve_in_bodies_and_previews_while_code_and_escapes_stay_literal() {
		let ctx = egui::Context::default();
		for style in *b"tTdDfFsSR" {
			let raw = format!("<t:0:{}>", char::from(style));
			let formatted = super::Formatted::parse(&raw);
			let expected = crate::local_time::discord_timestamp(0, style).unwrap();
			let output = ctx.run_ui(Default::default(), |ui| {
				let mut preview = egui::text::LayoutJob::default();
				formatted.append_inline_preview(&mut preview, ui, &[], None, &[], &[]);
				assert_eq!(preview.text, expected);
				formatted.show(ui, &mut None);
			});
			assert!(output.shapes.iter().any(
				|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == expected)
			));
			output.drop_without_applying_deltas();
		}
		for raw in ["`<t:0>`", "\\<t:0>", "<t:0:bad>"] {
			let formatted = super::Formatted::parse(raw);
			assert!(
				formatted
					.spans
					.iter()
					.all(|(_, style)| style.timestamp.is_none())
			);
		}
	}
	#[test]
	fn inline_preview_truncates_long_messages_with_ellipsis() {
		let ctx = egui::Context::default();
		let output = ctx.run_ui(Default::default(), |ui| {
			let input = "Lorem ipsum dolor sit amet, consectetuer adipiscing elit, sed diam nonummy nibh euismod tincidunt ut laoreet dolore magna aliquam erat volutpat.";
			let mut preview = egui::text::LayoutJob::default();
			let _ = super::Formatted::parse(input).append_inline_preview(
				&mut preview,
				ui,
				&[],
				None,
				&[],
				&[],
			);
			assert!(preview.text.ends_with('…'));
			assert!(!preview.text.ends_with("magn…"));
			assert!(preview.text.ends_with("dolore…"));
			assert!(preview.text.chars().count() <= 125);
		});
		output.drop_without_applying_deltas();
	}

	#[test]
	fn inline_preview_cuts_at_word_boundary_across_span_borders() {
		let ctx = egui::Context::default();
		let output = ctx.run_ui(Default::default(), |ui| {
			// 116 characters prefix followed by a bold word across the 120 limit
			let prefix = "a".repeat(115) + " ";
			let input = format!("{prefix}**dolore magna**");
			let mut preview = egui::text::LayoutJob::default();
			let _ = super::Formatted::parse(&input).append_inline_preview(
				&mut preview,
				ui,
				&[],
				None,
				&[],
				&[],
			);
			assert!(preview.text.ends_with('…'));
			assert!(!preview.text.contains("dolo"));
		});
		output.drop_without_applying_deltas();
	}

	#[test]
	fn inline_preview_shows_ellipsis_when_exact_limit_followed_by_spoiler() {
		let ctx = egui::Context::default();
		let output = ctx.run_ui(Default::default(), |ui| {
			let prefix = "a".repeat(120);
			let input = format!("{prefix}||hidden content||");
			let mut preview = egui::text::LayoutJob::default();
			let _ = super::Formatted::parse(&input).append_inline_preview(
				&mut preview,
				ui,
				&[],
				None,
				&[],
				&[],
			);
			assert!(preview.text.ends_with('…'));
		});
		output.drop_without_applying_deltas();
	}

	#[test]
	fn inline_preview_preserves_caller_prefix_when_truncating() {
		let ctx = egui::Context::default();
		let output = ctx.run_ui(Default::default(), |ui| {
			let mut preview = egui::text::LayoutJob::default();
			preview.append("@author: ", 0.0, Default::default());
			let long_word = "a".repeat(130);
			let _ = super::Formatted::parse(&long_word).append_inline_preview(
				&mut preview,
				ui,
				&[],
				None,
				&[],
				&[],
			);
			assert!(preview.text.starts_with("@author: "));
			assert!(preview.text.ends_with('…'));
		});
		output.drop_without_applying_deltas();
	}

	#[test]
	fn inline_preview_preserves_first_omitted_character_across_later_spans() {
		let ctx = egui::Context::default();
		let output = ctx.run_ui(Default::default(), |ui| {
			// 116 chars ("a " * 58) + 10 chars bold ("abcdefghij") + tail
			let prefix = "a ".repeat(58);
			let input = format!("{prefix}**abcdefghij** tail");
			let mut preview = egui::text::LayoutJob::default();
			let _ = super::Formatted::parse(&input).append_inline_preview(
				&mut preview,
				ui,
				&[],
				None,
				&[],
				&[],
			);
			assert!(preview.text.ends_with("…"));
			assert!(
				!preview.text.contains("abcd"),
				"mid-word abcd should be cut back to word boundary"
			);
		});
		output.drop_without_applying_deltas();
	}

	#[test]
	fn inline_preview_preserves_emoji_placeholder_near_limit() {
		let ctx = egui::Context::default();
		let output = ctx.run_ui(Default::default(), |ui| {
			// 118 chars ("a " * 59) + "x😀 more" -> emoji fits in 120 limit
			let prefix = "a ".repeat(59);
			let input = format!("{prefix}x😀 more");
			let mut preview = egui::text::LayoutJob::default();
			let emojis = super::Formatted::parse(&input).append_inline_preview(
				&mut preview,
				ui,
				&[],
				None,
				&[],
				&[],
			);
			assert!(preview.text.ends_with("…"));
			assert_eq!(emojis.len(), 1, "emoji should be preserved");
		});
		output.drop_without_applying_deltas();
	}

	#[test]
	fn inline_preview_punctuation_after_word_does_not_backtrack() {
		let ctx = egui::Context::default();
		let output = ctx.run_ui(Default::default(), |ui| {
			let prefix = "a ".repeat(58);
			let input = format!("{prefix}word, more");
			let mut preview = egui::text::LayoutJob::default();
			let _ = super::Formatted::parse(&input).append_inline_preview(
				&mut preview,
				ui,
				&[],
				None,
				&[],
				&[],
			);
			assert!(preview.text.ends_with("…"));
			assert!(
				preview.text.contains("word…"),
				"expected preview to retain 'word…' but got {:?}",
				preview.text
			);
		});
		output.drop_without_applying_deltas();
	}

	#[test]
	fn inline_preview_joined_emoji_preserves_grapheme_boundary() {
		let ctx = egui::Context::default();
		let output = ctx.run_ui(Default::default(), |ui| {
			// "👩‍💻" is 3 codepoints / 10 bytes.
			// Case 1: 118 chars + "👩‍💻 more" -> remaining 2; emoji requires 3, must not be split.
			let prefix1 = "a".repeat(118);
			let input1 = format!("{prefix1}👩‍💻 more");
			let mut preview1 = egui::text::LayoutJob::default();
			let emojis1 = super::Formatted::parse(&input1).append_inline_preview(
				&mut preview1,
				ui,
				&[],
				None,
				&[],
				&[],
			);
			let text1 = super::Formatted::inline_preview_text(&preview1, &emojis1);
			assert_eq!(text1, format!("{prefix1}…"));

			// Case 2: 117 chars + "👩‍💻 more" -> remaining 3; emoji fits intact.
			let prefix2 = "a".repeat(117);
			let input2 = format!("{prefix2}👩‍💻 more");
			let mut preview2 = egui::text::LayoutJob::default();
			let emojis2 = super::Formatted::parse(&input2).append_inline_preview(
				&mut preview2,
				ui,
				&[],
				None,
				&[],
				&[],
			);
			let text2 = super::Formatted::inline_preview_text(&preview2, &emojis2);
			assert_eq!(text2, format!("{prefix2}👩‍💻…"));
		});
		output.drop_without_applying_deltas();
	}

	#[test]
	fn inline_preview_edge_cases_empty_unicode_punct_and_consecutive_spaces() {
		let ctx = egui::Context::default();
		let output = ctx.run_ui(Default::default(), |ui| {
			// 1. Empty preview
			let mut p_empty = egui::text::LayoutJob::default();
			let em_empty = super::Formatted::parse("").append_inline_preview(
				&mut p_empty,
				ui,
				&[],
				None,
				&[],
				&[],
			);
			assert_eq!(p_empty.text, "");
			assert!(em_empty.is_empty());

			// 2. Very short preview
			let mut p_short = egui::text::LayoutJob::default();
			let em_short = super::Formatted::parse("hello").append_inline_preview(
				&mut p_short,
				ui,
				&[],
				None,
				&[],
				&[],
			);
			assert_eq!(p_short.text, "hello");
			assert!(em_short.is_empty());

			// 3. Unicode punctuation (em-dash, ideographic comma) does not backtrack complete word
			let prefix = "a ".repeat(58);
			for punct in ["—", "…", "、", "。"] {
				let input = format!("{prefix}word{punct} more");
				let mut preview = egui::text::LayoutJob::default();
				let _ = super::Formatted::parse(&input).append_inline_preview(
					&mut preview,
					ui,
					&[],
					None,
					&[],
					&[],
				);
				assert!(preview.text.ends_with("…"));
				assert!(
					preview.text.contains("word…"),
					"expected 'word…' for punct {punct}, got {:?}",
					preview.text
				);
			}

			// 4. Consecutive whitespace is trimmed cleanly before ellipsis
			let prefix_spaces = "a ".repeat(58);
			let input_spaces = format!("{prefix_spaces}word   more");
			let mut preview_spaces = egui::text::LayoutJob::default();
			let _ = super::Formatted::parse(&input_spaces).append_inline_preview(
				&mut preview_spaces,
				ui,
				&[],
				None,
				&[],
				&[],
			);
			assert!(preview_spaces.text.ends_with("word…"));
		});
		output.drop_without_applying_deltas();
	}

	#[test]
	fn inline_preview_word_continuation_backtracks_to_previous_space() {
		let ctx = egui::Context::default();
		let output = ctx.run_ui(Default::default(), |ui| {
			let prefix = "a ".repeat(58);
			let input = format!("{prefix}wordy more");
			let mut preview = egui::text::LayoutJob::default();
			let _ = super::Formatted::parse(&input).append_inline_preview(
				&mut preview,
				ui,
				&[],
				None,
				&[],
				&[],
			);
			assert!(preview.text.ends_with("…"));
			assert!(
				!preview.text.contains("word"),
				"partial word 'word' from 'wordy' must be backtracked"
			);
		});
		output.drop_without_applying_deltas();
	}

	#[test]
	fn inline_preview_replaces_custom_emojis_with_names() {
		let ctx = egui::Context::default();
		let output = ctx.run_ui(Default::default(), |ui| {
			let input =
				"Check <:ehappy:1316064437991641259> and <a:party:123456789> and `<:code:111>`";
			let mut preview = egui::text::LayoutJob::default();
			let _ = super::Formatted::parse(input).append_inline_preview(
				&mut preview,
				ui,
				&[],
				None,
				&[],
				&[],
			);
			assert_eq!(preview.text, "Check :ehappy: and :party: and <:code:111>");
		});
		output.drop_without_applying_deltas();
	}

	#[test]
	fn game_mentions_obey_code_escape_and_spoiler_boundaries() {
		let parsed = super::Formatted::parse("<@$42> `<@$43>` \\<@$44> ||<@$45>|| <@46> <@&47>");
		let games: Vec<_> = parsed.spans.iter().filter_map(|(_, s)| s.game).collect();
		assert_eq!(games, [model::Id(42), model::Id(45)]);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(_, s)| s.game == Some(model::Id(45)) && s.spoiler.is_some())
		);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(_, s)| s.mention == Some(model::Id(46)))
		);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(_, s)| s.role == Some(model::Id(47)))
		);
		assert!(!parsed.jumbo());
	}
	use super::*;

	#[test]
	fn bidi_runs_keep_each_script_logical_and_follow_paragraph_direction() {
		let style = Style::default();
		let (rtl, right) = bidi_spans(&[("مرحبا English!".into(), style)]).unwrap();
		assert!(right);
		assert_eq!(
			rtl.iter()
				.map(|(text, _)| text.as_str())
				.collect::<String>(),
			"!Englishمرحبا "
		);

		let (ltr, right) = bidi_spans(&[("English مرحبا!".into(), style)]).unwrap();
		assert!(!right);
		assert_eq!(
			ltr.iter()
				.map(|(text, _)| text.as_str())
				.collect::<String>(),
			"English مرحبا!"
		);
		assert!(bidi_spans(&[("English only".into(), style)]).is_none());
		assert!(bidi_spans(&[]).is_none());
		let ascii: String = (0..=127).map(char::from).collect();
		assert!(bidi_spans(&[(ascii, style), ("second span".into(), style)]).is_none());
		for text in ["\u{202e}English\u{202c}", "English \u{2067}مرحبا\u{2069}"] {
			assert!(bidi_spans(&[(text.into(), style)]).is_some());
		}
	}

	#[test]
	fn only_spaced_markers_start_discord_quotes() {
		// (source, text quoted, text not quoted)
		let cases: [(&str, &[&str], &[&str]); 12] = [
			(">text", &[], &[">text"]),
			("> text", &["text"], &[]),
			(">>> text", &["text"], &[]),
			(">>>text", &[], &[">>>text"]),
			(">> text", &[], &[">> text"]),
			(">", &[], &[">"]),
			("  > text", &["text"], &[]),
			("  >text", &[], &[">text"]),
			("> a\n>b", &["a"], &[">b"]),
			(">>> a\n>b", &["a", ">b"], &[]),
			("```\n>code\n```", &[], &[">code"]),
			("a >b", &[], &["a >b"]),
		];
		for (source, quoted, plain) in cases {
			let parsed = Formatted::parse(source);
			let text = |want: bool| {
				parsed
					.spans
					.iter()
					.filter(|(_, style)| style.quote == want)
					.map(|(text, _)| text.as_str())
					.collect::<String>()
			};
			let (inside, outside) = (text(true), text(false));
			for part in quoted {
				assert!(
					inside.contains(part),
					"{source:?}: {inside:?} lacks {part:?}"
				);
			}
			for part in plain {
				assert!(
					outside.contains(part),
					"{source:?}: {outside:?} lacks {part:?}"
				);
				assert!(!inside.contains(part), "{source:?}: {part:?} quoted");
			}
			assert!(
				!inside.contains('\\') && !outside.contains('\\'),
				"{source:?}"
			);
		}
	}

	#[test]
	fn discord_chat_links_validate_origin_route_and_ids() {
		for host in [
			"discord.com",
			"www.discord.com",
			"ptb.discord.com",
			"canary.discord.com",
			"discordapp.com",
			"www.discordapp.com",
			"ptb.discordapp.com",
			"canary.discordapp.com",
		] {
			assert_eq!(
				discord_chat_link(&format!("https://{host}/channels/1/2/3?jump=true#message")),
				Some(ChatLink {
					guild: Some(Id(1)),
					channel: Id(2),
					message: Some(Id(3))
				})
			);
		}
		assert_eq!(
			discord_chat_link("https://discord.com/channels/@me/2/"),
			Some(ChatLink {
				guild: None,
				channel: Id(2),
				message: None
			})
		);
		assert_eq!(
			discord_chat_link("HTTPS://DISCORD.COM:443/channels/1/2"),
			Some(ChatLink {
				guild: Some(Id(1)),
				channel: Id(2),
				message: None
			})
		);
		assert_eq!(
			discord_chat_link("https://discord.com/channels/10/20/30?jump=1#message"),
			Some(ChatLink {
				guild: Some(Id(10)),
				channel: Id(20),
				message: Some(Id(30)),
			})
		);
		assert_eq!(
			discord_chat_link("https://discord.com/channels/10/20/30?topic=café#メッセージ"),
			Some(ChatLink {
				guild: Some(Id(10)),
				channel: Id(20),
				message: Some(Id(30)),
			})
		);
		assert_eq!(
			discord_chat_link("https://discord.com/channels/@me/20/30/?q=%2F%23#message"),
			Some(ChatLink {
				guild: None,
				channel: Id(20),
				message: Some(Id(30)),
			})
		);
		assert_eq!(
			discord_chat_link("https://discord.com/channels/1/2/18446744073709551615"),
			Some(ChatLink {
				guild: Some(Id(1)),
				channel: Id(2),
				message: Some(Id(u64::MAX)),
			})
		);
		for target in [
			"http://discord.com/channels/1/2",
			"https://discord.com.evil.example/channels/1/2",
			"https://evil.discord.com/channels/1/2",
			"https://discord.gg/channels/1/2",
			"https://discord.com@evil.example/channels/1/2",
			"https://user@discord.com/channels/1/2",
			"https://discord.com:444/channels/1/2",
			"https://discord.com/invite/example",
			"https://discord.com/channels/1",
			"https://discord.com/channels/1/2/3/4",
			"https://discord.com/channels/0/2",
			"https://discord.com/channels/1/0",
			"https://discord.com/channels/1/2/0",
			"https://discord.com/channels/1/+2",
			"https://discord.com/channels/1/18446744073709551616",
			"https://discord.com/channels/1/%32",
			"https://discord.com/channels/1/2\n",
			"https://discord.com\\channels/1/2",
			"https://discord.com./channels/1/2/3",
			"https://discord.com:0443/channels/1/2/3",
			"https://discord.com:443:443/channels/1/2/3",
			"https://discord.com/CHANNELS/1/2/3",
			"https://discord.com/channels/@ME/2/3",
			"https://discord.com/channels/01/2/3",
			"https://discord.com/channels/1/02/3",
			"https://discord.com/channels/1/2/03",
			"https://discord.com/channels/1/2//",
			"https://discord.com/channels/1//2/3",
			"https://discord.com//channels/1/2/3",
			"https://discord.com/channels/1/2/3/extra?jump=1",
			"https://discord.com/not/../channels/10/20/30?x",
			"https://discord.com/./channels/1/2/3",
			"https://discord.com/channels/1/4/../2/3",
			"https://discord.com/channels/1/%2e/2/3",
			"https://discord.com/not/%2e%2e/channels/1/2/3#message",
			"https://discord.com/channels/1/2/3/%2E%2E",
			"https://discord.com/channels/1/%2F2/3",
			"https://discord%2Ecom/channels/1/2/3",
			"https://discord.com/channels/1/２/3",
			"https://discord.com/channels/1/2/3?q=%",
			"https://discord.com/channels/1/2/3#%zz",
		] {
			assert!(discord_chat_link(target).is_none(), "{target}");
		}
		assert!(
			discord_chat_link(&format!(
				"https://discord.com/channels/1/2?{}",
				"x".repeat(2048)
			))
			.is_none()
		);

		{
			let mut channel = model::Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				id: Id(10),
				guild: Some(Id(20)),
				kind: 0,
				name: "https://malicious.invalid/secret".into(),
				parent_id: None,
				position: 0,
				recipients: vec![],
				member_list_id: None,
				tags: None,
				message_count: None,
				icon: None,
				last_message: None,
				owner: None,
			};
			assert_eq!(
				discord_url(&channel, None).as_deref(),
				Some("https://discord.com/channels/20/10")
			);
			for kind in [10, 11, 12, 13, 14, 15, 16, 255] {
				channel.kind = kind;
				assert_eq!(
					discord_url(&channel, Some(Id(30))).as_deref(),
					Some("https://discord.com/channels/20/10/30")
				);
			}
			for kind in [1, 3] {
				channel.kind = kind;
				assert!(
					discord_url(&channel, None).is_none(),
					"DMs cannot have a guild route"
				);
				channel.guild = None;
				assert_eq!(
					discord_url(&channel, Some(Id(30))).as_deref(),
					Some("https://discord.com/channels/@me/10/30")
				);
				channel.guild = Some(Id(20));
			}
			channel.kind = 0;
			channel.guild = None;
			assert!(discord_url(&channel, None).is_none());
			channel.guild = Some(Id(0));
			assert!(discord_url(&channel, None).is_none());
			channel.guild = Some(Id(u64::MAX));
			channel.id = Id(u64::MAX);
			assert_eq!(
				discord_url(&channel, Some(Id(u64::MAX))).unwrap(),
				format!("https://discord.com/channels/{0}/{0}/{0}", u64::MAX)
			);
			assert!(discord_url(&channel, Some(Id(0))).is_none());
			channel.id = Id(0);
			assert!(discord_url(&channel, None).is_none());
		}

		{
			for (target, confirm_links, opens) in [
				("https://discord.com/channels/@me/1", true, true),
				("https://discord.gg/example", true, true),
				("https://cdn.discordapp.com/attachments/example", true, true),
				("https://discord.com.evil.example/", true, false),
				("https://evildiscord.com/", true, false),
				("https://discord.com@evil.example/", false, false),
				("javascript:alert(1)", false, false),
				("https://example.com/", true, false),
				("https://example.com/", false, true),
			] {
				let ctx = egui::Context::default();
				let mut opening = Some(target.to_owned());
				let output = ctx.run_ui(Default::default(), |_| {
					confirm_external_link(&ctx, &mut opening, confirm_links);
				});
				assert_eq!(
					!output.platform_output.commands.is_empty(),
					opens,
					"{target}"
				);
				if opens {
					assert!(opening.is_none());
				}
				output.drop_without_applying_deltas();
			}
		}
	}

	#[test]
	fn message_link_raw_destinations_survive_normalization_without_laundering_paths() {
		for target in [
			"https://discord.com/not/../channels/10/20/30?x",
			"https://discord.com/./channels/10/20/30",
			"https://discord.com/not/%2e%2e/channels/10/20/30#message",
			"https://discord.com/channels/10/40/../20/30",
			"https://discord%2Ecom/channels/10/20/30",
		] {
			assert!(
				discord_chat_link(&external_url(target).unwrap()).is_some(),
				"test must exercise a normalizable attack: {target}"
			);
			for source in [
				target.to_owned(),
				format!("<{target}>"),
				format!("[Jump]({target})"),
			] {
				let parsed = Formatted::parse(&source);
				assert_eq!(parsed.links, [target], "{source}");
				assert!(discord_chat_link(&parsed.links[0]).is_none(), "{source}");
			}
		}
	}

	#[test]
	fn message_link_chips_use_autolink_syntax_not_normalized_label_equality() {
		for target in [
			"https://discord.com/channels/10/20/30",
			"HTTPS://DISCORD.COM:443/channels/10/20/30",
			"https://discord.com/channels/10/20/30?jump=1#message",
			"https://discord.com/channels/10/20/30?topic=café#メッセージ",
		] {
			for source in [target.to_owned(), format!("<{target}>")] {
				let parsed = Formatted::parse(&source);
				assert_eq!(parsed.links, [target], "{source}");
				assert!(
					parsed.spans.iter().any(|(_, style)| {
						style.link == Some(0) && style.message_link && !style.code
					}),
					"{source}"
				);
			}
			for source in [
				format!("[Read **original**]({target})"),
				format!("[{target}]({target})"),
			] {
				let parsed = Formatted::parse(&source);
				assert_eq!(parsed.links, [target], "{source}");
				assert!(
					parsed
						.spans
						.iter()
						.filter(|(_, style)| style.link.is_some())
						.all(|(_, style)| !style.message_link),
					"{source}"
				);
			}
			for source in [format!("`{target}`"), format!("```\n{target}\n```")] {
				let parsed = Formatted::parse(&source);
				assert!(parsed.links.is_empty(), "{source}");
				assert!(parsed.spans.iter().all(|(_, style)| style.link.is_none()));
			}
			let spoiler = Formatted::parse(&format!("||<{target}>||"));
			assert!(spoiler.spans.iter().any(|(_, style)| {
				style.link == Some(0) && style.message_link && style.spoiler.is_some()
			}));
		}
		let bounded = Formatted::parse(
			&(0..MAX_LINKS + 8)
				.map(|id| format!("https://discord.com/channels/10/20/{} ", id + 1))
				.collect::<String>(),
		);
		assert_eq!(bounded.links.len(), MAX_LINKS);
	}

	/// Offline message-body harness: assertions include the renderer's outgoing actions,
	/// not just the parser flags or a standalone chip response.
	struct MessageLinkTestUi {
		ctx: egui::Context,
		state: client_core::State,
		parsed: Formatted,
		images: crate::avatars::Avatars,
		revealed: u32,
		clock: f64,
	}

	impl MessageLinkTestUi {
		fn new(source: &str) -> Self {
			Self {
				ctx: egui::Context::default(),
				state: test_support::demo_state(),
				parsed: Formatted::parse(source),
				images: crate::avatars::Avatars::default(),
				revealed: 0,
				clock: 0.0,
			}
		}

		fn frame(
			&mut self,
			width: f32,
			events: Vec<egui::Event>,
		) -> (egui::FullOutput, Option<String>) {
			self.clock += 1.0;
			let mut opening = None;
			let mut profile = crate::profiles::ProfileSession::default();
			let mut channel = None;
			let output = self.ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(width, 400.0),
					)),
					time: Some(self.clock),
					events,
					..Default::default()
				},
				|ui| {
					let mut surface = crate::select::Surface::new(ui, "message-link-body");
					self.parsed.show_references(
						ui,
						&mut opening,
						&[],
						Some(&crate::mentions::MentionSource {
							state: &self.state,
							channel: Id(20),
						}),
						&mut profile,
						(&self.state.channels, &mut channel, &self.state.guilds, &[]),
						(&mut self.images, false, &mut self.revealed),
						&mut surface,
						crate::design::MessageCardSurface::Opaque,
					);
					surface.finish(ui);
				},
			);
			assert!(
				!output
					.platform_output
					.commands
					.iter()
					.any(|command| matches!(command, egui::OutputCommand::OpenUrl(_)))
			);
			assert!(
				self.images.take_requests().is_empty(),
				"Rendering must not request previews"
			);
			assert!(channel.is_none() && profile.open_user().is_none());
			(output, opening)
		}
	}

	fn message_link_text<'a>(
		output: &'a egui::FullOutput,
		target: &str,
	) -> Option<&'a egui::epaint::TextShape> {
		fn find<'a>(shape: &'a egui::Shape, target: &str) -> Option<&'a egui::epaint::TextShape> {
			match shape {
				egui::Shape::Text(text) if text.galley.text().trim() == target => Some(text),
				egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, target)),
				_ => None,
			}
		}
		output
			.shapes
			.iter()
			.find_map(|shape| find(&shape.shape, target))
	}

	fn message_link_key(key: egui::Key, pressed: bool) -> egui::Event {
		egui::Event::Key {
			key,
			physical_key: None,
			pressed,
			repeat: false,
			modifiers: egui::Modifiers::NONE,
		}
	}

	#[test]
	fn message_chips_and_masked_labels_activate_with_enter_and_space() {
		for target in [
			"https://discord.com/channels/10/20/100",
			"HTTPS://DISCORD.COM:443/channels/10/20/100?jump=1#message",
			"https://discord.com/channels/10/20/100?topic=café#メッセージ",
		] {
			for (source, native, label) in [
				(target.to_owned(), true, "getting-started"),
				(format!("<{target}>"), true, "getting-started"),
				(format!("[Read original]({target})"), false, "Read original"),
				(format!("[{target}]({target})"), false, target),
			] {
				for key in [egui::Key::Enter, egui::Key::Space] {
					let mut ui = MessageLinkTestUi::new(&source);
					ui.frame(220.0, vec![]).0.drop_without_applying_deltas();
					let (output, opening) = ui.frame(220.0, vec![]);
					assert!(opening.is_none());
					assert!(message_link_text(&output, label).is_some(), "{source}");
					if !native {
						assert!(message_link_text(&output, "getting-started").is_none());
					}
					output.drop_without_applying_deltas();
					let (output, opening) =
						ui.frame(220.0, vec![message_link_key(egui::Key::Tab, true)]);
					assert!(opening.is_none());
					let info = output
						.platform_output
						.events
						.iter()
						.find_map(|event| match event {
							egui::output::OutputEvent::FocusGained(info)
								if info.role == egui::Role::Link =>
							{
								Some(info)
							}
							_ => None,
						})
						.expect("keyboard focus on the link");
					if native {
						assert_eq!(info.label.as_deref(), Some("#getting-started > message"));
					} else {
						assert_eq!(info.label.as_deref(), Some(label));
					}
					output.drop_without_applying_deltas();
					let (output, opening) = ui.frame(220.0, vec![message_link_key(key, true)]);
					assert_eq!(opening.as_deref(), Some(target), "{source} via {key:?}");
					output.drop_without_applying_deltas();
				}
			}
		}
	}

	#[test]
	fn right_click_copies_the_link_destination_without_opening_it() {
		let external = "https://example.com/target?value=1#section";
		let message = "https://discord.com/channels/10/20/100";
		for (source, label, url) in [
			(format!("[Read more]({external})"), "Read more", external),
			(message.to_owned(), "getting-started", message),
		] {
			let click = |pos, button| {
				vec![
					egui::Event::PointerMoved(pos),
					egui::Event::PointerButton {
						pos,
						button,
						pressed: true,
						modifiers: egui::Modifiers::NONE,
					},
					egui::Event::PointerButton {
						pos,
						button,
						pressed: false,
						modifiers: egui::Modifiers::NONE,
					},
				]
			};
			let mut ui = MessageLinkTestUi::new(&source);
			let (output, _) = ui.frame(320.0, vec![]);
			let text = message_link_text(&output, label).expect("rendered link");
			let link = text.pos + text.galley.rect.center().to_vec2();
			output.drop_without_applying_deltas();
			let (output, opening) = ui.frame(320.0, click(link, egui::PointerButton::Secondary));
			assert!(opening.is_none());
			assert!(output.platform_output.commands.is_empty());
			output.drop_without_applying_deltas();
			let (output, _) = ui.frame(320.0, vec![]);
			let text = message_link_text(
				&output,
				&crate::i18n::translate("attachments-media-menu-copy-link"),
			)
			.expect("link context action");
			let action = text.pos + text.galley.rect.center().to_vec2();
			output.drop_without_applying_deltas();
			let (output, opening) = ui.frame(320.0, click(action, egui::PointerButton::Primary));
			assert!(opening.is_none());
			assert!(output.platform_output.commands.iter().any(|command| {
				matches!(command, egui::OutputCommand::CopyText(value) if value == url)
			}));
			output.drop_without_applying_deltas();
		}
	}

	#[test]
	fn message_chips_stay_hidden_and_inert_until_spoilers_reveal_and_code_stays_literal() {
		let target = "https://discord.com/channels/10/20/100?jump=1#message";
		for source in [format!("`{target}`"), format!("```\n{target}\n```")] {
			let mut ui = MessageLinkTestUi::new(&source);
			for events in [
				vec![],
				vec![message_link_key(egui::Key::Tab, true)],
				vec![message_link_key(egui::Key::Enter, true)],
			] {
				let (output, opening) = ui.frame(220.0, events);
				assert!(opening.is_none());
				assert!(message_link_text(&output, "getting-started").is_none());
				assert!(
					!output
						.platform_output
						.events
						.iter()
						.any(|event| event.widget_info().role == egui::Role::Link)
				);
				output.drop_without_applying_deltas();
			}
		}
		let mut ui = MessageLinkTestUi::new(&format!("||<{target}>||"));
		for events in [vec![], vec![message_link_key(egui::Key::Tab, true)]] {
			let (output, opening) = ui.frame(220.0, events);
			assert!(opening.is_none());
			// The concealed region is a rounded block without text.
			assert!(output.shapes.iter().any(|shape| matches!(
				&shape.shape,
				egui::Shape::Rect(rect)
					if rect.corner_radius == crate::channel_pill::RADIUS.into()
			)));
			assert!(message_link_text(&output, target).is_none());
			assert!(message_link_text(&output, "getting-started").is_none());
			assert!(
				!output
					.platform_output
					.events
					.iter()
					.any(|event| event.widget_info().role == egui::Role::Link)
			);
			output.drop_without_applying_deltas();
		}
		let (output, opening) = ui.frame(220.0, vec![message_link_key(egui::Key::Enter, true)]);
		assert!(
			opening.is_none(),
			"Revealing a spoiler must not activate its link"
		);
		assert_eq!(ui.revealed, 1);
		output.drop_without_applying_deltas();
		let (output, opening) = ui.frame(220.0, vec![message_link_key(egui::Key::Enter, false)]);
		assert!(opening.is_none());
		assert!(message_link_text(&output, "getting-started").is_some());
		assert!(message_link_text(&output, target).is_some());
		output.drop_without_applying_deltas();
	}

	fn link_occurrences(parsed: &Formatted) -> Vec<u32> {
		parsed
			.spans
			.iter()
			.filter(|(_, style)| style.link.is_some())
			.map(|(_, style)| style.link_occurrence)
			.collect()
	}

	#[test]
	fn adjacent_identical_links_keep_separate_occurrences() {
		let target = "https://discord.com/channels/10/20/30";
		let adjacent = Formatted::parse(&format!("<{target}><{target}>"));
		assert_eq!(adjacent.links, [target]);
		let occurrences = link_occurrences(&adjacent);
		assert_eq!(occurrences.len(), 2);
		assert_ne!(occurrences[0], 0);
		assert_ne!(occurrences[0], occurrences[1]);

		let labeled = Formatted::parse(&format!("[**one** two]({target})"));
		let shared = link_occurrences(&labeled);
		assert!(
			shared.len() >= 2,
			"emphasis inside one link stays one range"
		);
		assert!(shared.iter().all(|id| *id == shared[0] && *id != 0));

		let neighbors = Formatted::parse(&format!("[left]({target})[right]({target})"));
		let neighbor_ids = link_occurrences(&neighbors);
		assert_eq!(neighbor_ids.len(), 2);
		assert_ne!(neighbor_ids[0], neighbor_ids[1]);
	}

	#[test]
	fn external_confirmation_requires_explicit_action_and_displays_emitted_target() {
		fn text_position(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
			match shape {
				egui::Shape::Text(text) if text.galley.job.text == label => {
					Some(text.pos + text.galley.size() / 2.0)
				}
				egui::Shape::Vec(shapes) => {
					shapes.iter().find_map(|shape| text_position(shape, label))
				}
				_ => None,
			}
		}
		let click = |pos| {
			[true, false].map(|pressed| egui::Event::PointerButton {
				pos,
				button: egui::PointerButton::Primary,
				pressed,
				modifiers: egui::Modifiers::NONE,
			})
		};
		for (action, never) in [
			("Cancel", true),
			("Escape", false),
			("Open in Browser", false),
			("Open in Browser", true),
		] {
			let ctx = egui::Context::default();
			let normalized = "https://example.com/b%20c";
			let mut opening = Some("HTTPS://EXAMPLE.COM:443/a/../b c".into());
			let frame = |opening: &mut Option<String>, events| {
				ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(340.0, 420.0),
						)),
						events,
						..Default::default()
					},
					|_| confirm_external_link(&ctx, opening, true),
				)
			};
			let mut position = None;
			for pass in 0..3 {
				let mut output = frame(&mut opening, vec![]);
				output.textures_delta.clear();
				assert!(output.platform_output.commands.is_empty());
				assert!(opening.is_some());
				assert!(
					pass == 0
						|| output.shapes.iter().any(|shape| text_position(
							&shape.shape,
							normalized
						)
						.is_some())
				);
				position = output
					.shapes
					.iter()
					.find_map(|shape| text_position(&shape.shape, action));
				output.drop_without_applying_deltas();
			}
			if never {
				let output = frame(&mut opening, vec![]);
				let label = crate::i18n::translate("markdown-confirm-external-link-never-ask");
				let pos = output
					.shapes
					.iter()
					.find_map(|shape| text_position(&shape.shape, &label))
					.expect("Visible opt-out");
				output.drop_without_applying_deltas();
				let mut events = vec![egui::Event::PointerMoved(pos)];
				events.extend(click(pos));
				frame(&mut opening, events).drop_without_applying_deltas();
				assert!(opening.is_some());
			}
			let events = if action == "Escape" {
				vec![egui::Event::Key {
					key: egui::Key::Escape,
					physical_key: None,
					pressed: true,
					repeat: false,
					modifiers: egui::Modifiers::NONE,
				}]
			} else {
				let pos = position.expect("Visible confirmation control");
				let mut events = vec![egui::Event::PointerMoved(pos)];
				events.extend(click(pos));
				events
			};
			let output = frame(&mut opening, events);
			let opened: Vec<_> = output
				.platform_output
				.commands
				.iter()
				.filter_map(|command| match command {
					egui::OutputCommand::OpenUrl(url) => Some(url.url.as_str()),
					_ => None,
				})
				.collect();
			assert_eq!(
				opened,
				if action == "Open in Browser" {
					vec![normalized]
				} else {
					vec![]
				}
			);
			// Only opening the link keeps the choice; backing out forgets it.
			assert_eq!(take_never_ask(&ctx), never && action == "Open in Browser");
			assert!(opening.is_none());
			output.drop_without_applying_deltas();
			let output = frame(&mut opening, vec![]);
			assert!(output.platform_output.commands.is_empty());
			output.drop_without_applying_deltas();
		}
		let ctx = egui::Context::default();
		let mut invalid = Some("javascript:alert(1)".into());
		let output = ctx.run_ui(Default::default(), |_| {
			confirm_external_link(&ctx, &mut invalid, true)
		});
		assert!(invalid.is_none());
		assert!(output.platform_output.commands.is_empty());
		output.drop_without_applying_deltas();
	}

	#[test]
	fn inline_spoilers_preserve_crossing_styles_and_ignore_nonliteral_delimiters() {
		let parsed = Formatted::parse(
			"**Visible ||secret** still hidden|| end ||<@42> <#43> [link](https://hidden.example) 👩🏽‍💻||.",
		);
		assert!(parsed.spoilers && !parsed.limited);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(text, style)| text == "secret" && style.strong && style.spoiler == Some(0))
		);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(text, style)| text.contains("still hidden")
					&& !style.strong
					&& style.spoiler == Some(0))
		);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(_, style)| style.mention == Some(Id(42)) && style.spoiler == Some(1))
		);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(_, style)| style.channel == Some(Id(43)) && style.spoiler == Some(1))
		);
		let visible: String = parsed
			.spans
			.iter()
			.filter(|(_, style)| style.spoiler.is_none())
			.map(|(text, _)| text.as_str())
			.collect();
		assert_eq!(visible.trim_end(), "Visible  end .");
		let crossing = Formatted::parse("||hidden **also hidden|| visible**");
		assert!(
			crossing
				.spans
				.iter()
				.any(|(text, style)| text == " visible" && style.strong && style.spoiler.is_none())
		);
		for source in [
			"`||code||`",
			"```\n||code||\n```",
			r"\|\|escaped\|\|",
			"&#124;&#124;entity&#124;&#124;",
			"||unmatched",
			"unmatched||",
		] {
			let parsed = Formatted::parse(source);
			assert!(!parsed.spoilers, "not a spoiler: {source}");
			assert!(
				parsed
					.spans
					.iter()
					.all(|(_, style)| style.spoiler.is_none())
			);
		}
		let mixed = Formatted::parse(r"\|\|literal\|\| then ||hidden `||code||`||");
		assert!(mixed.spoilers);
		assert!(
			mixed
				.spans
				.iter()
				.any(|(text, style)| style.code && text == "||code||" && style.spoiler == Some(0))
		);
		let unmatched = Formatted::parse("plain ||unmatched **bold**");
		assert_eq!(
			unmatched
				.spans
				.iter()
				.map(|(text, _)| text.as_str())
				.collect::<String>()
				.trim_end(),
			"plain ||unmatched bold"
		);
	}

	#[test]
	fn empty_spoilers_merge_even_at_the_region_cap() {
		let ordinary: String = (0..31).map(|index| format!("||s{index}|| ")).collect();
		let parsed = Formatted::parse(&format!("{ordinary}{} visible", "||\u{200b}||".repeat(80)));
		assert!(
			!parsed.limited,
			"empty spoilers must not exhaust the regions"
		);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(text, style)| text.contains("visible") && style.spoiler.is_none())
		);
		// 31 ordinary regions and one merged empty region.
		let regions: std::collections::BTreeSet<_> = parsed
			.spans
			.iter()
			.filter_map(|(_, style)| style.spoiler)
			.collect();
		assert!(regions.iter().all(|region| *region < MAX_SPOILERS));
		assert_eq!(regions.len(), 32);
	}

	#[test]
	fn spoiler_limits_never_fall_back_to_visible_secret_text() {
		let exact = Formatted::parse(&"||x|| ".repeat(32));
		assert!(exact.spoilers && !exact.limited);
		assert!(
			exact
				.spans
				.iter()
				.any(|(_, style)| style.spoiler == Some(31))
		);
		for source in [
			"||x|| ".repeat(33),
			format!("visible ||{}", "s".repeat(MAX_INPUT)),
			format!("visible ||{}", "secret\n".repeat(130)),
			format!("||secret|| {}", "*a* ".repeat(MAX_EVENTS)),
			format!("{}||secret||", "> ".repeat(MAX_DEPTH + 2)),
		] {
			let parsed = Formatted::parse(&source);
			assert!(parsed.limited && parsed.spoilers);
			assert!(parsed.links.is_empty());
			assert!(
				parsed
					.spans
					.iter()
					.all(|(_, style)| style.spoiler == Some(0))
			);
			assert!(parsed.bytes() < 16 * 1024);
		}
	}

	#[test]
	fn concealed_regions_skip_actions_images_and_text_until_keyboard_or_pointer_reveal() {
		// Painted text, plus each concealed block recorded as "Reveal spoiler".
		fn collect(
			shape: &egui::Shape,
			block: egui::Color32,
			texts: &mut Vec<(String, egui::Rect)>,
		) {
			match shape {
				egui::Shape::Text(text) => texts.push((
					text.galley.text().into(),
					egui::Rect::from_min_size(text.pos, text.galley.size()),
				)),
				egui::Shape::Rect(rect)
					if rect.fill == block
						&& rect.corner_radius == crate::channel_pill::RADIUS.into() =>
				{
					texts.push(("Reveal spoiler".into(), rect.rect));
				}
				egui::Shape::Vec(shapes) => {
					shapes.iter().for_each(|shape| collect(shape, block, texts))
				}
				_ => {}
			}
		}
		let key = |key| egui::Event::Key {
			key,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: egui::Modifiers::NONE,
		};
		for (width, dark) in [(220.0, false), (700.0, true)] {
			let parsed = Formatted::parse(
				"Visible ||secret <@42> <#43> [hidden link](https://hidden.example) <:wave:9001>|| end",
			);
			let ctx = egui::Context::default();
			ctx.set_visuals(if dark {
				egui::Visuals::dark()
			} else {
				egui::Visuals::light()
			});
			let mut images = crate::avatars::Avatars::default();
			let mut opening = None;
			let mut profile = crate::profiles::ProfileSession::default();
			let mut channel = None;
			let mut mask = 0;
			let mut render = |mask: &mut u32, events| {
				let mut block = egui::Color32::TRANSPARENT;
				let mut output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(width, 500.0),
						)),
						events,
						..Default::default()
					},
					|ui| {
						block = crate::design::palette(ui).muted.gamma_multiply(0.55);
						let mut surface = crate::select::Surface::new(ui, "body");
						parsed.show_references(
							ui,
							&mut opening,
							&[],
							None,
							&mut profile,
							(&[], &mut channel, &[], &[]),
							(&mut images, false, mask),
							&mut surface,
							crate::design::MessageCardSurface::Opaque,
						);
						surface.finish(ui);
					},
				);
				assert!(output.platform_output.commands.is_empty());
				assert!(opening.is_none() && profile.open_user().is_none() && channel.is_none());
				let requests = images.take_requests();
				if *mask == 0 {
					assert!(requests.is_empty());
				}
				let mut texts = Vec::new();
				for shape in &output.shapes {
					collect(&shape.shape, block, &mut texts);
				}
				output.textures_delta.clear();
				output.drop_without_applying_deltas();
				texts
			};
			render(&mut mask, vec![]);
			let texts = render(&mut mask, vec![]);
			assert_eq!(
				texts
					.iter()
					.filter(|(text, _)| text == "Reveal spoiler")
					.count(),
				1
			);
			assert!(texts.iter().any(|(text, _)| text.contains("Visible")));
			assert!(!texts.iter().any(|(text, _)| text.contains("secret")
				|| text.contains("hidden")
				|| text.contains("9001")
				|| text.contains("42")));
			render(&mut mask, vec![key(egui::Key::Tab)]);
			render(&mut mask, vec![key(egui::Key::Enter)]);
			assert_eq!(mask, 1);
			let texts = render(&mut mask, vec![]);
			assert!(texts.iter().any(|(text, _)| text.contains("secret")));
			mask = 0;
			let texts = render(&mut mask, vec![]);
			assert!(!texts.iter().any(|(text, _)| text.contains("secret")));
			let pos = texts
				.iter()
				.find(|(text, _)| text == "Reveal spoiler")
				.unwrap()
				.1
				.center();
			render(
				&mut mask,
				vec![
					egui::Event::PointerMoved(pos),
					egui::Event::PointerButton {
						pos,
						button: egui::PointerButton::Primary,
						pressed: true,
						modifiers: egui::Modifiers::NONE,
					},
				],
			);
			render(
				&mut mask,
				vec![egui::Event::PointerButton {
					pos,
					button: egui::PointerButton::Primary,
					pressed: false,
					modifiers: egui::Modifiers::NONE,
				}],
			);
			assert_eq!(mask, 1);
		}
	}

	#[test]
	fn selecting_across_a_concealed_region_cannot_copy_its_text() {
		let ctx = egui::Context::default();
		let parsed = Formatted::parse("A ||private spoiler|| Z");
		let mut images = crate::avatars::Avatars::default();
		let mut mask = 0;
		let mut clock = 0.0;
		let mut run = |events| {
			clock += 1.0;
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(700.0, 200.0),
					)),
					events,
					time: Some(clock),
					..Default::default()
				},
				|ui| {
					let mut surface = crate::select::Surface::new(ui, "body");
					let mut profile = crate::profiles::ProfileSession::default();
					parsed.show_references(
						ui,
						&mut None,
						&[],
						None,
						&mut profile,
						(&[], &mut None, &[], &[]),
						(&mut images, false, &mut mask),
						&mut surface,
						crate::design::MessageCardSurface::Opaque,
					);
					surface.finish(ui);
				},
			)
		};
		run(vec![]).drop_without_applying_deltas();
		let output = run(vec![]);
		let text_rect = |prefix: &str| {
			output
				.shapes
				.iter()
				.find_map(|shape| {
					if let egui::Shape::Text(text) = &shape.shape
						&& text.galley.text().starts_with(prefix)
					{
						Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
					} else {
						None
					}
				})
				.expect("visible selectable text")
		};
		let start = text_rect("A ").left_top() + egui::vec2(0.0, 5.0);
		let end = text_rect(" Z").right_top() + egui::vec2(0.0, 5.0);
		output.drop_without_applying_deltas();
		for events in [
			vec![
				egui::Event::PointerMoved(start),
				egui::Event::PointerButton {
					pos: start,
					button: egui::PointerButton::Primary,
					pressed: true,
					modifiers: egui::Modifiers::NONE,
				},
			],
			vec![egui::Event::PointerMoved(end)],
			vec![egui::Event::PointerButton {
				pos: end,
				button: egui::PointerButton::Primary,
				pressed: false,
				modifiers: egui::Modifiers::NONE,
			}],
		] {
			run(events).drop_without_applying_deltas();
		}
		let output = run(vec![egui::Event::Copy]);
		let copied = output
			.platform_output
			.commands
			.iter()
			.find_map(|command| match command {
				egui::OutputCommand::CopyText(text) => Some(text.as_str()),
				_ => None,
			})
			.expect("selected visible text");
		assert!(
			copied.contains('A') && copied.contains('Z') && !copied.contains("private spoiler")
		);
		output.drop_without_applying_deltas();
		assert_eq!(mask, 0);
	}

	#[test]
	fn channel_references_keep_literals_bounded_and_offer_missing_channels() {
		let parsed = Formatted::parse(
			"**<#42>** `<#43>` \\<#44> &lt;#45&gt; [<#46>](https://example.com) <#0>\n\n```\n<#47>\n```",
		);
		assert_eq!(
			parsed
				.spans
				.iter()
				.filter_map(|(_, style)| style.channel)
				.collect::<Vec<_>>(),
			vec![Id(42)]
		);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(_, style)| style.channel == Some(Id(42)) && style.strong)
		);
		for source in ["&lt;#42&gt; <#42>", "&#60;#42&#62; <#42>", "\\<#42> <#42>"] {
			let parsed = Formatted::parse(source);
			assert_eq!(
				parsed
					.spans
					.iter()
					.take_while(|(_, style)| style.channel.is_none())
					.map(|(text, _)| text.as_str())
					.collect::<String>(),
				"<#42> "
			);
			assert_eq!(
				parsed
					.spans
					.iter()
					.filter_map(|(_, style)| style.channel)
					.collect::<Vec<_>>(),
				vec![Id(42)]
			);
		}
		let bounded = Formatted::parse(&"<#42> <@43> ".repeat(60));
		assert_eq!(bounded.mention_count, model::MAX_MENTIONS);
		assert!(bounded.limited);
		assert_eq!(
			bounded
				.spans
				.iter()
				.filter(|(_, style)| style.mention.is_some() || style.channel.is_some())
				.count(),
			model::MAX_MENTIONS
		);
		let channels: Vec<_> = [
			(1, 2, Some(Id(9))),
			(2, 4, Some(Id(9))),
			(3, 1, None),
			(4, 0, Some(Id(9))),
		]
		.into_iter()
		.map(|(id, kind, guild)| model::Channel {
			user_limit: None,
			bitrate: None,
			topic: None,
			slowmode: 0,
			id: Id(id),
			kind,
			guild,
			name: "synthetic-text".into(),
			last_message: None,
			parent_id: None,
			position: 0,
			recipients: vec![],
			member_list_id: None,
			tags: None,
			message_count: None,
			icon: None,
			owner: None,
		})
		.collect();
		for id in [1, 2, 3, 4, 5] {
			let parsed = Formatted::parse(&format!("<#{}>", id));
			let ctx = egui::Context::default();
			let mut opening = None;
			let mut profile = crate::profiles::ProfileSession::default();
			let mut channel = None;
			let mut revealed = u32::MAX;
			for key in [egui::Key::Tab, egui::Key::Enter] {
				let mut output = ctx.run_ui(
					egui::RawInput {
						events: vec![egui::Event::Key {
							key,
							physical_key: None,
							pressed: true,
							repeat: false,
							modifiers: egui::Modifiers::NONE,
						}],
						..Default::default()
					},
					|ui| {
						let mut surface = crate::select::Surface::new(ui, "body");
						parsed.show_references(
							ui,
							&mut opening,
							&[],
							None,
							&mut profile,
							(&channels, &mut channel, &[], &[]),
							(&mut crate::avatars::Avatars::default(), true, &mut revealed),
							&mut surface,
							crate::design::MessageCardSurface::Opaque,
						);
						surface.finish(ui);
					},
				);
				assert!(output.platform_output.commands.is_empty());
				output.textures_delta.clear();
			}
			assert_eq!(channel, matches!(id, 4 | 5).then_some(Id(id)));
			assert!(opening.is_none() && profile.open_user().is_none());
		}
	}

	fn reference_text_shapes<'a>(
		shape: &'a egui::Shape,
		texts: &mut Vec<&'a egui::epaint::TextShape>,
	) {
		match shape {
			egui::Shape::Text(text) => texts.push(text),
			egui::Shape::Vec(shapes) => {
				for shape in shapes {
					reference_text_shapes(shape, texts);
				}
			}
			_ => {}
		}
	}

	#[test]
	fn reference_pills_wrap_and_activate_one_destination_with_keyboard_or_pointer() {
		let mut state = test_support::demo_state();
		let mut other = state.guilds[0].clone();
		other.id = Id(99);
		other.name = "Other synthetic server".into();
		state.guilds.push(other);
		let source = crate::mentions::MentionSource {
			state: &state,
			channel: Id(20),
		};
		for (raw, label, painted, selected) in [
			("<#20>", "#getting-started", "getting-started", Some(Id(20))),
			(
				"<#28>",
				"Thread: Introductions thread",
				"Introductions thread",
				Some(Id(28)),
			),
			("<#26>", "Forum: ideas", "ideas", Some(Id(26))),
			(
				"<#42>",
				"Post: Different model weights for differently powerful phones",
				"Different model weights for differently powerful phones",
				Some(Id(42)),
			),
			(
				"https://discord.com/channels/10/20/100",
				"#getting-started > message",
				"getting-started",
				None,
			),
			(
				"https://discord.com/channels/10/28/100",
				"Thread: Introductions thread > message",
				"Introductions thread",
				None,
			),
			(
				"https://discord.com/channels/10/26/100",
				"Forum: ideas > message",
				"ideas",
				None,
			),
			(
				"https://discord.com/channels/10/42/100",
				"Forum: ideas > Different model weights for differently powerful phones",
				"Different model weights for differently powerful phones",
				None,
			),
			(
				"https://discord.com/channels/99/777/100",
				"Other synthetic server > message",
				"Other synthetic server",
				None,
			),
			(
				"https://discord.com/channels/10/777/100",
				"#unknown-channel > message",
				"unknown-channel",
				None,
			),
			(
				"[a custom link label](https://discord.com/channels/10/20/100)",
				"a custom link label",
				"a custom link label",
				None,
			),
		] {
			for (width, dark) in [(120.0, false), (480.0, true)] {
				let ctx = egui::Context::default();
				crate::icons::install(&ctx);
				ctx.enable_accesskit();
				ctx.set_visuals(if dark {
					egui::Visuals::dark()
				} else {
					egui::Visuals::light()
				});
				let parsed = Formatted::parse(&format!("{raw} [next](https://example.com/next)"));
				let target = selected.is_none().then(|| parsed.links[0].clone());
				let mut images = crate::avatars::Avatars::default();
				let mut opening = None;
				let mut channel = None;
				let mut profile = crate::profiles::ProfileSession::default();
				let mut revealed = u32::MAX;
				let mut frame = |events| {
					let output = ctx.run_ui(
						egui::RawInput {
							screen_rect: Some(egui::Rect::from_min_size(
								egui::Pos2::ZERO,
								egui::vec2(width, 500.0),
							)),
							events,
							..Default::default()
						},
						|ui| {
							let mut surface =
								crate::select::Surface::new(ui, "reference-navigation");
							parsed.show_references(
								ui,
								&mut opening,
								&[],
								Some(&source),
								&mut profile,
								(&state.channels, &mut channel, &state.guilds, &[]),
								(&mut images, true, &mut revealed),
								&mut surface,
								crate::design::MessageCardSurface::Opaque,
							);
							surface.finish(ui);
						},
					);
					assert!(
						output
							.platform_output
							.commands
							.iter()
							.all(|command| matches!(
								command,
								egui::OutputCommand::TextSelectionSettled(_)
							)),
						"{raw}: navigation stays in the application: {:?}",
						output.platform_output.commands
					);
					(output, opening.take(), channel.take())
				};
				frame(vec![]).0.drop_without_applying_deltas();
				let (output, opening, channel) = frame(vec![]);
				assert!(opening.is_none() && channel.is_none());
				assert_eq!(
					output
						.platform_output
						.accesskit_update
						.as_ref()
						.unwrap()
						.nodes
						.iter()
						.filter(|(_, node)| node.label() == Some(label))
						.count(),
					1,
					"{raw}"
				);
				let mut texts = Vec::new();
				for shape in &output.shapes {
					reference_text_shapes(&shape.shape, &mut texts);
				}
				let text = texts
					.iter()
					.find(|text| text.galley.text().contains(painted))
					.expect(painted);
				if width == 120.0 && painted.len() > 30 {
					assert!(text.galley.rows.len() > 1, "long destination must wrap");
				}
				for text in &texts {
					let rect = text.galley.rect.translate(text.pos.to_vec2());
					assert!(
						rect.left() >= -0.5 && rect.right() <= width + 0.5,
						"{raw}: {rect:?}"
					);
				}
				// The URL may only back an invisible selection slot, never painted glyphs.
				assert!(
					!texts.iter().any(|text| {
						text.galley.text().contains("https://discord.com")
							&& text
								.galley
								.rows
								.iter()
								.any(|row| !row.visuals.mesh.is_empty())
					}),
					"{raw}"
				);
				let points: Vec<_> = text
					.galley
					.rows
					.iter()
					.map(|row| {
						row.rect_without_leading_space()
							.translate(text.pos.to_vec2())
							.center()
					})
					.collect();
				output.drop_without_applying_deltas();
				let key = |key| {
					vec![egui::Event::Key {
						key,
						physical_key: None,
						pressed: true,
						repeat: false,
						modifiers: egui::Modifiers::NONE,
					}]
				};
				let mut activate = |events| {
					let (output, opening, channel) = frame(events);
					output.drop_without_applying_deltas();
					(opening, channel)
				};
				assert_eq!(activate(key(egui::Key::Tab)), (None, None));
				assert_eq!(
					activate(key(egui::Key::Enter)),
					(target.clone(), selected),
					"{raw}"
				);
				assert_eq!(activate(vec![]), (None, None));
				// A wrapped pill, including its icon and message suffix, is one tab stop.
				assert_eq!(activate(key(egui::Key::Tab)), (None, None));
				assert_eq!(
					activate(key(egui::Key::Enter)),
					(Some("https://example.com/next".into()), None)
				);
				for point in points {
					for pressed in [true, false] {
						assert_eq!(
							activate(vec![
								egui::Event::PointerMoved(point),
								egui::Event::PointerButton {
									pos: point,
									button: egui::PointerButton::Primary,
									pressed,
									modifiers: egui::Modifiers::NONE,
								}
							]),
							if pressed {
								(None, None)
							} else {
								(target.clone(), selected)
							},
							"{raw}"
						);
					}
				}
			}
		}
	}

	#[test]
	fn concealed_reference_pills_hide_destination_labels_and_guild_artwork_requests() {
		let mut state = test_support::demo_state();
		let mut other = state.guilds[0].clone();
		other.id = Id(99);
		other.name = "Hidden synthetic server".into();
		state.guilds.push(other);
		let source = crate::mentions::MentionSource {
			state: &state,
			channel: Id(20),
		};
		let parsed =
			Formatted::parse("before ||<#27> https://discord.com/channels/99/777/100|| after");
		let ctx = egui::Context::default();
		crate::icons::install(&ctx);
		ctx.enable_accesskit();
		let mut images = crate::avatars::Avatars::default();
		for revealed in [false, true] {
			let mut opening = None;
			let mut channel = None;
			let output = ctx.run_ui(Default::default(), |ui| {
				let mut surface = crate::select::Surface::new(ui, "concealed-references");
				parsed.show_references(
					ui,
					&mut opening,
					&[],
					Some(&source),
					&mut crate::profiles::ProfileSession::default(),
					(&state.channels, &mut channel, &state.guilds, &[]),
					(&mut images, false, &mut u32::from(revealed)),
					&mut surface,
					crate::design::MessageCardSurface::Opaque,
				);
				surface.finish(ui);
			});
			assert!(
				opening.is_none()
					&& channel.is_none()
					&& output.platform_output.commands.is_empty()
			);
			let mut texts = Vec::new();
			for shape in &output.shapes {
				reference_text_shapes(&shape.shape, &mut texts);
			}
			let labels: Vec<_> = output
				.platform_output
				.accesskit_update
				.as_ref()
				.unwrap()
				.nodes
				.iter()
				.filter_map(|(_, node)| node.label().or_else(|| node.value()))
				.collect();
			for name in ["A synthetic forum post", "Hidden synthetic server"] {
				assert_eq!(
					texts.iter().any(|text| text.galley.text().contains(name)),
					revealed,
					"{name}"
				);
				assert_eq!(
					labels.iter().any(|label| label.contains(name)),
					revealed,
					"{name}"
				);
			}
			assert_eq!(images.take_requests().len(), usize::from(revealed));
			output.drop_without_applying_deltas();
		}
	}

	#[test]
	fn pill_metadata_fingerprints_cover_every_rendered_source_byte() {
		let tail = "<#28> https://discord.com/channels/10/27/501";
		for (prefix, rendered) in [
			("x".repeat(MAX_INPUT - tail.len()), true),
			("x".repeat(MAX_INPUT), false),
			(format!("{}é", "x".repeat(MAX_INPUT - 1)), false),
		] {
			let state = test_support::demo_state();
			let mut message = test_support::message(600, Id(20));
			message.content = format!("{prefix}{tail}");
			let parsed = Formatted::parse(&message.content);
			assert_eq!(
				parsed
					.spans
					.iter()
					.any(|(_, style)| style.channel == Some(Id(28))),
				rendered
			);
			assert_eq!(!parsed.links.is_empty(), rendered);
			let before = crate::mentions::presentation_fingerprint(&state, &message);
			state.invalidate_navigation();
			assert_eq!(
				crate::mentions::presentation_fingerprint(&state, &message) != before,
				rendered
			);
		}
	}

	#[test]
	fn fenced_blocks_record_language_and_discord_fence_shapes() {
		let parsed = Formatted::parse("intro\n```js\nconst a = 1;\n```\nafter");
		assert_eq!(parsed.blocks.len(), 1);
		assert_eq!(
			parsed.blocks[0].language,
			Some(crate::highlight::Language::JavaScript)
		);
		assert_eq!(parsed.blocks[0].code, "const a = 1;");
		assert!(!parsed.blocks[0].segments.is_empty());
		let block_spans: Vec<&str> = parsed
			.spans
			.iter()
			.filter(|(_, style)| style.block == Some(0))
			.map(|(text, _)| text.as_str())
			.collect();
		assert_eq!(block_spans.concat(), "const a = 1;\n");
		assert!(
			parsed
				.spans
				.iter()
				.any(|(t, s)| t == "after" && s.block.is_none() && !s.code)
		);

		// Closing fence at the end of the last content line, then text on the fence line.
		let parsed = Formatted::parse("```py\nprint(1)``` trailing");
		assert_eq!(parsed.blocks.len(), 1);
		assert_eq!(parsed.blocks[0].code, "print(1)");
		assert_eq!(
			parsed.blocks[0].language,
			Some(crate::highlight::Language::Python)
		);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(t, s)| t.contains("trailing") && s.block.is_none())
		);

		// One-line triple backticks are a block without a language; unknown tags keep their name.
		let parsed = Formatted::parse("```echo hi``` and `inline`");
		assert_eq!(parsed.blocks.len(), 1);
		assert_eq!(parsed.blocks[0].code, "echo hi");
		assert!(parsed.blocks[0].language.is_none() && parsed.blocks[0].tag.is_empty());
		assert!(
			parsed
				.spans
				.iter()
				.any(|(t, s)| t == "inline" && s.code && s.block.is_none())
		);
		let parsed = Formatted::parse("```elixir\nIO.puts 1\n```");
		assert_eq!(parsed.blocks[0].tag, "elixir");
		assert!(parsed.blocks[0].language.is_none());
		assert_eq!(parsed.blocks[0].segments, Vec::new());

		// Discord has no indented code blocks and bounds the block count.
		let parsed = Formatted::parse("text\n\n    not code");
		assert!(parsed.blocks.is_empty());
		assert!(parsed.spans.iter().all(|(_, style)| !style.code));
		let many = "```\nx\n```\n".repeat(MAX_BLOCKS + 4);
		let parsed = Formatted::parse(&many);
		assert!(parsed.blocks.len() <= MAX_BLOCKS);
	}
	#[test]
	fn ansi_fences_keep_raw_copy_but_strip_controls_from_message_and_preview() {
		let raw = "\x1b[0;33;1m[12:34:56] \x1b[0;36;1mWorker pool\x1b[0m \x1b[0;32;1mINFO\x1b[0m\n**literal** ||spoiler|| UTF-8 café";
		let source =
			format!("**before**\n```ansi\n{raw}\n```\n**after**\n```text\n\x1b[31mliteral\n```");
		let parsed = Formatted::parse(&source);
		assert_eq!(parsed.blocks.len(), 2);
		let block = &parsed.blocks[0];
		assert_eq!(block.code, raw); // source for the explicit copy button
		let display = "[12:34:56] Worker pool INFO\n**literal** ||spoiler|| UTF-8 café";
		assert_eq!(block.display.as_deref(), Some(display));
		let runs = block.ansi.as_ref().unwrap();
		assert!(runs.len() > 2);
		assert!(runs[0].style.bold && runs[0].style.foreground.is_some());
		let text: String = parsed
			.spans
			.iter()
			.filter(|(_, style)| style.block == Some(0))
			.map(|(text, _)| text.as_str())
			.collect();
		assert_eq!(text, format!("{display}\n"));
		assert!(
			parsed
				.spans
				.iter()
				.any(|(text, style)| text == "before" && style.strong)
		);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(text, style)| text == "after" && style.strong)
		);
		assert!(!parsed.spoilers); // spoilers are literal inside code fences
		assert!(parsed.blocks[1].ansi.is_none());
		assert_eq!(parsed.blocks[1].code, "\x1b[31mliteral");
		assert!(
			Formatted::parse("```an!si\n\x1b[31mx\n```").blocks[0]
				.ansi
				.is_none()
		);
	}

	#[test]
	fn ansi_fences_past_block_budget_are_sanitized_without_allocating_blocks() {
		let mut source = "```\nx\n```\n".repeat(MAX_BLOCKS);
		source.push_str("```AnSi\n\x1b[31mred\x1b[0m\n\x1b]8;;https://example.test\x07link\x1b]8;;\x1b\\\n```\n```text\n\x1b[31mliteral\n```\n");
		let parsed = Formatted::parse(&source);
		assert_eq!(parsed.blocks.len(), MAX_BLOCKS);
		let fallback: String = parsed
			.spans
			.iter()
			.filter(|(_, style)| style.code && style.block.is_none())
			.map(|(text, _)| text.as_str())
			.collect();
		assert!(fallback.contains("red\nlink"));
		assert!(!fallback.contains("https://example.test"));
		assert!(!fallback.contains("\x1b[31mred"));
		assert!(fallback.contains("\x1b[31mliteral"));
	}

	#[test]
	fn ansi_fences_in_the_parser_limit_fallback_are_sanitized() {
		let source = concat!(
			"```AnSi\n\x1b[31mred\x1b[0m\x1b]8;;https://example.test\x07link\n```\n",
			"```text\n\x1b[31mliteral\n```\n",
			"    ~~~ansi\n    \x1b[91mindented\n    ~~~\n",
			"> ~~~ansi\n> \x1b[32mgreen\x1b[0m\n> ~~~\n",
			"- ```ansi\n  \x1b[34mblue\x1b[0m\n  ```\n",
			">~~~text\n~~~ansi\n\x1b[35mmagenta\x1b[0m\n~~~\n",
			"> ~~~text\n> sample\n\n```ansi\n\x1b[33myellow\x1b[0m\n```\n",
			"> ~~~ansi\n> \x1b[36mcyan\x1b[0m\n\n~~~text\n\x1b[32mliteralquoted\n~~~\n",
			"- ~~~ansi\n\t\x1b[91mredtab\x1b[0m\n\t~~~\n",
			"- item\n  ~~~ansi\n  \x1b[92mlistred\x1b[0m\n\n~~~text\n\x1b[93mlistordinary\n~~~\n",
			"> - item\n> \n>     ~~~ansi\n>     \x1b[95mquotedlist\x1b[0m\n>     ~~~\n",
			"~~~text\n    ~~~\n~~~ansi\n\x1b[94mnotansi\n~~~\n",
			"10. > ~~~ansi\n    > \x1b[37mredheavy\x1b[0m\n    > ~~~\n",
			"- - ~~~ansi\n\t\x1b[96mnestedtab\x1b[0m\n\t~~~\n",
			"<pre>\n~~~ansi\n\x1b[90mhtml\n~~~\n</pre>\n\n~~~ansi\n\x1b[97mrealhtml\x1b[0m\n~~~\n",
			"~~~ansi\n\x1b[98mcrred\x1b[0m\n~~~\rprose\n~~~text\n\x1b[99mcrliteral\n~~~\n",
			"~~~ansi\nalpha\rbeta\r~~~\n",
		);
		let text = sanitize_fenced_ansi(source);
		for clean in [
			"redlink",
			"green",
			"blue",
			"magenta",
			"yellow",
			"cyan",
			"literalquoted",
			"redtab",
			"listred",
			"quotedlist",
			"redheavy",
			"nestedtab",
			"realhtml",
			"crred",
			"prose",
		] {
			assert!(text.contains(clean), "missing {clean:?}");
		}
		for escape in [
			"\x1b[31mred",
			"https://example.test",
			"\x1b[32mgreen",
			"\x1b[34mblue",
			"\x1b[35mmagenta",
			"\x1b[33myellow",
			"\x1b[36mcyan",
			"\x1b[91mredtab",
			"\x1b[92mlistred",
			"\x1b[95mquotedlist",
			"\x1b[37mredheavy",
			"\x1b[98mcrred",
			"\x1b[96mnestedtab",
			"\x1b[97mrealhtml",
		] {
			assert!(!text.contains(escape), "unexpected {escape:?}");
		}
		for verbatim in [
			"```text\n\x1b[31mliteral\n```",
			"    ~~~ansi\n    \x1b[91mindented\n    ~~~",
			"~~~text\n    ~~~\n~~~ansi\n\x1b[94mnotansi\n~~~",
			"<pre>\n~~~ansi\n\x1b[90mhtml\n~~~\n</pre>",
			"~~~text\n\x1b[99mcrliteral\n~~~",
		] {
			assert!(text.contains(verbatim), "changed {verbatim:?}");
		}
		assert!(text.contains("~~~ansi\nalpha\nbeta\n~~~"));
		assert!(!text.contains("alphabeta"));
		assert!(
			text.contains("</pre>\n\n~~~ansi\nrealhtml\n~~~"),
			"real fence after HTML was sanitized"
		);

		// Non-fence lookalikes keep their bytes, with bodies indented to match
		// the suspected list container so an incorrectly opened fence cannot
		// end before them.
		for verbatim in [
			"1234567890. ~~~ansi\n            \x1b[66mbignum\n            ~~~",
			"-     ~~~ansi\n      \x1b[67mwide\n      ~~~",
			">     > ~~~ansi\n> > \x1b[68mnestedquote\n> > ~~~",
			"paragraph\n2. ~~~ansi\n   \x1b[69minterrupt\n   ~~~",
		] {
			assert_eq!(sanitize_fenced_ansi(verbatim), verbatim);
		}
		assert_eq!(
			sanitize_fenced_ansi("paragraph\n\n2. ~~~ansi\n   \x1b[31mred\n   ~~~\n"),
			"paragraph\n\n2. ~~~ansi\n   red\n   ~~~\n"
		);
		// A list's container order is indentation before quote: leaving the
		// list ends the quoted ANSI fence, so the next ordinary fence is verbatim.
		let containers = sanitize_fenced_ansi(
			"- > item\n  > ~~~ansi\n  > \x1b[31mred\n> ~~~text\n> \x1b[32mliteral\n> ~~~\n",
		);
		assert!(containers.contains("  > red\n"));
		assert!(!containers.contains("\x1b[31mred"));
		assert!(containers.contains("> \x1b[32mliteral"));

		// HTML blocks after an event-heavy prefix still stay verbatim.
		let source = format!(
			"{}\n\n<pre>\n~~~ansi\n\x1b[31mliteral\n~~~\n</pre>\n\n~~~ansi\n\x1b[32mreal\n~~~\n",
			"*x* ".repeat(MAX_EVENTS)
		);
		let parsed = Formatted::parse(&source);
		assert!(parsed.limited && parsed.blocks.is_empty());
		let text: String = parsed.spans.iter().map(|(text, _)| text.as_str()).collect();
		assert!(text.contains("<pre>\n~~~ansi\n\x1b[31mliteral\n~~~\n</pre>"));
		assert!(text.contains("~~~ansi\nreal\n~~~"));
		assert!(!text.contains("\x1b[32mreal"));
	}

	#[test]
	fn ansi_control_only_fence_retains_the_copy_button() {
		let parsed = Formatted::parse("```ansi\n\x1b[31m\n```");
		let quoted = Formatted::parse("> ```ansi\n> \x1b[31m\n> ```");
		for parsed in [&parsed, &quoted] {
			assert_eq!(parsed.blocks[0].code, "\x1b[31m");
			assert_eq!(parsed.blocks[0].display.as_deref(), Some(""));
			let ctx = egui::Context::default();
			crate::icons::install(&ctx);
			ctx.enable_accesskit();
			let output = ctx.run_ui(Default::default(), |ui| {
				parsed.show(ui, &mut None);
			});
			let copy_label = crate::i18n::translate("markdown-copy-code");
			let has_copy = output
				.platform_output
				.accesskit_update
				.as_ref()
				.unwrap()
				.nodes
				.iter()
				.any(|(_, node)| {
					node.role() == egui::accesskit::Role::Button
						&& node.label() == Some(copy_label.as_str())
				});
			output.drop_without_applying_deltas();
			assert!(
				has_copy,
				"the sanitized empty code block still exposes Copy code"
			);
		}
	}

	#[test]
	fn ansi_code_widget_paints_styled_monospace_runs_and_accessible_plain_text() {
		let content = "```ansi\n\x1b[1;3;4;9;31;48;2;10;20;30mBold\x1b[0m plain\n```";
		let parsed = Formatted::parse(content);
		for dark in [true, false] {
			let ctx = egui::Context::default();
			crate::fonts::install(&ctx);
			crate::icons::install(&ctx);
			ctx.set_visuals(if dark {
				egui::Visuals::dark()
			} else {
				egui::Visuals::light()
			});
			ctx.enable_accesskit();
			let output = ctx.run_ui(Default::default(), |ui| {
				parsed.show(ui, &mut None);
				let normal = FontId::monospace(14.0);
				let bold = FontId::new(14.0, crate::fonts::ansi_bold_family(ui.ctx()));
				assert_ne!(normal.family, bold.family);
				ui.fonts_mut(|fonts| {
					for glyph in ['A', 'i', 'é', '0'] {
						assert_eq!(
							fonts.glyph_width(&normal, glyph),
							fonts.glyph_width(&bold, glyph)
						);
					}
				});
			});
			let mut texts = Vec::new();
			for shape in &output.shapes {
				reference_text_shapes(&shape.shape, &mut texts);
			}
			let code = texts
				.iter()
				.find(|text| text.galley.text() == "Bold plain")
				.expect("rendered ANSI code");
			let sections = &code.galley.job.sections;
			assert_eq!(sections.len(), 2);
			let styled = &sections[0].format;
			let plain = &sections[1].format;
			assert_ne!(styled.font_id.family, plain.font_id.family);
			assert_ne!(styled.color, plain.color);
			assert_eq!(styled.background, egui::Color32::from_rgb(10, 20, 30));
			assert_eq!(plain.background, egui::Color32::TRANSPARENT);
			assert!(
				styled.italics && styled.underline.width > 0.0 && styled.strikethrough.width > 0.0
			);
			assert!(
				!plain.italics && plain.underline.width == 0.0 && plain.strikethrough.width == 0.0
			);
			let labels: Vec<_> = output
				.platform_output
				.accesskit_update
				.as_ref()
				.unwrap()
				.nodes
				.iter()
				.filter_map(|(_, node)| node.label().or_else(|| node.value()))
				.collect();
			assert!(labels.iter().any(|label| label.contains("Bold plain")));
			assert!(labels.iter().all(|label| !label.contains('\x1b')));
			output.drop_without_applying_deltas();
		}
	}

	#[test]
	fn dragging_out_of_a_code_block_leaves_the_text_above_it_unselected() {
		let ctx = egui::Context::default();
		crate::icons::install(&ctx);
		let parsed = Formatted::parse("before the block\n```\nalpha\nbravo\n```\nafter the block");
		let frame = |events| {
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(420.0, 300.0),
					)),
					events,
					..Default::default()
				},
				|ui| parsed.show(ui, &mut None),
			)
		};
		let press = |pos, pressed| {
			vec![
				egui::Event::PointerMoved(pos),
				egui::Event::PointerButton {
					pos,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: egui::Modifiers::NONE,
				},
			]
		};
		// Locate the painted galleys, so the drag uses real glyph positions.
		let mut code = None;
		let mut after = None;
		for _ in 0..2 {
			let output = frame(Vec::new());
			let mut shapes = Vec::new();
			fn walk<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::Shape>) {
				match shape {
					egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
					other => out.push(other),
				}
			}
			output
				.shapes
				.iter()
				.for_each(|s| walk(&s.shape, &mut shapes));
			let galley = |wanted: &str| {
				shapes.iter().find_map(|shape| match shape {
					egui::Shape::Text(text) if text.galley.text() == wanted => {
						Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
					}
					_ => None,
				})
			};
			code = galley("alpha\nbravo");
			after = galley("after the block");
			output.drop_without_applying_deltas();
		}
		let code = code.expect("painted code galley");
		let after = after.expect("painted trailing paragraph");
		// Out of the block's last line and into the paragraph under it: the paragraph above
		// the block is registered with the rest of the body, and must stay unselected.
		let from = egui::pos2(code.left() + 1.0, code.bottom() - 2.0);
		let to = egui::pos2(after.right() - 1.0, after.center().y);
		let mut copied = String::new();
		for events in [
			press(from, true),
			vec![egui::Event::PointerMoved(to)],
			press(to, false),
			vec![egui::Event::Copy],
		] {
			let output = frame(events);
			if let Some(text) =
				output
					.platform_output
					.commands
					.iter()
					.find_map(|command| match command {
						egui::OutputCommand::CopyText(text) => Some(text.clone()),
						_ => None,
					}) {
				copied = text;
			}
			output.drop_without_applying_deltas();
		}
		assert_eq!(copied, "bravo\n\nafter the block");
	}
	#[test]
	fn mass_mentions_render_as_pills_only_for_exact_plain_tokens() {
		let parsed = Formatted::parse("@everyone @here `@everyone` @everyone_else \\@here");
		assert_eq!(
			parsed
				.spans
				.iter()
				.filter(|(_, style)| style.mass_mention)
				.map(|(text, _)| text.as_str())
				.collect::<Vec<_>>(),
			["@everyone", "@here"]
		);
		let ctx = egui::Context::default();
		let output = ctx.run_ui(Default::default(), |ui| parsed.show(ui, &mut None));
		let colors = crate::design::palette_for(&ctx);
		let pills = output
			.shapes
			.iter()
			.filter(|shape| match &shape.shape {
				egui::Shape::Text(text) => {
					["@everyone", "@here"].contains(&text.galley.text())
						&& text.fallback_color == colors.mention_text
				}
				_ => false,
			})
			.count();
		let backgrounds = output
			.shapes
			.iter()
			.filter(
				|shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == colors.mention_bg),
			)
			.count();
		assert_eq!((pills, backgrounds), (2, 2));
		output.drop_without_applying_deltas();
	}

	#[test]
	fn user_mention_color_needs_an_enabled_tweak_and_same_scope_membership() {
		use model::{Freshness, Member, MemberList, MemberSlot, permissions as p};

		let mut state = test_support::demo_state();
		let channel = Id(20);
		let guild = Id(10);
		let person = test_support::message(600, channel).author;
		let id = person.id;
		let color = 0x44_aa_88;
		state.permissions.guilds.insert(
			guild,
			p::Guild {
				id: guild,
				owner: None,
				member: None,
				roles: Some(vec![p::Role {
					id: Id(1000),
					bits: 0,
					name: "Fixture role".into(),
					color,
					secondary_color: None,
					tertiary_color: None,
					position: 1,
					hoist: false,
					managed: false,
				}]),
			},
		);
		state.members = Some(MemberList {
			guild: Some(guild),
			channel,
			request: 1,
			start: 0,
			slots: vec![Some(MemberSlot::Person(Member {
				user: person,
				roles: vec![Id(1000)],
				nick: None,
				status: None,
				custom_status: None,
				activities: Vec::new(),
				clients: Default::default(),
			}))],
			total: 1,
			lazy: false,
			freshness: Freshness::Fresh,
			groups: Vec::new(),
			ranges: Vec::new(),
		});
		let ctx = egui::Context::default();
		let source = crate::mentions::MentionSource {
			state: &state,
			channel,
		};
		for enabled in [false, true] {
			let tweaks = enabled.then_some(extensions::InterfaceTweak::UserMentionRoleColors);
			crate::interface_tweaks::publish(
				&ctx,
				&std::sync::Arc::new(tweaks.into_iter().collect()),
			);
			let output = ctx.run_ui(Default::default(), |ui| {
				let fallback = mention_colors(ui, None);
				let colored = mention_colors(ui, Some(color));
				assert_ne!(colored, fallback);
				assert_eq!(
					user_mention_colors(ui, Some(&source), id),
					if enabled { colored } else { fallback }
				);
				assert_eq!(user_mention_colors(ui, None, id), fallback);
				assert_eq!(
					user_mention_colors(ui, Some(&source), Id(u64::MAX)),
					fallback
				);
			});
			output.drop_without_applying_deltas();
		}
		// The signed-in person's current assignment wins over their older member-list row.
		state.user.as_mut().unwrap().id = id;
		state.permissions.guilds.get_mut(&guild).unwrap().member = Some(p::Member {
			roles: Vec::new(),
			timeout_until: None,
		});
		let source = crate::mentions::MentionSource {
			state: &state,
			channel,
		};
		ctx.run_ui(Default::default(), |ui| {
			assert_eq!(
				user_mention_colors(ui, Some(&source), id),
				mention_colors(ui, None),
				"a removed own role must not color mentions using the stale list"
			);
		})
		.drop_without_applying_deltas();
	}

	#[test]
	fn user_mentions_preserve_literals_and_open_native_profiles() {
		let parsed = Formatted::parse(
			"Hello **<@42>** <@!42> `<@43>` \\<@44> &lt;@45&gt; [<@46>](https://example.com) <@&47>",
		);
		assert_eq!(
			parsed
				.spans
				.iter()
				.filter_map(|(_, style)| style.mention)
				.collect::<Vec<_>>(),
			vec![Id(42), Id(42)]
		);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(_, style)| style.mention == Some(Id(42)) && style.strong)
		);
		let parsed = Formatted::parse("<@42>");
		let ctx = egui::Context::default();
		let mut profile = crate::profiles::ProfileSession::default();
		let mut opening = None;
		let users = vec![model::User {
			id: Id(42),
			name: "Synthetic Robin".into(),
			avatar: None,
			webhook: false,
			kind: Default::default(),
			discriminator: 0,
			username: None,
			primary_guild: None,
			cosmetics: None,
		}];
		for key in [egui::Key::Tab, egui::Key::Enter] {
			let mut output = ctx.run_ui(
				egui::RawInput {
					events: vec![egui::Event::Key {
						key,
						physical_key: None,
						pressed: true,
						repeat: false,
						modifiers: egui::Modifiers::NONE,
					}],
					..Default::default()
				},
				|ui| parsed.show_mentions(ui, &mut opening, &users, &mut profile),
			);
			assert!(output.platform_output.commands.is_empty());
			output.textures_delta.clear();
		}
		assert_eq!(profile.open_user().unwrap().name, "Synthetic Robin");
		assert!(opening.is_none());
	}
	#[test]
	fn bare_url_underscores_do_not_format_or_join_neighboring_links() {
		for target in [
			"https://example.com/__first__second",
			"https://example.com/___first___second",
			"http://example.com/____?q=__value__#___fragment",
			"HTTPS://EXAMPLE.COM/a__b__c",
			"https://example.com/__café__/___end",
		] {
			for source in [
				target.to_owned(),
				format!("({target})."),
				format!("https://before.test/__ {target} https://after.test/__"),
				format!("__ordinary underline__ {target} _ordinary italic_"),
			] {
				let parsed = Formatted::parse(&source);
				let text: String = parsed.spans.iter().map(|(text, _)| text.as_str()).collect();
				assert!(text.contains(target), "{source}: {text}");
				assert!(
					parsed.spans.iter().any(|(text, style)| {
						text == target && style.link.is_some() && !style.strong && !style.italic
					}),
					"URL must be one literal link: {source}"
				);
				assert!(
					parsed
						.spans
						.iter()
						.filter(|(_, style)| style.link.is_none())
						.all(|(text, style)| {
							!style.underline || text.contains("ordinary underline")
						}),
					"URL delimiters leaked formatting: {source}"
				);
			}
		}
		let source = "https://example.com/__first https://example.org/second__";
		let parsed = Formatted::parse(source);
		assert_eq!(
			parsed.links,
			[
				"https://example.com/__first",
				"https://example.org/second__"
			]
		);
		assert_eq!(
			parsed
				.spans
				.iter()
				.map(|(text, _)| text.as_str())
				.collect::<String>(),
			source
		);
		assert!(
			parsed
				.spans
				.iter()
				.all(|(_, style)| !style.underline && !style.italic)
		);
		let parsed = Formatted::parse("https://example.com/__. https://example.org/__.");
		assert_eq!(
			parsed.links,
			["https://example.com/__", "https://example.org/__"]
		);
		assert!(
			parsed
				.spans
				.iter()
				.all(|(_, style)| !style.underline && !style.italic)
		);
		let source = (0..MAX_LINKS + 8)
			.map(|id| format!("https://example.com/__{id}__ "))
			.collect::<String>();
		assert_eq!(Formatted::parse(&source).links.len(), MAX_LINKS);
	}

	#[test]
	fn bare_urls_keep_every_inline_delimiter_literal() {
		for target in [
			"https://example.com/*first*second",
			"https://example.com/**first**second",
			"https://example.com/~first~second",
			"https://example.com/~~first~~second",
			"https://example.com/?a=1&amp;b=&lt;2",
			"https://example.com/_*~mixed~*_/end",
		] {
			for source in [
				target.to_owned(),
				format!("({target})."),
				format!("https://before.test/** {target} https://after.test/~~"),
				format!("**ordinary bold** {target} ~~ordinary strike~~"),
			] {
				let parsed = Formatted::parse(&source);
				assert!(
					parsed.spans.iter().any(|(text, style)| text == target
						&& style.link.is_some()
						&& !style.strong
						&& !style.italic
						&& !style.strike
						&& !style.code),
					"URL must be one literal link: {source}"
				);
				assert!(
					parsed
						.spans
						.iter()
						.filter(|(_, style)| style.link.is_none())
						.all(|(text, style)| {
							(!style.strong || text.contains("ordinary bold"))
								&& (!style.strike || text.contains("ordinary strike"))
								&& !style.italic
								&& !style.code
						}),
					"URL delimiters leaked formatting: {source}"
				);
			}
		}
		for source in [
			"**before https://example.com/a**",
			"~~before https://example.com/a~~",
			"__before https://example.com/a__:",
			"*before https://example.com/a*'",
		] {
			let parsed = Formatted::parse(source);
			assert_eq!(parsed.links, ["https://example.com/a"], "{source}");
			assert!(
				parsed
					.spans
					.iter()
					.any(|(text, style)| text == "https://example.com/a"
						&& (style.strong || style.strike || style.underline || style.italic)),
				"{source}"
			);
		}
	}

	#[test]
	fn url_markup_protection_leaves_closers_before_trailing_punctuation() {
		let parsed = Formatted::parse("__before https://example.com/a__b__:");
		assert_eq!(parsed.links, ["https://example.com/a__b"]);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(text, style)| text == "before " && style.underline)
		);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(text, style)| text == "https://example.com/a__b"
					&& style.underline
					&& style.link.is_some())
		);
		let parsed = Formatted::parse("https://example.com/a__b__: https://example.org/__c");
		assert_eq!(
			parsed
				.spans
				.iter()
				.map(|(text, _)| text.as_str())
				.collect::<String>(),
			"https://example.com/a__b__: https://example.org/__c"
		);
		assert!(
			parsed
				.spans
				.iter()
				.all(|(_, style)| !style.underline && !style.italic)
		);
	}

	#[test]
	fn url_markup_protection_handles_inner_closers_code_and_budget() {
		let parsed = Formatted::parse("**before https://example.com/*path*?**");
		assert!(
			parsed
				.spans
				.iter()
				.any(|(text, style)| text == "https://example.com/*path*"
					&& style.strong
					&& !style.italic
					&& style.link.is_some())
		);
		assert_eq!(parsed.links, ["https://example.com/*path*"]);
		assert!(parsed.spans.iter().all(|(_, style)| !style.italic));

		// Backticks are not URL characters; code spans keep precedence and nothing falls back.
		let parsed = Formatted::parse(
			"**bold** https://a.test/` https://b.test/` https://c.test/` https://d.test/`",
		);
		assert!(!parsed.limited);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(text, style)| text == "bold" && style.strong)
		);
		assert!(
			Formatted::parse("`https://example.com/*a*` https://example.org/b")
				.spans
				.iter()
				.any(|(text, style)| text == "https://example.com/*a*" && style.code)
		);

		let source = "https://a.test/**: https://b.test/**: word**";
		let parsed = Formatted::parse(source);
		assert_eq!(
			parsed
				.spans
				.iter()
				.map(|(text, _)| text.as_str())
				.collect::<String>(),
			source
		);
		assert_eq!(parsed.links, ["https://a.test/**:", "https://b.test/**:"]);
		assert!(
			parsed
				.spans
				.iter()
				.all(|(_, style)| !style.strong && !style.italic)
		);

		let parsed = Formatted::parse(&format!(
			"https://example.com/{}*bold*",
			"_".repeat(MAX_EVENTS + 88)
		));
		assert!(parsed.limited || parsed.spans.iter().all(|(_, style)| !style.italic));
	}

	#[test]
	fn url_underscore_protection_preserves_code_labels_and_spoilers() {
		let target = "https://example.com/__first__second";
		for source in [
			format!("`{target}`"),
			format!("```\n{target}\n```"),
			format!("![{target}](https://image.test/)"),
		] {
			let parsed = Formatted::parse(&source);
			assert!(parsed.links.is_empty(), "{source}");
			assert!(
				parsed
					.spans
					.iter()
					.map(|(text, _)| text.as_str())
					.collect::<String>()
					.contains(target)
			);
		}
		let parsed = Formatted::parse(&format!("[__label__]({target})"));
		assert_eq!(parsed.links, [target]);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(text, style)| text == "label" && style.underline && !style.message_link)
		);
		for source in [format!("||{target}||"), format!("||<{target}>||")] {
			let parsed = Formatted::parse(&source);
			assert_eq!(parsed.links, [target], "{source}");
			assert!(
				parsed.spans.iter().any(|(text, style)| text == target
					&& style.link.is_some()
					&& style.spoiler.is_some()),
				"{source}"
			);
		}
		for source in [
			format!("**{target}**"),
			format!("__{target}__"),
			format!("*{target}*"),
		] {
			let parsed = Formatted::parse(&source);
			assert_eq!(parsed.links, [target], "{source}");
		}
	}

	#[test]
	fn url_underscores_keep_the_rendered_click_destination() {
		let target = "https://example.com/__first__second";
		for source in [format!("__before {target}__"), format!("_before {target}_")] {
			let parsed = Formatted::parse(&source);
			assert_eq!(parsed.links, [target], "{source}");
			assert!(
				parsed
					.spans
					.iter()
					.any(|(text, style)| text == target && (style.italic || style.underline))
			);
		}
		let parsed = Formatted::parse(&format!("[__label__][ref]\n\n[ref]: {target}"));
		assert_eq!(parsed.links, [target]);
		let mut ui = MessageLinkTestUi::new(target);
		for events in [vec![], vec![], vec![message_link_key(egui::Key::Tab, true)]] {
			ui.frame(900.0, events).0.drop_without_applying_deltas();
		}
		let (output, opening) = ui.frame(900.0, vec![message_link_key(egui::Key::Enter, true)]);
		assert_eq!(opening.as_deref(), Some(target));
		output.drop_without_applying_deltas();
	}

	#[test]
	#[ignore = "release-only markdown microbenchmark; run with --ignored --nocapture"]
	fn url_underscore_parse_benchmark() {
		for (name, source) in [
			(
				"plain",
				"A typical message with ordinary text and https://example.com/a.",
			),
			(
				"underscores",
				"https://example.com/__first https://example.org/second__",
			),
		] {
			let mut samples = Vec::new();
			for run in 0..6 {
				let start = std::time::Instant::now();
				for _ in 0..10_000 {
					std::hint::black_box(Formatted::parse(std::hint::black_box(source)));
				}
				if run > 0 {
					samples.push(start.elapsed());
				}
			}
			samples.sort_unstable();
			println!(
				"{name}: 10000 parses, median {:?}, samples {samples:?}",
				samples[2]
			);
		}
	}

	#[test]
	fn inline_links_preserve_markdown_and_activate_their_own_destinations() {
		let source = "Before [**Markdown** *label*](https://example.com/masked) then (https://example.org/a_(b)). `https://code.test` [https://label.test](javascript:bad)";
		let parsed = Formatted::parse(source);
		assert_eq!(
			parsed.links,
			["https://example.com/masked", "https://example.org/a_(b)"]
		);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(s, f)| s == "Markdown" && f.strong && f.link == Some(0))
		);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(s, f)| s == "label" && f.italic && f.link == Some(0))
		);
		assert!(
			parsed
				.spans
				.iter()
				.any(|(s, f)| s == "https://example.org/a_(b)" && f.link == Some(1))
		);
		let repeated = Formatted::parse("nothttps://example.org https://example.org");
		assert_eq!(repeated.spans[0].0, "nothttps://example.org ");
		assert!(repeated.spans[0].1.link.is_none());

		let ctx = egui::Context::default();
		let mut opening = None;
		let mut render = |events| {
			let mut output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(220.0, 500.0),
					)),
					events,
					..Default::default()
				},
				|ui| parsed.show(ui, &mut opening),
			);
			assert!(
				output.platform_output.commands.is_empty(),
				"Links must use confirmation, never open while rendering or on first activation"
			);
			output.textures_delta.clear();
			opening.take()
		};
		assert!(render(vec![]).is_none());
		// Native links participate in keyboard focus; each targets its own normalized URL.
		for target in &parsed.links {
			assert!(
				render(vec![egui::Event::Key {
					key: egui::Key::Tab,
					physical_key: None,
					pressed: true,
					repeat: false,
					modifiers: egui::Modifiers::NONE,
				}])
				.is_none()
			);
			assert_eq!(
				render(vec![egui::Event::Key {
					key: egui::Key::Enter,
					physical_key: None,
					pressed: true,
					repeat: false,
					modifiers: egui::Modifiers::NONE,
				}]),
				Some(target.clone())
			);
			render(vec![egui::Event::Key {
				key: egui::Key::Enter,
				physical_key: None,
				pressed: false,
				repeat: false,
				modifiers: egui::Modifiers::NONE,
			}]);
		}
	}
	#[test]
	fn bounded_formatting_and_inert_external_content() {
		let spaced = Formatted::parse("**100% ** and `**code **`");
		assert!(spaced.spans.iter().any(|(s, f)| s == "100%" && f.strong));
		assert!(spaced.spans.iter().any(|(s, f)| s == "**code **" && f.code));
		let label = Formatted::parse("[**100% **](https://example.com)");
		assert!(label.spans.iter().any(|(s, f)| s == "100%" && f.strong));
		assert_eq!(label.links, ["https://example.com/"]);
		let url = Formatted::parse("https://example.com/**path **");
		assert_eq!(url.links, ["https://example.com/**path"]);
		let escaped_close = Formatted::parse(r"**a\ **");
		let strong: String = escaped_close
			.spans
			.iter()
			.filter(|(_, style)| style.strong)
			.map(|(text, _)| text.as_str())
			.collect();
		assert_eq!(strong, "a\\");
		let cross_label = Formatted::parse("[**one](https://a.test) [two **](https://b.test)");
		assert_eq!(cross_label.links, ["https://a.test/", "https://b.test/"]);
		let labels: Vec<&str> = cross_label
			.spans
			.iter()
			.filter(|(_, style)| style.link.is_some())
			.map(|(text, _)| text.as_str())
			.collect();
		assert_eq!(labels, ["**one", "two **"]);
		let nested_image =
			Formatted::parse("[![pic](https://img.test) **one](https://a.test) two **");
		let nested_labels: Vec<&str> = nested_image
			.spans
			.iter()
			.filter(|(_, style)| style.link.is_some())
			.map(|(text, _)| text.as_str())
			.collect();
		assert!(nested_labels.iter().any(|label| label.contains("**one")));
		for source in ["「**100% **」。", "**100% **。"] {
			let unicode = Formatted::parse(source);
			assert!(unicode.spans.iter().any(|(s, f)| s == "100%" && f.strong));
		}
		let fenced = Formatted::parse("~~~\n**100% **\n~~~");
		assert_eq!(fenced.blocks.len(), 1);
		assert_eq!(fenced.blocks[0].code, "**100% **");
		let carriage = Formatted::parse("**one\r\rtwo **");
		assert!(carriage.spans.iter().all(|(_, style)| !style.strong));
		let carriage_text: String = carriage
			.spans
			.iter()
			.map(|(text, _)| text.as_str())
			.collect();
		assert!(carriage_text.contains("two **"));
		let standalone = Formatted::parse("**a * **");
		assert!(standalone.spans.iter().all(|(_, style)| !style.strong));
		let standalone_text: String = standalone
			.spans
			.iter()
			.map(|(text, _)| text.as_str())
			.collect();
		assert!(standalone_text.contains("**a * **"));
		let nested_emphasis = Formatted::parse("**a *b* **");
		assert!(
			nested_emphasis
				.spans
				.iter()
				.any(|(text, style)| text == "b" && style.strong && style.italic)
		);
		for reference in ["[**100% **]", "[**100% **][]"] {
			let parsed =
				Formatted::parse(&format!("{reference}\n\n[**100% **]: https://example.com"));
			assert_eq!(parsed.links, ["https://example.com/"]);
		}
		let parsed = Formatted::parse(
			"**strong** *em* ~~gone~~ `code`\n> quote\n\n[site](https://example.com/a) ![alt](https://example.com/image) <script>inert</script>",
		);
		assert!(parsed.spans.iter().any(|(s, f)| s == "strong" && f.strong));
		assert!(parsed.spans.iter().any(|(s, f)| s == "em" && f.italic));
		assert!(parsed.spans.iter().any(|(s, f)| s == "gone" && f.strike));
		assert!(parsed.spans.iter().any(|(s, f)| s == "code" && f.code));
		assert_eq!(parsed.links, ["https://example.com/a"]);
		assert!(parsed.spans.iter().any(|(s, _)| s.contains("<script>")));
		for unsafe_url in [
			"javascript:alert(1)",
			"file:///tmp/test",
			"data:text/html,x",
			"https://owner:secret@example.com",
			"https://example.com\n",
			"https:\\example.com",
		] {
			assert!(external_url(unsafe_url).is_none());
		}
		assert_eq!(
			external_url("https://例え.jp"),
			Some("https://xn--r8jz45g.jp/".into())
		);
		let deep = Formatted::parse(&format!("{}text", "> ".repeat(100)));
		assert!(deep.limited && deep.links.is_empty());
		let huge = Formatted::parse(&"日本語".repeat(10_000));
		assert!(huge.limited && huge.bytes() < 16 * 1024);
		assert!(Formatted::parse("||**concealed**||").spoilers);
		assert_eq!(
			Formatted::parse("https://example.com/a, `https://example.com/private`").links,
			["https://example.com/a"]
		);
		let mut cache = FormatCache::default();
		for id in 0..500 {
			cache.get(Id(id), &format!("{id} {}", "日本語".repeat(2000)));
		}
		assert!(cache.entries.len() <= 512 && cache.bytes <= 1024 * 1024);
		assert!(cache.get(Id(499), "||changed||").spoilers);
		cache.retain(|_| false);
		assert!(cache.entries.is_empty() && cache.bytes == 0);
		for id in 0..500 {
			cache.get(Id(id), "short message");
		}
		assert_eq!(cache.entries.len(), 500);
		assert!(cache.bytes <= 1024 * 1024);
	}

	#[test]
	fn a_bold_link_line_in_a_message_body_wraps_without_overlapping() {
		// A paragraph that ends with a blank line, laid out with the blocks around it: that run
		// used to lose the row's indent and be painted over the link before it.
		let state = test_support::demo_state();
		let channel = state.channels[0].id;
		let source = crate::mentions::MentionSource {
			state: &state,
			channel,
		};
		let bodies = [
			"# SYNTHETIC HEADING\n**⚠️ READ [THE SYNTHETIC GUIDE](<https://example.com/guide#anchor>) BEFORE ANY OF THE ITEMS BELOW ⚠️**\n\n[First item](https://example.com/first.zip) for sending one thing.\n[Second item](https://example.com/second.zip) for sending another thing.\n[Third item](https://example.com/third.zip) for setting a third thing.\n[Fourth item](https://example.com/fourth.zip) for setting a fourth thing.\n[Fifth item](https://example.com/fifth.zip) for setting a fifth thing.\n\n-# Synthetic footer line.",
			// A heading whose channel chip leaves the rest of the line to wrap after it.
			"# ⚠️ READ THE PINNED MESSAGE IN <#21> TO FIX VOICE CHAT ⚠️\n-# Don't ask for support here, thanks.\n\n### Synthetic documentation\n<https://example.com/docs>\n\n-# This is an automated sticky message.",
		];
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		for (body, width) in bodies
			.iter()
			.flat_map(|body| (300..=900).step_by(10).map(move |width| (body, width)))
		{
			let parsed = Formatted::parse(body);
			let width = width as f32;
			let mut images = crate::avatars::Avatars::default();
			let mut revealed = 0;
			let mut profile = crate::profiles::ProfileSession::default();
			let mut opening = None;
			let mut channel_reference = None;
			let mut output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(width + 40.0, 800.0),
					)),
					..Default::default()
				},
				|ui| {
					ui.set_max_width(width);
					let mut surface = crate::select::Surface::new(ui, "body");
					parsed.show_references(
						ui,
						&mut opening,
						&[],
						Some(&source),
						&mut profile,
						(&state.channels, &mut channel_reference, &state.guilds, &[]),
						(&mut images, false, &mut revealed),
						&mut surface,
						crate::design::MessageCardSurface::Conversation,
					);
					surface.finish(ui);
				},
			);
			let mut rects = Vec::new();
			for shape in &output.shapes {
				// Chips keep an invisible copy of their wire text under the label for selection.
				if let egui::Shape::Text(text) = &shape.shape
					&& text.opacity_factor > 0.0
					&& text.galley.job.sections.iter().any(|section| {
						let color = text.override_text_color.unwrap_or(
							if section.format.color == egui::Color32::PLACEHOLDER {
								text.fallback_color
							} else {
								section.format.color
							},
						);
						color.a() > 0
					}) {
					for row in &text.galley.rows {
						let rect = row
							.rect_without_leading_space()
							.translate(text.pos.to_vec2());
						if rect.width() > 0.5 && rect.height() > 0.5 {
							rects.push((rect, text.galley.text()));
						}
					}
				}
			}
			for (index, (left, left_text)) in rects.iter().enumerate() {
				for (right, right_text) in &rects[index + 1..] {
					let overlap = left.intersect(*right);
					assert!(
						overlap.width() <= 1.0 || overlap.height() <= 1.0,
						"body at {width}px {left_text:?} [{left:?}] overlaps {right_text:?} [{right:?}]"
					);
				}
			}
			output.textures_delta.clear();
		}
	}

	#[test]
	fn copying_across_a_paragraph_break_keeps_the_blank_line() {
		// The paragraph before the link is shaped without its trailing breaks: the blank row
		// they leave is what tells selection to copy them back.
		let ctx = egui::Context::default();
		let parsed = Formatted::parse("plain text\n\n[link](https://example.com) after");
		let mut images = crate::avatars::Avatars::default();
		let mut mask = 0;
		let mut clock = 0.0;
		let mut run = |events| {
			clock += 1.0;
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(700.0, 200.0),
					)),
					events,
					time: Some(clock),
					..Default::default()
				},
				|ui| {
					let mut surface = crate::select::Surface::new(ui, "body");
					let mut profile = crate::profiles::ProfileSession::default();
					parsed.show_references(
						ui,
						&mut None,
						&[],
						None,
						&mut profile,
						(&[], &mut None, &[], &[]),
						(&mut images, false, &mut mask),
						&mut surface,
						crate::design::MessageCardSurface::Opaque,
					);
					surface.finish(ui);
				},
			)
		};
		run(vec![]).drop_without_applying_deltas();
		let output = run(vec![]);
		let text_rect = |prefix: &str| {
			output
				.shapes
				.iter()
				.find_map(|shape| {
					if let egui::Shape::Text(text) = &shape.shape
						&& text.galley.text().starts_with(prefix)
					{
						Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
					} else {
						None
					}
				})
				.expect("visible selectable text")
		};
		let start = text_rect("plain").left_top() + egui::vec2(0.0, 5.0);
		let end = text_rect(" after").right_top() + egui::vec2(0.0, 5.0);
		output.drop_without_applying_deltas();
		for events in [
			vec![
				egui::Event::PointerMoved(start),
				egui::Event::PointerButton {
					pos: start,
					button: egui::PointerButton::Primary,
					pressed: true,
					modifiers: egui::Modifiers::NONE,
				},
			],
			vec![egui::Event::PointerMoved(end)],
			vec![egui::Event::PointerButton {
				pos: end,
				button: egui::PointerButton::Primary,
				pressed: false,
				modifiers: egui::Modifiers::NONE,
			}],
		] {
			run(events).drop_without_applying_deltas();
		}
		let output = run(vec![egui::Event::Copy]);
		let copied = output
			.platform_output
			.commands
			.iter()
			.find_map(|command| match command {
				egui::OutputCommand::CopyText(text) => Some(text.clone()),
				_ => None,
			})
			.expect("selected text");
		output.drop_without_applying_deltas();
		assert!(copied.starts_with("plain text\n\nlink"), "{copied:?}");
	}

	#[test]
	fn a_wrapped_bold_line_with_a_link_and_emoji_keeps_its_rows_apart() {
		// Bold text around an angle-bracket link, with emoji at both ends: it has to wrap, and
		// the wrapped rows must not be painted on top of each other.
		let parsed = Formatted::parse(
			"**⚠️ READ [THE SYNTHETIC GUIDE](<https://example.com/guide#anchor>) BEFORE ANY OF THE ITEMS BELOW ⚠️**",
		);
		let ctx = egui::Context::default();
		for width in (200..=640).step_by(10) {
			let width = width as f32;
			let mut output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(width + 40.0, 600.0),
					)),
					..Default::default()
				},
				|ui| {
					ui.set_max_width(width);
					parsed.show(ui, &mut None);
				},
			);
			let mut rects = Vec::new();
			for shape in &output.shapes {
				if let egui::Shape::Text(text) = &shape.shape {
					for row in &text.galley.rows {
						// Only the painted part of a row: a leading space offsets the glyphs.
						let rect = row
							.rect_without_leading_space()
							.translate(text.pos.to_vec2());
						if rect.width() > 0.5 && rect.height() > 0.5 {
							rects.push((rect, text.galley.text()));
						}
					}
				}
			}
			for (index, (left, left_text)) in rects.iter().enumerate() {
				for (right, right_text) in &rects[index + 1..] {
					let overlap = left.intersect(*right);
					assert!(
						overlap.width() <= 1.0 || overlap.height() <= 1.0,
						"at {width}px {left_text:?} [{left:?}] overlaps {right_text:?} [{right:?}]"
					);
				}
			}
			output.textures_delta.clear();
		}
	}

	#[test]
	fn formatted_ltr_paragraphs_keep_all_native_spans_and_nested_rtl() {
		let ctx = egui::Context::default();
		crate::fonts::install(&ctx);
		let body = "**Bold** plain *italic* `code` ".repeat(40);
		let parsed = Formatted::parse(&format!("{body}\n\n> مرحبا بالعالم\n\nTail final"));
		assert!(!parsed.limited);
		assert!(parsed.spans.len() > 150);
		let mut images = crate::avatars::Avatars::default();
		let mut profile = crate::profiles::ProfileSession::default();
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 4000.0),
				)),
				..Default::default()
			},
			|ui| {
				let mut surface = crate::select::Surface::new(ui, "formatted-ltr");
				parsed.show_references(
					ui,
					&mut None,
					&[],
					None,
					&mut profile,
					(&[], &mut None, &[], &[]),
					(&mut images, true, &mut 0),
					&mut surface,
					crate::design::MessageCardSurface::Opaque,
				);
				let mapped = surface.mapped_layouts();
				assert_eq!(mapped.len(), 1);
				assert_eq!(mapped[0].1.source, "مرحبا بالعالم");
				surface.finish(ui);
			},
		);
		let text: String = output
			.shapes
			.iter()
			.filter_map(|shape| match &shape.shape {
				egui::Shape::Text(text) => Some(text.galley.text()),
				_ => None,
			})
			.collect();
		assert_eq!(text.matches("Bold").count(), 40);
		assert_eq!(text.matches("italic").count(), 40);
		assert!(text.contains("Tail final"));
		output.drop_without_applying_deltas();
	}

	#[test]
	fn rtl_channel_references_preserve_unsupported_tokens_and_native_activation() {
		for id in [2, 3] {
			for keyboard in [false, true] {
				let ctx = egui::Context::default();
				crate::fonts::install(&ctx);
				let channels = [model::Channel {
					user_limit: None,
					bitrate: None,
					topic: None,
					slowmode: 0,
					id: Id(2),
					kind: 2,
					guild: Some(Id(1)),
					name: "synthetic-voice".into(),
					last_message: None,
					parent_id: None,
					position: 0,
					recipients: vec![],
					member_list_id: None,
					tags: None,
					message_count: None,
					icon: None,
					owner: None,
				}];
				let parsed = Formatted::parse(&format!("مرحبا <#{id}> نهاية"));
				let channel = std::cell::RefCell::new(None);
				let snapshot = std::cell::RefCell::new(Vec::new());
				let mut images = crate::avatars::Avatars::default();
				let mut profile = crate::profiles::ProfileSession::default();
				let mut clock = 0.0;
				let mut frame = |events| {
					clock += 0.02;
					ctx.run_ui(
						egui::RawInput {
							screen_rect: Some(egui::Rect::from_min_size(
								egui::Pos2::ZERO,
								egui::vec2(600.0, 200.0),
							)),
							events,
							time: Some(clock),
							..Default::default()
						},
						|ui| {
							let mut surface = crate::select::Surface::new(ui, "rtl-channel-parity");
							parsed.show_references(
								ui,
								&mut None,
								&[],
								None,
								&mut profile,
								(&channels, &mut channel.borrow_mut(), &[], &[]),
								(&mut images, true, &mut 0),
								&mut surface,
								crate::design::MessageCardSurface::Opaque,
							);
							*snapshot.borrow_mut() = surface.mapped_layouts();
							surface.finish(ui);
						},
					)
				};
				frame(vec![]).drop_without_applying_deltas();
				let (pos, layout) = snapshot.borrow()[0].clone();
				let expected = if id == 2 { "<#2>" } else { "#unknown-channel" };
				let at = layout
					.source
					.find(expected)
					.expect("channel display parity");
				let point = pos
					+ layout
						.cells
						.iter()
						.find(|cell| cell.source.contains(&at))
						.unwrap()
						.rect
						.center()
						.to_vec2();
				if keyboard {
					for key in [egui::Key::Tab, egui::Key::Enter] {
						frame(vec![egui::Event::Key {
							key,
							physical_key: None,
							pressed: true,
							repeat: false,
							modifiers: Default::default(),
						}])
						.drop_without_applying_deltas();
					}
				} else {
					for pressed in [true, false] {
						frame(vec![
							egui::Event::PointerMoved(point),
							egui::Event::PointerButton {
								pos: point,
								button: egui::PointerButton::Primary,
								pressed,
								modifiers: Default::default(),
							},
						])
						.drop_without_applying_deltas();
					}
				}
				assert_eq!(
					*channel.borrow(),
					(id == 3).then_some(Id(id)),
					"unsupported channels are inert for pointer and keyboard activation"
				);
			}
		}
	}

	#[test]
	fn rtl_custom_fallback_queues_artwork_only_for_a_visible_run() {
		let ctx = egui::Context::default();
		crate::fonts::install(&ctx);
		let parsed = Formatted::parse("مرحبا <:synthetic:90001> نهاية");
		let mut images = crate::avatars::Avatars::default();
		let mut profile = crate::profiles::ProfileSession::default();
		for visible in [false, true] {
			ctx.run_ui(egui::RawInput::default(), |ui| {
				if !visible {
					ui.set_clip_rect(egui::Rect::NOTHING);
				}
				let mut surface = crate::select::Surface::new(ui, "rtl-offscreen-custom");
				parsed.show_search(
					ui,
					&mut None,
					&[],
					None,
					&mut profile,
					(&[], &mut None, &[], &[]),
					(&mut images, false, &mut 0),
					&mut surface,
					"",
					crate::design::MessageCardSurface::Opaque,
				);
				surface.finish(ui);
			})
			.drop_without_applying_deltas();
			assert_eq!(
				images.take_requests(),
				if visible {
					vec!["emoji-90001".to_string()]
				} else {
					Vec::new()
				},
				"fallback measurement cannot schedule an offscreen artwork request"
			);
		}
	}

	#[test]
	fn rtl_markdown_links_emoji_and_spoilers_keep_native_actions_and_concealment() {
		let ctx = egui::Context::default();
		crate::fonts::install(&ctx);
		crate::emoji::install(&ctx);
		let source = "مرحبا [رابط English تجريبي](https://example.com) plain_unlinked 🙂 <:synthetic:90001> ||SECRET_PRIVATE|| نهاية";
		let parsed = Formatted::parse(source);
		let opening = std::cell::RefCell::new(None);
		let mut mask = 0;
		let mut images = crate::avatars::Avatars::default();
		let mut profile = crate::profiles::ProfileSession::default();
		let snapshot = std::cell::RefCell::new(Vec::new());
		let mut clock = 0.0;
		let hidden = std::cell::Cell::new(true);
		let mut frame = |events: Vec<egui::Event>| {
			clock += 0.02;
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(400.0, 500.0),
					)),
					events,
					time: Some(clock),
					..Default::default()
				},
				|ui| {
					if hidden.get() {
						ui.set_clip_rect(egui::Rect::NOTHING);
					}
					let mut surface = crate::select::Surface::new(ui, "rtl-markdown-actions");
					parsed.show_search(
						ui,
						&mut opening.borrow_mut(),
						&[],
						None,
						&mut profile,
						(&[], &mut None, &[], &[]),
						(&mut images, true, &mut mask),
						&mut surface,
						"",
						crate::design::MessageCardSurface::Opaque,
					);
					*snapshot.borrow_mut() = surface.mapped_layouts();
					surface.finish(ui);
				},
			)
		};
		frame(vec![]).drop_without_applying_deltas();
		assert_eq!(
			crate::emoji::loaded_rows(&ctx),
			0,
			"a clipped emoji loads no art"
		);
		hidden.set(false);
		let output = frame(vec![]);
		assert_eq!(crate::emoji::loaded_rows(&ctx), 1);
		assert!(
			output.shapes.iter().any(|shape| matches!(&shape.shape,
			egui::Shape::Text(text) if text.galley.text() == ":synthetic:")),
			"missing custom artwork paints its full visible name fallback"
		);
		output.drop_without_applying_deltas();
		let (pos, layout) = snapshot.borrow()[0].clone();
		assert!(layout.source.contains("<:synthetic:90001>"));
		let custom = layout.source.find("<:synthetic:90001>").unwrap();
		assert_eq!(
			layout
				.cells
				.iter()
				.find(|cell| cell.source.contains(&custom))
				.unwrap()
				.source,
			custom..custom + "<:synthetic:90001>".len(),
			"selection preserves the complete original wire token"
		);
		assert!(!layout.source.contains("SECRET_PRIVATE"));
		for line in &layout.lines {
			assert!(!line.galley.text().contains("SECRET_PRIVATE"));
		}
		let cell = layout
			.cells
			.iter()
			.find(|cell| cell.source.contains(&custom))
			.unwrap();
		let start = pos
			+ egui::vec2(
				if cell.rtl {
					cell.rect.right() - 0.1
				} else {
					cell.rect.left() + 0.1
				},
				cell.rect.center().y,
			);
		let end = pos
			+ egui::vec2(
				if cell.rtl {
					cell.rect.left() + 0.1
				} else {
					cell.rect.right() - 0.1
				},
				cell.rect.center().y,
			);
		for (point, pressed) in [(start, true), (end, true), (end, false)] {
			let mut events = vec![egui::Event::PointerMoved(point)];
			if point == start || !pressed {
				events.push(egui::Event::PointerButton {
					pos: point,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: Default::default(),
				});
			}
			frame(events).drop_without_applying_deltas();
		}
		frame(Vec::new()).drop_without_applying_deltas();
		let output = frame(vec![egui::Event::Copy]);
		assert!(output.platform_output.commands.iter().any(|command|
			matches!(command, egui::OutputCommand::CopyText(value) if value == "<:synthetic:90001>")),
			"dragging across the visible fallback copies the complete original emoji token");
		output.drop_without_applying_deltas();
		let plain = layout.source.find("plain_unlinked").unwrap();
		let plain = pos
			+ layout
				.cells
				.iter()
				.find(|cell| cell.source.contains(&plain))
				.unwrap()
				.rect
				.center()
				.to_vec2();
		for pressed in [true, false] {
			frame(vec![
				egui::Event::PointerMoved(plain),
				egui::Event::PointerButton {
					pos: plain,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: Default::default(),
				},
			])
			.drop_without_applying_deltas();
		}
		assert!(
			opening.borrow().is_none(),
			"unlinked mixed-direction text never inherits a neighbouring link hit target"
		);
		let from = layout.source.find("رابط").unwrap();
		let link = pos
			+ layout
				.cells
				.iter()
				.find(|cell| cell.source.contains(&from))
				.unwrap()
				.rect
				.center()
				.to_vec2();
		for pressed in [true, false] {
			let output = frame(vec![
				egui::Event::PointerMoved(link),
				egui::Event::PointerButton {
					pos: link,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: Default::default(),
				},
			]);
			assert!(
				!output
					.platform_output
					.commands
					.iter()
					.any(|command| matches!(command, egui::OutputCommand::OpenUrl(_)))
			);
			if !pressed {
				assert!(
					output.platform_output.events.iter().any(|event| {
						let info = event.widget_info();
						info.role == egui::Role::Link
							&& info
								.label
								.as_deref()
								.is_some_and(|label| label.contains("رابط"))
					}),
					"actual link activation retains a descriptive accessibility role and label"
				);
			}
			output.drop_without_applying_deltas();
		}
		let emoji_at = layout.source.find('🙂').unwrap();
		let emoji = pos
			+ layout
				.cells
				.iter()
				.find(|cell| cell.source.contains(&emoji_at))
				.unwrap()
				.rect
				.center()
				.to_vec2();
		for pressed in [true, false] {
			frame(vec![
				egui::Event::PointerMoved(emoji),
				egui::Event::PointerButton {
					pos: emoji,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: Default::default(),
				},
			])
			.drop_without_applying_deltas();
		}
		frame(vec![]).drop_without_applying_deltas();
		assert!(
			egui::Popup::is_any_open(&ctx),
			"emoji retains its native details action"
		);
		frame(vec![egui::Event::Key {
			key: egui::Key::Escape,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: Default::default(),
		}])
		.drop_without_applying_deltas();
		frame(vec![]).drop_without_applying_deltas();
		let reveal = pos
			+ layout
				.cells
				.iter()
				.find(|cell| cell.source.is_empty() && cell.object.is_some())
				.unwrap()
				.rect
				.center()
				.to_vec2();
		for pressed in [true, false] {
			frame(vec![
				egui::Event::PointerMoved(reveal),
				egui::Event::PointerButton {
					pos: reveal,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: Default::default(),
				},
			])
			.drop_without_applying_deltas();
		}
		frame(vec![]).drop_without_applying_deltas();
		assert!(
			snapshot
				.borrow()
				.iter()
				.any(|(_, layout)| layout.source.contains("SECRET_PRIVATE")),
			"explicit reveal changes only the admitted visible source"
		);
		// The existing external-link confirmation owns the result; no URL opens implicitly.
		assert_eq!(opening.borrow().as_deref(), Some("https://example.com/"));
		assert_eq!(mask, 1);
	}

	#[test]
	fn rtl_message_jump_pill_and_mentions_keep_native_accessibility_actions() {
		let ctx = egui::Context::default();
		crate::fonts::install(&ctx);
		let url = "https://discord.com/channels/1/2/3";
		let parsed = Formatted::parse(&format!(
			"مرحبا {url} <@42> <#2> [masked](https://example.com) ||SECRET_PRIVATE|| نهاية"
		));
		let channels = [model::Channel {
			user_limit: None,
			bitrate: None,
			topic: None,
			slowmode: 0,
			id: Id(2),
			kind: 0,
			guild: Some(Id(1)),
			name: "synthetic-text".into(),
			last_message: None,
			parent_id: None,
			position: 0,
			recipients: vec![],
			member_list_id: None,
			tags: None,
			message_count: None,
			icon: None,
			owner: None,
		}];
		let users = [model::User {
			id: Id(42),
			name: "Synthetic Robin".into(),
			avatar: None,
			cosmetics: None,
			webhook: false,
			kind: Default::default(),
			discriminator: 0,
			username: None,
			primary_guild: None,
		}];
		let opening = std::cell::RefCell::new(None);
		let channel = std::cell::RefCell::new(None);
		let profile = std::cell::RefCell::new(crate::profiles::ProfileSession::default());
		let snapshot = std::cell::RefCell::new(Vec::new());
		let mut images = crate::avatars::Avatars::default();
		let mut mask = 0;
		let mut clock = 0.0;
		let mut frame = |events| {
			clock += 0.02;
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(600.0, 500.0),
					)),
					events,
					time: Some(clock),
					..Default::default()
				},
				|ui| {
					let mut surface = crate::select::Surface::new(ui, "rtl-jump-accessibility");
					parsed.show_search(
						ui,
						&mut opening.borrow_mut(),
						&users,
						None,
						&mut profile.borrow_mut(),
						(&channels, &mut channel.borrow_mut(), &[], &[]),
						(&mut images, true, &mut mask),
						&mut surface,
						"",
						crate::design::MessageCardSurface::Opaque,
					);
					*snapshot.borrow_mut() = surface.mapped_layouts();
					surface.finish(ui);
				},
			)
		};
		let output = frame(vec![]);
		assert!(
			output.shapes.iter().any(|shape| matches!(&shape.shape,
			egui::Shape::Text(text) if text.galley.text() == "#synthetic-text")),
			"the bare message link paints the native channel-labelled jump pill"
		);
		output.drop_without_applying_deltas();
		let (pos, layout) = snapshot.borrow()[0].clone();
		assert!(layout.source.contains(url));
		assert!(layout.source.contains("masked"));
		assert!(!layout.source.contains("SECRET_PRIVATE"));
		for (source, expected_label) in [
			(url, "#synthetic-text"),
			("@Synthetic Robin", "user profile"),
			("#synthetic-text", "open channel"),
		] {
			let start = layout.source.find(source).unwrap();
			let cell = layout
				.cells
				.iter()
				.find(|cell| cell.source.contains(&start))
				.unwrap();
			if source == url {
				assert_eq!(cell.source, start..start + url.len());
			}
			let point = pos + cell.rect.center().to_vec2();
			for pressed in [true, false] {
				let output = frame(vec![
					egui::Event::PointerMoved(point),
					egui::Event::PointerButton {
						pos: point,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: Default::default(),
					},
				]);
				assert!(
					!output
						.platform_output
						.commands
						.iter()
						.any(|command| matches!(command, egui::OutputCommand::OpenUrl(_)))
				);
				if !pressed {
					assert!(
						output.platform_output.events.iter().any(|event| {
							let info = event.widget_info();
							info.role == egui::Role::Link
								&& info
									.label
									.as_deref()
									.is_some_and(|label| label.contains(expected_label))
						}),
						"actual activation exposes a descriptive link role: {expected_label}"
					);
				}
				assert!(output.platform_output.events.iter().all(|event| {
					event
						.widget_info()
						.label
						.as_deref()
						.is_none_or(|label| !label.contains("SECRET_PRIVATE"))
				}));
				output.drop_without_applying_deltas();
			}
		}
		assert_eq!(opening.borrow().as_deref(), Some(url));
		assert_eq!(*channel.borrow(), Some(Id(2)));
		assert_eq!(profile.borrow().open_user().unwrap().id, Id(42));
	}

	#[test]
	fn rtl_search_paints_whole_native_clusters_without_highlighting_concealed_text() {
		let ctx = egui::Context::default();
		crate::fonts::install(&ctx);
		let parsed = Formatted::parse("مرحبا بالعالم ||مرحبا_SECRET|| نهاية");
		let mut images = crate::avatars::Avatars::default();
		let mut profile = crate::profiles::ProfileSession::default();
		let mut expected = Vec::new();
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(420.0, 400.0),
				)),
				..Default::default()
			},
			|ui| {
				let mut surface = crate::select::Surface::new(ui, "rtl-search-clusters");
				parsed.show_search(
					ui,
					&mut None,
					&[],
					None,
					&mut profile,
					(&[], &mut None, &[], &[]),
					(&mut images, true, &mut 0),
					&mut surface,
					"مرحبا",
					crate::design::MessageCardSurface::Opaque,
				);
				let (pos, layout) = surface.mapped_layouts()[0].clone();
				assert!(!layout.source.contains("SECRET"));
				assert_eq!(layout.source.matches("مرحبا").count(), 1);
				let matched = layout.source.find("مرحبا").unwrap();
				let end = matched + "مرحبا".len();
				expected.extend(
					layout
						.cells
						.iter()
						.filter(|cell| cell.source.start < end && cell.source.end > matched)
						.map(|cell| cell.rect.translate(pos.to_vec2())),
				);
				surface.finish(ui);
			},
		);
		let color = egui::Color32::from_rgba_unmultiplied(200, 160, 30, 85);
		let painted: Vec<_> = output
			.shapes
			.iter()
			.filter_map(|shape| match &shape.shape {
				egui::Shape::Rect(rect) if rect.fill == color => Some(rect.rect),
				_ => None,
			})
			.collect();
		assert!(!expected.is_empty());
		assert_eq!(
			painted, expected,
			"only visible logical matches paint complete shaping-cluster rectangles"
		);
		output.drop_without_applying_deltas();
	}
}
