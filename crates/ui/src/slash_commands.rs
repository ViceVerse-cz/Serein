//! Composer command discovery and session-only inline application arguments.
use crate::{avatars::Avatars, design, icons, mentions, slash_builtin};
use client_core::{Command, State};
use model::{
	Id,
	application_commands::{CommandOption, Value},
};

const RESULTS: usize = 64;
const ROW: f32 = 56.0;
/// Rows standing in for application commands while they load.
const PLACEHOLDER_ROWS: usize = 4;
const RAIL: f32 = 56.0;
const HEADING: f32 = 30.0;
const FOOTER: f32 = 26.0;
const HELP: f32 = 44.0;
const CHIP: f32 = 32.0;
pub(super) const NO_PERMISSION: &str =
	"You don't have permission to use this command in this channel.";

/// Keep the same raw refusal in the command form and State. Only the UI needs a label.
fn command_error(error: &str) -> String {
	let key = match error {
		NO_PERMISSION => "slash-commands-permission-channel",
		"Choose a conversation first" => "extension-error-choose-a-conversation-first",
		"Application commands are unavailable in this conversation" => {
			"slash-commands-unavailable-here"
		}
		"Finish the current application interaction first" => "slash-commands-finish-interaction",
		"Refresh the application command list first" => "slash-commands-refresh-first",
		"This command is no longer available" => "slash-commands-no-longer-available",
		"You don't have permission to use this command here" => "slash-commands-permission-here",
		"Enter a channel identifier" => "slash-commands-enter-channel-id",
		"Choose an accessible channel of the requested type" => "slash-commands-accessible-channel",
		"Application interaction could not be started" => "slash-commands-start-failed",
		_ => return crate::i18n::translate_if_key(error),
	};
	crate::i18n::translate(key)
}

