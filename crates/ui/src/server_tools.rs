//! Bans, AutoMod, soundboard, template and access pages of the server settings, plus the
//! widget and custom invite link groups shown on other pages.
use crate::{AudioUi, avatars::Avatars, design, dialog, icons::Icon};
use client_core::{Command, State};
use egui::{RichText, Vec2};
use model::{
	Id, server_admin,
	server_tools::{
		self as tools, Access, Action, Rule, Sound, Template, Vanity, Widget, split_words, trigger,
	},
};

/// A local file the server settings ask the desktop to prepare.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerFile {
	Sound,
	Banner,
	Splash,
}
pub struct ServerFileData {
	/// Upload-ready data URI.
	pub uri: String,
	/// Suggested name, for sounds.
	pub name: String,
	pub preview: Option<egui::ColorImage>,
}

/// Which page's data to load.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
	Bans,
	AutoMod,
	Sounds,
	Template,
	Widget,
	Access,
	Vanity,
}

struct RuleDraft {
	rule: Rule,
	keywords: String,
	patterns: String,
	allowed: String,
}
struct SoundDraft {
	id: Option<Id>,
	name: String,
	uri: String,
	/// Percent.
	volume: u8,
	emoji: Option<String>,
	emoji_id: Option<Id>,
}
#[derive(Default)]
struct TemplateDraft {
	code: Option<String>,
	name: String,
	description: String,
}
enum Removal {
	Ban(Id, String),
	Rule(Id, String),
	Sound(Id, String),
	Template(String),
}

#[derive(Default)]
pub(super) struct ToolsUi {
	ban_query: String,
	rule: Option<RuleDraft>,
	sound: Option<SoundDraft>,
	picker: crate::emoji_picker::Picker,
	pub choosing_sound: bool,
	template: Option<TemplateDraft>,
	access: Option<Access>,
	new_rule: String,
	vanity: Option<String>,
	removal: Option<Removal>,
	/// A write is in flight; the page named here drops its draft once it is confirmed.
	submitted: bool,
	saving: Option<Tool>,
	pub error: Option<&'static str>,
	copied: Option<f64>,
}

fn t(key: &str) -> String {
	crate::i18n::translate_if_key(key)
}
fn tool(action: Action) -> server_admin::Action {
	server_admin::Action::Tools(action)
}

impl ToolsUi {
	pub fn has_changes(&self, state: &State) -> bool {
		self.changed_since_load() || self.access_changed(state)
	}
	/// The part of [`Self::has_changes`] that needs no state to compare against.
	pub fn changed_since_load(&self) -> bool {
		self.rule.is_some() || self.sound.is_some() || self.choosing_sound || self.submitted
	}
	pub fn editing_rule(&self) -> bool {
		self.rule.is_some()
	}
	/// Opens the custom word editor in the offline preview harness.
	pub fn preview_rule(&mut self) {
		self.rule = Some(RuleDraft::new(Rule::new(
			trigger::KEYWORD,
			t("server-automod-kind-words"),
		)));
	}
	pub fn overlay_open(&self) -> bool {
		self.sound.is_some() || self.removal.is_some()
	}
	pub fn access_changed(&self, state: &State) -> bool {
		self.access
			.as_ref()
			.is_some_and(|draft| state.server_admin.tools.access.as_ref() != Some(draft))
	}
	pub fn accept_sound(&mut self, result: Result<Option<ServerFileData>, &'static str>) {
		if !std::mem::take(&mut self.choosing_sound) {
			return;
		}
		match result {
			Ok(Some(file)) => {
				self.sound = Some(SoundDraft {
					id: None,
					name: file.name,
					uri: file.uri,
					volume: 100,
					emoji: None,
					emoji_id: None,
				});
			}
			Ok(None) => {}
			Err(error) => self.error = Some(error),
		}
	}
	/// Closes the open editor once its save has been confirmed.
	pub fn sync(&mut self, state: &State) {
		if self.submitted && !state.server_admin.pending {
			self.submitted = false;
			let saved = self.saving.take();
			if state.server_admin.error.is_none() {
				self.removal = None;
				match saved {
					Some(Tool::AutoMod) => self.rule = None,
					Some(Tool::Sounds) => self.sound = None,
					Some(Tool::Template) => self.template = None,
					Some(Tool::Access) => self.access = None,
					Some(Tool::Vanity) => self.vanity = None,
					Some(Tool::Bans | Tool::Widget) | None => {}
				}
			}
		}
	}
	pub fn load(&mut self, state: &mut State, guild: Id, page: Tool) -> Option<Command> {
		let admin = &state.server_admin;
		let loaded = admin.guild == Some(guild)
			&& match page {
				Tool::Bans => admin.tools.bans.is_some(),
				Tool::AutoMod => admin.tools.rules.is_some(),
				Tool::Sounds => admin.tools.sounds.is_some(),
				Tool::Template => admin.tools.template.is_some(),
				Tool::Widget => admin.tools.widget.is_some(),
				Tool::Access => admin.tools.access.is_some(),
				Tool::Vanity => admin.tools.vanity.is_some(),
			};
		if admin.pending || admin.error.is_some() || loaded {
			return None;
		}
		state.request_server_admin(guild, tool(self.load_action(page)))
	}
	fn load_action(&self, page: Tool) -> Action {
		match page {
			Tool::Bans => Action::LoadBans {
				query: self.ban_query.trim().to_owned(),
				after: None,
			},
			Tool::AutoMod => Action::LoadRules,
			Tool::Sounds => Action::LoadSounds,
			Tool::Template => Action::LoadTemplate,
			Tool::Widget => Action::LoadWidget,
			Tool::Access => Action::LoadAccess,
			Tool::Vanity => Action::LoadVanity,
		}
	}
	fn send(
		&mut self,
		state: &mut State,
		guild: Id,
		action: Action,
		commands: &mut Vec<Command>,
	) -> bool {
		let writes = action.write();
		let page = match &action {
			Action::SaveRule(_) => Some(Tool::AutoMod),
			Action::CreateSound { .. } | Action::EditSound { .. } => Some(Tool::Sounds),
			Action::SetAccess(_) => Some(Tool::Access),
			Action::SetVanity(_) => Some(Tool::Vanity),
			Action::CreateTemplate { .. }
			| Action::EditTemplate { .. }
			| Action::DeleteTemplate(_) => Some(Tool::Template),
			_ => None,
		};
		let command = state.request_server_admin(guild, tool(action));
		let sent = command.is_some();
		commands.extend(command);
		if sent && writes {
			self.submitted = true;
			self.saving = page;
		}
		self.error = None;
		sent
	}
	/// The failure notice with its reload action, shared by every page here.
	pub fn status(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		page: Tool,
		commands: &mut Vec<Command>,
	) {
		let Some(error) = self.error.or(state.server_admin.error) else {
			return;
		};
		design::notice(ui, design::Level::Error, error);
		if state.server_admin.error.is_some()
			&& ui
				.add_enabled_ui(!state.server_admin.pending, |ui| {
					design::text_action(ui, "server-tools-reload")
				})
				.inner
				.clicked()
		{
			let action = self.load_action(page);
			self.send(state, guild, action, commands);
		}
		ui.add_space(12.0);
	}

	// ---- Bans ----

