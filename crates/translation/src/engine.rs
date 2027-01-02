//! Loading fxtranslate engines from the local model store and bounded translation.

use crate::{Catalog, ModelStore, Route};
pub use crate::{MAX_INPUT_BYTES, MAX_OUTPUT_BYTES};
use fxtranslate::engine::{Engine, Translation};

pub struct LoadedRoute {
	pub route: Route,
	pub translation: Translation,
}

impl LoadedRoute {
	pub fn load(catalog: &Catalog, store: &ModelStore, route: &Route) -> Result<Self, String> {
		let translation = load_route(catalog, store, route)?;
		Ok(Self {
			route: route.clone(),
			translation,
		})
	}

	pub fn translate(&self, text: &str) -> TranslationText {
		translate(&self.translation, text)
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslationText {
	pub text: String,
	pub truncated: bool,
}

fn truncate_utf8(text: &str, limit: usize) -> (&str, bool) {
	if text.len() <= limit {
		return (text, false);
	}
	let mut end = limit;
	while !text.is_char_boundary(end) {
		end -= 1;
	}
	(&text[..end], true)
}

fn load_pair(store: &ModelStore, pair: &crate::Pair) -> Result<Engine, String> {
	let files = store.pair_files_any_version(pair).ok_or_else(|| {
		format!(
			"model files for {} are missing or incomplete",
			pair.dir_name()
		)
	})?;
	Engine::load_mmapped(&files.model, &files.src_vocab, &files.trg_vocab)
		.map_err(|error| format!("could not load {} model: {error}", pair.dir_name()))
}

/// Build the direct or pivot translation route from verified cached files.
pub fn load_route(
	catalog: &Catalog,
	store: &ModelStore,
	route: &Route,
) -> Result<Translation, String> {
	match route {
		Route::Direct { source, target } => {
			let pair = catalog
				.pair(source, target)
				.ok_or_else(|| format!("no model for {source}-{target}"))?;
			load_pair(store, pair).map(Translation::Direct)
		}
		Route::Pivot {
			source,
			pivot,
			target,
		} => {
			let first = catalog
				.pair(source, pivot)
				.ok_or_else(|| format!("no model for {source}-{pivot}"))?;
			let second = catalog
				.pair(pivot, target)
				.ok_or_else(|| format!("no model for {pivot}-{target}"))?;
			let first = load_pair(store, first)?;
			let second = load_pair(store, second)?;
			Ok(Translation::Pivot {
				pivot: pivot.clone(),
				first,
				second,
			})
		}
	}
}

pub fn translate(translation: &Translation, text: &str) -> TranslationText {
	let (input, input_truncated) = truncate_utf8(text, MAX_INPUT_BYTES);
	if input.trim().is_empty() {
		return TranslationText {
			text: String::new(),
			truncated: input_truncated,
		};
	}
	let output = translation.translate_long(input);
	let (output, output_truncated) = truncate_utf8(&output, MAX_OUTPUT_BYTES);
	TranslationText {
		text: output.to_owned(),
		truncated: input_truncated || output_truncated,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn truncates_at_utf8_boundaries() {
		let text = "aé".repeat(3);
		let (short, truncated) = truncate_utf8(&text, 3);
		assert!(truncated);
		assert_eq!(short, "aé");
		let (short, truncated) = truncate_utf8(&text, 4);
		assert!(truncated);
		assert_eq!(short, "aéa");
		let (short, truncated) = truncate_utf8("abc", 3);
		assert!(!truncated);
		assert_eq!(short, "abc");
	}
}
