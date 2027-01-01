//! In-app preview of small Markdown and plain-text attachments.
//!
//! The desktop app fetches at most [`MAX_BYTES`] of the original file into memory on an
//! explicit click; nothing is written to disk or prefetched. Markdown is rendered with the
//! message renderer in bounded blocks, so headings, lists, quotes, code and right-to-left
//! paragraphs look and select exactly like chat messages.
use crate::{design, dialog, icons::Icon};
use egui::RichText;
use model::{Attachment, Id};

/// Largest file the preview fetches. Bigger files keep the ordinary download path.
pub const MAX_BYTES: u64 = 512 * 1024;
/// Text rendered as Markdown; the rest of a larger file stays available in the source view.
const RENDER_BYTES: usize = 128 * 1024;
/// One rendered block stays well inside the message parser's input, line and block limits.
const BLOCK_BYTES: usize = 2048;
const BLOCK_LINES: usize = 48;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
	Markdown,
	Plain,
}

/// Which attachments get a Preview button: small Markdown and plain-text files with a URL.
pub fn kind(attachment: &Attachment) -> Option<Kind> {
	if attachment.size == 0 || attachment.size > MAX_BYTES || attachment.media.url.is_none() {
		return None;
	}
	let extension = attachment
		.filename
		.rsplit_once('.')
		.map(|(_, extension)| extension.to_ascii_lowercase())
		.unwrap_or_default();
	match extension.as_str() {
		"md" | "markdown" | "mdown" | "mkd" => Some(Kind::Markdown),
		"txt" | "log" => Some(Kind::Plain),
		_ => None,
	}
}

enum Load {
	Loading,
	Ready {
		text: String,
		blocks: Vec<crate::markdown::Formatted>,
		truncated: bool,
	},
	Failed(String),
}

pub struct TextPreview {
	id: Id,
	filename: String,
	url: Option<String>,
	kind: Kind,
	load: Load,
	source: bool,
	synthetic: bool,
}

impl TextPreview {
	pub(crate) fn new(attachment: &Attachment, kind: Kind, synthetic: bool) -> Self {
		Self {
			id: attachment.id,
			filename: attachment.filename.clone(),
			url: attachment.media.url.clone(),
			kind,
			load: Load::Loading,
			source: kind == Kind::Plain,
			synthetic,
		}
	}
	pub(crate) fn id(&self) -> Id {
		self.id
	}
	pub(crate) fn finish(&mut self, result: Result<String, String>) {
		self.load = match result {
			Ok(mut text) => {
				if text.starts_with('\u{feff}') {
					text.remove(0);
				}
				let blocks = if self.kind == Kind::Markdown {
					blocks(&text)
						.into_iter()
						.map(crate::markdown::Formatted::parse)
						.collect()
				} else {
					Vec::new()
				};
				Load::Ready {
					truncated: self.kind == Kind::Markdown && text.len() > RENDER_BYTES,
					text,
					blocks,
				}
			}
			Err(reason) => Load::Failed(reason),
		};
	}
}

/// Split Markdown into blocks at blank lines outside code fences, each small enough for the
/// message parser. Only the first [`RENDER_BYTES`] are split; block text is borrowed.
pub(crate) fn blocks(text: &str) -> Vec<&str> {
	let mut end = text.len().min(RENDER_BYTES);
	while !text.is_char_boundary(end) {
		end -= 1;
	}
	let text = &text[..end];
	let mut out = Vec::new();
	let mut start = 0;
	let mut lines = 0;
	let mut fence = false;
	let mut offset = 0;
	for line in text.split_inclusive('\n') {
		let trimmed = line.trim();
		if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
			fence = !fence;
		}
		offset += line.len();
		lines += 1;
		let size = offset - start;
		let boundary = !fence && trimmed.is_empty();
		// A runaway fence or one huge paragraph is cut anyway so every block stays parseable.
		let forced = size >= crate::markdown::MAX_INPUT / 2 || lines >= 120;
		if (boundary && (size >= BLOCK_BYTES || lines >= BLOCK_LINES)) || forced {
			out.push(&text[start..offset]);
			start = offset;
			lines = 0;
			if forced {
				fence = false;
			}
		}
	}
	if start < text.len() {
		out.push(&text[start..]);
	}
	out.retain(|block| !block.trim().is_empty());
	out
}

