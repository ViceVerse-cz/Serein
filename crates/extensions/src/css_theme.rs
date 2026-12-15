//! Bounded conversion of community CSS theme colour variables into a Serein theme.
//!
//! The importer reads only custom properties declared on `:root`, `.theme-dark` and
//! `.theme-light`, resolves `var()` references between them, and maps the colours
//! Discord themes commonly define onto Serein's fixed theme tokens. It never fetches
//! `@import` or `url()` references, evaluates anything, or keeps layout and background
//! rules: those are counted in the report so the import dialog can say what was dropped.

use crate::{API_VERSION, ExtensionKind, Manifest, Package, Theme, ThemePalette};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};

/// Largest CSS document accepted, in bytes.
pub const MAX_CSS_BYTES: usize = 256 * 1024;
/// Largest number of theme-scope declarations scanned, accepted or ignored.
/// Declarations in skipped layout rules do not count: the input size bounds them.
const MAX_DECLARATIONS: usize = 1024;
/// `var()` expansions allowed while resolving one variable.
const MAX_EXPANSIONS: usize = 4096;
/// Largest single declaration value kept, in bytes.
const MAX_VALUE_BYTES: usize = 1024;
/// Largest length of the leading metadata comment that is read.
const MAX_META_BYTES: usize = 8192;
/// Deepest `var()` or parenthesis nesting resolved before a value is dropped.
const MAX_NESTING: usize = 16;
/// Parenthesis depth tolerated while scanning a declaration before it is rejected.
const MAX_SCAN_DEPTH: usize = 64;
/// Names retained in the report; the totals stay exact beyond this cap.
const MAX_REPORT_NAMES: usize = 32;

/// Why a CSS document could not become a theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CssError {
	/// The document or its declaration count exceeded a bound.
	TooLarge,
	/// The document is not balanced CSS text (unterminated comment, string or block).
	Malformed,
	/// No supported colour variable resolved to a colour.
	NoColors,
}
impl std::fmt::Display for CssError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::TooLarge => f.write_str("CSS theme exceeds its size limit"),
			Self::Malformed => f.write_str("CSS theme is malformed"),
			Self::NoColors => f.write_str("CSS theme defines no supported colours"),
		}
	}
}
impl std::error::Error for CssError {}

/// What an import applied and what it dropped, for display in the import dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CssImportReport {
	/// Serein tokens set in the dark palette, sorted.
	pub applied_dark: Vec<String>,
	/// Serein tokens set in the light palette, sorted.
	pub applied_light: Vec<String>,
	/// Serein tokens neither palette sets, so they keep the built-in defaults.
	pub left_default: Vec<String>,
	/// Property or variable names that were ignored, sorted and capped.
	pub ignored_names: Vec<String>,
	/// Total ignored declarations, including names beyond the cap.
	pub ignored_count: usize,
	/// Rules and at-rules skipped whole, including layout rules and `@font-face`.
	pub ignored_rules: usize,
	/// `@import` statements dropped without fetching.
	pub imports: usize,
	/// `url()` references dropped without fetching.
	pub urls: usize,
	/// Font families named by the theme; themes cannot load fonts, so none are applied.
	pub fonts: Vec<String>,
}

/// A converted CSS theme plus the metadata and report the dialog needs.
#[derive(Clone, Debug)]
pub struct CssThemeImport {
	pub package: Package,
	pub report: CssImportReport,
	pub meta_name: Option<String>,
	pub meta_author: Option<String>,
	pub meta_version: Option<String>,
	pub meta_license: Option<String>,
}

/// Serein token and the community variable names that feed it, most preferred first.
const TOKEN_SOURCES: &[(&str, &[&str])] = &[
	(
		"chat",
		&["--background-primary", "--bg-primary", "--chat-background"],
	),
	(
		"sidebar",
		&[
			"--background-secondary",
			"--background-secondary-alt",
			"--bg-secondary",
			"--sidebar-background",
		],
	),
	(
		"base",
		&[
			"--background-tertiary",
			"--bg-tertiary",
			"--server-background",
			"--rail-background",
		],
	),
	(
		"raised",
		&[
			"--background-floating",
			"--bg-floating",
			"--popout-background",
			"--modal-background",
			"--card-background",
		],
	),
	(
		"hover",
		&[
			"--background-modifier-hover",
			"--background-message-hover",
			"--hover-background",
		],
	),
	(
		"selected",
		&[
			"--background-modifier-selected",
			"--background-modifier-active",
			"--selected-background",
		],
	),
	(
		"border",
		&[
			"--background-modifier-accent",
			"--border-subtle",
			"--border-color",
			"--divider-color",
		],
	),
	(
		"text_strong",
		&[
			"--header-primary",
			"--text-strong",
			"--heading-color",
			"--interactive-active",
		],
	),
	(
		"text",
		&[
			"--text-normal",
			"--text-color",
			"--body-text",
			"--interactive-normal",
		],
	),
	(
		"muted",
		&[
			"--text-muted",
			"--text-subtle",
			"--interactive-muted",
			"--interactive-hover",
			"--muted-text-color",
		],
	),
	(
		"link",
		&["--text-link", "--link-color", "--hyperlink-color"],
	),
	(
		"accent",
		&[
			"--brand-experiment",
			"--accent",
			"--background-accent",
			"--accent-color",
			"--brand-color",
			"--primary-color",
		],
	),
	(
		"positive",
		&["--text-positive", "--positive-color", "--success-color"],
	),
	("warning", &["--text-warning", "--warning-color"]),
	(
		"danger",
		&["--text-danger", "--danger-color", "--background-danger"],
	),
	(
		"mention_bg",
		&[
			"--mention-background",
			"--background-mentioned",
			"--mention-bg",
		],
	),
	(
		"mention_text",
		&["--mention-foreground", "--mention-text", "--mentioned-text"],
	),
];

/// Which palette a rule feeds. `:root` variables are shared and resolved per palette.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
	Base,
	Dark,
	Light,
}

#[derive(Default)]
struct Scan {
	meta_name: Option<String>,
	meta_author: Option<String>,
	meta_version: Option<String>,
	meta_license: Option<String>,
	meta_seen: bool,
	base: BTreeMap<String, String>,
	dark: BTreeMap<String, String>,
	light: BTreeMap<String, String>,
	declarations: usize,
	ignored: BTreeSet<String>,
	counted_ignored: BTreeSet<String>,
	ignored_count: usize,
	ignored_rules: usize,
	imports: usize,
	urls: usize,
	fonts: Vec<String>,
}

impl Scan {
	fn ignore(&mut self, name: &str) {
		self.ignored_count += 1;
		if self.ignored.len() < MAX_REPORT_NAMES {
			let name: String = name.chars().take(64).collect();
			if !name.is_empty() {
				self.ignored.insert(name);
			}
		}
	}
	/// Like `ignore`, but a name already counted through another palette pass is skipped.
	fn ignore_once(&mut self, name: &str) {
		if self.counted_ignored.insert(name.to_owned()) {
			self.ignore(name);
		}
	}
	fn add_font(&mut self, value: &str) {
		let first = value.split(',').next().unwrap_or_default().trim();
		let first = first.trim_matches(['"', '\'', ' ']);
		if !first.is_empty()
			&& first.len() <= 128
			&& !first.chars().any(char::is_control)
			&& self.fonts.len() < MAX_REPORT_NAMES
			&& !self
				.fonts
				.iter()
				.any(|font| font.eq_ignore_ascii_case(first))
		{
			self.fonts.push(first.to_owned());
		}
	}
}

