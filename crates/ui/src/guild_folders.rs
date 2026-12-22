use crate::{
	MessagingUi, design,
	icons::{self, Icon},
	notifications::{RAIL_TILE, rail_badge, rail_indicator, rail_motion, voice_badge},
};
use client_core::{Command, State};
use egui::{Color32, Sense};
use model::{
	Id,
	guild_folders::{Folder, Settings},
};
use std::collections::BTreeSet;

fn mention_jump(
	ui: &mut egui::Ui,
	viewport: egui::Rect,
	destination: egui::Rect,
	above: bool,
) -> bool {
	let height = 20.0;
	let y = if above {
		viewport.top() + height / 2.0
	} else {
		viewport.bottom() - height / 2.0
	};
	let rect = egui::Rect::from_center_size(
		egui::pos2(destination.center().x, y),
		egui::vec2(RAIL_TILE, height),
	);
	let response = ui.interact(
		rect,
		ui.make_persistent_id(("rail-mentions", above)),
		Sense::click(),
	);
	let label = crate::i18n::translate(if above {
		"guild-folders-mentions-above"
	} else {
		"guild-folders-mentions-below"
	});
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
	let colors = design::palette(ui);
	let fill = if response.hovered() || response.has_focus() {
		colors.danger.lerp_to_gamma(Color32::BLACK, 0.15)
	} else {
		colors.danger
	};
	ui.painter().rect_filled(rect, 8, fill);
	icons::paint(
		ui.painter(),
		if above {
			Icon::ArrowUp
		} else {
			Icon::ArrowDown
		},
		egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(14.0)),
		Color32::WHITE,
	);
	response.on_hover_text(label).clicked()
}

