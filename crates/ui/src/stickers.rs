//! Sticker browsing shares the composer popout and the bounded image working set.
use crate::{avatars::Avatars, design};
use client_core::State;
use model::{Id, Sticker};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Group {
	Recent,
	Guild(Id),
	Pack(Id),
}

#[derive(Default)]
pub(crate) struct Browser {
	pub query: String,
	pub target: Option<Group>,
	/// The section at the top of the grid, marked in the rail.
	active: Option<Group>,
}

struct Section<'a> {
	id: Group,
	name: std::borrow::Cow<'a, str>,
	stickers: &'a [Sticker],
}

/// Sections in display order: recents, then the current server's stickers, then the
/// other servers in `state.guilds` order, then standard packs.
fn sections(state: &State, current: Option<Id>) -> Vec<Section<'_>> {
	let mut sections = Vec::new();
	if !state.stickers.recent.is_empty() {
		sections.push(Section {
			id: Group::Recent,
			name: crate::i18n::translate("stickers-recently-used").into(),
			stickers: &state.stickers.recent,
		});
	}
	let ordered = state
		.guilds
		.iter()
		.filter(|guild| Some(guild.id) == current)
		.chain(
			state
				.guilds
				.iter()
				.filter(|guild| Some(guild.id) != current),
		)
		.filter_map(|guild| {
			let stickers = guild
				.stickers
				.as_deref()
				.filter(|items| !items.is_empty())?;
			Some(Section {
				id: Group::Guild(guild.id),
				name: guild.name.as_str().into(),
				stickers,
			})
		});
	sections.extend(ordered);
	sections.extend(state.stickers.packs.iter().map(|pack| Section {
		id: Group::Pack(pack.id),
		name: pack.name.as_str().into(),
		stickers: &pack.stickers,
	}));
	sections
}

/// The server or pack a sticker comes from, also when it is listed under the recents.
fn source<'a>(state: &'a State, sticker: &Sticker) -> Option<&'a str> {
	if let Some(id) = sticker.guild_id {
		return state.guild(id).map(|guild| guild.name.as_str());
	}
	state
		.stickers
		.packs
		.iter()
		.find(|pack| Some(pack.id) == sticker.pack_id)
		.map(|pack| pack.name.as_str())
}

fn matches(sticker: &Sticker, source: &str, query: &str) -> bool {
	query.is_empty()
		|| [&sticker.name, &sticker.tags, source]
			.iter()
			.any(|text| text.to_lowercase().contains(query))
}

/// Stickers across the grid, as in Discord.
const COLUMNS: usize = 4;
const GAP: f32 = 8.0;
const HEADER: f32 = 32.0;
const RAIL_ICON: f32 = 32.0;

/// What the pointer or keyboard is on, for the picker's footer.
pub(crate) struct Hovered {
	pub sticker: Sticker,
	pub source: String,
	pub guild: Option<Id>,
}

impl Hovered {
	pub fn caption(&self) -> String {
		crate::i18n::translate_args("stickers-from-source", &[("source", &self.source)])
	}
}

/// A choice made in the browser.
pub(crate) enum Choice {
	Send(Sticker),
	/// Upload a sticker to this server.
	Add(Id),
}

impl Browser {
	pub fn focus(&mut self, sticker: &Sticker) {
		self.query.clear();
		self.target = sticker
			.guild_id
			.map(Group::Guild)
			.or(sticker.pack_id.map(Group::Pack));
	}

	/// `rail` holds the sources, `body` their stickers.
	#[allow(clippy::too_many_arguments)] // The picker's areas and shared state.
	pub fn show(
		&mut self,
		ui: &mut egui::Ui,
		rail: egui::Rect,
		body: egui::Rect,
		state: &State,
		current: Option<Id>,
		avatars: &mut Avatars,
		hovered: &mut Option<Hovered>,
		image_fallback: bool,
	) -> Option<Choice> {
		let sections = sections(state, current);
		ui.scope_builder(
			egui::UiBuilder::new()
				.max_rect(rail)
				.layout(egui::Layout::top_down(egui::Align::Center)),
			|ui| self.rail(ui, state, &sections, avatars),
		);
		ui.scope_builder(
			egui::UiBuilder::new()
				.max_rect(body)
				.layout(egui::Layout::top_down(egui::Align::Min)),
			|ui| {
				self.grid(
					ui,
					state,
					current,
					&sections,
					avatars,
					hovered,
					image_fallback,
				)
			},
		)
		.inner
	}