#[derive(Clone)]
pub(super) struct Pick {
	id: Option<Id>,
	path: Vec<String>,
	name: String,
	description: String,
	application: String,
	application_id: Option<Id>,
	icon: Option<String>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Filter {
	#[default]
	All,
	Builtins,
	Application(Id),
}

pub(super) struct Active {
	pub id: Id,
	pub path: Vec<String>,
	pub values: Vec<(String, String)>,
	/// Staged attachment option indices in `values`; actual sources live in the desktop shell,
	/// keyed by this request nonce in `key`.
	pub key: u64,
	name: String,
}

#[derive(Default)]
pub(super) struct Menu {
	channel: Option<Id>,
	generation: u64,
	query: Option<String>,
	stamp: (u64, bool, usize, bool, bool, bool, crate::i18n::Language),
	filter: Filter,
	items: Vec<Pick>,
	applications: std::collections::BTreeSet<Id>,
	selected: usize,
	dismissed: bool,
	enabled: bool,
	follow: bool,
	rect: Option<egui::Rect>,
	argument_rect: Option<egui::Rect>,
	focus_argument: bool,
	focused_option: usize,
	user_picker: UserPicker,
	pub active: Option<Active>,
	pub error: Option<&'static str>,
	pub run: bool,
	pub retry: bool,
	pub context_request: Option<(Id, Id, Id)>,
	pub autocomplete_open: bool,
	autocomplete_key: Option<(Id, Vec<String>, String, String)>,
	pub autocomplete_accept: bool,
	pub autocomplete_move: i32,
	pub autocomplete_selected: Option<usize>,
	pub autocomplete_clear: bool,
	pub file_removal: Option<String>,
	autocomplete_due: Option<std::time::Instant>,
	pub file_request: Option<String>,
	pub files: Vec<(String, Vec<(usize, String)>)>,
	sequence: u64,
}

/// Relevance tier of a command for a lowercase query, lower is better: 0 exact name, 1 name
/// prefix, 2 word-start inside the name, 3 elsewhere in the name, 4 only the description or
/// the (already lowercase) application name. `name` is the full path the user types, such as
/// `cmd group sub`. An empty query is the bare `/` browse list, where everything ties.
fn relevance(name: &str, description: &str, application: &str, query: &str) -> Option<u8> {
	if query.is_empty() {
		return Some(1);
	}
	let name = name.to_lowercase();
	if name == query {
		Some(0)
	} else if name.starts_with(query) {
		Some(1)
	} else if name.match_indices(query).any(|(at, _)| {
		name[..at]
			.chars()
			.next_back()
			.is_none_or(|before| !before.is_alphanumeric())
	}) {
		Some(2)
	} else if name.contains(query) {
		Some(3)
	} else if application.contains(query) || description.to_lowercase().contains(query) {
		Some(4)
	} else {
		None
	}
}

/// Total order: relevance first, then applications before built-ins, by application and name.
fn order(a: &(u8, Pick), b: &(u8, Pick)) -> std::cmp::Ordering {
	fn key((tier, pick): &(u8, Pick)) -> (u8, bool, &str, Option<Id>, &str) {
		(
			*tier,
			pick.application_id.is_none(),
			pick.application.as_str(),
			pick.application_id,
			pick.name.as_str(),
		)
	}
	key(a).cmp(&key(b))
}

/// Best `RESULTS` candidates so far. Compacting whenever twice that many accumulate bounds
/// memory at 2 * RESULTS picks however large the catalog grows.
struct Top {
	found: Vec<(u8, Pick)>,
	worst: u8,
}

impl Top {
	fn new() -> Self {
		Self {
			found: Vec::new(),
			worst: u8::MAX,
		}
	}
	/// Whether a candidate of this tier can still reach the final list.
	fn wants(&self, tier: u8) -> bool {
		tier <= self.worst
	}
	fn push(&mut self, tier: u8, pick: Pick) {
		self.found.push((tier, pick));
		if self.found.len() >= RESULTS * 2 {
			self.finish();
			self.worst = self.found.last().map_or(u8::MAX, |(tier, _)| *tier);
		}
	}
	fn finish(&mut self) {
		self.found.sort_by(order);
		self.found.truncate(RESULTS);
	}
}

impl Menu {
	fn next_key(&mut self) -> u64 {
		self.sequence = self.sequence.wrapping_add(1);
		self.sequence
	}
	pub fn active_key(&self) -> Option<u64> {
		self.active.as_ref().map(|active| active.key)
	}
	/// Whether the shared autocomplete choices belong to the active command/path/option.
	pub fn autocomplete_matches(&self, state: &State) -> bool {
		let Some(active) = self.active.as_ref() else {
			return false;
		};
		let Some((command, path, option)) = state.interactions.autocomplete.query.as_ref() else {
			return false;
		};
		if *command != active.id || *path != active.path {
			return false;
		}
		state
			.application_commands
			.commands
			.iter()
			.find(|command| command.id == active.id)
			.and_then(|command| command.options_at(&active.path).ok())
			.and_then(|options| options.get(self.focused_option))
			.is_some_and(|focused| &focused.name == option)
	}
	pub fn set_files(&mut self, custom_id: &str, files: Vec<(usize, String)>) {
		if custom_id.chars().count() > 100 || custom_id.len() > 400 || files.len() > 10 {
			return;
		}
		self.files.retain(|(key, _)| key != custom_id);
		if self.files.len() < 10 {
			self.files.push((custom_id.to_owned(), files));
		}
	}
	/// If the focused autocomplete option is due, build its interaction command.
	pub fn autocomplete_command(&mut self, state: &mut State) -> Option<Command> {
		let due = self
			.autocomplete_due
			.is_some_and(|due| std::time::Instant::now() >= due);
		if !due {
			return None;
		}
		let (id, path, values) = {
			let active = self.active.as_ref()?;
			(active.id, active.path.clone(), active.values.clone())
		};
		let options = state
			.application_commands
			.commands
			.iter()
			.find(|command| command.id == id)
			.and_then(|command| command.options_at(&path).ok())
			.map(<[_]>::to_vec)?;
		let option = options.get(self.focused_option)?.clone();
		if !option.autocomplete || !option.choices.is_empty() {
			self.autocomplete_due = None;
			return None;
		}
		self.autocomplete_due = None;
		self.autocomplete_open = false;
		let focused_value = values
			.iter()
			.find(|(name, _)| name == &option.name)
			.map_or("", |(_, value)| value.as_str())
			.to_owned();
		match state.prepare_application_command_autocomplete(
			id,
			&path,
			&values,
			&option.name,
			&focused_value,
		) {
			Ok(command) => Some(command),
			Err(error) => {
				state.interactions.autocomplete.error = Some(error);
				None
			}
		}
	}
	pub fn suspend(&mut self, state: &State, channel: Id) {
		if self.channel != Some(channel) || self.generation != state.generation {
			*self = Self::default();
		}
		self.enabled = false;
		self.rect = None;
		self.argument_rect = None;
		self.user_picker = UserPicker::default();
		self.run = false;
		self.retry = false;
		self.context_request = None;
		self.files.clear();
		self.autocomplete_due = None;
		self.autocomplete_open = false;
		self.autocomplete_key = None;
	}
	pub fn pointer_interacting(&self, ctx: &egui::Context, channel: Id) -> bool {
		self.channel == Some(channel)
			&& self.rect.is_some_and(|rect| {
				ctx.input(|i| {
					i.pointer
						.interact_pos()
						.is_some_and(|point| rect.contains(point))
				})
			})
	}
	pub fn form_has_focus(&self, ctx: &egui::Context) -> bool {
		self.active.is_some()
			&& ctx
				.memory(|memory| memory.focused())
				.and_then(|id| ctx.read_response(id))
				.is_some_and(|response| {
					self.rect
						.is_some_and(|rect| rect.contains(response.rect.center()))
						|| self
							.argument_rect
							.is_some_and(|rect| rect.contains(response.rect.center()))
				})
	}
	pub fn refresh(&mut self, state: &State, channel: Id, draft: &str, enabled: bool) {
		if self.channel != Some(channel) || self.generation != state.generation {
			*self = Self {
				channel: Some(channel),
				generation: state.generation,
				..Self::default()
			};
		}
		self.enabled = enabled;
		if self
			.active
			.as_ref()
			.is_some_and(|active| draft.trim_end() != format!("/{}", active.name))
		{
			self.active = None;
			self.error = None;
			self.files.clear();
			self.autocomplete_due = None;
			self.autocomplete_open = false;
			self.autocomplete_key = None;
		}
		let query = draft
			.strip_prefix('/')
			.filter(|query| {
				enabled
					&& query.len() <= 128
					&& !query.contains('\n')
					&& (slash_builtin::query(draft).is_some()
						|| slash_builtin::parse(draft).is_none())
			})
			.map(|query| query.trim_end().to_lowercase());
		let catalog = &state.application_commands;
		let stamp = (
			catalog.request,
			catalog.loading,
			catalog.commands.len(),
			state.can_compose(channel),
			state.can_request_application_commands(channel),
			state.can_view(channel),
			// Rows cache translated built-in text, so a language switch must rebuild them.
			crate::i18n::current(),
		);
		if self.query == query && self.stamp == stamp {
			return;
		}
		if self.query != query {
			self.dismissed = false;
			self.selected = 0;
			self.follow = true;
		}
		self.query = query;
		self.stamp = stamp;
		self.rebuild(state);
	}
	fn rebuild(&mut self, state: &State) {
		self.items.clear();
		self.applications.clear();
		let Some(query) = self.query.as_deref() else {
			return;
		};
		let Some(channel) = self.channel else {
			return;
		};
		// Rank before truncating so the best match can never be dropped. Candidates are
		// pruned to the best RESULTS whenever twice that many have accumulated, which
		// bounds memory at 2 * RESULTS picks however large the catalog (at most
		// MAX_COMMANDS commands with their subcommand leaves) grows.
		let mut top = Top::new();
		if matches!(self.filter, Filter::All | Filter::Builtins) {
			for entry in slash_builtin::ALL {
				let description = crate::i18n::translate(entry.description);
				if entry.command.available(state, channel)
					&& let Some(tier) = relevance(entry.name, &description, "", query)
					&& top.wants(tier)
				{
					top.push(
						tier,
						Pick {
							id: None,
							path: Vec::new(),
							name: entry.name.into(),
							description,
							application: crate::i18n::translate("slash-commands-built-in"),
							application_id: None,
							icon: None,
						},
					);
				}
			}
		}
		for command in &state.application_commands.commands {
			if command.kind != 1 || !state.can_use_application_command(channel, command) {
				continue;
			}
			self.applications.insert(command.application_id);
			if self.filter != Filter::Builtins {
				if matches!(self.filter, Filter::Application(id) if id != command.application_id) {
					continue;
				}
				let mut leaves = Vec::new();
				if command
					.options
					.iter()
					.any(|option| matches!(option.kind, 1 | 2))
				{
					for option in &command.options {
						if option.kind == 1 {
							leaves.push((vec![option.name.clone()], option.description.as_str()));
						} else if option.kind == 2 {
							for child in &option.options {
								leaves.push((
									vec![option.name.clone(), child.name.clone()],
									child.description.as_str(),
								));
							}
						}
					}
				} else {
					leaves.push((Vec::new(), command.description.as_str()));
				}
				let application = command.application_name.to_lowercase();
				for (path, description) in leaves {
					let name = if path.is_empty() {
						command.name.clone()
					} else {
						format!("{} {}", command.name, path.join(" "))
					};
					if let Some(tier) = relevance(&name, description, &application, query)
						&& top.wants(tier)
					{
						top.push(
							tier,
							Pick {
								id: Some(command.id),
								path,
								name,
								description: description.into(),
								application: command.application_name.clone(),
								application_id: Some(command.application_id),
								icon: command.application_icon.clone(),
							},
						);
					}
				}
			}
		}
		top.finish();
		self.items = top.found.into_iter().map(|(_, pick)| pick).collect();
		self.selected = self.selected.min(self.items.len().saturating_sub(1));
	}
	pub fn visible(&self) -> bool {
		self.enabled && !self.dismissed && (self.query.is_some() || self.active.is_some())
	}
	/// Whether [`Self::keys`] accepts Tab, so the composer must keep it from focus navigation.
	pub fn claims_tab(&self, ctx: &egui::Context) -> bool {
		self.visible()
			&& ((self.active.is_none() && !self.items.is_empty() && !egui::Popup::is_any_open(ctx))
				|| (self.active.is_some() && self.autocomplete_open))
	}
	pub fn keys(&mut self, ctx: &egui::Context) -> Option<Pick> {
		if !self.visible() || egui::Popup::is_any_open(ctx) {
			return None;
		}
		// Leave this frame to the text menu when its opener is pressed: Escape stays
		// unconsumed for it and the selection keys below must not select a command.
		let menu_key = crate::text_menu::menu_opening(ctx);
		ctx.input_mut(|input| {
			input.events.retain(|event| {
				!matches!(
					event,
					egui::Event::Key {
						key: egui::Key::Enter | egui::Key::Tab,
						repeat: true,
						..
					}
				)
			});
			if menu_key {
				return None;
			}
			if !self.user_picker.open && input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
			{
				self.dismissed = true;
				return None;
			}
			if self.active.is_some() {
				if self.autocomplete_open {
					if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
						self.autocomplete_move = 1;
					}
					if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
						self.autocomplete_move = -1;
					}
					if input.consume_key(egui::Modifiers::NONE, egui::Key::Tab)
						|| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
					{
						self.autocomplete_accept = true;
					}
				}
				// Inline fields own Enter; choice controls must open their dropdown first.
				return None;
			}
			if self.items.is_empty() {
				return None;
			}
			if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
				self.selected = (self.selected + 1) % self.items.len();
				self.follow = true;
			}
			if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
				self.selected = (self.selected + self.items.len() - 1) % self.items.len();
				self.follow = true;
			}
			if input.consume_key(egui::Modifiers::NONE, egui::Key::Tab)
				|| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
			{
				return self.items.get(self.selected).cloned();
			}
			None
		})
	}
	pub fn accept(&mut self, pick: Pick, draft: &mut String, remaining: usize) -> Option<usize> {
		let completion = format!("/{} ", pick.name);
		if completion.capacity() > remaining.saturating_add(draft.capacity()) {
			self.error = Some("slash-commands-error-free-draft-space");
			return None;
		}
		*draft = completion;
		let key = self.next_key();
		self.active = pick.id.map(|id| Active {
			id,
			path: pick.path,
			values: Vec::new(),
			key,
			name: pick.name,
		});
		self.error = None;
		self.dismissed = false;
		self.focus_argument = self.active.is_some();
		self.focused_option = 0;
		self.user_picker = UserPicker::default();
		self.files.clear();
		self.autocomplete_due = None;
		self.autocomplete_open = false;
		self.autocomplete_key = None;
		Some(draft.chars().count())
	}
	pub fn show(
		&mut self,
		ui: &egui::Ui,
		anchor: egui::Rect,
		state: &State,
		channel: Id,
		avatars: &mut Avatars,
	) -> Option<Pick> {
		self.rect = None;
		if !self.visible() || self.user_picker.open {
			return None;
		}
		let colors = design::palette(ui);
		let bounds = ui.ctx().content_rect().shrink(8.0);
		let width = anchor.width().min(bounds.width());
		// Discord parity: a bare "/" browses by application beside an icon rail; once the
		// user types a name, one flat "commands matching" list with per-row icons takes over.
		let flat = self.query.as_deref().is_some_and(|query| !query.is_empty());
		let footer = self.error.is_some()
			|| state.application_commands.error.is_some()
			|| state.application_commands.partial.is_some();
		let footer_height = if footer { FOOTER } else { 0.0 };
		// Application commands still loading lead the list as one group of placeholder rows.
		let pending = state.application_commands.loading && self.filter != Filter::Builtins;
		let placeholders = if pending { PLACEHOLDER_ROWS } else { 0 };
		let groups = self
			.items
			.iter()
			.map(|item| item.application_id)
			.collect::<std::collections::BTreeSet<_>>()
			.len()
			+ usize::from(pending);
		let rows = self.items.len() + placeholders;
		let height = if self.active.is_some() {
			if self.autocomplete_open {
				(HELP
					+ footer_height
					+ (state.interactions.autocomplete.choices.len().min(6) as f32) * 28.0
					+ 8.0)
					.clamp(HELP, 260.0)
			} else {
				HELP + footer_height
			}
		} else if flat {
			(HEADING + (rows.clamp(1, 6) as f32) * ROW + 10.0 + footer_height).min(420.0)
		} else {
			((rows.clamp(2, 6) as f32) * ROW
				+ groups.min(3) as f32 * HEADING
				+ 16.0
				+ footer_height)
				.min(420.0)
		};
		let height = height
			.min((anchor.top() - bounds.top() - 8.0).max(HELP))
			.min(bounds.height());
		let position = egui::pos2(
			anchor
				.left()
				.clamp(bounds.left(), (bounds.right() - width).max(bounds.left())),
			(anchor.top() - height - 8.0).max(bounds.top()),
		);
		let mut picked = None;
		let response = egui::Area::new(egui::Id::unique(("slash-commands", channel)))
			.kind(egui::UiKind::Popup)
			.order(egui::Order::Foreground)
			.fixed_pos(position)
			.constrain_to(bounds)
			.show(ui.ctx(), |ui| {
				let (rect, _) =
					ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
				ui.painter().rect_filled(
					rect.translate(egui::vec2(0.0, 3.0)).expand(1.0),
					10,
					egui::Color32::from_black_alpha(if ui.visuals().dark_mode { 70 } else { 28 }),
				);
				ui.painter().rect_filled(rect, 8, colors.sidebar);
				ui.painter().rect_stroke(
					rect,
					8,
					egui::Stroke::new(1.0, colors.border),
					egui::StrokeKind::Inside,
				);
				if self.active.is_some() {
					let help_height = HELP.min((rect.height() - footer_height).max(0.0));
					let help_rect = egui::Rect::from_min_max(
						rect.min,
						egui::pos2(rect.right(), rect.top() + help_height),
					);
					let mut body = ui.new_child(
						egui::UiBuilder::new()
							.max_rect(help_rect.shrink2(egui::vec2(14.0, 0.0)))
							.layout(egui::Layout::left_to_right(egui::Align::Center)),
					);
					body.set_clip_rect(help_rect.shrink(1.0));
					body.spacing_mut().item_spacing.x = 8.0;
					self.help(&mut body, state, channel);
					if self.autocomplete_open && rect.height() <= HELP + footer_height + 8.0 {
						// Too short to show choices: clear queued key actions so
						// hidden choices cannot accept later without a keypress.
						self.autocomplete_open = false;
						self.autocomplete_accept = false;
						self.autocomplete_move = 0;
					}
					if self.autocomplete_open && rect.height() > HELP + footer_height + 8.0 {
						let list_rect = egui::Rect::from_min_max(
							egui::pos2(rect.left() + 8.0, rect.top() + HELP),
							rect.max - egui::vec2(8.0, 8.0 + footer_height),
						);
						let mut list = ui.new_child(egui::UiBuilder::new().max_rect(list_rect));
						list.set_clip_rect(list_rect);
						let count = state.interactions.autocomplete.choices.len();
						if count > 0 {
							let current = self
								.autocomplete_selected
								.unwrap_or(state.interactions.autocomplete.selected)
								.min(count - 1);
							let delta = std::mem::replace(&mut self.autocomplete_move, 0);
							if delta != 0 {
								self.follow = true;
							}
							self.autocomplete_selected =
								Some((current as i32 + delta).clamp(0, count as i32 - 1) as usize);
						}
						let mut choice_index: Option<usize> = None;
						let mut hover_index: Option<usize> = None;
						egui::ScrollArea::vertical()
							.id_salt("slash-autocomplete-choices")
							.max_height(list_rect.height())
							.auto_shrink([false, false])
							.show(&mut list, |ui| {
								for (choice_i, choice) in
									state.interactions.autocomplete.choices.iter().enumerate()
								{
									let selected_row = choice_i
										== self
											.autocomplete_selected
											.unwrap_or(state.interactions.autocomplete.selected);
									let response = ui.add(egui::Button::new(
										egui::RichText::new(&choice.name).size(14.0),
									));
									if selected_row {
										ui.painter().rect_stroke(
											response.rect,
											6,
											egui::Stroke::new(1.0, colors.border),
											egui::StrokeKind::Inside,
										);
										if std::mem::take(&mut self.follow) {
											response.scroll_to_me(None);
										}
									}
									if response.hovered() {
										hover_index = Some(choice_i);
									}
									if response.clicked() {
										choice_index = Some(choice_i);
									}
								}
							});
						if let Some(hover) = hover_index {
							self.autocomplete_selected = Some(hover);
						}
						if self.autocomplete_accept {
							self.autocomplete_accept = false;
							choice_index = Some(
								self.autocomplete_selected
									.unwrap_or(state.interactions.autocomplete.selected),
							);
						}
						if let Some(choice_i) = choice_index
							&& self.autocomplete_matches(state)
							&& let Some(active) = self.active.as_mut()
							&& let Some(choice) =
								state.interactions.autocomplete.choices.get(choice_i)
						{
							let value = match &choice.value {
								model::application_commands::Value::String(v) => v.clone(),
								model::application_commands::Value::Integer(v) => v.to_string(),
								model::application_commands::Value::Number(v) => v.to_string(),
								model::application_commands::Value::Boolean(v) => v.to_string(),
							};
							let name = if let Some((_, _, option)) =
								state.interactions.autocomplete.query.as_ref()
							{
								option.clone()
							} else {
								String::new()
							};
							if !name.is_empty() {
								let accepted = value.clone();
								if let Some((_, slot)) =
									active.values.iter_mut().find(|(n, _)| n == &name)
								{
									*slot = value;
								} else {
									active.values.push((name.clone(), value));
								}
								// Close the list even when the value is unchanged, and
								// sync the scheduling key so no immediate re-query reopens it.
								self.autocomplete_clear = true;
								self.autocomplete_due = None;
								self.autocomplete_open = false;
								self.autocomplete_selected = None;
								self.autocomplete_key =
									Some((active.id, active.path.clone(), name, accepted));
							}
						}
					}
					if footer {
						self.footer(ui, rect, state, channel);
					}
					return;
				}
				if flat {
					let content_rect = egui::Rect::from_min_max(
						rect.min + egui::vec2(6.0, 6.0),
						rect.max - egui::vec2(6.0, 4.0 + footer_height),
					);
					let mut body = ui.new_child(
						egui::UiBuilder::new()
							.id_salt("command-content")
							.max_rect(content_rect),
					);
					body.set_clip_rect(content_rect);
					body.spacing_mut().item_spacing.y = 0.0;
					let (heading, _) = body.allocate_exact_size(
						egui::vec2(body.available_width(), HEADING),
						egui::Sense::hover(),
					);
					let title = crate::i18n::translate_args(
						"slash-commands-matching",
						&[("query", self.query.as_deref().unwrap_or_default())],
					)
					.to_uppercase();
					let mut label = body.new_child(egui::UiBuilder::new().max_rect(
						egui::Rect::from_min_max(heading.min + egui::vec2(10.0, 0.0), heading.max),
					));
					label.add(
						egui::Label::new(design::semibold(ui, title, 12.0).color(colors.muted))
							.truncate(),
					);
					let follow = std::mem::take(&mut self.follow);
					egui::ScrollArea::vertical()
						.id_salt("command-results")
						.max_height(content_rect.height() - HEADING)
						.auto_shrink([false, false])
						.show(&mut body, |ui| {
							if pending {
								command_placeholders(ui, true);
							}
							for (index, item) in self.items.iter().enumerate() {
								let response = command_row(
									ui,
									item,
									index == self.selected,
									Some((avatars, state.demo)),
								);
								if follow && index == self.selected {
									response.scroll_to_me(None);
								}
								if response.clicked() {
									picked = Some(item.clone());
								}
							}
							if self.items.is_empty() && !pending {
								empty_row(ui);
							}
						});
					if footer {
						self.footer(ui, rect, state, channel);
					}
					return;
				}
				let rail_rect =
					egui::Rect::from_min_size(rect.min, egui::vec2(RAIL, height - footer_height));
				ui.painter().rect_filled(
					rail_rect.shrink(1.0),
					egui::CornerRadius {
						nw: 7,
						sw: if footer { 0 } else { 7 },
						..Default::default()
					},
					colors.base,
				);
				let mut rail = ui.new_child(
					egui::UiBuilder::new()
						.id_salt("command-rail")
						.max_rect(rail_rect.shrink2(egui::vec2(8.0, 8.0))),
				);
				rail.set_clip_rect(rail_rect.shrink(1.0));
				rail.spacing_mut().item_spacing.y = 6.0;
				let mut filter = self.filter;
				if rail_button(
					&mut rail,
					Filter::All,
					filter,
					None,
					&crate::i18n::translate("slash-commands-all-commands"),
					avatars,
					state.demo,
				)
				.clicked()
				{
					filter = Filter::All;
				}
				egui::ScrollArea::vertical()
					.id_salt("command-apps")
					.max_height((rail_rect.height() - 62.0).max(24.0))
					.auto_shrink([false, true])
					.scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
					.show(&mut rail, |ui| {
						let mut seen = std::collections::BTreeSet::new();
						for command in &state.application_commands.commands {
							if !self.applications.contains(&command.application_id)
								|| !seen.insert(command.application_id)
							{
								continue;
							}
							let target = Filter::Application(command.application_id);
							if rail_button(
								ui,
								target,
								filter,
								command.application_icon.as_deref(),
								&command.application_name,
								avatars,
								state.demo,
							)
							.clicked()
							{
								filter = target;
							}
						}
						ui.separator();
						if rail_button(
							ui,
							Filter::Builtins,
							filter,
							None,
							&crate::i18n::translate("slash-commands-built-in"),
							avatars,
							state.demo,
						)
						.clicked()
						{
							filter = Filter::Builtins;
						}
					});
				if filter != self.filter {
					self.filter = filter;
					self.selected = 0;
					self.follow = true;
					self.rebuild(state);
				}
				let content_rect = egui::Rect::from_min_max(
					rect.min + egui::vec2(RAIL + 6.0, 6.0),
					rect.max - egui::vec2(6.0, 4.0 + footer_height),
				);
				let mut body = ui.new_child(
					egui::UiBuilder::new()
						.id_salt("command-content")
						.max_rect(content_rect),
				);
				body.set_clip_rect(content_rect);
				body.spacing_mut().item_spacing.y = 0.0;
				let follow = std::mem::take(&mut self.follow);
				egui::ScrollArea::vertical()
					.id_salt("command-results")
					.max_height(content_rect.height())
					.auto_shrink([false, false])
					.show(&mut body, |ui| {
						if pending {
							command_placeholders(ui, false);
						}
						let mut previous = None;
						for (index, item) in self.items.iter().enumerate() {
							if previous != Some(item.application_id) {
								if index > 0 || pending {
									ui.add_space(6.0);
								}
								let (heading, _) = ui.allocate_exact_size(
									egui::vec2(ui.available_width(), HEADING),
									egui::Sense::hover(),
								);
								let icon_rect = egui::Rect::from_min_size(
									heading.min + egui::vec2(10.0, 7.0),
									egui::Vec2::splat(16.0),
								);
								command_icon(
									ui,
									icon_rect,
									item.application_id
										.map_or(Filter::Builtins, Filter::Application),
									item.icon.as_deref(),
									avatars,
									state.demo,
									&item.application,
								);
								let mut label = ui.new_child(
									egui::UiBuilder::new()
										.max_rect(egui::Rect::from_min_max(
											heading.min + egui::vec2(34.0, 0.0),
											heading.max,
										))
										.layout(egui::Layout::left_to_right(egui::Align::Center)),
								);
								label.add(
									egui::Label::new(
										design::semibold(ui, item.application.to_uppercase(), 12.0)
											.color(colors.muted),
									)
									.truncate(),
								);
								previous = Some(item.application_id);
							}
							let response = command_row(ui, item, index == self.selected, None);
							if follow && index == self.selected {
								response.scroll_to_me(None);
							}
							if response.clicked() {
								picked = Some(item.clone());
							}
						}
						if self.items.is_empty() && !pending {
							empty_row(ui);
						}
					});
				if footer {
					self.footer(ui, rect, state, channel);
				}
			});
		self.rect = Some(response.response.rect);
		picked
	}
	/// Failure states only; a healthy or loading list needs no chrome below it.
	fn footer(&mut self, ui: &mut egui::Ui, rect: egui::Rect, state: &State, channel: Id) {
		let colors = design::palette(ui);
		let footer_rect = egui::Rect::from_min_max(
			egui::pos2(rect.left() + 1.0, rect.bottom() - FOOTER),
			rect.max - egui::vec2(1.0, 1.0),
		);
		ui.painter().rect_filled(
			footer_rect,
			egui::CornerRadius {
				sw: 7,
				se: 7,
				..Default::default()
			},
			colors.base,
		);
		let mut body = ui.new_child(
			egui::UiBuilder::new()
				.id_salt("command-footer")
				.max_rect(footer_rect.shrink2(egui::vec2(12.0, 0.0)))
				.layout(egui::Layout::left_to_right(egui::Align::Center)),
		);
		body.set_clip_rect(footer_rect);
		body.spacing_mut().item_spacing.x = 8.0;
		let Some(hint) = self
			.error
			.or(state.application_commands.error)
			.or(state.application_commands.partial)
		else {
			return;
		};
		if !state.application_commands.loading
			&& state.can_request_application_commands(channel)
			&& icons::button(
				&mut body,
				icons::Icon::Reload,
				18.0,
				&crate::i18n::translate("slash-commands-footer-refresh-application-commands"),
			)
			.clicked()
		{
			self.retry = true;
		}
		let mut hover = command_error(hint);
		if let Some(partial) = state
			.application_commands
			.partial
			.filter(|partial| *partial != hint)
		{
			hover.push('\n');
			hover.push_str(&command_error(partial));
		}
		let hint = command_error(hint);
		body.add(
			egui::Label::new(egui::RichText::new(&hint).size(12.0).color(colors.danger)).truncate(),
		)
		.on_hover_text(hover);
	}
	/// The active application's icon replaces the attach button, as in the official client.
	pub fn composer_badge(&self, ui: &mut egui::Ui, state: &State, avatars: &mut Avatars) -> bool {
		let Some(active) = self.active.as_ref() else {
			return false;
		};
		let Some(command) = state
			.application_commands
			.commands
			.iter()
			.find(|command| command.id == active.id)
		else {
			return false;
		};
		let (rect, response) =
			ui.allocate_exact_size(egui::Vec2::splat(28.0), egui::Sense::hover());
		command_icon(
			ui,
			rect,
			Filter::Application(command.application_id),
			command.application_icon.as_deref(),
			avatars,
			state.demo,
			&command.application_name,
		);
		response.on_hover_text(&command.application_name);
		true
	}
	pub fn can_submit(&self, state: &State, channel: Id) -> bool {
		self.active.as_ref().is_some_and(|active| {
			!state.interactions.busy()
				&& state.interactions.modal.is_none()
				// Same gate as core's slash preparation (Enter): a partial guild
				// catalog, an invalidated (`stale`) catalog, a failed one or an
				// uncovered/loading catalog needs Refresh first, while a partial
				// DM account-index fallback stays submittable.
				&& state.slash_catalog_ready(channel)
				&& state.application_commands.commands.iter().any(|command| {
					command.id == active.id
						&& state.can_use_application_command(channel, command)
						&& command.options_at(&active.path).is_ok_and(|options| {
							!options.iter().any(|option| {
								option.kind == 11
									&& option.required
									&& !active.values.iter().any(|(name, value)| {
										name == &option.name && value.parse::<usize>().is_ok()
									})
							})
						})
				})
		})
	}
	/// Replace the draft editor with a command token and compact, wrapping argument chips.
	pub fn composer(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		channel: Id,
		bindings: &model::Keybinds,
	) -> String {
		self.argument_rect = None;
		self.user_picker.open = false;
		let submit_failed = self.error.is_some();
		let Some(active) = self.active.as_mut() else {
			return String::new();
		};
		let mut member_query = String::new();
		let command = state
			.application_commands
			.commands
			.iter()
			.find(|command| command.id == active.id);
		let allowed =
			command.is_some_and(|command| state.can_use_application_command(channel, command));
		let options = command.and_then(|command| command.options_at(&active.path).ok());
		if !allowed {
			self.user_picker = UserPicker::default();
		}
		if allowed && let Some(options) = options {
			active
				.values
				.retain(|(name, _)| options.iter().any(|option| option.name == *name));
		}
		let colors = design::palette(ui);
		let width = ui.available_width();
		let focus_first = allowed && std::mem::take(&mut self.focus_argument);
		let mut back = false;
		let response = egui::ScrollArea::vertical()
			.id_salt(("inline-arguments", channel, active.id))
			.max_height(112.0)
			// Request room from the bottom panel; auto-shrink keeps short commands compact.
			.min_scrolled_height(112.0)
			.auto_shrink([false, true])
			.show(ui, |ui| {
				ui.horizontal_wrapped(|ui| {
					// Discord separates the command token and its argument chips by 12px.
					ui.spacing_mut().item_spacing = egui::vec2(12.0, 6.0);
					let name_id = egui::Id::unique(("slash-command", channel, active.id));
					let no_options = options.is_some_and(<[_]>::is_empty);
					let name_submit = no_options
						&& allowed
						&& ui.memory(|memory| memory.has_focus(name_id))
						&& inline_submit(ui, bindings);
					let mut name_job = egui::text::LayoutJob::simple_singleline(
						format!("/{}", active.name),
						egui::FontId::new(15.0, design::semibold_family(ui.ctx())),
						colors.text_strong,
					);
					name_job.wrap.max_width = (width - 12.0).max(1.0);
					name_job.wrap.max_rows = 1;
					let galley = ui.fonts_mut(|fonts| fonts.layout_job(name_job));
					let (rect, _) = ui.allocate_exact_size(
						egui::vec2((galley.size().x + 12.0).min(width), CHIP),
						egui::Sense::hover(),
					);
					let name = ui.interact(rect, name_id, egui::Sense::click());
					if name.hovered() || name.has_focus() {
						ui.painter().rect_filled(rect, 6, colors.hover);
					}
					ui.painter().galley(
						rect.min + egui::vec2(6.0, (rect.height() - galley.size().y) * 0.5),
						galley,
						colors.text_strong,
					);
					if no_options && allowed {
						if focus_first {
							name.request_focus();
						}
						self.run |= name_submit;
					}
					back = name.clicked() && !name_submit;
					name.widget_info(|| {
						egui::WidgetInfo::labeled(
							egui::Role::Button,
							true,
							format!(
								"/{} · {}",
								active.name,
								crate::i18n::translate(
									"slash-commands-composer-choose-a-different-command"
								)
							),
						)
					});
					name.on_hover_text(format!(
						"/{} · {}",
						active.name,
						crate::i18n::translate(
							"slash-commands-composer-choose-a-different-command"
						)
					));
					if !allowed {
						ui.add(
							egui::Label::new(
								egui::RichText::new(command_error(if command.is_some() {
									NO_PERMISSION
								} else {
									"slash-commands-composer-command-unavailable-your-arguments-are-kept"
								}))
								.color(colors.muted),
							)
							.truncate(),
						);
						return;
					}
					for (index, option) in options.unwrap_or_default().iter().enumerate() {
						if !active.values.iter().any(|(name, _)| *name == option.name) {
							active.values.push((option.name.clone(), String::new()));
						}
						let value = &mut active
							.values
							.iter_mut()
							.find(|(name, _)| *name == option.name)
							.unwrap()
							.1;
						// Two-tone chip: the option name on a lighter segment, its value on a
						// darker one; the focused chip gets a hairline ring.
						let label = option.name.as_str();
						let label_font = egui::FontId::new(14.0, design::medium_family(ui.ctx()));
						let label_width = ui
							.fonts_mut(|fonts| {
								fonts.layout_no_wrap(
									label.to_owned(),
									label_font.clone(),
									colors.text,
								)
							})
							.size()
							.x
							.min(140.0);
						// Size the value segment for what the control shows: the chosen label
						// and arrow for choice/boolean/mention controls, the text otherwise.
						let shown = if !option.choices.is_empty() || option.kind == 5 {
							option
								.choices
								.iter()
								.find(|choice| value_text(&choice.value) == *value)
								.map_or_else(
									|| {
										if value.is_empty() {
											crate::i18n::translate("slash-commands-argument-choose")
												.chars()
												.count()
										} else {
											value.chars().count()
										}
									},
									|choice| choice.name.chars().count(),
								)
								+ 3
						} else if matches!(option.kind, 6..=9) {
							value.chars().count().max(
								crate::i18n::translate("slash-commands-argument-id-or-choose")
									.chars()
									.count(),
							) + 3
						} else {
							value.chars().count()
						};
						let value_width = (shown as f32 * 7.5 + 30.0).clamp(60.0, 220.0);
						let label_span = label_width + 20.0;
						let chip_width = (label_span + value_width).min(width);
						let id =
							egui::Id::unique(("slash-argument", channel, active.id, &option.name));
						let had_focus = ui.memory(|memory| memory.has_focus(id));
						// Discord rings the offending chip in red: a value outside its limits,
						// or a required value still missing after a submission attempt.
						let user_argument = option.kind == 6 && option.choices.is_empty();
						// Free text offers member mentions after `@`, like Discord's string fields.
						if option.kind == 11 {
							let key = format!("{}:{}", active.key, option.name);
							if let Some((_, selected)) = self.files.iter().find(|(k, _)| k == &key)
							{
								if selected.is_empty() {
									value.clear();
								} else {
									*value = selected[0].0.to_string();
								}
							}
						}
						let picker = if user_argument {
							Some(PickerTarget::Id)
						} else if option.kind == 3 && option.choices.is_empty() {
							Some(PickerTarget::Mention {
								char_limit: usize::from(option.max_length.unwrap_or(6000))
									.min(6000),
							})
						} else {
							None
						};
						let invalid = (option.problem(value).is_some()
							&& (!user_argument || !had_focus || submit_failed))
							|| (value.is_empty() && option.required && submit_failed);
						ui.allocate_ui_with_layout(
							egui::vec2(chip_width, CHIP),
							egui::Layout::left_to_right(egui::Align::Center),
							|ui| {
								let rect = egui::Rect::from_min_size(
									ui.max_rect().min,
									egui::vec2(chip_width, CHIP),
								);
								let painter = ui.painter();
								// The value sinks below the composer surface; the label sits above it.
								let value_fill = if ui.visuals().dark_mode {
									colors.base
								} else {
									colors.chat
								};
								painter.rect_filled(rect, 6, value_fill);
								painter.rect_filled(
									egui::Rect::from_min_size(
										rect.min,
										egui::vec2(label_span, CHIP),
									),
									egui::CornerRadius {
										nw: 6,
										sw: 6,
										..Default::default()
									},
									colors.hover,
								);
								if invalid || had_focus {
									painter.rect_stroke(
										rect,
										6,
										egui::Stroke::new(
											1.0,
											if invalid { colors.danger } else { colors.muted },
										),
										egui::StrokeKind::Inside,
									);
								}
								ui.set_max_width(chip_width - 8.0);
								ui.spacing_mut().item_spacing.x = 0.0;
								// Choice and mention controls sit flat on the value segment.
								let widgets = &mut ui.visuals_mut().widgets;
								widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
								widgets.inactive.bg_stroke = egui::Stroke::NONE;
								widgets.hovered.bg_stroke = egui::Stroke::NONE;
								widgets.active.bg_stroke = egui::Stroke::NONE;
								widgets.open.bg_stroke = egui::Stroke::NONE;
								ui.add_space(10.0);
								ui.add_sized(
									egui::vec2(label_width, CHIP),
									egui::Label::new(
										egui::RichText::new(label).font(label_font).color(
											if option.required {
												colors.text
											} else {
												colors.muted
											},
										),
									)
									.truncate(),
								)
								.on_hover_text(&option.description);
								ui.add_space(18.0);
								let response = if let Some(target) = picker {
									let (response, submit, query) = self
										.user_picker
										.show(ui, value, state, channel, id, bindings, target);
									self.run |= submit;
									if let Some(query) = query {
										member_query = query;
									}
									response
								} else {
									if had_focus
										&& option.choices.is_empty()
										&& option.kind != 5
										&& inline_submit(ui, bindings)
									{
										self.run = true;
									}
									argument(ui, option, value, state, channel, id)
								};
								if focus_first && index == 0 {
									response.request_focus();
								}
								if response.gained_focus() || (focus_first && index == 0) {
									response.scroll_to_me(None);
								}
								if response.has_focus() || response.hovered() {
									self.focused_option = index;
									if option.autocomplete && option.choices.is_empty() {
										let key = (
											active.id,
											active.path.clone(),
											option.name.clone(),
											value.clone(),
										);
										if self.autocomplete_key.as_ref() != Some(&key) {
											self.autocomplete_key = Some(key);
											self.autocomplete_due = Some(
												std::time::Instant::now()
													+ std::time::Duration::from_millis(300),
											);
										}
									}
									if let Some(name) = ui.data_mut(|data| {
										data.remove_temp::<String>(
											id.with(("slash-attachment", option.name.clone())),
										)
									}) {
										self.file_request =
											Some(format!("{}:{}", active.key, name));
									}
									if let Some(name) =
										ui.data_mut(|data| {
											data.remove_temp::<String>(id.with((
												"slash-attachment-remove",
												option.name.clone(),
											)))
										}) {
										let custom_id = format!("{}:{}", active.key, name);
										self.files.retain(|(k, _)| k != &custom_id);
										self.file_removal = Some(custom_id);
									}
								}
							},
						);
					}
				})
			});
		self.argument_rect = Some(response.inner_rect);
		if back {
			self.active = None;
			self.error = None;
			self.dismissed = false;
			self.focus_argument = false;
			self.user_picker = UserPicker::default();
			self.files.clear();
			self.autocomplete_due = None;
			self.autocomplete_open = false;
			self.autocomplete_key = None;
			self.autocomplete_clear = true;
			self.autocomplete_accept = false;
			self.autocomplete_move = 0;
			self.autocomplete_selected = None;
			member_query.clear();
		}
		member_query
	}
	fn help(&mut self, ui: &mut egui::Ui, state: &State, channel: Id) {
		let Some(active) = self.active.as_ref() else {
			return;
		};
		let command = state
			.application_commands
			.commands
			.iter()
			.find(|command| command.id == active.id);
		let option = command
			.and_then(|command| command.options_at(&active.path).ok())
			.and_then(|options| options.get(self.focused_option));
		let colors = design::palette(ui);
		// One line, as in the official client: the focused argument's name, then its
		// description. Problems replace the description instead of stacking below it.
		let error = if command
			.is_some_and(|command| !state.can_use_application_command(channel, command))
		{
			Some(NO_PERMISSION)
		} else {
			self.error.or(state.interactions.error)
		};
		let title = option.map_or(active.name.as_str(), |option| option.name.as_str());
		ui.add(
			egui::Label::new(design::semibold(ui, title, 15.0).color(colors.text_strong))
				.truncate(),
		);
		// The focused argument's own problem beats the generic submission error.
		let problem = option.and_then(|option| {
			active
				.values
				.iter()
				.find(|(name, _)| *name == option.name)
				.and_then(|(_, value)| option.problem(value))
		});
		let error = error.filter(|_| problem.is_none());
		// Only Serein's own fallbacks are catalog keys; application text is shown as sent.
		let waiting = crate::i18n::translate("slash-commands-waiting-for-application");
		let attachments = crate::i18n::translate(
			"slash-commands-argument-attachment-arguments-are-not-supported-yet",
		);
		let unavailable = crate::i18n::translate("slash-commands-unavailable-arguments-kept");
		let error_text = error.map(command_error);
		let (detail, color) = if let Some(problem) = problem.as_deref() {
			(problem, colors.danger)
		} else if let Some(error) = error_text.as_deref() {
			(error, colors.danger)
		} else if state.interactions.busy() {
			(waiting.as_str(), colors.muted)
		} else if option.is_some_and(|option| option.kind == 11) {
			(attachments.as_str(), colors.warning)
		} else {
			(
				option
					.map(|option| option.description.as_str())
					.or_else(|| command.map(|command| command.description.as_str()))
					.unwrap_or(&unavailable),
				colors.muted,
			)
		};
		let detail = if error.is_none() && option.is_some_and(|option| !option.required) {
			crate::i18n::translate_args("slash-commands-optional-detail", &[("detail", detail)])
		} else {
			detail.to_owned()
		};
		ui.add(egui::Label::new(egui::RichText::new(&detail).size(15.0).color(color)).truncate())
			.on_hover_text(detail);
	}
}

