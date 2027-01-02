//! Released Firefox Translations model records, catalog routes and language packages.
//!
//! Records come from Mozilla's `translations-models-v2` Remote Settings collection. Only
//! released desktop models of the supported major version are admitted, so the catalog mirrors
//! <https://mozilla.github.io/translations/firefox-models/> for a desktop client.

use crate::language::{native_name, normalize_tag, valid_tag};
use crate::store::{
	MAX_CACHE_BYTES, MAX_CATALOG_BYTES, MAX_FILE_DECOMPRESSED_BYTES, MAX_FILE_DOWNLOAD_BYTES,
	MAX_PAIR_BYTES,
};
use serde::Deserialize;
use std::{
	collections::{BTreeMap, BTreeSet},
	path::Path,
};

pub const RECORDS_URL: &str = "https://firefox.settings.services.mozilla.com/v1/buckets/main/collections/translations-models-v2/records";
pub const CDN_ROOT: &str = "https://firefox-settings-attachments.cdn.mozilla.net";
/// Release models for the current marian backend major version.
pub const SUPPORTED_MAJOR: u64 = 3;
/// Hub language used for two-leg routes; all released pairs connect to it.
pub const HUB: &str = "en";
const MAX_RECORDS: usize = 4096;

/// Released desktop `filter_expression` values. Android-only and pre-release filters are excluded.
fn desktop_release(filter: &str) -> bool {
	matches!(
		filter,
		"" | "env.appinfo.OS != 'Android'"
			| "env.appinfo.OS != 'Android' || env.channel != 'release'"
	)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FileType {
	Model,
	Vocab,
	SrcVocab,
	TrgVocab,
}

impl FileType {
	fn parse(value: &str) -> Option<Self> {
		match value {
			"model" => Some(Self::Model),
			"vocab" => Some(Self::Vocab),
			"srcvocab" => Some(Self::SrcVocab),
			"trgvocab" => Some(Self::TrgVocab),
			_ => None,
		}
	}

	pub fn prefix(self) -> &'static str {
		match self {
			Self::Model => "model.",
			Self::Vocab => "vocab.",
			Self::SrcVocab => "srcvocab.",
			Self::TrgVocab => "trgvocab.",
		}
	}
}

/// One verified model file in the released catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelRecord {
	pub name: String,
	pub file_type: FileType,
	pub source: String,
	pub target: String,
	pub version: String,
	/// Lowercase hex SHA-256 of the decompressed file.
	pub hash: String,
	pub decompressed_size: u64,
	/// Size of the zstd-compressed attachment.
	pub download_size: u64,
	pub location: String,
}

impl ModelRecord {
	pub fn url(&self) -> String {
		format!("{CDN_ROOT}/{}", self.location)
	}
}

/// One directional model plus its source/target vocabularies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pair {
	pub source: String,
	pub target: String,
	pub version: String,
	pub files: Vec<ModelRecord>,
}

impl Pair {
	pub fn key(&self) -> (String, String) {
		(self.source.clone(), self.target.clone())
	}
	pub fn dir_name(&self) -> String {
		format!("{}-{}", self.source, self.target)
	}
	pub fn download_size(&self) -> u64 {
		self.files.iter().map(|f| f.download_size).sum()
	}
	pub fn decompressed_size(&self) -> u64 {
		self.files.iter().map(|f| f.decompressed_size).sum()
	}
	pub fn model(&self) -> &ModelRecord {
		self.files
			.iter()
			.find(|f| f.file_type == FileType::Model)
			.expect("pair has a model file")
	}
	pub fn vocabfiles(&self) -> (&ModelRecord, &ModelRecord) {
		if let Some(vocab) = self.files.iter().find(|f| f.file_type == FileType::Vocab) {
			return (vocab, vocab);
		}
		let src = self
			.files
			.iter()
			.find(|f| f.file_type == FileType::SrcVocab)
			.expect("pair has srcvocab");
		let trg = self
			.files
			.iter()
			.find(|f| f.file_type == FileType::TrgVocab)
			.expect("pair has trgvocab");
		(src, trg)
	}
}

/// A language reachable in the released catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Language {
	pub tag: String,
	pub name: String,
}

/// How to realize a language pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
	Direct {
		source: String,
		target: String,
	},
	Pivot {
		source: String,
		pivot: String,
		target: String,
	},
}