	fn rail(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		sections: &[Section<'_>],
		avatars: &mut Avatars,
	) {
		let colors = design::palette(ui);
		let edge = ui.max_rect().left();
		ui.spacing_mut().item_spacing.y = 0.0;
		egui::ScrollArea::vertical()
			.id_salt("sticker-rail")
			.auto_shrink([false, false])
			.scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
			.show(ui, |ui| {
				ui.add_space(4.0);
				for (index, section) in sections.iter().enumerate() {
					// The servers end where the standard packs begin.
					if index > 0
						&& matches!(section.id, Group::Pack(_))
						&& !matches!(sections[index - 1].id, Group::Pack(_))
					{
						let (line, _) =
							ui.allocate_exact_size(egui::vec2(24.0, 9.0), egui::Sense::hover());
						ui.painter().hline(
							line.x_range(),
							line.center().y,
							egui::Stroke::new(1.0, colors.border),
						);
					}
					let (cell, response) = ui.allocate_exact_size(
						egui::vec2(ui.available_width(), RAIL_ICON + 8.0),
						egui::Sense::click(),
					);
					let active = self.active == Some(section.id);
					let hot = response.hovered() || response.has_focus();
					if ui.is_rect_visible(cell) {
						let icon = egui::Rect::from_center_size(
							cell.center(),
							egui::Vec2::splat(RAIL_ICON),
						);
						match section.id {
							Group::Guild(id) => {
								if let Some(guild) = state.guild(id) {
									avatars.paint_guild(ui, guild, icon, state.demo, 10);
								}
							}
							Group::Pack(_) if !section.stickers.is_empty() => {
								let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(icon));
								avatars.paint_sticker(
									&mut inner,
									&section.stickers[0],
									icon,
									state.demo,
								);
							}
							_ => crate::icons::paint(
								ui.painter(),
								if section.id == Group::Recent {
									crate::icons::Icon::Clock
								} else {
									crate::icons::Icon::Sticker
								},
								icon.shrink(5.0),
								if active || hot {
									colors.text_strong
								} else {
									colors.muted
								},
							),
						}
						let height = if active {
							24.0
						} else if hot {
							12.0
						} else {
							0.0
						};
						let height = ui.ctx().animate_value_with_time(
							response.id,
							height,
							crate::motion::time(ui.ctx(), 0.1),
						);
						if height > 1.0 {
							ui.painter().rect_filled(
								egui::Rect::from_min_size(
									egui::pos2(edge, cell.center().y - height * 0.5),
									egui::vec2(3.0, height),
								),
								egui::CornerRadius {
									nw: 0,
									sw: 0,
									ne: 3,
									se: 3,
								},
								colors.text_strong,
							);
						}
					}
					response.widget_info(|| {
						egui::WidgetInfo::selected(
							egui::Role::Button,
							ui.is_enabled(),
							active,
							section.name.as_ref(),
						)
					});
					if response.clicked() {
						self.target = Some(section.id);
						self.query.clear();
					}
					response
						.on_hover_cursor(egui::CursorIcon::PointingHand)
						.on_hover_text(section.name.as_ref());
				}
				ui.add_space(4.0);
			});
	}

