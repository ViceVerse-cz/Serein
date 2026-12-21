//! Import dialog for community CSS themes: file, pasted text, or a bounded HTTPS fetch.
//!
//! Parsing and conversion live in [`extensions::parse_css_theme`]; this module only collects
//! alternate sources, shows the conversion report, and hands the finished package to the
//! normal local-theme save path so the result is an ordinary editable, removable theme.
use crate::{design, dialog, i18n};
use extensions::{CssError, CssImportReport};

/// What the dialog asked the host to do after this pass.
pub(crate) enum CssImportAction {
	/// Open the native `.css` file picker.
	PickFile,
	/// Fetch one validated HTTPS URL with the extension worker's bounded downloader.
	FetchUrl(String),
	/// Save the converted package as a local theme.
	Import(Box<extensions::Package>),
}

struct Parsed {
	package: Box<extensions::Package>,
	report: CssImportReport,
	/// The exact text this conversion came from, so edits can invalidate it.
	source_text: String,
}

#[derive(Clone)]
enum CssImportError {
	TooLarge,
	Malformed,
	NoColors,
	InvalidUrl,
	Empty,
	InvalidPackage,
	/// A host-side failure already worded for the user (file read, download).
	Load(String),
}

impl CssImportError {
	fn message(&self) -> String {
		match self {
			Self::TooLarge => i18n::translate("css-import-error-too-large"),
			Self::Malformed => i18n::translate("css-import-error-malformed"),
			Self::NoColors => i18n::translate("css-import-error-no-colors"),
			Self::InvalidUrl => i18n::translate("css-import-error-invalid-url"),
			Self::Empty => i18n::translate("css-import-error-empty"),
			Self::InvalidPackage => i18n::translate("css-import-error-invalid-package"),
			Self::Load(message) => message.clone(),
		}
	}
}

impl From<CssError> for CssImportError {
	fn from(error: CssError) -> Self {
		match error {
			CssError::TooLarge => Self::TooLarge,
			CssError::Malformed => Self::Malformed,
			CssError::NoColors => Self::NoColors,
		}
	}
}

#[derive(Default)]
pub(crate) struct CssImportDialog {
	text: String,
	url: String,
	name: String,
	author: String,
	license: String,
	version: String,
	parsed: Option<Parsed>,
	error: Option<CssImportError>,
	source_url: Option<String>,
	name_hint: Option<String>,
	/// Last metadata the parser suggested (name, author, license, version).
	/// Kept apart from `parsed` so editing the CSS text, which clears the
	/// preview, does not make untouched fields look user-edited on re-preview.
	suggested: Option<(String, String, String, String)>,
}

impl CssImportDialog {
	/// Parse CSS received from the file picker or the URL fetch and show its report.
	pub fn receive_text(
		&mut self,
		text: String,
		name_hint: Option<String>,
		source_url: Option<String>,
	) {
		self.text = text;
		self.source_url = source_url;
		self.name_hint = name_hint.clone();
		self.parse(name_hint.as_deref());
	}

	/// Report a file or download failure received from the host.
	pub fn receive_error(&mut self, message: String) {
		self.parsed = None;
		self.error = Some(CssImportError::Load(message));
	}

	fn parse(&mut self, name_hint: Option<&str>) {
		if self.text.trim().is_empty() {
			self.parsed = None;
			self.error = Some(CssImportError::Empty);
			return;
		}
		match extensions::parse_css_theme(&self.text, name_hint) {
			Ok(import) => {
				if let Some(source) = &self.source_url {
					self.url = source.clone();
				}
				let suggested = (
					import.package.manifest.name.clone(),
					import.package.manifest.author.clone(),
					import.package.manifest.license.clone(),
					import.package.manifest.version.clone(),
				);
				let previous = self.suggested.clone();
				let prefill = |field: &mut String, old: Option<&String>, new: &str| {
					if field.is_empty() || old.is_some_and(|old| old == field) {
						*field = new.to_owned();
					}
				};
				prefill(
					&mut self.name,
					previous.as_ref().map(|previous| &previous.0),
					&suggested.0,
				);
				prefill(
					&mut self.author,
					previous.as_ref().map(|previous| &previous.1),
					&suggested.1,
				);
				prefill(
					&mut self.license,
					previous.as_ref().map(|previous| &previous.2),
					&suggested.2,
				);
				prefill(
					&mut self.version,
					previous.as_ref().map(|previous| &previous.3),
					&suggested.3,
				);
				self.suggested = Some(suggested);
				self.parsed = Some(Parsed {
					package: Box::new(import.package),
					report: import.report,
					source_text: self.text.clone(),
				});
				self.error = None;
			}
			Err(error) => {
				self.parsed = None;
				self.error = Some(error.into());
			}
		}
	}