impl Route {
	pub fn source(&self) -> &str {
		match self {
			Self::Direct { source, .. } | Self::Pivot { source, .. } => source,
		}
	}
	pub fn target(&self) -> &str {
		match self {
			Self::Direct { target, .. } | Self::Pivot { target, .. } => target,
		}
	}
	pub fn pivot(&self) -> Option<&str> {
		match self {
			Self::Direct { .. } => None,
			Self::Pivot { pivot, .. } => Some(pivot),
		}
	}
	pub fn key(&self) -> String {
		match self {
			Self::Direct { source, target } => format!("{source}-{target}"),
			Self::Pivot {
				source,
				pivot,
				target,
			} => format!("{source}-{pivot}-{target}"),
		}
	}
	pub fn pairs(&self) -> Vec<(String, String)> {
		match self {
			Self::Direct { source, target } => vec![(source.clone(), target.clone())],
			Self::Pivot {
				source,
				pivot,
				target,
			} => vec![
				(source.clone(), pivot.clone()),
				(pivot.clone(), target.clone()),
			],
		}
	}
}

/// A downloadable language package relative to the target language: both directions, including
/// pivot legs when a direct model does not exist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
	pub language: Language,
	pub target: String,
	pub pairs: Vec<Pair>,
	pub download_size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalogError {
	TooLarge,
	Invalid,
}

impl std::fmt::Display for CatalogError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(match self {
			Self::TooLarge => "model catalog is too large",
			Self::Invalid => "model catalog is malformed",
		})
	}
}
impl std::error::Error for CatalogError {}