#[derive(Default)]
pub(super) struct FolderUi {
	expanded: BTreeSet<u64>,
	/// Collapsed folders whose servers stay listed until the close animation finishes.
	closing: BTreeSet<u64>,
	editor: Option<(u64, String, [u8; 3])>,
	generation: u64,
	key: Option<(u64, u64)>,
	rows: Box<[Row]>,
	mention_destination: Option<Id>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Item {
	Server(Id),
	Folder(u64),
}
type Row = (Item, Option<(u64, u32)>);

impl FolderUi {
	fn sync_rows(&mut self, state: &State) -> bool {
		let key = (state.generation, state.catalog_revision());
		if self.key == Some(key) {
			return false;
		}
		let mut seen = BTreeSet::new();
		if let Some(settings) = &state.guild_folders {
			for folder in &settings.folders {
				seen.extend(folder.guild_ids.iter().copied());
			}
		}
		// Servers not yet recorded in folder settings are freshly joined; show them at the
		// top of the list like Discord does, ahead of the user's organized folders.
		let mut rows: Vec<Row> = state
			.guilds
			.iter()
			.filter(|g| !seen.contains(&g.id))
			.map(|g| (Item::Server(g.id), None))
			.collect();
		if let Some(settings) = &state.guild_folders {
			for set in [&mut self.expanded, &mut self.closing] {
				set.retain(|id| settings.folders.iter().any(|f| f.id == Some(*id)));
			}
			let shown = |id| self.expanded.contains(&id) || self.closing.contains(&id);
			for folder in &settings.folders {
				if !folder.guild_ids.iter().any(|&id| state.guild(id).is_some()) {
					continue;
				}
				if let Some(id) = folder.id {
					rows.push((
						Item::Folder(id),
						shown(id)
							.then_some((id, folder.color.unwrap_or(design::DEFAULT_PRIMARY_RGB))),
					));
				}
				for &id in &folder.guild_ids {
					if folder.id.is_none_or(shown) && state.guild(id).is_some() {
						rows.push((
							Item::Server(id),
							folder.id.map(|folder_id| {
								(
									folder_id,
									folder.color.unwrap_or(design::DEFAULT_PRIMARY_RGB),
								)
							}),
						));
					}
				}
			}
		}
		self.rows = rows
			.into_iter()
			.take(client_core::MAX_NAV + model::guild_folders::MAX_FOLDERS)
			.collect();
		self.key = Some(key);
		true
	}
	/// Toggles the folder and, with the tweak on, closes the other folders if several remain open.
	fn toggle(&mut self, id: u64, only_one: bool) {
		if self.expanded.remove(&id) {
			self.closing.insert(id);
		} else {
			self.expanded.insert(id);
			self.closing.remove(&id);
		}
		if only_one && self.expanded.len() > 1 {
			self.expanded.retain(|&other| {
				if other == id {
					return true;
				}
				self.closing.insert(other);
				false
			});
		}
		self.key = None;
	}
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Placement {
	Before,
	Inside,
	After,
}
enum Edit {
	Drop(Item, Item, Placement),
	Outside(Id),
	Dissolve(u64),
	Customize(u64, String, u32),
}

fn entry(settings: &Settings, item: Item) -> Option<usize> {
	settings.folders.iter().position(|f| match item {
		Item::Folder(id) => f.id == Some(id),
		Item::Server(id) => f.guild_ids.contains(&id),
	})
}
fn standalone(id: Id) -> Folder {
	Folder {
		id: None,
		guild_ids: vec![id],
		name: None,
		color: None,
	}
}
fn edit(settings: &mut Settings, edit: Edit) {
	match edit {
		Edit::Customize(id, name, color) => {
			if let Some(f) = settings.folders.iter_mut().find(|f| f.id == Some(id)) {
				f.name = (!name.is_empty()).then_some(name);
				f.color = Some(color);
			}
		}
		Edit::Dissolve(id) => {
			if let Some(i) = entry(settings, Item::Folder(id)) {
				let folder = settings.folders.remove(i);
				settings
					.folders
					.splice(i..i, folder.guild_ids.into_iter().map(standalone));
			}
		}
		Edit::Outside(id) => {
			for f in &mut settings.folders {
				f.guild_ids.retain(|g| *g != id);
			}
			settings.folders.push(standalone(id));
		}
		Edit::Drop(source, target, placement) => {
			if source == target {
				return;
			}
			let Some(source_index) = entry(settings, source) else {
				return;
			};
			let Some(target_index) = entry(settings, target) else {
				return;
			};
			if let Item::Folder(_) = source {
				if source_index != target_index {
					let moved = settings.folders.remove(source_index);
					let index = entry(settings, target).unwrap();
					settings
						.folders
						.insert(index + usize::from(placement == Placement::After), moved);
				}
			} else if let Item::Server(id) = source {
				for folder in &mut settings.folders {
					folder.guild_ids.retain(|g| *g != id);
				}
				match placement {
					Placement::Inside => {
						let next_id = (1..=u32::MAX as u64)
							.find(|id| !settings.folders.iter().any(|f| f.id == Some(*id)))
							.unwrap();
						let folder = &mut settings.folders[target_index];
						if folder.id.is_none() {
							folder.id = Some(next_id);
							folder.color = Some(design::DEFAULT_PRIMARY_RGB);
						}
						folder.guild_ids.push(id);
					}
					Placement::Before | Placement::After => {
						let after = usize::from(placement == Placement::After);
						let folder = &mut settings.folders[target_index];
						if let Item::Server(target) = target
							&& folder.id.is_some()
						{
							let index = folder.guild_ids.iter().position(|g| *g == target).unwrap();
							folder.guild_ids.insert(index + after, id);
						} else {
							settings
								.folders
								.insert(target_index + after, standalone(id));
						}
					}
				}
			}
		}
	}
	settings.folders.retain(|f| !f.guild_ids.is_empty());
}

fn drop_target(
	rows: &[(Item, egui::Rect)],
	source: Item,
	y: f32,
) -> Option<(Item, egui::Rect, Placement)> {
	let &(item, rect) = rows.iter().min_by(|a, b| {
		(a.1.center().y - y)
			.abs()
			.total_cmp(&(b.1.center().y - y).abs())
	})?;
	let placement = if y < rect.top() + rect.height() / 3.0 {
		Placement::Before
	} else if y > rect.bottom() - rect.height() / 3.0 {
		Placement::After
	} else if matches!(source, Item::Folder(_)) {
		if y < rect.center().y {
			Placement::Before
		} else {
			Placement::After
		}
	} else {
		Placement::Inside
	};
	Some((item, rect, placement))
}

fn open_id(folder: u64) -> egui::Id {
	egui::Id::unique(("rail-folder-open", folder))
}

/// Ends a folder's partly open server list: the parent advances only by the revealed share.
fn finish_reveal(ui: &mut egui::Ui, (_, _, height, open): (u64, egui::Ui, f32, f32)) {
	ui.add_space(open * (height + ui.spacing().item_spacing.y));
}

const MOSAIC: usize = 4;
const MOSAIC_PREVIEW: f32 = 32.0;
const MOSAIC_ICON: f32 = 15.0;
const MOSAIC_GAP: f32 = 2.0;

fn folder_mosaic<'a>(folder: &Folder, state: &'a State) -> [Option<&'a model::Guild>; MOSAIC] {
	let mut slots = [None; MOSAIC];
	let mut filled = 0;
	for id in &folder.guild_ids {
		if filled == MOSAIC {
			break;
		}
		if let Some(guild) = state.guild(*id) {
			slots[filled] = Some(guild);
			filled += 1;
		}
	}
	slots
}

fn mosaic_cell(tile: egui::Rect, index: usize) -> egui::Rect {
	let preview = egui::Rect::from_center_size(tile.center(), egui::Vec2::splat(MOSAIC_PREVIEW));
	let col = (index % 2) as f32;
	let row = (index / 2) as f32;
	let pitch = MOSAIC_ICON + MOSAIC_GAP;
	egui::Rect::from_min_size(
		preview.min + egui::vec2(col * pitch, row * pitch),
		egui::Vec2::splat(MOSAIC_ICON),
	)
}

fn paint_folder_tile(
	ui: &mut egui::Ui,
	avatars: &mut crate::avatars::Avatars,
	rect: egui::Rect,
	fill: Color32,
	mosaic: [Option<&model::Guild>; MOSAIC],
	demo: bool,
) {
	let plate = (rect.width().min(rect.height()) * 0.29) as u8;
	ui.painter().rect_filled(rect, plate, fill);
	let circle = (MOSAIC_ICON * 0.5).ceil() as u8;
	for (index, guild) in mosaic.into_iter().enumerate() {
		if let Some(guild) = guild {
			avatars.paint_guild(ui, guild, mosaic_cell(rect, index), demo, circle);
		}
	}
}

fn guild_voice(
	state: &State,
	guild: Id,
	streaming: bool,
) -> impl Clone + Iterator<Item = &client_core::voice::RosterEntry> {
	state
		.voice
		.roster
		.iter()
		.filter(move |entry| entry.guild == guild && (!streaming || entry.participant.streaming))
}

impl MessagingUi {
	fn guild_rail_name(&mut self, response: &egui::Response, state: &State, guild: &model::Guild) {
		let voice = guild_voice(state, guild.id, false);
		// Member totals come only from a member list already loaded for this server.
		let counts = state
			.members
			.as_ref()
			.filter(|list| list.guild == Some(guild.id))
			.map(crate::profiles::member_counts);
		let has_counts = counts.is_some_and(|(online, total)| online.is_some() || total.is_some());
		if voice.clone().next().is_none() && !has_counts {
			design::rail_name(response, &guild.name);
			return;
		}
		let dragging = response
			.ctx
			.input(|input| input.pointer.is_decidedly_dragging());
		// Its own id: the default `response.id.with("popup")` is the right-click menu's, and one
		// area cannot be a tooltip and a menu in the same frame.
		egui::Popup::from_response(response)
			.id(response.id.with("voice-rail-name"))
			.kind(egui::PopupKind::Tooltip)
			.align(egui::RectAlign::RIGHT)
			.open(
				!dragging
					&& !response.context_menu_opened()
					&& (response.contains_pointer() || response.hovered() || response.has_focus()),
			)
			.gap(8.0)
			.width(200.0)
			.interactable(false)
			.show(|ui| {
				ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
				ui.label(design::semibold(ui, &guild.name, 14.0));
				if let Some((online, total)) = counts {
					let count_text = |key: &str, count: u64| {
						crate::i18n::translate_count(
							key,
							usize::try_from(count.min(u64::from(u32::MAX))).unwrap_or(usize::MAX),
							&[],
						)
					};
					let mut parts: Vec<String> = Vec::new();
					if let Some(online) = online {
						parts.push(count_text("guild-tag-online", online));
					}
					if let Some(total) = total {
						parts.push(count_text("member-total-count", total));
					}
					if !parts.is_empty() {
						ui.label(
							design::medium(ui, parts.join(" · "), 12.0)
								.color(design::palette(ui).muted),
						);
					}
				}
				for (icon, streaming) in [(Icon::Speaker, false), (Icon::ScreenShare, true)] {
					let entries = guild_voice(state, guild.id, streaming);
					if entries.clone().next().is_none() {
						continue;
					}
					ui.horizontal(|ui| {
						let (rect, _) =
							ui.allocate_exact_size(egui::Vec2::splat(16.0), Sense::hover());
						icons::paint(ui.painter(), icon, rect, design::palette(ui).text);
						const VISIBLE: usize = 5;
						let count = entries.clone().count();
						for entry in entries.take(VISIBLE) {
							if let Some(user) = crate::voice::participant_user(
								state,
								entry.channel,
								entry.participant.user,
							) {
								self.avatars.show_plain(ui, user, 24.0, state.demo);
							} else {
								design::avatar(ui, "?", 24.0);
							}
						}
						let overflow = count.saturating_sub(VISIBLE);
						if overflow > 0 {
							ui.label(format!("+{overflow}"));
						}
					});
				}
			});
	}

	pub(super) fn folder_editor_open(&self) -> bool {
		self.folder_ui.editor.is_some()
	}

	/// Loads the account's server folders when they are missing or Discord reported a change.
	/// Runs with the rail hidden too, because Previous/Next Server follow the folder order.
	pub(super) fn request_guild_folders(&self, state: &mut State, commands: &mut Vec<Command>) {
		// A change reported by Discord also retries after an earlier failure.
		if (state.folders_stale || (state.guild_folders.is_none() && state.folders_error.is_none()))
			&& !state.folders_pending
			&& (state.gateway_connected || state.demo)
			&& let Some(command) = state.load_guild_folders()
		{
			commands.push(command);
		}
	}

