//! Embedded application translations. Discord content and protocol locale stay untouched.
use fluent_templates::{
	FluentBundle, LanguageIdentifier,
	fluent_bundle::{FluentArgs, FluentResource, FluentValue, types::FluentNumberStyle},
};
#[cfg(not(test))]
use std::sync::atomic::{AtomicU8, Ordering};
use std::{cell::RefCell, sync::LazyLock};

static ENGLISH: LazyLock<LanguageIdentifier> = LazyLock::new(|| "en-US".parse().unwrap());
static SPANISH: LazyLock<LanguageIdentifier> = LazyLock::new(|| "es".parse().unwrap());
static FRENCH: LazyLock<LanguageIdentifier> = LazyLock::new(|| "fr".parse().unwrap());
static GERMAN: LazyLock<LanguageIdentifier> = LazyLock::new(|| "de".parse().unwrap());
static RUSSIAN: LazyLock<LanguageIdentifier> = LazyLock::new(|| "ru".parse().unwrap());
static PORTUGUESE_BRAZIL: LazyLock<LanguageIdentifier> = LazyLock::new(|| "pt-BR".parse().unwrap());
static TURKISH: LazyLock<LanguageIdentifier> = LazyLock::new(|| "tr".parse().unwrap());
static JAPANESE: LazyLock<LanguageIdentifier> = LazyLock::new(|| "ja".parse().unwrap());
static KOREAN: LazyLock<LanguageIdentifier> = LazyLock::new(|| "ko".parse().unwrap());
static POLISH: LazyLock<LanguageIdentifier> = LazyLock::new(|| "pl".parse().unwrap());
static ITALIAN: LazyLock<LanguageIdentifier> = LazyLock::new(|| "it".parse().unwrap());
static CZECH: LazyLock<LanguageIdentifier> = LazyLock::new(|| "cs".parse().unwrap());
static CHINESE_TRADITIONAL: LazyLock<LanguageIdentifier> =
	LazyLock::new(|| "zh-TW".parse().unwrap());
static CHINESE_SIMPLIFIED: LazyLock<LanguageIdentifier> =
	LazyLock::new(|| "zh-CN".parse().unwrap());
static VIETNAMESE: LazyLock<LanguageIdentifier> = LazyLock::new(|| "vi".parse().unwrap());
static ARABIC: LazyLock<LanguageIdentifier> = LazyLock::new(|| "ar".parse().unwrap());
#[cfg(not(test))]
static SYSTEM: LazyLock<Language> =
	LazyLock::new(|| language_from_tag(sys_locale::get_locale().as_deref().unwrap_or("en-US")));
#[cfg(test)]
static SYSTEM: LazyLock<Language> = LazyLock::new(|| Language::English);
#[cfg(not(test))]
static CURRENT: AtomicU8 = AtomicU8::new(Language::System as u8);

struct ActiveBundle {
	language: Language,
	bundle: FluentBundle<FluentResource>,
}