	pub fn bans(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		avatars: &mut Avatars,
		commands: &mut Vec<Command>,
	) {
		design::page_header(
			ui,
			"server-bans-title",
			Some("server-bans-subtitle"),
			|_| {},
		);
		self.status(ui, state, guild, Tool::Bans, commands);
		let busy = state.server_admin.pending;
		let mut search = false;
		input_row(ui, |ui| {
			ui.add_enabled_ui(!busy, |ui| {
				search |=
					design::button(ui, "server-bans-search", design::ButtonKind::Primary).clicked();
			});
			let field = design::input(
				ui,
				egui::TextEdit::singleline(&mut self.ban_query)
					.char_limit(100)
					.hint_text(t("server-bans-search-hint")),
			);
			search |= field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
		});
		if search && !busy {
			let action = self.load_action(Tool::Bans);
			self.send(state, guild, action, commands);
		}
		ui.add_space(16.0);
		let Some(bans) = &state.server_admin.tools.bans else {
			if busy {
				pending_rows(ui, 6);
			}
			return;
		};
		if bans.items.is_empty() {
			let (title, detail) = if bans.query.is_empty() {
				("server-bans-empty", "server-bans-empty-detail")
			} else {
				("server-bans-no-match", "server-bans-no-match-detail")
			};
			design::card(ui, |ui| design::empty_state(ui, Icon::Close, title, detail));
			return;
		}
		let mut more = None;
		design::card(ui, |ui| {
			for (index, ban) in bans.items.iter().enumerate() {
				if index > 0 {
					design::card_divider(ui);
				}
				let unnamed = t("server-bans-no-reason");
				let reason = ban.reason.as_deref().unwrap_or(&unnamed);
				let clicked = person_row(ui, avatars, &ban.user, reason, state.demo, |ui| {
					ui.add_enabled_ui(!busy, |ui| {
						design::button(ui, "server-bans-revoke", design::ButtonKind::Outline)
					})
					.inner
					.clicked()
				});
				if clicked {
					self.removal = Some(Removal::Ban(ban.user.id, ban.user.name.clone()));
				}
			}
			if bans.more {
				ui.add_space(8.0);
				ui.vertical_centered(|ui| {
					if ui
						.add_enabled_ui(!busy, |ui| {
							design::button(ui, "server-bans-more", design::ButtonKind::Neutral)
						})
						.inner
						.clicked()
					{
						more = bans.items.last().map(|ban| ban.user.id);
					}
				});
			}
		});
		if more.is_some() {
			let action = Action::LoadBans {
				query: String::new(),
				after: more,
			};
			self.send(state, guild, action, commands);
		}
	}

	// ---- AutoMod ----

