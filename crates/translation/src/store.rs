//! Bounded on-disk storage for verified decompressed model files.

use crate::catalog::{ModelRecord, Pair};
use crate::language::valid_tag;
use sha2::{Digest, Sha256};
use std::{
	fs::{self, OpenOptions},
	io::{BufWriter, Read, Write},
	path::{Path, PathBuf},
};

/// Largest compressed attachment accepted from the model CDN.
pub const MAX_FILE_DOWNLOAD_BYTES: u64 = 64 * 1024 * 1024;
/// Largest decompressed model file accepted (the shipped Chinese models are ~60 MB).
pub const MAX_FILE_DECOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;
/// Largest sum of decompressed files for one directional pair (two directions are separate).
pub const MAX_PAIR_BYTES: u64 = 128 * 1024 * 1024;
/// Total decompressed model cache ceiling.
pub const MAX_CACHE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// Largest cached Remote Settings response.
pub const MAX_CATALOG_BYTES: usize = 2 * 1024 * 1024;
const MAX_SCAN_ENTRIES: usize = 4096;
const MAX_PAIR_FILES: usize = 8;

#[derive(Debug)]
pub enum StoreError {
	Io(std::io::Error),
	InvalidName,
	InvalidRecord,
	TooLarge,
	HashMismatch,
	DecompressedSize,
	PairLimit,
	CacheLimit,
}

