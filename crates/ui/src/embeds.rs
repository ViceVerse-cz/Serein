//! Native embed cards. External links share the timeline's explicit confirmation.
use crate::{
	attachments::{DownloadUi, embed_context_menu},
	avatars::{Avatars, Surface},
	markdown::{FormatCache, external_url},
};
use egui::RichText;
use model::{Embed, Gif, Message};
use std::hash::{DefaultHasher, Hash, Hasher};

const EMBED_TITLE_DESCRIPTION_GAP: f32 = 14.0;

pub fn has_spoilers(message: &Message) -> bool {
	has_media_spoilers(message) || message.content.contains("||")
}
pub fn has_media_spoilers(message: &Message) -> bool {
	message.attachments.iter().any(attachment_spoiler) || has_embed_spoilers(message)
}
pub fn has_embed_spoilers(message: &Message) -> bool {
	message.embeds.iter().any(|e| {
		[&e.title, &e.description]
			.into_iter()
			.flatten()
			.any(|s| s.contains("||"))
			|| e.fields
				.iter()
				.any(|f| f.name.contains("||") || f.value.contains("||"))
			|| [&e.author, &e.provider]
				.into_iter()
				.flatten()
				.any(|a| a.name.contains("||"))
			|| e.footer.as_ref().is_some_and(|f| f.text.contains("||"))
	})
}
/// One attachment the sender marked as a spoiler; its neighbours stay visible.
pub fn attachment_spoiler(a: &model::Attachment) -> bool {
	a.spoiler
		|| a.filename.starts_with("SPOILER_")
		|| a.description.as_deref().is_some_and(|s| s.contains("||"))
}
pub(crate) fn link(
	ui: &mut egui::Ui,
	label: &str,
	url: Option<&str>,
	opening: &mut Option<String>,
	strong: bool,
) {
	let target = url.and_then(external_url);
	let mut text = if strong {
		let size = egui::TextStyle::Body.resolve(ui.style()).size;
		crate::design::semibold(ui, label, size)
			.strong()
			.line_height(Some(size * 1.3))
	} else {
		RichText::new(label)
	};
	if target.is_some() {
		text = text.color(ui.visuals().hyperlink_color);
	}
	let response = ui.add(egui::Label::new(text).wrap().sense(if target.is_some() {
		egui::Sense::click()
	} else {
		egui::Sense::hover()
	}));
	if let Some(target) = target {
		response
			.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, ui.is_enabled(), label));
		crate::markdown::link_menu(&response, &target);
		if response
			.on_hover_text(crate::i18n::translate("embeds-link-open-link"))
			.clicked()
		{
			*opening = Some(target);
		}
	}
}

/// A source action is needed only when the card and message have no existing source link.
fn source_fallback(
	message: &Message,
	embed: &Embed,
	cache: &mut FormatCache,
	message_links_shown: bool,
) -> Option<String> {
	let inline = inline_image(embed).is_some();
	if (!inline
		&& embed
			.title
			.as_deref()
			.is_some_and(|title| !title.is_empty()))
		|| embed.video.is_some()
		|| matches!(embed.kind.as_str(), "video" | "gifv")
	{
		return None;
	}
	let url = embed.url.as_deref().and_then(external_url)?;
	if (message_links_shown && cache.get(message.id, &message.content).links.contains(&url))
		|| (!inline
			&& [&embed.author, &embed.provider]
				.into_iter()
				.flatten()
				.any(|author| {
					!author.name.is_empty()
						&& author.url.as_deref().and_then(external_url).as_ref() == Some(&url)
				})) {
		return None;
	}
	Some(url)
}
fn has_preview_content(embed: &Embed) -> bool {
	let readable = |text: &str| !text.trim().is_empty();
	let media = |m: &model::EmbedMedia| {
		[m.url.as_deref(), m.proxy_url.as_deref()]
			.into_iter()
			.flatten()
			.any(|url| external_url(url).is_some())
	};
	[
		embed.title.as_deref(),
		embed.description.as_deref(),
		embed.timestamp.as_deref(),
		embed.footer.as_ref().map(|f| f.text.as_str()),
		embed.author.as_ref().map(|a| a.name.as_str()),
		embed.provider.as_ref().map(|p| p.name.as_str()),
	]
	.into_iter()
	.flatten()
	.any(readable)
		|| embed
			.fields
			.iter()
			.any(|f| readable(&f.name) || readable(&f.value))
		|| [
			embed.image.as_ref(),
			embed.thumbnail.as_ref(),
			embed.video.as_ref(),
			embed.author.as_ref().and_then(|a| a.icon.as_ref()),
		]
		.into_iter()
		.flatten()
		.any(media)
}
#[allow(clippy::too_many_arguments)]
fn text(
	ui: &mut egui::Ui,
	message: &Message,
	part: (u16, &str),
	cache: &mut FormatCache,
	opening: &mut Option<String>,
	channel: &mut Option<model::Id>,
	profile: &mut crate::profiles::ProfileSession,
	card_surface: crate::design::MessageCardSurface,
	media: (
		&mut Avatars,
		bool,
		&[model::Guild],
		&crate::mentions::MentionSource<'_>,
	),
	strong: bool,
) {
	let (images, demo, guilds, source) = media;
	let formatted = cache.get_part_styled(message.id, part.0, part.1, strong);
	formatted.show_with_images(
		ui,
		opening,
		channel,
		&message.mentions,
		Some(source),
		profile,
		(images, demo, guilds),
		card_surface,
	);
	if formatted.limited {
		ui.small(crate::i18n::translate("embeds-text-text-display-limited"));
	}
}
pub fn standalone_media_links(message: &Message) -> bool {
	!message.embeds_suppressed
		&& !has_spoilers(message)
		&& !message.content.trim().is_empty()
		&& message.content.split_whitespace().all(|link| {
			message.embeds.iter().any(|embed| {
				inline_image(embed).is_some()
					&& (embed.url.as_deref() == Some(link)
						|| [&embed.image, &embed.thumbnail]
							.into_iter()
							.flatten()
							.any(|media| media.url.as_deref() == Some(link)))
			})
		})
}

/// Recognize a single public artwork URL, bare or with one escaped Markdown label.
/// This is display-only. Uploads still require an exact ImageShare draft URL.
fn artwork_link(content: &str) -> Option<(&str, Option<String>)> {
	let content = content.trim();
	if content.len() > 2048 || content.contains("||") {
		return None;
	}
	let Some(rest) = content.strip_prefix('[') else {
		return Some((content, None));
	};
	let mut label = String::new();
	let mut chars = rest.char_indices();
	while let Some((index, ch)) = chars.next() {
		match ch {
			'\\' => label.push(chars.next()?.1),
			'[' => return None,
			']' => {
				let url = rest[index + 1..].strip_prefix('(')?.strip_suffix(')')?;
				return (!label.trim().is_empty() && !label.contains(char::is_control))
					.then_some((url, Some(label)));
			}
			_ => label.push(ch),
		}
	}
	None
}

fn artwork_path(url: &str) -> Option<(&str, model::Id, &str)> {
	if url.len() > 1536
		|| url.contains(['(', ')', '#', '[', ']'])
		|| url.contains(char::is_whitespace)
	{
		return None;
	}
	let path = url
		.strip_prefix("https://cdn.discordapp.com/")
		.or_else(|| url.strip_prefix("https://media.discordapp.net/"))?;
	let (kind, file) = path.split_once('/')?;
	let (id, extension) = file.split('?').next()?.split_once('.')?;
	if id.starts_with('0') || !id.bytes().all(|b| b.is_ascii_digit()) {
		return None;
	}
	Some((kind, model::Id(id.parse().ok()?), extension))
}

/// Reconstruct only the public sticker identity. The worker chooses the original
/// CDN route and decode budget, independent of the link's requested preview size.
pub(crate) fn linked_sticker(content: &str) -> Option<model::Sticker> {
	if !content.contains("/stickers/") {
		return None;
	}
	let (url, label) = artwork_link(content)?;
	let ("stickers", id, extension) = artwork_path(url)? else {
		return None;
	};
	let mut format_type = match extension {
		"png" => 1,
		"gif" => 4,
		_ => return None,
	};
	let mut name = label;
	if let Some((_, query)) = url.split_once('?') {
		for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
			match (key.as_ref(), value.as_ref()) {
				("size", size) if size.parse::<u16>().is_ok_and(|n| n > 0) => {}
				("lossless", "true") => {}
				("animated", "true") if extension == "png" => format_type = 2,
				("name", _) => {
					name.get_or_insert_with(|| value.into_owned());
				}
				_ => return None,
			}
		}
	}
	let name = name.filter(|name| {
		!name.trim().is_empty() && name.len() <= 120 && !name.contains(char::is_control)
	});
	Some(model::Sticker {
		id,
		name: name.unwrap_or_else(|| crate::i18n::translate("stickers-message-sticker")),
		format_type,
		description: String::new(),
		tags: String::new(),
		guild_id: None,
		pack_id: None,
		available: false,
	})
}

/// Whether the reader hides linked media and has not opened the preview of the artwork
/// `message` links to. Without such a preview there is no row to open, so the link stays text.
fn artwork_folded(
	ctx: &egui::Context,
	message: &Message,
	preview: impl Fn(&Embed) -> bool,
) -> bool {
	let kind = crate::folded_media::Kind::LinkedMedia;
	crate::folded_media::hidden(ctx, kind)
		&& !groups(&message.embeds, split_kinds(ctx)).any(|(index, group)| {
			group.iter().any(&preview)
				&& !crate::folded_media::folded(ctx, kind, message.id, || {
					crate::folded_media::Item::embeds(index, group)
				})
		})
}

pub(crate) fn message_sticker(ctx: &egui::Context, message: &Message) -> Option<model::Sticker> {
	if message.embeds_suppressed {
		return None;
	}
	linked_sticker(&message.content).filter(|sticker| {
		!has_media_spoilers(message)
			&& !artwork_folded(ctx, message, |embed| {
				sticker_preview(embed, Some(sticker.id))
			})
	})
}

fn artwork_preview(embed: &Embed) -> Option<(&str, model::Id, &str)> {
	if !matches!(embed.kind.as_str(), "image" | "gifv") {
		return None;
	}
	// The inline text/sticker renderer reconstructs public artwork itself; its
	// identity must not depend on whether the embed's proxy can serve the image.
	let url = embed.url.as_deref().or_else(|| {
		let image = embed.image.as_ref().or(embed.thumbnail.as_ref())?;
		image.url.as_deref().or(image.proxy_url.as_deref())
	})?;
	artwork_path(url)
}

fn sticker_preview(embed: &Embed, sticker: Option<model::Id>) -> bool {
	sticker.is_some_and(
		|id| matches!(artwork_preview(embed), Some(("stickers", found, "png" | "gif")) if found == id),
	)
}

/// The media proxy may rewrite the extension or size. Match the emoji ID
/// against the parsed body so unrelated images and literal links stay visible.
fn inline_emoji_preview(
	embed: &Embed,
	message: &Message,
	cache: &mut FormatCache,
	body_revealed: Option<u32>,
) -> bool {
	let Some(revealed) = body_revealed else {
		return false;
	};
	let Some(("emojis", id, "png" | "gif" | "webp")) = artwork_preview(embed) else {
		return false;
	};
	cache
		.get(message.id, &message.content)
		.has_inline_emoji(id, revealed)
}

/// Rebuild the public media source by ID. Preview dimensions can be much
/// smaller than the original, particularly for links from older clients.
pub(crate) fn linked_emoji(content: &str) -> Option<model::EmbedMedia> {
	if !content.contains("/emojis/") {
		return None;
	}
	let (url, _) = artwork_link(content)?;
	let ("emojis", id, ext @ ("png" | "gif" | "webp")) = artwork_path(url)? else {
		return None;
	};
	Some(model::EmbedMedia {
		url: Some(format!("https://cdn.discordapp.com/emojis/{id}.{ext}")),
		width: 256,
		height: 256,
		..Default::default()
	})
}

pub(crate) fn message_emoji(ctx: &egui::Context, message: &Message) -> Option<model::EmbedMedia> {
	if message.embeds_suppressed {
		return None;
	}
	let emoji = linked_emoji(&message.content)?;
	// Only a lone embed of this same emoji is accepted below, so any preview is its own.
	if has_media_spoilers(message) || artwork_folded(ctx, message, |_| true) {
		return None;
	}
	match message.embeds.as_slice() {
		[] => Some(emoji),
		[embed] => {
			let ("emojis", id, _) = artwork_preview(embed)? else {
				return None;
			};
			(artwork_path(emoji.url.as_deref()?)?.1 == id).then_some(emoji)
		}
		_ => None,
	}
}

fn preview(media: &Option<model::EmbedMedia>) -> Option<&model::EmbedMedia> {
	media
		.as_ref()
		.filter(|image| crate::media_proxy::preview_media(image))
}

fn inline_image(embed: &Embed) -> Option<&model::EmbedMedia> {
	matches!(embed.kind.as_str(), "image" | "gifv")
		.then(|| {
			preview(&embed.image)
				.or_else(|| preview(&embed.thumbnail))
				.or_else(|| {
					(embed.kind == "gifv")
						.then_some(embed.video.as_ref())
						.flatten()
						.filter(|video| crate::media_proxy::has_clip_source(video))
				})
		})
		.flatten()
}

/// A link that resolves to a hosted clip arrives as a video embed without a poster
/// image. Discord draws the clip itself there, so the card shows its frames instead of
/// an empty page; without a proxied file to play, playback opens in the browser.
fn clip_media(embed: &Embed) -> Option<&model::EmbedMedia> {
	let clip = embed.video.as_ref()?;
	(preview(&embed.image).is_none()
		&& preview(&embed.thumbnail).is_none()
		&& crate::media_proxy::has_clip_source(clip))
	.then_some(clip)
}

/// The file name of a proxied media address, before any percent-encoded source query.
fn proxied_name(proxy: &str) -> &str {
	let path = proxy.split(['?', '#']).next().unwrap_or(proxy);
	let name = path.rsplit('/').next().unwrap_or(path);
	// The proxy may carry the source query percent-encoded after the file name.
	name.as_bytes()
		.windows(3)
		.position(|window| window.eq_ignore_ascii_case(b"%3f"))
		.map_or(name, |end| &name[..end])
}

/// Poll results render as a dedicated card next to their system row, never as an embed card.
fn is_poll_result(embed: &Embed) -> bool {
	embed.kind == "poll_result"
}

