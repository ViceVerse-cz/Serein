//! Search the bundled Unicode palette and joined servers' bounded catalogs.
use crate::avatars::Avatars;
use client_core::{Command, State};
use model::Id;
use std::sync::OnceLock;

const NAMES: &str = include_str!("../../../assets/twemoji/names.tsv");
const DISCORD_NAMES: &str = include_str!("../../../assets/twemoji/discord-shortcodes.tsv");
const CELL: f32 = 40.0;

thread_local! {
	/// The signed-in account's message length; the composer sets it each frame before edits.
	static CONTENT_LIMIT: std::cell::Cell<usize> =
		const { std::cell::Cell::new(client_core::MAX_CONTENT) };
}

pub(crate) fn set_content_limit(limit: usize) {
	CONTENT_LIMIT.set(limit);
}

pub(crate) fn composer_limit(draft: &str, editing: bool) -> usize {
	CONTENT_LIMIT.get()
		+ if !editing && model::message_options::content(draft).1 {
			model::message_options::PREFIX_ALLOWANCE
		} else {
			0
		}
}

/// Replace the composer's scalar-index selection without exceeding its character or RAM budget.
pub(crate) fn insert(
	draft: &mut String,
	text: &str,
	range: Option<egui::text::CCursorRange>,
	remaining: usize,
	editing: bool,
) -> Option<usize> {
	let limit = composer_limit(draft, editing);
	insert_with_limit(draft, text, range, remaining, limit)
}

pub(crate) fn insert_with_limit(
	draft: &mut String,
	text: &str,
	range: Option<egui::text::CCursorRange>,
	remaining: usize,
	limit: usize,
) -> Option<usize> {
	let count = draft.chars().count();
	let (start, end) = range.map_or((count, count), |range| {
		let range = range.as_sorted_char_range();
		(range.start.0.min(count), range.end.0.min(count))
	});
	let inserted = text.chars().count();
	if count - (end - start) + inserted > limit {
		return None;
	}
	let byte_start = draft
		.char_indices()
		.nth(start)
		.map_or(draft.len(), |(i, _)| i);
	let byte_end = draft
		.char_indices()
		.nth(end)
		.map_or(draft.len(), |(i, _)| i);
	let bytes = draft.len() - (byte_end - byte_start) + text.len();
	let budget = draft.capacity().saturating_add(remaining);
	if bytes > budget {
		return None;
	}
	// draft_bytes measures capacity, so avoid String's geometric growth crossing the budget.
	if bytes > draft.capacity() {
		let mut replacement = String::with_capacity(bytes);
		if replacement.capacity() > budget {
			return None;
		}
		replacement.push_str(&draft[..byte_start]);
		replacement.push_str(text);
		replacement.push_str(&draft[byte_end..]);
		*draft = replacement;
	} else {
		draft.replace_range(byte_start..byte_end, text);
	}
	Some(start + inserted)
}

/// Replace an exact completed Unicode shortcode immediately before the caret.
pub(crate) fn complete_shortcode(
	draft: &mut String,
	cursor: usize,
	remaining: usize,
	editing: bool,
) -> Option<usize> {
	let end = draft
		.char_indices()
		.nth(cursor)
		.map_or(draft.len(), |(index, _)| index);
	let prefix = draft[..end].strip_suffix(':')?;
	let start = prefix.rfind(':')?;
	if prefix[..start]
		.chars()
		.next_back()
		.is_some_and(|c| !c.is_whitespace() && !matches!(c, '(' | '[' | '{'))
	{
		return None;
	}
	let name = &prefix[start + 1..];
	// Discord's one-letter names (`:x:`, `:v:`, `:m:`) convert like any other.
	if !(1..=64).contains(&name.chars().count()) {
		return None;
	}
	let emoji =
		standard()
			.iter()
			.zip(discord_names())
			.find_map(|((emoji, _), (_, _, aliases))| {
				aliases
					.split(',')
					.any(|alias| alias.eq_ignore_ascii_case(name))
					.then_some(*emoji)
			})?;
	let start = draft[..start].chars().count();
	insert(
		draft,
		emoji,
		Some(egui::text::CCursorRange::two(
			egui::text::CCursor::new(start),
			egui::text::CCursor::new(cursor),
		)),
		remaining,
		editing,
	)
}

pub(crate) fn standard() -> &'static [(&'static str, &'static str)] {
	static ENTRIES: OnceLock<Vec<(&'static str, &'static str)>> = OnceLock::new();
	ENTRIES.get_or_init(|| {
		NAMES
			.lines()
			.map(|line| line.split_once('\t').expect("bundled emoji name"))
			.collect()
	})
}

pub(crate) fn discord_names() -> &'static [(&'static str, &'static str, &'static str)] {
	static ENTRIES: OnceLock<Vec<(&'static str, &'static str, &'static str)>> = OnceLock::new();
	ENTRIES.get_or_init(|| {
		DISCORD_NAMES
			.lines()
			.map(|line| {
				let (text, names) = line.split_once('\t').expect("bundled Discord emoji");
				let (primary, aliases) = names.split_once('\t').expect("bundled Discord names");
				(text, primary, aliases)
			})
			.collect()
	})
}

/// Catalog index by Unicode text or Discord name, for frecency keys synced from the account.
fn catalog_index(key: &str) -> Option<usize> {
	static INDEX: OnceLock<std::collections::HashMap<&'static str, usize>> = OnceLock::new();
	INDEX
		.get_or_init(|| {
			let mut index = std::collections::HashMap::new();
			for (position, ((text, _), (_, primary, aliases))) in
				standard().iter().zip(discord_names()).enumerate()
			{
				for key in [*text, *primary].into_iter().chain(aliases.split(',')) {
					index.entry(key).or_insert(position);
				}
			}
			index
		})
		.get(key)
		.copied()
}

/// The account frecency key: a custom emoji id or, unverified, the Discord name.
fn frecency_key(used: Used) -> Option<String> {
	match used {
		Used::Custom(id) => Some(id.0.to_string()),
		Used::Unicode(index) => discord_names()
			.get(index)
			.map(|(_, name, _)| (*name).to_owned()),
	}
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
	Stickers,
	Emoji,
	Gifs,
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum GifSection {
	Home,
	Favorites,
	Trending,
	Category(String),
}

/// What the composer does with a picked item.
pub(crate) enum Pick {
	Sticker(model::Sticker),
	/// Insert text at the caret (emoji or custom emoji markup).
	Insert(String),
	/// Send this GIF address as its own message right away, like Discord.
	Send(String),
	React(Id, model::ReactionEmoji),
	/// A form field's new emoji, such as a poll answer's; `None` clears it.
	Choose(Option<model::ReactionEmoji>),
}

/// Where a picked emoji goes when the popout is not inserting into the composer.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Target {
	/// Toggle a reaction on this message.
	React(Id),
	/// Hand the emoji back to a form field; `clearable` offers removing the current one.
	Choose { clearable: bool },
}

enum GifAction {
	Refresh,
	/// Explicitly retry a failed trending (`None`) or search request.
	Retry(Option<String>),
	Toggle(model::Gif),
	Send(String),
}

enum GifMode {
	Home,
	Favorites,
	/// Typing paused less than the debounce ago; keep showing the previous view.
	Waiting,
	Remote(Option<String>),
}
impl GifMode {
	/// The remote query this view needs: `Some(None)` is trending, `None` needs nothing.
	fn wanted(&self) -> Option<Option<&str>> {
		match self {
			GifMode::Home => Some(None),
			GifMode::Remote(query) => Some(query.as_deref()),
			GifMode::Favorites | GifMode::Waiting => None,
		}
	}
}

const CUSTOM_LIMIT: usize = model::MAX_GUILD_EMOJIS;

/// Move the current conversation's server to the front without copying or reordering catalogs.
fn server_rail_index(row: usize, current: Option<usize>) -> usize {
	match current {
		Some(current) if row == 0 => current,
		Some(current) if row <= current => row - 1,
		_ => row,
	}
}

/// Case-insensitive substring test against an already lowercased `needle`. ASCII names
/// (Discord permits only `[A-Za-z0-9_]`) compare in place; only non-ASCII server names allocate.
fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
	if haystack.is_ascii() && needle.is_ascii() {
		haystack
			.as_bytes()
			.windows(needle.len())
			.any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
	} else {
		haystack.to_lowercase().contains(needle)
	}
}

/// Retain indices only; cap search results independently of the joined-server count.
fn custom_matches(state: &State, server: Option<Id>, query: &str) -> Vec<(usize, usize)> {
	let query = query.trim().to_lowercase();
	let mut matching: Vec<_> = state
		.guilds
		.iter()
		.enumerate()
		.filter(|(_, guild)| !query.is_empty() || server == Some(guild.id))
		.flat_map(|(guild_index, guild)| {
			let query = &query;
			let source_matches = !query.is_empty() && contains_ignore_case(&guild.name, query);
			guild
				.emojis
				.iter()
				.flatten()
				.enumerate()
				.filter_map(move |(emoji_index, emoji)| {
					(source_matches || query.is_empty() || contains_ignore_case(&emoji.name, query))
						.then_some((guild_index, emoji_index))
				})
		})
		.take(CUSTOM_LIMIT)
		.collect();
	matching.sort_unstable_by_key(|&(guild, emoji)| {
		let guild = &state.guilds[guild];
		(
			guild.id,
			guild.emojis.as_ref().expect("matched catalog")[emoji].id,
		)
	});
	matching
}

#[derive(Default)]
struct CustomMatches {
	key: Option<(u64, u64, Option<Id>, Option<Id>)>,
	query: Box<str>,
	// At most CUSTOM_LIMIT index pairs (16 KiB on 64-bit), with no catalog clones/references.
	entries: Box<[(usize, usize)]>,
}

impl CustomMatches {
	fn update(&mut self, state: &State, server: Option<Id>, query: &str) -> bool {
		let key = (
			state.generation,
			state.catalog_revision(),
			state.user.as_ref().map(|user| user.id),
			server,
		);
		if self.key == Some(key) && self.query.as_ref() == query {
			return false;
		}
		// Catalog/name/membership changes invalidate these indices; messages do not.
		self.entries = custom_matches(state, server, query).into_boxed_slice();
		// The UI admits 64 Unicode scalars. Oversized internal queries are never retained.
		self.key = (query.len() <= 64 * 4).then_some(key);
		self.query = if self.key.is_some() {
			query.into()
		} else {
			Box::default()
		};
		true
	}

	fn len(&self) -> usize {
		self.entries.len()
	}

	fn get<'a>(
		&self,
		state: &'a State,
		index: usize,
	) -> Option<(&'a model::Guild, &'a model::CustomEmoji)> {
		let &(guild, emoji) = self.entries.get(index)?;
		let guild = state.guilds.get(guild)?;
		Some((guild, guild.emojis.as_ref()?.get(emoji)?))
	}
}

/// One row of the picker's frequently used emoji.
const FAVORITES: usize = 8;

/// Home tiles warmed while the GIF button is hovered: about the rows visible when it opens.
const GIF_WARM_TILES: usize = 8;

/// Loads the GIF picker's home page (trending and categories, from the ten-minute cache when
/// possible), the favorites sync, and the home's first tile images before the picker opens.
fn preload_gifs(
	ctx: &egui::Context,
	state: &mut State,
	avatars: &mut Avatars,
	commands: &mut Vec<Command>,
) {
	if !state.gifs.sync_attempted
		&& let Some(command) = state.request_gif_favorites()
	{
		commands.push(command);
	}
	// Only from a closed picker's empty view: a failed home waits for the picker's own retry.
	if state.gifs.view.is_none()
		&& let Some(command) = state.preload_gifs(std::time::Instant::now())
	{
		commands.push(command);
	}
	let demo = state.demo;
	if let Some(gif) = state
		.gifs
		.favorites
		.iter()
		.find(|gif| model::valid_gif_preview(&gif.preview))
	{
		avatars.warm_gif(ctx, gif, demo);
	}
	let Some(page) = state
		.gifs
		.view
		.as_ref()
		.filter(|view| view.query.is_none())
		.and_then(|view| view.page.as_ref())
	else {
		return;
	};
	if let Some(gif) = page.gifs.first() {
		avatars.warm_gif(ctx, gif, demo);
	}
	for preview in page
		.categories
		.iter()
		.filter_map(|category| category.preview.as_deref())
		.take(GIF_WARM_TILES)
	{
		avatars.warm_preview(preview, demo);
	}
}

/// One emoji in the usage ranking: a catalog index or a custom emoji id, so the list stays
/// `Copy` and the reaction and composer pickers can share it every frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Used {
	Unicode(usize),
	Custom(Id),
}

pub(crate) struct Picker {
	/// Lock custom emoji that need Nitro instead of offering them through image sharing.
	pub hide_nitro_emojis: bool,
	/// Device preference: resting on the GIF button loads the picker home before it opens.
	pub preload: bool,
	/// Device preference: composer popout width, dragged from its left edge like Discord.
	pub width: u16,
	stickers: crate::stickers::Browser,
	reaction: Option<(Target, egui::Rect, egui::Id)>,
	// ponytail: session-only usage; persist if cross-launch favorites are needed.
	frequent: Vec<(Used, u32)>,
	open: bool,
	pending_open: bool,
	focus: bool,
	channel: Option<Id>,
	generation: u64,
	server: Option<Id>,
	rail_guild: Option<Id>,
	#[cfg(test)]
	rail_scroll: Option<egui::Id>,
	query: String,
	matches: Vec<usize>,
	custom: CustomMatches,
	tab: Tab,
	gif_section: GifSection,
	gif_query: String,
	/// Time the GIF query last changed; the search fires once typing pauses.
	gif_changed_at: Option<f64>,
}

impl Default for Picker {
	fn default() -> Self {
		// Initialize the static catalog during application creation, outside rendering.
		Self {
			hide_nitro_emojis: false,
			preload: false,
			width: WIDTH as u16,
			stickers: crate::stickers::Browser::default(),
			reaction: None,
			frequent: Vec::with_capacity(32),
			open: false,
			pending_open: false,
			focus: false,
			channel: None,
			generation: 0,
			server: None,
			rail_guild: None,
			#[cfg(test)]
			rail_scroll: None,
			query: String::new(),
			matches: (0..standard().len()).collect(),
			custom: CustomMatches::default(),
			tab: Tab::Emoji,
			gif_section: GifSection::Home,
			gif_query: String::new(),
			gif_changed_at: None,
		}
	}
}

const GIF_DEBOUNCE: f64 = 0.3;

impl Picker {
	/// The same bundled Unicode catalog and cells, without composer or network actions.
	pub(crate) fn unicode_button(&mut self, ui: &mut egui::Ui, selected: &mut Option<String>) {
		self.unicode_button_with(ui, selected, true);
	}
	/// `removable` offers clearing the choice; insertion targets have nothing to clear.
	pub(crate) fn unicode_button_with(
		&mut self,
		ui: &mut egui::Ui,
		selected: &mut Option<String>,
		removable: bool,
	) {
		let button = if let Some(image) = selected
			.as_deref()
			.and_then(|emoji| crate::emoji::image(ui.ctx(), emoji, 22.0))
		{
			ui.add(
				egui::Button::image(image)
					.frame(false)
					.min_size(egui::Vec2::splat(28.0)),
			)
		} else if selected.is_none() {
			crate::icons::button(
				ui,
				crate::icons::Icon::Smile,
				28.0,
				&crate::i18n::translate("emoji-picker-unicode-button-with-choose-emoji"),
			)
		} else {
			ui.add_sized(
				[28.0, 28.0],
				egui::Button::new(selected.as_deref().unwrap_or("☺")).frame(false),
			)
		}
		.on_hover_text(crate::i18n::translate(
			"emoji-picker-unicode-button-with-choose-emoji",
		));
		button.widget_info(|| {
			egui::WidgetInfo::labeled(
				egui::Role::Button,
				ui.is_enabled(),
				crate::i18n::translate("emoji-picker-unicode-button-with-choose-emoji"),
			)
		});
		if button.clicked() {
			self.query.clear();
			self.filter();
		}
		egui::Popup::menu(&button)
			.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
			.show(|ui| {
				ui.set_width(280.0);
				let colors = crate::design::palette(ui);
				if ui
					.add(
						egui::TextEdit::singleline(&mut self.query)
							.align(egui::Align2::LEFT_CENTER)
							.hint_text(crate::i18n::translate(
								"emoji-picker-unicode-button-with-search-emoji",
							))
							.char_limit(64)
							.desired_width(f32::INFINITY),
					)
					.changed()
				{
					self.filter();
				}
				if removable
					&& ui
						.button(crate::i18n::translate(
							"emoji-picker-unicode-button-with-remove-emoji",
						))
						.clicked()
				{
					*selected = None;
					ui.close();
				}
				egui::ScrollArea::vertical().max_height(240.0).show_rows(
					ui,
					CELL,
					self.matches.len().div_ceil(6),
					|ui, rows| {
						for row in rows {
							ui.horizontal(|ui| {
								ui.spacing_mut().item_spacing.x = 4.0;
								for &index in self.matches.iter().skip(row * 6).take(6) {
									let (text, _) = standard()[index];
									let name = shortcodes()[index].as_str();
									let image = crate::emoji::image(ui.ctx(), text, 32.0);
									if cell(ui, image, name, true, &colors)
										.on_hover_text(name)
										.clicked()
									{
										*selected = Some(text.into());
										ui.close();
									}
								}
							});
						}
					},
				);
			});
	}

	pub(crate) fn is_open(&self) -> bool {
		self.open
	}

	pub(crate) fn dismiss(&mut self, state: &mut State, commands: &mut Vec<Command>) {
		if std::mem::take(&mut self.open) {
			self.close_gifs(state, commands);
		}
	}