fn inline_submit(ui: &egui::Ui, bindings: &model::Keybinds) -> bool {
	!egui::Popup::is_any_open(ui.ctx())
		&& ui.input_mut(|input| {
			!input.events.iter().any(crate::ime_updates_text)
				&& bindings
					.chords(model::KeybindAction::SendMessage)
					.any(|chord| crate::keybinds::pressed_exact(input, chord))
		})
}

fn rail_button(
	ui: &mut egui::Ui,
	target: Filter,
	selected: Filter,
	icon: Option<&str>,
	label: &str,
	avatars: &mut Avatars,
	demo: bool,
) -> egui::Response {
	let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(40.0), egui::Sense::click());
	let colors = design::palette(ui);
	if target == selected || response.hovered() {
		ui.painter().rect_filled(rect, 10, colors.hover);
	}
	if target == selected {
		ui.painter().rect_filled(
			egui::Rect::from_min_size(rect.min - egui::vec2(7.0, -10.0), egui::vec2(3.0, 20.0)),
			2,
			colors.text_strong,
		);
	}
	command_icon(ui, rect.shrink(5.0), target, icon, avatars, demo, label);
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
	response.on_hover_text(label)
}

fn command_icon(
	ui: &mut egui::Ui,
	rect: egui::Rect,
	source: Filter,
	icon: Option<&str>,
	avatars: &mut Avatars,
	demo: bool,
	label: &str,
) {
	let colors = design::palette(ui);
	match source {
		Filter::All => {
			for y in 0..2 {
				for x in 0..2 {
					let size = rect.width() * 0.32;
					let min = rect.min
						+ rect.size() * 0.1
						+ egui::vec2(x as f32, y as f32) * rect.width() * 0.48;
					ui.painter().rect_filled(
						egui::Rect::from_min_size(min, egui::Vec2::splat(size)),
						2,
						colors.text,
					);
				}
			}
		}
		Filter::Builtins => {
			ui.painter().rect_filled(rect.shrink(2.0), 3, colors.text);
			ui.painter().line_segment(
				[
					rect.min + rect.size() * egui::vec2(0.65, 0.22),
					rect.min + rect.size() * egui::vec2(0.35, 0.78),
				],
				egui::Stroke::new(rect.width() * 0.14, colors.base),
			);
		}
		Filter::Application(id) => {
			if let Some(hash) = icon {
				let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
				avatars.show_icon(
					&mut child,
					Some(format!("application-icon-{id}-{hash}")),
					rect.width(),
					demo,
					label,
				);
			} else {
				icons::paint(
					ui.painter(),
					icons::Icon::GameController,
					rect.shrink(2.0),
					colors.text,
				);
			}
		}
	}
}

