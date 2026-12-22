//! Every permission in Discord's groups and order: the role editor's switches, and the table
//! the channel permissions editor draws its deny / inherit / allow rows from.
use crate::{design, i18n::translate, icons};
use client_core::State;
use egui::{Align, Layout, vec2};
use model::{Id, permissions as p, server_roles::Role};

/// A permission bit with its name and explanation.
pub(super) type Entry = (u128, &'static str, &'static str);
static GROUPS: [(&str, &[Entry]); 8] = [
	(
		"server-roles-permissions-general-server",
		&[
			(
				p::VIEW_CHANNEL,
				"channel-permissions-add-view-channels",
				"role-permissions-view-channels-detail",
			),
			(
				p::MANAGE_CHANNELS,
				"channel-permissions-add-manage-channels",
				"role-permissions-manage-channels-detail",
			),
			(
				p::MANAGE_ROLES,
				"server-roles-permissions-manage-roles",
				"role-permissions-manage-roles-detail",
			),
			(
				p::CREATE_GUILD_EXPRESSIONS,
				"server-roles-permissions-create-expressions",
				"role-permissions-create-expressions-detail",
			),
			(
				p::MANAGE_GUILD_EXPRESSIONS,
				"server-roles-permissions-manage-expressions",
				"role-permissions-manage-expressions-detail",
			),
			(
				p::VIEW_AUDIT_LOG,
				"role-permissions-audit-log",
				"role-permissions-audit-log-detail",
			),
			(
				p::VIEW_GUILD_INSIGHTS,
				"role-permissions-insights",
				"role-permissions-insights-detail",
			),
			(
				p::MANAGE_WEBHOOKS,
				"channel-permissions-add-manage-webhooks",
				"channel-permissions-add-allows-members-to-create-edit-and-delete-webhooks",
			),
			(
				p::MANAGE_GUILD,
				"server-roles-permissions-manage-server",
				"role-permissions-manage-server-detail",
			),
		],
	),
	(
		"channel-permissions-add-membership-permissions",
		&[
			(
				p::CREATE_INSTANT_INVITE,
				"channel-permissions-add-create-invite",
				"channel-permissions-add-allows-members-to-invite-people-to-this-server",
			),
			(
				p::CHANGE_NICKNAME,
				"server-admin-member-menu-change-nickname",
				"role-permissions-change-nickname-detail",
			),
			(
				p::MANAGE_NICKNAMES,
				"server-roles-permissions-manage-nicknames",
				"role-permissions-manage-nicknames-detail",
			),
			(
				p::KICK_MEMBERS,
				"server-roles-permissions-kick-members",
				"role-permissions-kick-detail",
			),
			(
				p::BAN_MEMBERS,
				"role-permissions-ban",
				"role-permissions-ban-detail",
			),
			(
				p::MODERATE_MEMBERS,
				"server-roles-permissions-timeout-members",
				"role-permissions-timeout-detail",
			),
		],
	),
	(
		"channel-permissions-add-text-channel-permissions",
		&[
			(
				p::SEND_MESSAGES,
				"channel-permissions-add-send-messages",
				"channel-permissions-add-allows-members-to-send-messages-in-these-channels",
			),
			(
				p::SEND_MESSAGES_IN_THREADS,
				"channel-permissions-add-send-messages-in-threads",
				"channel-permissions-add-allows-members-to-reply-in-threads",
			),
			(
				p::CREATE_PUBLIC_THREADS,
				"channel-permissions-add-create-public-threads",
				"channel-permissions-add-allows-members-to-start-public-threads",
			),
			(
				p::CREATE_PRIVATE_THREADS,
				"channel-permissions-add-create-private-threads",
				"channel-permissions-add-allows-members-to-start-private-threads",
			),
			(
				p::EMBED_LINKS,
				"channel-permissions-add-embed-links",
				"channel-permissions-add-shows-previews-for-links-members-send",
			),
			(
				p::ATTACH_FILES,
				"channel-permissions-add-attach-files",
				"channel-permissions-add-allows-members-to-upload-files-and-media",
			),
			(
				p::ADD_REACTIONS,
				"channel-permissions-add-add-reactions",
				"channel-permissions-add-allows-members-to-add-new-emoji-reactions",
			),
			(
				p::USE_EXTERNAL_EMOJIS,
				"channel-permissions-add-use-external-emoji",
				"channel-permissions-add-allows-emoji-from-other-servers",
			),
			(
				p::USE_EXTERNAL_STICKERS,
				"channel-permissions-add-use-external-stickers",
				"channel-permissions-add-allows-stickers-from-other-servers",
			),
			(
				p::MENTION_EVERYONE,
				"channel-permissions-add-mention-everyone-here-and-all-roles",
				"channel-permissions-add-allows-mentions-that-notify-everyone-or-entire-roles",
			),
			(
				p::MANAGE_MESSAGES,
				"channel-permissions-add-manage-messages",
				"channel-permissions-add-allows-members-to-delete-others-messages",
			),
			(
				p::PIN_MESSAGES,
				"channel-permissions-add-pin-messages",
				"channel-permissions-add-allows-members-to-pin-and-unpin-messages",
			),
			(
				p::BYPASS_SLOWMODE,
				"role-permissions-slowmode",
				"role-permissions-slowmode-detail",
			),
			(
				p::MANAGE_THREADS,
				"channel-permissions-add-manage-threads",
				"channel-permissions-add-allows-members-to-manage-and-delete-threads",
			),
			(
				p::READ_MESSAGE_HISTORY,
				"channel-permissions-add-read-message-history",
				"channel-permissions-add-allows-members-to-read-previous-messages",
			),
			(
				p::SEND_TTS_MESSAGES,
				"channel-permissions-add-send-text-to-speech-messages",
				"channel-permissions-add-allows-messages-read-aloud-with-text-to-speech",
			),
			(
				p::SEND_VOICE_MESSAGES,
				"role-permissions-voice-messages",
				"role-permissions-voice-messages-detail",
			),
			(
				p::SEND_POLLS,
				"role-permissions-polls",
				"role-permissions-polls-detail",
			),
		],
	),
	(
		"channel-permissions-add-voice-channel-permissions",
		&[
			(
				p::CONNECT,
				"channel-permissions-add-connect",
				"channel-permissions-add-allows-members-to-join-voice-channels",
			),
			(
				p::SPEAK,
				"channel-permissions-add-speak",
				"channel-permissions-add-allows-members-to-speak-in-voice-channels",
			),
			(
				p::STREAM,
				"channel-permissions-add-video",
				"channel-permissions-add-allows-members-to-share-video-and-their-screen",
			),
			(
				p::USE_SOUNDBOARD,
				"role-permissions-soundboard",
				"role-permissions-soundboard-detail",
			),
			(
				p::USE_EXTERNAL_SOUNDS,
				"role-permissions-external-sounds",
				"role-permissions-external-sounds-detail",
			),
			(
				p::USE_VAD,
				"channel-permissions-add-use-voice-activity",
				"channel-permissions-add-allows-speaking-without-push-to-talk",
			),
			(
				p::PRIORITY_SPEAKER,
				"role-permissions-priority-speaker",
				"role-permissions-priority-speaker-detail",
			),
			(
				p::MUTE_MEMBERS,
				"channel-permissions-add-mute-members",
				"channel-permissions-add-allows-members-to-mute-others-in-voice-channels",
			),
			(
				p::DEAFEN_MEMBERS,
				"channel-permissions-add-deafen-members",
				"channel-permissions-add-allows-members-to-deafen-others-in-voice-channels",
			),
			(
				p::MOVE_MEMBERS,
				"channel-permissions-add-move-members",
				"channel-permissions-add-allows-members-to-move-others-between-voice-channels",
			),
			(
				p::SET_VOICE_CHANNEL_STATUS,
				"role-permissions-voice-status",
				"role-permissions-voice-status-detail",
			),
		],
	),
	(
		"role-permissions-apps",
		&[
			(
				p::USE_APPLICATION_COMMANDS,
				"role-permissions-app-commands",
				"role-permissions-app-commands-detail",
			),
			(
				p::USE_EMBEDDED_ACTIVITIES,
				"role-permissions-activities",
				"role-permissions-activities-detail",
			),
			(
				p::USE_EXTERNAL_APPS,
				"role-permissions-external-apps",
				"role-permissions-external-apps-detail",
			),
		],
	),
	(
		"role-permissions-stage",
		&[(
			p::REQUEST_TO_SPEAK,
			"role-permissions-request-to-speak",
			"role-permissions-request-to-speak-detail",
		)],
	),
	(
		"role-permissions-events",
		&[
			(
				p::CREATE_EVENTS,
				"role-permissions-create-events",
				"role-permissions-create-events-detail",
			),
			(
				p::MANAGE_EVENTS,
				"role-permissions-manage-events",
				"role-permissions-manage-events-detail",
			),
		],
	),
	(
		"channel-permissions-show-advanced-permissions",
		&[(
			p::ADMINISTRATOR,
			"server-roles-permissions-administrator",
			"server-roles-permissions-administrator-detail",
		)],
	),
];