	/// Fixture-only: open the popout on the next frame regardless of navigation resets.
	#[cfg(any(test, feature = "demo"))]
	pub(crate) fn preview(&mut self) {
		self.pending_open = true;
	}
	/// Fixture-only: open the GIFs tab at `section` (`""`, `favorites`, `favorites:<query>`,
	/// `trending` or a query).
	#[cfg(any(test, feature = "demo"))]
	pub(crate) fn preview_gifs(&mut self, section: &str) {
		self.pending_open = true;
		self.tab = Tab::Gifs;
		self.gif_query.clear();
		self.gif_changed_at = None;
		if let Some(query) = section.strip_prefix("favorites:") {
			self.gif_query = query.chars().take(64).collect();
			self.gif_section = GifSection::Favorites;
		} else {
			self.gif_section = match section {
				"" => GifSection::Home,
				"favorites" => GifSection::Favorites,
				"trending" => GifSection::Trending,
				query => {
					self.gif_query = query.chars().take(64).collect();
					GifSection::Home
				}
			};
		}
	}
	pub(crate) fn open_emojis(&mut self) {
		self.pending_open = true;
		self.tab = Tab::Emoji;
		self.focus = true;
	}
	pub(crate) fn open_stickers(&mut self, sticker: Option<&model::Sticker>) {
		self.pending_open = true;
		self.tab = Tab::Stickers;
		self.focus = true;
		if let Some(sticker) = sticker {
			self.stickers.focus(sticker);
		}
	}
	pub(crate) fn open_gifs(&mut self, query: &str) {
		self.pending_open = true;
		self.tab = Tab::Gifs;
		self.focus = true;
		self.gif_section = GifSection::Home;
		self.gif_query = query.chars().take(64).collect();
		self.gif_changed_at = None;
	}
	pub(crate) fn search_stickers(&mut self, query: &str) {
		self.open_stickers(None);
		self.stickers.target = None;
		self.stickers.query = query.chars().take(64).collect();
	}

	fn filter(&mut self) {
		let query = self.query.trim().to_lowercase();
		self.matches.clear();
		self.matches.extend(
			standard()
				.iter()
				.enumerate()
				.filter(|(index, (text, name))| {
					name.contains(&query)
						|| text.contains(&query)
						|| discord_names()[*index]
							.2
							.split(',')
							.any(|alias| alias.contains(&query))
				})
				.map(|(index, _)| index),
		);
	}
	fn open_tab(&mut self, tab: Tab, gif_favorites_first: bool) {
		self.open = true;
		self.tab = tab;
		self.focus = true;
		if gif_favorites_first
			&& tab == Tab::Gifs
			&& self.gif_section == GifSection::Home
			&& self.gif_query.is_empty()
		{
			self.gif_section = GifSection::Favorites;
		}
	}

	fn close_gifs(&mut self, state: &mut State, commands: &mut Vec<Command>) {
		if self.reaction.is_some() {
			return;
		}
		self.gif_section = GifSection::Home;
		self.gif_query.clear();
		self.gif_changed_at = None;
		if let Some(command) = state.clear_gifs() {
			commands.push(command);
		}
	}

	pub(crate) fn sync(&mut self, state: &State, channel: Option<Id>) {
		if self.channel != channel || self.generation != state.generation {
			self.custom = CustomMatches::default();
			if self.generation != state.generation {
				self.frequent.clear();
			}
			self.reaction = None;
			self.channel = channel;
			self.generation = state.generation;
			self.open = false;
			self.server = None;
			self.query.clear();
			self.filter();
			if !self.pending_open {
				self.stickers = crate::stickers::Browser::default();
				self.tab = Tab::Emoji;
				self.gif_section = GifSection::Home;
				self.gif_query.clear();
				self.gif_changed_at = None;
			}
		}
	}

	pub(crate) fn open_reaction(
		&mut self,
		state: &State,
		message: Id,
		anchor: egui::Rect,
		trigger: egui::Id,
	) {
		let Some(channel) = state.selected else {
			return;
		};
		self.sync(state, Some(channel));
		self.reaction = Some((Target::React(message), anchor, trigger));
		self.open = true;
		self.focus = true;
		self.tab = Tab::Emoji;
		self.server = None;
		self.query.clear();
		self.filter();
	}

	pub(crate) fn show_reaction(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		avatars: &mut Avatars,
		commands: &mut Vec<Command>,
	) {
		let Some(channel) = state.selected else {
			self.open = false;
			return;
		};
		self.sync(state, Some(channel));
		let Some((Target::React(message), anchor, trigger_id)) =
			self.reaction.filter(|_| self.open)
		else {
			return;
		};
		if !state
			.timeline
			.get(message)
			.is_some_and(|m| m.channel == channel)
		{
			self.open = false;
			return;
		}
		let trigger = ui.interact(anchor, trigger_id, egui::Sense::hover());
		// The real trigger is the hover-toolbar button, which is not registered while the
		// popout covers the message row. Keep a node for the id focus is returned to, or
		// AccessKit's tree validation panics on a focused id missing from the node list.
		trigger.widget_info(|| {
			egui::WidgetInfo::labeled(
				egui::Role::Button,
				ui.is_enabled(),
				crate::i18n::translate("emoji-picker-show-reaction-add-reaction"),
			)
		});
		if let Some(Pick::React(message, emoji)) =
			self.popup(ui, state, channel, avatars, commands, &trigger, None)
			&& let Some(command) = state.prepare_reaction(message, emoji)
		{
			commands.push(command);
		}
	}

	/// Opens the emoji tab to choose an emoji for a form field such as a poll answer.
	/// `clearable` adds a control that removes the field's current emoji.
	pub(crate) fn open_choice(
		&mut self,
		state: &State,
		channel: Id,
		trigger: &egui::Response,
		clearable: bool,
	) {
		self.sync(state, Some(channel));
		self.reaction = Some((Target::Choose { clearable }, trigger.rect, trigger.id));
		self.open = true;
		self.focus = true;
		self.tab = Tab::Emoji;
		self.server = None;
		self.query.clear();
		self.filter();
	}

	/// Whether a form-field choice opened by [`Self::open_choice`] is showing.
	pub(crate) fn choosing(&self) -> bool {
		self.open && matches!(self.reaction, Some((Target::Choose { .. }, _, _)))
	}

	/// Shows an open choice anchored to `trigger`. `Some(None)` clears the field's emoji.
	pub(crate) fn show_choice(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		channel: Id,
		avatars: &mut Avatars,
		trigger: &egui::Response,
	) -> Option<Option<model::ReactionEmoji>> {
		self.sync(state, Some(channel));
		if !self.choosing() {
			return None;
		}
		// The emoji tab never requests GIFs or stickers, so no command can be produced.
		let mut commands = Vec::new();
		match self.popup(ui, state, channel, avatars, &mut commands, trigger, None) {
			Some(Pick::Choose(emoji)) => Some(emoji),
			_ => None,
		}
	}

	/// Closes and clears the picker, keeping this session's usage ranking.
	pub(crate) fn reset(&mut self) {
		let frequent = std::mem::take(&mut self.frequent);
		*self = Self {
			frequent,
			..Self::default()
		};
	}

	/// Counts a Unicode emoji used outside the picker, such as from the quick reaction bar.
	pub(crate) fn record(&mut self, state: &mut State, text: &str, reaction: bool) {
		if let Some(index) = standard().iter().position(|(emoji, _)| *emoji == text) {
			self.record_used(Used::Unicode(index));
			if let Some(key) = frecency_key(Used::Unicode(index)) {
				state.record_emoji_use(&key, reaction);
			}
		}
	}

	fn record_used(&mut self, used: Used) {
		let count = self
			.frequent
			.iter()
			.position(|(entry, _)| *entry == used)
			.map_or(1, |position| {
				self.frequent.remove(position).1.saturating_add(1)
			});
		if self.frequent.len() == 32 {
			self.frequent.pop();
		}
		self.frequent.insert(0, (used, count));
		self.frequent
			.sort_by_key(|entry| std::cmp::Reverse(entry.1));
	}

	/// The most used Unicode reactions first, this session's then the account's, filled with
	/// the hover bar defaults.
	pub(crate) fn quick_reactions(&self, state: &State) -> [&'static str; 3] {
		let mut quick = crate::reactions::QUICK_DEFAULTS;
		let mut filled = 0;
		let synced = state
			.emoji_frecency
			.ranking
			.reactions
			.iter()
			.filter_map(|key| catalog_index(key));
		let unicode = self
			.frequent
			.iter()
			.filter_map(|(used, _)| match used {
				Used::Unicode(index) => Some(*index),
				Used::Custom(_) => None,
			})
			.chain(synced)
			.map(|index| standard()[index].0);
		for text in unicode {
			if filled == 3 {
				break;
			}
			if !quick[..filled].contains(&text) {
				quick[filled] = text;
				filled += 1;
			}
		}
		for text in crate::reactions::QUICK_DEFAULTS {
			if filled == 3 {
				break;
			}
			if !quick[..filled].contains(&text) {
				quick[filled] = text;
				filled += 1;
			}
		}
		quick
	}

	/// This session's most used emoji, then the account's synced ranking for reactions or
	/// messages, as Discord's frequently used row; custom ones only while their server is
	/// loaded. Filled with defaults.
	fn favorites(&self, state: &State) -> Vec<Used> {
		let ranking = &state.emoji_frecency.ranking;
		let keys = if matches!(self.reaction, Some((Target::React(_), ..))) {
			&ranking.reactions
		} else {
			&ranking.messages
		};
		// Numeric keys are custom emoji ids, except Unicode names such as `100`.
		let synced = keys.iter().filter_map(|key| {
			key.parse()
				.ok()
				.map(Id)
				.filter(|id| state.custom_emoji(*id).is_some())
				.map(Used::Custom)
				.or_else(|| catalog_index(key).map(Used::Unicode))
		});
		let mut favorites = Vec::with_capacity(FAVORITES);
		for used in self.frequent.iter().map(|(used, _)| *used).chain(synced) {
			if favorites.len() == FAVORITES {
				break;
			}
			if !favorites.contains(&used)
				&& match used {
					Used::Unicode(_) => true,
					Used::Custom(id) => state.custom_emoji(id).is_some(),
				} {
				favorites.push(used);
			}
		}
		for text in ["👍", "❤️", "😂", "🎉", "👀", "✅", "🙏", "😢"] {
			if favorites.len() == FAVORITES {
				break;
			}
			if let Some(index) = standard().iter().position(|(emoji, _)| *emoji == text)
				&& !favorites.contains(&Used::Unicode(index))
			{
				favorites.push(Used::Unicode(index));
			}
		}
		favorites
	}

	fn images(&self) -> bool {
		self.reaction.is_none()
	}

	fn shares_emoji(
		&self,
		state: &State,
		emoji: &model::ReactionEmoji,
		custom: Option<(&model::Guild, &model::CustomEmoji)>,
	) -> bool {
		self.images()
			&& emoji.id.is_some()
			&& !custom.is_some_and(|(guild, custom)| {
				self.channel
					.is_some_and(|channel| state.can_send_custom_emoji(channel, guild.id, custom))
			})
	}

	fn pick(&self, state: &State, emoji: model::ReactionEmoji, text: String) -> Pick {
		let custom = emoji.id.and_then(|id| state.custom_emoji(id));
		if self.shares_emoji(state, &emoji, custom)
			&& let Some(id) = emoji.id
		{
			return Pick::Insert(
				model::ImageShare::Emoji {
					id,
					animated: text.starts_with("<a:"),
				}
				.markdown(emoji.name.as_deref().unwrap_or("emoji"))
				.unwrap_or(text),
			);
		}
		match self.reaction {
			Some((Target::React(message), _, _)) => Pick::React(message, emoji),
			Some((Target::Choose { .. }, _, _)) => Pick::Choose(Some(emoji)),
			None => Pick::Insert(text),
		}
	}

	fn pick_sticker(&self, state: &State, sticker: model::Sticker) -> Pick {
		if self.images() && !state.can_send_sticker(&sticker) {
			Pick::Insert(
				model::ImageShare::Sticker {
					id: sticker.id,
					format_type: sticker.format_type,
				}
				.markdown(&sticker.name)
				.unwrap_or_default(),
			)
		} else {
			Pick::Sticker(sticker)
		}
	}

	/// The user opted out of emoji they cannot use natively without Nitro.
	fn nitro_locked(
		&self,
		state: &State,
		custom: Option<(&model::Guild, &model::CustomEmoji)>,
	) -> bool {
		self.hide_nitro_emojis
			&& custom.is_some_and(|(guild, emoji)| {
				self.channel.is_some_and(|channel| {
					state.custom_emoji_requires_nitro(channel, guild.id, emoji)
				})
			})
	}

	fn can_pick(
		&self,
		state: &State,
		emoji: &model::ReactionEmoji,
		custom: Option<(&model::Guild, &model::CustomEmoji)>,
	) -> bool {
		if self.nitro_locked(state, custom) {
			return false;
		}
		if self.shares_emoji(state, emoji, custom) {
			return self.channel.is_some_and(|channel| state.can_send(channel));
		}
		match self.reaction {
			Some((Target::React(message), _, _)) => {
				!state.reactions.busy() && state.can_react(message, Some(emoji), true)
			}
			Some((Target::Choose { .. }, _, _)) | None => {
				emoji.id.is_none()
					|| custom.is_some_and(|(guild, emoji)| {
						self.channel.is_some_and(|channel| {
							state
								.custom_emoji_unavailable_reason(channel, guild.id, emoji)
								.is_none()
						})
					})
			}
		}
	}

	pub fn show(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		channel: Id,
		avatars: &mut Avatars,
		commands: &mut Vec<Command>,
	) -> Option<Pick> {
		self.sync(state, Some(channel));
		if std::mem::take(&mut self.pending_open) {
			self.open = true;
			self.focus = true;
		}
		let was_open = self.open;
		// Rightmost first: the composer lays these out right-to-left like Discord's tray.
		let trigger = crate::icons::toggle(
			ui,
			crate::icons::Icon::Smile,
			28.0,
			self.open && self.tab == Tab::Emoji,
			&crate::i18n::translate("emoji-picker-show-insert-an-emoji"),
		);
		let gif_trigger = crate::icons::toggle(
			ui,
			crate::icons::Icon::Gif,
			28.0,
			self.open && self.tab == Tab::Gifs,
			&crate::i18n::translate("emoji-picker-show-send-a-gif"),
		);
		for (response, tab) in [(&trigger, Tab::Emoji), (&gif_trigger, Tab::Gifs)] {
			if response.clicked() {
				if self.open && self.tab == tab {
					self.open = false;
				} else {
					self.open_tab(
						tab,
						crate::interface_tweaks::on(
							ui.ctx(),
							extensions::InterfaceTweak::GifFavoritesFirst,
						),
					);
				}
			}
		}
		if !self.open {
			if was_open {
				self.close_gifs(state, commands);
			}
			if self.preload && gif_trigger.hovered() {
				preload_gifs(ui.ctx(), state, avatars, commands);
			}
			return None;
		}
		self.popup(
			ui,
			state,
			channel,
			avatars,
			commands,
			&trigger,
			Some(&gif_trigger),
		)
	}

