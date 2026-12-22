//! One bounded role draft backed by the existing server administration request lane.
use crate::{avatars::Avatars, design, dialog, emoji_picker::Picker, icons};
use client_core::{Command, State};
use egui::{Color32, FontId, Rect, RichText, Sense, Stroke, pos2, vec2};
use model::{
	Id, Patch, server_admin,
	server_roles::{Action, Colors, Edit, Role},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
	#[default]
	Display,
	Permissions,
	Members,
}
#[derive(Default)]
pub(super) struct RolesUi {
	selected: Option<Id>,
	draft: Option<Role>,
	baseline: Option<Role>,
	revision: u64,
	search: String,
	permission_search: String,
	tab: Tab,
	submitted: bool,
	creating: bool,
	delete: Option<Id>,
	deleting: bool,
	/// The role held by the pointer, and a dropped one with its new rank until Discord answers.
	drag: Option<Id>,
	moving: Option<(Id, i32)>,
	/// "Unlock with Boosting" asked for the Boost Perks page.
	pub boosts: bool,
	switch_to: Option<Option<Id>>,
	error: Option<&'static str>,
	icon: Patch<String>,
	icon_texture: Option<egui::TextureHandle>,
	icon_pending: bool,
	icon_requested: bool,
	pub icon_request: u64,
	emoji_picker: Picker,
	member_query: server_admin::Query,
	member_search_changed: Option<f64>,
	members_requested: bool,
	adding_members: bool,
	preview_tab: Option<Tab>,
}
impl RolesUi {
	pub fn preview_editor(&mut self, permissions: bool) {
		self.preview_tab = Some(if permissions {
			Tab::Permissions
		} else {
			Tab::Display
		});
	}
	pub fn editing(&self) -> bool {
		self.selected.is_some()
	}
	pub fn has_changes(&self) -> bool {
		self.draft != self.baseline
			|| !matches!(self.icon, Patch::Absent)
			|| self.icon_pending
			|| self.submitted
	}
	pub fn select(&mut self, role: Option<Id>, guild: Id) {
		self.selected = role;
		self.draft = None;
		self.baseline = None;
		self.tab = if role == Some(guild) {
			Tab::Permissions
		} else {
			Tab::Display
		};
		self.icon = Patch::Absent;
		self.icon_texture = None;
		self.icon_pending = false;
		self.icon_requested = false;
		self.error = None;
		self.member_query = server_admin::Query::default();
		self.members_requested = false;
		self.adding_members = false;
	}
	fn switch(&mut self, role: Option<Id>, guild: Id) {
		if role == self.selected {
			return;
		}
		if self.has_changes() {
			self.switch_to = Some(role);
		} else {
			self.select(role, guild);
		}
	}
	pub fn load(&mut self, state: &mut State, guild: Id) -> Option<Command> {
		if state.server_admin.pending
			|| (state.server_admin.guild == Some(guild)
				&& (state.server_admin.roles.is_some() || state.server_admin.error.is_some()))
		{
			return None;
		}
		state.request_server_admin(guild, server_admin::Action::Roles(Action::Load))
	}
	pub fn take_icon_request(&mut self) -> Option<Id> {
		if !std::mem::take(&mut self.icon_requested) {
			return None;
		}
		self.selected
	}
	pub fn accept_icon(
		&mut self,
		ctx: &egui::Context,
		role: Id,
		request: u64,
		result: Result<Option<(String, egui::ColorImage)>, &'static str>,
	) {
		if self.selected != Some(role) || self.icon_request != request || !self.icon_pending {
			return;
		}
		self.icon_pending = false;
		match result {
			Ok(Some((data, image)))
				if data.len() <= server_admin::MAX_IMAGE_URI
					&& (1..=128).contains(&image.resolution()[0])
					&& (1..=128).contains(&image.resolution()[1])
					&& image.pixels().len() == image.resolution()[0] * image.resolution()[1] =>
			{
				self.icon = Patch::Value(data);
				self.icon_texture =
					Some(ctx.load_texture("role-icon-draft", image, egui::TextureOptions::LINEAR));
				if let Some(draft) = &mut self.draft {
					draft.unicode_emoji = None;
				}
				self.error = None;
			}
			Ok(None) => {}
			Ok(Some(_)) => self.error = Some("The prepared role icon exceeds its image limits."),
			Err(error) => self.error = Some(error),
		}
	}
	fn dispatch(state: &mut State, guild: Id, action: Action, commands: &mut Vec<Command>) -> bool {
		if let Some(command) =
			state.request_server_admin(guild, server_admin::Action::Roles(action))
		{
			commands.push(command);
			true
		} else {
			false
		}
	}
	fn sync(&mut self, state: &State, guild: Id) {
		if !state.server_admin.pending {
			self.moving = None;
		}
		if let Some(tab) = self.preview_tab
			&& let Some(role) = state.server_admin.roles.as_ref().and_then(|catalog| {
				catalog
					.items
					.iter()
					.find(|role| role.id != guild && state.can_edit_guild_role(guild, role.id))
			}) {
			self.select(Some(role.id), guild);
			self.tab = tab;
			self.preview_tab = None;
		}
		if self.creating && !state.server_admin.pending {
			self.creating = false;
			if state.server_admin.error.is_none() {
				self.select(state.server_admin.selected_role, guild);
			}
		}
		if self.deleting && !state.server_admin.pending {
			self.deleting = false;
			if state.server_admin.error.is_none() {
				self.delete = None;
			}
		}
		if self.submitted && !state.server_admin.pending {
			self.submitted = false;
			if state.server_admin.error.is_none() {
				self.draft = None;
				self.baseline = None;
				self.icon = Patch::Absent;
				self.icon_texture = None;
			}
		}
		let Some(role) = self.selected else {
			return;
		};
		let Some(catalog) = &state.server_admin.roles else {
			return;
		};
		let Some(fresh) = catalog.items.iter().find(|entry| entry.id == role) else {
			self.select(None, guild);
			return;
		};
		if !state.can_edit_guild_role(guild, role) {
			self.draft = Some(fresh.clone());
			self.baseline = Some(fresh.clone());
			self.icon = Patch::Absent;
			self.icon_texture = None;
			self.icon_pending = false;
			self.icon_requested = false;
		}
		if self.draft.is_none() || self.revision != state.server_admin.revision {
			let changes = self
				.baseline
				.as_ref()
				.zip(self.draft.as_ref())
				.map(|(before, after)| Edit::between(before, after));
			let mut draft = fresh.clone();
			if let Some(changes) = changes {
				changes.apply(&mut draft);
			}
			self.baseline = Some(fresh.clone());
			self.draft = Some(draft);
			self.revision = state.server_admin.revision;
		}
		if !state.can_edit_role_icon(guild, role) {
			self.icon = Patch::Absent;
			self.icon_texture = None;
			self.icon_pending = false;
			self.icon_requested = false;
			if let Some(draft) = &mut self.draft {
				draft.icon.clone_from(&fresh.icon);
				draft.unicode_emoji.clone_from(&fresh.unicode_emoji);
			}
		}
	}
	fn create(&mut self, state: &mut State, guild: Id, commands: &mut Vec<Command>) {
		self.creating = Self::dispatch(
			state,
			guild,
			Action::Create(Edit {
				name: Some("new role".into()),
				..Edit::default()
			}),
			commands,
		);
	}
	pub fn show(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		avatars: &mut Avatars,
		commands: &mut Vec<Command>,
	) {
		self.sync(state, guild);
		ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
		if self.selected.is_some() {
			self.split(ui, state, guild, avatars, commands);
		} else {
			// The role list's first load is sketched in place instead of announced.
			let first_load =
				crate::server_admin::first_load(state, state.server_admin.roles.is_some());
			let busy = state.server_admin.pending && !first_load && self.moving.is_none();
			design::page_header(
				ui,
				"server-roles-list-roles",
				Some(
					"server-roles-list-use-roles-to-group-your-server-members-and-assign-permissions",
				),
				|ui| {
					if busy {
						ui.spinner();
					}
				},
			);
			self.failure(ui, state, guild, commands);
			self.list(ui, state, guild, first_load, commands);
		}
		self.confirmations(ui.ctx(), state, guild, commands);
	}
	/// What went wrong, with a way to load the roles again.
	fn failure(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		let Some(error) = state.server_admin.error.or(self.error) else {
			return;
		};
		design::notice(ui, design::Level::Error, error);
		if ui
			.add_enabled_ui(!state.server_admin.pending, |ui| {
				design::button(
					ui,
					"server-roles-show-reload-roles",
					design::ButtonKind::Outline,
				)
			})
			.inner
			.clicked()
		{
			Self::dispatch(state, guild, Action::Load, commands);
			self.error = None;
			self.members_requested = false;
		}
		ui.add_space(12.0);
	}
	/// The role list; `first_load` sketches it while the roles first load.
	fn list(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		first_load: bool,
		commands: &mut Vec<Command>,
	) {
		// The page's scroll bar runs along the right edge.
		let width = ui.available_width() - 14.0;
		ui.set_max_width(width);
		if default_permissions_card(ui, width).clicked() {
			self.switch(Some(guild), guild);
		}
		ui.add_space(24.0);
		ui.allocate_ui_with_layout(
			vec2(width, design::SELECT_HEIGHT),
			egui::Layout::right_to_left(egui::Align::Center),
			|ui| {
				ui.spacing_mut().item_spacing.x = 12.0;
				if state.can_create_guild_role(guild)
					&& ui
						.add_enabled_ui(
							!state.server_admin.pending && !state.server_admin.needs_refresh,
							|ui| {
								design::button(
									ui,
									"server-roles-list-create-role",
									design::ButtonKind::Primary,
								)
							},
						)
						.inner
						.clicked()
				{
					self.create(state, guild, commands);
				}
				let width = ui.available_width();
				design::search_input(
					ui,
					&mut self.search,
					"server-roles-list-search-roles",
					width,
				);
			},
		);
		design::hint(
			ui,
			"server-roles-list-members-use-the-color-of-the-highest-role-they-have",
		);
		ui.add_space(20.0);
		if state.server_admin.roles.is_none() {
			if first_load {
				pending_roles(ui, width);
			}
			return;
		}
		if let Some(action) = self.rows(ui, state, guild, width)
			&& !Self::dispatch(state, guild, action, commands)
		{
			self.moving = None;
			self.error = Some("server-roles-error-move");
		}
	}
	/// The table itself: rows from the highest role down, dragged by any part of the row.
	fn rows(&mut self, ui: &mut egui::Ui, state: &State, guild: Id, width: f32) -> Option<Action> {
		let catalog = state.server_admin.roles.as_ref()?;
		let colors = design::palette(ui);
		let mut roles: Vec<_> = catalog
			.ranked()
			.into_iter()
			.rev()
			.filter(|role| role.id != guild)
			.collect();
		let count = roles.len();
		if let Some((moved, rank)) = self.moving
			&& let Some(from) = roles.iter().position(|role| role.id == moved)
		{
			let role = roles.remove(from);
			let to = count.saturating_sub(usize::try_from(rank).unwrap_or(0));
			roles.insert(to.min(roles.len()), role);
		}
		let query = self.search.trim().to_lowercase();
		if !query.is_empty() {
			roles.retain(|role| role.name.to_lowercase().contains(&query));
		}
		table_heading(ui, width, Some(count));
		if roles.is_empty() {
			design::empty_state(
				ui,
				icons::Icon::Search,
				"server-roles-list-no-match",
				"server-roles-list-no-match-detail",
			);
			return None;
		}
		ui.spacing_mut().item_spacing.y = 0.0;
		let top = ui.cursor().top();
		let (table, _) =
			ui.allocate_exact_size(vec2(width, ROLE_ROW * roles.len() as f32), Sense::hover());
		let movable = !state.server_admin.pending
			&& !state.server_admin.needs_refresh
			&& query.is_empty()
			&& roles.len() == count;
		let rank = |at: usize| i32::try_from(count - at).unwrap_or(0);
		let mut action = None;
		let mut target = None;
		if let Some(from) = self
			.drag
			.and_then(|held| roles.iter().position(|role| role.id == held))
			.filter(|_| movable)
			&& let Some(pointer) = ui.ctx().pointer_interact_pos()
			&& let Some(highest) = state.highest_role_rank(guild)
		{
			ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
			edge_scroll(ui, pointer);
			// Where the row lands among the others, never above your own highest role.
			let over = ((pointer.y - top) / ROLE_ROW - 0.5).round().max(0.0) as usize;
			let limit = count - usize::try_from(highest).unwrap_or(0).min(count);
			let to = over.clamp(limit.min(count - 1), count - 1);
			target = Some((from, to, pointer));
			if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
				self.drag = None;
				target = None;
			} else if ui.input(|input| !input.pointer.primary_down()) {
				self.drag = None;
				target = None;
				if from != to {
					let id = roles[from].id;
					self.moving = Some((id, rank(to)));
					action = Some(Action::Move {
						id,
						position: rank(to),
					});
				}
			}
		} else {
			self.drag = None;
		}
		// Hover and the handle reach into the page margin, like Discord's rows.
		let bleed = ui.clip_rect().expand2(vec2(GUTTER, 0.0));
		for (at, role) in roles.iter().enumerate() {
			let rect = Rect::from_min_size(
				pos2(table.left(), top + ROLE_ROW * at as f32),
				vec2(width, ROLE_ROW),
			);
			if !ui.is_rect_visible(rect) {
				continue;
			}
			let row_id = ui.scope_id().with(("role", role.id));
			let editable = state.can_edit_guild_role(guild, role.id);
			let grabs = movable && state.can_move_guild_role(guild, role.id, rank(at));
			let response = ui.interact(
				rect,
				row_id,
				if grabs {
					Sense::click_and_drag()
				} else {
					Sense::click()
				},
			);
			let edit_label = if editable {
				"server-roles-list-edit-role-2"
			} else {
				"server-roles-list-view-role"
			};
			response.widget_info(|| {
				egui::WidgetInfo::labeled(
					egui::Role::Button,
					true,
					format!("{} {}", crate::i18n::translate(edit_label), role.name),
				)
			});
			if response.drag_started_by(egui::PointerButton::Primary) {
				self.drag = Some(role.id);
			}
			let held = self.drag == Some(role.id);
			let hot = (response.hovered() || response.has_focus() || response.contains_pointer())
				&& target.is_none()
				|| egui::Popup::is_id_open(ui.ctx(), row_id.with("menu"));
			let mut painter = ui.painter().with_clip_rect(bleed);
			if hot {
				let mut lit = rect.expand2(vec2(8.0, 0.0));
				lit.min.x = rect.left() - GUTTER;
				painter.rect_filled(lit, 6, colors.hover);
				if grabs {
					icons::paint(
						&painter,
						icons::Icon::Grip,
						Rect::from_center_size(
							rect.left_center() - vec2(10.0, 0.0),
							vec2(16.0, 16.0),
						),
						colors.muted,
					);
				}
			}
			if held {
				painter.multiply_opacity(0.35);
			}
			if !hot {
				painter.hline(
					rect.x_range(),
					rect.bottom(),
					Stroke::new(1.0, colors.border),
				);
			}
			let split = width * NAME_SHARE;
			paint_role(
				ui,
				&painter,
				role,
				Rect::from_min_size(rect.min, vec2(split, ROLE_ROW)),
				!editable,
			);
			let members = Rect::from_min_size(
				pos2(rect.left() + split, rect.top()),
				vec2(COUNT_COLUMN, ROLE_ROW),
			);
			let countable = state.can_open_member_settings(guild);
			let mut open_members = false;
			if countable {
				let response = ui
					.interact(members, row_id.with("members"), Sense::click())
					.on_hover_text(crate::i18n::translate("server-roles-list-manage-members"));
				response.widget_info(|| {
					egui::WidgetInfo::labeled(
						egui::Role::Button,
						true,
						crate::i18n::translate("server-roles-list-manage-members"),
					)
				});
				open_members = response.clicked();
			}
			painter.text(
				members.right_center() - vec2(24.0, 0.0),
				egui::Align2::RIGHT_CENTER,
				role.member_count
					.map_or_else(|| "—".into(), |count| count.to_string()),
				FontId::proportional(15.0),
				colors.text,
			);
			icons::paint(
				&painter,
				icons::Icon::User,
				Rect::from_center_size(members.right_center() - vec2(9.0, 0.0), vec2(16.0, 16.0)),
				colors.muted,
			);
			let button = |offset: f32| {
				Rect::from_center_size(
					rect.right_center() - vec2(BOXED_ICON * 0.5 + offset, 0.0),
					vec2(BOXED_ICON, BOXED_ICON),
				)
			};
			let edit = boxed_icon(
				ui,
				button(BOXED_ICON + 8.0),
				row_id.with("edit"),
				if editable {
					icons::Icon::Pencil
				} else {
					icons::Icon::Eye
				},
				edit_label,
			);
			let more = boxed_icon(
				ui,
				button(0.0),
				row_id.with("more"),
				icons::Icon::More,
				"server-roles-list-role-actions",
			);
			let mut picked = None;
			let mut menu = |ui: &mut egui::Ui| {
				design::menu_ui(ui);
				let mut entry = |ui: &mut egui::Ui, label: &str, choice: RoleMenu| {
					if ui
						.add(design::menu_btn(ui, &crate::i18n::translate(label)))
						.clicked()
					{
						picked = Some(choice);
						ui.close();
					}
				};
				entry(ui, edit_label, RoleMenu::Edit);
				if countable {
					entry(ui, "server-roles-list-manage-members", RoleMenu::Members);
				}
				if movable && state.can_move_guild_role(guild, role.id, rank(at) + 1) {
					entry(
						ui,
						"server-roles-list-move-up",
						RoleMenu::Move(rank(at) + 1),
					);
				}
				if movable && state.can_move_guild_role(guild, role.id, rank(at) - 1) {
					entry(
						ui,
						"server-roles-list-move-down",
						RoleMenu::Move(rank(at) - 1),
					);
				}
				role_menu_end(ui, state, guild, role.id, &mut picked);
			};
			egui::Popup::menu(&more)
				.frame(design::menu_frame(ui))
				.show(&mut menu);
			crate::user_menu::popup(&response, row_id.with("menu")).show(&mut menu);
			if response.clicked() || edit.clicked() {
				picked = Some(RoleMenu::Edit);
			} else if open_members {
				picked = Some(RoleMenu::Members);
			}
			match picked {
				Some(RoleMenu::Edit) => self.switch(Some(role.id), guild),
				Some(RoleMenu::Members) => {
					self.switch(Some(role.id), guild);
					self.tab = Tab::Members;
				}
				Some(RoleMenu::Move(position)) => {
					self.moving = Some((role.id, position));
					action = Some(Action::Move {
						id: role.id,
						position,
					});
				}
				Some(RoleMenu::Delete) => self.delete = Some(role.id),
				None => {}
			}
		}
		if let Some((from, to, pointer)) = target {
			if from != to {
				let edge = to + usize::from(to > from);
				let y = top + ROLE_ROW * edge as f32;
				let painter = ui.painter().with_clip_rect(bleed.expand2(vec2(0.0, 2.0)));
				painter.hline(table.x_range(), y, Stroke::new(2.0, colors.accent));
				painter.circle_filled(pos2(table.left(), y), 4.0, colors.accent);
			}
			let ghost = Rect::from_center_size(
				pos2(table.center().x + 6.0, pointer.y),
				vec2(width, ROLE_ROW - 10.0),
			);
			let painter = ui.ctx().layer_painter(egui::LayerId::new(
				egui::Order::Tooltip,
				ui.scope_id().with("role-ghost"),
			));
			painter.rect(
				ghost,
				8,
				colors.raised.to_opaque(),
				Stroke::new(1.0, colors.accent),
				egui::StrokeKind::Inside,
			);
			paint_role(
				ui,
				&painter,
				roles[from],
				ghost.shrink2(vec2(10.0, 0.0)),
				false,
			);
		}
		action
	}
	/// A role beside the other roles: the list keeps its place while you switch between them.
	fn split(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		avatars: &mut Avatars,
		commands: &mut Vec<Command>,
	) {
		let area = ui.available_rect_before_wrap();
		let mut main = area;
		if area.width() >= ROLE_COLUMN * 2.6 {
			let side = Rect::from_min_size(area.min, vec2(ROLE_COLUMN, area.height()));
			let line = side.right() + 16.0;
			let clip = ui.clip_rect();
			ui.painter().vline(
				line,
				(area.top() - 40.0).max(clip.top())..=(area.bottom() + 24.0).min(clip.bottom()),
				Stroke::new(1.0, design::palette(ui).border),
			);
			let mut column = ui.new_child(
				egui::UiBuilder::new()
					.id_salt("role-column")
					.max_rect(side)
					.layout(egui::Layout::top_down(egui::Align::Min)),
			);
			self.column(&mut column, state, guild, commands);
			main.min.x = line + 24.0;
		}
		let compact = main.left() == area.left();
		let mut body = ui.new_child(
			egui::UiBuilder::new()
				.id_salt("role-body")
				.max_rect(main)
				.layout(egui::Layout::top_down(egui::Align::Min)),
		);
		egui::ScrollArea::vertical()
			.id_salt(("role-editor", self.selected, self.tab as u8))
			.auto_shrink([false, false])
			.show(&mut body, |ui| {
				let width = (ui.available_width() - 8.0).min(EDITOR);
				ui.set_width(width);
				if compact {
					self.compact_roles(ui, state, guild);
				}
				self.editor(ui, state, guild, avatars, commands);
				ui.add_space(24.0);
			});
		ui.advance_cursor_after_rect(area);
	}
	/// Back and "+" over every role, @everyone last.
	fn column(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
		let back = header.with_max_x(header.right() - 40.0);
		let label = crate::i18n::translate("onboarding-back");
		let response = ui.interact(back, ui.scope_id().with("back"), Sense::click());
		response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
		let ink = if response.hovered() || response.has_focus() {
			colors.text_strong
		} else {
			colors.text
		};
		icons::paint(
			ui.painter(),
			icons::Icon::ArrowLeft,
			Rect::from_center_size(back.left_center() + vec2(12.0, 0.0), vec2(18.0, 18.0)),
			ink,
		);
		ui.painter().text(
			back.left_center() + vec2(32.0, 0.0),
			egui::Align2::LEFT_CENTER,
			label,
			FontId::new(16.0, design::medium_family(ui.ctx())),
			ink,
		);
		if response.clicked() {
			self.switch(None, guild);
		}
		if state.can_create_guild_role(guild) {
			let mut corner = ui.new_child(
				egui::UiBuilder::new()
					.id_salt("create")
					.max_rect(header.with_min_x(header.right() - 32.0)),
			);
			corner.add_enabled_ui(
				!state.server_admin.pending
					&& !state.server_admin.needs_refresh
					&& !self.has_changes(),
				|ui| {
					if icons::button(
						ui,
						icons::Icon::Plus,
						32.0,
						&crate::i18n::translate("server-roles-list-create-role"),
					)
					.clicked()
					{
						self.create(state, guild, commands);
					}
				},
			);
		}
		ui.add_space(12.0);
		let Some(catalog) = &state.server_admin.roles else {
			return;
		};
		let mut picked = None;
		egui::ScrollArea::vertical()
			.id_salt("role-column-scroll")
			.auto_shrink([false, false])
			.show(ui, |ui| {
				ui.spacing_mut().item_spacing.y = 2.0;
				for role in catalog.ranked().into_iter().rev() {
					let selected = self.selected == Some(role.id);
					let (rect, response) =
						ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
					response.widget_info(|| {
						egui::WidgetInfo::selected(egui::Role::Button, true, selected, &role.name)
					});
					if selected || response.hovered() || response.has_focus() {
						ui.painter().rect_filled(
							rect,
							8,
							if selected {
								colors.selected
							} else {
								colors.hover
							},
						);
					}
					ui.painter().circle_filled(
						rect.left_center() + vec2(16.0, 0.0),
						6.0,
						rgb(role.colors.primary),
					);
					let mut left = 30.0;
					if !state.can_edit_guild_role(guild, role.id) {
						icons::paint(
							ui.painter(),
							icons::Icon::Lock,
							Rect::from_center_size(
								rect.left_center() + vec2(left + 7.0, 0.0),
								vec2(14.0, 14.0),
							),
							colors.muted,
						);
						left += 18.0;
					}
					let name = truncated(
						ui,
						&role.name,
						FontId::new(14.5, design::medium_family(ui.ctx())),
						if selected {
							colors.text_strong
						} else {
							colors.text
						},
						rect.width() - left - 8.0,
					);
					ui.painter().galley(
						rect.left_center() + vec2(left, -name.size().y / 2.0),
						name,
						colors.text,
					);
					if response.clicked() {
						picked = Some(role.id);
					}
				}
			});
		if picked.is_some() {
			self.switch(picked, guild);
		}
	}
	/// Narrow windows pick the role from a menu above the editor instead.
	fn compact_roles(&mut self, ui: &mut egui::Ui, state: &State, guild: Id) {
		let mut selected = self.selected;
		ui.horizontal_wrapped(|ui| {
			if design::button(ui, "onboarding-back", design::ButtonKind::Outline).clicked() {
				selected = None;
			}
			design::Select::from_id_salt("compact-role-navigation")
				.selected_text(
					self.draft
						.as_ref()
						.map_or_else(String::new, |role| role.name.clone()),
				)
				.width(200.0)
				.show_ui(ui, |ui| {
					if let Some(catalog) = &state.server_admin.roles {
						for role in catalog.ranked().into_iter().rev() {
							ui.selectable_value(&mut selected, Some(role.id), &role.name);
						}
					}
				});
		});
		ui.add_space(12.0);
		if selected != self.selected {
			self.switch(selected, guild);
		}
	}
	fn editor(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		avatars: &mut Avatars,
		commands: &mut Vec<Command>,
	) {
		let Some(draft) = &self.draft else {
			self.failure(ui, state, guild, commands);
			if state.server_admin.pending {
				ui.spinner();
			}
			return;
		};
		let role = draft.id;
		let editable = state.can_edit_guild_role(guild, role);
		let colors = design::palette(ui);
		let width = ui.available_width();
		ui.allocate_ui_with_layout(
			vec2(width, 32.0),
			egui::Layout::right_to_left(egui::Align::Center),
			|ui| {
				if role != guild {
					let button = icons::button(
						ui,
						icons::Icon::More,
						28.0,
						&crate::i18n::translate("server-roles-list-role-actions"),
					);
					let mut picked = None;
					egui::Popup::menu(&button)
						.frame(design::menu_frame(ui))
						.show(|ui| {
							design::menu_ui(ui);
							role_menu_end(ui, state, guild, role, &mut picked);
						});
					if let Some(RoleMenu::Delete) = picked {
						self.delete = Some(role);
					}
				}
				if state.server_admin.pending {
					ui.spinner();
				}
				let title = crate::i18n::translate(if editable {
					"server-roles-list-edit-role-2"
				} else {
					"server-roles-list-view-role"
				});
				ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
					ui.add(
						egui::Label::new(
							design::semibold(ui, format!("{title} — {}", draft.name), 16.0)
								.color(colors.text_strong),
						)
						.truncate(),
					);
				});
			},
		);
		ui.add_space(14.0);
		let mut tabs = Vec::new();
		if role != guild {
			tabs.push((
				Tab::Display,
				crate::i18n::translate("server-roles-editor-display"),
			));
		}
		tabs.push((
			Tab::Permissions,
			crate::i18n::translate("server-roles-editor-permissions"),
		));
		if role != guild && state.can_open_member_settings(guild) {
			let count = draft
				.member_count
				.map_or_else(|| "?".into(), |count| count.to_string());
			tabs.push((
				Tab::Members,
				crate::i18n::translate_args(
					"server-roles-manage-members-count",
					&[("count", &count)],
				),
			));
		}
		if !tabs.iter().any(|(tab, _)| *tab == self.tab) {
			self.tab = tabs[0].0;
		}
		tab_bar(ui, &mut self.tab, &tabs);
		ui.add_space(20.0);
		self.failure(ui, state, guild, commands);
		if !editable {
			design::notice(
				ui,
				design::Level::Info,
				"server-roles-editor-this-role-is-above-your-highest-role-and-is-read",
			);
			ui.add_space(16.0);
		} else if self.draft.as_ref().is_some_and(|draft| draft.managed) && self.tab == Tab::Members
		{
			design::notice(
				ui,
				design::Level::Info,
				"server-roles-editor-this-role-is-managed-by-an-integration",
			);
			ui.add_space(16.0);
		}
		let editable = editable && !state.server_admin.pending && !state.server_admin.needs_refresh;
		match self.tab {
			Tab::Members => self.members(ui, state, guild, role, avatars, commands),
			Tab::Display => {
				ui.add_enabled_ui(editable, |ui| self.display(ui, state, guild, avatars));
			}
			Tab::Permissions => {
				if let Some(draft) = &mut self.draft {
					crate::role_permissions::show(
						ui,
						state,
						guild,
						draft,
						&mut self.permission_search,
						editable,
					);
				}
			}
		}
	}
	fn display(&mut self, ui: &mut egui::Ui, state: &State, guild: Id, avatars: &mut Avatars) {
		let Some(draft) = &mut self.draft else {
			return;
		};
		let colors = design::palette(ui);
		let label = field_title(ui, "server-roles-display-role-name", true);
		design::input(
			ui,
			egui::TextEdit::singleline(&mut draft.name).char_limit(100),
		)
		.labelled_by(label.id);
		design::divider(ui);
		field_title(ui, "server-roles-role-style", false);
		let enhanced = state.can_use_enhanced_role_colors(guild);
		role_styles(ui, state, avatars, &mut draft.colors, enhanced);
		if !enhanced {
			ui.add_space(4.0);
			if boost_callout(ui, state.can_manage_guild(guild)) {
				self.boosts = true;
			}
		}
		ui.add_space(20.0);
		field_title(ui, "server-roles-role-color", true);
		ui.add(
			egui::Label::new(
				RichText::new(crate::i18n::translate(
					"server-roles-display-members-use-the-color-of-their-highest-role-on-the",
				))
				.size(13.0)
				.color(colors.muted),
			)
			.wrap(),
		);
		let holographic = draft.colors.tertiary.is_some();
		ui.add_enabled_ui(
			!holographic && (enhanced || draft.colors.secondary.is_none()),
			|ui| {
				color_choice(ui, "primary", &mut draft.colors.primary, true);
				if !holographic && let Some(secondary) = &mut draft.colors.secondary {
					ui.add_space(8.0);
					ui.label(
						RichText::new(crate::i18n::translate(
							"server-roles-display-second-gradient-color",
						))
						.size(13.0)
						.color(colors.muted),
					);
					color_choice(ui, "secondary", secondary, false);
				}
			},
		);
		ui.add_space(20.0);
		let icons_allowed = state.can_edit_role_icon(guild, draft.id);
		ui.horizontal(|ui| {
			ui.spacing_mut().item_spacing.x = 6.0;
			field_title(ui, "server-roles-role-icon", false);
			if !icons_allowed {
				egui::Frame::new()
					.fill(colors.raised)
					.stroke(Stroke::new(1.0, colors.border))
					.corner_radius(9)
					.inner_margin(egui::Margin::symmetric(7, 1))
					.show(ui, |ui| {
						ui.label(
							design::medium(
								ui,
								crate::i18n::translate("server-roles-display-level-2"),
								11.5,
							)
							.color(colors.text_strong),
						);
					});
			}
		});
		ui.add(
			egui::Label::new(
				RichText::new(crate::i18n::translate(
					"server-roles-display-upload-an-image-under-256-kib-or-choose-a-unicode",
				))
				.size(13.0)
				.color(colors.muted),
			)
			.wrap(),
		);
		ui.add_space(4.0);
		ui.add_enabled_ui(icons_allowed, |ui| {
			ui.horizontal(|ui| {
				ui.spacing_mut().item_spacing.x = 16.0;
				let (rect, _) = ui.allocate_exact_size(vec2(72.0, 72.0), Sense::hover());
				ui.painter().rect_filled(rect, 8, colors.base);
				let drawn = role_icon(
					ui,
					avatars,
					draft,
					&self.icon,
					self.icon_texture.as_ref(),
					Rect::from_center_size(rect.center(), vec2(40.0, 40.0)),
					state.demo,
				);
				if !drawn {
					icons::paint(
						ui.painter(),
						icons::Icon::Image,
						Rect::from_center_size(rect.center(), vec2(24.0, 24.0)),
						colors.muted,
					);
				}
				if ui
					.add_enabled_ui(!self.icon_pending, |ui| {
						design::button(
							ui,
							if self.icon_pending {
								"server-roles-display-preparing"
							} else {
								"server-roles-display-choose-image"
							},
							design::ButtonKind::Primary,
						)
					})
					.inner
					.clicked()
				{
					self.icon_pending = true;
					self.icon_requested = true;
				}
				let before = draft.unicode_emoji.clone();
				self.emoji_picker
					.unicode_button(ui, &mut draft.unicode_emoji);
				let picked = before != draft.unicode_emoji;
				let removable = draft.icon.is_some()
					|| draft.unicode_emoji.is_some()
					|| !matches!(self.icon, Patch::Absent | Patch::Null);
				let removed = removable
					&& design::text_action(ui, "server-roles-display-remove-icon").clicked();
				if picked || removed {
					draft.icon = None;
					if removed {
						draft.unicode_emoji = None;
					}
					self.icon = Patch::Null;
					self.icon_texture = None;
					self.icon_pending = false;
					self.icon_requested = false;
				}
			});
		});
		ui.add_space(20.0);
		// The name on Discord's four appearances, whatever theme this window uses.
		let width = ui.available_width();
		let (sheet, _) = ui.allocate_exact_size(vec2(width, PREVIEW_ROW * 4.0), Sense::hover());
		for (at, background) in PREVIEW_BACKGROUNDS.into_iter().enumerate() {
			let rect = Rect::from_min_size(
				sheet.min + vec2(0.0, PREVIEW_ROW * at as f32),
				vec2(width, PREVIEW_ROW),
			);
			let corner = |on: bool| if on { 8 } else { 0 };
			ui.painter().rect_filled(
				rect,
				egui::CornerRadius {
					nw: corner(at == 0),
					ne: corner(at == 0),
					sw: corner(at == 3),
					se: corner(at == 3),
				},
				background,
			);
			let ink = if at == 3 {
				Color32::from_rgb(46, 51, 56)
			} else {
				Color32::from_rgb(223, 224, 226)
			};
			let name_right =
				message_preview(ui, state, avatars, draft.colors, rect, background, ink);
			let icon = Rect::from_center_size(
				pos2(name_right + 14.0, rect.center().y - 11.0),
				vec2(18.0, 18.0),
			);
			let drawn = role_icon(
				ui,
				avatars,
				draft,
				&self.icon,
				self.icon_texture.as_ref(),
				icon,
				state.demo,
			);
			ui.painter().text(
				pos2(
					name_right + if drawn { 30.0 } else { 8.0 },
					rect.center().y - 10.0,
				),
				egui::Align2::LEFT_CENTER,
				crate::local_time::clock(crate::local_time::now()),
				FontId::proportional(12.0),
				ink.gamma_multiply(0.7),
			);
		}
		design::divider(ui);
		design::switch(
			ui,
			"server-roles-display-display-role-members-separately-from-online-members",
			None,
			&mut draft.hoist,
		);
		design::card_divider(ui);
		design::switch(
			ui,
			"server-roles-display-allow-anyone-to-mention-this-role",
			Some(
				"server-roles-display-members-with-permission-to-mention-all-roles-can-always-mention",
			),
			&mut draft.mentionable,
		);
	}
	pub fn save_bar(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		let (save, reset) = design::save_bar(
			ui,
			self.submitted
				.then_some("server-roles-save-bar-saving-role"),
			!state.server_admin.pending && !state.server_admin.needs_refresh && !self.icon_pending,
			!state.server_admin.pending,
		);
		if reset {
			self.draft.clone_from(&self.baseline);
			self.icon = Patch::Absent;
			self.icon_texture = None;
			self.icon_pending = false;
			self.icon_requested = false;
			self.error = None;
		}
		if save && let (Some(before), Some(draft)) = (&self.baseline, &self.draft) {
			let mut edit = Edit::between(before, draft);
			if !matches!(self.icon, Patch::Absent) {
				edit.icon = self.icon.clone();
			}
			self.submitted =
				Self::dispatch(state, guild, Action::Edit { id: draft.id, edit }, commands);
			if !self.submitted {
				self.error = Some("server-roles-error-save");
			}
		}
	}
	fn members(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		role: Id,
		avatars: &mut Avatars,
		commands: &mut Vec<Command>,
	) {
		let filter = (!self.adding_members).then_some(role);
		let mut load = (!self.members_requested || state.server_admin.member_role_filter != filter)
			&& state.server_admin.error.is_none()
			&& self.error.is_none();
		let colors = design::palette(ui);
		let width = ui.available_width();
		ui.allocate_ui_with_layout(
			vec2(width, design::SELECT_HEIGHT),
			egui::Layout::right_to_left(egui::Align::Center),
			|ui| {
				ui.spacing_mut().item_spacing.x = 12.0;
				let (label, kind) = if self.adding_members {
					(
						"server-roles-members-back-to-role-members",
						design::ButtonKind::Outline,
					)
				} else {
					(
						"server-roles-members-add-members",
						design::ButtonKind::Primary,
					)
				};
				if ui
					.add_enabled_ui(!state.server_admin.pending, |ui| {
						design::button(ui, label, kind)
					})
					.inner
					.clicked()
				{
					self.adding_members = !self.adding_members;
					self.member_query.after = None;
					load = true;
				}
				let width = ui.available_width();
				if design::search_input(
					ui,
					&mut self.member_query.search,
					"server-roles-members-search-members",
					width,
				)
				.changed()
				{
					self.member_query.after = None;
					self.member_search_changed = Some(ui.input(|input| input.time));
				}
			},
		);
		ui.add_space(12.0);
		if !state.server_admin.pending
			&& self
				.member_search_changed
				.is_some_and(|at| ui.input(|input| input.time) - at > 0.3)
		{
			self.member_search_changed = None;
			load = true;
		}
		if self.member_search_changed.is_some() {
			ui.ctx()
				.request_repaint_after(std::time::Duration::from_millis(300));
		}
		if load && !state.server_admin.pending {
			self.members_requested = true;
			if Self::dispatch(
				state,
				guild,
				Action::Members {
					role: (!self.adding_members).then_some(role),
					query: self.member_query.clone(),
				},
				commands,
			) {
				self.error = None;
			} else {
				self.error = Some("server-roles-error-members");
			}
		}
		let mut action = None;
		// A change to one member keeps the list in place; only a new list replaces it.
		if (!state.server_admin.pending || state.server_admin.saving)
			&& state.server_admin.member_role_filter == filter
			&& let Some(members) = &state.server_admin.members
		{
			ui.spacing_mut().item_spacing.y = 0.0;
			let mut shown = 0;
			for member in &members.items {
				let assigned = member.roles.contains(&role);
				if !self.adding_members && !assigned {
					continue;
				}
				shown += 1;
				let (rect, _) = ui.allocate_exact_size(vec2(width, MEMBER_ROW), Sense::hover());
				if !ui.is_rect_visible(rect) {
					continue;
				}
				ui.painter().hline(
					rect.x_range(),
					rect.bottom(),
					Stroke::new(1.0, colors.border),
				);
				let can = state.can_edit_member_role(guild, member.user.id, role)
					&& !state.server_admin.pending
					&& !state.server_admin.needs_refresh;
				let mut row = ui.new_child(
					egui::UiBuilder::new()
						.id_salt(("role-member", member.user.id))
						.max_rect(rect)
						.layout(egui::Layout::right_to_left(egui::Align::Center)),
				);
				row.add_enabled_ui(can, |ui| {
					let (label, kind) = if assigned {
						("server-roles-members-remove", design::ButtonKind::Neutral)
					} else {
						("server-roles-members-add", design::ButtonKind::Outline)
					};
					if design::button(ui, label, kind).clicked() {
						action = Some(server_admin::Action::SetRole {
							user: member.user.id,
							role,
							assigned: !assigned,
						});
					}
				});
				row.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
					avatars.show(ui, &member.user, 32.0, state.demo);
					ui.spacing_mut().item_spacing.x = 6.0;
					ui.add(
						egui::Label::new(
							design::medium(
								ui,
								member.nick.as_deref().unwrap_or(&member.user.name),
								14.5,
							)
							.color(colors.text_strong),
						)
						.truncate(),
					);
					if let Some(username) = &member.user.username {
						ui.add(
							egui::Label::new(
								RichText::new(&**username).size(13.0).color(colors.muted),
							)
							.truncate(),
						);
					}
				});
			}
			ui.spacing_mut().item_spacing.y = 8.0;
			if shown == 0 {
				design::empty_state(
					ui,
					icons::Icon::People,
					if self.member_query.search.trim().is_empty() {
						"server-roles-members-none"
					} else {
						"server-admin-members-no-members-match-this-search"
					},
					if self.adding_members || !self.member_query.search.trim().is_empty() {
						""
					} else {
						"server-roles-members-none-detail"
					},
				);
			}
			ui.add_space(12.0);
			ui.horizontal(|ui| {
				let ready = !state.server_admin.pending;
				if self.member_query.after.is_some()
					&& ui
						.add_enabled_ui(ready, |ui| {
							design::button(
								ui,
								"server-roles-members-first-page",
								design::ButtonKind::Outline,
							)
						})
						.inner
						.clicked()
				{
					self.member_query.after = None;
					self.members_requested = false;
				}
				if let Some(next) = members.next
					&& ui
						.add_enabled_ui(ready, |ui| {
							design::button(
								ui,
								"server-roles-members-next-page",
								design::ButtonKind::Outline,
							)
						})
						.inner
						.clicked()
				{
					self.member_query.after = Some(next);
					self.members_requested = false;
				}
			});
		} else if state.server_admin.pending {
			let label = crate::i18n::translate("server-roles-show-loading-roles");
			let row = crate::skeleton::Row {
				height: MEMBER_ROW,
				avatar: 32.0,
				square: false,
				lines: 1,
				inset: 0.0,
			};
			for index in 0..6 {
				crate::skeleton::custom(
					ui,
					if index == 0 { &label } else { "" },
					vec2(width, MEMBER_ROW - 8.0),
					|painter, rect, fill| {
						crate::skeleton::paint_row(painter, fill, rect, row, index);
					},
				);
			}
		}
		if let Some(action) = action
			&& let Some(command) = state.request_server_admin(guild, action)
		{
			commands.push(command);
		}
	}
	fn confirmations(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		if let Some(target) = self.switch_to {
			match dialog::Confirm::new(
				"discard-role-draft",
				"server-roles-discard-title",
				"server-roles-discard-message",
			)
			.danger()
			.confirm_label("channel-menu-discard-confirm")
			.cancel_label("channel-menu-discard-keep")
			.enabled(!state.server_admin.saving)
			.show(ctx)
			{
				Some(dialog::Choice::Confirmed) => {
					self.switch_to = None;
					self.select(target, guild);
				}
				Some(dialog::Choice::Cancelled) => self.switch_to = None,
				None => {}
			}
		}
		if let Some(role) = self.delete {
			let name = state
				.server_admin
				.roles
				.as_ref()
				.and_then(|catalog| catalog.items.iter().find(|known| known.id == role))
				.map_or_else(
					|| crate::i18n::translate("server-roles-delete-this-role"),
					|role| role.name.clone(),
				);
			let mut confirm = dialog::Confirm::new(
				"delete-server-role",
				"server-roles-delete-title",
				crate::i18n::translate_args("server-roles-delete-message", &[("name", &name)]),
			)
			.danger()
			.confirm_label("server-roles-list-delete-role")
			.enabled(
				!state.server_admin.pending
					&& !state.server_admin.needs_refresh
					&& state.can_delete_guild_role(guild, role),
			);
			if let Some(error) = state.server_admin.error {
				confirm = confirm.note(dialog::Level::Error, error);
			}
			let choice = confirm.show(ctx);
			if choice == Some(dialog::Choice::Cancelled) && !state.server_admin.saving {
				self.delete = None;
			}
			if choice == Some(dialog::Choice::Confirmed) {
				self.deleting = Self::dispatch(state, guild, Action::Delete(role), commands);
			}
		}
	}
}
/// Heights of a role row, a role member's row and one message preview.
const ROLE_ROW: f32 = 58.0;
const MEMBER_ROW: f32 = 52.0;
const PREVIEW_ROW: f32 = 68.0;
/// Side of a row's square buttons.
const BOXED_ICON: f32 = 36.0;
/// How far a hovered row reaches past the table, where its drag handle sits.
const GUTTER: f32 = 20.0;
/// Share of the table the role name takes, and the width of the count beside it.
const NAME_SHARE: f32 = 0.5;
const COUNT_COLUMN: f32 = 76.0;
/// Widths of the role column beside the editor, and of the editor at most.
const ROLE_COLUMN: f32 = 200.0;
const EDITOR: f32 = 600.0;
const HOLOGRAPHIC: Colors = Colors {
	primary: 11127295,
	secondary: Some(16759788),
	tertiary: Some(16761760),
};
/// Message backgrounds of Discord's ash, dark, onyx and light appearances.
const PREVIEW_BACKGROUNDS: [Color32; 4] = [
	Color32::from_rgb(50, 51, 57),
	Color32::from_rgb(26, 26, 30),
	Color32::BLACK,
	Color32::from_rgb(251, 251, 251),
];

