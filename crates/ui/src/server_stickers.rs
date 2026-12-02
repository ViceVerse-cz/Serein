//! Native server sticker catalog and bounded create/edit/delete flows.
use crate::{avatars::Avatars, design, icons};
use client_core::{Command, State};
use egui::RichText;
use model::{Id, server_admin::Action};

pub(super) type PreparedSticker = (String, String, Vec<u8>, egui::ColorImage);

struct Upload {
	name: String,
	description: String,
	tags: String,
	filename: String,
	file: Vec<u8>,
	texture: egui::TextureHandle,
}

enum Dialog {
	Edit {
		id: Id,
		name: String,
		description: String,
		tags: String,
	},
	Delete {
		id: Id,
		name: String,
	},
}

#[derive(Default)]
pub(super) struct StickersUi {
	pub request: u64,
	choosing: bool,
	request_started: bool,
	upload: Option<Upload>,
	submitted_upload: bool,
	dialog: Option<Dialog>,
	dialog_submitted: bool,
	error: Option<&'static str>,
}

impl StickersUi {
	pub fn has_changes(&self) -> bool {
		self.choosing || self.upload.is_some() || self.dialog_submitted
	}

	pub fn load(&mut self, state: &mut State, guild: Id) -> Option<Command> {
		if state.server_admin.pending
			|| (state.server_admin.guild == Some(guild)
				&& (state.server_admin.error.is_some() || state.server_admin.stickers.is_some()))
		{
			return None;
		}
		state.request_server_admin(guild, Action::LoadStickers)
	}

	pub fn choose(&mut self) {
		if self.upload.is_none() && !self.choosing {
			self.choosing = true;
			self.error = None;
		}
	}

	pub fn take_request(&mut self) -> bool {
		if !self.choosing || self.request_started {
			return false;
		}
		self.request_started = true;
		true
	}

	pub fn accept(
		&mut self,
		ctx: &egui::Context,
		result: Result<Option<PreparedSticker>, &'static str>,
	) {
		if !self.choosing || !self.request_started {
			return;
		}
		self.choosing = false;
		self.request_started = false;
		match result {
			Ok(Some((name, filename, file, preview))) if file.len() <= 512 * 1024 => {
				self.upload = Some(Upload {
					name,
					description: String::new(),
					tags: String::new(),
					filename,
					file,
					texture: ctx.load_texture(
						"server-sticker-upload",
						preview,
						egui::TextureOptions::LINEAR,
					),
				});
			}
			Ok(Some(_)) => self.error = Some("server-stickers-error-too-large"),
			Ok(None) => {}
			Err(error) => self.error = Some(error),
		}
	}