	#[allow(clippy::too_many_arguments)] // The picker's shared state.
	fn grid(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		current: Option<Id>,
		sections: &[Section<'_>],
		avatars: &mut Avatars,
		hovered: &mut Option<Hovered>,
		image_fallback: bool,
	) -> Option<Choice> {
		let colors = design::palette(ui);
		let query = self.query.trim().to_lowercase();
		let mut chosen = None;
		let mut results = 0;
		let mut active = None;
		ui.spacing_mut().item_spacing = egui::Vec2::splat(GAP);
		egui::ScrollArea::vertical()
			.id_salt("sticker-groups")
			.auto_shrink([false, false])
			.show(ui, |ui| {
				// The bar floats over the trailing margin, never over a sticker.
				let width = ui.available_width() - GAP;
				ui.set_max_width(width);
				let size = ((width - (COLUMNS - 1) as f32 * GAP) / COLUMNS as f32).floor();
				let viewport = ui.clip_rect();
				for section in sections {
					// Bound search result allocation independently of the account catalog.
					let matching: Vec<_> = section
						.stickers
						.iter()
						.filter(|s| matches(s, &section.name, &query))
						.take(if query.is_empty() {
							500
						} else {
							500usize.saturating_sub(results)
						})
						.collect();
					if !query.is_empty() && matching.is_empty() {
						continue;
					}
					results += matching.len();
					let target = self.target == Some(section.id);
					let mut collapse =
						egui::collapsing_header::CollapsingState::load_with_default_open(
							ui.ctx(),
							ui.make_persistent_id(section.id),
							true,
						);
					if target {
						collapse.set_open(true);
					}
					let header =
						section_header(ui, state, section, collapse.openness(ui.ctx()), avatars);
					if header.clicked() {
						collapse.toggle(ui);
					}
					if target {
						header.scroll_to_me(Some(egui::Align::Min));
						self.target = None;
					}
					collapse.show_body_unindented(ui, |ui| {
						let add = match section.id {
							Group::Guild(id) if query.is_empty() && Some(id) == current => {
								state.can_open_sticker_settings(id).then_some(id)
							}
							_ => None,
						};
						let cells = matching.len() + usize::from(add.is_some());
						for first in (0..cells).step_by(COLUMNS) {
							if !ui.is_rect_visible(egui::Rect::from_min_size(
								ui.cursor().min,
								egui::vec2(width, size),
							)) {
								ui.allocate_space(egui::vec2(width, size));
								continue;
							}
							ui.horizontal(|ui| {
								for index in first..(first + COLUMNS).min(cells) {
									let Some(sticker) = matching.get(index) else {
										if let Some(guild) = add
											&& add_tile(ui, size).clicked()
										{
											chosen = Some(Choice::Add(guild));
										}
										continue;
									};
									ui.push_id(sticker.id, |ui| {
										let enabled = state.can_send_sticker(sticker)
											|| (image_fallback
												&& sticker.valid()
												&& sticker.available
												&& state.selected.is_some_and(|channel| {
													state.can_send(channel)
												}));
										let response = ui
											.add_enabled_ui(enabled, |ui| {
												avatars.sticker_tile(
													ui,
													sticker,
													egui::Vec2::splat(size),
													4.0,
													state.demo,
												)
											})
											.inner;
										if response.contains_pointer() || response.has_focus() {
											*hovered = Some(Hovered {
												sticker: (*sticker).clone(),
												source: source(state, sticker)
													.unwrap_or(section.name.as_ref())
													.to_owned(),
												guild: sticker.guild_id,
											});
										}
										if response.clicked() {
											chosen = Some(Choice::Send((*sticker).clone()));
										}
										if !enabled {
											response.on_disabled_hover_text(
												crate::i18n::translate_if_key(
													if !image_fallback
														&& state.sticker_requires_nitro(sticker)
													{
														"stickers-show-nitro-is-required-to-use-this-sticker-outside-its-server"
													} else {
														"stickers-show-this-sticker-is-unavailable-with-the-current-connection-or-permissions"
													},
												),
											);
										} else {
											response
												.on_hover_cursor(egui::CursorIcon::PointingHand);
										}
									});
								}
							});
						}
					});
					// The first section still in view is the one being read.
					if active.is_none() && ui.cursor().top() > viewport.top() + HEADER {
						active = Some(section.id);
					}
					ui.add_space(GAP);
					if !query.is_empty() && results >= 500 {
						ui.small(crate::i18n::translate(
							"stickers-show-showing-the-first-500-stickers-search-to-narrow-the-results",
						));
						break;
					}
				}
				if results == 0 && !query.is_empty() {
					ui.add_space(24.0);
					ui.vertical_centered(|ui| {
						crate::icons::inline(ui, crate::icons::Icon::Sticker, 32.0, colors.muted);
						ui.label(
							egui::RichText::new(crate::i18n::translate(
								"stickers-show-no-stickers-found",
							))
							.color(colors.muted),
						);
					});
				}
				if state.stickers.loading {
					pending_pack(ui, size);
				}
			});
		if self.active != active {
			self.active = active;
			ui.ctx().request_repaint();
		}
		chosen
	}
}

/// Source icon, name and a chevron that turns as the section closes.
fn section_header(
	ui: &mut egui::Ui,
	state: &State,
	section: &Section<'_>,
	openness: f32,
	avatars: &mut Avatars,
) -> egui::Response {
	let colors = design::palette(ui);
	let (rect, response) = ui.allocate_exact_size(
		egui::vec2(ui.available_width(), HEADER),
		egui::Sense::click(),
	);
	if ui.is_rect_visible(rect) {
		let hot = response.hovered() || response.has_focus();
		let color = if hot { colors.text_strong } else { colors.text };
		let icon = egui::Rect::from_center_size(
			egui::pos2(rect.left() + 10.0, rect.center().y),
			egui::Vec2::splat(18.0),
		);
		match section.id {
			Group::Guild(id) => {
				if let Some(guild) = state.guild(id) {
					avatars.paint_guild(ui, guild, icon, state.demo, 5);
				}
			}
			Group::Recent => {
				crate::icons::paint(ui.painter(), crate::icons::Icon::Clock, icon, colors.muted)
			}
			Group::Pack(_) => crate::icons::paint(
				ui.painter(),
				crate::icons::Icon::Sticker,
				icon,
				colors.muted,
			),
		}
		let mut job = egui::text::LayoutJob::simple_singleline(
			section.name.to_string(),
			egui::FontId::new(14.0, design::semibold_family(ui.ctx())),
			color,
		);
		job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 28.0 - 28.0);
		let galley = ui.painter().layout_job(job);
		let name = egui::pos2(rect.left() + 28.0, rect.center().y - galley.size().y * 0.5);
		let chevron = egui::Rect::from_center_size(
			egui::pos2(name.x + galley.size().x + 14.0, rect.center().y),
			egui::Vec2::splat(14.0),
		);
		ui.painter().galley(name, galley, color);
		crate::icons::paint(
			ui.painter(),
			if openness > 0.5 {
				crate::icons::Icon::ChevronDown
			} else {
				crate::icons::Icon::ChevronRight
			},
			chevron,
			if hot { colors.text } else { colors.muted },
		);
	}
	response.widget_info(|| {
		egui::WidgetInfo::selected(
			egui::Role::Button,
			ui.is_enabled(),
			openness > 0.5,
			section.name.as_ref(),
		)
	});
	response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The last cell of the current server's stickers, for members who may upload one.
fn add_tile(ui: &mut egui::Ui, size: f32) -> egui::Response {
	let colors = design::palette(ui);
	let label = crate::i18n::translate("stickers-add-sticker");
	let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::click());
	let hot = response.hovered() || response.has_focus();
	ui.painter()
		.rect_filled(rect, 8, if hot { colors.hover } else { colors.raised });
	let circle = rect.center() - egui::vec2(0.0, 11.0);
	ui.painter().circle_filled(circle, 16.0, colors.accent);
	crate::icons::paint(
		ui.painter(),
		crate::icons::Icon::Plus,
		egui::Rect::from_center_size(circle, egui::Vec2::splat(16.0)),
		colors.accent_text,
	);
	let mut job = egui::text::LayoutJob::simple_singleline(
		label.clone(),
		egui::FontId::new(12.0, design::medium_family(ui.ctx())),
		colors.text,
	);
	job.wrap = egui::text::TextWrapping::truncate_at_width(size - 8.0);
	let galley = ui.painter().layout_job(job);
	ui.painter().galley(
		egui::pos2(rect.center().x - galley.size().x * 0.5, circle.y + 24.0),
		galley,
		colors.text,
	);
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &label));
	response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A sticker pack still on its way: its header over two rows of stickers of side `tile`.