/// Placeholder rows for application commands still loading. A flat list gives each row its
/// application icon; a grouped one leads them with a group heading instead.
fn command_placeholders(ui: &mut egui::Ui, flat: bool) {
	if !flat {
		crate::skeleton::custom(
			ui,
			"",
			egui::vec2(ui.available_width(), HEADING),
			|painter, rect, fill| {
				let icon = egui::Rect::from_min_size(
					rect.min + egui::vec2(10.0, 7.0),
					egui::Vec2::splat(16.0),
				);
				crate::skeleton::block(painter, fill, icon, 4.0);
				crate::skeleton::bar(
					painter,
					fill,
					egui::pos2(rect.left() + 34.0, icon.center().y - 5.0),
					egui::vec2(96.0, 10.0),
				);
			},
		);
	}
	crate::skeleton::rows(
		ui,
		&crate::i18n::translate("slash-commands-list-loading-application-commands"),
		crate::skeleton::Row {
			height: ROW,
			avatar: if flat { 36.0 } else { 0.0 },
			square: true,
			lines: 2,
			inset: 12.0,
		},
		PLACEHOLDER_ROWS,
	);
}

fn empty_row(ui: &mut egui::Ui) {
	let (rect, _) =
		ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW), egui::Sense::hover());
	ui.painter().text(
		rect.center(),
		egui::Align2::CENTER_CENTER,
		crate::i18n::translate("slash-commands-no-commands-match"),
		egui::FontId::proportional(14.0),
		design::palette(ui).muted,
	);
}

