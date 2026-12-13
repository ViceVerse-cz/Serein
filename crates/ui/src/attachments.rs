//! Inline service attachments; decoded pixels reuse the existing bounded media cache.
#[cfg(test)]
mod context_tests;
use crate::extensions_ui::{AttachmentMarkKey, EmbedMarkKey, MenuAction};
use crate::{
	avatars::{Avatars, Quality, Surface},
	design,
	icons::{self, Icon},
	markdown::external_url,
};
use egui::{Color32, Rect, RichText, Sense, Stroke, StrokeKind};
use model::{Attachment, Id, Message};

/// What a plugin star click refers to.
pub(crate) enum MediaSelection {
	Attachment(extensions::SelectedAttachmentRef, bool),
	Embed(extensions::SelectedEmbedRef, bool),
}

/// Per-media plugin stars and the click they send back to the extension runtime.
pub(crate) struct MediaExtension<'a> {
	pub actions: &'a [MenuAction],
	pub request: &'a mut Option<(MenuAction, MediaSelection)>,
}

fn clean_attachment_label(value: &str, max: usize) -> String {
	let clean: String = value
		.chars()
		.filter(|character| !character.is_control())
		.collect();
	if clean.len() <= max {
		return clean;
	}
	let mut end = max;
	while !clean.is_char_boundary(end) {
		end -= 1;
	}
	clean[..end].to_owned()
}

fn media_url(action: &MenuAction, media: &model::EmbedMedia) -> Option<String> {
	if !action.include_attachment_urls {
		return None;
	}
	media
		.url
		.iter()
		.chain(media.proxy_url.iter())
		.find(|url| model::valid_discord_attachment_url(url))
		.cloned()
}

fn attachment_ref(
	action: &MenuAction,
	message: &Message,
	attachment: &Attachment,
) -> extensions::SelectedAttachmentRef {
	let filename = clean_attachment_label(&attachment.filename, 256);
	extensions::SelectedAttachmentRef {
		channel_id: message.channel.0.to_string(),
		message_id: message.id.0.to_string(),
		attachment: extensions::AttachmentSnapshot {
			id: attachment.id.0.to_string(),
			filename: if filename.trim().is_empty() {
				"Attachment".into()
			} else {
				filename
			},
			size: attachment.size,
			content_type: attachment
				.content_type
				.as_deref()
				.map(|value| clean_attachment_label(value, 128))
				.filter(|value| !value.trim().is_empty()),
			spoiler: attachment.spoiler,
			url: media_url(action, &attachment.media),
		},
	}
}

fn embed_ref(
	action: &MenuAction,
	message: &Message,
	embed_index: u16,
	slot: extensions::EmbedMediaSlot,
	media: &model::EmbedMedia,
) -> extensions::SelectedEmbedRef {
	extensions::SelectedEmbedRef {
		channel_id: message.channel.0.to_string(),
		message_id: message.id.0.to_string(),
		embed_index,
		slot,
		url: media_url(action, media),
	}
}

impl MediaExtension<'_> {
	pub(crate) fn attachment_star(
		&mut self,
		ui: &mut egui::Ui,
		response: &egui::Response,
		message: &Message,
		attachment: &Attachment,
	) -> Option<egui::Response> {
		let action = self
			.actions
			.iter()
			.min_by_key(|action| action.plugin.as_str())?;
		let marked = action.attachment_marks.contains(&AttachmentMarkKey {
			channel: message.channel,
			message: message.id,
			attachment: attachment.id,
		});
		let star = crate::embeds::media_star(
			ui,
			response,
			marked,
			(action.plugin.as_str(), action.action.as_str()),
			attachment.is_video(),
			&action.label,
		);
		if star.clicked() {
			*self.request = Some((
				action.clone(),
				MediaSelection::Attachment(attachment_ref(action, message, attachment), marked),
			));
		}
		Some(star)
	}

	#[allow(clippy::too_many_arguments)]
	pub(crate) fn embed_star(
		&mut self,
		ui: &mut egui::Ui,
		response: &egui::Response,
		message: &Message,
		embed_index: u16,
		slot: extensions::EmbedMediaSlot,
		media: &model::EmbedMedia,
		player: bool,
	) -> Option<egui::Response> {
		let action = self
			.actions
			.iter()
			.min_by_key(|action| action.plugin.as_str())?;
		let marked = action.embed_marks.contains(&EmbedMarkKey {
			channel: message.channel,
			message: message.id,
			embed_index,
			slot,
		});
		let star = crate::embeds::media_star(
			ui,
			response,
			marked,
			(action.plugin.as_str(), action.action.as_str()),
			player,
			&action.label,
		);
		if star.clicked() {
			*self.request = Some((
				action.clone(),
				MediaSelection::Embed(embed_ref(action, message, embed_index, slot, media), marked),
			));
		}
		Some(star)
	}
}

/// Rough content family of a file, chosen from its name and reported type only.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileKind {
	Image,
	Pdf,
	Archive,
	Text,
	Code,
	Audio,
	Video,
	Other,
}
pub fn file_kind(filename: &str, content_type: Option<&str>) -> FileKind {
	let extension = filename
		.rsplit_once('.')
		.map(|(_, extension)| extension.to_ascii_lowercase())
		.unwrap_or_default();
	let mime = content_type
		.map(|kind| {
			kind.split(';')
				.next()
				.unwrap_or(kind)
				.trim()
				.to_ascii_lowercase()
		})
		.unwrap_or_default();
	match extension.as_str() {
		"png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "bmp" | "tiff" | "heic" | "heif"
		| "svg" => {
			return FileKind::Image;
		}
		"pdf" => return FileKind::Pdf,
		"zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" => {
			return FileKind::Archive;
		}
		"txt" | "md" | "rtf" | "log" | "csv" | "doc" | "docx" | "odt" => return FileKind::Text,
		"rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "json" | "toml" | "yaml" | "yml" | "html"
		| "css" | "c" | "h" | "cpp" | "hpp" | "java" | "kt" | "swift" | "go" | "rb" | "sh"
		| "xml" | "sql" => return FileKind::Code,
		"mp3" | "wav" | "ogg" | "flac" | "m4a" | "aac" | "opus" => return FileKind::Audio,
		"mp4" | "mov" | "webm" | "mkv" | "avi" | "m4v" => return FileKind::Video,
		_ => {}
	}
	if mime.starts_with("image/") {
		FileKind::Image
	} else if mime == "application/pdf" {
		FileKind::Pdf
	} else if mime.starts_with("audio/") {
		FileKind::Audio
	} else if mime.starts_with("video/") {
		FileKind::Video
	} else if mime.starts_with("text/") {
		FileKind::Text
	} else if mime.contains("zip") || mime.contains("compressed") || mime.contains("tar") {
		FileKind::Archive
	} else {
		FileKind::Other
	}
}
impl FileKind {
	pub fn icon(self) -> Icon {
		match self {
			FileKind::Image => Icon::FileImage,
			FileKind::Pdf => Icon::FilePdf,
			FileKind::Archive => Icon::FileZip,
			FileKind::Text => Icon::FileText,
			FileKind::Code => Icon::FileCode,
			FileKind::Audio => Icon::FileAudio,
			FileKind::Video => Icon::FileVideo,
			FileKind::Other => Icon::File,
		}
	}
	/// Discord-style glyph tint: red documents, amber archives, blurple media, muted text.
	pub fn tint(self, colors: &design::Palette) -> Color32 {
		match self {
			FileKind::Pdf => colors.danger,
			FileKind::Archive => colors.warning,
			FileKind::Image | FileKind::Audio | FileKind::Video => colors.accent,
			FileKind::Code => colors.link,
			FileKind::Text | FileKind::Other => colors.muted,
		}
	}
}
/// Human file size in the units Discord shows next to attachments.
pub fn format_size(bytes: u64) -> String {
	const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
	if bytes < 1024 {
		return format!("{bytes} bytes");
	}
	let mut value = bytes as f64 / 1024.0;
	let mut unit = 0;
	while value >= 1024.0 && unit + 1 < UNITS.len() {
		value /= 1024.0;
		unit += 1;
	}
	if value >= 100.0 {
		format!("{value:.0} {}", UNITS[unit])
	} else {
		format!("{value:.2} {}", UNITS[unit])
	}
}

/// Discord floats the action pill over the pending card's top edge; reserve that overhang.
const PENDING_OVERHANG: f32 = 10.0;

/// Allocates one upload-tray card and paints its background; returns the card and preview area.
fn pending_card_frame(ui: &mut egui::Ui) -> (Rect, Rect) {
	const WIDTH: f32 = 176.0;
	const HEIGHT: f32 = 168.0;
	let colors = design::palette(ui);
	let (allocated, _) = ui.allocate_exact_size(
		egui::vec2(WIDTH + 12.0, HEIGHT + PENDING_OVERHANG),
		Sense::hover(),
	);
	let card = Rect::from_min_size(
		allocated.left_bottom() - egui::vec2(0.0, HEIGHT),
		egui::vec2(WIDTH, HEIGHT),
	);
	ui.painter().rect(
		card,
		8,
		colors.sidebar,
		Stroke::new(1.0, colors.border),
		StrokeKind::Inside,
	);
	let preview_rect =
		Rect::from_min_size(card.min + egui::vec2(8.0, 8.0), egui::vec2(160.0, 108.0));
	ui.painter().rect_filled(preview_rect, 4, colors.base);
	(card, preview_rect)
}

/// Placeholder card for a selected file that is still being inspected; it becomes a
/// [`pending_card`] once ready, and sending waits until then.
pub fn loading_card(ui: &mut egui::Ui) {
	let colors = design::palette(ui);
	let (_, preview_rect) = pending_card_frame(ui);
	ui.put(
		Rect::from_center_size(preview_rect.center(), egui::Vec2::splat(28.0)),
		egui::Spinner::new().size(28.0).color(colors.muted),
	);
	ui.put(
		Rect::from_min_size(
			preview_rect.left_bottom() + egui::vec2(0.0, 6.0),
			egui::vec2(preview_rect.width(), 18.0),
		),
		egui::Label::new(
			design::semibold(
				ui,
				crate::i18n::translate("attachments-loading-card-preparing"),
				13.0,
			)
			.color(colors.muted),
		)
		.truncate()
		.selectable(false),
	);
}

/// What one staged attachment card asks of the composer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingAction {
	None,
	/// Show the staged image at full size.
	Preview,
	/// Drop the file from the message.
	Remove,
	ToggleSpoiler,
}

