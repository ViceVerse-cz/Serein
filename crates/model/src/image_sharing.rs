use crate::Id;

/// Artwork sent as a named Markdown link or a bare CDN URL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageShare {
	Emoji { id: Id, animated: bool },
	Sticker { id: Id, format_type: u8 },
}

impl ImageShare {
	/// Only public Discord artwork URLs; no user-supplied host or path.
	pub fn url(self) -> Option<String> {
		let (id, host, kind, extension, query) = match self {
			Self::Emoji { id, animated } => (
				id,
				"cdn.discordapp.com",
				"emojis",
				"webp",
				if animated {
					"?size=48&animated=true"
				} else {
					"?size=48"
				},
			),
			Self::Sticker { id, format_type: 1 } => {
				(id, "media.discordapp.net", "stickers", "webp", "?size=160")
			}
			Self::Sticker { id, format_type: 2 } => (
				id,
				"media.discordapp.net",
				"stickers",
				"webp",
				"?size=160&animated=true",
			),
			// Native ext keeps fmt4 distinguishable from APNG for receivers.
			Self::Sticker { id, format_type: 4 } => {
				(id, "media.discordapp.net", "stickers", "gif", "?size=160")
			}
			Self::Sticker { id, format_type: 3 } => {
				(id, "media.discordapp.net", "stickers", "json", "")
			}
			_ => return None,
		};
		(id.0 != 0).then(|| format!("https://{host}/{kind}/{id}.{extension}{query}"))
	}

	/// [`Self::url`] with a percent-encoded `name` for receivers without a catalog entry.
	pub fn url_named(self, name: &str) -> Option<String> {
		let url = self.url()?;
		let encoded = percent_encode_name(name);
		if encoded.is_empty() {
			return Some(url);
		}
		let separator = if url.contains('?') { '&' } else { '?' };
		Some(format!("{url}{separator}name={encoded}"))
	}

	/// Recognize artwork URLs from any client; unknown hosts, params, and IDs are rejected.
	pub fn from_url(url: &str) -> Option<Self> {
		if url.len() > 512 {
			return None;
		}
		let rest = url
			.strip_prefix("https://cdn.discordapp.com/")
			.or_else(|| url.strip_prefix("https://media.discordapp.net/"))?;
		let (kind, tail) = rest.split_once('/')?;
		let (id_str, ext_query) = tail.split_once('.')?;
		if id_str.is_empty()
			|| id_str.len() > 20
			|| !id_str.bytes().all(|b| b.is_ascii_digit())
			|| (id_str.len() > 1 && id_str.starts_with('0'))
		{
			return None;
		}
		let id = Id(id_str.parse().ok()?);
		if id.0 == 0 {
			return None;
		}
		let (extension, query) = ext_query.split_once('?').unwrap_or((ext_query, ""));
		let params = parse_query(query)?;
		match kind {
			"emojis" => {
				let animated = match extension {
					"gif" => true,
					"png" => params.animated.unwrap_or(false),
					"webp" | "avif" => params.animated.unwrap_or(false),
					_ => return None,
				};
				Some(Self::Emoji { id, animated })
			}
			"stickers" => {
				let format_type = match extension {
					"json" => 3,
					"gif" => 4,
					"webp" | "avif" => {
						if params.animated.unwrap_or(false) {
							2
						} else {
							1
						}
					}
					"png" => {
						// Legacy bare passthrough links were Lottie; sized ones are static rasters.
						if params.passthrough_false && !params.has_size {
							3
						} else if params.animated.unwrap_or(false) {
							2
						} else {
							1
						}
					}
					_ => return None,
				};
				Some(Self::Sticker { id, format_type })
			}
			_ => None,
		}
	}

	pub fn markdown(self, name: &str) -> Option<String> {
		let mut label = String::new();
		for character in name.chars().filter(|c| !c.is_control()).take(100) {
			if "\\[]()*_~`".contains(character) {
				label.push('\\');
			}
			label.push(character);
		}
		if label.trim().is_empty() {
			label.push_str("emoji");
		}
		Some(format!("[{label}]({})", self.url_named(name)?))
	}

	/// One bounded named link at the start of a draft; escapes stay part of native undo/copy.
	pub fn markdown_prefix(source: &str) -> Option<(Self, String, usize)> {
		let mut name = String::new();
		let mut escaped = false;
		for (byte, character) in source.strip_prefix('[')?.char_indices() {
			if byte > 400 || character.is_control() {
				return None;
			}
			if !escaped && character == ']' {
				let tail = source.get(byte + 2..)?.strip_prefix('(')?;
				let end = tail
					.as_bytes()
					.iter()
					.take(513)
					.position(|byte| *byte == b')')?;
				let asset = Self::from_url(tail.get(..end)?)?;
				return (!name.trim().is_empty()).then_some((asset, name, byte + end + 4));
			}
			if !escaped && character == '\\' {
				escaped = true;
				continue;
			}
			name.push(character);
			escaped = false;
		}
		None
	}