/// `icon` paints the source application beside the row; grouped lists carry it in the heading.
fn command_row(
	ui: &mut egui::Ui,
	item: &Pick,
	selected: bool,
	icon: Option<(&mut Avatars, bool)>,
) -> egui::Response {
	let colors = design::palette(ui);
	let (rect, response) =
		ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW), egui::Sense::click());
	if !ui.is_rect_visible(rect) {
		return response;
	}
	if selected || response.hovered() {
		ui.painter().rect_filled(
			rect.shrink2(egui::vec2(0.0, 1.0)),
			6,
			if selected {
				colors.selected
			} else {
				colors.hover
			},
		);
	}
	let text_left = if icon.is_some() { 60.0 } else { 12.0 };
	if let Some((avatars, demo)) = icon {
		let icon_rect = egui::Rect::from_min_size(
			rect.min + egui::vec2(12.0, (ROW - 36.0) * 0.5),
			egui::Vec2::splat(36.0),
		);
		command_icon(
			ui,
			icon_rect,
			item.application_id
				.map_or(Filter::Builtins, Filter::Application),
			item.icon.as_deref(),
			avatars,
			demo,
			&item.application,
		);
	}
	let source_width = (rect.width() * 0.26).min(160.0);
	let label_width = (rect.width() - text_left - source_width - 16.0).max(32.0);
	let mut name = egui::text::LayoutJob::simple_singleline(
		format!("/{}", item.name),
		egui::FontId::new(15.0, design::semibold_family(ui.ctx())),
		colors.text_strong,
	);
	name.wrap = egui::text::TextWrapping {
		max_width: label_width,
		max_rows: 1,
		break_anywhere: true,
		..Default::default()
	};
	let mut description = egui::text::LayoutJob::simple_singleline(
		item.description.clone(),
		egui::FontId::proportional(13.0),
		colors.muted,
	);
	description.wrap = egui::text::TextWrapping {
		max_width: label_width,
		max_rows: 1,
		break_anywhere: true,
		..Default::default()
	};
	ui.painter().galley(
		rect.min + egui::vec2(text_left, 9.0),
		ui.fonts_mut(|f| f.layout_job(name)),
		colors.text_strong,
	);
	ui.painter().galley(
		rect.min + egui::vec2(text_left, 30.0),
		ui.fonts_mut(|f| f.layout_job(description)),
		colors.muted,
	);
	let mut source = ui.new_child(
		egui::UiBuilder::new()
			.max_rect(egui::Rect::from_min_max(
				egui::pos2(rect.right() - source_width, rect.top()),
				rect.max - egui::vec2(12.0, 0.0),
			))
			.layout(egui::Layout::right_to_left(egui::Align::Center)),
	);
	source.add(
		egui::Label::new(
			egui::RichText::new(&item.application)
				.size(13.0)
				.color(colors.muted),
		)
		.truncate(),
	);
	response.widget_info(|| {
		egui::WidgetInfo::labeled(
			egui::Role::Button,
			true,
			format!(
				"/{} · {} · {}",
				item.name, item.description, item.application
			),
		)
	});
	let tooltip = slash_builtin::ALL
		.iter()
		.find(|entry| item.id.is_none() && entry.name == item.name)
		.map_or_else(
			|| item.description.clone(),
			|entry| format!("{}\n{}", item.description, entry.usage),
		);
	response.on_hover_text(tooltip)
}

fn value_text(value: &Value) -> String {
	match value {
		Value::String(value) => value.clone(),
		Value::Integer(value) => value.to_string(),
		Value::Number(value) => value.to_string(),
		Value::Boolean(value) => value.to_string(),
	}
}

/// What a picked user becomes in the field.
#[derive(Clone, Copy)]
enum PickerTarget {
	/// The whole value is the user's ID.
	Id,
	/// A trailing `@name` in free text becomes a `<@id>` mention.
	Mention { char_limit: usize },
}

#[derive(Default)]
struct UserPicker {
	field: Option<egui::Id>,
	query: String,
	selected: Option<(Id, usize)>,
	dismissed: bool,
	browse: bool,
	open: bool,
	popup_rect: Option<egui::Rect>,
}

impl UserPicker {
	#[allow(clippy::too_many_arguments)]
	fn show(
		&mut self,
		ui: &mut egui::Ui,
		value: &mut String,
		state: &State,
		channel: Id,
		id: egui::Id,
		bindings: &model::Keybinds,
		target: PickerTarget,
	) -> (egui::Response, bool, Option<String>) {
		let shown = self.show_field(ui, value, state, channel, id, bindings, target);
		// Hold Escape only while the list is open, so a second Escape still leaves the field.
		ui.memory_mut(|memory| memory.set_focus_lock_filter(id, user_picker_filter(self.open)));
		shown
	}

	#[allow(clippy::too_many_arguments)]
	fn show_field(
		&mut self,
		ui: &mut egui::Ui,
		value: &mut String,
		state: &State,
		channel: Id,
		id: egui::Id,
		bindings: &model::Keybinds,
		target: PickerTarget,
	) -> (egui::Response, bool, Option<String>) {
		let was_open = self.field == Some(id)
			&& self.popup_rect.is_some()
			&& ui.memory(|memory| memory.has_focus(id));
		// Take the list keys before the editor sees them: ArrowUp would move its caret to the start.
		let mut keys =
			was_open.then(|| ui.input_mut(|input| PickerKeys::take(input, &PICKER_KEYS)));
		let mention = matches!(target, PickerTarget::Mention { .. });
		let (response, browse) = ui
			.horizontal(|ui| {
				let text_color = design::palette(ui).text_strong;
				let edit = egui::TextEdit::singleline(value)
					.id(id)
					.frame(egui::Frame::NONE)
					.event_filter(user_picker_filter(was_open))
					.return_key(None);
				let edit = match target {
					PickerTarget::Id => edit
						.hint_text(crate::i18n::translate(
							"search-filters-user-picker-search-users",
						))
						.char_limit(65)
						.desired_width((ui.available_width() - 25.0).max(24.0)),
					PickerTarget::Mention { char_limit } => edit
						.font(egui::FontId::proportional(14.0))
						.text_color(text_color)
						.char_limit(char_limit)
						.desired_width(ui.available_width()),
				};
				let response = ui.add(edit);
				let browse = !mention
					&& ui
						.add(
							egui::Button::new("▾")
								.sense(egui::Sense::click() - egui::Sense::FOCUSABLE),
						)
						.on_hover_text(crate::i18n::translate(
							"search-filters-user-picker-search-users",
						))
						.clicked();
				(response, browse)
			})
			.inner;

		let pointer_in_popup = self.field == Some(id)
			&& self.popup_rect.is_some_and(|rect| {
				ui.input(|input| {
					let pointer = &input.pointer;
					(pointer.any_down() || pointer.any_released())
						&& pointer.interact_pos().is_some_and(|pos| rect.contains(pos))
				})
			});
		// A click in the popup must keep the text field alive through release.
		if ui.is_enabled() && (browse || pointer_in_popup) {
			response.request_focus();
		}
		if !ui.is_enabled() || !response.has_focus() {
			if self.field == Some(id) {
				*self = Self::default();
			}
			return (response, false, None);
		}
		if self.field != Some(id) {
			*self = Self {
				field: Some(id),
				..Self::default()
			};
		}
		self.open = false;
		let valid_id = !mention && value.parse::<Id>().is_ok();
		let raw = value.trim();
		// In free text only the trailing word is being typed; `@` there starts a mention.
		let mention_at = mention
			.then(|| {
				let start = value
					.char_indices()
					.rev()
					.find(|(_, c)| c.is_whitespace())
					.map_or(0, |(at, c)| at + c.len_utf8());
				value[start..].starts_with('@').then_some(start)
			})
			.flatten();
		let typed = match mention_at {
			Some(start) => &value[start + 1..],
			None if mention => "",
			None => raw.strip_prefix('@').unwrap_or(raw).trim(),
		};
		if response.changed() || self.query != typed {
			self.query = typed.to_owned();
			self.selected = None;
			self.dismissed = false;
			self.browse = false;
		}
		if browse {
			self.browse = !self.browse;
			self.dismissed = !self.browse;
		}
		let searching = if mention {
			mention_at.is_some()
		} else {
			!raw.is_empty() && !valid_id
		};
		let closed = self.dismissed || (!searching && !self.browse);
		let keyboard_browse = !mention
			&& closed
			&& !response.changed()
			&& match keys.as_mut() {
				Some(keys) => keys.take_first(egui::Key::ArrowDown),
				None => ui
					.input_mut(|input| PickerKeys::take(input, &[egui::Key::ArrowDown]))
					.take_first(egui::Key::ArrowDown),
			};
		if keyboard_browse {
			self.browse = true;
			self.dismissed = false;
			self.selected = None;
		} else if closed {
			self.popup_rect = None;
			// A dismissed `@name` is still valid free text; a name is not a valid user ID.
			let submit =
				(mention || !searching) && !response.changed() && inline_submit(ui, bindings);
			return (response, submit, None);
		}

		// The arrow can browse known users even when a numeric ID is already entered.
		let query = if valid_id { "" } else { typed };
		let local_query = query.to_lowercase();
		let remote = mentions::searched_members(state, channel, Some(query));
		let source = mentions::MentionSource { state, channel };
		// Remote rows join after the bounded local list so late results cannot evict a local match.
		let mut users = mentions::known_users_with_search(state, channel, &[]);
		for member in remote {
			if !users.iter().any(|user| user.id == member.user.id) {
				users.push(member.user.clone());
			}
		}
		let mut candidates: Vec<_> = users
			.into_iter()
			.filter_map(|user| {
				let member = remote.iter().find(|member| member.user.id == user.id);
				let label = member
					.and_then(|member| member.nick.as_deref())
					.filter(|nick| !nick.is_empty())
					.map_or_else(
						|| {
							mentions::mention_label(
								user.id,
								std::slice::from_ref(&user),
								Some(&source),
							)
						},
						|nick| format!("@{nick}"),
					);
				let rank = [
					label.strip_prefix('@').unwrap_or(&label),
					&user.name,
					state.user_display_name(&user),
				]
				.into_iter()
				.filter_map(|name| mentions::rank(&local_query, name, user.id))
				.min()
				.or_else(|| member.map(|_| 2))?;
				Some((rank, label, user))
			})
			.collect();
		candidates.sort_unstable_by(|a, b| (a.0, &a.1, a.2.id).cmp(&(b.0, &b.1, b.2.id)));
		let previous = self.selected;
		let mut index =
			previous.and_then(|(id, _)| candidates.iter().position(|item| item.2.id == id));
		if !query.is_empty() {
			const SUGGESTIONS: usize = 32;
			// Keep the user's existing choice available even when late results rank above it.
			if let Some(row) = index.filter(|row| *row >= SUGGESTIONS) {
				candidates.swap(row, SUGGESTIONS - 1);
				index = Some(SUGGESTIONS - 1);
			}
			candidates.truncate(SUGGESTIONS);
		}
		let mut pick = None;
		let keys =
			keys.unwrap_or_else(|| ui.input_mut(|input| PickerKeys::take(input, &PICKER_KEYS)));
		let len = candidates.len();
		if keyboard_browse && len != 0 {
			index = Some(index.map_or(0, |index| (index + 1) % len));
		}
		// Apply keys in arrival order so Enter accepts the row highlighted when it was pressed.
		for key in keys.0 {
			match key {
				egui::Key::Escape => {
					self.dismissed = true;
					self.browse = false;
					break;
				}
				egui::Key::ArrowDown if len != 0 => {
					index = Some(index.map_or(0, |index| (index + 1) % len));
				}
				egui::Key::ArrowUp if len != 0 => {
					index = Some(index.map_or(len - 1, |index| (index + len - 1) % len));
				}
				egui::Key::Enter if len != 0 && !keyboard_browse && !response.changed() => {
					pick = index.map(|index| candidates[index].2.id);
					break;
				}
				_ => {}
			}
		}
		if self.dismissed {
			self.popup_rect = None;
			return (response, false, None);
		}
		// Present a replacement highlight before Enter can accept a different identity.
		self.selected = index
			.or_else(|| (!query.is_empty() || previous.is_some()).then_some(0))
			.and_then(|row| candidates.get(row).map(|item| (item.2.id, row)));
		let moved = self.selected != previous;
		let lookup = !query.is_empty()
			&& query.chars().count() <= 64
			&& !query.chars().any(char::is_control)
			&& state.gateway_connected
			&& state.selected == Some(channel)
			&& state.can_view(channel)
			&& state
				.channel(channel)
				.is_some_and(|channel| channel.guild.is_some());
		let search = &state.member_search[0];
		let current = search
			.request
			.as_ref()
			.is_some_and(|request| request.channel == channel && request.query == query);
		if pick.is_none() {
			let ctx = ui.ctx();
			let width = (ctx.content_rect().width() - 16.0).clamp(24.0, 280.0);
			self.popup_rect = egui::Popup::from_response(&response)
				.id(id.with("users"))
				.open(true)
				.align(egui::RectAlign::TOP_START)
				.gap(4.0)
				.width(width)
				.show(|ui| {
					ui.set_width(width);
					if candidates.is_empty() {
						let label = if current && let Some(error) = search.error {
							crate::i18n::translate_if_key(error)
						} else if lookup && (!current || !search.finished) {
							crate::i18n::translate("search-pane-searching")
						} else {
							crate::i18n::translate("search-filters-user-picker-no-matching-users")
						};
						ui.add(egui::Label::new(label).wrap());
					}
					egui::ScrollArea::vertical()
						.max_height(180.0)
						.show(ui, |ui| {
							for (_, label, user) in &candidates {
								let text = if label.strip_prefix('@') == Some(&user.name) {
									label.clone()
								} else {
									format!("{label} · @{}", user.name)
								};
								let selected = self.selected.is_some_and(|(id, _)| id == user.id);
								let row = ui
									.push_id(user.id, |ui| {
										ui.add(
											egui::Button::selectable(selected, text)
												.sense(
													egui::Sense::click() - egui::Sense::FOCUSABLE,
												)
												.truncate(),
										)
									})
									.inner;
								if selected && moved {
									row.scroll_to_me(None);
								}
								if row.clicked() {
									pick = Some(user.id);
								}
							}
						});
				})
				.map(|popup| popup.response.rect);
		}
		if let Some(user) = pick {
			match mention_at {
				Some(start) => {
					value.truncate(start);
					value.push_str(&format!("<@{user}>"));
				}
				None => *value = user.to_string(),
			}
			*self = Self::default();
			response.request_focus();
			return (response, false, None);
		}
		self.open = true;
		(response, false, lookup.then(|| query.to_owned()))
	}
}