	pub fn automod(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		design::page_header(
			ui,
			"server-automod-title",
			Some("server-automod-subtitle"),
			|_| {},
		);
		self.status(ui, state, guild, Tool::AutoMod, commands);
		if self.rule.is_some() {
			self.rule_editor(ui, state, guild, commands);
			return;
		}
		let busy = state.server_admin.pending;
		let Some(rules) = &state.server_admin.tools.rules else {
			if busy {
				pending_rows(ui, 5);
			}
			return;
		};
		let mut action = None;
		for kind in RULE_KINDS {
			let existing = || rules.iter().filter(|rule| rule.trigger == kind.trigger);
			let limit = if kind.trigger == trigger::KEYWORD {
				tools::MAX_KEYWORD_RULES
			} else {
				1
			};
			let count = existing().count();
			design::card(ui, |ui| {
				ui.horizontal_top(|ui| {
					ui.spacing_mut().item_spacing.x = 14.0;
					icon_disc(ui, kind.icon);
					let width = (ui.available_width() - 120.0).max(120.0);
					ui.allocate_ui_with_layout(
						egui::vec2(width, 0.0),
						egui::Layout::top_down(egui::Align::Min),
						|ui| {
							let p = design::palette(ui);
							ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
							ui.add(
								egui::Label::new(
									design::medium(ui, t(kind.title), 15.0).color(p.text_strong),
								)
								.wrap(),
							);
							ui.add(
								egui::Label::new(
									RichText::new(t(kind.detail)).size(13.0).color(p.muted),
								)
								.wrap(),
							);
							ui.horizontal_wrapped(|ui| {
								for &(icon, label) in kind.responses {
									chip(ui, icon, label);
								}
							});
						},
					);
					ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
						if count < limit
							&& ui
								.add_enabled_ui(!busy, |ui| {
									design::button(
										ui,
										if kind.trigger == trigger::KEYWORD {
											"server-automod-create"
										} else {
											"server-automod-set-up"
										},
										design::ButtonKind::Primary,
									)
								})
								.inner
								.clicked()
						{
							self.rule =
								Some(RuleDraft::new(Rule::new(kind.trigger, t(kind.title))));
						}
					});
				});
				for rule in existing() {
					design::card_divider(ui);
					self.rule_row(ui, rule, busy, &mut action);
				}
			});
			ui.add_space(12.0);
		}
		let known = |rule: &&Rule| !RULE_KINDS.iter().any(|kind| kind.trigger == rule.trigger);
		if rules.iter().any(|rule| known(&rule)) {
			design::group(ui, "server-automod-other", |ui| {
				for (index, rule) in rules.iter().filter(known).enumerate() {
					if index > 0 {
						design::card_divider(ui);
					}
					self.rule_row(ui, rule, busy, &mut action);
				}
			});
		}
		if let Some(action) = action {
			self.send(state, guild, action, commands);
		}
	}
	fn rule_row(
		&mut self,
		ui: &mut egui::Ui,
		rule: &Rule,
		busy: bool,
		action: &mut Option<Action>,
	) {
		let Some(id) = rule.id else {
			return;
		};
		let detail = if rule.foreign {
			t("server-automod-foreign")
		} else {
			let mut parts = Vec::new();
			if rule.block {
				parts.push(t("server-automod-response-block"));
			}
			if rule.alert.is_some() {
				parts.push(t("server-automod-response-alert"));
			}
			if rule.timeout.is_some() {
				parts.push(t("server-automod-response-timeout"));
			}
			if rule.quarantine {
				parts.push(t("server-automod-response-quarantine"));
			}
			parts.join(", ")
		};
		ui.push_id(("automod-rule", id), |ui| {
			design::row(ui, &rule.name, Some(&detail), |ui| {
				ui.add_enabled_ui(!busy, |ui| {
					ui.spacing_mut().item_spacing.x = 6.0;
					let mut enabled = rule.enabled;
					ui.allocate_ui(egui::vec2(48.0, 28.0), |ui| {
						if compact_switch(ui, &rule.name, &mut enabled) {
							*action = Some(Action::EnableRule { id, enabled });
						}
					});
					if crate::icons::button(ui, Icon::Trash, 30.0, &t("server-automod-delete"))
						.clicked()
					{
						self.removal = Some(Removal::Rule(id, rule.name.clone()));
					}
					if !rule.foreign
						&& crate::icons::button(ui, Icon::Pencil, 30.0, &t("server-automod-edit"))
							.clicked()
					{
						self.rule = Some(RuleDraft::new(rule.clone()));
					}
				});
			});
		});
	}
	fn rule_editor(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		let busy = state.server_admin.pending;
		let Some(draft) = &mut self.rule else {
			return;
		};
		let can_time_out = draft.rule.can_time_out()
			&& state.guild_permission(guild, model::permissions::MODERATE_MEMBERS);
		let mut cancel = false;
		let mut save = false;
		ui.add_enabled_ui(!busy, |ui| {
			design::card(ui, |ui| {
				let mut enabled = draft.rule.enabled;
				if design::switch(ui, "server-automod-enabled", None, &mut enabled).changed() {
					draft.rule.enabled = enabled;
				}
				design::card_divider(ui);
				design::label(ui, "server-automod-name");
				design::input(
					ui,
					egui::TextEdit::singleline(&mut draft.rule.name).char_limit(100),
				);
			});
			ui.add_space(12.0);
			match draft.rule.trigger {
				trigger::KEYWORD | trigger::PROFILE => {
					step(ui, 1, "server-automod-words", |ui| draft.words(ui, true));
				}
				trigger::PRESET => step(ui, 1, "server-automod-language", |ui| {
					for (value, title, detail) in PRESETS {
						let mut on = draft.rule.presets.contains(&value);
						if design::switch(ui, title, Some(detail), &mut on).changed() {
							draft.rule.presets.retain(|preset| *preset != value);
							if on {
								draft.rule.presets.push(value);
								draft.rule.presets.sort_unstable();
							}
						}
						design::card_divider(ui);
					}
					draft.words(ui, false);
				}),
				trigger::MENTIONS => step(ui, 1, "server-automod-limits", |ui| {
					design::slider_row(
						ui,
						"server-automod-mentions",
						Some("server-automod-mentions-detail"),
						&mut draft.rule.mention_limit,
						1..=tools::MAX_MENTIONS,
						"",
					);
					design::card_divider(ui);
					design::switch(
						ui,
						"server-automod-raid",
						Some("server-automod-raid-detail"),
						&mut draft.rule.raid_protection,
					);
				}),
				_ => {}
			}
			let first = u8::from(draft.rule.trigger != trigger::SPAM);
			step(ui, first + 1, "server-automod-response", |ui| {
				let rule = &mut draft.rule;
				if rule.trigger == trigger::PROFILE {
					design::switch(
						ui,
						"server-automod-quarantine",
						Some("server-automod-quarantine-detail"),
						&mut rule.quarantine,
					);
				} else {
					design::switch(
						ui,
						"server-automod-block",
						Some("server-automod-block-detail"),
						&mut rule.block,
					);
					if rule.block {
						ui.add_space(4.0);
						design::input(
							ui,
							egui::TextEdit::singleline(&mut rule.block_message)
								.char_limit(tools::MAX_BLOCK_MESSAGE)
								.hint_text(t("server-automod-block-message")),
						);
					}
				}
				design::card_divider(ui);
				design::row(
					ui,
					"server-automod-alert",
					Some("server-automod-alert-detail"),
					|ui| {
						crate::server_settings::pick_channel(
							ui,
							state,
							guild,
							"automod-alert",
							&mut rule.alert,
							"server-automod-alert-none",
							false,
						);
					},
				);
				if rule.can_time_out() {
					design::card_divider(ui);
					ui.add_enabled_ui(can_time_out, |ui| {
						design::row(
							ui,
							"server-automod-timeout",
							Some(if can_time_out {
								"server-automod-timeout-detail"
							} else {
								"server-automod-timeout-permission"
							}),
							|ui| timeout_select(ui, &mut rule.timeout),
						);
					});
				}
			});
			step(ui, first + 2, "server-automod-exempt", |ui| {
				exemptions(ui, state, guild, &mut draft.rule);
				design::hint(ui, "server-automod-exempt-detail");
			});
			draft.collect();
			let ready = draft.rule.valid() && draft.rule.complete();
			if !ready {
				design::hint(ui, "server-automod-incomplete");
				ui.add_space(8.0);
			}
			ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
				ui.spacing_mut().item_spacing.x = 8.0;
				save = ui
					.add_enabled_ui(ready, |ui| {
						design::button(ui, "server-automod-save", design::ButtonKind::Primary)
					})
					.inner
					.clicked();
				cancel = design::button(ui, "server-tools-cancel", design::ButtonKind::Neutral)
					.clicked();
			});
		});
		if save {
			let action = Action::SaveRule(Box::new(draft.rule.clone()));
			self.send(state, guild, action, commands);
		} else if cancel {
			self.rule = None;
		}
	}

	// ---- Soundboard ----

	pub fn soundboard(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		audio: &mut AudioUi,
		commands: &mut Vec<Command>,
	) {
		let busy = state.server_admin.pending;
		let create = state.can_create_guild_emoji(guild);
		design::page_header(
			ui,
			"server-soundboard-title",
			Some("server-soundboard-subtitle"),
			|ui| {
				if create
					&& ui
						.add_enabled_ui(!busy && !self.choosing_sound, |ui| {
							design::button(
								ui,
								"server-soundboard-upload",
								design::ButtonKind::Primary,
							)
						})
						.inner
						.clicked()
				{
					self.choosing_sound = true;
					self.error = None;
				}
			},
		);
		self.status(ui, state, guild, Tool::Sounds, commands);
		let Some(sounds) = &state.server_admin.tools.sounds else {
			if busy {
				pending_rows(ui, 4);
			}
			return;
		};
		let tier = state
			.server_settings
			.snapshot
			.as_ref()
			.filter(|settings| settings.guild == guild)
			.map(|settings| settings.boost_tier);
		if let Some(tier) = tier {
			let slots = [8, 24, 36, 48][usize::from(tier.min(3))];
			let free = slots - sounds.len().min(slots);
			design::section(
				ui,
				"server-soundboard-sounds",
				Some(&crate::i18n::translate_args(
					"server-soundboard-slots",
					&[("free", &free.to_string()), ("total", &slots.to_string())],
				)),
			);
		}
		if sounds.is_empty() {
			design::card(ui, |ui| {
				design::empty_state(
					ui,
					Icon::Soundboard,
					"server-soundboard-empty",
					"server-soundboard-empty-detail",
				);
			});
			return;
		}
		design::card(ui, |ui| {
			for (index, sound) in sounds.iter().enumerate() {
				if index > 0 {
					design::card_divider(ui);
				}
				ui.push_id(("server-sound", sound.id), |ui| {
					self.sound_row(ui, state, guild, sound, audio, busy);
				});
			}
		});
	}
	fn sound_row(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		guild: Id,
		sound: &Sound,
		audio: &mut AudioUi,
		busy: bool,
	) {
		let p = design::palette(ui);
		ui.horizontal(|ui| {
			ui.spacing_mut().item_spacing.x = 10.0;
			let playing = audio.sound_playing(guild, sound.id);
			let label = t(if playing {
				"server-soundboard-stop"
			} else {
				"server-soundboard-play"
			});
			let icon = if playing { Icon::Close } else { Icon::Speaker };
			if crate::icons::button(ui, icon, 36.0, &label).clicked() {
				audio.volume = sound.volume;
				audio.toggle_sound(guild, sound.id);
			}
			if playing {
				// The desktop stops audio whose controls were not drawn this frame.
				audio.seen = true;
				ui.ctx()
					.request_repaint_after(std::time::Duration::from_millis(200));
			}
			if let Some(image) = sound
				.emoji
				.as_deref()
				.and_then(|emoji| crate::emoji::image(ui.ctx(), emoji, 22.0))
			{
				ui.add(image);
			}
			let width = (ui.available_width() - 80.0).max(80.0);
			ui.allocate_ui_with_layout(
				egui::vec2(width, 36.0),
				egui::Layout::top_down(egui::Align::Min),
				|ui| {
					ui.spacing_mut().item_spacing.y = 2.0;
					ui.add(
						egui::Label::new(
							design::medium(ui, &sound.name, 15.0).color(p.text_strong),
						)
						.truncate(),
					);
					let volume = format!("{:.0}%", sound.volume * 100.0);
					let detail = match &sound.uploader {
						Some(user) => crate::i18n::translate_args(
							"server-soundboard-by",
							&[("name", &user.name), ("volume", &volume)],
						),
						None => volume,
					};
					ui.add(
						egui::Label::new(RichText::new(detail).size(13.0).color(p.muted))
							.truncate(),
					);
				},
			);
			ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
				ui.spacing_mut().item_spacing.x = 4.0;
				if busy || !state.can_edit_guild_sound(guild, sound.id) {
					return;
				}
				if crate::icons::button(ui, Icon::Trash, 30.0, &t("server-soundboard-delete"))
					.clicked()
				{
					self.removal = Some(Removal::Sound(sound.id, sound.name.clone()));
				}
				if crate::icons::button(ui, Icon::Pencil, 30.0, &t("server-soundboard-edit"))
					.clicked()
				{
					self.sound = Some(SoundDraft {
						id: Some(sound.id),
						name: sound.name.clone(),
						uri: String::new(),
						volume: (sound.volume * 100.0).round() as u8,
						emoji: sound.emoji.clone().filter(|_| sound.emoji_id.is_none()),
						emoji_id: sound.emoji_id,
					});
				}
			});
		});
	}

	// ---- Template ----

	pub fn template(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		design::page_header(
			ui,
			"server-template-title",
			Some("server-template-subtitle"),
			|_| {},
		);
		self.status(ui, state, guild, Tool::Template, commands);
		design::card(ui, |ui| {
			let column = |ui: &mut egui::Ui, title: &str, rows: [&str; 3], copied: bool| {
				let p = design::palette(ui);
				ui.vertical(|ui| {
					ui.spacing_mut().item_spacing.y = 8.0;
					ui.add(
						egui::Label::new(design::medium(ui, t(title), 14.0).color(p.text_strong))
							.wrap(),
					);
					for row in rows {
						ui.horizontal(|ui| {
							ui.spacing_mut().item_spacing.x = 8.0;
							let (icon, tint) = if copied {
								(Icon::Check, p.positive)
							} else {
								(Icon::Close, p.danger)
							};
							let (rect, _) =
								ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
							crate::icons::paint(ui.painter(), icon, rect, tint);
							ui.add(
								egui::Label::new(RichText::new(t(row)).size(13.0).color(p.text))
									.wrap(),
							);
						});
					}
				});
			};
			let copies = [
				"server-template-copies-channels",
				"server-template-copies-roles",
				"server-template-copies-settings",
			];
			let skips = [
				"server-template-skips-messages",
				"server-template-skips-members",
				"server-template-skips-perks",
			];
			ui.columns(2, |columns| {
				column(&mut columns[0], "server-template-copies", copies, true);
				column(&mut columns[1], "server-template-skips", skips, false);
			});
		});
		ui.add_space(20.0);
		let busy = state.server_admin.pending;
		let Some(existing) = state.server_admin.tools.template.clone() else {
			if busy {
				pending_rows(ui, 2);
			}
			return;
		};
		let code = existing.as_ref().map(|template| template.code.clone());
		if self
			.template
			.as_ref()
			.is_none_or(|draft| draft.code != code)
		{
			self.template = Some(
				existing
					.as_ref()
					.map_or_else(TemplateDraft::default, |row| TemplateDraft {
						code: code.clone(),
						name: row.name.clone(),
						description: row.description.clone(),
					}),
			);
		}
		if let Some(template) = &existing {
			self.template_link(ui, state, guild, template, commands);
			ui.add_space(20.0);
		}
		let Some(draft) = &mut self.template else {
			return;
		};
		let mut submit = false;
		ui.add_enabled_ui(!busy, |ui| {
			design::group(ui, "server-template-name", |ui| {
				design::input(
					ui,
					egui::TextEdit::singleline(&mut draft.name)
						.char_limit(100)
						.hint_text(t("server-template-name-hint")),
				);
			});
			ui.add_space(12.0);
			design::group(ui, "server-template-description", |ui| {
				design::input(
					ui,
					egui::TextEdit::multiline(&mut draft.description)
						.char_limit(120)
						.desired_rows(3)
						.hint_text(t("server-template-description-hint")),
				);
			});
			ui.add_space(16.0);
			let changed = existing.as_ref().is_none_or(|template| {
				template.name != draft.name || template.description != draft.description
			});
			submit = ui
				.add_enabled_ui(
					changed && tools::valid_template(&draft.name, &draft.description),
					|ui| {
						design::button(
							ui,
							if existing.is_some() {
								"server-template-save"
							} else {
								"server-template-generate"
							},
							design::ButtonKind::Primary,
						)
					},
				)
				.inner
				.clicked();
		});
		if submit {
			let (name, description) = (draft.name.trim().to_owned(), draft.description.clone());
			let action = match code {
				Some(code) => Action::EditTemplate {
					code,
					name,
					description,
				},
				None => Action::CreateTemplate { name, description },
			};
			self.send(state, guild, action, commands);
		}
	}
	fn template_link(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		template: &Template,
		commands: &mut Vec<Command>,
	) {
		let url = format!("https://discord.new/{}", template.code);
		let busy = state.server_admin.pending;
		let mut sync = false;
		design::group(ui, "server-template-link", |ui| {
			let uses = crate::i18n::translate_count(
				"server-template-uses",
				usize::try_from(template.uses).unwrap_or(usize::MAX),
				&[],
			);
			design::row(ui, &url, Some(&uses), |ui| {
				ui.spacing_mut().item_spacing.x = 8.0;
				let now = ui.input(|input| input.time);
				let copied = self.copied.is_some_and(|at| now - at < 1.5);
				if design::button(
					ui,
					if copied {
						"server-template-copied"
					} else {
						"server-template-copy"
					},
					design::ButtonKind::Primary,
				)
				.clicked()
				{
					ui.ctx().copy_text(url.clone());
					self.copied = Some(now);
					ui.ctx()
						.request_repaint_after(std::time::Duration::from_millis(1600));
				}
			});
			design::card_divider(ui);
			design::row(
				ui,
				"server-template-sync",
				Some(if template.dirty {
					"server-template-dirty"
				} else {
					"server-template-synced"
				}),
				|ui| {
					ui.spacing_mut().item_spacing.x = 8.0;
					ui.add_enabled_ui(!busy, |ui| {
						if design::button(ui, "server-template-delete", design::ButtonKind::Neutral)
							.clicked()
						{
							self.removal = Some(Removal::Template(template.code.clone()));
						}
						ui.add_enabled_ui(template.dirty, |ui| {
							sync = design::button(
								ui,
								"server-template-sync-action",
								design::ButtonKind::Outline,
							)
							.clicked();
						});
					});
				},
			);
		});
		if sync {
			self.send(
				state,
				guild,
				Action::SyncTemplate(template.code.clone()),
				commands,
			);
		}
	}

	// ---- Access ----

	/// `settings` holds the age restriction, saved with the other settings.
	pub fn access(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		settings: &mut model::server_settings::Settings,
		commands: &mut Vec<Command>,
	) {
		design::page_header(
			ui,
			"server-access-title",
			Some("server-access-subtitle"),
			|_| {},
		);
		self.status(ui, state, guild, Tool::Access, commands);
		if let Some(loaded) = &state.server_admin.tools.access {
			let draft = self.access.get_or_insert_with(|| loaded.clone());
			ui.add_enabled_ui(!state.server_admin.pending, |ui| {
				join_modes(ui, draft);
			});
		} else if state.server_admin.pending {
			pending_rows(ui, 2);
		}
		ui.add_space(24.0);
		design::card(ui, |ui| {
			let mut restricted = settings.content_level == model::server_settings::AGE_RESTRICTED;
			if design::switch(
				ui,
				"server-access-age",
				Some("server-access-age-detail"),
				&mut restricted,
			)
			.changed()
			{
				settings.content_level = if restricted {
					model::server_settings::AGE_RESTRICTED
				} else {
					0
				};
			}
		});
		ui.add_space(24.0);
		let busy = state.server_admin.pending;
		let Some(draft) = &mut self.access else {
			return;
		};
		ui.add_enabled_ui(!busy, |ui| {
			design::card(ui, |ui| {
				design::switch(
					ui,
					"server-access-rules",
					Some("server-access-rules-detail"),
					&mut draft.rules_required,
				);
				if !draft.rules_required {
					return;
				}
				design::card_divider(ui);
				let mut remove = None;
				for (index, rule) in draft.rules.iter_mut().enumerate() {
					ui.horizontal(|ui| {
						ui.spacing_mut().item_spacing.x = 8.0;
						let p = design::palette(ui);
						ui.add_sized(
							[20.0, 36.0],
							egui::Label::new(
								RichText::new((index + 1).to_string())
									.size(13.0)
									.color(p.muted),
							),
						);
						let width = (ui.available_width() - 40.0).max(80.0);
						ui.allocate_ui(egui::vec2(width, 36.0), |ui| {
							design::input(
								ui,
								egui::TextEdit::singleline(rule)
									.char_limit(tools::MAX_SERVER_RULE_CHARS),
							);
						});
						if crate::icons::button(
							ui,
							Icon::Trash,
							30.0,
							&t("server-access-remove-rule"),
						)
						.clicked()
						{
							remove = Some(index);
						}
					});
					ui.add_space(6.0);
				}
				if let Some(index) = remove {
					draft.rules.remove(index);
				}
				if draft.rules.len() >= tools::MAX_SERVER_RULES {
					return;
				}
				let mut add = false;
				input_row(ui, |ui| {
					ui.add_enabled_ui(!self.new_rule.trim().is_empty(), |ui| {
						add |= design::button(
							ui,
							"server-access-add-rule",
							design::ButtonKind::Outline,
						)
						.clicked();
					});
					let field = design::input(
						ui,
						egui::TextEdit::singleline(&mut self.new_rule)
							.char_limit(tools::MAX_SERVER_RULE_CHARS)
							.hint_text(t("server-access-enter-rule")),
					);
					add |=
						field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
				});
				if add && !self.new_rule.trim().is_empty() {
					draft
						.rules
						.push(std::mem::take(&mut self.new_rule).trim().to_owned());
				}
				let unused = |(_, text): &(&str, &str)| !draft.rules.contains(&t(text));
				let examples: Vec<_> = EXAMPLE_RULES.into_iter().filter(unused).collect();
				if examples.is_empty() {
					return;
				}
				ui.add_space(12.0);
				design::label(ui, "server-access-examples");
				ui.horizontal_wrapped(|ui| {
					ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
					for (label, text) in examples {
						if design::button(ui, label, design::ButtonKind::Outline).clicked() {
							draft.rules.push(t(text));
						}
					}
				});
			});
		});
	}
	pub fn save_bar(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		let ready = self.access.as_ref().is_some_and(|draft| {
			draft.valid() && (!draft.rules_required || !draft.rules.is_empty())
		});
		let (save, reset) = design::save_bar(
			ui,
			state
				.server_admin
				.saving
				.then_some("server-settings-save-bar-saving-changes"),
			ready && !state.server_admin.pending && (state.demo || state.gateway_connected),
			!state.server_admin.pending,
		);
		if !ready {
			design::hint(ui, "server-access-needs-rule");
		}
		if reset {
			self.access = None;
			self.new_rule.clear();
		} else if save && let Some(draft) = self.access.clone() {
			self.send(state, guild, Action::SetAccess(draft), commands);
		}
	}

	// ---- Groups on other pages ----

	pub fn widget(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		design::section(ui, "server-widget-title", Some("server-widget-subtitle"));
		self.status(ui, state, guild, Tool::Widget, commands);
		let Some(widget) = state.server_admin.tools.widget else {
			design::card(ui, |ui| {
				crate::skeleton::form::switch(ui, "", "server-widget-enable", None);
			});
			return;
		};
		let mut draft = widget;
		ui.add_enabled_ui(!state.server_admin.pending, |ui| {
			design::card(ui, |ui| {
				design::switch(
					ui,
					"server-widget-enable",
					Some("server-widget-enable-detail"),
					&mut draft.enabled,
				);
				design::card_divider(ui);
				design::row(
					ui,
					"server-widget-channel",
					Some("server-widget-channel-detail"),
					|ui| {
						crate::server_settings::pick_channel(
							ui,
							state,
							guild,
							"server-widget",
							&mut draft.channel,
							"server-widget-no-invite",
							false,
						);
					},
				);
				if draft.enabled {
					design::card_divider(ui);
					let url = format!("https://discord.com/api/guilds/{guild}/widget.json");
					design::row(ui, "server-widget-json", Some(&url), |ui| {
						if design::button(ui, "server-template-copy", design::ButtonKind::Outline)
							.clicked()
						{
							ui.ctx().copy_text(url.clone());
						}
					});
				}
			});
		});
		if draft != widget {
			let next = Widget { ..draft };
			self.send(state, guild, Action::SetWidget(next), commands);
		}
	}
	pub fn vanity(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		let Some(Some(Vanity { code, uses })) = state.server_admin.tools.vanity.clone() else {
			return;
		};
		let draft = self
			.vanity
			.get_or_insert_with(|| code.clone().unwrap_or_default());
		let mut save = false;
		ui.horizontal(|ui| {
			ui.spacing_mut().item_spacing.x = 8.0;
			let p = design::palette(ui);
			ui.label(RichText::new("discord.gg/").size(14.0).color(p.muted));
			input_row(ui, |ui| {
				let ready = tools::valid_code(draft)
					&& code.as_ref() != Some(draft)
					&& !state.server_admin.pending;
				save = ui
					.add_enabled_ui(ready, |ui| {
						design::button(ui, "server-boost-vanity-save", design::ButtonKind::Primary)
					})
					.inner
					.clicked();
				design::input(ui, egui::TextEdit::singleline(draft).char_limit(25));
			});
		});
		if code.is_some() {
			design::hint(
				ui,
				&crate::i18n::translate_count(
					"server-template-uses",
					usize::try_from(uses).unwrap_or(usize::MAX),
					&[],
				),
			);
		}
		if save {
			let action = Action::SetVanity(draft.clone());
			self.send(state, guild, action, commands);
		}
	}
	pub fn moderator_mfa(
		&mut self,
		state: &mut State,
		guild: Id,
		required: bool,
		commands: &mut Vec<Command>,
	) {
		self.send(state, guild, Action::SetModeratorMfa(required), commands);
	}

	// ---- Dialogs ----

	pub fn overlays(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		self.sound_dialog(ctx, state, guild, commands);
		let Some(removal) = &self.removal else {
			return;
		};
		let (title, message, confirm, name) = match removal {
			Removal::Ban(_, name) => (
				"server-bans-revoke-title",
				"server-bans-revoke-message",
				"server-bans-revoke",
				name.as_str(),
			),
			Removal::Rule(_, name) => (
				"server-automod-delete",
				"server-automod-delete-message",
				"server-automod-delete",
				name.as_str(),
			),
			Removal::Sound(_, name) => (
				"server-soundboard-delete",
				"server-soundboard-delete-message",
				"server-soundboard-delete",
				name.as_str(),
			),
			Removal::Template(_) => (
				"server-template-delete",
				"server-template-delete-message",
				"server-template-delete",
				"",
			),
		};
		let mut dialog = dialog::Confirm::new(
			"server-tools-remove",
			title,
			crate::i18n::translate_args(message, &[("name", name)]),
		)
		.danger()
		.confirm_label(confirm)
		.enabled(!state.server_admin.pending);
		if let Some(error) = state.server_admin.error {
			dialog = dialog.note(dialog::Level::Error, error);
		}
		match dialog.show(ctx) {
			Some(dialog::Choice::Confirmed) => {
				let action = match removal {
					Removal::Ban(user, _) => Action::Unban(*user),
					Removal::Rule(id, _) => Action::DeleteRule(*id),
					Removal::Sound(id, _) => Action::DeleteSound(*id),
					Removal::Template(code) => Action::DeleteTemplate(code.clone()),
				};
				self.send(state, guild, action, commands);
			}
			Some(dialog::Choice::Cancelled) if !state.server_admin.pending => self.removal = None,
			_ => {}
		}
	}
	fn sound_dialog(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		let Some(draft) = &mut self.sound else {
			return;
		};
		let busy = state.server_admin.pending;
		let (mut save, mut cancel) = (false, false);
		let new = draft.id.is_none();
		let action = if new {
			Action::CreateSound {
				name: draft.name.trim().to_owned(),
				sound: String::new(),
				volume: f32::from(draft.volume) / 100.0,
				emoji: draft.emoji.clone(),
			}
		} else {
			Action::EditSound {
				id: draft.id.unwrap_or(Id(0)),
				name: draft.name.trim().to_owned(),
				volume: f32::from(draft.volume) / 100.0,
				emoji: draft.emoji.clone(),
				emoji_id: draft.emoji_id.filter(|_| draft.emoji.is_none()),
			}
		};
		let ready = (2..=32).contains(&draft.name.trim().chars().count());
		let picker = &mut self.picker;
		let response = dialog::Dialog::new(
			"server-sound",
			if new {
				"server-soundboard-upload"
			} else {
				"server-soundboard-edit"
			},
		)
		.width(440.0)
		.show(ctx, |d| {
			d.content(|ui| {
				ui.add_enabled_ui(!busy, |ui| {
					dialog::label(ui, "server-soundboard-name");
					ui.horizontal(|ui| {
						ui.spacing_mut().item_spacing.x = 8.0;
						picker.unicode_button(ui, &mut draft.emoji);
						dialog::input(
							ui,
							egui::TextEdit::singleline(&mut draft.name).char_limit(32),
						);
					});
					dialog::hint(ui, "server-soundboard-name-detail");
					ui.add_space(14.0);
					design::slider_row(
						ui,
						"server-soundboard-volume",
						None,
						&mut draft.volume,
						0..=100,
						"%",
					);
				});
				if let Some(error) = state.server_admin.error {
					ui.add_space(12.0);
					dialog::notice(ui, dialog::Level::Error, error);
				}
			});
			d.footer(|ui| {
				ui.add_enabled_ui(ready && !busy, |ui| {
					save = dialog::action(
						ui,
						if new {
							"server-soundboard-upload"
						} else {
							"server-soundboard-save"
						},
						dialog::Action::Primary,
					)
					.clicked();
				});
				cancel =
					dialog::action(ui, "server-tools-cancel", dialog::Action::Neutral).clicked();
			});
		});
		if save {
			let action = match action {
				Action::CreateSound {
					name,
					volume,
					emoji,
					..
				} => Action::CreateSound {
					name,
					volume,
					emoji,
					sound: draft.uri.clone(),
				},
				action => action,
			};
			self.send(state, guild, action, commands);
		} else if (cancel || response.close) && !busy {
			self.sound = None;
		}
	}
}

