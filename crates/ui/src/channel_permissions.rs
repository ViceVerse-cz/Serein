//! Channel and category overwrites share one bounded, unsaved settings draft.
mod access;
use crate::{design, dialog, i18n, icons, role_permissions};
use client_core::State;
use model::{Channel, Id, permissions as p};

#[derive(Default)]
pub(super) struct PermissionsUi {
	selected: Option<(u8, Id)>,
	search: String,
	lookup: access::Lookup,
	/// Filter over the advanced permission rows.
	filter: String,
	/// Whether the advanced section is unfolded; None until the page picks a default.
	advanced: Option<bool>,
}

/// Discord's own guide to channel and role permissions.
const HELP: &str = "https://support.discord.com/hc/articles/206029707";

impl PermissionsUi {
	/// Render the channel permissions editor tabs and overwrite table.
	pub fn show(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		channel: &Channel,
		rows: &mut Vec<p::Overwrite>,
		avatars: &mut crate::avatars::Avatars,
		commands: &mut Vec<client_core::Command>,
	) {
		let Some(guild) = channel.guild else { return };
		let category = channel.kind == 4;
		let editable = state.can_edit_channel_permission(channel.id, p::VIEW_CHANNEL);
		let everyone = state
			.guild_roles(guild)
			.unwrap_or_default()
			.iter()
			.find(|r| r.id == guild);
		let mut private = everyone
			.and_then(|r| p::everyone_can_view(r.bits, guild, rows))
			.map_or_else(
				|| {
					rows.iter()
						.any(|o| o.kind == 0 && o.id == guild && o.deny & p::VIEW_CHANNEL != 0)
				},
				|visible| !visible,
			);
		let can_toggle = editable
			&& everyone.is_none_or(|r| r.bits & p::ADMINISTRATOR == 0)
			&& (rows.len() < p::MAX_OVERWRITES
				|| rows.iter().any(|o| o.kind == 0 && o.id == guild));
		if let Some(parent) = channel.parent_id {
			sync_card(ui, state, channel.id, parent, rows);
		}
		design::card(ui, |ui| {
			let (label, detail) = if category {
				(
					"channel-permissions-show-private-category",
					"channel-permissions-show-only-selected-members-and-roles-can-view-this-category-synced",
				)
			} else {
				(
					"channel-permissions-show-private-channel",
					"channel-permissions-show-only-selected-members-and-roles-can-view-this-channel-administrators",
				)
			};
			ui.spacing_mut().item_spacing.y = 2.0;
			ui.add_enabled_ui(can_toggle, |ui| {
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing.x = 12.0;
					let colors = design::palette(ui);
					icons::inline(ui, icons::Icon::Lock, 20.0, colors.text_strong);
					if design::switch(ui, label, None, &mut private).changed() {
						set_permission(
							rows,
							(0, guild),
							p::VIEW_CHANNEL,
							if private { -1 } else { 1 },
						);
					}
				});
			});
			dialog::hint(ui, detail);
			ui.add_space(4.0);
			if private {
				ui.spacing_mut().item_spacing.y = 10.0;
				self.access(ui, state, channel, rows, avatars, editable);
			}
		});
		if !state.can_manage_channel_permissions(channel.id) {
			dialog::hint(
				ui,
				"channel-permissions-show-you-need-manage-channels-and-manage-permissions-to-change-these",
			);
		}
		design::divider(ui);
		let open = self.advanced.get_or_insert(!private);
		if section_toggle(ui, "channel-permissions-show-advanced-permissions", *open).clicked() {
			*open = !*open;
		}
		if *open {
			ui.add_space(8.0);
			let selected = self.selected.get_or_insert((0, guild));
			if *selected != (0, guild) && !rows.iter().any(|o| (o.kind, o.id) == *selected) {
				*selected = (0, guild);
			}
			if ui.available_width() >= 580.0 {
				ui.horizontal_top(|ui| {
					ui.spacing_mut().item_spacing.x = 0.0;
					ui.allocate_ui_with_layout(
						egui::vec2(TARGETS_WIDTH, 0.0),
						egui::Layout::top_down(egui::Align::Min),
						|ui| {
							ui.set_width(TARGETS_WIDTH);
							self.targets(ui, state, channel, rows, avatars);
						},
					);
					ui.add_space(20.0);
					ui.vertical(|ui| self.permissions(ui, state, channel, rows));
				});
			} else {
				self.targets(ui, state, channel, rows, avatars);
				self.permissions(ui, state, channel, rows);
			}
		}
		self.sync_lookup(ui, state, channel, rows, commands);
	}

	/// The roles and members with overwrites, and the button that adds one.
	fn targets(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		channel: &Channel,
		rows: &mut Vec<p::Overwrite>,
		avatars: &mut crate::avatars::Avatars,
	) {
		let guild = channel.guild.unwrap();
		let colors = design::palette(ui);
		let width = ui.available_width();
		ui.allocate_ui_with_layout(
			egui::vec2(width, 28.0),
			egui::Layout::right_to_left(egui::Align::Center),
			|ui| {
				ui.add_space(6.0);
				let add = ui
					.add_enabled_ui(
						state.can_manage_channel_permissions(channel.id)
							&& rows.len() < p::MAX_OVERWRITES,
						|ui| {
							icons::button(
								ui,
								icons::Icon::AddRound,
								26.0,
								&i18n::translate("channel-permissions-targets-add-role-or-member"),
							)
						},
					)
					.inner;
				self.advanced_picker(&add, state, channel, rows, avatars);
				ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
					ui.add_space(8.0);
					ui.add(
						egui::Label::new(
							design::medium(
								ui,
								i18n::translate("channel-permissions-targets-roles-members"),
								13.0,
							)
							.color(colors.muted),
						)
						.truncate(),
					);
				});
			},
		);
		let roles = state.guild_roles(guild).unwrap_or_default();
		let role = |id: Id| roles.iter().find(|role| role.id == id);
		let mut keys: Vec<_> = rows
			.iter()
			.map(|o| (o.kind, o.id))
			.filter(|key| *key != (0, guild))
			.collect();
		// Discord lists roles from the highest down, @everyone after them, then members.
		keys.sort_by(|a, b| {
			a.0.cmp(&b.0).then_with(|| match (role(a.1), role(b.1)) {
				(Some(a), Some(b)) => b.cmp_hierarchy(a),
				_ => std::cmp::Ordering::Equal,
			})
		});
		let members = keys.partition_point(|key| key.0 == 0);
		keys.insert(members, (0, guild));
		egui::ScrollArea::vertical()
			.id_salt("overwrite-targets")
			// The side column starts at zero height. Let short lists fit their
			// contents instead of clipping all but the first two targets.
			.min_scrolled_height(340.0)
			.max_height(340.0)
			.show(ui, |ui| {
				ui.spacing_mut().item_spacing.y = 2.0;
				for key in keys {
					let label = self.target_name(state, guild, key);
					let selected = self.selected == Some(key);
					let (rect, response) = ui.allocate_exact_size(
						egui::vec2(ui.available_width(), 34.0),
						egui::Sense::click(),
					);
					response.widget_info(|| {
						egui::WidgetInfo::selected(
							egui::Role::Button,
							ui.is_enabled(),
							selected,
							&label,
						)
					});
					let hot = response.hovered() || response.has_focus();
					if selected || hot {
						let fill = if selected {
							colors.selected
						} else {
							colors.hover
						};
						ui.painter().rect_filled(rect, 8, fill);
					}
					let mark = egui::Rect::from_center_size(
						egui::pos2(rect.left() + 20.0, rect.center().y),
						egui::Vec2::splat(20.0),
					);
					let mut inset = 38.0;
					if key == (0, guild) {
						inset = 10.0;
					} else if key.0 == 0 {
						let color = role(key.1).map_or(0, |role| role.color);
						ui.painter().circle_filled(
							mark.center(),
							6.0,
							crate::role_picker::color(color),
						);
					} else if let Some(user) = self.target_user(state, guild, key.1) {
						let mut avatar = ui.new_child(egui::UiBuilder::new().max_rect(mark));
						avatars.show_quiet(&mut avatar, user, 20.0, state.demo);
					} else {
						icons::paint(
							ui.painter(),
							icons::Icon::User,
							mark.shrink(2.0),
							colors.muted,
						);
					}
					let ink = if selected || hot {
						colors.text_strong
					} else {
						colors.text
					};
					let mut job = egui::text::LayoutJob::simple_singleline(
						label.clone(),
						egui::FontId::new(15.0, design::medium_family(ui.ctx())),
						ink,
					);
					job.wrap =
						egui::text::TextWrapping::truncate_at_width(rect.width() - inset - 8.0);
					let galley = ui.painter().layout_job(job);
					let elided = galley.elided;
					ui.painter().galley(
						egui::pos2(rect.left() + inset, rect.center().y - galley.size().y / 2.0),
						galley,
						ink,
					);
					if response.clicked() {
						self.selected = Some(key);
					}
					if elided {
						response.on_hover_text(label);
					}
				}
			});
		ui.add_space(4.0);
		design::card_divider(ui);
		ui.add_space(4.0);
		let link = ui.visuals().hyperlink_color;
		ui.hyperlink_to(
			egui::RichText::new(i18n::translate("channel-permissions-help"))
				.size(14.0)
				.color(link),
			HELP,
		);
	}

	fn add(&mut self, rows: &mut Vec<p::Overwrite>, key: (u8, Id)) {
		if !rows.iter().any(|o| (o.kind, o.id) == key) && rows.len() < p::MAX_OVERWRITES {
			rows.reserve_exact(1);
			rows.push(p::Overwrite {
				id: key.1,
				kind: key.0,
				allow: 0,
				deny: 0,
			});
		}
		self.selected = Some(key);
	}

	fn permissions(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		channel: &Channel,
		rows: &mut Vec<p::Overwrite>,
	) {
		let guild = channel.guild.unwrap();
		let key = self.selected.unwrap_or((0, guild));
		let can_add = rows.len() < p::MAX_OVERWRITES || rows.iter().any(|o| (o.kind, o.id) == key);
		let colors = design::palette(ui);
		let row_width = ui.available_width();
		// Rows set their own rhythm; the dialog's item spacing doubled every gap.
		ui.spacing_mut().item_spacing.y = 0.0;
		design::search_input(
			ui,
			&mut self.filter,
			"server-roles-permissions-search-permissions",
			row_width,
		);
		let query = self.filter.trim().to_lowercase();
		let mut found = false;
		for (group, mut entries) in role_permissions::channel_groups(channel.kind) {
			entries.retain(|entry| role_permissions::matches(entry, &query));
			if entries.is_empty() {
				continue;
			}
			ui.add_space(if found { 32.0 } else { 24.0 });
			found = true;
			ui.add(
				egui::Label::new(
					design::semibold(ui, i18n::translate(group), 17.0).color(colors.text_strong),
				)
				.wrap(),
			);
			ui.add_space(10.0);
			for (at, &(bit, label, help)) in entries.into_iter().enumerate() {
				if at > 0 {
					ui.add_space(16.0);
					design::card_divider(ui);
					ui.add_space(16.0);
				}
				ui.push_id(bit, |ui| {
					let label = i18n::translate(label);
					let overwrite = rows.iter().find(|o| (o.kind, o.id) == key);
					let mut value = overwrite.map_or(0, |o| {
						if o.deny & bit != 0 {
							-1
						} else if o.allow & bit != 0 {
							1
						} else {
							0
						}
					});
					let before = value;
					let enabled = can_add && state.can_edit_channel_permission(channel.id, bit);
					// Every row splits the same measured width into a text column and a
					// fixed toggle column, so the toggles share one right edge. Sizing the
					// text from the row's own available width let a few pixels of toggle
					// overflow widen the column, shifting each following row further right.
					let text_width = (row_width - TRI_STATE_WIDTH - 24.0).max(65.0);
					ui.horizontal_top(|ui| {
						ui.spacing_mut().item_spacing.x = 0.0;
						ui.allocate_ui_with_layout(
							egui::vec2(text_width, 0.0),
							egui::Layout::top_down(egui::Align::Min),
							|ui| {
								ui.set_width(text_width);
								ui.spacing_mut().item_spacing.y = 4.0;
								ui.add(
									egui::Label::new(
										design::medium(ui, &label, 15.0).color(colors.text_strong),
									)
									.wrap(),
								);
								ui.add(
									egui::Label::new(
										egui::RichText::new(i18n::translate(help))
											.size(13.0)
											.color(colors.muted),
									)
									.wrap(),
								);
							},
						);
						ui.add_space((row_width - text_width - TRI_STATE_WIDTH).max(0.0));
						ui.add_enabled_ui(enabled, |ui| tri_state(ui, &mut value, &label));
					});
					if value != before {
						set_permission(rows, key, bit, value);
					}
				});
			}
		}
		if !found {
			ui.add_space(24.0);
			role_permissions::no_match(ui);
		}
		if key != (0, guild) {
			ui.add_space(28.0);
			let editable = rows
				.iter()
				.find(|o| (o.kind, o.id) == key)
				.is_some_and(|o| state.can_edit_channel_permission(channel.id, o.allow | o.deny));
			let remove = ui.add_enabled_ui(editable, |ui| {
				design::button(
					ui,
					"channel-permissions-permissions-remove-role-member",
					design::ButtonKind::Danger,
				)
			});
			if remove.inner.clicked() {
				rows.retain(|o| (o.kind, o.id) != key);
			}
		}
	}
}