fn user_picker_filter(open: bool) -> egui::EventFilter {
	egui::EventFilter {
		escape: open,
		horizontal_arrows: true,
		vertical_arrows: true,
		..Default::default()
	}
}

const PICKER_KEYS: [egui::Key; 4] = [
	egui::Key::Escape,
	egui::Key::ArrowDown,
	egui::Key::ArrowUp,
	egui::Key::Enter,
];

/// Unmodified picker key presses, in the order they arrived this frame.
struct PickerKeys(Vec<egui::Key>);

impl PickerKeys {
	fn take(input: &mut egui::InputState, wanted: &[egui::Key]) -> Self {
		let mut keys = Vec::new();
		// Leave keyboard handling to the text editor during an IME composition.
		if input.events.iter().any(crate::ime_updates_text) {
			return Self(keys);
		}
		input.events.retain(|event| match event {
			egui::Event::Key {
				key,
				pressed: true,
				modifiers,
				..
			} if wanted.contains(key) && *modifiers == egui::Modifiers::NONE => {
				keys.push(*key);
				false
			}
			_ => true,
		});
		Self(keys)
	}

	fn take_first(&mut self, key: egui::Key) -> bool {
		let found = self.0.iter().position(|pressed| *pressed == key);
		found.map(|at| self.0.remove(at)).is_some()
	}
}

fn argument(
	ui: &mut egui::Ui,
	option: &CommandOption,
	value: &mut String,
	state: &State,
	channel: Id,
	id: egui::Id,
) -> egui::Response {
	if !option.choices.is_empty() || option.kind == 5 {
		let label = option
			.choices
			.iter()
			.find(|choice| value_text(&choice.value) == *value)
			.map_or(value.as_str(), |choice| choice.name.as_str());
		crate::design::Select::from_id_salt(id)
			.width(ui.available_width())
			.selected_text(crate::i18n::translate_if_key(
				&(if label.is_empty() {
					crate::i18n::translate("slash-commands-argument-choose")
				} else {
					label.to_owned()
				}),
			))
			.show_ui(ui, |ui| {
				ui.selectable_value(
					value,
					String::new(),
					crate::i18n::translate("slash-commands-argument-not-set"),
				);
				if option.kind == 5 {
					ui.selectable_value(
						value,
						"true".into(),
						crate::i18n::translate("slash-commands-argument-true"),
					);
					ui.selectable_value(
						value,
						"false".into(),
						crate::i18n::translate("slash-commands-argument-false"),
					);
				}
				for choice in &option.choices {
					ui.selectable_value(value, value_text(&choice.value), &choice.name);
				}
			})
			.response
	} else if matches!(option.kind, 6..=9) {
		ui.horizontal(|ui| {
			let response = ui.add(
				egui::TextEdit::singleline(value)
					.id(id)
					.frame(egui::Frame::NONE)
					.hint_text(crate::i18n::translate(
						"slash-commands-argument-id-or-choose",
					))
					.char_limit(22)
					.desired_width((ui.available_width() - 25.0).max(24.0)),
			);
			let choose = icons::button(
				ui,
				icons::Icon::ChevronDown,
				22.0,
				&crate::i18n::translate("slash-commands-argument-id-or-choose"),
			);
			crate::menu::dropdown_end(&choose, |ui| {
				if matches!(option.kind, 6 | 9) {
					for user in mentions::known_users(state, channel) {
						if ui
							.push_id(user.id, |ui| {
								crate::menu::Item::new(format!("@{}", user.name)).pick(ui)
							})
							.inner
						{
							*value = user.id.to_string();
						}
					}
				}
				if matches!(option.kind, 8 | 9) {
					for role in mentions::known_roles(state, channel) {
						if ui
							.push_id(role.id, |ui| {
								crate::menu::Item::new(format!("@{}", role.name)).pick(ui)
							})
							.inner
						{
							*value = role.id.to_string();
						}
					}
				}
				if option.kind == 7 {
					let guild = state.channel(channel).and_then(|channel| channel.guild);
					for target in state
						.channels
						.iter()
						.filter(|target| {
							target.guild == guild
								&& state.can_view(target.id)
								&& (option.channel_types.is_empty()
									|| option.channel_types.contains(&target.kind))
						})
						.take(256)
					{
						if ui
							.push_id(target.id, |ui| {
								crate::menu::Item::new(format!("#{}", target.name)).pick(ui)
							})
							.inner
						{
							*value = target.id.to_string();
						}
					}
				}
			});
			response
		})
		.inner
	} else if option.kind == 11 {
		ui.horizontal(|ui| {
			let response = ui.button(crate::i18n::translate(
				"slash-commands-argument-choose-files",
			));
			if response.clicked() {
				ui.ctx().data_mut(|data| {
					data.insert_temp(
						id.with(("slash-attachment", option.name.clone())),
						option.name.clone(),
					);
				});
			}
			if value.parse::<usize>().is_ok() {
				ui.label(value.as_str());
			} else if !option.required {
				ui.small(crate::i18n::translate(
					"slash-commands-argument-file-optional",
				));
			}
			if ui
				.button("×")
				.on_hover_text(crate::i18n::translate(
					"slash-commands-argument-remove-file",
				))
				.clicked()
			{
				value.clear();
				ui.ctx().data_mut(|data| {
					data.insert_temp(
						id.with(("slash-attachment-remove", option.name.clone())),
						option.name.clone(),
					);
				});
			}
		})
		.response
	} else {
		ui.add(
			egui::TextEdit::singleline(value)
				.id(id)
				.frame(egui::Frame::NONE)
				.font(egui::FontId::proportional(14.0))
				.text_color(design::palette(ui).text_strong)
				.char_limit(usize::from(option.max_length.unwrap_or(6000)).min(6000))
				.desired_width(ui.available_width()),
		)
	}
}

impl crate::MessagingUi {
	#[cfg(feature = "demo")]
	pub fn preview_slash_command_options(&mut self, state: &mut State) {
		if !state.demo || self.slash_commands.active.is_some() {
			return;
		}
		let Some(channel) = state.selected else {
			return;
		};
		let Some(draft) = state.drafts.get(&channel) else {
			return;
		};
		self.slash_commands.refresh(state, channel, draft, true);
		let Some(name) = draft.strip_prefix('/') else {
			return;
		};
		let Some(pick) = self
			.slash_commands
			.items
			.iter()
			.find(|pick| pick.id.is_some() && pick.name == name.trim_end())
			.cloned()
		else {
			return;
		};
		let remaining = client_core::MAX_DRAFT_BYTES.saturating_sub(state.draft_bytes());
		self.slash_commands
			.accept(pick, state.drafts.get_mut(&channel).unwrap(), remaining);
		self.preview_slash_commands();
	}
	pub(super) fn send_application_command(
		&mut self,
		state: &mut State,
		channel: Id,
		commands: &mut Vec<Command>,
	) -> bool {
		let Some(active) = self.slash_commands.active.as_ref() else {
			let Some(draft) = state
				.drafts
				.get(&channel)
				.filter(|draft| draft.starts_with('/'))
			else {
				return false;
			};
			if slash_builtin::parse(draft).is_some() {
				return false;
			}
			let name = draft[1..].split_whitespace().next().unwrap_or("");
			let mut matching = state
				.application_commands
				.commands
				.iter()
				.filter(|command| command.name == name)
				.peekable();
			if matching.peek().is_some()
				&& !matching.any(|command| state.can_use_application_command(channel, command))
			{
				state.status = NO_PERMISSION;
				self.slash_commands.error = Some(NO_PERMISSION);
				return true;
			}
			if state.application_commands.loading
				|| self.slash_commands.visible()
				|| state
					.application_commands
					.commands
					.iter()
					.any(|command| command.name == name)
			{
				state.status = "Choose a command from the list before running it.";
				self.slash_commands.dismissed = false;
				return true;
			}
			return false;
		};
		match state.prepare_application_command(active.id, &active.path, &active.values) {
			Ok(command) => {
				// Preserve the submitting form's identity for the desktop uploader;
				// the Menu reset below would otherwise lose it before dispatch.
				self.slash_submitted_key = self.slash_commands.active_key();
				commands.push(command);
				self.clear_draft(state, channel);
				self.slash_commands = Menu {
					channel: Some(channel),
					generation: state.generation,
					..Default::default()
				};
			}
			Err(error) => {
				self.slash_commands.error = Some(error);
				state.status = error;
			}
		}
		true
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn menu_key_frame_keeps_selection_keys_out_of_slash_commands() {
		let pick = |name: &str| Pick {
			id: None,
			path: Vec::new(),
			name: name.into(),
			description: String::new(),
			application: String::new(),
			application_id: None,
			icon: None,
		};
		let mut menu = Menu {
			enabled: true,
			query: Some(String::new()),
			items: vec![pick("ask"), pick("help")],
			..Default::default()
		};
		let key = |key| egui::Event::Key {
			key,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: egui::Modifiers::NONE,
		};
		// Menu, Escape, ArrowDown, and Enter in one frame: the text menu owns the
		// frame, so no command is selected and Escape is left for the menu.
		let ctx = egui::Context::default();
		let mut output = ctx.run_ui(
			egui::RawInput {
				events: vec![
					key(egui::Key::Menu),
					key(egui::Key::Escape),
					key(egui::Key::ArrowDown),
					key(egui::Key::Enter),
				],
				..Default::default()
			},
			|_| {
				assert!(menu.keys(&ctx).is_none());
				assert!(!menu.dismissed);
				assert_eq!(menu.selected, 0);
				assert!(ctx.input(|i| i.key_pressed(egui::Key::Escape)));
				assert!(ctx.input(|i| i.key_pressed(egui::Key::Enter)));
			},
		);
		output.textures_delta.clear();
	}

	#[test]
	fn slash_user_search_picks_a_user_on_pointer_release() {
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
		let user = state.user.as_mut().unwrap();
		user.name = "synthetic-target".into();
		let expected = user.id.to_string();
		let channel = state.selected.unwrap();
		let mut picker = UserPicker::default();
		let mut value = "synthetic-target".to_owned();
		let id = egui::Id::unique("slash-user-pointer-test");
		let bindings = model::Keybinds::default();
		ctx.memory_mut(|memory| memory.request_focus(id));
		let mut frame = |events| {
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(390.0, 600.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					ui.add_space(310.0);
					let (_, submit, _) = picker.show(
						ui,
						&mut value,
						&state,
						channel,
						id,
						&bindings,
						PickerTarget::Id,
					);
					assert!(!submit);
				},
			)
		};
		frame(vec![]).drop_without_applying_deltas();
		let output = frame(vec![]);
		let pos = output
			.shapes
			.iter()
			.find_map(|shape| {
				let egui::Shape::Text(text) = &shape.shape else {
					return None;
				};
				(text.galley.text() == "@synthetic-target")
					.then(|| text.pos + text.galley.rect.center().to_vec2())
			})
			.expect("the matching user is rendered in the popup");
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
		assert_eq!(value, expected);
	}

