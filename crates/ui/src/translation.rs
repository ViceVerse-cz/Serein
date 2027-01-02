//! Offline translation: target language, managed Firefox model packages and per-message state.
//!
//! The desktop app owns downloads and the fxtranslate engine. This side renders the
//! Settings > Language & Time > Translation section, the message translation footer and
//! bounded session-only results; message text is never persisted.
use crate::{MessagingUi, design, icons};
use client_core::State;
use egui::RichText;
use model::Id;
use std::{
	collections::{BTreeMap, VecDeque},
	sync::Arc,
};

/// Largest source text queued for translation; kept in step with the translation crate.
pub(super) const MAX_INPUT_BYTES: usize = 16 * 1024;
/// Most message results kept in session RAM.
pub(super) const MAX_RESULTS: usize = 64;
/// Total source and output bytes kept across message results.
pub(super) const MAX_RESULT_BYTES: usize = 512 * 1024;
/// Requests waiting for the translation worker.
pub(super) const MAX_TRANSLATION_REQUESTS: usize = 16;

pub(super) fn text_hash(text: &str) -> u64 {
	let mut hash = 0xcbf29ce5_84222325u64;
	for byte in text.as_bytes() {
		hash ^= u64::from(*byte);
		hash = hash.wrapping_mul(0x00000100_000001b3);
	}
	hash
}

