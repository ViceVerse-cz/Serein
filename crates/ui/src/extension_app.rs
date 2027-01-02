//! Explicitly confirmed extension proposals reuse the ordinary native UI paths.
use crate::{ExtensionContext, ExtensionRequest, MessagingUi, design};
use client_core::{Command, State};
use extensions::{
	ActionResult, ActionResultCode, ActionResultStatus, AppAction, AppView, HostEffect,
	LocalSettingsSnapshot, NotificationSettingsSnapshot,
};
use model::Id;

pub(crate) struct ConfirmedEffect {
	pub plugin: String,
	pub context: ExtensionContext,
	pub effect: HostEffect,
}

fn tr(key: &str) -> String {
	crate::i18n::translate(key)
}

/// A catalog message with displayable arguments, for proposals that quote IDs and content.
fn t(key: &str, args: &[(&'static str, &dyn std::fmt::Display)]) -> String {
	let values: Vec<String> = args.iter().map(|(_, value)| value.to_string()).collect();
	let pairs: Vec<(&'static str, &str)> = args
		.iter()
		.zip(&values)
		.map(|((name, _), value)| (*name, value.as_str()))
		.collect();
	crate::i18n::translate_args(key, &pairs)
}

fn flag(value: bool) -> String {
	tr(if value {
		"search-filters-show-true"
	} else {
		"search-filters-show-false"
	})
}

fn on_off(value: bool) -> String {
	tr(if value {
		"extension-app-on"
	} else {
		"extension-app-off"
	})
}

/// Display names for the wire values the native handlers accept; anything else is shown as sent.
fn status_name(value: &str) -> String {
	model::PresenceStatus::parse(value).map_or_else(
		|| value.to_owned(),
		|status| tr(crate::account_menu::presence_status_key(status)),
	)
}

fn profile_name(value: &str) -> String {
	match value {
		"voice_isolation" => tr("voice-settings-profile-isolation"),
		"studio" => tr("voice-settings-profile-studio"),
		"custom" => tr("voice-settings-profile-custom"),
		_ => value.to_owned(),
	}
}

fn suppression_name(value: &str) -> String {
	match value {
		"off" => tr("voice-voice-processing-controls-off"),
		"auto" => tr("gpu-automatic"),
		"rnnoise" => "RNNoise".into(),
		"webrtc" => "WebRTC".into(),
		"deepfilternet" => "DeepFilterNet".into(),
		_ => value.to_owned(),
	}
}

fn setting(lines: &mut Vec<String>, label: &str, value: Option<impl std::fmt::Display>) {
	if let Some(value) = value {
		lines.push(format!("{}: {value}", tr(label)));
	}
}

/// The sentence shown for an app action in a plugin's proposal.
fn app_action_description(action: &AppAction) -> String {
	match action {
		AppAction::RequestMessageSearch { query, .. } => {
			t("extension-app-request-message-search", &[("query", query)])
		}
		AppAction::RequestPins { .. } => tr("extension-app-request-pins"),
		AppAction::RequestArchives {
			parent_id, kind, ..
		} => t(
			match kind {
				extensions::ArchiveQueryKind::Public => "extension-app-request-public-archives",
				extensions::ArchiveQueryKind::Private => "extension-app-request-private-archives",
				extensions::ArchiveQueryKind::JoinedPrivate => {
					"extension-app-request-joined-private-archives"
				}
			},
			&[("channel", parent_id)],
		),
		AppAction::RequestMemberSearch { channel_id, query } => t(
			"extension-app-request-member-search",
			&[("channel", channel_id), ("query", query)],
		),
		AppAction::RequestProfile { user_id, .. } => {
			t("extension-app-request-profile", &[("user", user_id)])
		}
		AppAction::RequestGifs { query } => match query.as_deref() {
			Some(query) => t("extension-app-request-gif-results", &[("query", &query)]),
			None => tr("extension-app-request-gif-categories"),
		},
		AppAction::SetMessagingSettings { .. } => tr("extension-app-set-messaging-settings"),
		AppAction::SetGuildFolders { .. } => tr("extension-app-set-guild-folders"),
		AppAction::OpenJoinServer { invite } => {
			t("extension-app-open-join-server", &[("invite", invite)])
		}
		AppAction::SendServerInvite { guild_id, user_id } => t(
			"extension-app-send-server-invite",
			&[("server", guild_id), ("user", user_id)],
		),
		AppAction::OpenServerAdmin { guild_id, page } => t(
			match page {
				extensions::ServerAdminPage::Emoji => "extension-app-open-server-emoji",
				extensions::ServerAdminPage::Members => "extension-app-open-server-members",
				extensions::ServerAdminPage::Roles => "extension-app-open-server-roles",
				extensions::ServerAdminPage::Invites => "extension-app-open-server-invites",
				extensions::ServerAdminPage::AuditLog => "extension-app-open-server-audit-log",
			},
			&[("server", guild_id)],
		),
		AppAction::OpenGroupEditor { channel_id } => t(
			"extension-app-open-group-editor",
			&[("channel", channel_id)],
		),
		AppAction::OpenExternalLink { url } => t(
			"extension-app-open-external-link",
			&[(
				"url",
				&crate::markdown::external_url(url).unwrap_or_else(|| url.clone()),
			)],
		),
		AppAction::SendMessage {
			channel_id,
			content,
		} => t(
			"extension-app-send-message",
			&[("channel", channel_id), ("content", content)],
		),
		AppAction::SendReply {
			channel_id,
			message_id,
			content,
			mention,
		} => t(
			"extension-app-send-reply",
			&[
				("message", message_id),
				("channel", channel_id),
				("mention", &flag(*mention)),
				("content", content),
			],
		),
		AppAction::SendSticker {
			channel_id,
			sticker_id,
		} => t(
			"extension-app-send-sticker",
			&[("sticker", sticker_id), ("channel", channel_id)],
		),
		AppAction::ForwardMessage {
			channel_id,
			message_id,
			target_channel_ids,
			note,
		} => t(
			"extension-app-forward-message",
			&[
				("message", message_id),
				("channel", channel_id),
				("targets", &target_channel_ids.join(", ")),
				("note", note),
			],
		),
		AppAction::EditMessage {
			channel_id,
			message_id,
			content,
		} => t(
			"extension-app-edit-message",
			&[
				("message", message_id),
				("channel", channel_id),
				("content", content),
			],
		),
		AppAction::DeleteMessage {
			channel_id,
			message_id,
		} => t(
			"extension-app-delete-message",
			&[("message", message_id), ("channel", channel_id)],
		),
		AppAction::SetReaction {
			channel_id,
			message_id,
			emoji,
			add,
		} => t(
			if *add {
				"extension-app-add-reaction"
			} else {
				"extension-app-remove-reaction"
			},
			&[
				("emoji", emoji),
				("message", message_id),
				("channel", channel_id),
			],
		),
		AppAction::SetMessagePinned {
			channel_id,
			message_id,
			pinned,
		} => t(
			if *pinned {
				"extension-app-pin-message"
			} else {
				"extension-app-unpin-message"
			},
			&[("message", message_id), ("channel", channel_id)],
		),
		AppAction::MarkRead {
			channel_id,
			message_id,
		} => t(
			"extension-app-mark-read",
			&[("channel", channel_id), ("message", message_id)],
		),
		AppAction::MarkUnread {
			channel_id,
			message_id,
		} => t(
			"extension-app-mark-unread",
			&[("channel", channel_id), ("message", message_id)],
		),
		AppAction::MarkChannelRead { channel_id } => t(
			"extension-app-mark-channel-read",
			&[("channel", channel_id)],
		),
		AppAction::MarkGuildRead { guild_id } => {
			t("extension-app-mark-server-read", &[("server", guild_id)])
		}
		AppAction::JumpToUnread => tr("extension-app-jump-to-unread"),
		AppAction::CreateThread {
			channel_id,
			name,
			message_id,
		} => t(
			"extension-app-create-thread",
			&[
				("channel", channel_id),
				("name", name),
				(
					"starter",
					&message_id
						.as_deref()
						.map_or_else(|| tr("extension-app-none"), str::to_owned),
				),
			],
		),
		AppAction::CreateForumPost {
			parent_id,
			title,
			content,
		} => t(
			"extension-app-create-forum-post",
			&[
				("channel", parent_id),
				("title", title),
				("content", content),
			],
		),
		AppAction::SetThreadArchived {
			channel_id,
			archived,
		} => t(
			if *archived {
				"extension-app-archive-thread"
			} else {
				"extension-app-unarchive-thread"
			},
			&[("thread", channel_id)],
		),
		AppAction::SetThreadLocked { channel_id, locked } => t(
			if *locked {
				"extension-app-lock-thread"
			} else {
				"extension-app-unlock-thread"
			},
			&[("thread", channel_id)],
		),
		AppAction::SetThreadFollowed {
			channel_id,
			followed,
		} => t(
			if *followed {
				"extension-app-follow-thread"
			} else {
				"extension-app-unfollow-thread"
			},
			&[("thread", channel_id)],
		),
		AppAction::SetThreadPinned { channel_id, pinned } => t(
			if *pinned {
				"extension-app-pin-forum-post"
			} else {
				"extension-app-unpin-forum-post"
			},
			&[("thread", channel_id)],
		),
		AppAction::RenameThread { channel_id, name } => t(
			"extension-app-rename-thread",
			&[("thread", channel_id), ("name", name)],
		),
		AppAction::OpenFriendDm { user_id } => {
			t("extension-app-open-friend-dm", &[("user", user_id)])
		}
		AppAction::SetFriendNickname { user_id, text } => t(
			"extension-app-set-friend-nickname",
			&[("user", user_id), ("text", text)],
		),
		AppAction::SetUserNote { user_id, text } => t(
			"extension-app-set-user-note",
			&[("user", user_id), ("text", text)],
		),
		AppAction::AddFriend { username } => {
			t("extension-app-add-friend", &[("username", username)])
		}
		AppAction::RemoveFriend { user_id } => {
			t("extension-app-remove-friend", &[("user", user_id)])
		}
		AppAction::ResolveFriendRequest { user_id, accept } => t(
			if *accept {
				"extension-app-accept-friend-request"
			} else {
				"extension-app-reject-friend-request"
			},
			&[("user", user_id)],
		),
		AppAction::SetUserBlocked { user_id, blocked } => t(
			if *blocked {
				"extension-app-block-user"
			} else {
				"extension-app-unblock-user"
			},
			&[("user", user_id)],
		),
		AppAction::SetActivitySharing { enabled } => tr(if *enabled {
			"extension-app-enable-activity-sharing"
		} else {
			"extension-app-disable-activity-sharing"
		}),
		AppAction::SetOwnProfile { profile } => {
			let mut lines = vec![tr("extension-app-change-profile")];
			setting(
				&mut lines,
				"settings-account-page-display-name",
				profile.global_name.as_deref(),
			);
			setting(&mut lines, "extension-app-bio", profile.bio.as_deref());
			setting(
				&mut lines,
				"extension-app-pronouns",
				profile.pronouns.as_deref(),
			);
			setting(
				&mut lines,
				"extension-app-accent-color",
				profile.accent_color.map(|color| format!("#{color:06X}")),
			);
			if profile.clear_global_name {
				lines.push(tr("extension-app-clear-display-name"));
			}
			if profile.clear_accent_color {
				lines.push(tr("extension-app-clear-accent-color"));
			}
			lines.join("\n")
		}
		AppAction::SetOwnPresence { presence } => {
			let mut lines = vec![tr("extension-app-change-status")];
			setting(
				&mut lines,
				"network-auto-status",
				presence.status.as_deref().map(status_name),
			);
			setting(
				&mut lines,
				"extension-app-custom-status",
				presence.custom_status.as_deref(),
			);
			setting(
				&mut lines,
				"extension-app-clear-after",
				presence.clear_after_seconds,
			);
			lines.join("\n")
		}
		AppAction::SetAudioSettings { settings } => {
			let mut lines = vec![tr("extension-app-change-audio-settings")];
			setting(
				&mut lines,
				"extension-app-input-gain",
				settings.input_percent,
			);
			setting(
				&mut lines,
				"extension-app-output-gain",
				settings.output_percent,
			);
			setting(
				&mut lines,
				"voice-voice-popup-content-push-to-talk",
				settings.push_to_talk.map(flag),
			);
			setting(
				&mut lines,
				"voice-voice-processing-controls-input-profile",
				settings.input_profile.as_deref().map(profile_name),
			);
			setting(
				&mut lines,
				"voice-voice-processing-controls-noise-suppression",
				settings.suppression.as_deref().map(suppression_name),
			);
			setting(
				&mut lines,
				"voice-voice-processing-controls-suppression-strength",
				settings.suppression_level,
			);
			setting(
				&mut lines,
				"voice-voice-processing-controls-echo-cancellation",
				settings.echo_cancellation.map(flag),
			);
			setting(
				&mut lines,
				"extension-app-automatic-gain",
				settings.automatic_gain.map(flag),
			);
			setting(
				&mut lines,
				"extension-app-microphone-sensitivity",
				settings.sensitivity_db,
			);
			if settings.open_microphone {
				lines.push(tr("extension-app-microphone-always-open"));
			}
			lines.join("\n")
		}
		AppAction::SetParticipantAudio {
			user_id,
			volume_percent,
			muted,
		} => {
			let mut lines = vec![t(
				"extension-app-change-participant-audio",
				&[("user", user_id)],
			)];
			setting(&mut lines, "extension-app-volume", *volume_percent);
			setting(&mut lines, "extension-app-locally-muted", muted.map(flag));
			lines.join("\n")
		}
		AppAction::SetStreamAudio {
			volume_percent,
			muted,
		} => {
			let mut lines = vec![tr("extension-app-change-stream-audio")];
			setting(&mut lines, "extension-app-volume", *volume_percent);
			setting(&mut lines, "extension-app-muted", muted.map(flag));
			lines.join("\n")
		}
		AppAction::WatchStream { user_id } => t("extension-app-watch-stream", &[("user", user_id)]),
		AppAction::StopWatching => tr("extension-app-stop-watching"),
		AppAction::DeclineCall { channel_id } => {
			t("extension-app-decline-call", &[("channel", channel_id)])
		}
		AppAction::JoinVoice {
			channel_id,
			ring,
			muted,
			deafened,
		} => t(
			"extension-app-join-voice",
			&[
				("channel", channel_id),
				("ring", &flag(*ring)),
				("muted", &flag(*muted)),
				("deafened", &flag(*deafened)),
			],
		),
		AppAction::SetCamera { enabled } => tr(if *enabled {
			"extension-app-enable-camera"
		} else {
			"extension-app-disable-camera"
		}),
		AppAction::OpenAttachmentPicker { channel_id } => t(
			"extension-app-open-attachment-picker",
			&[("channel", channel_id)],
		),
		AppAction::SelectAudioDevices {
			input_id,
			output_id,
		} => {
			let unchanged = tr("extension-app-unchanged");
			t(
				"extension-app-select-audio-devices",
				&[
					("input", &input_id.as_deref().unwrap_or(&unchanged)),
					("output", &output_id.as_deref().unwrap_or(&unchanged)),
				],
			)
		}
		AppAction::RefreshMediaDevices => tr("extension-app-refresh-media-devices"),
		AppAction::SelectCameraDevice { device_id } => t(
			"extension-app-select-camera",
			&[(
				"device",
				&device_id
					.as_deref()
					.map_or_else(|| tr("extension-app-system-default"), str::to_owned),
			)],
		),
		AppAction::OpenScreenSharePicker => tr("extension-app-open-screen-share-picker"),
		AppAction::StopScreenShare => tr("extension-app-stop-screen-share"),
		AppAction::SetChannelMute {
			channel_id,
			duration_seconds,
		} => match duration_seconds {
			None => t("extension-app-channel-mute-off", &[("channel", channel_id)]),
			Some(0) => t(
				"extension-app-channel-mute-forever",
				&[("channel", channel_id)],
			),
			Some(seconds) => t(
				"extension-app-channel-mute-seconds",
				&[("channel", channel_id), ("seconds", seconds)],
			),
		},
		AppAction::SetChannelNotifications { channel_id, level } => t(
			"extension-app-channel-notifications",
			&[("level", level), ("channel", channel_id)],
		),
		AppAction::SetGuildHideMuted { guild_id, hide } => t(
			if *hide {
				"extension-app-hide-muted-channels"
			} else {
				"extension-app-show-muted-channels"
			},
			&[("server", guild_id)],
		),
		AppAction::SetServerNotifications {
			guild_id,
			level,
			muted,
			suppress_everyone,
			suppress_roles,
		} => {
			let mut changes = Vec::new();
			if let Some(level) = level {
				changes.push(tr(match level {
					0 => "extension-app-notify-all",
					1 => "extension-app-notify-mentions",
					2 => "extension-app-notify-nothing",
					_ => "extension-app-notify-default",
				}));
			}
			if let Some(muted) = muted {
				changes.push(tr(if *muted {
					"extension-app-mute"
				} else {
					"extension-app-unmute"
				}));
			}
			for (value, suppressed, allowed) in [
				(
					suppress_everyone,
					"extension-app-suppress-everyone",
					"extension-app-allow-everyone",
				),
				(
					suppress_roles,
					"extension-app-suppress-roles",
					"extension-app-allow-roles",
				),
			] {
				if let Some(suppress) = value {
					changes.push(tr(if *suppress { suppressed } else { allowed }));
				}
			}
			t(
				"extension-app-server-notifications",
				&[("server", guild_id), ("changes", &changes.join(", "))],
			)
		}
		AppAction::CreateChannel {
			guild_id,
			name,
			kind,
		} => match kind.as_str() {
			// The kinds the native handler accepts; anything else is rejected, so it is shown as sent.
			"text" | "voice" | "forum" => t(
				match kind.as_str() {
					"text" => "extension-app-create-text-channel",
					"voice" => "extension-app-create-voice-channel",
					_ => "extension-app-create-forum-channel",
				},
				&[("server", guild_id), ("name", name)],
			),
			_ => t(
				"extension-app-create-channel",
				&[("kind", kind), ("server", guild_id), ("name", name)],
			),
		},
		AppAction::CreateCategory { guild_id, name } => t(
			"extension-app-create-category",
			&[("server", guild_id), ("name", name)],
		),
		AppAction::DuplicateChannel { channel_id, name } => t(
			"extension-app-duplicate-channel",
			&[("channel", channel_id), ("name", name)],
		),
		AppAction::EditChannel {
			channel_id, after, ..
		} => t(
			"extension-app-edit-channel",
			&[
				("channel", channel_id),
				("name", &after.name),
				("topic", &after.topic),
			],
		),
		AppAction::DeleteChannel { channel_id } => {
			t("extension-app-delete-channel", &[("channel", channel_id)])
		}
		AppAction::MoveChannel {
			channel_id,
			parent_id,
			position,
			..
		} => t(
			"extension-app-move-channel",
			&[
				("channel", channel_id),
				(
					"parent",
					&parent_id
						.as_deref()
						.map_or_else(|| tr("extension-app-none"), str::to_owned),
				),
				("position", position),
			],
		),
		AppAction::CreateServerInvite {
			guild_id,
			channel_id,
			max_age,
			max_uses,
			temporary,
		} => t(
			"extension-app-create-server-invite",
			&[
				("server", guild_id),
				(
					"channel",
					&channel_id
						.as_deref()
						.map_or_else(|| tr("extension-app-automatic"), str::to_owned),
				),
				("seconds", max_age),
				("uses", max_uses),
				("temporary", &flag(*temporary)),
			],
		),
		AppAction::LeaveServer { guild_id } => {
			t("extension-app-leave-server", &[("server", guild_id)])
		}
		AppAction::UpdateServerSettings { guild_id, .. } => t(
			"extension-app-update-server-settings",
			&[("server", guild_id)],
		),
		AppAction::CreateRole { guild_id, role } => t(
			"extension-app-create-role",
			&[
				("server", guild_id),
				(
					"name",
					&role
						.name
						.as_deref()
						.map_or_else(|| tr("extension-app-new-role"), str::to_owned),
				),
			],
		),
		AppAction::EditRole {
			guild_id, role_id, ..
		} => t(
			"extension-app-edit-role",
			&[("role", role_id), ("server", guild_id)],
		),
		AppAction::DeleteRole { guild_id, role_id } => t(
			"extension-app-delete-role",
			&[("role", role_id), ("server", guild_id)],
		),
		AppAction::MoveRole {
			guild_id,
			role_id,
			position,
		} => t(
			"extension-app-move-role",
			&[
				("role", role_id),
				("server", guild_id),
				("position", position),
			],
		),
		AppAction::SetMemberRole {
			guild_id,
			user_id,
			role_id,
			assigned,
		} => t(
			if *assigned {
				"extension-app-assign-member-role"
			} else {
				"extension-app-remove-member-role"
			},
			&[("role", role_id), ("user", user_id), ("server", guild_id)],
		),
		AppAction::SetMemberNickname {
			guild_id,
			user_id,
			nickname,
		} => t(
			"extension-app-set-member-nickname",
			&[
				("user", user_id),
				("server", guild_id),
				("nickname", nickname),
			],
		),
		AppAction::KickMember { guild_id, user_id } => t(
			"extension-app-kick-member",
			&[("user", user_id), ("server", guild_id)],
		),
		AppAction::PruneMembers {
			guild_id,
			days,
			execute,
		} => t(
			if *execute {
				"extension-app-prune-members"
			} else {
				"extension-app-preview-prune-members"
			},
			&[("days", days), ("server", guild_id)],
		),
		AppAction::SetMemberListVisible { guild_id, enabled } => t(
			if *enabled {
				"extension-app-show-member-list"
			} else {
				"extension-app-hide-member-list"
			},
			&[("server", guild_id)],
		),
		AppAction::RenameServerEmoji {
			guild_id,
			emoji_id,
			name,
		} => t(
			"extension-app-rename-emoji",
			&[("emoji", emoji_id), ("server", guild_id), ("name", name)],
		),
		AppAction::DeleteServerEmoji { guild_id, emoji_id } => t(
			"extension-app-delete-emoji",
			&[("emoji", emoji_id), ("server", guild_id)],
		),
		AppAction::LeaveGroup { channel_id } => {
			t("extension-app-leave-group", &[("channel", channel_id)])
		}
		AppAction::RenameGroup { channel_id, name } => t(
			"extension-app-rename-group",
			&[("channel", channel_id), ("name", name)],
		),
		AppAction::CloseDm { channel_id } => {
			t("extension-app-close-dm", &[("channel", channel_id)])
		}
		AppAction::SetConversationMuted { channel_id, muted } => t(
			if *muted {
				"extension-app-mute-conversation"
			} else {
				"extension-app-unmute-conversation"
			},
			&[("channel", channel_id)],
		),
	}
}

pub(crate) fn effect_description(effect: &HostEffect) -> String {
	match effect {
		HostEffect::AppAction { action } | HostEffect::TrackedAppAction { action, .. } => {
			app_action_description(action)
		}
		HostEffect::Navigate { channel_id } => {
			t("extension-app-navigate", &[("channel", channel_id)])
		}
		HostEffect::Home => tr("extension-app-home"),
		HostEffect::OpenView { view } => tr(view_label(*view)),
		HostEffect::OpenProfile { user_id } => {
			t("extension-app-open-profile", &[("user", user_id)])
		}
		HostEffect::JumpToMessage {
			channel_id,
			message_id,
		} => t(
			"extension-app-jump-to-message",
			&[("message", message_id), ("channel", channel_id)],
		),
		HostEffect::Search { query } => t("extension-app-search", &[("query", query)]),
		HostEffect::Notice { text } => t("extension-app-notice", &[("text", text)]),
		HostEffect::CopyText { text } => t("extension-app-copy-text", &[("text", text)]),
		HostEffect::SetVoice { muted, deafened } => t(
			"extension-app-set-voice",
			&[
				(
					"muted",
					&tr(if *muted {
						"extension-app-muted-state"
					} else {
						"extension-app-unmuted-state"
					}),
				),
				(
					"deafened",
					&tr(if *deafened {
						"extension-app-deafened-state"
					} else {
						"extension-app-undeafened-state"
					}),
				),
			],
		),
		HostEffect::LeaveVoice => tr("extension-app-leave-voice"),
		HostEffect::SetLocalSettings { settings } => {
			let mut lines = vec![tr("extension-app-change-local-settings")];
			if let Some(value) = settings.zoom_percent {
				lines.push(format!("{}: {value}%", tr("reading-zoom-row-zoom")));
			}
			if let Some(value) = settings.sidebar_width {
				lines.push(format!(
					"{}: {value}",
					tr("reading-layout-settings-sidebar-width")
				));
			}
			for (label, value) in [
				("extension-app-show-members", settings.show_members),
				(
					"reading-chat-reading-settings-animate-gifs",
					settings.animate_gifs,
				),
				(
					"reading-chat-reading-settings-smooth-scrolling",
					settings.smooth_scrolling,
				),
				("extension-app-hide-media-links", settings.hide_media_links),
			] {
				setting(&mut lines, label, value.map(on_off));
			}
			if let Some(value) = settings.scroll_speed_percent {
				lines.push(format!("{}: {value}%", tr("extension-app-scroll-speed")));
			}
			lines.join("\n")
		}
		HostEffect::SetNotificationSettings { settings } => {
			let mut lines = vec![tr("extension-app-change-notification-settings")];
			if let Some(value) = settings.volume {
				lines.push(format!("{}: {value}%", tr("extension-app-sound-volume")));
			}
			for (label, value) in [
				("extension-app-sound-new-message", settings.new_message),
				(
					"extension-app-sound-current-channel",
					settings.current_channel,
				),
				("extension-app-sound-incoming-ring", settings.incoming_ring),
				("extension-app-sound-outgoing-ring", settings.outgoing_ring),
				("extension-app-sound-disable", settings.disable_sounds),
				("extension-app-sound-unread-badge", settings.unread_badge),
				("extension-app-sound-mute", settings.mute),
				("extension-app-sound-unmute", settings.unmute),
				("extension-app-sound-deafen", settings.deafen),
				("extension-app-sound-undeafen", settings.undeafen),
				("extension-app-sound-camera-on", settings.camera_on),
				("extension-app-sound-screen-share", settings.screen_share_on),
				("extension-app-sound-user-join", settings.user_join),
				("extension-app-sound-user-leave", settings.user_leave),
			] {
				setting(&mut lines, label, value.map(on_off));
			}
			lines.join("\n")
		}
	}
}

/// The catalog key for the button that applies a proposal.
pub(crate) fn effect_button(effect: &HostEffect) -> &'static str {
	match effect {
		HostEffect::AppAction {
			action: AppAction::DeleteMessage { .. },
		} => "extension-app-apply-delete-message",
		HostEffect::AppAction {
			action: AppAction::SendMessage { .. },
		} => "extension-app-apply-send-message",
		HostEffect::AppAction {
			action: AppAction::JoinVoice { .. },
		} => "extension-app-apply-join-call",
		HostEffect::AppAction {
			action: AppAction::SetCamera { enabled: true },
		} => "extension-app-apply-enable-camera",
		HostEffect::AppAction {
			action: AppAction::OpenExternalLink { .. },
		}
		| HostEffect::TrackedAppAction {
			action: AppAction::OpenExternalLink { .. },
			..
		} => "extension-app-apply-open-external-link",
		HostEffect::AppAction { .. } | HostEffect::TrackedAppAction { .. } => {
			"extension-app-apply-confirm-action"
		}
		HostEffect::CopyText { .. } => "extension-app-apply-copy-text",
		HostEffect::Notice { .. } => "extension-app-apply-show-notice",
		HostEffect::SetVoice { .. } => "extension-app-apply-change-call-audio",
		HostEffect::LeaveVoice => "extension-app-apply-leave-call",
		HostEffect::SetLocalSettings { .. } => "extension-app-apply-change-settings",
		HostEffect::SetNotificationSettings { .. } => "extension-app-apply-change-notifications",
		HostEffect::Search { .. } => "extension-app-apply-search",
		_ => "extension-app-apply-open-view",
	}
}

/// The whole "Open …" sentence per view, so catalogs can inflect the view name.
fn view_label(view: AppView) -> &'static str {
	match view {
		AppView::Friends => "extension-app-open-view-friends",
		AppView::Search => "extension-app-open-view-search",
		AppView::Pins => "extension-app-open-view-pins",
		AppView::Members => "extension-app-open-view-members",
		AppView::Threads => "extension-app-open-view-threads",
		AppView::Settings => "extension-app-open-view-settings",
		AppView::Account => "extension-app-open-view-account",
		AppView::ProfileSettings => "extension-app-open-view-profile-settings",
		AppView::Appearance => "extension-app-open-view-appearance",
		AppView::MessagingPermissions => "extension-app-open-view-messaging-permissions",
		AppView::Notifications => "extension-app-open-view-notifications",
		AppView::Activity => "extension-app-open-view-activity",
		AppView::Extensions => "extension-app-open-view-extensions",
		AppView::Themes => "extension-app-open-view-themes",
		AppView::VoiceSettings => "extension-app-open-view-voice-settings",
		AppView::Keybinds => "extension-app-open-view-keybinds",
		AppView::Storage => "extension-app-open-view-storage",
		AppView::Updates => "extension-app-open-view-updates",
	}
}

fn active_channel(state: &State) -> Result<Id, &'static str> {
	state
		.selected
		.filter(|channel| {
			state.can_read_history(*channel)
				&& state.freshness != model::Freshness::Unavailable
				&& state
					.channel(*channel)
					.is_some_and(|channel| channel.supports_text())
		})
		.ok_or("extension-error-this-conversation-is-no-longer-accessible")
}