/// Convert a CSS document into a local Serein theme package.
///
/// `name_hint` is the file name or `"Imported CSS theme"` used when the document's
/// leading metadata comment names no theme. The returned manifest keeps any metadata
/// author; a caller that needs a valid package before saving fills the rest in.
pub fn parse_css_theme(input: &str, name_hint: Option<&str>) -> Result<CssThemeImport, CssError> {
	let input = input.strip_prefix('\u{feff}').unwrap_or(input);
	if input.len() > MAX_CSS_BYTES {
		return Err(CssError::TooLarge);
	}
	let bytes = input.as_bytes();
	let mut scan = Scan::default();
	let mut pos = 0usize;
	loop {
		skip_ws_and_comments(bytes, &mut pos, &mut scan)?;
		if pos >= bytes.len() {
			break;
		}
		if starts_word(bytes, pos, b"@import") {
			scan.imports += 1;
			let start = pos;
			scan_statement(bytes, &mut pos)?;
			scan.urls += count_urls(&bytes[start..pos]);
			continue;
		}
		if bytes[pos] == b'@' {
			scan_at_rule(bytes, &mut pos, &mut scan)?;
			continue;
		}
		// A rule: selector text up to the block, a stray statement, or the document end.
		let selector_start = pos;
		let mut quote: Option<u8> = None;
		let mut opener = None;
		while pos < bytes.len() {
			let byte = bytes[pos];
			if let Some(active) = quote {
				pos += 1;
				if byte == b'\\' {
					pos = (pos + 1).min(bytes.len());
				} else if byte == active {
					quote = None;
				}
				continue;
			}
			match byte {
				b'"' | b'\'' => quote = Some(byte),
				b'/' if bytes.get(pos + 1) == Some(&b'*') => {
					skip_comment(bytes, &mut pos, &mut scan)?;
					continue;
				}
				b'{' => {
					opener = Some(b'{');
					break;
				}
				b';' | b'}' => {
					opener = Some(byte);
					break;
				}
				_ => {}
			}
			pos += 1;
		}
		if quote.is_some() {
			return Err(CssError::Malformed);
		}
		let selector = String::from_utf8_lossy(&bytes[selector_start..pos]);
		match opener {
			None => {
				if selector.trim().is_empty() {
					break;
				}
				return Err(CssError::Malformed);
			}
			Some(b'{') => {
				pos += 1;
				let scopes = selector_scopes(&selector);
				if scopes.is_empty() {
					scan.ignored_rules += 1;
					let (urls, semicolons) = skip_block(bytes, &mut pos, &mut scan)?;
					scan.urls += urls;
					scan.ignored_count += semicolons;
				} else {
					scan_block(bytes, &mut pos, &mut scan, &scopes)?;
				}
			}
			Some(_) => {
				// A stray statement or closing brace carries no theme colours.
				pos += 1;
				if !selector.trim().is_empty() {
					scan.ignored_rules += 1;
				}
			}
		}
	}

	let mapped: BTreeSet<&str> = TOKEN_SOURCES
		.iter()
		.flat_map(|(_, names)| names.iter().copied())
		.collect();
	let mut font_values = Vec::new();
	let mut unmapped = Vec::new();
	for scope in [&scan.base, &scan.dark, &scan.light] {
		for (name, value) in scope {
			if name.starts_with("--font-") {
				font_values.push(value.clone());
			} else if !mapped.contains(name.as_str()) {
				unmapped.push(name.clone());
			}
		}
	}
	for value in &font_values {
		scan.add_font(value);
	}
	for name in &unmapped {
		scan.ignore(name);
	}

	// Resolve each palette from the shared `:root` scope, with its own scope over it.
	let resolve_palette = |overlay: &BTreeMap<String, String>, scan: &mut Scan| {
		let mut vars = scan.base.clone();
		vars.extend(
			overlay
				.iter()
				.map(|(name, value)| (name.clone(), value.clone())),
		);
		let mut colors = BTreeMap::new();
		for (token, sources) in TOKEN_SOURCES {
			for source in *sources {
				let Some(raw) = vars.get(*source) else {
					continue;
				};
				let mut budget = MAX_EXPANSIONS;
				let resolved = resolve_value(raw, &vars, 0, &mut Vec::new(), &mut budget);
				match resolved.and_then(|value| parse_css_color(&value)) {
					Some(rgba) => {
						colors.insert((*token).to_owned(), to_hex(rgba));
						break;
					}
					None => scan.ignore_once(source),
				}
			}
		}
		colors
	};
	let has_explicit = !scan.dark.is_empty() || !scan.light.is_empty();
	let base_colors = resolve_palette(&BTreeMap::new(), &mut scan);
	let (mut dark_colors, mut light_colors) = if has_explicit {
		let dark_overlay = scan.dark.clone();
		let light_overlay = scan.light.clone();
		(
			resolve_palette(&dark_overlay, &mut scan),
			resolve_palette(&light_overlay, &mut scan),
		)
	} else {
		match surface_appearance(&base_colors) {
			Some(true) => (BTreeMap::new(), base_colors),
			Some(false) => (base_colors, BTreeMap::new()),
			// No surface token to judge by: offer the colours in both appearances.
			None => (base_colors.clone(), base_colors),
		}
	};
	derive_accent_text(&mut dark_colors);
	derive_accent_text(&mut light_colors);
	if dark_colors.is_empty() && light_colors.is_empty() {
		return Err(CssError::NoColors);
	}

	let name = scan
		.meta_name
		.clone()
		.filter(|value| !value.trim().is_empty())
		.or_else(|| name_hint.map(clean_field))
		.filter(|value| !value.is_empty())
		.unwrap_or_else(|| "Imported CSS theme".into());
	let id = identity();
	let package = Package {
		background_image: Vec::new(),
		cover_image: Vec::new(),
		manifest: Manifest {
			api_version: API_VERSION,
			id,
			name,
			version: scan
				.meta_version
				.clone()
				.map(|value| clean_field(&value))
				.filter(|value| !value.is_empty())
				.unwrap_or_else(|| "1.0.0".into()),
			author: scan
				.meta_author
				.clone()
				.map(|value| clean_field(&value))
				.unwrap_or_default(),
			license: scan
				.meta_license
				.clone()
				.map(|value| clean_field(&value))
				.filter(|value| !value.is_empty())
				.unwrap_or_else(|| "Unknown".into()),
			source: String::new(),
			kind: ExtensionKind::Theme,
			capabilities: Vec::new(),
			actions: Vec::new(),
		},
		theme: Some(Theme {
			light: ThemePalette {
				background: None,
				colors: light_colors,
				backdrop: None,
			},
			dark: ThemePalette {
				background: None,
				colors: dark_colors,
				backdrop: None,
			},
			style: Default::default(),
		}),
		wasm: Vec::new(),
	};
	let report = CssImportReport {
		applied_dark: package.theme.as_ref().map_or_else(Vec::new, |theme| {
			theme.dark.colors.keys().cloned().collect()
		}),
		applied_light: package.theme.as_ref().map_or_else(Vec::new, |theme| {
			theme.light.colors.keys().cloned().collect()
		}),
		left_default: {
			let applied: BTreeSet<&str> =
				package.theme.as_ref().map_or_else(BTreeSet::new, |theme| {
					theme
						.dark
						.colors
						.keys()
						.chain(theme.light.colors.keys())
						.map(String::as_str)
						.collect()
				});
			TOKEN_SOURCES
				.iter()
				.map(|(token, _)| *token)
				.filter(|token| !applied.contains(token))
				.map(ToOwned::to_owned)
				.collect()
		},
		ignored_names: scan.ignored.into_iter().collect(),
		ignored_count: scan.ignored_count,
		ignored_rules: scan.ignored_rules,
		imports: scan.imports,
		urls: scan.urls,
		fonts: scan.fonts,
	};
	Ok(CssThemeImport {
		package,
		report,
		meta_name: scan.meta_name,
		meta_author: scan.meta_author,
		meta_version: scan.meta_version,
		meta_license: scan.meta_license,
	})
}

