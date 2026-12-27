use model::{Reaction, ReactionEmoji};

#[derive(Debug, PartialEq)]
pub enum Action {
	Reload,
	Toggle(ReactionEmoji),
	Inspect(ReactionEmoji, bool),
	/// Open the emoji picker anchored to this rect/trigger (the inline add-reaction pill).
	Add(egui::Rect, egui::Id),
}

/// Width of the inline add-reaction pill, shared by [`show`] and [`estimated_height`]. The pill
/// keeps this much space even while hidden, so showing it on hover never reflows the row.
const ADD_WIDTH: f32 = 34.0;

fn reacting_names<'a>(names: impl Iterator<Item = &'a str>, count: u32) -> String {
	let names = names.take(3).collect::<Vec<_>>();
	let remaining = count.saturating_sub(names.len() as u32);
	let names = names.join(", ");
	if remaining == 0 {
		names
	} else {
		crate::i18n::translate_args(
			if remaining == 1 {
				"reactions-tooltip-one-other"
			} else {
				"reactions-tooltip-many-others"
			},
			&[("names", &names), ("count", &remaining.to_string())],
		)
	}
}

/// Reaction summaries name default emoji by their Discord shortcode, as custom emoji are.
fn summary_name(emoji: &ReactionEmoji) -> String {
	match (emoji.id, emoji.name.as_deref()) {
		(None, Some(name)) => crate::emoji_details::shortcode(name),
		_ => emoji.label(),
	}
}

fn reaction_button(
	ctx: &egui::Context,
	avatars: &mut crate::avatars::Avatars,
	emoji: &ReactionEmoji,
	count: u32,
	demo: bool,
	visible: bool,
) -> egui::Button<'static> {
	let label = emoji.label();
	// A button out of view keeps its size with a blank, so its artwork is not loaded or retained.
	let blank = || crate::emoji::blank(ctx, 18.0).alt_text(label.clone());
	let image = match emoji.id {
		Some(id) if visible => Some(
			avatars
				.custom_image(ctx, id, 18.0, demo)
				.map_or_else(blank, |image| image.alt_text(label.clone())),
		),
		None if visible => crate::emoji::image(ctx, &label, 18.0),
		Some(_) => Some(blank()),
		None => crate::emoji::lookup(&label).map(|_| blank()),
	};
	match image {
		Some(image) => egui::Button::image_and_text(image, count.to_string())
			.image_tint_follows_text_color(false),
		None => egui::Button::new(format!("{label} {count}")),
	}
}

/// Whether the next pill of a wrapping strip can be on screen: it lands on this row or the next.
fn next_pill_visible(ui: &egui::Ui) -> bool {
	let top = ui.cursor().top();
	ui.is_rect_visible(egui::Rect::from_x_y_ranges(
		ui.max_rect().x_range(),
		top..=top + 56.0,
	))
}

/// Height of the pill strip, using the same row size as [`show`].
/// Empty and still-loading counts reserve nothing.
pub fn estimated_height(
	ui: &egui::Ui,
	reactions: Option<&[Reaction]>,
	width: f32,
	show_add: bool,
) -> f32 {
	let Some(reactions) = reactions.filter(|reactions| !reactions.is_empty()) else {
		return 0.0;
	};
	let width = width.max(40.0);
	let font = egui::TextStyle::Button.resolve(ui.style());
	let mut rows = 1u32;
	let mut used = 0.0_f32;
	for reaction in reactions {
		let text_width = ui
			.painter()
			.layout_no_wrap(
				reaction.count.to_string(),
				font.clone(),
				egui::Color32::WHITE,
			)
			.size()
			.x;
		let pill = 34.0 + text_width;
		if used > 0.0 && used + 4.0 + pill > width {
			rows += 1;
			used = pill;
		} else {
			used = if used == 0.0 { pill } else { used + 4.0 + pill };
		}
	}
	if show_add && (used == 0.0 || used + 4.0 + ADD_WIDTH > width) {
		rows += 1;
	}
	6.0 + rows as f32 * 30.0
}