	/// Draws the server rail with its folders, drag-and-drop ordering and each server's context
	/// menu, including plugin server actions.
	pub(super) fn server_folders(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		if self.folder_ui.generation != state.generation {
			self.folder_ui = FolderUi {
				generation: state.generation,
				expanded: self.expanded_folders.iter().copied().collect(),
				..Default::default()
			};
		}
		self.request_guild_folders(state, commands);
		// Quicker than the rail hover easing so opening a folder never feels sluggish.
		let motion = rail_motion(ui) * 0.6;
		let closing = self.folder_ui.closing.len();
		self.folder_ui
			.closing
			.retain(|&id| ui.ctx().animate_bool_with_time(open_id(id), false, motion) > 0.0);
		if self.folder_ui.closing.len() != closing {
			self.folder_ui.key = None;
		}
		self.folder_ui.sync_rows(state);
		let colors = design::palette(ui);
		let enabled = state.guild_folders.is_some()
			&& !state.folders_pending
			&& (state.gateway_connected || state.demo);
		let mut change = None;
		let mut refresh = false;
		let mut drop_rows = Vec::new();
		let mut background: Option<(u64, egui::layers::ShapeIdx, egui::Rect, Color32)> = None;
		let call_guild = state.voice.active.as_ref().and_then(|call| {
			if call.phase == client_core::voice::Phase::Failed {
				None
			} else {
				call.guild
			}
		});
		// The latest folder row's openness, and the clipped child `Ui` its servers slide out of.
		let mut openness = (0, 1.0);
		let mut reveal: Option<(u64, egui::Ui, f32, f32)> = None;
		let viewport = ui.clip_rect();
		let mut mentions_above = None;
		let mut mentions_below = None;
		let mention_destination = self.folder_ui.mention_destination.take();
		for index in 0..self.folder_ui.rows.len() {
			let (item, group) = self.folder_ui.rows[index];
			if let Item::Folder(id) = item {
				let open = self.folder_ui.expanded.contains(&id);
				openness = (
					id,
					ui.ctx().animate_bool_with_time(open_id(id), open, motion),
				);
			}
			let parent = match item {
				Item::Server(_) => group.map(|g| g.0),
				Item::Folder(_) => None,
			};
			if reveal.as_ref().is_some_and(|r| Some(r.0) != parent) {
				finish_reveal(ui, reveal.take().unwrap());
			}
			if reveal.is_none()
				&& let Some(folder) = parent
				&& openness.0 == folder
				&& openness.1 < 1.0
			{
				let count = self.folder_ui.rows[index..]
					.iter()
					.take_while(|(item, group)| {
						matches!(item, Item::Server(_)) && group.is_some_and(|g| g.0 == folder)
					})
					.count() as f32;
				let spacing = ui.spacing().item_spacing.y;
				let height = count * (RAIL_TILE + spacing) - spacing;
				let mut child = ui.new_child(egui::UiBuilder::new().scope_id(ui.scope_id()));
				let top = child.max_rect().top();
				let mut clip = child.clip_rect();
				clip.max.y = clip
					.max
					.y
					.min(top + openness.1 * (height + spacing) - spacing)
					.max(top);
				child.set_clip_rect(clip);
				reveal = Some((folder, child, height, openness.1));
			}
			if group.map(|g| g.0) != background.as_ref().map(|b| b.0) {
				background = group.map(|(id, rgb)| {
					let tint = Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
					(
						id,
						ui.painter().add(egui::Shape::Noop),
						egui::Rect::NOTHING,
						colors
							.raised
							.lerp_to_gamma(tint, 0.18)
							.gamma_multiply(openness.1),
					)
				});
			}
			let target = match &mut reveal {
				Some((_, child, _, _)) => child,
				None => &mut *ui,
			};
			let mut mentioned_server = None;
			let mut collapsed_folder = None;
			let row = target.push_id(
				match item {
					Item::Server(id) => (0, id.0),
					Item::Folder(id) => (1, id),
				},
				|ui| {
					if egui::DragAndDrop::payload::<Item>(ui.ctx())
						.is_some_and(|dragged| *dragged == item)
					{
						ui.set_opacity(0.0);
					}
					let response = match item {
						Item::Server(id) => {
							let Some(guild) = state.guild(id) else {
								return;
							};
							let response = self.avatars.show_guild_rail(
								ui,
								guild,
								self.guild == Some(id),
								state.demo,
							);
							let (unread, count) = self.rail_cache.guild_badge(id);
							mentioned_server = (count > 0).then_some(id);
							rail_indicator(
								ui,
								response.id,
								response.rect,
								self.guild == Some(id),
								response.hovered() || response.has_focus(),
								unread,
							);
							if call_guild == Some(id) || self.rail_cache.guild_voice(id) {
								voice_badge(ui, response.rect, call_guild == Some(id));
							}
							rail_badge(ui, response.id, response.rect, count, colors.base);
							self.guild_rail_name(&response, state, guild);
							self.preload.guild(&response, state, id);
							if response.clicked() {
								self.guild = Some(id);
								if let Some(command) = state.select_guild(id) {
									commands.push(command);
								}
							}
							response
						}
						Item::Folder(id) => {
							let folder = state
								.guild_folders
								.as_ref()
								.unwrap()
								.folders
								.iter()
								.find(|f| f.id == Some(id))
								.unwrap();
							let rgb = folder.color.unwrap_or(design::DEFAULT_PRIMARY_RGB);
							let tint =
								Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
							let (rect, response) = ui.allocate_exact_size(
								egui::Vec2::splat(RAIL_TILE),
								Sense::click_and_drag(),
							);
							let open = self.folder_ui.expanded.contains(&id);
							let shown = openness.1;
							if shown > 0.0 {
								icons::paint(
									ui.painter(),
									Icon::FolderOpen,
									rect.shrink(7.5 + 3.5 * (1.0 - shown)),
									tint.gamma_multiply(shown),
								);
							}
							if shown < 1.0 {
								let hover = if ui.is_rect_visible(rect) {
									ui.ctx().animate_bool_with_time(
										response.id.with("rail-hover"),
										response.hovered() || response.has_focus(),
										rail_motion(ui),
									)
								} else {
									0.0
								};
								let fill = tint.lerp_to_gamma(Color32::WHITE, 0.1 * hover);
								let opacity = ui.opacity();
								ui.multiply_opacity(1.0 - shown);
								paint_folder_tile(
									ui,
									&mut self.avatars,
									rect.shrink(3.5 * shown),
									fill,
									folder_mosaic(folder, state),
									state.demo,
								);
								ui.set_opacity(opacity);
							}

							let unread = folder
								.guild_ids
								.iter()
								.any(|g| self.rail_cache.guild_badge(*g).0);
							let count = folder.guild_ids.iter().fold(0u32, |sum, g| {
								sum.saturating_add(self.rail_cache.guild_badge(*g).1)
							});
							if !open && count > 0 {
								collapsed_folder = Some(id);
								let mut eligible = folder.guild_ids.iter().copied().filter(|id| {
									state.guild(*id).is_some()
										&& self.rail_cache.guild_badge(*id).1 > 0
								});
								mentioned_server = if rect.bottom() <= viewport.top() {
									eligible.next_back()
								} else {
									eligible.next()
								};
							}
							// Always tracked so the pill shrinks away when the folder opens.
							rail_indicator(
								ui,
								response.id,
								rect,
								false,
								!open && (response.hovered() || response.has_focus()),
								!open && unread,
							);
							if !open {
								let own = call_guild.is_some_and(|g| folder.guild_ids.contains(&g));
								if own {
									voice_badge(ui, rect, true);
								}
							}
							rail_badge(
								ui,
								response.id,
								rect,
								if open { 0 } else { count },
								colors.base,
							);
							let name = folder.name.clone().unwrap_or_else(|| {
								crate::i18n::translate("guild-folders-server-folder")
							});
							response.widget_info(|| {
								egui::WidgetInfo::labeled(
									egui::Role::Button,
									true,
									format!(
										"{name}, {} {}, {}",
										folder.guild_ids.len(),
										crate::i18n::translate(
											"guild-folders-server-folders-servers"
										),
										crate::i18n::translate_if_key(if open {
											"guild-folders-server-folders-expanded"
										} else {
											"guild-folders-server-folders-collapsed"
										})
									),
								)
							});
							if response.clicked() {
								self.folder_ui.toggle(
									id,
									crate::interface_tweaks::on(
										ui.ctx(),
										extensions::InterfaceTweak::SingleOpenFolder,
									),
								);
								self.expanded_folders =
									self.folder_ui.expanded.iter().copied().take(256).collect();
							}
							design::rail_name(
								&response,
								format!("{name} · {} servers", folder.guild_ids.len()),
							);
							response
						}
					};
					response.context_menu(|ui| {
						design::menu_scroll(ui, |ui| {
							if let Item::Server(id) = item {
								design::menu_ui(ui);
								crate::extensions_ui::context_menu_items(
									ui,
									extensions::MenuTarget::Server {
										guild_id: id.to_string(),
									},
								);
								// The invite dialog belongs to the active server, so choosing it
								// from the rail also opens that server, like settings do.
								let invite = self.server_menu.invite_item(ui, state, id);
								if invite {
									self.guild = Some(id);
								}
								self.server_menu.read_item(ui, state, id);
								ui.separator();
								let settings = self.server_menu.settings_item(ui, state, id);
								let notifications =
									self.server_menu.notifications_item(ui, state, id);
								let privacy = self.server_menu.privacy_item(ui, state, id);
								let leave = self.server_menu.leave_item(ui, state, id);
								if settings || notifications || privacy || leave {
									self.guild = Some(id);
								}
								crate::extensions_ui::context_menu_bottom(
									ui,
									&[extensions::MenuTarget::Server {
										guild_id: id.to_string(),
									}],
								);
								ui.separator();
							}
							if let Item::Folder(id) = item {
								design::menu_ui(ui);
								let guilds = state
									.guild_folders
									.as_ref()
									.and_then(|settings| {
										settings.folders.iter().find(|folder| folder.id == Some(id))
									})
									.map_or(&[][..], |folder| folder.guild_ids.as_slice());
								self.server_menu.folder_read_item(ui, state, guilds);
								ui.separator();
							}
							if ui
								.add_enabled(
									!state.folders_pending,
									egui::Button::new(crate::i18n::translate(
										"guild-folders-server-folders-refresh-folders-from-discord",
									)),
								)
								.clicked()
							{
								refresh = true;
								ui.close();
							}
							ui.add_enabled_ui(enabled, |ui| match item {
								Item::Folder(id) => {
									if ui
										.button(crate::i18n::translate(
											"guild-folders-server-folders-folder-name-and-color",
										))
										.clicked()
									{
										let f = state
											.guild_folders
											.as_ref()
											.unwrap()
											.folders
											.iter()
											.find(|f| f.id == Some(id))
											.unwrap();
										let color = f.color.unwrap_or(design::DEFAULT_PRIMARY_RGB);
										self.folder_ui.editor = Some((
											id,
											f.name.clone().unwrap_or_default(),
											[(color >> 16) as u8, (color >> 8) as u8, color as u8],
										));
										ui.close();
									}
									if ui
										.button(crate::i18n::translate(
											"guild-folders-server-folders-ungroup-servers",
										))
										.clicked()
									{
										change = Some(Edit::Dissolve(id));
										ui.close();
									}
								}
								Item::Server(id) => {
									if ui
										.button(crate::i18n::translate(
											"guild-folders-server-folders-move-outside-folders",
										))
										.clicked()
									{
										change = Some(Edit::Outside(id));
										ui.close();
									}
									ui.menu_button(
										crate::i18n::translate(
											"guild-folders-server-folders-group-with-server",
										),
										|ui| {
											for guild in state.guilds.iter().filter(|g| g.id != id)
											{
												if ui.button(&guild.name).clicked() {
													change = Some(Edit::Drop(
														item,
														Item::Server(guild.id),
														Placement::Inside,
													));
													ui.close();
												}
											}
										},
									);
								}
							});
							if let Item::Server(id) = item {
								ui.separator();
								self.server_menu.copy_id_item(ui, id);
							}
						});
					});
					if enabled && response.drag_started_by(egui::PointerButton::Primary) {
						response.dnd_set_drag_payload(item);
					}
				},
			);
			let mut row_rect = row.response.rect;
			if let Some((_, child, _, _)) = &reveal {
				row_rect.max.y = row_rect.max.y.min(child.clip_rect().max.y);
			} else {
				drop_rows.push((item, row_rect));
			}
			if let Item::Server(id) = item
				&& Some(id) == mention_destination
			{
				if reveal.is_some() {
					self.folder_ui.mention_destination = Some(id);
				} else {
					ui.scroll_to_rect(row_rect, Some(egui::Align::Center));
				}
			}
			if let Some(server) = mentioned_server
				&& parent.is_none_or(|id| self.folder_ui.expanded.contains(&id))
			{
				let rect = row.response.rect;
				if rect.bottom() <= viewport.top() {
					mentions_above = Some((rect, collapsed_folder, server));
				} else if rect.top() >= viewport.bottom() && mentions_below.is_none() {
					mentions_below = Some((rect, collapsed_folder, server));
				}
			}
			if let Some((_, shape, rect, fill)) = &mut background
				&& row_rect.is_positive()
			{
				*rect = rect.union(row_rect);
				ui.painter().set(
					*shape,
					egui::Shape::rect_filled(rect.expand(3.5), 14, *fill),
				);
			}
		}
		if let Some(reveal) = reveal {
			finish_reveal(ui, reveal);
		}
		if viewport.height() >= 46.0 {
			for (above, destination) in [(true, mentions_above), (false, mentions_below)] {
				if let Some((rect, folder, server)) = destination
					&& mention_jump(ui, viewport, rect, above)
				{
					ui.scroll_to_rect(rect, Some(egui::Align::Center));
					if let Some(folder) = folder {
						self.folder_ui.toggle(
							folder,
							crate::interface_tweaks::on(
								ui.ctx(),
								extensions::InterfaceTweak::SingleOpenFolder,
							),
						);
						self.expanded_folders =
							self.folder_ui.expanded.iter().copied().take(256).collect();
						self.folder_ui.mention_destination = Some(server);
						ui.ctx().request_repaint();
					}
				}
			}
		}
		if enabled
			&& let Some(source) = egui::DragAndDrop::payload::<Item>(ui.ctx())
			&& let Some(pointer) = ui.ctx().pointer_hover_pos()
			&& ui.clip_rect().contains(pointer)
		{
			if let Some((target, rect, placement)) = drop_target(&drop_rows, *source, pointer.y)
				&& target != *source
			{
				if placement == Placement::Inside {
					ui.painter().rect_stroke(
						rect.expand(2.0),
						12,
						(2.0, colors.accent),
						egui::StrokeKind::Outside,
					);
				} else {
					let mut rect = rect;
					if (matches!(*source, Item::Folder(_)) || matches!(target, Item::Folder(_)))
						&& let Some(settings) = &state.guild_folders
						&& let Some(index) = entry(settings, target)
					{
						for (item, sibling) in &drop_rows {
							if entry(settings, *item) == Some(index) {
								rect = rect.union(*sibling);
							}
						}
					}
					let y = if placement == Placement::Before {
						rect.top() - 6.0
					} else {
						rect.bottom() + 6.0
					};
					ui.painter().hline(
						rect.x_range(),
						y.max(ui.clip_rect().top() + 2.0)
							.min(ui.clip_rect().bottom() - 2.0),
						(3.0, colors.accent),
					);
				}
				if ui.input(|i| i.pointer.any_released()) {
					egui::DragAndDrop::take_payload::<Item>(ui.ctx());
					change = Some(Edit::Drop(*source, target, placement));
				}
			}
			if ui.input(|i| i.pointer.primary_down()) {
				let clip = ui.clip_rect();
				let direction = if pointer.y < clip.top() + 28.0 {
					1.0
				} else if pointer.y > clip.bottom() - 28.0 {
					-1.0
				} else {
					0.0
				};
				if direction != 0.0 {
					ui.scroll_with_delta(egui::vec2(0.0, direction * 8.0));
					ui.ctx()
						.request_repaint_after(std::time::Duration::from_millis(16));
				}
			}
		}
		if let Some(item) = egui::DragAndDrop::payload::<Item>(ui.ctx())
			&& let Some(pointer) = ui.ctx().pointer_hover_pos()
		{
			let clip = ui.clip_rect();
			let top = clip.top();
			let bottom = (clip.bottom() - RAIL_TILE).max(top);
			let position = egui::pos2(
				ui.max_rect().left(),
				(pointer.y - RAIL_TILE / 2.0).clamp(top, bottom),
			);
			ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
			egui::Area::new(egui::Id::unique("server-drag-preview"))
				.order(egui::Order::Tooltip)
				.fixed_pos(position)
				.interactable(false)
				.show(ui.ctx(), |ui| {
					ui.set_clip_rect(clip);
					match *item {
						Item::Server(id) => {
							if let Some(guild) = state.guilds.iter().find(|g| g.id == id) {
								self.avatars
									.show_guild_sized(ui, guild, false, state.demo, RAIL_TILE);
							}
						}
						Item::Folder(id) => {
							if let Some(folder) = state
								.guild_folders
								.as_ref()
								.and_then(|s| s.folders.iter().find(|f| f.id == Some(id)))
							{
								let rgb = folder.color.unwrap_or(design::DEFAULT_PRIMARY_RGB);
								let tint = Color32::from_rgb(
									(rgb >> 16) as u8,
									(rgb >> 8) as u8,
									rgb as u8,
								);
								let (rect, _) = ui.allocate_exact_size(
									egui::Vec2::splat(RAIL_TILE),
									Sense::hover(),
								);
								paint_folder_tile(
									ui,
									&mut self.avatars,
									rect,
									tint,
									folder_mosaic(folder, state),
									state.demo,
								);
							}
						}
					}
				});
		}
		if state.folders_pending {
			ui.label(
				egui::RichText::new(crate::i18n::translate("guild-folders-server-folders-sync"))
					.small(),
			)
			.on_hover_text(crate::i18n::translate(
				"guild-folders-server-folders-syncing-server-folders-with-discord",
			));
		}
		if let Some(error) = state.folders_error
			&& ui
				.small_button(crate::i18n::translate("guild-folders-server-folders-retry"))
				.on_hover_text(error)
				.clicked()
			&& let Some(command) = state.load_guild_folders()
		{
			commands.push(command);
		}
		let mut close = false;
		if let Some((id, name, color)) = &mut self.folder_ui.editor {
			let response = crate::dialog::Dialog::new(
				"folder-settings",
				crate::i18n::translate("guild-folders-server-folders-folder-settings"),
			)
			.subtitle(crate::i18n::translate(
				"guild-folders-server-folders-name-this-folder-and-pick-the-colour-shown-on-the",
			))
			.width(400.0)
			.show(ui.ctx(), |d| {
				d.content(|ui| {
					let label =
						crate::dialog::label(ui, "guild-folders-server-folders-folder-name");
					crate::dialog::input(
						ui,
						egui::TextEdit::singleline(name)
							.hint_text(crate::i18n::translate(
								"guild-folders-server-folders-folder-name",
							))
							.char_limit(100),
					)
					.labelled_by(label.id);
					ui.add_space(14.0);
					crate::dialog::label(ui, "guild-folders-server-folders-colour");
					design::color_edit(ui, color);
				});
				d.footer(|ui| {
					ui.add_enabled_ui(enabled, |ui| {
						if crate::dialog::action(
							ui,
							"guild-folders-server-folders-save",
							crate::dialog::Action::Primary,
						)
						.clicked()
						{
							change = Some(Edit::Customize(
								*id,
								name.clone(),
								((color[0] as u32) << 16)
									| ((color[1] as u32) << 8)
									| color[2] as u32,
							));
							close = true;
						}
					});
					close |= crate::dialog::action(
						ui,
						"guild-folders-server-folders-cancel",
						crate::dialog::Action::Neutral,
					)
					.clicked();
				});
			});
			close |= response.close;
		}
		if close {
			self.folder_ui.editor = None;
		}
		if refresh && let Some(command) = state.load_guild_folders() {
			commands.push(command);
		}
		if let Some(change) = change
			&& let Some(mut settings) = state.guild_folders.clone()
		{
			// Include newly joined servers without deleting unknown remote memberships;
			// keep them at the front so they stay put once seen by `sync_rows` above.
			let new_folders: Vec<_> = state
				.guilds
				.iter()
				.filter(|guild| {
					!settings
						.folders
						.iter()
						.any(|f| f.guild_ids.contains(&guild.id))
				})
				.map(|guild| standalone(guild.id))
				.collect();
			settings.folders.splice(0..0, new_folders);
			edit(&mut settings, change);
			if let Some(command) = state.save_guild_folders(settings) {
				commands.push(command);
			}
		}
		if let Some(guilds) = self.server_menu.mark_read_folder_requested.take()
			&& let Some(command) = state.prepare_mark_guilds_read(&guilds)
		{
			commands.push(command);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use client_core::read_state::Event as ReadEvent;
	use model::{Channel, permissions as perms};

	/// Checks that folders open independently by default, and that with one open folder at a
	/// time opening a folder closes the others, which keep animating closed.
	#[test]
	fn opening_a_folder_closes_the_others_only_when_asked() {
		let mut folders = FolderUi::default();
		folders.toggle(1, false);
		folders.toggle(2, false);
		assert_eq!(folders.expanded, [1, 2].into());
		folders.toggle(3, true);
		assert_eq!(folders.expanded, [3].into());
		assert_eq!(folders.closing, [1, 2].into());
		folders.toggle(3, true);
		assert!(folders.expanded.is_empty());
		assert_eq!(folders.closing, [1, 2, 3].into());
		// If the tweak is switched on with three folders already open, toggling one shut
		// leaves two expanded. As in BetterFolders, both of those close too.
		for id in 1..=3 {
			folders.toggle(id, false);
		}
		folders.toggle(3, true);
		assert!(folders.expanded.is_empty());
		assert_eq!(folders.closing, [1, 2, 3].into());
	}

	/// The folder settings dialog is drawn with the rail, so hiding the rail waits for it.
	#[test]
	fn an_open_folder_dialog_keeps_the_server_list_until_it_closes() {
		let mut view = MessagingUi::default();
		view.folder_ui.editor = Some((7, "Synthetic folder".into(), [1, 2, 3]));
		view.set_server_list_hidden(true);
		assert!(view.hide_server_list, "the choice is kept");
		assert!(!view.server_list_hidden());
		view.folder_ui.editor = None;
		assert!(view.server_list_hidden());
	}

	fn readable_guild_state() -> State {
		let mut state = test_support::demo_state();
		test_support::seed_demo_folder_mosaic(&mut state);
		state.channels.push(Channel {
			user_limit: None,
			bitrate: None,
			slowmode: 0,
			id: Id(111),
			guild: Some(Id(11)),
			parent_id: None,
			kind: 0,
			position: 0,
			name: "synthetic-unread".into(),
			recipients: vec![],
			last_message: Some(Id(500)),
			icon: None,
			member_list_id: None,
			message_count: None,
			tags: None,
			owner: None,
		});
		state.permissions.guilds.insert(
			Id(11),
			perms::Guild {
				id: Id(11),
				owner: Some(Id(1)),
				roles: None,
				member: None,
			},
		);
		state.permissions.channels.insert(
			Id(111),
			perms::Channel {
				id: Id(111),
				guild: Id(11),
				overwrites: Some(vec![]),
			},
		);
		state
			.apply_read_state(ReadEvent::Snapshot {
				entries: Some(vec![
					(Id(20), Some(Id(495)), 0),
					(Id(22), Some(Id(1)), 0),
					(Id(111), Some(Id(1)), 0),
				]),
				version: None,
				partial: false,
			})
			.unwrap();
		if let Some(dm) = state
			.channels
			.iter_mut()
			.find(|channel| channel.id == Id(22))
		{
			dm.last_message = Some(Id(500));
		}
		state
	}

	#[test]
	fn offscreen_mention_shortcut_reveals_the_mentioned_server_in_a_folder() {
		for (above, destination) in [(false, Id(10)), (true, Id(11))] {
			let mut state = readable_guild_state();
			state.guild_folders = Some(Settings {
				folders: vec![Folder {
					id: Some(7),
					guild_ids: vec![Id(10), Id(11)],
					..standalone(Id(11))
				}],
				..Default::default()
			});
			state
				.apply_read_state(ReadEvent::Snapshot {
					entries: Some(vec![(Id(20), Some(Id(1)), 2), (Id(111), Some(Id(1)), 2)]),
					version: None,
					partial: false,
				})
				.unwrap();
			let mut view = MessagingUi::default();
			view.rail_cache.sync(&state);
			let ctx = egui::Context::default();
			ctx.enable_accesskit();
			let label = crate::i18n::translate(if above {
				"guild-folders-mentions-above"
			} else {
				"guild-folders-mentions-below"
			});
			let server_name = crate::i18n::translate_args(
				"avatars-server-label",
				&[("name", &state.guild(destination).unwrap().name)],
			);
			let mut time = 0.0;
			let mut frame = |events, initialize| {
				let mut viewport = egui::Rect::NOTHING;
				let output = ctx.run_ui(
					egui::RawInput {
						events,
						time: Some(time),
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(80.0, 85.0),
						)),
						..Default::default()
					},
					|ui| {
						let mut scroll = egui::ScrollArea::vertical().animated(false);
						if initialize && above {
							scroll = scroll.vertical_scroll_offset(350.0);
						}
						viewport = scroll
							.show(ui, |ui| {
								ui.add_space(160.0);
								view.server_folders(ui, &mut state, &mut Vec::new());
								ui.add_space(350.0);
							})
							.inner_rect;
					},
				);
				time += 0.1;
				let mut destination_visible = false;
				let button = output
					.platform_output
					.accesskit_update
					.as_ref()
					.and_then(|update| {
						let mut button = None;
						for (_, node) in &update.nodes {
							if let Some(bounds) = node.bounds() {
								let rect = egui::Rect::from_min_max(
									egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
									egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
								);
								if node.label() == Some(label.as_str()) {
									button = Some(rect.center());
								} else if node.label() == Some(server_name.as_str()) {
									destination_visible = viewport.contains_rect(rect);
								}
							}
						}
						button
					});
				output.drop_without_applying_deltas();
				(
					button,
					destination_visible,
					view.folder_ui.mention_destination,
				)
			};
			let button = frame(vec![], true)
				.0
				.expect("the off-screen folder offers a jump");
			let mut pending = None;
			for pressed in [true, false] {
				pending = frame(
					vec![
						egui::Event::PointerMoved(button),
						egui::Event::PointerButton {
							pos: button,
							button: egui::PointerButton::Primary,
							pressed,
							modifiers: egui::Modifiers::NONE,
						},
					],
					false,
				)
				.2;
			}
			assert_eq!(pending, Some(destination));
			assert!(
				(0..10).any(|_| frame(vec![], false).1),
				"jump must scroll the destination into view"
			);
			assert!(view.folder_ui.expanded.contains(&7));
			assert!(view.folder_ui.mention_destination.is_none());
		}
	}

