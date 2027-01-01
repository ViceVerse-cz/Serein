//! Friends overview using the retained relationship/presence state and existing user actions.
use crate::{
	MessagingUi, design,
	icons::{self, Icon},
	profiles, user_menu,
};
use client_core::{Command, State};
use egui::{Color32, RichText, vec2};
use model::{Id, RichActivity, User};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Friends {
	pub(super) presence_warning_dismissed: Option<u64>,
	tab: Tab,
	query: String,
	username: String,
	outgoing: bool,
	list_key: Option<ListKey>,
	list_query: String,
	list: Box<[model::Id]>,
	#[cfg(feature = "demo")]
	focus_search: bool,
}
#[derive(PartialEq, Eq)]
struct ListKey {
	generation: u64,
	relationships: u64,
	online: Option<(bool, u64)>,
	tab: Tab,
}
#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Tab {
	#[default]
	Online,
	All,
	Pending,
	Restricted,
	Add,
}
impl Friends {
	fn matches(&self, state: &State, user: &model::User, query: &str) -> bool {
		if self.tab == Tab::Online {
			let (status, _, _, _) = profiles::presence(state, user.id, None);
			if !matches!(status, Some("online" | "idle" | "dnd")) {
				return false;
			}
		}
		let username = if self.tab == Tab::Restricted {
			state
				.restricted_user(user.id)
				.map(|(_, name, _)| name.as_str())
		} else {
			state.friend_username(user.id)
		};
		query.is_empty()
			|| user.name.to_lowercase().contains(query)
			|| state.user_display_name(user).to_lowercase().contains(query)
			|| username.is_some_and(|name| name.to_lowercase().contains(query))
	}
	fn sync_list(&mut self, state: &State) -> bool {
		let key = ListKey {
			generation: state.generation,
			relationships: state.relationship_view(),
			online: (self.tab == Tab::Online)
				.then(|| (state.gateway_connected, state.direct_presence_epoch())),
			tab: self.tab,
		};
		if self.list_key.as_ref() == Some(&key) && self.list_query == self.query {
			return false;
		}
		let query = self.query.trim().to_lowercase();
		// ponytail: cold Online builds scan bounded presences; index only if rebuilds warrant it.
		let mut friends: Vec<_> = if self.tab == Tab::Restricted {
			state
				.restricted_users()
				.map(|(user, _, _)| user)
				.filter(|user| self.matches(state, user, &query))
				.collect()
		} else {
			state
				.friends()
				.filter(|user| self.matches(state, user, &query))
				.collect()
		};
		friends.sort_unstable_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
		// At most MAX_RELATIONSHIPS fixed-size IDs (32,000 bytes); no profiles retained.
		self.list = friends.into_iter().map(|user| user.id).collect();
		self.list_query = self.query.clone();
		self.list_key = Some(key);
		true
	}
}
const ACTIVITY_WIDTH: f32 = 290.0;
const MIN_FRIEND_LIST_WIDTH: f32 = 430.0;
const ACTIVITY_ROW: f32 = 72.0;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum VoiceActivity {
	Call,
	Streaming,
}

struct ActiveFriend<'a> {
	user: &'a User,
	activity: Option<&'a RichActivity>,
	voice: Option<VoiceActivity>,
}

fn current_friend_activity(state: &State) -> bool {
	state.gateway_connected
		&& !state.cached_startup
		&& state.user.is_some()
		&& state.friends_known()
		&& (state.demo || state.auth == client_core::auth::AuthState::Authenticated)
}

/// Build one row per visible friend from the two bounded, already-received snapshots.
fn active_friends<'a>(
	state: &'a State,
	voice: &BTreeMap<Id, VoiceActivity>,
) -> Vec<ActiveFriend<'a>> {
	if !current_friend_activity(state) {
		return Vec::new();
	}
	let mut rows = BTreeMap::new();
	for presence in &state.direct_presences {
		if matches!(presence.status.as_deref(), Some("online" | "idle" | "dnd"))
			&& let Some(activity) = presence.activities.first()
			&& let Some(user) = state.friend_for_activity(presence.user)
		{
			rows.insert(
				user.id,
				ActiveFriend {
					user,
					activity: Some(activity),
					voice: None,
				},
			);
		}
	}
	for (&id, &voice) in voice {
		if let Some(user) = state.friend_for_activity(id) {
			rows.entry(id)
				.or_insert(ActiveFriend {
					user,
					activity: None,
					voice: None,
				})
				.voice = Some(voice);
		}
	}
	let mut rows: Vec<_> = rows.into_values().collect();
	rows.sort_unstable_by(|a, b| {
		state
			.user_display_name(a.user)
			.cmp(state.user_display_name(b.user))
			.then(a.user.id.cmp(&b.user.id))
	});
	rows
}

fn friend_voice(state: &State, show_activity: bool) -> (BTreeSet<Id>, BTreeMap<Id, VoiceActivity>) {
	let mut users = BTreeSet::new();
	let mut activity = BTreeMap::new();
	if state.gateway_connected {
		for (guild, person) in profiles::visible_voice_participants(state) {
			users.insert(person.user);
			if show_activity && guild.is_some() {
				let status = activity.entry(person.user).or_insert(VoiceActivity::Call);
				if person.streaming {
					*status = VoiceActivity::Streaming;
				}
			}
		}
	}
	(users, activity)
}

fn active_friend_card(
	ui: &mut egui::Ui,
	state: &State,
	row: &ActiveFriend<'_>,
	height: f32,
	language: crate::i18n::Language,
) {
	let colors = design::palette(ui);
	let (rect, _) =
		ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::hover());
	ui.painter().rect_filled(rect, 8, colors.raised);
	let mut card = ui.new_child(
		egui::UiBuilder::new()
			.max_rect(rect.shrink(10.0))
			.layout(egui::Layout::top_down(egui::Align::Min)),
	);
	card.set_clip_rect(rect.intersect(ui.clip_rect()));
	card.horizontal_top(|ui| {
		let name = state.user_display_name(row.user);
		let (avatar, _) = ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::hover());
		design::paint_avatar(ui, name, 32.0, avatar);
		ui.vertical(|ui| {
			ui.spacing_mut().item_spacing.y = 1.0;
			let text = |ui: &mut egui::Ui, label: RichText, tooltip: &str| {
				ui.add(egui::Label::new(label).truncate().selectable(false))
					.on_hover_text(tooltip);
			};
			text(
				ui,
				design::semibold(ui, name, 14.0).color(colors.text_strong),
				name,
			);
			if let Some(activity) = row.activity {
				let summary = profiles::activity_summary(activity);
				text(
					ui,
					RichText::new(&summary).size(13.0).color(colors.muted),
					&summary,
				);
			}
			if let Some(voice) = row.voice {
				let label = language.text(match voice {
					VoiceActivity::Call => "in-a-call",
					VoiceActivity::Streaming => "voice-live-badge-streaming",
				});
				text(
					ui,
					RichText::new(&label).size(13.0).color(colors.muted),
					&label,
				);
			}
		});
	});
}

