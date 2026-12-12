//! Discord's "Registered Games" settings page: activity sharing, the game detection currently
//! sees, and Added Games — detected and user-added games with their last-played time, inline
//! renaming, and hiding or restoring wrong detections.
use crate::{MessagingUi, design, i18n::translate as tr, icons};
use egui::RichText;
use model::registered_games::{self as games, RegisteredGame};

#[derive(Default)]
pub(super) struct Page {
	/// The "Add it!" picker is open.
	adding: bool,
	query: String,
	selected: Option<String>,
	editing: Option<Edit>,
}

/// Which list shows a name editor. The running game is in both, so the executable alone would
/// open two editors on one draft that fight over focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
	Current,
	Added,
}

/// A rename in progress.
struct Edit {
	slot: Slot,
	executable: String,
	/// Name and application when the edit started.
	name: String,
	application: Option<model::Id>,
	draft: String,
	/// The editor's widget ID. It stays the same when the edit moves to the game's other row,
	/// so focus and that frame's keys move with it. Each new edit gets its own, so it never
	/// inherits the focus loss of the editor it replaced.
	editor: egui::Id,
}

/// Rows past this stay reachable through the filter instead of one very long list.
const MAX_PICKER_ROWS: usize = 200;
/// Height of the program list once it scrolls.
const PICKER_HEIGHT: f32 = 240.0;
/// A [`process_row`]: program glyph, name and path.
const PROCESS_ROW: f32 = 40.0;

