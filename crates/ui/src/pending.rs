//! Own messages waiting for Discord: dimmed like Discord's optimistic rows, with every
//! attachment shown and one upload strip for the whole batch.
use client_core::{Pending, State};
use egui::RichText;
use model::Delivery;

use crate::{attachments, design, icons};

/// One file of a pending batch; the texture is the composer thumbnail, never re-decoded here.
pub struct UploadFile {
	pub bytes: u64,
	pub preview: Option<egui::TextureHandle>,
	pub spoiler: bool,
}
pub struct Upload {
	pub nonce: String,
	pub files: Vec<UploadFile>,
	/// Bytes handed to HTTP over the whole batch; never a delivery receipt.
	pub progress: Option<(u64, u64)>,
}
impl Upload {
	pub fn bytes(&self) -> u64 {
		self.files.iter().map(|file| file.bytes).sum()
	}
}

/// Attachment tile width and overall card width follow the confirmed-message layout.
const MAX_WIDTH: f32 = 432.0;

#[allow(clippy::too_many_arguments)] // Row layout, media handles and action outputs of one pending row.
pub fn show(
	ui: &mut egui::Ui,
	pending: &Pending,
	// Whether the row continues a group, the gap above a new group, and its selection order
	// after every sent message.
	(compact, gap, irc, item, show_avatars_in_compact, hide_server_tags): (
		bool,
		i8,
		bool,
		u64,
		bool,
		bool,
	),
	state: &State,
	media: (
		&mut crate::avatars::Avatars,
		&mut Option<String>,
		&mut crate::profiles::ProfileSession,
		&mut Option<model::Id>,
		&mut crate::markdown::FormatCache,
	),
	upload: Option<&Upload>,
	(restore, dismiss, cancel): (&mut Option<String>, &mut Option<String>, &mut bool),
	user_action: &mut Option<crate::user_menu::Action>,
) {
	let colors = design::palette(ui);
	let (avatars, opening, profile, channel, formats) = media;
	let compact = compact || irc;
	let upload = upload.filter(|upload| upload.nonce == pending.nonce);
	let sending = pending.delivery == Delivery::Sending;
	// Like the official client: a refused send is marked like a mention, in red, with its
	// reason and the dismiss actions underneath.
	let rejected = pending.delivery == Delivery::Rejected;
	let artwork = pending.attachments.len() == 1
		&& attachments::artwork_edge(&pending.attachments[0]).is_some();
	let status = crate::i18n::translate(match pending.delivery {
		Delivery::Sending => "pending-status-sending",
		Delivery::Ambiguous => "pending-status-unknown",
		Delivery::Rejected => "pending-status-not-sent",
		Delivery::Confirmed => "pending-status-sent",
	});
	// Like a confirmed row, the gap above a group sits outside the row highlight.
	if !compact {
		ui.add_space(f32::from(gap - 2));
	}
	// A refused row reads as a normal message; only an in-flight row is faded.
	let author = if rejected {
		state
			.user
			.as_ref()
			.and_then(|user| state.forum_author_colors(pending.channel, user.id, false, &[]))
			.map_or(colors.text_strong, |role| {
				design::role_name_color(role.primary, colors.chat, colors.text_strong)
			})
	} else {
		colors.muted
	};
	let background = ui.painter().add(egui::Shape::Noop);
	let row = egui::Frame::NONE
		.inner_margin(egui::Margin {
			left: 16,
			right: 16,
			top: if irc {
				3
			} else if compact {
				1
			} else {
				2
			},
			bottom: 1,
		})
		.show(ui, |ui| {
			ui.spacing_mut().item_spacing = egui::vec2(16.0, 4.0);
			// Like a confirmed compact row, uploads start under the time column.
			let mut media_origin = None;
			let mut hanging_indent = 0.0f32;
			let mut body_origin: Option<egui::Pos2> = None;
			ui.horizontal_top(|ui| {
				if irc {
					// Match a compact timeline row: a time-wide slot, the author, then the body.
					let body_spacing = ui.spacing().item_spacing.x;
					let line = ui.text_style_height(&egui::TextStyle::Body);
					ui.spacing_mut().item_spacing.x = 8.0;
					let column = crate::timeline::compact_time_column(ui, colors.muted);
					ui.allocate_exact_size(egui::vec2(column, line), egui::Sense::hover());
					let media_left = ui.next_widget_position().x;
					body_origin = Some(egui::pos2(media_left, ui.next_widget_position().y));
					let header_left = media_left;
					let mut header_right = header_left;
					crate::timeline::compact_header(
						ui,
						ui.available_width(),
						egui::FontId::new(15.5, design::medium_family(ui.ctx())),
						false,
						|ui| {
							if show_avatars_in_compact && let Some(user) = &state.user {
								let avatar = avatars
									.show(
										ui,
										user,
										crate::timeline::COMPACT_AVATAR_SIZE,
										state.demo,
									)
									.on_hover_cursor(egui::CursorIcon::PointingHand);
								crate::user_menu::show(
									&avatar,
									state,
									user,
									crate::user_menu::Place::Open,
									profile,
									user_action,
								);
								profile.person_click(ui, &avatar, None, user);
							}
							// Draw the confirmed header's name/badge (and tag) so the pending
							// row's hanging indent matches the confirmed row's: no shift on
							// confirmation. With no user yet, fall back to the plain label.
							let pending_tag = (!hide_server_tags)
								.then(|| {
									state.user.as_ref().and_then(|u| u.primary_guild.as_deref())
								})
								.flatten();
							let tag_width_pending = pending_tag.map_or(0.0, |tag| {
								crate::profiles::server_tag_width(ui, Some(tag))
									+ ui.spacing().item_spacing.x
							});
							// Same 48px gate as the confirmed header, so the tag (and
							// the indent it widens) does not vanish on confirmation.
							let pending_tag = pending_tag
								.filter(|_| ui.available_width() - tag_width_pending >= 48.0);
							let tag_width_pending = pending_tag.map_or(0.0, |_| tag_width_pending);
							let name_resp = match &state.user {
								Some(user) => crate::account_badge::name(
									ui,
									user,
									&user.name.clone(),
									15.5,
									(author, None, colors.chat),
									egui::Sense::click(),
									tag_width_pending,
								),
								None => ui.add(
									egui::Label::new(
										design::medium(
											ui,
											crate::i18n::translate("pending-show-you"),
											15.5,
										)
										.color(author),
									)
									.selectable(false),
								),
							};
							header_right = header_right.max(name_resp.rect.right());
							if let Some(tag) = pending_tag {
								let tag_resp =
									crate::profiles::server_tag(ui, tag, avatars, state.demo);
								profile.guild_tag_click(&tag_resp, tag);
								header_right = header_right.max(tag_resp.rect.right());
							}
						},
					);
					hanging_indent = (header_right - media_left).max(0.0);
					media_origin = Some(egui::pos2(
						media_left,
						ui.min_rect().bottom() + ui.spacing().item_spacing.y,
					));
					ui.spacing_mut().item_spacing.x = body_spacing;
				} else if compact {
					ui.allocate_exact_size(
						egui::vec2(40.0, crate::timeline::MESSAGE_LINE),
						egui::Sense::hover(),
					);
				} else {
					ui.scope(|ui| {
						ui.set_opacity(if rejected { 1.0 } else { 0.55 });
						if let Some(user) = &state.user {
							avatars.show(ui, user, 40.0, state.demo);
						} else {
							ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::hover());
						}
					});
				}
				// Rebase the body to the row origin for IRC rows (see timeline).
				let mut body_scope = match body_origin {
					Some(origin) => {
						let rect = egui::Rect::from_min_max(origin, ui.max_rect().right_bottom());
						ui.new_child(
							egui::UiBuilder::new()
								.max_rect(rect)
								.layout(egui::Layout::top_down(egui::Align::Min)),
						)
					}
					None => ui.new_child(
						egui::UiBuilder::new().layout(egui::Layout::top_down(egui::Align::Min)),
					),
				};
				body_scope.scope(|ui| {
					ui.set_width(ui.available_width());
					let mut text_line = egui::Rect::NOTHING;
					let header = |ui: &mut egui::Ui| {
						ui.spacing_mut().item_spacing.x = 8.0;
						if !compact {
							ui.add(
								egui::Label::new(
									design::medium(
										ui,
										state.user.as_ref().map_or_else(
											|| crate::i18n::translate("pending-show-you"),
											|u| u.name.clone(),
										),
										15.5,
									)
									.color(author),
								)
								.truncate()
								.selectable(false),
							);
						}
						if !rejected {
							ui.label(RichText::new(&status).size(12.0).color(colors.muted));
						}
					};
					if !compact {
						// The confirmed row's fixed header line, so confirmation does not shift text.
						ui.allocate_ui_with_layout(
							egui::vec2(ui.available_width(), crate::timeline::MESSAGE_LINE),
							egui::Layout::left_to_right(egui::Align::Center),
							header,
						);
					} else if pending.delivery == Delivery::Ambiguous {
						ui.horizontal_wrapped(header);
					}
					// Hidden linked media stays text here too, as it will once confirmed.
					let link = (!crate::folded_media::hidden(
						ui.ctx(),
						crate::folded_media::Kind::LinkedMedia,
					))
					.then_some(pending.content.as_str());
					let linked = link.and_then(crate::embeds::linked_sticker);
					if let Some(emoji) = link.and_then(crate::embeds::linked_emoji) {
						ui.scope(|ui| {
							ui.set_opacity(if sending { 0.55 } else { 1.0 });
							avatars.show_media(
								ui,
								&emoji,
								egui::Vec2::splat(attachments::EMOJI_DISPLAY_EDGE),
								state.demo,
								crate::avatars::Surface::Inline,
							);
						});
					} else if !pending.content.is_empty() && linked.is_none() {
						ui.scope(|ui| {
							ui.set_opacity(if rejected { 1.0 } else { 0.55 });
							// Pending gray (or failure red) so confirmation visibly replaces the row.
							ui.visuals_mut().override_text_color = Some(if rejected {
								colors.danger
							} else {
								colors.muted
							});
							// Source equality in FormatCache also handles a nonce hash collision.
							let formatted = formats.get(
								model::Id(egui::Id::unique(&pending.nonce).value()),
								&pending.content,
							);
							let id = ui.scope_id().with("spoilers");
							let mut revealed =
								ui.data_mut(|data| data.get_temp::<u32>(id).unwrap_or(0));
							let mut surface =
								crate::select::Surface::new(ui, "pending-body").ordered(item, 2);
							let jumbo = formatted.jumbo();
							text_line = ui
								.scope(|ui| {
									if jumbo {
										crate::design::jumbo_emoji(ui);
									}
									let source = crate::mentions::MentionSource {
										state,
										channel: pending.channel,
									};
									formatted.show_references_indented(
										ui,
										opening,
										&crate::mentions::known_users(state, pending.channel),
										Some(&source),
										profile,
										(
											&state.channels,
											channel,
											&state.guilds,
											crate::mentions::known_roles(state, pending.channel),
										),
										(avatars, state.demo, &mut revealed),
										&mut surface,
										crate::design::MessageCardSurface::Conversation,
										if irc { hanging_indent } else { 0.0 },
									);
								})
								.response
								.rect;
							surface.finish(ui);
							if revealed != 0 {
								ui.data_mut(|data| data.insert_temp(id, revealed));
							}
						})
						.response
						.on_hover_text(status);
					}
					let parent = ui;
					let mut below = crate::timeline::compact_media(parent, media_origin);
					let ui = match below.as_mut() {
						Some(column) => column,
						None => &mut *parent,
					};
					if let Some(sticker) = pending.sticker.as_ref().or(linked.as_ref()) {
						ui.scope(|ui| {
							ui.set_opacity(if sending { 0.55 } else { 1.0 });
							let edge = ui
								.available_width()
								.min(crate::attachments::STICKER_DISPLAY_EDGE);
							avatars.sticker_image(ui, sticker, egui::Vec2::splat(edge), state.demo);
						});
					}
					if !pending.attachments.is_empty() {
						ui.scope(|ui| {
							ui.set_max_width(ui.available_width().min(MAX_WIDTH));
							// Discord fades the optimistic row until the server echoes it.
							ui.set_opacity(if sending { 0.6 } else { 1.0 });
							files(ui, pending, upload);
						});
					}
					if sending && !artwork {
						if !pending.attachments.is_empty() {
							ui.add_space(2.0);
							ui.scope(|ui| {
								ui.set_max_width(ui.available_width().min(MAX_WIDTH));
								upload_strip(ui, pending, upload, cancel);
							});
						}
					} else if rejected {
						rejection(ui, pending, &colors, restore, dismiss);
					} else if !sending && pending.delivery != Delivery::Confirmed {
						if pending.delivery == Delivery::Ambiguous {
							ui.label(
								RichText::new(crate::i18n::translate(
									"pending-show-check-the-conversation-before-sending-again",
								))
								.small()
								.color(colors.muted),
							);
						}
						ui.horizontal(|ui| {
							if ui
								.button(crate::i18n::translate_if_key(
									&(if pending.sticker.is_some() {
										crate::i18n::translate("pending-show-dismiss")
									} else {
										crate::i18n::translate("pending-show-restore-to-composer")
									}),
								))
								.clicked()
							{
								*restore = Some(pending.nonce.clone());
							}
							// A sticker row's only action already dismisses it.
							if pending.sticker.is_none()
								&& ui
									.button(crate::i18n::translate("pending-show-dismiss"))
									.clicked()
							{
								*dismiss = Some(pending.nonce.clone());
							}
						});
					}
					crate::timeline::fill_header_line(ui, compact, text_line);
					crate::timeline::finish_compact_media(parent, below);
				});
				ui.advance_cursor_after_rect(body_scope.min_rect());
			});
		});
	if rejected {
		let rect = row.response.rect;
		ui.painter().set(
			background,
			egui::Shape::rect_filled(rect, 0.0, design::row_highlight(ui, colors.danger, 0.10)),
		);
		ui.painter().rect_filled(
			egui::Rect::from_min_size(rect.min, egui::vec2(3.0, rect.height())),
			0.0,
			colors.danger,
		);
	}
}