/// Width of the roles and members column beside the permission rows.
const TARGETS_WIDTH: f32 = 208.0;

/// Whether the channel still follows its category, with Discord's one-click way back.
fn sync_card(
	ui: &mut egui::Ui,
	state: &State,
	channel: Id,
	parent: Id,
	rows: &mut Vec<p::Overwrite>,
) {
	let Some(category) = state.channel(parent) else {
		return;
	};
	let Some(target) = state
		.permissions
		.channels
		.get(&parent)
		.and_then(|known| known.overwrites.as_ref())
	else {
		return;
	};
	let synced = same_overwrites(rows, target);
	let colors = design::palette(ui);
	design::card(ui, |ui| {
		let width = ui.available_width();
		ui.allocate_ui_with_layout(
			egui::vec2(width, design::BUTTON_HEIGHT),
			egui::Layout::right_to_left(egui::Align::Center),
			|ui| {
				ui.spacing_mut().item_spacing.x = 12.0;
				if !synced {
					let allowed = state.can_replace_channel_overwrites(channel, rows, target);
					let sync = ui.add_enabled_ui(allowed, |ui| {
						design::button(
							ui,
							"channel-permissions-sync-now",
							design::ButtonKind::Outline,
						)
					});
					if sync.inner.clicked() {
						target.clone_into(rows);
						rows.shrink_to_fit();
					}
				}
				ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
					let tint = if synced { colors.muted } else { colors.warning };
					icons::inline(ui, icons::Icon::Sync, 20.0, tint);
					let text = i18n::translate_args(
						if synced {
							"channel-permissions-synced"
						} else {
							"channel-permissions-not-synced"
						},
						&[("category", &category.name)],
					);
					ui.add(
						egui::Label::new(design::medium(ui, text, 15.0).color(colors.text_strong))
							.truncate(),
					);
				});
			},
		);
	});
	ui.add_space(6.0);
}

