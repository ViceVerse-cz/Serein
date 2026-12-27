//! Spell-check settings and dictionaries. Discord's Chromium checks the system language out of
//! the box and downloads other Hunspell dictionaries when picked; this does the same with the
//! system's Hunspell dictionaries and LibreOffice's. File and network work run on one
//! background thread, never during rendering.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use ui::spelling::{Detection, Dictionary, Language, Settings};

const FILE: &str = "spelling.json";
const MAX_FILE: u64 = 1024 * 1024;
/// How long a detected language whose dictionary failed to load is answered as failed
/// without trying again; the UI asks more often than this.
const DETECTION_BACKOFF: Duration = Duration::from_secs(10 * 60);
/// The largest offered dictionary is about 10 MiB.
const MAX_DICTIONARY: usize = 16 * 1024 * 1024;
/// Total size of the `dictionaries/` download cache; the least recently used pairs are
/// deleted beyond it. Holds a few of the largest offered dictionaries.
const MAX_CACHE: u64 = 64 * 1024 * 1024;
/// Files of the download cache looked at, so a cluttered directory cannot stall the worker.
const MAX_CACHE_ENTRIES: usize = 256;
/// LibreOffice's dictionaries, pinned so a download is the file this table describes.
const SOURCE: &str = "https://raw.githubusercontent.com/LibreOffice/dictionaries/c0865a85eb67dc377f2cf8e8fe2c4fa9e53f0dcb";
/// Code, path in the repository without the extension, the language's own name, and its
/// ISO 639-3 code as language detection reports it.
const DOWNLOADS: &[(&str, &str, &str, &str)] = &[
	("bg_BG", "bg_BG/bg_BG", "Български", "bul"),
	("cs_CZ", "cs_CZ/cs_CZ", "Čeština", "ces"),
	("da_DK", "da_DK/da_DK", "Dansk", "dan"),
	("de_DE", "de/de_DE_frami", "Deutsch", "deu"),
	("en_GB", "en/en_GB", "English (United Kingdom)", "eng"),
	("en_US", "en/en_US", "English (United States)", "eng"),
	("es_ES", "es/es_ES", "Español", "spa"),
	("he_IL", "he_IL/he_IL", "עברית", "heb"),
	("hr_HR", "hr_HR/hr_HR", "Hrvatski", "hrv"),
	("hu_HU", "hu_HU/hu_HU", "Magyar", "hun"),
	("id_ID", "id/id_ID", "Bahasa Indonesia", "ind"),
	("it_IT", "it_IT/it_IT", "Italiano", "ita"),
	("lt_LT", "lt_LT/lt", "Lietuvių", "lit"),
	("lv_LV", "lv_LV/lv_LV", "Latviešu", "lav"),
	("nb_NO", "no/nb_NO", "Norsk bokmål", "nob"),
	("nl_NL", "nl_NL/nl_NL", "Nederlands", "nld"),
	("pl_PL", "pl_PL/pl_PL", "Polski", "pol"),
	("pt_BR", "pt_BR/pt_BR", "Português (Brasil)", "por"),
	("pt_PT", "pt_PT/pt_PT", "Português (Portugal)", "por"),
	("ro_RO", "ro/ro_RO", "Română", "ron"),
	("ru_RU", "ru_RU/ru_RU", "Русский", "rus"),
	("sk_SK", "sk_SK/sk_SK", "Slovenčina", "slk"),
	("sr_Latn", "sr/sr-Latn", "Srpski (latinica)", "srp"),
	("uk_UA", "uk_UA/uk_UA", "Українська", "ukr"),
	("vi_VN", "vi/vi_VN", "Tiếng Việt", "vie"),
];

#[derive(serde::Serialize, serde::Deserialize)]
struct Stored {
	enabled: bool,
	languages: Vec<String>,
	words: BTreeSet<String>,
	#[serde(default)]
	excluded: BTreeSet<String>,
}

enum Update {
	Loaded(Settings),
	Available(Vec<Language>),
	Installed(String, Arc<Dictionary>),
	Failed(String),
	/// A detected language and what loading its dictionary found.
	Detected(String, Detection),
}