#[allow(clippy::too_many_arguments)]
// `add_visible`: the add-reaction pill is painted only while the message is hovered
// or focused, or its emoji picker is open. Its space is reserved either way
// (see [`ADD_WIDTH`]), so row heights and wrapping do not change when it appears.
pub fn show(
	ui: &mut egui::Ui,
	reactions: Option<&[Reaction]>,
	enabled: bool,
	writing: bool,
	refreshing: bool,
	media: (&mut crate::avatars::Avatars, bool),
	message: model::Id,
	details: Option<&client_core::reactions::ReactionUsers>,
	can_react: impl Fn(&ReactionEmoji, bool) -> bool,
	can_add: bool,
	add_visible: bool,
) -> Option<Action> {
	// Unknown cached counts are not a failure while history/reactions are loading.
	// Allocate no placeholder row, so reaction-free messages do not jump in height.
	if reactions.is_some_and(<[Reaction]>::is_empty) || (reactions.is_none() && refreshing) {
		return None;
	}
	let mut action = None;
	ui.horizontal_wrapped(|ui| {
		ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
		ui.spacing_mut().button_padding = egui::vec2(6.0, 3.0);
		ui.spacing_mut().interact_size.y = 26.0;
		let Some(reactions) = reactions else {
			ui.weak(crate::i18n::translate(
				"reactions-show-reactions-unavailable",
			));
			if ui
				.add_enabled(
					enabled,
					egui::Button::new(crate::i18n::translate("reactions-show-reload-reactions"))
						.small(),
				)
				.clicked()
			{
				action = Some(Action::Reload);
			}
			return;
		};
		if writing || refreshing {
			// Existing reaction buttons are disabled, while the add pill keeps its
			// own stable focus target and is dimmed explicitly below.
			ui.visuals_mut().disabled_alpha = 1.0;
		}
		let copy_markup =
			crate::interface_tweaks::on(ui.ctx(), extensions::InterfaceTweak::CopyEmojiMarkup);
		for reaction in reactions {
			let label = format!("{} {}", reaction.emoji.label(), reaction.count);
			let visible = next_pill_visible(ui);
			let button = reaction_button(
				ui.ctx(),
				media.0,
				&reaction.emoji,
				reaction.count,
				media.1,
				visible,
			);
			let response = ui.add_enabled(
				!writing
					&& !refreshing
					&& reaction.emoji.name.is_some()
					&& can_react(&reaction.emoji, !reaction.me),
				button
					.gap(4.0)
					.min_size(egui::vec2(0.0, 26.0))
					.corner_radius(6)
					.selected(reaction.me),
			);
			response.widget_info(|| {
				egui::WidgetInfo::selected(
					egui::Role::Button,
					response.enabled(),
					reaction.me,
					&label,
				)
			});
			let matching = details
				.filter(|value| value.message == message && value.emoji.same(&reaction.emoji));
			if response.hovered() && matching.is_none() && action.is_none() {
				action = Some(Action::Inspect(reaction.emoji.clone(), false));
			}
			let clicked = response.clicked();
			let secondary_clicked = response.secondary_clicked();
			let colors = crate::design::palette(ui);
			let width = 320.0_f32.min((ui.ctx().content_rect().width() - 40.0).max(180.0));
			egui::Popup::from_response(&response)
				.kind(egui::PopupKind::Tooltip)
				.open(response.enabled() && egui::Tooltip::should_show_tooltip(&response, false))
				.gap(4.0)
				.width(width)
				.interactable(false)
				.frame(
					egui::Frame::popup(ui.style())
						.fill(colors.base)
						.stroke(egui::Stroke::new(1.0, colors.border))
						.inner_margin(12)
						.corner_radius(6),
				)
				.show(|ui| {
					ui.set_width(width - 24.0);
					ui.horizontal_centered(|ui| {
						if let Some(image) = match reaction.emoji.id {
							Some(id) => Some(
								media
									.0
									.custom_image(ui.ctx(), id, 52.0, media.1)
									.unwrap_or_else(|| crate::emoji::blank(ui.ctx(), 52.0)),
							),
							// The full-size raster matches message artwork; the atlas cell bridges it.
							None => crate::emoji::lookup(&reaction.emoji.label())
								.and_then(|cell| media.0.unicode_image(ui.ctx(), cell, 52.0))
								.or_else(|| {
									crate::emoji::image(ui.ctx(), &reaction.emoji.label(), 52.0)
								}),
						} {
							ui.add(image);
						} else {
							ui.label(
								egui::RichText::new(reaction.emoji.label())
									.size(26.0)
									.color(colors.text_strong),
							);
						}
						ui.add_space(8.0);
						let summary = if let Some(value) = matching
							&& !value.users.is_empty()
						{
							let reactors = reacting_names(
								value.users.iter().map(|user| user.name.as_str()),
								reaction.count,
							);
							crate::i18n::translate_args(
								"reactions-tooltip-reacted-by",
								&[
									("emoji", &summary_name(&reaction.emoji)),
									("reactors", &reactors),
								],
							)
						} else if matching.is_some_and(|value| value.error.is_some()) {
							crate::i18n::translate("reactions-tooltip-unavailable")
						} else {
							crate::i18n::translate("reactions-show-users-loading-reactions")
						};
						ui.add(
							egui::Label::new(
								egui::RichText::new(summary).size(15.0).color(colors.text),
							)
							.wrap(),
						);
					});
				});
			if copy_markup {
				// The tweak turns right-click into a menu that keeps the reactor list one
				// choice away.
				crate::menu::show(egui::Popup::context_menu(&response), |ui| {
					use crate::{icons::Icon, menu::Item};
					if Item::key("timeline-message-actions-view-reactions")
						.icon(Icon::Smile)
						.pick(ui)
					{
						action = Some(Action::Inspect(reaction.emoji.clone(), true));
					}
					if let Some(markup) = crate::emoji::reaction_markup(&reaction.emoji)
						&& Item::key("emoji-copy-markup").icon(Icon::Copy).pick(ui)
					{
						ui.ctx().copy_text(markup);
					}
				});
			} else if secondary_clicked {
				action = Some(Action::Inspect(reaction.emoji.clone(), true));
			}
			if clicked {
				action = Some(Action::Toggle(reaction.emoji.clone()));
			}
		}
		// Hidden, not disabled, when the reader cannot add: a greyed pill beside the
		// live ones would read as a broken reaction. While a reaction write (or its
		// read-back) is in flight the pill stays painted but inert instead: clicking
		// an existing reaction must not make the add control vanish until the write
		// settles (#1612). Merely not hovered: the pill keeps its space but paints
		// nothing, so the row does not jump when it appears.
		if enabled && can_add {
			let label = crate::i18n::translate("reactions-add-button-add-reaction");
			// The pill keeps its stable per-message id, focus, and accessible name while
			// its glyph is hidden. `egui::Button` fixes its own auto id, so the pill is
			// allocated directly with `pill_id` (through the parent layout, so it still
			// wraps with the other reactions) and painted by hand, like the quick
			// reactions. Focus is scoped to this pill's id (not whichever widget is
			// focused); resolving it from last pass draws the glyph a pass after tabbing
			// onto it, so only the gain that first reveals a hidden pill requests the
			// extra repaint.
			let pill_id = ui.make_persistent_id(("add-reaction", message));
			let focused = ui
				.ctx()
				.memory(|memory| memory.focused())
				.is_some_and(|id| id == pill_id);
			let busy = writing || refreshing;
			let response = inline_add_button(ui, pill_id, add_visible || focused, busy);
			#[cfg(test)]
			ui.ctx().data_mut(|data| {
				data.insert_temp(egui::Id::unique("test-add-reaction-pill"), response.rect)
			});
			debug_assert_eq!(response.id, pill_id);
			if response.gained_focus() && !add_visible {
				ui.ctx().request_repaint();
			}
			response.widget_info(|| {
				egui::WidgetInfo::labeled(egui::Role::Button, !busy && response.enabled(), &label)
			});
			let response = crate::icons::immediate_tooltip(response, &label);
			if response.clicked() {
				action = Some(Action::Add(response.rect, response.id));
			}
		}
	});
	action
}