impl MessagingUi {
	pub(super) fn registered_games_settings(&mut self, ui: &mut egui::Ui, demo: bool) {
		let p = design::palette(ui);
		heading(ui, "settings-activity-current-game");
		ui.add_space(4.0);
		let running = self.running_game.clone();
		self.settle_edit(running.as_ref());
		design::card(ui, |ui| {
			ui.spacing_mut().item_spacing.y = 4.0;
			if self.settings.games.adding {
				self.process_picker(ui, demo);
				return;
			}
			if let Some(game) = &running {
				ui.horizontal(|ui| {
					self.game_icon(ui, game.application, &game.name, demo);
					ui.vertical(|ui| {
						ui.spacing_mut().item_spacing.y = 2.0;
						self.editable_name(
							ui,
							Slot::Current,
							&game.executable,
							&game.name,
							game.application,
						);
						ui.label(
							RichText::new(tr("settings-activity-now-playing"))
								.size(13.0)
								.color(p.positive),
						);
					});
					ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
						if remove_button(ui, "settings-activity-stop-detecting-current").clicked() {
							hide(&mut self.registered_games, game);
							self.running_game = None;
						}
					});
				});
			} else if let Some(own) = self
				.own_game
				.as_deref()
				.filter(|_| self.share_game_activity)
			{
				// A game speaking Rich Presence names itself; there is nothing to rename.
				ui.label(design::semibold(ui, own, 16.0).color(p.text_strong));
				ui.label(
					RichText::new(tr("settings-activity-reported-by-game"))
						.size(13.0)
						.color(p.muted),
				);
			} else {
				ui.label(
					design::semibold(ui, tr("settings-activity-no-game-detected"), 16.0)
						.color(p.text_strong),
				);
				if !self.share_game_activity {
					ui.label(
						RichText::new(tr("settings-activity-turn-on-sharing"))
							.size(13.0)
							.color(p.muted),
					);
				}
			}
			ui.horizontal(|ui| {
				ui.spacing_mut().item_spacing.x = 4.0;
				ui.label(
					RichText::new(tr("settings-activity-not-seeing-your-game"))
						.size(14.0)
						.color(p.muted),
				);
				let add = ui.add(
					egui::Label::new(
						design::medium(ui, tr("settings-activity-add-it"), 14.0).color(p.link),
					)
					.sense(egui::Sense::click()),
				);
				if add
					.on_hover_cursor(egui::CursorIcon::PointingHand)
					.clicked()
				{
					let games = &mut self.settings.games;
					games.adding = true;
					games.query.clear();
					games.selected = None;
					self.running_processes = None;
					self.running_processes_request = !demo;
					if demo {
						self.running_processes = Some(
							[
								"/opt/synthetic/My Game/game.x86_64",
								"/usr/bin/synthetic-tool",
							]
							.map(str::to_owned)
							.to_vec(),
						);
					}
				}
			});
		});
		design::divider(ui);
		heading(ui, "settings-activity-added-games");
		if self.registered_games.is_empty() {
			ui.label(
				RichText::new(tr("settings-activity-no-games-added"))
					.size(14.0)
					.color(p.muted),
			);
			return;
		}
		ui.add_space(4.0);
		let today = crate::local_time::now().date();
		let mut remove = None;
		let mut restore = None;
		// Discord lists the most recently played first; never-played entries keep their order.
		let mut order: Vec<usize> = (0..self.registered_games.len()).collect();
		order.sort_by_key(|&index| std::cmp::Reverse(self.registered_games[index].last_played));
		for index in order {
			let game = self.registered_games[index].clone();
			let playing = running
				.as_ref()
				.is_some_and(|r| r.executable == game.executable);
			design::card(ui, |ui| {
				ui.horizontal(|ui| {
					self.game_icon(ui, game.application, &game.name, demo);
					ui.vertical(|ui| {
						ui.spacing_mut().item_spacing.y = 2.0;
						ui.set_max_width((ui.available_width() - 120.0).max(120.0));
						if game.hidden {
							ui.label(design::semibold(ui, &game.name, 16.0).color(p.muted));
						} else {
							self.editable_name(
								ui,
								Slot::Added,
								&game.executable,
								&game.name,
								game.application,
							);
						}
						let (detail, color) = if game.hidden {
							(tr("settings-activity-hidden"), p.muted)
						} else if playing {
							(tr("settings-activity-now-playing"), p.positive)
						} else {
							(game_detail(&game, today), p.muted)
						};
						ui.add(
							egui::Label::new(RichText::new(detail).size(12.0).color(color))
								.truncate(),
						)
						.on_hover_text(&game.executable);
					});
					ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
						if game.hidden {
							if design::button(
								ui,
								"settings-activity-restore",
								design::ButtonKind::Outline,
							)
							.on_hover_text(tr("settings-activity-restore-hint"))
							.clicked()
							{
								restore = Some(index);
							}
						} else if remove_button(
							ui,
							if game.detected() {
								"settings-activity-stop-detecting"
							} else {
								"settings-activity-remove-game"
							},
						)
						.clicked()
						{
							remove = Some(index);
						}
					});
				});
			});
		}
		if let Some(index) = restore {
			self.registered_games[index].hidden = false;
		}
		if let Some(index) = remove {
			// A click on Remove already saved the draft through focus loss. A press without a
			// click (keyboard or screen reader) leaves it open, so drop it rather than save it
			// back as a new entry later.
			let executable = &self.registered_games[index].executable;
			let page = &mut self.settings.games;
			if page
				.editing
				.as_ref()
				.is_some_and(|edit| edit.executable == *executable)
			{
				page.editing = None;
			}
			// A game Discord knows would be detected right back, so it stays as hidden.
			let game = &mut self.registered_games[index];
			if game.detected() {
				game.hidden = true;
			} else {
				self.registered_games.remove(index);
			}
		}
	}

	/// Discord's application artwork, as in the official list; a user-added game has no
	/// application, so it keeps the controller glyph.
	fn game_icon(
		&mut self,
		ui: &mut egui::Ui,
		application: Option<model::Id>,
		name: &str,
		demo: bool,
	) {
		if let Some(id) = application {
			let key = model::ActivityImage::Application(id).key();
			self.avatars.show_icon(ui, Some(key), 40.0, demo, name);
		} else {
			let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(40.0), egui::Sense::hover());
			let icon = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(24.0));
			icons::paint(
				ui.painter(),
				icons::Icon::GameController,
				icon,
				design::palette(ui).muted,
			);
		}
	}

	/// Click the name to rename it; Enter, focus loss or clicking another name saves, Escape
	/// cancels. [`Self::settle_edit`] handles an edit whose row is no longer drawn.
	fn editable_name(
		&mut self,
		ui: &mut egui::Ui,
		slot: Slot,
		executable: &str,
		name: &str,
		application: Option<model::Id>,
	) {
		let p = design::palette(ui);
		let editing = &mut self.settings.games.editing;
		if let Some(edit) = editing
			.as_mut()
			.filter(|edit| edit.slot == slot && edit.executable == executable)
		{
			let response = design::input(
				ui,
				egui::TextEdit::singleline(&mut edit.draft)
					.id(edit.editor)
					.align(egui::Align2::LEFT_CENTER)
					.char_limit(games::MAX_NAME)
					.font(egui::FontId::new(15.0, design::medium_family(ui.ctx()))),
			);
			if !response.has_focus() && !response.lost_focus() {
				response.request_focus();
			}
			let cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
			if (response.lost_focus() || cancel)
				&& let Some(edit) = editing.take().filter(|_| !cancel)
			{
				save(&mut self.registered_games, edit);
			}
			return;
		}
		let label = ui
			.add(
				egui::Label::new(design::semibold(ui, name, 16.0).color(p.text_strong))
					.truncate()
					.sense(egui::Sense::click()),
			)
			.on_hover_cursor(egui::CursorIcon::Text)
			.on_hover_text(tr("settings-activity-click-to-rename"));
		if label.hovered() {
			let rect = egui::Rect::from_min_size(
				egui::pos2(label.rect.right() + 6.0, label.rect.center().y - 7.0),
				egui::Vec2::splat(14.0),
			);
			icons::paint(ui.painter(), icons::Icon::Pencil, rect, p.muted);
		}
		if label.clicked() {
			if let Some(open) = editing.take() {
				save(&mut self.registered_games, open);
			}
			// The name passed in is from before the save above, so read the saved one.
			let name = self
				.registered_games
				.iter()
				.find(|g| g.executable == executable)
				.map_or(name, |g| g.name.as_str());
			*editing = Some(Edit {
				slot,
				executable: executable.to_owned(),
				name: name.to_owned(),
				application,
				draft: name.to_owned(),
				// One click opens at most one edit a pass, so the pass number keeps it unique.
				editor: egui::Id::unique(("registered-game-rename", ui.ctx().cumulative_pass_nr())),
			});
		}
	}

	/// Keeps a rename alive when the row that showed its editor is gone, since only a drawn
	/// editor can save or cancel it. It moves to the other row of the same game. With no row
	/// left, a rename from the Current Game card is saved, as on focus loss (the game stopped or
	/// activity sharing paused), and any other is dropped, so a removed game is not added back.
	fn settle_edit(&mut self, running: Option<&games::RunningGame>) {
		let page = &mut self.settings.games;
		let Some(edit) = &mut page.editing else {
			return;
		};
		let in_current =
			!page.adding && running.is_some_and(|game| game.executable == edit.executable);
		let in_added = self
			.registered_games
			.iter()
			.any(|g| !g.hidden && g.executable == edit.executable);
		let has_own_row = match edit.slot {
			Slot::Current => in_current,
			Slot::Added => in_added,
		};
		if has_own_row {
			return;
		}
		if in_current {
			edit.slot = Slot::Current;
		} else if in_added {
			edit.slot = Slot::Added;
		} else if let Some(edit) = page.editing.take()
			&& edit.slot == Slot::Current
		{
			save(&mut self.registered_games, edit);
		}
	}

	fn process_picker(&mut self, ui: &mut egui::Ui, demo: bool) {
		let p = design::palette(ui);
		ui.label(
			design::semibold(ui, tr("settings-activity-add-a-game"), 16.0).color(p.text_strong),
		);
		ui.label(
			RichText::new(tr("settings-activity-choose-program"))
				.size(13.0)
				.color(p.muted),
		);
		ui.add_space(6.0);
		let picker = &mut self.settings.games;
		design::input(
			ui,
			egui::TextEdit::singleline(&mut picker.query)
				.align(egui::Align2::LEFT_CENTER)
				.hint_text(tr("settings-activity-search-programs"))
				.char_limit(64),
		);
		ui.add_space(4.0);
		match &self.running_processes {
			None => {
				// As many rows as fill the list once it scrolls, glyph centred like the real one.
				crate::skeleton::rows(
					ui,
					&tr("settings-activity-reading-programs"),
					crate::skeleton::Row {
						height: PROCESS_ROW,
						avatar: 18.0,
						square: true,
						lines: 2,
						inset: 9.0,
					},
					(PICKER_HEIGHT / PROCESS_ROW) as usize,
				);
			}
			Some(paths) => {
				let query = picker.query.trim().to_lowercase();
				let registered = &self.registered_games;
				let candidates: Vec<&String> = paths
					.iter()
					.filter(|path| query.is_empty() || path.to_lowercase().contains(&query))
					.filter(|path| {
						let key = games::normalize(path);
						!registered
							.iter()
							.any(|g| !g.hidden && Some(&g.executable) == key.as_ref())
					})
					.take(MAX_PICKER_ROWS)
					.collect();
				if candidates.is_empty() {
					design::hint(ui, "settings-activity-no-matching-programs");
				}
				egui::ScrollArea::vertical()
					.id_salt("registered-games-picker")
					.max_height(PICKER_HEIGHT)
					.auto_shrink([false, true])
					.show(ui, |ui| {
						ui.spacing_mut().item_spacing.y = 2.0;
						for path in candidates {
							let selected = picker.selected.as_ref() == Some(path);
							let response = process_row(ui, path, selected);
							if response.clicked() {
								picker.selected = Some(path.clone());
							}
							if response.double_clicked() {
								picker.selected = Some(path.clone());
							}
						}
					});
			}
		}
		ui.add_space(8.0);
		let mut add = false;
		let mut cancel = false;
		ui.horizontal(|ui| {
			ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
				ui.add_enabled_ui(picker.selected.is_some(), |ui| {
					add = design::button(
						ui,
						"settings-activity-add-game",
						design::ButtonKind::Primary,
					)
					.clicked();
				});
				cancel = design::button(ui, "dialog-module-cancel", design::ButtonKind::Neutral)
					.clicked();
			});
		});
		if add
			&& let Some(path) = picker.selected.take()
			&& let Some(executable) = games::normalize(&path)
		{
			let name = games::default_name(&path);
			self.registered_games.retain(|g| g.executable != executable);
			if self.registered_games.len() < games::MAX_GAMES {
				self.registered_games.push(RegisteredGame {
					executable,
					name,
					application: None,
					hidden: false,
					last_played: None,
				});
			}
			cancel = true;
		}
		if cancel {
			picker.adding = false;
			picker.query.clear();
			picker.selected = None;
			if !demo {
				self.running_processes = None;
			}
		}
	}
}