	#[allow(clippy::too_many_arguments)]
	fn popup(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		channel: Id,
		avatars: &mut Avatars,
		commands: &mut Vec<Command>,
		trigger: &egui::Response,
		gif_trigger: Option<&egui::Response>,
	) -> Option<Pick> {
		if ui.is_enabled()
			&& ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
		{
			self.open = false;
			self.close_gifs(state, commands);
			trigger.request_focus();
			return None;
		}
		let colors = crate::design::palette(ui);
		let demo = state.demo;
		let current_server = state
			.channel(channel)
			.and_then(|channel| channel.guild)
			.and_then(|guild| state.guilds.iter().position(|server| server.id == guild));
		if self
			.server
			.is_some_and(|id| !state.guilds.iter().any(|guild| guild.id == id))
		{
			self.server = None;
		}
		let bounds = ui.ctx().content_rect().shrink(8.0);
		// Reaction and form-field popouts stay compact; the composer popout drags wider.
		let resizable = self.reaction.is_none();
		let range = model::ReadingPreferences::PICKER_WIDTH_RANGE;
		let min_width = f32::from(*range.start());
		let max_width = f32::from(*range.end());
		// Discord stretches the popout across the whole window, over the channel sidebar;
		// only the window bounds limit it, not the chat column.
		let room = bounds.width();
		let width = if resizable {
			f32::from(self.width).clamp(min_width, max_width).min(room)
		} else {
			WIDTH.min(bounds.width())
		};
		let height = HEIGHT.min(bounds.height());
		let clearable = match self.reaction {
			Some((Target::Choose { clearable }, _, _)) => Some(clearable),
			_ => None,
		};
		let (x, y) = if clearable.is_some() {
			// Form fields open the popout beside the field, below it when there is room.
			let below = trigger.rect.bottom() + 8.0;
			(
				trigger
					.rect
					.left()
					.min(bounds.right() - width)
					.max(bounds.left()),
				if below + height <= bounds.bottom() {
					below
				} else {
					(trigger.rect.top() - 8.0 - height).max(bounds.top())
				},
			)
		} else {
			// Anchor above the composer with the right edge on the trigger, like a Discord popout.
			(
				(trigger.rect.right() - width)
					.min(bounds.right() - width)
					.max(bounds.left()),
				(trigger.rect.top() - 8.0 - height).max(bounds.top()),
			)
		};
		let mut selected: Option<Pick> = None;
		let mut resize_handle = egui::Rect::NOTHING;
		let mut used = None;
		let mut gif_action: Option<GifAction> = None;
		let mut hovered: Option<(Option<egui::Image<'static>>, String, String)> = None;
		let mut hovered_source: Option<&str> = None;
		let mut hovered_gif: Option<String> = None;
		let gifs_tab = self.tab == Tab::Gifs;
		let stickers_tab = self.tab == Tab::Stickers;
		let mut hovered_sticker = None;
		if stickers_tab
			&& !state.stickers.loaded
			&& !state.stickers.loading
			&& state.stickers.error.is_none()
			&& let Some(command) = state.request_sticker_packs()
		{
			commands.push(command);
		}
		// Remote requests happen before the popout borrows navigation state immutably.
		let gif_mode = self.gif_mode(ui);
		// The same settings read carries the account's frequently used emoji.
		if (gifs_tab || self.tab == Tab::Emoji)
			&& !state.gifs.sync_attempted
			&& let Some(command) = state.request_gif_favorites()
		{
			commands.push(command);
		}
		// A failed request stays failed until the user retries; never re-request every frame.
		if gifs_tab
			&& let Some(query) = gif_mode.wanted()
			&& !state
				.gifs
				.view
				.as_ref()
				.is_some_and(|view| view.error.is_some() && view.query.as_deref() == query)
			&& let Some(command) = state.request_gifs(query)
		{
			commands.push(command);
		}
		let popup_id =
			egui::Id::unique(("emoji-picker", self.reaction.map(|(target, _, _)| target)));
		let area = egui::Area::new(popup_id)
			.kind(egui::UiKind::Popup)
			.enabled(ui.is_enabled())
			.order(egui::Order::Foreground)
			.fixed_pos(egui::pos2(x, y))
			.constrain_to(bounds)
			.interactable(true)
			.show(ui.ctx(), |ui| {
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
						let (rect, _) =
							ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
						ui.style_mut().interaction.selectable_labels = false;
						const TABS: f32 = 40.0;
						const SEARCH: f32 = 54.0;
						const FOOTER: f32 = 48.0;
						const RAIL: f32 = 48.0;
						let tabs_rect =
							egui::Rect::from_min_size(rect.min, egui::vec2(width, TABS));
						let search_rect = egui::Rect::from_min_size(
							egui::pos2(rect.left(), tabs_rect.bottom()),
							egui::vec2(width, SEARCH),
						);
						let footer_rect = egui::Rect::from_min_size(
							egui::pos2(rect.left(), rect.bottom() - FOOTER),
							egui::vec2(width, FOOTER),
						);
						let body_rect = egui::Rect::from_min_max(
							egui::pos2(rect.left(), search_rect.bottom()),
							egui::pos2(rect.right(), footer_rect.top()),
						);
						let rail_rect = egui::Rect::from_min_max(
							body_rect.min,
							egui::pos2(body_rect.left() + RAIL, body_rect.bottom()),
						);
						let grid_rect = if gifs_tab || stickers_tab {
							body_rect
						} else {
							egui::Rect::from_min_max(
								egui::pos2(rail_rect.right(), body_rect.top()),
								body_rect.max,
							)
						};

						// Tab row.
						ui.scope_builder(
							egui::UiBuilder::new()
								.max_rect(tabs_rect.shrink2(egui::vec2(16.0, 0.0)))
								.layout(egui::Layout::left_to_right(egui::Align::Center)),
							|ui| {
								ui.spacing_mut().item_spacing.x = 20.0;
								let family = crate::design::semibold_family(ui.ctx());
								for (tab, label) in [
									(Tab::Gifs, "emoji-picker-popup-gifs"),
									(Tab::Stickers, "emoji-picker-popup-stickers"),
									(Tab::Emoji, "emoji-picker-popup-emoji"),
								] {
									if self.reaction.is_some() && tab != Tab::Emoji {
										continue;
									}
									let active = self.tab == tab;
									let label = crate::i18n::translate(label);
									let galley = ui.painter().layout_no_wrap(
										label.to_owned(),
										egui::FontId::new(15.0, family.clone()),
										egui::Color32::PLACEHOLDER,
									);
									let (tab_rect, response) = ui.allocate_exact_size(
										egui::vec2(galley.size().x, TABS),
										egui::Sense::click(),
									);
									let color = if active {
										colors.text_strong
									} else if response.hovered() || response.has_focus() {
										colors.text
									} else {
										colors.muted
									};
									let pos = egui::pos2(
										tab_rect.left(),
										tab_rect.center().y - galley.size().y / 2.0,
									);
									ui.painter().galley(pos, galley, color);
									if active {
										ui.painter().rect_filled(
											egui::Rect::from_min_max(
												egui::pos2(
													tab_rect.left(),
													tab_rect.bottom() - 2.0,
												),
												egui::pos2(tab_rect.right(), tab_rect.bottom()),
											),
											1,
											colors.accent,
										);
									}
									response.widget_info(|| {
										egui::WidgetInfo::selected(
											egui::Role::Button,
											true,
											active,
											&label,
										)
									});
									if response.clicked() && !active {
										self.tab = tab;
										self.focus = true;
									}
								}
							},
						);
						ui.painter().hline(
							rect.x_range(),
							tabs_rect.bottom(),
							egui::Stroke::new(1.0, colors.border),
						);

						// Search row: optional back button plus the field.
						let show_back = gifs_tab
							&& (self.gif_section != GifSection::Home
								|| !self.gif_query.trim().is_empty());
						ui.scope_builder(
							egui::UiBuilder::new()
								.max_rect(search_rect.shrink2(egui::vec2(16.0, 12.0)))
								.layout(egui::Layout::left_to_right(egui::Align::Center)),
							|ui| {
								ui.spacing_mut().item_spacing.x = 8.0;
								if show_back
									&& crate::icons::button(
										ui,
										crate::icons::Icon::ArrowLeft,
										30.0,
										&crate::i18n::translate(
											"emoji-picker-popup-back-to-gif-categories",
										),
									)
									.clicked()
								{
									self.gif_section = GifSection::Home;
									self.gif_query.clear();
									self.gif_changed_at = None;
									self.focus = true;
								}
								let remove = clearable == Some(true);
								egui::Frame::new()
									.fill(colors.raised)
									.corner_radius(6)
									.stroke(egui::Stroke::new(1.0, colors.border))
									.inner_margin(egui::Margin::symmetric(10, 0))
									.show(ui, |ui| {
										ui.set_width(
											ui.available_width() - if remove { 38.0 } else { 0.0 },
										);
										ui.set_height(30.0);
										ui.horizontal_centered(|ui| {
											ui.spacing_mut().item_spacing.x = 8.0;
											crate::icons::inline(
												ui,
												crate::icons::Icon::Search,
												16.0,
												colors.muted,
											);
											let (text, hint, label) = if gifs_tab {
												if self.gif_section == GifSection::Favorites {
													(
														&mut self.gif_query,
														"emoji-picker-search-favorites",
														"emoji-picker-search-favorites-label",
													)
												} else {
													(
														&mut self.gif_query,
														"emoji-picker-search-klipy",
														"emoji-picker-search-gifs-label",
													)
												}
											} else if stickers_tab {
												(
													&mut self.stickers.query,
													"emoji-picker-search-stickers",
													"emoji-picker-search-stickers-label",
												)
											} else {
												(
													&mut self.query,
													"emoji-picker-search-emoji",
													"emoji-picker-search-emoji-label",
												)
											};
											let search_id = ui.scope_id().with("picker-search");
											// New Areas have an invisible sizing pass before they can take focus.
											// Request before TextEdit runs so the first typed character is retained.
											// The click that opened the picker landed outside the field and would
											// take the focus straight back, so wait for it to finish.
											let clicking = ui.input(|input| {
												input.pointer.any_pressed()
													|| input.pointer.any_released()
											});
											if self.focus && clicking {
												ui.ctx().request_repaint();
											} else if self.focus
												&& !ui.is_sizing_pass()
												&& ui.ctx().memory(|memory| {
													memory.allows_interaction(ui.layer_id())
												}) {
												ui.memory_mut(|memory| {
													memory.request_focus(search_id)
												});
												self.focus = false;
											}
											let search = ui.add(
												egui::TextEdit::singleline(text)
													.id(search_id)
													.char_limit(64)
													.frame(egui::Frame::NONE)
													.min_size(egui::vec2(0.0, 30.0))
													.align(egui::Align2::LEFT_CENTER)
													.hint_text(crate::i18n::translate_if_key(hint))
													.desired_width(ui.available_width()),
											);
											let search = search.accessible_name(
												crate::i18n::translate_if_key(label),
											);
											if search.changed() {
												if gifs_tab {
													if self.gif_section != GifSection::Favorites {
														self.gif_changed_at =
															Some(ui.input(|i| i.time));
													}
												} else if !stickers_tab {
													self.filter();
												}
											}
										});
									});
								if remove
									&& crate::icons::button(
										ui,
										crate::icons::Icon::Trash,
										30.0,
										"emoji-picker-unicode-button-with-remove-emoji",
									)
									.clicked()
								{
									selected = Some(Pick::Choose(None));
								}
							},
						);

						if stickers_tab {
							ui.scope_builder(
								egui::UiBuilder::new()
									.max_rect(grid_rect.shrink(8.0))
									.layout(egui::Layout::top_down(egui::Align::Min)),
								|ui| {
									if let Some(error) = state.stickers.error {
										ui.label(error);
										if ui
											.button(crate::i18n::translate(
												"emoji-picker-popup-retry-sticker-packs",
											))
											.clicked()
											&& let Some(command) = state.request_sticker_packs()
										{
											commands.push(command);
										}
									}
									let image_mode = self.images();
									if let Some(sticker) = self.stickers.show(
										ui,
										state,
										avatars,
										&mut hovered_sticker,
										image_mode,
									) {
										selected = Some(self.pick_sticker(state, sticker));
									}
								},
							);
						} else if gifs_tab {
							gif_action = self.gif_body(
								ui,
								grid_rect.shrink2(egui::vec2(16.0, 4.0)),
								&gif_mode,
								state,
								avatars,
								&colors,
								demo,
								&mut hovered_gif,
							);
						} else {
							// Category rail.
							ui.painter().rect_filled(rail_rect, 0, colors.base);
							ui.scope_builder(
								egui::UiBuilder::new()
									.max_rect(rail_rect.shrink2(egui::vec2(8.0, 8.0)))
									.layout(egui::Layout::top_down(egui::Align::Center)),
								|ui| {
									ui.spacing_mut().item_spacing.y = 6.0;
									let unicode = crate::icons::toggle(
										ui,
										crate::icons::Icon::Smile,
										32.0,
										self.server.is_none(),
										&crate::i18n::translate(
											"emoji-picker-popup-standard-emoji",
										),
									);
									if unicode.clicked() {
										self.server = None;
										self.query.clear();
										self.filter();
									}
									let current_guild =
										current_server.map(|index| state.guilds[index].id);
									if self.rail_guild != current_guild {
										egui::scroll_area::State::default().store(
											ui.ctx(),
											ui.make_persistent_id(egui::IdSalt::new(
												"emoji-server-rail",
											)),
										);
										self.rail_guild = current_guild;
									}
									let rail = egui::ScrollArea::vertical()
										.id_salt("emoji-server-rail")
										.scroll_bar_visibility(
											egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
										)
										.max_height(ui.available_height())
										.show_rows(ui, 32.0, state.guilds.len(), |ui, rows| {
											for index in rows {
												let guild = &state.guilds
													[server_rail_index(index, current_server)];
												let active = self.server == Some(guild.id);
												let response = ui
													.push_id(guild.id, |ui| {
														let (tab, response) = ui
															.allocate_exact_size(
																egui::Vec2::splat(32.0),
																egui::Sense::click(),
															);
														if ui.is_rect_visible(tab) {
															if active
																|| response.hovered()
																|| response.has_focus()
															{
																ui.painter().rect_filled(
																	tab,
																	6,
																	colors.hover,
																);
															}
															let inner = tab.shrink(3.0);
															ui.scope_builder(
																egui::UiBuilder::new()
																	.max_rect(inner),
																|ui| {
																	avatars.show_icon(
																		ui,
																		guild.icon_key(),
																		inner.width(),
																		demo,
																		&guild.name,
																	);
																},
															);
														}
														response.widget_info(|| {
															egui::WidgetInfo::selected(
																egui::Role::Button,
																true,
																active,
																&guild.name,
															)
														});
														response.on_hover_text(&guild.name)
													})
													.inner;
												if response.clicked() {
													self.server = Some(guild.id);
													self.query.clear();
													self.filter();
												}
											}
										});
									#[cfg(test)]
									{
										self.rail_scroll = Some(rail.id);
									}
									#[cfg(not(test))]
									let _ = rail;
								},
							);

							// Grid.
							ui.scope_builder(
								egui::UiBuilder::new()
									.max_rect(grid_rect.shrink2(egui::vec2(8.0, 8.0)))
									.layout(egui::Layout::top_down(egui::Align::Min)),
								|ui| {
									ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
									if self.query.is_empty() && self.server.is_none() {
										ui.label(
											crate::design::semibold(
												ui,
												crate::i18n::translate(
													"emoji-picker-popup-frequently-used",
												),
												12.0,
											)
											.color(colors.muted),
										);
										ui.horizontal_wrapped(|ui| {
											for favorite in self.favorites(state) {
												let custom = match favorite {
													Used::Custom(id) => state.custom_emoji(id),
													Used::Unicode(_) => None,
												};
												let (image, name, code, emoji, text) =
													match (favorite, custom) {
														(_, Some((_, custom))) => (
															avatars.custom_image(
																ui.ctx(),
																custom.id,
																32.0,
																demo,
															),
															custom.name.clone(),
															format!(":{}:", custom.name),
															model::ReactionEmoji {
																id: Some(custom.id),
																name: Some(custom.name.clone()),
															},
															custom.markup(),
														),
														(Used::Unicode(index), None) => {
															let (text, _) = standard()[index];
															(
																crate::emoji::image(
																	ui.ctx(),
																	text,
																	32.0,
																),
																text.to_owned(),
																shortcodes()[index].clone(),
																model::ReactionEmoji {
																	id: None,
																	name: Some(text.into()),
																},
																text.to_owned(),
															)
														}
														(Used::Custom(_), None) => continue,
													};
												let enabled = self.can_pick(state, &emoji, custom);
												let response = ui
													.push_id(("frequent", emoji.id, &name), |ui| {
														cell(
															ui,
															image.clone(),
															&code,
															enabled,
															&colors,
														)
													})
													.inner;
												crate::emoji::copy_markup_menu(&response, &text);
												let response = if enabled {
													response
												} else {
													response.on_hover_text(
														if self.nitro_locked(state, custom) {
															crate::i18n::translate(
																"emoji-picker-popup-requires-nitro",
															)
														} else {
															crate::i18n::translate(
																"emoji-picker-popup-cannot-add-this-reaction-right-now",
															)
														},
													)
												};
												if response.hovered() || response.has_focus() {
													hovered = Some((image, name, code));
													hovered_source =
														custom.map(|(g, _)| g.name.as_str());
												}
												if response.clicked() && enabled {
													selected = Some(self.pick(state, emoji, text));
													used = Some(favorite);
												}
											}
										});
										ui.add_space(12.0);
									}
									let searching = !self.query.trim().is_empty();
									let guild = self
										.server
										.and_then(|id| state.guilds.iter().find(|g| g.id == id));
									let heading = if searching {
										crate::i18n::translate("emoji-picker-popup-search-results")
									} else {
										guild.map_or_else(
											|| crate::i18n::translate("emoji-picker-popup-emoji"),
											|g| g.name.clone(),
										)
									};
									ui.add(
										egui::Label::new(
											crate::design::semibold(
												ui,
												heading.to_uppercase(),
												12.0,
											)
											.color(colors.muted),
										)
										.truncate(),
									);
									ui.add_space(6.0);
									let columns = ((ui.available_width() - 12.0) / CELL)
										.floor()
										.clamp(1.0, 12.0)
										as usize;
									self.custom.update(state, self.server, &self.query);
									let custom = &self.custom;
									let unicode = if searching || self.server.is_none() {
										self.matches.as_slice()
									} else {
										&[]
									};
									let count = custom.len() + unicode.len();
									if count == 0 {
										let text = crate::i18n::translate_if_key(if searching {
											"emoji-picker-popup-no-matching-emoji"
										} else if guild.is_some_and(|g| g.emojis.is_none()) {
											"emoji-picker-popup-this-server-s-emoji-list-is-not-loaded-yet"
										} else {
											"emoji-picker-popup-this-server-has-no-custom-emoji"
										});
										ui.label(egui::RichText::new(text).color(colors.muted));
									}
									if searching && custom.len() == CUSTOM_LIMIT {
										ui.label(
											egui::RichText::new(crate::i18n::translate(
												"emoji-picker-popup-showing-the-first-1-000-custom-emoji-refine-your-search",
											))
											.small()
											.color(colors.muted),
										);
									}
									egui::ScrollArea::vertical()
										.id_salt(("emoji-grid", channel, self.server, &self.query))
										.max_height(ui.available_height())
										.auto_shrink([false, false])
										.show_rows(
											ui,
											CELL,
											count.div_ceil(columns),
											|ui, rows| {
												for row in rows {
													ui.horizontal(|ui| {
														for index in
															(row * columns..count).take(columns)
														{
															let custom_emoji =
																custom.get(state, index);
															let (
																image,
																name,
																code,
																source,
																emoji,
																text,
															) = if let Some((guild, emoji)) =
																custom_emoji
															{
																(
																	avatars.custom_image(
																		ui.ctx(),
																		emoji.id,
																		32.0,
																		demo,
																	),
																	emoji.name.clone(),
																	format!(":{}:", emoji.name),
																	Some(guild),
																	model::ReactionEmoji {
																		id: Some(emoji.id),
																		name: Some(
																			emoji.name.clone(),
																		),
																	},
																	emoji.markup(),
																)
															} else {
																let standard_index =
																	unicode[index - custom.len()];
																let (text, _) =
																	standard()[standard_index];
																(
																	crate::emoji::image(
																		ui.ctx(),
																		text,
																		32.0,
																	),
																	text.to_owned(),
																	shortcodes()[standard_index]
																		.clone(),
																	None,
																	model::ReactionEmoji {
																		id: None,
																		name: Some(text.into()),
																	},
																	text.to_owned(),
																)
															};
															let unavailable = custom_emoji
																.and_then(|(guild, custom)| {
																	state
																		.custom_emoji_unavailable_reason(
																			channel, guild.id,
																			custom,
																		)
																		.map(str::to_owned)
																})
																.or_else(|| {
																	self.nitro_locked(
																		state,
																		custom_emoji,
																	)
																	.then(|| {
																		crate::i18n::translate(
																			"emoji-picker-popup-requires-nitro",
																		)
																	})
																});
															let enabled = self.can_pick(
																state,
																&emoji,
																custom_emoji,
															);
															let response = ui
																.push_id(
																	(
																		source.map(|g| g.id),
																		emoji.id,
																		&name,
																	),
																	|ui| {
																		cell(
																			ui,
																			image.clone(),
																			&code,
																			enabled,
																			&colors,
																		)
																	},
																)
																.inner;
															crate::emoji::copy_markup_menu(
																&response, &text,
															);
															let response = if !enabled {
																response.on_hover_text(
																	unavailable.unwrap_or_else(
																		|| {
																			crate::i18n::translate(
																				"emoji-picker-popup-cannot-add-this-reaction-right-now",
																			)
																		},
																	),
																)
															} else {
																response
															};
															if response.hovered()
																|| response.has_focus()
															{
																hovered = Some((image, name, code));
																hovered_source =
																	source.map(|g| g.name.as_str());
															}
															if response.clicked() && enabled {
																used = Some(match emoji.id {
																	Some(id) => Used::Custom(id),
																	None => Used::Unicode(
																		unicode
																			[index - custom.len()],
																	),
																});
																selected = Some(
																	self.pick(state, emoji, text),
																);
															}
														}
													});
												}
											},
										);
								},
							);
						}

						// Footer: hovered preview or a hint.
						ui.painter().rect_filled(
							footer_rect,
							egui::CornerRadius {
								nw: 0,
								ne: 0,
								sw: 8,
								se: 8,
							},
							colors.base,
						);
						ui.scope_builder(
							egui::UiBuilder::new()
								.max_rect(footer_rect.shrink2(egui::vec2(16.0, 8.0)))
								.layout(egui::Layout::left_to_right(egui::Align::Center)),
							|ui| {
								ui.spacing_mut().item_spacing.x = 12.0;
								if stickers_tab {
									if let Some((sticker, source)) = &hovered_sticker {
										avatars.sticker_image(
											ui,
											sticker,
											egui::Vec2::splat(32.0),
											demo,
										);
										ui.vertical(|ui| {
											ui.add(
												egui::Label::new(crate::design::semibold(
													ui,
													&sticker.name,
													15.0,
												))
												.truncate(),
											);
											ui.add(
												egui::Label::new(
													egui::RichText::new(source)
														.small()
														.color(colors.muted),
												)
												.truncate(),
											);
										});
									} else {
										ui.add(
											egui::Label::new(crate::i18n::translate(
												"emoji-picker-popup-hover-a-sticker-to-preview-it",
											))
											.truncate(),
										);
									}
									return;
								}
								if gifs_tab {
									crate::icons::inline(
										ui,
										crate::icons::Icon::Gif,
										28.0,
										if hovered_gif.is_some() {
											colors.text_strong
										} else {
											colors.muted
										},
									);
									match &hovered_gif {
										Some(title) => {
											ui.add(
												egui::Label::new(
													crate::design::semibold(ui, title, 15.0)
														.color(colors.text_strong),
												)
												.truncate(),
											);
										}
										None => {
											ui.add(
												egui::Label::new(
													egui::RichText::new(crate::i18n::translate(
														"emoji-picker-popup-click-a-gif-to-send-it-right-away",
													))
													.color(colors.muted),
												)
												.truncate(),
											);
										}
									}
									return;
								}
								match &hovered {
									Some((image, fallback, code)) => {
										let (rect, _) = ui.allocate_exact_size(
											egui::Vec2::splat(32.0),
											egui::Sense::hover(),
										);
										paint_emoji(ui, rect, image.as_ref(), fallback);
										ui.vertical(|ui| {
											ui.spacing_mut().item_spacing.y = 0.0;
											ui.add(
												egui::Label::new(
													crate::design::semibold(ui, code, 15.0)
														.color(colors.text_strong),
												)
												.truncate(),
											);
											if let Some(source) = hovered_source {
												ui.add(
													egui::Label::new(
														egui::RichText::new(source)
															.small()
															.color(colors.muted),
													)
													.truncate(),
												);
											}
										});
									}
									None => {
										crate::icons::inline(
											ui,
											crate::icons::Icon::Smile,
											28.0,
											colors.muted,
										);
										ui.add(
											egui::Label::new(
												egui::RichText::new(crate::i18n::translate(
													"emoji-picker-popup-hover-an-emoji-to-preview-it",
												))
												.color(colors.muted),
											)
											.truncate(),
										);
									}
								}
							},
						);
						// Discord's left-edge grip: drag sideways to widen the popout.
						// Straddle the visible border so hovering the edge itself grabs it.
						if resizable {
							let handle = egui::Rect::from_min_size(
								egui::pos2(rect.left() - 4.0, rect.top()),
								egui::vec2(12.0, height),
							);
							resize_handle = handle;
							let response =
								ui.interact(handle, popup_id.with("resize"), egui::Sense::drag());
							// Keep the width at the press so pointer travel before the press
							// in the same frame cannot move the edge. A press without
							// movement leaves the saved width untouched. The press origin
							// also resolves the last move when it shares a frame with the
							// release, where `total_drag_delta()` is unavailable.
							let anchor_id = popup_id.with("resize-anchor");
							if response.drag_started() {
								// The latest pointer position may already include travel made
								// after the press in this frame; the press origin does not.
								let origin = ui
									.input(|input| input.pointer.press_origin())
									.or_else(|| response.interact_pointer_pos());
								ui.data_mut(|data| {
									data.insert_temp(anchor_id, (width, false, origin));
								});
							}
							if response.dragged() || response.drag_stopped() {
								let max = max_width.min(room);
								// A window narrower than the default must not write an
								// out-of-range preference; the display clamps separately.
								if max >= min_width {
									let (start, moved, origin) = ui
										.data(|data| {
											data.get_temp::<(f32, bool, Option<egui::Pos2>)>(
												anchor_id,
											)
										})
										.unwrap_or((width, false, None));
									// On the stop frame a move after the release would overwrite
									// the latest pointer position; the release itself ends the drag.
									let release = response
										.drag_stopped()
										.then(|| {
											ui.input(|input| {
												input.events.iter().find_map(|event| match event {
													egui::Event::PointerButton {
														pos,
														button: egui::PointerButton::Primary,
														pressed: false,
														..
													} => Some(*pos),
													_ => None,
												})
											})
										})
										.flatten();
									let total = release
										.or_else(|| response.interact_pointer_pos())
										.zip(origin)
										.map_or_else(
											|| response.total_drag_delta().unwrap_or_default().x,
											|(pos, origin)| pos.x - origin.x,
										);
									let moved = moved || total != 0.0;
									ui.data_mut(|data| {
										data.insert_temp(anchor_id, (start, moved, origin));
									});
									if moved {
										// Preserve fractional movement so a slow drag still moves the edge.
										self.width =
											(start - total).clamp(min_width, max).round() as u16;
									}
								}
							}
							if response.hovered() || response.dragged() {
								ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
								ui.painter().rect_filled(
									egui::Rect::from_min_size(
										egui::pos2(rect.left() + 1.0, rect.top() + 8.0),
										egui::vec2(2.0, height - 16.0),
									),
									1,
									colors.border,
								);
							}
							response.widget_info(|| {
								egui::WidgetInfo::labeled(
									egui::Role::Button,
									true,
									crate::i18n::translate("emoji-picker-popup-drag-to-resize"),
								)
							});
						}
					});
			});
		if clearable.is_some() && ui.layer_id().order == area.response.layer_id.order {
			// Keep a form field's popout above the dialog that opened it.
			ui.ctx().set_sublayer(ui.layer_id(), area.response.layer_id);
		}
		// Form fields pick an emoji to configure, not to use.
		if !matches!(self.reaction, Some((Target::Choose { .. }, _, _)))
			&& let Some(used) = used
		{
			self.record_used(used);
			if let Some(key) = frecency_key(used) {
				let reaction = matches!(self.reaction, Some((Target::React(_), ..)));
				state.record_emoji_use(&key, reaction);
			}
		}
		match gif_action {
			Some(GifAction::Refresh) => {
				if let Some(command) = state.request_gif_favorites() {
					commands.push(command);
				}
			}
			Some(GifAction::Retry(query)) => {
				if let Some(command) = state.request_gifs(query.as_deref()) {
					commands.push(command);
				}
			}
			Some(GifAction::Toggle(gif)) => {
				state.toggle_gif_favorite(&gif);
			}
			Some(GifAction::Send(url)) => selected = Some(Pick::Send(url)),
			None => {}
		}
		// Click anywhere outside the popout (except the triggers and grip) dismisses it.
		let clicked_outside = ui.input(|i| {
			// The press origin, not the latest position: a press on the grip may move off it
			// before the frame ends.
			i.pointer.any_pressed()
				&& i.pointer
					.press_origin()
					.or(i.pointer.interact_pos())
					.is_some_and(|pos| {
						!area.response.rect.contains(pos)
							&& !resize_handle.contains(pos)
							&& !trigger.rect.contains(pos)
							&& gif_trigger.is_none_or(|trigger| !trigger.rect.contains(pos))
					})
		});
		// Shift keeps the popout open for another emoji or reaction, like Discord.
		let keep = matches!(selected, Some(Pick::Insert(_) | Pick::React(..)))
			&& ui.input(|i| i.modifiers.shift);
		self.open = !clicked_outside && (selected.is_none() || keep);
		if !self.open {
			self.close_gifs(state, commands);
		}
		if keep {
			self.focus = true;
		} else if selected.is_some() {
			if !self.query.is_empty() {
				self.query.clear();
				self.filter();
			}
			trigger.request_focus();
		}
		selected
	}

	/// Which GIF view is shown; typing pauses briefly before a remote search fires, while
	/// favorites filter locally on each keystroke.
	fn gif_mode(&mut self, ui: &egui::Ui) -> GifMode {
		if self.gif_section == GifSection::Favorites {
			self.gif_changed_at = None;
			return GifMode::Favorites;
		}
		let now = ui.input(|i| i.time);
		if let Some(at) = self.gif_changed_at {
			if now - at >= GIF_DEBOUNCE {
				self.gif_changed_at = None;
			} else {
				ui.ctx()
					.request_repaint_after(std::time::Duration::from_millis(60));
			}
		}
		let typed = self.gif_query.trim();
		if !typed.is_empty() {
			if self.gif_changed_at.is_some() {
				GifMode::Waiting
			} else {
				GifMode::Remote(Some(typed.to_owned()))
			}
		} else {
			match &self.gif_section {
				GifSection::Home => GifMode::Home,
				GifSection::Favorites => GifMode::Favorites,
				GifSection::Trending => GifMode::Remote(None),
				GifSection::Category(name) => GifMode::Remote(Some(name.clone())),
			}
		}
	}

	/// GIF tab body: category tiles, favorites, or a masonry of remote results.
	#[allow(clippy::too_many_arguments)]
	fn gif_body(
		&mut self,
		ui: &mut egui::Ui,
		rect: egui::Rect,
		mode: &GifMode,
		state: &State,
		avatars: &mut Avatars,
		colors: &crate::design::Palette,
		demo: bool,
		hovered: &mut Option<String>,
	) -> Option<GifAction> {
		let mut action = None;
		ui.scope_builder(
			egui::UiBuilder::new()
				.max_rect(rect)
				.layout(egui::Layout::top_down(egui::Align::Min)),
			|ui| {
				ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
				let heading = match mode {
					GifMode::Home | GifMode::Waiting => None,
					GifMode::Favorites => {
						// Only an actionable sync failure is worth a line above the grid.
						if let Some(error) = state
							.gifs
							.sync_error
							.filter(|_| state.gifs.sync_pending.is_none())
						{
							ui.horizontal_wrapped(|ui| {
								ui.label(
									egui::RichText::new(crate::i18n::translate(error))
										.color(colors.muted),
								);
								if ui
									.add_enabled(
										state.can_browse_gifs(),
										egui::Button::new(crate::i18n::translate(
											"gif-favorites-sync-refresh",
										)),
									)
									.clicked()
								{
									action = Some(GifAction::Refresh);
								}
							});
							ui.add_space(8.0);
						}
						Some(crate::i18n::translate("emoji-picker-gif-body-favorites"))
					}
					GifMode::Remote(None) => Some(crate::i18n::translate(
						"emoji-picker-gif-body-trending-gifs",
					)),
					GifMode::Remote(Some(query)) => Some(query.clone()),
				};
				if let Some(heading) = heading {
					ui.add_space(4.0);
					ui.label(
						crate::design::semibold(ui, heading.to_uppercase(), 12.0)
							.color(colors.muted),
					);
					ui.add_space(8.0);
				} else {
					ui.add_space(4.0);
				}
				match mode {
					GifMode::Home => match gif_home(ui, state, avatars, colors, demo) {
						Some(Ok(section)) => self.gif_section = section,
						Some(Err(retry)) => action = Some(retry),
						None => {}
					},
					GifMode::Favorites => {
						if state.gifs.favorites.is_empty() {
							crate::design::empty_state(
								ui,
								crate::icons::Icon::Star,
								&crate::i18n::translate("emoji-picker-gif-body-no-favorites-yet"),
								&crate::i18n::translate(
									"emoji-picker-gif-body-hover-a-gif-and-press-the-star-to-keep-it",
								),
							);
						} else {
							let typed = self.gif_query.trim();
							let filtered: Vec<model::Gif>;
							let gifs: &[model::Gif] = if typed.is_empty() {
								&state.gifs.favorites
							} else {
								let terms: Vec<String> =
									typed.split_whitespace().map(str::to_lowercase).collect();
								filtered = state
									.gifs
									.favorites
									.iter()
									.filter(|gif| gif_matches_favorite_query(gif, &terms))
									.cloned()
									.collect();
								&filtered
							};
							if gifs.is_empty() {
								crate::design::empty_state(
									ui,
									crate::icons::Icon::Star,
									&crate::i18n::translate("emoji-picker-gif-body-no-gifs-found"),
									&crate::i18n::translate(
										"emoji-picker-gif-body-try-a-different-search-term",
									),
								);
							} else {
								let grid_action = gif_grid(
									ui,
									("favorites", typed),
									gifs,
									state,
									avatars,
									colors,
									demo,
									hovered,
								);
								if grid_action.is_some() {
									action = grid_action;
								}
							}
						}
					}
					GifMode::Waiting => {
						gif_placeholder(ui, "emoji-picker-gif-body-searching-klipy", None);
					}
					GifMode::Remote(query) => {
						let view = state.gifs.view.as_ref().filter(|view| view.query == *query);
						match view {
							Some(view) if view.loading => {
								gif_placeholder(ui, "emoji-picker-gif-body-loading-gifs", None);
							}
							Some(view) if view.error.is_some() => {
								status_row(ui, colors, view.error.unwrap_or_default());
								ui.add_space(8.0);
								if retry_button(ui, state) {
									action = Some(GifAction::Retry(query.clone()));
								}
							}
							Some(view) => {
								let gifs = view
									.page
									.as_ref()
									.map(|page| page.gifs.as_slice())
									.unwrap_or_default();
								if gifs.is_empty() {
									crate::design::empty_state(
										ui,
										crate::icons::Icon::Gif,
										&crate::i18n::translate(
											"emoji-picker-gif-body-no-gifs-found",
										),
										&crate::i18n::translate(if query.is_none() {
											"emoji-picker-gif-body-no-trending-gifs-right-now"
										} else {
											"emoji-picker-gif-body-try-a-different-search-term"
										}),
									);
								} else {
									action = gif_grid(
										ui,
										("results", query.as_deref()),
										gifs,
										state,
										avatars,
										colors,
										demo,
										hovered,
									);
								}
							}
							None => {
								status_row(
									ui,
									colors,
									"emoji-picker-gif-body-gif-search-needs-a-connected-session",
								);
							}
						}
					}
				}
			},
		);
		action
	}
}