fn identity() -> String {
	static NEXT: AtomicU64 = AtomicU64::new(0);
	let now = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.unwrap_or_default()
		.as_nanos();
	format!(
		"css-theme-{now:x}-{:x}",
		NEXT.fetch_add(1, Ordering::Relaxed)
	)
}

/// One manifest field: trimmed, single-line and within the manifest's 128-byte bound.
fn clean_field(value: &str) -> String {
	let mut out = String::new();
	for char in value.trim().chars().filter(|char| !char.is_control()) {
		if out.len() + char.len_utf8() > 128 {
			break;
		}
		out.push(char);
	}
	out.trim().to_owned()
}

/// `.theme-dark` / `.theme-light` / `:root` selector parts, in first-seen order.
///
/// Only the last compound of each comma-separated selector is classified, and a
/// theme class counts only as a complete class token outside functional pseudo
/// arguments, attribute selectors and strings: `body:not(.theme-dark)` and
/// `.theme-darkness` are not dark scopes and their rules are ignored whole.
fn selector_scopes(selector: &str) -> Vec<Scope> {
	let mut scopes = Vec::new();
	for part in split_top_level_commas(selector) {
		let cleaned = strip_selector_noise(last_compound(part).trim()).to_ascii_lowercase();
		let scope = if cleaned.trim() == ":root" {
			Some(Scope::Base)
		} else if class_present(&cleaned, "theme-dark") {
			Some(Scope::Dark)
		} else if class_present(&cleaned, "theme-light") {
			Some(Scope::Light)
		} else {
			None
		};
		if let Some(scope) = scope
			&& !scopes.contains(&scope)
		{
			scopes.push(scope);
		}
	}
	scopes
}

/// Split on commas that are not inside parentheses, brackets or strings.
fn split_top_level_commas(selector: &str) -> Vec<&str> {
	let bytes = selector.as_bytes();
	let mut parts = Vec::new();
	let mut start = 0usize;
	let mut depth = 0usize;
	let mut quote: Option<u8> = None;
	let mut i = 0usize;
	while i < bytes.len() {
		let byte = bytes[i];
		if let Some(active) = quote {
			i += 1;
			if byte == b'\\' {
				i += 1;
			} else if byte == active {
				quote = None;
			}
			continue;
		}
		match byte {
			b'"' | b'\'' => quote = Some(byte),
			b'(' | b'[' => depth += 1,
			b')' | b']' => depth = depth.saturating_sub(1),
			b',' if depth == 0 => {
				parts.push(&selector[start..i]);
				start = i + 1;
			}
			_ => {}
		}
		i += 1;
	}
	parts.push(&selector[start..]);
	parts
}

/// The compound after the last top-level combinator (whitespace, `>`, `+`, `~`).
fn last_compound(part: &str) -> &str {
	let bytes = part.as_bytes();
	let mut start = 0usize;
	let mut depth = 0usize;
	let mut quote: Option<u8> = None;
	let mut i = 0usize;
	while i < bytes.len() {
		let byte = bytes[i];
		if let Some(active) = quote {
			i += 1;
			if byte == b'\\' {
				i += 1;
			} else if byte == active {
				quote = None;
			}
			continue;
		}
		match byte {
			b'"' | b'\'' => quote = Some(byte),
			b'(' | b'[' => depth += 1,
			b')' | b']' => depth = depth.saturating_sub(1),
			b'>' | b'+' | b'~' if depth == 0 => start = i + 1,
			byte if byte.is_ascii_whitespace() && depth == 0 => {
				let mut next = i;
				while next < bytes.len() && bytes[next].is_ascii_whitespace() {
					next += 1;
				}
				if next < bytes.len() && !matches!(bytes[next], b'>' | b'+' | b'~') {
					start = next;
				}
				i = next;
				continue;
			}
			_ => {}
		}
		i += 1;
	}
	&part[start..]
}

/// Drop strings, attribute selectors and functional pseudo-class arguments, so
/// class-looking text inside them cannot be mistaken for a theme class.
fn strip_selector_noise(compound: &str) -> String {
	let bytes = compound.as_bytes();
	let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
	let mut i = 0usize;
	while i < bytes.len() {
		match bytes[i] {
			b'"' | b'\'' => {
				let quote = bytes[i];
				i += 1;
				while i < bytes.len() {
					let byte = bytes[i];
					i += 1;
					if byte == b'\\' {
						i += 1;
					} else if byte == quote {
						break;
					}
				}
				out.extend_from_slice(b"\"\"");
			}
			b'[' => {
				i += 1;
				let mut quote: Option<u8> = None;
				while i < bytes.len() {
					let byte = bytes[i];
					i += 1;
					if let Some(active) = quote {
						if byte == b'\\' {
							i += 1;
						} else if byte == active {
							quote = None;
						}
					} else if byte == b'"' || byte == b'\'' {
						quote = Some(byte);
					} else if byte == b']' {
						break;
					}
				}
			}
			b':' => {
				let mut end = i + 1;
				while end < bytes.len() && (bytes[end].is_ascii_alphabetic() || bytes[end] == b'-')
				{
					end += 1;
				}
				if bytes.get(end) == Some(&b'(') {
					let mut depth = 0usize;
					i = end;
					while i < bytes.len() {
						let byte = bytes[i];
						i += 1;
						match byte {
							b'(' => depth += 1,
							b')' => {
								depth -= 1;
								if depth == 0 {
									break;
								}
							}
							_ => {}
						}
					}
				} else {
					out.extend_from_slice(&bytes[i..end]);
					i = end;
				}
			}
			byte => {
				out.push(byte);
				i += 1;
			}
		}
	}
	String::from_utf8_lossy(&out).into_owned()
}

/// Whether `class` appears as a complete `.class` token in a cleaned selector.
fn class_present(cleaned: &str, class: &str) -> bool {
	cleaned.split('.').skip(1).any(|piece| {
		piece
			.chars()
			.take_while(|char| char.is_ascii_alphanumeric() || *char == '-' || *char == '_')
			.collect::<String>()
			== class
	})
}