/// The refusal reason, then "Only you can see this" with link-style actions, as Discord shows a
/// message its filters blocked.
fn rejection(
	ui: &mut egui::Ui,
	pending: &Pending,
	colors: &design::Palette,
	restore: &mut Option<String>,
	dismiss: &mut Option<String>,
) {
	ui.spacing_mut().item_spacing.y = 2.0;
	let reason = pending.reason.map_or_else(
		|| crate::i18n::translate("pending-status-not-sent"),
		str::to_owned,
	);
	ui.horizontal_top(|ui| {
		ui.spacing_mut().item_spacing.x = 6.0;
		let (icon, _) = ui.allocate_exact_size(egui::Vec2::splat(16.0), egui::Sense::hover());
		icons::paint(
			ui.painter(),
			icons::Icon::ShieldWarning,
			icon,
			colors.danger,
		);
		ui.add(egui::Label::new(RichText::new(reason).size(14.0).color(colors.text)).wrap());
	});
	let link = |ui: &mut egui::Ui, key: &str| {
		ui.add(
			egui::Button::new(
				RichText::new(crate::i18n::translate(key))
					.size(13.0)
					.color(colors.link),
			)
			.frame(false),
		)
		.on_hover_cursor(egui::CursorIcon::PointingHand)
		.clicked()
	};
	let separator = |ui: &mut egui::Ui| {
		ui.label(RichText::new("•").size(13.0).color(colors.muted));
	};
	ui.horizontal_wrapped(|ui| {
		ui.spacing_mut().item_spacing.x = 4.0;
		let (icon, _) = ui.allocate_exact_size(egui::Vec2::splat(16.0), egui::Sense::hover());
		icons::paint(ui.painter(), icons::Icon::EyeSlash, icon, colors.muted);
		ui.label(
			RichText::new(crate::i18n::translate(
				"timeline-show-with-scroll-only-you-can-see-this",
			))
			.size(13.0)
			.color(colors.muted),
		);
		// The label carries its own trailing separator. A sticker cannot go back to the
		// composer; dismissing is its only action.
		if pending.sticker.is_none() {
			if link(ui, "pending-show-restore-to-composer") {
				*restore = Some(pending.nonce.clone());
			}
			separator(ui);
			if link(ui, "timeline-show-with-scroll-dismiss-message") {
				*dismiss = Some(pending.nonce.clone());
			}
		} else if link(ui, "timeline-show-with-scroll-dismiss-message") {
			*restore = Some(pending.nonce.clone());
		}
	});
}

