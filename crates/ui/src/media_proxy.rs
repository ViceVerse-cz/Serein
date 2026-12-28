//! Shared admission for Discord media proxy URLs, used by native cards and transport workers.
use crate::avatars::media::Source;
use model::Id;

/// A playable embed file must be on Discord media-proxy or attachment paths.
pub fn embed_media_url(source: &str) -> Option<url::Url> {
	proxy_base(source).filter(|url| {
		url.path().starts_with("/external/") || url.path().starts_with("/attachments/")
	})
}

/// Whether the media worker can read an actual motion file as a still or animation.
/// Hosted player pages are never media sources.
pub fn is_clip_source(source: &str) -> bool {
	canonical_admitted(source, clip_route)
}

fn clip_route(source: &str) -> bool {
	crate::is_motion_video(source)
		&& (embed_media_url(source).is_some()
			|| model::valid_gif_url(source)
			|| model::valid_gif_video_source(source))
}

/// Keep raw trust checks and apply the same route checks to the actual rendition
/// identity: URL serialization can change a provider's path or byte length.
fn canonical_admitted(source: &str, allowed: impl Fn(&str) -> bool) -> bool {
	allowed(source)
		&& Source::canonical(source)
			.is_some_and(|canonical| canonical.as_str() == source || allowed(canonical.as_str()))
}

/// A poster-less video has an admitted clip to render, rather than a hosted player page.
pub(crate) fn has_clip_source(media: &model::EmbedMedia) -> bool {
	[media.url.as_deref(), media.proxy_url.as_deref()]
		.into_iter()
		.flatten()
		.any(is_clip_source)
}

/// The worker admits only these direct provider image formats.
pub fn provider_image(source: &str) -> bool {
	let path = source.split(['?', '#']).next().unwrap_or(source);
	(model::valid_gif_url(source) && path.ends_with(".gif"))
		|| (model::valid_gif_preview(source) && (path.ends_with(".gif") || path.ends_with(".webp")))
}

/// The worker reconstructs public emoji requests from their numeric ID and format.
pub fn emoji_media(source: &str) -> Option<(Id, &str)> {
	let path = source.split(['?', '#']).next()?;
	let file = path.strip_prefix("https://cdn.discordapp.com/emojis/")?;
	let (id, extension) = file.split_once('.')?;
	if id.starts_with('0') || !matches!(extension, "png" | "gif" | "webp") {
		return None;
	}
	Some((id.parse().ok()?, extension))
}

/// Direct GIF fallback on the existing provider and exact Discord asset routes.
/// Used by both still opening textures and animated renditions.
pub fn is_direct_gif_url(url: &str) -> bool {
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

/// Whether the media worker can fetch a still or opening frame.
pub(crate) fn is_preview_source(source: &str) -> bool {
	if source.len() > 2048 {
		return false;
	}
	if crate::is_motion_video(source) {
		return is_clip_source(source);
	}
	canonical_admitted(source, |source| {
		!crate::is_motion_video(source)
			&& (proxy_base(source).is_some()
				|| provider_image(source)
				|| emoji_media(source).is_some()
				|| is_direct_gif_url(source))
	})
}

/// Keep empty placeholders, but don't let an unfetchable image suppress a browser link.
pub(crate) fn preview_media(media: &model::EmbedMedia) -> bool {
	let candidates = [media.url.as_deref(), media.proxy_url.as_deref()];
	candidates.into_iter().all(|url| url.is_none())
		|| candidates.into_iter().flatten().any(is_preview_source)
}

/// Normalize an admitted Discord proxy URL without modifying its signed query.
pub fn proxy_base(source: &str) -> Option<url::Url> {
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
		let channel = parts.next()?.parse::<Id>().is_ok();
		let id = parts.next()?.parse::<Id>().is_ok();
		let next = parts.next()?;
		let filename = match parts.next() {
			Some(filename) if next.parse::<Id>().is_ok() && parts.next().is_none() => filename,
			Some(_) => return None,
			None => next,
		};
		channel && id && !filename.is_empty()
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

fn valid_stream_key(key: &str) -> bool {
	let mut parts = key.split(':');
	parts.next() == Some("guild")
		&& parts.next().is_some_and(|id| id.parse::<Id>().is_ok())
		&& parts.next().is_some_and(|id| id.parse::<Id>().is_ok())
		&& parts.next().is_some_and(|id| id.parse::<Id>().is_ok())
		&& parts.next().is_none()
}