fn truncate_input(text: &str) -> &str {
	if text.len() <= MAX_INPUT_BYTES {
		return text;
	}
	let mut end = MAX_INPUT_BYTES;
	while !text.is_char_boundary(end) {
		end -= 1;
	}
	&text[..end]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageOption {
	pub tag: String,
	pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageStatus {
	NotDownloaded,
	Downloaded,
	Incomplete,
	Downloading,
	Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageView {
	pub tag: String,
	pub name: String,
	pub bytes: u64,
	pub status: PackageStatus,
	pub update_available: bool,
	pub update_failed: bool,
	pub can_delete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadProgress {
	pub language: String,
	pub received: u64,
	pub total: u64,
}

/// Snapshot written by the model worker and applied to the UI on change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CatalogSnapshot {
	pub revision: u64,
	pub loading: bool,
	pub error: bool,
	pub target: String,
	pub languages: Vec<LanguageOption>,
	pub packages: Vec<PackageView>,
	pub total_bytes: u64,
	pub active: Option<DownloadProgress>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranslationFailure {
	UnsupportedLanguage,
	NoRoute,
	CatalogUnavailable,
	ModelUnavailable,
	Engine,
	Busy,
}

impl TranslationFailure {
	fn key(self) -> &'static str {
		match self {
			Self::UnsupportedLanguage => "timeline-translation-failed-unsupported",
			Self::NoRoute => "timeline-translation-failed-no-route",
			Self::CatalogUnavailable => "timeline-translation-failed-catalog",
			Self::ModelUnavailable => "timeline-translation-failed-model",
			Self::Engine => "timeline-translation-failed-engine",
			Self::Busy => "timeline-translation-failed-busy",
		}
	}
}

#[derive(Clone, Debug)]
pub enum MessageState {
	Pending {
		request: u64,
		retry_missing: bool,
	},
	Done {
		source: String,
		source_name: String,
		target_name: String,
		text: String,
		truncated: bool,
	},
	Missing {
		language: String,
		language_name: String,
		bytes: u64,
	},
	Failed(TranslationFailure),
	SameLanguage {
		language_name: String,
	},
}

#[derive(Clone, Debug)]
pub struct MessageTranslation {
	pub channel: Id,
	pub original_hash: u64,
	/// Truncated source kept only in RAM so a missing model can retry after download.
	pub source_text: String,
	pub target: String,
	pub show_original: bool,
	pub state: MessageState,
}

impl MessageTranslation {
	fn bytes(&self) -> usize {
		self.source_text.len()
			+ match &self.state {
				MessageState::Done {
					source,
					source_name,
					target_name,
					text,
					..
				} => source.len() + source_name.len() + target_name.len() + text.len(),
				MessageState::Missing {
					language,
					language_name,
					..
				} => language.len() + language_name.len(),
				MessageState::SameLanguage { language_name } => language_name.len(),
				_ => 0,
			}
	}

	pub fn matches(&self, message: &model::Message) -> bool {
		self.channel == message.channel
			&& self.original_hash == text_hash(&crate::i18n::message_text(message))
	}

	/// True when the translated text replaces the original body.
	pub fn showing_translation(&self) -> bool {
		matches!(self.state, MessageState::Done { .. }) && !self.show_original
	}
}

#[derive(Clone, Debug)]
pub struct TranslateRequest {
	pub id: u64,
	pub channel: Id,
	pub message: Id,
	pub text: String,
	pub target: String,
}

#[derive(Clone, Debug)]
pub struct TranslationResult {
	pub request: u64,
	pub channel: Id,
	pub message: Id,
	pub outcome: TranslationOutcome,
}

#[derive(Clone, Debug)]
pub enum TranslationOutcome {
	Done {
		source: String,
		source_name: String,
		target_name: String,
		text: String,
		truncated: bool,
	},
	Missing {
		language: String,
		language_name: String,
		bytes: u64,
	},
	Failed(TranslationFailure),
	SameLanguage {
		language_name: String,
	},
}

pub(super) enum MessageAction {
	Toggle,
	Download(String),
}

#[derive(Clone)]
pub struct TranslationUi {
	pub revision: u64,
	pub loading: bool,
	pub error: bool,
	pub target: String,
	pub languages: Vec<LanguageOption>,
	pub packages: Vec<PackageView>,
	pub total_bytes: u64,
	pub active: Option<DownloadProgress>,
	pub selected_language: String,
	pub pending_delete: Option<String>,
	pub install_request: Option<String>,
	pub remove_request: Option<String>,
	pub refresh_request: bool,
	pub translate_requests: Vec<TranslateRequest>,
	pub results: Arc<BTreeMap<Id, Arc<MessageTranslation>>>,
	next_request: u64,
	result_order: VecDeque<Id>,
	/// Missing-model popover: open message id plus its anchor rect (zero = arm on first draw).
	pub missing_prompt: Option<(Id, egui::Rect)>,
}

impl Default for TranslationUi {
	fn default() -> Self {
		Self {
			revision: 0,
			loading: true,
			error: false,
			target: String::new(),
			languages: Vec::new(),
			packages: Vec::new(),
			total_bytes: 0,
			active: None,
			selected_language: String::new(),
			pending_delete: None,
			install_request: None,
			remove_request: None,
			refresh_request: false,
			translate_requests: Vec::new(),
			results: Arc::new(BTreeMap::new()),
			next_request: 1,
			result_order: VecDeque::new(),
			missing_prompt: None,
		}
	}
}

impl TranslationUi {
	pub fn clear_account(&mut self) {
		self.missing_prompt = None;
		self.clear_results();
		self.translate_requests.clear();
		self.install_request = None;
		self.remove_request = None;
		self.pending_delete = None;
		self.selected_language.clear();
	}

	fn clear_results(&mut self) {
		self.results = Arc::new(BTreeMap::new());
		self.result_order.clear();
	}

	pub fn clear_for_target(&mut self) {
		self.missing_prompt = None;
		self.clear_results();
		self.pending_delete = None;
	}

	/// Clear only entries not aimed at `target` (used when a snapshot confirms it).
	fn retain_for_target(&mut self, target: &str) {
		let keep: Vec<Id> = self
			.results
			.iter()
			.filter(|(_, entry)| entry.target == target)
			.map(|(id, _)| *id)
			.collect();
		let map = Arc::make_mut(&mut self.results);
		map.retain(|id, _| keep.contains(id));
		self.result_order.retain(|id| keep.contains(id));
		if let Some((prompt, _)) = self.missing_prompt
			&& !keep.contains(&prompt)
		{
			self.missing_prompt = None;
		}
	}

	fn insert_result(&mut self, id: Id, entry: MessageTranslation) {
		let map = Arc::make_mut(&mut self.results);
		self.result_order.retain(|existing| *existing != id);
		self.result_order.push_back(id);
		map.insert(id, Arc::new(entry));
		loop {
			let total: usize = map.values().map(|entry| entry.bytes()).sum();
			if map.len() <= MAX_RESULTS && total <= MAX_RESULT_BYTES {
				break;
			}
			let Some(oldest) = self.result_order.pop_front() else {
				break;
			};
			map.remove(&oldest);
		}
	}

	fn next_request(&mut self) -> u64 {
		let id = self.next_request;
		self.next_request = self.next_request.wrapping_add(1).max(1);
		id
	}

	/// Queue a translation request for `message` unless one is already pending.
	pub fn queue_translation(
		&mut self,
		channel: Id,
		message: Id,
		text: &str,
		target: &str,
	) -> bool {
		let full_hash = text_hash(text);
		if let Some(existing) = self.results.get(&message)
			&& existing.channel == channel
			&& existing.original_hash == full_hash
		{
			if matches!(existing.state, MessageState::Pending { .. }) {
				return false;
			}
			if matches!(existing.state, MessageState::Done { .. }) {
				// Clicking Translate again toggles the visible text.
				let mut entry = (**existing).clone();
				entry.show_original = !entry.show_original;
				self.insert_result(message, entry);
				return true;
			}
		}
		let request = self.next_request();
		let truncated = truncate_input(text);
		let queued = self.translate_requests.len() < MAX_TRANSLATION_REQUESTS;
		let state = if queued {
			self.translate_requests.push(TranslateRequest {
				id: request,
				channel,
				message,
				text: truncated.to_owned(),
				target: target.to_owned(),
			});
			MessageState::Pending {
				request,
				retry_missing: true,
			}
		} else {
			MessageState::Failed(TranslationFailure::Busy)
		};
		self.insert_result(
			message,
			MessageTranslation {
				channel,
				original_hash: full_hash,
				source_text: truncated.to_owned(),
				target: target.to_owned(),
				show_original: false,
				state,
			},
		);
		true
	}

	pub fn toggle_translation(&mut self, id: Id) -> bool {
		let Some(existing) = self.results.get(&id).cloned() else {
			return false;
		};
		if !matches!(existing.state, MessageState::Done { .. }) {
			return false;
		}
		let mut entry = (*existing).clone();
		entry.show_original = !entry.show_original;
		self.insert_result(id, entry);
		true
	}

	/// Apply one worker result; returns the message whose layout changed.
	pub fn apply_result(&mut self, result: TranslationResult) -> Option<Id> {
		let existing = self.results.get(&result.message)?.clone();
		let MessageState::Pending {
			request,
			retry_missing,
		} = existing.state
		else {
			return None;
		};
		if existing.channel != result.channel || request != result.request {
			return None;
		}
		let mut entry = (*existing).clone();
		entry.show_original = false;
		entry.state = match result.outcome {
			TranslationOutcome::Done {
				source,
				source_name,
				target_name,
				text,
				truncated,
			} => MessageState::Done {
				source,
				source_name,
				target_name,
				text,
				truncated,
			},
			TranslationOutcome::Missing {
				language,
				language_name,
				bytes,
			} => MessageState::Missing {
				language,
				language_name,
				bytes,
			},
			TranslationOutcome::Failed(failure) => MessageState::Failed(failure),
			TranslationOutcome::SameLanguage { language_name } => {
				MessageState::SameLanguage { language_name }
			}
		};
		let missing = matches!(entry.state, MessageState::Missing { .. });
		self.insert_result(result.message, entry);
		if missing && !(retry_missing && self.retry_missing(result.message)) {
			let anchor = self
				.missing_prompt
				.as_ref()
				.filter(|(id, _)| *id == result.message)
				.map(|(_, anchor)| *anchor)
				.unwrap_or(egui::Rect::NOTHING);
			self.missing_prompt = Some((result.message, anchor));
		}
		Some(result.message)
	}

	pub fn fail_request(&mut self, request: u64, failure: TranslationFailure) -> Option<Id> {
		let id = self.results.iter().find_map(|(id, entry)| {
			matches!(entry.state, MessageState::Pending { request: pending, .. } if pending == request)
				.then_some(*id)
		})?;
		let mut entry = (**self.results.get(&id)?).clone();
		entry.state = MessageState::Failed(failure);
		self.insert_result(id, entry);
		Some(id)
	}

	/// Apply a worker snapshot. Returns true if all message results were cleared for a new
	/// target, and the message IDs whose state changed for layout invalidation.
	pub fn apply_snapshot(&mut self, snapshot: CatalogSnapshot) -> (bool, Vec<Id>) {
		let target_changed = !self.target.is_empty() && self.target != snapshot.target;
		if target_changed {
			// Keep entries (incl. pending requests) already aimed at the new target;
			// only stale-target results are dropped.
			self.retain_for_target(&snapshot.target.clone());
		}
		self.revision = snapshot.revision;
		self.loading = snapshot.loading;
		self.error = snapshot.error;
		self.target = snapshot.target;
		self.languages = snapshot.languages;
		self.packages = snapshot.packages;
		self.total_bytes = snapshot.total_bytes;
		self.active = snapshot.active;
		if !self.selected_language.is_empty()
			&& !self.packages.iter().any(|package| {
				package.tag == self.selected_language
					&& package.status == PackageStatus::NotDownloaded
			}) {
			self.selected_language.clear();
		}
		if self.pending_delete.as_ref().is_some_and(|tag| {
			!self
				.packages
				.iter()
				.any(|package| &package.tag == tag && package.can_delete)
		}) {
			self.pending_delete = None;
		}
		let candidates: Vec<_> = self
			.results
			.iter()
			.filter_map(|(id, entry)| {
				matches!(entry.state, MessageState::Missing { .. }).then_some(*id)
			})
			.collect();
		let changed = candidates
			.into_iter()
			.filter(|id| self.retry_missing(*id))
			.collect();
		(target_changed, changed)
	}

	fn retry_missing(&mut self, id: Id) -> bool {
		let Some(existing) = self.results.get(&id).cloned() else {
			return false;
		};
		let MessageState::Missing { language, .. } = &existing.state else {
			return false;
		};
		if existing.target != self.target
			|| !self.packages.iter().any(|package| {
				&package.tag == language && package.status == PackageStatus::Downloaded
			}) {
			return false;
		}
		if matches!(self.missing_prompt, Some((prompt, _)) if prompt == id) {
			self.missing_prompt = None;
		}
		let mut entry = (*existing).clone();
		entry.state = if self.translate_requests.len() >= MAX_TRANSLATION_REQUESTS {
			MessageState::Failed(TranslationFailure::Busy)
		} else {
			let request = self.next_request();
			self.translate_requests.push(TranslateRequest {
				id: request,
				channel: entry.channel,
				message: id,
				text: entry.source_text.clone(),
				target: entry.target.clone(),
			});
			MessageState::Pending {
				request,
				retry_missing: false,
			}
		};
		self.insert_result(id, entry);
		true
	}
}

/// Delete-confirmation row shared by downloaded and failed packages.
fn delete_confirm_row(
	ui: &mut egui::Ui,
	package: &PackageView,
	active: bool,
	remove: &mut Option<String>,
	pending_delete: &mut Option<String>,
) {
	let size = crate::attachments::format_size(package.bytes);
	let confirm = crate::i18n::translate_args(
		"translation-download-delete-confirm",
		&[("language", &package.name), ("size", &size)],
	);
	translation_row(ui, &confirm, None, |ui| {
		ui.add_enabled_ui(!active, |ui| {
			if design::button(ui, "dialog-module-delete", design::ButtonKind::Danger).clicked() {
				*remove = Some(package.tag.clone());
				*pending_delete = None;
			}
			if design::button(ui, "dialog-module-cancel", design::ButtonKind::Outline).clicked() {
				*pending_delete = None;
			}
		});
	});
}

/// Settings > Translation row with a smaller title and vertically centred control.
fn translation_row<R>(
	ui: &mut egui::Ui,
	title: &str,
	detail: Option<&str>,
	control: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
	let colors = design::palette(ui);
	let width = ui.available_width();
	let text_width = (width * 0.55).max(120.0);
	let height = if detail.is_some() { 38.0 } else { 26.0 };
	ui.allocate_ui_with_layout(
		egui::vec2(width, height),
		egui::Layout::left_to_right(egui::Align::Center),
		|ui| {
			ui.spacing_mut().item_spacing.x = 12.0;
			ui.allocate_ui_with_layout(
				egui::vec2(text_width, height),
				egui::Layout::top_down(egui::Align::Min),
				|ui| {
					ui.spacing_mut().item_spacing.y = 2.0;
					ui.add(
						egui::Label::new(design::medium(ui, title, 14.0).color(colors.text_strong))
							.wrap(),
					);
					if let Some(detail) = detail {
						ui.add(
							egui::Label::new(RichText::new(detail).size(13.0).color(colors.muted))
								.wrap(),
						);
					}
				},
			);
			ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control)
				.inner
		},
	)
	.inner
}

/// Footer below a message body showing translation status and its actions.
pub(super) fn message_footer(
	ui: &mut egui::Ui,
	surface: &mut crate::select::Surface,
	entry: &MessageTranslation,
) -> Option<MessageAction> {
	if matches!(entry.state, MessageState::Done { .. }) && entry.show_original {
		return None;
	}
	let colors = design::palette(ui);
	let mut action = None;
	ui.horizontal_wrapped(|ui| {
		ui.spacing_mut().item_spacing.x = 8.0;
		match &entry.state {
			MessageState::Done {
				source_name,
				text: _,
				truncated,
				..
			} => {
				let label = crate::i18n::translate_args(
					"timeline-translation-translated-from",
					&[("language", source_name)],
				);
				ui.label(RichText::new(label).size(12.0).color(colors.muted));
				if *truncated {
					ui.label(
						RichText::new(crate::i18n::translate("timeline-translation-truncated"))
							.size(12.0)
							.color(colors.warning),
					)
					.on_hover_text(crate::i18n::translate("timeline-translation-truncated"));
				}
				let response = design::text_action(ui, "timeline-translation-show-original");
				surface.keep(&response);
				if response.clicked() {
					action = Some(MessageAction::Toggle);
				}
			}
			MessageState::Pending { .. } => {
				ui.label(
					RichText::new(crate::i18n::translate("timeline-translation-translating"))
						.size(12.0)
						.color(colors.muted),
				);
			}
			MessageState::Missing { .. } => {}
			MessageState::Failed(failure) => {
				ui.label(
					RichText::new(crate::i18n::translate(failure.key()))
						.size(12.0)
						.color(colors.danger),
				);
			}
			MessageState::SameLanguage { language_name } => {
				let text = crate::i18n::translate_args(
					"timeline-translation-same-language",
					&[("language", language_name)],
				);
				ui.label(RichText::new(text).size(12.0).color(colors.muted));
			}
		}
	});
	action
}

/// (language tag, language name, bytes, download progress, failed)
type MissingDetails = (String, String, u64, Option<(u64, u64)>, bool);

fn missing_details(ui: &TranslationUi, message: Id) -> Option<MissingDetails> {
	let entry = ui.results.get(&message)?;
	let MessageState::Missing {
		language,
		language_name,
		bytes,
	} = &entry.state
	else {
		return None;
	};
	let downloading = ui
		.active
		.as_ref()
		.filter(|active| &active.language == language)
		.map(|active| (active.received, active.total));
	let failed = ui
		.packages
		.iter()
		.find(|package| &package.tag == language)
		.is_some_and(|package| package.status == PackageStatus::Failed);
	Some((
		language.clone(),
		language_name.clone(),
		*bytes,
		downloading,
		failed,
	))
}

/// Draw the missing-model popover anchored to `anchor`. Returns the action taken, if any.
pub(super) fn missing_popover(
	ui: &mut egui::Ui,
	prompt: &mut Option<(Id, egui::Rect)>,
	translation: &TranslationUi,
	message: Id,
	anchor: egui::Rect,
) -> Option<MessageAction> {
	let (prompt_message, stored) = prompt.as_mut()?;
	if *prompt_message != message {
		return None;
	}
	// Keep the stored anchor attached to the live row rect.
	*stored = anchor;
	let Some((language, language_name, bytes, downloading, failed)) =
		missing_details(translation, message)
	else {
		*prompt = None;
		return None;
	};
	let ctx = ui.ctx().clone();
	let id = egui::Id::unique(("translation-missing", message.0));
	let mut action = None;
	let mut close = false;
	let mut open = true;
	let width = 330.0_f32.min((ctx.content_rect().width() - 32.0).max(200.0));
	let shown = egui::Popup::new(id, ctx, anchor, ui.layer_id())
		.open_bool(&mut open)
		.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
		.align(egui::RectAlign::BOTTOM_END)
		.gap(8.0)
		.width(width)
		.frame(
			egui::Frame::popup(ui.style())
				.inner_margin(egui::Margin::symmetric(12, 10))
				.corner_radius(10),
		)
		.show(|ui| {
			ui.set_width(width - 24.0);
			ui.spacing_mut().item_spacing.y = 8.0;
			let colors = design::palette(ui);
			ui.allocate_ui_with_layout(
				egui::vec2(ui.available_width(), 28.0),
				egui::Layout::left_to_right(egui::Align::Center),
				|ui| {
					ui.spacing_mut().item_spacing.x = 8.0;
					let (rect, _) =
						ui.allocate_exact_size(egui::Vec2::splat(18.0), egui::Sense::hover());
					icons::paint(ui.painter(), icons::Icon::Translate, rect, colors.muted);
					ui.add(
						egui::Label::new(
							design::semibold(
								ui,
								crate::i18n::translate("timeline-translation-missing-title"),
								15.0,
							)
							.color(colors.text_strong),
						)
						.wrap(),
					);
					ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
						if icons::button(
							ui,
							icons::Icon::Close,
							28.0,
							&crate::i18n::translate("dialog-module-cancel"),
						)
						.clicked()
						{
							close = true;
						}
					});
				},
			);
			let body = if bytes > 0 {
				crate::i18n::translate_args(
					"timeline-translation-missing",
					&[
						("language", &language_name),
						("size", &crate::attachments::format_size(bytes)),
					],
				)
			} else {
				crate::i18n::translate("timeline-translation-missing-generic")
			};
			ui.add(egui::Label::new(RichText::new(body).size(13.0).color(colors.muted)).wrap());
			if let Some((received, total)) = downloading {
				let detail = if total > 0 {
					crate::i18n::translate_args(
						"translation-download-progress",
						&[
							("received", &crate::attachments::format_size(received)),
							("total", &crate::attachments::format_size(total)),
						],
					)
				} else {
					crate::i18n::translate("translation-download-progress-starting")
				};
				ui.label(RichText::new(detail).size(13.0).color(colors.text));
				crate::settings_page::meter(ui, received, total.max(1));
				ui.ctx().request_repaint();
			} else {
				if failed {
					ui.add(
						egui::Label::new(
							RichText::new(crate::i18n::translate_args(
								"translation-download-failed",
								&[("language", &language_name)],
							))
							.size(13.0)
							.color(colors.danger),
						)
						.wrap(),
					);
				}
				ui.allocate_ui_with_layout(
					egui::vec2(ui.available_width(), 36.0),
					egui::Layout::right_to_left(egui::Align::Center),
					|ui| {
						ui.spacing_mut().item_spacing.x = 8.0;
						if design::button(
							ui,
							"attachments-download-button-download",
							design::ButtonKind::Primary,
						)
						.clicked()
						{
							action = Some(MessageAction::Download(language.clone()));
						}
						if design::button(ui, "dialog-module-cancel", design::ButtonKind::Outline)
							.clicked()
						{
							close = true;
						}
					},
				);
			}
		});

	if shown.is_none() || !open || close {
		*prompt = None;
	}
	action
}