/// The general group reads differently for one channel than for a whole server.
static CHANNEL: [Entry; 4] = [
	(
		p::VIEW_CHANNEL,
		"channel-permissions-view-channel",
		"channel-permissions-view-channel-detail",
	),
	(
		p::MANAGE_CHANNELS,
		"channel-permissions-manage-channel",
		"channel-permissions-manage-channel-detail",
	),
	(
		p::MANAGE_ROLES,
		"channel-permissions-add-manage-permissions",
		"channel-permissions-manage-permissions-detail",
	),
	(
		p::MANAGE_WEBHOOKS,
		"channel-permissions-add-manage-webhooks",
		"channel-permissions-manage-webhooks-detail",
	),
];

/// The groups a channel or category of this `kind` can overwrite, without the permissions
/// that only exist for a whole server.
pub(super) fn channel_groups(kind: u8) -> Vec<(&'static str, Vec<&'static Entry>)> {
	let category = kind == 4;
	let voice = category || matches!(kind, 2 | 13);
	let mut groups = vec![(
		if category {
			"channel-permissions-add-general-category-permissions"
		} else {
			"channel-permissions-add-general-channel-permissions"
		},
		CHANNEL.iter().collect(),
	)];
	groups.extend(GROUPS.iter().filter_map(|&(title, entries)| {
		let entries: Vec<_> = match title {
			"channel-permissions-add-membership-permissions" => entries
				.iter()
				.filter(|(bit, ..)| *bit == p::CREATE_INSTANT_INVITE)
				.collect(),
			"channel-permissions-add-text-channel-permissions" | "role-permissions-apps" => {
				entries.iter().collect()
			}
			"channel-permissions-add-voice-channel-permissions" | "role-permissions-events"
				if voice =>
			{
				entries.iter().collect()
			}
			"role-permissions-stage" if category || kind == 13 => entries.iter().collect(),
			_ => return None,
		};
		Some((title, entries))
	}));
	groups
}

