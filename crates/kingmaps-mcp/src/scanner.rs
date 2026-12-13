//! High-intent FiveM server-owner lead scanner and KingMaps product recommender.
use crate::catalog::{KingMapsCatalog, KingMapsProduct, ProductMatch, keyword_present};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScannableMessage {
	pub message_id: String,
	pub channel_id: String,
	pub channel_name: Option<String>,
	pub guild_id: Option<String>,
	pub guild_name: Option<String>,
	pub author_id: String,
	pub author_name: String,
	pub is_bot: bool,
	pub content: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LeadCandidate {
	pub message_id: String,
	pub channel_id: String,
	pub channel_name: Option<String>,
	pub guild_id: Option<String>,
	pub guild_name: Option<String>,
	pub author_id: String,
	pub author_name: String,
	pub snippet: String,
	pub intent_score: u8,
	pub signals: Vec<String>,
	pub inferred_need: String,
	pub recommended_products: Vec<ProductMatch>,
	pub suggested_reply: String,
}

#[derive(Clone, Debug, Default)]
pub struct ScanOptions {
	pub min_score: u8,
	pub limit: usize,
	pub custom_keywords: Vec<String>,
	pub exclude_author_id: Option<String>,
}

const BUYER_INTENT_PHRASES: &[(&str, u32, &str)] = &[
	("looking for", 26, "buyer:looking-for"),
	("anyone know a good", 26, "buyer:recommendation-ask"),
	("can anyone recommend", 28, "buyer:recommendation-ask"),
	("recommend a", 22, "buyer:recommendation-ask"),
	("recommendations for", 24, "buyer:recommendation-ask"),
	("need a ", 20, "buyer:explicit-need"),
	("need an ", 20, "buyer:explicit-need"),
	("wtb", 30, "buyer:wtb"),
	("want to buy", 32, "buyer:want-to-buy"),
	("buying ", 22, "buyer:buying"),
	("where can i buy", 32, "buyer:where-to-buy"),
	("best mlo", 28, "buyer:best-mlo"),
	("good mlo", 24, "buyer:good-mlo"),
	("searching for", 24, "buyer:searching-for"),
	("lf ", 22, "buyer:lf"),
	("budget", 16, "buyer:budget"),
	("paid mlo", 26, "buyer:paid-mlo"),
	("subscription", 18, "buyer:subscription"),
	("replacing our", 22, "buyer:replacing"),
	("lagging", 14, "pain:fps-lag"),
	("fps drop", 22, "pain:fps-drop"),
	("low fps", 22, "pain:low-fps"),
	("optimized", 16, "pain:optimization"),
	("optimization", 18, "pain:optimization"),
];

const FIVEM_OWNER_SIGNALS: &[(&str, u32, &str)] = &[
	("fivem", 18, "fivem:platform"),
	("mlo", 24, "fivem:mlo"),
	("ymap", 18, "fivem:ymap"),
	("qbcore", 18, "fivem:qbcore"),
	("qb-core", 18, "fivem:qbcore"),
	("qbox", 18, "fivem:qbox"),
	("esx", 16, "fivem:esx"),
	("cfx", 14, "fivem:cfx"),
	("tebex", 16, "fivem:tebex"),
	("rp server", 20, "fivem:rp-server"),
	("our server", 18, "owner:our-server"),
	("my server", 20, "owner:my-server"),
	("new server", 20, "owner:new-server"),
	("server owner", 22, "owner:server-owner"),
	("launching a server", 22, "owner:launching"),
	("rebuilding", 14, "owner:rebuilding"),
	("interior", 16, "fivem:interior"),
	("custom map", 18, "fivem:custom-map"),
];

const SELLER_NOISE_PENALTIES: &[&str] = &[
	"join my discord",
	"selling my",
	"for sale",
	"dm to buy",
	"open a ticket to purchase",
	"hiring developers",
	"free leak",
	"leaked",
	"crack",
];

pub fn scan_messages(
	messages: &[ScannableMessage],
	catalog: &KingMapsCatalog,
	options: &ScanOptions,
) -> Vec<LeadCandidate> {
	let min_score = if options.min_score == 0 {
		35
	} else {
		options.min_score
	};
	let limit = if options.limit == 0 {
		25
	} else {
		options.limit.clamp(1, 100)
	};

	let mut candidates = Vec::new();
	for msg in messages {
		if msg.is_bot || msg.content.trim().len() < 12 {
			continue;
		}
		if options
			.exclude_author_id
			.as_deref()
			.is_some_and(|self_id| self_id == msg.author_id)
		{
			continue;
		}

		if let Some(candidate) = evaluate_message(msg, catalog, &options.custom_keywords)
			&& candidate.intent_score >= min_score
		{
			candidates.push(candidate);
		}
	}

	candidates.sort_by(|a, b| {
		b.intent_score
			.cmp(&a.intent_score)
			.then_with(|| b.message_id.cmp(&a.message_id))
	});
	candidates.truncate(limit);
	candidates
}

pub fn evaluate_message(
	msg: &ScannableMessage,
	catalog: &KingMapsCatalog,
	custom_keywords: &[String],
) -> Option<LeadCandidate> {
	let lower = msg.content.to_ascii_lowercase();
	let mut score: i32 = 0;
	let mut signals = Vec::new();

	let mut has_buyer_signal = false;
	for (phrase, weight, label) in BUYER_INTENT_PHRASES {
		if keyword_present(&lower, phrase) {
			score += *weight as i32;
			has_buyer_signal = true;
			if !signals.iter().any(|s| s == label) {
				signals.push((*label).to_owned());
			}
		}
	}

	let mut has_fivem_signal = false;
	for (phrase, weight, label) in FIVEM_OWNER_SIGNALS {
		if keyword_present(&lower, phrase) {
			score += *weight as i32;
			has_fivem_signal = true;
			if !signals.iter().any(|s| s == label) {
				signals.push((*label).to_owned());
			}
		}
	}

	for kw in custom_keywords {
		let k = kw.trim().to_ascii_lowercase();
		if !k.is_empty() && keyword_present(&lower, &k) {
			score += 22;
			signals.push(format!("custom:{k}"));
		}
	}

	let recommended_products = catalog.match_products(&msg.content, 3);
	if let Some(top) = recommended_products.first() {
		score += (top.score.min(35)) as i32;
		signals.push(format!("product:{}", top.product.slug));
	}

	// Bonus when both buyer intent AND FiveM/MLO context appear together.
	if has_buyer_signal && (has_fivem_signal || !recommended_products.is_empty()) {
		score += 12;
	}
	if lower.contains('?') {
		score += 6;
	}
	// Multi-location / full server need strongly favors KingMaps Pro.
	let multi_map_need = recommended_products.len() >= 2
		|| lower.contains("multiple mlo")
		|| lower.contains("full server")
		|| lower.contains("all maps")
		|| lower.contains("bundle");

	for noise in SELLER_NOISE_PENALTIES {
		if lower.contains(noise) {
			score -= 35;
			signals.push(format!("penalty:{noise}"));
		}
	}

	if score <= 0 || (!has_buyer_signal && !has_fivem_signal && custom_keywords.is_empty()) {
		return None;
	}

	let intent_score = score.clamp(0, 100) as u8;
	let mut recs = recommended_products;
	if multi_map_need
		&& !recs
			.iter()
			.any(|r| r.product.id == "6217887" || r.product.id == "7233333")
		&& let Some(pro) = catalog.find_by_id_or_slug("6217887")
	{
		recs.push(ProductMatch {
			product: pro.clone(),
			score: 30,
			matched_terms: vec!["multi-map-bundle-upsell".to_owned()],
		});
	}

	let primary = recs.first().map(|m| &m.product);
	let inferred_need = build_need_summary(primary, multi_map_need);
	let suggested_reply = build_suggested_reply(&msg.author_name, primary, multi_map_need, catalog);
	let snippet = msg
		.content
		.split_whitespace()
		.collect::<Vec<_>>()
		.join(" ")
		.chars()
		.take(280)
		.collect();

	Some(LeadCandidate {
		message_id: msg.message_id.clone(),
		channel_id: msg.channel_id.clone(),
		channel_name: msg.channel_name.clone(),
		guild_id: msg.guild_id.clone(),
		guild_name: msg.guild_name.clone(),
		author_id: msg.author_id.clone(),
		author_name: msg.author_name.clone(),
		snippet,
		intent_score,
		signals,
		inferred_need,
		recommended_products: recs,
		suggested_reply,
	})
}

fn build_need_summary(primary: Option<&KingMapsProduct>, multi_map: bool) -> String {
	match (primary, multi_map) {
		(Some(p), true) => format!("{} + multi-MLO / Kingmaps Pro bundle", p.name),
		(Some(p), false) => format!("{} ({})", p.name, p.category),
		(None, true) => "Full FiveM MLO pack / Kingmaps Pro".to_owned(),
		(None, false) => "Optimized FiveM MLO inquiry".to_owned(),
	}
}

fn build_suggested_reply(
	author: &str,
	primary: Option<&KingMapsProduct>,
	multi_map: bool,
	catalog: &KingMapsCatalog,
) -> String {
	let promo = if catalog.promo.active {
		format!(
			" There's also a {}% off Christmas Sale running right now.",
			catalog.promo.discount_percent
		)
	} else {
		String::new()
	};

	match (primary, multi_map) {
		(Some(p), true) => format!(
			"Hey {author}! If you're looking for {} alongside a few other interiors, it might be worth checking out KingMaps — {} ({}) is super FPS-friendly, and Kingmaps Pro unlocks all 25+ MLOs in one pass (https://kingmaps.net/products/6217887).{promo} Happy to share details or you can preview everything in https://discord.gg/kingmaps.",
			p.name, p.name, p.url
		),
		(Some(p), false) => format!(
			"Hey {author}! If you're still looking for a clean, well-optimized {} MLO, take a look at KingMaps' {}: {}.{promo} You can also check the live map / community previews at https://discord.gg/kingmaps if you want to see how it performs.",
			p.name, p.name, p.url
		),
		(None, _) => format!(
			"Hey {author}! If you're putting together optimized MLOs for your FiveM server, KingMaps has 25+ high-FPS interiors and an all-access Kingmaps Pro subscription over at https://kingmaps.net/ .{promo} Feel free to ask if you want a specific location recommendation!",
		),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn detects_high_intent_fivem_owner_and_filters_spam() {
		let catalog = KingMapsCatalog::builtin();
		let messages = vec![
			ScannableMessage {
				message_id: "1001".into(),
				channel_id: "50".into(),
				channel_name: Some("mlo-help".into()),
				guild_id: Some("10".into()),
				guild_name: Some("FiveM Owners".into()),
				author_id: "42".into(),
				author_name: "AlexRP".into(),
				is_bot: false,
				content: "Looking for an optimized Pillbox hospital and MRPD MLO for our new QBCore FiveM server, anyone recommend one?".into(),
			},
			ScannableMessage {
				message_id: "1002".into(),
				channel_id: "50".into(),
				channel_name: Some("mlo-help".into()),
				guild_id: Some("10".into()),
				guild_name: Some("FiveM Owners".into()),
				author_id: "99".into(),
				author_name: "BotNotify".into(),
				is_bot: true,
				content: "Looking for an MLO? Join my discord!".into(),
			},
			ScannableMessage {
				message_id: "1003".into(),
				channel_id: "50".into(),
				channel_name: Some("mlo-help".into()),
				guild_id: Some("10".into()),
				guild_name: Some("FiveM Owners".into()),
				author_id: "77".into(),
				author_name: "CasualChat".into(),
				is_bot: false,
				content: "haha good game everyone see you tomorrow".into(),
			},
		];

		let hits = scan_messages(&messages, &catalog, &ScanOptions::default());
		assert_eq!(hits.len(), 1);
		assert_eq!(hits[0].author_id, "42");
		assert!(hits[0].intent_score >= 70);
		assert!(
			hits[0]
				.recommended_products
				.iter()
				.any(|m| m.product.id == "7727432" || m.product.id == "6865126")
		);
		assert!(
			hits[0]
				.recommended_products
				.iter()
				.any(|m| m.product.id == "6217887")
		);
	}
}