impl MessagingUi {
	#[cfg(feature = "demo")]
	pub fn prepare_friends_sample(&mut self) {
		self.friends.tab = Tab::Online;
		self.friends.query.clear();
		self.friends.focus_search = true;
	}
	#[cfg(feature = "demo")]
	pub fn preview_friends_tab(&mut self, tab: &str) {
		self.friends.tab = match tab {
			"all" => Tab::All,
			"pending" => Tab::Pending,
			"blocked" => Tab::Restricted,
			"add" => Tab::Add,
			_ => Tab::Online,
		};
	}
	#[cfg(feature = "demo")]
	pub fn friends_sample_focused(&self, ctx: &egui::Context) -> bool {
		ctx.memory(|memory| memory.has_focus(egui::Id::unique("friends-search")))
	}
	fn add_friend_page(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		let language = self.language;
		egui::Frame::new().inner_margin(24).show(ui, |ui| {
			ui.label(
				design::semibold(ui, language.text("friends-add"), 20.0).color(colors.text_strong),
			);
			ui.add(
				egui::Label::new(
					RichText::new(language.text("friends-add-description"))
						.size(14.0)
						.color(colors.muted),
				)
				.wrap(),
			);
			ui.add_space(16.0);
			design::label(ui, &language.text("friends-username"));
			let busy = state.user_action_pending();
			let enabled = !busy
				&& !self.friends.username.trim().is_empty()
				&& (state.demo
					|| (state.gateway_connected
						&& state.auth == client_core::auth::AuthState::Authenticated));
			let label = if busy {
				language.text("friends-sending")
			} else {
				language.text("friends-send-request")
			};
			let mut send = false;
			let mut field = |ui: &mut egui::Ui, width: f32| {
				ui.allocate_ui(vec2(width, 40.0), |ui| {
					let input = design::input(
						ui,
						egui::TextEdit::singleline(&mut self.friends.username)
							.hint_text(language.text("friends-enter-username"))
							.char_limit(33),
					);
					enabled
						&& input.lost_focus()
						&& ui.input(|input| input.key_pressed(egui::Key::Enter))
				})
				.inner
			};
			let action = |ui: &mut egui::Ui| {
				ui.add_enabled_ui(enabled, |ui| {
					design::button(ui, &label, design::ButtonKind::Primary)
				})
				.inner
				.clicked()
			};
			// The button sits beside the field when it fits and drops below it otherwise.
			let button = 170.0;
			if ui.available_width() >= 360.0 {
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing.x = 8.0;
					send |= field(ui, ui.available_width() - button - 8.0);
					send |= action(ui);
				});
			} else {
				send |= field(ui, ui.available_width());
				ui.add_space(8.0);
				send |= action(ui);
			}
			if send && let Some(command) = state.add_friend(&self.friends.username) {
				commands.push(command);
			}
			if state.demo {
				design::hint(
					ui,
					&crate::i18n::translate(
						"friends-add-friend-page-offline-demo-actions-are-simulated",
					),
				);
			} else if !state.gateway_connected {
				design::hint(ui, &language.text("friends-reconnect"));
			}
			design::hint(ui, &language.text("friends-notes-unsupported"));
			design::divider(ui);
			ui.label(
				design::semibold(ui, language.text("friends-other-places"), 16.0)
					.color(colors.text_strong),
			);
			ui.add(
				egui::Label::new(
					RichText::new(language.text("friends-discover-description"))
						.size(14.0)
						.color(colors.muted),
				)
				.wrap(),
			);
			ui.add_space(8.0);
			ui.hyperlink_to(
				language.text("friends-explore-servers"),
				"https://discord.com/servers",
			);
		});
	}
	fn friend_requests_page(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		let language = self.language;
		let mut resolve = None;
		egui::Frame::new()
			.inner_margin(egui::Margin::symmetric(24, 16))
			.show(ui, |ui| {
				let [incoming, outgoing] = [false, true].map(|outgoing| {
					state
						.pending_friends()
						.filter(|(_, _, incoming)| *incoming != outgoing)
						.count()
				});
				let labels = [
					format!("{} — {incoming}", language.text("friends-incoming")),
					format!("{} — {outgoing}", language.text("friends-outgoing")),
				];
				if let Some(index) = design::segmented(
					ui,
					&[&labels[0], &labels[1]],
					usize::from(self.friends.outgoing),
				) {
					self.friends.outgoing = index == 1;
				}
				ui.add_space(12.0);
				search(
					ui,
					&mut self.friends.query,
					egui::Id::unique("friend-requests-search"),
					&language.text("friends-search-requests"),
				);
				ui.add_space(16.0);
				let query = self.friends.query.trim().to_lowercase();
				let mut rows: Vec<_> = state
					.pending_friends()
					.filter(|(user, name, incoming)| {
						*incoming != self.friends.outgoing
							&& (user.name.to_lowercase().contains(&query)
								|| name.to_lowercase().contains(&query))
					})
					.collect();
				rows.sort_unstable_by(|a, b| a.0.name.cmp(&b.0.name).then(a.0.id.cmp(&b.0.id)));
				if rows.is_empty() {
					let title = if !state.friend_requests_known() {
						language.text("friends-requests-unavailable")
					} else if !query.is_empty() {
						language.text("friends-no-request-search")
					} else if self.friends.outgoing {
						language.text("friends-no-outgoing")
					} else {
						language.text("friends-no-incoming")
					};
					let detail = if query.is_empty() {
						language.text("friends-new-requests")
					} else {
						language.text("friends-try-different")
					};
					design::empty_state(ui, Icon::People, &title, &detail);
					return;
				}
				section_label(
					ui,
					design::eyebrow(
						ui,
						format!(
							"{} — {}",
							if self.friends.outgoing {
								language.text("friends-outgoing")
							} else {
								language.text("friends-incoming")
							},
							rows.len()
						),
						colors.muted,
					),
				);
				ui.add_space(8.0);
				ui.spacing_mut().item_spacing.y = 0.0;
				let enabled =
					!state.user_action_pending() && (state.demo || state.gateway_connected);
				let mut after_hot = false;
				self.scroll
					.attach(
						ui,
						"friend-requests",
						egui::ScrollArea::vertical().auto_shrink([false, false]),
					)
					.show_rows(ui, ROW, rows.len(), |ui, range| {
						for (user, name, incoming) in &rows[range] {
							ui.push_id(user.id.0, |ui| {
								// Requests have no conversation to open, so the row opens the
								// profile like member lists; the round buttons stay on top.
								let (rect, response, hot) =
									person_row(ui, after_hot, egui::Sense::click());
								after_hot = hot;
								let response =
									response.on_hover_cursor(egui::CursorIcon::PointingHand);
								response.widget_info(|| {
									egui::WidgetInfo::labeled(egui::Role::Button, true, &user.name)
								});
								self.profile.person_click(ui, &response, None, user);
								user_menu::show(
									&response,
									state,
									user,
									user_menu::Place::Nowhere,
									&mut self.profile,
									&mut self.user_action,
								);
								let actions = if *incoming { 2 } else { 1 };
								let layout = RowLayout::new(rect, actions);
								self.avatars.show_plain(
									&mut ui
										.new_child(egui::UiBuilder::new().max_rect(layout.avatar)),
									user,
									40.0,
									state.demo,
								);
								let mut text =
									ui.new_child(egui::UiBuilder::new().max_rect(layout.text));
								text.spacing_mut().item_spacing.y = 1.0;
								text.add(
									egui::Label::new(
										design::semibold(ui, state.user_display_name(user), 15.0)
											.color(colors.text_strong),
									)
									.truncate(),
								);
								text.add(
									egui::Label::new(
										RichText::new(if *incoming {
											format!(
												"{name} · {}",
												language.text("friends-incoming-request")
											)
										} else {
											format!(
												"{name} · {}",
												language.text("friends-outgoing-request")
											)
										})
										.size(13.0)
										.color(colors.muted),
									)
									.truncate(),
								);
								let mut row = ui.new_child(
									egui::UiBuilder::new()
										.max_rect(layout.actions)
										.layout(egui::Layout::left_to_right(egui::Align::Center)),
								);
								row.spacing_mut().item_spacing.x = ACTION_GAP;
								row.add_enabled_ui(enabled, |ui| {
									ui.spacing_mut().item_spacing.x = ACTION_GAP;
									let reject_label = language.text(if *incoming {
										"friends-decline-request"
									} else {
										"friends-cancel-request"
									});
									if *incoming
										&& round_action(
											ui,
											Icon::Check,
											&language.text("friends-accept-request"),
											colors.positive,
										)
										.clicked()
									{
										resolve = Some((user.id, true));
									}
									if round_action(ui, Icon::Close, &reject_label, colors.danger)
										.clicked()
									{
										resolve = Some((user.id, false));
									}
								});
							});
						}
					});
			});
		if let Some((user, accept)) = resolve
			&& let Some(command) = state.resolve_friend_request(user, accept)
		{
			commands.push(command);
		}
	}
	fn active_now_panel(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		voice: &BTreeMap<Id, VoiceActivity>,
	) {
		let colors = design::palette(ui);
		let language = self.language;
		let rows = active_friends(state, voice);
		egui::Panel::right("friends-active-now")
			.resizable(false)
			.exact_size(ACTIVITY_WIDTH)
			.frame(egui::Frame::new().inner_margin(egui::Margin::same(16)))
			.show(ui, |ui| {
				section_label(
					ui,
					design::semibold(ui, language.text("friends-active-now"), 19.0)
						.color(colors.text_strong),
				);
				ui.add_space(12.0);
				if rows.is_empty() {
					let key = if current_friend_activity(state)
						&& !state.startup_warnings.presence
						&& state.direct_presence_complete()
						&& state.friend_activity_relationships_known()
					{
						"friends-no-activity"
					} else {
						"friends-activity-unavailable"
					};
					ui.add(
						egui::Label::new(RichText::new(language.text(key)).color(colors.muted))
							.wrap(),
					);
					return;
				}
				let row_height =
					ACTIVITY_ROW.max(3.0 * ui.text_style_height(&egui::TextStyle::Body) + 24.0);
				self.scroll
					.attach(
						ui,
						"friends-active-now-scroll",
						egui::ScrollArea::vertical(),
					)
					.show_rows(ui, row_height, rows.len(), |ui, range| {
						for row in &rows[range] {
							ui.push_id(row.user.id.0, |ui| {
								active_friend_card(ui, state, row, row_height, language);
							});
						}
					});
			});
	}

	/// Draws the Friends page: its tabs with the incoming request count on Pending, the selected
	/// list and its actions.
	pub(super) fn friends_page(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		let language = self.language;
		egui::Frame::new()
			.inner_margin(egui::Margin::symmetric(16, 8))
			.show(ui, |ui| {
				ui.horizontal_wrapped(|ui| {
					ui.set_min_height(32.0);
					ui.spacing_mut().item_spacing.x = 8.0;
					icons::inline(ui, Icon::People, 20.0, colors.muted);
					ui.label(
						design::semibold(ui, language.text("friends"), 16.0)
							.color(colors.text_strong),
					);
					let (rule, _) = ui.allocate_exact_size(vec2(17.0, 24.0), egui::Sense::hover());
					ui.painter().vline(
						rule.center().x,
						rule.y_range(),
						egui::Stroke::new(1.0, colors.border),
					);
					for (tab, title) in [
						(Tab::Online, language.text("friends-online")),
						(Tab::All, language.text("friends-all")),
						(Tab::Pending, language.text("friends-pending")),
						(Tab::Restricted, language.text("friends-blocked-ignored")),
						(Tab::Add, language.text("friends-add")),
					] {
						let count = (tab == Tab::Pending)
							.then(|| {
								state
									.pending_friends()
									.filter(|(_, _, incoming)| *incoming)
									.count()
							})
							.filter(|count| {
								*count > 0
									&& !crate::interface_tweaks::on(
										ui.ctx(),
										extensions::InterfaceTweak::HiddenRequestCounts,
									)
							});
						if header_tab(ui, &title, count, self.friends.tab == tab, tab == Tab::Add)
							.clicked()
							&& self.friends.tab != tab
						{
							self.friends.tab = tab;
							self.friends.query.clear();
						}
					}
					if !self.shows_title_bar() {
						ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
							self.inbox.button(ui, state)
						});
					}
				});
			});
		ui.separator();
		if matches!(self.friends.tab, Tab::Online | Tab::All)
			&& state.gateway_connected
			&& state.startup_warnings.presence
			&& self.friends.presence_warning_dismissed != Some(state.generation)
		{
			egui::Frame::new()
				.inner_margin(egui::Margin::symmetric(24, 8))
				.show(ui, |ui| {
					ui.horizontal_top(|ui| {
						icons::inline(ui, Icon::ShieldWarning, 18.0, colors.warning);
						ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
							if icons::button(
								ui,
								Icon::Close,
								22.0,
								&language.text("friends-dismiss-warning"),
							)
							.clicked()
							{
								self.friends.presence_warning_dismissed = Some(state.generation);
							}
							ui.with_layout(egui::Layout::left_to_right(egui::Align::TOP), |ui| {
								ui.add(
									egui::Label::new(language.text("friends-status-warning"))
										.wrap(),
								);
							});
						});
					});
				});
		}
		if self.friends.tab == Tab::Add {
			self.add_friend_page(ui, state, commands);
			return;
		}
		if self.friends.tab == Tab::Pending {
			self.friend_requests_page(ui, state, commands);
			return;
		}
		let show_activity = matches!(self.friends.tab, Tab::Online | Tab::All)
			&& ui.available_width() >= ACTIVITY_WIDTH + MIN_FRIEND_LIST_WIDTH;
		let (voice_users, voice) = friend_voice(state, show_activity);
		if show_activity {
			self.active_now_panel(ui, state, &voice);
		}
		let mut selected = None;
		egui::Frame::new()
			.inner_margin(egui::Margin::symmetric(24, 16))
			.show(ui, |ui| {
				let search = search(
					ui,
					&mut self.friends.query,
					egui::Id::unique("friends-search"),
					&language.text("friends-search"),
				);
				#[cfg(feature = "demo")]
				if std::mem::take(&mut self.friends.focus_search) {
					search.request_focus();
				}
				#[cfg(not(feature = "demo"))]
				let _ = search;
				ui.add_space(20.0);
				self.friends.sync_list(state);
				section_label(
					ui,
					design::eyebrow(
						ui,
						format!(
							"{} \u{2014} {}",
							match self.friends.tab {
								Tab::All => language.text("friends-all-heading"),
								Tab::Restricted => language.text("friends-blocked-heading"),
								_ => language.text("friends-online"),
							},
							self.friends.list.len()
						),
						colors.muted,
					),
				);
				ui.add_space(8.0);
				ui.spacing_mut().item_spacing.y = 0.0;
				if self.friends.list.is_empty() {
					let searching = !self.friends.query.trim().is_empty();
					let title =
						if self.friends.tab == Tab::Restricted && !state.restricted_users_known() {
							language.text("friends-blocked-unavailable")
						} else if self.friends.tab != Tab::Restricted && !state.friends_known() {
							language.text("friends-unavailable")
						} else if searching {
							language.text(if self.friends.tab == Tab::Restricted {
								"friends-no-blocked-search"
							} else {
								"friends-no-search"
							})
						} else if self.friends.tab == Tab::Restricted {
							language.text("friends-no-blocked")
						} else if self.friends.tab == Tab::All {
							language.text("friends-none-yet")
						} else {
							language.text("friends-none-online")
						};
					let detail = if searching {
						language.text("friends-try-different")
					} else if self.friends.tab == Tab::Restricted {
						language.text("friends-blocked-help")
					} else {
						language.text("friends-add-help")
					};
					design::empty_state(
						ui,
						if self.friends.tab == Tab::Restricted {
							Icon::ShieldWarning
						} else {
							Icon::People
						},
						&title,
						&detail,
					);
					return;
				}
				let mut after_hot = false;
				self.scroll
					.attach(
						ui,
						if self.friends.tab == Tab::Restricted {
							"restricted-users"
						} else {
							"friends-list"
						},
						egui::ScrollArea::vertical().auto_shrink([false, false]),
					)
					.show_rows(ui, ROW, self.friends.list.len(), |ui, range| {
						for index in range {
							let restricted = (self.friends.tab == Tab::Restricted)
								.then(|| state.restricted_user(self.friends.list[index]))
								.flatten();
							let user = restricted
								.map(|(user, _, _)| user)
								.or_else(|| state.friend(self.friends.list[index]));
							let Some(user) = user else {
								continue;
							};
							ui.push_id(user.id.0, |ui| {
								let (status, custom, activities, clients) = if restricted.is_some()
								{
									(None, None, &[][..], model::ClientPlatforms::default())
								} else {
									let (status, custom, activities, clients) =
										profiles::presence(state, user.id, None);
									(
										profiles::shown_status(state, user.id, status),
										custom,
										activities,
										clients,
									)
								};
								let dm = restricted
									.is_none()
									.then(|| {
										state.channels.iter().find(|c| {
											c.guild.is_none()
												&& c.kind == 1
												&& c.recipients.iter().any(|u| u.id == user.id)
										})
									})
									.flatten();
								let can_message = restricted.is_none()
									&& (dm.is_some()
										|| (!state.user_action_pending()
											&& (state.demo
												|| (state.gateway_connected
													&& state.auth == client_core::auth::AuthState::Authenticated))));
								let (rect, response, hot) =
									person_row(ui, after_hot, egui::Sense::click());
								after_hot = hot;
								let response = if can_message {
									response.on_hover_cursor(egui::CursorIcon::PointingHand)
								} else {
									response
								};
								response.widget_info(|| {
									egui::WidgetInfo::labeled(
										egui::Role::Button,
										can_message,
										&user.name,
									)
								});
								if can_message && response.clicked() {
									selected = Some(user.id);
								}
								user_menu::show(
									&response,
									state,
									user,
									user_menu::Place::Nowhere,
									&mut self.profile,
									&mut self.user_action,
								);
								let layout =
									RowLayout::new(rect, if restricted.is_none() { 2 } else { 1 });
								let avatar = self.avatars.show_plain(
									&mut ui
										.new_child(egui::UiBuilder::new().max_rect(layout.avatar)),
									user,
									40.0,
									state.demo,
								);
								if let Some(status) = status {
									profiles::presence_badge(
										ui,
										avatar.rect,
										status,
										clients,
										if hot { colors.hover } else { colors.chat },
									);
								}
								let mut text = ui.new_child(
									egui::UiBuilder::new()
										.max_rect(layout.text)
										.layout(egui::Layout::top_down(egui::Align::Min)),
								);
								text.spacing_mut().item_spacing.y = 1.0;
								text.spacing_mut().interact_size.y = 0.0;
								text.horizontal(|ui| {
									ui.spacing_mut().item_spacing.x = 6.0;
									ui.add(
										egui::Label::new(
											design::semibold(
												ui,
												state.user_display_name(user),
												15.0,
											)
											.color(colors.text_strong),
										)
										.truncate()
										.selectable(false),
									);
									let username = restricted
										.map(|(_, name, _)| name.as_str())
										.or_else(|| state.friend_username(user.id));
									if hot && let Some(username) = username {
										ui.add(
											egui::Label::new(
												RichText::new(username)
													.size(13.0)
													.color(colors.muted),
											)
											.truncate()
											.selectable(false),
										);
									}
								});
								let subtitle = restricted
									.map(|(_, _, ignored)| {
										language.text(if *ignored {
											"friends-ignored"
										} else {
											"friends-blocked"
										})
									})
									.or_else(|| profiles::subtitle(custom, activities))
									.unwrap_or_else(|| {
										status.map_or_else(
											|| language.text("friends-presence-unavailable"),
											|status| profiles::presence_label(status).to_owned(),
										)
									});
								text.horizontal(|ui| {
									ui.spacing_mut().item_spacing.x = 4.0;
									profiles::voice_badge(
										ui,
										restricted.is_none() && voice_users.contains(&user.id),
										true,
									);
									if let Some(activity) = activities.first() {
										icons::inline(
											ui,
											if activity.kind == 2 {
												Icon::Spotify
											} else {
												Icon::GameController
											},
											14.0,
											colors.positive,
										);
									}
									ui.add(
										egui::Label::new(
											RichText::new(&subtitle).size(13.0).color(colors.muted),
										)
										.truncate()
										.selectable(false),
									)
									.on_hover_text(&subtitle);
								});
								let mut actions = ui.new_child(
									egui::UiBuilder::new()
										.max_rect(layout.actions)
										.layout(egui::Layout::left_to_right(egui::Align::Center)),
								);
								actions.spacing_mut().item_spacing.x = ACTION_GAP;
								if restricted.is_none() {
									let message = actions
										.add_enabled_ui(can_message, |ui| {
											round_action(
												ui,
												Icon::Threads,
												&language.text("friends-message"),
												colors.text_strong,
											)
										})
										.inner;
									if message.clicked() {
										selected = Some(user.id);
									}
								}
								let more = round_action(
									&mut actions,
									Icon::More,
									&language.text("friends-more"),
									colors.text_strong,
								);
								crate::menu::dropdown_end(&more, |ui| {
									user_menu::contents_inner(
										ui,
										state,
										user,
										user_menu::Place::Nowhere,
										&mut self.profile,
										&mut self.user_action,
										None,
									)
								});
							});
						}
					});
			});
		if let Some(user) = selected
			&& let Some(command) = state.open_friend_dm(user)
		{
			commands.push(command);
		}
	}
}

