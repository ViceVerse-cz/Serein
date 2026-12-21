//! Server actions start from explicit menu choices, with one session-scoped dialog.
use crate::{avatars::Avatars, design, dialog, icons, server_invite::InviteDialog};
use client_core::{Command, State};
use model::Id;

#[derive(Clone, Copy)]
enum Dialog {
	Invite { guild: Id, channel: Option<Id> },
	Leave(Id),
	Notifications(Id),
	Privacy(Id),
}

impl Dialog {
	fn guild(self) -> Id {
		match self {
			Self::Invite { guild, .. }
			| Self::Leave(guild)
			| Self::Notifications(guild)
			| Self::Privacy(guild) => guild,
		}
	}
}

/// The state a cached invite channel was found for, and that channel.
type InviteTarget = ((Id, Option<Id>, u64), Option<Id>);

#[derive(Default)]
pub(super) struct ServerMenu {
	pub settings_requested: Option<Id>,
	pub mark_read_requested: Option<Id>,
	pub mark_all_read_requested: bool,
	pub mark_read_folder_requested: Option<Vec<Id>>,
	/// Browse Channels was chosen for this server.
	pub browse_requested: Option<Id>,
	pub channel_list_requested: Option<(Id, client_core::channel_list::Change)>,
	dialog: Option<Dialog>,
	generation: u64,
	/// Where the header's invite shortcut creates its invite, found once per state revision.
	invite_target: Option<InviteTarget>,
	invite: InviteDialog,
	notifications: crate::server_notifications::Editor,
	privacy: crate::server_privacy::Editor,
}