/// Offline content for `--demo`: synthetic, bilingual and exercising RTL paragraphs.
pub(crate) const SYNTHETIC: &str = "# Synthetic release notes\n\
\n\
This preview renders **Markdown attachments** in place, with *the same* renderer as messages.\n\
\n\
## What changed\n\
- Headings, lists, `inline code` and [links](https://example.com)\n\
- Quotes and fenced code blocks\n\
- Right-to-left paragraphs keep their own direction\n\
\n\
> Files up to 512 KiB open here; larger files still download.\n\
\n\
## ملاحظات الإصدار\n\
\n\
هذه **معاينة تجريبية** لملف ماركداون، والنص العربي يظهر من اليمين إلى اليسار مع إمكانية تحديده ونسخه بالترتيب الصحيح.\n\
\n\
- قائمة نقطية بالعربية\n\
- كلمات مختلطة مع English و 123\n\
\n\
```rust\n\
fn main() {\n    println!(\"synthetic\");\n\
}\n\
```\n";

/// The open preview dialog. Returns false once it should close.
pub(crate) fn show(
	ctx: &egui::Context,
	preview: &mut TextPreview,
	opening: &mut Option<String>,
	avatars: &mut crate::avatars::Avatars,
	demo: bool,
) -> bool {
	let width = (ctx.content_rect().width() * 0.7).clamp(420.0, 880.0);
	let mut close = false;
	let mut copy = None;
	let subtitle = if preview.synthetic {
		crate::i18n::translate("attachments-text-preview-synthetic")
	} else {
		preview.filename.clone()
	};
	let icon = if preview.kind == Kind::Markdown {
		Icon::FileCode
	} else {
		Icon::FileText
	};
	let response = dialog::Dialog::new(("text-preview", preview.id), &preview.filename)
		.icon(icon)
		.subtitle(subtitle)
		.width(width)
		.show(ctx, |body| {
			let reserved = 210.0;
			match &preview.load {
				Load::Loading => {
					body.content(|ui| {
						ui.horizontal(|ui| {
							ui.spinner();
							ui.label(crate::i18n::translate("attachments-text-preview-loading"));
						});
					});
				}
				Load::Failed(reason) => {
					body.content(|ui| {
						dialog::notice(
							ui,
							dialog::Level::Error,
							&format!(
								"{} · {reason}",
								crate::i18n::translate("attachments-text-preview-failed")
							),
						);
					});
				}
				Load::Ready {
					text,
					blocks,
					truncated,
				} => {
					if preview.kind == Kind::Markdown {
						body.content(|ui| {
							ui.horizontal(|ui| {
								ui.spacing_mut().item_spacing.x = 4.0;
								for (source, key) in [
									(false, "attachments-text-preview-rendered"),
									(true, "attachments-text-preview-source"),
								] {
									if ui
										.selectable_label(
											preview.source == source,
											crate::i18n::translate(key),
										)
										.clicked()
									{
										preview.source = source;
									}
								}
							});
							if *truncated && !preview.source {
								ui.label(
									RichText::new(crate::i18n::translate(
										"attachments-text-preview-truncated",
									))
									.small()
									.color(design::palette(ui).muted),
								);
							}
						});
					}
					body.scroll(reserved, |ui| {
						if preview.source {
							source_view(ui, text);
						} else {
							let mut channel = None;
							let mut profile = crate::profiles::ProfileSession::default();
							for (index, block) in blocks.iter().enumerate() {
								ui.push_id(("text-preview-block", index), |ui| {
									block.show_with_images(
										ui,
										opening,
										&mut channel,
										&[],
										None,
										&mut profile,
										(avatars, demo, &[]),
										design::MessageCardSurface::Opaque,
									);
								});
								ui.add_space(4.0);
							}
						}
					});
				}
			}
			body.footer(|ui| {
				if dialog::action(
					ui,
					"attachments-text-preview-close",
					dialog::Action::Primary,
				)
				.clicked()
				{
					close = true;
				}
				if let Load::Ready { text, .. } = &preview.load
					&& dialog::action(ui, "attachments-text-preview-copy", dialog::Action::Neutral)
						.clicked()
				{
					copy = Some(text.clone());
				}
				if !preview.synthetic
					&& let Some(url) = preview.url.as_deref()
					&& let Some(target) = crate::markdown::external_url(url)
					&& dialog::action(
						ui,
						"attachments-open-original-open-original",
						dialog::Action::Neutral,
					)
					.clicked()
				{
					*opening = Some(target);
				}
			});
		});
	if let Some(text) = copy {
		ctx.copy_text(text);
	}
	!(close || response.close)
}