impl MessagingUi {
	pub fn extension_local_settings(&self) -> LocalSettingsSnapshot {
		let settings = self.reading_preferences;
		LocalSettingsSnapshot {
			zoom_percent: settings.zoom_percent,
			sidebar_width: settings.sidebar_width,
			show_members: settings.show_members,
			animate_gifs: settings.animate_gifs,
			hide_media_links: settings.hide_media_links,
			smooth_scrolling: Some(settings.smooth_scrolling),
			scroll_speed_percent: Some(settings.scroll_speed_percent),
		}
	}

	pub fn extension_notification_settings(&self) -> NotificationSettingsSnapshot {
		let settings = self.notification_options;
		NotificationSettingsSnapshot {
			new_message: settings.new_message,
			current_channel: settings.current_channel,
			incoming_ring: settings.incoming_ring,
			outgoing_ring: settings.outgoing_ring,
			disable_sounds: settings.disable_sounds,
			unread_badge: settings.unread_badge,
			mute: settings.mute,
			unmute: settings.unmute,
			deafen: settings.deafen,
			undeafen: settings.undeafen,
			camera_on: settings.camera_on,
			screen_share_on: settings.screen_share_on,
			user_join: settings.user_join,
			user_leave: settings.user_leave,
			volume: settings.volume,
		}
	}