/// List heading aligned with the row content inset.
fn section_label(ui: &mut egui::Ui, text: RichText) {
	ui.horizontal(|ui| {
		ui.spacing_mut().interact_size.y = 0.0;
		ui.add_space(10.0);
		ui.label(text);
	});
}

/// Row height shared by the friend, request and restricted lists.
const ROW: f32 = 62.0;
const ACTION: f32 = 36.0;
const ACTION_GAP: f32 = 10.0;

/// Avatar, text and right-aligned action slots inside one person row.
struct RowLayout {
	avatar: egui::Rect,
	text: egui::Rect,
	actions: egui::Rect,
}
impl RowLayout {
	fn new(rect: egui::Rect, actions: usize) -> Self {
		let inner = rect.shrink2(vec2(10.0, 0.0));
		let width = actions as f32 * ACTION + actions.saturating_sub(1) as f32 * ACTION_GAP;
		let actions = egui::Rect::from_min_max(
			egui::pos2(inner.right() - width, rect.center().y - ACTION / 2.0),
			egui::pos2(inner.right(), rect.center().y + ACTION / 2.0),
		);
		Self {
			avatar: egui::Rect::from_min_size(
				egui::pos2(inner.left(), rect.center().y - 20.0),
				vec2(40.0, 40.0),
			),
			text: egui::Rect::from_min_max(
				egui::pos2(inner.left() + 52.0, rect.center().y - 19.0),
				egui::pos2(
					(actions.left() - 12.0).max(inner.left() + 53.0),
					rect.center().y + 21.0,
				),
			),
			actions,
		}
	}
}