/// Whether the entry's name or explanation contains the lowercase `query`.
pub(super) fn matches((_, label, detail): &Entry, query: &str) -> bool {
	query.is_empty()
		|| [label, detail]
			.iter()
			.any(|key| translate(key).to_lowercase().contains(query))
}

/// Shown when a search leaves no permission.
pub(super) fn no_match(ui: &mut egui::Ui) {
	design::empty_state(
		ui,
		icons::Icon::Search,
		"role-permissions-no-match",
		"role-permissions-no-match-detail",
	);
}

pub(super) fn show(
	ui: &mut egui::Ui,
	state: &State,
	guild: Id,
	role: &mut Role,
	search: &mut String,
	editable: bool,
) {
	let colors = design::palette(ui);
	let width = ui.available_width();
	design::search_input(
		ui,
		search,
		"server-roles-permissions-search-permissions",
		width,
	);
	ui.add_space(20.0);
	let query = search.trim().to_lowercase();
	let known = GROUPS
		.iter()
		.flat_map(|(_, entries)| *entries)
		.fold(0, |bits, (bit, ..)| bits | bit);
	let mut first = true;
	for &(title, entries) in &GROUPS {
		let shown: Vec<_> = entries
			.iter()
			.filter(|entry| matches(entry, &query))
			.collect();
		if shown.is_empty() {
			continue;
		}
		if !first {
			ui.add_space(28.0);
		}
		ui.allocate_ui_with_layout(
			vec2(width, 28.0),
			Layout::right_to_left(Align::Center),
			|ui| {
				// Permissions this client does not list stay as they are.
				if std::mem::take(&mut first)
					&& ui
						.add_enabled_ui(editable && role.permissions & known != 0, |ui| {
							design::text_action(ui, "account-menu-custom-status-actions-clear")
						})
						.inner
						.clicked()
				{
					role.permissions &= !known;
				}
				ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
					ui.add(
						egui::Label::new(
							design::semibold(ui, translate(title), 17.0).color(colors.text_strong),
						)
						.truncate(),
					);
				});
			},
		);
		for (at, &&(bit, label, detail)) in shown.iter().enumerate() {
			if at > 0 {
				design::card_divider(ui);
			}
			let mut enabled = role.permissions & bit != 0;
			ui.add_enabled_ui(
				editable && (enabled || state.can_grant_role_permission(guild, bit)),
				|ui| {
					if design::switch(ui, label, Some(detail), &mut enabled).changed() {
						role.permissions ^= bit;
					}
				},
			);
		}
	}
	if first {
		no_match(ui);
	}
}