enum Request {
	Settings(Settings),
	Detect(String),
	/// An automatic dictionary the UI released to stay within `MAX_AUTOMATIC`.
	Release(String),
}

#[derive(Default)]
pub struct Spelling {
	updates: Option<mpsc::Receiver<Update>>,
	requests: Option<mpsc::Sender<Request>>,
}

impl Spelling {
	pub fn start(ctx: &eframe::egui::Context) -> Self {
		let (update, updates) = mpsc::channel();
		let (requests, receive) = mpsc::channel();
		let wake = ctx.clone();
		std::thread::spawn(move || worker(&update, &receive, &wake));
		Self {
			updates: Some(updates),
			requests: Some(requests),
		}
	}

	/// Applies loaded settings and dictionaries, and hands changes to the worker.
	pub fn sync(&mut self, messaging: &mut ui::MessagingUi) {
		if let Some(updates) = &self.updates {
			while let Ok(update) = updates.try_recv() {
				let spelling = &mut messaging.spelling;
				match update {
					Update::Loaded(settings) => {
						for code in settings.languages.iter().filter(|_| settings.enabled) {
							spelling.set_pending(code, true);
						}
						spelling.load(settings);
					}
					Update::Available(languages) => spelling.set_available(languages),
					Update::Installed(code, dictionary) => spelling.install(code, dictionary),
					Update::Failed(code) => spelling.mark_unavailable(&code),
					Update::Detected(language, loaded) => {
						spelling.install_detected(&language, loaded)
					}
				}
			}
		}
		let Some(requests) = &self.requests else {
			return;
		};
		if let Some(changed) = messaging.spelling.take_changed() {
			let _ = requests.send(Request::Settings(changed));
		}
		for language in messaging.spelling.take_detected() {
			let _ = requests.send(Request::Detect(language));
		}
		for code in messaging.spelling.take_released() {
			let _ = requests.send(Request::Release(code));
		}
	}
}

/// Background thread: reads the stored settings, loads the chosen dictionaries, then answers
/// settings changes and detected languages until the app drops its sender.
fn worker(
	update: &mpsc::Sender<Update>,
	requests: &mpsc::Receiver<Request>,
	wake: &eframe::egui::Context,
) {
	let send = |message| {
		let _ = update.send(message);
		wake.request_repaint();
	};
	let root = local_store::data_dir().ok();
	let installed = system_dictionaries();
	let current = root.as_deref().and_then(read).unwrap_or_else(|| Settings {
		languages: default_languages(&installed, sys_locale::get_locale().as_deref()),
		..Settings::default()
	});
	send(Update::Loaded(current.clone()));
	send(Update::Available(available(&installed)));
	run_worker(current, root.as_deref(), requests, send, load);
}

