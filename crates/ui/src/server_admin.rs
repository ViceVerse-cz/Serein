//! On-demand emoji administration inside the shared server settings shell.
use crate::{avatars::Avatars, design, icons};
use client_core::{Command, State};
use egui::RichText;
use model::{Id, server_admin::Action};

struct Upload {
	name: String,
	image: String,
	animated: bool,
	texture: egui::TextureHandle,
}
enum Dialog {
	Rename { id: Id, name: String },
	Delete { id: Id, name: String },
}
#[derive(Default)]
pub(super) struct Admin {
	pub request: u64,
	files: Option<Vec<std::path::PathBuf>>,
	preparing: bool,
	uploads: Vec<Upload>,
	uploading: bool,
	submitted_upload: bool,
	error: Option<&'static str>,
	dialog: Option<Dialog>,
	dialog_submitted: bool,
}
impl Admin {
	pub fn preparing(&self) -> bool {
		self.preparing || self.uploading
	}
	pub fn has_changes(&self) -> bool {
		self.preparing || !self.uploads.is_empty() || self.dialog_submitted
	}
	pub fn queue_files(&mut self, paths: Vec<std::path::PathBuf>) {
		if self.preparing() {
			self.error = Some("server-admin-error-emoji-preparing");
			return;
		}
		if paths.len() > 10
			|| paths.iter().any(|path| path.as_os_str().len() > 32768)
			|| !self.uploads.is_empty()
		{
			self.error = Some("server-admin-error-finish-uploads");
			return;
		}
		self.files = Some(paths);
		self.preparing = true;
		self.error = None;
	}
	pub fn take_files(&mut self) -> Option<Vec<std::path::PathBuf>> {
		self.files.take()
	}
	pub fn navigation_error(&mut self) {
		self.error = Some("server-admin-error-unsaved-navigation");
	}
	pub fn accept_files(
		&mut self,
		ctx: &egui::Context,
		result: Result<Vec<(String, String, bool, egui::ColorImage)>, &'static str>,
	) {
		if !self.preparing {
			return;
		}
		self.preparing = false;
		match result {
			Err(error) => self.error = Some(error),
			Ok(files)
				if files.len() <= 10
					&& files.iter().all(|(name, data, _, image)| {
						name.len() <= 128
							&& data.len() <= model::server_admin::MAX_IMAGE_URI
							&& (1..=128).contains(&image.resolution()[0])
							&& (1..=128).contains(&image.resolution()[1])
							&& image.pixels().len() == image.resolution()[0] * image.resolution()[1]
					}) =>
			{
				self.uploads = files
					.into_iter()
					.enumerate()
					.map(|(i, (name, image, animated, preview))| Upload {
						name,
						image,
						animated,
						texture: ctx.load_texture(
							format!("server-emoji-upload-{i}"),
							preview,
							egui::TextureOptions::LINEAR,
						),
					})
					.collect();
			}
			Ok(_) => self.error = Some("server-admin-error-emoji-limits"),
		}
	}
	pub fn load(&self, state: &mut State, guild: Id) -> Option<Command> {
		if state.server_admin.pending
			|| (state.server_admin.guild == Some(guild)
				&& (state.server_admin.error.is_some() || state.server_admin.emojis.is_some()))
		{
			return None;
		}
		state.request_server_admin(guild, Action::LoadEmojis)
	}
	pub fn show(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		avatars: &mut Avatars,
		profile: &mut crate::profiles::ProfileSession,
		commands: &mut Vec<Command>,
	) {
		ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
		if self.submitted_upload && !state.server_admin.pending {
			self.submitted_upload = false;
			if state.server_admin.error.is_none() {
				if !self.uploads.is_empty() {
					self.uploads.remove(0);
				}
			} else {
				self.uploading = false;
			}
		}
		if self.dialog_submitted && !state.server_admin.pending {
			self.dialog_submitted = false;
			if state.server_admin.error.is_none() {
				self.dialog = None;
			}
		}
		if !state.can_create_guild_emoji(guild) {
			self.uploads.clear();
			self.uploading = false;
			self.preparing = false;
			self.files = None;
		}
		if self.uploading && !state.server_admin.pending {
			if let Some(upload) = self.uploads.first() {
				if let Some(command) = state.request_server_admin(
					guild,
					Action::CreateEmoji {
						name: upload.name.clone(),
						image: upload.image.clone(),
					},
				) {
					self.submitted_upload = true;
					commands.push(command);
				} else {
					self.uploading = false;
					self.error = Some("server-admin-error-emoji-upload");
				}
			} else {
				self.uploading = false;
			}
		}
		design::page_header(
			ui,
			"server-admin-emojis-emoji",
			Some("server-admin-emojis-add-custom-emoji-that-anyone-can-use-in-this-server"),
			|ui| {
				if state.can_create_guild_emoji(guild)
					&& ui
						.add_enabled_ui(
							!self.preparing()
								&& self.uploads.is_empty()
								&& !state.server_admin.pending
								&& !state.server_admin.needs_refresh,
							|ui| {
								design::button(
									ui,
									"server-admin-emojis-upload-emoji",
									design::ButtonKind::Primary,
								)
							},
						)
						.inner
						.clicked()
				{
					self.queue_files(Vec::new());
				}
			},
		);
		if let Some(error) = state.server_admin.error.or(self.error) {
			design::notice(ui, design::Level::Error, error);
			if ui
				.add_enabled(
					!state.server_admin.pending,
					egui::Button::new(crate::i18n::translate("server-admin-show-reload")),
				)
				.clicked()
				&& let Some(command) = state.request_server_admin(guild, Action::LoadEmojis)
			{
				commands.push(command);
				self.error = None;
			}
		}
		let loaded = state.server_admin.emojis.is_some();
		// A first load sketches the list where it will appear; saves and reloads keep this line.
		if state.server_admin.pending && (loaded || state.server_admin.saving) {
			ui.horizontal(|ui| {
				ui.spinner();
				ui.weak(crate::i18n::translate_if_key(
					if state.server_admin.saving {
						"server-admin-show-saving-changes"
					} else {
						"server-admin-show-loading"
					},
				));
			});
		}
		ui.add_enabled_ui(!state.server_admin.needs_refresh, |ui| {
			self.emojis(ui, state, guild, avatars, profile);
		});
		self.dialog(ui.ctx(), state, guild, commands);
	}
	fn emojis(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		avatars: &mut Avatars,
		profile: &mut crate::profiles::ProfileSession,
	) {
		if state.can_create_guild_emoji(guild) {
			design::hint(
				ui,
				"server-admin-emojis-drag-and-drop-up-to-10-images-onto-this-page",
			);
			ui.add_space(12.0);
		}
		if self.preparing {
			ui.weak(crate::i18n::translate(
				"server-admin-emojis-preparing-emoji-images",
			));
		}
		if !self.uploads.is_empty() {
			design::group(ui, "server-admin-emojis-review-uploads", |ui| {
				let mut remove = None;
				for (index, upload) in self.uploads.iter_mut().enumerate() {
					ui.push_id(index, |ui| {
						ui.horizontal(|ui| {
							ui.add(
								egui::Image::from_texture(&upload.texture)
									.fit_to_exact_size(egui::Vec2::splat(32.0)),
							);
							ui.add_enabled(
								!self.uploading,
								egui::TextEdit::singleline(&mut upload.name)
									.desired_width((ui.available_width() - 130.0).max(60.0))
									.char_limit(32),
							)
							.on_hover_text(crate::i18n::translate(
								"server-admin-emojis-emoji-name-232-letters-numbers-or-underscores",
							));
							ui.weak(crate::i18n::translate_if_key(if upload.animated {
								"server-admin-emojis-animated"
							} else {
								"server-admin-emojis-static"
							}));
							if ui
								.add_enabled(
									!self.uploading,
									egui::Button::new(crate::i18n::translate(
										"server-admin-emojis-remove",
									)),
								)
								.clicked()
							{
								remove = Some(index);
							}
						});
					});
				}
				if let Some(index) = remove {
					self.uploads.remove(index);
				}
				let valid = self
					.uploads
					.iter()
					.all(|upload| model::server_admin::valid_emoji_name(&upload.name));
				if !valid {
					design::notice(
						ui,
						design::Level::Error,
						&crate::i18n::translate(
							"server-admin-emojis-emoji-names-must-use-232-letters-numbers-or-underscores",
						),
					);
				}
				ui.horizontal(|ui| {
					if ui
						.add_enabled_ui(
							valid && !self.uploading && !state.server_admin.pending,
							|ui| {
								design::button(
									ui,
									"server-admin-emojis-upload",
									design::ButtonKind::Primary,
								)
							},
						)
						.inner
						.clicked()
					{
						self.uploading = true;
					}
					if ui
						.add_enabled_ui(!self.uploading, |ui| {
							design::button(
								ui,
								"server-admin-emojis-cancel",
								design::ButtonKind::Neutral,
							)
						})
						.inner
						.clicked()
					{
						self.uploads.clear();
					}
				});
			});
		}
		ui.add_space(24.0);
		let Some(catalog) = state.server_admin.emojis.as_ref() else {
			if first_load(state, state.server_admin.emojis.is_some()) {
				pending_emojis(ui);
			}
			return;
		};
		for animated in [false, true] {
			let count = catalog
				.items
				.iter()
				.filter(|row| row.emoji.animated == animated)
				.count();
			let limit = if animated {
				catalog.animated_limit
			} else {
				catalog.static_limit
			};
			let available = limit.map_or_else(
				|| {
					format!(
						"{count} {}",
						crate::i18n::translate("server-admin-emojis-emoji-2")
					)
				},
				|limit| {
					format!(
						"{} {}",
						limit.saturating_sub(count),
						crate::i18n::translate("server-admin-emojis-slots-available")
					)
				},
			);
			design::section(
				ui,
				if animated {
					"server-admin-emojis-animated-emoji"
				} else {
					"server-emoji-section-static"
				},
				Some(&available),
			);
			if count == 0 {
				design::card(ui, |ui| {
					design::empty_state(
						ui,
						icons::Icon::Smile,
						if animated {
							"server-emoji-empty-animated"
						} else {
							"server-emoji-empty-static"
						},
						if state.can_create_guild_emoji(guild) {
							"server-emoji-empty-detail"
						} else {
							""
						},
					);
				});
			} else {
				design::card(ui, |ui| {
					let (name_width, by_width) = emoji_table_header(ui);
					for row in catalog
						.items
						.iter()
						.filter(|row| row.emoji.animated == animated)
					{
						ui.push_id(row.emoji.id, |ui| {
							ui.horizontal(|ui| {
								ui.allocate_ui_with_layout(
									egui::vec2(IMAGE_COLUMN, ROW),
									egui::Layout::left_to_right(egui::Align::Center),
									|ui| {
										if let Some(image) = avatars.custom_image(
											ui.ctx(),
											row.emoji.id,
											36.0,
											state.demo,
										) {
											ui.add(image);
										}
									},
								);
								cell_text(ui, &format!(":{}:", row.emoji.name), name_width, false);
								ui.allocate_ui_with_layout(
									egui::vec2(by_width, ROW),
									egui::Layout::left_to_right(egui::Align::Center),
									|ui| {
										ui.set_max_width(by_width);
										if let Some(user) = &row.uploader {
											let avatar = avatars.show(ui, user, 24.0, state.demo);
											profile.person_click(ui, &avatar, None, user);
											ui.add(egui::Label::new(&user.name).truncate());
										} else {
											ui.weak(crate::i18n::translate(
												"server-admin-emojis-unknown",
											));
										}
									},
								);
								if state.can_edit_guild_emoji(guild, row.emoji.id) {
									let button = icons::button(
										ui,
										icons::Icon::More,
										24.0,
										&crate::i18n::translate(
											"server-admin-emojis-emoji-actions",
										),
									);
									crate::menu::dropdown_end(&button, |ui| {
										if ui
											.add(
												crate::menu::Item::key(
													"server-admin-emojis-rename",
												)
												.icon(icons::Icon::Pencil),
											)
											.clicked()
										{
											self.dialog = Some(Dialog::Rename {
												id: row.emoji.id,
												name: row.emoji.name.clone(),
											});
											ui.close();
										}
										if ui
											.add(
												crate::menu::Item::key(
													"server-admin-emojis-delete-emoji",
												)
												.icon(icons::Icon::Trash)
												.danger(),
											)
											.clicked()
										{
											self.dialog = Some(Dialog::Delete {
												id: row.emoji.id,
												name: row.emoji.name.clone(),
											});
											ui.close();
										}
									});
								}
							});
						});
					}
				});
			}
			ui.add_space(24.0);
		}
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
		let mut close = false;
		let mut action = None;
		let ready = !state.server_admin.pending && !state.server_admin.needs_refresh;
		let (title, subtitle) = match &*dialog {
			Dialog::Rename { .. } => (
				crate::i18n::translate("server-admin-rename-emoji-title"),
				crate::i18n::translate("server-admin-rename-emoji-subtitle"),
			),
			Dialog::Delete { name, .. } => (
				crate::i18n::translate("server-admin-delete-emoji-title"),
				crate::i18n::translate_args(
					"server-admin-delete-emoji-subtitle",
					&[("name", name)],
				),
			),
		};
		let destructive = matches!(&*dialog, Dialog::Delete { .. });
		let mut builder = crate::dialog::Dialog::new("server-admin-confirmation", title)
			.subtitle(subtitle)
			.width(440.0);
		if destructive {
			builder = builder.danger();
		}
		let response = builder.show(ctx, |d| {
			d.content(|ui| {
				ui.spacing_mut().item_spacing.y = 10.0;
				match dialog {
					Dialog::Rename { name, .. } => {
						let label = crate::dialog::label(ui, "server-admin-dialog-emoji-name");
						crate::dialog::input(ui, egui::TextEdit::singleline(name).char_limit(32))
							.labelled_by(label.id);
					}
					Dialog::Delete { .. } => {}
				}
				if let Some(error) = state.server_admin.error {
					crate::dialog::notice(ui, crate::dialog::Level::Error, error);
				}
			});
			d.footer(|ui| {
				let kind = if destructive {
					crate::dialog::Action::Danger
				} else {
					crate::dialog::Action::Primary
				};
				match dialog {
					Dialog::Rename { id, name } => {
						ui.add_enabled_ui(
							ready
								&& state.can_edit_guild_emoji(guild, *id)
								&& model::server_admin::valid_emoji_name(name),
							|ui| {
								if crate::dialog::action(ui, "server-admin-dialog-save", kind)
									.clicked()
								{
									action = Some(Action::RenameEmoji {
										id: *id,
										name: name.clone(),
									});
								}
							},
						);
					}
					Dialog::Delete { id, .. } => {
						ui.add_enabled_ui(ready && state.can_edit_guild_emoji(guild, *id), |ui| {
							if crate::dialog::action(ui, "server-admin-dialog-delete-emoji", kind)
								.clicked()
							{
								action = Some(Action::DeleteEmoji { id: *id });
							}
						});
					}
				}
				ui.add_enabled_ui(!state.server_admin.saving, |ui| {
					close |= crate::dialog::action(
						ui,
						"server-admin-dialog-cancel",
						crate::dialog::Action::Neutral,
					)
					.clicked();
				});
			});
		});
		if let Some(action) = action
			&& let Some(command) = state.request_server_admin(guild, action)
		{
			commands.push(command);
			self.dialog_submitted = true;
		}
		if close || (response.close && !state.server_admin.saving) {
			self.dialog = None;
		}
	}
}
/// Height of an emoji table row, and of the table's heading row.
const ROW: f32 = 44.0;
const HEADING_ROW: f32 = 32.0;
/// Width of the emoji table's image column.
const IMAGE_COLUMN: f32 = 44.0;
/// An emoji section's table headings and separator; returns the name and uploader widths.
fn emoji_table_header(ui: &mut egui::Ui) -> (f32, f32) {
	let width = ui.available_width();
	let name_width = ((width - 116.0) * 0.47).max(60.0);
	let by_width = (width - name_width - 116.0).max(40.0);
	ui.horizontal(|ui| {
		cell_text(ui, "server-admin-emojis-image", IMAGE_COLUMN, true);
		cell_text(ui, "server-admin-emojis-name", name_width, true);
		cell_text(ui, "server-admin-emojis-uploaded-by", by_width, true);
	});
	ui.separator();
	(name_width, by_width)
}