/// A link embed's video file as inline-player media, streamed through Discord's media
/// proxy. GIF videos keep their looping preview, and hosted players (YouTube and the
/// like) have no proxied video file, so they keep the browser link. The proxied path must
/// name a container the native decoders open.
/// The id is derived from the proxied URL, stable across frames and distinct per video.
/// Poll results, and cards that draw an inline picture or an audio player, show no stage, so
/// those embeds have no video attachment here either. The player's "Open original…" takes
/// over the card's browser link, so its URL is the linked page, or else the video's own.
pub(crate) fn video_attachment(embed: &Embed) -> Option<model::Attachment> {
	if is_poll_result(embed)
		|| inline_image(embed).is_some()
		|| soundcloud_track(embed)
			.or_else(|| audio_link(embed))
			.is_some()
	{
		return None;
	}
	let video = embed.video.as_ref()?;
	let proxy = video.proxy_url.as_deref().filter(|proxy| {
		crate::media_proxy::embed_media_url(proxy).is_some()
			&& proxied_name(proxy)
				.rsplit_once('.')
				.is_some_and(|(_, extension)| {
					["mp4", "mov", "m4v", "webm", "mkv"]
						.iter()
						.any(|kind| extension.eq_ignore_ascii_case(kind))
				})
	})?;
	let mut hasher = DefaultHasher::new();
	proxy.hash(&mut hasher);
	let filename = video
		.url
		.as_deref()
		.unwrap_or(proxy)
		.split(['?', '#'])
		.next()
		.and_then(|path| path.rsplit('/').next())
		.filter(|name| !name.is_empty())
		.map_or_else(
			|| "video".to_owned(),
			|name| name.chars().take(128).collect(),
		);
	Some(model::Attachment {
		id: model::Id(hasher.finish()),
		filename,
		description: None,
		content_type: None,
		size: 0,
		media: model::EmbedMedia {
			url: embed.url.clone().or_else(|| video.url.clone()),
			..video.clone()
		},
		spoiler: false,
		duration_ms: None,
		waveform: Vec::new(),
	})
}

/// An audio file named by a link. Discord sends a direct link to an audio file as an `audio`
/// embed whose `audio.proxy_url` is a Discord media-proxy file; Serein plays that file itself.
/// The id is derived from the proxied address, stable across frames and distinct per file.
pub fn audio_link(embed: &Embed) -> Option<model::Attachment> {
	let media = embed.audio.as_ref()?;
	let proxy = media.proxy_url.as_deref()?;
	crate::media_proxy::embed_media_url(proxy)?;
	let mut hasher = DefaultHasher::new();
	("audio", proxy).hash(&mut hasher);
	Some(model::Attachment {
		id: model::Id(hasher.finish()),
		filename: proxied_name(proxy).to_owned(),
		description: None,
		content_type: None,
		size: 0,
		media: media.clone(),
		spoiler: false,
		duration_ms: None,
		waveform: Vec::new(),
	})
	.filter(|file| file.is_audio())
}

/// Room a SoundCloud card's player takes beneath its artwork, in points.
const TRACK_PLAYER_HEIGHT: f32 = 100.0;

/// A SoundCloud track link. Discord sends its hosted player's address as the embed's video, and
/// that address names the track; Serein streams the track itself instead of embedding the
/// player page. The id is derived from the track, stable across frames and distinct per track.
pub fn soundcloud_track(embed: &Embed) -> Option<model::Attachment> {
	let widget = url::Url::parse(embed.video.as_ref()?.url.as_deref()?).ok()?;
	let player = (widget.scheme() == "https"
		&& widget.host_str() == Some("w.soundcloud.com")
		&& widget.port().is_none()
		&& widget.username().is_empty()
		&& widget.password().is_none()
		&& matches!(widget.path(), "/player" | "/player/"))
	.then(|| {
		widget
			.query_pairs()
			.find(|(key, _)| key == "url")
			.map(|(_, value)| value)
	})
	.flatten()?;
	// The player address carries the track address percent-encoded, so the track's own name
	// (`soundcloud:tracks:<id>`) arrives still encoded once. Digits alone leave no room for
	// another host, port, query or fragment in the address.
	let tail = player.strip_prefix("https://api.soundcloud.com/tracks/")?;
	let encoded = format!("id={tail}");
	let name = url::form_urlencoded::parse(encoded.as_bytes())
		.next()
		.map(|(_, value)| value)?;
	let id = name.strip_prefix("soundcloud:tracks:").unwrap_or(&name);
	let id = Some(id)
		.filter(|id| !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit()))?;
	let mut hasher = DefaultHasher::new();
	("soundcloud", id).hash(&mut hasher);
	Some(model::Attachment {
		id: model::Id(hasher.finish()),
		filename: embed
			.title
			.clone()
			.unwrap_or_else(|| crate::i18n::translate("embeds-soundcloud-track")),
		description: None,
		content_type: None,
		size: 0,
		media: model::EmbedMedia {
			url: Some(format!("https://api.soundcloud.com/tracks/{id}")),
			..Default::default()
		},
		spoiler: false,
		duration_ms: None,
		waveform: Vec::new(),
	})
}

// Discord link previews carry additional images as same-URL embed entries.
// Only consume continuations without independent content (or with repeated metadata).
// `split_kinds` keeps cards and linked images apart, see [`split_kinds`].
fn gallery_len(embeds: &[Embed], split_kinds: bool) -> usize {
	let Some(first) = embeds.first() else {
		return 0;
	};
	let eligible = |e: &Embed| {
		preview(&e.image).is_some()
			&& e.video.is_none()
			&& matches!(e.kind.as_str(), "rich" | "article" | "link" | "image")
	};
	if !eligible(first) || first.url.as_deref().is_none_or(str::is_empty) {
		return 1;
	}
	1 + embeds[1..]
		.iter()
		.take_while(|e| {
			eligible(e)
				&& (!split_kinds || fold_kind(e) == fold_kind(first))
				&& e.url == first.url
				&& (e.title.is_none() || e.title == first.title)
				&& (e.description.is_none() || e.description == first.description)
				&& (e.author.is_none() || e.author == first.author)
				&& (e.provider.is_none() || e.provider == first.provider)
				&& (e.footer.is_none() || e.footer == first.footer)
				&& (e.timestamp.is_none() || e.timestamp == first.timestamp)
				&& (e.thumbnail.is_none() || e.thumbnail == first.thumbnail)
				&& (e.fields.is_empty() || e.fields == first.fields)
		})
		.count()
}

/// Whether the reader hides only one of page cards and linked media. A gallery mixing both then
/// splits so each member follows its own switch; otherwise it stays whole.
fn split_kinds(ctx: &egui::Context) -> bool {
	use crate::folded_media::{Kind, hidden};
	hidden(ctx, Kind::LinkPreview) != hidden(ctx, Kind::LinkedMedia)
}

/// Each drawn embed group, with its position: one card or one gallery.
fn groups(embeds: &[Embed], split_kinds: bool) -> impl Iterator<Item = (usize, &[Embed])> + '_ {
	let mut index = 0;
	std::iter::from_fn(move || {
		(index < embeds.len()).then(|| {
			let start = index;
			index += gallery_len(&embeds[start..], split_kinds);
			(start, &embeds[start..index])
		})
	})
}

/// Media posted as a link: the image, GIF, video or audio the card draws is the content itself,
/// including a SoundCloud track Serein streams. Other embeds, including hosted players such as
/// YouTube that draw a thumbnail, preview a linked page.
fn linked_media(embed: &Embed) -> bool {
	inline_image(embed).is_some()
		|| audio_link(embed).is_some()
		|| soundcloud_track(embed).is_some()
		|| clip_media(embed).is_some()
		|| video_attachment(embed).is_some()
}

fn fold_kind(embed: &Embed) -> crate::folded_media::Kind {
	if linked_media(embed) {
		crate::folded_media::Kind::LinkedMedia
	} else {
		crate::folded_media::Kind::LinkPreview
	}
}

/// Whether linked media of `message` is folded, so the links naming it stay in its text.
pub(crate) fn linked_media_folded(ctx: &egui::Context, message: &Message) -> bool {
	!message.embeds_suppressed
		&& groups(&message.embeds, split_kinds(ctx)).any(|(index, group)| {
			// A whole gallery folds as its first member, which may be a page card.
			group.iter().any(linked_media)
				&& crate::folded_media::folded(ctx, fold_kind(&group[0]), message.id, || {
					crate::folded_media::Item::embeds(index, group)
				})
		})
}

/// Where a folded embed leads: its page, or else the media file itself.
fn folded_target(embed: &Embed) -> Option<&str> {
	embed
		.url
		.as_deref()
		.or_else(|| inline_image(embed)?.url.as_deref())
		.or_else(|| embed.video.as_ref()?.url.as_deref())
}

/// A folded embed: what it names and where it leads, with the button that draws it. The link
/// opens through the same confirmation as any other; nothing of the embed is downloaded.
fn folded_row(
	ui: &mut egui::Ui,
	message: &Message,
	(index, group): (usize, &[Embed]),
	opening: &mut Option<String>,
) {
	let embed = &group[0];
	let target = folded_target(embed);
	let host = target.and_then(crate::folded_media::host);
	let host = host.as_deref();
	let named = |name: &str| !name.trim().is_empty();
	// The last path segment, never part of the host: `https://example.org` names no file.
	let file = target
		.and_then(|url| url.split_once("://"))
		.and_then(|(_, rest)| rest.split(['?', '#']).next())
		.and_then(|rest| rest.split_once('/'))
		.and_then(|(_, path)| path.rsplit('/').next())
		.filter(|name| named(name));
	let label = embed
		.title
		.as_deref()
		.filter(|title| named(title))
		.or_else(|| {
			[&embed.provider, &embed.author]
				.into_iter()
				.flatten()
				.map(|author| author.name.as_str())
				.find(|name| named(name))
		})
		.or(file.filter(|_| linked_media(embed)))
		.or(host)
		.map_or_else(
			|| crate::i18n::translate("folded-media-link-preview"),
			|label| label.chars().take(256).collect(),
		);
	ui.horizontal_wrapped(|ui| {
		link(ui, &label, target, opening, false);
		if let Some(host) = host.filter(|host| *host != label) {
			ui.label(
				RichText::new(host)
					.small()
					.color(crate::design::palette(ui).muted),
			);
		}
		crate::folded_media::open_button(
			ui,
			message.id,
			crate::folded_media::Item::embeds(index, group),
		);
	});
	ui.add_space(6.0);
}

fn gallery_rect(count: usize, index: usize, width: f32) -> egui::Rect {
	let gap = 4.0_f32.min(width / 4.0);
	if count >= 5 && width >= 300.0 {
		let side = (width - 2.0 * gap) / 3.0;
		return egui::Rect::from_min_size(
			egui::pos2(
				(index % 3) as f32 * (side + gap),
				(index / 3) as f32 * (side + gap),
			),
			egui::Vec2::splat(side),
		);
	}
	let half = (width - gap) / 2.0;
	let (x, y, height) = if count == 3 {
		if index == 0 {
			(0.0, 0.0, width)
		} else {
			(half + gap, (index - 1) as f32 * (half + gap), half)
		}
	} else {
		(
			(index % 2) as f32 * (half + gap),
			(index / 2) as f32 * (half + gap),
			half,
		)
	};
	egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(half, height))
}

