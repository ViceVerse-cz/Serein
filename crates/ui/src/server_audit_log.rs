//! Read-only audit events, filtered on demand and rendered only near the viewport.
use crate::{avatars::Avatars, design, icons};
use client_core::{Command, State};
use egui::{RichText, Vec2};
use model::{
	Id, Patch, server_admin,
	server_audit_log::{Change, Entry, Page, Query},
};

#[derive(Default)]
pub(super) struct AuditLogUi {
	query: Query,
	expanded: Option<Id>,
	preview_expand: bool,
}
impl AuditLogUi {
	pub fn preview(&mut self, expanded: bool) {
		self.preview_expand = expanded;
	}
	pub fn load(&mut self, state: &mut State, guild: Id) -> Option<Command> {
		if state.server_admin.pending
			|| state.server_admin.error.is_some()
			|| (state.server_admin.guild == Some(guild) && state.server_admin.audit_log.is_some())
		{
			return None;
		}
		state.request_server_admin(guild, server_admin::Action::AuditLog(self.query.clone()))
	}
	pub fn show(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		avatars: &mut Avatars,
		commands: &mut Vec<Command>,
	) {
		let available = !state.server_admin.pending && !state.server_settings.saving;
		let mut query = self.query.clone();
		query.before = None;
		let width = ui.available_width();
		let mut reload = false;
		design::page_header(
			ui,
			"server-audit-log-show-audit-log",
			Some("server-audit-log-header-subtitle"),
			|ui| {
				if ui
					.add_enabled_ui(available, |ui| {
						// Centred on the header buttons' baseline.
						egui::Frame::new()
							.inner_margin(egui::Margin {
								top: 5,
								..Default::default()
							})
							.show(ui, |ui| {
								design::text_action(ui, "server-audit-log-show-reload")
							})
							.inner
					})
					.inner
					.clicked()
				{
					reload = true;
				}
			},
		);
		let picker_width = ((width - 12.0) / 2.0).min(280.0);
		let filter_start = ui.cursor().min;
		ui.allocate_exact_size(Vec2::new(width, 58.0), egui::Sense::hover());
		{
			let mut child = ui.new_child(
				egui::UiBuilder::new()
					.id_salt("audit-user-filter")
					.max_rect(egui::Rect::from_min_size(
						filter_start,
						Vec2::new(picker_width, 58.0),
					)),
			);
			let ui = &mut child;
			if !available {
				ui.disable();
			}
			design::label(ui, "server-audit-log-show-filter-by-user");
			let selected = query
				.user
				.map(|id| user_name(state.server_admin.audit_log.as_ref(), id))
				.unwrap_or_else(|| crate::i18n::translate("server-audit-log-show-all-users"));
			crate::design::Select::from_id_salt("audit-user")
				.selected_text(selected)
				.width(picker_width)
				.truncate()
				.show_ui(ui, |ui| {
					ui.selectable_value(
						&mut query.user,
						None,
						crate::i18n::translate("server-audit-log-show-all-users"),
					);
					if let Some(page) = &state.server_admin.audit_log {
						for user in page.users.iter().filter(|user| {
							page.entries
								.iter()
								.any(|entry| entry.user_id == Some(user.id))
						}) {
							ui.selectable_value(&mut query.user, Some(user.id), &user.name);
						}
					}
				});
		}
		{
			let mut child = ui.new_child(
				egui::UiBuilder::new()
					.id_salt("audit-action-filter")
					.max_rect(egui::Rect::from_min_size(
						filter_start + Vec2::new(picker_width + 12.0, 0.0),
						Vec2::new(picker_width, 58.0),
					)),
			);
			let ui = &mut child;
			if !available {
				ui.disable();
			}
			design::label(ui, "server-audit-log-show-filter-by-action");
			let selected = query
				.action
				.map(|action| crate::i18n::translate_if_key(action_text(action)))
				.unwrap_or_else(|| crate::i18n::translate("server-audit-log-show-all-actions"));
			crate::design::Select::from_id_salt("audit-action")
				.selected_text(selected)
				.width(picker_width)
				.truncate()
				.show_ui(ui, |ui| {
					ui.selectable_value(
						&mut query.action,
						None,
						crate::i18n::translate("server-audit-log-show-all-actions"),
					);
					for &(action, label) in ACTIONS {
						ui.selectable_value(
							&mut query.action,
							Some(action),
							crate::i18n::translate_if_key(label),
						);
					}
				});
		}
		ui.add_space(20.0);
		let mut requested = if query != self.query || reload {
			Some(query.clone())
		} else {
			None
		};
		// With no entries yet (the first load, or a filter change, which clears them) the list
		// is sketched where it goes; paging and reloads keep this line over the entries.
		let first_load = state.server_admin.pending && state.server_admin.audit_log.is_none();
		if state.server_admin.pending && !first_load {
			ui.horizontal(|ui| {
				ui.spinner();
				ui.weak(crate::i18n::translate(
					"server-audit-log-show-loading-audit-log",
				));
			});
		}
		if let Some(error) = state.server_admin.error {
			crate::dialog::notice(ui, crate::dialog::Level::Error, error);
		}
		if let Some(page) = &state.server_admin.audit_log {
			if self.preview_expand {
				self.expanded = page
					.entries
					.iter()
					.find(|entry| entry.action_type == 40 && !entry.changes.is_empty())
					.map(|entry| entry.id);
				self.preview_expand = false;
			}
			if page.entries.is_empty() && !state.server_admin.pending {
				design::empty_state(
					ui,
					crate::icons::Icon::Search,
					"server-audit-log-show-no-audit-log-entries-match-these-filters",
					"server-audit-log-empty-detail",
				);
			}
			// The list is the page's only scroller: it takes the remaining height and keeps
			// the paging controls pinned below it.
			let paging = state.server_admin.audit_limit_reached || page.has_more;
			let height = design::list_height(ui, if paging { 60.0 } else { 0.0 });
			self.entries(ui, state, page, avatars, height);
			if paging {
				ui.add_space(12.0);
			}
			if state.server_admin.audit_limit_reached {
				ui.weak(crate::i18n::translate(
					"server-audit-log-show-the-audit-log-reached-its-local-entry-or-memory-limit",
				));
			} else if page.has_more
				&& let Some(last) = page.entries.last()
				&& ui
					.add_enabled(
						available,
						egui::Button::new(crate::i18n::translate(
							"server-audit-log-show-load-more",
						))
						.min_size(Vec2::new(120.0, 36.0)),
					)
					.clicked()
			{
				query.before = Some(last.id);
				requested = Some(query);
			}
		} else if first_load {
			pending_entries(ui);
		}
		if let Some(query) = requested
			&& let Some(command) =
				state.request_server_admin(guild, server_admin::Action::AuditLog(query.clone()))
		{
			commands.push(command);
			if query.before.is_none() {
				self.expanded = None;
			}
			self.query = Query {
				before: None,
				..query
			};
		}
	}
	fn entries(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		page: &Page,
		avatars: &mut Avatars,
		height: f32,
	) {
		let expanded_index = self
			.expanded
			.and_then(|id| page.entries.iter().position(|entry| entry.id == id));
		let extra = expanded_index.map_or(0.0, |i| details_height(&page.entries[i]));
		let width = ui.available_width();
		let total_height = page.entries.len() as f32 * ENTRY_PITCH + extra;
		egui::ScrollArea::vertical()
			.id_salt("audit-log-entries")
			.max_height(height)
			.auto_shrink([false, true])
			.show_viewport(ui, |ui, viewport| {
				ui.set_min_height(total_height);
				let origin = ui.cursor().min;
				let first = ((viewport.min.y - extra).max(0.0) / ENTRY_PITCH).floor() as usize;
				let end =
					((viewport.max.y / ENTRY_PITCH).ceil() as usize + 1).min(page.entries.len());
				for index in first..end {
					let entry = &page.entries[index];
					let expanded = expanded_index == Some(index);
					let y = index as f32 * ENTRY_PITCH
						+ if expanded_index.is_some_and(|open| index > open) {
							extra
						} else {
							0.0
						};
					let rect = egui::Rect::from_min_size(
						origin + Vec2::new(0.0, y),
						Vec2::new(width, ENTRY_HEIGHT + if expanded { extra } else { 0.0 }),
					);
					if !ui.is_rect_visible(rect) {
						continue;
					}
					let colors = design::palette(ui);
					ui.painter().rect_filled(rect, 8, colors.raised);
					ui.painter().rect_stroke(
						rect,
						8,
						egui::Stroke::new(1.0, colors.border),
						egui::StrokeKind::Inside,
					);
					let EntryParts {
						header,
						kind: kind_rect,
						avatar,
						text: text_rect,
					} = entry_parts(rect);
					let response = ui.interact(
						header,
						ui.scope_id().with(("audit-entry", entry.id)),
						egui::Sense::click(),
					);
					let summary = summary(entry, page, state);
					response.widget_info(|| {
						egui::WidgetInfo::selected(
							egui::Role::Button,
							ui.is_enabled(),
							expanded,
							&summary,
						)
					});
					if response.hovered() || response.has_focus() || expanded {
						ui.painter().rect_filled(header, 5, colors.selected);
					}
					if response.clicked() {
						self.expanded = if expanded { None } else { Some(entry.id) };
					}
					response.on_hover_text(&summary);
					icons::paint(
						ui.painter(),
						event_icon(entry.action_type),
						kind_rect,
						colors.muted,
					);
					{
						let mut child = ui.new_child(
							egui::UiBuilder::new()
								.id_salt(("audit-avatar", entry.id))
								.max_rect(avatar),
						);
						let ui = &mut child;

						if let Some(user) = entry
							.user_id
							.and_then(|id| page.users.iter().find(|user| user.id == id))
						{
							avatars.show(ui, user, 36.0, state.demo);
						} else {
							icons::paint(ui.painter(), icons::Icon::Profile, avatar, colors.muted);
						}
					}
					{
						let mut child = ui.new_child(
							egui::UiBuilder::new()
								.id_salt(("audit-text", entry.id))
								.max_rect(text_rect),
						);
						let ui = &mut child;

						ui.spacing_mut().item_spacing.y = 1.0;
						ui.add(egui::Label::new(design::medium(ui, summary, 14.0)).truncate());
						ui.add(
							egui::Label::new(
								RichText::new(timestamp(entry.id))
									.color(colors.muted)
									.size(12.0),
							)
							.truncate(),
						);
					}
					icons::paint(
						ui.painter(),
						if expanded {
							icons::Icon::ChevronDown
						} else {
							icons::Icon::ChevronRight
						},
						egui::Rect::from_center_size(
							egui::pos2(header.right() - 22.0, header.center().y),
							Vec2::splat(18.0),
						),
						colors.muted,
					);
					if expanded {
						let body = egui::Rect::from_min_max(
							rect.min + Vec2::new(24.0, 78.0),
							rect.max - Vec2::new(16.0, 12.0),
						);
						{
							let mut child = ui.new_child(
								egui::UiBuilder::new()
									.id_salt(("audit-details", entry.id))
									.max_rect(body),
							);
							let ui = &mut child;

							egui::ScrollArea::vertical()
								.id_salt(("audit-details", entry.id))
								.max_height(body.height())
								.auto_shrink([false, true])
								.show(ui, |ui| {
									details(ui, entry, state);
								});
						}
					}
				}
			});
	}
}
/// Distance between entry tops, and the height of a collapsed entry.
const ENTRY_PITCH: f32 = 80.0;
const ENTRY_HEIGHT: f32 = 72.0;