	/// Applies granted background changes queued by plugins, with the same checks as an
	/// approved effect; a rejected change is reported in the extension status, not a dialog.
	pub(crate) fn apply_background_effects(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		for effect in self.extensions.take_background_effects() {
			let plugin = effect.plugin.clone();
			let granted = self.extensions.entries.iter().any(|entry| {
				entry.manifest.id == plugin
					&& entry
						.manifest
						.capabilities
						.contains(&extensions::Capability::BackgroundEffects)
			}) && matches!(&effect.effect, HostEffect::AppAction { action } if action.runs_in_background());
			let result = if !granted {
				Err("extension-error-background-changes-are-not-granted-for-this-action".into())
			} else if matches!(&effect.effect, HostEffect::AppAction { action }
				if crate::extension_admin_actions::background_change_is_unchanged(state, action))
			{
				Ok(())
			} else {
				self.apply_extension_effect(ctx, state, effect, commands)
			};
			if let Err(error) = result {
				self.extensions.notify(
					crate::design::Level::Warning,
					crate::i18n::translate_args(
						"extension-app-background-change-failed",
						&[
							("plugin", &plugin),
							("error", &crate::i18n::translate_if_key(&error)),
						],
					),
				);
			}
		}
	}

	pub(crate) fn apply_extension_effect(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		confirmed: ConfirmedEffect,
		commands: &mut Vec<Command>,
	) -> Result<(), String> {
		let ConfirmedEffect {
			plugin,
			context,
			effect,
		} = confirmed;
		let (request_id, effect) = match effect {
			HostEffect::TrackedAppAction { request_id, action } => {
				let entry = self
					.extensions
					.entries
					.iter()
					.find(|entry| {
						entry.manifest.id == plugin && entry.enabled && !entry.cleanup_pending
					})
					.ok_or("extension-error-the-extension-is-no-longer-enabled")?;
				HostEffect::TrackedAppAction {
					request_id: request_id.clone(),
					action: action.clone(),
				}
				.validate(&entry.manifest)
				.map_err(|error| error.to_string())?;
				(Some(request_id), HostEffect::AppAction { action })
			}
			effect => (None, effect),
		};
		let rejection_code = if !context.is_current(state) {
			ActionResultCode::ContextChanged
		} else if state.user.is_none()
			|| !(state.demo || state.auth == client_core::auth::AuthState::Authenticated)
		{
			ActionResultCode::Unavailable
		} else if context.channel.is_some_and(|channel| {
			!state.can_view(channel) || state.freshness == model::Freshness::Unavailable
		}) {
			ActionResultCode::Denied
		} else {
			ActionResultCode::Failed
		};
		let feedback_context = context.clone();
		let feedback_plugin = plugin.clone();
		let result = self.apply_extension_effect_inner(
			ctx,
			state,
			ConfirmedEffect {
				plugin,
				context,
				effect,
			},
			commands,
		);
		if let Some(request_id) = request_id {
			let code = match &result {
				Ok(()) => ActionResultCode::Accepted,
				Err(_) => rejection_code,
			};
			self.extensions.queue(
				ctx,
				ExtensionRequest::ActionResult {
					id: feedback_plugin,
					result: ActionResult {
						request_id,
						status: if result.is_ok() {
							ActionResultStatus::Accepted
						} else {
							ActionResultStatus::Rejected
						},
						code,
					},
					context: feedback_context,
				},
			);
		}
		result
	}