impl RuleDraft {
	fn new(rule: Rule) -> Self {
		Self {
			keywords: rule.keywords.join(", "),
			patterns: rule.patterns.join("\n"),
			allowed: rule.allowed.join(", "),
			rule,
		}
	}
	fn collect(&mut self) {
		self.rule.keywords = split_words(&self.keywords, true);
		self.rule.patterns = split_words(&self.patterns, false);
		self.rule.allowed = split_words(&self.allowed, true);
	}
	fn words(&mut self, ui: &mut egui::Ui, custom: bool) {
		if custom {
			word_list(
				ui,
				&mut self.keywords,
				"server-automod-keywords",
				"server-automod-keywords-detail",
				(self.rule.keywords.len(), tools::MAX_KEYWORDS),
				4,
			);
			ui.add_space(12.0);
			word_list(
				ui,
				&mut self.patterns,
				"server-automod-patterns",
				"server-automod-patterns-detail",
				(self.rule.patterns.len(), tools::MAX_PATTERNS),
				2,
			);
			ui.add_space(12.0);
		}
		let limit = self.rule.allowed_limit();
		word_list(
			ui,
			&mut self.allowed,
			"server-automod-allowed",
			"server-automod-allowed-detail",
			(self.rule.allowed.len(), limit),
			2,
		);
	}
}