/// The inline add-reaction pill (icon only; its label is the accessible name). Painted
/// only while its row is hovered, its picker is open, or it holds keyboard focus; the reserved
/// space stays either way (see [`ADD_WIDTH`]), so the row does not jump when it appears.
///
/// `egui::Button` always takes its own auto id, so the pill cannot carry a stable
/// id through it. This allocates through the parent layout (so it still wraps with
/// the other reactions) and interacts at `id`, then paints the same frame as a
/// button, like the quick reactions do.
fn inline_add_button(ui: &mut egui::Ui, id: egui::Id, shown: bool, busy: bool) -> egui::Response {
	let size = egui::vec2(ADD_WIDTH, 26.0);
	// Reserve space only; interacting at `id` once keeps a single focusable control,
	// so Tab cannot land on a discarded invisible stop beside the real pill.
	let (_, rect) = ui.allocate_space(size);
	// While a reaction write is in flight the pill is painted but inert: it keeps
	// its focus/id and accessible name, but takes no clicks and no hover frame.
	let sense = if busy {
		egui::Sense::focusable_noninteractive()
	} else {
		egui::Sense::click()
	};
	let response = ui.interact(rect, id, sense);
	debug_assert_eq!(response.id, id);
	let response = if busy {
		response.on_hover_cursor(egui::CursorIcon::NotAllowed)
	} else {
		response
	};
	if shown && ui.is_rect_visible(rect) {
		let visuals = &ui.visuals().widgets;
		// While busy the pill reads through the disabled identity, like the
		// neighbouring pills under `disabled_alpha = 1.0` show code above: the
		// inactive frame with the glyph dimmed, and no hover frame.
		let state = if busy {
			&visuals.inactive
		} else if response.is_pointer_button_down_on() {
			&visuals.active
		} else if response.hovered() || response.has_focus() {
			&visuals.hovered
		} else {
			&visuals.inactive
		};
		let icon_color = if busy {
			// `show` dims neighboring buttons by overriding disabled_alpha, so use
			// the intended busy factor directly for this hand-painted control.
			state.fg_stroke.color.gamma_multiply(0.4)
		} else {
			state.fg_stroke.color
		};
		let (fill, stroke) = (state.weak_bg_fill, state.bg_stroke);
		ui.painter().rect_filled(rect, 6, fill);
		ui.painter()
			.rect_stroke(rect, 6, stroke, egui::StrokeKind::Inside);
		let glyph = egui::Rect::from_center_size(rect.center(), egui::vec2(18.0, 18.0));
		crate::icons::paint(ui.painter(), crate::icons::Icon::Smile, glyph, icon_color);
	}
	response
}