pub(crate) fn spoiler_toggle(ui: &mut egui::Ui, size: f32, spoiler: bool) -> egui::Response {
	icons::toggle(
		ui,
		Icon::EyeSlash,
		size,
		spoiler,
		if spoiler {
			"attachments-remove-spoiler"
		} else {
			"attachments-mark-spoiler"
		},
	)
}

pub(crate) fn spoiler_cover(ui: &egui::Ui, rect: Rect) {
	let colors = design::palette(ui);
	ui.painter().rect_filled(rect, 6, colors.base);
	ui.painter().text(
		rect.center(),
		egui::Align2::CENTER_CENTER,
		crate::i18n::translate("attachments-spoiler-label"),
		egui::FontId::new(12.0, design::semibold_family(ui.ctx())),
		colors.text,
	);
}

/// Paints the classic Discord-style dark scrim and centered "SPOILER" pill over blurred media.
pub(crate) fn paint_spoiler_overlay(ui: &egui::Ui, rect: Rect, radius: u8, hovered: bool) {
	let scrim = if hovered {
		egui::Color32::from_black_alpha(64)
	} else {
		egui::Color32::from_black_alpha(96)
	};
	let painter = ui.painter().with_clip_rect(rect);
	painter.rect_filled(rect, radius, scrim);

	let label = crate::i18n::translate("attachments-spoiler-label").to_uppercase();
	let font = egui::FontId::new(12.5, design::semibold_family(ui.ctx()));
	let galley = painter.layout_no_wrap(label, font, egui::Color32::WHITE);
	let pad = egui::vec2(14.0, 6.0);
	let pill_size = (galley.size() + pad * 2.0).min(rect.size());
	let pill_rect = Rect::from_center_size(rect.center(), pill_size);
	let pill_fill = if hovered {
		egui::Color32::from_black_alpha(220)
	} else {
		egui::Color32::from_black_alpha(185)
	};
	painter.rect_filled(pill_rect, pill_size.y * 0.5, pill_fill);
	painter.galley(
		pill_rect.center() - galley.size() * 0.5,
		galley,
		egui::Color32::WHITE,
	);
}

/// Card for a file that will be uploaded with the next message.
pub fn pending_card(
	ui: &mut egui::Ui,
	filename: &str,
	bytes: u64,
	preview: Option<&egui::TextureHandle>,
	editable: bool,
	spoiler: bool,
) -> PendingAction {
	let colors = design::palette(ui);
	let kind = file_kind(filename, None);
	let (card, preview_rect) = pending_card_frame(ui);
	let mut action = PendingAction::None;
	match (spoiler, preview) {
		(true, _) => spoiler_cover(ui, preview_rect),
		(false, Some(texture)) => {
			let size = texture.resolution_vec2();
			let scale = (preview_rect.width() / size.x)
				.min(preview_rect.height() / size.y)
				.clamp(f32::EPSILON, 1.0);
			let fitted = Rect::from_center_size(preview_rect.center(), size * scale);
			ui.put(
				fitted,
				egui::Image::from_texture(texture)
					.fit_to_exact_size(fitted.size())
					.corner_radius(4),
			);
			// The official client opens the whole image from its thumbnail in the tray; the pointer
			// cursor is what says the thumbnail is clickable.
			let response = ui
				.interact(
					fitted,
					ui.scope_id().with("pending-preview"),
					Sense::click(),
				)
				.on_hover_cursor(egui::CursorIcon::PointingHand);
			response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, filename));
			if response.clicked() {
				action = PendingAction::Preview;
			}
		}
		(false, None) => {
			icons::paint(
				ui.painter(),
				kind.icon(),
				Rect::from_center_size(preview_rect.center(), egui::Vec2::splat(56.0)),
				kind.tint(&colors),
			);
		}
	}
	let name = Rect::from_min_size(
		preview_rect.left_bottom() + egui::vec2(0.0, 6.0),
		egui::vec2(preview_rect.width(), 18.0),
	);
	ui.put(
		name,
		egui::Label::new(design::semibold(ui, filename, 13.0).color(colors.text_strong))
			.truncate()
			.selectable(false),
	)
	.on_hover_text(filename);
	let size = Rect::from_min_size(name.left_bottom(), egui::vec2(name.width(), 16.0));
	ui.put(
		size,
		egui::Label::new(
			RichText::new(format_size(bytes))
				.size(12.0)
				.color(colors.muted),
		)
		.truncate()
		.selectable(false),
	);
	let pill = Rect::from_min_size(
		egui::pos2(card.right() - 60.0, card.top() - PENDING_OVERHANG),
		egui::vec2(68.0, 36.0),
	);
	ui.painter().rect(
		pill,
		6,
		colors.raised,
		Stroke::new(1.0, colors.border),
		StrokeKind::Inside,
	);
	ui.scope_builder(
		egui::UiBuilder::new()
			.max_rect(pill.shrink(2.0))
			.layout(egui::Layout::left_to_right(egui::Align::Center)),
		|ui| {
			ui.spacing_mut().item_spacing.x = 0.0;
			ui.add_enabled_ui(editable, |ui| {
				if spoiler_toggle(ui, 32.0, spoiler).clicked() {
					action = PendingAction::ToggleSpoiler;
				}
				if icons::button(
					ui,
					Icon::Trash,
					32.0,
					"attachments-pending-card-remove-attachment",
				)
				.clicked()
				{
					action = PendingAction::Remove;
				}
			});
		},
	);
	action
}

/// Full-size look at one staged image, before it is sent. Returns `true` to close: Escape, the
/// close control, or a click outside the picture. `image` is the tray thumbnail until the
/// full-size decode of the file arrives; `failed` says that decode will not arrive.
pub fn pending_viewer(
	ctx: &egui::Context,
	name: &str,
	image: Option<&egui::TextureHandle>,
	failed: bool,
	loading: bool,
) -> bool {
	let size = ctx.content_rect().size().max(egui::vec2(1.0, 1.0));
	let mut close = false;
	let overlap = egui::Modal::new(egui::Id::unique("attachment-pending-viewer"))
		.backdrop_color(Color32::from_black_alpha(236))
		.frame(egui::Frame::NONE)
		.show(ctx, |ui| {
			ui.set_min_size(size);
			ui.set_max_size(size);
			*ui.visuals_mut() = egui::Visuals::dark();
			ui.visuals_mut().override_text_color = Some(Color32::WHITE);
			let (full, backdrop) = ui.allocate_exact_size(size, Sense::click());
			const TOP: f32 = 56.0;
			let stage = Rect::from_min_max(
				full.min + egui::vec2(24.0, TOP),
				full.max - egui::vec2(24.0, 24.0),
			)
			.intersect(full);
			if stage.is_positive()
				&& let Some(texture) = image
			{
				let pixels = texture.resolution_vec2().max(egui::vec2(1.0, 1.0));
				let scale = (stage.width() / pixels.x).min(stage.height() / pixels.y);
				let fitted = Rect::from_center_size(stage.center(), pixels * scale.max(0.01));
				ui.put(
					fitted,
					egui::Image::from_texture(texture).fit_to_exact_size(fitted.size()),
				);
				// The picture is not the backdrop: clicking it must not dismiss the viewer.
				ui.interact(
					fitted,
					ui.scope_id().with("attachment-pending-picture"),
					Sense::click(),
				);
			}
			let bar = Rect::from_min_size(full.min, egui::vec2(full.width(), TOP));
			ui.put(
				Rect::from_min_max(
					bar.min + egui::vec2(24.0, 0.0),
					egui::pos2(bar.right() - 72.0, bar.bottom()),
				),
				egui::Label::new(
					egui::RichText::new(name)
						.size(14.0)
						.color(Color32::from_gray(230)),
				)
				.truncate()
				.selectable(false),
			);
			if failed || loading {
				// Otherwise the thumbnail passes for the full image.
				ui.put(
					Rect::from_min_max(
						egui::pos2(full.left() + 24.0, full.bottom() - 24.0),
						full.right_bottom() - egui::vec2(24.0, 0.0),
					),
					egui::Label::new(
						egui::RichText::new(crate::i18n::translate(if failed {
							"attachments-pending-viewer-full-size-unavailable"
						} else {
							"attachments-pending-viewer-loading"
						}))
						.size(13.0)
						.color(Color32::from_gray(200)),
					)
					.truncate()
					.selectable(false),
				);
			}
			let mut close_clicked = false;
			ui.scope_builder(
				egui::UiBuilder::new()
					.max_rect(bar.shrink2(egui::vec2(16.0, 8.0)))
					.layout(egui::Layout::right_to_left(egui::Align::Center)),
				|ui| {
					close_clicked = glass_button(
						ui,
						Icon::Close,
						40.0,
						&crate::i18n::translate("attachments-pending-viewer-close"),
					)
					.clicked();
				},
			);
			if close_clicked || backdrop.clicked() {
				close = true;
			}
		});
	close || overlap.should_close()
}

/// Discord-style row for a received file without an inline preview.
#[allow(clippy::too_many_arguments)]
fn file_card(
	ui: &mut egui::Ui,
	message: &Message,
	attachment: &Attachment,
	download: &mut DownloadUi,
	demo: bool,
	surface: &mut crate::select::Surface,
	card_surface: design::MessageCardSurface,
	mut extension: Option<&mut MediaExtension<'_>>,
) {
	let colors = design::palette(ui);
	let kind = file_kind(&attachment.filename, attachment.content_type.as_deref());
	let card = egui::Frame::new()
		.fill(card_surface.fill(ui, colors.raised))
		.stroke(Stroke::new(1.0, colors.border))
		.corner_radius(8)
		.inner_margin(egui::Margin::symmetric(12, 10))
		.show(ui, |ui| {
			ui.set_width(ui.available_width().min(432.0));
			ui.horizontal(|ui| {
				ui.spacing_mut().item_spacing.x = 10.0;
				icons::inline(ui, kind.icon(), 32.0, kind.tint(&colors));
				ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
					ui.spacing_mut().item_spacing.x = 6.0;
					// Keep the top-right star from intercepting the download button.
					if extension
						.as_ref()
						.is_some_and(|ext| !ext.actions.is_empty())
					{
						ui.add_space(30.0);
					}
					let download = download_button(ui, attachment, download, demo);
					ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
						ui.vertical(|ui| {
							ui.spacing_mut().item_spacing.y = 0.0;
							let (pos, galley, response) = egui::Label::new(
								design::medium(ui, &attachment.filename, 14.0).color(colors.link),
							)
							.truncate()
							.selectable(false)
							.layout_in_ui(ui);
							response.clone().on_hover_text(&attachment.filename);
							surface.run(ui, &response, pos, galley, Vec::new());
							if attachment.size > 0 {
								ui.add(
									egui::Label::new(
										RichText::new(format_size(attachment.size))
											.size(12.0)
											.color(colors.muted),
									)
									.selectable(false),
								);
							}
						});
					});
					surface.keep(&download);
				});
			});
		});
	if let Some(extension) = extension.as_mut()
		&& let Some(star) = extension.attachment_star(ui, &card.response, message, attachment)
	{
		surface.keep(&star);
	}
}