impl ServerMenu {
	pub fn open_notifications(&mut self, state: &mut State, guild: Id) {
		state.clear_server_action_result(guild);
		self.dialog = Some(Dialog::Notifications(guild));
		self.generation = state.generation;
		self.notifications = crate::server_notifications::Editor::default();
	}
	pub fn notifications_item(&mut self, ui: &mut egui::Ui, state: &mut State, guild: Id) -> bool {
		let settings = state.server_notification_settings(guild);
		let subtext = match settings.muted {
			Some(true) => Some(crate::i18n::translate("server-notifications-muted")),
			Some(false) | None => match settings.level {
				Some(0) => Some(crate::i18n::translate("server-notifications-all")),
				Some(1) => Some(crate::i18n::translate("server-notifications-mentions")),
				Some(2) => Some(crate::i18n::translate("server-notifications-nothing")),
				Some(3) => Some(crate::i18n::translate("server-notifications-default")),
				_ => None,
			},
		};
		if menu_row_sub(
			ui,
			icons::Icon::Bell,
			"server-notifications-title",
			subtext.as_deref(),
			design::palette(ui).text,
		)
		.clicked()
		{
			self.open_notifications(state, guild);
			ui.close();
			return true;
		}
		false
	}
	/// The account's DM, request and activity choices for this one server.
	pub fn privacy_item(&mut self, ui: &mut egui::Ui, state: &mut State, guild: Id) -> bool {
		if menu_row(
			ui,
			icons::Icon::Lock,
			"server-privacy-title",
			design::palette(ui).text,
		)
		.clicked()
		{
			self.open_privacy(state, guild);
			ui.close();
			return true;
		}
		false
	}
	pub fn open_privacy(&mut self, state: &mut State, guild: Id) {
		state.clear_server_action_result(guild);
		self.dialog = Some(Dialog::Privacy(guild));
		self.generation = state.generation;
		self.privacy = crate::server_privacy::Editor::default();
	}
	/// "Show All Channels" and "Browse Channels", once the opt-in settings are known.
	pub fn channel_list_items(&mut self, ui: &mut egui::Ui, state: &State, guild: Id) {
		let Some(opt_in) = state.channel_list_opt_in(guild) else {
			return;
		};
		let colors = design::palette(ui);
		let show_all = !opt_in;
		let response = ui
			.add_enabled_ui(state.can_change_channel_list(guild), |ui| {
				menu_row(
					ui,
					icons::Icon::Hash,
					"channel-browser-show-all-channels",
					colors.text,
				)
			})
			.inner;
		response.widget_info(|| {
			egui::WidgetInfo::selected(
				egui::Role::CheckBox,
				state.can_change_channel_list(guild),
				show_all,
				crate::i18n::translate("channel-browser-show-all-channels"),
			)
		});
		let mark = egui::Rect::from_center_size(
			egui::pos2(response.rect.right() - 16.0, response.rect.center().y),
			egui::Vec2::splat(20.0),
		);
		ui.painter().rect(
			mark,
			4,
			if show_all { colors.accent } else { colors.base },
			egui::Stroke::new(1.0, colors.border),
			egui::StrokeKind::Inside,
		);
		if show_all {
			icons::paint(
				ui.painter(),
				icons::Icon::Check,
				mark.shrink(4.0),
				colors.text_strong,
			);
		}
		if response.clicked() {
			self.channel_list_requested =
				Some((guild, client_core::channel_list::Change::ShowAll(!show_all)));
			ui.close();
		}
		if menu_row(
			ui,
			icons::Icon::Search,
			"channel-browser-title",
			colors.text,
		)
		.clicked()
		{
			self.browse_requested = Some(guild);
			ui.close();
		}
	}
	pub fn read_item(&mut self, ui: &mut egui::Ui, state: &State, guild: Id) -> bool {
		if ui
			.add_enabled_ui(state.can_mark_guild_read(guild), |ui| {
				menu_row(
					ui,
					icons::Icon::Check,
					&crate::i18n::translate("server-menu-read-item-mark-as-read"),
					design::palette(ui).text,
				)
			})
			.inner
			.clicked()
		{
			self.mark_read_requested = Some(guild);
			ui.close();
			return true;
		}
		false
	}
	/// Every server in a folder, as one bulk acknowledgement.
	pub fn folder_read_item(&mut self, ui: &mut egui::Ui, state: &State, guilds: &[Id]) {
		if ui
			.add_enabled_ui(state.can_mark_guilds_read(guilds), |ui| {
				menu_row(
					ui,
					icons::Icon::Check,
					"server-menu-read-item-mark-as-read",
					design::palette(ui).text,
				)
			})
			.inner
			.clicked()
		{
			self.mark_read_folder_requested = Some(guilds.to_vec());
			ui.close();
		}
	}
	/// Every server and direct message, from the home tile.
	pub fn all_read_item(&mut self, ui: &mut egui::Ui, state: &State) {
		if ui
			.add_enabled_ui(state.can_mark_all_read(), |ui| {
				menu_row(
					ui,
					icons::Icon::Check,
					"server-menu-all-read-item-mark-all-as-read",
					design::palette(ui).text,
				)
			})
			.inner
			.clicked()
		{
			self.mark_all_read_requested = true;
			ui.close();
		}
	}
	pub fn settings_item(&mut self, ui: &mut egui::Ui, state: &State, guild: Id) -> bool {
		if (state.can_manage_guild(guild)
			|| state.can_open_role_settings(guild)
			|| state.can_open_emoji_settings(guild)
			|| state.can_open_integration_settings(guild)
			|| state.can_open_audit_log_settings(guild)
			|| state.can_open_member_settings(guild))
			&& menu_row(
				ui,
				icons::Icon::Gear,
				&crate::i18n::translate("server-menu-settings-item-server-settings"),
				design::palette(ui).text,
			)
			.clicked()
		{
			self.settings_requested = Some(guild);
			ui.close();
			return true;
		}
		false
	}
	pub fn leave_item(&mut self, ui: &mut egui::Ui, state: &mut State, guild: Id) -> bool {
		if state.leave_server_reason(guild).is_some() {
			return false;
		}
		let available = !state.server_action_pending()
			&& !state.server_invite_pending()
			&& (state.demo || state.gateway_connected);
		if ui
			.add_enabled_ui(available, |ui| {
				menu_row(
					ui,
					icons::Icon::ArrowRight,
					&crate::i18n::translate("server-menu-leave-item-leave-server"),
					design::palette(ui).danger,
				)
			})
			.inner
			.clicked()
		{
			state.clear_server_action_result(guild);
			self.dialog = Some(Dialog::Leave(guild));
			self.generation = state.generation;
			ui.close();
			return true;
		}
		false
	}
	/// Copies the server's raw ID, the last row of a server menu.
	pub fn copy_id_item(&mut self, ui: &mut egui::Ui, guild: Id) {
		if menu_row(
			ui,
			icons::Icon::Copy,
			&crate::i18n::translate("server-menu-copy-id-item-copy-server-id"),
			design::palette(ui).text,
		)
		.clicked()
		{
			ui.ctx().copy_text(guild.to_string());
			ui.close();
		}
	}
	/// Create invite for `guild`, shown only where the account may create one.
	pub fn invite_item(&mut self, ui: &mut egui::Ui, state: &mut State, guild: Id) -> bool {
		let Some(channel) = state.invite_channel(guild) else {
			return false;
		};
		let available = !state.server_action_pending()
			&& !state.server_invite_pending()
			&& (state.demo || state.gateway_connected);
		if ui
			.add_enabled_ui(available, |ui| {
				menu_row(
					ui,
					icons::Icon::AddPeople,
					&crate::i18n::translate("server-menu-header-create-invite"),
					design::palette(ui).accent,
				)
			})
			.inner
			.clicked()
		{
			self.open_invite(state, guild, channel);
			ui.close();
			return true;
		}
		false
	}
	pub fn open_invite(&mut self, state: &mut State, guild: Id, channel: Id) {
		if !state.can_create_server_invite(guild, channel) {
			return;
		}
		state.clear_server_action_result(guild);
		self.dialog = Some(Dialog::Invite {
			guild,
			channel: Some(channel),
		});
		self.generation = state.generation;
		self.invite.open();
	}
	fn invite_target(&mut self, state: &State, guild: Id) -> Option<Id> {
		let key = (guild, state.selected, state.revision);
		match self.invite_target {
			Some((cached, channel)) if cached == key => channel,
			_ => {
				let channel = state.invite_channel(guild);
				self.invite_target = Some((key, channel));
				channel
			}
		}
	}
	/// Draws the server name header, its invite shortcut and its dropdown menu, including plugin
	/// server actions. `on_banner` lights them for the banner painted behind the header.
	pub fn header(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		title: &str,
		title_size: f32,
		on_banner: bool,
	) -> egui::Response {
		ui.push_id(("server-menu", guild), |ui| {
			let colors = design::palette(ui);
			let (strong, muted, hover) = if on_banner {
				(
					egui::Color32::WHITE,
					egui::Color32::WHITE,
					egui::Color32::from_black_alpha(96),
				)
			} else {
				(colors.text_strong, colors.muted, colors.hover)
			};
			let name_color = if on_banner || !ui.visuals().dark_mode {
				muted
			} else {
				strong
			};
			const INVITE: f32 = 28.0;
			let invite = self.invite_target(state, guild);
			let reserved = if invite.is_some() {
				INVITE + ui.spacing().item_spacing.x
			} else {
				0.0
			};
			let button = ui.add_sized(
				[(ui.available_width() - reserved).max(0.0), 40.0],
				egui::Button::new(()).frame(false),
			);
			egui::ContainerAtom::new((
				design::semibold(ui, title, title_size).color(name_color),
				egui::Atom::paint(egui::Vec2::splat(14.0), |ui, args| {
					icons::paint(ui.painter(), icons::Icon::ChevronDown, args.rect, muted);
				}),
			))
			.gap(5.0)
			.align2(egui::Align2::LEFT_CENTER)
			.wrap_mode(egui::TextWrapMode::Truncate)
			.fallback_text_color(name_color)
			.measure(ui, button.rect.size())
			.paint_at(ui, button.rect);
			button.widget_info(|| {
				egui::WidgetInfo::labeled(
					egui::Role::Button,
					ui.is_enabled(),
					format!(
						"{}, {title}",
						crate::i18n::translate("server-menu-header-server-menu")
					),
				)
			});
			egui::Popup::menu(&button)
				.frame(design::menu_frame(ui))
				.show(|ui| {
					crate::design::menu_scroll(ui, |ui| {
						let available = !state.server_action_pending()
							&& !state.server_invite_pending()
							&& (state.demo || state.gateway_connected);
						crate::extensions_ui::context_menu_items(
							ui,
							extensions::MenuTarget::Server {
								guild_id: guild.to_string(),
							},
						);
						self.read_item(ui, state, guild);
						ui.separator();
						self.settings_item(ui, state, guild);
						self.notifications_item(ui, state, guild);
						self.privacy_item(ui, state, guild);
						self.channel_list_items(ui, state, guild);
						if ui
							.add_enabled_ui(available, |ui| {
								menu_row(
									ui,
									icons::Icon::AddPeople,
									&crate::i18n::translate("server-menu-header-create-invite"),
									colors.text,
								)
							})
							.inner
							.clicked()
						{
							state.clear_server_action_result(guild);
							self.dialog = Some(Dialog::Invite {
								guild,
								channel: state.invite_channel(guild),
							});
							self.generation = state.generation;
							self.invite.open();
							ui.close();
						}
						crate::extensions_ui::context_menu_bottom(
							ui,
							&[extensions::MenuTarget::Server {
								guild_id: guild.to_string(),
							}],
						);
						ui.separator();
						self.leave_item(ui, state, guild);
						// Leave draws nothing for the owner, whose menu already ends in a separator.
						if state.leave_server_reason(guild).is_none() {
							ui.separator();
						}
						self.copy_id_item(ui, guild);
						if !available {
							ui.small(crate::i18n::translate_if_key(
								if state.server_action_pending() {
									"server-menu-header-a-server-action-is-in-progress"
								} else {
									"server-menu-header-reconnect-to-manage-this-server"
								},
							));
						}
					});
				});
			if let Some(channel) = invite {
				let label = crate::i18n::translate("server-menu-header-create-invite");
				let available = !state.server_action_pending()
					&& !state.server_invite_pending()
					&& (state.demo || state.gateway_connected);
				let (rect, response) =
					ui.allocate_exact_size(egui::Vec2::splat(INVITE), egui::Sense::click());
				let hot = response.hovered() || response.has_focus();
				if hot {
					ui.painter().rect_filled(rect, 6, hover);
				}
				icons::paint(
					ui.painter(),
					icons::Icon::AddPeople,
					egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(18.0)),
					if !available {
						muted.gamma_multiply(0.5)
					} else if hot {
						strong
					} else {
						muted
					},
				);
				response.widget_info(|| {
					egui::WidgetInfo::labeled(egui::Role::Button, available, &label)
				});
				if icons::immediate_tooltip(response, &label).clicked() && available {
					self.open_invite(state, guild, channel);
				}
			}
			button
		})
		.inner
	}

	pub fn show(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		active: Option<Id>,
		commands: &mut Vec<Command>,
		avatars: &mut Avatars,
	) {
		let Some(mut dialog) = self.dialog else {
			return;
		};
		let guild = dialog.guild();
		if self.generation != state.generation || active != Some(guild) {
			self.dialog = None;
			self.invite = InviteDialog::default();
			self.notifications = crate::server_notifications::Editor::default();
			self.privacy = crate::server_privacy::Editor::default();
			return;
		}
		let Some(name) = state
			.guilds
			.iter()
			.find(|g| g.id == guild)
			.map(|g| g.name.clone())
		else {
			self.dialog = None;
			self.invite = InviteDialog::default();
			self.notifications = crate::server_notifications::Editor::default();
			self.privacy = crate::server_privacy::Editor::default();
			return;
		};
		if let Dialog::Invite { channel, .. } = &mut dialog {
			let close = self
				.invite
				.show(ctx, state, (guild, &name), channel, avatars, commands);
			self.dialog = if close { None } else { Some(dialog) };
			if close {
				self.invite = InviteDialog::default();
			}
			return;
		}
		if let Dialog::Privacy(_) = dialog {
			if self.privacy.show(ctx, state, guild, &name, commands) {
				self.dialog = None;
				self.privacy = crate::server_privacy::Editor::default();
			}
			return;
		}
		if let Dialog::Notifications(_) = dialog {
			if self.notifications.show(ctx, state, guild, &name, commands) {
				self.dialog = None;
				self.notifications = crate::server_notifications::Editor::default();
			}
			return;
		}
		let pending = state.server_action_pending();
		let reason = state.leave_server_reason(guild);
		let mut leave = false;
		let mut close = false;
		let response = dialog::Dialog::new(
			"server-action-dialog",
			crate::i18n::translate("server-menu-show-leave-server"),
		)
		.danger()
		.width(440.0)
		.show(ctx, |d| {
			d.content(|ui| {
				let colors = design::palette(ui);
				ui.spacing_mut().item_spacing.y = 10.0;
				ui.add(
					egui::Label::new(
						egui::RichText::new(format!(
							"{} {name}? {}",
							crate::i18n::translate(
								"server-menu-show-are-you-sure-you-want-to-leave"
							),
							crate::i18n::translate(
								"server-menu-show-you-will-not-be-able-to-rejoin-this-server-unless"
							)
						))
						.size(14.0)
						.color(colors.text),
					)
					.wrap(),
				);
				if let Some(reason) = reason {
					dialog::notice(ui, dialog::Level::Warning, reason);
				}
				if let Some(status) = state.server_action_status(guild) {
					dialog::notice(ui, dialog::Level::Error, status);
				}
				if state.demo {
					dialog::hint(ui, "server-menu-show-offline-preview-no-server-changes");
				}
			});
			d.footer(|ui| {
				ui.add_enabled_ui(!pending && reason.is_none(), |ui| {
					leave = dialog::action(
						ui,
						if pending {
							"server-menu-show-leaving"
						} else {
							"server-menu-show-leave-server-2"
						},
						dialog::Action::Danger,
					)
					.clicked();
				});
				close |= dialog::action(
					ui,
					if pending {
						"server-menu-show-close"
					} else {
						"server-menu-show-cancel"
					},
					dialog::Action::Neutral,
				)
				.clicked();
			});
		});
		if leave && let Some(command) = state.leave_server(guild) {
			commands.push(command);
		}
		self.dialog = if close || response.close {
			None
		} else {
			Some(dialog)
		};
	}
}