/// Overwrites compare by effect: their order and rows that change nothing do not count.
fn same_overwrites(a: &[p::Overwrite], b: &[p::Overwrite]) -> bool {
	let covers = |a: &[p::Overwrite], b: &[p::Overwrite]| {
		a.iter().all(|row| {
			row.allow | row.deny == 0
				|| b.iter().any(|other| {
					(other.kind, other.id, other.allow, other.deny)
						== (row.kind, row.id, row.allow, row.deny)
				})
		})
	};
	covers(a, b) && covers(b, a)
}

/// Heading that folds the section under it, its chevron right after the title.
fn section_toggle(ui: &mut egui::Ui, title: &str, open: bool) -> egui::Response {
	let title = i18n::translate(title);
	let colors = design::palette(ui);
	let galley = ui.painter().layout_no_wrap(
		title.clone(),
		egui::FontId::new(18.0, design::semibold_family(ui.ctx())),
		colors.text_strong,
	);
	let (rect, response) = ui.allocate_exact_size(
		egui::vec2(galley.size().x + 32.0, galley.size().y.max(28.0)),
		egui::Sense::click(),
	);
	response.widget_info(|| {
		egui::WidgetInfo::selected(
			egui::Role::DisclosureTriangle,
			ui.is_enabled(),
			open,
			&title,
		)
	});
	let mark = egui::Rect::from_center_size(
		egui::pos2(rect.left() + galley.size().x + 18.0, rect.center().y),
		egui::Vec2::splat(16.0),
	);
	ui.painter().galley(
		egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0),
		galley,
		colors.text_strong,
	);
	let icon = if open {
		icons::Icon::ChevronDown
	} else {
		icons::Icon::ChevronRight
	};
	let tint = if response.hovered() || response.has_focus() {
		colors.text_strong
	} else {
		colors.muted
	};
	icons::paint(ui.painter(), icon, mark, tint);
	if response.has_focus() {
		ui.painter().rect_stroke(
			rect.expand(2.0),
			6,
			egui::Stroke::new(1.0, colors.accent),
			egui::StrokeKind::Outside,
		);
	}
	response
}