#[allow(clippy::too_many_arguments)]
pub fn show(
	ui: &mut egui::Ui,
	message: &Message,
	images: &mut Avatars,
	viewing: &mut Option<(Id, Id)>,
	opening: &mut Option<String>,
	download: &mut DownloadUi,
	audio: &mut crate::audio::AudioUi,
	video: &mut crate::video::VideoUi,
	demo: bool,
	surface: &mut crate::select::Surface,
	card_surface: design::MessageCardSurface,
) {
	show_subset(
		ui,
		message,
		&message.attachments,
		images,
		viewing,
		opening,
		download,
		audio,
		video,
		demo,
		surface,
		card_surface,
		None,
		None,
	);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn show_subset(
	ui: &mut egui::Ui,
	message: &Message,
	attachments: &[Attachment],
	images: &mut Avatars,
	viewing: &mut Option<(Id, Id)>,
	opening: &mut Option<String>,
	download: &mut DownloadUi,
	audio: &mut crate::audio::AudioUi,
	video: &mut crate::video::VideoUi,
	demo: bool,
	surface: &mut crate::select::Surface,
	card_surface: design::MessageCardSurface,
	mut spoiler_reveals: Option<&mut Vec<Id>>,
	mut extension: Option<&mut MediaExtension<'_>>,
) {
	for group in attachments.chunk_by(|a, b| a.is_image() == b.is_image()) {
		if group[0].is_image() {
			let (columns, size) = image_layout(group.len(), ui.available_width());
			ui.scope(|ui| {
				ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
				for row in group.chunks(columns) {
					ui.horizontal_top(|ui| {
						for attachment in row {
							ui.push_id(("attachment", attachment.id), |ui| {
								let concealed =
									spoiler_reveals.as_deref().is_some_and(|revealed| {
										crate::embeds::attachment_spoiler(attachment)
											&& !revealed.contains(&attachment.id)
									});
								if concealed {
									let response = images.show_spoiler_media(
										ui,
										&attachment.media,
										artwork_size(attachment, size),
										demo,
										if columns == 3 {
											Surface::Banner
										} else {
											Surface::Inline
										},
									);
									surface.keep(&response);
									if response.clicked()
										&& let Some(revealed) = spoiler_reveals.as_deref_mut()
										&& !revealed.contains(&attachment.id)
										&& revealed.len() < model::MAX_ATTACHMENTS
									{
										revealed.push(attachment.id);
									}
									return;
								}
								let image = images
									.show_media(
										ui,
										&attachment.media,
										artwork_size(attachment, size),
										demo,
										if columns == 3 {
											Surface::Banner
										} else {
											Surface::Inline
										},
									)
									.response;
								let response =
									ui.interact(image.rect, image.id.with("media"), Sense::click());
								response.widget_info(|| {
									egui::WidgetInfo::labeled(
										egui::Role::Button,
										ui.is_enabled(),
										format!("View image {}", attachment.filename),
									)
								});
								media_context_menu(&response, attachment, download, opening, demo);
								let plugin_star = extension.as_mut().and_then(|extension| {
									extension.attachment_star(ui, &response, message, attachment)
								});
								// A GIF is one by name, but a webp attachment may be a still: only its
								// decoded frames say, so the media library answers for those.
								let name = attachment.filename.to_ascii_lowercase();
								let mime = attachment
									.content_type
									.as_deref()
									.map(|mime| mime.split(';').next().unwrap_or(mime).trim());
								let is_gif = name.ends_with(".gif")
									|| mime
										.is_some_and(|mime| mime.eq_ignore_ascii_case("image/gif"));
								let is_webp = name.ends_with(".webp")
									|| mime.is_some_and(|mime| {
										mime.eq_ignore_ascii_case("image/webp")
									});
								let animated =
									is_gif || (is_webp && images.media_animates(&attachment.media));
								let gif =
									crate::embeds::gif_for_media(&attachment.media, None, animated);
								let star = gif.map(|gif| {
									let favorite = download.gif_favorites.contains(&gif.url);
									let star = crate::embeds::favorite_star(
										ui,
										&response,
										favorite,
										images.gifs_playing(ui.ctx()),
									);
									if star.clicked() {
										download.gif_favorite_request = Some(gif);
									}
									star
								});
								surface.keep(&response);
								if !plugin_star
									.as_ref()
									.is_some_and(|star| star.hovered() || star.clicked())
									&& !star
										.as_ref()
										.is_some_and(|star| star.hovered() || star.clicked())
									&& response
										.on_hover_text(
											attachment
												.description
												.as_deref()
												.unwrap_or("Enlarge image"),
										)
										.clicked()
								{
									*viewing = Some((message.id, attachment.id));
								}
							});
						}
					});
				}
			});
		} else {
			for attachment in group {
				ui.push_id(("attachment", attachment.id), |ui| {
					if attachment.is_video() {
						let concealed = spoiler_reveals.as_deref().is_some_and(|revealed| {
							crate::embeds::attachment_spoiler(attachment)
								&& !revealed.contains(&attachment.id)
						});
						if concealed {
							let response = video.show_spoiler(ui, attachment);
							surface.keep(&response);
							if response.clicked()
								&& let Some(revealed) = spoiler_reveals.as_deref_mut()
								&& !revealed.contains(&attachment.id)
								&& revealed.len() < model::MAX_ATTACHMENTS
							{
								revealed.push(attachment.id);
							}
						} else {
							let response = video.show(
								ui,
								message,
								attachment,
								crate::video::VideoOrigin::Attachment,
								download,
								opening,
								demo,
								extension
									.as_ref()
									.is_some_and(|ext| !ext.actions.is_empty()),
							);
							surface.keep(&response);
							media_context_menu(&response, attachment, download, opening, demo);
							if let Some(extension) = extension.as_mut() {
								extension.attachment_star(ui, &response, message, attachment);
							}
						}
					} else if attachment.is_audio() {
						let response = audio.show(
							ui,
							message,
							attachment,
							crate::audio::AudioOrigin::Attachment,
							extension
								.as_ref()
								.is_some_and(|ext| !ext.actions.is_empty()),
						);
						surface.keep(&response);
						if let Some(extension) = extension.as_mut() {
							extension.attachment_star(ui, &response, message, attachment);
						}
						if attachment.is_voice_message() {
							response.context_menu(|ui| {
								download_button(ui, attachment, download, demo);
								open_original(ui, attachment, opening);
							});
						} else {
							ui.horizontal_wrapped(|ui| {
								let download = download_button(ui, attachment, download, demo);
								let open = open_original(ui, attachment, opening);
								if let Some(open) = &open {
									surface.keep(open);
								}
								surface.keep(&download);
							});
						}
					} else {
						file_card(
							ui,
							message,
							attachment,
							download,
							demo,
							surface,
							card_surface,
							extension.as_deref_mut(),
						);
					}
					ui.add_space(6.0);
				});
			}
		}
	}
}
// Shared with height estimation so compact artwork does not leave a gallery-sized gap.
pub(crate) fn artwork_edge(filename: &str) -> Option<f32> {
	let (stem, extension) = filename.rsplit_once('.')?;
	if !matches!(extension, "png" | "gif") {
		return None;
	}
	let (id, edge) = if let Some(id) = stem.strip_prefix("emoji-") {
		(id, 48.0_f32)
	} else {
		(stem.strip_prefix("sticker-")?, 160.0_f32)
	};
	(!id.is_empty()
		&& id.bytes().all(|b| b.is_ascii_digit())
		&& id.parse::<Id>().is_ok_and(|id| id.0 != 0))
	.then_some(edge)
}

fn artwork_size(attachment: &Attachment, gallery: egui::Vec2) -> egui::Vec2 {
	let Some(edge) = artwork_edge(&attachment.filename) else {
		return gallery;
	};
	egui::Vec2::splat(edge.min(gallery.x).min(gallery.y))
}

pub(crate) fn image_layout(count: usize, width: f32) -> (usize, egui::Vec2) {
	let columns = if count >= 5 && width >= 420.0 {
		3
	} else if count > 1 && width >= 280.0 {
		2
	} else {
		1
	};
	let width = ((width.min(crate::avatars::media::MEDIA_MAX_WIDTH) - (columns - 1) as f32 * 6.0)
		/ columns as f32)
		.max(1.0);
	(
		columns,
		egui::vec2(
			width,
			if columns == 3 {
				width
			} else if count > 1 {
				180.0
			} else {
				crate::avatars::media::MEDIA_MAX_HEIGHT
			},
		),
	)
}

fn open_original(
	ui: &mut egui::Ui,
	attachment: &Attachment,
	opening: &mut Option<String>,
) -> Option<egui::Response> {
	let target = attachment.media.url.as_deref().and_then(external_url)?;
	let response = ui.small_button(crate::i18n::translate(
		"attachments-open-original-open-original",
	));
	if response.clicked() {
		*opening = Some(target);
	}
	Some(response)
}
#[derive(Default)]
pub struct DownloadUi {
	pub(crate) gif_favorites: Vec<String>,
	pub(crate) gif_favorites_revision: u64,
	pub(crate) gif_favorite_request: Option<model::Gif>,
	pub request: Option<Attachment>,
	pub copy_request: Option<Attachment>,
	pub embed_request: Option<(model::EmbedMedia, bool)>,
	pub(crate) embed_view_request: Option<(Id, model::EmbedMedia)>,
	pub cancel_requested: bool,
	pub dismiss_requested: bool,
	pub active: bool,
	pub status: String,
}
pub(super) fn media_context_menu(
	response: &egui::Response,
	attachment: &Attachment,
	download: &mut DownloadUi,
	opening: &mut Option<String>,
	demo: bool,
) {
	if let Some(copy) = media_menu(
		response,
		attachment.is_video(),
		attachment.media.url.as_deref(),
		download,
		opening,
		demo,
	) {
		if copy {
			download.copy_request = Some(attachment.clone());
		} else {
			download.request = Some(attachment.clone());
		}
	}
}
pub(crate) fn embed_context_menu(
	response: &egui::Response,
	media: &model::EmbedMedia,
	download: &mut DownloadUi,
	demo: bool,
) {
	if let Some(copy) = media_menu(
		response,
		false,
		media.url.as_deref().or(media.proxy_url.as_deref()),
		download,
		&mut None,
		demo,
	) {
		download.embed_request = Some((media.clone(), copy));
	}
}
fn media_menu(
	response: &egui::Response,
	video: bool,
	url: Option<&str>,
	download: &DownloadUi,
	opening: &mut Option<String>,
	demo: bool,
) -> Option<bool> {
	if !video && response.has_focus() {
		response.ctx.layer_painter(response.layer_id).rect_stroke(
			response.rect,
			5,
			Stroke::new(2.0, design::palette_for(&response.ctx).accent),
			StrokeKind::Inside,
		);
	}
	let mut popup = crate::user_menu::popup(response, response.id.with("media-menu"));
	// Drag-only video sliders do not set secondary_clicked, but still belong to the media.
	if response.contains_pointer() && response.ctx.input(|i| i.pointer.secondary_clicked()) {
		popup = popup
			.open_memory(Some(egui::SetOpenCommand::Bool(true)))
			.at_pointer_fixed();
	}
	let mut action = None;
	popup.show(|ui| {
		let idle = !demo && !download.busy();
		let actions = if video {
			[
				(
					true,
					crate::i18n::translate("attachments-media-menu-copy-video"),
				),
				(
					false,
					crate::i18n::translate("attachments-media-menu-save-video-as"),
				),
			]
		} else {
			[
				(
					true,
					crate::i18n::translate("attachments-media-menu-copy-image"),
				),
				(
					false,
					crate::i18n::translate("attachments-media-menu-save-image-as"),
				),
			]
		};
		for (copy, label) in actions {
			if ui
				.add_enabled(idle, egui::Button::new(label))
				.on_disabled_hover_text(crate::i18n::translate_if_key(
					&(if demo {
						crate::i18n::translate(
							"attachments-media-menu-unavailable-for-synthetic-attachments",
						)
					} else {
						crate::i18n::translate(
							"attachments-media-menu-a-media-transfer-is-already-active",
						)
					}),
				))
				.clicked()
			{
				action = Some(copy);
				ui.close();
			}
		}
		if let Some(url) = url.and_then(external_url) {
			if video
				&& ui
					.button(crate::i18n::translate(
						"attachments-media-menu-open-original",
					))
					.clicked()
			{
				*opening = Some(url.clone());
				ui.close();
			}
			if ui
				.button(crate::i18n::translate("attachments-media-menu-copy-link"))
				.clicked()
			{
				ui.ctx().copy_text(url.clone());
				ui.close();
			}
			if !video
				&& crate::interface_tweaks::on(
					ui.ctx(),
					extensions::InterfaceTweak::ReverseImageSearch,
				) {
				ui.menu_button(
					crate::i18n::translate("attachments-search-image-with"),
					|ui| {
						for (name, search) in IMAGE_SEARCH {
							if ui.button(*name).clicked() {
								ui.ctx().open_url(egui::OpenUrl::new_tab(format!(
									"{search}{}",
									query_component(&url)
								)));
								ui.close();
							}
						}
					},
				);
			}
		}
	});
	action
}

/// Reverse image search sites for the `reverse_image_search` tweak: a name and the search
/// address the image's percent-encoded public link is appended to.
const IMAGE_SEARCH: &[(&str, &str)] = &[
	("Google Lens", "https://lens.google.com/uploadbyurl?url="),
	(
		"Bing",
		"https://www.bing.com/images/search?view=detailv2&iss=sbi&q=imgurl:",
	),
	(
		"Yandex",
		"https://yandex.com/images/search?rpt=imageview&url=",
	),
	("TinEye", "https://tineye.com/search?url="),
	("SauceNAO", "https://saucenao.com/search.php?url="),
];

/// `value` percent-encoded for a query string: everything but RFC 3986 unreserved bytes.
fn query_component(value: &str) -> String {
	let mut encoded = String::with_capacity(value.len() * 3);
	for byte in value.bytes() {
		if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
			encoded.push(char::from(byte));
		} else {
			encoded.push_str(&format!("%{byte:02X}"));
		}
	}
	encoded
}
impl DownloadUi {
	pub(crate) fn view_embed(&mut self, message: Id, media: &model::EmbedMedia) {
		if media.valid() && media.bytes() <= 8 * 1024 {
			self.embed_view_request = Some((message, media.clone()));
		}
	}
	pub(crate) fn busy(&self) -> bool {
		self.active
			|| self.request.is_some()
			|| self.copy_request.is_some()
			|| self.embed_request.is_some()
	}
	pub fn show_status(&mut self, ui: &mut egui::Ui) {
		if !self.status.is_empty() {
			ui.horizontal_wrapped(|ui| {
				ui.small(&self.status);
				if self.active
					&& ui
						.small_button(crate::i18n::translate(
							"attachments-show-status-cancel-download",
						))
						.clicked()
				{
					self.cancel_requested = true;
				}
				if !self.active
					&& ui
						.small_button(crate::i18n::translate("attachments-show-status-dismiss"))
						.clicked()
				{
					self.dismiss_requested = true;
				}
			});
		}
	}
}
fn download_button(
	ui: &mut egui::Ui,
	attachment: &Attachment,
	download: &mut DownloadUi,
	demo: bool,
) -> egui::Response {
	let response = ui
		.add_enabled(
			!demo && !download.busy(),
			egui::Button::new(crate::i18n::translate(
				"attachments-download-button-download",
			)),
		)
		.on_hover_text(crate::i18n::translate(
			"attachments-download-button-choose-where-to-save-this-file-up-to-1-gib",
		))
		.on_disabled_hover_text(crate::i18n::translate_if_key(if demo {
			"attachments-download-button-downloads-are-disabled-for-synthetic-attachments"
		} else {
			"attachments-download-button-a-download-is-already-active"
		}));
	if response.clicked() {
		download.request = Some(attachment.clone());
	}
	response
}
/// Resolve against the current message every frame: deleted or hidden media cannot linger.
fn gallery_step(attachments: &[Attachment], current: Id, previous: bool) -> Option<Id> {
	let images: Vec<_> = attachments.iter().filter(|a| a.is_image()).collect();
	let index = images.iter().position(|a| a.id == current)?;
	let index = if previous {
		(index + images.len() - 1) % images.len()
	} else {
		(index + 1) % images.len()
	};
	Some(images[index].id)
}