/// Image thumbnails in the confirmed-message grid, then one card per other file.
fn files(ui: &mut egui::Ui, pending: &Pending, upload: Option<&Upload>) {
	let colors = design::palette(ui);
	let file = |index: usize| upload.and_then(|upload| upload.files.get(index));
	let images: Vec<(&str, &egui::TextureHandle)> = pending
		.attachments
		.iter()
		.enumerate()
		.filter_map(|(index, filename)| {
			file(index)
				.and_then(|file| file.preview.as_ref())
				.map(|preview| (filename.as_str(), preview))
		})
		.collect();
	if !images.is_empty() {
		let (columns, size) = attachments::image_layout(images.len(), ui.available_width());
		ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
		for row in images.chunks(columns) {
			ui.horizontal_top(|ui| {
				for (filename, texture) in row {
					let source = texture.resolution_vec2();
					let scale = (size.x / source.x).min(size.y / source.y);
					let artwork = attachments::artwork_edge(filename);
					let fitted = if let Some(edge) = artwork {
						egui::Vec2::splat(edge.min(size.x).min(size.y))
					} else if images.len() > 1 {
						// Grid tiles share one height so rows stay aligned, like Discord.
						egui::vec2(size.x, size.y)
					} else {
						source * scale.clamp(f32::EPSILON, 1.0)
					};
					let (rect, _) = ui.allocate_exact_size(fitted, egui::Sense::hover());
					if artwork.is_none() {
						ui.painter().rect_filled(rect, 8, colors.raised);
					}
					let shown = if images.len() > 1 {
						egui::Rect::from_center_size(rect.center(), source * scale).intersect(rect)
					} else {
						rect
					};
					ui.put(
						shown,
						egui::Image::from_texture(*texture)
							.fit_to_exact_size(shown.size())
							.corner_radius(8),
					);
				}
			});
		}
	}
	for (index, filename) in pending.attachments.iter().enumerate() {
		if file(index).is_some_and(|file| file.preview.is_some()) {
			continue;
		}
		let kind = attachments::file_kind(filename, None);
		egui::Frame::new()
			.fill(colors.raised)
			.stroke(egui::Stroke::new(1.0, colors.border))
			.corner_radius(8)
			.inner_margin(egui::Margin::symmetric(12, 10))
			.show(ui, |ui| {
				ui.set_width(ui.available_width());
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing.x = 10.0;
					icons::inline(ui, kind.icon(), 32.0, kind.tint(&colors));
					ui.vertical(|ui| {
						ui.spacing_mut().item_spacing.y = 0.0;
						ui.add(
							egui::Label::new(
								design::medium(ui, filename, 14.0).color(colors.text_strong),
							)
							.truncate()
							.selectable(false),
						)
						.on_hover_text(filename);
						if let Some(file) = file(index) {
							ui.add(
								egui::Label::new(
									RichText::new(if file.spoiler {
										crate::i18n::translate("attachments-spoiler-label")
									} else {
										attachments::format_size(file.bytes)
									})
									.size(12.0)
									.color(colors.muted),
								)
								.selectable(false),
							);
						}
					});
				});
			});
	}
}