fn heading(ui: &mut egui::Ui, key: &str) {
	let p = design::palette(ui);
	let label = egui::Label::new(design::medium(ui, tr(key), 22.0).color(p.text_strong));
	if crate::design::is_rtl() {
		ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
			ui.add(label);
		});
	} else {
		ui.add(label);
	}
}

/// How an entry got here and when it last ran: "Detected · Last played today".
fn game_detail(game: &RegisteredGame, today: time::Date) -> String {
	let source = if game.detected() {
		tr("settings-activity-detected")
	} else {
		game.executable.clone()
	};
	let played = game
		.last_played
		.and_then(|ms| time::OffsetDateTime::from_unix_timestamp((ms / 1000) as i64).ok())
		.map(|at| {
			let date = crate::local_time::local(at).date();
			if date == today {
				tr("settings-activity-last-played-today")
			} else if today.previous_day() == Some(date) {
				tr("settings-activity-last-played-yesterday")
			} else {
				crate::i18n::translate_args(
					"settings-activity-last-played",
					&[(
						"date",
						&format!(
							"{}-{:02}-{:02}",
							date.year(),
							u8::from(date.month()),
							date.day()
						),
					)],
				)
			}
		});
	match played {
		Some(played) => format!("{source} · {played}"),
		None => source,
	}
}