/// Translucent round control floating over the viewer backdrop; always light-on-dark.
pub(crate) fn glass_button(
	ui: &mut egui::Ui,
	icon: Icon,
	diameter: f32,
	label: &str,
) -> egui::Response {
	let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(diameter), Sense::click());
	let enabled = ui.is_enabled();
	let hot = enabled && (response.hovered() || response.has_focus());
	ui.painter().circle_filled(
		rect.center(),
		diameter / 2.0,
		if hot {
			Color32::from_white_alpha(40)
		} else {
			Color32::from_black_alpha(150)
		},
	);
	icons::paint(
		ui.painter(),
		icon,
		Rect::from_center_size(rect.center(), egui::Vec2::splat(diameter * 0.5)),
		if !enabled {
			Color32::from_gray(120)
		} else if hot {
			Color32::WHITE
		} else {
			Color32::from_gray(220)
		},
	);
	response.on_hover_text(label)
}

/// The media viewer's look for an image already decoded in memory, such as an extension's
/// catalog preview: the dimmed full-window stage, the image fitted to it, a caption and the
/// close control. Returns `false` once Close, Escape or a click beside the image dismisses it.
pub(crate) fn texture_viewer(
	ctx: &egui::Context,
	texture: &egui::TextureHandle,
	title: &str,
	detail: &str,
) -> bool {
	let size = ctx.content_rect().size().max(egui::vec2(1.0, 1.0));
	let modal = egui::Id::unique("texture-viewer");
	let mut close = false;
	let overlay = egui::Modal::new(modal)
		.area(egui::Modal::default_area(modal).anchor(egui::Align2::LEFT_TOP, egui::Vec2::ZERO))
		.backdrop_color(Color32::from_black_alpha(236))
		.frame(egui::Frame::NONE)
		.show(ctx, |ui| {
			ui.set_min_size(size);
			ui.set_max_size(size);
			*ui.visuals_mut() = egui::Visuals::dark();
			let (full, backdrop) = ui.allocate_exact_size(size, Sense::click());
			const TOP: f32 = 56.0;
			let stage = Rect::from_min_max(
				full.min + egui::vec2(24.0, TOP),
				full.max - egui::vec2(24.0, 60.0),
			)
			.intersect(full);
			let source = texture.resolution_vec2().max(egui::vec2(1.0, 1.0));
			let scale = (stage.width() / source.x)
				.min(stage.height() / source.y)
				.max(0.0);
			let shown = Rect::from_center_size(stage.center(), source * scale);
			let image = ui.interact(shown, modal.with("image"), Sense::click());
			egui::Image::new(texture)
				.corner_radius(4)
				.paint_at(ui, shown);
			image.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, title));
			let caption = ui.painter().layout_no_wrap(
				format!("{title}  ·  {detail}"),
				egui::FontId::proportional(13.0),
				Color32::from_gray(210),
			);
			ui.painter().galley(
				egui::pos2(
					full.center().x - caption.size().x / 2.0,
					full.max.y - 30.0 - caption.size().y / 2.0,
				),
				caption,
				Color32::from_gray(210),
			);
			let bar = Rect::from_min_size(full.min, egui::vec2(full.width(), TOP));
			ui.scope_builder(
				egui::UiBuilder::new()
					.max_rect(bar.shrink2(egui::vec2(16.0, 8.0)))
					.layout(egui::Layout::right_to_left(egui::Align::Center)),
				|ui| {
					let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(40.0), Sense::hover());
					toolbar_surface(ui, rect);
					close = ui
						.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink(4.0)), |ui| {
							toolbar_button(ui, Icon::Close, "Close (Esc)")
						})
						.inner
						.clicked();
				},
			);
			backdrop.clicked() && !image.clicked()
		});
	!(close || overlay.inner || overlay.should_close())
}