const WIDTH: f32 = 424.0;
const HEIGHT: f32 = 476.0;
const TILE_GAP: f32 = 8.0;
const TILE_HEIGHT: f32 = 92.0;

/// Columns of roughly default-size tiles that fit `width`, like Discord; the two-column
/// default is the minimum. The body is inset 16 px per side, so the default column is 192 px.
fn gif_columns(width: f32) -> usize {
	let base = (WIDTH - 32.0 - TILE_GAP) / 2.0;
	(((width + TILE_GAP) / (base + TILE_GAP)).round() as usize).max(2)
}
/// Category tiles shown while trending loads, a typical category count.
const CATEGORY_PLACEHOLDERS: usize = 8;

/// Centered retry control under a failed GIF status row.
fn retry_button(ui: &mut egui::Ui, state: &State) -> bool {
	ui.vertical_centered(|ui| {
		ui.add_enabled(
			state.can_browse_gifs(),
			egui::Button::new(crate::i18n::translate("emoji-picker-gif-body-retry")),
		)
		.clicked()
	})
	.inner
}

fn status_row(ui: &mut egui::Ui, colors: &crate::design::Palette, text: &str) {
	let text = crate::i18n::translate_if_key(text);
	ui.add_space(24.0);
	ui.vertical_centered(|ui| {
		ui.label(egui::RichText::new(text).color(colors.muted));
	});
}

/// Placeholder tiles on the two-column grid that [`gif_grid`] and [`gif_home`] share, `count`
/// of them or the rows that fit the view. Results vary in height, so every placeholder stands
/// at the home tile height. `label` is a locale key.
fn gif_placeholder(ui: &mut egui::Ui, label: &str, count: Option<usize>) {
	let columns = gif_columns(ui.available_width());
	let count = count.unwrap_or_else(|| {
		columns
			* crate::skeleton::fitting_count(
				ui.available_height(),
				TILE_HEIGHT + TILE_GAP,
				TILE_GAP,
			)
	});
	let column = (ui.available_width() - (columns - 1) as f32 * TILE_GAP) / columns as f32;
	crate::skeleton::tiles(
		ui,
		&crate::i18n::translate(label),
		egui::vec2(column, TILE_HEIGHT),
		TILE_GAP,
		count,
	);
}

/// Object-fit cover: the part of the texture that fills `rect` without distortion.
fn cover_uv(texture: [usize; 2], rect: egui::Rect) -> egui::Rect {
	let (tw, th) = (texture[0].max(1) as f32, texture[1].max(1) as f32);
	let scale = (rect.width() / tw).max(rect.height() / th);
	let (vw, vh) = (rect.width() / scale / tw, rect.height() / scale / th);
	egui::Rect::from_min_size(
		egui::pos2((1.0 - vw) / 2.0, (1.0 - vh) / 2.0),
		egui::vec2(vw, vh),
	)
}

pub(crate) fn paint_cover(
	ui: &egui::Ui,
	rect: egui::Rect,
	texture: (egui::TextureId, [usize; 2]),
	radius: u8,
) {
	ui.painter().add(
		egui::epaint::RectShape::filled(rect, radius, egui::Color32::WHITE)
			.with_texture(texture.0, cover_uv(texture.1, rect)),
	);
}

/// One home tile: artwork or a flat tone behind a centered icon and label.
fn tile(
	ui: &mut egui::Ui,
	rect: egui::Rect,
	label: &str,
	icon: Option<crate::icons::Icon>,
	texture: Option<(egui::TextureId, [usize; 2])>,
	tone: usize,
	colors: &crate::design::Palette,
) -> egui::Response {
	let response = ui.interact(
		rect,
		ui.scope_id().with(("gif-tile", label)),
		egui::Sense::click(),
	);
	let lifted = response.hovered() || response.has_focus();
	if ui.is_rect_visible(rect) {
		match texture {
			Some(texture) => {
				paint_cover(ui, rect, texture, 8);
				ui.painter().rect_filled(
					rect,
					8,
					egui::Color32::from_black_alpha(if lifted { 80 } else { 128 }),
				);
			}
			None => {
				// Flat, muted tones stand in for the provider's category artwork.
				let hue = ((tone * 5) % 8) as f32 / 8.0 + 0.55;
				let mut base = egui::ecolor::Hsva::new(hue % 1.0, 0.38, 0.46, 1.0);
				if lifted {
					base.v += 0.08;
				}
				ui.painter().rect_filled(rect, 8, egui::Color32::from(base));
			}
		}
		if lifted {
			ui.painter().rect_stroke(
				rect,
				8,
				egui::Stroke::new(2.0, colors.text_strong),
				egui::StrokeKind::Inside,
			);
		}
		let family = crate::design::semibold_family(ui.ctx());
		let icon_size = if icon.is_some() { 22.0 } else { 0.0 };
		// Long localized labels elide to one line inside the tile.
		let mut job = egui::text::LayoutJob::simple_singleline(
			label.to_owned(),
			egui::FontId::new(15.0, family),
			egui::Color32::WHITE,
		);
		job.wrap = egui::text::TextWrapping::truncate_at_width(
			rect.width() - 24.0 - icon_size - if icon.is_some() { 8.0 } else { 0.0 },
		);
		let galley = ui.painter().layout_job(job);
		let total = galley.size().x + icon_size + if icon.is_some() { 8.0 } else { 0.0 };
		let mut cursor = rect.center().x - total / 2.0;
		if let Some(icon) = icon {
			let icon_rect = egui::Rect::from_center_size(
				egui::pos2(cursor + icon_size / 2.0, rect.center().y),
				egui::Vec2::splat(icon_size),
			);
			crate::icons::paint(ui.painter(), icon, icon_rect, egui::Color32::WHITE);
			cursor += icon_size + 8.0;
		}
		ui.painter().galley(
			egui::pos2(cursor, rect.center().y - galley.size().y / 2.0),
			galley,
			egui::Color32::WHITE,
		);
	}
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
	response
}