/// The released desktop model catalog.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
	pairs: Vec<Pair>,
	languages: Vec<Language>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawResponse {
	data: Vec<RawRecord>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawRecord {
	name: Option<String>,
	version: Option<String>,
	file_type: Option<String>,
	source_language: Option<String>,
	target_language: Option<String>,
	decompressed_hash: Option<String>,
	decompressed_size: Option<u64>,
	#[serde(rename = "filter_expression")]
	filter_expression: Option<String>,
	attachment: Option<RawAttachment>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawAttachment {
	size: Option<u64>,
	location: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Version {
	parts: Vec<u64>,
	pre: Option<String>,
}

impl Ord for Version {
	fn cmp(&self, other: &Self) -> std::cmp::Ordering {
		let len = self.parts.len().max(other.parts.len());
		for index in 0..len {
			let a = self.parts.get(index).copied().unwrap_or(0);
			let b = other.parts.get(index).copied().unwrap_or(0);
			if a != b {
				return a.cmp(&b);
			}
		}
		// A stable release sorts after its pre-release (3.0 > 3.0a1).
		match (&self.pre, &other.pre) {
			(None, None) => std::cmp::Ordering::Equal,
			(None, Some(_)) => std::cmp::Ordering::Greater,
			(Some(_), None) => std::cmp::Ordering::Less,
			(Some(a), Some(b)) => a.cmp(b),
		}
	}
}

impl PartialOrd for Version {
	fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
		Some(self.cmp(other))
	}
}

impl Version {
	fn parse(value: &str) -> Option<Self> {
		if value.is_empty() || value.len() > 32 {
			return None;
		}
		let segments: Vec<&str> = value.split('.').collect();
		let mut parts = Vec::new();
		let mut pre = None;
		for (index, segment) in segments.iter().enumerate() {
			if segment.is_empty() {
				return None;
			}
			if index == segments.len() - 1 && segment.bytes().any(|b| !b.is_ascii_digit()) {
				let digits: String = segment.chars().take_while(|c| c.is_ascii_digit()).collect();
				if digits.is_empty() {
					return None;
				}
				let suffix = &segment[digits.len()..];
				if !suffix
					.bytes()
					.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
				{
					return None;
				}
				parts.push(digits.parse().ok()?);
				pre = Some(suffix.to_owned());
			} else if segment.bytes().all(|b| b.is_ascii_digit()) {
				parts.push(segment.parse().ok()?);
			} else {
				return None;
			}
		}
		if parts.is_empty() {
			return None;
		}
		Some(Self { parts, pre })
	}
	fn major(&self) -> u64 {
		self.parts[0]
	}
}

fn valid_file_name(name: &str, file_type: FileType) -> bool {
	!name.is_empty()
		&& name.len() <= 128
		&& name.starts_with(file_type.prefix())
		&& !name.starts_with('.')
		&& !name.contains("..")
		&& name
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn valid_location(location: &str) -> bool {
	!location.is_empty()
		&& location.len() <= 512
		&& !location.starts_with('/')
		&& !location.ends_with('/')
		&& !location.contains("..")
		&& location.split('/').all(|part| {
			!part.is_empty()
				&& part != "."
				&& !part.starts_with('.')
				&& part
					.bytes()
					.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
		})
}

fn valid_hash(hash: &str) -> bool {
	hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

fn parse_record(raw: RawRecord) -> Option<(ModelRecord, String)> {
	let filter = raw.filter_expression.unwrap_or_default();
	if !desktop_release(&filter) {
		return None;
	}
	let source = raw.source_language?;
	let target = raw.target_language?;
	if !valid_tag(&source) || !valid_tag(&target) || source == target {
		return None;
	}
	let version_text = raw.version?;
	let version = Version::parse(&version_text)?;
	if version.major() != SUPPORTED_MAJOR {
		return None;
	}
	let file_type = FileType::parse(raw.file_type.as_deref()?)?;
	let name = raw.name?;
	if !valid_file_name(&name, file_type) {
		return None;
	}
	let hash = raw.decompressed_hash?.to_ascii_lowercase();
	if !valid_hash(&hash) {
		return None;
	}
	let attachment = raw.attachment?;
	let download_size = attachment.size?;
	let decompressed_size = raw.decompressed_size?;
	if download_size == 0
		|| download_size > MAX_FILE_DOWNLOAD_BYTES
		|| decompressed_size == 0
		|| decompressed_size > MAX_FILE_DECOMPRESSED_BYTES
		|| download_size > MAX_CACHE_BYTES
	{
		return None;
	}
	let location = attachment.location?;
	if !valid_location(&location) {
		return None;
	}
	Some((
		ModelRecord {
			name,
			file_type,
			source,
			target,
			version: version_text,
			hash,
			decompressed_size,
			download_size,
			location,
		},
		filter,
	))
}

impl Catalog {
	/// Parse a Remote Settings records response, keeping released desktop models.
	pub fn parse(body: &str) -> Result<Self, CatalogError> {
		if body.len() > MAX_CATALOG_BYTES {
			return Err(CatalogError::TooLarge);
		}
		let response: RawResponse =
			serde_json::from_str(body).map_err(|_| CatalogError::Invalid)?;
		if response.data.len() > MAX_RECORDS {
			return Err(CatalogError::Invalid);
		}
		let mut groups: BTreeMap<(String, String, String, String), [Option<ModelRecord>; 4]> =
			BTreeMap::new();
		for raw in response.data {
			let Some((record, filter)) = parse_record(raw) else {
				continue;
			};
			let index = match record.file_type {
				FileType::Model => 0,
				FileType::Vocab => 1,
				FileType::SrcVocab => 2,
				FileType::TrgVocab => 3,
			};
			let slot = &mut groups
				.entry((
					record.source.clone(),
					record.target.clone(),
					record.version.clone(),
					filter,
				))
				.or_default()[index];
			if slot.is_none() {
				*slot = Some(record);
			}
		}
		let mut best: BTreeMap<(String, String), (Version, Pair)> = BTreeMap::new();
		for ((source, target, version_text, _), [model, vocab, src_vocab, trg_vocab]) in groups {
			let Some(model) = model else { continue };
			let mut files = vec![model];
			if let Some(vocab) = vocab {
				files.push(vocab);
			} else if let (Some(src), Some(trg)) = (src_vocab, trg_vocab) {
				files.push(src);
				files.push(trg);
			} else {
				continue;
			}
			let decompressed: u64 = files.iter().map(|f| f.decompressed_size).sum();
			if decompressed > MAX_PAIR_BYTES {
				continue;
			}
			let Some(version) = Version::parse(&version_text) else {
				continue;
			};
			let pair = Pair {
				source: source.clone(),
				target: target.clone(),
				version: version_text,
				files,
			};
			let key = (source, target);
			if best
				.get(&key)
				.is_none_or(|(existing, _)| version > *existing)
			{
				best.insert(key, (version, pair));
			}
		}
		let mut pairs: Vec<Pair> = best.into_values().map(|(_, pair)| pair).collect();
		pairs.sort_by(|a, b| (&a.source, &a.target).cmp(&(&b.source, &b.target)));
		let mut tags = BTreeSet::new();
		for pair in &pairs {
			tags.insert(pair.source.clone());
			tags.insert(pair.target.clone());
		}
		let mut languages: Vec<Language> = tags
			.into_iter()
			.map(|tag| {
				let name = native_name(&tag);
				Language {
					name: if name.is_empty() {
						tag.clone()
					} else {
						name.to_owned()
					},
					tag,
				}
			})
			.collect();
		languages.sort_by(|a, b| {
			a.name
				.to_lowercase()
				.cmp(&b.name.to_lowercase())
				.then_with(|| a.tag.cmp(&b.tag))
		});
		Ok(Self { pairs, languages })
	}

	pub fn pairs(&self) -> &[Pair] {
		&self.pairs
	}

	pub fn languages(&self) -> &[Language] {
		&self.languages
	}

	pub fn is_empty(&self) -> bool {
		self.pairs.is_empty()
	}

	pub fn pair(&self, source: &str, target: &str) -> Option<&Pair> {
		let source = self.resolve(source)?;
		let target = self.resolve(target)?;
		self.pair_exact(&source, &target)
	}

	fn pair_exact(&self, source: &str, target: &str) -> Option<&Pair> {
		self.pairs
			.binary_search_by(|pair| {
				(pair.source.as_str(), pair.target.as_str()).cmp(&(source, target))
			})
			.ok()
			.map(|index| &self.pairs[index])
	}

	/// Resolve a BCP 47 tag or model tag to a catalog language tag.
	pub fn resolve(&self, tag: &str) -> Option<String> {
		if let Some(exact) = self.languages.iter().find(|language| language.tag == tag) {
			return Some(exact.tag.clone());
		}
		let normalized = normalize_tag(tag)?;
		self.languages
			.iter()
			.find(|language| language.tag.eq_ignore_ascii_case(&normalized))
			.map(|language| language.tag.clone())
	}

	pub fn language(&self, tag: &str) -> Option<&Language> {
		let tag = self.resolve(tag)?;
		self.languages.iter().find(|language| language.tag == tag)
	}

	/// Resolve a source→target request to a direct or pivot route.
	pub fn route(&self, source: &str, target: &str) -> Option<Route> {
		let source = self.resolve(source)?;
		let target = self.resolve(target)?;
		if source == target {
			return None;
		}
		if self.pair_exact(&source, &target).is_some() {
			return Some(Route::Direct { source, target });
		}
		let mut bridges = BTreeSet::new();
		for pair in &self.pairs {
			if pair.source == source
				&& pair.target != source
				&& pair.target != target
				&& self.pair_exact(&pair.target, &target).is_some()
			{
				bridges.insert(pair.target.clone());
			}
		}
		let pivot = if bridges.contains(HUB) {
			HUB.to_owned()
		} else {
			bridges.into_iter().next()?
		};
		Some(Route::Pivot {
			source,
			pivot,
			target,
		})
	}

	pub fn route_pairs(&self, route: &Route) -> Vec<&Pair> {
		route
			.pairs()
			.into_iter()
			.filter_map(|(source, target)| self.pair_exact(&source, &target))
			.collect()
	}

	/// All directional pairs needed to translate to and from `language` relative to `target`.
	pub fn package(&self, target: &str, language: &str) -> Option<Package> {
		let target_tag = self.resolve(target)?;
		let language_tag = self.resolve(language)?;
		if target_tag == language_tag {
			return None;
		}
		let language = self
			.languages
			.iter()
			.find(|entry| entry.tag == language_tag)?
			.clone();
		let forward = self.route(&target_tag, &language_tag)?;
		let reverse = self.route(&language_tag, &target_tag)?;
		let mut keys = BTreeSet::new();
		for route in [&forward, &reverse] {
			for (source, target) in route.pairs() {
				keys.insert((source, target));
			}
		}
		let mut pairs = Vec::with_capacity(keys.len());
		let mut download_size = 0u64;
		for (source, target) in keys {
			let pair = self.pair_exact(&source, &target)?.clone();
			download_size = download_size.saturating_add(pair.download_size());
			pairs.push(pair);
		}
		Some(Package {
			language,
			target: target_tag,
			pairs,
			download_size,
		})
	}

	/// Resolve a route using only currently installed pair directories, for offline fallback.
	pub fn route_from_pairs(
		&self,
		installed: &[(String, String)],
		source: &str,
		target: &str,
	) -> Option<Route> {
		let source = self.resolve(source)?;
		let target = self.resolve(target)?;
		if source == target {
			return None;
		}
		let has = |s: &str, t: &str| {
			installed
				.iter()
				.any(|(pair_source, pair_target)| pair_source == s && pair_target == t)
		};
		if has(&source, &target) {
			return Some(Route::Direct { source, target });
		}
		let mut bridges = BTreeSet::new();
		for (candidate, _) in installed {
			if candidate != &source
				&& candidate != &target
				&& has(&source, candidate)
				&& has(candidate, &target)
			{
				bridges.insert(candidate.clone());
			}
		}
		let pivot = if bridges.contains(HUB) {
			HUB.to_owned()
		} else {
			bridges.into_iter().next()?
		};
		Some(Route::Pivot {
			source,
			pivot,
			target,
		})
	}
}

/// Write a validated catalog response atomically for offline settings/translation fallback.
pub fn save_cache(path: &Path, body: &[u8]) -> std::io::Result<()> {
	if body.len() > MAX_CATALOG_BYTES {
		return Err(std::io::Error::new(
			std::io::ErrorKind::InvalidData,
			"catalog too large",
		));
	}
	if let Some(parent) = path.parent() {
		std::fs::create_dir_all(parent)?;
	}
	let temp = path.with_extension("json.partial");
	std::fs::write(&temp, body)?;
	// Rename over the destination in one step so a crash mid-write never loses the
	// previously cached catalog (rename is atomic on the same filesystem).
	if let Err(error) = std::fs::rename(&temp, path) {
		let _ = std::fs::remove_file(&temp);
		return Err(error);
	}
	Ok(())
}

/// Read and parse the cached catalog, bounded to [`MAX_CATALOG_BYTES`].
pub fn load_cache(path: &Path) -> Option<Catalog> {
	use std::io::Read;
	let file = std::fs::File::open(path).ok()?;
	let mut bytes = Vec::new();
	file.take((MAX_CATALOG_BYTES + 1) as u64)
		.read_to_end(&mut bytes)
		.ok()?;
	if bytes.len() > MAX_CATALOG_BYTES {
		return None;
	}
	let text = String::from_utf8(bytes).ok()?;
	Catalog::parse(&text)
		.ok()
		.filter(|catalog| !catalog.is_empty())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn record(
		name: &str,
		file_type: &str,
		src: &str,
		trg: &str,
		version: &str,
		filter: &str,
		size: u64,
	) -> serde_json::Value {
		serde_json::json!({
			"name": name,
			"fileType": file_type,
			"sourceLanguage": src,
			"targetLanguage": trg,
			"version": version,
			"filter_expression": filter,
			"decompressedHash": "a".repeat(64),
			"decompressedSize": size,
			"attachment": {
				"size": size,
				"location": format!("main-workspace/translations-models-v2/{name}.zst")
			}
		})
	}

	fn catalog(rows: Vec<serde_json::Value>) -> Catalog {
		let body = serde_json::json!({ "data": rows }).to_string();
		Catalog::parse(&body).unwrap()
	}

	fn model_pair(
		src: &str,
		trg: &str,
		version: &str,
		filter: &str,
		size: u64,
	) -> Vec<serde_json::Value> {
		vec![
			record(
				&format!("model.{src}{trg}.bin"),
				"model",
				src,
				trg,
				version,
				filter,
				size,
			),
			record(
				&format!("vocab.{src}{trg}.spm"),
				"vocab",
				src,
				trg,
				version,
				filter,
				1024,
			),
		]
	}

	#[test]
	fn keeps_only_latest_released_desktop_models() {
		let mut rows = Vec::new();
		rows.extend(model_pair("en", "es", "3.0", "", 1000));
		rows.extend(model_pair("en", "es", "3.1", "", 2000));
		rows.extend(model_pair(
			"es",
			"en",
			"3.0a1",
			"env.channel == 'default' || env.channel == 'nightly'",
			1000,
		));
		rows.extend(model_pair("es", "en", "3.0", "", 1000));
		rows.extend(model_pair(
			"en",
			"ko",
			"3.0",
			"env.appinfo.OS != 'Android'",
			1000,
		));
		rows.extend(model_pair(
			"en",
			"ko",
			"3.1",
			"env.appinfo.OS == 'Android'",
			2000,
		));
		rows.extend(model_pair("en", "fr", "4.0", "", 1000));
		rows.push(record("model..bin", "model", "en", "de", "3.0", "", 1000));
		let catalog = catalog(rows);
		assert_eq!(catalog.pair("en", "es").unwrap().version, "3.1");
		assert_eq!(catalog.pair("es", "en").unwrap().version, "3.0");
		assert_eq!(catalog.pair("en", "ko").unwrap().version, "3.0");
		assert!(catalog.pair("en", "fr").is_none());
		assert!(catalog.pair("en", "de").is_none());
	}

	#[test]
	fn resolves_direct_and_pivot_routes() {
		let mut rows = Vec::new();
		for (src, trg) in [("en", "es"), ("es", "en"), ("en", "fr"), ("fr", "en")] {
			rows.extend(model_pair(src, trg, "3.0", "", 1000));
		}
		let catalog = catalog(rows);
		assert_eq!(
			catalog.route("en", "es"),
			Some(Route::Direct {
				source: "en".into(),
				target: "es".into()
			})
		);
		assert_eq!(
			catalog.route("es", "fr"),
			Some(Route::Pivot {
				source: "es".into(),
				pivot: "en".into(),
				target: "fr".into()
			})
		);
		assert_eq!(catalog.route("es", "es"), None);
		assert_eq!(catalog.route("es", "de"), None);
	}

	#[test]
	fn package_includes_both_directions_and_pivots() {
		let mut rows = Vec::new();
		for (src, trg) in [("en", "es"), ("es", "en"), ("en", "fr"), ("fr", "en")] {
			rows.extend(model_pair(src, trg, "3.0", "", 1000));
		}
		let catalog = catalog(rows);
		let package = catalog.package("en", "es").unwrap();
		assert_eq!(
			package.pairs.iter().map(Pair::dir_name).collect::<Vec<_>>(),
			["en-es", "es-en"]
		);
		assert_eq!(package.download_size, 4048);
		let pivot = catalog.package("es", "fr").unwrap();
		assert_eq!(
			pivot.pairs.iter().map(Pair::dir_name).collect::<Vec<_>>(),
			["en-es", "en-fr", "es-en", "fr-en"]
		);
		assert_eq!(catalog.package("es", "es"), None);
	}

	#[test]
	fn normalizes_regional_tags_and_rejects_traversal_paths() {
		let mut rows = model_pair("en", "pt", "3.0", "", 1000);
		rows.extend(model_pair("zh-Hans", "en", "3.0", "", 1000));
		rows.push(serde_json::json!({
			"name": "model.enxx.bin",
			"fileType": "model",
			"sourceLanguage": "en",
			"targetLanguage": "xx",
			"version": "3.0",
			"filter_expression": "",
			"decompressedHash": "a".repeat(64),
			"decompressedSize": 1000,
			"attachment": { "size": 1000, "location": "main-workspace/../evil.zst" }
		}));
		let catalog = catalog(rows);
		assert_eq!(catalog.resolve("pt-BR").as_deref(), Some("pt"));
		assert_eq!(catalog.resolve("zh-CN").as_deref(), Some("zh-Hans"));
		assert_eq!(catalog.resolve("zh-TW"), None);
		assert!(catalog.pair("en", "xx").is_none());
	}

	#[test]
	fn route_fallback_uses_installed_pairs() {
		let mut rows = Vec::new();
		for (src, trg) in [("en", "es"), ("es", "en"), ("en", "fr"), ("fr", "en")] {
			rows.extend(model_pair(src, trg, "3.0", "", 1000));
		}
		let catalog = catalog(rows);
		assert_eq!(
			catalog.route_from_pairs(
				&[("es".into(), "en".into()), ("en".into(), "fr".into())],
				"es",
				"fr"
			),
			Some(Route::Pivot {
				source: "es".into(),
				pivot: "en".into(),
				target: "fr".into()
			})
		);
	}
}