/// Full-width person row with a rounded hover fill and inset dividers that step aside for
/// the hovered row. Returns whether the row is hot so the next row can hide its divider.
fn person_row(
	ui: &mut egui::Ui,
	after_hot: bool,
	sense: egui::Sense,
) -> (egui::Rect, egui::Response, bool) {
	let colors = design::palette(ui);
	let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), sense);
	let hot = response.contains_pointer() || response.has_focus();
	if hot {
		ui.painter()
			.rect_filled(rect, 8, design::row_highlight(ui, colors.hover, 1.0));
	} else if !after_hot {
		ui.painter().hline(
			egui::Rangef::new(rect.left() + 10.0, rect.right() - 10.0),
			rect.top(),
			egui::Stroke::new(1.0, colors.border),
		);
	}
	(rect, response, hot)
}

/// Round row action; `tint` colours the glyph while hovered.
fn round_action(ui: &mut egui::Ui, icon: Icon, label: &str, tint: Color32) -> egui::Response {
	let colors = design::palette(ui);
	let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(ACTION), egui::Sense::click());
	let enabled = ui.is_enabled();
	let hot = enabled && (response.hovered() || response.has_focus());
	let painter = ui.painter();
	painter.circle_filled(
		rect.center(),
		ACTION / 2.0,
		if hot {
			design::mix(colors.base, colors.text, 0.08)
		} else {
			design::glass(ui, colors.base).0
		},
	);
	if response.has_focus() {
		painter.circle_stroke(
			rect.center(),
			ACTION / 2.0 + 1.0,
			egui::Stroke::new(2.0, colors.accent),
		);
	}
	icons::paint(
		painter,
		icon,
		egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(18.0)),
		if !enabled {
			colors.muted.gamma_multiply(0.5)
		} else if hot {
			tint
		} else {
			colors.text
		},
	);
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
	response.on_hover_text(label)
}