/// Read the declarations of one accepted block. `pos` is just past its `{`.
fn scan_block(
	bytes: &[u8],
	pos: &mut usize,
	scan: &mut Scan,
	scopes: &[Scope],
) -> Result<(), CssError> {
	loop {
		skip_ws_and_comments(bytes, pos, scan)?;
		if *pos >= bytes.len() {
			return Err(CssError::Malformed);
		}
		if bytes[*pos] == b'}' {
			*pos += 1;
			return Ok(());
		}
		// One declaration up to its `;` or the block's `}`, comments stripped.
		let mut chunk: Vec<u8> = Vec::new();
		let mut depth = 0usize;
		let mut quote: Option<u8> = None;
		let mut closed_block = false;
		let mut overflow = false;
		let mut brace_depth = 0usize;
		let mut nested = false;
		loop {
			if *pos >= bytes.len() {
				return Err(CssError::Malformed);
			}
			let byte = bytes[*pos];
			if let Some(active) = quote {
				chunk.push(byte);
				*pos += 1;
				if byte == b'\\' && *pos < bytes.len() {
					chunk.push(bytes[*pos]);
					*pos += 1;
				} else if byte == active {
					quote = None;
				}
				continue;
			}
			match byte {
				b'"' | b'\'' => {
					quote = Some(byte);
					chunk.push(byte);
					*pos += 1;
				}
				b'/' if bytes.get(*pos + 1) == Some(&b'*') => {
					skip_comment(bytes, pos, scan)?;
					chunk.push(b' ');
				}
				b'(' => {
					depth += 1;
					overflow |= depth > MAX_SCAN_DEPTH;
					chunk.push(byte);
					*pos += 1;
				}
				b')' => {
					depth = depth.saturating_sub(1);
					chunk.push(byte);
					*pos += 1;
				}
				b'{' if depth == 0 => {
					brace_depth += 1;
					nested = true;
					chunk.push(byte);
					*pos += 1;
				}
				b';' if depth == 0 && brace_depth == 0 => {
					*pos += 1;
					break;
				}
				b'}' if depth == 0 => {
					if brace_depth > 0 {
						brace_depth -= 1;
						chunk.push(byte);
						*pos += 1;
						if brace_depth == 0 {
							// A nested rule is a complete item: the next
							// declaration starts a fresh chunk after it.
							break;
						}
					} else {
						closed_block = true;
						break;
					}
				}
				_ => {
					chunk.push(byte);
					*pos += 1;
				}
			}
		}
		if let Some(urls) = (!chunk.is_empty())
			.then(|| count_urls(&chunk))
			.filter(|urls| *urls > 0)
		{
			scan.urls += urls;
		}
		if nested {
			// A nested layout rule: count its declarations as ignored and keep
			// scanning the outer theme scope that follows it.
			scan.ignored_count += chunk.iter().filter(|byte| **byte == b';').count();
			if closed_block {
				*pos += 1;
				return Ok(());
			}
			continue;
		}
		scan.declarations += 1;
		if scan.declarations > MAX_DECLARATIONS {
			return Err(CssError::TooLarge);
		}
		let text = String::from_utf8_lossy(&chunk);
		let Some((name, value)) = split_declaration(&text) else {
			if !text.trim().is_empty() {
				scan.ignore("");
			}
			if closed_block {
				*pos += 1;
				return Ok(());
			}
			continue;
		};
		let name = name.trim().to_owned();
		let value = strip_important(value.trim());
		if overflow || value.len() > MAX_VALUE_BYTES {
			scan.ignore(&name);
		} else if name.starts_with("--") {
			if value.is_empty() {
				scan.ignore(&name);
			} else {
				for scope in scopes {
					let target = match scope {
						Scope::Base => &mut scan.base,
						Scope::Dark => &mut scan.dark,
						Scope::Light => &mut scan.light,
					};
					target.insert(name.clone(), value.to_owned());
				}
			}
		} else if name.eq_ignore_ascii_case("font-family") {
			scan.add_font(value);
			scan.ignore(&name);
		} else {
			scan.ignore(&name);
		}
		if closed_block {
			*pos += 1;
			return Ok(());
		}
	}
}

/// Skip an at-rule. A `;`-terminated rule is dropped whole; a block is skipped balanced.
fn scan_at_rule(bytes: &[u8], pos: &mut usize, scan: &mut Scan) -> Result<(), CssError> {
	scan.ignored_rules += 1;
	let mut quote: Option<u8> = None;
	let mut depth = 0usize;
	loop {
		if *pos >= bytes.len() {
			return Err(CssError::Malformed);
		}
		let byte = bytes[*pos];
		if let Some(active) = quote {
			*pos += 1;
			if byte == b'\\' {
				*pos = (*pos + 1).min(bytes.len());
			} else if byte == active {
				quote = None;
			}
			continue;
		}
		match byte {
			b'"' | b'\'' => {
				quote = Some(byte);
				*pos += 1;
			}
			b'/' if bytes.get(*pos + 1) == Some(&b'*') => {
				skip_comment(bytes, pos, scan)?;
			}
			b'(' => {
				depth += 1;
				*pos += 1;
			}
			b')' => {
				depth = depth.saturating_sub(1);
				*pos += 1;
			}
			b';' if depth == 0 => {
				*pos += 1;
				return Ok(());
			}
			b'{' if depth == 0 => {
				*pos += 1;
				let (urls, semicolons) = skip_block(bytes, pos, scan)?;
				scan.urls += urls;
				scan.ignored_count += semicolons;
				return Ok(());
			}
			b'}' if depth == 0 => return Ok(()),
			_ => *pos += 1,
		}
	}
}

/// Skip one statement up to and including its `;`, respecting strings and parentheses.
fn scan_statement(bytes: &[u8], pos: &mut usize) -> Result<(), CssError> {
	let mut quote: Option<u8> = None;
	let mut depth = 0usize;
	while *pos < bytes.len() {
		let byte = bytes[*pos];
		if let Some(active) = quote {
			*pos += 1;
			if byte == b'\\' {
				*pos = (*pos + 1).min(bytes.len());
			} else if byte == active {
				quote = None;
			}
			continue;
		}
		match byte {
			b'"' | b'\'' => quote = Some(byte),
			b'/' if bytes.get(*pos + 1) == Some(&b'*') => {
				let mut end = *pos;
				skip_comment(bytes, &mut end, &mut Scan::default())?;
				*pos = end;
				continue;
			}
			b'(' => {
				depth += 1;
			}
			b')' => depth = depth.saturating_sub(1),
			b';' if depth == 0 => {
				*pos += 1;
				return Ok(());
			}
			_ => {}
		}
		*pos += 1;
	}
	if quote.is_some() || depth > 0 {
		return Err(CssError::Malformed);
	}
	Ok(())
}

/// Skip a balanced block whose `{` was consumed; returns `url()` and `;` counts inside.
fn skip_block(bytes: &[u8], pos: &mut usize, scan: &mut Scan) -> Result<(usize, usize), CssError> {
	let mut depth = 1usize;
	let mut quote: Option<u8> = None;
	let mut urls = 0usize;
	let mut semicolons = 0usize;
	while *pos < bytes.len() {
		let byte = bytes[*pos];
		if let Some(active) = quote {
			*pos += 1;
			if byte == b'\\' {
				*pos = (*pos + 1).min(bytes.len());
			} else if byte == active {
				quote = None;
			}
			continue;
		}
		match byte {
			b'"' | b'\'' => quote = Some(byte),
			b'/' if bytes.get(*pos + 1) == Some(&b'*') => {
				skip_comment(bytes, pos, scan)?;
				continue;
			}
			b'{' => {
				depth += 1;
			}
			b'}' => {
				depth -= 1;
				if depth == 0 {
					*pos += 1;
					return Ok((urls, semicolons));
				}
			}
			b';' => semicolons += 1,
			b'u' | b'U' if starts_word(bytes, *pos, b"url(") => urls += 1,
			_ => {}
		}
		*pos += 1;
	}
	Err(CssError::Malformed)
}

