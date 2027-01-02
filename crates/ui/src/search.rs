use crate::{design, icons};
use client_core::{Command, State};
use egui::RichText;
use model::Id;

/// Width of the results pane when the window is wide enough to keep the timeline readable.
pub const PANE_WIDTH: f32 = 420.0;
/// Header search width in both its pill and active states.
pub const SEARCH_WIDTH: f32 = 180.0;
const FILTER_WIDTH: f32 = 444.0 * 0.9;
#[path = "search_date_picker.rs"]
mod date_picker;
#[path = "search_filters.rs"]
mod filters;

#[derive(Default)]
pub struct SearchUi {
	pub open: bool,
	page_input: String,
	page_request: Option<u64>,
	pins: bool,
	query: String,
	channel: Option<Id>,
	focus: bool,
	composing: bool,
	ime_frame: bool,
	pending_submit: bool,
	filters_open: bool,
	hide_highlight: bool,
	filter_draft: Option<filters::Draft>,
	/// Names behind the readable `from:`/`mentions:`/`in:` tokens in `query`.
	labels: filters::Labels,
	/// Replace IDs in an externally supplied query with names on the next frame.
	relabel: bool,
	search_anchor: Option<egui::Rect>,
	suggestion_index: usize,
	/// The last searches as sent, with IDs rather than names, newest first; session only, like
	/// the rest of search.
	history: Vec<String>,
	formats: crate::markdown::FormatCache,
	/// Bounded message shells for the current page so the chat media renderers can draw hits.
	previews: std::collections::HashMap<Id, model::Message>,
	/// Attachment viewer open on a result: (message, attachment).
	viewing: Option<(Id, Id)>,
	pub opening: Option<String>,
	pub channel_reference: Option<Id>,
	pub channel_reference_load: Option<Id>,
	/// Plugin message actions offered in a result's context menu.
	pub(crate) extension_actions: std::sync::Arc<Vec<crate::extensions_ui::MenuAction>>,
	/// Plugin message action chosen on a result this frame, with the message it applies to.
	pub(crate) extension_request: Option<(
		crate::extensions_ui::MenuAction,
		String,
		crate::extensions_ui::MessageTarget,
	)>,
}

fn scope_name(state: &State) -> Option<String> {
	let channel = state.selected.and_then(|id| state.channel(id))?;
	if let Some(guild) = channel.guild {
		return state
			.guild(guild)
			.map(|entry| entry.name.clone())
			.or_else(|| Some(state.conversation_name(channel).to_owned()));
	}
	// DMs keep the other person's name. Groups keep their name as stored: an
	// explicit name, or the generated joined recipient names for an unnamed group
	// (`ChannelDto::into_model`). The search fields truncate long names to fit.
	Some(match channel.kind {
		// A cleared rename leaves an empty name; fall back to the joined recipients.
		3 if channel.name.trim().is_empty() && !channel.recipients.is_empty() => channel
			.recipients
			.iter()
			.map(|user| state.user_display_name(user))
			.collect::<Vec<_>>()
			.join(", "),
		_ => state.conversation_name(channel).to_owned(),
	})
}

pub(crate) fn scope_hint(state: &State) -> String {
	// Servers are searched as a whole, like Discord; `in:` narrows to channels.
	scope_name(state).map_or_else(
		|| crate::i18n::translate("search-header-input-search"),
		|name| crate::i18n::translate_args("search-header-input-search-in", &[("name", &name)]),
	)
}

impl SearchUi {
	/// Refocus the current query without dropping its page or scroll position.
	pub fn focus_conversation(&mut self, channel: Id, state: &State) {
		if self.open && (self.composing || self.filter_draft.is_some() || self.viewing.is_some()) {
			return;
		}
		if self.channel != Some(channel) || !self.open || self.pins {
			self.query.clear();
			if state
				.channel(channel)
				.is_some_and(|entry| entry.guild.is_some())
			{
				self.query = filters::display(&format!("in:{channel}"), state, &mut self.labels);
				self.query.push(' ');
			}
			self.relabel = false;
		}
		self.channel = Some(channel);
		self.open = true;
		self.pins = false;
		self.focus = true;
		self.filters_open = false;
		self.filter_draft = None;
		self.viewing = None;
	}
	pub(super) fn open_extension(&mut self, channel: Id, pins: bool, query: Option<String>) {
		self.channel = Some(channel);
		self.open = true;
		self.pins = pins;
		self.query = query.unwrap_or_default();
		self.relabel = true;
		self.focus = !pins;
		self.filters_open = false;
		self.filter_draft = None;
		self.pending_submit = false;
		self.viewing = None;
	}
	/// Closes the search pane and its filter popup and draft, whatever its current state.
	pub(super) fn close(&mut self) {
		self.open = false;
		self.focus = false;
		self.filters_open = false;
		self.filter_draft = None;
		self.pending_submit = false;
	}