impl MessagingUi {
	/// Target language tag for message translation: explicit preference or the display language.
	pub fn translation_target_tag(&self) -> String {
		if let Some(target) = &self.translation_target
			&& !target.is_empty()
			&& target.len() <= 16
			&& target
				.bytes()
				.all(|b| b.is_ascii_alphanumeric() || b == b'-')
		{
			return target.clone();
		}
		self.language.translation_tag().to_owned()
	}

	fn language_name(&self, tag: &str) -> String {
		self.translation
			.languages
			.iter()
			.find(|language| language.tag == tag)
			.map(|language| language.name.clone())
			.unwrap_or_else(|| tag.to_owned())
	}

	/// Apply catalog/model snapshot from the desktop worker.
	pub fn apply_translation_snapshot(&mut self, snapshot: CatalogSnapshot) {
		let (cleared, changed) = self.translation.apply_snapshot(snapshot);
		if cleared {
			self.timeline.invalidate_all_heights();
		}
		for id in changed {
			self.timeline.invalidate_height(id);
		}
	}

	/// Apply one translation result from the desktop worker.
	pub fn apply_translation_result(&mut self, result: TranslationResult) {
		if let Some(id) = self.translation.apply_result(result) {
			self.timeline.invalidate_height(id);
		}
	}

	/// Mark a queued request as failed when the desktop queue rejects it.
	pub fn fail_translation_request(&mut self, request: u64, failure: TranslationFailure) {
		if let Some(id) = self.translation.fail_request(request, failure) {
			self.timeline.invalidate_height(id);
		}
	}

