//! Home's own navigation (Friends, Message Requests) and the Message Requests page.
use crate::{
	MessagingUi, design,
	icons::{self, Icon},
	user_menu,
};
use client_core::{Command, State};
use egui::{Color32, RichText, pos2, vec2};
use model::Id;
use std::time::Instant;

/// What Home shows while no conversation is open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum HomePage {
	#[default]
	Friends,
	Requests,
}

#[derive(Default)]
pub(super) struct Requests {
	pub(super) page: HomePage,
	spam: bool,
}

const ROW: f32 = 76.0;
const BUTTON: f32 = 28.0;
/// Navigation rows sit closer than the conversations below; the rest is the gap before those.
const NAV_ROW: f32 = 40.0;

/// Whether `channel` waits in the requests or the spam folder.
pub(super) fn waiting(state: &State, channel: Id) -> bool {
	state.message_request(channel) || state.spam_direct(channel)
}

/// Discord's short age, which stops counting after a month.
fn age(channel: &model::Channel) -> Option<String> {
	let sent = model::threads::snowflake_ms(channel.last_message?);
	let now = i64::try_from(
		std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.ok()?
			.as_millis(),
	)
	.ok()?;
	let minutes = now.saturating_sub(sent).max(0) / 60_000;
	let (key, count) = match minutes {
		0..60 => ("message-requests-age-minutes", minutes.max(1)),
		60..1440 => ("message-requests-age-hours", minutes / 60),
		1440..43_200 => ("message-requests-age-days", minutes / 1440),
		_ => return Some(crate::i18n::translate("message-requests-age-month")),
	};
	Some(crate::i18n::translate_count(
		key,
		count.try_into().ok()?,
		&[],
	))
}