	fn details_complete(&self) -> bool {
		[&self.name, &self.author, &self.license, &self.version]
			.into_iter()
			.all(|field| !field.trim().is_empty() && field.len() <= 128)
	}

	fn import_package(&mut self) -> Option<CssImportAction> {
		let mut package = self.parsed.as_ref()?.package.clone();
		package.manifest.name = self.name.trim().to_owned();
		package.manifest.author = self.author.trim().to_owned();
		package.manifest.license = self.license.trim().to_owned();
		package.manifest.version = self.version.trim().to_owned();
		if let Some(source) = &self.source_url {
			// Query and fragment may carry credentials; only the URL path is kept.
			package.manifest.source = source.split(['?', '#']).next().unwrap_or(source).to_owned();
		}
		if package.validate().is_err() {
			self.error = Some(CssImportError::InvalidPackage);
			return None;
		}
		Some(CssImportAction::Import(package))
	}

	pub fn theme_id(&self) -> Option<&str> {
		self.parsed
			.as_ref()
			.map(|parsed| parsed.package.manifest.id.as_str())
	}

	/// Draw the dialog. Returns whether it should close, and any host action requested.
	pub fn show(&mut self, ctx: &egui::Context, busy: bool) -> (bool, Option<CssImportAction>) {
		let mut action: Option<CssImportAction> = None;
		let complete = self.details_complete();
		let ready = self.parsed.is_some() && complete;
		let response = dialog::Dialog::new("css-import-theme", i18n::translate("css-import-title"))
			.subtitle(i18n::translate("css-import-subtitle"))
			.width(620.0)
			.show(ctx, |body| {
				body.scroll(120.0, |ui| {
					ui.add_enabled_ui(!busy, |ui| {
						if dialog::action(ui, "css-import-choose-file", dialog::Action::Outline)
							.clicked()
						{
							action = Some(CssImportAction::PickFile);
						}
						ui.add_space(8.0);
						dialog::label(ui, "css-import-paste-label");
						let edit = egui::ScrollArea::vertical()
							.max_height(96.0)
							.auto_shrink([false, true])
							.show(ui, |ui| {
								dialog::input(
									ui,
									egui::TextEdit::multiline(&mut self.text)
										.hint_text(i18n::translate("css-import-paste-hint"))
										.char_limit(extensions::MAX_CSS_BYTES)
										.desired_rows(4),
								)
							})
							.inner;
						if edit.changed()
							&& self
								.parsed
								.as_ref()
								.is_some_and(|parsed| parsed.source_text != self.text)
						{
							self.parsed = None;
							self.source_url = None;
						}
						if dialog::action(ui, "css-import-preview", dialog::Action::Outline)
							.clicked()
						{
							let hint = self.name_hint.clone();
							self.parse(hint.as_deref());
						}
					});
					dialog::hint(ui, "css-import-how-it-works");
					if let Some(error) = &self.error {
						ui.add_space(10.0);
						design::notice(ui, design::Level::Error, &error.message());
					}
					if let Some(parsed) = &self.parsed {
						ui.add_space(8.0);
						report(ui, &parsed.report);
						ui.add_space(8.0);
						field(ui, "theme-editor-show-theme-name", &mut self.name);
						field(ui, "theme-editor-show-created-by", &mut self.author);
						field(ui, "css-import-license-label", &mut self.license);
						field(ui, "css-import-version-label", &mut self.version);
						if !complete {
							dialog::hint(ui, "css-import-missing-details");
						}
					}
					ui.add_enabled_ui(!busy, |ui| {
						ui.add_space(6.0);
						dialog::label(ui, "css-import-url-label");
						design::input(
							ui,
							egui::TextEdit::singleline(&mut self.url)
								.hint_text(i18n::translate("css-import-url-hint"))
								.char_limit(2048),
						);
						if dialog::action(ui, "css-import-fetch", dialog::Action::Outline).clicked()
						{
							let url = self.url.trim().to_owned();
							if extensions::valid_https_url(&url) {
								action = Some(CssImportAction::FetchUrl(url));
							} else {
								self.error = Some(CssImportError::InvalidUrl);
							}
						}
					});
				});
				body.footer(|ui| {
					ui.add_enabled_ui(ready && !busy, |ui| {
						if dialog::action(ui, "css-import-import-action", dialog::Action::Primary)
							.clicked()
						{
							action = self.import_package();
						}
					});
					dialog::action(ui, "dialog-module-cancel", dialog::Action::Neutral)
				})
			});
		let cancelled = response.inner.clicked();
		(cancelled || response.close, action)
	}
}