fn skip_ws_and_comments(bytes: &[u8], pos: &mut usize, scan: &mut Scan) -> Result<(), CssError> {
	loop {
		while *pos < bytes.len() && bytes[*pos].is_ascii_whitespace() {
			*pos += 1;
		}
		if bytes.get(*pos) == Some(&b'/') && bytes.get(*pos + 1) == Some(&b'*') {
			skip_comment(bytes, pos, scan)?;
			continue;
		}
		return Ok(());
	}
}

/// Consume one `/* ... */` comment; the first one also feeds the metadata fields.
fn skip_comment(bytes: &[u8], pos: &mut usize, scan: &mut Scan) -> Result<(), CssError> {
	let start = *pos;
	let mut end = start + 2;
	while end + 1 < bytes.len() {
		if bytes[end] == b'*' && bytes[end + 1] == b'/' {
			if !scan.meta_seen {
				scan.meta_seen = true;
				read_meta(&bytes[start..=end + 1], scan);
			}
			*pos = end + 2;
			return Ok(());
		}
		end += 1;
	}
	Err(CssError::Malformed)
}

/// Read `@name` / `@author` / `@version` / `@license` lines from a metadata comment.
fn read_meta(comment: &[u8], scan: &mut Scan) {
	if comment.len() > MAX_META_BYTES {
		return;
	}
	let text = String::from_utf8_lossy(comment);
	for line in text.lines() {
		let line = line.trim().trim_start_matches('*').trim();
		let Some(rest) = line.strip_prefix('@') else {
			continue;
		};
		let Some((key, value)) = rest.split_once(char::is_whitespace) else {
			continue;
		};
		let value = clean_field(value.trim_end_matches("*/").trim());
		if value.is_empty() {
			continue;
		}
		match key.to_ascii_lowercase().as_str() {
			"name" if scan.meta_name.is_none() => scan.meta_name = Some(value),
			"author" if scan.meta_author.is_none() => scan.meta_author = Some(value),
			"version" if scan.meta_version.is_none() => {
				scan.meta_version = Some(
					value
						.split_whitespace()
						.next()
						.unwrap_or_default()
						.to_owned(),
				);
			}
			"license" | "licence" if scan.meta_license.is_none() => {
				scan.meta_license = Some(
					value
						.split_whitespace()
						.next()
						.unwrap_or_default()
						.to_owned(),
				);
			}
			_ => {}
		}
	}
}

fn starts_word(bytes: &[u8], pos: usize, word: &[u8]) -> bool {
	bytes.get(pos..pos + word.len()).is_some_and(|slice| {
		slice.eq_ignore_ascii_case(word)
			&& (pos == 0
				|| !(bytes[pos - 1].is_ascii_alphanumeric()
					|| bytes[pos - 1] == b'-'
					|| bytes[pos - 1] == b'_'))
	})
}

/// Count `url(` references outside strings and comments in a scanned fragment.
fn count_urls(fragment: &[u8]) -> usize {
	let mut count = 0usize;
	let mut quote: Option<u8> = None;
	let mut i = 0usize;
	while i < fragment.len() {
		let byte = fragment[i];
		if let Some(active) = quote {
			i += 1;
			if byte == b'\\' {
				i += 1;
			} else if byte == active {
				quote = None;
			}
			continue;
		}
		match byte {
			b'"' | b'\'' => quote = Some(byte),
			b'/' if fragment.get(i + 1) == Some(&b'*') => {
				i += 2;
				while i + 1 < fragment.len() && !(fragment[i] == b'*' && fragment[i + 1] == b'/') {
					i += 1;
				}
				i += 2;
			}
			b'u' | b'U' if starts_word(fragment, i, b"url(") => count += 1,
			_ => {}
		}
		i += 1;
	}
	count
}

/// Split `name: value` at the first top-level colon.
fn split_declaration(text: &str) -> Option<(&str, &str)> {
	let mut depth = 0usize;
	let mut quote: Option<char> = None;
	let mut escaped = false;
	for (index, char) in text.char_indices() {
		if let Some(active) = quote {
			if escaped {
				escaped = false;
			} else if char == '\\' {
				escaped = true;
			} else if char == active {
				quote = None;
			}
			continue;
		}
		match char {
			'"' | '\'' => quote = Some(char),
			'(' => depth += 1,
			')' => depth = depth.saturating_sub(1),
			':' if depth == 0 => return Some((&text[..index], &text[index + 1..])),
			_ => {}
		}
	}
	None
}

fn strip_important(value: &str) -> &str {
	let trimmed = value.trim_end();
	if trimmed
		.get(trimmed.len().saturating_sub(10)..)
		.is_some_and(|suffix| suffix.eq_ignore_ascii_case("!important"))
	{
		trimmed[..trimmed.len() - 10].trim_end()
	} else {
		trimmed
	}
}

/// Substitute `var()` references. Cycles, unknown names without a fallback, and
/// nesting past the cap resolve to `None`; a fallback is used in those cases instead.
fn resolve_value(
	value: &str,
	vars: &BTreeMap<String, String>,
	depth: usize,
	visiting: &mut Vec<String>,
	budget: &mut usize,
) -> Option<String> {
	let bytes = value.as_bytes();
	let mut out = String::with_capacity(value.len());
	let mut quote: Option<u8> = None;
	let mut i = 0usize;
	while i < bytes.len() {
		if out.len() > MAX_VALUE_BYTES * 2 || *budget == 0 && depth > 0 {
			return None;
		}
		let byte = bytes[i];
		// Copy one UTF-8 scalar at a time so multi-byte text survives intact.
		let scalar = |out: &mut String, i: usize| -> Option<usize> {
			let char = value[i..].chars().next()?;
			out.push(char);
			Some(char.len_utf8())
		};
		if let Some(active) = quote {
			let width = scalar(&mut out, i)?;
			i += width;
			if byte == b'\\' && i < bytes.len() {
				i += scalar(&mut out, i)?;
			} else if byte == active {
				quote = None;
			}
			continue;
		}
		if byte == b'"' || byte == b'\'' {
			quote = Some(byte);
			out.push(byte as char);
			i += 1;
			continue;
		}
		if (byte == b'v' || byte == b'V') && starts_word(bytes, i, b"var(") {
			if depth >= MAX_NESTING || *budget == 0 {
				return None;
			}
			*budget -= 1;
			let (inner, next) = matching_paren(bytes, i + 3)?;
			let (name, fallback) = split_fallback(inner);
			let name = name.trim().to_owned();
			let resolved = if !name.starts_with("--") || visiting.contains(&name) {
				None
			} else {
				vars.get(&name).and_then(|raw| {
					visiting.push(name.clone());
					let value = resolve_value(raw, vars, depth + 1, visiting, budget);
					visiting.pop();
					value
				})
			};
			let resolved = match resolved {
				Some(value) => Some(value),
				None => fallback.and_then(|fallback| {
					resolve_value(fallback.trim(), vars, depth + 1, visiting, budget)
				}),
			}?;
			out.push_str(&resolved);
			i = next;
			continue;
		}
		i += scalar(&mut out, i)?;
	}
	if quote.is_some() || out.len() > MAX_VALUE_BYTES * 2 {
		return None;
	}
	Some(out)
}

