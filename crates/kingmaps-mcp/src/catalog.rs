//! KingMaps.net FiveM MLO & Kingmaps Pro catalog, keyword matching, and optional local override.
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const STOREFRONT_URL: &str = "https://kingmaps.net/";
pub const DISCORD_INVITE_URL: &str = "https://discord.gg/kingmaps";
pub const LIVEMAP_URL: &str = "https://livemap.kingmaps.net/";
pub const ACTIVE_PROMO_TITLE: &str = "20% Christmas Sale";
pub const ACTIVE_PROMO_VALID_THROUGH: &str = "2027-01-06";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProductKind {
	Mlo,
	Subscription,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KingMapsProduct {
	pub id: String,
	pub slug: String,
	pub name: String,
	pub kind: ProductKind,
	pub category: String,
	pub url: String,
	pub summary: String,
	pub keywords: Vec<String>,
	#[serde(default)]
	pub flagship: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromoInfo {
	pub active: bool,
	pub title: String,
	pub discount_percent: u8,
	pub valid_through: String,
	pub note: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KingMapsCatalog {
	pub storefront_url: String,
	pub discord_url: String,
	pub livemap_url: String,
	pub promo: PromoInfo,
	pub source: String,
	pub products: Vec<KingMapsProduct>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProductMatch {
	pub product: KingMapsProduct,
	pub score: u32,
	pub matched_terms: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
fn product(
	id: &str,
	slug: &str,
	name: &str,
	kind: ProductKind,
	category: &str,
	summary: &str,
	keywords: &[&str],
	flagship: bool,
) -> KingMapsProduct {
	KingMapsProduct {
		id: id.to_owned(),
		slug: slug.to_owned(),
		name: name.to_owned(),
		kind,
		category: category.to_owned(),
		url: format!("https://kingmaps.net/products/{id}"),
		summary: summary.to_owned(),
		keywords: keywords.iter().map(|k| (*k).to_owned()).collect(),
		flagship,
	}
}

impl KingMapsCatalog {
	/// Built-in authoritative catalog synced from `https://kingmaps.net/products` and `/subscriptions`.
	pub fn builtin() -> Self {
		let products = vec![
			product(
				"7872522",
				"restaurant",
				"Restaurant / Le Miroir",
				ProductKind::Mlo,
				"Food & Hospitality",
				"Upscale fine-dining FiveM restaurant MLO (Le Miroir) with full kitchen, dining hall, bar, and staff areas.",
				&[
					"restaurant",
					"le miroir",
					"miroir",
					"fine dining",
					"dining",
					"bistro",
					"cafe",
					"food",
					"chef",
					"kitchen",
				],
				true,
			),
			product(
				"7727432",
				"pillbox-hospital",
				"Pillbox Hospital",
				ProductKind::Mlo,
				"Emergency Services",
				"High-FPS Pillbox Hill Medical Center MLO built for FiveM EMS roleplay with ER, wards, surgery, lobby, and helipad flow.",
				&[
					"pillbox",
					"hospital",
					"ems",
					"medical",
					"clinic",
					"doctor",
					"ambulance",
					"md",
					"er",
				],
				true,
			),
			product(
				"7540072",
				"legion-square",
				"Legion Square",
				ProductKind::Mlo,
				"City Hub & Exterior",
				"Reimagined Legion Square central hub optimized for high-population FiveM RP servers.",
				&[
					"legion",
					"legion square",
					"central hub",
					"plaza",
					"spawn",
					"park",
					"downtown",
					"city center",
				],
				true,
			),
			product(
				"6865126",
				"mrpd",
				"MRPD",
				ProductKind::Mlo,
				"Emergency Services",
				"Complete Mission Row Police Department MLO with cells, briefing, armory, interrogation, garage, and chief offices.",
				&[
					"mrpd",
					"police",
					"pd",
					"lspd",
					"mission row",
					"precinct",
					"leo",
					"jail",
					"station",
					"cop",
				],
				true,
			),
			product(
				"6198067",
				"ammunation",
				"Ammunation",
				ProductKind::Mlo,
				"Retail & Weapons",
				"Optimized Ammunation gun store pack with display rooms, counters, backrooms, and range-ready layouts.",
				&[
					"ammunation",
					"gun store",
					"gunshop",
					"weapon shop",
					"weapons",
					"ammo",
					"firearm",
					"shooting range",
				],
				true,
			),
			product(
				"6167902",
				"burgershot",
				"Burgershot",
				ProductKind::Mlo,
				"Food & Hospitality",
				"Classic FiveM Burgershot fast-food MLO with drive-thru, kitchen, counter, dining room, and manager office.",
				&[
					"burgershot",
					"burger shot",
					"fast food",
					"burger",
					"drive thru",
					"drive-thru",
					"diner",
				],
				true,
			),
			product(
				"6252496",
				"stags",
				"Stags",
				ProductKind::Mlo,
				"Nightlife & Social",
				"Stags hangout/bar/club MLO built for FiveM nightlife, faction meetings, and social RP.",
				&[
					"stags",
					"bar",
					"pub",
					"club",
					"tavern",
					"nightlife",
					"hangout",
				],
				true,
			),
			product(
				"6487748",
				"ls-customs",
				"LS Customs",
				ProductKind::Mlo,
				"Automotive & Mechanic",
				"Full-size Los Santos Customs mechanic shop MLO with multi-bay lifts, paint booth, dyno, and office.",
				&[
					"ls customs",
					"lsc",
					"mechanic",
					"garage",
					"auto shop",
					"tuner",
					"car repair",
					"bennys",
					"customs",
				],
				true,
			),
			product(
				"6625972",
				"small-ls-customs",
				"Small LS Customs",
				ProductKind::Mlo,
				"Automotive & Mechanic",
				"Compact, ultra-optimized Small LS Customs mechanic MLO for secondary tuning bays or neighborhood workshops.",
				&[
					"small ls customs",
					"small mechanic",
					"small garage",
					"mini mechanic",
					"workshop",
					"repair shop",
				],
				false,
			),
			product(
				"6893878",
				"fleeca-bank",
				"Fleeca Bank",
				ProductKind::Mlo,
				"Heist & Finance",
				"Modernized Fleeca Bank MLO pack with vault, teller booths, security doors, and heist-script compatibility.",
				&[
					"fleeca", "bank", "heist", "vault", "robbery", "pacific", "atm",
				],
				true,
			),
			product(
				"7507013",
				"hookah-lounge",
				"Hookah Lounge",
				ProductKind::Mlo,
				"Nightlife & Social",
				"Atmospheric Hookah Lounge MLO with VIP booths, bar, lighting ambiance, and social RP seating.",
				&["hookah", "shisha", "lounge", "vip", "chill", "nightclub"],
				true,
			),
			product(
				"7515387",
				"digital-den",
				"Digital Den",
				ProductKind::Mlo,
				"Retail & Tech",
				"Digital Den electronics & phone store MLO with display tables, repair desk, and backroom.",
				&[
					"digital den",
					"electronics",
					"phone store",
					"tech store",
					"computer shop",
					"gadget",
				],
				true,
			),
			product(
				"6487849",
				"24-7-store",
				"24/7 Store",
				ProductKind::Mlo,
				"Retail & Convenience",
				"Multi-location modernized 24/7 supermarket MLO pack with backrooms tailored for FiveM store robberies and shops.",
				&[
					"24/7",
					"247",
					"supermarket",
					"convenience",
					"grocery",
					"store robbery",
					"corner store",
					"shop",
				],
				false,
			),
			product(
				"6489046",
				"barber",
				"Barber",
				ProductKind::Mlo,
				"Retail & Lifestyle",
				"Clean, optimized FiveM Barbershop MLO pack ready for appearance/haircut scripts.",
				&["barber", "barbershop", "hair", "salon", "haircut"],
				false,
			),
			product(
				"6991821",
				"binco-store",
				"Binco Store",
				ProductKind::Mlo,
				"Retail & Clothing",
				"Reworked Binco clothing store MLO with dressing rooms, racks, and high FPS.",
				&[
					"binco",
					"clothing",
					"clothes",
					"clothing store",
					"outfit",
					"apparel",
				],
				false,
			),
			product(
				"7071113",
				"suburban-store",
				"Suburban Store",
				ProductKind::Mlo,
				"Retail & Clothing",
				"Upgraded Suburban streetwear clothing store MLO for FiveM retail RP.",
				&[
					"suburban",
					"clothing",
					"streetwear",
					"clothes",
					"clothing store",
				],
				false,
			),
			product(
				"7229810",
				"ponsonbys-store",
				"Ponsonbys Store",
				ProductKind::Mlo,
				"Retail & Clothing",
				"Luxury Ponsonbys clothing boutique MLO for high-end FiveM fashion & shopping RP.",
				&[
					"ponsonbys",
					"ponsonby",
					"luxury clothing",
					"boutique",
					"clothing",
					"clothes",
				],
				false,
			),
			product(
				"7264661",
				"driving-school",
				"Driving School",
				ProductKind::Mlo,
				"Civic & Jobs",
				"Dedicated Driving School MLO with reception, classroom, and testing office for DMV/license scripts.",
				&[
					"driving school",
					"dmv",
					"driver license",
					"license",
					"driving test",
				],
				false,
			),
			product(
				"7458457",
				"airport-car-rent",
				"Airport Car Rent",
				ProductKind::Mlo,
				"Automotive & Travel",
				"LSIA Airport Car Rental MLO for clean new-player arrivals and vehicle rental scripts.",
				&[
					"airport",
					"car rent",
					"car rental",
					"rental",
					"lsia",
					"rent a car",
					"dealership",
				],
				false,
			),
			product(
				"7396753",
				"ls-river",
				"LS River",
				ProductKind::Mlo,
				"City Hub & Exterior",
				"Transformed Los Santos River exterior mapping expansion for street racing, hangouts, and city immersion.",
				&[
					"ls river",
					"river",
					"canal",
					"exterior",
					"map expansion",
					"street race",
				],
				false,
			),
			product(
				"6217887",
				"kingmaps-pro-1-month",
				"Kingmaps Pro (1 Month)",
				ProductKind::Subscription,
				"All-Access Subscription",
				"All-access monthly subscription unlocking all 25+ KingMaps FiveM MLOs and upcoming drops while active.",
				&[
					"subscription",
					"monthly",
					"all access",
					"all-access",
					"bundle",
					"pack",
					"new server",
					"server launch",
					"optimization",
					"fps",
					"mlo pack",
					"pro",
				],
				true,
			),
			product(
				"6217889",
				"kingmaps-pro-3-months",
				"Kingmaps Pro (3 Months)",
				ProductKind::Subscription,
				"All-Access Subscription",
				"3-month discounted all-access KingMaps Pro plan covering every MLO plus new releases.",
				&[
					"3 months",
					"quarterly",
					"subscription",
					"bundle",
					"pack",
					"all access",
					"mlo pack",
					"pro",
				],
				true,
			),
			product(
				"6217891",
				"kingmaps-pro-6-months",
				"Kingmaps Pro (6 Months)",
				ProductKind::Subscription,
				"All-Access Subscription",
				"6-month high-value KingMaps Pro subscription for growing FiveM communities wanting full MLO coverage.",
				&[
					"6 months",
					"half year",
					"subscription",
					"bundle",
					"pack",
					"all access",
					"pro",
				],
				false,
			),
			product(
				"7233333",
				"kingmaps-pro-lifetime",
				"Kingmaps Pro (Lifetime)",
				ProductKind::Subscription,
				"All-Access Subscription",
				"One-time permanent all-access pass to every current and future KingMaps FiveM MLO release.",
				&[
					"lifetime",
					"permanent",
					"one-time",
					"all maps",
					"full catalog",
					"everything",
					"pro",
				],
				true,
			),
		];

		Self {
			storefront_url: STOREFRONT_URL.to_owned(),
			discord_url: DISCORD_INVITE_URL.to_owned(),
			livemap_url: LIVEMAP_URL.to_owned(),
			promo: PromoInfo {
				active: true,
				title: ACTIVE_PROMO_TITLE.to_owned(),
				discount_percent: 20,
				valid_through: ACTIVE_PROMO_VALID_THROUGH.to_owned(),
				note: "20% Christmas Sale live on kingmaps.net through January 6, 2027.".to_owned(),
			},
			source: "builtin-kingmaps-catalog".to_owned(),
			products,
		}
	}

	/// Loads an optional local override (`kingmaps_catalog.json`) if present and valid, else built-in.
	pub fn load_or_builtin(path: Option<&Path>) -> Self {
		if let Some(path) = path
			&& let Ok(bytes) = std::fs::read(path)
			&& bytes.len() <= 512 * 1024
			&& let Ok(mut parsed) = serde_json::from_slice::<Self>(&bytes)
			&& !parsed.products.is_empty()
		{
			parsed.source = format!("local-json:{}", path.display());
			return parsed;
		}
		Self::builtin()
	}

	pub fn find_by_id_or_slug(&self, query: &str) -> Option<&KingMapsProduct> {
		let q = query.trim().to_ascii_lowercase();
		self.products.iter().find(|p| {
			p.id.eq_ignore_ascii_case(&q)
				|| p.slug.eq_ignore_ascii_case(&q)
				|| p.name.to_ascii_lowercase() == q
		})
	}

	/// Scores and ranks products against free-form text (a Discord message or lead need).
	pub fn match_products(&self, text: &str, max_results: usize) -> Vec<ProductMatch> {
		let lower = text.to_ascii_lowercase();
		let mut matches = Vec::new();

		for product in &self.products {
			let mut score = 0u32;
			let mut matched_terms = Vec::new();

			if lower.contains(&product.name.to_ascii_lowercase())
				|| lower.contains(&product.slug.replace('-', " "))
			{
				score += 45;
				matched_terms.push(product.name.clone());
			}

			for kw in &product.keywords {
				if keyword_present(&lower, kw) {
					let weight = if kw.contains(' ') { 30 } else { 20 };
					score += weight;
					matched_terms.push(kw.clone());
				}
			}

			if score > 0 {
				if product.flagship {
					score += 4;
				}
				matches.push(ProductMatch {
					product: product.clone(),
					score,
					matched_terms,
				});
			}
		}

		matches.sort_by(|a, b| {
			b.score
				.cmp(&a.score)
				.then_with(|| b.product.flagship.cmp(&a.product.flagship))
				.then_with(|| a.product.id.cmp(&b.product.id))
		});

		// If the user asked for general MLOs/packs/optimization without naming one specific building,
		// ensure Kingmaps Pro (1 Month) is recommended as a top fallback.
		if matches.is_empty()
			&& (keyword_present(&lower, "mlo")
				|| keyword_present(&lower, "map")
				|| keyword_present(&lower, "interior")
				|| keyword_present(&lower, "fivem"))
			&& let Some(pro) = self.find_by_id_or_slug("6217887")
		{
			matches.push(ProductMatch {
				product: pro.clone(),
				score: 18,
				matched_terms: vec!["general-mlo-need".to_owned()],
			});
		}

		matches.truncate(max_results.max(1));
		matches
	}

	pub fn filter(
		&self,
		query: Option<&str>,
		category: Option<&str>,
		kind: Option<&ProductKind>,
	) -> Vec<KingMapsProduct> {
		let q = query.map(|s| s.trim().to_ascii_lowercase());
		let cat = category.map(|s| s.trim().to_ascii_lowercase());
		self.products
			.iter()
			.filter(|p| kind.is_none_or(|k| &p.kind == k))
			.filter(|p| {
				cat.as_deref()
					.filter(|c| !c.is_empty())
					.is_none_or(|c| p.category.to_ascii_lowercase().contains(c))
			})
			.filter(|p| {
				q.as_deref().filter(|s| !s.is_empty()).is_none_or(|s| {
					p.name.to_ascii_lowercase().contains(s)
						|| p.slug.to_ascii_lowercase().contains(s)
						|| p.id.contains(s)
						|| p.summary.to_ascii_lowercase().contains(s)
						|| p.keywords.iter().any(|kw| kw.contains(s))
				})
			})
			.cloned()
			.collect()
	}
}

pub(crate) fn keyword_present(haystack_lower: &str, needle_lower: &str) -> bool {
	if needle_lower.is_empty() {
		return false;
	}
	if needle_lower.len() <= 3 && needle_lower.bytes().all(|b| b.is_ascii_alphanumeric()) {
		// Short tokens like "pd", "er", "md", "fps", "pro" require word boundaries to avoid false positives.
		for (idx, _) in haystack_lower.match_indices(needle_lower) {
			let before_ok = idx == 0 || !haystack_lower.as_bytes()[idx - 1].is_ascii_alphanumeric();
			let end = idx + needle_lower.len();
			let after_ok = end == haystack_lower.len()
				|| !haystack_lower.as_bytes()[end].is_ascii_alphanumeric();
			if before_ok && after_ok {
				return true;
			}
		}
		false
	} else {
		haystack_lower.contains(needle_lower)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn builtin_catalog_has_flagships_and_pro_tiers() {
		let catalog = KingMapsCatalog::builtin();
		assert!(catalog.products.len() >= 24);
		assert!(catalog.find_by_id_or_slug("7872522").is_some());
		assert!(catalog.find_by_id_or_slug("7727432").is_some());
		assert!(catalog.find_by_id_or_slug("6865126").is_some());
		assert!(catalog.find_by_id_or_slug("7233333").is_some());
	}

	#[test]
	fn matches_pillbox_and_mrpd_accurately() {
		let catalog = KingMapsCatalog::builtin();
		let m = catalog.match_products(
			"Looking for an optimized Pillbox hospital MLO for our FiveM QBCore server",
			3,
		);
		assert_eq!(m[0].product.id, "7727432");
		assert_eq!(m[0].product.url, "https://kingmaps.net/products/7727432");

		// Ensure short word "pd" does not match inside "update"
		assert!(!keyword_present("we need to update scripts", "pd"));
		assert!(keyword_present("we need a new pd interior", "pd"));
	}
}