	#[test]
	fn server_icon_restores_channel_once_in_standalone_and_expanded_folder() {
		for grouped in [false, true] {
			let mut state = test_support::demo_state();
			state.guilds[0].name = "Click target".into();
			state.guilds[0].icon = None;
			state.guild_folders = Some(Settings {
				folders: vec![Folder {
					id: grouped.then_some(7),
					..standalone(Id(10))
				}],
				..Default::default()
			});
			let _ = state.select(Id(21));
			let _ = state.select(Id(22));
			assert_eq!(state.selected, Some(Id(22)));
			let ctx = egui::Context::default();
			let mut view = MessagingUi::default();
			view.expanded_folders.push(7);
			view.folder_ui.expanded.insert(7);
			let frame = |view: &mut MessagingUi, state: &mut State, events| {
				let mut commands = Vec::new();
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(200.0, 400.0),
						)),
						events,
						..Default::default()
					},
					|ui| view.server_folders(ui, state, &mut commands),
				);
				let position = output
					.shapes
					.iter()
					.find_map(|shape| match &shape.shape {
						egui::Shape::Text(text) if text.galley.text() == "Ct" => {
							Some(text.pos + text.galley.rect.center().to_vec2())
						}
						_ => None,
					})
					.expect("server icon must be rendered");
				output.drop_without_applying_deltas();
				(commands, position)
			};
			for _ in 0..3 {
				assert!(frame(&mut view, &mut state, vec![]).0.is_empty());
			}
			for repeat in [false, true] {
				let (_, pos) = frame(&mut view, &mut state, vec![]);
				let mut commands = Vec::new();
				for pressed in [true, false] {
					commands.extend(
						frame(
							&mut view,
							&mut state,
							vec![
								egui::Event::PointerMoved(pos),
								egui::Event::PointerButton {
									pos,
									button: egui::PointerButton::Primary,
									pressed,
									modifiers: egui::Modifiers::NONE,
								},
							],
						)
						.0,
					);
				}
				assert_eq!(view.guild, Some(Id(10)));
				assert_eq!(state.selected, Some(Id(21)));
				if repeat {
					assert!(
						commands.is_empty(),
						"repeated server clicks must not reload or join voice"
					);
				} else {
					assert!(
						matches!(
							commands.as_slice(),
							[Command::History {
								channel: Id(21),
								..
							}]
						),
						"server click must request only the selected channel history"
					);
				}
			}
		}
	}

	#[test]
	fn empty_and_left_server_folders_disappear_without_changing_settings() {
		for expanded in [false, true] {
			let mut state = test_support::demo_state();
			state.guild_folders = Some(Settings {
				folders: vec![
					Folder {
						id: Some(7),
						..Default::default()
					},
					Folder {
						id: Some(8),
						guild_ids: vec![Id(999)],
						..Default::default()
					},
					Folder {
						id: Some(9),
						guild_ids: vec![Id(10), Id(9999)],
						..Default::default()
					},
				],
				..Default::default()
			});
			let settings = state.guild_folders.clone();
			let mut folders = FolderUi::default();
			if expanded {
				folders.expanded.extend([7, 8, 9]);
			}
			assert!(folders.sync_rows(&state));
			assert!(
				!folders
					.rows
					.iter()
					.any(|(item, _)| matches!(item, Item::Folder(7 | 8)))
			);
			assert!(
				folders
					.rows
					.iter()
					.any(|(item, _)| *item == Item::Folder(9))
			);
			let guild = state.guild(Id(10)).unwrap().clone();
			state.guilds.retain(|guild| guild.id != Id(10));
			state.invalidate_navigation();
			assert!(folders.sync_rows(&state));
			assert!(
				!folders
					.rows
					.iter()
					.any(|(item, _)| matches!(item, Item::Folder(_)))
			);
			assert_eq!(state.guild_folders, settings);
			// A temporarily missing guild can return without losing its folder layout.
			state.guilds.push(guild);
			state.invalidate_navigation();
			assert!(folders.sync_rows(&state));
			assert!(
				folders
					.rows
					.iter()
					.any(|(item, _)| *item == Item::Folder(9))
			);
		}
	}

	#[test]
	fn folder_mark_read_acks_only_the_folder_servers_in_one_bulk_request() {
		let mut state = readable_guild_state();
		assert!(state.can_mark_guild_read(Id(10)));
		assert!(state.can_mark_guild_read(Id(11)));
		assert_eq!(state.unread(Id(22)), Some(true));
		assert!(state.can_mark_guilds_read(&[Id(999), Id(11)]));
		assert!(!state.can_mark_guilds_read(&[Id(999)]));

		let Some(Command::MarkAllRead { request, channels }) =
			state.prepare_mark_guilds_read(&[Id(10), Id(10), Id(999), Id(11)])
		else {
			panic!("folder should send one bulk acknowledgement");
		};
		assert!(!channels.is_empty());
		assert!(channels.iter().all(|(channel, _)| {
			state
				.channel(*channel)
				.is_some_and(|channel| matches!(channel.guild, Some(Id(10) | Id(11))))
		}));
		assert!(channels.iter().any(|(channel, _)| *channel == Id(111)));
		assert!(!state.can_mark_guilds_read(&[Id(10), Id(11)]));

		let acked = channels.len();
		state
			.apply_read_state(ReadEvent::AllAck {
				request,
				acked,
				result: Ok(()),
			})
			.unwrap();
		assert!(!state.can_mark_guilds_read(&[Id(10), Id(11)]));
		assert_eq!(
			state.unread(Id(22)),
			Some(true),
			"direct messages stay unread"
		);
		assert!(state.continue_mark_all_read().is_none());
	}

	#[test]
	fn folder_rows_reuse_the_catalog_during_message_churn() {
		let mut state = test_support::demo_state();
		let mut folders = FolderUi::default();
		assert!(folders.sync_rows(&state));
		let rows = folders.rows.as_ptr();
		for id in 1_000_000..1_000_010 {
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: client_core::Event::Message(test_support::message(
					id,
					state.selected.unwrap(),
				)),
			});
			assert!(!folders.sync_rows(&state));
			assert_eq!(folders.rows.as_ptr(), rows);
		}
		state.revision += 1;
		assert!(folders.sync_rows(&state));
		state.invalidate_navigation();
		assert!(folders.sync_rows(&state));

		{
			let settings = Settings {
				folders: vec![
					Folder {
						id: Some(7),
						guild_ids: vec![Id(1), Id(2)],
						name: Some("Synthetic folder".into()),
						color: Some(0x123456),
					},
					standalone(Id(3)),
				],
				..Default::default()
			};
			let mut state = State {
				demo: true,
				guilds: (1..=3)
					.map(|id| model::Guild {
						banner: None,
						default_message_notifications: None,
						stickers: None,
						id: Id(id),
						name: "Synthetic server".into(),
						icon: None,
						emojis: None,
						premium_tier: None,
						premium_subscription_count: None,
						premium_progress_bar_enabled: None,
					})
					.collect(),
				guild_folders: Some(settings),
				..State::default()
			};
			let mut folders = FolderUi::default();
			assert!(folders.sync_rows(&state));
			assert_eq!(
				&*folders.rows,
				&[(Item::Folder(7), None), (Item::Server(Id(3)), None)]
			);
			for _ in 0..10 {
				assert!(!folders.sync_rows(&state));
			}
			folders.toggle(7, false);
			assert!(folders.sync_rows(&state));
			assert_eq!(
				&*folders.rows,
				&[
					(Item::Folder(7), Some((7, 0x123456))),
					(Item::Server(Id(1)), Some((7, 0x123456))),
					(Item::Server(Id(2)), Some((7, 0x123456))),
					(Item::Server(Id(3)), None),
				]
			);
			let mut changed = state.guild_folders.clone().unwrap();
			edit(
				&mut changed,
				Edit::Drop(Item::Server(Id(2)), Item::Server(Id(1)), Placement::Before),
			);
			edit(
				&mut changed,
				Edit::Customize(7, "New name".into(), 0xabcdef),
			);
			state.save_guild_folders(changed);
			assert!(folders.sync_rows(&state));
			assert_eq!(folders.rows[1], (Item::Server(Id(2)), Some((7, 0xabcdef))));
			assert_eq!(folders.rows[2], (Item::Server(Id(1)), Some((7, 0xabcdef))));
			let original = folders.rows.clone();
			state.demo = false;
			state.auth = client_core::auth::AuthState::Authenticated;
			state.gateway_connected = true;
			let mut changed = state.guild_folders.clone().unwrap();
			edit(&mut changed, Edit::Dissolve(7));
			let command = state.save_guild_folders(changed.clone()).unwrap();
			assert!(!folders.sync_rows(&state));
			state.command_rejected(command);
			assert!(!folders.sync_rows(&state));
			assert!(state.folders_error.is_some());
			assert_eq!(folders.rows, original);
			assert!(state.save_guild_folders(changed.clone()).is_some());
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: client_core::Event::GuildFolders(Ok(changed)),
			});
			assert!(folders.sync_rows(&state));
			assert_eq!(
				&*folders.rows,
				&[
					(Item::Server(Id(2)), None),
					(Item::Server(Id(1)), None),
					(Item::Server(Id(3)), None),
				]
			);
			assert!(folders.expanded.is_empty());
			let original = folders.rows.clone();
			assert!(state.load_guild_folders().is_some());
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: client_core::Event::GuildFolders(Err(client_core::auth::Failure::Network)),
			});
			assert!(folders.sync_rows(&state));
			assert!(state.folders_error.is_some());
			assert_eq!(folders.rows, original);
			state.logout();
			assert!(folders.sync_rows(&state));
			assert!(folders.rows.is_empty());
		}
	}

	#[test]
	fn wide_drop_zones_and_order_preserve_folder_membership() {
		let first = Item::Server(Id(1));
		let second = Item::Server(Id(2));
		let rows = [
			(
				first,
				egui::Rect::from_min_size(egui::pos2(12.0, 100.0), egui::Vec2::splat(48.0)),
			),
			(
				second,
				egui::Rect::from_min_size(egui::pos2(12.0, 160.0), egui::Vec2::splat(48.0)),
			),
		];
		for (y, expected) in [
			(40.0, Placement::Before),
			(114.0, Placement::Before),
			(124.0, Placement::Inside),
			(150.0, Placement::After),
			(250.0, Placement::After),
		] {
			assert_eq!(
				drop_target(&rows, Item::Server(Id(3)), y).unwrap().2,
				expected
			);
		}
		let mut settings = Settings {
			folders: vec![standalone(Id(1)), standalone(Id(2)), standalone(Id(3))],
			..Default::default()
		};
		edit(
			&mut settings,
			Edit::Drop(Item::Server(Id(3)), first, Placement::Before),
		);
		assert_eq!(
			settings
				.folders
				.iter()
				.flat_map(|f| &f.guild_ids)
				.copied()
				.collect::<Vec<_>>(),
			vec![Id(3), Id(1), Id(2)]
		);
		edit(
			&mut settings,
			Edit::Drop(Item::Server(Id(3)), second, Placement::After),
		);
		assert_eq!(
			settings
				.folders
				.iter()
				.flat_map(|f| &f.guild_ids)
				.copied()
				.collect::<Vec<_>>(),
			vec![Id(1), Id(2), Id(3)]
		);
		edit(&mut settings, Edit::Drop(first, second, Placement::Inside));
		let folder = settings.folders[0].id;
		edit(&mut settings, Edit::Drop(first, second, Placement::Before));
		assert_eq!(settings.folders[0].id, folder);
		assert_eq!(settings.folders[0].guild_ids, vec![Id(1), Id(2)]);
		assert!(settings.valid());
	}

	#[test]
	fn collapsed_folder_voice_badge_only_renders_for_own_call() {
		let mut state = test_support::demo_state();
		state.voice.active = None;
		state.guild_folders = Some(Settings {
			folders: vec![Folder {
				id: Some(42),
				name: Some("Voice Folder".into()),
				guild_ids: vec![Id(10)],
				..Default::default()
			}],
			..Default::default()
		});
		state.voice.roster = vec![client_core::voice::RosterEntry {
			guild: Id(10),
			channel: Id(20),
			participant: client_core::voice::Participant {
				user: Id(99),
				muted: false,
				deafened: false,
				server_muted: false,
				server_deafened: false,
				video: false,
				streaming: false,
				suppressed: false,
				request_to_speak: false,
			},
			member: None,
		}];
		let ctx = egui::Context::default();
		let mut view = MessagingUi::default();
		view.rail_cache.sync(&state);
		assert!(view.rail_cache.guild_voice(Id(10)));

		let run_render = |view: &mut MessagingUi, state: &mut State| {
			let mut commands = Vec::new();
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(200.0, 400.0),
					)),
					..Default::default()
				},
				|ui| view.server_folders(ui, state, &mut commands),
			);
			let shapes = output.shapes.clone();
			output.drop_without_applying_deltas();
			shapes
		};

		// When not in a call, collapsed folder must NOT paint a voice badge circle (radius 11.0 / 9.0)
		let shapes_without_own_call = run_render(&mut view, &mut state);
		let has_voice_badge = shapes_without_own_call
			.iter()
			.any(|shape| match &shape.shape {
				egui::Shape::Circle(circle) => {
					(circle.radius - 11.0).abs() < 0.1 || (circle.radius - 9.0).abs() < 0.1
				}
				_ => false,
			});
		assert!(
			!has_voice_badge,
			"Collapsed folder must not render a voice badge when other users are in voice"
		);

		// When the user IS in a call in that guild, the voice badge must be rendered
		state.voice.active = Some(client_core::voice::Call {
			channel: Id(20),
			guild: Some(Id(10)),
			connected_at: None,
			channel_started_at: None,
			server_muted: false,
			server_deafened: false,
			request: 1,
			phase: client_core::voice::Phase::Connected,
			muted: false,
			deafened: false,
			participants: vec![],
			camera: false,
			watching: [None; client_core::voice::MAX_WATCHED_STREAMS],
			error: None,
			reconnecting: None,
			suppressed: false,
			request_to_speak: false,
		});
		let shapes_with_own_call = run_render(&mut view, &mut state);
		let has_voice_badge = shapes_with_own_call.iter().any(|shape| match &shape.shape {
			egui::Shape::Circle(circle) => {
				(circle.radius - 11.0).abs() < 0.1 || (circle.radius - 9.0).abs() < 0.1
			}
			_ => false,
		});
		assert!(
			has_voice_badge,
			"Collapsed folder must render a voice badge when local user is in call"
		);

		// When the call phase is Failed, the voice badge must NOT be rendered
		state.voice.active.as_mut().unwrap().phase = client_core::voice::Phase::Failed;
		let shapes_with_failed_call = run_render(&mut view, &mut state);
		let has_voice_badge_failed =
			shapes_with_failed_call
				.iter()
				.any(|shape| match &shape.shape {
					egui::Shape::Circle(circle) => {
						(circle.radius - 11.0).abs() < 0.1 || (circle.radius - 9.0).abs() < 0.1
					}
					_ => false,
				});
		assert!(
			!has_voice_badge_failed,
			"Collapsed folder must not render a voice badge when call phase is Failed"
		);
	}
}