#[derive(Clone, Copy)]
enum RoleMenu {
	Edit,
	Members,
	Move(i32),
	Delete,
}
/// Copy Role ID and Delete Role, which close every role menu.
fn role_menu_end(
	ui: &mut egui::Ui,
	state: &State,
	guild: Id,
	role: Id,
	picked: &mut Option<RoleMenu>,
) {
	if ui
		.add(design::menu_btn(
			ui,
			&crate::i18n::translate("server-roles-list-copy-role-id"),
		))
		.clicked()
	{
		ui.ctx().copy_text(role.to_string());
		ui.close();
	}
	if state.can_delete_guild_role(guild, role) {
		ui.separator();
		let label = crate::i18n::translate("server-roles-list-delete-role");
		let text = design::menu_text(ui, &label, design::palette(ui).danger);
		if ui.add(design::menu_btn_rich(ui, text)).clicked() {
			*picked = Some(RoleMenu::Delete);
			ui.close();
		}
	}
}
fn rgb(color: u32) -> Color32 {
	if color == 0 {
		Color32::from_rgb(153, 170, 181)
	} else {
		Color32::from_rgb((color >> 16) as u8, (color >> 8) as u8, color as u8)
	}
}
fn truncated(
	ui: &egui::Ui,
	text: &str,
	font: FontId,
	color: Color32,
	width: f32,
) -> std::sync::Arc<egui::Galley> {
	let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, width.max(0.0));
	job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
	ui.painter().layout_job(job)
}
/// Keeps the list moving while a role is held at its top or bottom edge.
fn edge_scroll(ui: &egui::Ui, pointer: egui::Pos2) {
	const EDGE: f32 = 40.0;
	let clip = ui.clip_rect();
	let delta = if pointer.y < clip.top() + EDGE {
		10.0
	} else if pointer.y > clip.bottom() - EDGE {
		-10.0
	} else {
		return;
	};
	ui.scroll_with_delta_animation(vec2(0.0, delta), egui::style::ScrollAnimation::none());
	ui.ctx()
		.request_repaint_after(std::time::Duration::from_millis(16));
}
/// The coloured shield, the name and a lock on roles you cannot change.
fn paint_role(ui: &egui::Ui, painter: &egui::Painter, role: &Role, rect: Rect, locked: bool) {
	let colors = design::palette(ui);
	let shield = Rect::from_center_size(rect.left_center() + vec2(12.0, 0.0), vec2(24.0, 24.0));
	icons::paint(
		painter,
		icons::Icon::Shield,
		shield,
		rgb(role.colors.primary),
	);
	icons::paint(
		painter,
		icons::Icon::User,
		Rect::from_center_size(shield.center() - vec2(0.0, 0.5), vec2(11.0, 11.0)),
		design::window_palette(ui).chat.to_opaque(),
	);
	let left = rect.left() + 36.0;
	let room = rect.right() - left - if locked { 24.0 } else { 0.0 };
	let name = truncated(
		ui,
		&role.name,
		FontId::new(15.5, design::medium_family(ui.ctx())),
		colors.text_strong,
		room,
	);
	let end = left + name.size().x;
	painter.galley(
		pos2(left, rect.center().y - name.size().y / 2.0),
		name,
		colors.text_strong,
	);
	if locked {
		icons::paint(
			painter,
			icons::Icon::Lock,
			Rect::from_center_size(pos2(end + 14.0, rect.center().y - 1.0), vec2(15.0, 15.0)),
			colors.muted,
		);
	}
}
/// "Roles – 6" and "Members" over the rows; `None` leaves the count out while it loads.
fn table_heading(ui: &mut egui::Ui, width: f32, count: Option<usize>) {
	let colors = design::palette(ui);
	let (rect, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
	let roles = crate::i18n::translate("server-settings-page-roles");
	let font = FontId::new(14.0, design::semibold_family(ui.ctx()));
	ui.painter().text(
		rect.left_center(),
		egui::Align2::LEFT_CENTER,
		count.map_or_else(|| roles.clone(), |count| format!("{roles} – {count}")),
		font.clone(),
		colors.text_strong,
	);
	ui.painter().text(
		pos2(
			rect.left() + width * NAME_SHARE + COUNT_COLUMN,
			rect.center().y,
		),
		egui::Align2::RIGHT_CENTER,
		crate::i18n::translate("server-settings-page-members"),
		font,
		colors.text_strong,
	);
	ui.painter().hline(
		rect.x_range(),
		rect.bottom(),
		Stroke::new(1.0, colors.border),
	);
}
/// The role table while roles load, under its real headings.
fn pending_roles(ui: &mut egui::Ui, width: f32) {
	use crate::skeleton::{bar, circle, control, custom, visible_count, width_factor};
	let label = crate::i18n::translate("server-roles-show-loading-roles");
	table_heading(ui, width, None);
	ui.spacing_mut().item_spacing.y = 0.0;
	for index in 0..visible_count(ui, ROLE_ROW, 12) {
		let label = if index == 0 { &*label } else { "" };
		custom(ui, label, vec2(width, ROLE_ROW), |painter, rect, fill| {
			let middle = rect.center().y;
			let split = width * NAME_SHARE;
			circle(painter, fill, pos2(rect.left() + 12.0, middle), 10.0);
			bar(
				painter,
				fill,
				pos2(rect.left() + 36.0, middle - 6.0),
				vec2(((split - 60.0) * 0.5 * width_factor(index)).max(48.0), 12.0),
			);
			bar(
				painter,
				fill,
				pos2(rect.left() + split + COUNT_COLUMN - 36.0, middle - 6.0),
				vec2(36.0, 12.0),
			);
			for offset in [0.0, BOXED_ICON + 8.0] {
				control(
					painter,
					fill,
					Rect::from_center_size(
						rect.right_center() - vec2(BOXED_ICON * 0.5 + offset, 0.0),
						vec2(BOXED_ICON, BOXED_ICON),
					),
					8.0,
				);
			}
		});
	}
}
fn boxed_icon(
	ui: &egui::Ui,
	rect: Rect,
	id: egui::Id,
	icon: icons::Icon,
	label: &str,
) -> egui::Response {
	let label = crate::i18n::translate(label);
	let colors = design::palette(ui);
	let response = ui.interact(rect, id, Sense::click());
	let hot = response.hovered() || response.has_focus();
	ui.painter().rect(
		rect,
		8,
		if hot { colors.selected } else { colors.raised },
		Stroke::new(1.0, colors.border),
		egui::StrokeKind::Inside,
	);
	icons::paint(
		ui.painter(),
		icon,
		rect.shrink(9.0),
		if hot { colors.text_strong } else { colors.text },
	);
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
	response.on_hover_text(label)
}
/// The editor's tabs on one rule, the open one in the accent colour.
fn tab_bar(ui: &mut egui::Ui, tab: &mut Tab, tabs: &[(Tab, String)]) {
	let colors = design::palette(ui);
	let font = FontId::new(14.5, design::medium_family(ui.ctx()));
	let galleys: Vec<_> = tabs
		.iter()
		.map(|(_, label)| {
			ui.painter()
				.layout_no_wrap(label.clone(), font.clone(), Color32::PLACEHOLDER)
		})
		.collect();
	let used: f32 = galleys.iter().map(|galley| galley.size().x).sum();
	let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
	let gaps = (tabs.len().max(2) - 1) as f32;
	let gap = ((bar.width() - used) / gaps).clamp(12.0, 56.0);
	ui.painter()
		.hline(bar.x_range(), bar.bottom(), Stroke::new(1.0, colors.border));
	let mut left = bar.left();
	for ((value, label), galley) in tabs.iter().zip(galleys) {
		let rect = Rect::from_min_size(pos2(left, bar.top()), vec2(galley.size().x, bar.height()));
		let response = ui.interact(
			rect.expand2(vec2(6.0, 0.0)),
			ui.scope_id().with(("role-tab", *value as u8)),
			Sense::click(),
		);
		let active = *tab == *value;
		response.widget_info(|| {
			egui::WidgetInfo::selected(egui::Role::RadioButton, true, active, label)
		});
		let hot = response.hovered() || response.has_focus();
		let color = if active {
			colors.accent
		} else if hot {
			colors.text_strong
		} else {
			colors.muted
		};
		ui.painter().galley_with_override_text_color(
			pos2(rect.left(), rect.center().y - 4.0 - galley.size().y / 2.0),
			galley,
			color,
		);
		if active || hot {
			ui.painter().hline(
				rect.x_range(),
				rect.bottom(),
				Stroke::new(2.0, if active { color } else { colors.border }),
			);
		}
		if response.clicked() {
			*tab = *value;
		}
		left = rect.right() + gap;
	}
}
fn field_title(ui: &mut egui::Ui, label: &str, required: bool) -> egui::Response {
	let colors = design::palette(ui);
	ui.scope(|ui| {
		ui.horizontal(|ui| {
			ui.spacing_mut().item_spacing.x = 4.0;
			let label = ui.label(
				design::medium(ui, crate::i18n::translate(label), 15.0).color(colors.text_strong),
			);
			if required {
				ui.label(design::medium(ui, "*", 15.0).color(colors.danger));
			}
			label
		})
		.inner
	})
	.inner
}
/// Solid, Gradient and Holographic as sample messages; the last two need boosts.
fn role_styles(
	ui: &mut egui::Ui,
	state: &State,
	avatars: &mut Avatars,
	value: &mut Colors,
	enhanced: bool,
) {
	const LABEL: f32 = 28.0;
	let colors = design::palette(ui);
	let style = match value {
		Colors {
			tertiary: Some(_), ..
		} => 2,
		Colors {
			secondary: Some(_), ..
		} => 1,
		_ => 0,
	};
	let solid = Colors {
		primary: value.primary,
		..Colors::default()
	};
	let gradient = Colors {
		primary: if value.primary == 0 || style == 2 {
			design::DEFAULT_PRIMARY_RGB
		} else {
			value.primary
		},
		secondary: Some(value.secondary.filter(|_| style == 1).unwrap_or(0x9b59b6)),
		tertiary: None,
	};
	let gap = 12.0;
	let width = (ui.available_width() - gap * 2.0) / 3.0;
	let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 100.0), Sense::hover());
	for (at, (name, sample)) in [
		("server-roles-style-solid", solid),
		("server-roles-style-gradient", gradient),
		("server-roles-style-holographic", HOLOGRAPHIC),
	]
	.into_iter()
	.enumerate()
	{
		let name = crate::i18n::translate(name);
		let open = at == 0 || enhanced;
		let active = style == at;
		let rect = Rect::from_min_size(
			line.min + vec2(at as f32 * (width + gap), 0.0),
			vec2(width, line.height()),
		);
		let mut card = ui.new_child(
			egui::UiBuilder::new()
				.id_salt(("role-style", at))
				.max_rect(rect),
		);
		if !open {
			card.disable();
		}
		let response = card.interact(rect, card.scope_id().with("card"), Sense::click());
		response.widget_info(|| {
			egui::WidgetInfo::selected(egui::Role::RadioButton, open, active, &name)
		});
		card.painter().rect_filled(rect, 8, colors.base);
		let strip = rect.with_min_y(rect.bottom() - LABEL);
		card.painter().rect_filled(
			strip,
			egui::CornerRadius {
				sw: 8,
				se: 8,
				..egui::CornerRadius::ZERO
			},
			if active {
				colors.selected
			} else {
				colors.raised
			},
		);
		message_preview(
			&mut card,
			state,
			avatars,
			sample,
			rect.with_max_y(strip.top()),
			colors.base,
			colors.text,
		);
		card.painter().text(
			strip.center(),
			egui::Align2::CENTER_CENTER,
			&name,
			FontId::new(13.0, design::medium_family(card.ctx())),
			if active {
				colors.text_strong
			} else {
				colors.text
			},
		);
		let hot = open && (response.hovered() || response.has_focus());
		card.painter().rect_stroke(
			rect,
			8,
			if active {
				Stroke::new(2.0, colors.accent)
			} else {
				Stroke::new(1.0, if hot { colors.muted } else { colors.border })
			},
			egui::StrokeKind::Inside,
		);
		if response.clicked() && !active {
			*value = sample;
		}
	}
}
/// "Unlock new role styles": returns whether Boost Perks was asked for.
fn boost_callout(ui: &mut egui::Ui, link: bool) -> bool {
	let colors = design::palette(ui);
	egui::Frame::new()
		.fill(colors.raised)
		.stroke(Stroke::new(1.0, colors.border))
		.corner_radius(8)
		.inner_margin(egui::Margin::symmetric(14, 10))
		.show(ui, |ui| {
			ui.set_width(ui.available_width());
			ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
				let clicked = link
					&& design::button(
						ui,
						"server-roles-display-unlock-boosting",
						design::ButtonKind::Primary,
					)
					.clicked();
				ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
					ui.spacing_mut().item_spacing.y = 2.0;
					ui.add(
						egui::Label::new(
							design::medium(
								ui,
								crate::i18n::translate("server-roles-display-magical"),
								14.0,
							)
							.color(colors.text_strong),
						)
						.wrap(),
					);
					ui.add(
						egui::Label::new(
							RichText::new(crate::i18n::translate(
								"server-roles-display-magical-detail",
							))
							.size(12.5)
							.color(colors.text),
						)
						.wrap(),
					);
				});
				clicked
			})
			.inner
		})
		.inner
}
/// Default and custom colour as two large swatches, then Discord's fixed palette.
fn color_choice(ui: &mut egui::Ui, id: &str, value: &mut u32, default: bool) {
	const PALETTE: [u32; 20] = [
		0x1abc9c, 0x2ecc71, 0x3498db, 0x9b59b6, 0xe91e63, 0xf1c40f, 0xe67e22, 0xe74c3c, 0x95a5a6,
		0x607d8b, 0x11806a, 0x1f8b4c, 0x206694, 0x71368a, 0xad1457, 0xc27c0e, 0xa84300, 0x992d22,
		0x979c9f, 0x546e7a,
	];
	const BIG: egui::Vec2 = vec2(66.0, 50.0);
	const DOT: f32 = 20.0;
	const COLUMNS: usize = 10;
	let enabled = ui.is_enabled();
	let shade = |color: Color32| {
		if enabled {
			color
		} else {
			color.gamma_multiply(0.5)
		}
	};
	let swatch = |ui: &mut egui::Ui, size: egui::Vec2, color: Color32, radius: u8, label: &str| {
		let (rect, response) = ui.allocate_exact_size(size, Sense::click());
		response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
		ui.painter().rect_filled(rect, radius, shade(color));
		if response.hovered() || response.has_focus() {
			ui.painter().rect_stroke(
				rect.expand(2.0),
				radius + 2,
				Stroke::new(1.5, design::palette(ui).text),
				egui::StrokeKind::Inside,
			);
		}
		(rect, response)
	};
	let ink = |color: Color32| {
		if design::contrast(Color32::WHITE, color) >= 2.0 {
			Color32::WHITE
		} else {
			Color32::BLACK
		}
	};
	ui.horizontal_top(|ui| {
		ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
		if default {
			let label = crate::i18n::translate("server-roles-display-default-role-color");
			let grey = rgb(0);
			let (rect, response) = swatch(ui, BIG, grey, 8, &label);
			if *value == 0 {
				icons::paint(
					ui.painter(),
					icons::Icon::Check,
					rect.shrink(16.0),
					ink(grey),
				);
			}
			if response.on_hover_text(label).clicked() {
				*value = 0;
			}
		}
		let custom = !PALETTE.contains(value) && (*value != 0 || !default);
		let label = crate::i18n::translate("server-roles-display-custom-role-color");
		let shown = if *value == 0 && default {
			design::palette(ui).raised
		} else {
			rgb((*value).max(1))
		};
		let (rect, response) = swatch(ui, BIG, shown, 8, &label);
		if *value == 0 && default {
			ui.painter().rect_stroke(
				rect,
				8,
				Stroke::new(1.0, design::palette(ui).border),
				egui::StrokeKind::Inside,
			);
		}
		icons::paint(
			ui.painter(),
			icons::Icon::Pencil,
			Rect::from_center_size(rect.right_top() + vec2(-12.0, 12.0), vec2(13.0, 13.0)),
			shade(ink(shown)),
		);
		if custom {
			icons::paint(
				ui.painter(),
				icons::Icon::Check,
				rect.shrink(16.0),
				ink(shown),
			);
		}
		let response = response.on_hover_text(label);
		egui::Popup::menu(&response)
			.id(ui.scope_id().with(("role-color", id)))
			.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
			.show(|ui| {
				ui.set_width(220.0);
				let mut color =
					Color32::from_rgb((*value >> 16) as u8, (*value >> 8) as u8, *value as u8);
				if egui::widgets::color_picker::color_picker_color32(
					ui,
					&mut color,
					egui::widgets::color_picker::Alpha::Opaque,
				) {
					*value = u32::from_be_bytes([0, color.r(), color.g(), color.b()]);
				}
				let mut bytes = [(*value >> 16) as u8, (*value >> 8) as u8, *value as u8];
				if design::hex_edit(ui, &mut bytes).changed() {
					*value = u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]);
				}
			});
		let room = ui.available_width();
		let gap = ((room - DOT * COLUMNS as f32) / (COLUMNS - 1) as f32).clamp(4.0, 12.0);
		ui.vertical(|ui| {
			ui.spacing_mut().item_spacing = vec2(gap, 10.0);
			for row in PALETTE.chunks(COLUMNS) {
				ui.horizontal(|ui| {
					for &color in row {
						let label = format!("#{color:06X}");
						let (rect, response) = swatch(ui, vec2(DOT, DOT), rgb(color), 6, &label);
						if *value == color {
							icons::paint(
								ui.painter(),
								icons::Icon::Check,
								rect.shrink(4.0),
								ink(rgb(color)),
							);
						}
						if response.on_hover_text(label).clicked() {
							*value = color;
						}
					}
				});
			}
		});
	});
}
/// Your avatar and a message under your name in `role`; returns where the name ends.
fn message_preview(
	ui: &mut egui::Ui,
	state: &State,
	avatars: &mut Avatars,
	role: Colors,
	rect: Rect,
	background: Color32,
	ink: Color32,
) -> f32 {
	let size = (rect.height() - 28.0).clamp(28.0, 40.0);
	let pad = if rect.width() < 240.0 { 12.0 } else { 16.0 };
	let mut left = rect.left() + pad;
	if let Some(user) = &state.user {
		let at = Rect::from_center_size(pos2(left + size / 2.0, rect.center().y), vec2(size, size));
		let mut corner = ui.new_child(
			egui::UiBuilder::new()
				.id_salt(rect.top() as i32)
				.max_rect(at),
		);
		avatars.show(&mut corner, user, size, state.demo);
		left = at.right() + if rect.width() < 240.0 { 10.0 } else { 16.0 };
	}
	let room = rect.right() - left - if rect.width() < 240.0 { 8.0 } else { 96.0 };
	let sample = crate::i18n::translate("server-roles-display-preview");
	let name = crate::role_names::galley(
		ui,
		state.user.as_ref().map_or(&*sample, |user| &user.name),
		FontId::new(15.0, design::medium_family(ui.ctx())),
		Some(role),
		background,
		ink,
		room,
	);
	let end = left + name.size().x;
	let middle = rect.center().y;
	ui.painter()
		.galley(pos2(left, middle - 1.0 - name.size().y), name, ink);
	let message = truncated(
		ui,
		&crate::i18n::translate("server-roles-display-sample-message"),
		FontId::proportional(14.5),
		ink,
		rect.right() - left - 8.0,
	);
	ui.painter().galley(pos2(left, middle + 2.0), message, ink);
	end
}
/// The drafted role icon, its emoji or the saved image; returns whether there is one.
fn role_icon(
	ui: &mut egui::Ui,
	avatars: &mut Avatars,
	role: &Role,
	edit: &Patch<String>,
	texture: Option<&egui::TextureHandle>,
	rect: Rect,
	demo: bool,
) -> bool {
	if let Some(texture) = texture {
		egui::Image::from_texture(texture).paint_at(ui, rect);
	} else if let Some(emoji) = &role.unicode_emoji {
		if let Some(image) = crate::emoji::image(ui.ctx(), emoji, rect.width()) {
			image.paint_at(ui, rect);
		}
	} else if let Some(hash) = role.icon.as_ref().filter(|_| !matches!(edit, Patch::Null)) {
		let mut place = ui.new_child(
			egui::UiBuilder::new()
				.id_salt(("role-icon", rect.top() as i32))
				.max_rect(rect),
		);
		avatars.show_icon(
			&mut place,
			Some(format!("role-icon-{}-{hash}", role.id)),
			rect.width(),
			demo,
			&crate::i18n::translate("server-roles-role-icon"),
		);
	} else {
		return false;
	}
	true
}