/// Home: Favorites and Trending tiles, then one tile per trending category.
/// `Err` carries a retry of the failed trending request.
fn gif_home(
	ui: &mut egui::Ui,
	state: &State,
	avatars: &mut Avatars,
	colors: &crate::design::Palette,
	demo: bool,
) -> Option<Result<GifSection, GifAction>> {
	let trending = state.gifs.view.as_ref().filter(|view| view.query.is_none());
	let page = trending.and_then(|view| view.page.as_ref());
	let categories: &[model::GifCategory] = page.map_or(&[], |page| &page.categories);
	let favorite_art = state
		.gifs
		.favorites
		.iter()
		.find(|gif| model::valid_gif_preview(&gif.preview))
		.and_then(|gif| avatars.gif_texture(ui.ctx(), gif, demo));
	let trending_art = page
		.and_then(|page| page.gifs.first())
		.and_then(|gif| avatars.gif_texture(ui.ctx(), gif, demo));
	let mut chosen = None;
	let mut retry = false;
	let failed = trending
		.filter(|view| !view.loading)
		.and_then(|view| view.error);
	let loading = categories.is_empty() && trending.is_some_and(|view| view.loading);
	// Placeholder tiles stand in for the categories until they arrive.
	let placeholders = if loading { CATEGORY_PLACEHOLDERS } else { 0 };
	let columns = gif_columns(ui.available_width());
	let rows = (2 + categories.len() + placeholders).div_ceil(columns);
	let status_row = failed.is_some();
	let tiles_height = rows as f32 * TILE_HEIGHT + (rows.saturating_sub(1)) as f32 * TILE_GAP;
	let total = tiles_height + 8.0 + if status_row { TILE_GAP + 40.0 } else { 0.0 };
	egui::ScrollArea::vertical()
		.id_salt("gif-home")
		.auto_shrink([false, false])
		.show(ui, |ui| {
			let width = ui.available_width();
			let column = (width - (columns - 1) as f32 * TILE_GAP) / columns as f32;
			// Prefetch artwork one row ahead of the viewport so scrolling stays smooth.
			let load_rect = ui
				.clip_rect()
				.expand2(egui::vec2(0.0, TILE_HEIGHT + TILE_GAP));
			let (area, _) = ui.allocate_exact_size(egui::vec2(width, total), egui::Sense::hover());
			let cell = |index: usize| {
				let (col, row) = (index % columns, index / columns);
				egui::Rect::from_min_size(
					egui::pos2(
						area.left() + col as f32 * (column + TILE_GAP),
						area.top() + row as f32 * (TILE_HEIGHT + TILE_GAP),
					),
					egui::vec2(column, TILE_HEIGHT),
				)
			};
			if tile(
				ui,
				cell(0),
				&crate::i18n::translate("emoji-picker-gif-body-favorites"),
				Some(crate::icons::Icon::StarFill),
				favorite_art,
				0,
				colors,
			)
			.clicked()
			{
				chosen = Some(GifSection::Favorites);
			}
			if tile(
				ui,
				cell(1),
				&crate::i18n::translate("emoji-picker-gif-body-trending-gifs"),
				Some(crate::icons::Icon::Fire),
				trending_art,
				1,
				colors,
			)
			.clicked()
			{
				chosen = Some(GifSection::Trending);
			}
			for (index, category) in categories.iter().enumerate() {
				let rect = cell(index + 2);
				// Overscan tiles warm their artwork without advancing playback.
				let art = category.preview.as_deref().and_then(|preview| {
					if !rect.intersects(load_rect) {
						None
					} else if ui.is_rect_visible(rect) {
						avatars.preview_texture(ui.ctx(), preview, demo)
					} else {
						avatars.warm_preview(preview, demo);
						None
					}
				});
				if tile(ui, rect, &category.name, None, art, index + 2, colors).clicked() {
					chosen = Some(GifSection::Category(category.name.clone()));
				}
			}
			if let Some(error) = failed {
				let below = egui::Rect::from_min_size(
					egui::pos2(area.left(), area.top() + tiles_height + TILE_GAP),
					egui::vec2(width, 40.0),
				);
				ui.scope_builder(
					egui::UiBuilder::new()
						.max_rect(below)
						.layout(egui::Layout::left_to_right(egui::Align::Center)),
					|ui| {
						ui.spacing_mut().item_spacing.x = 8.0;
						ui.add(
							egui::Label::new(
								egui::RichText::new(crate::i18n::translate_if_key(error))
									.color(colors.muted),
							)
							.truncate(),
						);
						retry = ui
							.add_enabled(
								state.can_browse_gifs(),
								egui::Button::new(crate::i18n::translate(
									"emoji-picker-gif-body-retry",
								)),
							)
							.clicked();
					},
				);
			}
			if loading {
				// Placeholder tiles sit in the same cells the loaded categories will use.
				let fill = crate::skeleton::fill(ui);
				let mut span = egui::Rect::NOTHING;
				for index in 2..2 + placeholders {
					let rect = cell(index);
					span = span.union(rect);
					if ui.is_rect_visible(rect) {
						ui.painter().rect_filled(rect, 8, fill);
					}
				}
				let label =
					crate::i18n::translate("emoji-picker-gif-home-loading-trending-categories");
				ui.interact(
					span,
					ui.scope_id().with("gif-home-loading"),
					egui::Sense::hover(),
				)
				.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, false, label.clone()));
			}
		});
	if retry {
		return Some(Err(GifAction::Retry(None)));
	}
	chosen.map(Ok)
}

/// Masonry of static previews, one column per `gif_columns`; the star toggles a favorite, a click sends.
#[allow(clippy::too_many_arguments)]
fn gif_grid(
	ui: &mut egui::Ui,
	salt: impl std::hash::Hash + std::fmt::Debug,
	gifs: &[model::Gif],
	state: &State,
	avatars: &mut Avatars,
	colors: &crate::design::Palette,
	demo: bool,
	hovered: &mut Option<String>,
) -> Option<GifAction> {
	let mut action = None;
	egui::ScrollArea::vertical()
		.id_salt(("gif-grid", salt))
		.auto_shrink([false, false])
		.show(ui, |ui| {
			let width = ui.available_width();
			let columns = gif_columns(width);
			let column = (width - (columns - 1) as f32 * TILE_GAP) / columns as f32;
			// Prefetch artwork one row ahead of the viewport so scrolling stays smooth.
			let load_rect = ui.clip_rect().expand2(egui::vec2(0.0, 320.0));
			let mut heights = vec![0.0f32; columns];
			let mut placed = Vec::with_capacity(gifs.len());
			for gif in gifs {
				let height =
					(column * gif.height as f32 / gif.width.max(1) as f32).clamp(64.0, 320.0);
				let col = heights
					.iter()
					.enumerate()
					.min_by(|(_, a), (_, b)| a.total_cmp(b))
					.map_or(0, |(index, _)| index);
				placed.push((col, heights[col], height));
				heights[col] += height + TILE_GAP;
			}
			let total = heights.iter().copied().fold(1.0f32, f32::max);
			let (area, _) = ui.allocate_exact_size(egui::vec2(width, total), egui::Sense::hover());
			for (gif, (col, y, height)) in gifs.iter().zip(placed) {
				let rect = egui::Rect::from_min_size(
					egui::pos2(
						area.left() + col as f32 * (column + TILE_GAP),
						area.top() + y,
					),
					egui::vec2(column, height),
				);
				if !rect.intersects(load_rect) {
					continue;
				}
				// Overscan tiles load ahead without playing until they scroll into view.
				if !ui.is_rect_visible(rect) {
					avatars.warm_gif(ui.ctx(), gif, demo);
					continue;
				}
				let id = ui.scope_id().with(("gif", &gif.url));
				let response = ui.interact(rect, id, egui::Sense::click());
				let star_rect = egui::Rect::from_min_size(
					egui::pos2(rect.right() - 32.0, rect.top() + 6.0),
					egui::Vec2::splat(26.0),
				);
				let favorite = state.is_gif_favorite(gif);
				let can_favorite = state.gifs.sync_pending.is_none();
				// Keep the star's hit target registered when it takes hover from the tile.
				let star = ui.interact(
					star_rect,
					id.with("star"),
					if can_favorite {
						egui::Sense::click()
					} else {
						egui::Sense::hover()
					},
				);
				let lifted = response.hovered()
					|| star.hovered()
					|| response.has_focus()
					|| star.has_focus();
				match avatars.gif_texture(ui.ctx(), gif, demo) {
					Some(texture) => paint_cover(ui, rect, texture, 8),
					// Clips and Discord-hosted favorites keep the tile placeholder until painted.
					None if !model::valid_gif_preview(&gif.preview)
						&& avatars.paint_gif_media(ui, gif, rect, demo) => {}
					None => {
						ui.painter().rect_filled(rect, 8, colors.raised);
						crate::icons::paint(
							ui.painter(),
							crate::icons::Icon::Gif,
							egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(22.0)),
							colors.muted,
						);
					}
				}
				if lifted {
					ui.painter().rect_stroke(
						rect,
						8,
						egui::Stroke::new(2.0, colors.text_strong),
						egui::StrokeKind::Inside,
					);
					*hovered = Some(if gif.title.is_empty() {
						"GIF".to_owned()
					} else {
						gif.title.clone()
					});
				}
				if lifted || favorite {
					let hot = star.hovered() || star.has_focus();
					ui.painter().rect_filled(
						star_rect,
						6,
						egui::Color32::from_black_alpha(if hot { 210 } else { 160 }),
					);
					let (icon, color) = if favorite {
						(crate::icons::Icon::StarFill, colors.warning)
					} else {
						(crate::icons::Icon::Star, egui::Color32::WHITE)
					};
					crate::icons::paint(ui.painter(), icon, star_rect.shrink(5.0), color);
				}
				star.widget_info(|| {
					egui::WidgetInfo::selected(
						egui::Role::CheckBox,
						can_favorite,
						favorite,
						crate::i18n::translate("emoji-picker-gif-grid-favorite"),
					)
				});
				let label = if gif.title.is_empty() {
					crate::i18n::translate("emoji-picker-gif-grid-send-gif")
				} else {
					format!(
						"{}: {}",
						crate::i18n::translate("emoji-picker-gif-grid-send-gif"),
						gif.title
					)
				};
				response
					.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
				if star.clicked() {
					action = Some(GifAction::Toggle(gif.clone()));
				} else if response.clicked()
					&& !(response.clicked_by(egui::PointerButton::Primary)
						&& star.contains_pointer())
				{
					action = Some(GifAction::Send(gif.url.clone()));
				}
			}
		});
	action
}

/// `:short_code:` for every bundled emoji, in `standard()` order, built once for autocomplete.
pub(crate) fn shortcodes() -> &'static [String] {
	static CODES: OnceLock<Vec<String>> = OnceLock::new();
	CODES.get_or_init(|| {
		discord_names()
			.iter()
			.map(|(_, primary, _)| format!(":{primary}:"))
			.collect()
	})
}

fn paint_emoji(
	ui: &mut egui::Ui,
	rect: egui::Rect,
	image: Option<&egui::Image<'static>>,
	text: &str,
) {
	if let Some(image) = image {
		image.paint_at(ui, rect);
	} else {
		ui.painter().text(
			rect.center(),
			egui::Align2::CENTER_CENTER,
			text,
			egui::FontId::proportional((rect.height() * 0.7).max(10.0)),
			ui.visuals().text_color(),
		);
	}
}

/// One grid cell: hover highlight plus the emoji image (or its name when no image exists).
fn cell(
	ui: &mut egui::Ui,
	image: Option<egui::Image<'static>>,
	name: &str,
	enabled: bool,
	colors: &crate::design::Palette,
) -> egui::Response {
	let (rect, response) = ui.allocate_exact_size(
		egui::Vec2::splat(CELL),
		if enabled {
			egui::Sense::click()
		} else {
			egui::Sense::hover()
		},
	);
	if ui.is_rect_visible(rect) {
		if response.hovered() || response.has_focus() {
			ui.painter().rect_filled(rect, 6, colors.hover);
		}
		let inner = rect.shrink(4.0);
		match image {
			Some(image) => {
				let image = if enabled {
					image
				} else {
					image.tint(egui::Color32::from_white_alpha(96))
				};
				image.paint_at(ui, inner);
			}
			None => {
				let short: String = name.chars().take(3).collect();
				ui.painter().text(
					rect.center(),
					egui::Align2::CENTER_CENTER,
					short,
					egui::FontId::proportional(11.0),
					colors.muted,
				);
			}
		}
	}
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
	response
}

fn hex_nibble(byte: u8) -> Option<u8> {
	match byte {
		b'0'..=b'9' => Some(byte - b'0'),
		b'a'..=b'f' => Some(byte - b'a' + 10),
		b'A'..=b'F' => Some(byte - b'A' + 10),
		_ => None,
	}
}

fn percent_decode_lossy(input: &str) -> std::borrow::Cow<'_, str> {
	if !input.contains('%') {
		return input.into();
	}
	let bytes = input.as_bytes();
	let mut out = Vec::with_capacity(bytes.len());
	let mut i = 0;
	while i < bytes.len() {
		if bytes[i] == b'%'
			&& i + 2 < bytes.len()
			&& let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
		{
			out.push((hi << 4) | lo);
			i += 3;
		} else {
			out.push(bytes[i]);
			i += 1;
		}
	}
	String::from_utf8_lossy(&out).into_owned().into()
}

fn strip_media_extension(segment: &str) -> &str {
	const EXTENSIONS: [&str; 10] = [
		"gif", "webp", "mp4", "webm", "png", "jpg", "jpeg", "apng", "avif", "mov",
	];
	let Some((stem, ext)) = segment.rsplit_once('.') else {
		return segment;
	};
	if !stem.is_empty()
		&& EXTENSIONS
			.iter()
			.any(|known| ext.eq_ignore_ascii_case(known))
	{
		stem
	} else {
		segment
	}
}

/// Descriptive last path segment (slug or filename stem) of a GIF URL, excluding scheme,
/// hostname, query parameters and common media extensions so synced favorites without a
/// title remain searchable without matching hosts or signed query tokens.
fn gif_url_slug(url: &str) -> Option<String> {
	let without_query = url.split(['?', '#']).next()?;
	let path = if let Some((_, rest)) = without_query.split_once("://") {
		let (_, path) = rest.split_once('/')?;
		path
	} else {
		without_query
	};
	let segment = path.rsplit('/').find(|part| !part.is_empty())?;
	// Decode first: an encoded dot (`party%2Egif`) must still lose its media extension.
	let decoded = percent_decode_lossy(segment);
	let lower = strip_media_extension(&decoded).to_lowercase();
	(!lower.is_empty()).then_some(lower)
}