/// Pill tab in the friends header; `accent` is the filled Add Friend call to action.
pub(super) fn header_tab(
	ui: &mut egui::Ui,
	title: &str,
	count: Option<usize>,
	selected: bool,
	accent: bool,
) -> egui::Response {
	let colors = design::palette(ui);
	let font = egui::FontId::new(
		14.0,
		if accent && !selected {
			design::ink_family(
				ui,
				design::Weight::Medium,
				colors.accent_text,
				colors.accent,
			)
		} else {
			design::medium_family(ui.ctx())
		},
	);
	let galley = ui
		.painter()
		.layout_no_wrap(title.to_owned(), font, Color32::WHITE);
	let badge = count.map(|count| {
		ui.painter().layout_no_wrap(
			count.min(99).to_string(),
			egui::FontId::new(11.0, design::semibold_family(ui.ctx())),
			Color32::WHITE,
		)
	});
	let badge_width = badge.as_ref().map_or(0.0, |b| b.size().x.max(8.0) + 14.0);
	let (rect, response) = ui.allocate_exact_size(
		vec2(galley.size().x + 20.0 + badge_width, 30.0),
		egui::Sense::click(),
	);
	let hot = response.hovered() || response.has_focus();
	let (fill, text) = if accent && selected {
		(colors.accent.gamma_multiply(0.18), colors.accent)
	} else if accent {
		(
			if hot {
				colors.accent.linear_multiply(1.1)
			} else {
				colors.accent
			},
			colors.accent_text,
		)
	} else if selected {
		(colors.selected, colors.text_strong)
	} else if hot {
		(colors.hover, colors.text)
	} else {
		(Color32::TRANSPARENT, colors.muted)
	};
	let painter = ui.painter();
	painter.rect_filled(rect, 6, fill);
	if response.has_focus() {
		painter.rect_stroke(
			rect.expand(1.0),
			7,
			egui::Stroke::new(2.0, colors.accent),
			egui::StrokeKind::Outside,
		);
	}
	let left = rect.left() + 10.0;
	painter.galley_with_override_text_color(
		egui::pos2(left, rect.center().y - galley.size().y / 2.0),
		galley.clone(),
		text,
	);
	if let Some(badge) = badge {
		let pill = egui::Rect::from_center_size(
			egui::pos2(
				left + galley.size().x + 6.0 + badge_width / 2.0 - 3.0,
				rect.center().y,
			),
			vec2(badge.size().x.max(8.0) + 8.0, 16.0),
		);
		painter.rect_filled(pill, 8, colors.badge_fill());
		painter.galley_with_override_text_color(
			pill.center() - badge.size() / 2.0,
			badge,
			Color32::WHITE,
		);
	}
	response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, selected, title));
	response
}

/// Rounded search field with a trailing search glyph that becomes a clear button.
fn search(ui: &mut egui::Ui, query: &mut String, id: egui::Id, hint: &str) -> egui::Response {
	let colors = design::palette(ui);
	let frame = egui::Frame::new()
		.fill(design::glass(ui, colors.base).0)
		.corner_radius(8)
		.inner_margin(egui::Margin::symmetric(12, 6))
		.show(ui, |ui| {
			ui.horizontal(|ui| {
				let edit = ui.add(
					egui::TextEdit::singleline(query)
						.id(id)
						.hint_text(hint)
						.char_limit(128)
						.frame(egui::Frame::NONE)
						.desired_width((ui.available_width() - 30.0).max(40.0)),
				);
				ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
					if query.is_empty() {
						icons::inline(ui, Icon::Search, 18.0, colors.muted);
					} else if icons::button(
						ui,
						Icon::Close,
						22.0,
						&crate::i18n::translate("friends-search-clear-search"),
					)
					.clicked()
					{
						query.clear();
					}
				});
				edit
			})
			.inner
		});
	let edit = frame.inner;
	ui.painter().rect_stroke(
		frame.response.rect,
		8,
		if edit.has_focus() {
			egui::Stroke::new(2.0, colors.accent)
		} else {
			egui::Stroke::new(1.0, colors.border)
		},
		egui::StrokeKind::Inside,
	);
	edit
}