fn field(ui: &mut egui::Ui, label_key: &str, value: &mut String) {
	dialog::label(ui, label_key);
	design::input(
		ui,
		egui::TextEdit::singleline(value)
			.align(egui::Align2::LEFT_CENTER)
			.char_limit(128),
	);
	ui.add_space(4.0);
}

/// The applied/ignored accounting the assignment requires in the dialog.
fn report(ui: &mut egui::Ui, report: &CssImportReport) {
	let line = |ui: &mut egui::Ui, key: &str, names: &[String]| {
		if !names.is_empty() {
			ui.label(
				egui::RichText::new(i18n::translate_args(key, &[("names", &names.join(", "))]))
					.size(13.0)
					.color(design::palette(ui).text),
			);
		}
	};
	line(ui, "css-import-applied-dark", &report.applied_dark);
	line(ui, "css-import-applied-light", &report.applied_light);
	line(ui, "css-import-left-default", &report.left_default);
	if report.ignored_count > 0 {
		ui.label(
			egui::RichText::new(i18n::translate_args(
				"css-import-ignored-count",
				&[("count", &report.ignored_count.to_string())],
			))
			.size(13.0)
			.color(design::palette(ui).muted),
		);
		line(ui, "css-import-ignored-names", &report.ignored_names);
	}
	if report.ignored_rules > 0 {
		ui.label(
			egui::RichText::new(i18n::translate_args(
				"css-import-ignored-rules",
				&[("count", &report.ignored_rules.to_string())],
			))
			.size(13.0)
			.color(design::palette(ui).muted),
		);
	}
	if report.imports > 0 {
		ui.label(
			egui::RichText::new(i18n::translate_args(
				"css-import-imports-dropped",
				&[("count", &report.imports.to_string())],
			))
			.size(13.0)
			.color(design::palette(ui).muted),
		);
	}
	if report.urls > 0 {
		ui.label(
			egui::RichText::new(i18n::translate_args(
				"css-import-urls-dropped",
				&[("count", &report.urls.to_string())],
			))
			.size(13.0)
			.color(design::palette(ui).muted),
		);
	}
	line(ui, "css-import-fonts-not-applied", &report.fonts);
}

#[cfg(test)]
mod tests {
	use super::*;

	fn css(name: &str) -> String {
		format!(
			"/**\n * @name {name}\n * @author Ada\n * @license MIT\n */\n\
			 :root{{--background-primary:#111111;--text-normal:#eeeeee;}}"
		)
	}

	#[test]
	fn repreview_updates_untouched_fields_after_an_edit_clears_the_preview() {
		let mut dialog = CssImportDialog::default();
		dialog.receive_text(css("One"), None, None);
		assert_eq!(dialog.name, "One");
		// Editing the paste box clears the preview; the suggestion survives.
		dialog.parsed = None;
		dialog.text = css("Two");
		dialog.parse(None);
		assert_eq!(dialog.name, "Two");
		// A field the user actually edited is not overwritten by later previews.
		dialog.name = "Mine".into();
		dialog.parsed = None;
		dialog.text = css("Three");
		dialog.parse(None);
		assert_eq!(dialog.name, "Mine");
	}
}