fn gallery(
	ui: &mut egui::Ui,
	embeds: &[Embed],
	images: &mut Avatars,
	message: model::Id,
	download: &mut DownloadUi,
	demo: bool,
) {
	let width = ui
		.available_width()
		.clamp(1.0, crate::avatars::media::MEDIA_MAX_WIDTH);
	let height = gallery_rect(embeds.len(), embeds.len() - 1, width).bottom();
	let (area, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
	for (index, embed) in embeds.iter().enumerate() {
		let rect = gallery_rect(embeds.len(), index, width).translate(area.min.to_vec2());
		ui.scope_builder(
			egui::UiBuilder::new()
				.id_salt(("gallery", index))
				.max_rect(rect),
			|ui| {
				let media = embed.image.as_ref().expect("gallery has images");
				let target = media
					.url
					.as_deref()
					.or(media.proxy_url.as_deref())
					.and_then(external_url);
				let image = images
					.show_media(ui, media, rect.size(), demo, Surface::Banner)
					.response;
				let response =
					ui.interact(image.rect, image.id.with("media"), egui::Sense::click());
				embed_context_menu(&response, media, download, demo);
				let star =
					gif_for_media(media, embed.url.as_deref(), embed.kind == "gifv").map(|gif| {
						let favorite = download.gif_favorites.contains(&gif.url);
						let star =
							favorite_star(ui, &response, favorite, images.gifs_playing(ui.ctx()));
						if star.clicked() {
							download.gif_favorite_request = Some(gif);
						}
						star
					});
				response.widget_info(|| {
					egui::WidgetInfo::labeled(
						if target.is_some() {
							egui::Role::Button
						} else {
							egui::Role::Image
						},
						ui.is_enabled(),
						format!(
							"{} {} {} {}",
							crate::i18n::translate("embeds-gallery-open-embed-image"),
							index + 1,
							crate::i18n::translate("embeds-gallery-of"),
							embeds.len()
						),
					)
				});
				if response.has_focus() {
					ui.painter().rect_stroke(
						rect,
						5,
						ui.visuals().selection.stroke,
						egui::StrokeKind::Inside,
					);
				}
				if target.is_some()
					&& !star
						.as_ref()
						.is_some_and(|star| star.hovered() || star.clicked())
					&& response
						.on_hover_text(crate::i18n::translate("embeds-gallery-open-image"))
						.clicked()
				{
					download.view_embed(message, media);
				}
			},
		);
	}
}

fn gif_for_embed(embed: &Embed, gifs: &client_core::gifs::Gifs) -> Option<Gif> {
	let media = [
		embed.video.as_ref().filter(|_| embed.kind == "gifv"),
		embed.image.as_ref(),
		embed.thumbnail.as_ref(),
	];
	let matches = |gif: &&Gif| {
		embed.url.as_deref() == Some(gif.url.as_str())
			|| media.iter().flatten().any(|image| {
				image
					.url
					.as_deref()
					.is_some_and(|url| url == gif.url || url == gif.preview)
			})
	};
	if let Some(gif) = gifs
		.favorites
		.iter()
		.find(matches)
		.or_else(|| gifs.view.as_ref()?.page.as_ref()?.gifs.iter().find(matches))
	{
		return Some(gif.clone());
	}
	media
		.iter()
		.flatten()
		.find_map(|media| gif_for_media(media, embed.url.as_deref(), embed.kind == "gifv"))
}

pub(crate) fn gif_for_media(
	media: &model::EmbedMedia,
	page: Option<&str>,
	animated: bool,
) -> Option<Gif> {
	let is_gif = |url: &str| {
		let path = url.split(['?', '#']).next().unwrap_or(url);
		let lower = path.to_ascii_lowercase();
		lower.ends_with(".gif")
	};
	let is_webp = |url: &str| {
		let path = url.split(['?', '#']).next().unwrap_or(url);
		let lower = path.to_ascii_lowercase();
		lower.ends_with(".webp")
	};
	let has_gif =
		media.url.as_deref().is_some_and(is_gif) || media.proxy_url.as_deref().is_some_and(is_gif);
	let has_webp = media.url.as_deref().is_some_and(is_webp)
		|| media.proxy_url.as_deref().is_some_and(is_webp);

	if !has_gif && !(animated && has_webp) && !animated {
		return None;
	}
	let preview = [media.url.as_deref(), media.proxy_url.as_deref()]
		.into_iter()
		.flatten()
		.find(|url| model::valid_gif_favorite_source(url))?;
	let url = page
		.filter(|url| model::valid_gif_favorite_url(url))
		.or(media
			.url
			.as_deref()
			.filter(|url| model::valid_gif_favorite_url(url)))
		.unwrap_or(preview);
	let mut hash = DefaultHasher::new();
	url.hash(&mut hash);
	let gif = Gif {
		id: format!("chat-{:016x}", hash.finish()),
		title: String::new(),
		url: url.to_owned(),
		preview: preview.to_owned(),
		width: media.width.clamp(1, 4096),
		height: media.height.clamp(1, 4096),
	};
	gif.valid().then_some(gif)
}

/// Discord shows a sizable link preview, video card or audio card thumbnail as the card's
/// large image: landscape for article and link previews, any aspect for video and audio cards,
/// whose thumbnail is the poster or the artwork. Bot (`rich`) embeds keep their explicit side
/// thumbnail.
fn large_thumbnail(embed: &Embed) -> Option<&model::EmbedMedia> {
	preview(&embed.thumbnail).filter(|thumbnail| {
		preview(&embed.image).is_none()
			&& matches!(embed.kind.as_str(), "article" | "link" | "video" | "audio")
			&& thumbnail.width >= 300
			&& (matches!(embed.kind.as_str(), "video" | "audio")
				|| thumbnail.width as f32 >= thumbnail.height as f32 * 1.2)
	})
}

/// Discord's closed-poll card: the winning answer and a jump back to the poll.
/// Returns whether "View Poll" was clicked; `can_open` reflects whether the poll is reachable.
pub fn poll_result(ui: &mut egui::Ui, message: &Message, can_open: bool) -> bool {
	let Some(embed) = message.embeds.iter().find(|e| e.kind == "poll_result") else {
		return false;
	};
	let number = |name| {
		embed
			.field(name)
			.and_then(|value| value.trim().parse::<u64>().ok())
	};
	let total = number("total_votes").unwrap_or(0);
	let winner = embed
		.field("victor_answer_text")
		.map(str::trim)
		.filter(|text| !text.is_empty());
	let (title, detail) = match winner {
		Some(text) => {
			let votes = number("victor_answer_votes").unwrap_or(0).min(total);
			let percent = (votes * 100 + total / 2).checked_div(total).unwrap_or(0);
			// Custom emoji images are not resolved here; Unicode emoji carry no id.
			let emoji = embed
				.field("victor_answer_emoji_name")
				.filter(|_| embed.field("victor_answer_emoji_id").is_none());
			(
				emoji.map_or_else(|| text.to_owned(), |emoji| format!("{emoji} {text}")),
				Some(format!(
					"{} • {percent}%",
					crate::i18n::translate("embeds-poll-result-winning-answer")
				)),
			)
		}
		None if total > 0 => (crate::i18n::translate("embeds-poll-result-tie"), None),
		None => (crate::i18n::translate("embeds-poll-result-no-votes"), None),
	};
	let colors = crate::design::palette(ui);
	let width = ui.available_width().min(440.0);
	let mut clicked = false;
	egui::Frame::new()
		.fill(crate::design::message_card_fill(ui, colors.raised))
		.stroke(crate::design::message_card_stroke(ui))
		.corner_radius(8)
		.inner_margin(egui::Margin::symmetric(16, 10))
		.show(ui, |ui| {
			ui.set_width((width - 34.0).max(1.0));
			ui.allocate_ui_with_layout(
				egui::vec2(ui.available_width(), crate::design::BUTTON_HEIGHT + 4.0),
				egui::Layout::right_to_left(egui::Align::Center),
				|ui| {
					clicked = ui
						.add_enabled_ui(can_open, |ui| {
							crate::design::button(
								ui,
								"embeds-poll-result-view-poll",
								crate::design::ButtonKind::Outline,
							)
						})
						.inner
						.clicked();
					ui.add_space(8.0);
					ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
						ui.spacing_mut().item_spacing.y = 2.0;
						if detail.is_none() {
							ui.add_space(10.0);
						}
						ui.horizontal(|ui| {
							ui.spacing_mut().item_spacing.x = 6.0;
							let badge = if winner.is_some() { 24.0 } else { 0.0 };
							ui.scope(|ui| {
								ui.set_max_width((ui.available_width() - badge).max(1.0));
								ui.add(
									egui::Label::new(
										crate::design::medium(ui, &title, 15.0)
											.color(colors.text_strong),
									)
									.truncate(),
								);
							});
							if winner.is_some() {
								let (rect, _) = ui.allocate_exact_size(
									egui::Vec2::splat(18.0),
									egui::Sense::hover(),
								);
								ui.painter()
									.circle_filled(rect.center(), 9.0, colors.positive);
								crate::icons::paint(
									ui.painter(),
									crate::icons::Icon::Check,
									rect.shrink(4.0),
									egui::Color32::WHITE,
								);
							}
						});
						if let Some(detail) = &detail {
							ui.label(RichText::new(detail).size(13.0).color(colors.muted));
						}
					});
				},
			);
		});
	ui.add_space(6.0);
	clicked && can_open
}

fn image_preview(
	ui: &mut egui::Ui,
	message: model::Id,
	image: &model::EmbedMedia,
	size: egui::Vec2,
	images: &mut Avatars,
	download: &mut DownloadUi,
	demo: bool,
) {
	let painted = images
		.show_media(ui, image, size, demo, Surface::Inline)
		.response;
	let response = ui.interact(painted.rect, painted.id.with("media"), egui::Sense::click());
	response.widget_info(|| {
		egui::WidgetInfo::labeled(
			egui::Role::Button,
			ui.is_enabled(),
			crate::i18n::translate("embeds-image-preview-image-actions"),
		)
	});
	embed_context_menu(&response, image, download, demo);
	if response.clicked() {
		download.view_embed(message, image);
	}
}

/// The clip of a poster-less video card, drawn where Discord draws its player.
fn clip_preview(ui: &mut egui::Ui, clip: &model::EmbedMedia, images: &mut Avatars, demo: bool) {
	images.show_media(
		ui,
		clip,
		egui::vec2(
			ui.available_width(),
			crate::avatars::media::MEDIA_MAX_HEIGHT,
		),
		demo,
		Surface::Inline,
	);
}

/// A SoundCloud track or an audio link: its artwork takes a click to play, pause or retry, a
/// second control opens the link, and the card beneath seeks and sets the volume.
#[allow(clippy::too_many_arguments)]
fn audio_embed_player(
	ui: &mut egui::Ui,
	message: &Message,
	embed: &Embed,
	clip: &model::Attachment,
	artwork: Option<&model::EmbedMedia>,
	images: &mut Avatars,
	audio: &mut crate::audio::AudioUi,
	download: &mut DownloadUi,
	opening: &mut Option<String>,
	demo: bool,
) {
	use crate::audio::{AudioOrigin, AudioState};
	let mut width = ui.available_width();
	if let Some(artwork) = artwork {
		let colors = crate::design::palette(ui);
		let shown = images.show_media(
			ui,
			artwork,
			egui::vec2(
				ui.available_width(),
				crate::avatars::media::MEDIA_MAX_HEIGHT,
			),
			demo,
			Surface::Inline,
		);
		let rect = shown.response.rect;
		width = rect.width();
		embed_context_menu(&shown.response, artwork, download, demo);
		let active = audio.holds(message, clip, AudioOrigin::Embed);
		let state = if active {
			audio.state
		} else {
			AudioState::Idle
		};
		let label = crate::i18n::translate(match state {
			AudioState::Loading => "audio-control-cancel",
			AudioState::Playing => "audio-control-pause",
			AudioState::Ended => "audio-control-replay",
			AudioState::Failed(_) => "audio-control-retry",
			_ => "audio-control-play",
		});
		let action = ui.interact(
			rect,
			shown.response.id.with("embed-play"),
			egui::Sense::click(),
		);
		action
			.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &label));
		let painter = ui.painter().with_clip_rect(rect);
		let white = egui::Color32::WHITE;
		// One dark pill at the artwork's centre: playback on its left, the track page on its right.
		let pill = egui::Rect::from_center_size(rect.center(), egui::vec2(76.0, 44.0));
		let split = pill.center().x + 10.0;
		let button = egui::Rect::from_min_max(pill.min, egui::pos2(split, pill.max.y));
		let hovered = action.hovered() || action.has_focus();
		painter.rect_filled(
			pill,
			12,
			egui::Color32::from_black_alpha(if hovered { 200 } else { 160 }),
		);
		match state {
			AudioState::Playing => {
				for x in [-9.0, -1.0] {
					painter.rect_filled(
						egui::Rect::from_center_size(
							pill.center() + egui::vec2(x, 0.0),
							egui::vec2(3.0, 12.0),
						),
						1,
						white,
					);
				}
			}
			AudioState::Loading => {
				ui.put(button, egui::Spinner::new().size(22.0).color(white));
			}
			AudioState::Ended | AudioState::Failed(_) => {
				crate::icons::paint(
					&painter,
					crate::icons::Icon::Reload,
					button.shrink(9.0),
					white,
				);
			}
			_ => {
				let center = button.center();
				painter.add(egui::Shape::convex_polygon(
					vec![
						center + egui::vec2(-4.0, -7.0),
						center + egui::vec2(7.0, 0.0),
						center + egui::vec2(-4.0, 7.0),
					],
					white,
					egui::Stroke::NONE,
				));
			}
		}
		if action.has_focus() {
			painter.rect_stroke(
				pill,
				12,
				egui::Stroke::new(2.0, colors.accent),
				egui::StrokeKind::Inside,
			);
		}
		// Elapsed audio runs along the artwork's bottom edge.
		if active && audio.duration > 0.0 {
			let played = rect.width() * (audio.position / audio.duration).clamp(0.0, 1.0) as f32;
			painter.rect_filled(
				egui::Rect::from_min_max(
					egui::pos2(rect.left(), rect.bottom() - 3.0),
					egui::pos2(rect.left() + played, rect.bottom()),
				),
				0,
				colors.accent,
			);
		}
		// Added after the artwork, so it is the control a click there reaches.
		if let Some(link) = embed.url.as_deref().and_then(external_url) {
			let open = ui.interact(
				egui::Rect::from_min_max(egui::pos2(split, pill.min.y), pill.max),
				shown.response.id.with("embed-open"),
				egui::Sense::click(),
			);
			let name = crate::i18n::translate("attachments-media-menu-open-original");
			open.widget_info(|| {
				egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &name)
			});
			crate::icons::paint(
				&painter,
				crate::icons::Icon::External,
				egui::Rect::from_center_size(open.rect.center(), egui::vec2(16.0, 16.0)),
				white,
			);
			if open
				.on_hover_text(&name)
				.on_hover_cursor(egui::CursorIcon::PointingHand)
				.clicked()
			{
				*opening = Some(link);
			}
		}
		if action
			.on_hover_cursor(egui::CursorIcon::PointingHand)
			.clicked()
		{
			audio.toggle(message, clip, AudioOrigin::Embed, state);
		}
		// The artwork is the player's face: while it is on screen the clip may play, with
		// the controls beneath it clipped.
		audio.watch(ui, rect, message, clip, AudioOrigin::Embed);
	}
	// The player spans the artwork's width, so the two read as one player.
	ui.scope(|ui| {
		ui.set_max_width(width);
		audio.show(ui, message, clip, AudioOrigin::Embed);
	});
}