	pub fn toggle(&mut self, pins: bool) -> bool {
		self.open = !self.open || self.pins != pins;
		self.pins = pins;
		self.focus = self.open;
		self.filters_open = self.open && !pins;
		// A reopened menu starts on "Search for", not on the row picked last time.
		self.suggestion_index = 0;
		self.open
	}
	/// Fixture-only: open a text search for `query` and submit it on the next frame.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview(&mut self, query: &str) {
		self.open = true;
		self.pins = false;
		self.query = query.to_owned();
		self.relabel = true;
		self.pending_submit = true;
		self.filters_open = filters::active_token(query).is_some();
		self.focus = self.filters_open;
	}
	/// Fixture-only: open the pins popout and request the first page on the next frame.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_pins(&mut self) {
		self.open = true;
		self.pins = true;
		self.pending_submit = true;
	}
	/// True while the pane shows pinned messages rather than query results.
	pub fn pins(&self) -> bool {
		self.pins
	}
	/// Per-frame bookkeeping: Escape closes, navigation resets and closed views cancel requests.
	/// `escape_available` is false while a modal above search owns Escape for this frame.
	pub fn sync(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		commands: &mut Vec<Command>,
		escape_available: bool,
	) {
		if escape_available
			&& self.open
			&& self.filter_draft.is_none()
			&& self.viewing.is_none()
			&& ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
		{
			self.open = false;
			self.filters_open = false;
		}
		if self.channel != state.selected {
			self.channel = state.selected;
			// A fixture preview adopts the initial selection instead of closing.
			if !self.pending_submit {
				self.query.clear();
				self.filter_draft = None;
				self.open = false;
			}
		}
		if !self.open {
			self.formats.retain(|_| false);
			self.previews.clear();
			self.viewing = None;
			self.filters_open = false;
			self.filter_draft = None;
			if state.search.is_some() {
				commands.push(state.clear_search());
			}
			return;
		}
		if state
			.search
			.as_ref()
			.is_some_and(|view| view.pins != self.pins)
			|| (!state.can_search() && state.search.is_some())
		{
			commands.push(state.clear_search());
		}
		let on_page = |id: Id| {
			state
				.search
				.as_ref()
				.and_then(|view| view.page.as_ref())
				.is_some_and(|page| page.hits.iter().any(|hit| hit.id == id))
		};
		if std::mem::take(&mut self.relabel) {
			self.query = filters::display(&self.query, state, &mut self.labels);
		}
		self.formats.retain(on_page);
		self.previews.retain(|id, _| on_page(*id));
		if self.viewing.is_some_and(|(message, _)| !on_page(message)) {
			self.viewing = None;
		}
		// Idle Wayland/Fcitx emits empty preedits; only real composition or its dismissal
		// counts, so an idle event cannot silently block Enter/navigation.
		self.ime_frame = self.composing;
		let real_ime = ctx.input(|i| i.events.iter().any(crate::ime_updates_text));
		self.ime_frame |= real_ime;
		ctx.input(|i| {
			for event in &i.events {
				if let egui::Event::Ime(event) = event {
					self.composing =
						matches!(event, egui::ImeEvent::Preedit { text,.. } if !text.is_empty());
				}
			}
		});
	}
	/// Query field shown in the conversation header while a text search is open.
	pub fn header_input(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		let allowed = state.can_search();
		let mut submit = false;
		let hint = scope_hint(state);
		let frame = egui::Frame::new()
			.fill(design::glass(ui, colors.base).0)
			.corner_radius(6)
			.stroke(egui::Stroke::new(1.0, colors.border))
			.inner_margin(egui::Margin::symmetric(8, 0))
			.show(ui, |ui| {
				ui.set_height(28.0);
				ui.horizontal_centered(|ui| {
					ui.spacing_mut().item_spacing.x = 6.0;
					let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, width: f32| {
						let mut job = filters::highlight(ui, text.as_str(), width);
						for section in &mut job.sections {
							section.format.font_id = egui::FontId::proportional(13.0);
						}
						ui.fonts_mut(|fonts| fonts.layout_job(job))
					};
					// Elide the hint against this frame's actual field width, so a
					// long scope name shrinks to fit a clamped bar and uses a wide
					// one in full, with no fixed character cap.
					let hint_max_width = (ui.available_width() - 28.0).max(1.0);
					let mut hint_job = egui::text::LayoutJob::simple_singleline(
						hint,
						egui::FontId::proportional(13.0),
						colors.muted,
					);
					hint_job.wrap = egui::text::TextWrapping::truncate_at_width(hint_max_width);
					let hint = egui::WidgetText::from(ui.painter().layout_job(hint_job));
					let output = egui::TextEdit::singleline(&mut self.query)
						.id_salt("conversation-search-query")
						.char_limit(256)
						.frame(egui::Frame::NONE)
						.hint_text(hint)
						.layouter(&mut layouter)
						.desired_width((ui.available_width() - 28.0).max(30.0))
						.show(ui);
					let input = output
						.response
						.response
						.accessible_name(crate::i18n::translate(
							"search-pane-search-this-conversation",
						));
					if self.focus {
						input.request_focus();
						self.focus = false;
						// Selecting a filter appends to the query; keep the caret at the end
						// instead of leaving it at its stale position from before the change.
						let mut cursor_state = output.state;
						let end = egui::text::CCursor::end_of_str(&self.query);
						cursor_state
							.cursor
							.set_char_range(Some(egui::text::CCursorRange::one(end)));
						cursor_state.store(ui.ctx(), input.id);
					}
					if input.clicked() || input.changed() {
						self.filters_open = true;
						self.suggestion_index = 0;
					}
					// While the menu is open it takes Enter itself, after that frame's arrow keys.
					submit = allowed
						&& filters::active_token(&self.query).is_none()
						&& !self.filters_open
						&& input.lost_focus()
						&& ui.input(|i| i.key_pressed(egui::Key::Enter))
						&& !self.ime_frame;
					if icons::button(
						ui,
						icons::Icon::Close,
						22.0,
						&crate::i18n::translate("search-header-input-close-search"),
					)
					.clicked()
					{
						// Like Discord, the X clears the query and its results, then closes.
						self.query.clear();
						self.open = false;
						self.filters_open = false;
						if state.search.as_ref().is_some_and(|view| !view.pins) {
							commands.push(state.clear_search());
						}
					}
				});
			});
		self.search_anchor = Some(frame.response.rect);
		if submit {
			self.submit(state, commands);
		}
	}
	/// The typed query with readable filter labels resolved to the IDs Discord expects.
	fn wire(&self, state: &State) -> Result<String, &'static str> {
		let query = filters::wire(self.query.trim(), state, &self.labels)?;
		model::search_terms(&query)?;
		Ok(query)
	}
	fn submit(&mut self, state: &mut State, commands: &mut Vec<Command>) {
		if let Ok(query) = self.wire(state) {
			self.search(state, commands, query);
		}
	}
	/// Searches for a wire `query`, as typed or as remembered in the history.
	fn search(&mut self, state: &mut State, commands: &mut Vec<Command>, query: String) {
		let trailing_separator = self.query.ends_with(char::is_whitespace);
		if let Some(command) = state.request_search(query.clone(), None) {
			commands.push(command);
			self.query = filters::display(&query, state, &mut self.labels);
			// IDs, not names: two people can share a display name.
			self.remember(query.trim().to_owned());
			if trailing_separator {
				self.query.push(' ');
			}
			self.filters_open = false;
		}
	}
	/// Keeps the four most recent distinct searches, as Discord's History lists them.
	fn remember(&mut self, query: String) {
		const HISTORY: usize = 4;
		if query.is_empty() {
			return;
		}
		self.history.retain(|known| *known != query);
		self.history.insert(0, query);
		self.history.truncate(HISTORY);
	}
	pub fn results_visible(&self, state: &State) -> bool {
		self.open && !self.pins && (self.pending_submit || state.search.is_some())
	}
	fn open_filters(&mut self, state: &State) {
		let query = filters::without_partial(&self.query);
		let query = filters::wire(query, state, &self.labels).unwrap_or_else(|_| query.to_owned());
		self.filter_draft = Some(filters::Draft::new(&query));
		self.filters_open = false;
	}
	pub fn overlays(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		avatars: &mut crate::avatars::Avatars,
		commands: &mut Vec<Command>,
	) {
		if !self.open || self.pins {
			return;
		}
		let mut submit = false;
		let mut repeat = None;
		if let Some(draft) = &mut self.filter_draft {
			match draft.show(ctx, state, avatars) {
				filters::Action::Apply(query) => {
					self.query = filters::display(&query, state, &mut self.labels);
					self.filter_draft = None;
					submit = true;
				}
				filters::Action::Cancel => self.filter_draft = None,
				filters::Action::None => {}
			}
		} else if self.filters_open
			&& let Some(anchor) = self.search_anchor
		{
			let colors = design::palette_for(ctx);
			let bounds = ctx.content_rect().shrink(8.0);
			let width = FILTER_WIDTH.min(bounds.width());
			let popup = egui::Area::new(egui::Id::unique("search-filters"))
				.order(egui::Order::Foreground)
				.fixed_pos(egui::pos2(
					(anchor.right() - width).max(bounds.left()),
					anchor.bottom() + 8.0,
				))
				.constrain_to(bounds)
				.show(ctx, |ui| {
					egui::Frame::new()
						.fill(colors.base)
						.stroke(egui::Stroke::new(1.0, colors.border))
						.corner_radius(8)
						.inner_margin(10)
						.show(ui, |ui| {
							ui.set_width((width - 20.0).max(1.0));
							ui.spacing_mut().item_spacing.y = 4.0;
							if let Some((start, key, typed)) = filters::active_token(&self.query)
								&& key == "has"
							{
								// Discord's "Message Contains" list; a pick searches at once.
								let typed = typed.to_lowercase();
								let values: Vec<&str> = filters::HAS
									.iter()
									.copied()
									.filter(|value| value.starts_with(typed.as_str()))
									.collect();
								ui.label(
									design::semibold(
										ui,
										crate::i18n::translate("search-overlays-message-contains"),
										12.0,
									)
									.color(colors.muted),
								);
								let down = ctx.input_mut(|i| {
									i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
								});
								let up = ctx.input_mut(|i| {
									i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)
								});
								if down {
									self.suggestion_index = self.suggestion_index.saturating_add(1);
								}
								if up {
									self.suggestion_index = self.suggestion_index.saturating_sub(1);
								}
								self.suggestion_index =
									self.suggestion_index.min(values.len().saturating_sub(1));
								let enter = !self.ime_frame
									&& ctx.input_mut(|i| {
										i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
									});
								let mut chosen = None;
								for (index, value) in values.iter().enumerate() {
									let selected = index == self.suggestion_index;
									// The highlighted row is filled, like the user and channel lists.
									let background = ui.painter().add(egui::Shape::Noop);
									let row = filters::suggestion_row(
										ui,
										&format!("has-{value}"),
										value,
										"",
									);
									if selected && !row.hovered() {
										ui.painter().set(
											background,
											egui::Shape::rect_filled(row.rect, 6, colors.raised),
										);
									}
									if row.clicked() || (enter && selected) {
										chosen = Some(*value);
									}
								}
								if values.is_empty() {
									ui.label(crate::i18n::translate(
										"search-overlays-no-matching-content-types",
									));
								}
								if let Some(value) = chosen {
									let query = format!("{}has:{value} ", &self.query[..start]);
									if model::valid_search_query(&query) {
										self.query = query;
										self.filters_open = false;
										self.focus = true;
										submit = state.can_search();
									}
								}
							} else if let Some((start, key, typed)) =
								filters::active_token(&self.query)
							{
								let typed = typed.to_lowercase();
								let users = filters::users(state);
								let channels = filters::channels(state);
								// (label, id) per suggestion; users and channels share the list.
								let matching: Vec<(String, Id)> = if key == "in" {
									channels
										.iter()
										.filter(|channel| {
											filters::label(&channel.name)
												.to_lowercase()
												.contains(typed.trim_start_matches('#'))
										})
										.take(100)
										.map(|channel| (filters::label(&channel.name), channel.id))
										.collect()
								} else {
									filters::matching_users(&users, &typed)
										.into_iter()
										.take(100)
										.map(|user| (filters::user_label(user), user.id))
										.collect()
								};
								ui.label(
									design::semibold(
										ui,
										crate::i18n::translate_if_key(match key {
											"from" => "search-overlays-from-user",
											"in" => "search-overlays-in-channel",
											_ => "search-overlays-mentions-user",
										}),
										12.0,
									)
									.color(colors.muted),
								);
								let down = ctx.input_mut(|i| {
									i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
								});
								let up = ctx.input_mut(|i| {
									i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)
								});
								if down {
									self.suggestion_index = self.suggestion_index.saturating_add(1);
								}
								if up {
									self.suggestion_index = self.suggestion_index.saturating_sub(1);
								}
								self.suggestion_index =
									self.suggestion_index.min(matching.len().saturating_sub(1));
								let enter = !self.ime_frame
									&& ctx.input_mut(|i| {
										i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
									});
								let mut chosen = None;
								egui::ScrollArea::vertical()
									.max_height(260.0)
									.show(ui, |ui| {
										for (index, (label, id)) in matching.iter().enumerate() {
											let selected = index == self.suggestion_index;
											let row = if key == "in" {
												let channel = channels
													.iter()
													.find(|channel| channel.id == *id);
												channel.map(|channel| {
													filters::channel_row(
														ui, state, channel, selected,
													)
												})
											} else {
												let user = users.iter().find(|user| user.id == *id);
												user.map(|user| {
													filters::user_row(
														ui, user, avatars, state.demo, selected,
													)
												})
											};
											let Some(row) = row else {
												continue;
											};
											if selected && (up || down) {
												row.scroll_to_me(None);
											}
											if row.clicked() || (enter && selected) {
												chosen = Some((label.clone(), *id));
											}
										}
										if matching.is_empty() {
											ui.label(crate::i18n::translate_if_key(
												if key == "in" {
													"search-overlays-no-matching-channels"
												} else {
													"search-overlays-no-matching-users-in-this-conversation"
												},
											));
										}
									});
								if let Some((label, id)) = chosen {
									let label = if key == "in" {
										label
									} else {
										self.labels.user_token(label, id, &users)
									};
									let query = format!("{}{key}:{label} ", &self.query[..start]);
									if model::valid_search_query(&query) {
										self.labels.remember(
											if key == "in" { "channel" } else { "user" },
											&label,
											id,
											&query,
										);
										self.query = query;
										self.filters_open = false;
										self.focus = true;
										// Like Discord, picking someone shows their messages at once.
										submit = state.can_search();
									}
								}
							} else {
								let server = filters::guild(state).is_some();
								let menu: Vec<_> = [
									(
										"search-open-filters-from-a-specific-user",
										"search-open-filters-from-user",
										"from",
									),
									(
										"search-open-filters-in-a-specific-channel",
										"search-open-filters-in-channel",
										"in",
									),
									(
										"search-open-filters-includes-a-specific-type-of-data",
										"search-open-filters-has-link-embed-or-file",
										"has",
									),
									(
										"search-open-filters-mentions-a-specific-user",
										"search-open-filters-mentions-user",
										"mentions",
									),
									(
										"search-open-filters-more-filters",
										"search-open-filters-dates-author-type-and-more",
										"",
									),
								]
								.into_iter()
								.filter(|(_, _, key)| *key != "in" || server)
								.collect();
								// Row 0 searches the typed text, then come the filters and the history.
								let rows = 1 + menu.len() + self.history.len();
								let down = ctx.input_mut(|i| {
									i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
								});
								let up = ctx.input_mut(|i| {
									i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)
								});
								if down {
									self.suggestion_index = self.suggestion_index.saturating_add(1);
								}
								if up {
									self.suggestion_index = self.suggestion_index.saturating_sub(1);
								}
								self.suggestion_index = self.suggestion_index.min(rows - 1);
								let selected = self.suggestion_index;
								// Read after the arrow keys, so Enter acts on the row they moved to.
								let enter = !self.ime_frame
									&& ctx.input_mut(|i| {
										i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
									});
								// Fill the highlighted row, like the user and channel lists.
								let highlight =
									|ui: &egui::Ui,
									 background: egui::layers::ShapeIdx,
									 row: &egui::Response| {
										if !row.hovered() {
											ui.painter().set(
												background,
												egui::Shape::rect_filled(
													row.rect,
													6,
													colors.raised,
												),
											);
										}
									};
								let searchable = state.can_search() && self.wire(state).is_ok();
								let background = ui.painter().add(egui::Shape::Noop);
								let row = ui
									.add_enabled_ui(searchable, |ui| {
										filters::suggestion_row(
											ui,
											"search",
											&format!(
												"{} {}",
												crate::i18n::translate(
													"search-overlays-search-for"
												),
												self.query.trim()
											),
											"",
										)
									})
									.inner;
								if selected == 0 && searchable {
									highlight(ui, background, &row);
								}
								submit = row.clicked() || (enter && selected == 0 && searchable);
								ui.separator();
								ui.add_space(6.0);
								ui.horizontal(|ui| {
									ui.add_space(10.0);
									ui.label(
										design::semibold(
											ui,
											crate::i18n::translate("search-overlays-filters"),
											12.0,
										)
										.color(colors.muted),
									);
								});
								for (index, (title, detail, key)) in menu.into_iter().enumerate() {
									let index = 1 + index;
									let background = ui.painter().add(egui::Shape::Noop);
									let row = filters::suggestion_row(
										ui,
										key,
										&crate::i18n::translate_if_key(title),
										&crate::i18n::translate_if_key(detail),
									);
									if selected == index {
										highlight(ui, background, &row);
									}
									if row.clicked() || (enter && selected == index) {
										if matches!(key, "from" | "mentions" | "in" | "has") {
											let query = format!("{} {key}:", self.query.trim());
											if query.len() <= 1024 && query.chars().count() <= 256 {
												self.query = query.trim_start().to_owned();
												self.focus = true;
												// The value list that opens next starts at its first row.
												self.suggestion_index = 0;
											}
										} else {
											self.open_filters(state);
										}
									}
								}
								if !self.history.is_empty() {
									ui.separator();
									ui.add_space(4.0);
									let mut clear = false;
									ui.horizontal(|ui| {
										ui.add_space(10.0);
										ui.label(
											design::semibold(
												ui,
												crate::i18n::translate("search-overlays-history"),
												12.0,
											)
											.color(colors.muted),
										);
										ui.with_layout(
											egui::Layout::right_to_left(egui::Align::Center),
											|ui| {
												clear = icons::button(
													ui,
													icons::Icon::Trash,
													22.0,
													&crate::i18n::translate(
														"search-overlays-clear-history",
													),
												)
												.clicked();
											},
										);
									});
									let first = rows - self.history.len();
									for (index, query) in
										self.history.clone().into_iter().enumerate()
									{
										let index = first + index;
										let label =
											filters::display(&query, state, &mut self.labels);
										let background = ui.painter().add(egui::Shape::Noop);
										let row =
											filters::suggestion_row(ui, "history", &label, "");
										if selected == index {
											highlight(ui, background, &row);
										}
										if row.clicked() || (enter && selected == index) {
											repeat = Some(query);
										}
									}
									if clear {
										self.history.clear();
									} else if repeat.is_some() {
										self.focus = true;
									}
								}
							}
						});
				});
			let outside = ctx.input(|i| {
				i.pointer.any_pressed()
					&& i.pointer
						.interact_pos()
						.is_some_and(|p| !anchor.contains(p) && !popup.response.rect.contains(p))
			});
			if outside {
				self.filters_open = false;
			}
		}
		if let Some(query) = repeat {
			// The remembered IDs are searched as they were; names could now mean someone else.
			self.query.clear();
			self.search(state, commands, query);
			self.filters_open = false;
		} else if submit {
			if self.query.trim().is_empty() {
				commands.push(state.clear_search());
			} else {
				self.submit(state, commands);
			}
			self.filters_open = false;
		}
	}
	/// Anchored pinned-messages popout under the header pin button, like Discord's.
	#[allow(clippy::too_many_arguments)]
	pub fn pins_popout(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		anchor: egui::Rect,
		dm: bool,
		commands: &mut Vec<Command>,
		avatars: &mut crate::avatars::Avatars,
		mut media: MediaUi<'_>,
		profile: &mut crate::profiles::ProfileSession,
	) {
		if !(self.open && self.pins) {
			return;
		}
		if std::mem::take(&mut self.pending_submit)
			&& let Some(command) = state.request_pins()
		{
			commands.push(command);
		}
		let ctx = ui.ctx().clone();
		let viewing = self.viewing.is_some();
		let colors = design::palette_for(&ctx);
		let bounds = ctx.content_rect().shrink(8.0);
		let width = PANE_WIDTH.min(bounds.width());
		let max_height = (bounds.height() * 0.7).clamp(240.0, 560.0);
		let x = (anchor.right() - width)
			.min(bounds.right() - width)
			.max(bounds.left());
		let y = (anchor.bottom() + 8.0).min(bounds.bottom() - 120.0);
		let area = egui::Area::new(egui::Id::unique("pins-popout"))
			.kind(egui::UiKind::Popup)
			.order(egui::Order::Foreground)
			.fixed_pos(egui::pos2(x, y))
			.constrain_to(bounds)
			.interactable(true)
			.show(&ctx, |ui| {
				egui::Frame::new()
					.fill(colors.sidebar)
					.stroke(egui::Stroke::new(1.0, colors.border))
					.corner_radius(8)
					.shadow(egui::epaint::Shadow {
						offset: [0, 8],
						blur: 24,
						spread: 0,
						color: egui::Color32::from_black_alpha(96),
					})
					.show(ui, |ui| {
						ui.set_width(width);
						ui.set_max_height(max_height);
						ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
						// Header.
						egui::Frame::new()
							.fill(colors.base)
							.corner_radius(egui::CornerRadius {
								nw: 8,
								ne: 8,
								..Default::default()
							})
							.inner_margin(egui::Margin::symmetric(16, 0))
							.show(ui, |ui| {
								ui.set_width(ui.available_width());
								ui.set_height(48.0);
								ui.horizontal_centered(|ui| {
									ui.spacing_mut().item_spacing.x = 8.0;
									icons::inline(ui, icons::Icon::Pin, 20.0, colors.muted);
									ui.label(
										design::semibold(
											ui,
											crate::i18n::translate(
												"search-pins-popout-pinned-messages",
											),
											16.0,
										)
										.color(colors.text_strong),
									);
									ui.with_layout(
										egui::Layout::right_to_left(egui::Align::Center),
										|ui| {
											if icons::button(
												ui,
												icons::Icon::Close,
												28.0,
												&crate::i18n::translate("search-pins-popout-close"),
											)
											.clicked()
											{
												self.open = false;
											}
											let reload = ui
												.add_enabled_ui(state.can_search(), |ui| {
													icons::button(
														ui,
														icons::Icon::Reload,
														28.0,
														&crate::i18n::translate(
															"search-pins-popout-reload-pins",
														),
													)
												})
												.inner;
											if self.focus {
												reload.request_focus();
												self.focus = false;
											}
											if reload.clicked()
												&& let Some(command) = state.request_pins()
											{
												commands.push(command);
											}
										},
									);
								});
							});
						ui.painter().hline(
							ui.max_rect().x_range(),
							ui.cursor().top(),
							egui::Stroke::new(1.0, colors.border),
						);
						let view = state.search.as_ref().filter(|view| view.pins);
						let empty = view.map_or(state.can_search(), |view| {
							view.page.as_ref().is_some_and(|page| {
								page.hits
									.iter()
									.all(|hit| !state.is_pinned(hit.channel, hit.id))
							})
						});
						if empty {
							Self::pins_empty(ui, dm);
						} else {
							egui::Frame::new()
								.inner_margin(egui::Margin::symmetric(12, 12))
								.show(ui, |ui| {
									ui.set_width(ui.available_width());
									self.pins_content(
										ui, state, commands, avatars, &mut media, profile,
									);
								});
						}
					});
			});
		let clicked_outside = ctx.input(|i| i.pointer.any_pressed())
			&& !area.response.rect.contains(
				ctx.input(|i| i.pointer.interact_pos())
					.unwrap_or(area.response.rect.center()),
			)
			&& !anchor.contains(
				ctx.input(|i| i.pointer.interact_pos())
					.unwrap_or(anchor.center()),
			);
		// A result's menu and its submenus may extend past the popout; pressing an entry there
		// must reach the menu instead of closing the popout under it.
		if clicked_outside && !viewing && !egui::Popup::is_any_open(&ctx) {
			self.open = false;
		}
		self.viewer(ui, state, avatars, media.download);
	}
	fn pins_empty(ui: &mut egui::Ui, dm: bool) {
		let colors = design::palette(ui);
		egui::Frame::new()
			.inner_margin(egui::Margin::symmetric(24, 36))
			.show(ui, |ui| {
				ui.set_width(ui.available_width());
				ui.vertical_centered(|ui| {
					let (rect, _) =
						ui.allocate_exact_size(egui::Vec2::splat(64.0), egui::Sense::hover());
					let face = colors.muted.gamma_multiply(0.35);
					ui.painter().circle_filled(rect.center(), 32.0, face);
					icons::paint(
						ui.painter(),
						icons::Icon::Pin,
						rect.shrink(16.0),
						colors.text,
					);
					ui.add_space(20.0);
					ui.label(
						design::medium(
							ui,
							crate::i18n::translate_if_key(if dm {
								"search-pins-empty-this-direct-message-doesn-t-have-any-pinned-messages-yet"
							} else {
								"search-pins-empty-this-channel-doesn-t-have-any-pinned-messages-yet"
							}),
							15.0,
						)
						.color(colors.text_strong),
					);
				});
			});
	}
	/// Pinned message cards, load-more control and status lines.
	fn pins_content(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
		avatars: &mut crate::avatars::Avatars,
		media: &mut MediaUi<'_>,
		profile: &mut crate::profiles::ProfileSession,
	) {
		let colors = design::palette(ui);
		let allowed = state.can_search();
		let mut older_pins = false;
		let mut target = None;
		ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
		if !allowed {
			ui.label(
				RichText::new(crate::i18n::translate(
					"search-pins-content-pinned-messages-are-unavailable-while-disconnected-or-without-channel-ac",
				))
				.small()
				.color(colors.muted),
			);
		}
		if let Some(view) = state.search.as_ref().filter(|view| view.pins) {
			if let Some(error) = view.error {
				ui.label(RichText::new(error).color(colors.danger));
			}
			let retry = view.error.is_some() && view.pin_before.is_some();
			if retry
				|| view
					.page
					.as_ref()
					.is_some_and(|page| page.pin_cursor.is_some())
			{
				older_pins = ui
					.push_id("older-pins", |ui| {
						ui.add_enabled(
							allowed && !view.loading,
							egui::Button::new(crate::i18n::translate_if_key(
								&(if retry {
									crate::i18n::translate("search-pins-content-retry-older-pins")
								} else {
									crate::i18n::translate("search-pins-content-older-pins")
								}),
							)),
						)
					})
					.inner
					.clicked();
			}
			// Every pins request clears its page; placeholder cards hold the list's place.
			if view.loading {
				result_placeholders(
					ui,
					if view.pin_before.is_some() {
						"search-pins-content-loading-older-pins"
					} else {
						"search-pins-content-loading-pinned-messages"
					},
					3,
				);
			}
			if let Some(page) = &view.page {
				egui::ScrollArea::vertical()
					.id_salt(("pins", view.request))
					.auto_shrink([false, true])
					.show(ui, |ui| {
						ui.spacing_mut().item_spacing.y = 8.0;
						for hit in &page.hits {
							if view.pins && !state.is_pinned(hit.channel, hit.id) {
								continue;
							}
							ui.push_id(hit.id, |ui| {
								self.result_card(
									ui,
									state,
									hit,
									"",
									avatars,
									media,
									profile,
									&mut target,
								);
							});
						}
					});
				if page.pin_cursor.is_none() && !view.loading && page.partial {
					ui.label(
						RichText::new(crate::i18n::translate(
							"search-pins-content-more-pins-may-exist-but-this-page-has-no-usable",
						))
						.small()
						.color(colors.muted),
					);
				}
			}
		}
		if older_pins && let Some(command) = state.request_older_pins() {
			commands.push(command);
		}
		if let Some(target) = target
			&& let Some(command) = state.open_search_hit(target)
		{
			commands.push(command);
			self.open = false;
		}
	}
	/// Results pane rendered where the member list normally lives.
	pub fn pane(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
		avatars: &mut crate::avatars::Avatars,
		media: MediaUi<'_>,
		profile: &mut crate::profiles::ProfileSession,
	) {
		let colors = design::palette(ui);
		let allowed = state.can_search();
		let mut submit = std::mem::take(&mut self.pending_submit) && !self.pins;
		let mut media = media;
		let mut target = None;
		ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
		if self.pins {
			ui.horizontal(|ui| {
				ui.label(
					design::semibold(
						ui,
						crate::i18n::translate("search-pane-pinned-messages"),
						16.0,
					)
					.color(colors.text_strong),
				);
				ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
					if icons::button(
						ui,
						icons::Icon::Close,
						28.0,
						&crate::i18n::translate("search-pane-close"),
					)
					.clicked()
					{
						self.open = false;
					}
					let reload = ui.add_enabled(
						allowed,
						egui::Button::new(crate::i18n::translate("search-pane-reload-pins")),
					);
					if self.focus {
						reload.request_focus();
						self.focus = false;
					}
					submit = reload.clicked();
				});
			});
			ui.separator();
			if submit && let Some(command) = state.request_pins() {
				commands.push(command);
			}
			self.pins_content(ui, state, commands, avatars, &mut media, profile);
			self.viewer(ui, state, avatars, media.download);
			return;
		}
		if submit {
			self.submit(state, commands);
		}
		let loading = state.search.as_ref().is_some_and(|view| view.loading);
		let title = match state.search.as_ref().and_then(|view| view.page.as_ref()) {
			Some(page) if !loading => crate::i18n::translate_args(
				if page.total == 1 {
					"search-pane-one-result"
				} else {
					"search-pane-many-results"
				},
				&[("count", &page.total.to_string())],
			),
			_ if loading => crate::i18n::translate("search-pane-searching"),
			_ => crate::i18n::translate("search-header-input-search"),
		};
		let active_query = state.search.as_ref().map_or_else(
			|| self.wire(state).unwrap_or_default(),
			|view| view.query.clone(),
		);
		let filter_count = model::search_terms(&active_query).map_or(0, |(_, filters)| {
			if date_picker::during_date(&active_query).is_some() {
				1 + filters
					.iter()
					.filter(|(key, _)| !matches!(*key, "min_id" | "max_id"))
					.count()
			} else {
				filters.len()
			}
		});
		ui.allocate_ui_with_layout(
			egui::vec2(ui.available_width(), CHIP_HEIGHT),
			egui::Layout::left_to_right(egui::Align::Center),
			|ui| {
				ui.label(design::semibold(ui, title, 14.0).color(colors.text_strong));
				ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
					ui.spacing_mut().item_spacing.x = 8.0;
					let settings_label = crate::i18n::translate("search-pane-settings");
					let settings = chip(ui, Chip::icon(icons::Icon::Gear, &settings_label));
					crate::menu::dropdown_end(&settings, |ui| {
						if crate::menu::Item::key("search-pane-hide-matching-text-highlight")
							.checked(self.hide_highlight)
							.pick(ui)
						{
							self.hide_highlight = !self.hide_highlight;
						}
					});
					let sort_label = crate::i18n::translate("search-pane-sort");
					let sort = chip(ui, Chip::new(icons::Icon::SortArrows, &sort_label));
					crate::menu::dropdown_end(&sort, |ui| {
						// Discord sorts every match, so Oldest starts at the very first message and
						// its last page holds the most recent one.
						let mut oldest = state.search_oldest;
						for (value, label) in [
							(false, "search-pane-newest-first"),
							(true, "search-pane-oldest-first"),
						] {
							if crate::menu::Item::key(label)
								.radio(oldest == value)
								.pick(ui)
							{
								oldest = value;
							}
						}
						if oldest != state.search_oldest {
							state.search_oldest = oldest;
							if let Some(query) = state
								.search
								.as_ref()
								.filter(|view| !view.pins)
								.map(|view| view.query.clone())
								&& let Some(command) = state.request_search(query, None)
							{
								commands.push(command);
							}
						}
					});
					let label = if filter_count > 0 {
						crate::i18n::translate_args(
							"search-pane-filter-count",
							&[("count", &filter_count.to_string())],
						)
					} else {
						crate::i18n::translate("search-overlays-filters")
					};
					if chip(ui, Chip::new(icons::Icon::Sliders, &label)).clicked() {
						self.open_filters(state);
					}
				});
			},
		);
		hairline(ui);
		if !allowed {
			design::notice(
				ui,
				design::Level::Warning,
				&crate::i18n::translate(
					"search-pane-messages-are-unavailable-while-disconnected-or-without-channel-access",
				),
			);
		}
		let Some(view) = &state.search else {
			design::empty_state(
				ui,
				icons::Icon::Search,
				&crate::i18n::translate("search-pane-search-this-conversation"),
				&crate::i18n::translate("search-pane-type-a-query-above-and-press-enter"),
			);
			return;
		};
		if let Some(error) = view.error {
			design::notice(ui, design::Level::Error, error);
		}
		match &view.page {
			None if view.loading => {
				// Every page opens with its first hit's channel heading.
				// Decorative: the result cards below carry the region's label.
				crate::skeleton::custom(
					ui,
					"",
					egui::vec2(ui.available_width(), CHANNEL_HEADING_HEIGHT),
					|painter, rect, fill| {
						crate::skeleton::bar(
							painter,
							fill,
							rect.left_top() + egui::vec2(0.0, 4.0),
							egui::vec2(120.0, 12.0),
						);
					},
				);
				// As many cards as fit above the pager without scrolling.
				let count = crate::skeleton::fitting_count(
					ui.available_height() - PAGER_HEIGHT,
					RESULT_CARD_HEIGHT + RESULT_GAP,
					RESULT_GAP,
				);
				result_placeholders(ui, "search-pane-searching", count);
			}
			None => {}
			Some(page) => {
				let content_query = model::search_terms(&view.query)
					.map(|(content, _)| content)
					.unwrap_or_default();
				let footer_height = PAGER_HEIGHT;
				egui::ScrollArea::vertical()
					.id_salt(("search-results", view.request))
					.auto_shrink([false, false])
					.max_height((ui.available_height() - footer_height).max(1.0))
					.show(ui, |ui| {
						ui.spacing_mut().item_spacing.y = 8.0;
						if page.partial {
							ui.label(
								RichText::new(crate::i18n::translate(
									"search-pane-indexing-is-incomplete-results-may-be-missing",
								))
								.small()
								.color(colors.muted),
							);
						}
						if page.hits.is_empty() {
							design::empty_state(
								ui,
								icons::Icon::Search,
								&crate::i18n::translate("search-pane-no-results"),
								&crate::i18n::translate(
									"search-pane-nothing-on-this-page-matches-the-query",
								),
							);
						}
						let mut previous = None;
						for hit in &page.hits {
							// Consecutive hits from one channel share its heading, as in Discord.
							if previous != Some(hit.channel) {
								if previous.is_some() {
									ui.add_space(8.0);
								}
								previous = Some(hit.channel);
								if let Some(channel) = state.channel(hit.channel) {
									channel_heading(ui, state, channel);
								}
							}
							ui.push_id(hit.id, |ui| {
								self.result_card(
									ui,
									state,
									hit,
									if self.hide_highlight {
										""
									} else {
										&content_query
									},
									avatars,
									&mut media,
									profile,
									&mut target,
								);
							});
						}
						ui.add_space(4.0);
					});
			}
		}
		// Loading or failed pages have no result list; keep the pager at the pane's foot anyway.
		if state.search.is_some() {
			let gap = ui.spacing().item_spacing.y;
			ui.add_space((ui.available_height() - PAGER_HEIGHT + gap).max(0.0));
		}
		let requested_page = state
			.search
			.as_ref()
			.and_then(|view| self.pager(ui, view, allowed));
		self.viewer(ui, state, avatars, media.download);
		if let Some(page) = requested_page
			&& let Some(command) = state.request_search_page(page)
		{
			commands.push(command);
		}
		if let Some(target) = target {
			commands.extend(state.open_search_hit(target));
			// A hit in another channel moves the selection; the results stay open beside it.
			self.channel = state.selected;
		}
	}
	/// Discord's pager: Previous, numbered pages with gaps, Next. A gap opens a jump field.
	fn pager(
		&mut self,
		ui: &mut egui::Ui,
		view: &client_core::search::SearchView,
		allowed: bool,
	) -> Option<u32> {
		let colors = design::palette(ui);
		let current = view.offset / model::SEARCH_PAGE_SIZE as u32;
		if self.page_request != Some(view.request) {
			self.page_request = Some(view.request);
			self.page_input = (current + 1).to_string();
		}
		let pages = view.page_count();
		let mut requested = None;
		hairline(ui);
		let previous_label = crate::i18n::translate("search-page-previous-short");
		let next_label = crate::i18n::translate("search-page-next-short");
		let font = egui::FontId::new(14.0, design::medium_family(ui.ctx()));
		let text_width = |text: &str| {
			ui.painter()
				.layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::WHITE)
				.size()
				.x
		};
		const SLOT: f32 = 30.0;
		const GAP: f32 = 4.0;
		let arrows = |labels: bool| {
			2.0 * (16.0 + 16.0)
				+ if labels {
					text_width(&previous_label) + text_width(&next_label) + 12.0
				} else {
					0.0
				}
		};
		let fits = |slots: usize, labels: bool| {
			slots.min(pages as usize) as f32 * (SLOT + GAP) + arrows(labels) + 2.0 * GAP
		};
		let available = ui.available_width();
		let retry = view.error.is_some();
		let reserve = if retry { SLOT + GAP } else { 0.0 };
		let (slots, labels) = [(7, true), (5, true), (5, false), (0, false)]
			.into_iter()
			.find(|(slots, labels)| *slots == 0 || fits(*slots, *labels) + reserve <= available)
			.unwrap_or((0, false));
		let used = if slots == 0 {
			arrows(false) + text_width(&format!("{} / {pages}", current + 1)) + 4.0 * GAP
		} else {
			fits(slots, labels)
		} + reserve;
		ui.add_space(2.0);
		ui.horizontal(|ui| {
			ui.spacing_mut().item_spacing.x = GAP;
			ui.add_space(((available - used) * 0.5).max(0.0));
			ui.add_enabled_ui(allowed && !view.loading, |ui| {
				let arrow = |ui: &mut egui::Ui, next: bool, enabled: bool| {
					let label = if next { &next_label } else { &previous_label };
					let galley = labels.then(|| {
						ui.painter().layout_no_wrap(
							label.to_owned(),
							font.clone(),
							egui::Color32::WHITE,
						)
					});
					let width = 32.0 + galley.as_ref().map_or(0.0, |g| g.size().x + 6.0);
					let (rect, response) = ui.allocate_exact_size(
						egui::vec2(width, SLOT),
						if enabled {
							egui::Sense::click()
						} else {
							egui::Sense::hover()
						},
					);
					let enabled = enabled && ui.is_enabled();
					response.widget_info(|| {
						egui::WidgetInfo::labeled(
							egui::Role::Button,
							enabled,
							crate::i18n::translate(if next {
								"search-page-next"
							} else {
								"search-page-previous"
							}),
						)
					});
					let color = if !enabled {
						colors.muted.gamma_multiply(0.5)
					} else if response.hovered() || response.has_focus() {
						colors.text_strong
					} else {
						colors.text
					};
					let icon = egui::Rect::from_center_size(
						egui::pos2(
							if next {
								rect.right() - 12.0
							} else {
								rect.left() + 12.0
							},
							rect.center().y,
						),
						egui::Vec2::splat(14.0),
					);
					icons::paint(
						ui.painter(),
						if next {
							icons::Icon::ChevronRight
						} else {
							icons::Icon::CaretLeft
						},
						icon,
						color,
					);
					if let Some(galley) = galley {
						let x = if next {
							icon.left() - 4.0 - galley.size().x
						} else {
							icon.right() + 4.0
						};
						ui.painter().galley_with_override_text_color(
							egui::pos2(x, rect.center().y - galley.size().y * 0.5),
							galley,
							color,
						);
					}
					enabled && response.clicked()
				};
				if arrow(ui, false, current > 0) {
					requested = Some((current - 1).min(pages - 1));
				}
				if slots == 0 {
					let summary = ui.add(
						egui::Button::new(
							RichText::new(format!("{} / {pages}", current + 1))
								.font(font.clone())
								.color(colors.text),
						)
						.frame(false),
					);
					requested = requested.or(self.page_jump(&summary, pages));
				} else {
					for slot in page_slots(current, pages, slots) {
						match slot {
							Some(page) => {
								if page_button(ui, page, page == current).clicked()
									&& page != current
								{
									requested = Some(page);
								}
							}
							None => {
								let gap = page_gap(ui);
								requested = requested.or(self.page_jump(&gap, pages));
							}
						}
					}
				}
				if arrow(ui, true, current + 1 < pages) {
					requested = Some(current + 1);
				}
				if retry
					&& icons::button(
						ui,
						icons::Icon::Reload,
						24.0,
						&crate::i18n::translate("search-page-retry"),
					)
					.clicked()
				{
					requested = Some(current);
				}
			});
		});
		requested
	}
	/// Jump-to-page field opened from a pager gap.
	fn page_jump(&mut self, response: &egui::Response, pages: u32) -> Option<u32> {
		let mut requested = None;
		let frame = crate::menu::frame(&response.ctx);
		egui::Popup::menu(response).frame(frame).show(|ui| {
			ui.horizontal(|ui| {
				ui.label(crate::i18n::translate("search-page-label"));
				let input = ui
					.add(
						egui::TextEdit::singleline(&mut self.page_input)
							.id_salt("search-page-number")
							.desired_width(40.0)
							.char_limit(3),
					)
					.accessible_name(crate::i18n::translate("search-page-label"));
				if response.clicked() {
					input.request_focus();
				}
				self.page_input
					.retain(|character| character.is_ascii_digit());
				ui.label(format!("/ {pages}"));
				let page = self
					.page_input
					.parse::<u32>()
					.ok()
					.filter(|page| (1..=pages).contains(page));
				let go = ui
					.add_enabled_ui(page.is_some(), |ui| {
						icons::button(
							ui,
							icons::Icon::ArrowRight,
							24.0,
							&crate::i18n::translate("search-page-go"),
						)
					})
					.inner
					.clicked();
				let enter = input.lost_focus()
					&& ui.input(|input| input.key_pressed(egui::Key::Enter))
					&& !self.ime_frame;
				if (go || enter)
					&& let Some(page) = page
				{
					requested = Some(page - 1);
					ui.close();
				}
			});
		});
		requested
	}
	/// Draw active attachment viewer overlay when an attachment is selected for inspection.
	fn viewer(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		avatars: &mut crate::avatars::Avatars,
		download: &mut crate::attachments::DownloadUi,
	) {
		if let Some((message, attachment)) = self.viewing {
			self.viewing = self.previews.get(&message).and_then(|preview| {
				// Paging never steps onto, or loads, an upload that is still folded.
				let gallery: Vec<model::Attachment> = preview
					.attachments
					.iter()
					.filter(|a| !crate::attachments::folded(ui.ctx(), message, a))
					.cloned()
					.collect();
				crate::attachments::viewer(
					ui,
					&gallery,
					attachment,
					crate::attachments::Floor::Fit,
					avatars,
					download,
					&mut self.opening,
					state.demo,
				)
				.map(|id| (message, id))
			});
		}
	}
	/// Bounded message shell that lets the chat attachment and embed renderers draw a hit.
	fn shell(&mut self, hit: &model::SearchHit) {
		let preview = self
			.previews
			.entry(hit.id)
			.or_insert_with(|| model::Message {
				poll: None,
				sticker_items: Vec::new(),
				flags: 0,
				ephemeral: false,
				components: vec![],
				application_id: None,
				reactions: None,
				id: hit.id,
				channel: hit.channel,
				author: hit.author.clone(),
				author_roles: vec![],
				author_nick: None,
				content: hit.excerpt.clone(),
				mentions: hit.mentions.clone(),
				mention_roles: vec![],
				mention_everyone: false,
				suppress_notifications: false,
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
				embeds: hit.embeds.clone(),
				embeds_suppressed: false,
				attachments: hit.attachments.clone(),
			});
		// Source-link detection shares the displayed excerpt's markdown cache entry.
		if preview.content != hit.excerpt {
			preview.content.clone_from(&hit.excerpt);
		}
		// A refreshed page can reuse an ID with different media, such as a now-suppressed embed.
		if preview.attachments != hit.attachments {
			preview.attachments.clone_from(&hit.attachments);
		}
		if preview.embeds != hit.embeds {
			preview.embeds.clone_from(&hit.embeds);
		}
	}
	/// Context menu of a result card, opened when `open`: copy its text, link or ID, and run
	/// plugin message actions on it, as the same message's menu in the conversation offers.
	/// A result shown only as the preview-limit notice offers no text actions, since its text
	/// is not loaded.
	fn result_menu(
		&mut self,
		response: &egui::Response,
		open: bool,
		state: &State,
		hit: &model::SearchHit,
	) {
		// Only a secondary click opens the menu; a primary click jumps to the message.
		let popup = egui::Popup::menu(response)
			.frame(crate::menu::frame(&response.ctx))
			.id(egui::Id::unique(("search-result-menu", hit.id)))
			.at_pointer_fixed()
			.open_memory(open.then_some(egui::SetOpenCommand::Bool(true)));
		let text = self.previews.get(&hit.id).map_or_else(
			|| hit.excerpt.clone(),
			|message| crate::i18n::message_text(message).into_owned(),
		);
		let readable = text != model::PREVIEW_LIMIT_NOTICE;
		// The selection Copy is offered only for a selection made in this result's text.
		let copy_selection = crate::select::menu_copy(
			&response.ctx,
			popup.get_id(),
			readable && crate::select::has_selection_in(&response.ctx, response.rect),
		);
		popup.show(|ui| {
			crate::menu::scroll(ui, |ui| {
				let actions = if readable {
					self.extension_actions.clone()
				} else {
					Default::default()
				};
				let mut chosen = crate::extensions_ui::message_menu_group(ui, &actions);
				chosen = chosen.or(crate::extensions_ui::message_menu_slot(
					ui,
					&actions,
					extensions::Placement::Top,
				));
				if copy_selection
					&& ui
						.add(crate::menu::Item::key("timeline-message-actions-copy"))
						.clicked()
				{
					crate::select::request_copy(ui.ctx());
					ui.close();
				}
				if readable
					&& ui
						.add(crate::menu::Item::key("message-menu-copy"))
						.clicked()
				{
					ui.ctx().copy_text(text.clone());
					ui.close();
				}
				chosen = chosen.or(crate::extensions_ui::message_menu_slot(
					ui,
					&actions,
					extensions::Placement::AfterCopy,
				));
				// Result cards have no hover toolbar, so its plugin buttons become entries here.
				chosen = chosen.or(crate::extensions_ui::message_menu_slot(
					ui,
					&actions,
					extensions::Placement::Toolbar,
				));
				if let Some(link) = state
					.channel(hit.channel)
					.and_then(|channel| crate::markdown::discord_url(channel, Some(hit.id)))
					&& ui
						.add(crate::menu::Item::key(
							"timeline-message-actions-copy-message-link",
						))
						.clicked()
				{
					ui.ctx().copy_text(link);
					ui.close();
				}
				crate::user_menu::copy_id_item(
					ui,
					"timeline-message-actions-copy-message-id",
					hit.id,
				);
				if actions
					.iter()
					.any(|action| action.slot == Some(extensions::Placement::Bottom))
				{
					crate::menu::separator(ui);
					chosen = chosen.or(crate::extensions_ui::message_menu_slot(
						ui,
						&actions,
						extensions::Placement::Bottom,
					));
				}
				if let Some(action) = chosen {
					self.extension_request = Some((
						action,
						text.clone(),
						crate::extensions_ui::MessageTarget {
							channel: hit.channel,
							message: hit.id,
							author: hit.author.id,
						},
					));
				}
			});
		});
	}
	/// Render an individual search hit card with excerpt, author, attachments, and embeds.
	#[allow(clippy::too_many_arguments)]
	fn result_card(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		hit: &model::SearchHit,
		query: &str,
		avatars: &mut crate::avatars::Avatars,
		media: &mut MediaUi<'_>,
		profile: &mut crate::profiles::ProfileSession,
		target: &mut Option<Id>,
	) {
		let colors = design::palette(ui);
		// Result text sits a step below the timeline's, as in Discord's narrower results pane.
		if let Some(font) = ui.style_mut().text_styles.get_mut(&egui::TextStyle::Body) {
			font.size = (font.size - 1.0).max(12.0);
		}
		// The card senses clicks on its previous-frame rect so child widgets keep priority.
		let card_id = ui.scope_id().with("card");
		let previous = ui.data(|data| data.get_temp::<egui::Rect>(card_id));
		let background = previous.map(|rect| ui.interact(rect, card_id, egui::Sense::click()));
		let jumpable = state.can_search() && hit.id.0 < u64::MAX;
		let hot = background.as_ref().is_some_and(|response| {
			ui.rect_contains_pointer(response.rect) || response.has_focus()
		});
		if let Some(response) = &background {
			response.widget_info(|| {
				egui::WidgetInfo::labeled(
					egui::Role::Button,
					jumpable,
					format!(
						"{} {}",
						crate::i18n::translate("search-result-card-jump-to-message-from"),
						hit.author.name
					),
				)
			});
			if response.clicked() && jumpable {
				*target = Some(hit.id);
			}
			// Text and media inside the card take the pointer, so the menu opens from any
			// secondary click within the card, as on a message in the conversation.
			let open = ui.rect_contains_pointer(response.rect)
				&& !egui::Popup::is_any_open(ui.ctx())
				&& (ui.input(|i| i.pointer.secondary_clicked())
					|| crate::select::open_menu(ui.ctx()));
			self.result_menu(response, open, state, hit);
		}
		let frame = egui::Frame::new()
			.fill(if hot { colors.raised } else { colors.base })
			.stroke(egui::Stroke::new(
				1.0,
				if background.as_ref().is_some_and(egui::Response::has_focus) {
					colors.accent
				} else {
					colors.border
				},
			))
			.corner_radius(8)
			.inner_margin(egui::Margin::symmetric(12, 10))
			.show(ui, |ui| {
				ui.set_width(ui.available_width());
				ui.horizontal_top(|ui| {
					ui.spacing_mut().item_spacing.x = 12.0;
					avatars.show_plain(ui, &hit.author, 40.0, state.demo);
					ui.vertical(|ui| {
						ui.set_width(ui.available_width());
						ui.spacing_mut().item_spacing.y = 2.0;
						ui.allocate_ui_with_layout(
							egui::vec2(ui.available_width(), 24.0),
							egui::Layout::left_to_right(egui::Align::Center),
							|ui| {
								ui.spacing_mut().item_spacing.x = 8.0;
								crate::name_styles::in_row(
									background
										.as_ref()
										.is_some_and(egui::Response::contains_pointer),
									|| {
										crate::account_badge::name(
											ui,
											&hit.author,
											state.user_display_name(&hit.author),
											14.0,
											(
												colors.text_strong,
												state.forum_author_colors(
													hit.channel,
													hit.author.id,
													hit.author.webhook,
													&[],
												),
												colors.base,
											),
											egui::Sense::hover(),
											88.0,
										)
									},
								);
								// Fixture IDs do not encode a real creation timestamp.
								if hit.id.0 >= (1 << 22) {
									let seconds = ((hit.id.0 >> 22) + 1_420_070_400_000) / 1000;
									if let Ok(utc) =
										time::OffsetDateTime::from_unix_timestamp(seconds as i64)
									{
										ui.label(
											RichText::new(sent_at(utc))
												.size(11.0)
												.color(colors.muted),
										);
									}
								}
								if hot && jumpable {
									ui.with_layout(
										egui::Layout::right_to_left(egui::Align::Center),
										|ui| {
											let jump_label = crate::i18n::translate("search-jump");
											let mut jump = Chip::text(&jump_label);
											jump.height = 24.0;
											if chip(ui, jump).clicked() {
												*target = Some(hit.id);
											}
										},
									);
								}
							},
						);
						let id = ui.scope_id().with(("search-spoilers", &hit.excerpt));
						let mut revealed = ui.data(|data| data.get_temp::<u32>(id).unwrap_or(0));
						let mut surface = crate::select::Surface::new(ui, "search-result");
						// A forward shows its snapshot behind a rail, as in the conversation.
						let body = egui::Frame::NONE
							.inner_margin(egui::Margin {
								left: if hit.forwarded { 16 } else { 0 },
								..Default::default()
							})
							.show(ui, |ui| {
								if hit.forwarded {
									ui.label(
										RichText::new(crate::i18n::translate(
											"timeline-show-with-scroll-forwarded",
										))
										.size(13.0)
										.italics()
										.color(colors.muted),
									);
									ui.add_space(4.0);
								}
								let source = crate::mentions::MentionSource {
									state,
									channel: hit.channel,
								};
								let formatted = self.formats.get(hit.id, &hit.excerpt);
								if self.channel_reference_load.is_none() {
									self.channel_reference_load =
										formatted.missing_channel_reference(state, revealed);
								}
								formatted.show_search(
									ui,
									&mut self.opening,
									&hit.mentions,
									Some(&source),
									profile,
									(
										&state.channels,
										&mut self.channel_reference,
										&state.guilds,
										crate::mentions::known_roles(state, hit.channel),
									),
									(avatars, state.demo, &mut revealed),
									&mut surface,
									query,
									crate::design::MessageCardSurface::Opaque,
								);
								if revealed != 0 {
									ui.data_mut(|data| data.insert_temp(id, revealed));
								}
								// A shell from an earlier page must not keep feeding the viewer media this hit lost.
								if hit.attachments.is_empty() && hit.embeds.is_empty() {
									self.previews.remove(&hit.id);
								}
								if !hit.attachments.is_empty() || !hit.embeds.is_empty() {
									ui.add_space(4.0);
									self.shell(hit);
									let preview = &self.previews[&hit.id];
									if crate::embeds::has_media_spoilers(preview) {
										ui.label(
											RichText::new(crate::i18n::translate(
												"search-result-card-spoiler-media-open-the-message-to-reveal-it",
											))
											.small()
											.italics()
											.color(colors.muted),
										);
									} else {
										if !preview.attachments.is_empty() {
											crate::attachments::show(
												ui,
												preview,
												avatars,
												&mut self.viewing,
												&mut self.opening,
												media.download,
												media.audio,
												media.video,
												state.demo,
												&mut surface,
												crate::design::MessageCardSurface::Opaque,
											);
										}
										if !preview.embeds.is_empty() {
											let (gif, _, incomplete) = crate::embeds::show(
												ui,
												preview,
												&mut self.formats,
												avatars,
												&mut self.opening,
												&mut self.channel_reference,
												media.download,
												media.audio,
												// Link-embed videos keep their browser link in results.
												None,
												profile,
												state,
												crate::design::MessageCardSurface::Opaque,
												Some(revealed),
												None,
											);
											if let Some(gif) = gif {
												media.download.gif_favorite_request = Some(gif);
											}
											if incomplete {
												ui.small(crate::i18n::translate(
													"embeds-show-additional-embed-content-is-not-supported",
												));
											}
										}
									}
								}
								if hit.forwarded
									&& let Some(origin) = &hit.forward_origin
								{
									ui.add_space(4.0);
									if let Some(link) = crate::forwarding::origin(
										ui,
										state,
										hit.id,
										origin,
										avatars,
										state.demo,
										&mut surface,
									) {
										self.opening = Some(link);
									}
								}
							});
						if hit.forwarded {
							let rect = body.response.rect;
							let rail = egui::Rect::from_min_max(
								rect.min,
								egui::pos2(rect.left() + 3.0, rect.bottom()),
							);
							ui.painter().rect_filled(rail, 2.0, colors.selected);
						}
						surface.finish(ui);
					});
				});
			});
		ui.data_mut(|data| data.insert_temp(card_id, frame.response.rect));
	}
}