	/// Handle the message toolbar/menu Translate click for `message`.
	pub fn request_message_translation(&mut self, state: &State, channel: Id, message: Id) {
		let Some(content) = state
			.timeline
			.get_display(message)
			.or_else(|| {
				state
					.interactions
					.ephemeral
					.iter()
					.find(|entry| entry.id == message && entry.channel == channel)
			})
			.map(crate::i18n::message_text)
			.filter(|text| !text.trim().is_empty())
		else {
			return;
		};
		let target = self.translation_target_tag();
		if self
			.translation
			.queue_translation(channel, message, &content, &target)
		{
			self.timeline.invalidate_height(message);
		}
	}

	/// Fixture-only: show a synthetic completed translation on one demo message.
	#[cfg(feature = "demo")]
	pub fn preview_translation(
		&mut self,
		message: &model::Message,
		source_name: &str,
		target_name: &str,
		text: &str,
	) {
		let source_text = crate::i18n::message_text(message).into_owned();
		self.translation.insert_result(
			message.id,
			MessageTranslation {
				channel: message.channel,
				original_hash: text_hash(&source_text),
				source_text: source_text.clone(),
				target: self.translation_target_tag(),
				show_original: false,
				state: MessageState::Done {
					source: "es".into(),
					source_name: source_name.into(),
					target_name: target_name.into(),
					text: text.into(),
					truncated: false,
				},
			},
		);
		self.timeline.invalidate_height(message.id);
	}