fn gif_matches_favorite_query(gif: &model::Gif, terms: &[String]) -> bool {
	let title = gif.title.to_lowercase();
	let url_slug = gif_url_slug(&gif.url);
	let preview_slug = (gif.preview != gif.url)
		.then(|| gif_url_slug(&gif.preview))
		.flatten();
	terms.iter().all(|term| {
		title.contains(term.as_str())
			|| url_slug
				.as_deref()
				.is_some_and(|slug| slug.contains(term.as_str()))
			|| preview_slug
				.as_deref()
				.is_some_and(|slug| slug.contains(term.as_str()))
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn gif_favorites_first_only_changes_a_fresh_gif_browse() {
		for (tab, enabled, section, query, expected) in [
			(Tab::Gifs, false, GifSection::Home, "", GifSection::Home),
			(Tab::Gifs, true, GifSection::Home, "", GifSection::Favorites),
			(
				Tab::Gifs,
				true,
				GifSection::Trending,
				"",
				GifSection::Trending,
			),
			(Tab::Gifs, true, GifSection::Home, "cats", GifSection::Home),
			(Tab::Emoji, true, GifSection::Home, "", GifSection::Home),
		] {
			let mut picker = Picker {
				gif_section: section,
				gif_query: query.into(),
				..Default::default()
			};
			picker.open_tab(tab, enabled);
			assert!(picker.open && picker.focus && picker.tab == tab);
			assert!(picker.gif_section == expected);
			assert_eq!(picker.gif_query, query);
		}
	}

	#[test]
	fn gif_favorites_search_filters_locally_by_title_and_url_slug_without_remote_requests() {
		// An encoded dot still drops the media extension, so "gif" does not match every URL.
		assert_eq!(
			gif_url_slug("https://media.example/party%2Egif?x=1").as_deref(),
			Some("party")
		);
		let ctx = egui::Context::default();
		crate::emoji::install(&ctx).unwrap();
		let mut state = test_support::demo_state();
		let channel = state.selected.unwrap();
		let titled = model::Gif {
			id: "titled".into(),
			title: "Happy dance".into(),
			url: "https://tenor.com/view/synthetic-3-gif-1003".into(),
			preview: "https://media.tenor.com/synthetic/3/tenor.png".into(),
			width: 320,
			height: 240,
		};
		let synced = model::Gif {
			id: "synced".into(),
			title: String::new(),
			url: "https://cdn.discordapp.com/attachments/111/222/party%20parrot.gif?ex=deadbeef&hm=happy"
				.into(),
			preview: "https://media.discordapp.net/attachments/111/222/party%20parrot.gif?hm=happy"
				.into(),
			width: 300,
			height: 300,
		};
		state.restore_gif_favorites(vec![titled.clone(), synced.clone()]);
		// Match helper checks title and URL filename stem while ignoring host, path prefix,
		// media extension and signed query tokens.
		let matches = |gif: &model::Gif, query: &str| {
			let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
			gif_matches_favorite_query(gif, &terms)
		};
		assert!(matches(&titled, "happy dance"));
		assert!(!matches(&synced, "happy"));
		assert!(matches(&synced, "party parrot"));
		assert!(!matches(&synced, "discordapp"));
		assert!(!matches(&synced, "attachments"));
		assert!(!matches(&synced, "gif"));
		// Typing inside Favorites filters the displayed grid locally with zero remote requests.
		ctx.enable_accesskit();
		let mut picker = Picker {
			open: true,
			focus: true,
			channel: Some(channel),
			generation: state.generation,
			tab: Tab::Gifs,
			gif_section: GifSection::Favorites,
			..Picker::default()
		};
		let mut avatars = Avatars::default();
		let mut commands = Vec::new();
		let mut run = |picker: &mut Picker,
		               state: &mut State,
		               commands: &mut Vec<Command>,
		               time: f64,
		               events| {
			let output = ctx.run_ui(
				egui::RawInput {
					time: Some(time),
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 700.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					picker.show(ui, state, channel, &mut avatars, commands);
				},
			);
			let labels: Vec<String> = output
				.platform_output
				.accesskit_update
				.as_ref()
				.map(|update| {
					update
						.nodes
						.iter()
						.filter_map(|(_, node)| node.label().map(str::to_owned))
						.collect()
				})
				.unwrap_or_default();
			let mut texts = Vec::new();
			fn collect_texts(shape: &egui::Shape, out: &mut Vec<String>) {
				match shape {
					egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
					egui::Shape::Vec(shapes) => {
						for child in shapes {
							collect_texts(child, out);
						}
					}
					_ => {}
				}
			}
			for clipped in &output.shapes {
				collect_texts(&clipped.shape, &mut texts);
			}
			output.drop_without_applying_deltas();
			(labels, texts)
		};
		let favorite_label = crate::i18n::translate("emoji-picker-gif-grid-favorite");
		let send_gif_label = crate::i18n::translate("emoji-picker-gif-grid-send-gif");
		let empty_heading = crate::i18n::translate("emoji-picker-gif-body-no-gifs-found");
		run(&mut picker, &mut state, &mut commands, 0.0, vec![]);
		let (initial_labels, _) = run(&mut picker, &mut state, &mut commands, 0.05, vec![]);
		assert_eq!(
			initial_labels
				.iter()
				.filter(|label| label.as_str() == favorite_label)
				.count(),
			2
		);
		assert!(
			initial_labels
				.iter()
				.any(|label| label.contains("Happy dance"))
		);
		run(
			&mut picker,
			&mut state,
			&mut commands,
			0.1,
			vec![egui::Event::Text("parrot".into())],
		);
		// Past the remote debounce window, Favorites shows only the matching GIF and emits no `Command::Gifs`.
		let (filtered_labels, filtered_texts) =
			run(&mut picker, &mut state, &mut commands, 1.0, vec![]);
		assert_eq!(picker.gif_query, "parrot");
		assert_eq!(picker.gif_section, GifSection::Favorites);
		assert_eq!(
			filtered_labels
				.iter()
				.filter(|label| label.as_str() == favorite_label)
				.count(),
			1
		);
		assert!(filtered_labels.iter().any(|label| label == &send_gif_label));
		assert!(
			!filtered_labels
				.iter()
				.any(|label| label.contains("Happy dance"))
		);
		assert!(!filtered_texts.iter().any(|text| text == &empty_heading));
		assert!(
			!commands
				.iter()
				.any(|command| matches!(command, Command::Gifs { .. })),
			"searching Favorites must not trigger a remote KLIPY search"
		);
		// Non-matching query renders the no-results state without emitting remote requests.
		picker.gif_query = "no-such-favorite-xyz".into();
		let (empty_labels, empty_texts) = run(&mut picker, &mut state, &mut commands, 2.0, vec![]);
		assert_eq!(
			empty_labels
				.iter()
				.filter(|label| label.as_str() == favorite_label)
				.count(),
			0
		);
		assert!(empty_texts.iter().any(|text| text == &empty_heading));
		assert!(
			!commands
				.iter()
				.any(|command| matches!(command, Command::Gifs { .. }))
		);
	}

	#[test]
	fn gif_favorite_star_stays_hovered_and_clicks_without_sending() {
		let ctx = egui::Context::default();
		ctx.enable_accesskit();
		let state = test_support::demo_state();
		let mut avatars = Avatars::default();
		let gif = model::Gif {
			id: "hover-result".into(),
			title: "GIF result".into(),
			url: "https://tenor.com/view/hover-result".into(),
			preview: String::new(),
			width: 300,
			height: 200,
		};
		let favorite_label = crate::i18n::translate("emoji-picker-gif-grid-favorite");
		let mut frame = |events| {
			let mut hovered = None;
			let mut action = None;
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(400.0, 300.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					let colors = crate::design::palette(ui);
					action = gif_grid(
						ui,
						"search-results",
						std::slice::from_ref(&gif),
						&state,
						&mut avatars,
						&colors,
						true,
						&mut hovered,
					);
				},
			);
			let accessible_star = output
				.platform_output
				.accesskit_update
				.as_ref()
				.is_some_and(|update| {
					update.nodes.iter().any(|(_, node)| {
						node.label() == Some(favorite_label.as_str())
							&& node.role() == egui::Role::CheckBox
							&& node.toggled() == Some(egui::accesskit::Toggled::False)
							&& node.supports_action(egui::accesskit::Action::Click)
					})
				});
			output.drop_without_applying_deltas();
			(hovered, action, accessible_star)
		};

		// The first result occupies the upper-left column of the 400-point grid.
		let tile = egui::pos2(98.0, 65.0);
		let star = egui::pos2(177.0, 19.0);
		let (hovered, _, accessible_star) = frame(vec![]);
		assert!(hovered.is_none());
		assert!(
			accessible_star,
			"the star needs accessible metadata before hover"
		);
		let (hovered, _, _) = frame(vec![egui::Event::PointerMoved(tile)]);
		assert_eq!(hovered.as_deref(), Some(gif.title.as_str()));
		frame(vec![egui::Event::PointerMoved(star)]);
		for _ in 0..4 {
			let (hovered, action, _) = frame(vec![]);
			assert_eq!(hovered.as_deref(), Some(gif.title.as_str()));
			assert!(action.is_none());
		}
		let click = |pos, pressed| egui::Event::PointerButton {
			pos,
			button: egui::PointerButton::Primary,
			pressed,
			modifiers: egui::Modifiers::NONE,
		};
		frame(vec![click(star, true)]);
		assert!(
			matches!(frame(vec![click(star, false)]).1, Some(GifAction::Toggle(selected)) if selected.url == gif.url)
		);
		frame(vec![egui::Event::PointerMoved(tile)]);
		frame(vec![click(tile, true)]);
		assert!(
			matches!(frame(vec![click(tile, false)]).1, Some(GifAction::Send(url)) if url == gif.url)
		);
	}

	#[test]
	fn picker_left_edge_drag_widens_the_popout_and_adds_gif_columns() {
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
		let channel = state.selected.unwrap();
		let favorites: Vec<_> = (0..8)
			.map(|index| model::Gif {
				id: format!("resize-{index}"),
				title: String::new(),
				url: format!("https://tenor.com/view/resize-{index}"),
				preview: format!(
					"https://media.discordapp.net/attachments/111/222/resize-{index}.gif"
				),
				width: 300,
				height: 200,
			})
			.collect();
		state.restore_gif_favorites(favorites);
		let mut picker = Picker {
			open: true,
			focus: true,
			channel: Some(channel),
			generation: state.generation,
			tab: Tab::Gifs,
			gif_section: GifSection::Favorites,
			..Picker::default()
		};
		let mut avatars = Avatars::default();
		let mut commands = Vec::new();
		let mut time = 0.0;
		let mut frame = |picker: &mut Picker, events| {
			let mut fill = egui::Color32::TRANSPARENT;
			time += 0.5;
			let output = ctx.run_ui(
				egui::RawInput {
					time: Some(time),
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(1200.0, 800.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					fill = crate::design::palette(ui).raised;
					picker.show(ui, &mut state, channel, &mut avatars, &mut commands);
				},
			);
			// Placeholder tiles paint as raised rounded rects; their left edges are the columns.
			let mut columns = Vec::new();
			fn tile_lefts(shape: &egui::Shape, fill: egui::Color32, out: &mut Vec<f32>) {
				match shape {
					egui::Shape::Rect(rect)
						if rect.fill == fill
							&& rect.rect.width() > 50.0
							&& rect.rect.height() >= 64.0 =>
					{
						out.push(rect.rect.left());
					}
					egui::Shape::Vec(shapes) => {
						for shape in shapes {
							tile_lefts(shape, fill, out);
						}
					}
					_ => {}
				}
			}
			for clipped in &output.shapes {
				tile_lefts(&clipped.shape, fill, &mut columns);
			}
			let cursor = output.platform_output.cursor_icon;
			output.drop_without_applying_deltas();
			columns.sort_by(f32::total_cmp);
			columns.dedup_by(|a, b| (*a - *b).abs() < 1.0);
			(columns.len(), cursor)
		};
		let drag = |from: egui::Pos2, moves: &[egui::Pos2]| {
			// Move onto the grip before pressing, like a real pointer: the press frame
			// must carry no travel delta from the previous drag's release position.
			let mut frames = vec![
				vec![egui::Event::PointerMoved(from)],
				vec![egui::Event::PointerButton {
					pos: from,
					button: egui::PointerButton::Primary,
					pressed: true,
					modifiers: egui::Modifiers::NONE,
				}],
			];
			for &to in moves {
				frames.push(vec![egui::Event::PointerMoved(to)]);
			}
			frames.push(vec![egui::Event::PointerButton {
				pos: *moves.last().unwrap(),
				button: egui::PointerButton::Primary,
				pressed: false,
				modifiers: egui::Modifiers::NONE,
			}]);
			frames
		};
		// The popout clamps to the viewport corner; its left edge sits at x = 8.
		let grip = egui::pos2(12.0, 200.0);
		frame(&mut picker, vec![]);
		let default_cols = frame(&mut picker, vec![]).0;
		assert_eq!(default_cols, 2, "the default is the two-column minimum");
		// Arriving from elsewhere and pressing in the same frame must not count
		// the approach as drag travel.
		frame(
			&mut picker,
			vec![egui::Event::PointerMoved(egui::pos2(112.0, 200.0))],
		);
		frame(
			&mut picker,
			vec![
				egui::Event::PointerMoved(grip),
				egui::Event::PointerButton {
					pos: grip,
					button: egui::PointerButton::Primary,
					pressed: true,
					modifiers: egui::Modifiers::NONE,
				},
			],
		);
		assert_eq!(picker.width, 424, "the approach is not drag travel");
		frame(
			&mut picker,
			vec![egui::Event::PointerMoved(egui::pos2(-188.0, 200.0))],
		);
		assert_eq!(picker.width, 624, "travel after the press still resizes");
		frame(&mut picker, vec![egui::Event::PointerMoved(grip)]);
		assert_eq!(
			picker.width, 424,
			"returning to the press origin restores it"
		);
		frame(
			&mut picker,
			vec![egui::Event::PointerButton {
				pos: grip,
				button: egui::PointerButton::Primary,
				pressed: false,
				modifiers: egui::Modifiers::NONE,
			}],
		);
		// Hovering the grip advertises the resize cursor.
		let (_, cursor) = frame(&mut picker, vec![egui::Event::PointerMoved(grip)]);
		assert_eq!(cursor, egui::CursorIcon::ResizeHorizontal);
		// A move and the release in the same frame still applies the final move.
		for events in [
			vec![egui::Event::PointerMoved(grip)],
			vec![egui::Event::PointerButton {
				pos: grip,
				button: egui::PointerButton::Primary,
				pressed: true,
				modifiers: egui::Modifiers::NONE,
			}],
		] {
			frame(&mut picker, events);
		}
		frame(
			&mut picker,
			vec![
				egui::Event::PointerMoved(egui::pos2(-188.0, 200.0)),
				egui::Event::PointerButton {
					pos: egui::pos2(-188.0, 200.0),
					button: egui::PointerButton::Primary,
					pressed: false,
					modifiers: egui::Modifiers::NONE,
				},
			],
		);
		assert_eq!(picker.width, 624, "the release frame applies the last move");
		for events in drag(grip, &[egui::pos2(1000.0, 200.0)]) {
			frame(&mut picker, events);
		}
		assert_eq!(picker.width, 424);
		// Travel in the press frame counts from the press, not from the frame's last position.
		for events in [
			vec![egui::Event::PointerMoved(grip)],
			vec![
				egui::Event::PointerButton {
					pos: grip,
					button: egui::PointerButton::Primary,
					pressed: true,
					modifiers: egui::Modifiers::NONE,
				},
				egui::Event::PointerMoved(egui::pos2(10.0, 200.0)),
			],
			vec![egui::Event::PointerMoved(egui::pos2(-188.0, 200.0))],
			vec![egui::Event::PointerButton {
				pos: egui::pos2(-188.0, 200.0),
				button: egui::PointerButton::Primary,
				pressed: false,
				modifiers: egui::Modifiers::NONE,
			}],
		] {
			frame(&mut picker, events);
		}
		assert_eq!(picker.width, 624, "the press frame's own travel is kept");
		for events in drag(grip, &[egui::pos2(1000.0, 200.0)]) {
			frame(&mut picker, events);
		}
		// Movement after the release in the stop frame is not drag travel.
		for events in [
			vec![egui::Event::PointerMoved(grip)],
			vec![egui::Event::PointerButton {
				pos: grip,
				button: egui::PointerButton::Primary,
				pressed: true,
				modifiers: egui::Modifiers::NONE,
			}],
			vec![egui::Event::PointerMoved(egui::pos2(-188.0, 200.0))],
			vec![
				egui::Event::PointerButton {
					pos: egui::pos2(-188.0, 200.0),
					button: egui::PointerButton::Primary,
					pressed: false,
					modifiers: egui::Modifiers::NONE,
				},
				egui::Event::PointerMoved(egui::pos2(-88.0, 200.0)),
			],
		] {
			frame(&mut picker, events);
		}
		assert_eq!(
			picker.width, 624,
			"a move after the release keeps the width"
		);
		for events in drag(grip, &[egui::pos2(1000.0, 200.0)]) {
			frame(&mut picker, events);
		}
		// A press on the grip that moves off the picker in the same frame is not an outside click.
		for events in [
			vec![egui::Event::PointerMoved(grip)],
			vec![
				egui::Event::PointerButton {
					pos: grip,
					button: egui::PointerButton::Primary,
					pressed: true,
					modifiers: egui::Modifiers::NONE,
				},
				egui::Event::PointerMoved(egui::pos2(-88.0, 200.0)),
			],
			vec![egui::Event::PointerButton {
				pos: egui::pos2(-88.0, 200.0),
				button: egui::PointerButton::Primary,
				pressed: false,
				modifiers: egui::Modifiers::NONE,
			}],
		] {
			frame(&mut picker, events);
		}
		assert!(
			picker.open,
			"a grip press that moves off it closed the picker"
		);
		for events in drag(grip, &[egui::pos2(1000.0, 200.0)]) {
			frame(&mut picker, events);
		}
		// Two move frames: the width must follow the pointer across the whole drag.
		for events in drag(
			grip,
			&[egui::pos2(-100.0, 200.0), egui::pos2(-188.0, 200.0)],
		) {
			frame(&mut picker, events);
		}
		assert_eq!(picker.width, 624);
		let mid_cols = frame(&mut picker, vec![]).0;
		assert!(mid_cols > default_cols, "widening adds columns");
		// A drag from 624 past the top bound and back to its press origin must
		// restore 624, not undershoot by the overshoot, and must still clamp.
		for events in [
			vec![egui::Event::PointerMoved(grip)],
			vec![egui::Event::PointerButton {
				pos: grip,
				button: egui::PointerButton::Primary,
				pressed: true,
				modifiers: egui::Modifiers::NONE,
			}],
			vec![egui::Event::PointerMoved(egui::pos2(-2000.0, 200.0))],
		] {
			frame(&mut picker, events);
		}
		assert_eq!(
			picker.width, 1184,
			"the drag clamps to the viewport content width, not a fixed cap"
		);
		frame(&mut picker, vec![egui::Event::PointerMoved(grip)]);
		assert_eq!(
			picker.width, 624,
			"returning to the press origin restores the press width"
		);
		for events in [
			vec![egui::Event::PointerMoved(egui::pos2(-2000.0, 200.0))],
			vec![egui::Event::PointerButton {
				pos: egui::pos2(-2000.0, 200.0),
				button: egui::PointerButton::Primary,
				pressed: false,
				modifiers: egui::Modifiers::NONE,
			}],
		] {
			frame(&mut picker, events);
		}
		assert_eq!(picker.width, 1184);
		let wide_cols = frame(&mut picker, vec![]).0;
		assert!(wide_cols > mid_cols, "a wider popout adds more columns");
		for events in drag(grip, &[egui::pos2(600.0, 200.0)]) {
			frame(&mut picker, events);
		}
		assert_eq!(picker.width, 596);
		let back_cols = frame(&mut picker, vec![]).0;
		assert!(back_cols < wide_cols && back_cols > default_cols);
		for events in drag(grip, &[egui::pos2(1000.0, 200.0)]) {
			frame(&mut picker, events);
		}
		assert_eq!(
			picker.width, 424,
			"the popout never shrinks below its two-column default"
		);
		assert_eq!(frame(&mut picker, vec![]).0, default_cols);
		// A press on the grip without movement must not overwrite a saved width
		// that the viewport clamps.
		picker.width = 3000;
		frame(&mut picker, vec![]);
		assert_eq!(picker.width, 3000);
		let edge = grip;
		for events in [
			vec![egui::Event::PointerMoved(edge)],
			vec![egui::Event::PointerButton {
				pos: edge,
				button: egui::PointerButton::Primary,
				pressed: true,
				modifiers: egui::Modifiers::NONE,
			}],
			vec![egui::Event::PointerButton {
				pos: edge,
				button: egui::PointerButton::Primary,
				pressed: false,
				modifiers: egui::Modifiers::NONE,
			}],
		] {
			frame(&mut picker, events);
		}
		assert_eq!(
			picker.width, 3000,
			"a motionless press keeps the saved width"
		);
		for events in [
			vec![egui::Event::PointerButton {
				pos: edge,
				button: egui::PointerButton::Primary,
				pressed: true,
				modifiers: egui::Modifiers::NONE,
			}],
			vec![egui::Event::PointerMoved(egui::pos2(-100.0, 200.0))],
			vec![egui::Event::PointerButton {
				pos: egui::pos2(-100.0, 200.0),
				button: egui::PointerButton::Primary,
				pressed: false,
				modifiers: egui::Modifiers::NONE,
			}],
		] {
			frame(&mut picker, events);
		}
		assert_eq!(picker.width, 1184, "movement writes the displayed width");
		picker.width = 424;
		frame(&mut picker, vec![]);
		// Reaction popouts stay compact: the same drag hits no handle.
		picker.reaction = Some((
			Target::React(model::Id(500)),
			egui::Rect::NOTHING,
			egui::Id::NULL,
		));
		picker.tab = Tab::Emoji;
		for events in drag(grip, &[egui::pos2(-188.0, 200.0)]) {
			frame(&mut picker, events);
		}
		assert_eq!(picker.width, 424);
		// Normal anchoring (right edge on the trigger, not clamped to the viewport):
		// the grip still advertises the resize cursor at the popout's left edge.
		picker.reaction = None;
		picker.tab = Tab::Gifs;
		let mut anchored = |events| {
			time += 0.5;
			let mut sidebar = egui::Color32::TRANSPARENT;
			let output = ctx.run_ui(
				egui::RawInput {
					time: Some(time),
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(1200.0, 800.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					sidebar = crate::design::palette(ui).sidebar;
					ui.allocate_exact_size(egui::vec2(760.0, 28.0), egui::Sense::hover());
					picker.show(ui, &mut state, channel, &mut avatars, &mut commands);
				},
			);
			let cursor = output.platform_output.cursor_icon;
			let mut left = f32::NAN;
			fn frame_left(shape: &egui::Shape, fill: egui::Color32, out: &mut f32) {
				match shape {
					egui::Shape::Rect(rect) if rect.fill == fill && rect.rect.width() > 400.0 => {
						*out = rect.rect.left();
					}
					egui::Shape::Vec(shapes) => {
						for shape in shapes {
							frame_left(shape, fill, out);
						}
					}
					_ => {}
				}
			}
			for clipped in &output.shapes {
				frame_left(&clipped.shape, sidebar, &mut left);
			}
			output.drop_without_applying_deltas();
			(cursor, left)
		};
		let (_, left) = anchored(vec![]);
		let cursor = anchored(vec![egui::Event::PointerMoved(egui::pos2(
			left + 4.0,
			200.0,
		))])
		.0;
		assert_eq!(cursor, egui::CursorIcon::ResizeHorizontal);
	}

	#[test]
	fn gif_favorite_loading_is_single_flight_and_video_placeholders_never_request_media() {
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
		let channel = state.selected.unwrap();
		let video = model::Gif {
			id: "discord-video".into(),
			title: "Synthetic video favorite".into(),
			url: "https://tenor.com/view/synthetic-video".into(),
			preview: "https://media.tenor.com/synthetic/video.mp4".into(),
			width: 300,
			height: 200,
		};
		state.restore_gif_favorites(vec![video.clone()]);
		let mut picker = Picker {
			open: true,
			channel: Some(channel),
			generation: state.generation,
			tab: Tab::Gifs,
			gif_section: GifSection::Favorites,
			..Default::default()
		};
		let mut avatars = Avatars::default();
		let mut commands = Vec::new();
		for _ in 0..3 {
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(800.0, 800.0),
					)),
					..Default::default()
				},
				|ui| {
					picker.show(ui, &mut state, channel, &mut avatars, &mut commands);
				},
			)
			.drop_without_applying_deltas();
		}
		assert!(matches!(
			&commands[..],
			[Command::GifFavorites { change: None, .. }]
		));
		assert!(avatars.take_requests().is_empty());
		assert!(!state.toggle_gif_favorite(&video));
		assert!(state.is_gif_favorite(&video));
		assert!(avatars.gif_texture(&ctx, &video, false).is_none());
		assert!(avatars.take_requests().is_empty());
	}

	#[test]
	fn custom_match_cache_tracks_catalog_scope_and_reuses_unchanged_results() {
		use client_core::{Envelope, Event};
		fn apply(state: &mut State, event: Event) {
			state.apply(Envelope {
				generation: state.generation,
				event,
			});
		}
		let mut state = test_support::demo_state();
		let guild = state.guilds[0].id;
		let mut cache = CustomMatches::default();
		assert!(cache.update(&state, Some(guild), ""));
		assert_eq!(cache.len(), state.guilds[0].emojis.as_ref().unwrap().len());
		let allocation = cache.entries.as_ptr();
		assert!(!cache.update(&state, Some(guild), ""));
		assert_eq!(cache.entries.as_ptr(), allocation);
		let channel = state.selected.unwrap();
		for id in 1_000_000..1_000_010 {
			apply(
				&mut state,
				Event::Message(test_support::message(id, channel)),
			);
			assert!(!cache.update(&state, Some(guild), ""));
			assert_eq!(cache.entries.as_ptr(), allocation);
		}
		// Direct fixture/local mutations still invalidate the domain caches.
		state.revision += 1;
		assert!(cache.update(&state, Some(guild), ""));
		assert!(cache.update(&state, None, ""));
		assert_eq!(cache.len(), 0);
		assert!(cache.update(&state, None, "  NEEDLE  "));
		assert_eq!(cache.len(), 0);
		apply(
			&mut state,
			Event::GuildChanged(model::GuildPatch {
				banner: model::Patch::Absent,
				default_message_notifications: model::Patch::Absent,
				id: guild,
				name: model::Patch::Value("Needle server".into()),
				icon: model::Patch::Absent,
			}),
		);
		assert!(cache.update(&state, None, "  NEEDLE  "));
		assert!(
			cache.len() > 0,
			"renaming a guild must invalidate cached misses"
		);
		let mut emoji = state.guilds[0].emojis.as_ref().unwrap()[0].clone();
		emoji.id = Id(99);
		emoji.name = "brand_new".into();
		emoji.animated = true;
		emoji.available = false;
		let mut other = emoji.clone();
		other.id = Id(100);
		apply(
			&mut state,
			Event::GuildEmojis {
				guild,
				emojis: vec![other, emoji.clone()],
			},
		);
		assert!(cache.update(&state, None, "  NEEDLE  "));
		assert_eq!(cache.len(), 2);
		assert_eq!(cache.get(&state, 0).unwrap().1, &emoji);
		assert_eq!(cache.get(&state, 1).unwrap().1.id, Id(100));
		assert!(cache.update(&state, None, "brand_new"));
		assert_eq!(cache.len(), 2);
		apply(
			&mut state,
			Event::GuildEmojis {
				guild,
				emojis: vec![],
			},
		);
		assert!(cache.update(&state, None, "brand_new"));
		assert_eq!(cache.len(), 0, "removed emoji must not remain selectable");
		let mut joined = state.guilds[0].clone();
		joined.id = Id(555);
		joined.stickers = None;
		joined.emojis = Some(vec![emoji.clone()]);
		apply(&mut state, Event::GuildJoined(joined));
		assert!(cache.update(&state, None, "brand_new"));
		assert_eq!(cache.get(&state, 0).unwrap().0.id, Id(555));
		let mut guilds = state.guilds.clone();
		guilds.reverse();
		let user = state.user.clone().unwrap();
		let channels = state.channels.clone();
		let generation = state.generation;
		apply(
			&mut state,
			Event::Ready {
				user,
				guilds,
				channels,
				permissions: Default::default(),
			},
		);
		assert_eq!(state.generation, generation);
		assert!(cache.update(&state, None, "brand_new"));
		assert_eq!(cache.get(&state, 0).unwrap().0.id, Id(555));
		assert_eq!(cache.get(&state, 0).unwrap().1, &emoji);
		state.apply(Envelope {
			generation: generation.wrapping_sub(1),
			event: Event::GuildEmojis {
				guild: Id(555),
				emojis: vec![],
			},
		});
		assert!(!cache.update(&state, None, "brand_new"));
		// Independent account/session identities must invalidate even if revisions coincide.
		state.user.as_mut().unwrap().id = Id(777);
		assert!(cache.update(&state, None, "brand_new"));
		state.generation += 1;
		assert!(cache.update(&state, None, "brand_new"));
		state.logout();
		assert!(cache.update(&state, None, "brand_new"));
		assert_eq!(cache.len(), 0);

		{
			let mut state = test_support::demo_state();
			let emoji = state.guilds[0].emojis.as_ref().unwrap()[0].clone();
			let mut guild = state.guilds[0].clone();
			guild.emojis = Some(
				(1..=CUSTOM_LIMIT)
					.rev()
					.map(|id| model::CustomEmoji {
						id: Id(id as u64),
						name: format!("emoji_{id}"),
						..emoji.clone()
					})
					.collect(),
			);
			let mut second = guild.clone();
			second.id = Id(guild.id.0 + 1);
			state.guilds = vec![guild, second];
			let mut cache = CustomMatches::default();
			cache.update(&state, None, "emoji");
			assert_eq!(cache.len(), CUSTOM_LIMIT);
			assert_eq!(
				std::mem::size_of_val(cache.entries.as_ref()),
				CUSTOM_LIMIT * size_of::<(usize, usize)>()
			);
			assert_eq!(cache.get(&state, 0).unwrap().1.id, Id(1));
			assert_eq!(
				cache.get(&state, CUSTOM_LIMIT - 1).unwrap().1.id,
				Id(CUSTOM_LIMIT as u64)
			);
			let query = "😀".repeat(64);
			assert!(cache.update(&state, None, &query));
			assert_eq!(cache.query.len(), 256);
			assert!(!cache.update(&state, None, &query));
			assert!(cache.update(&state, None, &"😀".repeat(65)));
			assert!(cache.query.is_empty());
			assert!(cache.key.is_none());
		}
	}

	#[test]
	fn resolved_custom_emoji_eligibility_preserves_native_and_fallback_permissions() {
		let mut state = test_support::demo_state();
		state.premium_type = 2;
		let picker = Picker {
			channel: state.selected,
			..Default::default()
		};
		let guild = state.guilds[0].id;
		let mut matches = CustomMatches::default();
		matches.update(&state, Some(guild), "serein_party");
		let (source, custom) = matches.get(&state, 0).unwrap();
		let emoji = model::ReactionEmoji {
			id: Some(custom.id),
			name: Some(custom.name.clone()),
		};
		assert!(picker.can_pick(&state, &emoji, Some((source, custom))));
		assert!(!picker.shares_emoji(&state, &emoji, Some((source, custom))));
		// Eligibility uses the resolved entry, not another ID search of the catalog.
		let mut unavailable = custom.clone();
		unavailable.available = false;
		assert!(picker.can_pick(&state, &emoji, Some((source, &unavailable))));
		assert!(picker.shares_emoji(&state, &emoji, Some((source, &unavailable))));
		state
			.permissions
			.guilds
			.get_mut(&guild)
			.unwrap()
			.roles
			.as_mut()
			.unwrap()[0]
			.bits &= !model::permissions::ATTACH_FILES;
		state.permissions.clear_cache();
		let (source, custom) = matches.get(&state, 0).unwrap();
		assert!(picker.can_pick(&state, &emoji, Some((source, &unavailable))));
		assert!(picker.can_pick(&state, &emoji, Some((source, custom))));
	}

	#[test]
	fn nitro_opt_out_locks_animated_and_external_emoji_without_nitro() {
		let mut state = test_support::demo_state();
		state.premium_type = 0;
		let mut picker = Picker {
			channel: state.selected,
			..Default::default()
		};
		let guild = state.guilds[0].id;
		let mut matches = CustomMatches::default();
		matches.update(&state, Some(guild), "serein_party");
		let (source, custom) = matches.get(&state, 0).unwrap();
		assert!(custom.animated);
		let emoji = model::ReactionEmoji {
			id: Some(custom.id),
			name: Some(custom.name.clone()),
		};
		// Default: offered through built-in image sharing.
		assert!(picker.can_pick(&state, &emoji, Some((source, custom))));
		picker.hide_nitro_emojis = true;
		assert!(picker.nitro_locked(&state, Some((source, custom))));
		assert!(!picker.can_pick(&state, &emoji, Some((source, custom))));
		let still = model::CustomEmoji {
			animated: false,
			..custom.clone()
		};
		assert!(!picker.nitro_locked(&state, Some((source, &still))));
		assert!(picker.can_pick(&state, &emoji, Some((source, &still))));
		state.premium_type = 2;
		let (source, custom) = matches.get(&state, 0).unwrap();
		assert!(!picker.nitro_locked(&state, Some((source, custom))));
		assert!(picker.can_pick(&state, &emoji, Some((source, custom))));
	}

	#[test]
	fn image_sharing_is_builtin_and_never_changes_reactions() {
		let mut state = test_support::demo_state();
		let mut picker = Picker {
			channel: state.selected,
			..Default::default()
		};
		let emoji = model::ReactionEmoji {
			id: Some(Id(999)),
			name: Some("wave".into()),
		};
		assert!(picker.can_pick(&state, &emoji, None));
		assert!(matches!(
			picker.pick(&state, emoji.clone(), "<a:wave:999>".into()),
			Pick::Insert(text) if text == "[wave](https://cdn.discordapp.com/emojis/999.gif?size=64)"
		));
		picker.reaction = Some((
			Target::React(Id(500)),
			egui::Rect::NOTHING,
			egui::Id::unique("reaction"),
		));
		assert!(matches!(
			picker.pick(&state, emoji.clone(), "<a:wave:999>".into()),
			Pick::React(Id(500), _)
		));
		// Form fields such as poll answers get the emoji itself, never an image share.
		picker.reaction = Some((
			Target::Choose { clearable: false },
			egui::Rect::NOTHING,
			egui::Id::unique("choose"),
		));
		assert!(matches!(
			picker.pick(&state, emoji, "<a:wave:999>".into()),
			Pick::Choose(Some(model::ReactionEmoji {
				id: Some(Id(999)),
				..
			}))
		));

		picker.reaction = None;
		let local = model::ReactionEmoji {
			id: Some(Id(9002)),
			name: Some("serein_party".into()),
		};
		assert!(matches!(
			picker.pick(&state, local.clone(), "<a:serein_party:9002>".into()),
			Pick::Insert(text) if text.contains("https://cdn.discordapp.com/emojis/9002.gif?size=64")
		));
		state.selected = Some(Id(22));
		picker.channel = state.selected;
		assert!(matches!(
			picker.pick(&state, local.clone(), "<a:serein_party:9002>".into()),
			Pick::Insert(text) if text.contains("https://cdn.discordapp.com/emojis/9002.gif?size=64")
		));
		state.premium_type = 2;
		assert!(matches!(
			picker.pick(&state, local, "<a:serein_party:9002>".into()),
			Pick::Insert(_)
		));

		test_support::seed_stickers(&mut state);
		let standard = state.stickers.packs[0].stickers[0].clone();
		assert!(matches!(
			picker.pick_sticker(&state, standard),
			Pick::Sticker(_)
		));
		let external = state.guilds[0].stickers.as_ref().unwrap()[0].clone();
		state.stickers.external_allowed = false;
		assert!(matches!(
			picker.pick_sticker(&state, external.clone()),
			Pick::Insert(text) if model::ImageShare::markdown_only(&text).is_some()
		));
		state.stickers.external_allowed = true;
		assert!(matches!(
			picker.pick_sticker(&state, external),
			Pick::Sticker(_)
		));
	}

	#[test]
	fn reaction_search_keyboard_selection_permissions_and_session_reset() {
		let ctx = egui::Context::default();
		crate::emoji::install(&ctx).unwrap();
		let mut state = test_support::demo_state();
		// The emoji tab's frecency settings read is not under test here.
		state.gifs.sync_attempted = true;
		let channel = state.selected.unwrap();
		let message = Id(500);
		state.drafts.insert(channel, "Keep my draft".into());
		let mut picker = Picker::default();
		let mut avatars = Avatars::default();
		let anchor = egui::Rect::from_min_size(egui::pos2(700.0, 600.0), egui::vec2(28.0, 28.0));
		let key = |key| egui::Event::Key {
			key,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: egui::Modifiers::NONE,
		};
		let frame = |picker: &mut Picker, state: &mut State, avatars: &mut Avatars, events| {
			let mut commands = Vec::new();
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 700.0),
					)),
					events,
					..Default::default()
				},
				|ui| picker.show_reaction(ui, state, avatars, &mut commands),
			);
			output.drop_without_applying_deltas();
			commands
		};
		for custom in [false, true] {
			state.reactions = Default::default();
			picker.open_reaction(&state, message, anchor, egui::Id::unique("synthetic-react"));
			picker.server = custom.then_some(state.guilds[0].id);
			for _ in 0..3 {
				assert!(frame(&mut picker, &mut state, &mut avatars, vec![]).is_empty());
			}
			let query = if custom { "serein_wave" } else { "rocket" };
			frame(
				&mut picker,
				&mut state,
				&mut avatars,
				vec![egui::Event::Text(query.into())],
			);
			assert_eq!(picker.query, query);
			let mut selected = false;
			for _ in 0..12 {
				frame(
					&mut picker,
					&mut state,
					&mut avatars,
					vec![key(egui::Key::Tab)],
				);
				if ctx
					.memory(|m| m.focused())
					.and_then(|id| ctx.read_response(id))
					.is_some_and(|r| r.rect.size() == egui::Vec2::splat(CELL))
				{
					let commands = frame(
						&mut picker,
						&mut state,
						&mut avatars,
						vec![key(egui::Key::Enter)],
					);
					assert_eq!(commands.len(), 1);
					assert!(
						matches!(&commands[0], Command::Reactions(client_core::reactions::Command::Set {
						message: target, emoji, ..
					}) if *target == message && emoji.id == custom.then_some(Id(9001))
						&& emoji.name.as_deref() == Some(if custom { "serein_wave" } else { "🚀" }))
					);
					selected = true;
					break;
				}
			}
			assert!(selected && !picker.open);
			assert_eq!(state.drafts[&channel], "Keep my draft");
		}
		// Custom reactions rank beside Unicode ones.
		let rocket = standard()
			.iter()
			.position(|(emoji, _)| *emoji == "🚀")
			.unwrap();
		assert!(picker.favorites(&state)[..2].contains(&Used::Unicode(rocket)));
		assert!(picker.favorites(&state)[..2].contains(&Used::Custom(Id(9001))));
		state.reactions = Default::default();
		picker.open_reaction(&state, message, anchor, egui::Id::unique("synthetic-react"));
		frame(
			&mut picker,
			&mut state,
			&mut avatars,
			vec![key(egui::Key::Escape)],
		);
		assert!(!picker.open);
		picker.open_reaction(&state, message, anchor, egui::Id::unique("synthetic-react"));
		state.gateway_connected = false;
		assert!(!picker.can_pick(
			&state,
			&model::ReactionEmoji {
				id: None,
				name: Some("🚀".into())
			},
			None,
		));
		state.selected = Some(Id(21));
		frame(&mut picker, &mut state, &mut avatars, vec![]);
		assert!(!picker.open && picker.reaction.is_none());
		assert!(!picker.frequent.is_empty());
		state.generation += 1;
		frame(&mut picker, &mut state, &mut avatars, vec![]);
		assert!(picker.frequent.is_empty());
	}

	#[test]
	fn reaction_selection_never_focuses_a_missing_accesskit_node() {
		// AccessKit's consumer panics when a tree update focuses an id that is not in the
		// node list, so every frame must keep the focused widget registered as a node.
		let ctx = egui::Context::default();
		ctx.enable_accesskit();
		crate::emoji::install(&ctx).unwrap();
		let mut state = test_support::demo_state();
		state.gifs.sync_attempted = true;
		let message = Id(500);
		let mut picker = Picker::default();
		let mut avatars = Avatars::default();
		let anchor = egui::Rect::from_min_size(egui::pos2(700.0, 600.0), egui::vec2(28.0, 28.0));
		let key = |key| egui::Event::Key {
			key,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: egui::Modifiers::NONE,
		};
		let frame = |picker: &mut Picker, state: &mut State, avatars: &mut Avatars, events| {
			let mut commands = Vec::new();
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 700.0),
					)),
					events,
					..Default::default()
				},
				|ui| picker.show_reaction(ui, state, avatars, &mut commands),
			);
			if let Some(update) = &output.platform_output.accesskit_update {
				assert!(
					update.nodes.iter().any(|(id, _)| *id == update.focus),
					"focused id {:?} is missing from the AccessKit node list",
					update.focus
				);
			}
			output.drop_without_applying_deltas();
			commands
		};
		// The real trigger is the hover-toolbar button, which is not rendered while the
		// popout covers it; a synthetic id reproduces that absent node.
		picker.open_reaction(&state, message, anchor, egui::Id::unique("synthetic-react"));
		for _ in 0..3 {
			assert!(frame(&mut picker, &mut state, &mut avatars, vec![]).is_empty());
		}
		frame(
			&mut picker,
			&mut state,
			&mut avatars,
			vec![egui::Event::Text("rocket".into())],
		);
		let mut selected = false;
		for _ in 0..12 {
			frame(
				&mut picker,
				&mut state,
				&mut avatars,
				vec![key(egui::Key::Tab)],
			);
			if ctx
				.memory(|m| m.focused())
				.and_then(|id| ctx.read_response(id))
				.is_some_and(|r| r.rect.size() == egui::Vec2::splat(CELL))
			{
				// Selecting hands focus back to the trigger, which must stay valid.
				let commands = frame(
					&mut picker,
					&mut state,
					&mut avatars,
					vec![key(egui::Key::Enter)],
				);
				assert_eq!(commands.len(), 1);
				selected = true;
				break;
			}
		}
		assert!(selected && !picker.open);
	}

	#[test]
	fn sticker_picker_search_keyboard_send_preserves_draft_and_resets_session() {
		let ctx = egui::Context::default();
		crate::emoji::install(&ctx).unwrap();
		let mut state = test_support::demo_state();
		test_support::seed_stickers(&mut state);
		let channel = state.selected.unwrap();
		state.drafts.insert(channel, "Keep my draft".into());
		let mut picker = Picker::default();
		picker.open_stickers(None);
		let mut avatars = Avatars::default();
		let mut frame = |picker: &mut Picker, state: &mut State, events| {
			let mut selected = None;
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 700.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					selected = picker.show(ui, state, channel, &mut avatars, &mut Vec::new());
				},
			);
			output.drop_without_applying_deltas();
			selected
		};
		for _ in 0..3 {
			frame(&mut picker, &mut state, vec![]);
		}
		frame(
			&mut picker,
			&mut state,
			vec![egui::Event::Text("Sle".into())],
		);
		frame(
			&mut picker,
			&mut state,
			vec![egui::Event::Text("ep".into())],
		);
		assert_eq!(picker.stickers.query, "Sleep");
		let key = |key| egui::Event::Key {
			key,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: egui::Modifiers::NONE,
		};
		let mut picked = None;
		for _ in 0..20 {
			frame(&mut picker, &mut state, vec![key(egui::Key::Tab)]);
			if ctx
				.memory(|m| m.focused())
				.and_then(|id| ctx.read_response(id))
				.is_some_and(|r| {
					r.rect.width() >= 70.0 && (r.rect.width() - r.rect.height()).abs() < 0.1
				}) {
				picked = frame(&mut picker, &mut state, vec![key(egui::Key::Enter)]);
				break;
			}
		}
		let Some(Pick::Sticker(sticker)) = picked else {
			panic!("keyboard sticker selection");
		};
		assert_eq!(sticker.name, "Sleep");
		assert!(matches!(
			state.prepare_sticker_send(&sticker),
			Some(Command::Send {
				sticker: Some(Id(9201)),
				..
			})
		));
		assert_eq!(state.drafts[&channel], "Keep my draft");
		assert!(!picker.open);
		state.generation += 1;
		picker.sync(&state, Some(channel));
		assert!(picker.stickers.query.is_empty());
	}

	#[test]
	fn gif_search_keeps_focus_when_the_back_button_appears() {
		let ctx = egui::Context::default();
		crate::emoji::install(&ctx).unwrap();
		let mut state = test_support::demo_state();
		let channel = state.selected.unwrap();
		let mut picker = Picker {
			open: true,
			focus: true,
			channel: Some(channel),
			generation: state.generation,
			tab: Tab::Gifs,
			..Picker::default()
		};
		let mut avatars = Avatars::default();
		let mut frame = |picker: &mut Picker, state: &mut State, events| {
			let mut commands = Vec::new();
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 700.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					picker.show(ui, state, channel, &mut avatars, &mut commands);
				},
			);
			output.drop_without_applying_deltas();
		};

		frame(&mut picker, &mut state, vec![]);
		frame(&mut picker, &mut state, vec![egui::Event::Text("c".into())]);
		frame(&mut picker, &mut state, vec![]);
		frame(&mut picker, &mut state, vec![egui::Event::Text("a".into())]);

		assert_eq!(picker.gif_query, "ca");
	}

	#[test]
	fn favorite_usage_is_ranked_deduplicated_and_bounded() {
		let mut picker = Picker::default();
		let state = State::default();
		let first = |picker: &Picker| match picker.favorites(&state)[0] {
			Used::Unicode(index) => standard()[index].0,
			Used::Custom(_) => panic!("no custom emoji are loaded"),
		};
		assert_eq!(picker.favorites(&state).len(), 8);
		assert_eq!(first(&picker), "👍");
		picker.record_used(Used::Unicode(catalog_index("🚀").unwrap()));
		picker.record_used(Used::Unicode(catalog_index("❤️").unwrap()));
		picker.record_used(Used::Unicode(catalog_index("🚀").unwrap()));
		assert_eq!(first(&picker), "🚀");
		// Custom emoji from a server that is no longer loaded leave no hole in the row.
		picker.record_used(Used::Custom(Id(404)));
		let favorites = picker.favorites(&state);
		assert!(!favorites.contains(&Used::Custom(Id(404))));
		for (index, used) in favorites.iter().enumerate() {
			assert!(!favorites[..index].contains(used));
		}
		assert_eq!(favorites.len(), 8);
		for (text, _) in standard().iter().take(100) {
			picker.record_used(Used::Unicode(catalog_index(text).unwrap()));
		}
		assert_eq!(picker.frequent.len(), 32);
		assert_eq!(picker.frequent.capacity(), 32);
		picker.frequent[0].1 = u32::MAX;
		picker.record_used(picker.frequent[0].0);
		assert_eq!(picker.frequent[0].1, u32::MAX);

		// The account's synced ranking follows this session's picks; `100` is a Unicode name.
		let mut picker = Picker::default();
		let mut state = State::default();
		state.emoji_frecency.ranking.messages = ["100", "1234567890123", "joy", "unknown", "🚀"]
			.map(String::from)
			.into();
		picker.record_used(Used::Unicode(catalog_index("🚀").unwrap()));
		let texts: Vec<_> = picker
			.favorites(&state)
			.into_iter()
			.map(|used| match used {
				Used::Unicode(index) => standard()[index].0,
				Used::Custom(_) => panic!("no custom emoji are loaded"),
			})
			.collect();
		assert_eq!(texts[..3], ["🚀", "💯", "😂"]);
		assert_eq!(texts.iter().filter(|text| **text == "🚀").count(), 1);
	}

	#[test]
	fn quiet_insertions_keep_full_payload_limit_without_extending_literal_edits() {
		let mut quiet = format!("@silent {}", "x".repeat(client_core::MAX_CONTENT - 1));
		assert!(insert(&mut quiet, "🙂", None, 64, false).is_some());
		assert!(model::message_options::valid(
			&quiet,
			client_core::MAX_CONTENT,
			false
		));
		let full = quiet.clone();
		assert!(insert(&mut quiet, "x", None, 64, false).is_none());
		assert_eq!(quiet, full);
		let mut literal = format!("@silent {}", "x".repeat(client_core::MAX_CONTENT - 8));
		let original = literal.clone();
		assert!(insert(&mut literal, "🙂", None, 64, true).is_none());
		assert_eq!(literal, original);
		let mut shortcode = format!(
			"@silent {} :heart:",
			"x".repeat(client_core::MAX_CONTENT - 8)
		);
		let cursor = shortcode.chars().count();
		assert!(complete_shortcode(&mut shortcode, cursor, 64, false).is_some());
		assert!(shortcode.ends_with("❤️"));
		let mut single = "no :x:".to_owned();
		assert!(complete_shortcode(&mut single, 6, 64, false).is_some());
		assert_eq!(single, "no ❌");
		assert!(model::message_options::valid(
			&shortcode,
			client_core::MAX_CONTENT,
			false
		));
	}

	#[test]
	fn insertion_replaces_unicode_selection_and_respects_character_and_capacity_budgets() {
		use egui::text::{CCursor, CCursorRange};
		let mut draft = "前👩🏽‍💻後".to_owned();
		let selection = Some(CCursorRange::two(CCursor::new(5), CCursor::new(1)));
		assert_eq!(insert(&mut draft, "❤️", selection, 0, true), Some(3));
		assert_eq!(draft, "前❤️後");
		let markup = "<a:party_blob:123456789>";
		assert_eq!(
			insert(&mut draft, markup, None, 100, true),
			Some(4 + markup.len())
		);
		assert_eq!(draft, format!("前❤️後{markup}"));
		let end = draft.chars().count();
		assert_eq!(
			insert(
				&mut draft,
				"😀",
				Some(CCursorRange::one(CCursor::new(usize::MAX))),
				100,
				true
			),
			Some(end + 1)
		);
		assert!(draft.ends_with("😀"));

		let mut draft = "a".repeat(client_core::MAX_CONTENT);
		assert_eq!(insert(&mut draft, "😀", None, 100, true), None);
		assert_eq!(draft.len(), client_core::MAX_CONTENT);
		let mut draft = String::new();
		assert_eq!(insert(&mut draft, "😀", None, 3, true), None);
		assert!(draft.is_empty());
		assert_eq!(insert(&mut draft, "😀", None, 4, true), Some(1));
		assert_eq!(draft.capacity(), 4);
		let selection = Some(CCursorRange::two(CCursor::new(0), CCursor::new(1)));
		assert_eq!(insert(&mut draft, "👍", selection, 0, true), Some(1));
		assert_eq!(draft, "👍");
		assert_eq!(draft.capacity(), 4);
	}

	#[test]
	fn palette_search_preserves_complete_sequences_and_is_bounded() {
		let atlas = include_str!("../../../assets/twemoji/index.tsv");
		let atlas: std::collections::BTreeSet<_> = atlas
			.lines()
			.map(|l| l.split_once('\t').unwrap().0)
			.collect();
		assert_eq!(standard().len(), 3953);
		assert_eq!(discord_names().len(), standard().len());
		assert!(NAMES.len() < 300_000);
		assert!(DISCORD_NAMES.len() < 300_000);
		for (index, (text, name)) in standard().iter().enumerate() {
			assert!(atlas.contains(text.replace('\u{fe0f}', "").as_str()));
			assert!(!name.is_empty());
			assert_eq!(*text, discord_names()[index].0);
		}
		let pray = standard()
			.iter()
			.position(|(text, _)| *text == "🙏")
			.unwrap();
		assert_eq!(shortcodes()[pray], ":pray:");
		let mut picker = Picker {
			query: "pray".into(),
			..Default::default()
		};
		picker.filter();
		assert!(picker.matches.iter().any(|&i| standard()[i].0 == "🙏"));
		picker.query = "❤️".into();
		picker.filter();
		assert!(picker.matches.iter().any(|&i| standard()[i].0 == "❤️"));
		picker.query = "not an emoji name".into();
		picker.filter();
		assert!(picker.matches.is_empty());
	}

	#[test]
	fn server_grid_only_requests_visible_images_and_resets_on_navigation() {
		let mut state = State {
			guilds: vec![model::Guild {
				banner: None,
				default_message_notifications: None,
				stickers: None,
				id: Id(1),
				name: "Synthetic server".into(),
				icon: None,
				emojis: Some(
					(1..=1000)
						.map(|id| model::CustomEmoji {
							id: Id(id),
							name: format!("emoji_{id}"),
							animated: false,
							available: true,
							managed: false,
							roles: Some(vec![]),
						})
						.collect(),
				),
			}],
			channels: vec![model::Channel {
				user_limit: None,
				bitrate: None,
				slowmode: 0,
				id: Id(2),
				guild: None,
				parent_id: None,
				position: 0,
				name: "Synthetic channel".into(),
				kind: 1,
				recipients: vec![],
				member_list_id: None,
				tags: None,
				message_count: None,
				icon: None,
				last_message: None,
			}],
			..State::default()
		};
		let mut custom = CustomMatches::default();
		custom.update(&state, None, "");
		assert_eq!(custom.len(), 0);
		custom.update(&state, None, "SYNTHETIC SERVER");
		assert_eq!(custom.len(), CUSTOM_LIMIT);
		assert_eq!(custom.get(&state, 0).unwrap().1.id, Id(1));
		custom.update(&state, None, "emoji_999");
		assert_eq!(custom.get(&state, 0).unwrap().1.id, Id(999));
		let mut picker = Picker {
			open: true,
			server: Some(Id(1)),
			channel: Some(Id(2)),
			generation: state.generation,
			..Picker::default()
		};
		let mut avatars = Avatars::default();
		let mut commands = Vec::new();
		let ctx = egui::Context::default();
		for _ in 0..3 {
			let mut output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(640.0, 480.0),
					)),
					..Default::default()
				},
				|ui| {
					assert!(
						picker
							.show(ui, &mut state, Id(2), &mut avatars, &mut commands)
							.is_none()
					);
				},
			);
			output.textures_delta.clear();
		}
		let requests = avatars.take_requests();
		assert!(!requests.is_empty());
		assert!(
			requests.len() < 100,
			"offscreen emoji must not queue image requests"
		);
		picker.query = "old query".into();
		let mut output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(640.0, 480.0),
				)),
				..Default::default()
			},
			|ui| {
				assert!(
					picker
						.show(ui, &mut state, Id(3), &mut avatars, &mut commands)
						.is_none()
				);
			},
		);
		output.textures_delta.clear();
		assert!(!picker.open && picker.server.is_none() && picker.query.is_empty());
		assert_eq!(picker.custom.len(), 0);
	}
}