pub fn show_frozen(
	ui: &mut egui::Ui,
	reactions: Option<&[Reaction]>,
	media: (&mut crate::avatars::Avatars, bool),
) {
	if reactions.is_none_or(<[Reaction]>::is_empty) {
		return;
	}
	ui.horizontal_wrapped(|ui| {
		ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
		ui.spacing_mut().button_padding = egui::vec2(6.0, 3.0);
		ui.spacing_mut().interact_size.y = 26.0;
		ui.visuals_mut().disabled_alpha = 1.0;
		for reaction in reactions.unwrap_or_default() {
			let label = format!("{} {}", reaction.emoji.label(), reaction.count);
			let visible = next_pill_visible(ui);
			let button = reaction_button(
				ui.ctx(),
				media.0,
				&reaction.emoji,
				reaction.count,
				media.1,
				visible,
			);
			let response = ui.add_enabled(
				false,
				button
					.gap(4.0)
					.min_size(egui::vec2(0.0, 26.0))
					.corner_radius(6)
					.selected(reaction.me),
			);
			response.widget_info(|| {
				egui::WidgetInfo::selected(egui::Role::Button, false, reaction.me, &label)
			});
		}
	});
}

pub fn add_button(
	ui: &mut egui::Ui,
	enabled: bool,
	writing: bool,
) -> Option<(egui::Rect, egui::Id)> {
	let response = ui
		.add_enabled_ui(enabled && !writing, |ui| {
			crate::icons::button_immediate(
				ui,
				crate::icons::Icon::Smile,
				28.0,
				&crate::i18n::translate("reactions-add-button-add-reaction"),
			)
		})
		.inner;
	response.clicked().then_some((response.rect, response.id))
}