	pub fn show(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		avatars: &mut Avatars,
		commands: &mut Vec<Command>,
	) {
		if self.submitted_upload && !state.server_admin.pending {
			self.submitted_upload = false;
			if state.server_admin.error.is_none() {
				self.upload = None;
			}
		}
		if self.dialog_submitted && !state.server_admin.pending {
			self.dialog_submitted = false;
			if state.server_admin.error.is_none() {
				self.dialog = None;
			}
		}
		if !state.can_create_guild_sticker(guild) {
			self.upload = None;
			self.choosing = false;
			self.request_started = false;
		}

		design::page_header(
			ui,
			"server-stickers-show-stickers",
			Some("server-stickers-show-add-custom-stickers-for-members-to-use-in-this-server"),
			|ui| {
				if state.can_create_guild_sticker(guild)
					&& ui
						.add_enabled_ui(
							!self.choosing && self.upload.is_none() && !state.server_admin.pending,
							|ui| {
								design::button(
									ui,
									"server-stickers-show-upload-sticker",
									design::ButtonKind::Primary,
								)
							},
						)
						.inner
						.clicked()
				{
					self.choose();
				}
			},
		);
		if let Some(error) = state.server_admin.error.or(self.error) {
			design::notice(ui, design::Level::Error, error);
			if ui
				.add_enabled(
					!state.server_admin.pending,
					egui::Button::new(crate::i18n::translate("server-stickers-show-reload")),
				)
				.clicked()
				&& let Some(command) = state.request_server_admin(guild, Action::LoadStickers)
			{
				commands.push(command);
				self.error = None;
			}
		}
		// A first load shows placeholder cards where the catalog will be listed.
		let placeholder =
			crate::server_admin::first_load(state, state.server_admin.stickers.is_some());
		if state.server_admin.pending && !placeholder {
			ui.horizontal(|ui| {
				ui.spinner();
				ui.weak(crate::i18n::translate_if_key(
					if state.server_admin.saving {
						"server-stickers-show-saving-changes"
					} else {
						"server-stickers-show-loading"
					},
				));
			});
		}

		if state.can_create_guild_sticker(guild) {
			design::hint(
				ui,
				"server-stickers-show-static-png-jpeg-and-webp-artwork-is-supported-up-to",
			);
			ui.add_space(12.0);
		}
		if self.choosing {
			ui.weak(crate::i18n::translate(
				"server-stickers-show-preparing-sticker-artwork",
			));
		}
		if let Some(upload) = &mut self.upload {
			let mut cancel_upload = false;
			design::group(ui, "server-stickers-show-review-sticker", |ui| {
				ui.horizontal(|ui| {
					ui.add(
						egui::Image::from_texture(&upload.texture)
							.fit_to_exact_size(egui::Vec2::splat(96.0)),
					);
					ui.vertical(|ui| {
						crate::dialog::label(ui, "server-stickers-show-name");
						ui.add(
							egui::TextEdit::singleline(&mut upload.name)
								.align(egui::Align2::LEFT_CENTER)
								.char_limit(30),
						);
						crate::dialog::label(ui, "server-stickers-show-related-emoji");
						ui.add(
							egui::TextEdit::singleline(&mut upload.tags)
								.align(egui::Align2::LEFT_CENTER)
								.hint_text(crate::i18n::translate(
									"server-stickers-show-for-example",
								))
								.char_limit(200),
						);
					});
				});
				crate::dialog::label(ui, "server-stickers-show-description-optional");
				ui.add(
					egui::TextEdit::singleline(&mut upload.description)
						.align(egui::Align2::LEFT_CENTER)
						.char_limit(100),
				);
				let valid = valid_fields(&upload.name, &upload.description, &upload.tags);
				if !valid {
					design::notice(
						ui,
						design::Level::Error,
						&crate::i18n::translate(
							"server-stickers-show-use-a-230-character-name-an-optional-description-up-to",
						),
					);
				}
				ui.horizontal(|ui| {
					if ui
						.add_enabled_ui(valid && !state.server_admin.pending, |ui| {
							design::button(
								ui,
								"server-stickers-show-upload",
								design::ButtonKind::Primary,
							)
						})
						.inner
						.clicked()
						&& let Some(command) = state.request_server_admin(
							guild,
							Action::CreateSticker {
								name: upload.name.trim().to_owned(),
								description: upload.description.trim().to_owned(),
								tags: upload.tags.trim().to_owned(),
								filename: upload.filename.clone(),
								content_type: "image/png".into(),
								file: upload.file.clone(),
							},
						) {
						self.submitted_upload = true;
						commands.push(command);
					}
					if ui
						.add_enabled_ui(!state.server_admin.pending, |ui| {
							design::button(
								ui,
								"server-stickers-show-cancel",
								design::ButtonKind::Neutral,
							)
						})
						.inner
						.clicked()
					{
						cancel_upload = true;
					}
				});
			});
			if cancel_upload {
				self.upload = None;
			}
		}

		ui.add_space(24.0);
		let Some(catalog) = state.server_admin.stickers.as_ref() else {
			if placeholder {
				catalog_placeholder(ui);
			}
			return;
		};
		let count = catalog.items.len();
		let usage = catalog.limit.map_or_else(
			|| {
				format!(
					"{count} {}",
					crate::i18n::translate("server-stickers-show-stickers-2")
				)
			},
			|limit| {
				format!(
					"{} {} {limit} {}",
					count.min(limit),
					crate::i18n::translate("server-stickers-show-of"),
					crate::i18n::translate("server-stickers-show-slots-used")
				)
			},
		);
		design::section(ui, "server-stickers-show-your-stickers", Some(&usage));
		if catalog.items.is_empty() {
			design::card(ui, |ui| {
				design::empty_state(
					ui,
					icons::Icon::Smile,
					"server-stickers-show-no-custom-stickers-yet",
					if state.can_create_guild_sticker(guild) {
						"server-stickers-empty-detail"
					} else {
						""
					},
				);
			});
		} else {
			let available = ui.available_width();
			let columns = grid_columns(available);
			egui::Grid::new("server-sticker-grid")
				.num_columns(columns)
				.spacing(egui::Vec2::splat(CARD_GAP))
				.show(ui, |ui| {
					for (index, row) in catalog.items.iter().enumerate() {
						ui.push_id(row.sticker.id, |ui| {
							egui::Frame::new()
								.fill(design::palette(ui).raised)
								.stroke(egui::Stroke::new(1.0, design::palette(ui).border))
								.corner_radius(10)
								.inner_margin(10)
								.show(ui, |ui| {
									ui.set_width(card_inner_width(available, columns));
									ui.vertical_centered(|ui| {
										avatars.sticker_image(
											ui,
											&row.sticker,
											egui::Vec2::splat(ART),
											state.demo,
										);
										ui.add(
											egui::Label::new(design::medium(
												ui,
												&row.sticker.name,
												14.0,
											))
											.truncate(),
										);
										if let Some(user) = &row.uploader {
											ui.add(
												egui::Label::new(
													RichText::new(format!(
														"{} {}",
														crate::i18n::translate(
															"server-stickers-show-by"
														),
														user.name
													))
													.size(12.0)
													.color(design::palette(ui).muted),
												)
												.truncate(),
											);
										}
										if state.can_edit_guild_sticker(guild, row.sticker.id) {
											let button = icons::button(
												ui,
												icons::Icon::More,
												ACTIONS,
												&crate::i18n::translate(
													"server-stickers-show-sticker-actions",
												),
											);
											egui::Popup::menu(&button).show(|ui| {
												if ui
													.button(crate::i18n::translate(
														"server-stickers-show-edit",
													))
													.clicked()
												{
													self.dialog = Some(Dialog::Edit {
														id: row.sticker.id,
														name: row.sticker.name.clone(),
														description: row
															.sticker
															.description
															.clone(),
														tags: row.sticker.tags.clone(),
													});
													ui.close();
												}
												if ui
													.button(
														RichText::new(crate::i18n::translate(
															"server-stickers-show-delete-sticker",
														))
														.color(design::palette(ui).danger),
													)
													.clicked()
												{
													self.dialog = Some(Dialog::Delete {
														id: row.sticker.id,
														name: row.sticker.name.clone(),
													});
													ui.close();
												}
											});
										}
									});
								});
						});
						if (index + 1) % columns == 0 {
							ui.end_row();
						}
					}
				});
		}
		self.dialog(ui.ctx(), state, guild, commands);
	}