/// Whether a server settings page waits on its first data, not yet `loaded`, rather than on a
/// save or a reload. A first load is sketched in place; saves and reloads keep their spinner line.
pub(crate) fn first_load(state: &State, loaded: bool) -> bool {
	state.server_admin.pending && !state.server_admin.saving && !loaded
}

/// Height of the 12px cell text, which sits at the top of its cell.
fn cell_line(ui: &egui::Ui) -> f32 {
	ui.fonts_mut(|fonts| fonts.row_height(&egui::FontId::proportional(12.0)))
}

/// Both emoji sections while the catalog loads: each real title over its slot count and a
/// card with the real table headings and two rows of image, name and uploader.
fn pending_emojis(ui: &mut egui::Ui) {
	use crate::skeleton::{bar, block, custom, width_factor};
	use egui::vec2;
	const ROWS: usize = 2;
	let colors = design::palette(ui);
	let mut label = crate::i18n::translate("server-admin-show-loading");
	let help = ui.fonts_mut(|fonts| fonts.row_height(&egui::FontId::proportional(13.0)));
	let line = cell_line(ui);
	let gap = ui.spacing().item_spacing.x;
	for (section, title) in [
		"server-emoji-section-static",
		"server-admin-emojis-animated-emoji",
	]
	.into_iter()
	.enumerate()
	{
		// The section heading, with its slot count as a placeholder line.
		ui.label(design::medium(ui, crate::i18n::translate(title), 16.0).color(colors.text_strong));
		custom(
			ui,
			&std::mem::take(&mut label),
			vec2(ui.available_width(), help),
			|painter, rect, fill| {
				bar(
					painter,
					fill,
					rect.min + vec2(0.0, (help - 10.0) * 0.5),
					vec2(104.0, 10.0),
				);
			},
		);
		ui.add_space(6.0);
		design::card(ui, |ui| {
			let (name_width, _) = emoji_table_header(ui);
			for row in 0..ROWS {
				custom(
					ui,
					"",
					vec2(ui.available_width(), ROW),
					|painter, rect, fill| {
						let factor = width_factor(section * ROWS + row);
						block(
							painter,
							fill,
							egui::Rect::from_min_size(
								rect.min + vec2(0.0, (ROW - 36.0) * 0.5),
								vec2(36.0, 36.0),
							),
							8.0,
						);
						let name = IMAGE_COLUMN + gap;
						bar(
							painter,
							fill,
							rect.min + vec2(name, (line - 10.0) * 0.5),
							vec2((name_width * 0.4 * factor).max(40.0), 10.0),
						);
						bar(
							painter,
							fill,
							rect.min + vec2(name + name_width + gap, ROW * 0.5 - 6.0),
							vec2(80.0 + 40.0 * factor, 12.0),
						);
					},
				);
			}
		});
		ui.add_space(24.0);
	}
}

fn cell_text(ui: &mut egui::Ui, text: &str, width: f32, heading: bool) {
	let translated = heading.then(|| crate::i18n::translate_if_key(text));
	let text = translated.as_deref().unwrap_or(text);
	ui.allocate_ui_with_layout(
		egui::vec2(width, if heading { HEADING_ROW } else { ROW }),
		egui::Layout::left_to_right(egui::Align::Center),
		|ui| {
			ui.set_width(width);
			ui.set_min_height(if heading { HEADING_ROW } else { ROW });
			ui.vertical(|ui| {
				ui.set_width(width);
				ui.spacing_mut().item_spacing.y = 0.0;
				for line in text.lines().take(2) {
					ui.add(
						egui::Label::new(if heading {
							design::semibold(ui, line, 11.0)
						} else {
							RichText::new(line).size(12.0)
						})
						.truncate(),
					)
					.on_hover_text(text);
				}
			});
		},
	);
}
