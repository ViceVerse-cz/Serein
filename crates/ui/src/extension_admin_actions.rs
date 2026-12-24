//! Approved channel and server proposals reuse the native admission paths.
use crate::MessagingUi;
use client_core::{
	Command, State,
	channel_actions::{Action, CreateKind, Edit, Mute},
	server_actions::InviteOptions,
};
use extensions::{AppAction, ChannelEditInput, PermissionOverwriteInput};
use model::{Id, Patch};

fn id(value: &str) -> Result<Id, String> {
	value
		.parse::<u64>()
		.ok()
		.filter(|value| *value != 0)
		.map(Id)
		.ok_or_else(|| "extension-error-invalid-identifier".into())
}

fn queue(command: Option<Command>, commands: &mut Vec<Command>) -> Result<(), String> {
	commands.push(
		command.ok_or("extension-error-this-action-is-unavailable-with-the-current-permissions")?,
	);
	Ok(())
}

fn overwrite(value: PermissionOverwriteInput) -> Result<model::permissions::Overwrite, String> {
	Ok(model::permissions::Overwrite {
		id: id(&value.id)?,
		kind: value.kind,
		allow: value
			.allow
			.parse()
			.map_err(|_| "extension-error-invalid-permission-allow-mask")?,
		deny: value
			.deny
			.parse()
			.map_err(|_| "extension-error-invalid-permission-deny-mask")?,
	})
}

fn edit(value: ChannelEditInput) -> Result<Edit, String> {
	Ok(Edit {
		name: value.name,
		topic: value.topic,
		slowmode: value.slowmode,
		nsfw: value.nsfw,
		overwrites: value
			.overwrites
			.into_iter()
			.map(overwrite)
			.collect::<Result<_, _>>()?,
		voice: None,
		hide_after: 0,
		forum: None,
	})
}

fn guild_anchor(state: &State, guild: Id, manage: bool) -> Option<Id> {
	state.guild(guild)?;
	state
		.selected
		.filter(|channel| {
			state
				.channel(*channel)
				.is_some_and(|c| c.guild == Some(guild))
				&& if manage {
					state.can_manage_channel(*channel)
				} else {
					state.can_view(*channel)
				}
		})
		.or_else(|| {
			state
				.channels
				.iter()
				.find(|channel| {
					channel.guild == Some(guild)
						&& if manage {
							state.can_manage_channel(channel.id)
						} else {
							state.can_view(channel.id)
						}
				})
				.map(|channel| channel.id)
		})
}

fn unchanged<T: PartialEq>(wanted: Option<T>, current: Option<T>) -> bool {
	wanted.is_none_or(|wanted| current == Some(wanted))
}

/// Whether a background notification or mute change would leave the known setting as it is.
/// Such a change is skipped: a handler restating its setting on every event must not send a
/// request whose completion produces the next event. Unknown settings and threads count as
/// changed, so the native path still decides.
pub(crate) fn background_change_is_unchanged(state: &State, action: &AppAction) -> bool {
	let channel = |value: &str| {
		id(value)
			.ok()
			.filter(|channel| !state.is_thread_channel(*channel))
	};
	match action {
		AppAction::SetServerNotifications {
			guild_id,
			level,
			muted,
			suppress_everyone,
			suppress_roles,
		} => id(guild_id).is_ok_and(|guild| {
			let current = state.server_notification_settings(guild);
			unchanged(*level, current.level)
				&& unchanged(*muted, current.muted)
				&& unchanged(*suppress_everyone, current.suppress_everyone)
				&& unchanged(*suppress_roles, current.suppress_roles)
		}),
		AppAction::SetChannelNotifications { channel_id, level } => channel(channel_id)
			.is_some_and(|channel| state.channel_notification_level(channel) == Some(*level)),
		// An already muted channel stays muted; a restated timed mute does not restart it.
		AppAction::SetChannelMute {
			channel_id,
			duration_seconds,
		} => channel(channel_id).is_some_and(|channel| {
			state.guild_channel_muted(channel) == Some(duration_seconds.is_some())
		}),
		AppAction::SetGuildHideMuted { guild_id, hide } => {
			id(guild_id).is_ok_and(|guild| state.hides_muted_channels(guild) == Some(*hide))
		}
		AppAction::SetConversationMuted { channel_id, muted } => {
			id(channel_id).is_ok_and(|channel| state.dm_muted(channel) == Some(*muted))
		}
		_ => false,
	}
}