	fn dialog(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		let Some(dialog) = &mut self.dialog else {
			return;
		};
		let (title, subtitle, danger) = match dialog {
			Dialog::Edit { .. } => (
				"server-stickers-edit-title",
				"server-stickers-edit-subtitle".to_owned(),
				false,
			),
			Dialog::Delete { name, .. } => (
				"server-stickers-delete-title",
				crate::i18n::translate_args("server-stickers-delete-message", &[("name", name)]),
				true,
			),
		};
		let mut action = None;
		let mut cancel = false;
		let mut builder = crate::dialog::Dialog::new("server-sticker-dialog", title)
			.subtitle(subtitle)
			.width(440.0);
		if danger {
			builder = builder.danger();
		}
		let response = builder.show(ctx, |dialog_ui| {
			dialog_ui.content(|ui| match dialog {
				Dialog::Edit {
					name,
					description,
					tags,
					..
				} => {
					let label = crate::dialog::label(ui, "server-stickers-dialog-name");
					crate::dialog::input(
						ui,
						egui::TextEdit::singleline(name)
							.align(egui::Align2::LEFT_CENTER)
							.char_limit(30),
					)
					.labelled_by(label.id);
					ui.add_space(12.0);
					let label =
						crate::dialog::label(ui, "server-stickers-dialog-description-optional");
					crate::dialog::input(
						ui,
						egui::TextEdit::singleline(description)
							.align(egui::Align2::LEFT_CENTER)
							.char_limit(100),
					)
					.labelled_by(label.id);
					ui.add_space(12.0);
					let label = crate::dialog::label(ui, "server-stickers-dialog-related-emoji");
					crate::dialog::input(
						ui,
						egui::TextEdit::singleline(tags)
							.align(egui::Align2::LEFT_CENTER)
							.char_limit(200),
					)
					.labelled_by(label.id);
				}
				Dialog::Delete { .. } => {}
			});
			dialog_ui.footer(|ui| {
				match dialog {
					Dialog::Edit {
						id,
						name,
						description,
						tags,
					} => {
						if ui
							.add_enabled_ui(
								!state.server_admin.pending
									&& state.can_edit_guild_sticker(guild, *id)
									&& valid_fields(name, description, tags),
								|ui| {
									crate::dialog::action(
										ui,
										"server-stickers-dialog-save",
										crate::dialog::Action::Primary,
									)
								},
							)
							.inner
							.clicked()
						{
							action = Some(Action::EditSticker {
								id: *id,
								name: name.trim().to_owned(),
								description: description.trim().to_owned(),
								tags: tags.trim().to_owned(),
							});
						}
					}
					Dialog::Delete { id, .. } => {
						if ui
							.add_enabled_ui(
								!state.server_admin.pending
									&& state.can_edit_guild_sticker(guild, *id),
								|ui| {
									crate::dialog::action(
										ui,
										"server-stickers-dialog-delete-sticker",
										crate::dialog::Action::Danger,
									)
								},
							)
							.inner
							.clicked()
						{
							action = Some(Action::DeleteSticker { id: *id });
						}
					}
				}
				cancel = crate::dialog::action(
					ui,
					"server-stickers-dialog-cancel",
					crate::dialog::Action::Neutral,
				)
				.clicked();
			});
		});
		if let Some(action) = action.and_then(|action| state.request_server_admin(guild, action)) {
			self.dialog_submitted = true;
			commands.push(action);
		}
		if (response.close || cancel) && !self.dialog_submitted {
			self.dialog = None;
		}
	}
}