/// Dark rounded surface behind the viewer's toolbar group and its separate close control.
fn toolbar_surface(ui: &egui::Ui, rect: Rect) {
	ui.painter().rect(
		rect,
		8,
		Color32::from_rgba_unmultiplied(17, 18, 20, 235),
		Stroke::new(1.0, Color32::from_white_alpha(18)),
		StrokeKind::Inside,
	);
}

fn toolbar_button(ui: &mut egui::Ui, icon: Icon, label: &str) -> egui::Response {
	let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(32.0), Sense::click());
	let enabled = ui.is_enabled();
	let hot = enabled && (response.hovered() || response.has_focus());
	if hot {
		ui.painter()
			.rect_filled(rect, 6, Color32::from_white_alpha(20));
	}
	icons::paint(
		ui.painter(),
		icon,
		Rect::from_center_size(rect.center(), egui::Vec2::splat(20.0)),
		if !enabled {
			Color32::from_gray(110)
		} else if hot {
			Color32::WHITE
		} else {
			Color32::from_gray(200)
		},
	);
	response.on_hover_text(label)
}

fn toolbar_menu_item(ui: &mut egui::Ui, icon: Icon, key: &str) -> egui::Response {
	ui.add(
		egui::Button::new((
			icons::atom(icon, 18.0, Color32::from_gray(220)),
			crate::i18n::translate(key),
		))
		.frame_when_inactive(false)
		.min_size(egui::vec2(ui.available_width(), 32.0)),
	)
}