/// The text inside the parenthesis opened at `open`, and the index just past its close.
fn matching_paren(bytes: &[u8], open: usize) -> Option<(&str, usize)> {
	let mut depth = 0usize;
	let mut quote: Option<u8> = None;
	let mut i = open;
	while i < bytes.len() {
		let byte = bytes[i];
		if let Some(active) = quote {
			i += 1;
			if byte == b'\\' {
				i += 1;
			} else if byte == active {
				quote = None;
			}
			continue;
		}
		match byte {
			b'"' | b'\'' => quote = Some(byte),
			b'(' => {
				depth += 1;
				if depth > MAX_SCAN_DEPTH {
					return None;
				}
			}
			b')' => {
				depth -= 1;
				if depth == 0 {
					return Some((std::str::from_utf8(&bytes[open + 1..i]).ok()?, i + 1));
				}
			}
			_ => {}
		}
		i += 1;
	}
	None
}

/// Split a `var()` argument into its custom property name and optional fallback.
fn split_fallback(inner: &str) -> (&str, Option<&str>) {
	let mut depth = 0usize;
	let mut quote: Option<char> = None;
	let mut escaped = false;
	for (index, char) in inner.char_indices() {
		if let Some(active) = quote {
			if escaped {
				escaped = false;
			} else if char == '\\' {
				escaped = true;
			} else if char == active {
				quote = None;
			}
			continue;
		}
		match char {
			'"' | '\'' => quote = Some(char),
			'(' => depth += 1,
			')' => depth = depth.saturating_sub(1),
			',' if depth == 0 => return (&inner[..index], Some(&inner[index + 1..])),
			_ => {}
		}
	}
	(inner, None)
}

/// Parse a resolved value as a colour: hex, `rgb()`/`rgba()`, `hsl()`/`hsla()`.
fn parse_css_color(value: &str) -> Option<[u8; 4]> {
	let value = value.trim();
	if value.eq_ignore_ascii_case("transparent") {
		return Some([0, 0, 0, 0]);
	}
	if let Some(hex) = value.strip_prefix('#') {
		return parse_hex(hex);
	}
	let lower = value.to_ascii_lowercase();
	for (open, hsl) in [
		("rgb(", false),
		("rgba(", false),
		("hsl(", true),
		("hsla(", true),
	] {
		if let Some(rest) = lower.strip_prefix(open)
			&& let Some(args) = rest.strip_suffix(')')
			&& !args.contains('(')
		{
			return if hsl {
				parse_hsl(&value[open.len()..value.len() - 1])
			} else {
				parse_rgb(&value[open.len()..value.len() - 1])
			};
		}
	}
	None
}

fn parse_hex(hex: &str) -> Option<[u8; 4]> {
	if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
		return None;
	}
	let digit = |byte: u8| -> u8 {
		if byte.is_ascii_digit() {
			byte - b'0'
		} else {
			byte.to_ascii_lowercase() - b'a' + 10
		}
	};
	let nibble = |index: usize| digit(hex.as_bytes()[index]) * 17;
	let pair = |index: usize| digit(hex.as_bytes()[index]) * 16 + digit(hex.as_bytes()[index + 1]);
	match hex.len() {
		3 => Some([nibble(0), nibble(1), nibble(2), 255]),
		4 => Some([nibble(0), nibble(1), nibble(2), nibble(3)]),
		6 => Some([pair(0), pair(2), pair(4), 255]),
		8 => Some([pair(0), pair(2), pair(4), pair(6)]),
		_ => None,
	}
}

/// Split a colour function's arguments in comma or space-slash form.
fn split_args(args: &str) -> Option<(Vec<String>, Option<String>)> {
	if args.contains(',') {
		let parts: Vec<String> = args.split(',').map(|part| part.trim().to_owned()).collect();
		if parts.len() == 3 {
			Some((parts, None))
		} else if parts.len() == 4 {
			let alpha = parts[3].clone();
			Some((parts[..3].to_vec(), Some(alpha)))
		} else {
			None
		}
	} else {
		let (main, alpha) = match args.split_once('/') {
			Some((main, alpha)) => (main, Some(alpha.trim().to_owned())),
			None => (args, None),
		};
		let parts: Vec<String> = main.split_whitespace().map(ToOwned::to_owned).collect();
		(parts.len() == 3).then_some((parts, alpha))
	}
}

fn parse_rgb(args: &str) -> Option<[u8; 4]> {
	let (parts, alpha) = split_args(args)?;
	let channel = |token: &str| -> Option<u8> {
		if let Some(percent) = token.strip_suffix('%') {
			let value: f32 = percent.trim().parse().ok()?;
			Some((value * 255.0 / 100.0).round().clamp(0.0, 255.0) as u8)
		} else {
			let value: f32 = token.parse().ok()?;
			Some(value.round().clamp(0.0, 255.0) as u8)
		}
	};
	let mut rgb = [
		channel(&parts[0])?,
		channel(&parts[1])?,
		channel(&parts[2])?,
		255,
	];
	if let Some(alpha) = &alpha {
		rgb[3] = parse_alpha(alpha)?;
	}
	Some(rgb)
}

fn parse_alpha(token: &str) -> Option<u8> {
	if let Some(percent) = token.strip_suffix('%') {
		let value: f32 = percent.trim().parse().ok()?;
		Some((value * 255.0 / 100.0).round().clamp(0.0, 255.0) as u8)
	} else {
		let value: f32 = token.parse().ok()?;
		Some((value.clamp(0.0, 1.0) * 255.0).round() as u8)
	}
}

fn parse_hsl(args: &str) -> Option<[u8; 4]> {
	let (parts, alpha) = split_args(args)?;
	let hue_token = parts[0].to_ascii_lowercase();
	// Longest suffixes first: "grad" itself ends in "rad".
	let factor = if let Some(turns) = hue_token.strip_suffix("turn") {
		(turns, 360.0)
	} else if let Some(grad) = hue_token.strip_suffix("grad") {
		(grad, 0.9)
	} else if let Some(rad) = hue_token.strip_suffix("rad") {
		(rad, 180.0 / std::f32::consts::PI)
	} else if let Some(deg) = hue_token.strip_suffix("deg") {
		(deg, 1.0)
	} else {
		(hue_token.as_str(), 1.0)
	};
	let hue: f32 = factor.0.trim().parse().ok()?;
	let hue = (hue * factor.1).rem_euclid(360.0) / 360.0;
	let percent = |token: &str| -> Option<f32> {
		let value: f32 = token.strip_suffix('%')?.trim().parse().ok()?;
		Some(value.clamp(0.0, 100.0) / 100.0)
	};
	let saturation = percent(&parts[1])?;
	let lightness = percent(&parts[2])?;
	let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
	let sector = hue * 6.0;
	let x = chroma * (1.0 - (sector % 2.0 - 1.0).abs());
	let (r, g, b) = match sector as u32 % 6 {
		0 => (chroma, x, 0.0),
		1 => (x, chroma, 0.0),
		2 => (0.0, chroma, x),
		3 => (0.0, x, chroma),
		4 => (x, 0.0, chroma),
		_ => (chroma, 0.0, x),
	};
	let offset = lightness - chroma / 2.0;
	let byte = |value: f32| ((value + offset).clamp(0.0, 1.0) * 255.0).round() as u8;
	let mut rgba = [byte(r), byte(g), byte(b), 255];
	if let Some(alpha) = &alpha {
		rgba[3] = parse_alpha(alpha)?;
	}
	Some(rgba)
}