const CHIP_HEIGHT: f32 = 30.0;
/// Space the pager claims below the results: hairline, spacing and one row of page buttons.
const PAGER_HEIGHT: f32 = 50.0;

/// Discord-style send time: "Today at 14:18", "Yesterday at 23:17", or the full date.
fn sent_at(utc: time::OffsetDateTime) -> String {
	crate::local_time::calendar(utc)
}

/// Shared download, audio and video controllers borrowed from the timeline for one frame.
pub struct MediaUi<'a> {
	pub download: &'a mut crate::attachments::DownloadUi,
	pub audio: &'a mut crate::audio::AudioUi,
	pub video: &'a mut crate::video::VideoUi,
}

/// Compact raised control used by the results header, pager and hover "Jump" action.
struct Chip<'a> {
	icon: Option<icons::Icon>,
	label: Option<&'a str>,
	/// Accessible name when there is no visible label.
	tooltip: &'a str,
	/// Paint the icon after the label instead of before it.
	trailing: bool,
	height: f32,
}
impl<'a> Chip<'a> {
	fn new(icon: icons::Icon, label: &'a str) -> Self {
		Self {
			icon: Some(icon),
			label: Some(label),
			tooltip: label,
			trailing: false,
			height: CHIP_HEIGHT,
		}
	}
	fn icon(icon: icons::Icon, tooltip: &'a str) -> Self {
		Self {
			icon: Some(icon),
			label: None,
			tooltip,
			trailing: false,
			height: CHIP_HEIGHT,
		}
	}
	fn text(label: &'a str) -> Self {
		Self {
			icon: None,
			label: Some(label),
			tooltip: label,
			trailing: false,
			height: CHIP_HEIGHT,
		}
	}
}
fn chip(ui: &mut egui::Ui, chip: Chip<'_>) -> egui::Response {
	let colors = design::palette(ui);
	let icon_size = (chip.height * 0.5).round();
	let padding = (chip.height * 0.3).round();
	let font = egui::FontId::new(
		if chip.height < CHIP_HEIGHT {
			12.0
		} else {
			13.0
		},
		design::medium_family(ui.ctx()),
	);
	let galley = chip.label.map(|label| {
		ui.painter()
			.layout_no_wrap(label.to_owned(), font, egui::Color32::WHITE)
	});
	let mut width = padding * 2.0;
	if chip.icon.is_some() {
		width += icon_size;
	}
	if let Some(galley) = &galley {
		width += galley.size().x;
		if chip.icon.is_some() {
			width += 6.0;
		}
	}
	let (rect, response) =
		ui.allocate_exact_size(egui::vec2(width, chip.height), egui::Sense::click());
	let enabled = ui.is_enabled();
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, chip.tooltip));
	let hot = response.hovered() || response.has_focus();
	let fill = if !enabled {
		colors.raised.gamma_multiply(0.5)
	} else if response.is_pointer_button_down_on() {
		colors.selected
	} else if hot {
		colors.hover
	} else {
		colors.raised
	};
	let text = if enabled {
		colors.text_strong
	} else {
		colors.text_strong.gamma_multiply(0.45)
	};
	let painter = ui.painter();
	painter.rect(
		rect,
		8,
		fill,
		egui::Stroke::new(1.0, colors.border),
		egui::StrokeKind::Inside,
	);
	if response.has_focus() {
		painter.rect_stroke(
			rect.expand(2.0),
			10,
			egui::Stroke::new(2.0, colors.accent),
			egui::StrokeKind::Outside,
		);
	}
	let mut x = rect.left() + padding;
	let icon_rect = |x: f32| {
		egui::Rect::from_center_size(
			egui::pos2(x + icon_size * 0.5, rect.center().y),
			egui::Vec2::splat(icon_size),
		)
	};
	if let Some(icon) = chip.icon.filter(|_| !chip.trailing) {
		icons::paint(painter, icon, icon_rect(x), text);
		x += icon_size + 6.0;
	}
	if let Some(galley) = galley {
		painter.galley_with_override_text_color(
			egui::pos2(x, rect.center().y - galley.size().y * 0.5),
			galley.clone(),
			text,
		);
		x += galley.size().x + 6.0;
	}
	if let Some(icon) = chip.icon.filter(|_| chip.trailing) {
		icons::paint(painter, icon, icon_rect(x), text);
	}
	if chip.label.is_none() {
		response.on_hover_text(chip.tooltip)
	} else {
		response
	}
}
/// Zero-based pages to show in at most `slots` places; `None` marks a gap.
fn page_slots(current: u32, pages: u32, slots: usize) -> Vec<Option<u32>> {
	let slots = slots.max(5) as u32;
	if pages <= slots {
		return (0..pages).map(Some).collect();
	}
	let half = (slots - 4) / 2;
	let (start, end) = (current.saturating_sub(half), current + half);
	let mut out = Vec::new();
	if start <= 2 {
		out.extend((0..slots - 2).map(Some));
		out.extend([None, Some(pages - 1)]);
	} else if end + 3 >= pages {
		out.extend([Some(0), None]);
		out.extend((pages - (slots - 2)..pages).map(Some));
	} else {
		out.extend([Some(0), None]);
		out.extend((start..=end).map(Some));
		out.extend([None, Some(pages - 1)]);
	}
	out
}

