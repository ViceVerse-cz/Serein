//! The Members page above a server's channels: search, filters, roles and moderation of
//! everyone in the server. Discord answers in chunks of 100; pages are cut from the loaded one.
use crate::{
	avatars::Avatars,
	design,
	i18n::{translate, translate_args, translate_count},
	icons::{self, Icon},
	moderation::Kind,
	user_menu,
};
use client_core::{Command, State};
use egui::{
	Align, Align2, Color32, CornerRadius, FontId, Layout, Rect, RichText, Sense, Stroke, pos2, vec2,
};
use model::{
	Id,
	server_admin::{Action, Cursor, MAX_ROLE_FILTERS, Member, PAGE_SIZE, Query, Role, Signal},
};
use std::collections::{BTreeSet, VecDeque};

const ROW: f32 = 54.0;
const HEADING: f32 = 44.0;
const PAD: f32 = 16.0;
const PAGE_SIZES: [usize; 4] = [10, 25, 50, 100];
/// Chunk starts remembered for going back, 100 members each.
const MAX_CHUNKS: usize = 10_000;
const DAY: u32 = 86_400;
const WINDOWS: [(u32, &str); 5] = [
	(3600, "server-members-within-hour"),
	(DAY, "server-members-within-day"),
	(7 * DAY, "server-members-within-week"),
	(14 * DAY, "server-members-within-two-weeks"),
	(90 * DAY, "server-members-within-three-months"),
];
const SORTS: [&str; 4] = [
	"server-admin-members-newest-members",
	"server-admin-members-oldest-members",
	"server-admin-members-newest-discord-accounts",
	"server-admin-members-oldest-discord-accounts",
];
const SOURCES: [(u8, &str); 8] = [
	(5, "server-admin-join-method-invite"),
	(6, "server-admin-join-method-vanity-url"),
	(3, "server-admin-join-method-discovery"),
	(1, "server-admin-join-method-bot"),
	(2, "server-admin-join-method-integration"),
	(4, "server-admin-join-method-student-hub"),
	(7, "server-admin-join-method-application"),
	(8, "server-admin-join-method-linked-lobby"),
];
const SIGNALS: [(Signal, &str); 4] = [
	(Signal::Timeout, "server-admin-signals-timed-out"),
	(
		Signal::UnusualDms,
		"server-admin-signals-unusual-dm-activity",
	),
	(
		Signal::UnusualAccount,
		"server-members-signal-unusual-account",
	),
	(
		Signal::QuarantinedName,
		"server-admin-signals-username-flagged",
	),
];

enum Dialog {
	Prune { days: u8, counted: Option<u8> },
	Ban { users: Vec<Id>, choice: usize },
	Kick { users: Vec<Id> },
}
#[derive(Default)]
pub(crate) struct MembersUi {
	scope: Option<(u64, Id)>,
	search: String,
	search_changed: Option<f64>,
	/// Filters and order; its cursor is taken from `chunks`.
	query: Query,
	per_page: Option<usize>,
	page: usize,
	/// Where each chunk after the first starts, as far as Discord has said.
	chunks: Vec<Cursor>,
	/// Members of the loaded chunk picked for a bulk action.
	selected: BTreeSet<Id>,
	dialog: Option<Dialog>,
	dialog_submitted: bool,
	/// Changes to several members, sent one after another and dropped at the first failure.
	queue: VecDeque<Action>,
	queued: usize,
	revision: u64,
}
/// What the page needs from the rest of the window.
pub(crate) struct Host<'a> {
	pub avatars: &'a mut Avatars,
	pub profile: &'a mut crate::profiles::ProfileSession,
	pub user_action: &'a mut Option<user_menu::Action>,
	pub hide_tags: bool,
	/// Server Settings shares the administration state and is open on top.
	pub covered: bool,
}
/// Whether a column is narrowed, and its menu, which returns whether the choice changed.
type Filter<'a> = (bool, &'a mut dyn FnMut(&mut egui::Ui) -> bool);
/// Which columns fit, and how wide they are.
struct Columns {
	name: f32,
	dates: f32,
	account: bool,
	method: f32,
	roles: f32,
	signals: f32,
}
const CHECK: f32 = 44.0;
const ACTIONS: f32 = 80.0;
impl Columns {
	fn new(width: f32) -> Self {
		let mut columns = Self {
			name: 0.0,
			dates: if width >= 1080.0 { 162.0 } else { 104.0 },
			account: width >= 640.0,
			method: if width >= 740.0 { 134.0 } else { 0.0 },
			roles: 0.0,
			signals: if width >= 900.0 { 124.0 } else { 0.0 },
		};
		let dates = columns.dates * if columns.account { 2.0 } else { 1.0 };
		let rest = width - CHECK - ACTIONS - dates - columns.method - columns.signals;
		if rest >= 320.0 {
			columns.name = (rest * 0.52).clamp(180.0, 340.0);
			columns.roles = rest - columns.name;
		} else {
			columns.name = rest.max(120.0);
		}
		columns
	}
}