struct RuleKind {
	trigger: u8,
	icon: Icon,
	title: &'static str,
	detail: &'static str,
	responses: &'static [(Icon, &'static str)],
}
const BLOCK: (Icon, &str) = (Icon::Close, "server-automod-response-block");
const ALERT: (Icon, &str) = (Icon::Hash, "server-automod-response-alert");
const TIMEOUT: (Icon, &str) = (Icon::Lock, "server-automod-response-timeout");
const QUARANTINE: (Icon, &str) = (Icon::EyeSlash, "server-automod-response-quarantine");
const RULE_KINDS: [RuleKind; 5] = [
	RuleKind {
		trigger: trigger::MENTIONS,
		icon: Icon::Megaphone,
		title: "server-automod-kind-mentions",
		detail: "server-automod-kind-mentions-detail",
		responses: &[BLOCK, ALERT, TIMEOUT],
	},
	RuleKind {
		trigger: trigger::SPAM,
		icon: Icon::ShieldWarning,
		title: "server-automod-kind-spam",
		detail: "server-automod-kind-spam-detail",
		responses: &[BLOCK, ALERT],
	},
	RuleKind {
		trigger: trigger::PRESET,
		icon: Icon::Fire,
		title: "server-automod-kind-presets",
		detail: "server-automod-kind-presets-detail",
		responses: &[BLOCK, ALERT],
	},
	RuleKind {
		trigger: trigger::KEYWORD,
		icon: Icon::Pencil,
		title: "server-automod-kind-words",
		detail: "server-automod-kind-words-detail",
		responses: &[BLOCK, ALERT, TIMEOUT],
	},
	RuleKind {
		trigger: trigger::PROFILE,
		icon: Icon::Profile,
		title: "server-automod-kind-profile",
		detail: "server-automod-kind-profile-detail",
		responses: &[QUARANTINE, ALERT],
	},
];
const PRESETS: [(u8, &str, &str); 3] = [
	(
		1,
		"server-automod-preset-profanity",
		"server-automod-preset-profanity-detail",
	),
	(
		3,
		"server-automod-preset-slurs",
		"server-automod-preset-slurs-detail",
	),
	(
		2,
		"server-automod-preset-sexual",
		"server-automod-preset-sexual-detail",
	),
];
const EXAMPLE_RULES: [(&str, &str); 4] = [
	(
		"server-access-example-civil",
		"server-access-example-civil-text",
	),
	(
		"server-access-example-spam",
		"server-access-example-spam-text",
	),
	(
		"server-access-example-nsfw",
		"server-access-example-nsfw-text",
	),
	(
		"server-access-example-safe",
		"server-access-example-safe-text",
	),
];
const TIMEOUTS: [(u32, &str); 6] = [
	(60, "server-automod-time-minute"),
	(300, "server-automod-time-five-minutes"),
	(600, "server-automod-time-ten-minutes"),
	(3600, "server-automod-time-hour"),
	(86_400, "server-automod-time-day"),
	(604_800, "server-automod-time-week"),
];