impl MessagingUi {
	/// Applies an approved channel, server or notification action through the native admission
	/// path, queueing its command or reporting why it is unavailable.
	pub(crate) fn apply_extension_admin_action(
		&mut self,
		state: &mut State,
		action: AppAction,
		commands: &mut Vec<Command>,
	) -> Result<(), String> {
		action.validate().map_err(|error| error.to_string())?;
		let command = match action {
			AppAction::SetChannelMute {
				channel_id,
				duration_seconds,
			} => {
				let channel = id(&channel_id)?;
				let mute = match duration_seconds {
					None => Mute::Unmute,
					Some(0) => Mute::Forever,
					Some(seconds) => Mute::For(seconds),
				};
				state.request_channel_action(
					channel,
					if state.is_thread_channel(channel) {
						Action::PostMute(mute)
					} else {
						Action::Mute(mute)
					},
				)
			}
			AppAction::SetChannelNotifications { channel_id, level } => {
				let channel = id(&channel_id)?;
				state.request_channel_action(
					channel,
					if state.is_thread_channel(channel) {
						Action::PostNotifications(level)
					} else {
						Action::Notifications(level)
					},
				)
			}
			AppAction::SetGuildHideMuted { guild_id, hide } => {
				let guild = id(&guild_id)?;
				let channel = guild_anchor(state, guild, false)
					.ok_or("extension-error-the-server-has-no-accessible-channel")?;
				state.request_channel_action(channel, Action::HideMuted(hide))
			}
			AppAction::SetServerNotifications {
				guild_id,
				level,
				muted,
				suppress_everyone,
				suppress_roles,
			} => state.update_server_notifications(
				id(&guild_id)?,
				client_core::server_actions::NotificationOptions {
					level,
					muted,
					suppress_everyone,
					suppress_roles,
				},
			),
			AppAction::CreateChannel {
				guild_id,
				name,
				kind,
			} => {
				let guild = id(&guild_id)?;
				let channel = guild_anchor(state, guild, true)
					.ok_or("extension-error-the-server-has-no-manageable-channel")?;
				let kind = match kind.as_str() {
					"text" => CreateKind::Text,
					"voice" => CreateKind::Voice,
					"forum" => CreateKind::Forum,
					_ => return Err("extension-error-invalid-channel-kind".into()),
				};
				state.request_channel_action(channel, Action::Create { name, kind })
			}
			AppAction::CreateCategory { guild_id, name } => {
				let guild = id(&guild_id)?;
				let channel = guild_anchor(state, guild, true)
					.ok_or("extension-error-the-server-has-no-manageable-channel")?;
				state.request_channel_action(channel, Action::CreateCategory { name })
			}
			AppAction::DuplicateChannel { channel_id, name } => {
				state.request_channel_action(id(&channel_id)?, Action::Duplicate { name })
			}
			AppAction::EditChannel {
				channel_id,
				before,
				after,
			} => state.request_channel_action(
				id(&channel_id)?,
				Action::Edit {
					before: edit(before)?,
					after: edit(after)?,
				},
			),
			AppAction::DeleteChannel { channel_id } => {
				state.request_channel_action(id(&channel_id)?, Action::Delete)
			}
			AppAction::MoveChannel {
				channel_id,
				parent_id,
				position,
				lock_permissions,
				shifts,
			} => state.request_channel_action(
				id(&channel_id)?,
				Action::Move {
					parent: parent_id.as_deref().map(id).transpose()?,
					position,
					lock_permissions,
					shifts: shifts
						.into_iter()
						.map(|row| Ok((id(&row.channel_id)?, row.position)))
						.collect::<Result<_, String>>()?,
				},
			),
			AppAction::CreateServerInvite {
				guild_id,
				channel_id,
				max_age,
				max_uses,
				temporary,
			} => {
				let guild = id(&guild_id)?;
				let channel = channel_id
					.as_deref()
					.map(id)
					.transpose()?
					.or_else(|| state.invite_channel(guild))
					.ok_or("extension-error-the-server-has-no-channel-where-invites-can")?;
				state.create_server_invite_with_options(
					guild,
					channel,
					InviteOptions {
						max_age,
						max_uses,
						temporary,
					},
				)
			}
			AppAction::LeaveServer { guild_id } => state.leave_server(id(&guild_id)?),
			AppAction::LeaveGroup { channel_id } => state.leave_group(id(&channel_id)?),
			AppAction::RenameGroup { channel_id, name } => {
				state.edit_group(id(&channel_id)?, Some(name), Patch::Absent)
			}
			AppAction::CloseDm { channel_id } => state.close_dm(id(&channel_id)?),
			AppAction::SetConversationMuted { channel_id, muted } => {
				state.set_dm_muted(id(&channel_id)?, muted)
			}
			other => return self.apply_extension_server_action(state, other, commands),
		};
		queue(command, commands)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn apply(action: AppAction) -> (State, Command) {
		let mut state = test_support::demo_state();
		let mut commands = Vec::new();
		MessagingUi::default()
			.apply_extension_admin_action(&mut state, action, &mut commands)
			.unwrap();
		assert_eq!(commands.len(), 1);
		(state, commands.pop().unwrap())
	}

	/// Checks that a server notification change becomes the native server notification
	/// command with only the requested fields, and fails for an unknown server.
	#[test]
	fn server_notifications_use_the_native_server_action() {
		let (_, command) = apply(AppAction::SetServerNotifications {
			guild_id: "10".into(),
			level: Some(1),
			muted: None,
			suppress_everyone: Some(true),
			suppress_roles: None,
		});
		assert!(matches!(
			command,
			Command::ServerAction {
				action: client_core::server_actions::Action::Notifications {
					guild: Id(10),
					options: client_core::server_actions::NotificationOptions {
						level: Some(1),
						muted: None,
						suppress_everyone: Some(true),
						suppress_roles: None,
					},
				},
				..
			}
		));
		let mut state = test_support::demo_state();
		assert!(
			MessagingUi::default()
				.apply_extension_admin_action(
					&mut state,
					AppAction::SetServerNotifications {
						guild_id: "999".into(),
						level: Some(1),
						muted: None,
						suppress_everyone: None,
						suppress_roles: None,
					},
					&mut Vec::new(),
				)
				.is_err()
		);
	}

	#[test]
	fn channel_and_server_actions_use_native_admission() {
		let (_, command) = apply(AppAction::SetChannelMute {
			channel_id: "20".into(),
			duration_seconds: Some(3600),
		});
		assert!(matches!(
			command,
			Command::ChannelAction {
				channel: Id(20),
				action: Action::Mute(Mute::For(3600)),
				..
			}
		));

		let (_, command) = apply(AppAction::SetChannelNotifications {
			channel_id: "20".into(),
			level: 1,
		});
		assert!(matches!(
			command,
			Command::ChannelAction {
				channel: Id(20),
				action: Action::Notifications(1),
				..
			}
		));

		let (_, command) = apply(AppAction::SetGuildHideMuted {
			guild_id: "10".into(),
			hide: true,
		});
		assert!(matches!(
			command,
			Command::ChannelAction {
				guild: Id(10),
				action: Action::HideMuted(true),
				..
			}
		));

		let (_, command) = apply(AppAction::CreateChannel {
			guild_id: "10".into(),
			name: "sdk-room".into(),
			kind: "forum".into(),
		});
		assert!(
			matches!(command, Command::ChannelAction { guild: Id(10), action: Action::Create { name, kind: CreateKind::Forum }, .. } if name == "sdk-room")
		);

		let (_, command) = apply(AppAction::CreateServerInvite {
			guild_id: "10".into(),
			channel_id: Some("20".into()),
			max_age: 3600,
			max_uses: 5,
			temporary: true,
		});
		assert!(matches!(
			command,
			Command::ServerAction {
				action: client_core::server_actions::Action::CreateInvite {
					guild: Id(10),
					channel: Id(20),
					options: InviteOptions {
						max_age: 3600,
						max_uses: 5,
						temporary: true
					}
				},
				..
			}
		));
	}

	#[test]
	fn destructive_and_conversation_actions_keep_native_guards() {
		let (_, command) = apply(AppAction::DeleteChannel {
			channel_id: "20".into(),
		});
		assert!(matches!(
			command,
			Command::ChannelAction {
				channel: Id(20),
				action: Action::Delete,
				..
			}
		));

		let (_, command) = apply(AppAction::RenameGroup {
			channel_id: "29".into(),
			name: "SDK group".into(),
		});
		assert!(
			matches!(command, Command::GroupAction { action: client_core::group_actions::Action::Edit { channel: Id(29), name: Some(name), icon: Patch::Absent }, .. } if name == "SDK group")
		);

		let (_, command) = apply(AppAction::CloseDm {
			channel_id: "22".into(),
		});
		assert!(matches!(
			command,
			Command::UserAction {
				action: client_core::user_actions::Action::CloseDm(Id(22)),
				..
			}
		));

		let (_, command) = apply(AppAction::SetConversationMuted {
			channel_id: "29".into(),
			muted: true,
		});
		assert!(matches!(
			command,
			Command::UserAction {
				action: client_core::user_actions::Action::Mute {
					channel: Id(29),
					muted: true
				},
				..
			}
		));

		let mut state = test_support::demo_state();
		let mut commands = Vec::new();
		assert!(
			MessagingUi::default()
				.apply_extension_admin_action(
					&mut state,
					AppAction::CloseDm {
						channel_id: "29".into()
					},
					&mut commands,
				)
				.is_err()
		);
		assert!(commands.is_empty());
	}
}
