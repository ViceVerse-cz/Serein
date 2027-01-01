//! Offline translation using Firefox Translations models and the fxtranslate engine.
//!
//! This crate owns the released-model catalog, the bounded on-disk model store, source-language
//! detection and engine loading. Network access is provided by the caller: downloads stream
//! into the store, and no message text leaves the process.

pub mod catalog;
pub mod detect;
#[cfg(feature = "engine")]
pub mod engine;
pub mod language;
pub mod store;

/// Largest source text sent to the engine per message; longer text is shortened at a UTF-8
/// boundary instead of truncating the model context silently.
pub const MAX_INPUT_BYTES: usize = 16 * 1024;
/// Largest translated text kept for display.
pub const MAX_OUTPUT_BYTES: usize = 32 * 1024;

pub use catalog::{
	Catalog, CatalogError, FileType, Language, ModelRecord, Package, Pair, RECORDS_URL, Route,
};
#[cfg(feature = "engine")]
pub use engine::{LoadedRoute, TranslationText, load_route, translate};
pub use language::{display_name, native_name, normalize_tag};
pub use store::{
	LoadedFiles, MAX_CACHE_BYTES, MAX_CATALOG_BYTES, MAX_FILE_DECOMPRESSED_BYTES,
	MAX_FILE_DOWNLOAD_BYTES, MAX_PAIR_BYTES, ModelStore, StoreError,
};