/// An entry's clickable header and, inside it, its action icon, actor avatar and text areas.
struct EntryParts {
	header: egui::Rect,
	kind: egui::Rect,
	avatar: egui::Rect,
	text: egui::Rect,
}

fn entry_parts(rect: egui::Rect) -> EntryParts {
	let header = egui::Rect::from_min_size(
		rect.min + Vec2::splat(4.0),
		Vec2::new(rect.width() - 8.0, ENTRY_HEIGHT - 8.0),
	);
	let center = |x: f32, side: f32| {
		egui::Rect::from_center_size(
			egui::pos2(header.left() + x, header.center().y),
			Vec2::splat(side),
		)
	};
	EntryParts {
		header,
		kind: center(22.0, 22.0),
		avatar: center(60.0, 36.0),
		text: egui::Rect::from_min_max(
			header.min + Vec2::new(88.0, 12.0),
			header.max - Vec2::new(36.0, 8.0),
		),
	}
}

/// Entry cards while the first page loads, filling the list's height: the action icon, the
/// actor's avatar slot and the summary and time lines every entry has.
fn pending_entries(ui: &mut egui::Ui) {
	use crate::skeleton::{bar, block, circle, outline, width_factor};
	let height = design::list_height(ui, 0.0);
	let count = ((height / ENTRY_PITCH).ceil() as usize).min(32);
	let (summary, time) = ui.fonts_mut(|fonts| {
		(
			fonts.row_height(&egui::FontId::new(14.0, design::medium_family(ui.ctx()))),
			fonts.row_height(&egui::FontId::proportional(12.0)),
		)
	});
	crate::skeleton::custom(
		ui,
		&crate::i18n::translate("server-audit-log-show-loading-audit-log"),
		Vec2::new(ui.available_width(), height),
		|painter, rect, fill| {
			for index in 0..count {
				let card = egui::Rect::from_min_size(
					rect.min + Vec2::new(0.0, index as f32 * ENTRY_PITCH),
					Vec2::new(rect.width(), ENTRY_HEIGHT),
				);
				let parts = entry_parts(card);
				outline(painter, fill, card, 8.0);
				block(painter, fill, parts.kind.shrink(1.0), 5.0);
				circle(painter, fill, parts.avatar.center(), 18.0);
				let width = parts.text.width().clamp(0.0, 420.0);
				// Summary and time lines, one spacing apart.
				bar(
					painter,
					fill,
					parts.text.min + Vec2::new(0.0, (summary - 12.0) * 0.5),
					Vec2::new(width * 0.6 * width_factor(index), 12.0),
				);
				bar(
					painter,
					fill,
					parts.text.min + Vec2::new(0.0, summary + 1.0 + (time - 10.0) * 0.5),
					Vec2::new(width.min(140.0), 10.0),
				);
			}
		},
	);
}
fn details_height(entry: &Entry) -> f32 {
	((entry.changes.len() + entry.options.len() + usize::from(entry.reason.is_some())).max(1)
		as f32
		* 28.0
		+ 20.0)
		.min(420.0)
}
fn user_name(page: Option<&Page>, id: Id) -> String {
	page.and_then(|page| page.users.iter().find(|user| user.id == id))
		.map_or_else(|| id.to_string(), |user| user.name.clone())
}
fn summary(entry: &Entry, page: &Page, state: &State) -> String {
	let actor = entry
		.user_id
		.map(|id| user_name(Some(page), id))
		.unwrap_or_else(|| crate::i18n::translate("server-audit-log-summary-unknown-user"));
	let action = if action_text(entry.action_type) == "server-audit-log-event-icon-unknown-action" {
		format!(
			"{} {}",
			crate::i18n::translate("server-audit-log-summary-performed-action"),
			entry.action_type
		)
	} else {
		crate::i18n::translate_if_key(action_text(entry.action_type)).to_lowercase()
	};
	let name = entry
		.changes
		.iter()
		.find(|change| matches!(change.key.as_str(), "name" | "code"))
		.and_then(|change| match (&change.new, &change.old) {
			(Patch::Value(value), _) | (_, Patch::Value(value)) => Some(value.as_str()),
			_ => None,
		});
	let target = name
		.or_else(|| {
			entry
				.target_id
				.as_deref()
				.and_then(|target| target.parse::<Id>().ok())
				.and_then(|id| state.channel(id))
				.map(|channel| channel.name.as_str())
		})
		.or(entry.target_id.as_deref());
	if let Some(target) = target {
		format!("{actor} {action} {target}")
	} else {
		format!("{actor} {action}")
	}
}
fn timestamp(id: Id) -> String {
	let seconds = ((id.0 >> 22) + 1_420_070_400_000) / 1000;
	let Ok(utc) = time::OffsetDateTime::from_unix_timestamp(seconds as i64) else {
		return crate::i18n::translate("server-audit-log-unknown-time");
	};
	let local = crate::local_time::local(utc);
	let now = crate::local_time::now();
	let date = if local.date() == now.date() {
		crate::i18n::translate("account-menu-label-today")
	} else if Some(local.date()) == now.date().previous_day() {
		crate::i18n::translate("server-audit-log-yesterday")
	} else {
		local.date().to_string()
	};
	crate::i18n::translate_args(
		"server-audit-log-date-at-time",
		&[("date", &date), ("time", &crate::local_time::clock(local))],
	)
}
fn details(ui: &mut egui::Ui, entry: &Entry, state: &State) {
	let colors = design::palette(ui);
	let mut index = 1;
	let mut line = |ui: &mut egui::Ui, text: String| {
		ui.horizontal_top(|ui| {
			ui.label(
				RichText::new(format!("{index:02}  -"))
					.monospace()
					.size(11.0)
					.color(colors.positive),
			);
			ui.add(egui::Label::new(text).wrap());
		});
		index += 1;
	};
	for change in &entry.changes {
		line(ui, change_text(change, state));
	}
	for option in &entry.options {
		line(ui, format!("{}: {}", field_name(&option.key), option.value));
	}
	if let Some(reason) = &entry.reason {
		line(
			ui,
			crate::i18n::translate_args("server-audit-log-reason", &[("reason", reason)]),
		);
	}
	if index == 1 {
		ui.weak(crate::i18n::translate(
			"server-audit-log-details-no-additional-details-were-provided-for-this-event",
		));
	}
}
fn change_text(change: &Change, state: &State) -> String {
	if matches!(change.old, Patch::Absent)
		&& let Patch::Value(value) = &change.new
	{
		match change.key.as_str() {
			"code" => {
				return crate::i18n::translate_args(
					"server-audit-log-with-code",
					&[("code", value)],
				);
			}
			"channel_id" => {
				if let Some(channel) = value.parse::<Id>().ok().and_then(|id| state.channel(id)) {
					return crate::i18n::translate_args(
						"server-audit-log-for-channel",
						&[("channel", &channel.name)],
					);
				}
			}
			"max_uses" if value == "0" => {
				return crate::i18n::translate("server-audit-log-unlimited-uses");
			}
			"max_uses" => {
				if let Ok(count) = value.parse::<usize>() {
					return crate::i18n::translate_count(
						"server-audit-log-limited-uses",
						count,
						&[],
					);
				}
			}
			"max_age" if value == "0" => {
				return crate::i18n::translate("server-audit-log-never-expires");
			}
			"max_age" => {
				if let Ok(seconds) = value.parse::<u64>() {
					return if seconds % 86400 == 0 {
						crate::i18n::translate_count(
							"server-audit-log-expires-days",
							(seconds / 86400) as usize,
							&[],
						)
					} else if seconds % 3600 == 0 {
						crate::i18n::translate_count(
							"server-audit-log-expires-hours",
							(seconds / 3600) as usize,
							&[],
						)
					} else {
						crate::i18n::translate_count(
							"server-audit-log-expires-seconds",
							seconds as usize,
							&[],
						)
					};
				}
			}
			"temporary" if value == "true" || value == "false" => {
				return crate::i18n::translate(if value == "true" {
					"server-audit-log-temporary-membership-on"
				} else {
					"server-audit-log-temporary-membership-off"
				});
			}
			_ => {}
		}
	}
	let field = field_name(&change.key);
	match (&change.old, &change.new) {
		(Patch::Absent, Patch::Value(value)) => format!("{field}: {value}"),
		(Patch::Value(value), Patch::Absent) => crate::i18n::translate_args(
			"server-audit-log-removed",
			&[("field", &field), ("value", value)],
		),
		(old, new) => format!("{field}: {} → {}", patch_text(old), patch_text(new)),
	}
}
fn patch_text(value: &Patch<String>) -> String {
	match value {
		Patch::Absent => crate::i18n::translate("server-audit-log-not-provided"),
		Patch::Null => crate::i18n::translate("server-settings-channel-picker-none"),
		Patch::Value(value) => value.clone(),
	}
}
fn field_name(key: &str) -> String {
	key.replace('_', " ")
}
fn event_icon(action: u16) -> icons::Icon {
	match action {
		10..=15 => icons::Icon::Hash,
		20..=28 | 72..=74 => icons::Icon::People,
		30..=32 => icons::Icon::ShieldWarning,
		40..=42 => icons::Icon::Link,
		50..=52 | 80..=82 => icons::Icon::Activities,
		60..=62 => icons::Icon::Smile,
		110..=112 => icons::Icon::Thread,
		_ => icons::Icon::Gear,
	}
}
fn action_text(action: u16) -> &'static str {
	ACTIONS.iter().find(|(value, _)| *value == action).map_or(
		"server-audit-log-event-icon-unknown-action",
		|(_, label)| *label,
	)
}
const ACTIONS: &[(u16, &str)] = &[
	(1, "server-audit-log-action-text-updated-server-settings"),
	(10, "server-audit-log-action-text-created-channel"),
	(11, "server-audit-log-action-text-updated-channel"),
	(12, "server-audit-log-action-text-deleted-channel"),
	(
		13,
		"server-audit-log-action-text-created-channel-permission-overwrite",
	),
	(
		14,
		"server-audit-log-action-text-updated-channel-permission-overwrite",
	),
	(
		15,
		"server-audit-log-action-text-deleted-channel-permission-overwrite",
	),
	(20, "server-audit-log-action-text-kicked-member"),
	(21, "server-audit-log-action-text-pruned-members"),
	(22, "server-audit-log-action-text-banned-member"),
	(23, "server-audit-log-action-text-unbanned-member"),
	(24, "server-audit-log-action-text-updated-member"),
	(25, "server-audit-log-action-text-updated-member-roles"),
	(26, "server-audit-log-action-text-moved-member"),
	(27, "server-audit-log-action-text-disconnected-member"),
	(28, "server-audit-log-action-text-added-bot"),
	(30, "server-audit-log-action-text-created-role"),
	(31, "server-audit-log-action-text-updated-role"),
	(32, "server-audit-log-action-text-deleted-role"),
	(40, "server-audit-log-action-text-created-invite"),
	(41, "server-audit-log-action-text-updated-invite"),
	(42, "server-audit-log-action-text-deleted-invite"),
	(50, "server-audit-log-action-text-created-webhook"),
	(51, "server-audit-log-action-text-updated-webhook"),
	(52, "server-audit-log-action-text-deleted-webhook"),
	(60, "server-audit-log-action-text-created-emoji"),
	(61, "server-audit-log-action-text-updated-emoji"),
	(62, "server-audit-log-action-text-deleted-emoji"),
	(72, "server-audit-log-action-text-deleted-message"),
	(73, "server-audit-log-action-text-deleted-messages"),
	(74, "server-audit-log-action-text-pinned-message"),
	(75, "server-audit-log-action-text-unpinned-message"),
	(80, "server-audit-log-action-text-created-integration"),
	(81, "server-audit-log-action-text-updated-integration"),
	(82, "server-audit-log-action-text-deleted-integration"),
	(83, "server-audit-log-action-text-created-stage"),
	(84, "server-audit-log-action-text-updated-stage"),
	(85, "server-audit-log-action-text-deleted-stage"),
	(90, "server-audit-log-action-text-created-sticker"),
	(91, "server-audit-log-action-text-updated-sticker"),
	(92, "server-audit-log-action-text-deleted-sticker"),
	(100, "server-audit-log-action-text-created-scheduled-event"),
	(101, "server-audit-log-action-text-updated-scheduled-event"),
	(102, "server-audit-log-action-text-deleted-scheduled-event"),
	(110, "server-audit-log-action-text-created-thread"),
	(111, "server-audit-log-action-text-updated-thread"),
	(112, "server-audit-log-action-text-deleted-thread"),
	(
		121,
		"server-audit-log-action-text-updated-application-command-permissions",
	),
	(130, "server-audit-log-action-text-created-soundboard-sound"),
	(131, "server-audit-log-action-text-updated-soundboard-sound"),
	(132, "server-audit-log-action-text-deleted-soundboard-sound"),
	(140, "server-audit-log-action-text-created-automod-rule"),
	(141, "server-audit-log-action-text-updated-automod-rule"),
	(142, "server-audit-log-action-text-deleted-automod-rule"),
	(
		143,
		"server-audit-log-action-text-blocked-message-with-automod",
	),
	(
		144,
		"server-audit-log-action-text-flagged-message-with-automod",
	),
	(
		145,
		"server-audit-log-action-text-timed-out-member-with-automod",
	),
	(
		146,
		"server-audit-log-action-text-quarantined-member-with-automod",
	),
	(
		150,
		"server-audit-log-action-text-created-creator-monetization-request",
	),
	(
		151,
		"server-audit-log-action-text-accepted-creator-monetization-terms",
	),
	(
		163,
		"server-audit-log-action-text-created-onboarding-prompt",
	),
	(
		164,
		"server-audit-log-action-text-updated-onboarding-prompt",
	),
	(
		165,
		"server-audit-log-action-text-deleted-onboarding-prompt",
	),
	(166, "server-audit-log-action-text-created-onboarding"),
	(167, "server-audit-log-action-text-updated-onboarding"),
	(190, "server-audit-log-action-text-created-home-settings"),
	(191, "server-audit-log-action-text-updated-home-settings"),
	(
		192,
		"server-audit-log-action-text-created-voice-channel-status",
	),
	(
		193,
		"server-audit-log-action-text-deleted-voice-channel-status",
	),
];