	/// A missing-model message action asked to download `language`.
	pub fn request_translation_download(&mut self, language: String) {
		self.translation.install_request = Some(language);
	}

	/// Seed (or refresh) the missing-model popover anchor for `message`.
	pub fn arm_missing_prompt(&mut self, message: Id, anchor: egui::Rect) {
		self.translation.missing_prompt = Some((message, anchor));
	}

	/// Fixture-only: open the missing-model popover on `message` with a synthetic missing state.
	#[cfg(feature = "demo")]
	pub fn preview_missing_translation(&mut self, message: &model::Message, anchor: egui::Rect) {
		let source_text = crate::i18n::message_text(message).into_owned();
		self.translation.insert_result(
			message.id,
			MessageTranslation {
				channel: message.channel,
				original_hash: text_hash(&source_text),
				source_text,
				target: self.translation_target_tag(),
				show_original: false,
				state: MessageState::Missing {
					language: "es".into(),
					language_name: "Español".into(),
					bytes: 45_600_000,
				},
			},
		);
		self.translation.missing_prompt = Some((message.id, anchor));
		self.timeline.invalidate_height(message.id);
	}

	pub(super) fn translation_settings(&mut self, ui: &mut egui::Ui) {
		let language = self.language;
		let display_tag = language.translation_tag();
		let mut target_pref = self.translation_target.clone();
		let mut selected = self.translation.selected_language.clone();
		let mut pending_delete = self.translation.pending_delete.clone();
		let mut install = None;
		let mut remove = None;
		let mut refresh = false;
		let active = self.translation.active.is_some();
		let display_name = self.language_name(display_tag);

		design::group(ui, "translation-settings", |ui| {
			ui.add_space(4.0);
			let colors = design::palette(ui);
			let link = ui.visuals().hyperlink_color;
			let link_text = crate::i18n::translate("translation-settings-models-link");
			let description = crate::i18n::translate_args(
				"translation-settings-description",
				&[("link", &link_text)],
			);
			ui.horizontal_wrapped(|ui| {
				ui.spacing_mut().item_spacing.x = 0.0;
				let (before, after) = description
					.split_once(&link_text)
					.map_or((description.as_str(), ""), |(before, after)| {
						(before, after)
					});
				if !before.is_empty() {
					ui.label(RichText::new(before).size(13.0).color(colors.muted));
				}
				ui.hyperlink_to(
					RichText::new(&link_text).size(13.0).color(link),
					"https://mozilla.github.io/translations/firefox-models/",
				);
				if !after.is_empty() {
					ui.label(RichText::new(after).size(13.0).color(colors.muted));
				}
			});
			design::card_divider(ui);

			let mut pref = target_pref.clone();
			let follow_label = crate::i18n::translate_args(
				"translation-follow-display",
				&[("language", &display_name)],
			);
			let selected_text = match &pref {
				None => follow_label.clone(),
				Some(tag) => self
					.translation
					.languages
					.iter()
					.find(|entry| &entry.tag == tag)
					.map(|entry| entry.name.clone())
					.unwrap_or_else(|| tag.clone()),
			};
			design::row(
				ui,
				"translation-target-label",
				Some("translation-target-description"),
				|ui| {
					ui.add_enabled_ui(!active && !self.translation.languages.is_empty(), |ui| {
						design::Select::from_id_salt("settings-translation-target")
							.selected_text(selected_text)
							.width(ui.available_width().min(220.0))
							.show_ui(ui, |ui| {
								ui.selectable_value(&mut pref, None, follow_label);
								for language in &self.translation.languages {
									ui.selectable_value(
										&mut pref,
										Some(language.tag.clone()),
										&language.name,
									);
								}
							});
					});
				},
			);
			if pref != target_pref {
				target_pref = pref;
				self.translation.clear_for_target();
				self.timeline.invalidate_all_heights();
			}

			design::card_divider(ui);
			if self.translation.languages.is_empty() {
				if self.translation.loading {
					design::hint(ui, &language.text("translation-languages-loading"));
				} else if self.translation.error {
					design::notice(
						ui,
						design::Level::Error,
						&language.text("translation-languages-error"),
					);
					ui.add_space(8.0);
					if design::button(ui, "channel-menu-show-retry", design::ButtonKind::Outline)
						.clicked()
					{
						refresh = true;
					}
				} else {
					design::hint(ui, &language.text("translation-download-empty"));
				}
				return;
			}

			ui.label(
				design::medium(
					ui,
					crate::i18n::translate("translation-download-languages"),
					15.0,
				)
				.color(design::palette(ui).text_strong),
			);
			let detail = crate::i18n::translate_args(
				"translation-download-description",
				&[(
					"size",
					&crate::attachments::format_size(self.translation.total_bytes),
				)],
			);
			design::hint(ui, &detail);
			ui.add_space(6.0);

			let download_options: Vec<&PackageView> = self
				.translation
				.packages
				.iter()
				.filter(|package| package.status == PackageStatus::NotDownloaded)
				.collect();
			if !selected.is_empty()
				&& !download_options
					.iter()
					.any(|package| package.tag == selected)
			{
				selected.clear();
			}
			let selected_label = download_options
				.iter()
				.find(|package| package.tag == selected)
				.map(|package| {
					crate::i18n::translate_args(
						"translation-download-option",
						&[
							("language", &package.name),
							("size", &crate::attachments::format_size(package.bytes)),
						],
					)
				})
				.unwrap_or_else(|| language.text("translation-download-select"));
			ui.add_enabled_ui(!active, |ui| {
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing.x = 8.0;
					let button_width = 104.0;
					design::Select::from_id_salt("settings-translation-download")
						.selected_text(selected_label)
						.width((ui.available_width() - button_width - 8.0).max(140.0))
						.show_ui(ui, |ui| {
							for package in &download_options {
								let label = crate::i18n::translate_args(
									"translation-download-option",
									&[
										("language", &package.name),
										("size", &crate::attachments::format_size(package.bytes)),
									],
								);
								ui.selectable_value(&mut selected, package.tag.clone(), label);
							}
						});
					ui.add_enabled_ui(!selected.is_empty(), |ui| {
						if design::button(
							ui,
							"attachments-download-button-download",
							design::ButtonKind::Primary,
						)
						.clicked()
						{
							install = Some(selected.clone());
							selected.clear();
							pending_delete = None;
						}
					});
				});
			});

			let visible: Vec<&PackageView> = self
				.translation
				.packages
				.iter()
				.filter(|package| package.status != PackageStatus::NotDownloaded)
				.collect();
			ui.add_space(8.0);
			if visible.is_empty() {
				design::hint(ui, &language.text("translation-download-empty"));
			}
			for (index, package) in visible.iter().enumerate() {
				if index > 0 {
					design::card_divider(ui);
				}
				let size = crate::attachments::format_size(package.bytes);
				match package.status {
					PackageStatus::Downloading => {
						let (received, total) = self
							.translation
							.active
							.as_ref()
							.filter(|progress| progress.language == package.tag)
							.map(|progress| (progress.received, progress.total))
							.unwrap_or((0, package.bytes));
						let detail = if total > 0 {
							crate::i18n::translate_args(
								"translation-download-progress",
								&[
									("received", &crate::attachments::format_size(received)),
									("total", &crate::attachments::format_size(total)),
								],
							)
						} else {
							language.text("translation-download-progress-starting")
						};
						translation_row(ui, &package.name, Some(&detail), |ui| {
							let percent = if total > 0 {
								format!(
									"{}%",
									received
										.checked_mul(100)
										.and_then(|v| v.checked_div(total))
										.unwrap_or(100)
										.min(100)
								)
							} else {
								String::new()
							};
							ui.label(
								RichText::new(percent)
									.size(13.0)
									.color(design::palette(ui).muted),
							);
						});
						crate::settings_page::meter(ui, received, total.max(1));
					}
					PackageStatus::NotDownloaded => {}
					status => {
						if package.can_delete
							&& pending_delete.as_deref() == Some(package.tag.as_str())
						{
							delete_confirm_row(
								ui,
								package,
								active,
								&mut remove,
								&mut pending_delete,
							);
							continue;
						}
						let label = format!("{} ({size})", package.name);
						let detail = (status == PackageStatus::Failed || package.update_failed)
							.then(|| {
								crate::i18n::translate_args(
									"translation-download-failed",
									&[("language", &package.name)],
								)
							});
						let install_label = match status {
							PackageStatus::Failed => Some("channel-menu-show-retry"),
							PackageStatus::Incomplete => {
								Some("attachments-download-button-download")
							}
							_ if package.update_available => Some("extensions-ui-card-body-update"),
							_ => None,
						};
						translation_row(ui, &label, detail.as_deref(), |ui| {
							ui.add_enabled_ui(!active, |ui| {
								if let Some(label) = install_label
									&& design::button(ui, label, design::ButtonKind::Outline)
										.clicked()
								{
									install = Some(package.tag.clone());
								}
								if package.can_delete
									&& icons::button(
										ui,
										icons::Icon::Trash,
										24.0,
										&crate::i18n::translate("dialog-module-delete"),
									)
									.clicked()
								{
									pending_delete = Some(package.tag.clone());
								}
							});
						});
					}
				}
			}
		});

		if self.translation_target != target_pref {
			self.translation_target = target_pref;
			self.translation.clear_for_target();
			self.timeline.invalidate_all_heights();
		}
		self.translation.selected_language = selected;
		self.translation.pending_delete = pending_delete;
		if let Some(language) = install {
			self.translation.install_request = Some(language);
		}
		if let Some(language) = remove {
			self.translation.remove_request = Some(language);
		}
		if refresh {
			self.translation.refresh_request = true;
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn input_truncation_and_result_bounds_hold() {
		let long = "é".repeat(MAX_INPUT_BYTES);
		let truncated = truncate_input(&long);
		assert!(truncated.len() <= MAX_INPUT_BYTES);
		assert!(truncated.is_char_boundary(truncated.len()));
		let mut ui = TranslationUi::default();
		for id in 0..(MAX_RESULTS + 8) {
			ui.insert_result(
				Id(id as u64 + 1),
				MessageTranslation {
					channel: Id(1),
					original_hash: 1,
					source_text: "hola".into(),
					target: "en".into(),
					show_original: false,
					state: MessageState::Done {
						source: "es".into(),
						source_name: "Español".into(),
						target_name: "English".into(),
						text: "hello".into(),
						truncated: false,
					},
				},
			);
		}
		assert!(ui.results.len() <= MAX_RESULTS);
		let total: usize = ui.results.values().map(|entry| entry.bytes()).sum();
		assert!(total <= MAX_RESULT_BYTES);
	}

	#[test]
	fn downloaded_model_retries_a_missing_translation() {
		let mut ui = TranslationUi {
			target: "en".into(),
			..Default::default()
		};
		ui.queue_translation(Id(1), Id(2), "hola", "en");
		let request = ui.translate_requests.remove(0);
		let missing = TranslationResult {
			request: request.id,
			channel: Id(1),
			message: Id(2),
			outcome: TranslationOutcome::Missing {
				language: "es".into(),
				language_name: "Español".into(),
				bytes: 1234,
			},
		};
		let downloaded = CatalogSnapshot {
			revision: 2,
			target: "en".into(),
			languages: vec![LanguageOption {
				tag: "en".into(),
				name: "English".into(),
			}],
			packages: vec![PackageView {
				tag: "es".into(),
				name: "Español".into(),
				bytes: 1234,
				status: PackageStatus::Downloaded,
				update_available: false,
				update_failed: false,
				can_delete: true,
			}],
			..Default::default()
		};
		let mut snapshot_first = ui.clone();
		snapshot_first.apply_snapshot(downloaded.clone());
		snapshot_first.apply_result(missing.clone());
		let retry = snapshot_first.translate_requests.pop().unwrap();
		assert_eq!(retry.text, "hola");
		assert!(snapshot_first.missing_prompt.is_none());
		snapshot_first.apply_result(TranslationResult {
			request: retry.id,
			..missing.clone()
		});
		assert!(
			snapshot_first.translate_requests.is_empty(),
			"a stale snapshot cannot cause an endless retry"
		);

		assert_eq!(ui.apply_result(missing), Some(Id(2)));
		let (cleared, changed) = ui.apply_snapshot(downloaded);
		assert!(!cleared);
		assert_eq!(changed, [Id(2)]);
		assert!(
			matches!(ui.results[&Id(2)].state, MessageState::Pending { .. }),
			"a completed download retries the missing translation"
		);
		assert_eq!(ui.translate_requests.len(), 1);
		assert_eq!(ui.translate_requests[0].text, "hola");
	}

	#[test]
	fn toggling_translate_click_switches_done_result() {
		let mut ui = TranslationUi {
			target: "en".into(),
			..Default::default()
		};
		assert!(ui.queue_translation(Id(1), Id(2), "hola", "en"));
		let request = match &ui.results.get(&Id(2)).unwrap().state {
			MessageState::Pending { request, .. } => *request,
			_ => panic!("pending"),
		};
		assert!(ui.translate_requests.len() == 1);
		let changed = ui.apply_result(TranslationResult {
			request,
			channel: Id(1),
			message: Id(2),
			outcome: TranslationOutcome::Done {
				source: "es".into(),
				source_name: "Español".into(),
				target_name: "English".into(),
				text: "hello".into(),
				truncated: false,
			},
		});
		assert_eq!(changed, Some(Id(2)));
		assert!(ui.results[&Id(2)].showing_translation());
		assert!(ui.queue_translation(Id(1), Id(2), "hola", "en"));
		assert!(!ui.results[&Id(2)].showing_translation());
	}
}