/// The @everyone entry above the role list: a raised card with a title, muted detail and a
/// chevron, clickable as one button.
fn default_permissions_card(ui: &mut egui::Ui, width: f32) -> egui::Response {
	let text = crate::i18n::translate(
		"server-roles-list-default-permissions-everyone-applies-to-all-server-members",
	);
	let (title, detail) = text
		.split_once('\n')
		.map_or((text.trim(), ""), |(title, detail)| {
			(title.trim(), detail.trim())
		});
	let p = design::palette(ui);
	let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 68.0), egui::Sense::click());
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &text));
	let hot = response.hovered() || response.has_focus();
	let painter = ui.painter();
	painter.rect(
		rect,
		8,
		if hot { p.hover } else { p.raised },
		egui::Stroke::new(1.0, if hot { p.accent } else { p.border }),
		egui::StrokeKind::Inside,
	);
	let icon = egui::Rect::from_center_size(
		rect.left_center() + egui::vec2(32.0, 0.0),
		egui::Vec2::splat(20.0),
	);
	icons::paint(painter, icons::Icon::People, icon, p.muted);
	let text_width = (width - 112.0).max(40.0);
	let title = painter.layout(
		title.to_owned(),
		egui::FontId::new(15.0, design::medium_family(ui.ctx())),
		p.text_strong,
		text_width,
	);
	let detail = painter.layout(
		detail.to_owned(),
		egui::FontId::proportional(13.0),
		p.muted,
		text_width,
	);
	let top = rect.center().y - (title.size().y + 2.0 + detail.size().y) / 2.0;
	let left = rect.left() + 60.0;
	let title_height = title.size().y;
	painter.galley(egui::pos2(left, top), title, p.text_strong);
	painter.galley(egui::pos2(left, top + title_height + 2.0), detail, p.muted);
	let chevron = egui::Rect::from_center_size(
		rect.right_center() - egui::vec2(28.0, 0.0),
		egui::Vec2::splat(16.0),
	);
	icons::paint(painter, icons::Icon::ChevronRight, chevron, p.muted);
	response
}