/// Round page number; the current page is filled with the accent like Discord's.
fn page_button(ui: &mut egui::Ui, page: u32, current: bool) -> egui::Response {
	let colors = design::palette(ui);
	let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(30.0), egui::Sense::click());
	let label = (page + 1).to_string();
	response.widget_info(|| {
		egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), current, &label)
	});
	let hot = response.hovered() || response.has_focus();
	if current {
		ui.painter()
			.circle_filled(rect.center(), 15.0, colors.accent);
	} else if hot {
		ui.painter()
			.circle_filled(rect.center(), 15.0, colors.hover);
	}
	ui.painter().text(
		rect.center(),
		egui::Align2::CENTER_CENTER,
		label,
		egui::FontId::new(14.0, design::semibold_family(ui.ctx())),
		if current {
			egui::Color32::WHITE
		} else if hot {
			colors.text_strong
		} else {
			colors.text
		},
	);
	response
}

/// Gap between page numbers; opens the jump-to-page field.
fn page_gap(ui: &mut egui::Ui) -> egui::Response {
	let colors = design::palette(ui);
	let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(30.0), egui::Sense::click());
	response.widget_info(|| {
		egui::WidgetInfo::labeled(
			egui::Role::Button,
			ui.is_enabled(),
			crate::i18n::translate("search-page-go"),
		)
	});
	let hot = response.hovered() || response.has_focus();
	if hot {
		ui.painter()
			.circle_filled(rect.center(), 15.0, colors.hover);
	}
	ui.painter().text(
		rect.center(),
		egui::Align2::CENTER_CENTER,
		"…",
		egui::FontId::new(14.0, design::semibold_family(ui.ctx())),
		if hot {
			colors.text_strong
		} else {
			colors.muted
		},
	);
	response.on_hover_text(crate::i18n::translate("search-page-go"))
}