fn pending_pack(ui: &mut egui::Ui, tile: f32) {
	const ROWS: usize = 2;
	crate::skeleton::custom(
		ui,
		&crate::i18n::translate("stickers-show-loading-sticker-packs"),
		egui::vec2(ui.available_width(), HEADER + ROWS as f32 * (GAP + tile)),
		|painter, rect, fill| {
			crate::skeleton::bar(
				painter,
				fill,
				egui::pos2(rect.left(), rect.top() + HEADER * 0.5 - 6.0),
				egui::vec2(140.0, 12.0),
			);
			for index in 0..ROWS * COLUMNS {
				let (row, column) = (index / COLUMNS, index % COLUMNS);
				let min = rect.min
					+ egui::vec2(
						column as f32 * (tile + GAP),
						HEADER + GAP + row as f32 * (tile + GAP),
					);
				crate::skeleton::block(
					painter,
					fill,
					egui::Rect::from_min_size(min, egui::Vec2::splat(tile)),
					8.0,
				);
			}
		},
	);
}

/// What a received sticker's details card says about its source.
#[derive(Debug, PartialEq)]
enum Provenance<'a> {
	/// A joined server or a loaded standard pack.
	Named(&'a str),
	Loading,
	/// Details name a server this session cannot see, such as an invite-only one.
	OtherServer,
	/// Details could not be loaded, with the reason when known; the card offers a retry.
	Unavailable(Option<&'static str>),
}

fn provenance<'a>(
	source: Option<&'a str>,
	detail: &Sticker,
	loading: bool,
	error: Option<&'static str>,
) -> Provenance<'a> {
	match source {
		Some(name) => Provenance::Named(name),
		None if loading => Provenance::Loading,
		None if detail.guild_id.is_some() => Provenance::OtherServer,
		None => Provenance::Unavailable(error),
	}
}