#[cfg(test)]
mod tests {
	use super::*;
	use client_core::{Envelope, Event, user_actions::Event as Relationship};
	use model::{Id, Patch};

	fn apply(state: &mut State, event: Event) {
		state.apply(Envelope {
			generation: state.generation,
			event,
		});
	}

	#[test]
	fn activity_groups_each_friend_and_rechecks_visibility() {
		let mut state = test_support::friends_demo_state();
		let voice = friend_voice(&state, true).1;
		assert_eq!(voice.get(&Id(1002)), Some(&VoiceActivity::Streaming));
		let rows = active_friends(&state, &voice);
		let casey = rows.iter().find(|row| row.user.id == Id(1002)).unwrap();
		assert_eq!(casey.voice, Some(VoiceActivity::Streaming));
		assert!(casey.activity.is_some());
		assert_eq!(rows.iter().filter(|row| row.user.id == Id(1002)).count(), 1);
		assert!(rows.iter().any(|row| row.user.id == Id(1004)
			&& row.activity.is_none()
			&& row.voice == Some(VoiceActivity::Call)));
		assert!(!rows.iter().any(|row| row.user.id == Id(1005)));

		use model::permissions as p;
		let allowed = test_support::permission_snapshot(&state);
		let mut denied = test_support::permission_snapshot(&state);
		denied
			.channels
			.iter_mut()
			.find(|channel| channel.id == Id(25))
			.unwrap()
			.overwrites = Some(vec![p::Overwrite {
			id: Id(10),
			kind: 0,
			allow: 0,
			deny: p::VIEW_CHANNEL,
		}]);
		state.permissions.replace(denied).unwrap();
		assert!(state.channel(Id(25)).is_some() && !state.can_view(Id(25)));
		assert!(!friend_voice(&state, true).1.contains_key(&Id(1002)));
		state.permissions.replace(allowed).unwrap();

		let nonfriend = Id(2);
		assert!(state.friend(nonfriend).is_none());
		let demo_activity = state.presence_for(Id(1001)).unwrap().activities.clone();
		apply(
			&mut state,
			Event::DirectPresence(vec![client_core::presence::Update {
				user: nonfriend,
				avatar: Patch::Absent,
				status: Patch::Value("online".into()),
				custom_status: Patch::Absent,
				activities: Patch::Value(demo_activity),
				clients: Patch::Absent,
			}]),
		);
		assert!(!state.presence_for(nonfriend).unwrap().activities.is_empty());
		assert!(
			!active_friends(&state, &friend_voice(&state, true).1)
				.iter()
				.any(|row| row.user.id == nonfriend)
		);

		let ignored = state.friend(Id(1002)).unwrap().clone();
		apply(
			&mut state,
			Event::UserAction(Relationship::Restriction {
				user: ignored.id,
				ignored: Some(true),
				profile: Some((ignored, "casey.synthetic".into())),
			}),
		);
		assert!(
			!active_friends(&state, &friend_voice(&state, true).1)
				.iter()
				.any(|row| row.user.id == Id(1002))
		);

		let Command::UserAction {
			action, request, ..
		} = state.set_user_ignored(Id(1002), false).unwrap()
		else {
			panic!("expected an unignore request");
		};
		assert_eq!(state.user_ignored(Id(1002)), Some(false));
		assert!(state.friend_for_activity(Id(1002)).is_none());
		apply(
			&mut state,
			Event::UserAction(Relationship::Written {
				action,
				request,
				result: Err(client_core::auth::Failure::Network),
			}),
		);
		assert!(state.friend_for_activity(Id(1002)).is_none());

		apply(
			&mut state,
			Event::DirectPresence(vec![client_core::presence::Update {
				user: Id(1001),
				avatar: Patch::Absent,
				status: Patch::Value("offline".into()),
				custom_status: Patch::Absent,
				activities: Patch::Absent,
				clients: Patch::Absent,
			}]),
		);
		assert!(
			!active_friends(&state, &friend_voice(&state, true).1)
				.iter()
				.any(|row| row.user.id == Id(1001))
		);
		state.cached_startup = true;
		assert!(active_friends(&state, &friend_voice(&state, true).1).is_empty());
		state.cached_startup = false;
		apply(&mut state, Event::Disconnected);
		assert!(active_friends(&state, &friend_voice(&state, true).1).is_empty());
	}

	#[test]
	fn active_now_refreshes_while_the_online_list_stays_cached() {
		let mut state = test_support::friends_demo_state();
		let user = Id(1001);
		let mut friends = Friends::default();
		assert!(friends.sync_list(&state));
		let epoch = state.direct_presence_epoch();
		let mut activity = state.presence_for(user).unwrap().activities[0].clone();
		activity.name = "Synthetic replacement game".into();
		let replace = |state: &mut State, activities| {
			apply(
				state,
				Event::DirectPresence(vec![client_core::presence::Update {
					user,
					avatar: Patch::Absent,
					status: Patch::Absent,
					custom_status: Patch::Absent,
					activities: Patch::Value(activities),
					clients: Patch::Absent,
				}]),
			)
		};

		replace(&mut state, vec![activity.clone()]);
		assert_eq!(state.direct_presence_epoch(), epoch);
		assert!(!friends.sync_list(&state));
		assert_eq!(
			active_friends(&state, &friend_voice(&state, true).1)
				.into_iter()
				.find(|row| row.user.id == user)
				.and_then(|row| row.activity),
			Some(&activity),
		);

		replace(&mut state, Vec::new());
		assert_eq!(state.direct_presence_epoch(), epoch);
		assert!(!friends.sync_list(&state));
		assert!(
			!active_friends(&state, &friend_voice(&state, true).1)
				.iter()
				.any(|row| row.user.id == user)
		);
	}

	#[test]
	fn private_voice_keeps_the_existing_badge_without_an_activity_card() {
		let mut state = test_support::friends_demo_state();
		let channel = Id(22);
		let friend = state.channel(channel).unwrap().recipients[0].clone();
		let user = friend.id;
		apply(
			&mut state,
			Event::UserAction(Relationship::Friend {
				user,
				friend: true,
				profile: Some((friend, "existing.synthetic".into())),
			}),
		);
		assert!(state.friend_for_activity(user).is_some());
		let mut participant = state.voice.roster[0].participant;
		participant.user = user;
		state.apply_voice(client_core::voice::Event::Call {
			channel,
			ringing: None,
			participants: Some(vec![participant]),
			unavailable: false,
		});
		assert!(
			state
				.voice
				.dm_participants(channel)
				.iter()
				.any(|p| p.user == user)
		);
		let (badges, activity) = friend_voice(&state, true);
		assert!(badges.contains(&user));
		assert!(!activity.contains_key(&user));
		assert!(
			!active_friends(&state, &activity)
				.iter()
				.any(|row| row.user.id == user)
		);
	}