	/// Up to ten artwork links without any ordinary text; mixed drafts remain Markdown.
	pub fn markdown_only(source: &str) -> Option<Vec<Self>> {
		Self::markdown_only_named(source)
			.map(|items| items.into_iter().map(|(asset, _)| asset).collect())
	}

	/// [`Self::markdown_only`] retaining each link's label for bare-URL sends.
	pub fn markdown_only_named(source: &str) -> Option<Vec<(Self, String)>> {
		let mut remaining = source.trim();
		let mut assets = Vec::new();
		while !remaining.is_empty() {
			if assets.len() == 10 {
				return None;
			}
			let (asset, name, bytes) = Self::markdown_prefix(remaining)?;
			assets.push((asset, name));
			remaining = remaining[bytes..].trim_start();
		}
		(!assets.is_empty()).then_some(assets)
	}

	/// Space-separated bare URLs; repeats get a numeric uniqueifier so Discord does not dedupe their embeds.
	pub fn bare_urls(items: &[(Self, String)]) -> Option<String> {
		if items.is_empty() || items.len() > 10 {
			return None;
		}
		let mut seen: Vec<String> = Vec::with_capacity(items.len());
		let mut urls = Vec::with_capacity(items.len());
		for (asset, name) in items {
			let base = asset.url_named(name)?;
			let repeats = seen.iter().filter(|previous| *previous == &base).count();
			seen.push(base.clone());
			urls.push(if repeats > 0 {
				format!("{base}&{repeats}")
			} else {
				base
			});
		}
		Some(urls.join(" "))
	}
}

struct QueryParams {
	animated: Option<bool>,
	passthrough_false: bool,
	has_size: bool,
}

fn parse_query(query: &str) -> Option<QueryParams> {
	let mut params = QueryParams {
		animated: None,
		passthrough_false: false,
		has_size: false,
	};
	if query.is_empty() {
		return Some(params);
	}
	for part in query.split('&') {
		if part.is_empty() || part.chars().any(char::is_control) {
			return None;
		}
		let (key, value) = part.split_once('=').unwrap_or((part, ""));
		match key {
			"size" => {
				if value.is_empty() || value.len() > 4 || !value.bytes().all(|b| b.is_ascii_digit())
				{
					return None;
				}
				params.has_size = true;
			}
			"animated" | "lossless" => {
				let flag = parse_flag(value)?;
				if key == "animated" {
					params.animated = Some(flag);
				}
			}
			"passthrough" => {
				params.passthrough_false = !parse_flag(value)?;
			}
			"name" => {
				if value.len() > 256 {
					return None;
				}
			}
			"v" => {
				if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
					return None;
				}
			}
			"quality" => {
				if value != "lossless"
					&& (value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()))
				{
					return None;
				}
			}
			"format" => {
				if !matches!(
					value,
					"png" | "gif" | "webp" | "avif" | "jpg" | "jpeg" | "json"
				) {
					return None;
				}
			}
			// Numeric uniqueifiers other senders append against embed deduping.
			_ if !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()) && value.is_empty() => {
			}
			_ => return None,
		}
	}
	Some(params)
}

fn parse_flag(value: &str) -> Option<bool> {
	match value {
		"true" => Some(true),
		"false" => Some(false),
		_ => None,
	}
}

fn percent_encode_name(name: &str) -> String {
	let mut encoded = String::new();
	for character in name.chars().filter(|c| !c.is_control()).take(100) {
		let mut piece = String::new();
		if character.is_ascii_alphanumeric() || matches!(character, '-' | '.' | '_' | '~') {
			piece.push(character);
		} else {
			let mut bytes = [0_u8; 4];
			for byte in character.encode_utf8(&mut bytes).as_bytes() {
				piece.push_str(&format!("%{byte:02X}"));
			}
		}
		if encoded.len() + piece.len() > 256 {
			break;
		}
		encoded.push_str(&piece);
	}
	encoded
}

#[cfg(test)]
mod tests {
	use super::ImageShare;
	use crate::Id;

	#[test]
	fn universal_urls_parse_back() {
		for (asset, url) in [
			(
				ImageShare::Emoji {
					id: Id(999),
					animated: false,
				},
				"https://cdn.discordapp.com/emojis/999.webp?size=48",
			),
			(
				ImageShare::Emoji {
					id: Id(999),
					animated: true,
				},
				"https://cdn.discordapp.com/emojis/999.webp?size=48&animated=true",
			),
			(
				ImageShare::Sticker {
					id: Id(7),
					format_type: 1,
				},
				"https://media.discordapp.net/stickers/7.webp?size=160",
			),
			(
				ImageShare::Sticker {
					id: Id(7),
					format_type: 2,
				},
				"https://media.discordapp.net/stickers/7.webp?size=160&animated=true",
			),
			(
				ImageShare::Sticker {
					id: Id(7),
					format_type: 4,
				},
				"https://media.discordapp.net/stickers/7.gif?size=160",
			),
			(
				ImageShare::Sticker {
					id: Id(7),
					format_type: 3,
				},
				"https://media.discordapp.net/stickers/7.json",
			),
		] {
			assert_eq!(asset.url().as_deref(), Some(url));
			assert_eq!(ImageShare::from_url(url), Some(asset));
		}
	}