/// Hover-bar reactions before the reader has used any emoji this session.
pub const QUICK_DEFAULTS: [&str; QUICK] = ["👍", "❤️", "😂", "👀"];
/// Quick reactions in a message's menu; the hover bar shows the first [`HOVER_QUICK`].
pub const QUICK: usize = 4;
pub const HOVER_QUICK: usize = 3;

/// One quick reaction in the message hover bar, sized like its icon buttons.
pub fn quick_button(ui: &mut egui::Ui, emoji: &str, reacted: bool) -> egui::Response {
	quick_reaction(ui, emoji, reacted, egui::Vec2::splat(28.0), None)
}

/// One quick reaction in a message's menu, on its own rounded tile.
pub fn quick_tile(
	ui: &mut egui::Ui,
	emoji: &str,
	reacted: bool,
	size: egui::Vec2,
) -> egui::Response {
	let rest = crate::menu::highlight(ui);
	quick_reaction(ui, emoji, reacted, size, Some(rest))
}

fn quick_reaction(
	ui: &mut egui::Ui,
	emoji: &str,
	reacted: bool,
	size: egui::Vec2,
	rest: Option<egui::Color32>,
) -> egui::Response {
	let colors = crate::design::palette(ui);
	let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
	let hot = response.hovered() || response.has_focus();
	let fill = if reacted {
		Some(colors.selected)
	} else if hot {
		Some(match rest {
			Some(rest) => crate::design::mix(rest, colors.text_strong, 0.1),
			None => colors.hover,
		})
	} else {
		rest
	};
	if let Some(fill) = fill {
		ui.painter()
			.rect_filled(rect, if rest.is_some() { 8 } else { 6 }, fill);
	}
	let base = if response.hovered() && ui.is_enabled() {
		24.0
	} else {
		22.0
	};
	let size = (base * crate::design::icon_scale()).min(26.0);
	let target = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(size));
	let tint = if ui.is_enabled() {
		egui::Color32::WHITE
	} else {
		egui::Color32::WHITE.gamma_multiply(0.4)
	};
	if let Some(image) = crate::emoji::image(ui.ctx(), emoji, size) {
		image.tint(tint).paint_at(ui, target);
	} else {
		ui.painter().text(
			rect.center(),
			egui::Align2::CENTER_CENTER,
			emoji,
			egui::FontId::proportional(16.0),
			colors.text_strong.gamma_multiply(tint.a() as f32 / 255.0),
		);
	}
	let label = crate::i18n::translate_args("reactions-quick-react", &[("emoji", emoji)]);
	response.widget_info(|| {
		egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), reacted, &label)
	});
	crate::icons::immediate_tooltip(response, &label)
}

/// Vertical space the who-reacted dialog keeps for its title, emoji tabs and footer.
pub(crate) const LIST_RESERVED: f32 = 190.0;

/// A who-reacted row: [`Avatars::show_plain`] at 36px and the name beside it.
///
/// [`Avatars::show_plain`]: crate::avatars::Avatars::show_plain
pub(crate) const REACTOR: crate::skeleton::Row = crate::skeleton::Row {
	height: 36.0,
	avatar: 36.0,
	square: false,
	lines: 1,
	inset: 0.0,
};

/// `count` reactor rows, spaced like the list.
fn pending_reactors(ui: &mut egui::Ui, label: &str, count: usize) {
	let gap = ui.spacing().item_spacing.y;
	crate::skeleton::rows_spaced(ui, &crate::i18n::translate(label), REACTOR, count, gap);
}