impl MembersUi {
	fn per_page(&self) -> usize {
		self.per_page.unwrap_or(25)
	}
	fn chunk(&self) -> usize {
		self.page * self.per_page() / PAGE_SIZE
	}
	fn wanted(&self) -> Query {
		Query {
			after: self
				.chunk()
				.checked_sub(1)
				.and_then(|at| self.chunks.get(at).copied()),
			..self.query.clone()
		}
	}
	/// Back to the first page after the order, search or a filter changed.
	fn restart(&mut self) {
		self.page = 0;
		self.chunks.clear();
		self.selected.clear();
	}
	fn working(&self) -> bool {
		!self.queue.is_empty()
	}
	/// Keeps the loaded chunk in step with the page and sends the next queued change.
	fn sync(&mut self, ui: &egui::Ui, state: &mut State, guild: Id, commands: &mut Vec<Command>) {
		if self.scope != Some((state.generation, guild)) {
			*self = Self {
				scope: Some((state.generation, guild)),
				per_page: self.per_page,
				..Self::default()
			};
		}
		if let Some(at) = self.search_changed {
			if ui.input(|input| input.time) - at >= 0.3 {
				self.search_changed = None;
				if self.query.search != self.search.trim() {
					self.search.trim().clone_into(&mut self.query.search);
					self.restart();
				}
			} else {
				ui.ctx()
					.request_repaint_after(std::time::Duration::from_millis(100));
			}
		}
		let admin = &state.server_admin;
		if admin.pending {
			return;
		}
		if admin.error.is_some() || admin.needs_refresh {
			self.queue.clear();
			return;
		}
		while let Some(action) = self.queue.pop_front() {
			if let Some(command) = state.request_server_admin(guild, action) {
				commands.push(command);
				return;
			}
		}
		let wanted = self.wanted();
		let admin = &state.server_admin;
		let current = admin.guild == Some(guild)
			&& admin.member_role_filter.is_none()
			&& admin.query == wanted;
		match &admin.members {
			Some(members) if current => {
				if self.revision != admin.revision {
					self.revision = admin.revision;
					self.selected
						.retain(|id| members.items.iter().any(|row| row.user.id == *id));
				}
				let chunk = self.chunk();
				if chunk == self.chunks.len()
					&& chunk < MAX_CHUNKS
					&& let Some(next) = members.next
				{
					self.chunks.push(next);
				}
			}
			_ => {
				if let Some(command) =
					state.request_server_admin(guild, Action::LoadMembers(wanted))
				{
					self.selected.clear();
					commands.push(command);
				}
			}
		}
	}
	pub fn show(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		host: &mut Host<'_>,
		commands: &mut Vec<Command>,
	) {
		if !host.covered {
			self.sync(ui, state, guild, commands);
		}
		let area = ui.max_rect();
		egui::ScrollArea::vertical()
			.id_salt(("server-members", guild))
			.auto_shrink([false, false])
			.show(ui, |ui| {
				ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
				let width = ui.available_width();
				ui.add_space(16.0);
				egui::Frame::new()
					.inner_margin(egui::Margin::symmetric(16, 0))
					.show(ui, |ui| {
						ui.set_width(width - 32.0);
						self.failure(ui, state, guild, commands);
						self.table(ui, state, guild, host, commands);
						self.channel_list_switch(ui, state, guild, commands);
					});
				// Room to scroll the last rows out from under the selection bar.
				ui.add_space(if self.selected.is_empty() { 24.0 } else { 88.0 });
			});
		self.selection_bar(ui, area, state, guild);
		self.dialogs(ui.ctx(), state, guild, commands);
	}
	fn failure(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		let Some(error) = state.server_admin.error else {
			return;
		};
		design::notice(ui, design::Level::Error, error);
		ui.add_space(8.0);
		if ui
			.add_enabled_ui(!state.server_admin.pending, |ui| {
				design::button(ui, "server-admin-show-reload", design::ButtonKind::Outline)
			})
			.inner
			.clicked()
			&& let Some(command) =
				state.request_server_admin(guild, Action::LoadMembers(self.wanted()))
		{
			commands.push(command);
		}
		ui.add_space(16.0);
	}
	fn table(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		host: &mut Host<'_>,
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		let mut action = None;
		egui::Frame::new()
			.stroke(Stroke::new(1.0, colors.border))
			.corner_radius(8)
			.fill(design::mix(colors.chat, colors.raised, 0.35))
			.show(ui, |ui| {
				ui.set_width(ui.available_width());
				self.toolbar(ui, state, guild);
				let columns = Columns::new(ui.available_width());
				let members = state.server_admin.members.as_ref().filter(|_| {
					state.server_admin.guild == Some(guild)
						&& state.server_admin.member_role_filter.is_none()
						&& (!state.server_admin.pending
							|| state.server_admin.saving
							|| state.server_admin.query == self.wanted())
				});
				let roles = members.map_or(&[][..], |members| &members.roles);
				let start = self.page * self.per_page() % PAGE_SIZE;
				let shown: Vec<&Member> = members
					.into_iter()
					.flat_map(|members| &members.items)
					.skip(start)
					.take(self.per_page())
					.collect();
				self.headings(ui, guild, &columns, roles, &shown);
				if members.is_none() {
					if state.server_admin.error.is_none() {
						pending(ui, &columns);
					}
				} else if shown.is_empty() {
					design::empty_state(
						ui,
						Icon::Search,
						"server-admin-members-no-members-match-this-search",
						"",
					);
				}
				for member in &shown {
					self.row(ui, state, guild, &columns, member, roles, host, &mut action);
				}
				if let Some(members) = members {
					self.pager(ui, members.total, members.next.is_some());
				}
			});
		if let Some(action) = action
			&& let Some(command) = state.request_server_admin(guild, action)
		{
			commands.push(command);
		}
	}
	fn toolbar(&mut self, ui: &mut egui::Ui, state: &State, guild: Id) {
		let colors = design::palette(ui);
		let narrow = ui.available_width() < 560.0;
		let width = ui.available_width();
		let title = |ui: &mut egui::Ui| {
			ui.add(
				egui::Label::new(
					design::semibold(ui, translate("server-admin-members-recent-members"), 15.0)
						.color(colors.text_strong),
				)
				.truncate(),
			);
		};
		if narrow {
			ui.add_space(12.0);
			ui.horizontal(|ui| {
				ui.add_space(PAD - ui.spacing().item_spacing.x);
				title(ui);
			});
		}
		ui.allocate_ui_with_layout(
			vec2(width, 60.0),
			Layout::right_to_left(Align::Center),
			|ui| {
				ui.spacing_mut().item_spacing.x = 8.0;
				ui.add_space(PAD - 8.0);
				if state.can_prune_guild(guild)
					&& ui
						.add_enabled_ui(
							!state.server_admin.pending && !state.server_admin.needs_refresh,
							|ui| {
								tool_button(
									ui,
									None,
									"server-admin-members-prune",
									Some(colors.danger),
									None,
								)
							},
						)
						.inner
						.clicked()
				{
					self.dialog = Some(Dialog::Prune {
						days: 7,
						counted: None,
					});
				}
				let sort = tool_button(ui, Some(Icon::SortArrows), "search-pane-sort", None, None);
				popup(&sort).show(|ui| {
					design::menu_ui(ui);
					for (at, label) in SORTS.into_iter().enumerate() {
						let value = at as u8 + 1;
						if choice(ui, &translate(label), self.query.sort == value) {
							self.query.sort = value;
							self.restart();
						}
					}
				});
				if self.query.filtered()
					&& design::text_action(ui, "search-filters-show-clear-filters").clicked()
				{
					self.query = Query {
						search: std::mem::take(&mut self.query.search),
						sort: self.query.sort,
						..Query::default()
					};
					self.restart();
				}
				if state.server_admin.pending {
					ui.spinner();
				}
				let room = ui.available_width() - PAD - if narrow { 0.0 } else { 140.0 };
				let search = room.clamp(120.0, if narrow { f32::INFINITY } else { 260.0 });
				if design::search_input(
					ui,
					&mut self.search,
					"server-admin-members-search-by-username-or-id",
					search,
				)
				.changed()
				{
					self.search_changed = Some(ui.input(|input| input.time));
				}
				if !narrow {
					ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
						ui.add_space(PAD);
						title(ui);
					});
				}
			},
		);
		let rule = ui.cursor().top();
		ui.painter().hline(
			ui.max_rect().x_range(),
			rule,
			Stroke::new(1.0, colors.border),
		);
	}
	/// Column names; the funnel beside one narrows the whole list, not just this page.
	fn headings(
		&mut self,
		ui: &mut egui::Ui,
		guild: Id,
		columns: &Columns,
		roles: &[Role],
		shown: &[&Member],
	) {
		let colors = design::palette(ui);
		let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEADING), Sense::hover());
		ui.painter().hline(
			rect.x_range(),
			rect.bottom(),
			Stroke::new(1.0, colors.border),
		);
		let picked = shown
			.iter()
			.filter(|member| self.selected.contains(&member.user.id))
			.count();
		let every = !shown.is_empty() && picked == shown.len();
		if checkbox(
			ui,
			Rect::from_center_size(
				pos2(rect.left() + PAD + 9.0, rect.center().y),
				vec2(18.0, 18.0),
			),
			"members-select-page",
			&translate("server-members-select-page"),
			every,
			picked > 0,
		) {
			for member in shown {
				if every {
					self.selected.remove(&member.user.id);
				} else {
					self.selected.insert(member.user.id);
				}
			}
		}
		let mut left = rect.left() + CHECK;
		let mut changed = false;
		let mut heading =
			|ui: &mut egui::Ui, width: f32, label: &str, filter: Option<Filter<'_>>| {
				if width <= 0.0 {
					return;
				}
				let cell = Rect::from_min_size(pos2(left, rect.top()), vec2(width, rect.height()));
				left += width;
				let label = translate(label);
				let room = width - if filter.is_some() { 30.0 } else { 8.0 };
				let mut job = egui::text::LayoutJob::simple(
					label.clone(),
					FontId::new(12.5, design::semibold_family(ui.ctx())),
					colors.text_strong,
					room,
				);
				job.wrap.max_rows = 2;
				let text = ui.painter().layout_job(job);
				let end = cell.left() + text.size().x;
				ui.painter().galley(
					pos2(cell.left(), cell.center().y - text.size().y / 2.0),
					text,
					colors.text_strong,
				);
				let Some((active, contents)) = filter else {
					return;
				};
				let spot =
					Rect::from_center_size(pos2(end + 14.0, cell.center().y), vec2(22.0, 22.0));
				let response = ui.interact(
					spot,
					ui.scope_id().with(("member-filter", &*label)),
					Sense::click(),
				);
				let name = translate_args("server-members-filter-by", &[("column", &label)]);
				response.widget_info(|| {
					egui::WidgetInfo::selected(egui::Role::Button, true, active, &name)
				});
				let hot = response.hovered() || response.has_focus();
				if hot || active {
					ui.painter().rect_filled(
						spot,
						5,
						if active {
							colors.accent.gamma_multiply(0.2)
						} else {
							colors.hover
						},
					);
				}
				icons::paint(
					ui.painter(),
					Icon::Sliders,
					spot.shrink(4.0),
					if active {
						colors.accent
					} else if hot {
						colors.text_strong
					} else {
						colors.muted
					},
				);
				let response = response.on_hover_text(name);
				popup(&response)
					.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
					.show(|ui| {
						design::menu_ui(ui);
						changed |= contents(ui);
					});
			};
		let query = &mut self.query;
		heading(ui, columns.name, "server-stickers-show-name", None);
		heading(
			ui,
			columns.dates,
			"server-admin-member-card-member-since",
			Some((query.joined_within.is_some(), &mut |ui| {
				options(ui, &mut query.joined_within, &WINDOWS)
			})),
		);
		if columns.account {
			heading(
				ui,
				columns.dates,
				"server-admin-member-card-joined-discord",
				Some((query.created_within.is_some(), &mut |ui| {
					options(ui, &mut query.created_within, &WINDOWS)
				})),
			);
		}
		heading(
			ui,
			columns.method,
			"server-admin-member-card-join-method",
			Some((query.source.is_some(), &mut |ui| {
				options(ui, &mut query.source, &SOURCES)
			})),
		);
		heading(
			ui,
			columns.roles,
			"server-settings-page-roles",
			Some((!query.roles.is_empty(), &mut |ui| {
				let picked = &mut query.roles;
				let full = picked.len() >= MAX_ROLE_FILTERS;
				let Some((role, on)) = role_list(
					ui,
					roles
						.iter()
						.filter(|role| role.role.id != guild)
						.map(|role| {
							let on = picked.contains(&role.role.id);
							(role, on, on || !full)
						}),
				) else {
					return false;
				};
				picked.retain(|id| *id != role);
				if on {
					picked.push(role);
				}
				true
			})),
		);
		heading(
			ui,
			columns.signals,
			"server-admin-members-signals",
			Some((query.signal.is_some(), &mut |ui| {
				options(ui, &mut query.signal, &SIGNALS)
			})),
		);
		if changed {
			self.restart();
		}
	}
	#[allow(clippy::too_many_arguments)]
	fn row(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		guild: Id,
		columns: &Columns,
		member: &Member,
		roles: &[Role],
		host: &mut Host<'_>,
		action: &mut Option<Action>,
	) {
		let colors = design::palette(ui);
		let user = &member.user;
		let (rect, response) =
			ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
		if !ui.is_rect_visible(rect) {
			return;
		}
		let id = ui.scope_id().with(("member-row", user.id));
		let menu_open = egui::Popup::is_id_open(ui.ctx(), id.with("menu"))
			|| egui::Popup::is_id_open(ui.ctx(), id.with("more-menu"))
			|| egui::Popup::is_id_open(ui.ctx(), id.with("roles"));
		let hot = response.contains_pointer() || response.has_focus() || menu_open;
		let selected = self.selected.contains(&user.id);
		if selected {
			ui.painter()
				.rect_filled(rect, 0, colors.accent.gamma_multiply(0.10));
		} else if hot {
			ui.painter().rect_filled(rect, 0, colors.hover);
		}
		ui.painter().hline(
			rect.x_range().shrink(PAD),
			rect.bottom(),
			Stroke::new(1.0, colors.border),
		);
		let name = member.nick.as_deref().unwrap_or(&user.name);
		response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
		if checkbox(
			ui,
			Rect::from_center_size(
				pos2(rect.left() + PAD + 9.0, rect.center().y),
				vec2(18.0, 18.0),
			),
			user.id,
			&translate_args("server-members-select", &[("name", name)]),
			selected,
			false,
		) && !self.selected.remove(&user.id)
		{
			self.selected.insert(user.id);
		}
		let mut left = rect.left() + CHECK;
		let mut cell = |width: f32| {
			let cell = Rect::from_min_size(pos2(left, rect.top()), vec2(width, ROW));
			left += width;
			cell
		};
		// Name, server tag and username; the row itself opens the profile.
		let place = cell(columns.name);
		let avatar = Rect::from_center_size(
			pos2(place.left() + 16.0, place.center().y),
			vec2(32.0, 32.0),
		);
		let mut corner = child(ui, id.with("avatar"), avatar);
		host.avatars.show(&mut corner, user, 32.0, state.demo);
		let mut text = child(
			ui,
			id.with("name"),
			Rect::from_min_max(
				pos2(avatar.right() + 10.0, place.top() + 8.0),
				pos2(place.right() - 8.0, place.bottom()),
			),
		);
		text.spacing_mut().item_spacing = vec2(5.0, 1.0);
		text.spacing_mut().interact_size.y = 0.0;
		let warned = signals(member);
		let mut tag_clicked = false;
		text.horizontal(|ui| {
			let tag = user.primary_guild.as_deref().filter(|_| !host.hide_tags);
			let flag = columns.signals == 0.0 && !warned.is_empty();
			let trailing = crate::profiles::server_tag_width(ui, tag)
				+ if tag.is_some() { 5.0 } else { 0.0 }
				+ if flag { 21.0 } else { 0.0 };
			ui.scope(|ui| {
				ui.set_max_width((ui.available_width() - trailing).max(30.0));
				ui.add(
					egui::Label::new(design::medium(ui, name, 14.5).color(colors.text_strong))
						.truncate()
						.selectable(false),
				);
			});
			if let Some(tag) = tag {
				let badge = crate::profiles::server_tag(ui, tag, host.avatars, state.demo);
				tag_clicked = host.profile.guild_tag_click(&badge, tag);
			}
			if flag {
				let rect = icons::inline(ui, Icon::ShieldWarning, 14.0, colors.warning);
				ui.interact(rect, id.with("warned"), Sense::hover())
					.on_hover_text(warned.join(", "));
			}
		});
		text.add(
			egui::Label::new(
				RichText::new(user.username.as_deref().unwrap_or(&user.name))
					.size(12.5)
					.color(colors.muted),
			)
			.truncate()
			.selectable(false),
		);
		if !tag_clicked {
			host.profile.person_click(ui, &response, None, user);
		}
		date_cell(ui, cell(columns.dates), member.joined_at, columns);
		if columns.account {
			let created = i128::from((user.id.0 >> 22) + 1_420_070_400_000);
			date_cell(ui, cell(columns.dates), Some(created), columns);
		}
		if columns.method > 0.0 {
			method_cell(ui, cell(columns.method), member);
		}
		if columns.roles > 0.0 {
			self.role_cell(
				ui,
				state,
				guild,
				cell(columns.roles),
				member,
				roles,
				(id, hot),
				action,
			);
		}
		if columns.signals > 0.0 {
			let place = cell(columns.signals);
			let mut ui = child(ui, id.with("signals"), place.shrink2(vec2(0.0, 6.0)));
			ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
				ui.spacing_mut().item_spacing.x = 5.0;
				if let Some(first) = warned.first() {
					icons::inline(ui, Icon::ShieldWarning, 15.0, colors.warning);
					ui.add(
						egui::Label::new(RichText::new(first).size(12.5).color(colors.text))
							.truncate(),
					)
					.on_hover_text(warned.join(", "));
				}
			});
		}
		let button = |offset: f32| {
			Rect::from_center_size(
				rect.right_center() - vec2(PAD + 14.0 + offset, 0.0),
				vec2(28.0, 28.0),
			)
		};
		let open = round_button(
			ui,
			button(32.0),
			id.with("profile"),
			Icon::User,
			"server-admin-member-menu-profile",
		);
		if open.clicked() {
			host.profile.command_open(user.clone());
		}
		let more = round_button(
			ui,
			button(0.0),
			id.with("more"),
			Icon::MoreVertical,
			"server-admin-members-member-actions",
		);
		let mut menu = |ui: &mut egui::Ui| member_menu(ui, state, guild, member, host);
		popup(&more).id(id.with("more-menu")).show(&mut menu);
		user_menu::popup(&response, id.with("menu")).show(&mut menu);
	}
	/// As many role chips as fit, "+N" for the rest and a "+" to change them.
	#[allow(clippy::too_many_arguments)]
	fn role_cell(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		guild: Id,
		place: Rect,
		member: &Member,
		roles: &[Role],
		(id, hot): (egui::Id, bool),
		action: &mut Option<Action>,
	) {
		let colors = design::palette(ui);
		let mut held: Vec<_> = roles
			.iter()
			.filter(|role| role.role.id != guild && member.roles.contains(&role.role.id))
			.collect();
		held.sort_by(|a, b| b.role.cmp_hierarchy(&a.role));
		let editable: Vec<_> = roles
			.iter()
			.filter(|role| state.can_edit_member_role(guild, member.user.id, role.role.id))
			.collect();
		const CHIP: f32 = 24.0;
		let font = FontId::new(12.5, design::medium_family(ui.ctx()));
		let middle = place.center().y;
		let limit = place.right() - 8.0 - if editable.is_empty() { 0.0 } else { CHIP + 4.0 };
		let mut left = place.left();
		let mut drawn = 0;
		for (at, role) in held.iter().enumerate() {
			let more = if at + 1 < held.len() { 38.0 } else { 0.0 };
			let room = limit - left - more - 24.0;
			let least = if at == 0 { 30.0 } else { 52.0 };
			if room < least {
				break;
			}
			let mut job = egui::text::LayoutJob::simple(
				role.role.name.clone(),
				font.clone(),
				colors.text,
				room.min(120.0),
			);
			job.wrap = egui::text::TextWrapping::truncate_at_width(room.min(120.0));
			let text = ui.painter().layout_job(job);
			let chip = Rect::from_min_size(
				pos2(left, middle - CHIP / 2.0),
				vec2(text.size().x + 28.0, CHIP),
			);
			ui.painter().rect(
				chip,
				6,
				colors.raised,
				Stroke::new(1.0, colors.border),
				egui::StrokeKind::Inside,
			);
			ui.painter().circle_filled(
				chip.left_center() + vec2(12.0, 0.0),
				5.0,
				role_color(role.role.color),
			);
			ui.painter().galley(
				pos2(chip.left() + 21.0, middle - text.size().y / 2.0),
				text,
				colors.text,
			);
			left = chip.right() + 4.0;
			drawn = at + 1;
		}
		if drawn < held.len() {
			let chip = Rect::from_min_size(pos2(left, middle - CHIP / 2.0), vec2(34.0, CHIP));
			ui.painter().rect_filled(chip, 6, colors.raised);
			ui.painter().text(
				chip.center(),
				Align2::CENTER_CENTER,
				format!("+{}", held.len() - drawn),
				font,
				colors.text,
			);
			let rest: Vec<_> = held[drawn..]
				.iter()
				.map(|role| role.role.name.as_str())
				.collect();
			ui.interact(chip, id.with("more-roles"), Sense::hover())
				.on_hover_text(rest.join("\n"));
			left = chip.right() + 4.0;
		}
		if editable.is_empty() || !(hot || held.is_empty()) {
			return;
		}
		let spot = Rect::from_min_size(pos2(left, middle - CHIP / 2.0), vec2(CHIP, CHIP));
		let add = round_button(
			ui,
			spot,
			id.with("add-role"),
			Icon::Plus,
			"server-members-edit-roles",
		);
		popup(&add)
			.id(id.with("roles"))
			.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
			.show(|ui| {
				design::menu_ui(ui);
				let free = !state.server_admin.pending && !self.working();
				if let Some((role, assigned)) = role_list(
					ui,
					editable
						.iter()
						.map(|role| (*role, member.roles.contains(&role.role.id), free)),
				) {
					*action = Some(Action::SetRole {
						user: member.user.id,
						role,
						assigned,
					});
				}
			});
	}
	/// "Showing 25 members of 2,006" and the page numbers.
	fn pager(&mut self, ui: &mut egui::Ui, total: u64, more: bool) {
		let colors = design::palette(ui);
		let per_page = self.per_page();
		let total = usize::try_from(total).unwrap_or(usize::MAX);
		let pages = total.div_ceil(per_page).max(1);
		// A chunk opens only once the one before it said where it starts.
		let reachable = ((self.chunks.len() + 1) * PAGE_SIZE / per_page).min(pages);
		self.page = self.page.min(reachable - 1);
		let width = ui.available_width();
		ui.allocate_ui_with_layout(
			vec2(width, 64.0),
			Layout::right_to_left(Align::Center),
			|ui| {
				ui.spacing_mut().item_spacing.x = 6.0;
				ui.add_space(PAD - 6.0);
				let mut go = None;
				let step = |ui: &mut egui::Ui, label: &str, enabled: bool| {
					ui.add_enabled_ui(enabled, |ui| design::text_action(ui, label))
						.inner
						.clicked()
				};
				let last = self.page + 1 >= reachable;
				if step(ui, "search-page-next-short", !last) {
					go = Some(self.page + 1);
				}
				if reachable < pages && more {
					ui.label(RichText::new("…").color(colors.muted));
				}
				let from = self.page.saturating_sub(2).min(reachable.saturating_sub(5));
				for page in (from..(from + 5).min(reachable)).rev() {
					let label = (page + 1).to_string();
					let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
					let active = page == self.page;
					response.widget_info(|| {
						egui::WidgetInfo::selected(egui::Role::Button, true, active, &label)
					});
					if active {
						ui.painter()
							.circle_filled(rect.center(), 14.0, colors.accent);
					} else if response.hovered() || response.has_focus() {
						ui.painter()
							.circle_filled(rect.center(), 14.0, colors.hover);
					}
					ui.painter().text(
						rect.center(),
						Align2::CENTER_CENTER,
						&label,
						FontId::new(
							if label.len() > 3 { 11.0 } else { 13.5 },
							design::medium_family(ui.ctx()),
						),
						if active {
							colors.accent_text
						} else {
							colors.text
						},
					);
					if response.clicked() {
						go = Some(page);
					}
				}
				if step(ui, "search-page-previous-short", self.page > 0) {
					go = Some(self.page - 1);
				}
				if let Some(page) = go {
					self.page = page;
				}
				ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
					ui.add_space(PAD);
					let grey = |text: String| RichText::new(text).size(13.0).color(colors.muted);
					ui.label(grey(translate("server-admin-members-showing")));
					let mut size = per_page;
					design::Select::from_id_salt("members-per-page")
						.selected_text(size.to_string())
						.width(76.0)
						.show_ui(ui, |ui| {
							for value in PAGE_SIZES {
								ui.selectable_value(&mut size, value, value.to_string());
							}
						});
					if size != per_page {
						// Stay on the page that holds the first member shown now.
						self.page = self.page * per_page / size;
						self.per_page = Some(size);
					}
					ui.add(
						egui::Label::new(grey(translate_count(
							"server-members-of-total",
							total,
							&[],
						)))
						.truncate(),
					);
				});
			},
		);
	}
	/// Servers that are not a community choose whether this page is listed.
	fn channel_list_switch(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		if !state.can_show_members_in_channel_list(guild) {
			return;
		}
		let Some(mut enabled) = state
			.server_admin
			.members
			.as_ref()
			.and_then(|members| members.show_in_channel_list)
		else {
			return;
		};
		ui.add_space(16.0);
		let changed = design::card(ui, |ui| {
			ui.add_enabled_ui(!state.server_admin.pending, |ui| {
				design::switch(
					ui,
					"server-members-show-in-channel-list",
					Some(
						"server-admin-members-show-the-members-page-in-the-channel-list-to-quickly",
					),
					&mut enabled,
				)
				.changed()
			})
			.inner
		});
		if changed
			&& let Some(command) =
				state.request_server_admin(guild, Action::ShowMembers { enabled })
		{
			commands.push(command);
		}
	}
	/// Discord's floating bar while members are selected.
	fn selection_bar(&mut self, ui: &egui::Ui, area: Rect, state: &State, guild: Id) {
		if self.selected.is_empty() && !self.working() {
			self.queued = 0;
			return;
		}
		let Some(members) = &state.server_admin.members else {
			return;
		};
		let ctx = ui.ctx();
		let colors = design::palette(ui);
		let compact = area.width() < 620.0;
		egui::Area::new(egui::Id::unique("members-selection"))
			.order(egui::Order::Middle)
			.pivot(Align2::CENTER_BOTTOM)
			.fixed_pos(pos2(area.center().x, area.bottom() - 16.0))
			.constrain_to(area)
			.show(ctx, |ui| {
				egui::Frame::new()
					.fill(colors.raised.to_opaque())
					.stroke(Stroke::new(1.0, colors.border))
					.corner_radius(10)
					.shadow(ctx.style_of(ctx.theme()).visuals.window_shadow)
					.inner_margin(egui::Margin::symmetric(14, 10))
					.show(ui, |ui| {
						ui.horizontal(|ui| {
							ui.spacing_mut().item_spacing.x = 8.0;
							if self.working() {
								let done = self.queued.saturating_sub(self.queue.len());
								ui.spinner();
								ui.label(translate_args(
									"server-members-applying",
									&[
										("done", &done.to_string()),
										("total", &self.queued.to_string()),
									],
								));
								if design::text_action(ui, "server-members-stop").clicked() {
									self.queue.clear();
								}
								return;
							}
							if !compact {
								icons::inline(ui, Icon::User, 18.0, colors.muted);
							}
							ui.label(
								design::semibold(
									ui,
									translate_count(
										"server-members-selected",
										self.selected.len(),
										&[],
									),
									14.0,
								)
								.color(colors.text_strong),
							);
							let clear = RichText::new(translate("server-members-clear-selection"))
								.size(14.0)
								.color(colors.link);
							if ui.add(egui::Button::new(clear).frame(false)).clicked() {
								self.selected.clear();
							}
							ui.add_space(8.0);
							self.selection_actions(ui, state, guild, &members.roles);
						});
					});
			});
	}
	fn selection_actions(&mut self, ui: &mut egui::Ui, state: &State, guild: Id, roles: &[Role]) {
		let colors = design::palette(ui);
		let free = !state.server_admin.pending && !state.server_admin.needs_refresh;
		let users: Vec<Id> = self.selected.iter().copied().collect();
		let of = |allowed: &dyn Fn(Id) -> bool| -> Vec<Id> {
			users
				.iter()
				.copied()
				.filter(|user| allowed(*user))
				.collect()
		};
		let editable: Vec<_> = roles
			.iter()
			.filter(|role| {
				users
					.iter()
					.any(|user| state.can_edit_member_role(guild, *user, role.role.id))
			})
			.collect();
		if !editable.is_empty() {
			let edit = tool_button(ui, None, "server-members-edit-roles", None, None);
			let held = |user: Id, role: Id| {
				state.server_admin.members.as_ref().is_some_and(|members| {
					members
						.items
						.iter()
						.any(|row| row.user.id == user && row.roles.contains(&role))
				})
			};
			popup(&edit)
				.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
				.show(|ui| {
					design::menu_ui(ui);
					if let Some((role, assigned)) = role_list(
						ui,
						editable.iter().map(|role| {
							let id = role.role.id;
							(*role, users.iter().all(|user| held(*user, id)), free)
						}),
					) {
						self.queue = users
							.iter()
							.filter(|user| {
								held(**user, role) != assigned
									&& state.can_edit_member_role(guild, **user, role)
							})
							.map(|user| Action::SetRole {
								user: *user,
								role,
								assigned,
							})
							.collect();
						self.queued = self.queue.len();
						ui.close();
					}
				});
		}
		let bannable = of(&|user| state.can_ban_guild_member(guild, user));
		if !bannable.is_empty()
			&& ui
				.add_enabled_ui(free, |ui| {
					tool_button(
						ui,
						Some(Icon::Gavel),
						"server-members-ban",
						Some(Color32::WHITE),
						Some(colors.danger),
					)
				})
				.inner
				.clicked()
		{
			self.dialog = Some(Dialog::Ban {
				users: bannable,
				choice: 0,
			});
		}
		let more = icons::button(
			ui,
			Icon::More,
			32.0,
			&translate("server-admin-members-member-actions"),
		);
		popup(&more).show(|ui| {
			design::menu_ui(ui);
			let kickable = of(&|user| state.can_kick_guild_member(guild, user));
			if !kickable.is_empty() && free && danger_item(ui, &translate("server-members-kick")) {
				self.dialog = Some(Dialog::Kick { users: kickable });
			}
			if ui
				.add(design::menu_btn(ui, &translate("server-members-copy-ids")))
				.clicked()
			{
				let ids: Vec<_> = users.iter().map(Id::to_string).collect();
				ui.ctx().copy_text(ids.join("\n"));
				ui.close();
			}
		});
	}
	fn dialogs(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		if self.dialog_submitted && !state.server_admin.pending {
			self.dialog_submitted = false;
			if state.server_admin.error.is_some()
				|| !matches!(self.dialog, Some(Dialog::Prune { .. }))
			{
				self.dialog = None;
			}
		}
		let Some(dialog) = &mut self.dialog else {
			return;
		};
		let ready = !state.server_admin.pending && !state.server_admin.needs_refresh;
		let mut action = None;
		let mut close = false;
		let mut kick = None;
		let (title, subtitle, width) = match &*dialog {
			Dialog::Prune { .. } => (
				translate("server-admin-prune-title"),
				translate("server-admin-prune-subtitle"),
				440.0,
			),
			Dialog::Ban { users, .. } => (
				translate_count("server-members-ban-title", users.len(), &[]),
				translate("server-members-ban-detail"),
				440.0,
			),
			Dialog::Kick { users } => (
				translate_count("server-members-kick-title", users.len(), &[]),
				translate("moderation-kick-detail"),
				440.0,
			),
		};
		let response = crate::dialog::Dialog::new("server-members-dialog", title)
			.subtitle(subtitle)
			.width(width)
			.danger()
			.show(ctx, |d| {
				d.content(|ui| {
					ui.spacing_mut().item_spacing.y = 10.0;
					match dialog {
						Dialog::Prune { days, counted } => prune_form(ui, state, days, counted),
						Dialog::Ban { choice, .. } => {
							crate::dialog::label(ui, "moderation-delete-history");
							let history = crate::moderation::HISTORY;
							design::Select::from_id_salt("bulk-ban-history")
								.selected_text(translate(history[*choice].1))
								.width(ui.available_width())
								.show_ui(ui, |ui| {
									for (index, option) in history.iter().enumerate() {
										ui.selectable_value(choice, index, translate(option.1));
									}
								});
						}
						Dialog::Kick { .. } => {}
					}
				});
				d.footer(|ui| {
					let danger = crate::dialog::Action::Danger;
					match dialog {
						Dialog::Prune { days, counted } => {
							let previewed = *counted == Some(*days) && ready;
							let count = state.server_admin.pruned.unwrap_or(0);
							ui.add_enabled_ui(
								previewed && count > 0 && state.can_prune_guild(guild),
								|ui| {
									if crate::dialog::action(
										ui,
										"server-admin-dialog-prune-members",
										danger,
									)
									.clicked()
									{
										action = Some(Action::Prune {
											days: *days,
											execute: true,
										});
										*counted = None;
									}
								},
							);
							ui.add_enabled_ui(ready && state.can_prune_guild(guild), |ui| {
								if crate::dialog::action(
									ui,
									"server-admin-dialog-preview",
									crate::dialog::Action::Outline,
								)
								.clicked()
								{
									*counted = Some(*days);
									action = Some(Action::Prune {
										days: *days,
										execute: false,
									});
								}
							});
						}
						Dialog::Ban { users, choice } => {
							let ban = Action::BanMany {
								users: users.clone(),
								delete_seconds: crate::moderation::HISTORY[*choice].0,
							};
							ui.add_enabled_ui(
								ready && state.server_admin_action_allowed(guild, &ban),
								|ui| {
									if crate::dialog::action(ui, "server-members-ban", danger)
										.clicked()
									{
										action = Some(ban);
									}
								},
							);
						}
						Dialog::Kick { users } => {
							ui.add_enabled_ui(ready, |ui| {
								if crate::dialog::action(ui, "server-members-kick", danger)
									.clicked()
								{
									kick = Some(users.clone());
								}
							});
						}
					}
					ui.add_enabled_ui(!state.server_admin.saving, |ui| {
						close |= crate::dialog::action(
							ui,
							"server-admin-dialog-cancel",
							crate::dialog::Action::Neutral,
						)
						.clicked();
					});
				});
			});
		if let Some(action) = action
			&& let Some(command) = state.request_server_admin(guild, action)
		{
			commands.push(command);
			self.dialog_submitted = true;
		}
		if let Some(users) = kick {
			self.queue = users
				.into_iter()
				.map(|user| Action::Kick { user })
				.collect();
			self.queued = self.queue.len();
			close = true;
		}
		if close || response.close && !state.server_admin.saving {
			self.dialog = None;
		}
	}
	/// Ids for the offline preview's selected rows.
	#[cfg(feature = "demo")]
	pub fn preview_selection(
		&mut self,
		state: &State,
		guild: Id,
		users: impl IntoIterator<Item = Id>,
	) {
		self.scope = Some((state.generation, guild));
		self.selected.extend(users.into_iter().take(PAGE_SIZE));
	}
}

