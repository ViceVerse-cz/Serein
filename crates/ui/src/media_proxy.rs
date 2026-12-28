//! Shared admission for Discord media proxy URLs, used by native cards and transport workers.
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
	crate::is_motion_video(source)
		&& (embed_media_url(source).is_some()
			|| model::valid_gif_url(source)
			|| model::valid_gif_video_source(source))
}

/// A poster-less video has an admitted clip to render, rather than a hosted player page.
pub(crate) fn has_clip_source(media: &model::EmbedMedia) -> bool {
	[media.url.as_deref(), media.proxy_url.as_deref()]
		.into_iter()
		.flatten()
		.any(is_clip_source)
}

/// Do not treat a rejected motion file as an ordinary image fallback.
/// Keep other image types on their existing path (including empty placeholders).
pub(crate) fn preview_media(media: &model::EmbedMedia) -> bool {
	let candidates = [media.url.as_deref(), media.proxy_url.as_deref()];
	candidates.into_iter().all(|url| url.is_none())
		|| candidates
			.into_iter()
			.flatten()
			.any(|url| !crate::is_motion_video(url) || is_clip_source(url))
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

fn valid_stream_key(key: &str) -> bool {
	let mut parts = key.split(':');
	parts.next() == Some("guild")
		&& parts.next().is_some_and(|id| id.parse::<Id>().is_ok())
		&& parts.next().is_some_and(|id| id.parse::<Id>().is_ok())
		&& parts.next().is_some_and(|id| id.parse::<Id>().is_ok())
		&& parts.next().is_none()
}