fn process_row(ui: &mut egui::Ui, path: &str, selected: bool) -> egui::Response {
	let p = design::palette(ui);
	let (rect, response) = ui.allocate_exact_size(
		egui::vec2(ui.available_width(), PROCESS_ROW),
		egui::Sense::click(),
	);
	if ui.is_rect_visible(rect) {
		let fill = if selected {
			p.selected
		} else if response.hovered() {
			p.hover
		} else {
			egui::Color32::TRANSPARENT
		};
		ui.painter().rect_filled(rect, 6, fill);
		let icon = egui::Rect::from_center_size(
			egui::pos2(rect.left() + 18.0, rect.center().y),
			egui::Vec2::splat(18.0),
		);
		icons::paint(ui.painter(), icons::Icon::GameController, icon, p.muted);
		let text = rect
			.shrink2(egui::vec2(0.0, 3.0))
			.with_min_x(rect.left() + 36.0);
		let mut child = ui.new_child(
			egui::UiBuilder::new()
				.max_rect(text)
				.layout(egui::Layout::top_down(egui::Align::Min)),
		);
		child.spacing_mut().item_spacing.y = 0.0;
		child.add(
			egui::Label::new(
				design::medium(&child, games::default_name(path), 14.0).color(p.text_strong),
			)
			.truncate()
			.selectable(false),
		);
		child.add(
			egui::Label::new(RichText::new(path).size(11.0).color(p.muted))
				.truncate()
				.selectable(false),
		);
	}
	response.widget_info(|| {
		egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, selected, path)
	});
	response
}