/// Space between catalog cards, across and down.
const CARD_GAP: f32 = 10.0;
/// A catalog card's 10px inner margin and 1px stroke on both sides.
const CARD_FRAME: f32 = 22.0;
/// Side of a catalog card's sticker artwork.
const ART: f32 = 104.0;
/// The actions button under an editable sticker's name.
const ACTIONS: f32 = 22.0;
/// Rows of placeholder cards while the catalog loads.
const PLACEHOLDER_ROWS: usize = 2;

fn grid_columns(available: f32) -> usize {
	((available / 190.0).floor() as usize).clamp(1, 4)
}

/// Content width of a catalog card in a grid of `columns`, inside its [`CARD_FRAME`].
fn card_inner_width(available: f32, columns: usize) -> f32 {
	((available - CARD_GAP * columns.saturating_sub(1) as f32) / columns as f32 - CARD_FRAME)
		.max(120.0)
}

/// The catalog while its first load is pending: the section title, then a placeholder for its
/// usage line and two rows of cards, laid out like [`design::section`] and the sticker grid.
/// Cards show their frame, the in-flight artwork square and the name. They are as tall as an
/// administrator's cards, whose uploader line and actions button the catalog lists too.
fn catalog_placeholder(ui: &mut egui::Ui) {
	let colors = design::palette(ui);
	// Mirrors `design::section`'s title, help line and closing space; keep the two in sync.
	ui.label(
		design::medium(
			ui,
			crate::i18n::translate("server-stickers-show-your-stickers"),
			16.0,
		)
		.color(colors.text_strong),
	);
	let spacing = ui.spacing().item_spacing.y;
	let medium = design::medium_family(ui.ctx());
	let (usage, name, uploader) = ui.fonts_mut(|fonts| {
		(
			fonts.row_height(&egui::FontId::proportional(13.0)),
			fonts.row_height(&egui::FontId::new(14.0, medium)),
			fonts.row_height(&egui::FontId::proportional(12.0)),
		)
	});
	let available = ui.available_width();
	let columns = grid_columns(available);
	let card = egui::vec2(
		card_inner_width(available, columns) + CARD_FRAME,
		CARD_FRAME + ART + spacing + name + spacing + uploader + spacing + ACTIONS,
	);
	// The usage line, then `design::section`'s closing space before the grid.
	let grid_top = usage + spacing + 6.0;
	let size = egui::vec2(
		available,
		grid_top + PLACEHOLDER_ROWS as f32 * (card.y + CARD_GAP) - CARD_GAP,
	);
	crate::skeleton::custom(
		ui,
		&crate::i18n::translate("server-stickers-show-loading"),
		size,
		|painter, rect, fill| {
			crate::skeleton::bar(
				painter,
				fill,
				egui::pos2(rect.left(), rect.top() + (usage - 10.0) * 0.5),
				egui::vec2(120.0, 10.0),
			);
			for index in 0..columns * PLACEHOLDER_ROWS {
				let (row, column) = (index / columns, index % columns);
				let frame = egui::Rect::from_min_size(
					rect.min
						+ egui::vec2(
							column as f32 * (card.x + CARD_GAP),
							grid_top + row as f32 * (card.y + CARD_GAP),
						),
					card,
				);
				crate::skeleton::outline(painter, fill, frame, 10.0);
				let inner = frame.shrink(CARD_FRAME * 0.5);
				// Artwork in flight paints this inset square.
				let art = egui::Rect::from_min_size(
					egui::pos2(inner.center().x - ART * 0.5, inner.top()),
					egui::Vec2::splat(ART),
				);
				crate::skeleton::block(painter, fill, art.shrink(8.0), 8.0);
				let width = inner.width() * 0.55 * crate::skeleton::width_factor(index);
				crate::skeleton::bar(
					painter,
					fill,
					egui::pos2(
						inner.center().x - width * 0.5,
						art.bottom() + spacing + (name - 12.0) * 0.5,
					),
					egui::vec2(width, 12.0),
				);
			}
		},
	);
}

fn valid_fields(name: &str, description: &str, tags: &str) -> bool {
	(2..=30).contains(&name.trim().chars().count())
		&& description.trim().chars().count() <= 100
		&& (1..=200).contains(&tags.trim().chars().count())
		&& !name
			.chars()
			.chain(description.chars())
			.chain(tags.chars())
			.any(char::is_control)
}

#[cfg(test)]
mod tests {
	#[test]
	fn sticker_fields_are_bounded_and_require_related_emoji() {
		assert!(super::valid_fields("ratta", "A small rat", "🐀"));
		assert!(!super::valid_fields("x", "", "🐀"));
		assert!(!super::valid_fields("ratta", "", ""));
		assert!(!super::valid_fields("ratta", "", "x\n"));
	}
}