/// A details line followed by the compact retry icon.
fn retry_row(ui: &mut egui::Ui, text: String, id: Id, request: &mut Option<Id>) {
	ui.horizontal_top(|ui| {
		ui.spacing_mut().item_spacing.x = 4.0;
		let retry = 24.0;
		let width = (ui.available_width() - retry - 4.0).max(40.0);
		ui.allocate_ui(egui::vec2(width, retry), |ui| {
			ui.add(egui::Label::new(text).wrap());
		});
		if crate::icons::button(
			ui,
			crate::icons::Icon::Reload,
			retry,
			"stickers-message-retry-sticker-details",
		)
		.clicked()
		{
			*request = Some(id);
		}
	});
}

/// Message artwork and an anchored details card. The owner dispatches explicit reads.
pub(crate) fn message(
	ui: &mut egui::Ui,
	sticker: &Sticker,
	state: &State,
	avatars: &mut Avatars,
	request: &mut Option<Id>,
	browse: &mut Option<Sticker>,
) -> egui::Response {
	let edge = ui
		.available_width()
		.min(crate::attachments::STICKER_DISPLAY_EDGE);
	let mut response = avatars
		.sticker_image(ui, sticker, egui::Vec2::splat(edge), state.demo)
		.on_hover_cursor(egui::CursorIcon::PointingHand);
	if response.hovered() {
		let art = avatars.share_image(
			ui.ctx(),
			model::ImageShare::Sticker {
				id: sticker.id,
				format_type: sticker.format_type,
			},
			crate::emoji_details::HOVER_ART,
			state.demo,
		);
		response = crate::emoji_details::hover_card(response, art, &sticker.name, true);
	}
	if response.clicked() {
		*request = Some(sticker.id);
	}
	let colors = design::palette(ui);
	let width = 340.0_f32.min((ui.ctx().content_rect().width() - 40.0).max(160.0));
	egui::Popup::from_toggle_button_response(&response)
		.id(response.id.with("sticker-details"))
		.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
		.gap(6.0)
		.width(width)
		.frame(
			egui::Frame::popup(ui.style())
				.fill(colors.raised)
				.inner_margin(16)
				.corner_radius(10),
		)
		.show(|ui| {
			ui.set_width(width - 32.0);
			ui.spacing_mut().item_spacing.y = 8.0;
			let detail = state
				.stickers
				.detail
				.as_ref()
				.filter(|detail| detail.id == sticker.id)
				.unwrap_or(sticker);
			let sections = sections(state, None);
			let section = sections
				.iter()
				.find(|section| match section.id {
					Group::Guild(id) => detail.guild_id == Some(id),
					Group::Pack(id) => detail.pack_id == Some(id),
					Group::Recent => false,
				})
				.or_else(|| {
					sections.iter().find(|section| {
						section.id != Group::Recent
							&& section.stickers.iter().any(|s| s.id == sticker.id)
					})
				});
			// A joined server names the source even when its catalog no longer lists the sticker.
			let source = section.map(|section| section.name.clone()).or_else(|| {
				detail
					.guild_id
					.and_then(|id| state.guild(id))
					.map(|guild| guild.name.as_str().into())
			});
			let loading = state.stickers.detail_loading == Some(sticker.id);
			let provenance = provenance(
				source.as_deref(),
				detail,
				loading,
				state.stickers.detail_error,
			);
			// A failed reload keeps the known source but still offers the retry.
			let failed = !loading && state.stickers.detail_error.is_some();
			ui.horizontal_top(|ui| {
				ui.spacing_mut().item_spacing.x = 12.0;
				avatars.sticker_image(ui, sticker, egui::Vec2::splat(64.0), state.demo);
				ui.vertical(|ui| {
					ui.spacing_mut().item_spacing.y = 4.0;
					ui.set_width(ui.available_width());
					ui.add(
						egui::Label::new(
							design::semibold(ui, &detail.name, 16.0).color(colors.text_strong),
						)
						.wrap(),
					);
					let line = |text: String| egui::Label::new(text).wrap();
					match provenance {
						Provenance::Named(name) => {
							ui.add(line(format!(
								"{} {} {}.",
								crate::i18n::translate("stickers-message-this-is-a"),
								name,
								crate::i18n::translate("stickers-message-sticker")
							)));
						}
						Provenance::Loading => {
							// One body line, where the source sentence will be.
							let height = ui.text_style_height(&egui::TextStyle::Body).round();
							crate::skeleton::custom(
								ui,
								&crate::i18n::translate("stickers-message-loading-sticker-details"),
								egui::vec2(ui.available_width(), height),
								|painter, rect, fill| {
									crate::skeleton::bar(
										painter,
										fill,
										egui::pos2(rect.left(), rect.center().y - 5.0),
										egui::vec2(rect.width() * 0.85, 10.0),
									);
								},
							);
						}
						Provenance::OtherServer if failed => {
							retry_row(
								ui,
								crate::i18n::translate(
									"stickers-message-from-an-unavailable-server",
								),
								sticker.id,
								request,
							);
						}
						Provenance::OtherServer => {
							ui.add(line(crate::i18n::translate(
								"stickers-message-from-an-unavailable-server",
							)));
						}
						Provenance::Unavailable(error) => {
							retry_row(
								ui,
								error.map_or_else(
									|| {
										crate::i18n::translate(
											"stickers-message-sticker-details-unavailable",
										)
									},
									str::to_owned,
								),
								sticker.id,
								request,
							);
						}
					}
				});
			});
			if !detail.description.is_empty() {
				egui::ScrollArea::vertical()
					.max_height(120.0)
					.show(ui, |ui| {
						ui.label(
							egui::RichText::new(&detail.description)
								.size(14.0)
								.color(colors.muted),
						);
					});
			}
			if let Some(section) = section {
				let edge =
					((ui.available_width() - 2.0 * ui.spacing().item_spacing.x) / 3.0).min(88.0);
				ui.horizontal(|ui| {
					for other in section.stickers.iter().take(3) {
						ui.push_id(other.id, |ui| {
							avatars
								.sticker_image(ui, other, egui::Vec2::splat(edge), state.demo)
								.on_hover_text(&other.name);
						});
					}
				});
			}
			ui.separator();
			if design::secondary_button(
				ui,
				&crate::i18n::translate("stickers-message-view-more-stickers"),
			)
			.clicked()
			{
				*browse = Some(detail.clone());
				ui.close();
			}
		});
	response
}