/// One-pixel separator without the default spacing.
fn hairline(ui: &mut egui::Ui) {
	let colors = design::palette(ui);
	let (rect, _) =
		ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
	ui.painter().hline(
		rect.x_range(),
		rect.center().y,
		egui::Stroke::new(1.0, colors.border),
	);
}
/// Height of [`channel_heading`] above a group of results.
const CHANNEL_HEADING_HEIGHT: f32 = 20.0;
/// A [`SearchUi::result_card`] with a one-line excerpt: 40px avatar, author row and text.
const RESULT_CARD_HEIGHT: f32 = 65.0;
/// Results and pins are spaced like this.
const RESULT_GAP: f32 = 8.0;

/// Placeholder result cards while a search or pins page loads, labelled by locale `key`.
fn result_placeholders(ui: &mut egui::Ui, key: &str, count: usize) {
	crate::skeleton::cards(
		ui,
		&crate::i18n::translate(key),
		crate::skeleton::Card {
			height: RESULT_CARD_HEIGHT,
			avatar: 40.0,
			gap: RESULT_GAP,
			lines: 0,
		},
		count,
	);
}

/// Section heading above a result: where the message lives, and its thread parent or category.
fn channel_heading(ui: &mut egui::Ui, state: &State, channel: &model::Channel) {
	let colors = design::palette(ui);
	let context = channel
		.parent_id
		.and_then(|parent| state.channel(parent))
		.map(|parent| {
			(
				if parent.kind == 4 {
					icons::Icon::Folder
				} else {
					icons::channel(parent.kind)
				},
				parent.name.as_str(),
			)
		});
	ui.allocate_ui_with_layout(
		egui::vec2(ui.available_width(), CHANNEL_HEADING_HEIGHT),
		egui::Layout::left_to_right(egui::Align::Center),
		|ui| {
			ui.spacing_mut().item_spacing.x = 6.0;
			let total = ui.available_width();
			icons::inline(ui, icons::channel(channel.kind), 16.0, colors.text);
			ui.scope(|ui| {
				ui.set_max_width(if context.is_some() {
					total * 0.58
				} else {
					total - 24.0
				});
				ui.add(
					egui::Label::new(
						design::semibold(ui, channel.name.as_str(), 14.0).color(colors.text_strong),
					)
					.truncate(),
				);
			});
			if let Some((icon, name)) = context {
				ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
					ui.add(
						egui::Label::new(RichText::new(name).size(12.0).color(colors.muted))
							.truncate(),
					);
					icons::inline(ui, icon, 13.0, colors.muted);
				});
			}
		},
	);
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn conversation_shortcut_prefills_channel_and_focuses_query_without_searching() {
		let mut state = test_support::demo_state();
		let channel = state
			.channels
			.iter()
			.find(|entry| entry.guild.is_some() && entry.supports_text())
			.unwrap()
			.id;
		state.selected = Some(channel);
		let mut view = SearchUi::default();
		view.focus_conversation(channel, &state);
		assert!(view.query.starts_with("in:"));
		assert!(view.query.ends_with(' '));
		assert_eq!(view.wire(&state).unwrap(), format!("in:{channel}"));
		let ctx = egui::Context::default();
		let mut commands = Vec::new();
		for events in [vec![], vec![egui::Event::Text("weather".into())]] {
			ctx.run_ui(
				egui::RawInput {
					focused: true,
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(800.0, 600.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					view.sync(&ctx, &mut state, &mut commands, true);
					view.header_input(ui, &mut state, &mut commands);
				},
			)
			.drop_without_applying_deltas();
		}
		assert_eq!(view.wire(&state).unwrap(), format!("in:{channel} weather"));
		assert!(commands.is_empty());
		view.submit(&mut state, &mut commands);
		assert!(
			matches!(&commands[..], [Command::Search { query, .. }] if query == &format!("in:{channel} weather"))
		);
		let request = state.search.as_ref().unwrap().request;
		let query = view.query.clone();
		view.focus_conversation(channel, &state);
		assert_eq!(view.query, query);
		assert_eq!(state.search.as_ref().unwrap().request, request);
	}

	#[test]
	fn numeric_channel_prefill_keeps_its_target_and_separator_after_submission() {
		let mut state = test_support::demo_state();
		let entry = state
			.channels
			.iter_mut()
			.find(|entry| entry.guild.is_some() && entry.supports_text())
			.unwrap();
		entry.name = "123".into();
		let channel = entry.id;
		assert_ne!(channel, Id(123));
		state.selected = Some(channel);
		let mut view = SearchUi::default();
		view.focus_conversation(channel, &state);
		assert_eq!(view.query, "in:123 ");
		assert_eq!(view.wire(&state).unwrap(), format!("in:{channel}"));
		let mut commands = Vec::new();
		view.submit(&mut state, &mut commands);
		assert!(
			matches!(&commands[..], [Command::Search { query, .. }] if query == &format!("in:{channel}"))
		);
		let request = state.search.as_ref().unwrap().request;
		view.focus_conversation(channel, &state);
		assert_eq!(state.search.as_ref().unwrap().request, request);
		let ctx = egui::Context::default();
		for events in [vec![], vec![egui::Event::Text("weather".into())]] {
			ctx.run_ui(
				egui::RawInput {
					focused: true,
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(800.0, 600.0),
					)),
					events,
					..Default::default()
				},
				|ui| view.header_input(ui, &mut state, &mut commands),
			)
			.drop_without_applying_deltas();
		}
		assert_eq!(view.query, "in:123 weather");
		assert_eq!(view.wire(&state).unwrap(), format!("in:{channel} weather"));
	}

	#[test]
	fn remembered_channel_labels_do_not_override_another_guilds_typed_names() {
		let mut state = test_support::demo_state();
		let mut original = state
			.channels
			.iter()
			.find(|entry| entry.guild.is_some() && entry.supports_text())
			.unwrap()
			.clone();
		original.name = "123".into();
		let mut labels = filters::Labels::default();
		labels.remember("channel", "123", original.id, "");
		let other_old = state
			.channels
			.iter()
			.find(|entry| entry.guild == original.guild && entry.id != original.id)
			.unwrap()
			.id;
		labels.remember("channel", "old-only", other_old, "");
		let mut selected = original.clone();
		selected.id = Id(800);
		selected.guild = Some(Id(700));
		selected.name = "other".into();
		let mut target = selected.clone();
		target.id = Id(801);
		target.name = "123".into();
		state.selected = Some(selected.id);
		state.channels.push(selected);
		state.channels.push(target);
		let mut guild = state.guilds[0].clone();
		guild.id = Id(700);
		state.guilds.push(guild);
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		// The old label remains remembered when the user manually types in another guild.
		let mut view = SearchUi {
			labels,
			query: "in:123 weather".into(),
			..Default::default()
		};
		assert_eq!(view.wire(&state).unwrap(), "in:801 weather");
		let mut commands = Vec::new();
		view.submit(&mut state, &mut commands);
		assert!(
			matches!(&commands[..], [Command::Search { query, .. }] if query == "in:801 weather")
		);
		assert!(filters::wire("in:old-only", &state, &view.labels).is_err());
		assert_eq!(
			filters::wire("in:9999", &state, &view.labels).unwrap(),
			"in:9999"
		);
	}

	#[test]
	fn remembered_channel_labels_require_current_text_and_history_access() {
		let mut state = test_support::demo_state();
		let original = state
			.channels
			.iter()
			.find(|entry| entry.guild.is_some() && entry.supports_text())
			.unwrap()
			.clone();
		let mut target = original.clone();
		target.id = Id(801);
		target.name = "123".into();
		state.selected = Some(target.id);
		state.channels.push(target);
		let mut labels = filters::Labels::default();
		labels.remember("channel", "123", original.id, "");
		for denied_history in [false, true] {
			state
				.channels
				.iter_mut()
				.find(|entry| entry.id == original.id)
				.unwrap()
				.kind = if denied_history { original.kind } else { 4 };
			let mut snapshot = test_support::permission_snapshot(&state);
			if denied_history {
				let channel = snapshot
					.channels
					.iter_mut()
					.find(|entry| entry.id == original.id)
					.unwrap();
				channel.overwrites = Some(vec![model::permissions::Overwrite {
					id: original.guild.unwrap(),
					kind: 0,
					allow: 0,
					deny: model::permissions::READ_MESSAGE_HISTORY,
				}]);
			}
			state.permissions.replace(snapshot).unwrap();
			assert_eq!(filters::wire("in:123", &state, &labels).unwrap(), "in:801");
		}
	}

	#[test]
	fn direct_message_shortcut_keeps_implicit_scope_and_does_not_interrupt_composition() {
		let state = test_support::demo_state();
		let channel = state
			.channels
			.iter()
			.find(|entry| entry.guild.is_none() && entry.kind == 1)
			.unwrap()
			.id;
		let mut view = SearchUi::default();
		view.focus_conversation(channel, &state);
		assert!(view.open && view.focus && view.query.is_empty());
		view.query = "existing draft".into();
		view.composing = true;
		view.focus = false;
		view.focus_conversation(channel, &state);
		assert_eq!(view.query, "existing draft");
		assert!(!view.focus);
	}
	fn run(ui: &mut egui::Ui, view: &mut SearchUi, state: &mut State, commands: &mut Vec<Command>) {
		view.sync(ui.ctx(), state, commands, true);
		if view.open {
			if !view.pins {
				view.header_input(ui, state, commands);
			}
			view.pane(
				ui,
				state,
				commands,
				&mut crate::avatars::Avatars::default(),
				MediaUi {
					download: &mut crate::attachments::DownloadUi::default(),
					audio: &mut crate::audio::AudioUi::default(),
					video: &mut crate::video::VideoUi::default(),
				},
				&mut crate::profiles::ProfileSession::default(),
			);
		}
	}
	#[test]
	fn pins_reload_is_keyboard_operable_and_close_cancels_at_narrow_width() {
		for dark in [false, true] {
			let mut state = State {
				auth: client_core::auth::AuthState::Authenticated,
				gateway_connected: true,
				selected: Some(Id(1)),
				channels: vec![model::Channel {
					user_limit: None,
					bitrate: None,
					topic: None,
					slowmode: 0,
					id: Id(1),
					guild: None,
					parent_id: None,
					position: 0,
					name: "Synthetic".into(),
					kind: 3,
					recipients: vec![],
					member_list_id: None,
					tags: None,
					message_count: None,
					icon: None,
					last_message: None,
					owner: None,
				}],
				..State::default()
			};
			let ctx = egui::Context::default();
			ctx.set_visuals(if dark {
				egui::Visuals::dark()
			} else {
				egui::Visuals::light()
			});
			let mut view = SearchUi {
				channel: Some(Id(1)),
				..SearchUi::default()
			};
			assert!(view.toggle(true));
			let mut commands = Vec::new();
			for frame in 0..3 {
				let events = if frame == 2 {
					vec![egui::Event::Key {
						key: egui::Key::Enter,
						physical_key: None,
						pressed: true,
						repeat: false,
						modifiers: egui::Modifiers::NONE,
					}]
				} else {
					vec![]
				};
				let mut output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(420.0, 480.0),
						)),
						events,
						..Default::default()
					},
					|ui| run(ui, &mut view, &mut state, &mut commands),
				);
				assert!(output.platform_output.commands.is_empty());
				output.textures_delta.clear();
				if frame < 2 {
					assert!(commands.is_empty());
				}
			}
			assert_eq!(
				commands
					.iter()
					.filter(|c| matches!(c, Command::Pins { .. }))
					.count(),
				1
			);
			assert!(state.search.as_ref().unwrap().pins);
			let mut output = ctx.run_ui(
				egui::RawInput {
					events: vec![egui::Event::Key {
						key: egui::Key::Escape,
						physical_key: None,
						pressed: true,
						repeat: false,
						modifiers: egui::Modifiers::NONE,
					}],
					..Default::default()
				},
				|ui| run(ui, &mut view, &mut state, &mut commands),
			);
			output.textures_delta.clear();
			assert!(!view.open);
			assert!(state.search.is_none());
			assert!(matches!(commands.last(), Some(Command::CancelSearch)));
			let cursor = 1_700_000_000_000_000_000i128;
			for (loading, continuation, available, retry, expected) in [
				(false, Some(cursor), true, false, true),
				(false, None, true, true, true),
				(true, Some(cursor), true, false, false),
				(false, None, true, false, false),
				(false, Some(cursor), false, false, false),
			] {
				state.gateway_connected = true;
				state.request_pins().unwrap();
				let page = state.search.as_mut().unwrap();
				page.loading = loading;
				page.pin_before = retry.then_some(cursor);
				page.error = retry.then_some("Synthetic pin request failed");
				page.page = (!retry).then(|| model::SearchPage {
					hits: vec![model::SearchHit {
						id: Id(10),
						channel: Id(1),
						author: model::User {
							kind: model::AccountKind::Human,
							webhook: false,
							id: Id(7),
							name: "Synthetic".into(),
							avatar: None,
							discriminator: 0,
							username: None,
							primary_guild: None,
							cosmetics: None,
						},
						mentions: vec![],
						excerpt: "Synthetic pinned message".into(),
						attachments: vec![],
						embeds: vec![],
						forwarded: false,
						forward_origin: None,
					}],
					total: 1,
					partial: continuation.is_some(),
					pin_cursor: continuation,
				});
				state.gateway_connected = available;
				let ctx = egui::Context::default();
				ctx.set_visuals(if dark {
					egui::Visuals::dark()
				} else {
					egui::Visuals::light()
				});
				let mut view = SearchUi {
					channel: Some(Id(1)),
					pins: true,
					open: true,
					focus: true,
					..SearchUi::default()
				};
				let mut commands = Vec::new();
				// Focus starts on Reload; Tab reaches Older (or Retry older) when enabled.
				// Disabled/exhausted states must not submit another pin-page request.
				for key in [None, None, Some(egui::Key::Tab), Some(egui::Key::Enter)] {
					let output = ctx.run_ui(
						egui::RawInput {
							screen_rect: Some(egui::Rect::from_min_size(
								egui::Pos2::ZERO,
								egui::vec2(420.0, 480.0),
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
						|ui| run(ui, &mut view, &mut state, &mut commands),
					);
					assert!(output.platform_output.commands.is_empty());
					output.drop_without_applying_deltas();
				}
				assert_eq!(
					commands
						.iter()
						.filter(|c| matches!(c, Command::Pins { .. }))
						.count(),
					usize::from(expected)
				);
				if expected {
					assert!(
						matches!(commands.last(), Some(Command::Pins { before: Some(value), .. }) if *value == cursor)
					);
					let page = state.search.as_ref().unwrap();
					assert_eq!(page.pin_before, Some(cursor));
					assert!(page.loading && page.page.is_none());
				}
			}
		}
	}
	/// Picking a `from:` user or a `has:` type searches at once, history keeps four searches,
	/// and Oldest asks Discord for the whole result set ascending.
	#[test]
	fn suggestions_search_at_once_history_keeps_four_and_oldest_sorts_on_the_service() {
		let mut state = test_support::demo_state();
		state.auth = client_core::auth::AuthState::Authenticated;
		state.gateway_connected = true;
		state.demo = false;
		let ctx = egui::Context::default();
		let mut view = SearchUi {
			channel: state.selected,
			open: true,
			..SearchUi::default()
		};
		let frame = |view: &mut SearchUi, state: &mut State, keys: &[egui::Key]| {
			let mut commands = Vec::new();
			let mut painted = Vec::new();
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 700.0),
					)),
					events: keys
						.iter()
						.map(|&key| egui::Event::Key {
							key,
							physical_key: None,
							pressed: true,
							repeat: false,
							modifiers: egui::Modifiers::NONE,
						})
						.collect(),
					..Default::default()
				},
				|ui| {
					view.header_input(ui, state, &mut commands);
					view.overlays(
						ui.ctx(),
						state,
						&mut crate::avatars::Avatars::default(),
						&mut commands,
					);
				},
			);
			for shape in &output.shapes {
				if let egui::Shape::Text(text) = &shape.shape {
					painted.push(text.galley.job.text.clone());
				}
			}
			output.drop_without_applying_deltas();
			(commands, painted)
		};
		let searched = |commands: &[Command]| {
			commands.iter().find_map(|command| match command {
				Command::Search { query, oldest, .. } => Some((query.clone(), *oldest)),
				_ => None,
			})
		};
		// from: — Enter picks the highlighted person and their messages are requested.
		view.query = "from:".into();
		view.filters_open = true;
		frame(&mut view, &mut state, &[]);
		let (commands, _) = frame(&mut view, &mut state, &[egui::Key::Enter]);
		let (query, oldest) = searched(&commands).expect("picking a user searches");
		assert!(query.starts_with("from:") && !oldest, "{query}");
		// History keeps the ID that was searched, not the name it shows.
		assert_eq!(view.history[0], query.trim());
		// has: — the type list, then an immediate search.
		view.query = "has:".into();
		view.filters_open = true;
		let (_, painted) = frame(&mut view, &mut state, &[]);
		for value in filters::HAS {
			assert!(painted.iter().any(|text| text == value), "{value} listed");
		}
		assert!(painted.iter().any(|text| text == "Message Contains"));
		let (commands, _) = frame(&mut view, &mut state, &[egui::Key::Enter]);
		assert_eq!(
			searched(&commands).map(|(q, _)| q),
			Some("has:image".into())
		);
		// History: the newest four distinct searches, shown under the filter list.
		for query in ["one", "two", "three", "two", "four", "five"] {
			view.remember(query.into());
		}
		assert_eq!(view.history, ["five", "four", "two", "three"]);
		view.query.clear();
		view.filters_open = true;
		let (_, painted) = frame(&mut view, &mut state, &[]);
		assert!(painted.iter().any(|text| text == "History"));
		assert!(painted.iter().any(|text| text == "five"));
		// The menu takes arrow keys too: Down then Enter adds the first filter instead of
		// searching the typed text, even when both keys land in one frame, and the highlight
		// stops at the last history entry.
		view.query = "synthetic".into();
		view.focus = true;
		view.suggestion_index = 0;
		frame(&mut view, &mut state, &[]);
		let (commands, _) = frame(
			&mut view,
			&mut state,
			&[egui::Key::ArrowDown, egui::Key::Enter],
		);
		assert_eq!(searched(&commands), None);
		assert_eq!(view.query, "synthetic from:");
		// The list that opens starts at its first person again, as when "from:" is typed.
		frame(&mut view, &mut state, &[]);
		let (commands, _) = frame(&mut view, &mut state, &[egui::Key::Enter]);
		assert_eq!(
			searched(&commands).map(|(q, _)| q.trim().to_owned()),
			Some(format!("synthetic {}", query.trim()))
		);
		view.query.clear();
		view.filters_open = true;
		view.suggestion_index = 0;
		frame(&mut view, &mut state, &[]);
		for _ in 0..20 {
			let (commands, _) = frame(&mut view, &mut state, &[egui::Key::ArrowDown]);
			assert!(commands.is_empty());
		}
		let last = view.history.last().cloned();
		let (commands, _) = frame(&mut view, &mut state, &[egui::Key::Enter]);
		assert_eq!(searched(&commands).map(|(q, _)| q), last);
		// Closing and reopening search starts on "Search for" again, so Enter searches the text.
		view.toggle(false);
		view.toggle(false);
		view.query = "synthetic".into();
		frame(&mut view, &mut state, &[]);
		let (commands, _) = frame(&mut view, &mut state, &[egui::Key::Enter]);
		assert_eq!(
			searched(&commands).map(|(q, _)| q),
			Some("synthetic".into())
		);
		// Oldest is sent to Discord with the search, not applied to one page.
		state.search_oldest = true;
		let command = state.request_search("synthetic".into(), None).unwrap();
		assert!(matches!(command, Command::Search { oldest: true, .. }));
		let Command::Search { request, .. } = command else {
			unreachable!()
		};
		state.apply_search(
			state.selected.unwrap(),
			request,
			Ok(client_core::search::Outcome::Page(model::SearchPage {
				hits: vec![],
				total: 60,
				partial: false,
				pin_cursor: None,
			})),
		);
		assert!(matches!(
			state.request_search_page(2),
			Some(Command::Search {
				oldest: true,
				offset: 50,
				..
			})
		));
	}
	#[test]
	fn keyboard_search_is_explicit_and_ime_commit_does_not_submit() {
		for ime in [false, true] {
			let mut state = State {
				auth: client_core::auth::AuthState::Authenticated,
				gateway_connected: true,
				selected: Some(Id(1)),
				..State::default()
			};
			state.channels.push(model::Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				id: Id(1),
				guild: None,
				parent_id: None,
				position: 0,
				name: "Synthetic".into(),
				kind: 1,
				recipients: vec![],
				member_list_id: None,
				tags: None,
				message_count: None,
				icon: None,
				last_message: None,
				owner: None,
			});
			let ctx = egui::Context::default();
			let mut view = SearchUi {
				channel: Some(Id(1)),
				open: true,
				focus: true,
				query: "synthetic".into(),
				..SearchUi::default()
			};
			let mut commands = Vec::new();
			for frame in 0..3 {
				let mut events = Vec::new();
				if frame == 2 {
					// Idle Wayland preedits arrive between frames; they must not block Enter.
					events.push(egui::Event::Ime(egui::ImeEvent::Preedit {
						text: String::new(),
						active_range_chars: None,
					}));
					if ime {
						events.push(egui::Event::Ime(egui::ImeEvent::Commit("語".into())));
					}
					events.push(egui::Event::Key {
						key: egui::Key::Enter,
						physical_key: None,
						pressed: true,
						repeat: false,
						modifiers: egui::Modifiers::NONE,
					});
				}
				let mut output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(640.0, 480.0),
						)),
						events,
						..Default::default()
					},
					|ui| run(ui, &mut view, &mut state, &mut commands),
				);
				assert!(output.platform_output.commands.is_empty());
				output.textures_delta.clear();
				if frame < 2 {
					assert!(commands.is_empty());
				}
			}
			assert_eq!(
				commands
					.iter()
					.filter(|c| matches!(c, Command::Search { .. }))
					.count(),
				usize::from(!ime)
			);
			view.open = false;
			let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
				run(ui, &mut view, &mut state, &mut commands)
			});
			output.textures_delta.clear();
			assert!(state.search.is_none());
		}
	}
	#[test]
	fn search_results_resolve_payload_mentions_and_queue_unknown_channels() {
		let channel = model::Channel {
			user_limit: None,
			bitrate: None,
			topic: None,
			slowmode: 0,
			id: Id(1),
			guild: Some(Id(10)),
			parent_id: None,
			position: 0,
			name: "Synthetic".into(),
			kind: 0,
			recipients: vec![],
			member_list_id: None,
			tags: None,
			message_count: None,
			icon: None,
			last_message: None,
			owner: None,
		};
		let user = model::User {
			kind: model::AccountKind::Human,
			webhook: false,
			id: Id(42),
			name: "Mentioned".into(),
			avatar: None,
			discriminator: 0,
			username: None,
			primary_guild: None,
			cosmetics: None,
		};
		let state = State {
			demo: true,
			channels: vec![channel],
			..State::default()
		};
		let mut hit = model::SearchHit {
			id: Id(1 << 22),
			channel: Id(1),
			author: user.clone(),
			mentions: vec![user],
			excerpt: "Hello <@42> in <#99> https://example.com/source".into(),
			attachments: vec![],
			embeds: vec![model::Embed {
				url: Some("https://example.com/source".into()),
				..model::Embed::default()
			}],
			forwarded: false,
			forward_origin: None,
		};
		let ctx = egui::Context::default();
		let mut view = SearchUi {
			pins: true,
			..SearchUi::default()
		};
		let mut render = |hit: &model::SearchHit| {
			let mut output = ctx.run_ui(Default::default(), |ui| {
				view.result_card(
					ui,
					&state,
					hit,
					"",
					&mut crate::avatars::Avatars::default(),
					&mut MediaUi {
						download: &mut crate::attachments::DownloadUi::default(),
						audio: &mut crate::audio::AudioUi::default(),
						video: &mut crate::video::VideoUi::default(),
					},
					&mut crate::profiles::ProfileSession::default(),
					&mut None,
				);
			});
			let text = output
				.shapes
				.iter()
				.filter_map(|shape| match &shape.shape {
					egui::Shape::Text(text) => Some(text.galley.text()),
					_ => None,
				})
				.collect::<String>();
			output.textures_delta.clear();
			text
		};
		let text = render(&hit);
		assert!(text.contains("@Mentioned"), "rendered text: {text}");
		assert!(!text.contains("@42"), "rendered text: {text}");
		assert!(
			text.contains("https://example.com/source"),
			"rendered text: {text}"
		);
		assert!(
			!text.contains(&crate::i18n::translate("embeds-link-open-link")),
			"a source already visible in the search excerpt must not gain a duplicate action: {text}"
		);
		hit.excerpt = "Hello <@42> in <#99>".into();
		let text = render(&hit);
		assert!(
			text.contains(&crate::i18n::translate("embeds-link-open-link")),
			"a changed search excerpt without the source must restore its action: {text}"
		);
		hit.excerpt.clear();
		hit.embeds = vec![model::Embed {
			kind: "future".into(),
			..Default::default()
		}];
		assert!(render(&hit).contains(&crate::i18n::translate(
			"embeds-show-additional-embed-content-is-not-supported"
		)));
		hit.embeds[0].timestamp = Some("2026-01-21T12:00:00Z".into());
		let date = crate::local_time::calendar(
			time::OffsetDateTime::parse(
				"2026-01-21T12:00:00Z",
				&time::format_description::well_known::Rfc3339,
			)
			.unwrap(),
		);
		assert!(render(&hit).contains(&date));
		assert_eq!(view.channel_reference_load, Some(Id(99)));
	}

	#[test]
	fn scope_hint_names_server_dm_and_group() {
		// Drops Fluent's bidi isolation marks around the inserted scope name.
		fn plain(text: String) -> String {
			text.replace(['\u{2068}', '\u{2069}'], "")
		}
		let mut state = test_support::demo_state();
		// Guild channel -> "Search <server>".
		state.selected = state
			.channels
			.iter()
			.find(|entry| entry.guild.is_some() && entry.supports_text())
			.map(|entry| entry.id);
		assert_eq!(plain(scope_hint(&state)), "Search Synthetic workspace");
		// 1:1 DM -> the other person's display name (recipient snapshot as stored).
		let dm = state
			.channels
			.iter()
			.find(|entry| entry.guild.is_none() && entry.kind == 1 && entry.recipients.len() == 1)
			.unwrap()
			.clone();
		state.selected = Some(dm.id);
		assert_eq!(
			plain(scope_hint(&state)),
			format!("Search {}", state.user_display_name(&dm.recipients[0]))
		);
		// Named group DM -> its own name.
		let group = state
			.channels
			.iter()
			.find(|entry| entry.kind == 3)
			.unwrap()
			.clone();
		state.selected = Some(group.id);
		assert_eq!(plain(scope_hint(&state)), format!("Search {}", group.name));
		// Unnamed group DM -> the generated joined recipient names.
		let mut unnamed = group.clone();
		unnamed.name = unnamed
			.recipients
			.iter()
			.map(|user| user.name.clone())
			.collect::<Vec<_>>()
			.join(", ");
		if let Some(entry) = state
			.channels
			.iter_mut()
			.find(|entry| entry.id == unnamed.id)
		{
			*entry = unnamed.clone();
		}
		assert_eq!(
			plain(scope_hint(&state)),
			format!("Search {}", unnamed.name)
		);
		// A cleared rename leaves an empty name; fall back to the joined recipients.
		if let Some(entry) = state
			.channels
			.iter_mut()
			.find(|entry| entry.id == unnamed.id)
		{
			entry.name.clear();
		}
		assert_eq!(
			plain(scope_hint(&state)),
			format!(
				"Search {}",
				unnamed
					.recipients
					.iter()
					.map(|user| state.user_display_name(user))
					.collect::<Vec<_>>()
					.join(", ")
			)
		);
	}
}
