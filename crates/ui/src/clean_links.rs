//! Tracking-parameter removal for links in outgoing messages (the `clean_outgoing_links`
//! interface tweak). Offline and built in: a fixed list of parameters, never a fetched one.

/// Query keys removed on every site.
const GLOBAL: &[&str] = &[
	"fbclid",
	"gclid",
	"dclid",
	"gbraid",
	"wbraid",
	"msclkid",
	"yclid",
	"ttclid",
	"twclid",
	"li_fat_id",
	"srsltid",
	"mc_eid",
	"mc_cid",
	"igshid",
	"igsh",
	"_hsenc",
	"_hsmi",
	"mkt_tok",
	"vero_id",
	"vero_conv",
	"oly_anon_id",
	"oly_enc_id",
	"rb_clickid",
	"s_cid",
	"wickedid",
	"_ga",
	"_gl",
	"spm",
	"scm",
];
/// Query key prefixes removed on every site.
const GLOBAL_PREFIXES: &[&str] = &["utm_", "hsa_", "pk_", "mtm_"];
/// Site-specific keys: the domain (and its subdomains) and the keys it adds for tracking.
const SITES: &[(&str, &[&str])] = &[
	("youtube.com", &["si", "feature", "pp"]),
	("youtu.be", &["si", "feature", "pp"]),
	("open.spotify.com", &["si"]),
	("twitter.com", &["s", "t", "ref_src", "ref_url"]),
	("x.com", &["s", "t", "ref_src", "ref_url"]),
	("instagram.com", &["img_index"]),
	(
		"tiktok.com",
		&[
			"_t",
			"_r",
			"is_from_webapp",
			"sender_device",
			"sender_web_id",
			"share_app_id",
			"share_link_id",
			"tt_from",
			"u_code",
		],
	),
	("reddit.com", &["share_id", "rdt"]),
	("facebook.com", &["__tn__", "__cft__", "mibextid"]),
	(
		"linkedin.com",
		&["trackingId", "refId", "lipi", "trk", "trkInfo"],
	),
];
/// Amazon storefronts share these keys across every country domain.
const AMAZON: &[&str] = &[
	"ref",
	"ref_",
	"tag",
	"linkCode",
	"linkId",
	"ascsubtag",
	"psc",
	"qid",
	"sr",
	"crid",
	"sprefix",
	"content-id",
	"_encoding",
	"pd_rd_r",
	"pd_rd_w",
	"pd_rd_wg",
	"pd_rd_i",
	"pf_rd_r",
	"pf_rd_p",
	"pf_rd_s",
	"pf_rd_t",
	"pf_rd_i",
	"pf_rd_m",
];
/// Links examined per message; the rest are sent as written.
const MAX_LINKS: usize = 64;

/// `text` with tracking parameters removed from its links, or `None` when nothing changed.
/// Inline code and fenced blocks are left exactly as written.
pub(crate) fn clean(text: &str) -> Option<String> {
	let mut out = String::with_capacity(text.len());
	let mut changed = false;
	let mut links = 0;
	let mut code: Option<usize> = None;
	let mut rest = text;
	while !rest.is_empty() {
		if rest.starts_with('`') {
			let run = rest.len() - rest.trim_start_matches('`').len();
			match code {
				Some(open) if open == run => code = None,
				None => code = Some(run),
				Some(_) => {}
			}
			out.push_str(&rest[..run]);
			rest = &rest[run..];
			continue;
		}
		if code.is_none()
			&& links < MAX_LINKS
			&& (rest.starts_with("https://") || rest.starts_with("http://"))
		{
			let end = rest
				.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`'))
				.unwrap_or(rest.len());
			// Sentence punctuation after a link is not part of it.
			let trimmed = rest[..end].trim_end_matches(['.', ',', '!', '?', ';', ':', ')']);
			let link = &rest[..trimmed.len()];
			links += 1;
			match clean_link(link) {
				Some(cleaned) => {
					out.push_str(&cleaned);
					changed = true;
				}
				None => out.push_str(link),
			}
			rest = &rest[link.len()..];
			continue;
		}
		let next = rest.chars().next().map_or(1, char::len_utf8);
		out.push_str(&rest[..next]);
		rest = &rest[next..];
	}
	changed.then_some(out)
}

fn clean_link(link: &str) -> Option<String> {
	let (before_fragment, fragment) = match link.find('#') {
		Some(at) => link.split_at(at),
		None => (link, ""),
	};
	let (base, query) = before_fragment.split_once('?')?;
	let authority = base.split_once("://")?.1;
	let host = authority
		.split(['/', ':'])
		.next()
		.unwrap_or_default()
		.rsplit('@')
		.next()
		.unwrap_or_default()
		.to_ascii_lowercase();
	let host = host.strip_prefix("www.").unwrap_or(&host);
	let on = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
	let amazon = host.split('.').any(|label| label == "amazon");
	let site: &[&str] = SITES
		.iter()
		.find(|(domain, _)| on(domain))
		.map_or(&[], |(_, keys)| keys);
	let tracking = |key: &str| {
		GLOBAL.contains(&key)
			|| GLOBAL_PREFIXES.iter().any(|prefix| key.starts_with(prefix))
			|| site.contains(&key)
			|| (amazon && AMAZON.contains(&key))
	};
	let pairs: Vec<&str> = query.split('&').collect();
	let kept: Vec<&str> = pairs
		.iter()
		.copied()
		.filter(|pair| !pair.is_empty() && !tracking(pair.split('=').next().unwrap_or_default()))
		.collect();
	if kept.len() == pairs.len() {
		return None;
	}
	let mut cleaned = base.to_owned();
	if !kept.is_empty() {
		cleaned.push('?');
		cleaned.push_str(&kept.join("&"));
	}
	cleaned.push_str(fragment);
	Some(cleaned)
}

#[cfg(test)]
mod tests {
	use super::clean;

	#[test]
	fn removes_tracking_keys_and_keeps_meaningful_ones() {
		assert_eq!(
			clean("see https://example.com/a?id=7&utm_source=x&fbclid=y#top, ok").as_deref(),
			Some("see https://example.com/a?id=7#top, ok")
		);
		assert_eq!(
			clean("https://youtu.be/abc?si=TRACK&t=42").as_deref(),
			Some("https://youtu.be/abc?t=42"),
			"site keys apply only on their own domain"
		);
		assert_eq!(
			clean("(https://www.amazon.de/dp/B0?ref_=x&tag=y)").as_deref(),
			Some("(https://www.amazon.de/dp/B0)")
		);
		assert_eq!(clean("https://example.com/watch?t=42&si=keep"), None);
	}

	#[test]
	fn code_and_malformed_links_are_left_alone() {
		assert_eq!(
			clean("`https://a.com/?utm_source=x` and ```\nhttps://a.com/?fbclid=1\n```"),
			None
		);
		for text in [
			"https://",
			"http://?",
			"https://a.com?&&=",
			"https://a.com/?#",
			"héllo https://ä.com/?utm_x",
		] {
			let _ = clean(text);
		}
		assert_eq!(
			clean("héllo https://ä.com/?utm_x=1&b").as_deref(),
			Some("héllo https://ä.com/?b")
		);
	}
}