fn to_hex([r, g, b, a]: [u8; 4]) -> String {
	if a == 255 {
		format!("#{r:02x}{g:02x}{b:02x}")
	} else {
		format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
	}
}

/// WCAG relative luminance of an opaque `#RRGGBB` value.
fn luminance(hex: &str) -> f32 {
	let Some([r, g, b, _]) = parse_css_color(hex) else {
		return 0.0;
	};
	let linear = |channel: u8| {
		let value = f32::from(channel) / 255.0;
		if value <= 0.04045 {
			value / 12.92
		} else {
			((value + 0.055) / 1.055).powf(2.4)
		}
	};
	0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

/// Whether a `:root`-only palette reads as light, judged by its surfaces only.
/// `None` when it sets no surface token the appearance can be judged by.
fn surface_appearance(colors: &BTreeMap<String, String>) -> Option<bool> {
	for token in ["chat", "base", "sidebar"] {
		if let Some(hex) = colors.get(token) {
			return Some(luminance(hex) >= 0.35);
		}
	}
	None
}

/// Text on the accent needs a readable tone. White wins exactly when its WCAG
/// contrast against the accent reaches 4.5, the app's own accent-text rule:
/// `(1.05) / (luminance + 0.05) >= 4.5`.
fn derive_accent_text(colors: &mut BTreeMap<String, String>) {
	if colors.contains_key("accent") && !colors.contains_key("accent_text") {
		let text = if luminance(&colors["accent"]) <= 1.05 / 4.5 - 0.05 {
			"#ffffff"
		} else {
			"#000000"
		};
		colors.insert("accent_text".into(), text.into());
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn dark<'a>(value: &'a CssThemeImport, token: &str) -> Option<&'a str> {
		value
			.package
			.theme
			.as_ref()
			.unwrap()
			.dark
			.colors
			.get(token)
			.map(String::as_str)
	}

	#[test]
	fn maps_root_variables_onto_tokens_and_reports_the_rest() {
		let css = "/**\n * @name Midnight\n * @author Ada Lovelace\n * @version 2.1\n */\n\
			@import url(https://example.invalid/base.css);\n\
			:root {\n\
				--background-primary: #1e1f22;\n\
				--background-secondary: #2b2d31;\n\
				--background-tertiary: #111214;\n\
				--text-normal: #dbdee1;\n\
				--text-muted: #b5bac1;\n\
				--header-primary: #f2f3f5;\n\
				--brand-experiment: #5865f2;\n\
				--font-primary: \"Inter\", sans-serif;\n\
				--scrollbar-thin-thumb: #1a1b1e;\n\
				background: url(https://example.invalid/bg.png);\n\
			}\n\
			.chat-1 { color: red; --background-accent: #000; }";
		let import = parse_css_theme(css, None).unwrap();
		assert_eq!(import.package.manifest.name, "Midnight");
		assert_eq!(import.package.manifest.author, "Ada Lovelace");
		assert_eq!(import.package.manifest.version, "2.1");
		assert_eq!(dark(&import, "chat"), Some("#1e1f22"));
		assert_eq!(dark(&import, "sidebar"), Some("#2b2d31"));
		assert_eq!(dark(&import, "base"), Some("#111214"));
		assert_eq!(dark(&import, "text"), Some("#dbdee1"));
		assert_eq!(dark(&import, "text_strong"), Some("#f2f3f5"));
		// The layout rule's accent must not leak into the theme.
		assert_eq!(dark(&import, "accent"), Some("#5865f2"));
		assert_eq!(dark(&import, "accent_text"), Some("#ffffff"));
		assert!(
			import
				.package
				.theme
				.as_ref()
				.unwrap()
				.light
				.colors
				.is_empty()
		);
		assert_eq!(import.report.imports, 1);
		assert_eq!(import.report.urls, 2);
		assert_eq!(import.report.ignored_rules, 1);
		assert_eq!(import.report.fonts, ["Inter"]);
		assert!(
			import
				.report
				.ignored_names
				.iter()
				.any(|name| name == "--scrollbar-thin-thumb")
		);
		assert!(
			import
				.report
				.ignored_names
				.iter()
				.any(|name| name == "background")
		);
		assert!(import.package.validate().is_ok());
	}

	#[test]
	fn resolves_var_chains_fallbacks_and_rgb_triples() {
		let css = ":root {\
			--brand-rgb: 88, 101, 242;\
			--accent: rgb(var(--brand-rgb));\
			--chat: var(--missing, var(--also-missing, #101010));\
			--background-primary: var(--chat);\
			--text-normal: hsl(120, 100%, 50%);\
		}";
		let import = parse_css_theme(css, Some("Chain")).unwrap();
		assert_eq!(dark(&import, "accent"), Some("#5865f2"));
		assert_eq!(dark(&import, "chat"), Some("#101010"));
		assert_eq!(dark(&import, "text"), Some("#00ff00"));
	}

	#[test]
	fn cyclic_and_deep_variables_are_dropped_not_followed_forever() {
		let deep = format!(
			":root {{ --background-primary: {}; --text-normal: #ffffff; }}",
			(0..40).fold("#123456".to_string(), |value, _| format!(
				"var(--x, {value})"
			))
		);
		let cyclic = ":root { --a: var(--b); --b: var(--a); \
			--background-primary: var(--a); --text-normal: #ffffff; }";
		// Fan-out through empty leaves: each level references the previous 100
		// times, so only the expansion budget keeps this finite.
		let mut fan = String::from(":root{--zz:var(--undefined,);");
		let mut previous = "--zz".to_owned();
		for name in ["--a", "--b", "--c", "--d", "--e", "--f", "--g", "--h"] {
			fan.push_str(&format!(
				"{name}:{};",
				format!("var({previous}) ").repeat(100)
			));
			previous = name.to_owned();
		}
		fan.push_str("--background-primary:var(--h);--text-normal:#ffffff;}");
		for css in [deep, cyclic.to_string(), fan] {
			let import = parse_css_theme(&css, None).unwrap();
			assert_eq!(dark(&import, "chat"), None, "{css}");
			assert_eq!(dark(&import, "text"), Some("#ffffff"));
		}
	}

	#[test]
	fn interactive_variables_feed_text_tokens() {
		let css = ":root{--background-primary:#000000;\
			--interactive-normal:#111111;\
			--interactive-hover:#222222;\
			--interactive-active:#333333;}";
		let import = parse_css_theme(css, None).unwrap();
		assert_eq!(dark(&import, "text"), Some("#111111"));
		assert_eq!(dark(&import, "muted"), Some("#222222"));
		assert_eq!(dark(&import, "text_strong"), Some("#333333"));
	}

	#[test]
	fn accent_only_document_fills_both_palettes() {
		let import = parse_css_theme(":root{--brand-experiment:#f47fff;}", None).unwrap();
		let theme = import.package.theme.as_ref().unwrap();
		assert_eq!(
			theme.dark.colors.get("accent").map(String::as_str),
			Some("#f47fff")
		);
		assert_eq!(
			theme.light.colors.get("accent").map(String::as_str),
			Some("#f47fff")
		);
		assert!(import.report.left_default.contains(&"chat".to_owned()));
	}

	#[test]
	fn rejects_oversized_malformed_and_colourless_documents() {
		assert_eq!(
			parse_css_theme(&"x".repeat(MAX_CSS_BYTES + 1), None).err(),
			Some(CssError::TooLarge)
		);
		for css in [
			":root { --background-primary: #111111; /* unterminated",
			":root { --background-primary: \"unterminated; }",
			":root { --background-primary: #111111;",
		] {
			assert_eq!(
				parse_css_theme(css, None).err(),
				Some(CssError::Malformed),
				"{css}"
			);
		}
		assert_eq!(
			parse_css_theme(":root { --font-primary: Inter; }", None).err(),
			Some(CssError::NoColors)
		);
		let many = (0..MAX_DECLARATIONS + 1)
			.map(|index| format!("--v{index}: #111111;"))
			.collect::<String>();
		assert_eq!(
			parse_css_theme(&format!(":root {{ {many} }}"), None).err(),
			Some(CssError::TooLarge)
		);
		// Declarations in skipped layout rules do not consume the theme budget.
		let layout = (0..2000)
			.map(|index| format!("--v{index}: #111111;"))
			.collect::<String>();
		let import = parse_css_theme(
			&format!(":root{{--background-primary:#111111;}} .layout{{{layout}}}"),
			None,
		)
		.unwrap();
		assert_eq!(dark(&import, "chat"), Some("#111111"));
	}

	#[test]
	fn parses_modern_colour_functions_and_short_hex() {
		assert_eq!(parse_css_color("#abc"), Some([0xaa, 0xbb, 0xcc, 255]));
		assert_eq!(parse_css_color("#abcd"), Some([0xaa, 0xbb, 0xcc, 0xdd]));
		assert_eq!(
			parse_css_color("rgb(88 101 242 / 50%)"),
			Some([88, 101, 242, 128])
		);
		assert_eq!(
			parse_css_color("rgba(88, 101, 242, 0.5)"),
			Some([88, 101, 242, 128])
		);
		assert_eq!(
			parse_css_color("hsl(0.5turn 100% 50%)"),
			Some([0, 255, 255, 255])
		);
		assert_eq!(parse_css_color("rgb(100% 0% 0%)"), Some([255, 0, 0, 255]));
		assert_eq!(
			parse_css_color("hsl(200grad 100% 50%)"),
			Some([0, 255, 255, 255])
		);
		assert_eq!(
			parse_css_color("hsl(-120 100% 50%)"),
			Some([0, 0, 255, 255])
		);
		let rad = parse_css_color("hsl(1.5708rad 100% 50%)").unwrap();
		assert!(matches!(rad, [127..=128, 255, 0, 255]), "{rad:?}");
		assert_eq!(parse_css_color("transparent"), Some([0, 0, 0, 0]));
		assert_eq!(parse_css_color("url(https://example.invalid/x.png)"), None);
		assert_eq!(parse_css_color("#12"), None);
		assert_eq!(parse_css_color("rgb(1, 2)"), None);
	}

	#[test]
	fn puts_a_light_root_document_in_the_light_palette() {
		let css = "\u{feff}:root { --background-primary: #ffffff; --text-normal: #111111; }";
		let import = parse_css_theme(css, None).unwrap();
		let theme = import.package.theme.as_ref().unwrap();
		assert_eq!(
			theme.light.colors.get("chat").map(String::as_str),
			Some("#ffffff")
		);
		assert!(theme.dark.colors.is_empty());
	}

	#[test]
	fn theme_scoped_rules_override_the_shared_root_palette() {
		let css = ":root { --background-primary: #202020; --text-normal: #eeeeee; }\
			.theme-light { --background-primary: #fafafa; --text-normal: #222222; }";
		let import = parse_css_theme(css, None).unwrap();
		assert_eq!(dark(&import, "chat"), Some("#202020"));
		let theme = import.package.theme.as_ref().unwrap();
		assert_eq!(
			theme.light.colors.get("chat").map(String::as_str),
			Some("#fafafa")
		);
		assert_eq!(
			theme.light.colors.get("text").map(String::as_str),
			Some("#222222")
		);
		// A failing shared variable is counted once across palette passes, and
		// `url()` inside an at-rule is reported like anywhere else.
		let css = ":root{--background-primary:var(--missing);--text-normal:#eeeeee;}\
			.theme-dark{--text-normal:#111111;}\
			.theme-light{--text-normal:#222222;}\
			@font-face{font-family:Demo;src:url(https://example.invalid/demo.woff2);}";
		let import = parse_css_theme(css, None).unwrap();
		assert_eq!(dark(&import, "chat"), None);
		assert_eq!(import.report.ignored_count, 3);
		assert!(
			import
				.report
				.ignored_names
				.iter()
				.any(|name| name == "--background-primary")
		);
		assert_eq!(import.report.urls, 1);
	}

	#[test]
	fn negated_and_prefixed_theme_classes_do_not_feed_a_palette() {
		let css = "body:not(.theme-dark){--background-primary:#ffffff;}\
			.theme-darkness{--background-secondary:#ffffff;}\
			:root{--text-normal:#eeeeee;}";
		let import = parse_css_theme(css, None).unwrap();
		assert_eq!(dark(&import, "chat"), None);
		assert_eq!(dark(&import, "sidebar"), None);
		assert_eq!(import.report.ignored_rules, 2);
	}

	#[test]
	fn custom_property_names_are_case_sensitive() {
		let css = ":root{--Tone:#111111;--tone:#eeeeee;\
			--background-primary:var(--Tone);--text-normal:#ffffff;}";
		let import = parse_css_theme(css, None).unwrap();
		assert_eq!(dark(&import, "chat"), Some("#111111"));
	}

	#[test]
	fn comment_between_import_and_url_is_accepted() {
		let css = "@import /**/ \"base.css\";\
			:root{--background-primary:#111111;--text-normal:#eeeeee;}";
		let import = parse_css_theme(css, None).unwrap();
		assert_eq!(import.report.imports, 1);
		assert_eq!(dark(&import, "chat"), Some("#111111"));
	}

	#[test]
	fn multibyte_metadata_is_truncated_to_the_byte_limit() {
		let name = "あ".repeat(50);
		let css = format!(
			"/**\n * @name {name}\n * @author {name}\n */\n\
			 :root{{--background-primary:#111111;--text-normal:#eeeeee;}}"
		);
		let import = parse_css_theme(&css, None).unwrap();
		assert!(import.package.manifest.name.len() <= 128);
		assert!(import.package.manifest.author.len() <= 128);
		assert!(import.package.validate().is_ok());
	}

	#[test]
	fn nested_rule_does_not_end_the_outer_scope() {
		let css = ":root{--background-primary:#111111;\
			.child{color:red;}--accent:#123456;--text-normal:#eeeeee;}";
		let import = parse_css_theme(css, None).unwrap();
		assert_eq!(dark(&import, "chat"), Some("#111111"));
		assert_eq!(dark(&import, "accent"), Some("#123456"));
		assert_eq!(dark(&import, "text"), Some("#eeeeee"));
		assert_eq!(import.report.ignored_count, 1);
	}
}