/// `video` plays link-embed videos in the card; without it they keep the browser link.
#[allow(clippy::too_many_arguments)]
pub fn show(
	ui: &mut egui::Ui,
	message: &Message,
	cache: &mut FormatCache,
	images: &mut Avatars,
	opening: &mut Option<String>,
	channel: &mut Option<model::Id>,
	download: &mut DownloadUi,
	audio: &mut crate::audio::AudioUi,
	mut video: Option<&mut crate::video::VideoUi>,
	profile: &mut crate::profiles::ProfileSession,
	state: &client_core::State,
	card_surface: crate::design::MessageCardSurface,
	body_revealed: Option<u32>,
	linked_sticker: Option<model::Id>,
) -> (Option<Gif>, Option<egui::Rect>, bool) {
	let mut incomplete = false;
	if message.embeds_suppressed {
		return (None, None, false);
	}
	if matches!(
		card_surface,
		crate::design::MessageCardSurface::Conversation
	) && let Some(emoji) = message_emoji(ui.ctx(), message)
	{
		let response = ui
			.scope(|ui| {
				image_preview(
					ui,
					message.id,
					&emoji,
					egui::Vec2::splat(crate::attachments::EMOJI_DISPLAY_EDGE),
					images,
					download,
					state.demo,
				);
			})
			.response;
		return (None, Some(response.rect), false);
	}
	let source = crate::mentions::MentionSource {
		state,
		channel: message.channel,
	};
	let demo = state.demo;
	let mut favorite_action = None;
	let mut first_card_rect: Option<egui::Rect> = None;
	let mut index = 0;
	// Hidden linked artwork stays text in the body, so its preview row must remain.
	let media_links_hidden =
		crate::folded_media::hidden(ui.ctx(), crate::folded_media::Kind::LinkedMedia);
	let split_kinds = split_kinds(ui.ctx());
	while index < message.embeds.len() {
		let count = gallery_len(&message.embeds[index..], split_kinds);
		let group = &message.embeds[index..index + count];
		let embed = &group[0];
		if is_poll_result(embed)
			|| sticker_preview(embed, linked_sticker)
			|| !media_links_hidden && inline_emoji_preview(embed, message, cache, body_revealed)
		{
			index += count;
			continue;
		}
		let source_url = source_fallback(message, embed, cache, body_revealed.is_some());
		if !matches!(
			embed.kind.as_str(),
			"rich" | "article" | "link" | "image" | "video" | "gifv"
		) && soundcloud_track(embed)
			.or_else(|| audio_link(embed))
			.is_none()
		{
			incomplete = true;
			if !has_preview_content(embed) && source_url.is_none() {
				index += count;
				continue;
			}
		}
		if crate::folded_media::folded(ui.ctx(), fold_kind(embed), message.id, || {
			crate::folded_media::Item::embeds(index, group)
		}) {
			ui.push_id(("embed", index), |ui| {
				folded_row(ui, message, (index, group), opening);
			});
			index += count;
			continue;
		}
		ui.push_id(("embed", index), |ui| {
			if count > 1 && inline_image(embed).is_some() {
				gallery(ui, group, images, message.id, download, demo);
				if first_card_rect.is_none() {
					first_card_rect = Some(ui.min_rect());
				}
				if let Some(url) = &source_url {
					link(
						ui,
						&crate::i18n::translate("embeds-link-open-link"),
						Some(url),
						opening,
						false,
					);
				}
				if group.iter().any(|e| e.limited) {
					ui.small(crate::i18n::translate("embeds-show-embed-display-limited"));
				}
				ui.add_space(6.0);
				return;
			}
			if let Some(image) = inline_image(embed) {
				let gif = gif_for_embed(embed, &state.gifs);
				let painted = images.show_gif_embed(
					ui,
					embed,
					gif.as_ref(),
					egui::vec2(
						ui.available_width()
							.min(crate::avatars::media::MEDIA_MAX_WIDTH),
						crate::avatars::media::MEDIA_MAX_HEIGHT,
					),
					demo,
				);
				if first_card_rect.is_none() {
					first_card_rect = Some(painted.rect);
				}
				let response =
					ui.interact(painted.rect, painted.id.with("media"), egui::Sense::click());
				response.widget_info(|| {
					egui::WidgetInfo::labeled(
						egui::Role::Button,
						ui.is_enabled(),
						crate::i18n::translate("embeds-show-open-image"),
					)
				});
				embed_context_menu(&response, image, download, demo);
				let star = gif.map(|gif| {
					let favorite = state.is_gif_favorite(&gif);
					let star =
						favorite_star(ui, &response, favorite, images.gifs_playing(ui.ctx()));
					if star.clicked() {
						favorite_action = Some(gif);
					}
					star
				});
				if !star
					.as_ref()
					.is_some_and(|star| star.hovered() || star.clicked())
					&& response
						.on_hover_text(crate::i18n::translate("embeds-show-open-image-2"))
						.clicked()
				{
					download.view_embed(message.id, image);
				}
				if let Some(url) = &source_url {
					link(
						ui,
						&crate::i18n::translate("embeds-link-open-link"),
						Some(url),
						opening,
						false,
					);
				}
				ui.add_space(6.0);
				return;
			}
			let colors = crate::design::palette(ui);
			let color = embed.color.map_or(colors.accent, |c| {
				egui::Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
			});
			let width = ui.available_width().min(480.0);
			let frame = egui::Frame::new()
				.fill(card_surface.fill(ui, colors.raised))
				.stroke(crate::design::message_card_stroke(ui))
				.corner_radius(5)
				.inner_margin(12)
				.show(ui, |ui| {
					ui.set_width((width - 24.0).max(1.0));
					let track = soundcloud_track(embed)
						.or_else(|| audio_link(embed))
						.filter(|_| count == 1);
					// Size independently of the remaining timeline viewport. A card with a player
					// beneath its artwork may stand taller.
					let bound = if track.is_some() {
						640.0 + TRACK_PLAYER_HEIGHT
					} else {
						640.0
					};
					ui.set_max_height(bound);
					// Bound exceptional cards' geometry; normal cards grow to their content height.
					egui::ScrollArea::vertical()
						.id_salt("embed-content")
						.max_height(bound)
						.auto_shrink([false, true])
						.show(ui, |ui| {
							let part = 1 + index as u16 * 64;
							let playable =
								video_attachment(embed).filter(|_| count == 1 && video.is_some());
							let large =
								large_thumbnail(embed).filter(|_| count == 1 && playable.is_none());
							// A played card's artwork is its player's face, whatever its size.
							let artwork =
								large.or_else(|| track.as_ref().and(preview(&embed.thumbnail)));
							let thumbnail = preview(&embed.thumbnail).filter(|_| {
								playable.is_none()
									&& track.is_none()
									&& large.is_none()
									&& ui.available_width() >= 300.0
							});
							let body_width = (ui.available_width()
								- if thumbnail.is_some() { 96.0 } else { 0.0 })
							.max(1.0);
							ui.horizontal_top(|ui| {
								ui.vertical(|ui| {
									ui.set_width(body_width);
									// Space the text sections only when a preceding section was drawn.
									ui.spacing_mut().item_spacing.y = 0.0;
									let mut gap = 0.0;
									if let Some(provider) =
										embed.provider.as_ref().filter(|p| !p.name.is_empty())
									{
										link(
											ui,
											&provider.name,
											provider.url.as_deref(),
											opening,
											false,
										);
										gap = 4.0;
									}
									if let Some(author) = embed
										.author
										.as_ref()
										.filter(|a| !a.name.is_empty() || a.icon.is_some())
									{
										ui.add_space(gap);
										// The author link only underlines on hover.
										ui.horizontal_wrapped(|ui| {
											ui.spacing_mut().item_spacing.x = 8.0;
											if let Some(icon) = &author.icon {
												images.show_media(
													ui,
													icon,
													egui::vec2(24.0, 24.0),
													demo,
													Surface::Inline,
												);
											}
											author_name(ui, author, opening, colors.text_strong);
										});
										gap = 8.0;
									}
									if let Some(title) =
										embed.title.as_deref().filter(|title| !title.is_empty())
									{
										ui.add_space(gap);
										link(ui, title, embed.url.as_deref(), opening, true);
										gap = EMBED_TITLE_DESCRIPTION_GAP;
									}
									if let Some(description) =
										embed.description.as_deref().filter(|text| !text.is_empty())
									{
										ui.add_space(gap);
										text(
											ui,
											message,
											(part, description),
											cache,
											opening,
											channel,
											profile,
											card_surface,
											(images, demo, &state.guilds, &source),
											false,
										);
									}
								});
								if let Some(image) = thumbnail {
									image_preview(
										ui,
										message.id,
										image,
										egui::vec2(84.0, 84.0),
										images,
										download,
										demo,
									);
								}
							});
							let mut field = 0;
							while field < embed.fields.len() {
								let columns = if ui.available_width() >= 360.0 {
									3
								} else if ui.available_width() >= 240.0 {
									2
								} else {
									1
								};
								let count = if embed.fields[field].inline {
									embed.fields[field..]
										.iter()
										.take_while(|f| f.inline)
										.take(columns)
										.count()
								} else {
									1
								};
								ui.columns(count, |columns| {
									for (offset, column) in columns.iter_mut().enumerate() {
										let f = &embed.fields[field + offset];
										// Each field gets its own id namespace: unlike the cache
										// key above, egui's auto-assigned widget ids aren't
										// namespaced by field index, so adjacent fields can
										// otherwise collide and clash (visible as egui's debug
										// "used the same ID" warning in debug builds).
										column.push_id(field + offset, |column| {
											// Names take the same inline markdown as values, so
											// custom emoji and shortcodes render. Ids 32.. of the
											// embed's 64 are reserved for them (values use 1..=25);
											// the own id scope keeps their selection apart.
											if !f.name.trim().is_empty() {
												column.push_id("name", |column| {
													text(
														column,
														message,
														(
															part + 32 + (field + offset) as u16,
															&f.name,
														),
														cache,
														opening,
														channel,
														profile,
														card_surface,
														(images, demo, &state.guilds, &source),
														true,
													);
												});
											}
											text(
												column,
												message,
												(part + 1 + (field + offset) as u16, &f.value),
												cache,
												opening,
												channel,
												profile,
												card_surface,
												(images, demo, &state.guilds, &source),
												false,
											);
										});
									}
								});
								field += count;
							}
							if count > 1 {
								gallery(ui, group, images, message.id, download, demo);
							} else if let Some(clip) = &track {
								audio_embed_player(
									ui, message, embed, clip, artwork, images, audio, download,
									opening, demo,
								);
							} else if let (Some(attachment), Some(video)) =
								(&playable, video.as_deref_mut())
							{
								video.show(
									ui,
									message,
									attachment,
									crate::video::VideoOrigin::Embed,
									download,
									opening,
									demo,
								);
							} else if let Some(image) = preview(&embed.image).or(large) {
								image_preview(
									ui,
									message.id,
									image,
									egui::vec2(
										ui.available_width(),
										crate::avatars::media::MEDIA_MAX_HEIGHT,
									),
									images,
									download,
									demo,
								);
							} else if let Some(clip) = clip_media(embed) {
								clip_preview(ui, clip, images, demo);
							}
							if playable.is_none()
								&& track.is_none()
								&& thumbnail.is_none()
								&& large.is_none()
								&& let Some(image) = preview(&embed.thumbnail)
							{
								image_preview(
									ui,
									message.id,
									image,
									egui::vec2(84.0, 84.0),
									images,
									download,
									demo,
								);
							}
							if playable.is_none()
								&& track.is_none()
								&& (embed.video.is_some()
									|| matches!(embed.kind.as_str(), "video" | "gifv"))
							{
								ui.small(crate::i18n::translate(
									"embeds-show-video-preview-playback-opens-in-your-browser",
								));
								link(
									ui,
									&crate::i18n::translate("embeds-open-video"),
									embed.url.as_deref().or_else(|| {
										embed.video.as_ref().and_then(|v| v.url.as_deref())
									}),
									opening,
									false,
								);
							}
							// One footer line, as on Discord: icon, text, then " • " and the
							// embed time in the chosen clock style.
							let when = embed.timestamp.as_deref().map(|raw| {
								time::OffsetDateTime::parse(
									raw,
									&time::format_description::well_known::Rfc3339,
								)
								.map_or_else(|_| raw.to_owned(), crate::local_time::calendar)
							});
							let footer_text = embed
								.footer
								.as_ref()
								.map(|footer| footer.text.as_str())
								.filter(|text| !text.is_empty());
							if footer_text.is_some() || when.is_some() {
								ui.add_space(4.0);
								ui.horizontal_wrapped(|ui| {
									ui.spacing_mut().item_spacing.x = 8.0;
									if let Some(icon) =
										embed.footer.as_ref().and_then(|f| f.icon.as_ref())
									{
										images.show_media(
											ui,
											icon,
											egui::vec2(20.0, 20.0),
											demo,
											Surface::Inline,
										);
									}
									let line = match (footer_text, when.as_deref()) {
										(Some(text), Some(when)) => format!("{text} • {when}"),
										(Some(text), None) => text.to_owned(),
										(None, Some(when)) => when.to_owned(),
										(None, None) => String::new(),
									};
									let mut text =
										RichText::new(line).size(12.0).color(colors.muted);
									if source_url.is_some() {
										text = text.underline();
									}
									let response = ui.add(
										egui::Label::new(text)
											.wrap()
											.selectable(source_url.is_none())
											.sense(if source_url.is_some() {
												egui::Sense::click()
											} else {
												egui::Sense::hover()
											}),
									);
									if let Some(url) = &source_url {
										response.widget_info(|| {
											egui::WidgetInfo::labeled(
												egui::Role::Link,
												ui.is_enabled(),
												url,
											)
										});
										crate::markdown::link_menu(&response, url);
										if response
											.on_hover_text(url)
											.on_hover_cursor(egui::CursorIcon::PointingHand)
											.clicked()
										{
											*opening = Some(url.clone());
										}
									}
								});
							} else if let Some(url) = &source_url {
								link(
									ui,
									&crate::i18n::translate("embeds-link-open-link"),
									Some(url),
									opening,
									false,
								);
							}
							if group.iter().any(|e| e.limited) {
								ui.small(crate::i18n::translate(
									"embeds-show-embed-display-limited",
								));
							}
						});
				});
			if first_card_rect.is_none() {
				first_card_rect = Some(frame.response.rect);
			}
			ui.painter().line_segment(
				[
					frame.response.rect.left_top() + egui::vec2(1.5, 5.0),
					frame.response.rect.left_bottom() - egui::vec2(-1.5, 5.0),
				],
				egui::Stroke::new(3.0, color),
			);
			ui.add_space(6.0);
		});
		index += count;
	}
	(favorite_action, first_card_rect, incomplete)
}
pub fn estimated_height(
	message: &Message,
	linked_sticker: Option<model::Id>,
	cache: &mut FormatCache,
	body_revealed: Option<u32>,
) -> f32 {
	let embeds = &message.embeds;
	let mut height = 0.0;
	let mut index = 0;
	while index < embeds.len() {
		// An estimate: it ignores folding, and so the split too.
		let count = gallery_len(&embeds[index..], false);
		let e = &embeds[index];
		if sticker_preview(e, linked_sticker)
			|| inline_emoji_preview(e, message, cache, body_revealed)
		{
			index += count;
			continue;
		}
		let video = video_attachment(e).filter(|_| count == 1);
		let track = soundcloud_track(e)
			.or_else(|| audio_link(e))
			.filter(|_| count == 1);
		let image_height = if count > 1 {
			gallery_rect(count, count - 1, 456.0).bottom()
		} else if track.is_some() {
			crate::avatars::media::MEDIA_MAX_HEIGHT + TRACK_PLAYER_HEIGHT
		} else if let Some(video) = &video {
			crate::video::estimated_height(video, 456.0)
		} else if preview(&e.image).is_some()
			|| large_thumbnail(e).is_some()
			|| clip_media(e).is_some()
		{
			200.0
		} else {
			0.0
		};
		height += if e.kind == "poll_result" {
			72.0
		} else if inline_image(e).is_some() {
			let source = if e.kind == "image" && e.url.is_some() {
				20.0
			} else {
				0.0
			};
			(if count > 1 { image_height + 6.0 } else { 206.0 }) + source
		} else {
			let mut lines = 0.0;
			if e.provider
				.as_ref()
				.is_some_and(|provider| !provider.name.is_empty())
			{
				lines += 1.0;
			}
			if e.author.is_some() {
				lines += 1.0;
			}
			let title = e.title.as_deref().filter(|title| !title.is_empty());
			let description = e.description.as_deref().filter(|text| !text.is_empty());
			if let Some(title) = title {
				lines += title
					.lines()
					.map(|line| line.chars().count().div_ceil(48).max(1) as f32)
					.sum::<f32>();
			}
			if let Some(description) = description {
				lines += description
					.lines()
					.map(|line| (line.chars().count() as f32 / 48.0).ceil().max(1.0))
					.sum::<f32>();
			}
			if e.footer
				.as_ref()
				.is_some_and(|footer| !footer.text.is_empty())
				|| e.timestamp.is_some()
				|| (e.url.is_some()
					&& e.title.as_deref().is_none_or(str::is_empty)
					&& e.video.is_none()
					&& !matches!(e.kind.as_str(), "video" | "gifv"))
			{
				lines += 1.0;
			}
			if lines == 0.0 {
				lines = 1.0;
			}
			let gap = if title.is_some() && description.is_some() {
				EMBED_TITLE_DESCRIPTION_GAP
			} else {
				0.0
			};
			let text = 24.0 + lines * 20.0 + gap + 6.0;
			let thumb = if e.thumbnail.is_some() && large_thumbnail(e).is_none() && video.is_none()
			{
				114.0
			} else {
				0.0
			};
			(text.max(thumb) + e.fields.len() as f32 * 44.0 + image_height).min(
				if track.is_some() {
					664.0 + TRACK_PLAYER_HEIGHT
				} else {
					664.0
				},
			)
		};
		index += count;
	}
	height
}