/// One paged account list and the Fluent keys that name what it lists.
pub(crate) struct UserList<'a> {
	pub users: &'a [model::User],
	pub loading: bool,
	pub exhausted: bool,
	/// A cap stopped the list before everyone was shown.
	pub limited: bool,
	pub error: Option<&'static str>,
	/// Whether another page can be asked for now. If not, its button is disabled and says why.
	pub can_page: bool,
	/// Placeholder rows while the first page is on its way.
	pub first_page: usize,
	pub loading_key: &'static str,
	pub empty_key: &'static str,
	pub demo: bool,
}

/// The rows of an account list with its loading, empty, retry and paging states. Returns
/// whether another page was asked for; `profile` receives a clicked account.
pub(crate) fn user_list(
	ui: &mut egui::Ui,
	avatars: &mut crate::avatars::Avatars,
	list: UserList<'_>,
	profile: &mut Option<model::User>,
) -> bool {
	let mut more = false;
	if list.users.is_empty() && list.loading {
		pending_reactors(ui, list.loading_key, list.first_page);
	} else if list.users.is_empty() {
		crate::dialog::hint(ui, list.error.unwrap_or(list.empty_key));
	}
	for user in list.users {
		let row = ui
			.horizontal(|ui| {
				avatars.show_plain(ui, user, REACTOR.avatar, list.demo);
				ui.label(crate::design::medium(ui, &user.name, 15.0));
			})
			.response;
		// The avatar and name open the full profile, which takes this dialog's place.
		let person = ui
			.interact(
				row.rect,
				ui.make_persistent_id(("reactor", user.id)),
				egui::Sense::click(),
			)
			.on_hover_cursor(egui::CursorIcon::PointingHand);
		person.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &user.name));
		if person.clicked() && !user.webhook {
			*profile = Some(user.clone());
		}
	}
	if list.limited {
		crate::dialog::hint(ui, "reactions-show-users-too-long");
	} else if let Some(error) = list.error {
		crate::dialog::notice(ui, crate::dialog::Level::Warning, error);
		more = page_button(ui, "reactions-show-users-retry", list.can_page);
	} else if !list.exhausted {
		if list.loading {
			// A first page shows its placeholder rows above instead.
			if !list.users.is_empty() {
				pending_reactors(ui, list.loading_key, 2);
			}
		} else {
			more = page_button(ui, "reactions-show-users-load-more", list.can_page);
		}
	}
	more
}

/// Asks for a page of an account list. Returns whether it was clicked.
fn page_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> bool {
	ui.add_enabled_ui(enabled, |ui| {
		crate::dialog::action(ui, label, crate::dialog::Action::Neutral)
			.on_disabled_hover_text(crate::i18n::translate(
				"timeline-show-with-scroll-wait-for-readable-current-message-history",
			))
			.clicked()
	})
	.inner
}