/// Round close control matching the saved-account rows.
fn remove_button(ui: &mut egui::Ui, hint: &str) -> egui::Response {
	let p = design::palette(ui);
	let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(28.0), egui::Sense::click());
	let over = response.hovered() || response.has_focus();
	if over {
		ui.painter()
			.circle_filled(rect.center(), 14.0, p.danger.gamma_multiply(0.16));
	}
	icons::paint(
		ui.painter(),
		icons::Icon::Close,
		rect.shrink(8.0),
		if over { p.danger } else { p.muted },
	);
	let hint = tr(hint);
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &hint));
	response.on_hover_text(hint)
}

/// Trimmed and cut to the byte bound at a character boundary.
fn clamp(name: &str) -> String {
	let mut name = name.trim().to_owned();
	while name.len() > games::MAX_NAME {
		name.pop();
	}
	name.trim_end().to_owned()
}

/// Keeps a finished edit unless its draft is invalid or unchanged.
fn save(list: &mut Vec<RegisteredGame>, edit: Edit) {
	let name = clamp(&edit.draft);
	if games::valid_name(&name) && name != edit.name {
		rename(list, &edit.executable, name, edit.application);
	}
}

fn rename(
	list: &mut Vec<RegisteredGame>,
	executable: &str,
	name: String,
	application: Option<model::Id>,
) {
	if let Some(game) = list.iter_mut().find(|g| g.executable == executable) {
		game.name = name;
	} else if list.len() < games::MAX_GAMES {
		list.push(RegisteredGame {
			executable: executable.to_owned(),
			name,
			application,
			hidden: false,
			last_played: None,
		});
	}
}