#[cfg(test)]
mod tests {
	use super::*;
	fn sticker(id: u64, pack: u64) -> Sticker {
		Sticker {
			id: Id(id),
			name: "Wave".into(),
			tags: "hello".into(),
			description: String::new(),
			format_type: 1,
			guild_id: None,
			pack_id: Some(Id(pack)),
			available: true,
		}
	}
	fn label_rect(shape: &egui::Shape, label: &str) -> Option<egui::Rect> {
		match shape {
			egui::Shape::Text(text) if text.galley.job.text == label => {
				Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
			}
			egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| label_rect(shape, label)),
			_ => None,
		}
	}
	#[test]
	fn sticker_details_open_and_view_more_keeps_pack_provenance() {
		for dark in [false, true] {
			let ctx = egui::Context::default();
			ctx.set_visuals(if dark {
				egui::Visuals::dark()
			} else {
				egui::Visuals::light()
			});
			let detail = sticker(7, 8);
			let mut item = detail.clone();
			item.pack_id = None; // Message items do not carry full catalog metadata.
			let mut state = State {
				demo: true,
				..State::default()
			};
			state.stickers.detail = Some(detail.clone());
			state.stickers.packs.push(model::StickerPack {
				id: Id(8),
				name: "Synthetic friends".into(),
				stickers: (7..10).map(|id| sticker(id, 8)).collect(),
			});
			let mut avatars = Avatars::default();
			let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(280.0, 600.0));
			let mut frame = |events| {
				let (mut request, mut browse, mut rect) = (None, None, egui::Rect::NOTHING);
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(screen),
						events,
						..Default::default()
					},
					|ui| {
						rect = message(ui, &item, &state, &mut avatars, &mut request, &mut browse)
							.rect;
					},
				);
				(output, request, browse, rect)
			};
			let click = |pos, pressed| {
				vec![
					egui::Event::PointerMoved(pos),
					egui::Event::PointerButton {
						pos,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					},
				]
			};
			let mut artwork = egui::Rect::NOTHING;
			for _ in 0..3 {
				let (output, _, _, rect) = frame(vec![]);
				artwork = rect;
				output.drop_without_applying_deltas();
			}
			frame(click(artwork.center(), true))
				.0
				.drop_without_applying_deltas();
			let (output, request, _, _) = frame(click(artwork.center(), false));
			assert_eq!(request, Some(item.id));
			output.drop_without_applying_deltas();
			for _ in 0..2 {
				frame(vec![]).0.drop_without_applying_deltas();
			}
			let (output, _, _, _) = frame(vec![]);
			let find = |label| {
				output
					.shapes
					.iter()
					.find_map(|shape| label_rect(&shape.shape, label))
					.expect(label)
			};
			assert!(screen.contains_rect(find("This is a Synthetic friends sticker.")));
			let more = find("View More Stickers");
			assert!(screen.contains_rect(more));
			output.drop_without_applying_deltas();
			frame(click(more.center(), true))
				.0
				.drop_without_applying_deltas();
			let (output, _, browse, _) = frame(click(more.center(), false));
			assert_eq!(browse, Some(detail));
			output.drop_without_applying_deltas();
			assert!(avatars.take_requests().is_empty());
		}
	}
	#[test]
	fn sections_put_current_guild_first_after_recents_in_guild_order() {
		let mut state = test_support::demo_state();
		test_support::seed_stickers(&mut state);
		let base = state.guilds[0].clone();
		let guild_with = |id: u64, name: &str| {
			let mut guild = base.clone();
			guild.id = Id(id);
			guild.name = name.into();
			guild.stickers = Some(vec![sticker(id, 1)]);
			guild
		};
		// Guild order is Other(11), current(10), Last(12).
		state.guilds = vec![
			guild_with(11, "Other"),
			base.clone(),
			guild_with(12, "Last"),
		];
		let ids: Vec<Group> = sections(&state, Some(Id(10)))
			.iter()
			.map(|section| section.id)
			.collect();
		assert_eq!(
			ids,
			vec![
				Group::Recent,
				Group::Guild(Id(10)),
				Group::Guild(Id(11)),
				Group::Guild(Id(12)),
				Group::Pack(Id(9200)),
			],
		);
	}

	#[test]
	fn provenance_names_known_sources_and_explains_other_servers() {
		let mut item = sticker(7, 8);
		item.pack_id = None;
		assert_eq!(
			provenance(Some("Synthetic friends"), &item, true, None),
			Provenance::Named("Synthetic friends")
		);
		assert_eq!(provenance(None, &item, true, None), Provenance::Loading);
		assert_eq!(
			provenance(None, &item, false, Some("Offline")),
			Provenance::Unavailable(Some("Offline"))
		);
		assert_eq!(
			provenance(None, &item, false, None),
			Provenance::Unavailable(None)
		);
		item.guild_id = Some(Id(99));
		assert_eq!(
			provenance(None, &item, false, None),
			Provenance::OtherServer
		);
		// A failed reload keeps the details already known.
		assert_eq!(
			provenance(None, &item, false, Some("Offline")),
			Provenance::OtherServer
		);
	}
}
