//! Shared user actions; rendering only records intent, dispatched after borrowed rows finish.
use crate::shortcuts::{Intent, ShortcutView};
use client_core::{Command, State};
use model::{Shortcut, User};

/// The conversation a user row belongs to. Plugin user actions receive it with the user, so
/// a row outside the open conversation never reports that conversation's IDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
	/// A row inside the open conversation, such as a message author or a member.
	Open,
	/// A row for a specific conversation, such as a sidebar DM or a voice channel.
	Conversation(model::Id),
	/// A row with no conversation, such as the friends list or your own account panel.
	Nowhere,
}

impl Place {
	/// The row's conversation, with `Open` resolved to the selected one.
	fn channel(self, state: &State) -> Option<model::Id> {
		match self {
			Self::Open => state.selected,
			Self::Conversation(id) => Some(id),
			Self::Nowhere => None,
		}
	}
}

#[derive(Clone, PartialEq, Eq)]
pub enum Action {
	Note(User),
	Nickname(User),
	Mention(User),
	Message(User),
	StartCall(User),
	AddFriend(User),
	AcceptFriend(model::Id),
	/// Removing the friend is confirmed with the profile menu's dialog, not sent directly.
	RemoveFriend(User),
	CloseDm(model::Id),
	Block {
		user: model::Id,
		blocked: bool,
	},
	Ignore {
		user: model::Id,
		ignored: bool,
	},
	Mute {
		channel: model::Id,
		muted: bool,
	},
	MessageRequest {
		channel: model::Id,
		accept: bool,
	},
	SetRole {
		guild: model::Id,
		user: model::Id,
		role: model::Id,
		assigned: bool,
	},
	Shortcut(Intent),
	/// Removes another member from the open group DM.
	RemoveFromGroup {
		channel: model::Id,
		user: model::Id,
	},
	ContextCommand {
		channel: model::Id,
		command: model::Id,
		target: model::Id,
	},
	/// Opens the server nickname editor for another member of `guild`.
	ChangeNickname {
		guild: model::Id,
		user: User,
	},
	/// Opens the timeout, kick or ban confirmation for a server member.
	Moderate {
		guild: model::Id,
		user: User,
		kind: crate::moderation::Kind,
	},
}
impl std::fmt::Debug for Action {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("User menu action")
	}
}

pub(super) fn prepare(action: Action, state: &mut State) -> Option<Command> {
	match action {
		Action::Note(_)
		| Action::Nickname(_)
		| Action::Shortcut(_)
		| Action::Mention(_)
		| Action::Message(_)
		| Action::StartCall(_)
		| Action::RemoveFriend(_)
		| Action::ChangeNickname { .. }
		| Action::Moderate { .. } => None,
		Action::ContextCommand {
			channel,
			command,
			target,
		} => match state.prepare_context_command_in(channel, command, target) {
			Ok(command) => Some(command),
			Err(error) => {
				state.interactions.error = Some(error);
				state.status = error;
				None
			}
		},
		Action::AddFriend(user) => state.add_profile_friend(user.id),
		Action::AcceptFriend(user) => state.resolve_friend_request(user, true),
		Action::CloseDm(channel) => state.close_dm(channel),
		Action::RemoveFromGroup { channel, user } => state.remove_group_recipient(channel, user),
		Action::Block { user, blocked } => state.set_user_blocked(user, blocked),
		Action::Ignore { user, ignored } => state.set_user_ignored(user, ignored),
		Action::Mute { channel, muted } => state.set_dm_muted(channel, muted),
		Action::MessageRequest { channel, accept } => {
			state.resolve_message_request(channel, accept)
		}
		Action::SetRole {
			guild,
			user,
			role,
			assigned,
		} => state.request_server_admin(
			guild,
			model::server_admin::Action::SetRole {
				user,
				role,
				assigned,
			},
		),
	}
}

pub(super) fn popup(response: &egui::Response, id: egui::Id) -> egui::Popup<'_> {
	let keyboard = response.has_focus()
		&& response
			.ctx
			.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F10));
	let passive = !response.sense.senses_click();
	let pointer_opened = if passive {
		response.container_secondary_clicked()
	} else {
		response.secondary_clicked()
	};
	let mut popup = if passive {
		egui::Popup::menu(response)
			.open_memory(if pointer_opened {
				Some(egui::SetOpenCommand::Bool(true))
			} else if response.container_clicked() {
				Some(egui::SetOpenCommand::Bool(false))
			} else {
				None
			})
			.at_pointer_fixed()
	} else {
		egui::Popup::context_menu(response)
	}
	// Default to the shared menu frame so every menu opened through here
	// (user, channel, post, group, media/embed) shares the server menu's
	// chat-surface background; callers may still override with `.frame`.
	.frame(crate::design::menu_frame_for(&response.ctx))
	.id(id);
	if keyboard {
		popup = popup
			.open_memory(Some(egui::SetOpenCommand::Bool(true)))
			.at_position(response.rect.right_bottom());
	} else if !pointer_opened && egui::Popup::position_of_id(&response.ctx, id).is_none() {
		// Keyboard-opened menus have no remembered pointer position.
		popup = popup.at_position(response.rect.right_bottom());
	}
	popup
}

/// Opens a user's context menu from `response`; `place` is the conversation of that row.
pub(super) fn show(
	response: &egui::Response,
	state: &State,
	user: &User,
	place: Place,
	profile: &mut crate::profiles::ProfileSession,
	action: &mut Option<Action>,
) {
	show_with_pin(response, state, user, place, profile, action, None);
}