#[cfg(test)]
mod tests {
	use super::*;

	fn text_bounds(shape: &egui::Shape, label: &str) -> Option<egui::Rect> {
		match shape {
			egui::Shape::Text(text) if text.galley.job.text == label => {
				Some(text.galley.rect.translate(text.pos.to_vec2()))
			}
			egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| text_bounds(shape, label)),
			_ => None,
		}
	}

	#[test]
	fn embed_description_is_separated_from_its_title() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let author = "Build automation";
		let title = "Release preview";
		let description = "Details about the preview.";
		let mut message = test_support::message(1, model::Id(2));
		message.content.clear();
		message.embeds = vec![Embed {
			kind: "rich".into(),
			author: Some(model::EmbedAuthor {
				name: author.into(),
				..Default::default()
			}),
			title: Some(title.into()),
			description: Some(description.into()),
			..Default::default()
		}];
		let state = client_core::State::default();
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(520.0, 460.0),
				)),
				..Default::default()
			},
			|ui| {
				show(
					ui,
					&message,
					&mut FormatCache::default(),
					&mut Avatars::default(),
					&mut None,
					&mut None,
					&mut DownloadUi::default(),
					&mut crate::audio::AudioUi::default(),
					None,
					&mut crate::profiles::ProfileSession::default(),
					&state,
					crate::design::MessageCardSurface::Conversation,
					None,
					None,
				);
			},
		);
		let bounds = |label| {
			output
				.shapes
				.iter()
				.find_map(|shape| text_bounds(&shape.shape, label))
				.expect(label)
		};
		let author = bounds(author);
		let title = bounds(title);
		let description = bounds(description);
		assert!(description.top() - title.bottom() > title.top() - author.bottom());
		output.drop_without_applying_deltas();
	}

	/// A channel mention inside an embed is a real destination, not decoration: clicking
	/// the pill must reach the caller's channel output just like a mention in the body.
	#[test]
	fn channel_mention_in_an_embed_description_reports_its_destination() {
		fn containing(shape: &egui::Shape, needle: &str) -> Option<egui::Rect> {
			match shape {
				egui::Shape::Text(text) if text.galley.job.text.contains(needle) => {
					Some(text.galley.rect.translate(text.pos.to_vec2()))
				}
				egui::Shape::Vec(shapes) => {
					shapes.iter().find_map(|shape| containing(shape, needle))
				}
				_ => None,
			}
		}

		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut message = test_support::message(1, model::Id(2));
		message.content.clear();
		message.embeds = vec![Embed {
			kind: "rich".into(),
			description: Some("Channel: <#20>".into()),
			..Default::default()
		}];
		let state = test_support::demo_state();
		let mut cache = FormatCache::default();
		let mut images = Avatars::default();
		let mut opening = None;
		let mut channel = None;
		let mut download = DownloadUi::default();
		let mut audio = crate::audio::AudioUi::default();
		let mut profile = crate::profiles::ProfileSession::default();
		let mut clock = 0.0;
		let mut draw = |events: Vec<egui::Event>| {
			clock += 1.0;
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(520.0, 460.0),
					)),
					time: Some(clock),
					events,
					..Default::default()
				},
				|ui| {
					show(
						ui,
						&message,
						&mut cache,
						&mut images,
						&mut opening,
						&mut channel,
						&mut download,
						&mut audio,
						None,
						&mut profile,
						&state,
						crate::design::MessageCardSurface::Conversation,
						None,
						None,
					);
				},
			)
		};
		let first = draw(vec![]);
		let pill = first
			.shapes
			.iter()
			.find_map(|shape| containing(&shape.shape, "getting-started"))
			.expect("the channel pill renders its name");
		let click = pill.center();
		first.drop_without_applying_deltas();
		let second = draw(vec![
			egui::Event::PointerMoved(click),
			egui::Event::PointerButton {
				pos: click,
				button: egui::PointerButton::Primary,
				pressed: true,
				modifiers: egui::Modifiers::NONE,
			},
			egui::Event::PointerButton {
				pos: click,
				button: egui::PointerButton::Primary,
				pressed: false,
				modifiers: egui::Modifiers::NONE,
			},
		]);
		second.drop_without_applying_deltas();
		drop(draw);
		assert_eq!(channel, Some(model::Id(20)));
	}

	/// A link that resolves to a hosted clip carries no poster. Discord's proxied file plays
	/// in the card; without one the card paints the clip's frames.
	#[test]
	fn a_video_card_without_a_poster_plays_or_shows_its_clip() {
		let mut embed = Embed {
			kind: "video".into(),
			url: Some("https://example.org/reels/synthetic/".into()),
			video: Some(model::EmbedMedia {
				url: Some("https://example.org/reels/synthetic/clip.mp4".into()),
				proxy_url: Some(
					"https://images-ext-1.discordapp.net/external/synthetic-proxy-hash/https/example.org/reels/synthetic/clip.mp4"
						.into(),
				),
				width: 640,
				height: 1136,
				..Default::default()
			}),
			..Default::default()
		};
		let clip = clip_media(&embed).expect("the clip is the card's media");
		assert_eq!((clip.width, clip.height), (640, 1136));
		let render = |embed: &Embed| {
			let mut message = test_support::message(1, model::Id(2));
			message.content = embed.url.clone().unwrap();
			message.embeds = vec![embed.clone()];
			let mut images = Avatars::default();
			let mut video = crate::video::VideoUi::default();
			let output = egui::Context::default().run_ui(egui::RawInput::default(), |ui| {
				show(
					ui,
					&message,
					&mut FormatCache::default(),
					&mut images,
					&mut None,
					&mut None,
					&mut DownloadUi::default(),
					&mut crate::audio::AudioUi::default(),
					Some(&mut video),
					&mut crate::profiles::ProfileSession::default(),
					&client_core::State::default(),
					crate::design::MessageCardSurface::Conversation,
					Some(0),
					None,
				);
			});
			let open_video = crate::i18n::translate("embeds-open-video");
			let has_browser_link = output
				.shapes
				.iter()
				.any(|shape| text_bounds(&shape.shape, &open_video).is_some());
			output.drop_without_applying_deltas();
			(
				images.take_requests(),
				std::mem::take(&mut video.poster_queue),
				has_browser_link,
			)
		};
		// The proxied file is the card's player: one idle poster request, no image fetch.
		let player = video_attachment(&embed).expect("a proxied file plays inline");
		assert_eq!((player.media.width, player.media.height), (640, 1136));
		assert_eq!(player.filename, "clip.mp4");
		let (requests, posters, browser_link) = render(&embed);
		assert_eq!(posters, [(player, crate::video::VideoOrigin::Embed)]);
		assert!(!browser_link);
		assert!(!requests.iter().any(|request| request.ends_with("clip.mp4")));
		// The player's "Open original…" replaces the card's browser link, so a clip without its
		// own URL still opens the linked page.
		let mut bare = embed.clone();
		bare.video.as_mut().unwrap().url = None;
		assert_eq!(video_attachment(&bare).unwrap().media.url, embed.url);
		// A GIF video keeps its looping preview.
		embed.kind = "gifv".into();
		assert!(video_attachment(&embed).is_none());
		embed.kind = "video".into();
		// A poll result is its own card, and an inline picture or an audio player takes the
		// card, so none of their clips is a player.
		let poll = Embed {
			kind: "poll_result".into(),
			..embed.clone()
		};
		assert!(video_attachment(&poll).is_none());
		let picture = Embed {
			kind: "image".into(),
			thumbnail: Some(model::EmbedMedia::default()),
			..embed.clone()
		};
		assert!(video_attachment(&picture).is_none());
		let track = Embed {
			audio: Some(model::EmbedMedia {
				proxy_url: Some(
					"https://media.discordapp.net/external/synthetic-proxy-hash/https/example.org/track.mp3"
						.into(),
				),
				..Default::default()
			}),
			..embed.clone()
		};
		assert!(video_attachment(&track).is_none());
		// A proxied hosted player page is not a file the decoders open; WebM is.
		let proxied = |path: &str| {
			let mut embed = embed.clone();
			embed.video.as_mut().unwrap().proxy_url = Some(format!(
				"https://images-ext-1.discordapp.net/external/synthetic-proxy-hash/https/{path}"
			));
			video_attachment(&embed).is_some()
		};
		assert!(!proxied("www.youtube.com/embed/synthetic"));
		assert!(proxied("example.org/clip.WebM?tag=1"));
		// The source query encoded in its own segment or after the name, as Reddit links carry.
		assert!(proxied(
			"%3Fm%3DDASHPlaylist.mpd%26v%3D1/https/packaged-media.example/abc/pb/m2-res_1080p.mp4"
		));
		assert!(proxied(
			"packaged-media.example/abc/pb/m2-res_1080p.mp4%3Fm%3DDASHPlaylist.mpd%26v%3D1"
		));
		// The origin itself is not a permitted frame source. Keep the browser link, not
		// a player which fails or a media request the worker would discard.
		for proxy in [
			None,
			Some("https://www.youtube.com/embed/synthetic.mp4"),
			Some(
				"https://images-ext-1.discordapp.net.evil.test/external/abcdefghijklmnop/https/a/b.mp4",
			),
			Some("https://media.discordapp.net/api/v10/clip.mp4"),
			Some("https://media.discordapp.net/external/short/https/example.org/clip.mp4"),
			Some("https://user@media.discordapp.net/attachments/1/2/clip.mp4"),
			Some("https://media.discordapp.net/attachments/1/2/clip.mp4#fragment"),
		] {
			embed.video.as_mut().unwrap().proxy_url = proxy.map(str::to_owned);
			assert!(video_attachment(&embed).is_none(), "{proxy:?}");
			assert!(clip_media(&embed).is_none(), "{proxy:?}");
			let (requests, posters, browser_link) = render(&embed);
			assert!(requests.is_empty() && posters.is_empty(), "{proxy:?}");
			assert!(browser_link, "{proxy:?}");
		}
		// A malformed gifv without an image must not hide the message link or start a clip.
		embed.kind = "gifv".into();
		assert!(inline_image(&embed).is_none());
		let (requests, posters, browser_link) = render(&embed);
		assert!(requests.is_empty() && posters.is_empty() && browser_link);
		embed.kind = "video".into();
		// An allowed GIF-provider clip still has a frame preview without a Discord proxy.
		let video = embed.video.as_mut().unwrap();
		video.proxy_url = None;
		video.url = Some("https://media.tenor.com/synthetic/clip.mp4".into());
		assert!(video_attachment(&embed).is_none());
		assert!(clip_media(&embed).is_some());
		let (requests, posters, browser_link) = render(&embed);
		assert!(posters.is_empty());
		assert!(browser_link);
		assert!(requests.iter().any(|request| request.ends_with("clip.mp4")));
		// A card with a picture keeps its poster or bot thumbnail instead.
		embed.thumbnail = Some(model::EmbedMedia {
			url: Some("https://media.discordapp.net/attachments/1/2/poster.png".into()),
			..Default::default()
		});
		assert!(clip_media(&embed).is_none());
		embed.thumbnail = None;
		// Nothing to fetch is not a preview area.
		embed.video = Some(model::EmbedMedia::default());
		assert!(clip_media(&embed).is_none());
	}

	#[test]
	fn rejected_motion_file_in_an_image_card_keeps_its_source_link() {
		let rejected = model::EmbedMedia {
			url: Some("https://example.org/clip.mp4".into()),
			proxy_url: Some(
				"https://media.discordapp.net/external/short/https/example.org/clip.mp4".into(),
			),
			width: 640,
			height: 320,
			..Default::default()
		};
		let valid = model::EmbedMedia {
			url: Some("https://media.discordapp.net/attachments/1/2/poster.png".into()),
			..rejected.clone()
		};
		let embed = Embed {
			kind: "image".into(),
			url: Some("https://example.org/clip.mp4".into()),
			image: Some(rejected.clone()),
			..Default::default()
		};
		let render = |embed: &Embed, animate: bool| {
			let mut message = test_support::message(1, model::Id(2));
			message.content = "A caption".into();
			message.embeds = vec![embed.clone()];
			let mut images = Avatars::default();
			images.set_animation(animate);
			let output = egui::Context::default().run_ui(egui::RawInput::default(), |ui| {
				show(
					ui,
					&message,
					&mut FormatCache::default(),
					&mut images,
					&mut None,
					&mut None,
					&mut DownloadUi::default(),
					&mut crate::audio::AudioUi::default(),
					None,
					&mut crate::profiles::ProfileSession::default(),
					&client_core::State::default(),
					crate::design::MessageCardSurface::Conversation,
					Some(0),
					None,
				);
			});
			let key = if embed.kind == "gifv" {
				"embeds-open-video"
			} else {
				"embeds-link-open-link"
			};
			let label = crate::i18n::translate(key);
			let browser_link = output
				.shapes
				.iter()
				.any(|shape| text_bounds(&shape.shape, &label).is_some());
			output.drop_without_applying_deltas();
			(images.take_requests(), browser_link)
		};
		for animate in [false, true] {
			for rejected_card in [
				embed.clone(),
				Embed {
					image: None,
					thumbnail: Some(rejected.clone()),
					..embed.clone()
				},
				Embed {
					image: Some(model::EmbedMedia {
						url: Some("https://example.org/unsupported.png".into()),
						proxy_url: None,
						..rejected.clone()
					}),
					..embed.clone()
				},
			] {
				assert!(inline_image(&rejected_card).is_none());
				assert_eq!(render(&rejected_card, animate), (Vec::new(), true));
			}
			let with_poster = Embed {
				thumbnail: Some(valid.clone()),
				..embed.clone()
			};
			assert!(inline_image(&with_poster).is_some());
			let (requests, _) = render(&with_poster, animate);
			assert_eq!(requests.len(), 1);
			assert!(requests[0].ends_with("/poster.png"));
		}
		// A short raw proxy URL can grow beyond the rendition limit after encoding.
		// Reject it at card admission, not only when building the media request.
		let prefix =
			"https://images-ext-1.discordapp.net/external/synthetic-proxy-hash/https/example.org/";
		let oversized_path = "a ".repeat(800);
		for (kind, extension) in [("image", "png"), ("gifv", "mp4")] {
			let media = |tail: &str| model::EmbedMedia {
				url: None,
				proxy_url: Some(format!("{prefix}{tail}.{extension}")),
				..rejected.clone()
			};
			let card = |media: model::EmbedMedia| Embed {
				kind: kind.into(),
				image: (kind == "image").then(|| media.clone()),
				video: (kind == "gifv").then_some(media),
				..embed.clone()
			};
			for animate in [false, true] {
				let overlong = card(media(&oversized_path));
				assert!(inline_image(&overlong).is_none());
				assert_eq!(render(&overlong, animate), (Vec::new(), true));
				let short = card(media("a b"));
				assert!(inline_image(&short).is_some());
				let (requests, _) = render(&short, animate);
				assert_eq!(requests.len(), 1);
				assert!(requests[0].ends_with(&format!("a%20b.{extension}")));
				// Parsing is longer than 2048 bytes, but the rendition removes sizing.
				let mut sized = media("a b");
				sized
					.proxy_url
					.as_mut()
					.unwrap()
					.push_str(&format!("?width={}", "a ".repeat(800)));
				let (requests, _) = render(&card(sized), animate);
				assert_eq!(requests.len(), 1);
				assert!(requests[0].ends_with(&format!("a%20b.{extension}")));
			}
		}
		// A direct provider clip has a narrower limit than a Discord proxy.
		// Its raw URL passes provider validation but the encoded rendition does not.
		let provider = Embed {
			kind: "gifv".into(),
			image: None,
			video: Some(model::EmbedMedia {
				url: Some(format!("https://c.tenor.com/{}.mp4", "<".repeat(170))),
				proxy_url: None,
				..rejected.clone()
			}),
			..embed.clone()
		};
		for animate in [false, true] {
			assert!(inline_image(&provider).is_none());
			assert_eq!(render(&provider, animate), (Vec::new(), true));
			let mut with_proxy = provider.clone();
			with_proxy.video.as_mut().unwrap().proxy_url = Some(format!("{prefix}clip.mp4"));
			let (requests, _) = render(&with_proxy, animate);
			assert_eq!(requests.len(), 1);
			assert!(requests[0].ends_with(&format!("{prefix}clip.mp4")));
			let mut short = provider.clone();
			short.video.as_mut().unwrap().url = Some("https://c.tenor.com/a<b.mp4".into());
			let (requests, _) = render(&short, animate);
			assert_eq!(requests.len(), 1);
			assert!(requests[0].ends_with("https://c.tenor.com/a%3Cb.mp4"));
		}
		// Raw service artwork embeds, without special inline body reconstruction.
		for (kind, source) in [
			("image", "https://cdn.discordapp.com/stickers/7.gif"),
			("gifv", "https://media.discordapp.net/emojis/123.gif"),
		] {
			let artwork = Embed {
				kind: kind.into(),
				image: Some(model::EmbedMedia {
					url: Some(source.into()),
					proxy_url: None,
					..rejected.clone()
				}),
				..embed.clone()
			};
			assert!(inline_image(&artwork).is_some());
			for animate in [false, true] {
				let (requests, _) = render(&artwork, animate);
				assert_eq!(requests.len(), 1);
				assert!(requests[0].ends_with(source));
				assert!(requests[0].starts_with(if animate { "media:ia:" } else { "media:is:" }));
			}
		}
		// A valid original still must win over an invalid proxy.
		let malformed_proxy = Embed {
			image: Some(model::EmbedMedia {
				url: Some("https://cdn.discordapp.com/attachments/1/2/3/poster.png".into()),
				proxy_url: Some("https://example.org/unsupported.png".into()),
				..rejected
			}),
			..embed
		};
		let (requests, _) = render(&malformed_proxy, false);
		assert_eq!(requests.len(), 1);
		assert!(requests[0].ends_with("/attachments/1/2/3/poster.png"));
	}

	/// A SoundCloud link arrives as a `video` card whose "video" is the hosted player page and
	/// whose thumbnail is the square track artwork. Nothing in it is a file the player can
	/// open, and the card shows the artwork as its image.
	#[test]
	fn a_video_card_shows_its_square_artwork_and_gets_no_player() {
		let embed = Embed {
			kind: "video".into(),
			title: Some("Synthetic track (prod synthetic)".into()),
			url: Some("https://example.com/synthetic/soundcloud-track".into()),
			provider: Some(model::EmbedAuthor {
				name: "SoundCloud (synthetic)".into(),
				url: Some("https://example.com/".into()),
				..Default::default()
			}),
			thumbnail: Some(model::EmbedMedia {
				url: Some("https://example.com/synthetic/artwork-t500x500.jpg".into()),
				proxy_url: Some(
					"https://images-ext-1.discordapp.net/external/abcdefghijklmnop/https/example.com/synthetic/artwork-t500x500.jpg"
						.into(),
				),
				width: 500,
				height: 500,
				..Default::default()
			}),
			video: Some(model::EmbedMedia {
				url: Some(
					"https://player.example.com/player/?url=https%3A%2F%2Fapi.example.com%2Ftracks%2F1&auto_play=false"
						.into(),
				),
				width: 435,
				height: 400,
				..Default::default()
			}),
			..Default::default()
		};
		// The hosted player page is not a clip: no clip preview.
		assert!(clip_media(&embed).is_none());
		let artwork = large_thumbnail(&embed).expect("square artwork is the card's image");
		assert_eq!((artwork.width, artwork.height), (500, 500));
		// A bot card keeps the same picture as its side thumbnail.
		let mut rich = embed.clone();
		rich.kind = "rich".into();
		assert!(large_thumbnail(&rich).is_none());
		// The card asks for the artwork once, at image size, not as the 84 px side thumbnail.
		let mut message = test_support::message(1, model::Id(2));
		message.content = embed.url.clone().unwrap();
		message.attachments.clear();
		message.embeds = vec![embed];
		let mut images = Avatars::default();
		egui::Context::default()
			.run_ui(egui::RawInput::default(), |ui| {
				show(
					ui,
					&message,
					&mut FormatCache::default(),
					&mut images,
					&mut None,
					&mut None,
					&mut DownloadUi::default(),
					&mut crate::audio::AudioUi::default(),
					None,
					&mut crate::profiles::ProfileSession::default(),
					&client_core::State::default(),
					crate::design::MessageCardSurface::Conversation,
					Some(0),
					None,
				);
			})
			.drop_without_applying_deltas();
		let edges: Vec<u32> = images
			.take_requests()
			.iter()
			.filter(|request| request.contains("artwork"))
			.filter_map(|request| request.strip_prefix("media:is:"))
			.filter_map(|rest| rest.split_once(':'))
			.map(|(size, _)| {
				size.trim_start_matches('e')
					.split_once('x')
					.map_or(size, |(width, _)| width)
					.parse()
					.expect("numeric size")
			})
			.collect();
		assert_eq!(edges.len(), 1, "one artwork request at image size");
		assert!(edges[0] >= 300, "{}", edges[0]);
	}

	/// Everything Serein plays or draws from the linked file itself follows the linked-media
	/// switch; a hosted player that draws a page thumbnail stays a link preview.
	#[test]
	fn linked_media_covers_every_played_or_drawn_file() {
		let media = |url: &str| {
			Some(model::EmbedMedia {
				url: Some(url.into()),
				..Default::default()
			})
		};
		let soundcloud = model::Embed {
			kind: "rich".into(),
			video: media(
				"https://w.soundcloud.com/player/?url=https%3A%2F%2Fapi.soundcloud.com%2Ftracks%2F1",
			),
			..Default::default()
		};
		let bare_video = model::Embed {
			kind: "video".into(),
			video: media("https://media.tenor.com/synthetic/clip.mp4"),
			..Default::default()
		};
		let hosted_player = model::Embed {
			kind: "video".into(),
			thumbnail: media("https://media.discordapp.net/attachments/1/2/thumbnail.jpg"),
			..bare_video.clone()
		};
		assert!(linked_media(&soundcloud) && linked_media(&bare_video));
		assert_eq!(
			folded_target(&bare_video),
			Some("https://media.tenor.com/synthetic/clip.mp4")
		);
		// The card draws a clip or plays a proxied file whatever the embed's kind.
		let mut untagged = Embed {
			kind: "rich".into(),
			..bare_video.clone()
		};
		assert!(linked_media(&untagged));
		untagged.thumbnail = media("https://media.discordapp.net/attachments/1/2/thumbnail.jpg");
		untagged.video.as_mut().unwrap().proxy_url = Some(
			"https://images-ext-1.discordapp.net/external/synthetic-proxy-hash/https/example.org/clip.mp4".into(),
		);
		assert!(linked_media(&untagged));
		assert!(!linked_media(&hosted_player));
	}

	#[test]
	fn a_soundcloud_card_streams_only_the_hosted_players_own_track() {
		let card = |video: String| {
			soundcloud_track(&model::Embed {
				title: Some("Synthetic track".into()),
				video: Some(model::EmbedMedia {
					url: Some(video),
					..Default::default()
				}),
				..Default::default()
			})
		};
		let player =
			|track: &str| format!("https://w.soundcloud.com/player/?url={track}&visual=true");
		let plain = "https%3A%2F%2Fapi.soundcloud.com%2Ftracks%2F2420480568";
		let prefixed =
			"https%3A%2F%2Fapi.soundcloud.com%2Ftracks%2Fsoundcloud%253Atracks%253A2420480568";
		let clip = card(player(plain)).unwrap();
		assert_eq!(
			clip.media.url.as_deref(),
			Some("https://api.soundcloud.com/tracks/2420480568")
		);
		assert_eq!(clip.filename, "Synthetic track");
		// The service writes either address for one track, so both name one player.
		assert_eq!(card(player(prefixed)), Some(clip.clone()));
		// Anything but the hosted player's own track address names no stream.
		let other = [
			"https://soundcloud.example/player/?url=https%3A%2F%2Fapi.soundcloud.com%2Ftracks%2F1"
				.to_owned(),
			"https://user@w.soundcloud.com/player/?url=https%3A%2F%2Fapi.soundcloud.com%2Ftracks%2F1"
				.to_owned(),
			player("https%3A%2F%2Fapi.soundcloud.example%2Ftracks%2F1"),
			player("http%3A%2F%2Fapi.soundcloud.com%2Ftracks%2F1"),
			player("https%3A%2F%2Fapi.soundcloud.com%2Fplaylists%2F1"),
			player("https%3A%2F%2Fapi.soundcloud.com%2Ftracks%2F1%2Fstream"),
			player("https%3A%2F%2Fapi.soundcloud.com%2Ftracks%2F1%3Fsecret"),
			player("https%3A%2F%2Fapi.soundcloud.com%2Ftracks%2F"),
		];
		for video in &other {
			assert!(card(video.clone()).is_none(), "{video}");
		}
	}

	#[test]
	fn an_audio_link_plays_only_a_proxied_audio_file() {
		let card = |proxy: Option<String>| {
			audio_link(&model::Embed {
				kind: "audio".into(),
				audio: Some(model::EmbedMedia {
					url: Some("https://cdn.example.com/a/mix.mp3".into()),
					proxy_url: proxy,
					..Default::default()
				}),
				..Default::default()
			})
		};
		let proxy = "https://media.discordapp.net/external/synthetic-audio-hash/https/cdn.example.com/a/mix.mp3";
		let clip = card(Some(proxy.to_owned())).unwrap();
		assert_eq!(clip.filename, "mix.mp3");
		assert_eq!(clip.media.proxy_url.as_deref(), Some(proxy));
		assert_eq!(clip.size, 0, "an embed carries no size");
		// The file name may sit before the source query the proxy percent-encodes.
		assert_eq!(
			card(Some(format!("{proxy}%3Ftoken%3D1")))
				.expect("named before the query")
				.filename,
			"mix.mp3"
		);
		// A distinct file is a distinct player.
		assert_ne!(
			card(Some(proxy.replace("mix.mp3", "other.mp3")))
				.expect("another file")
				.id,
			clip.id
		);
		// Nothing plays without a proxied audio file.
		assert_eq!(card(None), None);
		assert_eq!(card(Some(proxy.replace("mix.mp3", "mix.pdf"))), None);
		assert_eq!(card(Some("https://cdn.example.com/a/mix.mp3".into())), None);
		assert_eq!(
			card(Some(
				"https://media.discordapp.net/avatars/1/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.mp3"
					.into()
			)),
			None
		);
		assert_eq!(
			card(Some(
				"https://media.discordapp.net/external/short/https/a/mix.mp3".into()
			)),
			None
		);
		assert!(
			card(Some(
				"https://cdn.discordapp.com/attachments/1/2/mix.mp3?ex=abc&hm=def".into()
			))
			.is_some()
		);
	}

	#[test]
	fn source_fallback_requires_a_safe_url_without_an_existing_source_action() {
		let mut message = test_support::message(1, model::Id(2));
		let mut embed = Embed {
			kind: "rich".into(),
			url: Some("https://example.org/post/1".into()),
			..Default::default()
		};
		let mut cache = FormatCache::default();
		assert_eq!(
			source_fallback(&message, &embed, &mut cache, true),
			embed.url
		);
		for content in [
			"https://example.org/post/1",
			"[Read the post](https://example.org/post/1)",
		] {
			message.content = content.into();
			assert_eq!(source_fallback(&message, &embed, &mut cache, true), None);
		}
		for content in [
			"https://example.org/post/12",
			"`https://example.org/post/1`",
		] {
			message.content = content.into();
			assert_eq!(
				source_fallback(&message, &embed, &mut cache, true),
				embed.url
			);
		}
		embed.title = Some("A linked title".into());
		assert_eq!(source_fallback(&message, &embed, &mut cache, true), None);
		embed.title = Some(String::new());
		embed.author = Some(model::EmbedAuthor {
			name: "Author".into(),
			url: embed.url.clone(),
			..Default::default()
		});
		assert_eq!(source_fallback(&message, &embed, &mut cache, true), None);
		embed.provider = embed.author.take();
		assert_eq!(source_fallback(&message, &embed, &mut cache, true), None);
		embed.provider = None;
		embed.kind = "video".into();
		assert_eq!(source_fallback(&message, &embed, &mut cache, true), None);
		embed.kind = "rich".into();
		embed.video = Some(model::EmbedMedia::default());
		assert_eq!(source_fallback(&message, &embed, &mut cache, true), None);
		embed.video = None;
		for url in [
			None,
			Some("javascript:alert(1)"),
			Some("https://user:password@example.org/post/1"),
		] {
			embed.url = url.map(str::to_owned);
			assert_eq!(source_fallback(&message, &embed, &mut cache, true), None);
		}
	}

	#[test]
	fn untitled_card_source_author_and_provider_open_and_copy_their_own_urls() {
		for footer in [true, false] {
			let source_label = crate::i18n::translate("embeds-link-open-link");
			for (label, url) in [
				(
					if footer { "X" } else { &source_label },
					"https://example.org/post/1",
				),
				("Author", "https://example.org/author"),
				("Provider", "https://example.org/provider"),
			] {
				let mut message = test_support::message(1, model::Id(2));
				message.content = "A post without its URL in the message".into();
				message.embeds = vec![Embed {
					kind: "rich".into(),
					url: Some("https://example.org/post/1".into()),
					author: Some(model::EmbedAuthor {
						name: "Author".into(),
						url: Some("https://example.org/author".into()),
						..Default::default()
					}),
					provider: Some(model::EmbedAuthor {
						name: "Provider".into(),
						url: Some("https://example.org/provider".into()),
						..Default::default()
					}),
					footer: footer.then(|| model::EmbedFooter {
						text: "X".into(),
						..Default::default()
					}),
					..Default::default()
				}];
				let ctx = egui::Context::default();
				let opening = std::cell::RefCell::new(None);
				let mut cache = FormatCache::default();
				let mut images = Avatars::default();
				let mut frame = |events| {
					ctx.run_ui(
						egui::RawInput {
							screen_rect: Some(egui::Rect::from_min_size(
								egui::Pos2::ZERO,
								egui::vec2(640.0, 700.0),
							)),
							events,
							..Default::default()
						},
						|ui| {
							show(
								ui,
								&message,
								&mut cache,
								&mut images,
								&mut opening.borrow_mut(),
								&mut None,
								&mut DownloadUi::default(),
								&mut crate::audio::AudioUi::default(),
								None,
								&mut crate::profiles::ProfileSession::default(),
								&client_core::State::default(),
								crate::design::MessageCardSurface::Conversation,
								Some(0),
								None,
							);
						},
					)
				};
				frame(vec![]).drop_without_applying_deltas();
				let output = frame(vec![]);
				let pos = output
					.shapes
					.iter()
					.find_map(|shape| text_bounds(&shape.shape, label))
					.expect(label)
					.center();
				output.drop_without_applying_deltas();
				for pressed in [true, false] {
					frame(vec![
						egui::Event::PointerMoved(pos),
						egui::Event::PointerButton {
							pos,
							button: egui::PointerButton::Primary,
							pressed,
							modifiers: egui::Modifiers::NONE,
						},
					])
					.drop_without_applying_deltas();
				}
				assert_eq!(
					opening.borrow().as_deref(),
					Some(url),
					"{label}, footer={footer}"
				);
				// Right-click offers the same URL to copy, without opening it.
				opening.replace(None);
				for pressed in [true, false] {
					frame(vec![
						egui::Event::PointerMoved(pos),
						egui::Event::PointerButton {
							pos,
							button: egui::PointerButton::Secondary,
							pressed,
							modifiers: egui::Modifiers::NONE,
						},
					])
					.drop_without_applying_deltas();
				}
				let copy_label = crate::i18n::translate("attachments-media-menu-copy-link");
				let output = frame(vec![]);
				let copy = output
					.shapes
					.iter()
					.find_map(|shape| text_bounds(&shape.shape, &copy_label))
					.unwrap_or_else(|| panic!("no copy action for {label}, footer={footer}"))
					.center();
				output.drop_without_applying_deltas();
				let mut copied = None;
				for pressed in [true, false] {
					let output = frame(vec![
						egui::Event::PointerMoved(copy),
						egui::Event::PointerButton {
							pos: copy,
							button: egui::PointerButton::Primary,
							pressed,
							modifiers: egui::Modifiers::NONE,
						},
					]);
					for command in &output.platform_output.commands {
						if let egui::OutputCommand::CopyText(text) = command {
							copied = Some(text.clone());
						}
					}
					output.drop_without_applying_deltas();
				}
				assert_eq!(copied.as_deref(), Some(url), "{label}, footer={footer}");
				assert!(opening.borrow().is_none(), "{label}, footer={footer}");
			}
		}
	}

	#[test]
	fn image_previews_dispatch_copy_and_save_without_opening_links() {
		for variant in 0..5 {
			for (copy, hide_media_links) in
				[(true, false), (false, false), (true, true), (false, true)]
			{
				let mut message = test_support::message(1, model::Id(2));
				let media = model::EmbedMedia {
					url: Some("https://cdn.discordapp.com/attachments/2/42/preview.png".into()),
					width: 160,
					height: 90,
					..Default::default()
				};
				message.embeds = vec![Embed {
					kind: match variant {
						0 | 4 => "image",
						1 => "gifv",
						_ => "rich",
					}
					.into(),
					url: Some("https://example.org/post".into()),
					image: (variant != 3).then(|| media.clone()),
					thumbnail: (variant == 3).then(|| media.clone()),
					..Default::default()
				}];
				if hide_media_links {
					message.content = message.embeds[0].url.clone().unwrap();
				}
				if variant == 4 {
					message.embeds.push(message.embeds[0].clone());
					message.embeds[0].image.as_mut().unwrap().url =
						Some("https://cdn.discordapp.com/attachments/2/43/other.png".into());
				}
				let ctx = egui::Context::default();
				let mut images = Avatars::default();
				let mut cache = FormatCache::default();
				let mut opening = None;
				let mut download = DownloadUi::default();
				let mut frame = |events| {
					ctx.run_ui(
						egui::RawInput {
							screen_rect: Some(egui::Rect::from_min_size(
								egui::Pos2::ZERO,
								egui::vec2(640.0, 700.0),
							)),
							events,
							..Default::default()
						},
						|ui| {
							let mut profile = crate::profiles::ProfileSession::default();
							assert!(
								show(
									ui,
									&message,
									&mut cache,
									&mut images,
									&mut opening,
									&mut None,
									&mut download,
									&mut crate::audio::AudioUi::default(),
									None,
									&mut profile,
									&client_core::State::default(),
									crate::design::MessageCardSurface::Conversation,
									(!hide_media_links || !standalone_media_links(&message))
										.then_some(0),
									None,
								)
								.0
								.is_none()
							);
						},
					)
				};
				frame(vec![]).drop_without_applying_deltas();
				let output = frame(vec![]);
				let pos = output
					.shapes
					.iter()
					.filter_map(|shape| match &shape.shape {
						egui::Shape::Rect(shape)
							if shape.corner_radius == egui::CornerRadius::same(5)
								&& shape.rect.width() > 40.0
								&& shape.rect.height() > 30.0 =>
						{
							Some(shape.rect.center())
						}
						_ => None,
					})
					.next_back()
					.expect("rendered image");
				assert_eq!(
					output.shapes.iter().any(|shape| matches!(&shape.shape,
						egui::Shape::Text(text) if text.galley.job.text == crate::i18n::translate("embeds-link-open-link")
					)),
					variant != 1 && (!hide_media_links || matches!(variant, 0 | 4)),
					"source action for media variant {variant}"
				);
				output.drop_without_applying_deltas();
				for pressed in [true, false] {
					frame(vec![
						egui::Event::PointerMoved(pos),
						egui::Event::PointerButton {
							pos,
							button: egui::PointerButton::Secondary,
							pressed,
							modifiers: egui::Modifiers::NONE,
						},
					])
					.drop_without_applying_deltas();
				}
				let output = frame(vec![]);
				let label = if copy {
					"Copy image"
				} else {
					"Save image as…"
				};
				let target = output
					.shapes
					.iter()
					.find_map(|shape| match &shape.shape {
						egui::Shape::Text(text) if text.galley.job.text == label => {
							Some(text.pos + text.galley.rect.center().to_vec2())
						}
						_ => None,
					})
					.unwrap_or_else(|| panic!("missing {label} for embed variant {variant}"));
				output.drop_without_applying_deltas();
				for pressed in [true, false] {
					frame(vec![
						egui::Event::PointerMoved(target),
						egui::Event::PointerButton {
							pos: target,
							button: egui::PointerButton::Primary,
							pressed,
							modifiers: egui::Modifiers::NONE,
						},
					])
					.drop_without_applying_deltas();
				}
				assert_eq!(download.embed_request, Some((media, copy)));
				assert!(
					download.request.is_none()
						&& download.copy_request.is_none()
						&& opening.is_none()
				);
			}
		}
	}

	fn gallery_embeds(count: usize) -> Vec<Embed> {
		(0..count)
			.map(|index| Embed {
				kind: "rich".into(),
				url: Some("https://example.com/gallery".into()),
				image: Some(model::EmbedMedia {
					url: Some(format!(
						"https://cdn.discordapp.com/attachments/1/2/{index}.png"
					)),
					width: 640,
					height: 360,
					..Default::default()
				}),
				..Default::default()
			})
			.collect()
	}

	#[test]
	fn gallery_groups_only_related_images_and_preserves_independent_content() {
		let mut embeds = gallery_embeds(3);
		embeds[0].title = Some("Gallery title".into());
		assert_eq!(gallery_len(&embeds, false), 3);
		let mut message = test_support::message(1, model::Id(1));
		message.embeds = embeds.clone();
		assert!(
			estimated_height(&message, None, &mut FormatCache::default(), Some(0)) < 3.0 * 300.0
		);
		embeds[1].title = embeds[0].title.clone();
		assert_eq!(gallery_len(&embeds, false), 3);
		for variant in 0..7 {
			let mut separate = embeds.clone();
			match variant {
				0 => separate[1].url = Some("https://example.com/other".into()),
				1 => separate.iter_mut().for_each(|e| e.url = None),
				2 => separate
					.iter_mut()
					.for_each(|e| e.url = Some(String::new())),
				3 => separate[1].title = Some("Independent title".into()),
				4 => separate[1].image = None,
				5 => separate[1].video = Some(Default::default()),
				_ => separate[1].kind = "gifv".into(),
			}
			assert_eq!(gallery_len(&separate, false), 1, "variant {variant}");
		}
		assert_eq!(gallery_len(&[], false), 0);
		assert_eq!(
			gallery_len(&gallery_embeds(model::MAX_EMBEDS), false),
			model::MAX_EMBEDS
		);
	}

	/// A page card and an image posted under the same URL each follow their own switch.
	#[test]
	fn a_folded_member_of_a_mixed_gallery_requests_nothing() {
		let mut message = test_support::message(1, model::Id(1));
		message.embeds = gallery_embeds(2);
		message.embeds[1].kind = "image".into();
		for (link_previews, linked_media, groups_drawn) in [
			(true, true, 1),
			(true, false, 2),
			(false, true, 2),
			(false, false, 1),
		] {
			let ctx = egui::Context::default();
			crate::folded_media::publish(
				&ctx,
				model::LinkMediaPreferences {
					link_previews,
					linked_media,
					attachment_media: true,
				},
			);
			assert_eq!(
				groups(&message.embeds, split_kinds(&ctx)).count(),
				groups_drawn
			);
			// The shared address stays in the text while the image is folded.
			assert_eq!(linked_media_folded(&ctx, &message), !linked_media);
			let mut images = Avatars::default();
			ctx.run_ui(egui::RawInput::default(), |ui| {
				show(
					ui,
					&message,
					&mut FormatCache::default(),
					&mut images,
					&mut None,
					&mut None,
					&mut DownloadUi::default(),
					&mut crate::audio::AudioUi::default(),
					None,
					&mut crate::profiles::ProfileSession::default(),
					&client_core::State::default(),
					crate::design::MessageCardSurface::Conversation,
					Some(0),
					None,
				);
			})
			.drop_without_applying_deltas();
			let requests = images.take_requests();
			let requested = |file: &str| requests.iter().any(|request| request.contains(file));
			assert_eq!(
				(requested("/0.png"), requested("/1.png")),
				(link_previews, linked_media),
				"{requests:?}"
			);
		}
	}

	#[test]
	fn sticker_identity_survives_missing_and_rewritten_previews_without_hiding_other_content() {
		let ctx = egui::Context::default();
		let mut message = test_support::message(1, model::Id(1));
		let url =
			"https://media.discordapp.net/stickers/123.png?size=160&name=Hi+there&lossless=true";
		message.content = url.into();
		message.embeds.clear();
		let sticker = message_sticker(&ctx, &message).unwrap();
		assert_eq!(sticker.name, "Hi there");
		assert_eq!(sticker.id, model::Id(123));
		assert_eq!(sticker.format_type, 1);
		assert!(model::ImageShare::from_url(url).is_none());
		message.content = format!(r"[Wave \[hello\]]({url})");
		assert_eq!(
			message_sticker(&ctx, &message).unwrap().name,
			"Wave [hello]"
		);
		let mut embed = Embed {
			kind: "image".into(),
			url: Some("https://cdn.discordapp.com/stickers/123.png".into()),
			..Default::default()
		};
		assert!(sticker_preview(&embed, Some(sticker.id)));
		embed.url = Some(url.replace("123.png", "456.png"));
		assert!(!sticker_preview(&embed, Some(sticker.id)));
		message.embeds_suppressed = true;
		assert!(message_sticker(&ctx, &message).is_none());
		message.embeds_suppressed = false;
		for content in [
			format!("Hello [Hi there]({url})"),
			format!("||[Hi there]({url})||"),
			format!("[Hi there]({url}) [Hello]({url})"),
			url.replace("media.discordapp.net", "media.discordapp.net.example.org"),
			url.replace("123.png", "0.png"),
			format!("{url}&redirect=elsewhere"),
		] {
			message.content = content;
			assert!(message_sticker(&ctx, &message).is_none());
		}
		message.content = url.into();
		assert!(message_sticker(&ctx, &message).is_some());
		let hidden = model::LinkMediaPreferences {
			linked_media: false,
			..Default::default()
		};
		crate::folded_media::publish(&ctx, hidden);
		assert!(
			message_sticker(&ctx, &message).is_none(),
			"a hidden sticker link stays text"
		);
	}

	#[test]
	fn shared_emoji_uses_the_original_even_when_a_small_preview_arrives() {
		let ctx = egui::Context::default();
		let mut message = test_support::message(1, model::Id(1));
		let url = "https://cdn.discordapp.com/emojis/456.gif?size=48&name=wave&lossless=true";
		message.content = format!("[wave]({url})");
		message.embeds.clear();
		let original = message_emoji(&ctx, &message).unwrap();
		assert_eq!(
			original.url.as_deref(),
			Some("https://cdn.discordapp.com/emojis/456.gif")
		);
		message.embeds.push(Embed {
			kind: "image".into(),
			url: Some(url.into()),
			thumbnail: Some(model::EmbedMedia {
				width: 48,
				height: 48,
				..Default::default()
			}),
			..Default::default()
		});
		assert_eq!(message_emoji(&ctx, &message).unwrap(), original);
		message.embeds[0].url = Some(url.replace("456.gif", "900.gif"));
		assert!(message_emoji(&ctx, &message).is_none());
		assert!(linked_emoji(&format!("caption {url}")).is_none());
		assert!(linked_emoji(&url.replace("cdn.discordapp.com", "example.org")).is_none());
	}

	#[test]
	fn only_emoji_rendered_inline_lose_their_matching_preview() {
		let mut cache = FormatCache::default();
		let mut message = test_support::message(1, model::Id(1));
		let wave = "https://cdn.discordapp.com/emojis/456.png?size=128";
		let party = "https://cdn.discordapp.com/emojis/789.gif?size=48";
		message.content = format!("Hi [wave]({wave}) and [party]({party})");
		message.embeds = vec![
			Embed {
				kind: "image".into(),
				url: Some(wave.into()),
				thumbnail: Some(Default::default()),
				..Default::default()
			},
			Embed {
				kind: "gifv".into(),
				thumbnail: Some(model::EmbedMedia {
					proxy_url: Some("https://media.discordapp.net/emojis/789.webp?size=64".into()),
					..Default::default()
				}),
				..Default::default()
			},
		];
		assert_eq!(estimated_height(&message, None, &mut cache, Some(0)), 0.0);

		// An extension's alternative text replaces the inline artwork.
		assert!(estimated_height(&message, None, &mut cache, None) > 0.0);

		let mut skipped = |message: &Message, revealed| {
			message
				.embeds
				.iter()
				.map(|embed| inline_emoji_preview(embed, message, &mut cache, Some(revealed)))
				.collect::<Vec<_>>()
		};
		// The RTL renderer paints labels. A separate LTR quote still paints artwork.
		message.content = format!("مرحبا [wave]({wave})\n> Hi [party]({party})");
		assert_eq!(skipped(&message, 0), [false, true]);
		message.content = format!("||مرحبا|| [wave]({wave})");
		assert_eq!(skipped(&message, 0), [true, false]);
		assert_eq!(skipped(&message, 1), [false, false]);

		// A later edit can leave the same destinations in literal text.
		message.content = format!("Hi {wave} and `[party]({party})`");
		assert_eq!(skipped(&message, 0), [false, false]);

		// A normalized bare link paints inline artwork when its visible text differs.
		let normalized_by_parser = wave.replace("cdn.discordapp.com", "CDN.discordapp.com:443");
		message.content = format!("Hi {normalized_by_parser}");
		assert_eq!(skipped(&message, 0), [true, false]);

		message.content = format!("Hi [wave]({wave})");
		assert_eq!(skipped(&message, 0), [true, false]);
		let height = estimated_height(&message, None, &mut cache, Some(0));
		message.embeds.remove(0);
		assert!(height > 0.0);
		assert_eq!(
			height,
			estimated_height(&message, None, &mut cache, Some(0))
		);
	}

	#[test]
	fn unknown_embed_needs_visible_content() {
		let mut embed = Embed {
			title: Some("  ".into()),
			fields: vec![model::EmbedField::default()],
			image: Some(model::EmbedMedia::default()),
			footer: Some(model::EmbedFooter::default()),
			..Default::default()
		};
		assert!(!has_preview_content(&embed));
		// Folding must not offer to open an embed that draws nothing.
		let ctx = egui::Context::default();
		crate::folded_media::publish(
			&ctx,
			model::LinkMediaPreferences {
				link_previews: false,
				..Default::default()
			},
		);
		let mut message = test_support::message(1, model::Id(1));
		message.embeds = vec![embed.clone()];
		let output = ctx.run_ui(egui::RawInput::default(), |ui| {
			show(
				ui,
				&message,
				&mut FormatCache::default(),
				&mut Avatars::default(),
				&mut None,
				&mut None,
				&mut DownloadUi::default(),
				&mut crate::audio::AudioUi::default(),
				None,
				&mut crate::profiles::ProfileSession::default(),
				&client_core::State::default(),
				crate::design::MessageCardSurface::Conversation,
				Some(0),
				None,
			);
		});
		let button = crate::i18n::translate("folded-media-show-preview");
		assert!(
			output
				.shapes
				.iter()
				.all(|shape| text_bounds(&shape.shape, &button).is_none())
		);
		output.drop_without_applying_deltas();
		embed.timestamp = Some("2026-01-01T00:00:00Z".into());
		assert!(has_preview_content(&embed));
	}

	#[test]
	fn hide_media_links_requires_matching_visible_media_without_caption_or_spoiler() {
		let mut message = test_support::message(1, model::Id(1));
		message.content = "https://klipy.com/gifs/waving-lizard".into();
		message.embeds = vec![Embed {
			kind: "gifv".into(),
			url: Some(message.content.clone()),
			thumbnail: Some(model::EmbedMedia::default()),
			..Default::default()
		}];
		assert!(standalone_media_links(&message));
		message.embeds_suppressed = true;
		assert!(!standalone_media_links(&message));
		message.embeds_suppressed = false;
		message.content.insert_str(0, "Hello! ");
		assert!(!standalone_media_links(&message));
		message.content = "https://example.com/other.gif".into();
		assert!(!standalone_media_links(&message));
		message.content = message.embeds[0].url.clone().unwrap();
		message.embeds[0].kind = "rich".into();
		assert!(!standalone_media_links(&message));
	}

	#[test]
	fn text_spoilers_do_not_hide_ordinary_media_but_keep_reply_previews_conservative() {
		let mut message = test_support::message(1, model::Id(1));
		message.embeds = vec![Embed::default()];
		message.attachments = vec![model::Attachment {
			duration_ms: None,
			waveform: Vec::new(),
			id: model::Id(2),
			filename: "photo.png".into(),
			description: None,
			content_type: Some("image/png".into()),
			size: 1,
			media: Default::default(),
			spoiler: false,
		}];
		message.content = "Ordinary text".into();
		assert!(!has_spoilers(&message));
		message.content = "Ordinary text ||hidden text||".into();
		assert!(!has_media_spoilers(&message));
		assert!(has_spoilers(&message));
		message.content.clear();
		for field in 0..10 {
			let mut guarded = message.clone();
			let embed = &mut guarded.embeds[0];
			match field {
				0 => guarded.attachments[0].spoiler = true,
				1 => guarded.attachments[0].filename = "SPOILER_photo.png".into(),
				2 => guarded.attachments[0].description = Some("||hidden||".into()),
				3 => embed.title = Some("||hidden||".into()),
				4 => embed.description = Some("||hidden||".into()),
				5 => embed.fields.push(model::EmbedField {
					name: "||hidden||".into(),
					..Default::default()
				}),
				6 => embed.fields.push(model::EmbedField {
					value: "||hidden||".into(),
					..Default::default()
				}),
				7 => {
					embed.author = Some(model::EmbedAuthor {
						name: "||hidden||".into(),
						..Default::default()
					})
				}
				8 => {
					embed.provider = Some(model::EmbedAuthor {
						name: "||hidden||".into(),
						..Default::default()
					})
				}
				_ => {
					embed.footer = Some(model::EmbedFooter {
						text: "||hidden||".into(),
						..Default::default()
					})
				}
			}
			assert!(has_media_spoilers(&guarded), "media safety field {field}");
			assert!(has_spoilers(&guarded), "reply safety field {field}");
		}
	}

	#[test]
	fn gif_for_media_ignores_static_webp_attachment() {
		let media = model::EmbedMedia {
			url: Some("https://cdn.discordapp.com/attachments/123/456/photo.webp".into()),
			width: 320,
			height: 200,
			..Default::default()
		};
		assert!(gif_for_media(&media, None, false).is_none());
	}

	#[test]
	fn gif_for_media_supports_animated_webp_provider_links() {
		let media = model::EmbedMedia {
			url: Some(
				"https://static.klipy.com/ii/71b2873e478b9d8d0482ea3ec777ba7f/f6/40/HtVp9vFM.webp"
					.into(),
			),
			width: 320,
			height: 200,
			..Default::default()
		};
		let gif = gif_for_media(&media, None, true).expect("animated webp recognized");
		assert_eq!(
			gif.url,
			"https://static.klipy.com/ii/71b2873e478b9d8d0482ea3ec777ba7f/f6/40/HtVp9vFM.webp"
		);
	}
}