	#[test]
	fn slash_text_argument_turns_a_trailing_at_name_into_a_mention() {
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
		let user = state.user.as_mut().unwrap();
		user.name = "synthetic-target".into();
		let expected = format!("spam from <@{}>", user.id);
		let channel = state.selected.unwrap();
		let mut picker = UserPicker::default();
		let mut value = "spam from @synthetic-t".to_owned();
		let id = egui::Id::unique("slash-text-mention-test");
		let bindings = model::Keybinds::default();
		let target = PickerTarget::Mention { char_limit: 6000 };
		ctx.memory_mut(|memory| memory.request_focus(id));
		let mut frame = |value: &mut String, events| {
			let mut submitted = false;
			ctx.run_ui(
				egui::RawInput {
					events,
					..Default::default()
				},
				|ui| {
					ui.add_space(310.0);
					let (_, submit, _) =
						picker.show(ui, value, &state, channel, id, &bindings, target);
					submitted |= submit;
				},
			)
			.drop_without_applying_deltas();
			ctx.input_mut(|input| input.keys_down.clear());
			submitted
		};
		let enter = || {
			vec![egui::Event::Key {
				key: egui::Key::Enter,
				physical_key: None,
				pressed: true,
				repeat: false,
				modifiers: egui::Modifiers::NONE,
			}]
		};

		frame(&mut value, vec![]);
		frame(&mut value, vec![]);
		assert!(
			!frame(&mut value, enter()),
			"Enter picks the member, not send"
		);
		assert_eq!(value, expected, "only the trailing @name is replaced");
		assert!(
			frame(&mut value, enter()),
			"a separate Enter sends the text"
		);
	}

	#[test]
	fn slash_user_search_browses_all_users_and_keeps_focus_on_escape() {
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
		let channel = state.selected.unwrap();
		let mut last_user = state.user.clone().unwrap();
		last_user.name = "zzzz-last-user".into();
		last_user.id = Id(8400);
		let mut users: Vec<_> = (8300..8340)
			.map(|id| {
				let mut user = last_user.clone();
				user.id = Id(id);
				user.name = format!("member-{id}");
				user
			})
			.collect();
		let expected = last_user.id.to_string();
		users.push(last_user);
		state
			.channels
			.iter_mut()
			.find(|c| c.id == channel)
			.unwrap()
			.recipients = users;
		let mut picker = UserPicker::default();
		let mut value = String::new();
		let id = egui::Id::unique("slash-user-browse-test");
		let bindings = model::Keybinds::default();
		ctx.memory_mut(|memory| memory.request_focus(id));
		let frame = |picker: &mut UserPicker, value: &mut String, events| {
			let mut submitted = false;
			ctx.run_ui(
				egui::RawInput {
					events,
					..Default::default()
				},
				|ui| {
					ui.add_space(310.0);
					let (_, submit, _) =
						picker.show(ui, value, &state, channel, id, &bindings, PickerTarget::Id);
					submitted |= submit;
				},
			)
			.drop_without_applying_deltas();
			ctx.input_mut(|input| input.keys_down.clear());
			submitted
		};
		let key = |key| {
			vec![egui::Event::Key {
				key,
				physical_key: None,
				pressed: true,
				repeat: false,
				modifiers: egui::Modifiers::NONE,
			}]
		};

		frame(&mut picker, &mut value, vec![]);
		assert!(!frame(&mut picker, &mut value, key(egui::Key::ArrowDown)));
		assert!(picker.open);
		assert!(!frame(&mut picker, &mut value, key(egui::Key::ArrowUp)));
		// Enter accepts the row highlighted when it was pressed, not after a later key.
		let events = [key(egui::Key::Enter), key(egui::Key::ArrowDown)].concat();
		assert!(!frame(&mut picker, &mut value, events));
		assert_eq!(
			value, expected,
			"the last known user remains available when browsing"
		);
		assert!(!frame(&mut picker, &mut value, key(egui::Key::ArrowDown)));
		assert!(picker.open);
		assert!(!frame(&mut picker, &mut value, key(egui::Key::Escape)));
		assert!(!picker.open);
		assert!(ctx.memory(|memory| memory.has_focus(id)));
		assert!(frame(&mut picker, &mut value, key(egui::Key::Enter)));
		assert_eq!(value, expected);
	}

	#[test]
	fn slash_user_search_keeps_the_highlighted_user_when_results_arrive() {
		use client_core::{Envelope, Event, interactions};
		let ctx = egui::Context::default();
		design::apply(&ctx);
		let mut state = test_support::demo_state();
		state.auth = client_core::auth::AuthState::Authenticated;
		state.gateway_connected = true;
		state.freshness = model::Freshness::Fresh;
		let mut permissions = test_support::permission_snapshot(&state);
		for guild in &mut permissions.guilds {
			for role in guild.roles.iter_mut().flatten() {
				role.bits |= model::permissions::USE_APPLICATION_COMMANDS;
			}
		}
		state.permissions.replace(permissions).unwrap();
		let channel = state.selected.unwrap();
		let mut remote = state.user.clone().unwrap();
		remote.name = "out-of-window".into();
		// Fill the bounded local list so the matching user is its last entry.
		let mut recipients: Vec<_> = (0..254)
			.map(|index| {
				let mut user = remote.clone();
				user.id = Id(9000 + index);
				user.name = format!("filler-{index}");
				user
			})
			.collect();
		let mut target = remote.clone();
		target.id = Id(9300);
		target.name = "team-z".into();
		let local = target.id;
		recipients.push(target);
		state
			.channels
			.iter_mut()
			.find(|c| c.id == channel)
			.unwrap()
			.recipients = recipients;
		remote.id = Id(701);
		let Some(Command::ApplicationCommands { request, .. }) =
			state.request_application_commands(channel, false)
		else {
			panic!("load the synthetic catalog");
		};
		let app = model::application_commands::Command {
			raw: String::new(),
			id: Id(987),
			version: Id(1),
			application_id: Id(986),
			kind: 1,
			name: "user-info".into(),
			description: "Look up a user.".into(),
			application_name: "Synthetic app".into(),
			options: vec![CommandOption {
				kind: 6,
				name: "user".into(),
				description: "A user".into(),
				required: true,
				..Default::default()
			}],
			guild_id: None,
			contexts: None,
			integration_types: None,
			application_icon: None,
			default_member_permissions: None,
			permissions: Default::default(),
			application_permissions: Default::default(),
			from_channel: false,
		};
		state.apply_application_commands(channel, request, Ok((vec![app], None)));
		state.drafts.insert(channel, "/user-info ".into());
		let mut view = crate::MessagingUi::default();
		view.slash_commands
			.refresh(&state, channel, "/user-info ", true);
		view.slash_commands.active = Some(Active {
			id: Id(987),
			name: "user-info".into(),
			path: vec![],
			values: vec![],
			key: 1,
		});
		let editor = egui::Id::unique(("slash-argument", channel, Id(987), "user"));
		ctx.memory_mut(|memory| memory.request_focus(editor));
		let frame = |view: &mut crate::MessagingUi, state: &mut State, time, events| {
			let mut commands = vec![];
			ctx.run_ui(
				egui::RawInput {
					time: Some(time),
					events,
					..Default::default()
				},
				|ui| {
					ui.set_width(390.0);
					ui.add_space(310.0);
					view.composer(ui, state, channel, &ctx, &mut commands);
				},
			)
			.drop_without_applying_deltas();
			ctx.input_mut(|input| input.keys_down.clear());
			commands
		};
		let enter = || egui::Event::Key {
			key: egui::Key::Enter,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: egui::Modifiers::NONE,
		};
		assert!(frame(&mut view, &mut state, 1.0, vec![]).is_empty());
		assert!(
			frame(
				&mut view,
				&mut state,
				1.1,
				vec![egui::Event::Text("team".into()), enter(),]
			)
			.is_empty(),
			"typing and Enter in one frame cannot select or submit"
		);
		assert_eq!(
			view.slash_commands.active.as_ref().unwrap().values[0].1,
			"team"
		);
		let commands = frame(&mut view, &mut state, 1.6, vec![]);
		let [Command::MemberSearch(request)] = commands.as_slice() else {
			panic!("send the debounced search for out-of-window members");
		};
		assert_eq!(request.query, "team");
		frame(
			&mut view,
			&mut state,
			1.65,
			vec![egui::Event::Key {
				key: egui::Key::ArrowUp,
				physical_key: None,
				pressed: true,
				repeat: false,
				modifiers: egui::Modifiers::NONE,
			}],
		);
		let caret = egui::TextEdit::load_state(&ctx, editor)
			.and_then(|edit| edit.cursor.char_range())
			.map(|range| range.primary.index.0);
		assert_eq!(
			caret,
			Some(4),
			"moving the highlight must not move the caret"
		);
		state.apply(Envelope {
			generation: state.generation,
			event: Event::MemberSearch {
				request: request.clone(),
				result: Ok((0..40)
					.map(|index| {
						let mut user = remote.clone();
						user.id = Id(remote.id.0 + index);
						model::Member {
							user,
							nick: Some(format!("Team Able {index:02}")),
							roles: vec![],
							status: None,
							custom_status: None,
							activities: vec![],
							clients: Default::default(),
						}
					})
					.collect()),
			},
		});
		assert!(frame(&mut view, &mut state, 1.7, vec![]).is_empty());
		assert_eq!(view.slash_commands.user_picker.selected, Some((local, 31)));
		assert!(frame(&mut view, &mut state, 1.8, vec![enter()]).is_empty());
		assert_eq!(
			view.slash_commands.active.as_ref().unwrap().values[0].1,
			local.to_string(),
			"an earlier-sorting server nickname must not replace the highlighted user"
		);
		let commands = frame(&mut view, &mut state, 1.9, vec![enter()]);
		let [Command::Interaction(request)] = commands.as_slice() else {
			panic!("a separate Enter should run the command");
		};
		let interactions::Data::ApplicationCommand { invocation } = &request.data else {
			panic!("expected a slash-command invocation");
		};
		assert_eq!(invocation.options[0].kind, 6);
		assert_eq!(
			invocation.options[0].value,
			Some(Value::String(local.to_string()))
		);
	}

	#[test]
	fn slash_search_ranks_the_best_match_first() {
		use model::application_commands::Command as Synthetic;
		let command =
			|id: u64, application: u64, app: &str, name: &str, description: &str| Synthetic {
				raw: String::new(),
				id: Id(id),
				version: Id(1),
				application_id: Id(application),
				guild_id: None,
				kind: 1,
				name: name.into(),
				description: description.into(),
				options: Vec::new(),
				contexts: None,
				integration_types: None,
				application_name: app.into(),
				application_icon: None,
				default_member_permissions: None,
				permissions: Default::default(),
				application_permissions: Default::default(),
				from_channel: false,
			};
		let mut state = test_support::demo_state();
		let channel = state.selected.unwrap();
		state.auth = client_core::auth::AuthState::Authenticated;
		state.gateway_connected = true;
		let mut permissions = test_support::permission_snapshot(&state);
		for guild in &mut permissions.guilds {
			for role in guild.roles.iter_mut().flatten() {
				role.bits |= model::permissions::USE_APPLICATION_COMMANDS
					| model::permissions::SEND_MESSAGES;
			}
		}
		state.permissions.replace(permissions).unwrap();
		let mut menu = Menu::default();
		let set = |state: &mut State, commands: Vec<Synthetic>| {
			state.application_commands.commands = commands;
			state.application_commands.request += 1;
		};
		set(
			&mut state,
			vec![
				command(1, 10, "Aardvark Colours", "swatch", "Show a colour"),
				command(2, 20, "Mudae", "wa", "Roll a waifu"),
				command(3, 10, "Aardvark Colours", "zebra", "wa"),
			],
		);
		menu.refresh(&state, channel, "/wa", true);
		assert_eq!(menu.items[0].name, "wa");
		assert_eq!(menu.items[0].application, "Mudae");
		assert_eq!(menu.selected, 0);
		let names: Vec<_> = menu.items.iter().map(|pick| pick.name.as_str()).collect();
		assert_eq!(
			names,
			["wa", "swatch", "zebra"],
			"description matches rank last"
		);

		let mut crowded: Vec<_> = (0..RESULTS as u64 * 3)
			.map(|id| command(100 + id, 10, "Aardvark Colours", &format!("wax{id}"), ""))
			.collect();
		crowded.push(command(2, 20, "Mudae", "wa", "Roll a waifu"));
		set(&mut state, crowded);
		menu.refresh(&state, channel, "/wa", true);
		assert_eq!(menu.items.len(), RESULTS);
		assert_eq!(
			menu.items[0].name, "wa",
			"the exact match survives compaction"
		);

		let mut canvas = command(5, 40, "Artist", "canvas", "Draw");
		canvas.options = vec![CommandOption {
			kind: 2,
			name: "image".into(),
			options: vec![CommandOption {
				kind: 1,
				name: "create".into(),
				..Default::default()
			}],
			..Default::default()
		}];
		set(
			&mut state,
			vec![
				canvas,
				command(6, 10, "Aardvark Colours", "pixel", "canvas image"),
			],
		);
		menu.refresh(&state, channel, "/canvas im", true);
		assert_eq!(menu.items[0].name, "canvas image create");
		assert_eq!(menu.items[0].path, ["image", "create"]);
		assert_eq!(menu.items.len(), 2, "a description-only match ranks last");
		assert_eq!(menu.items[1].name, "pixel");
	}

