//! Language tags, display names and BCP 47 normalization for released translation models.

/// Native display name for a model language tag, falling back to English.
pub fn native_name(tag: &str) -> &'static str {
	use whatlang::Lang;
	let lang = match tag {
		"af" => Lang::Afr,
		"ar" => Lang::Ara,
		"az" => Lang::Aze,
		"be" => Lang::Bel,
		"bg" => Lang::Bul,
		"bn" => Lang::Ben,
		"ca" => Lang::Cat,
		"cs" => Lang::Ces,
		"da" => Lang::Dan,
		"de" => Lang::Deu,
		"el" => Lang::Ell,
		"en" => Lang::Eng,
		"es" => Lang::Spa,
		"et" => Lang::Est,
		"fa" => Lang::Pes,
		"fi" => Lang::Fin,
		"fr" => Lang::Fra,
		"gu" => Lang::Guj,
		"he" => Lang::Heb,
		"hi" => Lang::Hin,
		"hr" => Lang::Hrv,
		"hu" => Lang::Hun,
		"id" => Lang::Ind,
		"it" => Lang::Ita,
		"ja" => Lang::Jpn,
		"kn" => Lang::Kan,
		"ko" => Lang::Kor,
		"lt" => Lang::Lit,
		"lv" => Lang::Lav,
		"ml" => Lang::Mal,
		"mr" => Lang::Mar,
		"nb" => Lang::Nob,
		"nl" => Lang::Nld,
		"pl" => Lang::Pol,
		"pt" => Lang::Por,
		"ro" => Lang::Ron,
		"ru" => Lang::Rus,
		"sk" => Lang::Slk,
		"sl" => Lang::Slv,
		"sr" => Lang::Srp,
		"sv" => Lang::Swe,
		"ta" => Lang::Tam,
		"te" => Lang::Tel,
		"th" => Lang::Tha,
		"tl" => Lang::Tgl,
		"tr" => Lang::Tur,
		"uk" => Lang::Ukr,
		"ur" => Lang::Urd,
		"vi" => Lang::Vie,
		"zh-Hans" => return "简体中文",
		"zh-Hant" => return "繁體中文",
		_ => return display_name(tag),
	};
	lang.name()
}

/// English display name for a model language tag.
pub fn display_name(tag: &str) -> &'static str {
	match tag {
		"af" => "Afrikaans",
		"ar" => "Arabic",
		"az" => "Azerbaijani",
		"be" => "Belarusian",
		"bg" => "Bulgarian",
		"bn" => "Bangla",
		"bs" => "Bosnian",
		"ca" => "Catalan",
		"cs" => "Czech",
		"da" => "Danish",
		"de" => "German",
		"el" => "Greek",
		"en" => "English",
		"es" => "Spanish",
		"et" => "Estonian",
		"eu" => "Basque",
		"fa" => "Persian",
		"fi" => "Finnish",
		"fr" => "French",
		"gl" => "Galician",
		"gu" => "Gujarati",
		"he" => "Hebrew",
		"hi" => "Hindi",
		"hr" => "Croatian",
		"hu" => "Hungarian",
		"id" => "Indonesian",
		"is" => "Icelandic",
		"it" => "Italian",
		"ja" => "Japanese",
		"kn" => "Kannada",
		"ko" => "Korean",
		"lt" => "Lithuanian",
		"lv" => "Latvian",
		"ml" => "Malayalam",
		"mr" => "Marathi",
		"ms" => "Malay",
		"nb" => "Norwegian Bokmål",
		"nl" => "Dutch",
		"pl" => "Polish",
		"pt" => "Portuguese",
		"ro" => "Romanian",
		"ru" => "Russian",
		"sk" => "Slovak",
		"sl" => "Slovenian",
		"sq" => "Albanian",
		"sr" => "Serbian",
		"sv" => "Swedish",
		"ta" => "Tamil",
		"te" => "Telugu",
		"th" => "Thai",
		"tl" => "Filipino",
		"tr" => "Turkish",
		"ug" => "Uyghur",
		"uk" => "Ukrainian",
		"ur" => "Urdu",
		"vi" => "Vietnamese",
		"zh-Hans" => "Simplified Chinese",
		"zh-Hant" => "Traditional Chinese",
		_ => "",
	}
}

/// Normalize a BCP 47 tag to the tag used by released Firefox model records.
pub fn normalize_tag(tag: &str) -> Option<String> {
	if tag.is_empty() || tag.len() > 64 {
		return None;
	}
	let normalized = tag
		.split('.')
		.next()
		.unwrap_or_default()
		.trim()
		.to_ascii_lowercase()
		.replace('_', "-");
	if normalized.is_empty()
		|| !normalized
			.split('-')
			.all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric()))
	{
		return None;
	}
	if normalized == "zh" {
		return Some("zh-Hans".into());
	}
	if let Some(suffix) = normalized.strip_prefix("zh-") {
		let mut subtags = suffix.split('-');
		let first = subtags.next().unwrap_or_default();
		let (script, region) = if first.len() == 4 && first.bytes().all(|c| c.is_ascii_alphabetic())
		{
			(first, subtags.next().unwrap_or_default())
		} else {
			("", first)
		};
		return Some(
			if script == "hant" || (script != "hans" && matches!(region, "tw" | "hk" | "mo")) {
				"zh-Hant"
			} else {
				"zh-Hans"
			}
			.into(),
		);
	}
	let primary = normalized.split('-').next().unwrap_or_default();
	if primary == "no" {
		return Some("nb".into());
	}
	(primary.len() >= 2).then(|| primary.to_owned())
}

/// Validate a language tag as it appears in catalog records and directory names.
pub(crate) fn valid_tag(tag: &str) -> bool {
	!tag.is_empty()
		&& tag.len() <= 16
		&& tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
		&& !tag.starts_with('-')
		&& !tag.ends_with('-')
		&& !tag.contains("--")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn normalizes_regional_and_script_tags() {
		assert_eq!(normalize_tag("pt-BR").as_deref(), Some("pt"));
		assert_eq!(normalize_tag("zh_CN.UTF-8").as_deref(), Some("zh-Hans"));
		assert_eq!(normalize_tag("zh-Hant-TW").as_deref(), Some("zh-Hant"));
		assert_eq!(normalize_tag("zh").as_deref(), Some("zh-Hans"));
		assert_eq!(normalize_tag("nb_NO").as_deref(), Some("nb"));
		assert_eq!(normalize_tag("../../x"), None);
		assert_eq!(normalize_tag(""), None);
	}
}