	#[test]
	fn friends_page_exposes_activity_only_in_wide_overviews() {
		let language = crate::i18n::Language::English;
		let title = language.text("friends-active-now");
		let unavailable = language.text("friends-activity-unavailable");
		let streaming = language.text("voice-live-badge-streaming");
		for (width, tab, connected, show_panel) in [
			(950.0, Tab::Online, true, true),
			(950.0, Tab::All, false, true),
			(580.0, Tab::Online, true, false),
			(950.0, Tab::Pending, true, false),
		] {
			let ctx = egui::Context::default();
			ctx.enable_accesskit();
			design::apply(&ctx);
			ctx.all_styles_mut(|style| {
				style
					.text_styles
					.get_mut(&egui::TextStyle::Body)
					.unwrap()
					.size = 24.0;
			});
			let mut view = MessagingUi {
				language,
				..Default::default()
			};
			view.friends.tab = tab;
			let mut state = test_support::friends_demo_state();
			if !connected {
				apply(&mut state, Event::Disconnected);
			}
			let mut commands = Vec::new();
			let mut output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						vec2(width, 640.0),
					)),
					..Default::default()
				},
				|ui| view.friends_page(ui, &mut state, &mut commands),
			);
			let nodes = output
				.platform_output
				.accesskit_update
				.take()
				.unwrap()
				.nodes;
			output.drop_without_applying_deltas();
			let shown = |text: &str| {
				nodes
					.iter()
					.any(|(_, node)| node.label().or_else(|| node.value()) == Some(text))
			};
			assert_eq!(shown(&title), show_panel);
			assert_eq!(shown(&unavailable), show_panel && !connected);
			assert_eq!(shown(&streaming), show_panel && connected);
			assert!(commands.is_empty());
		}
	}

	#[test]
	fn active_now_distinguishes_an_unavailable_relationship_snapshot_from_no_activity() {
		let language = crate::i18n::Language::English;
		for known in [false, true] {
			let mut state = test_support::friends_demo_state();
			state.demo = false;
			let entries = if known {
				state.direct_presences.clear();
				state.voice.roster.clear();
				Vec::new()
			} else {
				(0..=client_core::user_actions::MAX_RELATIONSHIPS)
					.map(|id| (Id(10_000 + id as u64), false))
					.collect()
			};
			apply(
				&mut state,
				Event::UserAction(Relationship::Relationships(Some(entries))),
			);
			assert!(state.friends_known() && state.restricted_users_known());
			assert!(state.direct_presence_complete() && !state.startup_warnings.presence);
			assert_eq!(state.user_blocked(Id(1001)), known.then_some(false));

			let ctx = egui::Context::default();
			ctx.enable_accesskit();
			design::apply(&ctx);
			let mut view = MessagingUi {
				language,
				..Default::default()
			};
			let mut output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						vec2(950.0, 640.0),
					)),
					..Default::default()
				},
				|ui| view.friends_page(ui, &mut state, &mut Vec::new()),
			);
			let nodes = output
				.platform_output
				.accesskit_update
				.take()
				.unwrap()
				.nodes;
			output.drop_without_applying_deltas();
			let key = if known {
				"friends-no-activity"
			} else {
				"friends-activity-unavailable"
			};
			let expected = language.text(key);
			assert!(
				nodes.iter().any(|(_, node)| {
					node.label().or_else(|| node.value()) == Some(expected.as_str())
				}),
				"missing {key} with known={known}"
			);
		}
	}

	#[test]
	fn active_now_waits_for_pending_friend_blocks_and_ignores_before_reporting_empty() {
		fn fixture() -> State {
			let mut state = test_support::friends_demo_state();
			state.demo = false;
			apply(
				&mut state,
				Event::UserAction(Relationship::Relationships(Some(Vec::new()))),
			);
			state.direct_presences.retain(|p| p.user == Id(1001));
			state.voice.roster.clear();
			state
		}
		fn assert_empty_label(state: &mut State, expected: Option<&str>) {
			let language = crate::i18n::Language::English;
			let ctx = egui::Context::default();
			ctx.enable_accesskit();
			design::apply(&ctx);
			let mut view = MessagingUi {
				language,
				..Default::default()
			};
			let mut output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						vec2(950.0, 640.0),
					)),
					..Default::default()
				},
				|ui| view.friends_page(ui, state, &mut Vec::new()),
			);
			let nodes = output
				.platform_output
				.accesskit_update
				.take()
				.unwrap()
				.nodes;
			output.drop_without_applying_deltas();
			for key in ["friends-no-activity", "friends-activity-unavailable"] {
				let label = language.text(key);
				let shown = nodes
					.iter()
					.any(|(_, node)| node.label().or_else(|| node.value()) == Some(label.as_str()));
				assert_eq!(
					shown,
					expected == Some(key),
					"unexpected visibility for {key}"
				);
			}
		}

		for (ignore, outcome) in [
			(true, Some(Ok(()))),
			(true, Some(Err(client_core::auth::Failure::Network))),
			(false, None),
		] {
			let mut state = fixture();
			let user = Id(1001);
			assert!(state.friend_for_activity(user).is_some());
			let pending = if ignore {
				state.set_user_ignored(user, true)
			} else {
				state.set_user_blocked(user, true)
			};
			let Some(Command::UserAction {
				action, request, ..
			}) = pending
			else {
				panic!("expected an account write");
			};
			assert!(active_friends(&state, &friend_voice(&state, true).1).is_empty());
			assert_empty_label(&mut state, Some("friends-activity-unavailable"));
			let committed = outcome == Some(Ok(()));
			if let Some(result) = outcome {
				apply(
					&mut state,
					Event::UserAction(Relationship::Written {
						action,
						request,
						result,
					}),
				);
			} else {
				apply(&mut state, Event::Disconnected);
				apply(&mut state, Event::Resumed);
			}
			assert!(!state.user_action_pending());
			assert_eq!(
				active_friends(&state, &friend_voice(&state, true).1).len(),
				usize::from(!committed)
			);
			assert_empty_label(&mut state, committed.then_some("friends-no-activity"));
		}

		for nonfriend in [true, false] {
			let mut state = fixture();
			state.direct_presences.clear();
			let pending = if nonfriend {
				state.set_user_blocked(Id(2), true)
			} else {
				state.set_friend_nickname(Id(1001), "Local nickname".into())
			};
			assert!(pending.is_some());
			assert_empty_label(&mut state, Some("friends-no-activity"));
		}
	}

	// Keep the pre-cache selection algorithm as a behavioral oracle.
	fn uncached(friends: &Friends, state: &State) -> Vec<Id> {
		let query = friends.query.trim().to_lowercase();
		let filter = |user: &&model::User| {
			let (status, _, _, _) = profiles::presence(state, user.id, None);
			(friends.tab != Tab::Online || matches!(status, Some("online" | "idle" | "dnd")))
				&& (user.name.to_lowercase().contains(&query)
					|| state
						.user_display_name(user)
						.to_lowercase()
						.contains(&query)
					|| if friends.tab == Tab::Restricted {
						state
							.restricted_user(user.id)
							.map(|(_, name, _)| name.as_str())
					} else {
						state.friend_username(user.id)
					}
					.is_some_and(|name| name.to_lowercase().contains(&query)))
		};
		let mut rows: Vec<_> = if friends.tab == Tab::Restricted {
			state
				.restricted_users()
				.map(|(user, _, _)| user)
				.filter(filter)
				.collect()
		} else {
			state.friends().filter(filter).collect()
		};
		rows.sort_unstable_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
		rows.into_iter().map(|user| user.id).collect()
	}

	fn check_cache(friends: &mut Friends, state: &State) {
		friends.sync_list(state);
		assert_eq!(&*friends.list, uncached(friends, state));
		assert!(
			!friends.sync_list(state),
			"unchanged paint rebuilt the list"
		);
	}

	#[test]
	fn friends_cache_matches_uncached_across_relationship_and_session_changes() {
		let mut state = test_support::friends_demo_state();
		let mut friends = Friends::default();
		check_cache(&mut friends, &state);
		for _ in 0..100 {
			assert!(!friends.sync_list(&state));
		}
		for event in [Event::Disconnected, Event::Resumed] {
			apply(&mut state, event);
			assert!(friends.sync_list(&state));
			check_cache(&mut friends, &state);
		}
		for tab in [Tab::All, Tab::Online, Tab::Restricted] {
			friends.tab = tab;
			for query in ["", "robin.synthetic", " CASEY ", "no-match"] {
				friends.query = query.into();
				check_cache(&mut friends, &state);
			}
		}
		friends.tab = Tab::All;
		friends.query = "renamed".into();
		check_cache(&mut friends, &state);
		let mut user = state.friend(Id(1001)).unwrap().clone();
		user.name = "Renamed".into();
		for event in [
			Relationship::FriendProfile((user.clone(), "new.username".into())),
			Relationship::Nickname {
				user: user.id,
				text: "Other name".into(),
			},
			Relationship::Nicknames(vec![(user.id, "Renamed nickname".into())]),
			Relationship::Relationship {
				user: user.id,
				blocked: true,
			},
			Relationship::Relationship {
				user: user.id,
				blocked: false,
			},
			Relationship::Friend {
				user: user.id,
				friend: true,
				profile: Some((user.clone(), "new.username".into())),
			},
			Relationship::Friend {
				user: user.id,
				friend: false,
				profile: None,
			},
			Relationship::Friends(Some(vec![(user, "new.username".into())])),
			Relationship::Relationships(None),
			Relationship::Relationships(Some(vec![(Id(1001), false)])),
			Relationship::Friends(None),
		] {
			apply(&mut state, Event::UserAction(event));
			check_cache(&mut friends, &state);
		}
		state.logout();
		check_cache(&mut friends, &state);
		assert!(friends.list.is_empty());

		{
			let mut state = test_support::friends_demo_state();
			let mut friends = Friends::default();
			check_cache(&mut friends, &state);
			for status in [
				Patch::Absent,
				Patch::Value("idle".into()),
				Patch::Value("dnd".into()),
			] {
				apply(
					&mut state,
					Event::DirectPresence(vec![client_core::presence::Update {
						user: Id(1001),
						avatar: Patch::Absent,
						status,
						custom_status: Patch::Null,
						activities: Patch::Value(vec![model::RichActivity {
							kind: 0,
							name: "Synthetic game".into(),
							details: None,
							state: None,
							large_text: None,
							image: None,
							small_image: None,
							ends_at: None,
							started_at: None,
						}]),
						clients: Patch::Absent,
					}]),
				);
				assert!(!friends.sync_list(&state));
				let (_, custom, activities, _) = profiles::presence(&state, Id(1001), None);
				assert_eq!(
					profiles::subtitle(custom, activities).as_deref(),
					Some("Playing Synthetic game")
				);
				check_cache(&mut friends, &state);
			}
			for status in [
				Patch::Null,
				Patch::Value("online".into()),
				Patch::Value("offline".into()),
			] {
				apply(
					&mut state,
					Event::DirectPresence(vec![client_core::presence::Update {
						user: Id(1001),
						avatar: Patch::Absent,
						status,
						custom_status: Patch::Absent,
						activities: Patch::Absent,
						clients: Patch::Absent,
					}]),
				);
				assert!(friends.sync_list(&state));
				check_cache(&mut friends, &state);
			}
			friends.tab = Tab::All;
			check_cache(&mut friends, &state);
			apply(&mut state, Event::Disconnected);
			assert!(!friends.sync_list(&state));
			apply(&mut state, Event::Resumed);
			assert!(!friends.sync_list(&state));
			state.apply(Envelope {
				generation: state.generation + 1,
				event: Event::UserAction(Relationship::Friends(None)),
			});
			assert!(!friends.sync_list(&state));
			apply(&mut state, Event::Resync);
			check_cache(&mut friends, &state);
		}
	}

	#[test]
	fn friends_cache_replaces_ready_rows_and_rolls_back_optimistic_blocks() {
		for tab in [Tab::Online, Tab::All] {
			let mut state = test_support::friends_demo_state();
			let mut friends = Friends {
				tab,
				..Default::default()
			};
			check_cache(&mut friends, &state);
			let previous = friends.list.clone();
			let replacement: Vec<_> = state
				.friends()
				.map(|user| {
					let mut replacement = user.clone();
					replacement.id = Id(user.id.0 + 10_000);
					(
						replacement,
						state.friend_username(user.id).unwrap().to_owned(),
					)
				})
				.collect();
			let target = replacement[0].0.id;
			let presence = replacement
				.iter()
				.enumerate()
				.map(|(index, (user, _))| client_core::presence::Update {
					user: user.id,
					avatar: Patch::Absent,
					status: Patch::Value(if index < 7 { "online" } else { "offline" }.into()),
					custom_status: Patch::Null,
					activities: Patch::Null,
					clients: Patch::Absent,
				})
				.collect();
			let owner = state.user.clone().unwrap();
			let generation = state.generation;
			apply(
				&mut state,
				Event::Ready {
					permissions: Default::default(),
					user: owner,
					guilds: vec![],
					channels: vec![],
				},
			);
			apply(
				&mut state,
				Event::UserAction(Relationship::Relationships(Some(vec![]))),
			);
			apply(
				&mut state,
				Event::UserAction(Relationship::Friends(Some(replacement))),
			);
			apply(&mut state, Event::DirectPresence(presence));
			// Keep the old UI cache through READY and repopulation: equal row counts are not a key.
			assert_eq!(state.generation, generation);
			assert!(friends.sync_list(&state));
			assert_eq!(friends.list.len(), previous.len());
			assert!(friends.list.iter().all(|id| !previous.contains(id)));
			check_cache(&mut friends, &state);
			let restored = friends.list.clone();
			let revision = state.revision;
			let command = state.set_user_blocked(target, true).unwrap();
			assert_eq!(state.revision, revision);
			assert!(friends.sync_list(&state));
			assert_eq!(friends.list.len() + 1, restored.len());
			assert!(!friends.list.contains(&target));
			check_cache(&mut friends, &state);
			state.command_rejected(command);
			assert_eq!(state.revision, revision);
			assert!(friends.sync_list(&state));
			assert_eq!(friends.list, restored);
			check_cache(&mut friends, &state);
		}
	}
}