	#[test]
	fn slash_picker_selects_before_sending_and_preserves_failed_fields() {
		for (width, theme) in [(1000.0, egui::Theme::Dark), (390.0, egui::Theme::Light)] {
			let ctx = egui::Context::default();
			design::apply(&ctx);
			ctx.set_theme(theme);
			let mut state = test_support::demo_state();
			let channel = state.selected.unwrap();
			let mut view = crate::MessagingUi::default();
			state.drafts.insert(channel, "/shr".into());
			let frame = |view: &mut crate::MessagingUi,
			             state: &mut State,
			             key: Option<(egui::Key, bool)>| {
				let mut commands = Vec::new();
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(width, 720.0),
						)),
						events: key
							.map(|(key, repeat)| egui::Event::Key {
								key,
								physical_key: None,
								pressed: true,
								repeat,
								modifiers: egui::Modifiers::NONE,
							})
							.into_iter()
							.collect(),
						..Default::default()
					},
					|ui| {
						ui.add_space(610.0);
						let editor = view.slash_commands.active.as_ref().map_or_else(
							|| ui.make_persistent_id("message-input"),
							|active| {
								state
									.application_commands
									.commands
									.iter()
									.find(|command| command.id == active.id)
									.and_then(|command| command.options_at(&active.path).ok())
									.and_then(|options| options.first())
									.map_or_else(
										|| egui::Id::unique(("slash-command", channel, active.id)),
										|option| {
											egui::Id::unique((
												"slash-argument",
												channel,
												active.id,
												&option.name,
											))
										},
									)
							},
						);
						ctx.memory_mut(|memory| memory.request_focus(editor));
						view.composer(ui, state, channel, &ctx, &mut commands);
					},
				);
				output.drop_without_applying_deltas();
				ctx.input_mut(|input| input.keys_down.clear());
				commands
			};
			for _ in 0..3 {
				frame(&mut view, &mut state, None);
			}
			let rect = view.slash_commands.rect.unwrap();
			assert!(
				rect.width() <= width
					&& rect.height() <= 420.0
					&& rect.left() >= 0.0
					&& rect.right() <= width + 1.0,
				"bounded popup: {rect:?}"
			);
			assert!(frame(&mut view, &mut state, Some((egui::Key::Enter, false))).is_empty());
			assert_eq!(state.drafts[&channel], "/shrug ");
			let commands = frame(&mut view, &mut state, Some((egui::Key::Enter, false)));
			assert!(
				matches!(commands.as_slice(), [Command::Send { content, .. }] if !content.starts_with('/'))
			);
			state.auth = client_core::auth::AuthState::Authenticated;
			state.gateway_connected = true;
			let mut permissions = test_support::permission_snapshot(&state);
			for guild in &mut permissions.guilds {
				for role in guild.roles.iter_mut().flatten() {
					role.bits |= model::permissions::USE_APPLICATION_COMMANDS;
					role.bits &= !model::permissions::SEND_MESSAGES;
				}
			}
			state.permissions.replace(permissions).unwrap();
			assert!(!state.can_compose(channel));
			assert!(!state.can_request_application_commands(channel));
			for source in [
				"/ask",
				"/msg @user hi",
				"/gif cats",
				"/sticker cats",
				"/shrug hello",
			] {
				state.drafts.insert(channel, source.into());
				assert!(frame(&mut view, &mut state, Some((egui::Key::Enter, false))).is_empty());
				assert_eq!(state.drafts[&channel], source);
				assert!(!view.slash_commands.visible());
			}
			let mut permissions = test_support::permission_snapshot(&state);
			for guild in &mut permissions.guilds {
				for role in guild.roles.iter_mut().flatten() {
					role.bits |= model::permissions::USE_APPLICATION_COMMANDS
						| model::permissions::SEND_MESSAGES;
				}
			}
			state.permissions.replace(permissions).unwrap();
			assert!(state.can_request_application_commands(channel));
			let app = model::application_commands::Command {
				raw: String::new(),
				id: Id(987),
				version: Id(1),
				application_id: Id(986),
				guild_id: None,
				kind: 1,
				name: "ask".into(),
				description: "Ask the synthetic app".into(),
				options: vec![CommandOption {
					kind: 3,
					name: "a_long_required_option_name".into(),
					description: "Enter a question".into(),
					required: true,
					..Default::default()
				}],
				contexts: None,
				integration_types: None,
				application_name: "Synthetic app".into(),
				application_icon: None,
				default_member_permissions: None,
				permissions: Default::default(),
				application_permissions: Default::default(),
				from_channel: false,
			};
			let Some(Command::ApplicationCommands { request, .. }) =
				state.request_application_commands(channel, true)
			else {
				panic!("catalog request");
			};
			let mut denied = app.clone();
			denied.id = Id(988);
			denied.application_id = Id(989);
			denied.name = "restricted".into();
			denied.permissions.user = Some(false);
			state.apply_application_commands(channel, request, Ok((vec![app, denied], None)));
			state.drafts.insert(channel, "/".into());
			for _ in 0..3 {
				frame(&mut view, &mut state, None);
			}
			assert_eq!(
				view.slash_commands
					.items
					.iter()
					.filter(|item| item.application_id.is_some())
					.map(|item| item.name.as_str())
					.collect::<Vec<_>>(),
				vec!["ask"],
				"hide denied apps"
			);
			assert_eq!(
				view.slash_commands
					.applications
					.iter()
					.copied()
					.collect::<Vec<_>>(),
				vec![Id(986)]
			);
			state.drafts.insert(channel, "/restricted".into());
			frame(&mut view, &mut state, None);
			assert!(frame(&mut view, &mut state, Some((egui::Key::Enter, false))).is_empty());
			assert_eq!(state.drafts[&channel], "/restricted");
			assert_eq!(state.status, NO_PERMISSION);
			let refusal = view.slash_commands.error.expect("denied command");
			let previous = crate::i18n::current();
			crate::i18n::set_current(crate::i18n::Language::Polish);
			let translated = command_error(refusal);
			crate::i18n::set_current(previous);
			assert_eq!(
				translated,
				crate::i18n::Language::Polish.text("slash-commands-permission-channel")
			);
			assert_eq!(refusal, state.status);
			assert!(!view.emoji_picker.is_open());
			state.drafts.insert(channel, "/ask".into());
			for _ in 0..3 {
				frame(&mut view, &mut state, None);
			}
			assert!(frame(&mut view, &mut state, Some((egui::Key::Enter, false))).is_empty());
			assert_eq!(state.drafts[&channel], "/ask ");
			assert!(view.slash_commands.active.is_some());
			assert!(
				view.slash_commands.can_submit(&state, channel),
				"message and application permissions enable the normal Send action"
			);
			ctx.run_ui(
				egui::RawInput {
					events: vec![egui::Event::Key {
						key: egui::Key::Enter,
						physical_key: None,
						pressed: true,
						repeat: false,
						modifiers: egui::Modifiers::NONE,
					}],
					..Default::default()
				},
				|_| {
					assert!(view.slash_commands.keys(&ctx).is_none());
					assert!(!view.slash_commands.run, "field controls must retain Enter");
					assert!(ctx.input(|input| input.key_pressed(egui::Key::Enter)));
				},
			)
			.drop_without_applying_deltas();
			ctx.input_mut(|input| input.keys_down.clear());
			assert!(frame(&mut view, &mut state, Some((egui::Key::Enter, true))).is_empty());
			assert!(
				!state.interactions.busy(),
				"holding Enter must not execute a selection"
			);
			let rect = view.slash_commands.rect.unwrap();
			assert!(
				rect.right() <= width + 1.0 && rect.height() <= 90.0,
				"compact contextual help: {rect:?}"
			);
			let inline = view.slash_commands.argument_rect.unwrap();
			assert!(inline.width() <= width && inline.height() <= 112.0);
			assert!(frame(&mut view, &mut state, Some((egui::Key::Enter, false))).is_empty());
			assert!(
				view.slash_commands.error.is_some(),
				"required blank input is rejected"
			);
			view.slash_commands.active.as_mut().unwrap().values[0].1 = "Hello".into();
			state.application_commands.commands[0].permissions.user = Some(false);
			state.application_commands.request += 1;
			frame(&mut view, &mut state, None);
			assert!(view.slash_commands.items.is_empty());
			assert!(view.slash_commands.applications.is_empty());
			assert!(!view.slash_commands.can_submit(&state, channel));
			assert!(frame(&mut view, &mut state, Some((egui::Key::Enter, false))).is_empty());
			assert_eq!(Some(state.status), view.slash_commands.error);
			assert_eq!(state.drafts[&channel], "/ask ");
			assert_eq!(
				view.slash_commands.active.as_ref().unwrap().values[0].1,
				"Hello"
			);
			view.slash_commands.suspend(&state, channel);
			assert!(!view.slash_commands.visible());
			assert_eq!(
				view.slash_commands.active.as_ref().unwrap().values[0].1,
				"Hello"
			);
			state.application_commands.commands[0].permissions.user = Some(true);
			state.application_commands.request += 1;
			frame(&mut view, &mut state, None);
			assert!(
				view.slash_commands
					.items
					.iter()
					.any(|item| item.id == Some(Id(987)))
			);
			assert!(view.slash_commands.applications.contains(&Id(986)));
			let commands = frame(&mut view, &mut state, Some((egui::Key::Enter, false)));
			assert!(matches!(commands.as_slice(), [Command::Interaction(_)]));
			assert!(
				view.slash_commands.active.is_none(),
				"a sent command leaves no sticky status behind"
			);
			assert!(state.drafts.get(&channel).is_none_or(String::is_empty));
			state.drafts.insert(channel, "/unknown".into());
			state.application_commands.loading = true;
			let mut commands = Vec::new();
			assert!(view.send_application_command(&mut state, channel, &mut commands));
			assert!(commands.is_empty());
			assert_eq!(state.drafts[&channel], "/unknown");
			view.slash_commands.active = Some(Active {
				id: Id(999),
				path: Vec::new(),
				values: vec![("text".into(), "keep me".into())],
				name: "missing".into(),
				key: 1,
			});
			assert!(view.send_application_command(&mut state, channel, &mut commands));
			assert_eq!(
				view.slash_commands.active.as_ref().unwrap().values[0].1,
				"keep me"
			);
			state.application_commands.loading = false;
			state.interactions = Default::default();
			state.application_commands.commands[0].options = (0..25)
				.map(|index| CommandOption {
					kind: 3,
					name: format!("option_{index}"),
					description: "Synthetic argument".into(),
					..Default::default()
				})
				.collect();
			state.drafts.insert(channel, "/ask ".into());
			view.slash_commands.active = Some(Active {
				id: Id(987),
				name: "ask".into(),
				path: vec![],
				values: vec![],
				key: 1,
			});
			for _ in 0..3 {
				frame(&mut view, &mut state, None);
			}
			let inline = view.slash_commands.argument_rect.unwrap();
			assert!(
				inline.width() <= width && (100.0..=112.0).contains(&inline.height()),
				"25 options stay inside the composer: {inline:?}"
			);
			state.application_commands.commands[0].options.clear();
			view.slash_commands.focus_argument = true;
			frame(&mut view, &mut state, None);
			assert!(view.slash_commands.can_submit(&state, channel));
			// A partial guild catalog is missing guild overrides, so Send must
			// wait for Refresh (matching Enter/preparation); a DM partial has no
			// guild overrides to miss and stays submittable. An invalidated
			// (`stale`) catalog must be refreshed first everywhere.
			state.application_commands.partial = Some("Connection failed");
			assert!(
				!view.slash_commands.can_submit(&state, channel),
				"partial guild catalog must be refreshed before Send"
			);
			let (previous, scope) = (state.selected, state.application_commands.scope);
			state.selected = Some(Id(22));
			state.application_commands.scope = Some(Id(22));
			assert!(
				view.slash_commands.can_submit(&state, Id(22)),
				"partial DM catalog stays submittable via Send"
			);
			state.selected = previous;
			state.application_commands.scope = scope;
			state.application_commands.partial = None;
			state.application_commands.stale = true;
			assert!(
				!view.slash_commands.can_submit(&state, channel),
				"invalidated catalog must be refreshed before Send"
			);
			state.application_commands.stale = false;
			assert!(
				matches!(
					frame(&mut view, &mut state, Some((egui::Key::Enter, false))).as_slice(),
					[Command::Interaction(_)]
				),
				"a command without options accepts Send from its focused token"
			);
			view.slash_commands.suspend(&state, Id(9999));
			assert!(view.slash_commands.active.is_none());
		}
	}
}
