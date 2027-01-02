//! Lightweight source-language detection for message translation.

use whatlang::{Detector, Lang};

/// Detect the source language tag for `text`, when a released model can represent it.
pub fn detect_tag(text: &str) -> Option<String> {
	let trimmed = text.trim();
	if trimmed.is_empty() {
		return None;
	}
	let info = Detector::new().detect(trimmed)?;
	// whatlang's 0.9 reliability bar rejects most real chat text (even full
	// sentences score far below it), so accept a confident Latin/Cyrillic/CJK
	// script match and reject only near-chance guesses.
	if info.confidence() < 0.2 {
		return None;
	}
	let tag = match info.lang() {
		Lang::Afr => "af",
		Lang::Ara => "ar",
		Lang::Aze => "az",
		Lang::Bel => "be",
		Lang::Bul => "bg",
		Lang::Ben => "bn",
		Lang::Cat => "ca",
		Lang::Ces => "cs",
		Lang::Dan => "da",
		Lang::Deu => "de",
		Lang::Ell => "el",
		Lang::Eng => "en",
		Lang::Spa => "es",
		Lang::Est => "et",
		Lang::Pes => "fa",
		Lang::Fin => "fi",
		Lang::Fra => "fr",
		Lang::Guj => "gu",
		Lang::Heb => "he",
		Lang::Hin => "hi",
		Lang::Hrv => "hr",
		Lang::Hun => "hu",
		Lang::Ind => "id",
		Lang::Ita => "it",
		Lang::Jpn => "ja",
		Lang::Kan => "kn",
		Lang::Kor => "ko",
		Lang::Lit => "lt",
		Lang::Lav => "lv",
		Lang::Mal => "ml",
		Lang::Mar => "mr",
		Lang::Nob => "nb",
		Lang::Nld => "nl",
		Lang::Pol => "pl",
		Lang::Por => "pt",
		Lang::Ron => "ro",
		Lang::Rus => "ru",
		Lang::Slk => "sk",
		Lang::Slv => "sl",
		Lang::Srp => "sr",
		Lang::Swe => "sv",
		Lang::Tam => "ta",
		Lang::Tel => "te",
		Lang::Tha => "th",
		Lang::Tgl => "tl",
		Lang::Tur => "tr",
		Lang::Ukr => "uk",
		Lang::Urd => "ur",
		Lang::Vie => "vi",
		Lang::Cmn => {
			if looks_traditional(trimmed) {
				"zh-Hant"
			} else {
				"zh-Hans"
			}
		}
		_ => return None,
	};
	Some(tag.to_owned())
}

fn looks_traditional(text: &str) -> bool {
	// Frequent traditional-only forms. A single hit is enough for a short chat message.
	const MARKERS: &str = "們這說國個麼為與來時會對開關問題學體認識點電話語歡謝請嗎樣讓給從進還過發現覺經歷實應該當無數據書愛聽寫讀買賣車東馬鳥魚龍門見視驗價錢銀鐵長間關係氣後萬與";
	text.chars().any(|c| MARKERS.contains(c))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn detects_supported_message_languages() {
		assert_eq!(detect_tag("Hola, ¿cómo estás hoy?").as_deref(), Some("es"));
		assert_eq!(
			detect_tag("Bonjour, comment allez-vous ?").as_deref(),
			Some("fr")
		);
		assert_eq!(detect_tag("Привет, как дела?").as_deref(), Some("ru"));
		assert_eq!(
			detect_tag("你好，今天天气很好。").as_deref(),
			Some("zh-Hans")
		);
		assert_eq!(
			detect_tag("你好，今天天氣很好。").as_deref(),
			Some("zh-Hant")
		);
		assert_eq!(detect_tag("   "), None);
	}
}