/// Raw text, one bidi-aware row per line so Arabic and Hebrew lines read right to left.
fn source_view(ui: &mut egui::Ui, text: &str) {
	let colors = design::palette(ui);
	egui::Frame::new()
		.fill(colors.base)
		.corner_radius(8)
		.inner_margin(egui::Margin::same(10))
		.show(ui, |ui| {
			ui.set_width(ui.available_width());
			ui.spacing_mut().item_spacing.y = 2.0;
			// Keep the frame light: a very long file shows its first lines and a note.
			const LINES: usize = 2000;
			for (index, line) in text.lines().enumerate() {
				if index == LINES {
					ui.label(
						RichText::new(crate::i18n::translate("attachments-text-preview-truncated"))
							.small()
							.color(colors.muted),
					);
					break;
				}
				// Right-to-left lines go through the same bidi layout as messages, so words keep
				// their visual order; a plain right-aligned label would reverse runs and drop
				// leading whitespace.
				if crate::composer_text::has_rtl(line)
					&& let Some(layout) = crate::rtl::layout(
						ui.ctx(),
						&[crate::rtl::Span {
							text: line.into(),
							format: egui::TextFormat::simple(
								egui::TextStyle::Monospace.resolve(ui.style()),
								colors.text,
							),
							action: 0,
							object: None,
							copy: true,
						}],
						ui.available_width().max(1.0),
					) {
					let (rect, response) =
						ui.allocate_exact_size(layout.size, egui::Sense::hover());
					response.widget_info(|| {
						egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), line)
					});
					layout.paint(ui, rect.min);
					continue;
				}
				ui.add(
					egui::Label::new(
						RichText::new(if line.is_empty() { " " } else { line })
							.monospace()
							.color(colors.text),
					)
					.wrap(),
				);
			}
		});
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn blocks_split_outside_fences_and_stay_within_parser_limits() {
		let mut text = String::new();
		for index in 0..400 {
			text.push_str(&format!("فقرة رقم {index} مع **نص** عربي وEnglish.\n\n"));
			if index % 50 == 0 {
				text.push_str("```\nline one\n\nline after a blank inside the fence\n```\n\n");
			}
		}
		let blocks = blocks(&text);
		assert!(blocks.len() > 1);
		for block in &blocks {
			assert!(block.len() <= crate::markdown::MAX_INPUT);
			assert!(block.lines().count() < 128);
			assert_eq!(
				block.matches("```").count() % 2,
				0,
				"a fence never splits across blocks"
			);
		}
		// Blocks are contiguous slices of the bounded prefix.
		let joined: String = blocks.concat();
		assert!(text.starts_with(joined.trim_end()));
		// A runaway fence or a file past the render budget still yields bounded blocks.
		let runaway = format!("```\n{}", "x\n".repeat(10_000));
		for block in super::blocks(&runaway) {
			assert!(block.len() <= crate::markdown::MAX_INPUT);
			assert!(block.lines().count() < 128);
		}
	}

	#[test]
	fn only_small_markdown_and_text_files_with_a_url_are_previewable() {
		let attachment = |filename: &str, size| Attachment {
			id: Id(1),
			filename: filename.into(),
			description: None,
			content_type: None,
			size,
			spoiler: false,
			duration_ms: None,
			waveform: Vec::new(),
			media: model::EmbedMedia {
				url: Some("https://cdn.discordapp.com/attachments/1/1/a".into()),
				..Default::default()
			},
		};
		assert_eq!(kind(&attachment("README.MD", 10)), Some(Kind::Markdown));
		assert_eq!(kind(&attachment("notes.txt", 10)), Some(Kind::Plain));
		assert_eq!(kind(&attachment("README.md", MAX_BYTES + 1)), None);
		assert_eq!(kind(&attachment("README.md", 0)), None);
		assert_eq!(kind(&attachment("archive.zip", 10)), None);
		let mut missing = attachment("README.md", 10);
		missing.media.url = None;
		assert_eq!(kind(&missing), None);
	}
}
