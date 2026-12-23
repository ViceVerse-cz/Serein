//! Server actions start from explicit menu choices, with one session-scoped dialog.
use crate::{
	avatars::Avatars,
	design, dialog,
	icons::{self, Icon},
	menu::{self, Item},
	server_invite::InviteDialog,
};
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
	/// Hide Muted Channels was toggled to this value.
	pub hide_muted_requested: Option<(Id, bool)>,
	/// Create Channel or, when `true`, Create Category beside this channel.
	pub create_requested: Option<(Id, bool)>,
	/// The server whose own profile should be edited.
	pub profile_requested: Option<Id>,
	/// The server whose active threads should be listed.
	pub threads_requested: Option<Id>,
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
		let level = match (settings.muted, settings.level) {
			(Some(true), _) => Some("server-notifications-muted"),
			(_, Some(0)) => Some("server-notifications-all"),
			(_, Some(1)) => Some("server-notifications-mentions"),
			(_, Some(2)) => Some("server-notifications-nothing"),
			(_, Some(3)) => Some("server-notifications-default"),
			_ => None,
		};
		let picked = Item::key("server-notifications-title")
			.subtext(level.map(crate::i18n::translate))
			.icon(Icon::Bell)
			.pick(ui);
		if picked {
			self.open_notifications(state, guild);
		}
		picked
	}
	/// The account's DM, request and activity choices for this one server.
	pub fn privacy_item(&mut self, ui: &mut egui::Ui, state: &mut State, guild: Id) -> bool {
		let picked = Item::key("server-privacy-title")
			.icon(Icon::Shield)
			.pick(ui);
		if picked {
			self.open_privacy(state, guild);
		}
		picked
	}
	pub fn open_privacy(&mut self, state: &mut State, guild: Id) {
		state.clear_server_action_result(guild);
		self.dialog = Some(Dialog::Privacy(guild));
		self.generation = state.generation;
		self.privacy = crate::server_privacy::Editor::default();
	}
	/// "Show All Channels" and "Browse Channels", once the opt-in settings are known.
	fn channel_list_items(&mut self, ui: &mut egui::Ui, state: &State, guild: Id) {
		let Some(opt_in) = state.channel_list_opt_in(guild) else {
			return;
		};
		if Item::key("channel-browser-show-all-channels")
			.icon(Icon::Eye)
			.checked(!opt_in)
			.enabled(state.can_change_channel_list(guild))
			.pick(ui)
		{
			self.channel_list_requested =
				Some((guild, client_core::channel_list::Change::ShowAll(opt_in)));
		}
		if Item::key("channel-browser-title")
			.icon(Icon::Search)
			.pick(ui)
		{
			self.browse_requested = Some(guild);
		}
	}
	/// The account's own profile in this server and whether muted channels are listed.
	fn personal_items(&mut self, ui: &mut egui::Ui, state: &State, guild: Id) {
		if Item::key("server-menu-edit-server-profile")
			.icon(Icon::Pencil)
			.pick(ui)
		{
			self.profile_requested = Some(guild);
		}
		let hidden = state.hides_muted_channels(guild) == Some(true);
		if Item::key("channel-menu-sidebar-context-hide-muted-channels")
			.icon(Icon::EyeSlash)
			.checked(hidden)
			.enabled(state.hides_muted_channels(guild).is_some())
			.pick(ui)
		{
			self.hide_muted_requested = Some((guild, !hidden));
		}
	}
	/// Create Channel and Create Category, for managers.
	fn create_items(&mut self, ui: &mut egui::Ui, state: &State, guild: Id) {
		let Some(anchor) = state
			.channels
			.iter()
			.find(|channel| channel.guild == Some(guild) && state.can_manage_channel(channel.id))
		else {
			return;
		};
		let available = (state.demo || state.gateway_connected) && !state.channel_action_pending();
		for (label, icon, category) in [
			("channel-menu-context-create-channel", Icon::Attach, false),
			(
				"channel-menu-context-create-category",
				Icon::FolderPlus,
				true,
			),
		] {
			if Item::key(label).icon(icon).enabled(available).pick(ui) {
				self.create_requested = Some((anchor.id, category));
			}
		}
	}
	pub fn read_item(&mut self, ui: &mut egui::Ui, state: &State, guild: Id) {
		if Item::key("server-menu-read-item-mark-as-read")
			.icon(Icon::Check)
			.enabled(state.can_mark_guild_read(guild))
			.pick(ui)
		{
			self.mark_read_requested = Some(guild);
		}
	}
	/// Every server in a folder, as one bulk acknowledgement.
	pub fn folder_read_item(&mut self, ui: &mut egui::Ui, state: &State, guilds: &[Id]) {
		if Item::key("server-menu-read-item-mark-as-read")
			.icon(Icon::Check)
			.enabled(state.can_mark_guilds_read(guilds))
			.pick(ui)
		{
			self.mark_read_folder_requested = Some(guilds.to_vec());
		}
	}
	/// Every server and direct message, from the home tile.
	pub fn all_read_item(&mut self, ui: &mut egui::Ui, state: &State) {
		if Item::key("server-menu-all-read-item-mark-all-as-read")
			.icon(Icon::Check)
			.enabled(state.can_mark_all_read())
			.pick(ui)
		{
			self.mark_all_read_requested = true;
		}
	}
	pub fn settings_item(&mut self, ui: &mut egui::Ui, state: &State, guild: Id) -> bool {
		let allowed = state.can_manage_guild(guild)
			|| state.can_open_role_settings(guild)
			|| state.can_open_emoji_settings(guild)
			|| state.can_open_integration_settings(guild)
			|| state.can_open_audit_log_settings(guild)
			|| state.can_open_member_settings(guild);
		let picked = allowed
			&& Item::key("server-menu-settings-item-server-settings")
				.icon(Icon::Gear)
				.pick(ui);
		if picked {
			self.settings_requested = Some(guild);
		}
		picked
	}
	pub fn leave_item(&mut self, ui: &mut egui::Ui, state: &mut State, guild: Id) -> bool {
		let picked = state.leave_server_reason(guild).is_none()
			&& Item::key("server-menu-leave-item-leave-server")
				.icon(Icon::Leave)
				.danger()
				.enabled(actions_available(state))
				.pick(ui);
		if picked {
			state.clear_server_action_result(guild);
			self.dialog = Some(Dialog::Leave(guild));
			self.generation = state.generation;
		}
		picked
	}
	/// The server's ID, name and link, the last row of a server menu.
	pub fn copy_info_item(&mut self, ui: &mut egui::Ui, state: &State, guild: Id) {
		let Some(name) = state.guild(guild).map(|guild| guild.name.clone()) else {
			return;
		};
		Item::key("server-menu-copy-info")
			.icon(Icon::Info)
			.submenu(ui, |ui| {
				if Item::key("server-menu-copy-name").icon(Icon::Copy).pick(ui) {
					ui.ctx().copy_text(name);
				}
				if Item::key("channel-menu-context-copy-link")
					.icon(Icon::Link)
					.pick(ui)
				{
					ui.ctx()
						.copy_text(format!("https://discord.com/channels/{guild}"));
				}
				crate::user_menu::copy_id_item(
					ui,
					"server-menu-copy-id-item-copy-server-id",
					guild,
				);
			});
	}
	/// Create invite for `guild`, shown only where the account may create one.
	pub fn invite_item(&mut self, ui: &mut egui::Ui, state: &mut State, guild: Id) -> bool {
		let Some(channel) = state.invite_channel(guild) else {
			return false;
		};
		let picked = Item::key("channel-menu-sidebar-context-invite-to-server")
			.icon(Icon::AddPeople)
			.enabled(actions_available(state))
			.pick(ui);
		if picked {
			self.open_invite(state, guild, channel);
		}
		picked
	}
	/// A rail tile's rows for one server; the dialogs they open belong to the active server,
	/// so the caller switches to it when this returns `true`.
	pub fn rail_items(&mut self, ui: &mut egui::Ui, state: &mut State, guild: Id) -> bool {
		self.read_item(ui, state, guild);
		menu::separator(ui);
		let invite = self.invite_item(ui, state, guild);
		menu::separator(ui);
		let notifications = self.notifications_item(ui, state, guild);
		self.personal_items(ui, state, guild);
		menu::separator(ui);
		let settings = self.settings_item(ui, state, guild);
		let privacy = self.privacy_item(ui, state, guild);
		menu::separator(ui);
		let leave = self.leave_item(ui, state, guild);
		invite || notifications || settings || privacy || leave
	}
	/// The rows under the server's name.
	fn header_items(&mut self, ui: &mut egui::Ui, state: &mut State, guild: Id) {
		let target = extensions::MenuTarget::Server {
			guild_id: guild.to_string(),
		};
		crate::extensions_ui::context_menu_items(ui, target.clone());
		self.read_item(ui, state, guild);
		menu::separator(ui);
		self.invite_item(ui, state, guild);
		self.settings_item(ui, state, guild);
		self.create_items(ui, state, guild);
		if Item::key("server-menu-active-threads")
			.icon(Icon::Bubble)
			.pick(ui)
		{
			self.threads_requested = Some(guild);
		}
		menu::separator(ui);
		self.channel_list_items(ui, state, guild);
		self.notifications_item(ui, state, guild);
		self.privacy_item(ui, state, guild);
		menu::separator(ui);
		self.personal_items(ui, state, guild);
		menu::separator(ui);
		self.leave_item(ui, state, guild);
		crate::extensions_ui::context_menu_bottom(ui, &[target]);
		menu::separator(ui);
		self.copy_info_item(ui, state, guild);
		if !actions_available(state) {
			menu::note(
				ui,
				crate::i18n::translate(if state.server_action_pending() {
					"server-menu-header-a-server-action-is-in-progress"
				} else {
					"server-menu-header-reconnect-to-manage-this-server"
				}),
			);
		}
	}
	/// Opens `guild`'s invite dialog with `friend` already looked up.
	pub fn invite_friend(&mut self, state: &mut State, guild: Id, friend: &model::User) {
		if let Some(channel) = state.invite_channel(guild) {
			self.open_invite(state, guild, channel);
			self.invite.find(&friend.name);
		}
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
					icons::paint(ui.painter(), Icon::ChevronDown, args.rect, muted);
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
			menu::dropdown(&button, |ui| self.header_items(ui, state, guild));
			if let Some(channel) = invite {
				let label = crate::i18n::translate("server-menu-header-create-invite");
				let available = actions_available(state);
				let (rect, response) =
					ui.allocate_exact_size(egui::Vec2::splat(INVITE), egui::Sense::click());
				let hot = response.hovered() || response.has_focus();
				if hot {
					ui.painter().rect_filled(rect, 6, hover);
				}
				icons::paint(
					ui.painter(),
					Icon::AddPeople,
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
		// An invite can target another server, chosen from a friend's menu.
		let here = active == Some(guild) || matches!(dialog, Dialog::Invite { .. });
		if self.generation != state.generation || !here {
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

/// Whether a server-level action may start now; one runs at a time.
fn actions_available(state: &State) -> bool {
	!state.server_action_pending()
		&& !state.server_invite_pending()
		&& (state.demo || state.gateway_connected)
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
				screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 800.0))),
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
				text.iter().any(|(label, _)| label == "Leave Server"),
				!owner && known
			);
			assert!(menu.settings_requested.is_none() && menu.dialog.is_none());
			output.drop_without_applying_deltas();
		}
	}
	#[test]
	fn server_menu_requires_explicit_invite_and_leave_confirmation() {
		for (light, width) in [(false, 320.0), (true, 320.0), (false, 960.0), (true, 960.0)] {
			for action in ["Invite to Server", "Leave Server", "Copy Server Info"] {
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
				if action == "Copy Server Info" {
					let id = text
						.iter()
						.find(|(t, _)| t == "Copy Server ID")
						.unwrap()
						.1
						.center();
					for pressed in [true, false] {
						let events = pointer(id, pressed);
						frame(&ctx, width, &mut menu, &mut state, events, &mut commands);
					}
					assert!(commands.is_empty());
					assert_eq!(COPIED.with_borrow_mut(std::mem::take), ["10"]);
					continue;
				}
				assert_eq!(
					commands.len(),
					usize::from(action == "Invite to Server"),
					"Create invite is deliberate; Leave still requires confirmation"
				);
				if action == "Invite to Server" {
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
				if action == "Leave Server" {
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
				if action == "Invite to Server" {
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