/// Processes settings in receive order and publishes dictionary changes after each batch.
/// While checking is off nothing is loaded or downloaded and no dictionary is kept.
fn run_worker(
	mut current: Settings,
	root: Option<&Path>,
	requests: &mpsc::Receiver<Request>,
	mut send: impl FnMut(Update),
	load_dictionary: impl Fn(&str, Option<&Path>) -> Option<Dictionary>,
) {
	let dictionaries = root.map(|root| root.join("dictionaries"));
	let mut loaded: BTreeMap<String, Arc<Dictionary>> = BTreeMap::new();
	// Languages that failed to load are not tried again on every request; unchecking and
	// checking one again retries it.
	let mut failed = BTreeSet::new();
	let mut automatic: BTreeMap<String, Arc<Dictionary>> = BTreeMap::new();
	// Codes in `automatic`, least recently detected first.
	let mut recent: Vec<String> = Vec::new();
	// Detected languages whose dictionary failed to load, and until when they are not tried
	// again, so a language that cannot load does not hold the worker in repeated downloads.
	let mut detect_failed: BTreeMap<String, Instant> = BTreeMap::new();
	loop {
		for code in current.languages.iter().filter(|_| current.enabled) {
			if loaded.contains_key(code) || failed.contains(code) {
				continue;
			}
			recent.retain(|recent| recent != code);
			let dictionary = automatic
				.remove(code)
				.or_else(|| load_dictionary(code, dictionaries.as_deref()).map(Arc::new));
			match dictionary {
				Some(dictionary) => {
					loaded.insert(code.clone(), dictionary.clone());
					send(Update::Installed(code.clone(), dictionary));
				}
				None => {
					diagnostics::record(
						diagnostics::Category::App,
						diagnostics::Level::Warn,
						"spelling dictionary unavailable",
					);
					failed.insert(code.clone());
					send(Update::Failed(code.clone()));
				}
			}
		}
		let mut next = None;
		let Ok(first) = requests.recv() else {
			return;
		};
		for request in std::iter::once(first).chain(requests.try_iter()) {
			match request {
				Request::Settings(settings) => {
					// Each snapshot clears what it unchecked, so uncheck-then-recheck within
					// one batch still reloads a dictionary the first snapshot dropped.
					let enabled = settings.enabled;
					loaded.retain(|code, _| enabled && settings.languages.contains(code));
					failed.retain(|code| enabled && settings.languages.contains(code));
					automatic.retain(|code, _| enabled && !settings.excluded.contains(code));
					recent.retain(|code| automatic.contains_key(code));
					if !enabled {
						detect_failed.clear();
					}
					next = Some(settings);
				}
				Request::Release(code) => {
					automatic.remove(&code);
					recent.retain(|recent| *recent != code);
				}
				Request::Detect(language) => {
					let settings = next.as_ref().unwrap_or(&current);
					let code = settings
						.enabled
						.then(|| {
							dictionary_for(&language, &settings.languages, &system_dictionaries())
						})
						.flatten();
					let found = match code {
						None => Detection::Unsupported,
						Some(code) if settings.excluded.contains(&code) => Detection::Unsupported,
						Some(code) => match loaded.get(&code).or_else(|| automatic.get(&code)) {
							Some(dictionary) => {
								if automatic.contains_key(&code) {
									recent.retain(|recent| *recent != code);
									recent.push(code.clone());
								}
								Detection::Loaded(code, dictionary.clone())
							}
							None if detect_failed
								.get(&code)
								.is_some_and(|until| Instant::now() < *until) =>
							{
								Detection::Failed
							}
							None => match load_dictionary(&code, dictionaries.as_deref()) {
								Some(dictionary) => {
									let dictionary = Arc::new(dictionary);
									detect_failed.remove(&code);
									automatic.insert(code.clone(), dictionary.clone());
									recent.push(code.clone());
									// The UI releases its least recent one too and says so;
									// this keeps the worker bounded on its own.
									while recent.len() > ui::spelling::MAX_AUTOMATIC {
										automatic.remove(&recent.remove(0));
									}
									Detection::Loaded(code, dictionary)
								}
								None => {
									detect_failed.insert(code, Instant::now() + DETECTION_BACKOFF);
									Detection::Failed
								}
							},
						},
					};
					send(Update::Detected(language, found));
				}
			}
		}
		let Some(next) = next else {
			continue;
		};
		if let Some(root) = root {
			write(root, &next);
		}
		current = next;
	}
}

/// Reads `spelling.json`, dropping invalid codes and over-long or excess words.
fn read(root: &Path) -> Option<Settings> {
	let path = root.join(FILE);
	(std::fs::metadata(&path).ok()?.len() <= MAX_FILE).then_some(())?;
	let stored: Stored = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
	Some(Settings {
		enabled: stored.enabled,
		languages: stored
			.languages
			.into_iter()
			.filter(|code| valid_code(code))
			.collect(),
		words: stored
			.words
			.into_iter()
			.filter(|word| word.len() <= ui::spelling::MAX_WORD_BYTES)
			.take(ui::spelling::MAX_WORDS)
			.collect(),
		excluded: stored
			.excluded
			.into_iter()
			.filter(|code| valid_code(code))
			.collect(),
	})
}

fn write(root: &Path, settings: &Settings) {
	let stored = Stored {
		enabled: settings.enabled,
		languages: settings.languages.clone(),
		words: settings.words.clone(),
		excluded: settings.excluded.clone(),
	};
	let Ok(bytes) = serde_json::to_vec(&stored) else {
		return;
	};
	let path = root.join(FILE);
	let partial = path.with_extension("json.partial");
	let _ = std::fs::create_dir_all(root)
		.and_then(|()| std::fs::write(&partial, bytes))
		.and_then(|()| std::fs::rename(partial, path));
}