/// One compact progress card for the whole batch, with Discord's dismiss cross.
fn upload_strip(ui: &mut egui::Ui, pending: &Pending, upload: Option<&Upload>, cancel: &mut bool) {
	let colors = design::palette(ui);
	let count = pending.attachments.len();
	let title = if count == 1 {
		crate::i18n::translate_args(
			"pending-uploading-file",
			&[("name", &pending.attachments[0])],
		)
	} else {
		crate::i18n::translate_count("pending-uploading-files", count, &[])
	};
	let (fraction, detail) = match upload.and_then(|u| u.progress) {
		Some((sent, total)) if total > 0 && sent < total => (
			(sent as f32 / total as f32).clamp(0.0, 1.0),
			format!(
				"{} of {} · {}%",
				attachments::format_size(sent),
				attachments::format_size(total),
				sent.saturating_mul(100) / total
			),
		),
		Some((_, total)) if total > 0 => (1.0, crate::i18n::translate("pending-sending-message")),
		_ => (
			0.0,
			match upload {
				Some(upload) => crate::i18n::translate_args(
					"pending-preparing-upload-size",
					&[("size", &attachments::format_size(upload.bytes()))],
				),
				None => crate::i18n::translate("pending-preparing-upload"),
			},
		),
	};
	egui::Frame::new()
		.fill(colors.raised)
		.stroke(egui::Stroke::new(1.0, colors.border))
		.corner_radius(8)
		.inner_margin(egui::Margin::symmetric(12, 10))
		.show(ui, |ui| {
			ui.set_width(ui.available_width());
			ui.spacing_mut().item_spacing.y = 4.0;
			ui.horizontal(|ui| {
				ui.spacing_mut().item_spacing.x = 8.0;
				ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
					if upload.is_some()
						&& icons::button(
							ui,
							icons::Icon::Close,
							24.0,
							&crate::i18n::translate("pending-upload-strip-cancel-upload"),
						)
						.on_hover_text(crate::i18n::translate(
							"pending-upload-strip-the-message-may-already-have-reached-discord-check-the-conversation",
						))
						.clicked()
					{
						*cancel = true;
					}
					ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
						ui.vertical(|ui| {
							ui.spacing_mut().item_spacing.y = 0.0;
							ui.add(
								egui::Label::new(
									design::medium(ui, title, 14.0).color(colors.text_strong),
								)
								.truncate()
								.selectable(false),
							);
							ui.add(
								egui::Label::new(
									RichText::new(detail).size(12.0).color(colors.muted),
								)
								.truncate()
								.selectable(false),
							);
						});
					});
				});
			});
			let (bar, _) =
				ui.allocate_exact_size(egui::vec2(ui.available_width(), 6.0), egui::Sense::hover());
			ui.painter().rect_filled(bar, 3, colors.hover);
			if fraction > 0.0 {
				let fill = egui::Rect::from_min_size(
					bar.min,
					egui::vec2((bar.width() * fraction).max(6.0), bar.height()),
				);
				ui.painter().rect_filled(fill, 3, colors.accent);
			}
		});
}