fn hide(list: &mut Vec<RegisteredGame>, game: &games::RunningGame) {
	if let Some(entry) = list.iter_mut().find(|g| g.executable == game.executable) {
		entry.hidden = true;
		entry.application = entry.application.or(game.application);
	} else if list.len() < games::MAX_GAMES {
		list.push(RegisteredGame {
			executable: game.executable.clone(),
			name: game.name.clone(),
			application: game.application,
			hidden: true,
			last_played: None,
		});
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn hiding_and_renaming_update_one_entry() {
		let running = games::RunningGame {
			executable: "lms.exe".into(),
			name: "Last Man Standing".into(),
			application: Some(model::Id(7)),
			renamed: false,
		};
		let mut list = Vec::new();
		rename(&mut list, "lms.exe", "Renamed".into(), running.application);
		hide(&mut list, &running);
		assert_eq!(list.len(), 1);
		assert!(list[0].hidden);
		assert_eq!(list[0].name, "Renamed");
		assert_eq!(clamp(&format!("  {}é ", "x".repeat(127))).len(), 127);
	}

	/// The running game is listed under Current Game and Added Games; both used to open an
	/// editor on one draft and took focus from each other, so typing and Enter never reached it.
	#[test]
	fn renaming_the_running_game_saves_although_it_is_listed_twice() {
		let executable = "opt/term/wezterm-gui";
		let ctx = egui::Context::default();
		design::apply(&ctx);
		let mut view = MessagingUi {
			registered_games: vec![RegisteredGame {
				executable: executable.into(),
				name: "wezterm-gui".into(),
				application: None,
				hidden: false,
				last_played: Some(1_700_000_000_000),
			}],
			running_game: Some(games::RunningGame {
				executable: executable.into(),
				name: "wezterm-gui".into(),
				application: None,
				renamed: false,
			}),
			..MessagingUi::default()
		};
		view.settings.games.editing = Some(Edit {
			slot: Slot::Added,
			executable: executable.into(),
			name: "wezterm-gui".into(),
			application: None,
			draft: "wezterm-gui".into(),
			editor: egui::Id::unique("test-rename"),
		});
		let frame = |view: &mut MessagingUi, events| {
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(800.0, 600.0),
					)),
					events,
					..Default::default()
				},
				|ui| view.registered_games_settings(ui, true),
			)
			.drop_without_applying_deltas();
		};
		for _ in 0..3 {
			frame(&mut view, vec![]);
			assert!(view.settings.games.editing.is_some());
			assert!(ctx.memory(|memory| memory.focused()).is_some());
		}
		frame(&mut view, vec![egui::Event::Text("x".into())]);
		frame(
			&mut view,
			vec![egui::Event::Key {
				key: egui::Key::Enter,
				physical_key: None,
				pressed: true,
				repeat: false,
				modifiers: egui::Modifiers::NONE,
			}],
		);
		assert!(view.settings.games.editing.is_none());
		let name = &view.registered_games[0].name;
		assert!(name.contains('x') && name.len() == "wezterm-gui".len() + 1);
	}

	/// Runs one frame of the page and returns every drawn text with its centre.
	fn run_frame(
		ctx: &egui::Context,
		view: &mut MessagingUi,
		events: Vec<egui::Event>,
	) -> Vec<(String, egui::Pos2)> {
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(800.0, 600.0),
				)),
				events,
				..Default::default()
			},
			|ui| view.registered_games_settings(ui, true),
		);
		let texts = output
			.shapes
			.iter()
			.filter_map(|shape| match &shape.shape {
				egui::Shape::Text(text) => Some((
					text.galley.job.text.clone(),
					text.pos + text.galley.size() / 2.0,
				)),
				_ => None,
			})
			.collect();
		output.drop_without_applying_deltas();
		texts
	}

	fn click(position: egui::Pos2) -> Vec<egui::Event> {
		let button = |pressed| egui::Event::PointerButton {
			pos: position,
			button: egui::PointerButton::Primary,
			pressed,
			modifiers: egui::Modifiers::NONE,
		};
		vec![
			egui::Event::PointerMoved(position),
			button(true),
			button(false),
		]
	}

	fn press(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
		egui::Event::Key {
			key,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers,
		}
	}

	fn find(texts: &[(String, egui::Pos2)], label: &str) -> egui::Pos2 {
		texts
			.iter()
			.find(|(text, _)| text == label)
			.unwrap_or_else(|| panic!("{label:?} is not visible"))
			.1
	}

	fn listed(executable: &str, name: &str, last_played: Option<u64>) -> RegisteredGame {
		RegisteredGame {
			executable: executable.into(),
			name: name.into(),
			application: None,
			hidden: false,
			last_played,
		}
	}

	fn running(executable: &str, name: &str) -> games::RunningGame {
		games::RunningGame {
			executable: executable.into(),
			name: name.into(),
			application: None,
			renamed: false,
		}
	}

	/// A page where a rename of the running game "Alpha" is open in the Current Game card, and a
	/// second game "Beta" is listed. The running game then stops, so the card is gone.
	/// `stop_input` arrives in the frame the game stops.
	fn stopped_game_with_open_rename(stop_input: Vec<egui::Event>) -> (egui::Context, MessagingUi) {
		let ctx = egui::Context::default();
		design::apply(&ctx);
		let mut view = MessagingUi {
			registered_games: vec![
				listed("opt/a/a", "Alpha", Some(2)),
				listed("opt/b/b", "Beta", Some(1)),
			],
			running_game: Some(running("opt/a/a", "Alpha")),
			..MessagingUi::default()
		};
		view.settings.games.editing = Some(Edit {
			slot: Slot::Current,
			executable: "opt/a/a".into(),
			name: "Alpha".into(),
			application: None,
			draft: "Renamed".into(),
			editor: egui::Id::unique("test-rename"),
		});
		for _ in 0..2 {
			run_frame(&ctx, &mut view, vec![]);
		}
		view.running_game = None;
		run_frame(&ctx, &mut view, stop_input);
		(ctx, view)
	}

	/// A rename opened in Current Game has no editor once the game stops, so nothing could save
	/// or cancel it. It stayed pending. Typing in the frame it moves must reach the moved editor.
	#[test]
	fn a_rename_left_open_by_a_stopped_game_is_not_left_pending() {
		let (_ctx, view) = stopped_game_with_open_rename(vec![egui::Event::Text("!".into())]);
		let edit = view.settings.games.editing.as_ref();
		assert!(
			edit.is_some_and(|edit| edit.slot == Slot::Added),
			"the rename of the Current Game card did not move to the Added Games row",
		);
		let draft = &edit.expect("moved edit").draft;
		assert!(
			draft.contains('!') && draft.len() == "Renamed!".len(),
			"the key typed as the game stopped was lost: {draft:?}",
		);
	}

	/// After the game was removed, the next click on another name saved the pending rename and
	/// brought the removed game back.
	#[test]
	fn a_removed_game_is_not_brought_back_by_a_rename_left_open() {
		let (ctx, mut view) = stopped_game_with_open_rename(vec![]);
		view.registered_games.retain(|g| g.executable != "opt/a/a");
		run_frame(&ctx, &mut view, vec![]);
		let texts = run_frame(&ctx, &mut view, vec![]);
		run_frame(&ctx, &mut view, click(find(&texts, "Beta")));
		for _ in 0..2 {
			run_frame(&ctx, &mut view, vec![]);
		}
		assert!(
			view.registered_games
				.iter()
				.all(|g| g.executable != "opt/a/a"),
			"the removed game came back: {:?}",
			view.registered_games
				.iter()
				.map(|g| (&g.executable, &g.name))
				.collect::<Vec<_>>(),
		);
	}

	/// A page where the running game "Old" is being renamed to "New" in its Added Games row, and
	/// then its name in the Current Game card is clicked. That click saves "New" first and opens
	/// a new editor.
	fn switched_from_added_row_to_current_card() -> (egui::Context, MessagingUi) {
		let ctx = egui::Context::default();
		design::apply(&ctx);
		let mut view = MessagingUi {
			registered_games: vec![listed("opt/a/a", "Old", Some(1))],
			running_game: Some(running("opt/a/a", "Old")),
			..MessagingUi::default()
		};
		view.settings.games.editing = Some(Edit {
			slot: Slot::Added,
			executable: "opt/a/a".into(),
			name: "Old".into(),
			application: None,
			draft: "New".into(),
			editor: egui::Id::unique("test-rename"),
		});
		// The Added row shows its editor with "New", so "Old" is only the Current Game label.
		let texts = run_frame(&ctx, &mut view, vec![]);
		run_frame(&ctx, &mut view, click(find(&texts, "Old")));
		run_frame(&ctx, &mut view, vec![]);
		(ctx, view)
	}

	/// The new editor has to start from the name the switch just saved. It used to start from
	/// the old one.
	#[test]
	fn the_editor_opened_by_switching_to_the_current_card_starts_from_the_saved_name() {
		let (_ctx, view) = switched_from_added_row_to_current_card();
		assert_eq!(
			view.settings
				.games
				.editing
				.as_ref()
				.map(|edit| edit.draft.as_str()),
			Some("New"),
			"the new editor did not start from the name the switch just saved",
		);
	}

	/// Typing the old name back after the switch is a real change and must save. It used to
	/// count as unchanged, so the saved name stayed.
	#[test]
	fn retyping_the_old_name_after_switching_to_the_current_card_saves_it() {
		let (ctx, mut view) = switched_from_added_row_to_current_card();
		run_frame(
			&ctx,
			&mut view,
			vec![
				press(egui::Key::A, egui::Modifiers::COMMAND),
				egui::Event::Text("Old".into()),
				press(egui::Key::Enter, egui::Modifiers::NONE),
			],
		);
		run_frame(&ctx, &mut view, vec![]);
		assert_eq!(
			view.registered_games[0].name, "Old",
			"retyping the old name was ignored as unchanged",
		);
	}
}