fn menu_row(
	ui: &mut egui::Ui,
	icon: icons::Icon,
	label: &str,
	color: egui::Color32,
) -> egui::Response {
	menu_row_sub(ui, icon, label, None, color)
}

/// A server-menu row with an optional muted subtext under the title
/// (e.g. the active notification level under "Notification Settings").
fn menu_row_sub(
	ui: &mut egui::Ui,
	icon: icons::Icon,
	label: &str,
	subtext: Option<&str>,
	color: egui::Color32,
) -> egui::Response {
	let label = crate::i18n::translate_if_key(label);
	ui.scope(|ui| {
		ui.spacing_mut().button_padding = egui::vec2(36.0, 8.0);
		let atoms = design::menu_two_line(ui, &label, subtext, color);
		let response = ui.add_sized(
			[ui.available_width(), design::MENU_ROW_HEIGHT],
			design::menu_finish(ui, egui::Button::new(()).left_text(atoms)),
		);
		let name = design::menu_button_name(&label, subtext);
		let enabled = ui.is_enabled();
		response.widget_info(move || {
			egui::WidgetInfo::labeled(egui::Role::Button, enabled, name.clone())
		});
		icons::paint(
			ui.painter(),
			icon,
			egui::Rect::from_center_size(
				egui::pos2(response.rect.left() + 18.0, response.rect.center().y),
				egui::Vec2::splat(20.0),
			),
			if ui.is_enabled() {
				color
			} else {
				color.gamma_multiply(0.5)
			},
		);
		response
	})
	.inner
}

