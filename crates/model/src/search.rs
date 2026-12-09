use crate::Id;

pub const SEARCH_PAGE_SIZE: usize = 25;
/// Maximum offset accepted by the unofficial normal-client search route.
pub const MAX_SEARCH_OFFSET: u32 = 9_975;
pub const MAX_SEARCH_BYTES: usize = 256 * 1024;
/// Excerpt shown in place of a result whose text exceeds the search preview limit; it is not
/// the message text, so text actions on such a result need the message itself.
pub const PREVIEW_LIMIT_NOTICE: &str = "Message exceeds preview limit - open message to read";
pub fn valid_search_query(query: &str) -> bool {
	!query.trim().is_empty()
		&& query.len() <= 1024
		&& query.chars().count() <= 256
		&& !query.chars().any(char::is_control)
}
/// Bounded query tokens shared by the UI, offline demo and HTTP adapter.
pub type SearchTerms = (String, Vec<(&'static str, String)>);

/// Split a query on whitespace outside double quotes. The flag marks tokens
/// that were quoted as a whole: they always search as content (never as
/// `key:value` filters), so `"from:123"` stays a literal phrase while
/// `from:"John Smith"` stays one filter token with a spaced value.
pub fn search_tokens(query: &str) -> Vec<(String, bool)> {
	let mut tokens = Vec::new();
	let mut current = String::new();
	let mut quoted = false;
	let mut started = false;
	let mut in_quotes = false;
	for chr in query.chars() {
		match chr {
			'"' => {
				if !started {
					quoted = true;
				}
				started = true;
				in_quotes = !in_quotes;
			}
			chr if chr.is_whitespace() && !in_quotes => {
				if !current.is_empty() {
					tokens.push((std::mem::take(&mut current), quoted));
				}
				quoted = false;
				started = false;
			}
			chr => {
				started = true;
				current.push(chr);
			}
		}
	}
	if !current.is_empty() {
		tokens.push((current, quoted));
	}
	tokens
}

pub fn search_terms(query: &str) -> Result<SearchTerms, &'static str> {
	if !valid_search_query(query) {
		return Err("Enter a search of at most 256 characters.");
	}
	let mut content = Vec::new();
	let mut filters = Vec::new();
	for (token, quoted) in search_tokens(query) {
		if quoted {
			// Preserve phrase syntax for the HTTP adapter.
			content.push(format!("\"{token}\""));
			continue;
		}
		let Some((key, value)) = token.split_once(':') else {
			content.push(token);
			continue;
		};
		let parameter = match key {
			"from" | "mentions" | "in" | "before_id" | "after_id" => {
				if value.parse::<u64>().ok().is_none_or(|id| id == 0) {
					return Err(if key == "in" {
						"Choose a channel from the suggestions."
					} else {
						"Choose a user or enter a valid numeric ID."
					});
				}
				match key {
					"from" => "author_id",
					"mentions" => "mentions",
					"in" => "channel_id",
					"before_id" => "max_id",
					_ => "min_id",
				}
			}
			"has" => {
				if !matches!(
					value,
					"link"
						| "embed"
						| "file"
						| "image"
						| "video"
						| "sound"
						| "poll"
						| "sticker"
						| "forward"
				) {
					return Err(
						"Choose image, video, link, file, embed, sound, poll, sticker or forward.",
					);
				}
				"has"
			}
			"author_type" => {
				if !matches!(value, "user" | "bot" | "webhook") {
					return Err("Choose user, bot or webhook.");
				}
				"author_type"
			}
			"pinned" => {
				if !matches!(value, "true" | "false") {
					return Err("Choose true or false for Pinned.");
				}
				"pinned"
			}
			_ => {
				content.push(token.clone());
				continue;
			}
		};
		if filters.len() >= 16 {
			return Err("Use at most 16 search filters.");
		}
		// Unofficial: Discord's search names forwarded messages `snapshot`.
		let value = if (parameter, value) == ("has", "forward") {
			"snapshot"
		} else {
			value
		};
		filters.push((parameter, value.to_owned()));
	}
	let content = if filters.is_empty() {
		query.to_owned()
	} else {
		content.join(" ")
	};
	Ok((content, filters))
}
pub struct SearchHit {
	pub id: Id,
	pub channel: Id,
	pub author: crate::User,
	pub mentions: Vec<crate::User>,
	pub excerpt: String,
	/// Media shown under the excerpt, bounded like message attachments.
	pub attachments: Vec<crate::Attachment>,
	pub embeds: Vec<crate::Embed>,
	/// The excerpt and media are a forwarded snapshot.
	pub forwarded: bool,
	pub forward_origin: Option<crate::ForwardOrigin>,
}
pub struct SearchPage {
	pub hits: Vec<SearchHit>,
	pub total: u64,
	pub partial: bool,
	/// Oldest pin timestamp in nanoseconds, only when more pins are available.
	pub pin_cursor: Option<i128>,
}
impl SearchPage {
	/// Drop media from the last hits until the page fits its byte budget, so a page of
	/// attachment-heavy messages keeps every excerpt instead of failing as a whole.
	pub fn fit_media(&mut self) {
		for index in (0..self.hits.len()).rev() {
			if self.bytes() <= MAX_SEARCH_BYTES {
				return;
			}
			let hit = &mut self.hits[index];
			hit.attachments = Vec::new();
			hit.embeds = Vec::new();
		}
	}
	pub fn bytes(&self) -> usize {
		self.hits.capacity() * size_of::<SearchHit>()
			+ self
				.hits
				.iter()
				.map(|h| {
					h.author.heap_bytes()
						+ crate::mention_bytes(&h.mentions)
						+ h.excerpt.capacity()
						+ h.attachments.capacity() * size_of::<crate::Attachment>()
						+ h.attachments
							.iter()
							.map(crate::Attachment::bytes)
							.sum::<usize>()
						+ h.embeds.capacity() * size_of::<crate::Embed>()
						+ h.embeds.iter().map(crate::Embed::bytes).sum::<usize>()
				})
				.sum::<usize>()
	}
	/// `channel` is `None` for a server-wide search, whose hits may come from any channel.
	/// Hits follow the requested order: newest first, or oldest first.
	/// A `cursor` page continues past that message: older ones newest first, newer ones oldest
	/// first.
	pub fn valid(&self, channel: Option<Id>, cursor: Option<Id>, oldest: bool) -> bool {
		self.valid_hits(channel)
			&& self.pin_cursor.is_none()
			&& self
				.hits
				.iter()
				.all(|h| cursor.is_none_or(|c| if oldest { h.id > c } else { h.id < c }))
			&& self.hits.windows(2).all(|w| {
				if oldest {
					w[0].id < w[1].id
				} else {
					w[0].id > w[1].id
				}
			})
	}
	/// Pin order follows pin time, not message creation time.
	pub fn valid_pins(&self, channel: Id) -> bool {
		self.valid_hits(Some(channel))
	}
	fn valid_hits(&self, channel: Option<Id>) -> bool {
		self.hits.len() <= SEARCH_PAGE_SIZE
			&& self.bytes() <= MAX_SEARCH_BYTES
			&& self.hits.iter().all(|h| {
				h.id.0 > 0
					&& h.channel.0 > 0
					&& channel.is_none_or(|channel| h.channel == channel)
					&& h.author.name.len() <= 512
					&& crate::valid_mentions(&h.mentions)
					&& h.attachments.len() <= crate::MAX_ATTACHMENTS
					&& h.embeds.len() <= crate::MAX_EMBEDS
					&& h.excerpt.len() <= 8192
			})
			&& self
				.hits
				.iter()
				.enumerate()
				.all(|(i, h)| self.hits[..i].iter().all(|other| other.id != h.id))
	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn forwards_polls_and_stickers_are_message_types() {
		let (_, filters) = super::search_terms("has:forward has:poll has:sticker").unwrap();
		assert_eq!(
			filters,
			[
				("has", "snapshot".to_owned()),
				("has", "poll".to_owned()),
				("has", "sticker".to_owned())
			]
		);
		assert!(super::search_terms("has:nothing").is_err());
	}
}