impl std::fmt::Display for StoreError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(match self {
			Self::Io(error) => return write!(f, "storage error: {error}"),
			Self::InvalidName => "invalid model file name",
			Self::InvalidRecord => "invalid model record",
			Self::TooLarge => "model file exceeds the size limit",
			Self::HashMismatch => "model file hash mismatch",
			Self::DecompressedSize => "model file decompressed size mismatch",
			Self::PairLimit => "model pair exceeds the size limit",
			Self::CacheLimit => "translation model cache is full",
		})
	}
}
impl std::error::Error for StoreError {}
impl From<std::io::Error> for StoreError {
	fn from(error: std::io::Error) -> Self {
		Self::Io(error)
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedFiles {
	pub model: PathBuf,
	pub src_vocab: PathBuf,
	pub trg_vocab: PathBuf,
}

/// A model cache rooted at a private application directory.
#[derive(Clone, Debug)]
pub struct ModelStore {
	root: PathBuf,
}

fn safe_file_name(name: &str) -> bool {
	!name.is_empty()
		&& name.len() <= 128
		&& !name.starts_with('.')
		&& !name.contains("..")
		&& name
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn path_size_bounded(path: &Path, entries: &mut usize) -> u64 {
	if *entries >= MAX_SCAN_ENTRIES {
		return 0;
	}
	*entries += 1;
	let Ok(meta) = fs::symlink_metadata(path) else {
		return 0;
	};
	if meta.is_file() {
		return meta.len();
	}
	if !meta.is_dir() {
		return 0;
	}
	let Ok(read) = fs::read_dir(path) else {
		return 0;
	};
	let mut total = 0u64;
	for entry in read.flatten() {
		if *entries >= MAX_SCAN_ENTRIES {
			break;
		}
		let file_name = entry.file_name();
		let name = file_name.to_string_lossy();
		// Count abandoned `.partial` installs so quota accounting stays honest; other
		// dotfiles stay excluded.
		if name.starts_with('.') && !name.ends_with(".partial") {
			continue;
		}
		total = total.saturating_add(path_size_bounded(&entry.path(), entries));
	}
	total
}

struct CountReader<R> {
	inner: R,
	read: u64,
	limit: u64,
}

impl<R: Read> Read for CountReader<R> {
	fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
		let count = self.inner.read(buf)?;
		self.read = self.read.saturating_add(count as u64);
		if self.read > self.limit {
			return Err(std::io::Error::new(
				std::io::ErrorKind::InvalidData,
				"compressed model exceeds the download limit",
			));
		}
		Ok(count)
	}
}

fn replace_file(temp: &Path, destination: &Path) -> std::io::Result<()> {
	#[cfg(windows)]
	if destination.exists() {
		fs::remove_file(destination)?;
	}
	fs::rename(temp, destination)
}

impl ModelStore {
	pub fn new(root: impl Into<PathBuf>) -> Self {
		Self { root: root.into() }
	}

	pub fn root(&self) -> &Path {
		&self.root
	}

	fn pair_path(&self, source: &str, target: &str) -> Result<PathBuf, StoreError> {
		if !valid_tag(source) || !valid_tag(target) || source == target {
			return Err(StoreError::InvalidName);
		}
		Ok(self.root.join(format!("{source}-{target}")))
	}

	fn file_path(&self, record: &ModelRecord) -> Result<PathBuf, StoreError> {
		if !safe_file_name(&record.name) {
			return Err(StoreError::InvalidName);
		}
		if record.hash.len() != 64 || !record.hash.bytes().all(|b| b.is_ascii_hexdigit()) {
			return Err(StoreError::InvalidRecord);
		}
		// Prefixing with the content hash keeps a catalog update from trusting same-sized
		// stale weights left by an older model version.
		let file_name = format!("{}.{}", &record.hash[..16], record.name);
		Ok(self
			.pair_path(&record.source, &record.target)?
			.join(file_name))
	}

	pub fn is_file_cached(&self, record: &ModelRecord) -> bool {
		let Ok(path) = self.file_path(record) else {
			return false;
		};
		fs::symlink_metadata(&path)
			.is_ok_and(|meta| meta.is_file() && meta.len() == record.decompressed_size)
	}

	/// Resolve the model and vocabularies of a complete cached pair.
	pub fn pair_files(&self, pair: &Pair) -> Option<LoadedFiles> {
		if pair.files.len() > MAX_PAIR_FILES
			|| !pair.files.iter().all(|record| self.is_file_cached(record))
		{
			return None;
		}
		let model = self.file_path(pair.model()).ok()?;
		let (src, trg) = pair.vocabfiles();
		let src_vocab = self.file_path(src).ok()?;
		let trg_vocab = self.file_path(trg).ok()?;
		Some(LoadedFiles {
			model,
			src_vocab,
			trg_vocab,
		})
	}

	pub fn pair_is_cached(&self, pair: &Pair) -> bool {
		pair.files.len() <= MAX_PAIR_FILES
			&& pair.files.iter().all(|record| self.is_file_cached(record))
	}

	/// Manifest recording the exact filenames+sizes of the last completely installed
	/// pair, so fallback never mixes versions or depends on current catalog sizes.
	fn manifest_path(&self, pair: &Pair) -> Result<PathBuf, StoreError> {
		Ok(self
			.pair_path(&pair.source, &pair.target)?
			.join(".manifest"))
	}

	/// Record `pair`'s current verified files as its fallback manifest. Call as soon
	/// as the pair finishes installing (independent of the rest of its package).
	pub fn commit_manifest(&self, pair: &Pair) -> Result<(), StoreError> {
		self.write_manifest(pair)
	}

	fn write_manifest(&self, pair: &Pair) -> Result<(), StoreError> {
		let Some(files) = self.pair_files(pair) else {
			return Err(StoreError::InvalidRecord);
		};
		let dir = self.pair_path(&pair.source, &pair.target)?;
		let mut body = String::new();
		for path in [&files.model, &files.src_vocab, &files.trg_vocab] {
			let meta = fs::symlink_metadata(path)?;
			let Some(name) = path
				.file_name()
				.map(|name| name.to_string_lossy().into_owned())
			else {
				return Err(StoreError::InvalidRecord);
			};
			body.push_str(&format!("{name} {}\n", meta.len()));
		}
		let temp = dir.join(".manifest.partial");
		fs::write(&temp, body)?;
		replace_file(&temp, &dir.join(".manifest"))?;
		Ok(())
	}

	fn read_manifest(&self, pair: &Pair) -> Option<Vec<(String, u64)>> {
		let path = self.manifest_path(pair).ok()?;
		let text = fs::read_to_string(path).ok()?;
		if text.len() > 4096 {
			return None;
		}
		let mut entries = Vec::new();
		for line in text.lines() {
			let (name, size) = line.rsplit_once(' ')?;
			let size: u64 = size.trim().parse().ok()?;
			if name.is_empty() || name.contains('/') || name.contains('\\') || name.starts_with('.')
			{
				return None;
			}
			entries.push((name.to_owned(), size));
		}
		(entries.len() == 3).then_some(entries)
	}

	/// Files verified at the current catalog version, else the exact set recorded in
	/// the install manifest (the last complete pair), else None.
	pub fn pair_files_any_version(&self, pair: &Pair) -> Option<LoadedFiles> {
		if let Some(files) = self.pair_files(pair) {
			return Some(files);
		}
		let dir = self.pair_path(&pair.source, &pair.target).ok()?;
		let entries = self.read_manifest(pair)?;
		let mut paths = Vec::new();
		for (name, size) in &entries {
			let path = dir.join(name);
			let meta = fs::symlink_metadata(&path).ok()?;
			if !meta.is_file() || meta.len() != *size {
				return None;
			}
			paths.push(path);
		}
		let [model, src_vocab, trg_vocab] = <[PathBuf; 3]>::try_from(paths).ok()?;
		Some(LoadedFiles {
			model,
			src_vocab,
			trg_vocab,
		})
	}

	/// True when a complete verified set exists (current version or manifest fallback).
	pub fn pair_is_installed(&self, pair: &Pair) -> bool {
		self.pair_files_any_version(pair).is_some()
	}

	/// Drop superseded hashed copies once `pair` verifies complete at its catalog
	/// version, and record the new manifest. Called after a successful package
	/// install, never mid-update.
	pub fn prune_superseded(&self, pair: &Pair) {
		if self.pair_files(pair).is_none() {
			return;
		}
		if self.write_manifest(pair).is_err() {
			return;
		}
		let Ok(dir) = self.pair_path(&pair.source, &pair.target) else {
			return;
		};
		let keep: std::collections::BTreeSet<String> = pair
			.files
			.iter()
			.filter_map(|record| {
				self.file_path(record).ok().and_then(|path| {
					path.file_name()
						.map(|name| name.to_string_lossy().into_owned())
				})
			})
			.collect();
		if let Ok(entries) = fs::read_dir(&dir) {
			for entry in entries.flatten() {
				let name = entry.file_name().to_string_lossy().into_owned();
				if !keep.contains(&name) && !name.starts_with('.') {
					let _ = fs::remove_file(entry.path());
				}
			}
		}
	}

	/// Install a compressed attachment after streaming decompression and SHA-256 verification.
	pub fn install<R: Read>(
		&self,
		record: &ModelRecord,
		compressed: R,
	) -> Result<PathBuf, StoreError> {
		if record.decompressed_size == 0
			|| record.decompressed_size > MAX_FILE_DECOMPRESSED_BYTES
			|| record.download_size > MAX_FILE_DOWNLOAD_BYTES
			|| record.hash.len() != 64
			|| !record.hash.bytes().all(|b| b.is_ascii_hexdigit())
		{
			return Err(StoreError::InvalidRecord);
		}
		if !safe_file_name(&record.name) {
			return Err(StoreError::InvalidName);
		}
		let dir = self.pair_path(&record.source, &record.target)?;
		let destination = self.file_path(record)?;
		fs::create_dir_all(&dir)?;

		let existing = fs::symlink_metadata(&destination)
			.ok()
			.filter(|meta| meta.is_file())
			.map_or(0, |meta| meta.len());
		// Only superseded copies NOT referenced by the fallback manifest are reclaimable
		// (pruned on commit); the manifest set stays counted so retained versions remain
		// within the same explicit bounds.
		let manifest_keep: std::collections::BTreeSet<String> = self
			.read_manifest(&Pair {
				source: record.source.clone(),
				target: record.target.clone(),
				version: String::new(),
				files: Vec::new(),
			})
			.map(|entries| entries.into_iter().map(|(name, _)| name).collect())
			.unwrap_or_default();
		let mut superseded = 0u64;
		if let Ok(read) = fs::read_dir(&dir) {
			let suffix = format!(".{}", record.name);
			for entry in read.flatten() {
				let name = entry.file_name().to_string_lossy().into_owned();
				if name.ends_with(&suffix)
					&& entry.path() != destination
					&& !manifest_keep.contains(&name)
					&& let Ok(meta) = entry.metadata()
				{
					superseded = superseded.saturating_add(meta.len());
				}
			}
		}
		let reclaimable = existing.saturating_add(superseded);
		let mut entries = 0;
		let pair_size = path_size_bounded(&dir, &mut entries).saturating_sub(reclaimable);
		if pair_size.saturating_add(record.decompressed_size) > MAX_PAIR_BYTES {
			return Err(StoreError::PairLimit);
		}
		let mut root_entries = 0;
		let total = path_size_bounded(&self.root, &mut root_entries).saturating_sub(reclaimable);
		if total.saturating_add(record.decompressed_size) > MAX_CACHE_BYTES {
			return Err(StoreError::CacheLimit);
		}

		let partial = dir.join(format!(".{}.partial", record.name));
		let result = (|| -> Result<(), StoreError> {
			let counted = CountReader {
				inner: compressed,
				read: 0,
				limit: MAX_FILE_DOWNLOAD_BYTES,
			};
			let mut decoder = ruzstd::decoding::StreamingDecoder::new_with_max_window_size(
				counted,
				MAX_FILE_DECOMPRESSED_BYTES,
			)
			.map_err(|_| StoreError::TooLarge)?;
			let file = OpenOptions::new()
				.write(true)
				.create(true)
				.truncate(true)
				.open(&partial)?;
			let mut writer = BufWriter::new(file);
			let mut hasher = Sha256::new();
			let mut total = 0u64;
			let mut buffer = [0u8; 64 * 1024];
			loop {
				let count = decoder
					.read(&mut buffer)
					.map_err(|_| StoreError::TooLarge)?;
				if count == 0 {
					break;
				}
				total = total.saturating_add(count as u64);
				if total > record.decompressed_size || total > MAX_FILE_DECOMPRESSED_BYTES {
					return Err(StoreError::DecompressedSize);
				}
				hasher.update(&buffer[..count]);
				writer.write_all(&buffer[..count])?;
			}
			if total != record.decompressed_size {
				return Err(StoreError::DecompressedSize);
			}
			let digest: String = hasher
				.finalize()
				.iter()
				.map(|byte| format!("{byte:02x}"))
				.collect();
			if !digest.eq_ignore_ascii_case(&record.hash) {
				return Err(StoreError::HashMismatch);
			}
			let file = writer.into_inner().map_err(|error| error.into_error())?;
			file.sync_all()?;
			drop(file);
			replace_file(&partial, &destination)?;
			// Older hashed copies stay as a fallback until the whole pair verifies at the
			// current catalog version; prune them only then (see prune_superseded).
			Ok(())
		})();
		if result.is_err() {
			let _ = fs::remove_file(&partial);
		}
		result?;
		Ok(destination)
	}

	pub fn remove_pair(&self, source: &str, target: &str) -> Result<bool, StoreError> {
		let dir = self.pair_path(source, target)?;
		match fs::symlink_metadata(&dir) {
			Ok(meta) if meta.is_dir() => {
				fs::remove_dir_all(dir)?;
				Ok(true)
			}
			Ok(_) => Err(StoreError::InvalidName),
			Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
			Err(error) => Err(error.into()),
		}
	}

	/// Remove abandoned `.partial` installs left by an interrupted process.
	pub fn clear_partials(&self) {
		let Ok(read) = fs::read_dir(&self.root) else {
			return;
		};
		for entry in read.flatten().take(MAX_SCAN_ENTRIES) {
			let Ok(kind) = entry.file_type() else {
				continue;
			};
			if kind.is_dir()
				&& let Ok(inner) = fs::read_dir(entry.path())
			{
				for file in inner.flatten().take(MAX_SCAN_ENTRIES) {
					let name = file.file_name().to_string_lossy().into_owned();
					if name.starts_with('.') && name.ends_with(".partial") {
						let _ = fs::remove_file(file.path());
					}
				}
			}
		}
	}

	pub fn total_bytes(&self) -> u64 {
		let mut entries = 0;
		path_size_bounded(&self.root, &mut entries)
	}

	/// Pair directories that contain at least one model file, used for offline fallback.
	pub fn installed_pairs(&self) -> Vec<(String, String)> {
		let mut pairs = Vec::new();
		let Ok(read) = fs::read_dir(&self.root) else {
			return pairs;
		};
		for (index, entry) in read.flatten().enumerate() {
			if index >= MAX_SCAN_ENTRIES {
				break;
			}
			if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
				continue;
			}
			let name = entry.file_name().to_string_lossy().into_owned();
			if name.starts_with('.') {
				continue;
			}
			let Some((source, target)) = name.rsplit_once('-') else {
				continue;
			};
			if valid_tag(source) && valid_tag(target) && source != target {
				pairs.push((source.to_owned(), target.to_owned()));
			}
		}
		pairs.sort();
		pairs.dedup();
		pairs
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::catalog::FileType;
	use ruzstd::encoding::{CompressionLevel, compress_to_vec};

	fn payload() -> Vec<u8> {
		b"hello world, this is a synthetic model payload\n".repeat(64)
	}

	fn record(data: &[u8], compressed_len: u64) -> ModelRecord {
		let digest = Sha256::digest(data);
		let hash: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
		ModelRecord {
			name: "model.enes.bin".into(),
			file_type: FileType::Model,
			source: "en".into(),
			target: "es".into(),
			version: "3.0".into(),
			hash,
			decompressed_size: data.len() as u64,
			download_size: compressed_len,
			location: "main-workspace/translations-models-v2/model.enes.bin.zst".into(),
		}
	}

	#[test]
	fn install_verifies_hash_size_and_removes_temps() {
		let dir = tempfile::tempdir().unwrap();
		let store = ModelStore::new(dir.path().join("models"));
		let data = payload();
		let compressed = compress_to_vec(data.as_slice(), CompressionLevel::Fastest);
		let record = record(&data, compressed.len() as u64);
		let path = store.install(&record, compressed.as_slice()).unwrap();
		assert_eq!(fs::read(&path).unwrap(), data);
		assert!(store.is_file_cached(&record));

		let mut bad = record.clone();
		bad.hash = "0".repeat(64);
		let error = store.install(&bad, compressed.as_slice()).unwrap_err();
		assert!(matches!(error, StoreError::HashMismatch));
		assert!(
			!dir.path()
				.join("models/en-es/.model.enes.bin.partial")
				.exists()
		);

		let mut wrong_size = record.clone();
		wrong_size.decompressed_size += 1;
		let error = store
			.install(&wrong_size, compressed.as_slice())
			.unwrap_err();
		assert!(matches!(error, StoreError::DecompressedSize));
	}

	#[test]
	fn rejects_path_names_and_bounds_pairs() {
		let dir = tempfile::tempdir().unwrap();
		let store = ModelStore::new(dir.path().join("models"));
		let data = payload();
		let compressed = compress_to_vec(data.as_slice(), CompressionLevel::Fastest);
		let mut bad = record(&data, compressed.len() as u64);
		bad.name = "../escape.bin".into();
		assert!(matches!(
			store.install(&bad, compressed.as_slice()).unwrap_err(),
			StoreError::InvalidName
		));
		let mut huge = record(&data, compressed.len() as u64);
		huge.decompressed_size = MAX_FILE_DECOMPRESSED_BYTES + 1;
		assert!(matches!(
			store.install(&huge, compressed.as_slice()).unwrap_err(),
			StoreError::InvalidRecord
		));
	}

	#[test]
	fn replacing_same_size_model_never_reuses_stale_weights() {
		let dir = tempfile::tempdir().unwrap();
		let store = ModelStore::new(dir.path().join("models"));
		let first = payload();
		let mut second = first.clone();
		second[0] ^= 0xff;
		let compressed_first = compress_to_vec(first.as_slice(), CompressionLevel::Fastest);
		let compressed_second = compress_to_vec(second.as_slice(), CompressionLevel::Fastest);
		let first_record = record(&first, compressed_first.len() as u64);
		let second_record = record(&second, compressed_second.len() as u64);
		assert_eq!(
			first_record.decompressed_size,
			second_record.decompressed_size
		);
		assert_ne!(first_record.hash, second_record.hash);
		let old_path = store
			.install(&first_record, compressed_first.as_slice())
			.unwrap();
		assert!(store.is_file_cached(&first_record));
		assert!(!store.is_file_cached(&second_record));
		let new_path = store
			.install(&second_record, compressed_second.as_slice())
			.unwrap();
		assert_eq!(fs::read(&new_path).unwrap(), second);
		assert!(store.is_file_cached(&second_record));
		// The superseded copy is retained as a fallback; the current version wins.
		assert!(store.is_file_cached(&first_record));
		assert!(
			old_path.exists(),
			"superseded hashed copy is retained until pruned"
		);
		let mut vocab_record = second_record.clone();
		vocab_record.file_type = crate::catalog::FileType::Vocab;
		let pair = Pair {
			source: "en".into(),
			target: "es".into(),
			version: "3.0".into(),
			files: vec![second_record.clone(), vocab_record],
		};
		let loaded = store.pair_files_any_version(&pair).unwrap();
		assert_eq!(loaded.model, new_path);
		store.prune_superseded(&pair);
		assert!(
			!old_path.exists(),
			"pruned once the current pair is complete"
		);
	}

	#[test]
	fn manifest_fallback_survives_size_changing_interrupted_update() {
		let dir = tempfile::tempdir().unwrap();
		let store = ModelStore::new(dir.path().join("models"));
		let data = payload();
		let compressed = compress_to_vec(data.as_slice(), CompressionLevel::Fastest);
		let model_record = record(&data, compressed.len() as u64);
		// Model + one shared vocab stands in for a full pair (vocabfiles returns it twice).
		let mut vocab = model_record.clone();
		vocab.file_type = crate::catalog::FileType::Vocab;
		vocab.name = "vocab.enes.bin".into();
		let pair_v1 = Pair {
			source: "en".into(),
			target: "es".into(),
			version: "3.0".into(),
			files: vec![model_record.clone(), vocab.clone()],
		};
		store.install(&model_record, compressed.as_slice()).unwrap();
		store.install(&vocab, compressed.as_slice()).unwrap();
		store.prune_superseded(&pair_v1);
		let v1 = store.pair_files_any_version(&pair_v1).unwrap();
		// Catalog update changes sizes; only the new model lands, vocab install never happens.
		let bigger = payload();
		let mut bigger_data = bigger.clone();
		bigger_data.extend_from_slice(b"extra");
		let compressed_bigger = compress_to_vec(bigger_data.as_slice(), CompressionLevel::Fastest);
		let record_v2 = record(&bigger_data, compressed_bigger.len() as u64);
		store
			.install(&record_v2, compressed_bigger.as_slice())
			.unwrap();
		let mut vocab_v2 = vocab.clone();
		vocab_v2.hash = record(&bigger_data, compressed_bigger.len() as u64).hash;
		vocab_v2.decompressed_size = bigger_data.len() as u64;
		let pair_v2 = Pair {
			source: "en".into(),
			target: "es".into(),
			version: "3.1".into(),
			files: vec![record_v2.clone(), vocab_v2],
		};
		// Current-version pair is incomplete (new vocab missing) -> manifest fallback wins.
		let fallback = store.pair_files_any_version(&pair_v2).unwrap();
		assert_eq!(fallback.model, v1.model);
		assert_eq!(fallback.src_vocab, v1.src_vocab);
	}

	#[test]
	fn lists_and_removes_pairs_and_sizes() {
		let dir = tempfile::tempdir().unwrap();
		let store = ModelStore::new(dir.path().join("models"));
		let data = payload();
		let compressed = compress_to_vec(data.as_slice(), CompressionLevel::Fastest);
		let mut record = record(&data, compressed.len() as u64);
		record.name = "model.zhen.bin".into();
		record.source = "zh-Hans".into();
		record.target = "en".into();
		store.install(&record, compressed.as_slice()).unwrap();
		assert_eq!(store.installed_pairs(), [("zh-Hans".into(), "en".into())]);
		assert!(store.total_bytes() >= data.len() as u64);
		assert!(store.remove_pair("zh-Hans", "en").unwrap());
		assert!(!store.remove_pair("zh-Hans", "en").unwrap());
		assert_eq!(store.total_bytes(), 0);
	}
}