/// A message GIF's overlay, Discord style. While GIFs are paused (the window is unfocused or
/// animation is off) a "GIF" label sits in the top-left corner; hovering the GIF drops a
/// favorite star into that corner instead, yellow under the pointer until it is a favorite.
pub(crate) fn favorite_star(
	ui: &mut egui::Ui,
	response: &egui::Response,
	favorite: bool,
	playing: bool,
) -> egui::Response {
	let palette = crate::design::palette(ui);
	let id = response.id.with("favorite");
	let star_rect = egui::Rect::from_min_size(
		response.rect.left_top() + egui::vec2(6.0, 6.0),
		egui::Vec2::splat(30.0),
	);
	let focused = ui.memory(|memory| memory.has_focus(id));
	let over = ui.rect_contains_pointer(response.rect.expand(2.0));
	// Drops in from above while the GIF is hovered; it only takes clicks once mostly shown.
	let shown = ui.ctx().animate_bool_with_time(
		id.with("shown"),
		over || focused,
		crate::motion::time(ui.ctx(), 0.14),
	);
	let star = ui.interact(
		star_rect,
		id,
		if shown > 0.5 {
			egui::Sense::click()
		} else {
			// Hidden, it still takes Tab focus, which reveals it for keyboard users.
			egui::Sense::focusable_noninteractive()
		},
	);
	if !playing && shown < 1.0 {
		let label = ui.painter().layout_no_wrap(
			"GIF".into(),
			egui::FontId::new(12.0, crate::design::semibold_family(ui.ctx())),
			egui::Color32::WHITE.gamma_multiply(1.0 - shown),
		);
		let badge = egui::Rect::from_min_size(
			response.rect.left_top() + egui::vec2(6.0, 6.0),
			label.size() + egui::vec2(12.0, 6.0),
		);
		ui.painter().rect_filled(
			badge,
			5,
			egui::Color32::from_black_alpha((170.0 * (1.0 - shown)) as u8),
		);
		ui.painter().galley(
			badge.min + egui::vec2(6.0, 3.0),
			label,
			egui::Color32::WHITE,
		);
	}
	if shown > 0.0 {
		let rect = star_rect.translate(egui::vec2(0.0, -8.0 * (1.0 - shown)));
		let hot = star.hovered() || star.has_focus();
		ui.painter().rect_filled(
			rect,
			6,
			egui::Color32::from_black_alpha((if hot { 215.0 } else { 175.0 } * shown) as u8),
		);
		let color = if favorite || hot {
			palette.warning
		} else {
			egui::Color32::WHITE
		};
		crate::icons::paint(
			ui.painter(),
			if favorite {
				crate::icons::Icon::StarFill
			} else {
				crate::icons::Icon::Star
			},
			rect.shrink(5.0),
			color.gamma_multiply(shown),
		);
		if star.has_focus() {
			ui.painter().rect_stroke(
				rect,
				6,
				ui.visuals().selection.stroke,
				egui::StrokeKind::Inside,
			);
		}
	}
	star.widget_info(|| {
		egui::WidgetInfo::selected(
			egui::Role::CheckBox,
			ui.is_enabled(),
			favorite,
			crate::i18n::translate("embeds-show-favorite-gif"),
		)
	});
	if shown < 0.5 {
		return star;
	}
	star.on_hover_text(crate::i18n::translate_if_key(
		&(if favorite {
			crate::i18n::translate("embeds-show-remove-from-gif-favorites")
		} else {
			crate::i18n::translate("embeds-show-save-to-gif-favorites")
		}),
	))
}

/// An embed author name: strong text that underlines on hover and opens its page if it has one.
fn author_name(
	ui: &mut egui::Ui,
	author: &model::EmbedAuthor,
	opening: &mut Option<String>,
	color: egui::Color32,
) {
	let url = author.url.as_deref().and_then(external_url);
	let response = ui.add(
		egui::Label::new(crate::design::semibold(ui, &author.name, 14.0).color(color))
			.wrap()
			.sense(if url.is_some() {
				egui::Sense::click()
			} else {
				egui::Sense::hover()
			}),
	);
	if let Some(url) = url {
		response.widget_info(|| {
			egui::WidgetInfo::labeled(egui::Role::Link, ui.is_enabled(), &author.name)
		});
		if response.hovered() {
			ui.painter().hline(
				response.rect.x_range(),
				response.rect.bottom(),
				egui::Stroke::new(1.0, color),
			);
		}
		crate::markdown::link_menu(&response, &url);
		if response
			.on_hover_cursor(egui::CursorIcon::PointingHand)
			.clicked()
		{
			*opening = Some(url);
		}
	}
}