impl MessagingUi {
	/// The rows above the conversation list. A plugin's Messages pane has its own Friends control,
	/// and Message Requests shows only while something waits there or it is open.
	pub(super) fn home_rows(&self, state: &State) -> Vec<HomePage> {
		let mut rows = Vec::with_capacity(2);
		if self.interface_page == crate::interface_ui::InterfacePage::Tree {
			rows.push(HomePage::Friends);
		}
		if self.requests_open(state)
			|| state
				.channels
				.iter()
				.any(|channel| channel.guild.is_none() && waiting(state, channel.id))
		{
			rows.push(HomePage::Requests);
		}
		rows
	}
	fn requests_open(&self, state: &State) -> bool {
		match state.selected {
			Some(channel) => waiting(state, channel),
			None => self.requests.page == HomePage::Requests,
		}
	}
	pub(super) fn home_row(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		page: HomePage,
		index: usize,
		height: f32,
	) {
		let colors = design::palette(ui);
		let scale = f32::from(self.text_sizes.channels) / 100.0;
		let (friends, requests) = state.home_request_parts();
		let (icon, label, count, active) = match page {
			HomePage::Friends => (
				Icon::People,
				crate::i18n::translate("friends"),
				friends,
				state.selected.is_none() && self.requests.page == page,
			),
			HomePage::Requests => (
				Icon::Envelope,
				crate::i18n::translate("message-requests-title"),
				requests,
				self.requests_open(state),
			),
		};
		let hidden =
			crate::interface_tweaks::on(ui.ctx(), extensions::InterfaceTweak::HiddenRequestCounts);
		let count = if hidden { 0 } else { count };
		let (slot, _) =
			ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::hover());
		let rect = egui::Rect::from_min_size(
			slot.min - vec2(0.0, index as f32 * (height - NAV_ROW)),
			vec2(slot.width(), NAV_ROW),
		);
		let response = ui.interact(
			rect,
			ui.scope_id().with(("home-row", index)),
			egui::Sense::click(),
		);
		response.widget_info(|| {
			egui::WidgetInfo::selected(
				egui::Role::Button,
				true,
				active,
				if count > 0 {
					format!("{label}, {count}")
				} else {
					label.clone()
				},
			)
		});
		let hot = response.hovered() || response.has_focus();
		// The same gap before the scrollbar as conversation rows.
		let mut row = rect.shrink2(vec2(0.0, 1.0));
		row.max.x -= design::SCROLL_GAP;
		if active {
			ui.painter().rect_filled(row, 8, colors.selected);
		} else if hot {
			ui.painter()
				.rect_filled(row, 8, design::row_highlight(ui, colors.hover, 1.0));
		}
		let ink = if active || hot {
			colors.text_strong
		} else {
			colors.muted
		};
		// Centred on the avatars below, with the label on their names.
		icons::paint(
			ui.painter(),
			icon,
			egui::Rect::from_center_size(
				pos2(row.left() + 24.0, row.center().y),
				egui::Vec2::splat(21.0),
			),
			ink,
		);
		let left = row.left() + 52.0;
		let right = row.right() - if count > 0 { 26.0 } else { 8.0 };
		let mut text = ui.new_child(
			egui::UiBuilder::new()
				.max_rect(egui::Rect::from_min_max(
					pos2(left, row.top()),
					pos2(right.max(left), row.bottom()),
				))
				.layout(egui::Layout::left_to_right(egui::Align::Center)),
		);
		text.add(
			egui::Label::new(design::medium(ui, &label, 15.0 * scale).color(ink))
				.truncate()
				.selectable(false),
		);
		if count > 0 {
			crate::notifications::badge(
				ui,
				row.right_center() - vec2(14.0, 0.0),
				count,
				if active {
					colors.selected
				} else {
					colors.sidebar
				},
			);
		}
		if response.clicked() {
			self.open_home_page(state, page);
		}
	}
	pub(super) fn open_home_page(&mut self, state: &mut State, page: HomePage) {
		self.requests.page = page;
		state.open_home();
		self.guild = None;
		self.search.open = false;
	}
	/// Home without an open conversation: the Friends page or the Message Requests page.
	pub(super) fn home_view(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		match self.requests.page {
			HomePage::Friends => self.friends_page(ui, state, commands),
			HomePage::Requests => self.message_requests_page(ui, state, commands),
		}
	}
	pub(super) fn message_requests_page(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		let language = self.language;
		let now = Instant::now();
		if let Some(command) = state.request_message_request_previews(now) {
			commands.push(command);
		}
		egui::Frame::new()
			.inner_margin(egui::Margin::symmetric(16, 8))
			.show(ui, |ui| {
				ui.horizontal_wrapped(|ui| {
					ui.set_min_height(32.0);
					ui.spacing_mut().item_spacing.x = 8.0;
					icons::inline(ui, Icon::Envelope, 20.0, colors.muted);
					ui.label(
						design::semibold(ui, language.text("message-requests-title"), 16.0)
							.color(colors.text_strong),
					);
					let (rule, _) = ui.allocate_exact_size(vec2(17.0, 24.0), egui::Sense::hover());
					ui.painter().vline(
						rule.center().x,
						rule.y_range(),
						egui::Stroke::new(1.0, colors.border),
					);
					for (spam, title) in [
						(false, "message-requests-tab-requests"),
						(true, "message-requests-tab-spam"),
					] {
						let on = self.requests.spam == spam;
						if crate::friends::header_tab(ui, &language.text(title), None, on, false)
							.clicked()
						{
							self.requests.spam = spam;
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
		let spam = self.requests.spam;
		let inbox = state.message_request_inbox(spam);
		let mut open = None;
		let mut wanted = Vec::new();
		egui::Frame::new()
			.inner_margin(egui::Margin::symmetric(24, 16))
			.show(ui, |ui| {
				if inbox.is_empty() {
					let [title, detail] = if spam {
						["message-requests-no-spam", "message-requests-no-spam-help"]
					} else {
						["message-requests-none", "message-requests-none-help"]
					};
					design::empty_state(
						ui,
						Icon::Envelope,
						&language.text(title),
						&language.text(detail),
					);
					return;
				}
				ui.horizontal(|ui| {
					ui.add_space(10.0);
					let heading = language.text(if spam {
						"message-requests-tab-spam"
					} else {
						"message-requests-pending"
					});
					ui.label(
						design::medium(ui, format!("{heading} \u{2014} {}", inbox.len()), 14.0)
							.color(colors.muted),
					);
				});
				ui.add_space(8.0);
				ui.spacing_mut().item_spacing.y = 0.0;
				let mut after_hot = true;
				self.scroll
					.attach(
						ui,
						("message-requests", spam),
						egui::ScrollArea::vertical().auto_shrink([false, false]),
					)
					.show_rows(ui, ROW, inbox.len(), |ui, range| {
						for id in &inbox[range] {
							let (response, hot) =
								self.message_request_row(ui, state, *id, after_hot, &mut wanted);
							after_hot = hot;
							if response.clicked() {
								open = Some(*id);
							}
						}
					});
			});
		// Mutual servers come with the profile. They load one person at a time under the bounds
		// every profile preload shares.
		for user in wanted {
			if let Some(command) = state.preload_docked_profile(user, now) {
				commands.push(command);
				break;
			}
			if let Some(wait) = state.docked_profile_wake(user, now) {
				ui.ctx().request_repaint_after(wait);
			}
		}
		if let Some(channel) = open
			&& let Some(command) = state.select(channel)
		{
			commands.push(command);
		}
	}
	fn message_request_row(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		id: Id,
		after_hot: bool,
		wanted: &mut Vec<Id>,
	) -> (egui::Response, bool) {
		let colors = design::palette(ui);
		let language = self.language;
		let (rect, response) = ui
			.push_id(id, |ui| {
				ui.allocate_exact_size(vec2(ui.available_width(), ROW), egui::Sense::click())
			})
			.inner;
		let hot = ui.rect_contains_pointer(rect) || response.has_focus();
		let Some((channel, user)) = state
			.channel(id)
			.and_then(|channel| Some((channel, channel.recipients.first()?)))
		else {
			return (response, hot);
		};
		let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
		let name = state.user_display_name(user).to_owned();
		response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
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
		user_menu::show(
			&response,
			state,
			user,
			user_menu::Place::Conversation(id),
			&mut self.profile,
			&mut self.user_action,
		);
		let inner = rect.shrink2(vec2(10.0, 0.0));
		// Buttons first: what they leave is the text's width.
		let mut actions = ui.new_child(
			egui::UiBuilder::new()
				.id_salt((id, "actions"))
				.max_rect(egui::Rect::from_min_max(
					pos2(inner.left() + 52.0, rect.center().y - BUTTON / 2.0),
					pos2(inner.right(), rect.center().y + BUTTON / 2.0),
				))
				.layout(egui::Layout::right_to_left(egui::Align::Center)),
		);
		actions.spacing_mut().item_spacing.x = 8.0;
		let enabled = !state.user_action_pending() && (state.demo || state.gateway_connected);
		for (accept, label, fill, ink) in [
			(
				true,
				"message-requests-accept",
				colors.accent,
				colors.accent_text,
			),
			(
				false,
				"message-request-ignore",
				colors.selected,
				colors.text_strong,
			),
		] {
			if text_button(&mut actions, &language.text(label), fill, ink, enabled) {
				self.user_action = Some(user_menu::Action::MessageRequest {
					channel: id,
					accept,
				});
			}
		}
		let text_right = actions.min_rect().left() - 12.0;
		let face = egui::Rect::from_center_size(
			pos2(inner.left() + 20.0, rect.center().y),
			egui::Vec2::splat(40.0),
		);
		let avatar = self.avatars.show(
			&mut ui.new_child(egui::UiBuilder::new().id_salt((id, "face")).max_rect(face)),
			user,
			40.0,
			state.demo,
		);
		self.profile.person_click(ui, &avatar, None, user);
		let left = inner.left() + 52.0;
		let mut text = ui.new_child(
			egui::UiBuilder::new()
				.id_salt((id, "text"))
				.max_rect(egui::Rect::from_min_max(
					pos2(left, rect.center().y - 21.0),
					pos2(text_right.max(left + 1.0), rect.center().y + 21.0),
				))
				.layout(egui::Layout::top_down(egui::Align::Min)),
		);
		text.spacing_mut().item_spacing.y = 2.0;
		text.spacing_mut().interact_size.y = 0.0;
		text.allocate_ui_with_layout(
			vec2(text.available_width(), 20.0),
			egui::Layout::left_to_right(egui::Align::Center),
			|ui| {
				ui.spacing_mut().item_spacing.x = 6.0;
				let username = crate::profiles::known_username(state, user.id)
					.or_else(|| user.username.as_deref().map(str::to_owned))
					.filter(|username| *username != name);
				let small = |text: String, size: f32| {
					egui::Label::new(RichText::new(text).size(size).color(colors.muted))
						.truncate()
						.selectable(false)
				};
				// The username gives way first, then the name; the age always fits.
				let age = age(channel);
				let trailing = if age.is_some() { 80.0 } else { 0.0 };
				crate::name_styles::in_row(hot, || {
					crate::account_badge::name(
						ui,
						user,
						&name,
						15.0,
						(colors.text_strong, None, colors.chat),
						egui::Sense::hover(),
						trailing,
					)
				});
				if let Some(username) = username
					&& ui.available_width() > trailing + 40.0
				{
					ui.scope(|ui| {
						ui.set_max_width(ui.available_width() - trailing);
						ui.add(small(username, 14.0));
					});
				}
				if let Some(age) = age {
					ui.add(small(age, 12.0));
				}
			},
		);
		let known = state.known_profile(user.id);
		if known.is_none() {
			wanted.push(user.id);
		}
		let mutual = known.map_or(&[][..], |profile| &profile.mutual_guilds);
		let preview = state
			.message_request_preview(id)
			.filter(|_| hot || mutual.is_empty())
			.map(|message| self.timeline.one_line(ui, state, message))
			.filter(|text| !text.is_empty());
		text.allocate_ui_with_layout(
			vec2(text.available_width(), 20.0),
			egui::Layout::left_to_right(egui::Align::Center),
			|ui| {
				ui.spacing_mut().item_spacing.x = 6.0;
				if let Some(preview) = preview {
					ui.add(
						egui::Label::new(RichText::new(preview).size(14.0).color(colors.text))
							.truncate()
							.selectable(false),
					);
				} else if !mutual.is_empty() {
					ui.scope(|ui| {
						ui.spacing_mut().item_spacing.x = -4.0;
						for mutual in mutual.iter().take(3) {
							if let Some(guild) = state.guild(mutual.id) {
								let (icon, _) = ui.allocate_exact_size(
									egui::Vec2::splat(18.0),
									egui::Sense::hover(),
								);
								self.avatars.paint_guild(ui, guild, icon, state.demo, 6);
							}
						}
					});
					let label = language.text_with_count(
						"message-requests-mutual-servers",
						Some(mutual.len()),
						&[],
					);
					ui.add(
						egui::Label::new(RichText::new(label).size(14.0).color(colors.muted))
							.truncate()
							.selectable(false),
					);
				}
			},
		);
		(response, hot)
	}
}

/// Compact accept and ignore button, shared with the bar in an opened request.
pub(super) fn text_button(
	ui: &mut egui::Ui,
	label: &str,
	fill: Color32,
	ink: Color32,
	enabled: bool,
) -> bool {
	ui.spacing_mut().button_padding = vec2(12.0, 0.0);
	ui.spacing_mut().interact_size.y = BUTTON;
	ui.add_enabled(
		enabled,
		egui::Button::new(
			design::medium(ui, label, 13.0)
				.family(design::ink_family(ui, design::Weight::Medium, ink, fill))
				.color(ink),
		)
		.fill(fill)
		.stroke(egui::Stroke::NONE)
		.corner_radius(8)
		.min_size(vec2(0.0, BUTTON)),
	)
	.clicked()
}