fn valid_code(code: &str) -> bool {
	!code.is_empty()
		&& code.len() <= 32
		&& code
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Directories holding the system's Hunspell dictionaries.
fn system_directories() -> Vec<PathBuf> {
	let mut out = Vec::new();
	let data = std::env::var("XDG_DATA_DIRS")
		.ok()
		.filter(|dirs| !dirs.is_empty())
		.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
	for dir in data.split(':').filter(|dir| !dir.is_empty()) {
		out.push(Path::new(dir).join("hunspell"));
		out.push(Path::new(dir).join("myspell"));
		out.push(Path::new(dir).join("myspell/dicts"));
	}
	out
}

/// Codes of the dictionaries installed on the system.
fn system_dictionaries() -> BTreeSet<String> {
	let mut out = BTreeSet::new();
	for dir in system_directories() {
		let Ok(entries) = std::fs::read_dir(dir) else {
			continue;
		};
		for entry in entries.flatten().take(1024) {
			let path = entry.path();
			if path.extension().is_some_and(|ext| ext == "dic")
				&& path.with_extension("aff").exists()
				&& let Some(code) = path.file_stem().and_then(|stem| stem.to_str())
				&& valid_code(code)
			{
				out.insert(code.to_owned());
			}
		}
	}
	out
}

/// The dictionary for a language detected in written text: a variant the user selected, else
/// the system's own variant of it when there is one, else the first offered.
fn dictionary_for(
	language: &str,
	selected: &[String],
	installed: &BTreeSet<String>,
) -> Option<String> {
	let offered: Vec<&str> = DOWNLOADS
		.iter()
		.filter(|(.., iso)| *iso == language)
		.map(|(code, ..)| *code)
		.collect();
	let locale = sys_locale::get_locale()
		.unwrap_or_default()
		.replace('-', "_");
	offered
		.iter()
		.find(|code| selected.iter().any(|selected| selected == *code))
		.or_else(|| offered.iter().find(|code| locale.starts_with(**code)))
		.or_else(|| offered.iter().find(|code| installed.contains(**code)))
		.or_else(|| offered.first())
		.map(|code| (*code).to_owned())
}

/// The system language first, as Discord checks it without being asked, then English.
fn default_languages(installed: &BTreeSet<String>, locale: Option<&str>) -> Vec<String> {
	let locale = locale.unwrap_or_default().replace('-', "_");
	let locale = locale.split(['.', '@']).next().unwrap_or_default();
	let language = locale.split('_').next().unwrap_or_default();
	let mut known = installed
		.iter()
		.map(String::as_str)
		.chain(DOWNLOADS.iter().map(|(code, ..)| *code));
	let selected = known
		.clone()
		.find(|&code| code == locale)
		.or_else(|| known.find(|code| code.split('_').next() == Some(language)));
	let mut out: Vec<String> = selected.into_iter().map(str::to_owned).collect();
	if language != "en" || out.is_empty() {
		out.push("en_US".to_owned());
	}
	out
}

/// The languages offered in the menu: the downloadable table plus system dictionaries,
/// sorted by name.
fn available(installed: &BTreeSet<String>) -> Vec<Language> {
	let mut out: Vec<Language> = DOWNLOADS
		.iter()
		.map(|(code, _, name, _)| Language {
			code: (*code).to_owned(),
			name: (*name).to_owned(),
		})
		.collect();
	for code in installed {
		if !out.iter().any(|language| &language.code == code) {
			out.push(Language {
				code: code.clone(),
				name: code.clone(),
			});
		}
	}
	out.sort_by(|a, b| a.name.cmp(&b.name));
	out
}

/// A dictionary from the system, a previous download or LibreOffice, in that order.
fn load(code: &str, downloads: Option<&Path>) -> Option<Dictionary> {
	let mut directories = system_directories();
	directories.extend(downloads.map(Path::to_path_buf));
	for dir in directories {
		let aff = dir.join(format!("{code}.aff"));
		let dic = dir.join(format!("{code}.dic"));
		if let (Some(aff), Some(dic)) = (read_bounded(&aff), read_bounded(&dic))
			&& let Some(dictionary) = parse(&aff, &dic)
		{
			if Some(dir.as_path()) == downloads {
				// The cache evicts by the `.dic` file's modification time.
				let _ = std::fs::File::options()
					.append(true)
					.open(dir.join(format!("{code}.dic")))
					.and_then(|file| file.set_modified(std::time::SystemTime::now()));
			}
			return Some(dictionary);
		}
	}
	let downloads = downloads?;
	let (_, path, ..) = DOWNLOADS.iter().find(|(known, ..)| *known == code)?;
	let aff = download(&format!("{SOURCE}/{path}.aff"))?;
	let dic = download(&format!("{SOURCE}/{path}.dic"))?;
	let dictionary = parse(&aff, &dic)?;
	std::fs::create_dir_all(downloads).ok()?;
	for (ext, bytes) in [("aff", &aff), ("dic", &dic)] {
		let target = downloads.join(format!("{code}.{ext}"));
		let partial = target.with_extension(format!("{ext}.partial"));
		std::fs::write(&partial, bytes)
			.and_then(|()| std::fs::rename(partial, target))
			.ok()?;
	}
	prune_cache(downloads, code, MAX_CACHE);
	Some(dictionary)
}

/// Deletes leftover `.partial` files and the least recently used dictionary pairs of the
/// download cache until it holds at most `max` bytes, keeping `keep`.
fn prune_cache(dir: &Path, keep: &str, max: u64) {
	let Ok(entries) = std::fs::read_dir(dir) else {
		return;
	};
	// Per code: bytes of its files and when its `.dic` was last used.
	let mut pairs: BTreeMap<String, (u64, std::time::SystemTime)> = BTreeMap::new();
	for entry in entries.flatten().take(MAX_CACHE_ENTRIES) {
		let path = entry.path();
		let Ok(metadata) = entry.metadata() else {
			continue;
		};
		if !metadata.is_file() {
			continue;
		}
		let extension = path.extension().and_then(|ext| ext.to_str());
		if extension == Some("partial") {
			let _ = std::fs::remove_file(&path);
			continue;
		}
		let Some(code) = path.file_stem().and_then(|stem| stem.to_str()) else {
			continue;
		};
		if !matches!(extension, Some("aff" | "dic")) || !valid_code(code) {
			continue;
		}
		let pair = pairs
			.entry(code.to_owned())
			.or_insert((0, std::time::SystemTime::UNIX_EPOCH));
		pair.0 += metadata.len();
		if extension == Some("dic") {
			pair.1 = metadata
				.modified()
				.unwrap_or(std::time::SystemTime::UNIX_EPOCH);
		}
	}
	let mut total: u64 = pairs.values().map(|(bytes, _)| bytes).sum();
	let mut oldest: Vec<_> = pairs.into_iter().filter(|(code, _)| code != keep).collect();
	oldest.sort_by_key(|(_, (_, used))| *used);
	for (code, (bytes, _)) in oldest {
		if total <= max {
			break;
		}
		for ext in ["aff", "dic"] {
			let _ = std::fs::remove_file(dir.join(format!("{code}.{ext}")));
		}
		total = total.saturating_sub(bytes);
	}
}

/// Reads a dictionary file no larger than `MAX_DICTIONARY`.
fn read_bounded(path: &Path) -> Option<Vec<u8>> {
	(std::fs::metadata(path).ok()?.len() <= MAX_DICTIONARY as u64).then_some(())?;
	std::fs::read(path).ok()
}

/// ISO-8859-2 (Latin-2) differs from Latin-1 only in the upper 96 byte values.
fn decode_latin2(bytes: &[u8]) -> String {
	const UPPER: [char; 96] = [
		'\u{a0}', 'Ą', '˘', 'Ł', '¤', 'Ľ', 'Ś', '§', '¨', 'Š', 'Ş', 'Ť', 'Ź', '\u{ad}', 'Ž', 'Ż',
		'°', 'ą', '˛', 'ł', '´', 'ľ', 'ś', 'ˇ', '¸', 'š', 'ş', 'ť', 'ź', '˝', 'ž', 'ż', 'Ŕ', 'Á',
		'Â', 'Ă', 'Ä', 'Ĺ', 'Ć', 'Ç', 'Č', 'É', 'Ę', 'Ë', 'Ě', 'Í', 'Î', 'Ď', 'Đ', 'Ń', 'Ň', 'Ó',
		'Ô', 'Ő', 'Ö', '×', 'Ř', 'Ů', 'Ú', 'Ű', 'Ü', 'Ý', 'Ţ', 'ß', 'ŕ', 'á', 'â', 'ă', 'ä', 'ĺ',
		'ć', 'ç', 'č', 'é', 'ę', 'ë', 'ě', 'í', 'î', 'ď', 'đ', 'ń', 'ň', 'ó', 'ô', 'ő', 'ö', '÷',
		'ř', 'ů', 'ú', 'ű', 'ü', 'ý', 'ţ', '˙',
	];
	bytes
		.iter()
		.map(|&byte| {
			if byte < 0xa0 {
				char::from(byte)
			} else {
				UPPER[usize::from(byte - 0xa0)]
			}
		})
		.collect()
}

/// Parses a Hunspell pair, decoding the encodings the offered dictionaries use.
fn parse(aff: &[u8], dic: &[u8]) -> Option<Dictionary> {
	// A byte-order mark would hide a leading `SET` line.
	const BOM: &[u8] = b"\xef\xbb\xbf";
	let aff = aff.strip_prefix(BOM).unwrap_or(aff);
	let dic = dic.strip_prefix(BOM).unwrap_or(dic);
	let encoding = aff
		.split(|b| *b == b'\n')
		.find_map(|line| line.strip_prefix(b"SET"))
		.map(|rest| String::from_utf8_lossy(rest).trim().to_ascii_uppercase())
		.unwrap_or_else(|| "ISO8859-1".into());
	let decode = |bytes: &[u8]| -> Option<String> {
		match encoding.as_str() {
			"UTF-8" => String::from_utf8(bytes.to_vec()).ok(),
			// Latin-1 maps each byte to the code point of the same value.
			"ISO8859-1" | "ISO-8859-1" => Some(bytes.iter().map(|&b| char::from(b)).collect()),
			"ISO8859-2" | "ISO-8859-2" => Some(decode_latin2(bytes)),
			_ => None,
		}
	};
	let aff = decode(aff)?;
	let dic = decode(dic)?;
	Dictionary::new(
		aff.trim_start_matches('\u{feff}'),
		dic.trim_start_matches('\u{feff}'),
	)
	.ok()
}

/// Downloads one dictionary file over HTTPS without redirects, refusing more than
/// `MAX_DICTIONARY` bytes.
fn download(url: &str) -> Option<Vec<u8>> {
	let runtime = tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
		.ok()?;
	runtime.block_on(async {
		let client = wreq::Client::builder()
			.no_proxy()
			.redirect(wreq::redirect::Policy::none())
			.timeout(Duration::from_secs(60))
			.build()
			.ok()?;
		let response = client.get(url).send().await.ok()?;
		if response.status() != wreq::StatusCode::OK {
			return None;
		}
		let mut bytes = Vec::new();
		let mut response_body = std::pin::pin!(response.bytes_stream());
		while let Some(chunk) = futures_util::StreamExt::next(&mut response_body)
			.await
			.transpose()
			.ok()?
		{
			bytes.extend_from_slice(&chunk);
			if bytes.len() > MAX_DICTIONARY {
				return None;
			}
		}
		Some(bytes)
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Unchecking and rechecking in one batch republishes the installed dictionary.
	#[test]
	fn batched_language_recheck_republishes_the_dictionary() {
		let selected = Settings {
			languages: vec!["ro_RO".into()],
			..Settings::default()
		};
		let (send, requests) = mpsc::channel();
		send.send(Request::Settings(Settings {
			excluded: ["ro_RO".to_owned()].into(),
			..Settings::default()
		}))
		.ok()
		.unwrap();
		send.send(Request::Settings(selected.clone())).ok().unwrap();
		drop(send);

		let mut installed = Vec::new();
		run_worker(
			selected,
			None,
			&requests,
			|update| {
				if let Update::Installed(code, dictionary) = update {
					assert!(dictionary.check("română"));
					installed.push(code);
				}
			},
			|code, _| {
				assert_eq!(code, "ro_RO");
				parse(b"SET UTF-8\n", "1\nromână\n".as_bytes())
			},
		);
		assert_eq!(installed, ["ro_RO", "ro_RO"]);
	}

	#[test]
	fn detection_reuses_the_selected_dictionary() {
		let (send, requests) = mpsc::channel();
		send.send(Request::Detect("ron".into())).ok().unwrap();
		drop(send);
		let mut selected = None;
		let mut detected = None;
		let loads = std::cell::Cell::new(0);
		run_worker(
			Settings {
				languages: vec!["ro_RO".into()],
				..Settings::default()
			},
			None,
			&requests,
			|update| match update {
				Update::Installed(_, dictionary) => selected = Some(dictionary),
				Update::Detected(_, Detection::Loaded(_, dictionary)) => {
					detected = Some(dictionary)
				}
				_ => {}
			},
			|_, _| {
				loads.set(loads.get() + 1);
				parse(b"SET UTF-8\n", "1\nromână\n".as_bytes())
			},
		);
		assert_eq!(loads.get(), 1);
		assert!(Arc::ptr_eq(&selected.unwrap(), &detected.unwrap()));
	}

	/// With checking off nothing is loaded or downloaded, even for a detected language; turning
	/// it on loads the chosen dictionary and turning it off again releases it.
	#[test]
	fn disabled_spelling_loads_and_keeps_no_dictionary() {
		let disabled = Settings {
			enabled: false,
			languages: vec!["ro_RO".into()],
			..Settings::default()
		};
		let (send, requests) = mpsc::channel();
		send.send(Request::Detect("ron".into())).ok().unwrap();
		send.send(Request::Settings(Settings {
			enabled: true,
			..disabled.clone()
		}))
		.ok()
		.unwrap();
		let mut send = Some(send);
		let mut detected = Vec::new();
		let loads = std::cell::Cell::new(0);
		run_worker(
			disabled.clone(),
			None,
			&requests,
			|update| match update {
				// Once loaded, turn checking off and detect again: the dictionary must not be
				// handed out from memory, nor loaded anew.
				Update::Installed(..) => {
					let send = send.take().unwrap();
					send.send(Request::Settings(disabled.clone())).ok().unwrap();
					send.send(Request::Detect("ron".into())).ok().unwrap();
				}
				Update::Detected(_, found) => {
					detected.push(matches!(found, Detection::Unsupported));
				}
				_ => {}
			},
			|_, _| {
				loads.set(loads.get() + 1);
				parse(b"SET UTF-8\n", "1\nromână\n".as_bytes())
			},
		);
		assert_eq!(loads.get(), 1);
		assert_eq!(detected, [true, true]);
	}

	#[test]
	fn supported_dictionary_encodings_parse_and_others_are_refused() {
		let latin1 = parse(b"SET ISO8859-1\n", b"1\nStra\xdfe\n").unwrap();
		assert!(latin1.check("Straße"));
		let utf8 = parse("SET UTF-8\n".as_bytes(), "1\nștiință\n".as_bytes()).unwrap();
		assert!(utf8.check("știință"));
		let bom = parse("\u{feff}SET UTF-8\n".as_bytes(), "1\nștiință\n".as_bytes()).unwrap();
		assert!(
			bom.check("știință"),
			"a byte-order mark does not hide the encoding"
		);
		let polish = parse(
			b"SET ISO8859-2\nSFX A Y 1\nSFX A a \xb1 a\n",
			b"2\nr\xeaka/A\n\xbf\xf3\xb3\xe6\n",
		)
		.unwrap();
		assert!(polish.check("ręką"));
		assert!(polish.check("żółć"));
		assert!(!polish.check("rękq"));
		assert!(
			parse(b"SET ISO-8859-2\n", b"1\ns\xb3owo\n")
				.unwrap()
				.check("słowo")
		);
		assert!(parse(b"SET ISO8859-5\n", b"1\nx\n").is_none());
	}

	#[test]
	fn detected_languages_map_to_an_offered_dictionary() {
		assert_eq!(
			dictionary_for("ron", &[], &BTreeSet::new()).as_deref(),
			Some("ro_RO")
		);
		assert_eq!(
			dictionary_for("pol", &[], &BTreeSet::new()).as_deref(),
			Some("pl_PL")
		);
		assert!(
			dictionary_for("eng", &[], &BTreeSet::new())
				.is_some_and(|code| code.starts_with("en_"))
		);
		assert_eq!(dictionary_for("xyz", &[], &BTreeSet::new()), None);
		// The variant the user chose wins over the device's, whatever the host locale is.
		for chosen in ["en_GB", "en_US"] {
			assert_eq!(
				dictionary_for("eng", &[chosen.to_owned()], &BTreeSet::new()).as_deref(),
				Some(chosen)
			);
		}
	}

	#[test]
	fn the_system_language_is_checked_first_then_english() {
		let installed: BTreeSet<String> = ["en_US".to_owned()].into();
		assert_eq!(
			default_languages(&installed, Some("ro-RO")),
			["ro_RO", "en_US"]
		);
		assert_eq!(
			default_languages(&installed, Some("pl-PL")),
			["pl_PL", "en_US"]
		);
		assert_eq!(
			default_languages(&installed, Some("en_GB.UTF-8")),
			["en_GB"]
		);
		assert_eq!(default_languages(&installed, Some("zz-ZZ")), ["en_US"]);
		assert_eq!(default_languages(&installed, None), ["en_US"]);
	}

	/// The download cache deletes the least recently used pairs and leftovers beyond its byte
	/// bound, never the dictionary just stored.
	#[test]
	fn the_download_cache_keeps_the_most_recent_dictionaries_within_its_bound() {
		let dir =
			std::env::temp_dir().join(format!("serein-spelling-cache-{}", std::process::id()));
		std::fs::create_dir_all(&dir).unwrap();
		let day = Duration::from_secs(24 * 60 * 60);
		let now = std::time::SystemTime::now();
		for (index, code) in ["aa_AA", "bb_BB", "cc_CC", "dd_DD"].iter().enumerate() {
			std::fs::write(dir.join(format!("{code}.aff")), [0; 10]).unwrap();
			let dic = dir.join(format!("{code}.dic"));
			std::fs::write(&dic, [0; 90]).unwrap();
			// aa_AA is the newest download yet used longest ago; dd_DD was used last.
			let used = if index == 0 {
				now - 9 * day
			} else {
				now - (4 - index as u32) * day
			};
			std::fs::File::options()
				.append(true)
				.open(&dic)
				.and_then(|file| file.set_modified(used))
				.unwrap();
		}
		std::fs::write(dir.join("ee_EE.dic.partial"), [0; 50]).unwrap();
		prune_cache(&dir, "aa_AA", 250);
		let mut left: Vec<_> = std::fs::read_dir(&dir)
			.unwrap()
			.map(|entry| entry.unwrap().file_name().into_string().unwrap())
			.collect();
		left.sort();
		std::fs::remove_dir_all(&dir).unwrap();
		assert_eq!(left, ["aa_AA.aff", "aa_AA.dic", "dd_DD.aff", "dd_DD.dic"]);
	}

	#[test]
	fn stored_settings_survive_a_round_trip() {
		let root = std::env::temp_dir().join(format!("serein-spelling-{}", std::process::id()));
		let settings = Settings {
			enabled: false,
			languages: vec!["ro_RO".into(), "../bad".into()],
			words: ["Serein".to_owned()].into(),
			excluded: ["en_US".to_owned(), "../bad".to_owned()].into(),
		};
		write(&root, &settings);
		let read = read(&root).unwrap();
		std::fs::remove_dir_all(&root).unwrap();
		assert!(!read.enabled);
		assert_eq!(read.languages, ["ro_RO"]);
		assert!(read.words.contains("Serein"));
		assert_eq!(read.excluded, ["en_US".to_owned()].into());
	}
}