fn quality_pill(ui: &egui::Ui, stage: Rect, quality: Quality) {
	let id = egui::Id::unique("attachment-viewer-quality");
	let state = match quality {
		Quality::Full => None,
		Quality::Upgrading => Some(("Loading full quality", true)),
		Quality::Placeholder { failed: false } => Some(("Loading image", true)),
		Quality::Placeholder { failed: true } | Quality::Degraded => {
			Some(("Full quality unavailable", false))
		}
	};
	let opacity = ui.ctx().animate_bool_with_time(id, state.is_some(), 0.15);
	match state {
		Some(state) => ui.data_mut(|data| {
			data.insert_temp(id, state);
		}),
		None if opacity == 0.0 => return,
		None => {}
	}
	let (text, loading) = ui
		.data(|data| data.get_temp::<(&'static str, bool)>(id))
		.unwrap_or(("Loading full quality", false));
	let painter = ui.painter();
	let galley = painter.layout_no_wrap(
		text.into(),
		egui::FontId::proportional(13.0),
		Color32::from_gray(230).gamma_multiply(opacity),
	);
	let size = galley.size() + egui::vec2(28.0, 14.0);
	let pill = Rect::from_center_size(
		egui::pos2(stage.center().x, stage.bottom() - 16.0 - size.y / 2.0),
		size,
	);
	painter.rect_filled(
		pill,
		size.y / 2.0,
		Color32::from_black_alpha(150).gamma_multiply(opacity),
	);
	painter.galley(
		pill.center() - galley.size() / 2.0,
		galley,
		Color32::from_gray(230),
	);
	if loading {
		let track = Rect::from_min_max(
			egui::pos2(pill.left() + size.y / 2.0, pill.bottom() - 3.0),
			egui::pos2(pill.right() - size.y / 2.0, pill.bottom() - 1.0),
		);
		let sweep = track.width() * 0.3;
		let phase = (ui.input(|input| input.time) % 1.2 / 1.2) as f32;
		let left = track.left() - sweep + (track.width() + sweep) * phase;
		let bar = Rect::from_min_max(
			egui::pos2(left.max(track.left()), track.top()),
			egui::pos2((left + sweep).min(track.right()), track.bottom()),
		);
		if bar.is_positive() {
			painter.rect_filled(
				bar,
				1,
				Color32::from_white_alpha(160).gamma_multiply(opacity),
			);
		}
		ui.ctx()
			.request_repaint_after(std::time::Duration::from_millis(33));
	}
}

const VIEWER_CLICK_ZOOM: f32 = 2.0;
const VIEWER_MAX_ZOOM: f32 = 8.0;
const VIEWER_POINT_LIMIT: f32 = 4096.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Floor {
	Fit,
	Thumbnail(Thumbnail),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thumbnail {
	pub longest_side_points: f32,
	pub grid: PixelGrid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelGrid {
	Declared,
	Decoded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
	Rest,
	Fit,
	Pixels,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Zoom {
	At(Stop),
	Free(f32),
}

fn viewer_ceiling(longest: f32, one_to_one: Option<f32>, include_one_to_one: bool) -> f32 {
	let limit = VIEWER_POINT_LIMIT / longest;
	let capped = limit.clamp(1.0, VIEWER_MAX_ZOOM);
	match one_to_one {
		Some(scale) if include_one_to_one => capped.max(scale).clamp(1.0, limit.max(1.0)),
		_ => capped,
	}
}

struct Framing {
	fitted: egui::Vec2,
	rest: f32,
	pixels: Option<f32>,
	ceiling: f32,
	pixels_on_click: bool,
}

impl Framing {
	fn new(
		stage: egui::Vec2,
		dimensions: Option<[u32; 2]>,
		declared: bool,
		pixel_edge: Option<f32>,
		floor: Floor,
		pixels_per_point: f32,
	) -> Self {
		let original = dimensions.map_or(egui::vec2(320.0, 180.0), |[width, height]| {
			egui::vec2(width as f32, height as f32)
		});
		let cap = if declared && matches!(floor, Floor::Fit) {
			1.0
		} else {
			f32::INFINITY
		};
		let fitted = (original * (stage.x / original.x).min(stage.y / original.y).min(cap))
			.max(egui::vec2(1.0, 1.0));
		let longest = fitted.max_elem();
		let rest = match floor {
			Floor::Fit => 1.0,
			Floor::Thumbnail(thumb) => {
				let points = if thumb.longest_side_points.is_finite() {
					thumb.longest_side_points.max(1.0)
				} else {
					1.0
				};
				(points / longest).min(1.0)
			}
		};
		let floor_scale = rest.min(1.0);
		let edge = match floor {
			Floor::Thumbnail(Thumbnail {
				grid: PixelGrid::Declared,
				..
			}) if declared => dimensions.map(|[width, height]| width.max(height) as f32),
			Floor::Thumbnail(Thumbnail {
				grid: PixelGrid::Decoded,
				..
			}) => pixel_edge,
			Floor::Fit | Floor::Thumbnail(_) => None,
		};
		let raw = edge
			.filter(|side| {
				pixels_per_point.is_finite()
					&& pixels_per_point >= 1e-3
					&& side.is_finite()
					&& *side > 0.0
			})
			.map(|side| side / pixels_per_point / longest);
		let ceiling = viewer_ceiling(longest, raw, matches!(floor, Floor::Thumbnail(_)));
		let pixels = raw.filter(|raw| {
			*raw >= floor_scale && *raw <= ceiling && (*raw - 1.0).abs() * longest >= 1.0
		});
		Self {
			fitted,
			rest,
			pixels,
			ceiling,
			pixels_on_click: matches!(floor, Floor::Thumbnail(_)),
		}
	}

	fn scale(&self, zoom: Zoom) -> f32 {
		let floor_scale = self.rest.min(1.0);
		let value = match zoom {
			Zoom::At(Stop::Rest) => self.rest,
			Zoom::At(Stop::Fit) => 1.0,
			Zoom::At(Stop::Pixels) => self.pixels.unwrap_or(1.0),
			Zoom::Free(value) => value,
		};
		if value.is_finite() {
			value.clamp(floor_scale, self.ceiling)
		} else {
			floor_scale
		}
	}

	fn size(&self, zoom: Zoom) -> egui::Vec2 {
		self.fitted * self.scale(zoom)
	}

	fn scroll(&self, zoom: Zoom, factor: f32) -> Zoom {
		if factor == 1.0 || !factor.is_finite() {
			return zoom;
		}
		let floor_scale = self.rest.min(1.0);
		let next = (self.scale(zoom) * factor).clamp(floor_scale, self.ceiling);
		if next <= floor_scale {
			if self.rest < 1.0 {
				Zoom::At(Stop::Rest)
			} else {
				Zoom::At(Stop::Fit)
			}
		} else {
			Zoom::Free(next)
		}
	}

	fn click(&self, zoom: Zoom) -> Zoom {
		match zoom {
			Zoom::At(Stop::Fit) if self.pixels_on_click && self.pixels.is_some() => {
				Zoom::At(Stop::Pixels)
			}
			Zoom::At(Stop::Fit) => Zoom::Free(VIEWER_CLICK_ZOOM.min(self.ceiling)),
			Zoom::At(Stop::Rest | Stop::Pixels) | Zoom::Free(_) => Zoom::At(Stop::Fit),
		}
	}
}

fn anchor(pan: egui::Vec2, offset: egui::Vec2, from: f32, to: f32) -> egui::Vec2 {
	if from == 0.0 || !from.is_finite() {
		pan
	} else {
		offset - (offset - pan) * (to / from)
	}
}

/// Full-window media viewer. Returns the attachment to keep showing, or `None` once closed by
/// the close control, Escape, or a click anywhere outside the image and its controls.
#[allow(clippy::too_many_arguments)]
pub fn viewer(
	ui: &mut egui::Ui,
	attachments: &[Attachment],
	current: Id,
	floor: Floor,
	images: &mut Avatars,
	download: &mut DownloadUi,
	opening: &mut Option<String>,
	demo: bool,
) -> Option<Id> {
	let mut current = current;
	// Arrows, or A and D, step through the gallery. Both keys of a pair are consumed even when
	// the first matched, so a same-frame press of the other key is not left for the next frame.
	let pressed = |first: egui::Key, second: egui::Key| {
		ui.ctx().input_mut(|i| {
			let first = i.consume_key(egui::Modifiers::NONE, first);
			let second = i.consume_key(egui::Modifiers::NONE, second);
			first || second
		})
	};
	if pressed(egui::Key::ArrowLeft, egui::Key::A) {
		current = gallery_step(attachments, current, true)?;
	}
	if pressed(egui::Key::ArrowRight, egui::Key::D) {
		current = gallery_step(attachments, current, false)?;
	}
	let gallery: Vec<&Attachment> = attachments.iter().filter(|a| a.is_image()).collect();
	let index = gallery.iter().position(|a| a.id == current)?;
	let attachment = gallery[index];
	let count = gallery.len();
	let zoom_id = egui::Id::unique("attachment-viewer-zoom");
	let (previous, mut zoom, mut pan) = ui.ctx().data_mut(|data| {
		data.get_temp::<(Id, Zoom, egui::Vec2)>(zoom_id).unwrap_or((
			current,
			Zoom::At(Stop::Fit),
			egui::Vec2::ZERO,
		))
	});
	if previous != current {
		zoom = Zoom::At(Stop::Fit);
		pan = egui::Vec2::ZERO;
	}
	let size = ui.ctx().content_rect().size().max(egui::vec2(1.0, 1.0));
	let mut close = false;
	// Modal input capture prevents clicks and keys reaching the conversation. No dialog frame.
	let modal = egui::Id::unique("attachment-viewer");
	// Cards and the full profile share the Foreground order and stay open beneath the viewer. A
	// card raised by the click that opened the viewer asks for the top in the same frame, so the
	// viewer claims it again for its first two frames. Only then: dialogs opened later (link
	// confirmations, notices) and the viewer's own menus must stay above it.
	let pass = ui.ctx().cumulative_pass_nr();
	let opened = egui::Id::unique("attachment-viewer-opened");
	let first = ui.ctx().data_mut(|data| {
		let (first, last) = data.get_temp::<(u64, u64)>(opened).unwrap_or((pass, pass));
		let first = if pass > last + 1 { pass } else { first };
		data.insert_temp(opened, (first, pass));
		first
	});
	if pass <= first + 1 {
		ui.ctx().memory_mut(|memory| {
			memory
				.areas_mut()
				.move_to_top(egui::LayerId::new(egui::Order::Foreground, modal));
		});
	}
	let overlay = egui::Modal::new(modal)
		// Pinned, not centered: a frame whose content outgrows the window must not shift it.
		.area(egui::Modal::default_area(modal).anchor(egui::Align2::LEFT_TOP, egui::Vec2::ZERO))
		.backdrop_color(Color32::from_black_alpha(236))
		.frame(egui::Frame::NONE)
		.show(ui.ctx(), |ui| {
			ui.set_min_size(size);
			ui.set_max_size(size);
			*ui.visuals_mut() = egui::Visuals::dark();
			ui.visuals_mut().override_text_color = Some(Color32::WHITE);
			// Everything not covered by a later control is "away": clicking it closes the viewer.
			let (full, backdrop) = ui.allocate_exact_size(size, Sense::click());
			const TOP: f32 = 56.0;
			let bottom = if count > 1 { 116.0 } else { 60.0 };
			let side = if count > 1 { 84.0 } else { 24.0 };
			let stage = Rect::from_min_max(
				full.min + egui::vec2(side, TOP),
				full.max - egui::vec2(side, bottom),
			)
			.intersect(full);
			let stage = if stage.is_positive() {
				stage
			} else {
				Rect::from_center_size(full.center(), egui::vec2(1.0, 1.0))
			};
			let dimensions = images.media_dimensions(&attachment.media);
			let declared = attachment.media.width > 0 && attachment.media.height > 0;
			let pixel_edge = if let Floor::Thumbnail(Thumbnail {
				grid: PixelGrid::Decoded,
				..
			}) = floor
			{
				images
					.decoded_longest_side(&attachment.media)
					.map(|edge| edge as f32)
			} else {
				None
			};
			let framing = Framing::new(
				stage.size(),
				dimensions,
				declared,
				pixel_edge,
				floor,
				ui.ctx().pixels_per_point(),
			);
			// Zoomed past the fit, the image takes the whole window and only Close stays.
			let immersive = |zoom| framing.scale(zoom) > 1.0 + 1e-3;
			let view = |zoom| if immersive(zoom) { full } else { stage };
			// Keeps the point under the pointer fixed while the scale and the view both change.
			let rezoom = |pan, pointer: egui::Pos2, from, to| {
				let (old, new) = (view(from).center(), view(to).center());
				anchor(pan, pointer - old, framing.scale(from), framing.scale(to)) + (old - new)
			};
			if let Some(pointer) = ui.input(|i| i.pointer.hover_pos())
				&& view(zoom).contains(pointer)
			{
				let factor = ui.input_mut(|i| {
					let factor = (i.smooth_scroll_delta.y * 0.005).exp() * i.zoom_delta();
					i.smooth_scroll_delta = egui::Vec2::ZERO;
					factor
				});
				if factor != 1.0 {
					let next = framing.scroll(zoom, factor);
					pan = rezoom(pan, pointer, zoom, next);
					zoom = next;
				}
			}
			let immersed = immersive(zoom);
			let shown_in = view(zoom);
			let drawn = framing.size(zoom);
			let limit = ((drawn - shown_in.size()) * 0.5).max(egui::Vec2::ZERO);
			pan = pan.clamp(-limit, limit);
			let zoomed = Rect::from_center_size(shown_in.center() + pan, drawn);
			let pannable = drawn.x > shown_in.width() + 0.5 || drawn.y > shown_in.height() + 0.5;
			let show_hint = !pannable;
			let quality = {
				// Zoomed geometry must not enlarge and recenter the modal or its controls.
				let mut image_ui = ui.new_child(egui::UiBuilder::new().max_rect(zoomed).layout(
					egui::Layout::centered_and_justified(egui::Direction::TopDown),
				));
				let ui = &mut image_ui;
				ui.set_clip_rect(shown_in.intersect(ui.clip_rect()));
				let shown = images.show_media(ui, &attachment.media, drawn, demo, Surface::Viewer);
				let image = shown.response;
				let next_scale = framing.scale(framing.click(zoom));
				let cursor = if pannable {
					egui::CursorIcon::Grab
				} else if next_scale < framing.scale(zoom) {
					egui::CursorIcon::ZoomOut
				} else {
					egui::CursorIcon::ZoomIn
				};
				let mut response = ui
					.interact(image.rect, image.id.with("media"), Sense::click_and_drag())
					.on_hover_cursor(cursor);
				if show_hint {
					response = response
						.on_hover_text(crate::i18n::translate(
							"attachments-viewer-scroll-to-zoom-drag-to-pan-double-click-to-reset",
						))
						.on_hover_text(
							attachment
								.description
								.as_deref()
								.unwrap_or(&attachment.filename),
						);
				}
				if response.dragged_by(egui::PointerButton::Primary) {
					pan = (pan + response.drag_delta()).clamp(-limit, limit);
				}
				if response.double_clicked() {
					zoom = Zoom::At(Stop::Fit);
					pan = egui::Vec2::ZERO;
				} else if response.clicked_by(egui::PointerButton::Primary) {
					let next = framing.click(zoom);
					if let Some(pointer) = response.interact_pointer_pos() {
						pan = rezoom(pan, pointer, zoom, next);
					}
					zoom = next;
					let limit =
						((framing.size(zoom) - view(zoom).size()) * 0.5).max(egui::Vec2::ZERO);
					pan = pan.clamp(-limit, limit);
				}
				// Zero-ID images are local viewer metadata, not service attachments.
				if attachment.id == Id(0) {
					embed_context_menu(&response, &attachment.media, download, demo);
				} else {
					media_context_menu(&response, attachment, download, opening, demo);
				}
				shown.quality
			};
			quality_pill(ui, shown_in, quality);
			let link = attachment.media.url.as_deref().and_then(external_url);
			let details = {
				let size = (attachment.size > 0).then(|| format_size(attachment.size));
				match (images.media_dimensions(&attachment.media), size) {
					(Some([width, height]), Some(size)) => format!("{width}×{height} ({size})"),
					(Some([width, height]), None) => format!("{width}×{height}"),
					(None, size) => size.unwrap_or_default(),
				}
			};
			let mut zoom_in = false;
			// Top bar: position counter in the middle; an action group and Close on the right.
			let bar = Rect::from_min_size(full.min, egui::vec2(full.width(), TOP));
			if count > 1 && !immersed {
				let pill = Rect::from_center_size(
					egui::pos2(bar.center().x, bar.min.y + 28.0),
					egui::vec2(60.0, 28.0),
				);
				ui.painter()
					.rect_filled(pill, 14, Color32::from_black_alpha(150));
				ui.painter().text(
					pill.center(),
					egui::Align2::CENTER_CENTER,
					format!("{} / {count}", index + 1),
					egui::FontId::proportional(13.0),
					Color32::from_gray(230),
				);
			}
			ui.scope_builder(
				egui::UiBuilder::new()
					.max_rect(bar.shrink2(egui::vec2(16.0, 8.0)))
					.layout(egui::Layout::right_to_left(egui::Align::Center)),
				|ui| {
					ui.spacing_mut().item_spacing.x = 8.0;
					let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(40.0), Sense::hover());
					toolbar_surface(ui, rect);
					close = ui
						.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink(4.0)), |ui| {
							toolbar_button(ui, Icon::Close, "Close (Esc)")
						})
						.inner
						.clicked();
					if immersed {
						return;
					}
					let buttons = if link.is_some() { 4.0 } else { 3.0 };
					let (group, _) = ui.allocate_exact_size(
						egui::vec2(buttons * 32.0 + 8.0, 40.0),
						Sense::hover(),
					);
					toolbar_surface(ui, group);
					ui.scope_builder(
						egui::UiBuilder::new()
							.max_rect(group.shrink(4.0))
							.layout(egui::Layout::left_to_right(egui::Align::Center)),
						|ui| {
							ui.spacing_mut().item_spacing.x = 0.0;
							zoom_in = toolbar_button(
								ui,
								Icon::Search,
								&crate::i18n::translate("attachments-viewer-zoom-in"),
							)
							.clicked();
							let idle = !demo && !download.busy();
							if ui
								.add_enabled_ui(idle, |ui| {
									toolbar_button(ui, Icon::Download, "Download")
								})
								.inner
								.on_disabled_hover_text(crate::i18n::translate_if_key(if demo {
									"attachments-viewer-downloads-are-disabled-for-synthetic-attachments"
								} else {
									"attachments-viewer-a-download-is-already-active"
								}))
								.clicked()
							{
								if attachment.id == Id(0) {
									download.embed_request =
										Some((attachment.media.clone(), false));
								} else {
									download.request = Some(attachment.clone());
								}
							}
							if let Some(target) = &link
								&& toolbar_button(
									ui,
									Icon::External,
									&crate::i18n::translate("attachments-viewer-open-in-browser"),
								)
								.clicked()
							{
								*opening = Some(target.clone());
							}
							let more = toolbar_button(
								ui,
								Icon::More,
								&crate::i18n::translate("attachments-viewer-more"),
							);
							egui::Popup::menu(&more).show(|ui| {
								ui.set_min_width(200.0);
								if let Some(target) = &link
									&& toolbar_menu_item(
										ui,
										Icon::Link,
										"attachments-viewer-copy-media-link",
									)
									.clicked()
								{
									ui.ctx().copy_text(target.clone());
								}
								ui.menu_button(
									crate::i18n::translate("attachments-viewer-view-details"),
									|ui| {
										ui.set_min_width(200.0);
										for (key, value) in [
											("attachments-viewer-filename", &attachment.filename),
											("attachments-viewer-size", &details),
										] {
											if value.is_empty() {
												continue;
											}
											ui.add(
												egui::Label::new(design::semibold(
													ui,
													crate::i18n::translate(key),
													14.0,
												))
												.selectable(false),
											);
											ui.label(
												RichText::new(value)
													.size(13.0)
													.color(Color32::from_gray(170)),
											);
											ui.add_space(4.0);
										}
									},
								);
								if attachment.id != Id(0)
									&& toolbar_menu_item(
										ui,
										Icon::Copy,
										"attachments-viewer-copy-attachment-id",
									)
									.clicked()
								{
									ui.ctx().copy_text(attachment.id.to_string());
								}
							});
						},
					);
				},
			);
			// Previous / next controls hug the stage edges.
			if count > 1 && !immersed {
				for (previous, center, icon, label) in [
					(
						true,
						egui::pos2(full.left() + side / 2.0, stage.center().y),
						Icon::CaretLeft,
						"Previous (←)",
					),
					(
						false,
						egui::pos2(full.right() - side / 2.0, stage.center().y),
						Icon::ChevronRight,
						"Next (→)",
					),
				] {
					ui.scope_builder(
						egui::UiBuilder::new()
							.max_rect(Rect::from_center_size(center, egui::Vec2::splat(48.0))),
						|ui| {
							if glass_button(ui, icon, 48.0, label).clicked() {
								current =
									gallery_step(attachments, current, previous).unwrap_or(current);
							}
						},
					);
				}
			}
			if download.active || !download.status.is_empty() {
				let caption = Rect::from_center_size(
					egui::pos2(full.center().x, stage.bottom() + 30.0),
					egui::vec2(stage.width().min(480.0), 44.0),
				);
				ui.scope_builder(
					egui::UiBuilder::new()
						.max_rect(caption)
						.layout(egui::Layout::left_to_right(egui::Align::Center)),
					|ui| {
						ui.spacing_mut().item_spacing.x = 10.0;
						ui.add(
							egui::Label::new(
								RichText::new(&download.status)
									.size(13.0)
									.color(Color32::from_gray(170)),
							)
							.truncate()
							.selectable(false),
						);
						if download.active
							&& ui
								.add(
									egui::Label::new(
										design::medium(
											ui,
											crate::i18n::translate("attachments-viewer-cancel"),
											13.0,
										)
										.color(Color32::from_rgb(0, 168, 252)),
									)
									.sense(Sense::click())
									.selectable(false),
								)
								.clicked()
						{
							download.cancel_requested = true;
						}
					},
				);
			}
			// Thumbnail strip: the whole gallery at a glance, current one highlighted.
			if count > 1 && !immersed {
				const THUMB: f32 = 48.0;
				const GAP: f32 = 8.0;
				let strip_width = count as f32 * THUMB + (count - 1) as f32 * GAP;
				let strip = Rect::from_center_size(
					egui::pos2(full.center().x, full.bottom() - 36.0),
					egui::vec2(strip_width.min(full.width() - 32.0), THUMB),
				);
				ui.scope_builder(
					egui::UiBuilder::new()
						.max_rect(strip)
						.layout(egui::Layout::left_to_right(egui::Align::Center)),
					|ui| {
						ui.spacing_mut().item_spacing.x = GAP;
						for thumb in &gallery {
							ui.push_id(("thumb", thumb.id), |ui| {
								let response = images
									.show_media(
										ui,
										&thumb.media,
										egui::Vec2::splat(THUMB),
										demo,
										Surface::Banner,
									)
									.response
									.interact(Sense::click())
									.on_hover_text(&thumb.filename);
								let rect = response.rect;
								if thumb.id == current {
									ui.painter().rect_stroke(
										rect.expand(2.0),
										10,
										Stroke::new(2.0, Color32::WHITE),
										StrokeKind::Outside,
									);
								} else if !response.hovered() {
									ui.painter().rect_filled(
										rect,
										8,
										Color32::from_black_alpha(110),
									);
								}
								if response.clicked() {
									current = thumb.id;
								}
							});
						}
					},
				);
			}
			if backdrop.clicked() {
				if immersed {
					zoom = Zoom::At(Stop::Fit);
					pan = egui::Vec2::ZERO;
				} else {
					close = true;
				}
			}
			if zoom_in {
				let next = framing.click(zoom);
				pan = rezoom(pan, shown_in.center(), zoom, next);
				zoom = next;
			}
		});
	let result = (!close && !overlay.should_close()).then_some(current);
	ui.ctx().data_mut(|data| {
		if result == Some(attachment.id) {
			data.insert_temp(zoom_id, (current, zoom, pan));
		} else {
			data.remove::<(Id, Zoom, egui::Vec2)>(zoom_id);
		}
	});
	result
}
pub fn estimated_height(attachments: &[Attachment], width: f32) -> f32 {
	attachments
		.chunk_by(|a, b| a.is_image() == b.is_image())
		.map(|group| {
			if group[0].is_image() {
				let (columns, size) = image_layout(group.len(), width);
				group
					.chunks(columns)
					.map(|row| {
						row.iter()
							.map(|a| artwork_size(a, size).y)
							.fold(0.0_f32, f32::max)
							+ 6.0
					})
					.sum::<f32>()
			} else {
				group
					.iter()
					.map(|attachment| {
						if attachment.is_video() {
							crate::video::estimated_height(attachment, width)
						} else if attachment.is_voice_message() {
							88.0
						} else if attachment.is_audio() {
							138.0
						} else {
							62.0
						}
					})
					.sum()
			}
		})
		.sum()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_staged_image_opens_full_size_from_its_thumbnail_only() {
		let ctx = egui::Context::default();
		design::apply(&ctx);
		let texture = ctx.load_texture(
			"attachments-pending-test",
			egui::ColorImage::filled([108, 108], Color32::WHITE),
			egui::TextureOptions::LINEAR,
		);
		let press = |thumbnail: bool, spoiler: bool, pos: egui::Pos2| {
			let mut action = PendingAction::None;
			for events in [
				vec![],
				vec![
					egui::Event::PointerMoved(pos),
					egui::Event::PointerButton {
						pos,
						button: egui::PointerButton::Primary,
						pressed: true,
						modifiers: egui::Modifiers::NONE,
					},
				],
				vec![egui::Event::PointerButton {
					pos,
					button: egui::PointerButton::Primary,
					pressed: false,
					modifiers: egui::Modifiers::NONE,
				}],
			] {
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(188.0, 200.0),
						)),
						events,
						..Default::default()
					},
					|ui| {
						action = pending_card(
							ui,
							"synthetic-image.png",
							512,
							thumbnail.then_some(&texture),
							true,
							spoiler,
						);
					},
				);
				output.drop_without_applying_deltas();
			}
			action
		};
		// The preview area of an image card opens it; the file name below does not.
		assert_eq!(
			press(true, false, egui::pos2(88.0, 62.0)),
			PendingAction::Preview
		);
		assert_eq!(
			press(true, false, egui::pos2(88.0, 150.0)),
			PendingAction::None
		);
		assert_eq!(
			press(true, false, egui::pos2(20.0, 62.0)),
			PendingAction::None
		);
		assert_eq!(
			press(true, false, egui::pos2(166.0, 18.0)),
			PendingAction::Remove
		);
		assert_eq!(
			press(true, false, egui::pos2(134.0, 18.0)),
			PendingAction::ToggleSpoiler
		);
		assert_eq!(
			press(true, true, egui::pos2(134.0, 18.0)),
			PendingAction::ToggleSpoiler
		);
		assert_eq!(
			press(true, true, egui::pos2(88.0, 62.0)),
			PendingAction::None
		);
		// A file without a thumbnail has nothing to open.
		assert_eq!(
			press(false, false, egui::pos2(88.0, 62.0)),
			PendingAction::None
		);
		// Pointing at the thumbnail is what tells the user it can be clicked.
		let cursor_at = |thumbnail: bool, pos: egui::Pos2| {
			let spoiler = false;
			let mut icon = egui::CursorIcon::Default;
			for events in [vec![], vec![egui::Event::PointerMoved(pos)]] {
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(188.0, 200.0),
						)),
						events,
						..Default::default()
					},
					|ui| {
						pending_card(
							ui,
							"synthetic-image.png",
							512,
							thumbnail.then_some(&texture),
							true,
							spoiler,
						);
					},
				);
				icon = output.platform_output.cursor_icon;
				output.drop_without_applying_deltas();
			}
			icon
		};
		assert_eq!(
			cursor_at(true, egui::pos2(88.0, 62.0)),
			egui::CursorIcon::PointingHand
		);
		assert_eq!(
			cursor_at(true, egui::pos2(88.0, 150.0)),
			egui::CursorIcon::Default
		);
	}

	#[test]
	fn image_gallery_wraps_without_filenames_and_opens_each_attachment() {
		let mut message = test_support::message(1, Id(2));
		message.attachments = (0..3)
			.map(|id| Attachment {
				duration_ms: None,
				waveform: Vec::new(),
				id: Id(id + 10),
				filename: format!("synthetic-image-{id}.png"),
				description: None,
				content_type: Some("image/png".into()),
				size: 512,
				spoiler: false,
				media: model::EmbedMedia {
					width: 640,
					height: 360,
					..Default::default()
				},
			})
			.collect();
		let mut file = message.attachments[0].clone();
		file.id = Id(20);
		file.filename = "synthetic-report.pdf".into();
		file.content_type = Some("application/pdf".into());
		message.attachments.push(file);
		assert_eq!(
			gallery_step(&message.attachments, Id(10), true),
			Some(Id(12))
		);
		assert_eq!(
			gallery_step(&message.attachments, Id(12), false),
			Some(Id(10))
		);
		assert_eq!(
			gallery_step(&message.attachments, Id(10), false),
			Some(Id(11))
		);
		assert_eq!(gallery_step(&message.attachments, Id(20), false), None);
		assert_eq!(gallery_step(&[], Id(10), false), None);
		assert_eq!(
			gallery_step(&message.attachments[..1], Id(10), true),
			Some(Id(10))
		);

		for width in [420.0, 240.0] {
			let ctx = egui::Context::default();
			let mut images = Avatars::default();
			let mut viewing = None;
			let mut opening = None;
			let mut download = DownloadUi::default();
			let mut frame = |events| {
				ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(width + 16.0, 800.0),
						)),
						events,
						..Default::default()
					},
					|ui| {
						ui.set_width(width);
						let mut surface = crate::select::Surface::new(ui, "attachment-test");
						show(
							ui,
							&message,
							&mut images,
							&mut viewing,
							&mut opening,
							&mut download,
							&mut crate::audio::AudioUi::default(),
							&mut crate::video::VideoUi::default(),
							true,
							&mut surface,
							crate::design::MessageCardSurface::Conversation,
						);
						surface.finish(ui);
					},
				)
			};
			frame(vec![]).drop_without_applying_deltas();
			let output = frame(vec![]);
			let rects: Vec<_> = output
				.shapes
				.iter()
				.filter_map(|shape| match &shape.shape {
					egui::Shape::Rect(shape)
						if shape.corner_radius == egui::CornerRadius::same(5) =>
					{
						Some(shape.rect)
					}
					_ => None,
				})
				.collect();
			let labels: Vec<_> = output
				.shapes
				.iter()
				.filter_map(|shape| match &shape.shape {
					egui::Shape::Text(shape) => Some(shape.galley.job.text.as_str()),
					_ => None,
				})
				.collect();
			assert_eq!(rects.len(), 3);
			assert!(labels.contains(&"synthetic-report.pdf"));
			assert!(
				labels
					.iter()
					.all(|label| !label.contains("synthetic-image-"))
			);
			for rect in &rects {
				assert!(rect.width() <= width);
				assert!((rect.width() / rect.height() - 16.0 / 9.0).abs() < 0.01);
			}
			if width >= 280.0 {
				assert_eq!(rects[0].top(), rects[1].top());
				assert!(rects[1].left() > rects[0].right());
			} else {
				assert!(rects[1].top() > rects[0].bottom());
			}
			assert!(rects[2].top() > rects[0].bottom());
			let pos = rects[1].center();
			output.drop_without_applying_deltas();
			for pressed in [true, false] {
				frame(vec![
					egui::Event::PointerMoved(pos),
					egui::Event::PointerButton {
						pos,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					},
				])
				.drop_without_applying_deltas();
			}
			assert_eq!(viewing, Some((message.id, message.attachments[1].id)));
			assert!(opening.is_none() && download.request.is_none());
			assert!(images.take_requests().is_empty());
		}
		assert!(
			estimated_height(&message.attachments, 420.0)
				< estimated_height(&message.attachments, 240.0)
		);
	}

	#[test]
	fn viewer_closes_on_click_away_but_not_on_image_or_controls() {
		let attachments: Vec<_> = (0..2)
			.map(|id| Attachment {
				duration_ms: None,
				waveform: Vec::new(),
				id: Id(id + 10),
				filename: format!("synthetic-image-{id}.png"),
				description: None,
				content_type: Some("image/png".into()),
				size: 512,
				spoiler: false,
				media: model::EmbedMedia {
					width: 640,
					height: 360,
					..Default::default()
				},
			})
			.collect();
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		let mut download = DownloadUi::default();
		let mut opening = None;
		let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 700.0));
		let mut frame = |events, current| {
			let mut result = None;
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(screen),
					events,
					..Default::default()
				},
				|ui| {
					result = viewer(
						ui,
						&attachments,
						current,
						Floor::Fit,
						&mut images,
						&mut download,
						&mut opening,
						true,
					);
				},
			)
			.drop_without_applying_deltas();
			result
		};
		let click = |pos: egui::Pos2| {
			[true, false].map(|pressed| egui::Event::PointerButton {
				pos,
				button: egui::PointerButton::Primary,
				pressed,
				modifiers: egui::Modifiers::NONE,
			})
		};
		// Modal sizing pass, then a settled frame.
		assert_eq!(frame(vec![], Id(10)), Some(Id(10)));
		assert_eq!(frame(vec![], Id(10)), Some(Id(10)));
		// The image is centered on the stage and must swallow its own clicks.
		let center = screen.center();
		frame(vec![egui::Event::PointerMoved(center)], Id(10));
		let [down, up] = click(center);
		frame(vec![down], Id(10));
		assert_eq!(frame(vec![up], Id(10)), Some(Id(10)));
		// That click zoomed in and hid the gallery controls; a second one returns to the fit.
		let [down, up] = click(center);
		frame(vec![down], Id(10));
		assert_eq!(frame(vec![up], Id(10)), Some(Id(10)));
		// The next control sits on the right edge at the stage's vertical center (top bar 56,
		// thumbnail strip 116) and advances the gallery instead of closing.
		let next = egui::pos2(
			screen.right() - 42.0,
			56.0 + (screen.height() - 172.0) / 2.0,
		);
		frame(vec![egui::Event::PointerMoved(next)], Id(10));
		let [down, up] = click(next);
		frame(vec![down], Id(10));
		assert_eq!(frame(vec![up], Id(10)), Some(Id(11)));
		// Anywhere else on the dimmed backdrop closes the viewer; the bottom-left corner is
		// outside the image, the edge controls and the centered thumbnail strip.
		let away = egui::pos2(screen.left() + 40.0, screen.bottom() - 40.0);
		frame(vec![egui::Event::PointerMoved(away)], Id(11));
		let [down, up] = click(away);
		frame(vec![down], Id(11));
		assert_eq!(frame(vec![up], Id(11)), None);
		assert!(opening.is_none() && download.request.is_none());
	}

	#[test]
	fn nonimage_download_requires_keyboard_action_and_respects_single_job_controls() {
		fn frame(ctx: &egui::Context, key: Option<egui::Key>, draw: impl FnMut(&mut egui::Ui)) {
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(640.0, 480.0),
					)),
					events: key
						.into_iter()
						.map(|key| egui::Event::Key {
							key,
							physical_key: None,
							pressed: true,
							repeat: false,
							modifiers: egui::Modifiers::NONE,
						})
						.collect(),
					..Default::default()
				},
				draw,
			);
			assert!(output.platform_output.commands.is_empty());
			output.drop_without_applying_deltas();
		}
		let attachment = Attachment {
			duration_ms: None,
			waveform: Vec::new(),
			id: Id(3),
			filename: "synthetic-report.pdf".into(),
			description: None,
			content_type: Some("application/pdf".into()),
			size: 512,
			spoiler: false,
			media: model::EmbedMedia {
				url: Some("https://cdn.discordapp.com/attachments/2/3/synthetic-report.pdf".into()),
				..Default::default()
			},
		};
		let message = Message {
			poll: None,
			sticker_items: vec![],
			id: Id(1),
			channel: Id(2),
			author: model::User {
				id: Id(4),
				name: "Synthetic".into(),
				avatar: None,
				webhook: false,
				kind: Default::default(),
				discriminator: 0,
				username: None,
				primary_guild: None,
				cosmetics: None,
			},
			content: String::new(),
			author_nick: None,
			author_roles: vec![],
			mention_roles: vec![],
			mention_everyone: false,
			suppress_notifications: false,
			mentions: vec![],
			edited: false,
			edited_at: None,
			revision: 0,
			nonce: None,
			reply_to: None,
			kind: 0,
			reply_deleted: false,
			interaction: None,
			forwarded: false,
			forward_origin: None,
			unsupported: false,
			extra_content: Default::default(),
			components: vec![],
			application_id: None,
			ephemeral: false,
			flags: 0,
			embeds: vec![],
			embeds_suppressed: false,
			reactions: None,
			attachments: vec![attachment.clone()],
		};
		let ctx = egui::Context::default();
		let mut images = Avatars::default();
		let mut viewing = None;
		let mut opening = None;
		let mut download = DownloadUi::default();
		frame(&ctx, None, |ui| {
			show(
				ui,
				&message,
				&mut images,
				&mut viewing,
				&mut opening,
				&mut download,
				&mut crate::audio::AudioUi::default(),
				&mut crate::video::VideoUi::default(),
				false,
				&mut crate::select::Surface::new(ui, "attachment-test"),
				crate::design::MessageCardSurface::Conversation,
			)
		});
		assert!(images.take_requests().is_empty());
		assert!(viewing.is_none() && opening.is_none() && download.request.is_none());
		for key in [egui::Key::Tab, egui::Key::Enter] {
			frame(&ctx, Some(key), |ui| {
				show(
					ui,
					&message,
					&mut images,
					&mut viewing,
					&mut opening,
					&mut download,
					&mut crate::audio::AudioUi::default(),
					&mut crate::video::VideoUi::default(),
					false,
					&mut crate::select::Surface::new(ui, "attachment-test"),
					crate::design::MessageCardSurface::Conversation,
				)
			});
		}
		assert_eq!(download.request.as_ref(), Some(&attachment));
		assert!(download.request.as_ref().unwrap().bytes() <= model::MAX_ATTACHMENT_BYTES);
		assert!(images.take_requests().is_empty());
		assert!(viewing.is_none() && opening.is_none());

		for (demo, active, pending) in [
			(true, false, false),
			(false, true, false),
			(false, false, true),
		] {
			let ctx = egui::Context::default();
			let mut previous = attachment.clone();
			previous.id = Id(9);
			let mut download = DownloadUi {
				active,
				request: pending.then(|| previous.clone()),
				..Default::default()
			};
			for key in [None, Some(egui::Key::Tab), Some(egui::Key::Enter)] {
				frame(&ctx, key, |ui| {
					let _ = download_button(ui, &attachment, &mut download, demo);
				});
			}
			assert_eq!(download.request, pending.then_some(previous));
		}
		let ctx = egui::Context::default();
		let mut download = DownloadUi {
			active: true,
			status: "Downloading: 256 / 512 bytes".into(),
			..Default::default()
		};
		frame(&ctx, None, |ui| download.show_status(ui));
		assert!(!download.cancel_requested);
		for key in [egui::Key::Tab, egui::Key::Enter] {
			frame(&ctx, Some(key), |ui| download.show_status(ui));
		}
		assert!(download.cancel_requested);
	}
}