	fn apply_extension_effect_inner(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		confirmed: ConfirmedEffect,
		commands: &mut Vec<Command>,
	) -> Result<(), String> {
		if !confirmed.context.is_current(state)
			|| state.user.is_none()
			|| !(state.demo || state.auth == client_core::auth::AuthState::Authenticated)
		{
			return Err(
				"extension-error-the-account-or-conversation-changed-run-the-extension".into(),
			);
		}
		if confirmed.context.channel.is_some_and(|channel| {
			!state.can_view(channel) || state.freshness == model::Freshness::Unavailable
		}) {
			return Err("extension-error-this-conversation-is-no-longer-accessible".into());
		}
		let entry = self
			.extensions
			.entries
			.iter()
			.find(|entry| {
				entry.manifest.id == confirmed.plugin && entry.enabled && !entry.cleanup_pending
			})
			.ok_or("extension-error-the-extension-is-no-longer-enabled")?;
		confirmed
			.effect
			.validate(&entry.manifest)
			.map_err(|error| error.to_string())?;
		let plugin_name = entry.manifest.name.clone();
		match confirmed.effect {
			HostEffect::TrackedAppAction { .. } => {
				unreachable!("tracked effects are normalized before dispatch")
			}
			HostEffect::AppAction { action } => {
				let call = state.voice.active.as_ref();
				let watch_changed = match action {
					AppAction::SetStreamAudio { .. } => {
						call.map(|call| call.watching).unwrap_or_default()
							!= confirmed.context.watched_streams
					}
					AppAction::StopWatching => {
						call.and_then(client_core::voice::Call::primary_watched_stream)
							!= confirmed
								.context
								.watched_streams
								.into_iter()
								.flatten()
								.next()
					}
					_ => false,
				};
				if watch_changed {
					return Err(
						"extension-error-the-watched-stream-changed-run-the-extension-again".into(),
					);
				}
				if matches!(
					action,
					AppAction::SetParticipantAudio { .. }
						| AppAction::SetStreamAudio { .. }
						| AppAction::WatchStream { .. }
						| AppAction::StopWatching
						| AppAction::SetCamera { .. }
				) {
					self.extension_voice_current(state, confirmed.context.voice_request)?;
				}
				match action {
					AppAction::JoinVoice {
						channel_id,
						ring,
						muted,
						deafened,
					} => {
						let current = state
							.voice
							.active
							.as_ref()
							.map(|call| (call.channel, call.request));
						if current != confirmed.context.voice_request {
							return Err(
								"extension-error-the-call-changed-run-the-extension-again".into()
							);
						}
						let channel = Id(channel_id
							.parse()
							.map_err(|_| "extension-error-invalid-channel-identifier")?);
						self.request_call_with_audio(
							state, channel, ring, muted, deafened, commands,
						)?;
					}
					AppAction::SetCamera { enabled } => {
						if enabled && !self.voice_camera_available {
							return Err("extension-error-camera-capture-is-unavailable".into());
						}
						let call = state
							.voice
							.active
							.as_ref()
							.ok_or("extension-error-no-active-call")?;
						if call.camera != enabled {
							commands.push(
								state
									.set_call_camera(enabled)
									.ok_or("extension-error-camera-controls-are-unavailable")?,
							);
						}
					}
					AppAction::OpenExternalLink { url } => {
						// The frame after this proposal routes the tracked URL through the
						// native external-link confirmation instead of opening it here.
						self.timeline.browser_opening = Some(
							crate::markdown::external_url(&url)
								.ok_or("extension-error-the-external-url-is-invalid")?,
						);
					}
					action => self.apply_extension_app_action(state, action, commands)?,
				}
			}
			HostEffect::Navigate { channel_id } => {
				self.extension_navigate(state, &channel_id, None, commands)?
			}
			HostEffect::JumpToMessage {
				channel_id,
				message_id,
			} => {
				self.extension_navigate(state, &channel_id, Some(&message_id), commands)?;
			}
			HostEffect::Home
			| HostEffect::OpenView {
				view: AppView::Friends,
			} => {
				if !self.server_settings.navigate_away(state) {
					return Err("extension-error-finish-editing-server-settings-first".into());
				}
				self.guild = None;
				state.open_home();
				self.search.open = false;
			}
			HostEffect::OpenView { view } => match view {
				AppView::Search => {
					let channel = active_channel(state)?;
					if !state.can_search() {
						return Err(
							"extension-error-search-is-unavailable-while-disconnected".into()
						);
					}
					let query = state
						.search
						.as_ref()
						.filter(|search| !search.pins && search.channel == channel)
						.map(|search| search.query.clone());
					self.search.open_extension(channel, false, query);
				}
				AppView::Pins => {
					let channel = active_channel(state)?;
					let command = state
						.request_pins()
						.ok_or("extension-error-pinned-messages-are-unavailable")?;
					self.search.open_extension(channel, true, None);
					commands.push(command);
				}
				AppView::Members => {
					active_channel(state)?;
					self.search.open = false;
					self.reading_preferences.show_members = true;
					self.members_narrow_open = true;
					commands.extend(state.request_members());
				}
				AppView::Threads => {
					let channel = state
						.selected
						.ok_or("extension-error-choose-a-conversation-first")?;
					let command = state
						.request_archives(channel, model::archives::Kind::Public, None)
						.ok_or("extension-error-threads-are-unavailable-in-this-conversation")?;
					commands.push(command);
					self.guild = state.channel(channel).and_then(|channel| channel.guild);
					self.archives.focus = true;
					self.search.open = false;
				}
				_ => {
					self.open_extension_settings(view);
				}
			},
			HostEffect::OpenProfile { user_id } => {
				let id = Id(user_id
					.parse()
					.map_err(|_| "extension-error-invalid-user-identifier")?);
				let user = state
					.user
					.as_ref()
					.filter(|user| user.id == id)
					.cloned()
					.or_else(|| state.friend(id).cloned())
					.or_else(|| {
						active_channel(state).ok().and_then(|channel| {
							crate::mentions::known_users(state, channel)
								.into_iter()
								.find(|user| user.id == id)
						})
					})
					.ok_or("extension-error-this-user-is-not-available-in-the-current")?;
				self.profile.navigate(user);
			}
			HostEffect::Search { query } => {
				let channel = active_channel(state)?;
				let command = state
					.request_search(query.clone(), None)
					.ok_or("extension-error-this-search-is-unavailable-or-invalid")?;
				self.search.open_extension(channel, false, Some(query));
				commands.push(command);
			}
			HostEffect::Notice { text } => self
				.toasts
				.push(design::Level::Info, format!("{plugin_name}: {text}")),
			HostEffect::CopyText { text } => ctx.copy_text(text),
			HostEffect::SetVoice { muted, deafened } => {
				self.extension_voice_current(state, confirmed.context.voice_request)?;
				if !muted
					&& !deafened
					&& !state.demo
					&& !state.can_speak(state.voice.active.as_ref().unwrap().channel)
				{
					return Err("extension-error-speaking-is-unavailable-in-this-call".into());
				}
				let command = state
					.set_call_mute(muted, deafened)
					.ok_or("extension-error-call-controls-are-unavailable")?;
				if let Some(call) = &state.voice.active {
					self.voice_muted = call.muted;
					self.voice_deafened = call.deafened;
				}
				commands.push(command);
			}
			HostEffect::LeaveVoice => {
				self.extension_voice_current(state, confirmed.context.voice_request)?;
				commands.extend(state.leave_call());
			}
			HostEffect::SetLocalSettings { settings } => {
				let mut value = self.reading_preferences;
				value.zoom_percent = settings.zoom_percent.unwrap_or(value.zoom_percent);
				value.sidebar_width = settings.sidebar_width.unwrap_or(value.sidebar_width);
				value.show_members = settings.show_members.unwrap_or(value.show_members);
				value.animate_gifs = settings.animate_gifs.unwrap_or(value.animate_gifs);
				value.hide_media_links =
					settings.hide_media_links.unwrap_or(value.hide_media_links);
				value.smooth_scrolling =
					settings.smooth_scrolling.unwrap_or(value.smooth_scrolling);
				value.scroll_speed_percent = settings
					.scroll_speed_percent
					.unwrap_or(value.scroll_speed_percent);
				self.apply_reading_preferences(ctx, value);
			}
			HostEffect::SetNotificationSettings { settings } => {
				let value = &mut self.notification_options;
				value.new_message = settings.new_message.unwrap_or(value.new_message);
				value.current_channel = settings.current_channel.unwrap_or(value.current_channel);
				value.incoming_ring = settings.incoming_ring.unwrap_or(value.incoming_ring);
				value.outgoing_ring = settings.outgoing_ring.unwrap_or(value.outgoing_ring);
				value.disable_sounds = settings.disable_sounds.unwrap_or(value.disable_sounds);
				value.unread_badge = settings.unread_badge.unwrap_or(value.unread_badge);
				value.mute = settings.mute.unwrap_or(value.mute);
				value.unmute = settings.unmute.unwrap_or(value.unmute);
				value.deafen = settings.deafen.unwrap_or(value.deafen);
				value.undeafen = settings.undeafen.unwrap_or(value.undeafen);
				value.camera_on = settings.camera_on.unwrap_or(value.camera_on);
				value.screen_share_on = settings.screen_share_on.unwrap_or(value.screen_share_on);
				value.user_join = settings.user_join.unwrap_or(value.user_join);
				value.user_leave = settings.user_leave.unwrap_or(value.user_leave);
				value.volume = settings.volume.unwrap_or(value.volume);
			}
		}
		ctx.request_repaint();
		Ok(())
	}