#[cfg(test)]
mod tests {
	use super::*;
	use model::permissions as p;
	fn fixture() -> State {
		let mut state = test_support::demo_state();
		state.auth = client_core::auth::AuthState::Authenticated;
		state.gateway_connected = true;
		let guild = state.guilds[0].id;
		let roles = vec![
			Role {
				id: Id(900),
				name: "Manager".into(),
				position: 3,
				permissions: p::MANAGE_ROLES | p::VIEW_CHANNEL,
				..Default::default()
			},
			Role {
				id: Id(901),
				name: "Member".into(),
				position: 1,
				permissions: 1 << 110,
				..Default::default()
			},
			Role {
				id: guild,
				name: "@everyone".into(),
				..Default::default()
			},
		];
		state.permissions.guilds.insert(
			guild,
			p::Guild {
				id: guild,
				owner: Some(Id(9999)),
				roles: Some(roles.iter().map(Role::permission_role).collect()),
				member: Some(p::Member {
					roles: vec![Id(900)],
					timeout_until: None,
				}),
			},
		);
		state.permissions.clear_cache();
		state.server_admin.guild = Some(guild);
		state.server_admin.roles = Some(model::server_roles::Catalog {
			guild,
			items: roles,
			features: vec![],
		});
		state
	}
	fn find_text(shape: &egui::Shape, target: &str) -> Option<egui::Pos2> {
		match shape {
			egui::Shape::Text(text) if text.galley.job.text == target => {
				Some(text.pos + text.galley.rect.size() / 2.0)
			}
			egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find_text(shape, target)),
			_ => None,
		}
	}
	fn frame(
		ctx: &egui::Context,
		editor: &mut RolesUi,
		state: &mut State,
		commands: &mut Vec<Command>,
		events: Vec<egui::Event>,
		save: bool,
		target: &str,
	) -> Option<egui::Pos2> {
		let guild = state.guilds[0].id;
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(850.0, 1600.0),
				)),
				events,
				..Default::default()
			},
			|ui| {
				ui.set_width(800.0);
				if save {
					editor.save_bar(ui, state, guild, commands);
				} else {
					editor.show(ui, state, guild, &mut Avatars::default(), commands);
				}
			},
		);
		let point = output
			.shapes
			.iter()
			.find_map(|shape| find_text(&shape.shape, target));
		output.drop_without_applying_deltas();
		point
	}
	fn click(point: egui::Pos2) -> Vec<egui::Event> {
		vec![
			egui::Event::PointerMoved(point),
			egui::Event::PointerButton {
				pos: point,
				button: egui::PointerButton::Primary,
				pressed: true,
				modifiers: Default::default(),
			},
			egui::Event::PointerButton {
				pos: point,
				button: egui::PointerButton::Primary,
				pressed: false,
				modifiers: Default::default(),
			},
		]
	}
	#[test]
	fn dragging_a_role_moves_it_below_your_own_highest_role_only() {
		let ctx = egui::Context::default();
		design::apply(&ctx);
		let mut state = fixture();
		let guild = state.guilds[0].id;
		let extra = Role {
			id: Id(902),
			name: "Helper".into(),
			position: 2,
			..Default::default()
		};
		let known = state.permissions.guilds.get_mut(&guild).unwrap();
		known.roles.as_mut().unwrap().push(extra.permission_role());
		state.permissions.clear_cache();
		let catalog = state.server_admin.roles.as_mut().unwrap();
		catalog.items.insert(1, extra);
		let mut editor = RolesUi::default();
		let mut commands = Vec::new();
		let mut step = |events: Vec<egui::Event>, target: &str, commands: &mut Vec<Command>| {
			frame(
				&ctx,
				&mut editor,
				&mut state,
				commands,
				events,
				false,
				target,
			)
		};
		step(Vec::new(), "Member", &mut commands);
		let from = step(Vec::new(), "Member", &mut commands).unwrap();
		let top = step(Vec::new(), "Manager", &mut commands).unwrap();
		let mut press = click(from);
		let release = press.pop().unwrap();
		step(press, "", &mut commands);
		// Aim above the caller's own role: the drop stops right under it.
		for y in [from.y - 30.0, top.y - 40.0] {
			let moved = egui::Event::PointerMoved(egui::pos2(from.x, y));
			step(vec![moved], "", &mut commands);
		}
		assert!(commands.is_empty(), "nothing is sent while dragging");
		let egui::Event::PointerButton {
			button, modifiers, ..
		} = release
		else {
			unreachable!()
		};
		let release = egui::Event::PointerButton {
			pos: egui::pos2(from.x, top.y - 40.0),
			button,
			pressed: false,
			modifiers,
		};
		step(vec![release], "", &mut commands);
		let [Command::ServerAdmin { action, .. }] = commands.as_slice() else {
			panic!("one move is sent");
		};
		assert!(matches!(
			**action,
			server_admin::Action::Roles(Action::Move {
				id: Id(901),
				position: 2
			})
		));
	}
	#[test]
	fn role_list_selection_saves_partial_edit_and_revocation_discards_draft() {
		let ctx = egui::Context::default();
		design::apply(&ctx);
		let mut state = fixture();
		let guild = state.guilds[0].id;
		let mut editor = RolesUi::default();
		let mut commands = vec![];
		let member = frame(
			&ctx,
			&mut editor,
			&mut state,
			&mut commands,
			vec![],
			false,
			"Member",
		)
		.unwrap();
		frame(
			&ctx,
			&mut editor,
			&mut state,
			&mut commands,
			click(member),
			false,
			"",
		);
		assert_eq!(editor.selected, Some(Id(901)));
		frame(
			&ctx,
			&mut editor,
			&mut state,
			&mut commands,
			vec![],
			false,
			"",
		);
		editor.draft.as_mut().unwrap().name = "Renamed".into();
		let save = frame(
			&ctx,
			&mut editor,
			&mut state,
			&mut commands,
			vec![],
			true,
			"Save Changes",
		)
		.unwrap();
		frame(
			&ctx,
			&mut editor,
			&mut state,
			&mut commands,
			click(save),
			true,
			"",
		);
		let Command::ServerAdmin { action, .. } = commands.pop().unwrap() else {
			panic!("expected role edit");
		};
		let server_admin::Action::Roles(Action::Edit { id, edit }) = *action else {
			panic!("expected role edit");
		};
		assert_eq!(id, Id(901));
		assert_eq!(edit.name.as_deref(), Some("Renamed"));
		assert_eq!(edit.permissions, None);
		assert_eq!(edit.permission_mask, 0);
		assert!(matches!(edit.icon, Patch::Absent));
		state.server_admin.pending = false;
		state.server_admin.error = Some("synthetic failed save");
		state.permissions.guilds.get_mut(&guild).unwrap().member = None;
		state.permissions.clear_cache();
		editor.sync(&state, guild);
		assert!(!editor.has_changes());
		assert_eq!(editor.draft.as_ref().unwrap().name, "Member");
		assert_eq!(editor.draft.as_ref().unwrap().permissions, 1 << 110);
	}
}