fn timeout_select(ui: &mut egui::Ui, timeout: &mut Option<u32>) {
	let label = match *timeout {
		None => t("server-automod-timeout-none"),
		Some(seconds) => TIMEOUTS
			.iter()
			.find(|(value, _)| *value == seconds)
			.map_or_else(|| format!("{seconds} s"), |(_, label)| t(label)),
	};
	design::Select::from_id_salt("automod-timeout")
		.selected_text(label)
		.width(240.0_f32.min(ui.available_width()))
		.show_ui(ui, |ui| {
			ui.selectable_value(timeout, None, t("server-automod-timeout-none"));
			for (seconds, label) in TIMEOUTS {
				ui.selectable_value(timeout, Some(seconds), t(label));
			}
		});
}

/// Exempt roles and channels as removable chips, each list with a picker to add to it.
fn exemptions(ui: &mut egui::Ui, state: &State, guild: Id, rule: &mut Rule) {
	let roles = state.guild_roles(guild).unwrap_or_default();
	ui.push_id("exempt-roles", |ui| {
		let names: Vec<_> = roles
			.iter()
			.filter(|role| role.id != guild)
			.map(|role| (role.id, role.name.clone()))
			.collect();
		exemption_list(
			ui,
			"server-automod-exempt-roles",
			&names,
			&mut rule.exempt_roles,
			tools::MAX_EXEMPT_ROLES,
		);
	});
	ui.add_space(10.0);
	ui.push_id("exempt-channels", |ui| {
		let names: Vec<_> = state
			.channels
			.iter()
			.filter(|channel| {
				channel.guild == Some(guild)
					&& matches!(channel.kind, 0 | 2 | 5 | 13 | 15 | 16)
					&& state.can_view(channel.id)
			})
			.map(|channel| (channel.id, format!("#{}", channel.name)))
			.collect();
		exemption_list(
			ui,
			"server-automod-exempt-channels",
			&names,
			&mut rule.exempt_channels,
			tools::MAX_EXEMPT_CHANNELS,
		);
	});
}
fn exemption_list(
	ui: &mut egui::Ui,
	title: &str,
	names: &[(Id, String)],
	chosen: &mut Vec<Id>,
	limit: usize,
) {
	design::label(ui, title);
	let mut remove = None;
	if !chosen.is_empty() {
		ui.horizontal_wrapped(|ui| {
			ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
			for id in chosen.iter() {
				let name = names
					.iter()
					.find(|(known, _)| known == id)
					.map_or_else(|| id.to_string(), |(_, name)| name.clone());
				if design::text_action(ui, &format!("{name}  ×"))
					.on_hover_text(t("server-automod-exempt-remove"))
					.clicked()
				{
					remove = Some(*id);
				}
			}
		});
	}
	if let Some(id) = remove {
		chosen.retain(|known| *known != id);
	}
	ui.add_enabled_ui(chosen.len() < limit, |ui| {
		design::Select::from_id_salt("add")
			.selected_text(t("server-automod-exempt-add"))
			.width(280.0_f32.min(ui.available_width()))
			.show_ui(ui, |ui| {
				for (id, name) in names.iter().filter(|(id, _)| !chosen.contains(id)) {
					if ui.selectable_label(false, name).clicked() {
						remove = Some(*id);
					}
				}
			});
	});
	if let Some(id) = remove.filter(|id| !chosen.contains(id) && names.iter().any(|(n, _)| n == id))
		&& chosen.len() < limit
	{
		chosen.push(id);
	}
}