/// `view` is `Some` only where the row is a direct message, so Pin DM stays off member lists.
pub(super) fn show_with_pin(
	response: &egui::Response,
	state: &State,
	user: &User,
	place: Place,
	profile: &mut crate::profiles::ProfileSession,
	action: &mut Option<Action>,
	view: Option<ShortcutView<'_>>,
) {
	popup(response, egui::Popup::default_response_id(response)).show(|ui| {
		scroll(ui, |ui| {
			contents(ui, state, user, place, profile, action, view)
		})
	});
}

/// Keeps a tall menu inside the window: bots can add many Apps rows, and the lower rows
/// (moderation, copy ID) would otherwise fall off screen with no way to reach them.
pub(super) fn scroll<R>(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> R {
	// Rows already drawn above (the voice menu's controls) count against the window too.
	let used = ui.min_rect().height();
	let max_height = (ui.ctx().content_rect().height() - 32.0 - used).max(180.0);
	// Like the account menu: without a minimum, the area only gets the room left below the
	// pointer and cuts the menu off instead of letting the popup move up to fit.
	egui::ScrollArea::vertical()
		.min_scrolled_height(max_height)
		.max_height(max_height)
		.show(ui, add_contents)
		.inner
}

const VOICE_AVAILABLE: &str = "user-menu-voice-available";

/// Publishes this frame's voice availability so every menu caller reflects it without threading it.
pub(super) fn set_voice_available(ctx: &egui::Context, available: bool) {
	ctx.data_mut(|data| data.insert_temp(egui::Id::unique(VOICE_AVAILABLE), available));
}

pub(super) fn take_context_catalog_request(ui: &egui::Ui) -> Option<model::Id> {
	ui.data_mut(|data| {
		data.remove_temp::<Option<model::Id>>(egui::Id::unique("context-catalog-request"))
			.flatten()
	})
}

fn voice_available(ui: &egui::Ui) -> bool {
	ui.data(|data| data.get_temp::<bool>(egui::Id::unique(VOICE_AVAILABLE))) == Some(true)
}

/// Fills a user's context menu, including plugin user actions for non-webhook users. On a
/// one-to-one DM row, plugin channel actions for that DM are offered alongside them.
pub(super) fn contents(
	ui: &mut egui::Ui,
	state: &State,
	user: &User,
	place: Place,
	profile: &mut crate::profiles::ProfileSession,
	action: &mut Option<Action>,
	view: Option<ShortcutView<'_>>,
) {
	crate::design::menu_scroll(ui, |ui| {
		contents_inner(ui, state, user, place, profile, action, view);
	});
}

fn contents_inner(
	ui: &mut egui::Ui,
	state: &State,
	user: &User,
	place: Place,
	profile: &mut crate::profiles::ProfileSession,
	action: &mut Option<Action>,
	view: Option<ShortcutView<'_>>,
) {
	let colors = crate::design::palette(ui);
	crate::design::menu_ui(ui);
	let mut targets = Vec::new();
	if !user.webhook {
		let channel = place.channel(state).and_then(|id| state.channel(id));
		targets.push(extensions::MenuTarget::User {
			user_id: user.id.to_string(),
			guild_id: channel.and_then(|c| c.guild).map(|g| g.to_string()),
			channel_id: channel.map(|c| c.id.to_string()),
		});
		if let Place::Conversation(_) = place
			&& let Some(dm) = channel.filter(|c| c.guild.is_none() && c.kind == 1)
		{
			targets.push(extensions::MenuTarget::Channel {
				channel_id: dm.id.to_string(),
				guild_id: None,
			});
		}
		crate::extensions_ui::context_menu_targets(ui, &targets);
	}
	if ui
		.add(crate::design::menu_btn(
			ui,
			&crate::i18n::translate("user-menu-contents-profile"),
		))
		.clicked()
	{
		profile.command_open(user.clone());
		ui.close();
	}
	if !user.webhook
		&& ui
			.add(crate::design::menu_btn(
				ui,
				&crate::i18n::translate("profiles-view-full-profile"),
			))
			.clicked()
	{
		profile.open_full(user.clone());
		ui.close();
	}
	if !user.webhook
		&& state.selected.is_some_and(|id| {
			state
				.channel(id)
				.is_some_and(|channel| channel.supports_text())
		})
		&& ui
			.add(crate::design::menu_btn(
				ui,
				&crate::i18n::translate("user-menu-contents-mention"),
			))
			.clicked()
	{
		*action = Some(Action::Mention(user.clone()));
		ui.close();
	}
	// Kept above the Apps list, which can grow tall and push lower rows off screen.
	if !user.webhook
		&& let Some(guild) = place
			.channel(state)
			.and_then(|id| state.channel(id).and_then(|channel| channel.guild))
	{
		nickname_menu(ui, state, guild, user, action);
	}
	if !user.webhook
		&& let Some(channel) = place.channel(state)
		&& channel == state.selected.unwrap_or(model::Id(0))
	{
		let catalog = &state.application_commands;
		let apps: Vec<_> = catalog
			.commands
			.iter()
			.filter(|command| {
				command.kind == 2 && state.can_use_application_command(channel, command)
			})
			.collect();
		if apps.is_empty() {
			if catalog.loading {
				ui.separator();
				ui.small(crate::i18n::translate(
					"slash-commands-list-loading-application-commands",
				));
			} else if catalog.error.is_some() || catalog.stale {
				ui.separator();
				if ui
					.button(crate::i18n::translate(
						"slash-commands-footer-refresh-application-commands",
					))
					.clicked()
				{
					ui.ctx().data_mut(|data| {
						data.insert_temp(
							egui::Id::unique("context-catalog-request"),
							Some(channel),
						);
					});
					ui.close();
				}
			}
		} else {
			ui.separator();
			let owned: Vec<model::application_commands::Command> =
				apps.into_iter().cloned().collect();
			let mut picked: Option<model::Id> = None;
			crate::design::apps_submenu(
				ui,
				&crate::i18n::translate("user-menu-contents-apps"),
				&owned,
				!state.interactions.busy() && state.interactions.modal.is_none(),
				&mut |cmd| picked = Some(cmd.id),
			);
			if let Some(command_id) = picked {
				*action = Some(Action::ContextCommand {
					channel,
					command: command_id,
					target: user.id,
				});
				ui.close();
			}
		}
	}
	if !user.webhook {
		crate::profiles::copy_username_button(ui, state, user);
		if let Some(guild) = state
			.selected
			.and_then(|id| state.channel(id).and_then(|channel| channel.guild))
		{
			roles_menu(ui, state, guild, user.id, action);
		}
	}
	if user.webhook || state.user.as_ref().is_some_and(|own| own.id == user.id) {
		// A webhook's id is not a user id, so only the own account gets the copy row.
		if !user.webhook {
			ui.separator();
			copy_ids(ui, state, user, place);
		}
		return;
	}
	let dm = state
		.channels
		.iter()
		.find(|c| c.guild.is_none() && c.kind == 1 && c.recipients.iter().any(|u| u.id == user.id));
	let enabled = !state.user_action_pending()
		&& (state.demo
			|| (state.gateway_connected
				&& state.auth == client_core::auth::AuthState::Authenticated));
	let reachable = user.id.0 != 0
		&& state.user.as_ref().is_some_and(|own| own.id != user.id)
		&& state.user_blocked(user.id) == Some(false);
	if ui
		.add_enabled(
			state.can_open_user_dm(user),
			crate::design::menu_btn(ui, &crate::i18n::translate("friends-message")),
		)
		.clicked()
	{
		*action = Some(Action::Message(user.clone()));
		ui.close();
	}
	if ui
		.add_enabled(
			state.can_open_user_dm(user)
				&& enabled
				&& !state.demo
				&& voice_available(ui)
				&& state
					.voice
					.active
					.as_ref()
					.is_none_or(|call| dm.is_none_or(|channel| call.channel != channel.id))
				&& dm.is_none_or(|channel| state.can_call(channel.id)),
			crate::design::menu_btn(
				ui,
				&crate::i18n::translate("user-menu-contents-start-a-call"),
			),
		)
		.clicked()
	{
		*action = Some(Action::StartCall(user.clone()));
		ui.close();
	}
	if user.kind == model::AccountKind::Human && state.friend(user.id).is_none() {
		let request = state
			.pending_friends()
			.find(|(person, _, _)| person.id == user.id);
		let (label, friend_action) = if let Some((_, _, incoming)) = request {
			if *incoming {
				(
					"profiles-friend-action-accept",
					Some(Action::AcceptFriend(user.id)),
				)
			} else {
				("profiles-friend-action-sent", None)
			}
		} else if !state.friends_known() || !state.friend_requests_known() {
			("profiles-friend-action-loading", None)
		} else {
			("friends-add", Some(Action::AddFriend(user.clone())))
		};
		if ui
			.add_enabled(
				enabled
					&& reachable
					&& state.friends_known()
					&& state.friend_requests_known()
					&& friend_action.is_some(),
				crate::design::menu_btn(ui, &crate::i18n::translate(label)),
			)
			.clicked()
		{
			*action = friend_action;
			ui.close();
		}
	}
	ui.separator();
	if ui
		.add_enabled(
			enabled,
			crate::design::menu_btn_titled(
				ui,
				&crate::i18n::translate("user-menu-contents-add-note"),
				Some(&crate::i18n::translate(
					"user-menu-contents-add-note-subtext",
				)),
			),
		)
		.clicked()
	{
		*action = Some(Action::Note(user.clone()));
		ui.close();
	}
	if ui
		.add_enabled(
			enabled && state.friends().any(|friend| friend.id == user.id),
			crate::design::menu_btn(
				ui,
				&crate::i18n::translate_if_key(
					&(if state.friend_nickname(user.id).is_some() {
						crate::i18n::translate("user-menu-contents-edit-friend-nickname")
					} else {
						crate::i18n::translate("user-menu-contents-add-friend-nickname")
					}),
				),
			),
		)
		.on_disabled_hover_text(crate::i18n::translate(
			"user-menu-contents-private-nicknames-are-available-for-confirmed-friends",
		))
		.clicked()
	{
		*action = Some(Action::Nickname(user.clone()));
		ui.close();
	}
	ui.separator();
	if let Some(dm) = dm {
		if let Some(view) = view {
			let pinned = view.contains(Shortcut::Pinned, dm.id);
			if ui
				.add_enabled(
					view.available(),
					crate::design::menu_btn(
						ui,
						&crate::i18n::translate_if_key(
							&(if pinned {
								crate::i18n::translate("user-menu-contents-unpin-dm")
							} else {
								crate::i18n::translate("user-menu-contents-pin-dm")
							}),
						),
					),
				)
				.on_hover_text(crate::i18n::translate(
					"user-menu-contents-pinned-direct-messages-are-saved-on-this-device",
				))
				.clicked()
			{
				*action = Some(Action::Shortcut(view.toggle(Shortcut::Pinned, dm.id)));
				ui.close();
			}
		}
		let muted = state.dm_muted(dm.id) == Some(true);
		if ui
			.add_enabled(
				enabled,
				crate::design::menu_btn(
					ui,
					&crate::i18n::translate_if_key(
						&(if muted {
							crate::i18n::translate("user-menu-contents-unmute-conversation")
						} else {
							crate::i18n::translate("user-menu-contents-mute-conversation")
						}),
					),
				),
			)
			.on_hover_text(crate::i18n::translate(
				"user-menu-contents-mute-this-direct-message-s-notifications-until-you-unmute-it",
			))
			.clicked()
		{
			*action = Some(Action::Mute {
				channel: dm.id,
				muted: !muted,
			});
			ui.close();
		}
		if ui
			.add_enabled(
				enabled,
				crate::design::menu_btn(ui, &crate::i18n::translate("user-menu-contents-close-dm")),
			)
			.on_hover_text(crate::i18n::translate(
				"user-menu-contents-remove-this-conversation-from-your-dm-list-messages-are-kept",
			))
			.clicked()
		{
			*action = Some(Action::CloseDm(dm.id));
			ui.close();
		}
	} else {
		ui.add_enabled(
			false,
			crate::design::menu_btn(
				ui,
				&crate::i18n::translate("user-menu-contents-mute-conversation"),
			),
		)
		.on_disabled_hover_text(crate::i18n::translate(
			"user-menu-contents-no-open-direct-message-with-this-user",
		));
	}
	if state.friend(user.id).is_some()
		&& ui
			.add_enabled(
				enabled,
				crate::design::menu_btn(
					ui,
					&crate::i18n::translate("profiles-more-menu-remove-friend"),
				),
			)
			.clicked()
	{
		*action = Some(Action::RemoveFriend(user.clone()));
		ui.close();
	}
	crate::extensions_ui::context_menu_bottom(ui, &targets);
	ui.separator();
	if let Some(ignore) = crate::profiles::ignore_button(ui, state, user, enabled) {
		*action = Some(ignore);
	}
	let blocked = state.user_blocked(user.id) == Some(true);
	if ui
		.add_enabled(
			enabled,
			crate::design::menu_btn_rich(
				ui,
				crate::design::regular(
					ui,
					crate::i18n::translate_if_key(if blocked {
						"user-menu-contents-unblock"
					} else {
						"user-menu-contents-block"
					}),
					crate::design::MENU_TEXT_SIZE,
				)
				.color(colors.danger),
			),
		)
		.clicked()
	{
		*action = Some(Action::Block {
			user: user.id,
			blocked: !blocked,
		});
		ui.close();
	}
	crate::profiles::report_button(ui, user);
	// A member of the open group; Discord decides whether this account may remove them.
	if let Some(group) = place
		.channel(state)
		.filter(|id| state.selected == Some(*id))
		.and_then(|id| state.channel(id))
		.filter(|group| {
			group.guild.is_none()
				&& group.kind == 3
				&& group.recipients.iter().any(|member| member.id == user.id)
		})
		&& ui
			.add_enabled(
				enabled && !state.group_action_pending(),
				crate::design::menu_btn_rich(
					ui,
					crate::design::regular(
						ui,
						crate::i18n::translate("user-menu-contents-remove-from-group"),
						crate::design::MENU_TEXT_SIZE,
					)
					.color(colors.danger),
				),
			)
			.clicked()
	{
		*action = Some(Action::RemoveFromGroup {
			channel: group.id,
			user: user.id,
		});
		ui.close();
	}
	// The row's own server: a DM or friends row never moderates in the selected server.
	if let Some(guild) = place
		.channel(state)
		.and_then(|id| state.channel(id).and_then(|channel| channel.guild))
	{
		moderation_menu(ui, state, guild, user, action);
	}
	ui.separator();
	copy_ids(ui, state, user, place);
}

/// Copies the user's ID and, on a one-to-one DM row, that DM's own channel ID.
fn copy_ids(ui: &mut egui::Ui, state: &State, user: &User, place: Place) {
	if ui
		.button(crate::i18n::translate(
			"server-admin-member-menu-copy-user-id",
		))
		.clicked()
	{
		ui.ctx().copy_text(user.id.to_string());
		ui.close();
	}
	if let Place::Conversation(id) = place
		&& state
			.channel(id)
			.is_some_and(|channel| channel.guild.is_none() && channel.kind == 1)
		&& ui
			.button(crate::i18n::translate(
				"channel-menu-context-copy-channel-id",
			))
			.clicked()
	{
		ui.ctx().copy_text(id.to_string());
		ui.close();
	}
}

/// Change another member's server nickname; needs Manage Nicknames and a member you outrank.
/// Your own nickname stays in the profile editor.
fn nickname_menu(
	ui: &mut egui::Ui,
	state: &State,
	guild: model::Id,
	user: &User,
	action: &mut Option<Action>,
) {
	if state.user.as_ref().is_none_or(|own| own.id == user.id) {
		return;
	}
	let request = model::server_admin::Action::SetNickname {
		user: user.id,
		nick: String::new(),
	};
	if !state.server_admin_action_allowed(guild, &request) {
		return;
	}
	if ui
		.button(crate::i18n::translate(
			"server-admin-member-menu-change-nickname",
		))
		.clicked()
	{
		*action = Some(Action::ChangeNickname {
			guild,
			user: user.clone(),
		});
		ui.close();
	}
}

/// Timeout, kick and ban for a member of the selected server whom you may moderate.
fn moderation_menu(
	ui: &mut egui::Ui,
	state: &State,
	guild: model::Id,
	user: &User,
	action: &mut Option<Action>,
) {
	use crate::moderation::Kind;
	let kinds: Vec<_> = [Kind::Timeout, Kind::Kick, Kind::Ban]
		.into_iter()
		.filter(|kind| state.server_admin_action_allowed(guild, &kind.action(user.id, 0)))
		.collect();
	if kinds.is_empty() {
		return;
	}
	let danger = crate::design::palette(ui).danger;
	ui.separator();
	for kind in kinds {
		let label = crate::i18n::translate_args(kind.menu_key(), &[("name", &user.name)]);
		if ui
			.button(egui::RichText::new(label).color(danger))
			.clicked()
		{
			*action = Some(Action::Moderate {
				guild,
				user: user.clone(),
				kind,
			});
			ui.close();
		}
	}
}

/// Toggles assignable server roles on a member shown in the selected channel's live list.
fn roles_menu(
	ui: &mut egui::Ui,
	state: &State,
	guild: model::Id,
	user: model::Id,
	action: &mut Option<Action>,
) {
	if state.member_menu_roles(guild, user).is_empty() {
		return;
	}
	// Stays open while roles are toggled so several can be assigned in one go.
	crate::design::submenu_button(
		ui,
		&crate::i18n::translate("user-menu-contents-roles"),
		None,
	)
	.config(
		crate::design::menu_config_filled(crate::design::palette(ui).chat)
			.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
	)
	.ui(ui, |ui| {
		crate::design::menu_ui(ui);
		if let Some(picked) = role_checkboxes(ui, state, guild, user) {
			*action = Some(picked);
		}
	});
}

/// One checkbox per role the viewer may toggle on the member; returns the toggle picked
/// this frame. Shared by the user menu and the profile card's add-role chip.
pub(crate) fn role_checkboxes(
	ui: &mut egui::Ui,
	state: &State,
	guild: model::Id,
	user: model::Id,
) -> Option<Action> {
	let enabled = !state.server_admin.pending
		&& !state.server_settings.saving
		&& (state.demo
			|| (state.gateway_connected
				&& state.auth == client_core::auth::AuthState::Authenticated));
	let text = crate::design::palette(ui).text;
	let mut picked = None;
	crate::design::menu_ui(ui);
	let background = ui.visuals().window_fill;
	egui::ScrollArea::vertical()
		.max_height(320.0)
		.show(ui, |ui| {
			for (role, assigned) in state.member_menu_roles(guild, user) {
				let mut checked = assigned;
				let mut name = egui::RichText::new(&role.name);
				if role.color != 0 {
					name = name.color(crate::design::role_name_color(role.color, background, text));
				}
				if ui
					.add_enabled(enabled, egui::Checkbox::new(&mut checked, name))
					.clicked()
				{
					picked = Some(Action::SetRole {
						guild,
						user,
						role: role.id,
						assigned: !assigned,
					});
				}
			}
		});
	picked
}

#[cfg(test)]
mod tests {
	use super::*;
	use egui::{Event, Modifiers, PointerButton, Pos2, Rect};

	fn labels(shape: &egui::Shape, out: &mut Vec<(String, Rect)>) {
		match shape {
			egui::Shape::Text(t) => out.push((
				t.galley.job.text.clone(),
				t.galley.rect.translate(t.pos.to_vec2()),
			)),
			egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| labels(s, out)),
			_ => {}
		}
	}
	fn pointer(pos: Pos2, button: PointerButton, pressed: bool) -> Vec<Event> {
		vec![
			Event::PointerMoved(pos),
			Event::PointerButton {
				pos,
				button,
				pressed,
				modifiers: Modifiers::NONE,
			},
		]
	}
	fn frame(
		ctx: &egui::Context,
		state: &State,
		user: &User,
		events: Vec<Event>,
		profile: &mut crate::profiles::ProfileSession,
		action: &mut Option<Action>,
	) -> (egui::Response, Vec<(String, Rect)>) {
		let mut response = None;
		let mut output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(320.0, 420.0))),
				events,
				..Default::default()
			},
			|ui| {
				let row = ui.button(&user.name);
				show(&row, state, user, Place::Open, profile, action);
				response = Some(row);
			},
		);
		output.textures_delta.clear();
		let mut text = vec![];
		for shape in output.shapes {
			labels(&shape.shape, &mut text);
		}
		(response.unwrap(), text)
	}

	fn apply_user_event(state: &mut State, event: client_core::user_actions::Event) {
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::UserAction(event),
		});
	}

	fn menu_labels(state: &State, user: &User) -> Vec<String> {
		labels_at(state, user, Place::Open)
	}

	fn labels_at(state: &State, user: &User, place: Place) -> Vec<String> {
		let ctx = egui::Context::default();
		let (mut profile, mut action) = (crate::profiles::ProfileSession::default(), None);
		let output = ctx.run_ui(egui::RawInput::default(), |ui| {
			contents(ui, state, user, place, &mut profile, &mut action, None);
		});
		let mut text = vec![];
		for shape in &output.shapes {
			labels(&shape.shape, &mut text);
		}
		output.drop_without_applying_deltas();
		text.into_iter().map(|(text, _)| text).collect()
	}

	fn click_menu_action(
		state: &State,
		user: &User,
		label: &str,
		light: bool,
		keyboard: bool,
		voice: bool,
	) -> Option<Action> {
		let ctx = egui::Context::default();
		set_voice_available(&ctx, voice);
		ctx.set_visuals(if light {
			egui::Visuals::light()
		} else {
			egui::Visuals::dark()
		});
		let (mut profile, mut action) = (crate::profiles::ProfileSession::default(), None);
		let (row, _) = frame(&ctx, state, user, vec![], &mut profile, &mut action);
		if keyboard {
			row.request_focus();
			frame(
				&ctx,
				state,
				user,
				vec![Event::Key {
					key: egui::Key::F10,
					physical_key: None,
					pressed: true,
					repeat: false,
					modifiers: Modifiers::SHIFT,
				}],
				&mut profile,
				&mut action,
			);
		} else {
			for pressed in [true, false] {
				frame(
					&ctx,
					state,
					user,
					pointer(row.rect.center(), PointerButton::Secondary, pressed),
					&mut profile,
					&mut action,
				);
			}
		}
		let (_, text) = frame(&ctx, state, user, vec![], &mut profile, &mut action);
		if let Some((_, rect)) = text.iter().find(|(text, _)| text == label) {
			for pressed in [true, false] {
				frame(
					&ctx,
					state,
					user,
					pointer(rect.center(), PointerButton::Primary, pressed),
					&mut profile,
					&mut action,
				);
			}
		}
		action
	}

	#[test]
	fn nonfriend_message_call_and_friend_actions_use_relationship_state() {
		use client_core::user_actions::Event as UserEvent;
		for light in [false, true] {
			for keyboard in [false, true] {
				let mut state = test_support::demo_state();
				let mut user = state
					.channels
					.iter()
					.find(|channel| channel.kind == 1)
					.unwrap()
					.recipients[0]
					.clone();
				user.id = model::Id(99001);
				assert!(state.friend(user.id).is_none());
				assert_eq!(
					click_menu_action(&state, &user, "Message", light, keyboard, true),
					Some(Action::Message(user.clone()))
				);
				assert_eq!(
					click_menu_action(&state, &user, "Start a Call", light, keyboard, true),
					None,
					"Demo never starts a call"
				);
				assert_eq!(
					click_menu_action(&state, &user, "Add Friend", light, keyboard, true),
					Some(Action::AddFriend(user.clone()))
				);
				apply_user_event(
					&mut state,
					UserEvent::Requests(Some(vec![(user.clone(), "synthetic".into(), true)])),
				);
				assert_eq!(
					click_menu_action(
						&state,
						&user,
						"Accept Friend Request",
						light,
						keyboard,
						true
					),
					Some(Action::AcceptFriend(user.id))
				);
				apply_user_event(
					&mut state,
					UserEvent::Requests(Some(vec![(user.clone(), "synthetic".into(), false)])),
				);
				assert_eq!(
					click_menu_action(&state, &user, "Friend Request Sent", light, keyboard, true),
					None
				);
				apply_user_event(&mut state, UserEvent::Requests(Some(vec![])));
				apply_user_event(&mut state, UserEvent::Relationships(Some(vec![])));
				state.demo = false;
				state.gateway_connected = true;
				state.auth = client_core::auth::AuthState::Authenticated;
				assert_eq!(
					click_menu_action(&state, &user, "Start a Call", light, keyboard, true),
					Some(Action::StartCall(user.clone()))
				);
				assert_eq!(
					click_menu_action(&state, &user, "Start a Call", light, keyboard, false),
					None,
					"Builds without voice never offer a call"
				);
				state.gateway_connected = false;
				for label in ["Message", "Start a Call", "Add Friend"] {
					assert_eq!(
						click_menu_action(&state, &user, label, light, keyboard, true),
						None
					);
				}
				state.gateway_connected = true;
				apply_user_event(
					&mut state,
					UserEvent::Relationships(Some(vec![(user.id, true)])),
				);
				for label in ["Message", "Start a Call", "Add Friend"] {
					assert_eq!(
						click_menu_action(&state, &user, label, light, keyboard, true),
						None
					);
				}
				apply_user_event(&mut state, UserEvent::Relationships(None));
				for label in ["Message", "Start a Call", "Add Friend"] {
					assert_eq!(
						click_menu_action(&state, &user, label, light, keyboard, true),
						None
					);
				}
				apply_user_event(&mut state, UserEvent::Relationships(Some(vec![])));
				assert!(prepare(Action::AddFriend(user.clone()), &mut state).is_some());
				for label in ["Message", "Start a Call", "Add Friend"] {
					assert_eq!(
						click_menu_action(&state, &user, label, light, keyboard, true),
						None
					);
				}
			}
		}
	}

	#[test]
	fn friend_remove_action_only_for_friends_and_needs_confirmation() {
		for light in [false, true] {
			for keyboard in [false, true] {
				let mut state = test_support::friends_demo_state();
				let friend = state.friends().next().unwrap().clone();
				let labels = menu_labels(&state, &friend);
				let remove = labels
					.iter()
					.position(|label| label == "Remove Friend")
					.expect("friend menu offers removal");
				let ignore = labels
					.iter()
					.position(|label| label == "Ignore")
					.expect("friend menu offers ignore");
				assert!(
					remove < ignore,
					"removal sits with mute, before the ignore/block group"
				);
				assert_eq!(
					click_menu_action(&state, &friend, "Remove Friend", light, keyboard, true),
					Some(Action::RemoveFriend(friend.clone()))
				);
				// The library confirms first; the menu action alone sends nothing.
				assert!(prepare(Action::RemoveFriend(friend.clone()), &mut state).is_none());
				let mut stranger = friend.clone();
				stranger.id = model::Id(99002);
				assert!(
					!menu_labels(&state, &stranger)
						.iter()
						.any(|label| label == "Remove Friend")
				);
				assert_eq!(
					click_menu_action(&state, &stranger, "Remove Friend", light, keyboard, true),
					None
				);
				state.demo = false;
				state.gateway_connected = false;
				assert_eq!(
					click_menu_action(&state, &friend, "Remove Friend", light, keyboard, true),
					None,
					"offline removal stays disabled"
				);
			}
		}
	}

	#[test]
	fn start_call_allows_switch_confirmation_but_disables_current_dm_call() {
		use client_core::voice::{Call, Phase};
		for light in [false, true] {
			for keyboard in [false, true] {
				let mut state = test_support::demo_state();
				apply_user_event(
					&mut state,
					client_core::user_actions::Event::Relationships(Some(vec![])),
				);
				state.demo = false;
				state.gateway_connected = true;
				state.auth = client_core::auth::AuthState::Authenticated;
				let dm = state
					.channels
					.iter()
					.find(|channel| channel.kind == 1)
					.unwrap();
				let channel = dm.id;
				let user = dm.recipients[0].clone();
				state.voice.active = Some(Call {
					channel: model::Id(99002),
					guild: None,
					connected_at: None,
					channel_started_at: None,
					server_muted: false,
					server_deafened: false,
					request: 1,
					phase: Phase::Connected,
					muted: true,
					deafened: true,
					participants: vec![],
					camera: false,
					watching: [None; client_core::voice::MAX_WATCHED_STREAMS],
					error: None,
					reconnecting: None,
					suppressed: false,
					request_to_speak: false,
				});
				assert_eq!(
					click_menu_action(&state, &user, "Start a Call", light, keyboard, true),
					Some(Action::StartCall(user.clone()))
				);
				state.voice.active.as_mut().unwrap().channel = channel;
				assert_eq!(
					click_menu_action(&state, &user, "Start a Call", light, keyboard, true),
					None
				);
			}
		}
	}

	#[test]
	fn moderation_rows_follow_the_clicked_rows_server_not_the_selected_one() {
		let (state, mika) = crate::moderation::tests::owned_server_with_member();
		let rows = |place| {
			labels_at(&state, &mika, place)
				.iter()
				.filter(|label| label.starts_with("Ban "))
				.count()
		};
		assert_eq!(rows(Place::Open), 1, "a member row of the open server");
		let dm = state
			.channels
			.iter()
			.find(|channel| channel.guild.is_none() && channel.kind == 1)
			.unwrap()
			.id;
		assert_eq!(rows(Place::Conversation(dm)), 0, "a DM row");
		assert_eq!(rows(Place::Nowhere), 0, "a row with no conversation");
	}

	#[test]
	fn friend_menu_excludes_add_friend_and_self_or_webhook_excludes_contact_actions() {
		for light in [false, true] {
			let state = test_support::demo_state();
			let friend = state.friends().next().unwrap();
			assert!(
				!menu_labels(&state, friend)
					.iter()
					.any(|label| label == "Add Friend")
			);
			assert_eq!(
				click_menu_action(&state, friend, "Add Friend", light, false, true),
				None
			);
			let own = state.user.as_ref().unwrap();
			let mut webhook = friend.clone();
			webhook.webhook = true;
			for user in [own, &webhook] {
				let text = menu_labels(&state, user);
				for label in ["Message", "Start a Call", "Add Friend"] {
					assert!(!text.iter().any(|text| text == label));
					assert_eq!(
						click_menu_action(&state, user, label, light, false, true),
						None
					);
				}
			}
		}
	}

	#[test]
	fn dm_row_and_avatar_open_menu_without_navigation_and_dispatch_once() {
		for avatar in [false, true] {
			let ctx = egui::Context::default();
			let mut view = crate::MessagingUi::default();
			let mut state = test_support::demo_state();
			let selected = state.selected;
			let copied = std::cell::RefCell::new(Vec::<String>::new());
			let render = |view: &mut crate::MessagingUi, state: &mut State, events| {
				let mut commands = vec![];
				let mut output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(Rect::from_min_size(
							Pos2::ZERO,
							egui::vec2(1000.0, 900.0),
						)),
						events,
						..Default::default()
					},
					|ui| {
						view.channel_list(ui, state);
						if let Some(action) = view.user_action.take()
							&& let Some(command) = prepare(action, state)
						{
							commands.push(command);
						}
					},
				);
				output.textures_delta.clear();
				for command in &output.platform_output.commands {
					if let egui::OutputCommand::CopyText(value) = command {
						copied.borrow_mut().push(value.clone());
					}
				}
				let mut text = vec![];
				for shape in output.shapes {
					labels(&shape.shape, &mut text);
				}
				(commands, text)
			};
			render(&mut view, &mut state, vec![]);
			let (_, text) = render(&mut view, &mut state, vec![]);
			let name = text
				.iter()
				.find(|(s, _)| s == "Robin (synthetic)")
				.unwrap()
				.1;
			let pos = if avatar {
				egui::pos2(name.left() - 28.0, name.center().y)
			} else {
				name.center()
			};
			let dm_user = state.channel(model::Id(22)).unwrap().recipients[0].id;
			// A DM row copies the DM's own channel ID next to the user's ID, never the open chat.
			for (label, expected) in [
				("Copy Channel ID", model::Id(22)),
				("Copy User ID", dm_user),
			] {
				for pressed in [true, false] {
					render(
						&mut view,
						&mut state,
						pointer(pos, PointerButton::Secondary, pressed),
					);
				}
				let (_, text) = render(&mut view, &mut state, vec![]);
				let at = text.iter().find(|(s, _)| s == label).unwrap().1.center();
				for pressed in [true, false] {
					render(
						&mut view,
						&mut state,
						pointer(at, PointerButton::Primary, pressed),
					);
				}
				assert_eq!(
					copied.borrow_mut().drain(..).collect::<Vec<_>>(),
					[expected.to_string()]
				);
				render(&mut view, &mut state, vec![]);
			}
			for pressed in [true, false] {
				let (commands, _) = render(
					&mut view,
					&mut state,
					pointer(pos, PointerButton::Secondary, pressed),
				);
				assert!(commands.is_empty());
			}
			let (_, text) = render(&mut view, &mut state, vec![]);
			assert_eq!(state.selected, selected);
			assert!(view.profile.open_user().is_none());
			let pos = text
				.iter()
				.find(|(s, _)| s == "Close DM")
				.unwrap()
				.1
				.center();
			let mut writes = 0;
			for pressed in [true, false] {
				let (commands, _) = render(
					&mut view,
					&mut state,
					pointer(pos, PointerButton::Primary, pressed),
				);
				writes += commands
					.iter()
					.filter(|c| {
						matches!(
							c,
							Command::UserAction {
								action: client_core::user_actions::Action::CloseDm(model::Id(22)),
								..
							}
						)
					})
					.count();
			}
			assert_eq!(writes, 1);
			assert!(
				state.channels.iter().any(|c| c.id == model::Id(22)),
				"Wait for transport confirmation"
			);
			assert!(render(&mut view, &mut state, vec![]).0.is_empty());
		}
	}

	/// An owned server whose member Mika holds no roles, with Guest and Member assignable.
	fn assignable_roles() -> (State, User) {
		let (mut state, mika) = crate::moderation::tests::owned_server_with_member();
		state.demo = true;
		let mut snapshot = test_support::permission_snapshot(&state);
		let guild = snapshot
			.guilds
			.iter_mut()
			.find(|guild| guild.id == model::Id(10))
			.unwrap();
		let role = |id, position, name: &str| model::permissions::Role {
			id: model::Id(id),
			bits: 0,
			name: name.into(),
			color: 0,
			secondary_color: None,
			tertiary_color: None,
			position,
			hoist: false,
			managed: false,
		};
		let mut roles = guild.roles.clone().unwrap_or_default();
		roles.extend([role(101, 1, "Guest"), role(102, 2, "Member")]);
		guild.roles = Some(roles);
		// The snapshot is rebuilt from the demo, so ownership is set again here.
		guild.owner = state.user.as_ref().map(|own| own.id);
		// A permission snapshot resets the live member list, so restore Mika's row after it.
		let members = state.members.take();
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::Permissions(client_core::permissions::Event::Snapshot(
				snapshot,
			)),
		});
		state.members = members;
		(state, mika)
	}

	/// Toggles Guest then Member, checking the menu stays open between them, then clicks
	/// outside and checks it closed. `draw` renders one frame and returns its labels.
	fn toggle_two_roles_then_click_outside(
		mut draw: impl FnMut(Vec<Event>, &mut Option<Action>) -> Vec<(String, Rect)>,
	) {
		let mut picked = vec![];
		for name in ["Guest", "Member"] {
			let text = draw(vec![], &mut None);
			let (_, rect) = text
				.iter()
				.find(|(text, _)| text == name)
				.unwrap_or_else(|| panic!("{name} is not shown: {text:?}"));
			let mut action = None;
			for pressed in [true, false] {
				draw(
					pointer(rect.center(), PointerButton::Primary, pressed),
					&mut action,
				);
			}
			picked.push(action);
		}
		let set = |role| {
			Some(Action::SetRole {
				guild: model::Id(10),
				user: model::Id(77),
				role: model::Id(role),
				assigned: true,
			})
		};
		assert!(
			picked == [set(101), set(102)],
			"each toggle returns its own SetRole"
		);
		for pressed in [true, false] {
			draw(
				pointer(Pos2::new(310.0, 410.0), PointerButton::Primary, pressed),
				&mut None,
			);
		}
		let text = draw(vec![], &mut None);
		assert!(
			!text.iter().any(|(text, _)| text == "Guest"),
			"an outside click closes the roles menu: {text:?}"
		);
	}

	#[test]
	fn roles_submenu_stays_open_across_toggles_and_closes_on_outside_click() {
		let (state, mika) = assignable_roles();
		let ctx = egui::Context::default();
		let mut profile = crate::profiles::ProfileSession::default();
		let (row, _) = frame(&ctx, &state, &mika, vec![], &mut profile, &mut None);
		for pressed in [true, false] {
			frame(
				&ctx,
				&state,
				&mika,
				pointer(row.rect.center(), PointerButton::Secondary, pressed),
				&mut profile,
				&mut None,
			);
		}
		let (_, text) = frame(&ctx, &state, &mika, vec![], &mut profile, &mut None);
		let (_, roles) = text.iter().find(|(text, _)| text == "Roles").unwrap();
		for pressed in [true, false] {
			frame(
				&ctx,
				&state,
				&mika,
				pointer(roles.center(), PointerButton::Primary, pressed),
				&mut profile,
				&mut None,
			);
		}
		toggle_two_roles_then_click_outside(|events, action| {
			frame(&ctx, &state, &mika, events, &mut profile, action).1
		});
	}

	#[test]
	fn profile_add_role_popup_stays_open_across_toggles_and_closes_on_outside_click() {
		let (state, mika) = assignable_roles();
		let member = model::GuildProfile {
			guild: model::Id(10),
			roles: vec![],
			nick: None,
			avatar: None,
			banner: None,
			bio: String::new(),
			pronouns: String::new(),
			joined_at: None,
		};
		let ctx = egui::Context::default();
		let chip = std::cell::Cell::new(Pos2::ZERO);
		let draw = |events, action: &mut Option<Action>| {
			let mut output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(320.0, 420.0))),
					events,
					..Default::default()
				},
				|ui| {
					// With no roles held, the add chip is the first item.
					chip.set(ui.cursor().min + egui::vec2(12.0, 8.0));
					let theme = crate::profiles::Theme::new(&crate::design::palette(ui), None);
					if let Some(picked) =
						crate::profiles::role_chips(ui, &theme, &state, mika.id, &member)
					{
						*action = Some(picked);
					}
				},
			);
			output.textures_delta.clear();
			let mut text = vec![];
			for shape in output.shapes {
				labels(&shape.shape, &mut text);
			}
			text
		};
		draw(vec![], &mut None);
		for pressed in [true, false] {
			draw(
				pointer(chip.get(), PointerButton::Primary, pressed),
				&mut None,
			);
		}
		toggle_two_roles_then_click_outside(draw);
	}
}