	#[test]
	fn other_clients_urls_and_legacy_forms_parse() {
		for url in [
			"https://cdn.discordapp.com/emojis/999.gif?size=64",
			"https://cdn.discordapp.com/emojis/999.png?size=64",
			"https://cdn.discordapp.com/emojis/999.webp?size=48&quality=lossless&name=wave&animated=true",
			"https://cdn.discordapp.com/emojis/999.webp?v=1&size=48&quality=lossless",
			"https://media.discordapp.net/stickers/7.png?size=160&name=x&lossless=true",
			"https://media.discordapp.net/stickers/7.gif?size=160",
			"https://cdn.discordapp.com/stickers/7.png",
			"https://media.discordapp.net/stickers/7.png?size=160&passthrough=false",
			"https://cdn.discordapp.com/emojis/999.webp?size=48&0",
		] {
			assert!(ImageShare::from_url(url).is_some(), "{url}");
		}
		assert_eq!(
			ImageShare::from_url("https://cdn.discordapp.com/emojis/999.gif?size=48"),
			Some(ImageShare::Emoji {
				id: Id(999),
				animated: true
			})
		);
		assert_eq!(
			ImageShare::from_url("https://media.discordapp.net/stickers/7.png?passthrough=false"),
			Some(ImageShare::Sticker {
				id: Id(7),
				format_type: 3
			})
		);
	}

	#[test]
	fn bare_urls_uniquify_repeats_and_encode_names() {
		let emoji = ImageShare::Emoji {
			id: Id(999),
			animated: true,
		};
		let items = vec![
			(emoji, "wave".to_owned()),
			(emoji, "wave".to_owned()),
			(
				ImageShare::Sticker {
					id: Id(7),
					format_type: 3,
				},
				"Wave [hello]".to_owned(),
			),
		];
		let bare = ImageShare::bare_urls(&items).unwrap();
		assert_eq!(
			bare,
			"https://cdn.discordapp.com/emojis/999.webp?size=48&animated=true&name=wave \
			 https://cdn.discordapp.com/emojis/999.webp?size=48&animated=true&name=wave&1 \
			 https://media.discordapp.net/stickers/7.json?name=Wave%20%5Bhello%5D"
		);
		for (index, url) in bare.split_whitespace().enumerate() {
			assert_eq!(ImageShare::from_url(url), Some(items[index].0), "{url}");
		}
		assert!(ImageShare::bare_urls(&[]).is_none());

		let repeated = ImageShare::bare_urls(&[
			(emoji, "wave".to_owned()),
			(emoji, "wave".to_owned()),
			(emoji, "wave".to_owned()),
		])
		.unwrap();
		let parts: Vec<&str> = repeated.split_whitespace().collect();
		assert_eq!(parts.len(), 3);
		assert!(
			parts[1].ends_with("&1") && parts[2].ends_with("&2"),
			"{repeated}"
		);

		let long = ImageShare::Emoji {
			id: Id(999),
			animated: false,
		}
		.url_named(&"é".repeat(100))
		.unwrap();
		let name = long.split("&name=").nth(1).unwrap();
		assert!(name.len() <= 256, "{name}");
		assert!(
			name.match_indices('%').all(|(index, _)| {
				name[index + 1..]
					.chars()
					.take(2)
					.all(|c| c.is_ascii_hexdigit())
					&& name[index + 1..].chars().take(2).count() == 2
			}),
			"truncated percent triplet in {name}"
		);
		assert!(ImageShare::from_url(&long).is_some());
	}

	#[test]
	fn rejects_non_artwork_urls() {
		for url in [
			"https://example.com/emojis/999.webp?size=48",
			"https://cdn.discordapp.com/emojis/09002.gif?size=64",
			"https://cdn.discordapp.com/emojis/0.webp?size=48",
			"https://cdn.discordapp.com/emojis/999.exe?size=48",
			"https://cdn.discordapp.com/emojis/999.webp?size=48&extra=1",
			"https://cdn.discordapp.com/emojis/999.webp?size=abc",
			"https://cdn.discordapp.com/emojis/999.webp?animated=yes",
			"https://cdn.discordapp.com/attachments/999.webp?size=48",
			"http://cdn.discordapp.com/emojis/999.webp?size=48",
		] {
			assert!(ImageShare::from_url(url).is_none(), "{url}");
		}
	}
}