fn word_list(
	ui: &mut egui::Ui,
	text: &mut String,
	title: &str,
	detail: &str,
	(used, limit): (usize, usize),
	rows: usize,
) {
	ui.horizontal(|ui| {
		design::label(ui, title);
		ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
			let p = design::palette(ui);
			ui.label(
				RichText::new(format!("{used} / {limit}"))
					.size(12.0)
					.color(if used > limit { p.danger } else { p.muted }),
			);
		});
	});
	design::input(
		ui,
		egui::TextEdit::multiline(text)
			.desired_rows(rows)
			.char_limit(
				limit
					.saturating_mul(tools::MAX_KEYWORD_CHARS + 2)
					.min(64 * 1024),
			),
	);
	design::hint(ui, detail);
}

fn join_modes(ui: &mut egui::Ui, draft: &mut Access) {
	design::section(ui, "server-access-join", Some("server-access-join-detail"));
	let modes = [
		(
			Icon::Lock,
			"server-access-invite",
			"server-access-invite-detail",
			!draft.apply && !draft.discoverable,
			true,
		),
		(
			Icon::Inbox,
			"server-access-apply",
			"server-access-apply-detail",
			draft.apply && !draft.discoverable,
			!draft.discoverable,
		),
		(
			Icon::Globe,
			"server-access-discoverable",
			"server-access-discoverable-detail",
			draft.discoverable,
			false,
		),
	];
	let gap = 10.0;
	let width = ui.available_width();
	let columns = if width >= 520.0 { 3 } else { 1 };
	let tile = (width - gap * (columns - 1) as f32) / columns as f32;
	egui::Grid::new("server-access-modes")
		.num_columns(columns)
		.cell_margin(design::grid_gaps(gap as i8, gap as i8))
		.show(ui, |ui| {
			for (index, (icon, title, detail, selected, enabled)) in modes.into_iter().enumerate() {
				let clicked = ui
					.add_enabled_ui(enabled, |ui| {
						mode_tile(ui, tile, icon, title, detail, selected)
					})
					.inner;
				if clicked && !draft.discoverable {
					draft.apply = index == 1;
				}
				if (index + 1) % columns == 0 {
					ui.end_row();
				}
			}
		});
	if draft.discoverable {
		design::hint(ui, "server-access-discoverable-note");
	}
}
fn mode_tile(
	ui: &mut egui::Ui,
	width: f32,
	icon: Icon,
	title: &str,
	detail: &str,
	selected: bool,
) -> bool {
	let p = design::palette(ui);
	let (title, detail) = (t(title), t(detail));
	let text = |text: &str, font, color| {
		let mut job =
			egui::text::LayoutJob::simple(text.to_owned(), font, color, (width - 24.0).max(40.0));
		job.halign = egui::Align::Center;
		ui.painter().layout_job(job)
	};
	let lit = ui.is_enabled() || selected;
	let dim = |color: egui::Color32| {
		if lit {
			color
		} else {
			color.gamma_multiply(0.5)
		}
	};
	let heading = text(
		&title,
		egui::FontId::new(15.0, design::medium_family(ui.ctx())),
		dim(p.text_strong),
	);
	let body = text(&detail, egui::FontId::proportional(13.0), dim(p.muted));
	let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 138.0), egui::Sense::click());
	response.widget_info(|| {
		egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), selected, &title)
	});
	let hot = ui.is_enabled() && (response.hovered() || response.has_focus());
	let fill = if selected || hot { p.hover } else { p.raised };
	let edge = if selected { p.accent } else { p.border };
	ui.painter().rect(
		rect,
		10,
		fill,
		egui::Stroke::new(if selected { 2.0 } else { 1.0 }, edge),
		egui::StrokeKind::Inside,
	);
	let glyph = egui::Rect::from_center_size(
		egui::pos2(rect.center().x, rect.top() + 28.0),
		Vec2::splat(22.0),
	);
	crate::icons::paint(
		ui.painter(),
		icon,
		glyph,
		dim(if selected { p.accent } else { p.text }),
	);
	let y = glyph.bottom() + 10.0;
	let below = y + heading.size().y + 4.0;
	ui.painter()
		.galley(egui::pos2(rect.center().x, y), heading, p.text_strong);
	ui.painter()
		.galley(egui::pos2(rect.center().x, below), body, p.muted);
	response.clicked()
}