#[cfg(all(debug_assertions, feature = "demo"))]
pub(crate) fn debug_fallback_choice(state: &State) -> String {
	let picker = Picker {
		channel: state.selected,
		..Default::default()
	};
	match picker.pick(
		state,
		model::ReactionEmoji {
			id: Some(Id(9002)),
			name: Some("serein_party".into()),
		},
		"<a:serein_party:9002>".into(),
	) {
		Pick::Insert(text) => text,
		_ => panic!("fallback selection must edit the composer"),
	}
}

#[cfg(all(debug_assertions, feature = "demo"))]
pub(crate) fn debug_gif_retry(state: &mut State) {
	for cached in [false, true] {
		state.gifs.view = Some(client_core::gifs::View {
			query: None,
			request: 1,
			loading: false,
			error: Some("Synthetic failure"),
			page: Some(model::GifPage {
				gifs: vec![],
				categories: if cached {
					vec![model::GifCategory {
						name: "Cached category".into(),
						preview: None,
					}]
				} else {
					vec![]
				},
			}),
		});
		let ctx = egui::Context::default();
		ctx.enable_accesskit();
		let mut images = Avatars::default();
		let mut picked = None;
		let mut frame = |events| {
			let mut output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(320.0, 100.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					let colors = crate::design::palette(ui);
					picked = gif_home(ui, state, &mut images, &colors, true);
				},
			);
			output.textures_delta.clear();
			output
		};
		frame(vec![]);
		frame(vec![
			egui::Event::PointerMoved(egui::pos2(100.0, 50.0)),
			egui::Event::MouseWheel {
				unit: egui::MouseWheelUnit::Point,
				phase: egui::TouchPhase::Move,
				source: egui::MouseWheelSource::Unknown,
				delta: egui::vec2(0.0, -2000.0),
				modifiers: egui::Modifiers::NONE,
			},
		]);
		for _ in 0..30 {
			frame(vec![]);
		}
		let output = frame(vec![]);
		let label = crate::i18n::translate("emoji-picker-gif-body-retry");
		let bounds = output
			.platform_output
			.accesskit_update
			.as_ref()
			.unwrap()
			.nodes
			.iter()
			.find_map(|(_, node)| {
				(node.label() == Some(label.as_str()))
					.then(|| node.bounds())
					.flatten()
			})
			.expect("retry remains available");
		let pos = egui::pos2(
			((bounds.x0 + bounds.x1) / 2.0) as f32,
			((bounds.y0 + bounds.y1) / 2.0) as f32,
		);
		assert!(
			(0.0..100.0).contains(&pos.y),
			"retry is reachable after scrolling, cached={cached}: {pos:?}"
		);
		for pressed in [true, false] {
			frame(vec![
				egui::Event::PointerMoved(pos),
				egui::Event::PointerButton {
					pos,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: egui::Modifiers::NONE,
				},
			]);
		}
		assert!(matches!(picked, Some(Err(GifAction::Retry(None)))));
	}
}