#[cfg(test)]
mod tests {
	use super::*;
	use egui::{Event, Pos2, Rect};

	fn labels(shape: &egui::Shape, text: &mut Vec<(String, Rect)>) {
		match shape {
			egui::Shape::Text(t) => text.push((
				t.galley.job.text.clone(),
				t.galley.rect.translate(t.pos.to_vec2()),
			)),
			egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| labels(s, text)),
			_ => {}
		}
	}
	thread_local! {
		static COPIED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
	}
	fn pointer(pos: Pos2, pressed: bool) -> Vec<Event> {
		vec![
			Event::PointerMoved(pos),
			Event::PointerButton {
				pos,
				button: egui::PointerButton::Primary,
				pressed,
				modifiers: egui::Modifiers::NONE,
			},
		]
	}
	fn frame(
		ctx: &egui::Context,
		width: f32,
		menu: &mut ServerMenu,
		state: &mut State,
		events: Vec<Event>,
		commands: &mut Vec<Command>,
	) -> (egui::Response, Vec<(String, Rect)>) {
		let copied_before = menu.invite.copied;
		let mut response = None;
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 550.0))),
				events,
				..Default::default()
			},
			|ui| {
				response = Some(menu.header(
					ui,
					state,
					Id(10),
					"A long synthetic server name for the narrow sidebar",
					15.0,
					false,
				));
				menu.show(
					ui.ctx(),
					state,
					Some(Id(10)),
					commands,
					&mut Avatars::default(),
				);
			},
		);
		let mut text = vec![];
		for shape in &output.shapes {
			labels(&shape.shape, &mut text);
		}
		if menu.invite.copied && !copied_before {
			assert!(output.platform_output.commands.iter().any(|command| {
				matches!(command, egui::OutputCommand::CopyText(link) if link == "https://discord.gg/synthetic-invite")
			}));
		}
		for command in &output.platform_output.commands {
			if let egui::OutputCommand::CopyText(value) = command {
				COPIED.with_borrow_mut(|copied| copied.push(value.clone()));
			}
		}
		output.drop_without_applying_deltas();
		(response.unwrap(), text)
	}
	#[test]
	fn shared_server_items_hide_settings_without_access_and_leave_for_owners() {
		for (owner, known) in [(false, true), (true, true), (false, false)] {
			let ctx = egui::Context::default();
			design::apply(&ctx);
			let mut state = test_support::chat_demo_state();
			let guild = Id(10);
			let mut snapshot = test_support::permission_snapshot(&state);
			for permissions in &mut snapshot.guilds {
				permissions.owner = known.then_some(if owner {
					state.user.as_ref().unwrap().id
				} else {
					Id(u64::MAX)
				});
				if let Some(roles) = &mut permissions.roles {
					for role in roles {
						role.bits = 0;
					}
				}
			}
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: client_core::Event::Permissions(client_core::permissions::Event::Snapshot(
					snapshot,
				)),
			});
			let mut menu = ServerMenu::default();
			let output = ctx.run_ui(egui::RawInput::default(), |ui| {
				ui.set_width(232.0);
				menu.settings_item(ui, &state, guild);
				menu.leave_item(ui, &mut state, guild);
			});
			let mut text = vec![];
			for shape in &output.shapes {
				labels(&shape.shape, &mut text);
			}
			assert_eq!(
				text.iter().any(|(label, _)| label == "Server Settings"),
				owner && known
			);
			assert_eq!(
				text.iter().any(|(label, _)| label == "Leave server"),
				!owner && known
			);
			assert!(menu.settings_requested.is_none() && menu.dialog.is_none());
			output.drop_without_applying_deltas();
		}
	}
	#[test]
	fn server_menu_requires_explicit_invite_and_leave_confirmation() {
		for (light, width) in [(false, 320.0), (true, 320.0), (false, 960.0), (true, 960.0)] {
			for action in ["Create invite", "Leave server", "Copy Server ID"] {
				let ctx = egui::Context::default();
				design::apply(&ctx);
				ctx.set_visuals(if light {
					egui::Visuals::light()
				} else {
					egui::Visuals::dark()
				});
				let mut state = test_support::chat_demo_state();
				let mut menu = ServerMenu::default();
				let mut commands = vec![];
				let (button, _) = frame(&ctx, width, &mut menu, &mut state, vec![], &mut commands);
				if light {
					button.request_focus();
					frame(
						&ctx,
						width,
						&mut menu,
						&mut state,
						vec![Event::Key {
							key: egui::Key::Enter,
							physical_key: None,
							pressed: true,
							repeat: false,
							modifiers: egui::Modifiers::NONE,
						}],
						&mut commands,
					);
				} else {
					for pressed in [true, false] {
						frame(
							&ctx,
							width,
							&mut menu,
							&mut state,
							pointer(button.rect.center(), pressed),
							&mut commands,
						);
					}
				}
				let (_, text) = frame(&ctx, width, &mut menu, &mut state, vec![], &mut commands);
				assert!(commands.is_empty());
				COPIED.with_borrow_mut(Vec::clear);
				let position = text
					.iter()
					.find(|(t, _)| t == action)
					.unwrap_or_else(|| panic!("Missing {action}: {text:?}"))
					.1
					.center();
				for pressed in [true, false] {
					frame(
						&ctx,
						width,
						&mut menu,
						&mut state,
						pointer(position, pressed),
						&mut commands,
					);
				}
				let (_, text) = frame(&ctx, width, &mut menu, &mut state, vec![], &mut commands);
				if action == "Copy Server ID" {
					assert!(commands.is_empty());
					assert_eq!(COPIED.with_borrow_mut(std::mem::take), ["10"]);
					continue;
				}
				assert_eq!(
					commands.len(),
					usize::from(action == "Create invite"),
					"Create invite is deliberate; Leave still requires confirmation"
				);
				if action == "Create invite" {
					assert!(
						text.iter()
							.any(|(t, _)| t.starts_with("Invite friends to "))
					);
					// The title sits beside the dialog icon; body sections share one left edge.
					let body = text
						.iter()
						.find(|(t, _)| t == "Recipients will land in")
						.unwrap()
						.1;
					let footer = text
						.iter()
						.find(|(t, _)| t == "OR, SEND A SERVER INVITE LINK TO A FRIEND")
						.unwrap()
						.1;
					assert!(
						(body.left() - footer.left()).abs() < 1.0,
						"body sections align left: {body:?} {footer:?}"
					);
				}
				if action == "Leave server" {
					let position = text
						.iter()
						.rev()
						.find(|(t, _)| t == "Leave Server")
						.unwrap()
						.1
						.center();
					for pressed in [true, false] {
						frame(
							&ctx,
							width,
							&mut menu,
							&mut state,
							pointer(position, pressed),
							&mut commands,
						);
					}
				}
				assert_eq!(
					commands.len(),
					1,
					"one explicit confirmation sends one command"
				);
				assert!(matches!(&commands[0], Command::ServerAction { .. }));
				frame(&ctx, width, &mut menu, &mut state, vec![], &mut commands);
				assert_eq!(commands.len(), 1);
				if action == "Create invite" {
					let Command::ServerAction { action, request } = commands[0] else {
						unreachable!()
					};
					state.apply(client_core::Envelope {
						generation: state.generation,
						event: client_core::Event::ServerAction(
							client_core::server_actions::Event::Written {
								action,
								request,
								result: Ok(Some("synthetic-invite".into())),
							},
						),
					});
					let (_, text) =
						frame(&ctx, width, &mut menu, &mut state, vec![], &mut commands);
					let copy = text.iter().find(|(t, _)| t == "Copy").unwrap().1;
					assert!(
						copy.left() >= 0.0 && copy.right() <= width,
						"copy stays inside the viewport"
					);
					for pressed in [true, false] {
						frame(
							&ctx,
							width,
							&mut menu,
							&mut state,
							pointer(copy.center(), pressed),
							&mut commands,
						);
					}
					assert!(menu.invite.copied);
					assert_eq!(commands.len(), 1, "copying does not create another invite");
				}
				state.generation += 1;
				frame(&ctx, width, &mut menu, &mut state, vec![], &mut commands);
				assert!(menu.dialog.is_none(), "old account dialogs close");
			}
		}
	}
}