/// A text field that fills the row up to the button added before it, at the right edge.
fn input_row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
	let size = egui::vec2(ui.available_width(), design::BUTTON_HEIGHT);
	ui.allocate_ui_with_layout(
		size,
		egui::Layout::right_to_left(egui::Align::Center),
		|ui| {
			ui.spacing_mut().item_spacing.x = 8.0;
			add(ui);
		},
	);
}

/// Avatar, name and one supporting line, with an action at the right.
fn person_row<R>(
	ui: &mut egui::Ui,
	avatars: &mut Avatars,
	user: &model::User,
	detail: &str,
	demo: bool,
	action: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
	let p = design::palette(ui);
	ui.horizontal(|ui| {
		ui.spacing_mut().item_spacing.x = 12.0;
		let (rect, _) = ui.allocate_exact_size(Vec2::splat(38.0), egui::Sense::hover());
		avatars.paint_user(ui, user, 38.0, rect, demo);
		let width = (ui.available_width() - 150.0).max(80.0);
		ui.allocate_ui_with_layout(
			egui::vec2(width, 38.0),
			egui::Layout::top_down(egui::Align::Min),
			|ui| {
				ui.spacing_mut().item_spacing.y = 2.0;
				ui.add(
					egui::Label::new(design::medium(ui, &user.name, 15.0).color(p.text_strong))
						.truncate(),
				);
				ui.add(
					egui::Label::new(RichText::new(detail).size(13.0).color(p.muted)).truncate(),
				)
				.on_hover_text(detail);
			},
		);
		ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), action)
			.inner
	})
	.inner
}

/// A numbered step of an editor: its marker beside a titled card.
fn step(ui: &mut egui::Ui, number: u8, title: &str, add: impl FnOnce(&mut egui::Ui)) {
	let p = design::palette(ui);
	ui.horizontal(|ui| {
		ui.spacing_mut().item_spacing.x = 10.0;
		let (rect, _) = ui.allocate_exact_size(Vec2::splat(24.0), egui::Sense::hover());
		ui.painter().circle_filled(rect.center(), 12.0, p.selected);
		ui.painter().text(
			rect.center(),
			egui::Align2::CENTER_CENTER,
			number,
			egui::FontId::new(13.0, design::semibold_family(ui.ctx())),
			p.text_strong,
		);
		ui.label(design::medium(ui, t(title), 15.0).color(p.text_strong));
	});
	ui.add_space(6.0);
	design::card(ui, add);
	ui.add_space(16.0);
}

pub(super) fn icon_disc(ui: &mut egui::Ui, icon: Icon) {
	let p = design::palette(ui);
	let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), egui::Sense::hover());
	ui.painter().circle_filled(rect.center(), 20.0, p.selected);
	crate::icons::paint(ui.painter(), icon, rect.shrink(10.0), p.text);
}
pub(super) fn chip(ui: &mut egui::Ui, icon: Icon, label: &str) {
	let p = design::palette(ui);
	egui::Frame::new()
		.fill(p.base)
		.corner_radius(10)
		.inner_margin(egui::Margin::symmetric(8, 2))
		.show(ui, |ui| {
			ui.spacing_mut().interact_size.y = 16.0;
			ui.horizontal(|ui| {
				ui.spacing_mut().item_spacing.x = 5.0;
				ui.set_height(16.0);
				let (rect, _) = ui.allocate_exact_size(Vec2::splat(12.0), egui::Sense::hover());
				crate::icons::paint(ui.painter(), icon, rect, p.muted);
				ui.label(RichText::new(t(label)).size(12.0).color(p.muted));
			});
		});
}
/// The switch control alone, for rows that carry other actions beside it.
fn compact_switch(ui: &mut egui::Ui, name: &str, enabled: &mut bool) -> bool {
	let p = design::palette(ui);
	let (rect, mut response) = ui.allocate_exact_size(egui::vec2(40.0, 24.0), egui::Sense::click());
	if response.clicked() {
		*enabled = !*enabled;
		response.mark_changed();
	}
	response.widget_info(|| {
		egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *enabled, name)
	});
	let on = ui.ctx().animate_bool_responsive(response.id, *enabled);
	let track = p.muted.gamma_multiply(0.5).lerp_to_gamma(p.accent, on);
	ui.painter().rect_filled(rect, 12, track);
	let x = egui::lerp(rect.left() + 12.0..=rect.right() - 12.0, on);
	ui.painter()
		.circle_filled(egui::pos2(x, rect.center().y), 8.5, egui::Color32::WHITE);
	if response.has_focus() {
		ui.painter().rect_stroke(
			rect.expand(2.0),
			14,
			egui::Stroke::new(2.0, p.accent),
			egui::StrokeKind::Outside,
		);
	}
	response.changed()
}
fn pending_rows(ui: &mut egui::Ui, count: usize) {
	use crate::skeleton::{bar, circle, custom, outline, width_factor};
	let mut label = t("server-tools-loading");
	for index in 0..count {
		let size = egui::vec2(ui.available_width(), 72.0);
		custom(
			ui,
			&std::mem::take(&mut label),
			size,
			|painter, rect, fill| {
				outline(painter, fill, rect, 8.0);
				circle(
					painter,
					fill,
					egui::pos2(rect.left() + 38.0, rect.center().y),
					20.0,
				);
				let left = rect.left() + 74.0;
				let width = (rect.width() - 200.0).max(60.0) * width_factor(index);
				bar(
					painter,
					fill,
					egui::pos2(left, rect.center().y - 15.0),
					egui::vec2(width * 0.6, 12.0),
				);
				bar(
					painter,
					fill,
					egui::pos2(left, rect.center().y + 5.0),
					egui::vec2(width, 10.0),
				);
			},
		);
		ui.add_space(10.0);
	}
}