pub fn show_users(
	ctx: &egui::Context,
	state: &mut client_core::State,
	avatars: &mut crate::avatars::Avatars,
	commands: &mut Vec<client_core::Command>,
) -> Option<model::User> {
	let details = state
		.reactions
		.users
		.as_ref()
		.filter(|details| details.open)?;
	let reactions = state
		.timeline
		.get(details.message)
		.and_then(|message| message.reactions.clone())
		.unwrap_or_default();
	let mut select = None;
	let mut more = false;
	let mut close = false;
	let mut profile = None;
	let response = crate::dialog::Dialog::new(
		"reaction-users",
		crate::i18n::translate("reactions-show-users-reactions"),
	)
	.width(560.0)
	.show(ctx, |dialog| {
		dialog.content(|ui| {
			ui.horizontal_wrapped(|ui| {
				for reaction in &reactions {
					let selected = details.emoji.same(&reaction.emoji);
					let visible = next_pill_visible(ui);
					if ui
						.add(
							reaction_button(
								ui.ctx(),
								avatars,
								&reaction.emoji,
								reaction.count,
								state.demo,
								visible,
							)
							.selected(selected),
						)
						.clicked()
						&& !selected
					{
						select = Some(reaction.emoji.clone());
					}
				}
			});
		});
		// As many reactor rows as the reaction counts, up to what the list shows unscrolled.
		// Dialog content spaces its rows 8px apart.
		let pitch = REACTOR.height + 8.0;
		let fits = ((dialog.scroll_height(LIST_RESERVED) + 8.0) / pitch).floor();
		let first_page = reactions
			.iter()
			.find(|reaction| details.emoji.same(&reaction.emoji))
			.map_or(3, |reaction| reaction.count as usize)
			.clamp(1, fits.max(1.0) as usize);
		dialog.scroll(LIST_RESERVED, |ui| {
			more = user_list(
				ui,
				avatars,
				UserList {
					users: &details.users,
					loading: details.loading,
					exhausted: details.exhausted,
					limited: details.limited,
					error: details.error,
					can_page: true,
					first_page,
					loading_key: "reactions-show-users-loading-reactions",
					empty_key: "reactions-show-users-nobody-currently-has-this-reaction",
					demo: state.demo,
				},
				&mut profile,
			);
		});
		dialog.footer(|ui| {
			close = crate::dialog::action(
				ui,
				"reactions-show-users-close",
				crate::dialog::Action::Primary,
			)
			.clicked();
		});
	});
	close |= response.close || profile.is_some();
	if close {
		state.close_reaction_users();
	} else if let Some(emoji) = select {
		if let Some(command) = state.request_reaction_users(details.message, emoji, true) {
			commands.push(command);
		}
	} else if more && let Some(command) = state.next_reaction_users_page() {
		commands.push(command);
	}
	profile
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn keyboard_reaction_toggle_and_disabled_refresh_emit_only_local_actions() {
		let values = vec![Reaction {
			emoji: ReactionEmoji {
				id: None,
				name: Some("👍".into()),
			},
			count: 3,
			me: true,
			me_burst: false,
		}];
		for (enabled, toggle) in [(true, true), (false, true), (true, false), (false, false)] {
			let ctx = egui::Context::default();
			crate::emoji::install(&ctx);
			let mut action = None;
			for key in [None, Some(egui::Key::Tab), Some(egui::Key::Enter)] {
				let input = egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(240.0, 180.0),
					)),
					events: key
						.map(|key| {
							vec![egui::Event::Key {
								key,
								physical_key: None,
								pressed: true,
								repeat: false,
								modifiers: egui::Modifiers::NONE,
							}]
						})
						.unwrap_or_default(),
					..Default::default()
				};
				let mut output = ctx.run_ui(input, |ui| {
					action = show(
						ui,
						Some(&values),
						enabled,
						false,
						false,
						(&mut crate::avatars::Avatars::default(), true),
						model::Id(1),
						None,
						|_, add| {
							assert!(!add, "The owned reaction is removed");
							toggle
						},
						false,
						true,
					);
				});
				assert!(output.platform_output.commands.is_empty());
				output.textures_delta.clear();
			}
			assert!(
				matches!(action, Some(Action::Toggle(ref emoji)) if toggle && emoji.same(&values[0].emoji))
					|| (!toggle && action.is_none())
			);
		}
	}

	#[test]
	fn add_pill_stays_painted_and_inert_while_a_reaction_write_is_in_flight() {
		// Regression (#1612): clicking an existing reaction starts an optimistic
		// write, and the pill used to be skipped entirely while `busy`, so the add
		// control vanished next to the reaction the reader had just clicked.
		let values = vec![Reaction {
			emoji: ReactionEmoji {
				id: None,
				name: Some("👍".into()),
			},
			count: 3,
			me: false,
			me_burst: false,
		}];
		let ctx = egui::Context::default();
		crate::emoji::install(&ctx);
		let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 200.0));
		let mut avatars = crate::avatars::Avatars::default();
		let mut run = |ctx: &egui::Context,
		               avatars: &mut crate::avatars::Avatars,
		               input: egui::RawInput,
		               writing: bool|
		 -> (egui::FullOutput, Option<Action>, Option<egui::Rect>) {
			let mut action = None;
			ctx.data_mut(|data| {
				data.remove::<egui::Rect>(egui::Id::unique("test-add-reaction-pill"))
			});
			let mut output = ctx.run_ui(input, |ui| {
				action = show(
					ui,
					Some(&values),
					true,
					writing,
					false,
					(avatars, true),
					model::Id(1),
					None,
					|_, _| true,
					true,
					true,
				);
			});
			let pill_rect = ctx.data(|data| {
				data.get_temp::<egui::Rect>(egui::Id::unique("test-add-reaction-pill"))
			});
			output.textures_delta.clear();
			(output, action, pill_rect)
		};
		let (idle, _, pill_rect) = run(
			&ctx,
			&mut avatars,
			egui::RawInput {
				screen_rect: Some(screen),
				..Default::default()
			},
			false,
		);
		let pill = pill_rect.expect("the add pill is allocated while idle");
		let glyph_color = |output: &egui::FullOutput| {
			output
				.shapes
				.iter()
				.find_map(|clipped| match &clipped.shape {
					egui::Shape::Mesh(mesh) if mesh.calc_bounds().intersects(pill) => {
						mesh.vertices.first().map(|vertex| vertex.color)
					}
					_ => None,
				})
		};
		// Captured with the pointer away from the pill: inactive fg, not hovered.
		let idle_color = glyph_color(&idle).expect("idle pill paints its glyph");
		let center = pill.center();
		let press = |pressed: bool| egui::RawInput {
			screen_rect: Some(screen),
			events: vec![
				egui::Event::PointerMoved(center),
				egui::Event::PointerButton {
					pos: center,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: egui::Modifiers::NONE,
				},
			],
			..Default::default()
		};
		// The idle pill is a live click target.
		let (_, action, _) = run(&ctx, &mut avatars, press(true), false);
		assert!(action.is_none(), "press alone does not open the picker");
		let (_, action, _) = run(&ctx, &mut avatars, press(false), false);
		assert!(
			matches!(action, Some(Action::Add(..))),
			"idle pill still opens the picker: {action:?}"
		);
		// While the write is in flight the pill stays allocated and inert: a click
		// on it emits nothing, and its rect does not move.
		let (output, action, pill_rect) = run(&ctx, &mut avatars, press(true), true);
		assert!(
			action.is_none(),
			"the in-flight pill takes no press: {action:?}"
		);
		assert_eq!(pill_rect, Some(pill), "the pill keeps its place while busy");
		let painted_rect = output.shapes.iter().any(|clipped| match &clipped.shape {
			egui::Shape::Rect(shape) => shape.rect.intersects(pill),
			_ => false,
		});
		let busy_color = glyph_color(&output).expect("busy pill paints its glyph");
		assert!(painted_rect, "busy pill paints its frame");
		assert_eq!(
			busy_color,
			idle_color.gamma_multiply(0.4),
			"busy pill dims its glyph"
		);
		let (_, action, pill_rect) = run(&ctx, &mut avatars, press(false), true);
		assert!(
			action.is_none(),
			"the in-flight pill takes no click: {action:?}"
		);
		assert_eq!(pill_rect, Some(pill), "the pill keeps its place while busy");
		// After the write settles the pill is clickable again. Render an idle frame
		// first so the press follows a pass that recorded the pill (egui hit-tests
		// previous-pass widgets), then send the press and release. This keeps the
		// check on the same widget that was inert, not a freshly allocated one.
		let (_, action, idle_rect) = run(
			&ctx,
			&mut avatars,
			egui::RawInput {
				screen_rect: Some(screen),
				..Default::default()
			},
			false,
		);
		assert!(action.is_none(), "idle frame does nothing: {action:?}");
		let (_, action, _) = run(&ctx, &mut avatars, press(true), false);
		assert!(
			action.is_none(),
			"press after settling does not open the picker: {action:?}"
		);
		let (_, action, _) = run(&ctx, &mut avatars, press(false), false);
		assert!(
			matches!(action, Some(Action::Add(..))),
			"the pill is live again after the write settles: {action:?}"
		);
		assert_eq!(
			idle_rect,
			Some(pill),
			"the pill keeps its place after settling"
		);
	}
}