/// One cell of the deny / inherit / allow control.
const TRI_STATE_CELL: egui::Vec2 = egui::vec2(34.0, 28.0);
/// The whole control has a fixed width so every permission row lines it up on one edge.
const TRI_STATE_WIDTH: f32 = TRI_STATE_CELL.x * 3.0;

/// Discord-style connected deny / inherit / allow switch. The size never depends on the
/// glyphs' font metrics, so rows cannot drift apart.
fn tri_state(ui: &mut egui::Ui, value: &mut i8, label: &str) {
	let colors = design::palette(ui);
	let (group, _) = ui.allocate_exact_size(
		egui::vec2(TRI_STATE_WIDTH, TRI_STATE_CELL.y),
		egui::Sense::hover(),
	);
	let enabled = ui.is_enabled();
	let fade = |color: egui::Color32| {
		if enabled {
			color
		} else {
			color.gamma_multiply(0.45)
		}
	};
	ui.painter().rect(
		group,
		6,
		colors.base,
		egui::Stroke::new(1.0, colors.border),
		egui::StrokeKind::Inside,
	);
	for (index, (choice, icon, name, tint)) in [
		(
			-1,
			Some(icons::Icon::Close),
			"channel-permissions-add-deny",
			colors.danger,
		),
		(0, None, "channel-permissions-add-inherit", colors.muted),
		(
			1,
			Some(icons::Icon::Check),
			"channel-permissions-add-allow",
			colors.positive,
		),
	]
	.into_iter()
	.enumerate()
	{
		let cell = egui::Rect::from_min_size(
			group.min + egui::vec2(TRI_STATE_CELL.x * index as f32, 0.0),
			TRI_STATE_CELL,
		);
		let response = ui.interact(cell, ui.scope_id().with(choice), egui::Sense::click());
		let selected = *value == choice;
		let accessible = format!("{} {label}", crate::i18n::translate_if_key(name));
		response.widget_info(|| {
			egui::WidgetInfo::selected(egui::Role::RadioButton, enabled, selected, &accessible)
		});
		let radius = egui::CornerRadius {
			nw: if index == 0 { 6 } else { 0 },
			sw: if index == 0 { 6 } else { 0 },
			ne: if index == 2 { 6 } else { 0 },
			se: if index == 2 { 6 } else { 0 },
		};
		let fill = if selected {
			// Inheriting is the resting state, so it only lifts the cell instead of tinting it.
			fade(if choice == 0 { colors.selected } else { tint })
		} else if response.hovered() || response.has_focus() {
			colors.hover
		} else {
			egui::Color32::TRANSPARENT
		};
		ui.painter().rect_filled(cell.shrink(1.0), radius, fill);
		if response.has_focus() {
			ui.painter().rect_stroke(
				cell,
				radius,
				egui::Stroke::new(2.0, colors.accent),
				egui::StrokeKind::Inside,
			);
		}
		let color = if selected && choice != 0 {
			egui::Color32::WHITE
		} else if selected {
			fade(colors.text_strong)
		} else {
			fade(tint)
		};
		match icon {
			Some(icon) => {
				let glyph = egui::Rect::from_center_size(cell.center(), egui::Vec2::splat(16.0));
				icons::paint(ui.painter(), icon, glyph, color);
			}
			None => {
				ui.painter().line_segment(
					[
						cell.center() + egui::vec2(-3.5, 6.5),
						cell.center() + egui::vec2(3.5, -6.5),
					],
					egui::Stroke::new(2.0, color),
				);
			}
		}
		if response.on_hover_text(accessible).clicked() {
			*value = choice;
		}
	}
}

fn set_permission(rows: &mut Vec<p::Overwrite>, key: (u8, Id), bit: u128, value: i8) {
	if !rows.iter().any(|o| (o.kind, o.id) == key) {
		if rows.len() >= p::MAX_OVERWRITES {
			return;
		}
		rows.reserve_exact(1);
		rows.push(p::Overwrite {
			id: key.1,
			kind: key.0,
			allow: 0,
			deny: 0,
		});
	}
	let row = rows.iter_mut().find(|o| (o.kind, o.id) == key).unwrap();
	row.allow = (row.allow & !bit) | if value == 1 { bit } else { 0 };
	row.deny = (row.deny & !bit) | if value == -1 { bit } else { 0 };
}