	fn extension_navigate(
		&mut self,
		state: &mut State,
		channel: &str,
		message: Option<&str>,
		commands: &mut Vec<Command>,
	) -> Result<(), String> {
		let channel = Id(channel
			.parse()
			.map_err(|_| "extension-error-invalid-channel-identifier")?);
		let guild = state
			.channel(channel)
			.filter(|_| state.can_read_history(channel))
			.ok_or("extension-error-this-channel-is-not-readable-in-the-current")?
			.guild;
		let message = message
			.map(|value| value.parse().map(Id))
			.transpose()
			.map_err(|_| "extension-error-invalid-message-identifier")?;
		if !self.server_settings.navigate_away(state) {
			return Err("extension-error-finish-editing-server-settings-first".into());
		}
		commands.extend(state.open_chat_link(guild, channel, message)?);
		self.guild = guild;
		self.search.open = false;
		Ok(())
	}

	fn extension_voice_current(
		&self,
		state: &State,
		request: Option<(Id, u64)>,
	) -> Result<(), String> {
		if !(self.voice_available || state.demo)
			|| !state
				.voice
				.active
				.as_ref()
				.is_some_and(|call| Some((call.channel, call.request)) == request)
		{
			return Err("extension-error-the-voice-call-changed-or-its-controls-are".into());
		}
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::ExtensionEntry;
	use extensions::{Capability, ExtensionKind, Invocation, LocalSettingsPatch, Manifest, Output};

	#[test]
	fn proposals_name_native_setting_values_instead_of_wire_values() {
		crate::i18n::set_current(crate::i18n::Language::Russian);
		let text = app_action_description(&AppAction::SetAudioSettings {
			settings: extensions::AudioSettingsPatch {
				input_profile: Some("voice_isolation".into()),
				suppression: Some("off".into()),
				..Default::default()
			},
		});
		let page = app_action_description(&AppAction::OpenServerAdmin {
			guild_id: "1".into(),
			page: extensions::ServerAdminPage::AuditLog,
		});
		crate::i18n::set_current(crate::i18n::Language::English);
		assert!(
			!text.contains("voice_isolation") && !text.contains(": off"),
			"{text}"
		);
		assert!(!page.contains("AuditLog"), "{page}");
	}

	fn view(capability: Capability) -> MessagingUi {
		let mut view = MessagingUi::default();
		view.extensions.entries.push(ExtensionEntry {
			description: String::new(),
			preview: None,
			theme_preview: None,
			cover_image: None,
			local_theme: false,
			manifest: Manifest {
				api_version: 1,
				id: "synthetic.app".into(),
				name: "Synthetic app tools".into(),
				version: "1.0.0".into(),
				author: "Offline fixture".into(),
				license: "MIT".into(),
				source: "https://example.com/source".into(),
				kind: ExtensionKind::Plugin,
				capabilities: vec![capability],
				actions: vec![],
				network_hosts: Vec::new(),
			},
			reviewed: false,
			sha256: "a".repeat(64),
			download_bytes: 4096,
			enabled: true,
			cleanup_pending: false,
			update_available: false,
			update_manifest: None,
		});
		view
	}

	fn proposal(state: &State, effect: HostEffect) -> ConfirmedEffect {
		ConfirmedEffect {
			plugin: "synthetic.app".into(),
			context: ExtensionContext::capture(state, false),
			effect,
		}
	}

	fn frame(
		ctx: &egui::Context,
		view: &mut MessagingUi,
		state: &mut State,
		events: Vec<egui::Event>,
	) -> Vec<(String, egui::Rect)> {
		fn labels(shape: &egui::Shape, output: &mut Vec<(String, egui::Rect)>) {
			match shape {
				egui::Shape::Text(text) => {
					output.push((text.galley.job.text.clone(), text.visual_bounding_rect()))
				}
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						labels(shape, output);
					}
				}
				_ => {}
			}
		}
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 700.0),
				)),
				events,
				focused: true,
				..Default::default()
			},
			|ui| {
				if let Some(effect) = view.extensions.show_result(
					ui.ctx(),
					state,
					&mut Vec::new(),
					false,
					&mut crate::avatars::Avatars::default(),
					("", false),
				) {
					view.apply_extension_effect(ui.ctx(), state, effect, &mut Vec::new())
						.unwrap();
				}
			},
		);
		let mut text = Vec::new();
		for shape in &output.shapes {
			labels(&shape.shape, &mut text);
		}
		output.drop_without_applying_deltas();
		text
	}

	#[test]
	fn host_action_waits_for_apply_and_close_discards_it() {
		for approve in [false, true] {
			let ctx = egui::Context::default();
			let mut state = test_support::demo_state();
			let mut view = view(Capability::LocalSettings);
			let before = view.reading_preferences;
			view.extensions.present_output(
				"synthetic.app".into(),
				Invocation::default(),
				ExtensionContext::capture(&state, false),
				Output {
					effects: vec![HostEffect::SetLocalSettings {
						settings: LocalSettingsPatch {
							sidebar_width: Some(300),
							..Default::default()
						},
					}],
					..Default::default()
				},
				&state,
			);
			frame(&ctx, &mut view, &mut state, vec![]);
			let text = frame(&ctx, &mut view, &mut state, vec![]);
			assert_eq!(view.reading_preferences, before);
			assert!(
				text.iter()
					.any(|(text, _)| text.contains("Sidebar width: 300"))
			);
			let button = if approve {
				"Apply: Change settings"
			} else {
				"Close"
			};
			let pos = text
				.iter()
				.find(|(text, _)| text == button)
				.unwrap()
				.1
				.center();
			for pressed in [true, false] {
				frame(
					&ctx,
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
				);
			}
			assert_eq!(
				view.reading_preferences.sidebar_width,
				if approve { 300 } else { before.sidebar_width }
			);
			assert!(!view.extensions.has_result());
		}
	}

	#[test]
	fn external_navigation_apply_defers_to_native_link_confirmation() {
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
		let mut view = view(Capability::ExternalNavigation);
		let action = AppAction::OpenExternalLink {
			url: "https://example.org:443/path?q=1".into(),
		};
		assert_eq!(
			app_action_description(&action).replace(['\u{2068}', '\u{2069}'], ""),
			"Open this external URL in the browser:\nhttps://example.org/path?q=1"
		);
		let effect = proposal(
			&state,
			HostEffect::AppAction {
				action: action.clone(),
			},
		);
		assert_eq!(
			crate::i18n::translate(effect_button(&effect.effect)),
			"Apply: Open external link"
		);
		let mut effect = Some(effect);
		let mut commands = Vec::new();
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 700.0),
				)),
				..Default::default()
			},
			|ui| {
				view.apply_extension_effect(
					ui.ctx(),
					&mut state,
					effect.take().expect("one Apply"),
					&mut commands,
				)
				.unwrap();
			},
		);
		assert!(commands.is_empty());
		assert!(
			output
				.platform_output
				.commands
				.iter()
				.all(|command| !matches!(command, egui::OutputCommand::OpenUrl(_)))
		);
		assert_eq!(
			view.timeline.browser_opening.as_deref(),
			Some("https://example.org/path?q=1")
		);
		output.drop_without_applying_deltas();
		view.extensions.entries[0].manifest.capabilities.clear();
		let ungranted = proposal(
			&state,
			HostEffect::AppAction {
				action: action.clone(),
			},
		);
		assert!(
			view.apply_extension_effect(&ctx, &mut state, ungranted, &mut commands)
				.is_err()
		);
		view.extensions.entries[0].manifest.capabilities = vec![Capability::ExternalNavigation];
		let invalid = proposal(
			&state,
			HostEffect::AppAction {
				action: AppAction::OpenExternalLink {
					url: "http://example.org/".into(),
				},
			},
		);
		assert!(
			view.apply_extension_effect(&ctx, &mut state, invalid, &mut commands)
				.is_err()
		);
		assert_eq!(
			view.timeline.browser_opening.as_deref(),
			Some("https://example.org/path?q=1")
		);
	}

	#[test]
	fn apply_rechecks_context_extension_and_grant() {
		for failure in 0..7 {
			let ctx = egui::Context::default();
			let mut state = test_support::demo_state();
			let mut view = view(Capability::LocalSettings);
			let effect = proposal(
				&state,
				HostEffect::SetLocalSettings {
					settings: LocalSettingsPatch {
						sidebar_width: Some(300),
						..Default::default()
					},
				},
			);
			let before = view.reading_preferences;
			match failure {
				0 => {
					state.selected = Some(Id(21));
				}
				1 => {
					state.generation += 1;
				}
				2 => {
					view.extensions.entries[0].enabled = false;
				}
				3 => {
					view.extensions.entries[0].cleanup_pending = true;
				}
				4 => {
					view.extensions.entries[0].manifest.capabilities.clear();
				}
				5 => {
					state
						.channels
						.retain(|channel| Some(channel.id) != state.selected);
				}
				_ => {
					state.freshness = model::Freshness::Unavailable;
				}
			}
			let mut commands = Vec::new();
			assert!(
				view.apply_extension_effect(&ctx, &mut state, effect, &mut commands)
					.is_err()
			);
			assert_eq!(view.reading_preferences, before);
			assert!(commands.is_empty());
		}
	}

	#[test]
	fn navigation_uses_only_known_readable_channels_and_home_clears_selection() {
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
		let mut view = view(Capability::Navigation);
		let mut commands = Vec::new();
		let before = state.selected;
		let effect = proposal(
			&state,
			HostEffect::Navigate {
				channel_id: "999999999".into(),
			},
		);
		assert!(
			view.apply_extension_effect(&ctx, &mut state, effect, &mut commands)
				.is_err()
		);
		assert_eq!(state.selected, before);
		assert!(commands.is_empty());
		let effect = proposal(
			&state,
			HostEffect::Navigate {
				channel_id: "21".into(),
			},
		);
		view.apply_extension_effect(&ctx, &mut state, effect, &mut commands)
			.unwrap();
		assert_eq!(state.selected, Some(Id(21)));
		assert_eq!(view.guild, Some(Id(10)));
		view.search.open = true;
		let effect = proposal(&state, HostEffect::Home);
		view.apply_extension_effect(&ctx, &mut state, effect, &mut commands)
			.unwrap();
		assert_eq!(state.selected, None);
		assert_eq!(view.guild, None);
		assert!(!view.search.open);
	}

	#[test]
	fn voice_proposals_cannot_affect_a_replacement_call() {
		for leave in [false, true] {
			for changed_channel in [false, true] {
				let ctx = egui::Context::default();
				let mut state = test_support::call_demo_state();
				let mut view = view(Capability::VoiceControl);
				let effect = proposal(
					&state,
					if leave {
						HostEffect::LeaveVoice
					} else {
						HostEffect::SetVoice {
							muted: true,
							deafened: true,
						}
					},
				);
				let call = state.voice.active.as_mut().unwrap();
				if changed_channel {
					call.channel = Id(25);
				} else {
					call.request += 1;
				}
				let original = (call.channel, call.request, call.muted, call.deafened);
				let mut commands = Vec::new();
				assert!(
					view.apply_extension_effect(&ctx, &mut state, effect, &mut commands)
						.is_err()
				);
				let call = state.voice.active.as_ref().unwrap();
				assert_eq!(
					(call.channel, call.request, call.muted, call.deafened),
					original
				);
				assert!(commands.is_empty());
			}
		}
	}

	#[test]
	fn search_and_threads_follow_the_current_channel_through_ui_sync() {
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
		let mut view = view(Capability::Navigation);
		let mut commands = Vec::new();
		let effect = proposal(
			&state,
			HostEffect::Search {
				query: "hello".into(),
			},
		);
		view.apply_extension_effect(&ctx, &mut state, effect, &mut commands)
			.unwrap();
		view.search.sync(&ctx, &mut state, &mut commands, true);
		assert!(view.search.open);
		assert_eq!(state.search.as_ref().unwrap().query, "hello");
		assert!(matches!(
			commands.as_slice(),
			[Command::Search {
				channel: Id(20),
				..
			}]
		));
		commands.clear();
		let effect = proposal(
			&state,
			HostEffect::OpenView {
				view: AppView::Threads,
			},
		);
		view.apply_extension_effect(&ctx, &mut state, effect, &mut commands)
			.unwrap();
		view.search.sync(&ctx, &mut state, &mut commands, true);
		assert!(!view.search.open);
		assert_eq!(view.guild, Some(Id(10)));
		assert_eq!(state.archives.as_ref().unwrap().parent, Id(20));
		assert!(matches!(
			commands.as_slice(),
			[Command::Archives { parent: Id(20), .. }]
		));
		let user = state.user.as_ref().unwrap().clone();
		let effect = proposal(
			&state,
			HostEffect::OpenProfile {
				user_id: user.id.0.to_string(),
			},
		);
		view.apply_extension_effect(&ctx, &mut state, effect, &mut commands)
			.unwrap();
		assert_eq!(view.profile.open_user().map(|user| user.id), Some(user.id));
	}

	#[test]
	fn current_call_controls_reuse_bounded_voice_commands() {
		let ctx = egui::Context::default();
		let mut state = test_support::call_demo_state();
		let mut view = view(Capability::VoiceControl);
		let mut commands = Vec::new();
		let effect = proposal(
			&state,
			HostEffect::SetVoice {
				muted: true,
				deafened: true,
			},
		);
		view.apply_extension_effect(&ctx, &mut state, effect, &mut commands)
			.unwrap();
		assert!(matches!(
			commands.pop(),
			Some(Command::Voice(client_core::voice::Command::SetMute {
				mute: true,
				deaf: true,
				..
			}))
		));
		let effect = proposal(&state, HostEffect::LeaveVoice);
		view.apply_extension_effect(&ctx, &mut state, effect, &mut commands)
			.unwrap();
		assert!(matches!(
			commands.pop(),
			Some(Command::Voice(client_core::voice::Command::Leave { .. }))
		));
		assert!(state.voice.active.is_none());
	}

	#[test]
	fn preference_patch_preserves_other_values_and_rejects_invalid_range() {
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
		let mut view = view(Capability::LocalSettings);
		view.reading_preferences.confirm_external_links = false;
		let before = view.reading_preferences;
		let effect = proposal(
			&state,
			HostEffect::SetLocalSettings {
				settings: LocalSettingsPatch {
					zoom_percent: Some(120),
					hide_media_links: Some(!before.hide_media_links),
					smooth_scrolling: Some(false),
					scroll_speed_percent: Some(250),
					..Default::default()
				},
			},
		);
		view.apply_extension_effect(&ctx, &mut state, effect, &mut Vec::new())
			.unwrap();
		assert_eq!(
			view.reading_preferences,
			model::ReadingPreferences {
				zoom_percent: 120,
				hide_media_links: !before.hide_media_links,
				smooth_scrolling: false,
				scroll_speed_percent: 250,
				..before
			}
		);
		assert_eq!(view.extension_local_settings().zoom_percent, 120);
		let applied = view.reading_preferences;
		for settings in [
			LocalSettingsPatch {
				zoom_percent: Some(151),
				..Default::default()
			},
			LocalSettingsPatch {
				scroll_speed_percent: Some(301),
				..Default::default()
			},
			LocalSettingsPatch::default(),
		] {
			let effect = proposal(&state, HostEffect::SetLocalSettings { settings });
			assert!(
				view.apply_extension_effect(&ctx, &mut state, effect, &mut Vec::new())
					.is_err()
			);
			assert_eq!(view.reading_preferences, applied);
		}
	}
	#[test]
	fn app_actions_recheck_grants_and_replacement_streams_before_mutating() {
		let ctx = egui::Context::default();
		let mut state = test_support::call_demo_state();
		let mut view = view(Capability::AudioSettings);
		state.voice.active.as_mut().unwrap().watching[..2]
			.copy_from_slice(&[Some(Id(301)), Some(Id(302))]);
		let effect = proposal(
			&state,
			HostEffect::AppAction {
				action: AppAction::SetStreamAudio {
					volume_percent: Some(25),
					muted: None,
				},
			},
		);
		state.voice.active.as_mut().unwrap().watching[1] = Some(Id(303));
		assert!(
			view.apply_extension_effect(&ctx, &mut state, effect, &mut Vec::new())
				.is_err()
		);
		assert_eq!(view.voice_stream_volume(), 100);
		let effect = proposal(
			&state,
			HostEffect::AppAction {
				action: AppAction::SetAudioSettings {
					settings: extensions::AudioSettingsPatch {
						input_percent: Some(25),
						..Default::default()
					},
				},
			},
		);
		let before = view.voice_gain.input_percent;
		view.extensions.entries[0].manifest.capabilities.clear();
		assert!(
			view.apply_extension_effect(&ctx, &mut state, effect, &mut Vec::new())
				.is_err()
		);
		assert_eq!(view.voice_gain.input_percent, before);
	}

	#[test]
	fn notification_patch_revalidates_grant_and_preserves_apply_time_values() {
		use extensions::NotificationSettingsPatch;
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
		let mut view = view(Capability::NotificationSettings);
		let effect = proposal(
			&state,
			HostEffect::SetNotificationSettings {
				settings: NotificationSettingsPatch {
					volume: Some(25),
					current_channel: Some(true),
					..Default::default()
				},
			},
		);
		view.notification_options.user_join = false;
		let before = view.notification_options;
		let mut commands = Vec::new();
		view.apply_extension_effect(&ctx, &mut state, effect, &mut commands)
			.unwrap();
		assert_eq!(
			view.notification_options,
			model::notification_preferences::Device {
				volume: 25,
				current_channel: true,
				..before
			}
		);
		assert!(commands.is_empty());
		assert_eq!(view.extension_notification_settings().volume, 25);
		let applied = view.notification_options;
		for settings in [
			NotificationSettingsPatch {
				volume: Some(101),
				disable_sounds: Some(true),
				..Default::default()
			},
			NotificationSettingsPatch::default(),
		] {
			let effect = proposal(&state, HostEffect::SetNotificationSettings { settings });
			assert!(
				view.apply_extension_effect(&ctx, &mut state, effect, &mut commands)
					.is_err()
			);
			assert_eq!(view.notification_options, applied);
		}
		let effect = proposal(
			&state,
			HostEffect::SetNotificationSettings {
				settings: NotificationSettingsPatch {
					volume: Some(0),
					..Default::default()
				},
			},
		);
		view.extensions.entries[0].manifest.capabilities.clear();
		assert!(
			view.apply_extension_effect(&ctx, &mut state, effect, &mut commands)
				.is_err()
		);
		assert_eq!(view.notification_options, applied);
	}

	/// Checks that a queued background change applies without any Apply step, that restating the
	/// current setting sends nothing, that a change captured before the account generation moved
	/// is rejected into the status line, that disabling the plugin drops its queued changes, and
	/// that the waiting queue is bounded.
	#[test]
	fn background_effects_apply_without_confirmation_only_in_their_context() {
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
		let mut view = view(Capability::ChannelControl);
		let change = HostEffect::AppAction {
			action: AppAction::SetServerNotifications {
				guild_id: "10".into(),
				level: Some(1),
				muted: None,
				suppress_everyone: Some(true),
				suppress_roles: Some(true),
			},
		};
		let context = ExtensionContext::capture(&state, false);
		view.extensions.queue_background_effects(
			"synthetic.app",
			&context,
			std::slice::from_ref(&change),
		);
		let mut commands = Vec::new();
		view.apply_background_effects(&ctx, &mut state, &mut commands);
		assert!(
			commands.is_empty(),
			"the background grant is rechecked when applying"
		);
		view.extensions.entries[0]
			.manifest
			.capabilities
			.push(Capability::BackgroundEffects);
		view.extensions.queue_background_effects(
			"synthetic.app",
			&context,
			std::slice::from_ref(&change),
		);
		view.apply_background_effects(&ctx, &mut state, &mut commands);
		assert!(matches!(
			commands.as_slice(),
			[Command::ServerAction {
				action: client_core::server_actions::Action::Notifications { guild: Id(10), .. },
				..
			}]
		));
		assert!(!view.extensions.has_result(), "no Apply panel is shown");
		// A handler restating the current setting, as it does when the completed request
		// produces its next event, sends nothing and reports no failure.
		let mut state = test_support::demo_state();
		view.extensions.take_notices();
		let current = HostEffect::AppAction {
			action: AppAction::SetServerNotifications {
				guild_id: "10".into(),
				level: Some(3),
				muted: Some(false),
				suppress_everyone: Some(false),
				suppress_roles: None,
			},
		};
		view.extensions.queue_background_effects(
			"synthetic.app",
			&ExtensionContext::capture(&state, false),
			&[current],
		);
		let mut restated = Vec::new();
		view.apply_background_effects(&ctx, &mut state, &mut restated);
		assert!(restated.is_empty(), "an unchanged setting sends no request");
		assert!(view.extensions.take_notices().is_empty());
		let stale = ExtensionContext::capture(&state, false);
		state.generation += 1;
		view.extensions.queue_background_effects(
			"synthetic.app",
			&stale,
			std::slice::from_ref(&change),
		);
		let mut commands = Vec::new();
		view.apply_background_effects(&ctx, &mut state, &mut commands);
		assert!(commands.is_empty());
		assert!(
			view.extensions
				.take_notices()
				.back()
				.is_some_and(|(_, text)| text
					.replace(['\u{2068}', '\u{2069}'], "")
					.starts_with("A background change from synthetic.app was not applied"))
		);
		let context = ExtensionContext::capture(&state, false);
		view.extensions.queue_background_effects(
			"synthetic.app",
			&context,
			std::slice::from_ref(&change),
		);
		view.extensions.remove_runtime("synthetic.app");
		view.apply_background_effects(&ctx, &mut state, &mut commands);
		assert!(
			commands.is_empty(),
			"a disabled plugin's queued change is dropped"
		);
		for _ in 0..=crate::extensions_ui::MAX_BACKGROUND_EFFECTS {
			view.extensions.queue_background_effects(
				"synthetic.app",
				&context,
				std::slice::from_ref(&change),
			);
		}
		assert_eq!(
			view.extensions.take_background_effects().len(),
			crate::extensions_ui::MAX_BACKGROUND_EFFECTS,
			"the waiting queue is bounded"
		);
	}
}