fn prune_form(ui: &mut egui::Ui, state: &State, days: &mut u8, counted: &mut Option<u8>) {
	crate::dialog::label(ui, "server-admin-dialog-inactive-for");
	let before = *days;
	let label = |value| {
		translate(match value {
			7 => "server-admin-dialog-7-days",
			_ => "server-admin-dialog-30-days",
		})
	};
	design::Select::from_id_salt("prune-days")
		.selected_text(label(*days))
		.width(ui.available_width())
		.show_ui(ui, |ui| {
			for value in [7, 30] {
				ui.selectable_value(days, value, label(value));
			}
		});
	if before != *days {
		*counted = None;
	}
	if *counted == Some(*days)
		&& !state.server_admin.pending
		&& state.server_admin.error.is_none()
		&& let Some(count) = state.server_admin.pruned
	{
		crate::dialog::notice(
			ui,
			crate::dialog::Level::Warning,
			&translate_count("server-admin-prune-members-removed", count as usize, &[]),
		);
	}
}
fn member_menu(ui: &mut egui::Ui, state: &State, guild: Id, member: &Member, host: &mut Host<'_>) {
	design::menu_ui(ui);
	let user = &member.user;
	let own = state.user.as_ref().is_some_and(|own| own.id == user.id);
	let item = |ui: &mut egui::Ui, label: &str| {
		let clicked = ui.add(design::menu_btn(ui, &translate(label))).clicked();
		if clicked {
			ui.close();
		}
		clicked
	};
	if item(ui, "server-admin-member-menu-profile") {
		host.profile.command_open(user.clone());
	}
	if !own && item(ui, "server-admin-member-menu-message") {
		*host.user_action = Some(user_menu::Action::Message(user.clone()));
	}
	if state.can_edit_guild_nickname(guild, user.id)
		&& item(ui, "server-admin-member-menu-change-nickname")
	{
		*host.user_action = Some(user_menu::Action::ChangeNickname {
			guild,
			user: user.clone(),
		});
	}
	let kinds: Vec<_> = [Kind::Timeout, Kind::Kick, Kind::Ban]
		.into_iter()
		.filter(|kind| state.server_admin_action_allowed(guild, &kind.action(user.id, 0)))
		.collect();
	if !kinds.is_empty() {
		ui.separator();
	}
	for kind in kinds {
		if danger_item(
			ui,
			&translate_args(kind.menu_key(), &[("name", &user.name)]),
		) {
			*host.user_action = Some(user_menu::Action::Moderate {
				guild,
				user: user.clone(),
				kind,
			});
		}
	}
	ui.separator();
	if item(ui, "server-admin-member-menu-copy-user-id") {
		ui.ctx().copy_text(user.id.to_string());
	}
}
fn danger_item(ui: &mut egui::Ui, label: &str) -> bool {
	let text = design::menu_text(ui, label, design::palette(ui).danger);
	let clicked = ui.add(design::menu_btn_rich(ui, text)).clicked();
	if clicked {
		ui.close();
	}
	clicked
}
fn popup(response: &egui::Response) -> egui::Popup<'_> {
	egui::Popup::menu(response).frame(design::menu_frame_for(&response.ctx))
}
fn child(ui: &egui::Ui, id: egui::Id, rect: Rect) -> egui::Ui {
	let mut child = egui::Ui::new(
		ui.ctx().clone(),
		id,
		egui::UiBuilder::new()
			.layer_id(ui.layer_id())
			.max_rect(rect)
			.layout(Layout::top_down(Align::Min)),
	);
	child.set_clip_rect(ui.clip_rect());
	*child.style_mut() = (**ui.style()).clone();
	child
}
/// One of a menu's exclusive choices, checked while it applies.
fn choice(ui: &mut egui::Ui, label: &str, on: bool) -> bool {
	let response = ui.add(design::menu_btn(ui, label));
	if on {
		icons::paint(
			ui.painter(),
			Icon::Check,
			Rect::from_center_size(
				response.rect.right_center() - vec2(14.0, 0.0),
				vec2(14.0, 14.0),
			),
			design::palette(ui).accent,
		);
	}
	let clicked = response.clicked();
	if clicked {
		ui.close();
	}
	clicked && !on
}
/// "Any" and the values of one filter; returns whether the choice changed.
fn options<T: Copy + PartialEq>(
	ui: &mut egui::Ui,
	value: &mut Option<T>,
	options: &[(T, &str)],
) -> bool {
	let mut changed = false;
	if choice(ui, &translate("search-filters-show-any"), value.is_none()) {
		*value = None;
		changed = true;
	}
	for (option, label) in options {
		if choice(ui, &translate(label), *value == Some(*option)) {
			*value = Some(*option);
			changed = true;
		}
	}
	changed
}
/// Roles with their colour and a checkbox, highest first; returns the one toggled.
fn role_list<'a>(
	ui: &mut egui::Ui,
	roles: impl Iterator<Item = (&'a Role, bool, bool)>,
) -> Option<(Id, bool)> {
	let colors = design::palette(ui);
	let mut roles: Vec<_> = roles.collect();
	roles.sort_by(|(a, ..), (b, ..)| b.role.cmp_hierarchy(&a.role));
	let mut toggled = None;
	egui::ScrollArea::vertical()
		.max_height(300.0)
		.show(ui, |ui| {
			for (role, on, enabled) in roles {
				let (rect, response) = ui.allocate_exact_size(
					vec2(ui.available_width(), 34.0),
					if enabled {
						Sense::click()
					} else {
						Sense::hover()
					},
				);
				response.widget_info(|| {
					egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, on, &role.role.name)
				});
				if response.hovered() || response.has_focus() {
					ui.painter().rect_filled(rect, 6, colors.hover);
				}
				ui.painter().circle_filled(
					rect.left_center() + vec2(14.0, 0.0),
					6.0,
					role_color(role.role.color),
				);
				let room = rect.width() - 28.0 - 34.0;
				let mut job = egui::text::LayoutJob::simple(
					role.role.name.clone(),
					FontId::proportional(14.0),
					colors.text_strong,
					room,
				);
				job.wrap = egui::text::TextWrapping::truncate_at_width(room);
				let name = ui.painter().layout_job(job);
				ui.painter().galley(
					pos2(rect.left() + 28.0, rect.center().y - name.size().y / 2.0),
					name,
					colors.text_strong,
				);
				paint_checkbox(
					ui,
					Rect::from_center_size(rect.right_center() - vec2(17.0, 0.0), vec2(18.0, 18.0)),
					on,
					false,
					response.hovered(),
				);
				if response.clicked() {
					toggled = Some((role.role.id, !on));
				}
			}
		});
	toggled
}
fn paint_checkbox(ui: &egui::Ui, rect: Rect, on: bool, partly: bool, hot: bool) {
	let colors = design::palette(ui);
	if on || partly {
		ui.painter().rect_filled(rect, 5, colors.accent);
	} else {
		ui.painter().rect(
			rect,
			5,
			Color32::TRANSPARENT,
			Stroke::new(1.0, if hot { colors.text } else { colors.muted }),
			egui::StrokeKind::Inside,
		);
	}
	if on {
		icons::paint(
			ui.painter(),
			Icon::Check,
			rect.shrink(3.0),
			colors.accent_text,
		);
	} else if partly {
		ui.painter().hline(
			rect.x_range().shrink(5.0),
			rect.center().y,
			Stroke::new(2.0, colors.accent_text),
		);
	}
}
/// A checkbox with a larger target around it; returns whether it was clicked.
fn checkbox(
	ui: &egui::Ui,
	rect: Rect,
	id: impl std::hash::Hash + std::fmt::Debug,
	label: &str,
	on: bool,
	partly: bool,
) -> bool {
	let response = ui.interact(
		rect.expand(9.0),
		ui.scope_id().with(("member-check", id)),
		Sense::click(),
	);
	response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, label));
	paint_checkbox(
		ui,
		rect,
		on,
		partly,
		response.hovered() || response.has_focus(),
	);
	response.clicked()
}
fn round_button(
	ui: &egui::Ui,
	rect: Rect,
	id: egui::Id,
	icon: Icon,
	label: &str,
) -> egui::Response {
	let colors = design::palette(ui);
	let label = translate(label);
	let response = ui.interact(rect, id, Sense::click());
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
	let hot = response.hovered() || response.has_focus();
	if hot {
		ui.painter()
			.circle_filled(rect.center(), rect.width() / 2.0, colors.selected);
	}
	icons::paint(
		ui.painter(),
		icon,
		rect.shrink(rect.width() * 0.22),
		if hot {
			colors.text_strong
		} else {
			colors.muted
		},
	);
	response.on_hover_text(label)
}
/// Compact toolbar button with an optional icon, ink and fill.
fn tool_button(
	ui: &mut egui::Ui,
	icon: Option<Icon>,
	label: &str,
	ink: Option<Color32>,
	fill: Option<Color32>,
) -> egui::Response {
	let colors = design::palette(ui);
	let label = translate(label);
	let enabled = ui.is_enabled();
	let dim = |color: Color32| {
		if enabled {
			color
		} else {
			color.gamma_multiply(0.45)
		}
	};
	let ink = dim(ink.unwrap_or(colors.text_strong));
	let text = ui.painter().layout_no_wrap(
		label.clone(),
		FontId::new(13.5, design::medium_family(ui.ctx())),
		ink,
	);
	let lead = if icon.is_some() { 22.0 } else { 0.0 };
	let (rect, response) =
		ui.allocate_exact_size(vec2(text.size().x + lead + 24.0, 34.0), Sense::click());
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
	let hot = enabled && (response.hovered() || response.has_focus());
	let rest = fill.unwrap_or(colors.raised);
	ui.painter().rect(
		rect,
		CornerRadius::same(8),
		dim(match (hot, fill) {
			(true, Some(fill)) => fill.gamma_multiply(0.85),
			(true, None) => colors.selected,
			_ => rest,
		}),
		if fill.is_some() {
			Stroke::NONE
		} else {
			Stroke::new(1.0, colors.border)
		},
		egui::StrokeKind::Inside,
	);
	if let Some(icon) = icon {
		icons::paint(
			ui.painter(),
			icon,
			Rect::from_center_size(rect.left_center() + vec2(20.0, 0.0), vec2(16.0, 16.0)),
			ink,
		);
	}
	ui.painter().galley(
		pos2(
			rect.left() + 12.0 + lead,
			rect.center().y - text.size().y / 2.0,
		),
		text,
		ink,
	);
	response
}
fn role_color(color: u32) -> Color32 {
	if color == 0 {
		Color32::from_rgb(153, 170, 181)
	} else {
		Color32::from_rgb((color >> 16) as u8, (color >> 8) as u8, color as u8)
	}
}
/// Date and time beside each other, or stacked where columns are narrow.
fn date_cell(ui: &egui::Ui, place: Rect, millis: Option<i128>, columns: &Columns) {
	let colors = design::palette(ui);
	let at = millis
		.and_then(|millis| millis.checked_mul(1_000_000))
		.and_then(|nanos| time::OffsetDateTime::from_unix_timestamp_nanos(nanos).ok())
		.map(crate::local_time::local);
	let font = FontId::proportional(13.0);
	let Some(at) = at else {
		ui.painter().text(
			place.left_center(),
			Align2::LEFT_CENTER,
			translate("server-admin-date-unknown"),
			font,
			colors.muted,
		);
		return;
	};
	let date = crate::local_time::short_date(at.date());
	let clock = crate::local_time::clock(at);
	if columns.dates > 120.0 {
		ui.painter().text(
			place.left_center(),
			Align2::LEFT_CENTER,
			format!("{date}, {clock}"),
			font,
			colors.text,
		);
	} else {
		ui.painter().text(
			place.left_center() - vec2(0.0, 1.0),
			Align2::LEFT_BOTTOM,
			date,
			font,
			colors.text,
		);
		ui.painter().text(
			place.left_center() + vec2(0.0, 1.0),
			Align2::LEFT_TOP,
			clock,
			FontId::proportional(12.0),
			colors.muted,
		);
	}
}
/// The invite a member used, or how else they joined.
fn method_cell(ui: &egui::Ui, place: Rect, member: &Member) {
	let colors = design::palette(ui);
	let method = SOURCES
		.iter()
		.find(|(source, _)| member.join_source == Some(*source))
		.map_or("server-admin-join-method-unknown", |(_, label)| label);
	let method = translate(
		if member.invite_code.is_some() && member.join_source != Some(6) {
			"server-admin-join-method-invite"
		} else {
			method
		},
	);
	let room = place.width() - 40.0;
	let mut job = egui::text::LayoutJob::simple(
		member.invite_code.clone().unwrap_or_else(|| method.clone()),
		FontId::new(12.5, design::medium_family(ui.ctx())),
		colors.text,
		room,
	);
	job.wrap = egui::text::TextWrapping::truncate_at_width(room);
	let text = ui.painter().layout_job(job);
	let linked = member.invite_code.is_some();
	let lead = if linked { 24.0 } else { 8.0 };
	let chip = Rect::from_min_size(
		pos2(place.left(), place.center().y - 12.0),
		vec2(text.size().x + lead + 8.0, 24.0),
	);
	ui.painter().rect_filled(chip, 6, colors.raised);
	if linked {
		icons::paint(
			ui.painter(),
			Icon::Link,
			Rect::from_center_size(chip.left_center() + vec2(13.0, 0.0), vec2(12.0, 12.0)),
			colors.muted,
		);
	}
	ui.painter().galley(
		pos2(chip.left() + lead, chip.center().y - text.size().y / 2.0),
		text,
		colors.text,
	);
	if linked {
		ui.interact(
			chip,
			ui.scope_id().with(("join-method", member.user.id)),
			Sense::hover(),
		)
		.on_hover_text(method);
	}
}
fn signals(member: &Member) -> Vec<String> {
	let now = time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000;
	let flags = member.flags.unwrap_or(0);
	[
		(
			member.timeout_until.is_some_and(|until| until > now),
			"server-admin-signals-timed-out",
		),
		(
			member.unusual_dm_until.is_some_and(|until| until > now),
			"server-admin-signals-unusual-dm-activity",
		),
		(
			flags & (1 << 7) != 0,
			"server-admin-signals-username-flagged",
		),
		(
			flags & (1 << 10) != 0,
			"server-admin-signals-server-tag-flagged",
		),
		(flags & 1 != 0, "server-admin-signals-rejoined"),
	]
	.into_iter()
	.filter(|(on, _)| *on)
	.map(|(_, label)| translate(label))
	.collect()
}
/// Rows under the real headings while the first members load.
fn pending(ui: &mut egui::Ui, columns: &Columns) {
	use crate::skeleton::{bar, block, custom, visible_count, width_factor};
	let label = translate("server-admin-show-loading");
	let row = crate::skeleton::Row {
		height: ROW,
		avatar: 32.0,
		square: false,
		lines: 2,
		inset: 0.0,
	};
	for index in 0..visible_count(ui, ROW, 12) {
		custom(
			ui,
			if index == 0 { &label } else { "" },
			vec2(ui.available_width(), ROW),
			|painter, rect, fill| {
				let check = Rect::from_center_size(
					pos2(rect.left() + PAD + 9.0, rect.center().y),
					vec2(18.0, 18.0),
				);
				block(painter, fill, check, 5.0);
				let name =
					Rect::from_min_size(rect.min + vec2(CHECK, 0.0), vec2(columns.name - 8.0, ROW));
				crate::skeleton::paint_row(painter, fill, name, row, index);
				let mut left = CHECK + columns.name;
				let account = if columns.account { columns.dates } else { 0.0 };
				for width in [columns.dates, account, columns.method] {
					if width > 0.0 {
						bar(
							painter,
							fill,
							rect.min + vec2(left, ROW * 0.5 - 6.0),
							vec2(width * 0.65 * width_factor(index).max(0.7), 12.0),
						);
					}
					left += width;
				}
			},
		);
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use model::{permissions as p, server_admin::Members};

	fn frame(
		ctx: &egui::Context,
		page: &mut MembersUi,
		state: &mut State,
		events: Vec<egui::Event>,
	) -> Vec<Command> {
		let guild = state.guilds[0].id;
		let mut commands = Vec::new();
		let input = egui::RawInput {
			screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0))),
			events,
			..Default::default()
		};
		ctx.run_ui(input, |ui| {
			let mut host = Host {
				avatars: &mut Avatars::default(),
				profile: &mut Default::default(),
				user_action: &mut None,
				hide_tags: false,
				covered: false,
			};
			page.show(ui, state, guild, &mut host, &mut commands);
		})
		.drop_without_applying_deltas();
		commands
	}
	fn answer(state: &mut State, commands: &[Command], members: Members) -> Query {
		let [
			Command::ServerAdmin {
				guild,
				request,
				action,
			},
		] = commands
		else {
			panic!("one request is sent");
		};
		let Action::LoadMembers(query) = &**action else {
			panic!("the request loads members");
		};
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::ServerAdmin(client_core::server_admin::Event {
				guild: *guild,
				request: *request,
				result: Ok(model::server_admin::Result::Members(members)),
			}),
		});
		query.clone()
	}

	#[test]
	fn pages_past_a_chunk_load_from_its_cursor_and_a_new_filter_starts_over() {
		let ctx = egui::Context::default();
		design::apply(&ctx);
		let mut state = test_support::demo_state();
		state.auth = client_core::auth::AuthState::Authenticated;
		state.gateway_connected = true;
		let guild = state.guilds[0].id;
		let own = state.user.clone().unwrap();
		state.permissions.guilds.insert(
			guild,
			p::Guild {
				id: guild,
				owner: Some(own.id),
				roles: Some(vec![
					model::server_roles::Role {
						id: guild,
						..Default::default()
					}
					.permission_role(),
				]),
				member: None,
			},
		);
		state.permissions.clear_cache();
		let next = Cursor {
			user: Id(1099),
			joined_at: 7,
		};
		let chunk = |first: u64, count: u64, next| Members {
			items: (first..first + count)
				.map(|id| Member {
					user: model::User {
						id: Id(id),
						..own.clone()
					},
					nick: None,
					roles: Vec::new(),
					joined_at: Some(0),
					join_source: None,
					invite_code: None,
					flags: None,
					unusual_dm_until: None,
					timeout_until: None,
				})
				.collect(),
			total: 130,
			next,
			..Members::default()
		};
		let mut page = MembersUi::default();
		let sent = frame(&ctx, &mut page, &mut state, Vec::new());
		assert_eq!(
			answer(&mut state, &sent, chunk(1000, 100, Some(next))).after,
			None
		);
		frame(&ctx, &mut page, &mut state, Vec::new());
		page.page = 3;
		assert!(frame(&ctx, &mut page, &mut state, Vec::new()).is_empty());
		page.selected.insert(Id(1080));
		page.page = 4;
		let sent = frame(&ctx, &mut page, &mut state, Vec::new());
		assert_eq!(
			answer(&mut state, &sent, chunk(1100, 30, None)).after,
			Some(next)
		);
		assert!(
			page.selected.is_empty(),
			"bulk actions only reach members on screen"
		);
		assert!(frame(&ctx, &mut page, &mut state, Vec::new()).is_empty());
		page.query.source = Some(5);
		page.restart();
		let sent = frame(&ctx, &mut page, &mut state, Vec::new());
		let query = answer(&mut state, &sent, chunk(1000, 1, None));
		assert_eq!((query.after, query.source), (None, Some(5)));
	}
}