thread_local! {
	// Synthetic UI fixtures must not share locale changes with parallel tests.
	#[cfg(test)]
	static TEST_CURRENT: std::cell::Cell<Language> = const { std::cell::Cell::new(Language::English) };
	static ACTIVE_BUNDLE: RefCell<Option<ActiveBundle>> = const { RefCell::new(None) };
	static FALLBACK_BUNDLE: RefCell<Option<ActiveBundle>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
	#[default]
	System,
	English,
	Spanish,
	French,
	German,
	Russian,
	PortugueseBrazil,
	Turkish,
	Japanese,
	Polish,
	Italian,
	Czech,
	ChineseTraditional,
	ChineseSimplified,
	Korean,
	Vietnamese,
	Arabic,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextDirection {
	#[default]
	Ltr,
	Rtl,
}

impl Language {
	pub const ALL: [Self; 17] = [
		Self::System,
		Self::English,
		Self::Spanish,
		Self::French,
		Self::German,
		Self::Russian,
		Self::PortugueseBrazil,
		Self::Turkish,
		Self::Japanese,
		Self::Polish,
		Self::Italian,
		Self::Czech,
		Self::ChineseTraditional,
		Self::ChineseSimplified,
		Self::Korean,
		Self::Vietnamese,
		Self::Arabic,
	];

	pub fn from_preference(value: Option<&str>) -> Self {
		match value {
			Some("en-US") => Self::English,
			Some("es") => Self::Spanish,
			Some("fr") => Self::French,
			Some("de") => Self::German,
			Some("ru") => Self::Russian,
			Some("pt-BR") => Self::PortugueseBrazil,
			Some("tr") => Self::Turkish,
			Some("ja") => Self::Japanese,
			Some("ko") => Self::Korean,
			Some("pl") => Self::Polish,
			Some("it") => Self::Italian,
			Some("cs") => Self::Czech,
			Some("zh-TW") => Self::ChineseTraditional,
			Some("zh-CN") => Self::ChineseSimplified,
			Some("vi") | Some("vi-VN") => Self::Vietnamese,
			Some("ar") => Self::Arabic,
			_ => Self::System,
		}
	}

	pub const fn preference(self) -> Option<&'static str> {
		match self {
			Self::System => None,
			Self::English => Some("en-US"),
			Self::Spanish => Some("es"),
			Self::French => Some("fr"),
			Self::German => Some("de"),
			Self::Russian => Some("ru"),
			Self::PortugueseBrazil => Some("pt-BR"),
			Self::Turkish => Some("tr"),
			Self::Japanese => Some("ja"),
			Self::Korean => Some("ko"),
			Self::Polish => Some("pl"),
			Self::Italian => Some("it"),
			Self::Czech => Some("cs"),
			Self::ChineseTraditional => Some("zh-TW"),
			Self::ChineseSimplified => Some("zh-CN"),
			Self::Vietnamese => Some("vi"),
			Self::Arabic => Some("ar"),
		}
	}

	pub fn direction(self) -> TextDirection {
		match self.resolved() {
			Self::Arabic => TextDirection::Rtl,
			_ => TextDirection::Ltr,
		}
	}

	pub fn is_rtl(self) -> bool {
		matches!(self.direction(), TextDirection::Rtl)
	}

	pub fn text(self, key: &str) -> String {
		self.lookup(key, None)
			.unwrap_or_else(|| format!("Unknown localization key: {key:?}"))
	}

	fn try_text(self, key: &str) -> Option<String> {
		self.lookup(key, None)
	}

	pub fn text_with_args(self, key: &str, values: &[(&'static str, &str)]) -> String {
		self.text_with_count(key, None, values)
	}

	/// `$count` is passed as a number, so catalogs can select their plural forms on it.
	pub fn text_with_count(
		self,
		key: &str,
		count: Option<usize>,
		values: &[(&'static str, &str)],
	) -> String {
		let mut args = FluentArgs::with_capacity(values.len() + 1);
		if let Some(count) = count {
			args.set("count", count);
		}
		for &(name, value) in values {
			args.set(name, value);
		}
		self.lookup(key, Some(&args))
			.unwrap_or_else(|| format!("Unknown localization key: {key:?}"))
	}

	pub fn name(self, current: Self) -> String {
		match self {
			Self::System => current.text("language-system"),
			Self::English => "English".into(),
			Self::Spanish => "Espa\u{00f1}ol".into(),
			Self::French => "Fran\u{00e7}ais".into(),
			Self::German => "Deutsch".into(),
			Self::Russian => "\u{0420}\u{0443}\u{0441}\u{0441}\u{043a}\u{0438}\u{0439}".into(),
			Self::PortugueseBrazil => "Portugu\u{00ea}s (Brasil)".into(),
			Self::Turkish => "T\u{00fc}rk\u{00e7}e".into(),
			Self::Japanese => "\u{65e5}\u{672c}\u{8a9e}".into(),
			Self::Korean => "한국어".into(),
			Self::Polish => "Polski".into(),
			Self::Italian => "Italiano".into(),
			Self::Czech => "Čeština".into(),
			Self::ChineseTraditional => "\u{7e41}\u{9ad4}\u{4e2d}\u{6587}".into(),
			Self::ChineseSimplified => "\u{7b80}\u{4f53}\u{4e2d}\u{6587}".into(),
			Self::Vietnamese => "Tiếng Việt".into(),
			Self::Arabic => "العربية".into(),
		}
	}

	pub(crate) fn resolved(self) -> Self {
		if self != Self::System {
			return self;
		}
		*SYSTEM
	}

	fn source(self) -> &'static str {
		match self.resolved() {
			Self::Spanish => include_str!("../locales/es/main.ftl"),
			Self::French => include_str!("../locales/fr/main.ftl"),
			Self::German => include_str!("../locales/de/main.ftl"),
			Self::Russian => include_str!("../locales/ru/main.ftl"),
			Self::PortugueseBrazil => include_str!("../locales/pt-BR/main.ftl"),
			Self::Turkish => include_str!("../locales/tr/main.ftl"),
			Self::Japanese => include_str!("../locales/ja/main.ftl"),
			Self::Korean => include_str!("../locales/ko/main.ftl"),
			Self::Polish => include_str!("../locales/pl/main.ftl"),
			Self::Italian => include_str!("../locales/it/main.ftl"),
			Self::Czech => include_str!("../locales/cs/main.ftl"),
			Self::ChineseTraditional => include_str!("../locales/zh-TW/main.ftl"),
			Self::ChineseSimplified => include_str!("../locales/zh-CN/main.ftl"),
			Self::Vietnamese => include_str!("../locales/vi/main.ftl"),
			Self::Arabic => include_str!("../locales/ar/main.ftl"),
			_ => include_str!("../locales/en-US/main.ftl"),
		}
	}

	fn load(self) -> ActiveBundle {
		let language = self.resolved();
		let resource = FluentResource::try_new(language.source().to_owned())
			.unwrap_or_else(|(_, errors)| panic!("invalid Fluent catalog: {errors:?}"));
		let mut bundle = FluentBundle::new_concurrent(vec![language.identifier().clone()]);
		bundle.set_formatter(Some(match language {
			Self::German
			| Self::Spanish
			| Self::Italian
			| Self::PortugueseBrazil
			| Self::Turkish
			| Self::Vietnamese => |value, _| format_grouped_number(value, '.'),
			Self::French | Self::Czech | Self::Polish | Self::Russian => {
				|value, _| format_grouped_number(value, '\u{00a0}')
			}
			_ => |value, _| format_grouped_number(value, ','),
		}));
		bundle
			.add_resource(resource)
			.unwrap_or_else(|errors| panic!("invalid Fluent messages: {errors:?}"));
		ActiveBundle { language, bundle }
	}

	fn lookup_in_bundle(
		bundle: &FluentBundle<FluentResource>,
		key: &str,
		args: Option<&FluentArgs<'_>>,
	) -> Option<String> {
		let pattern = if let Some((message, attribute)) = key.split_once('.') {
			bundle
				.get_message(message)?
				.attributes()
				.find(|value| value.id() == attribute)?
				.value()
		} else {
			bundle.get_message(key)?.value()?
		};
		let mut errors = Vec::new();
		let value = bundle
			.format_pattern(pattern, args, &mut errors)
			.into_owned();
		errors.is_empty().then_some(value)
	}

	fn lookup(self, key: &str, args: Option<&FluentArgs<'_>>) -> Option<String> {
		let language = self.resolved();
		let result = ACTIVE_BUNDLE.with_borrow_mut(|active| {
			if active
				.as_ref()
				.is_none_or(|active| active.language != language)
			{
				*active = Some(language.load());
			}
			active
				.as_ref()
				.and_then(|active| Self::lookup_in_bundle(&active.bundle, key, args))
		});
		if result.is_some() || language == Self::English {
			return result;
		}
		FALLBACK_BUNDLE.with_borrow_mut(|fallback| {
			if fallback.is_none() {
				*fallback = Some(Self::English.load());
			}
			fallback
				.as_ref()
				.and_then(|fb| Self::lookup_in_bundle(&fb.bundle, key, args))
		})
	}

	fn identifier(self) -> &'static LanguageIdentifier {
		match self.resolved() {
			Self::Spanish => &SPANISH,
			Self::French => &FRENCH,
			Self::German => &GERMAN,
			Self::Russian => &RUSSIAN,
			Self::PortugueseBrazil => &PORTUGUESE_BRAZIL,
			Self::Turkish => &TURKISH,
			Self::Japanese => &JAPANESE,
			Self::Korean => &KOREAN,
			Self::Polish => &POLISH,
			Self::Italian => &ITALIAN,
			Self::Czech => &CZECH,
			Self::ChineseTraditional => &CHINESE_TRADITIONAL,
			Self::ChineseSimplified => &CHINESE_SIMPLIFIED,
			Self::Vietnamese => &VIETNAMESE,
			Self::Arabic => &ARABIC,
			_ => &ENGLISH,
		}
	}
}

#[cfg(test)]
pub fn set_current(language: Language) {
	TEST_CURRENT.set(language);
}

#[cfg(not(test))]
pub fn set_current(language: Language) {
	if CURRENT.swap(language as u8, Ordering::Relaxed) != language as u8 {
		ACTIVE_BUNDLE.with_borrow_mut(|active| *active = None);
	}
}

pub fn translate(key: &str) -> String {
	current().text(key)
}

pub fn translate_args(key: &str, values: &[(&'static str, &str)]) -> String {
	current().text_with_args(key, values)
}

/// Like [`translate_args`], with a numeric `$count` for plural selection.
pub fn translate_count(key: &str, count: usize, values: &[(&'static str, &str)]) -> String {
	current().text_with_count(key, Some(count), values)
}

/// Like [`translate_args`], or `None` when the catalog lacks the key.
pub fn try_translate_args(key: &str, values: &[(&'static str, String)]) -> Option<String> {
	let mut args = FluentArgs::with_capacity(values.len());
	for (name, value) in values {
		args.set(*name, value.as_str());
	}
	current().lookup(key, Some(&args))
}

/// A system message's styled runs in the interface language.
pub fn system_segments(system: &model::SystemMessage) -> Vec<model::Segment> {
	system.localized(try_translate_args)
}

/// [`model::Message::display_text`] with system descriptions in the interface language.
pub fn message_text(message: &model::Message) -> std::borrow::Cow<'_, str> {
	let Some(system) = message.system_message() else {
		return message.content.as_str().into();
	};
	let summary: String = system_segments(&system)
		.iter()
		.map(|segment| segment.text.as_str())
		.collect();
	if system.content_shown || message.content.is_empty() {
		summary.into()
	} else {
		format!("{summary}\n{}", message.content).into()
	}
}

/// Translate a semantic key while leaving service- or user-provided text untouched.
pub fn translate_if_key(value: &str) -> String {
	current()
		.try_text(value)
		.unwrap_or_else(|| value.to_owned())
}

#[cfg(test)]
pub(crate) fn current() -> Language {
	TEST_CURRENT.get()
}

#[cfg(not(test))]
pub(crate) fn current() -> Language {
	let value = CURRENT.load(Ordering::Relaxed);
	Language::ALL
		.into_iter()
		.find(|language| *language as u8 == value)
		.unwrap_or_default()
}

fn format_grouped_number(value: &FluentValue<'_>, separator: char) -> Option<String> {
	let FluentValue::Number(number) = value else {
		return None;
	};
	if !number.options.use_grouping
		|| number.options.style != FluentNumberStyle::Decimal
		|| !number.value.is_finite()
		|| number.value.fract() != 0.0
		|| number.options.minimum_fraction_digits.is_some()
		|| number.options.minimum_integer_digits.is_some()
	{
		return None;
	}
	let raw = number.as_string();
	let (sign, digits) = raw
		.strip_prefix('-')
		.map_or(("", raw.as_ref()), |rest| ("-", rest));
	if digits.len() < 4 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
		return None;
	}
	let mut out = String::with_capacity(sign.len() + digits.len() + (digits.len() - 1) / 3);
	out.push_str(sign);
	let head = match digits.len() % 3 {
		0 => 3,
		rem => rem,
	};
	out.push_str(&digits[..head]);
	for chunk in digits.as_bytes()[head..].chunks(3) {
		out.push(separator);
		out.push_str(std::str::from_utf8(chunk).expect("ASCII digits"));
	}
	Some(out)
}

fn language_from_tag(tag: &str) -> Language {
	// Chinese uses script/region subtags; other languages keep primary-subtag matching.
	let normalized = tag
		.split('.')
		.next()
		.unwrap_or_default()
		.to_ascii_lowercase()
		.replace('_', "-");
	if let Some(suffix) = normalized.strip_prefix("zh-") {
		let mut subtags = suffix.split('-');
		let first = subtags.next().unwrap_or_default();
		let (script, region) = if first.len() == 4 && first.bytes().all(|c| c.is_ascii_alphabetic())
		{
			(first, subtags.next().unwrap_or_default())
		} else {
			("", first)
		};
		return if script == "hant" || (script != "hans" && matches!(region, "tw" | "hk" | "mo")) {
			Language::ChineseTraditional
		} else {
			Language::ChineseSimplified
		};
	} else if normalized == "zh" {
		return Language::ChineseSimplified;
	}
	match normalized.split('-').next().unwrap_or_default() {
		"es" => Language::Spanish,
		"fr" => Language::French,
		"de" => Language::German,
		"ru" => Language::Russian,
		"pt" => Language::PortugueseBrazil,
		"tr" => Language::Turkish,
		"ja" => Language::Japanese,
		"ko" => Language::Korean,
		"pl" => Language::Polish,
		"it" => Language::Italian,
		"cs" => Language::Czech,
		"vi" => Language::Vietnamese,
		"ar" => Language::Arabic,
		_ => Language::English,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn voice_control_labels_resolve_in_every_catalog() {
		for language in Language::ALL {
			let bundle = language.resolved().load();
			for key in [
				"voice-participant",
				"voice-your-screen",
				"voice-stop-watching",
				"voice-stop-sharing",
				"voice-fullscreen",
				"voice-fullscreen-hint",
				"voice-join-audio-hint",
				"voice-join-listen-hint",
				"voice-stop-sharing-camera",
				"voice-camera-off-offline-preview",
				"voice-camera-requires-h264",
				"voice-camera-unavailable-permissions",
				"voice-share-camera-with-call",
				"voice-stop-sharing-screen",
				"voice-share-screen-or-window",
				"voice-screen-share-requires-desktop",
				"voice-share-your-screen",
				"voice-live",
			] {
				assert!(
					Language::lookup_in_bundle(&bundle.bundle, key, None).is_some(),
					"{language:?} {key}"
				);
			}
		}
	}

	#[test]
	fn arabic_layout_preserves_empty_rows_with_their_line_height() {
		let ctx = egui::Context::default();
		let mut heights = Vec::new();
		let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
			let job = |text| {
				egui::text::LayoutJob::single_section(
					text,
					egui::TextFormat {
						line_height: Some(24.0),
						..Default::default()
					},
				)
			};
			// Blank rows at the start, between paragraphs and after the final newline.
			for text in ["\nA\n\nB\n", "\nأ\n\nب\n"] {
				let galley = ui
					.ctx()
					.fonts_mut(|fonts| fonts.layout_job(job(text.to_owned())));
				assert_eq!(galley.rows.len(), 5);
				heights.push([0, 2, 4].map(|index| {
					let row = &galley.rows[index];
					assert!(row.glyphs.is_empty());
					row.size.y
				}));
			}
		});
		output.textures_delta.clear();
		assert!(heights[0].iter().all(|height| *height > 0.0));
		assert_eq!(heights[0], heights[1]);
	}

	#[test]
	fn mixed_direction_labels_and_ordinary_editors_use_their_own_ordering() {
		let ctx = egui::Context::default();
		let mut draft = "a אב b".to_owned();
		let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
			let editor = egui::TextEdit::singleline(&mut draft).show(ui);
			let characters = |galley: &egui::Galley| {
				galley.rows[0]
					.glyphs
					.iter()
					.map(|glyph| glyph.chr)
					.collect::<String>()
			};
			assert_eq!(characters(&editor.galley), draft);
			let mixed = ui.painter().layout_no_wrap(
				"Привет مرحبا".to_owned(),
				egui::FontId::default(),
				egui::Color32::WHITE,
			);
			assert!(
				characters(&mixed).starts_with("Привет "),
				"{:?}",
				characters(&mixed)
			);
		});
		output.textures_delta.clear();
	}

	#[test]
	fn arabic_unread_messages_format_with_only_the_callers_arguments() {
		for key in [
			"timeline-unread-banner-new-since",
			"timeline-unread-banner-new-since-more",
		] {
			let bundle = Language::Arabic.load();
			for count in [1u32, 2, 5, 11] {
				let mut args = FluentArgs::new();
				args.set("count", count);
				args.set("time", "12:00");
				assert!(Language::lookup_in_bundle(&bundle.bundle, key, Some(&args)).is_some());
			}
		}
	}

	#[test]
	fn negotiates_supported_languages_and_falls_back_to_english() {
		assert_eq!(language_from_tag("cs-CZ"), Language::Czech);
		assert_eq!(language_from_tag("cs_CZ"), Language::Czech);
		assert_eq!(language_from_tag("es-MX"), Language::Spanish);
		assert_eq!(language_from_tag("pt-PT"), Language::PortugueseBrazil);
		assert_eq!(language_from_tag("de-DE"), Language::German);
		for tag in ["ko", "ko-KR", "ko_KR.UTF-8", "KO-kr"] {
			assert_eq!(language_from_tag(tag), Language::Korean);
		}
		for tag in ["vi", "vi-VN", "vi_VN.UTF-8", "VI-vn"] {
			assert_eq!(language_from_tag(tag), Language::Vietnamese);
		}
		for tag in ["ar", "ar-SA", "ar_EG.UTF-8", "AR-eg"] {
			assert_eq!(language_from_tag(tag), Language::Arabic);
		}
		assert_eq!(language_from_tag("unknown"), Language::English);
		assert_eq!(language_from_tag("zh-TW"), Language::ChineseTraditional);
		assert_eq!(
			language_from_tag("zh_TW.UTF-8"),
			Language::ChineseTraditional
		);
		assert_eq!(language_from_tag("zh-Hant"), Language::ChineseTraditional);
		assert_eq!(language_from_tag("zh-HK"), Language::ChineseTraditional);
		for tag in ["zh-HK-u-nu-latn", "zh-Hant-CN", "zh-MO-x-hans"] {
			assert_eq!(
				language_from_tag(tag),
				Language::ChineseTraditional,
				"{tag}"
			);
		}
		for tag in [
			"zh-Hans-x-hant",
			"zh-Hans-TW",
			"zh-x-hant",
			"zh-u-rg-twzzzz",
			"zh-foo-hk",
		] {
			assert_eq!(language_from_tag(tag), Language::ChineseSimplified, "{tag}");
		}
		assert_eq!(language_from_tag("zh-CN"), Language::ChineseSimplified);
		assert_eq!(language_from_tag("zh"), Language::ChineseSimplified);
		assert_eq!(
			language_from_tag("zh_SG.UTF-8"),
			Language::ChineseSimplified
		);
		for language in Language::ALL
			.into_iter()
			.filter(|language| !matches!(language, Language::System | Language::English))
		{
			assert!(!language.text("page-general").is_empty());
			assert_eq!(Language::from_preference(language.preference()), language);
		}
		assert_eq!(Language::Czech.text("page-general"), "Obecné");
		assert_eq!(Language::Japanese.text("page-general"), "一般");
		assert_eq!(Language::ChineseTraditional.text("page-general"), "一般");
		assert_eq!(Language::ChineseSimplified.text("page-general"), "一般");
		assert_eq!(Language::Arabic.direction(), TextDirection::Rtl);
		assert!(Language::Arabic.is_rtl());
		assert!(!Language::English.is_rtl());
		assert_eq!(
			Language::ChineseTraditional.text("page-voice"),
			"語音及視訊"
		);
		assert_eq!(Language::ChineseSimplified.text("page-voice"), "语音及视频");
		assert_eq!(Language::Czech.text("message-menu-copy"), "Kopírovat text");
		assert_eq!(
			Language::Czech.text("voice-device-default"),
			"Výchozí nastavení systému"
		);
		assert_eq!(Language::English.text("message-menu-copy"), "Copy Text");
		assert!(Language::English.try_text("Copy message").is_none());
		assert_eq!(
			Language::English.text_with_args(
				"channel-menu-delete-category-confirm",
				&[("name", "General")],
			),
			"Delete \u{2068}General\u{2069}? Its channels will remain in the server. This cannot be undone."
		);
	}

	#[test]
	fn localized_tray_menu_formats_polish_dynamic_labels() {
		let language = Language::Polish;
		assert_eq!(language.text("tray-show"), "Pokaż Serein");
		for count in [1, 2, 5, 22] {
			let text = language.text_with_count("tray-unread", Some(count), &[]);
			assert!(text.starts_with("Nieprzeczytane wzmianki i wiadomości prywatne:"));
			assert!(text.contains(&count.to_string()));
		}
		let text = language.text_with_args("tray-in-voice", &[("channel", "Kanał_ą&")]);
		assert!(text.starts_with("Kanał głosowy:"));
		assert!(text.contains("Kanał_ą&"));
	}

	#[test]
	fn rtl_preview_limit_resolves_in_every_supported_catalog() {
		for language in Language::ALL {
			let notice = language.try_text("message-preview-limit");
			assert!(
				notice.is_some_and(|value| !value.trim().is_empty()),
				"{language:?}: missing native layout limit notice"
			);
			assert!(
				!language
					.text("message-preview-limit")
					.contains("Unknown localization key")
			);
			if !matches!(language, Language::System | Language::English) {
				assert_ne!(
					language.text("message-preview-limit"),
					Language::English.text("message-preview-limit"),
					"{language:?}: untranslated native layout limit notice"
				);
			}
		}
	}

	#[test]
	fn system_messages_keep_styled_names_in_every_catalog() {
		let mut message = test_support::message(1, model::Id(2));
		message.author.name = "m.artin".into();
		message.content.clear();
		let english = (0..=u8::MAX)
			.filter_map(|kind| {
				message.kind = kind;
				message.system_message()
			})
			.collect::<Vec<_>>();
		for language in Language::ALL {
			set_current(language);
			for system in &english {
				let segments = system_segments(system);
				let names = |segments: &[model::Segment]| {
					segments.iter().filter(|s| s.user.is_some()).count()
				};
				assert_eq!(
					names(&segments),
					names(&system.segments),
					"{language:?} {}",
					system.key
				);
				let text: String = segments.iter().map(|s| s.text.as_str()).collect();
				assert!(
					!text.contains(['\u{e000}', '\u{2068}', '\u{2069}'])
						&& !text.starts_with("Unknown localization key:"),
					"{language:?} {}: {text}",
					system.key
				);
			}
		}
		set_current(Language::Czech);
		message.kind = 7;
		let joined = system_segments(&message.system_message().unwrap());
		assert_eq!(joined[1].text, "m.artin");
		assert!(joined[1].strong);
		assert_eq!(
			joined.iter().map(|s| s.text.as_str()).collect::<String>(),
			"Vítejte, m.artin! Připojil(a) se k serveru."
		);
		set_current(Language::English);
		assert_eq!(
			message_text(&message),
			"Welcome, m.artin! Joined the server."
		);
	}

	#[test]
	fn every_catalog_formats_every_english_message_without_fallback() {
		let english = Language::English.source();
		let mut args = FluentArgs::new();
		for variable in english.split('$').skip(1) {
			let name = variable
				.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
				.next()
				.unwrap();
			args.set(name, "test");
		}
		for language in Language::ALL
			.into_iter()
			.filter(|language| !matches!(language, Language::System | Language::English))
		{
			let catalog = language.load();
			for count in [0, 1, 2, 5, 100] {
				args.set("count", count);
				for key in english.lines().filter_map(|line| {
					(!line.starts_with(['#', ' ', '\t']))
						.then(|| line.split_once('=').map(|(key, _)| key.trim_end()))
						.flatten()
				}) {
					assert!(
						Language::lookup_in_bundle(&catalog.bundle, key, Some(&args))
							.is_some_and(|text| !text.trim().is_empty()),
						"{language:?} catalog cannot format {key} with count {count}"
					);
				}
				// Count-driven UI must use the translated catalog, not valid-but-untranslated
				// English select expressions. Check behavior rather than pinning copy.
				for key in [
					"settings-image-cache-days",
					"timeline-present-control-new-messages",
					"timeline-unread-banner-new-since",
					"timeline-unread-banner-new-since-more",
					"settings-idle-after-minutes",
				] {
					// French spells "minute(s)" exactly like English.
					if (language, key) == (Language::French, "settings-idle-after-minutes") {
						continue;
					}
					assert_ne!(
						Language::lookup_in_bundle(&catalog.bundle, key, Some(&args)),
						Language::English.lookup(key, Some(&args)),
						"{language:?} count message remains English: {key}"
					);
				}
			}
		}
	}

	#[test]
	fn russian_typing_verb_is_singular_only_for_one_typist() {
		set_current(Language::Russian);
		// CLDR `one` also covers 21 and 31, which are groups that need the plural verb.
		assert_eq!(translate_count("typing-verb", 1, &[]), " печатает…");
		assert_eq!(translate_count("typing-verb", 21, &[]), " печатают…");
	}

	#[test]
	fn keeps_only_the_last_requested_catalog_loaded() {
		ACTIVE_BUNDLE.with_borrow_mut(|active| *active = None);
		assert_eq!(Language::English.text("page-general"), "General");
		ACTIVE_BUNDLE.with_borrow(|active| {
			assert_eq!(
				active.as_ref().map(|active| active.language),
				Some(Language::English)
			);
		});
		assert_eq!(Language::Czech.text("page-general"), "Obecné");
		ACTIVE_BUNDLE.with_borrow(|active| {
			assert_eq!(
				active.as_ref().map(|active| active.language),
				Some(Language::Czech)
			);
		});
	}

	#[test]
	fn formats_grouped_counts_per_locale_while_preserving_plural_selection() {
		assert!(
			Language::English
				.text_with_count("guild-tag-online", Some(999), &[])
				.contains("999")
		);
		for (language, expected_small, expected_large) in [
			// One representative per grouping-separator class (comma, dot, NBSP);
			// locales sharing an arm are not pinned individually — the arm
			// assignment in Language::load is the source of truth.
			(Language::English, "1,240", "1,234,567"),
			(Language::German, "1.240", "1.234.567"),
			(Language::French, "1\u{00a0}240", "1\u{00a0}234\u{00a0}567"),
		] {
			let online = language.text_with_count("guild-tag-online", Some(1_240), &[]);
			assert!(
				online.contains(expected_small),
				"{language:?} expected {expected_small:?} in {online:?}"
			);
			let members = language.text_with_count("guild-tag-members", Some(1_234_567), &[]);
			assert!(
				members.contains(expected_large),
				"{language:?} expected {expected_large:?} in {members:?}"
			);
		}
		let one =
			Language::English.text_with_count("timeline-folded-blocked-messages", Some(1), &[]);
		let many =
			Language::English.text_with_count("timeline-folded-blocked-messages", Some(1_240), &[]);
		assert!(one.contains("Blocked Message") && !one.contains("Messages"));
		assert!(many.contains("1,240") && many.contains("Blocked Messages"));
	}
}
