//! Explicitly granted, bounded snapshots of already-loaded client data. No IO.
use client_core::{State, auth::AuthState};
use extensions::*;
use model::{Freshness, Id};

pub fn available(state: &State) -> bool {
	(state.demo || state.auth == AuthState::Authenticated)
		&& state.user.as_ref().is_some_and(|user| user.id.0 != 0)
}

pub fn uses_app(capabilities: &[Capability]) -> bool {
	capabilities.iter().any(|capability| {
		matches!(
			capability,
			Capability::AppContext
				| Capability::MessageContent
				| Capability::ForumData
				| Capability::ConversationActivity
				| Capability::AccountProfile
				| Capability::GuildDirectory
				| Capability::ChannelDetails
				| Capability::ChannelMetadata
				| Capability::MemberDetails
				| Capability::DataEvents
				| Capability::MessageDetails
				| Capability::Relationships
				| Capability::ChannelDirectory
				| Capability::Timeline
				| Capability::Members
				| Capability::Presence
				| Capability::VoiceState
				| Capability::ReadState
				| Capability::LocalSettings
				| Capability::NotificationSettings
				| Capability::DataQueries
				| Capability::MessagingSettings
				| Capability::GuildFolders
				| Capability::Navigation
				| Capability::LocalNotices
				| Capability::ClipboardWrite
				| Capability::VoiceControl
				| Capability::AppEvents
				| Capability::MessageSend
				| Capability::MessageManage
				| Capability::ReactionsControl
				| Capability::ReadStateControl
				| Capability::ThreadsControl
				| Capability::ChannelControl
				| Capability::ServerControl
				| Capability::RoleControl
				| Capability::ModerationControl
				| Capability::MediaControl
				| Capability::RelationshipControl
				| Capability::AccountControl
				| Capability::AudioSettings
				| Capability::VoiceConnect
				| Capability::CameraControl
		)
	})
}

/// A display name bounded to 128 bytes without control characters; `None` when nothing
/// printable remains.
fn bounded_name(value: &str) -> Option<String> {
	let mut end = value.len().min(128);
	while !value.is_char_boundary(end) {
		end -= 1;
	}
	let name: String = value[..end].chars().filter(|c| !c.is_control()).collect();
	(!name.trim().is_empty()).then_some(name)
}

pub(crate) fn name(value: &str) -> String {
	bounded_name(value).unwrap_or_else(|| "Unnamed".into())
}

fn user(value: &model::User) -> UserSnapshot {
	UserSnapshot {
		id: value.id.0.to_string(),
		name: name(&value.name),
	}
}

/// A channel record; `parent_id` names only a parent the user can view.
fn channel(state: &State, value: &model::Channel) -> ChannelSnapshot {
	ChannelSnapshot {
		id: value.id.0.to_string(),
		guild_id: value.guild.map(|id| id.0.to_string()),
		name: name(&value.name),
		kind: value.kind,
		parent_id: value
			.parent_id
			.filter(|id| id.0 != 0 && state.can_view(*id))
			.map(|id| id.0.to_string()),
		position: value.position,
	}
}

pub(crate) fn text(value: &str, limit: usize) -> String {
	let mut end = value.len().min(limit);
	while !value.is_char_boundary(end) {
		end -= 1;
	}
	value[..end]
		.chars()
		.filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
		.collect()
}

fn asset_hash(value: &Option<String>) -> Option<String> {
	value
		.as_ref()
		.filter(|hash| hash.len() <= 128 && model::valid_avatar_hash(hash))
		.cloned()
}

// Each candidate is already scalar-bounded before serialization. Account for JSON and
// fixed list storage; these per-group budgets also leave room below the 64 KiB ABI cap.
pub(crate) fn push<T: serde::Serialize>(
	items: &mut Vec<T>,
	item: T,
	left: &mut usize,
	max: usize,
) -> bool {
	let bytes = serde_json::to_vec(&item).map_or(usize::MAX, |bytes| {
		bytes.len().saturating_add(std::mem::size_of::<T>())
	});
	if items.len() >= max || bytes > *left {
		return false;
	}
	*left -= bytes;
	items.push(item);
	true
}

fn message_detail(message: &model::Message, include_urls: bool) -> MessageDetailSnapshot {
	let mut detail = MessageDetailSnapshot {
		id: message.id.0.to_string(),
		kind: message.kind,
		reply_to: message
			.reply_to
			.filter(|id| id.0 != 0)
			.map(|id| id.0.to_string()),
		mention_ids: Vec::new(),
		mentions_truncated: false,
		mention_everyone: message.mention_everyone,
		attachments: Vec::new(),
		attachments_truncated: false,
		reactions: message.reactions.as_ref().map(|_| Vec::new()),
		reactions_truncated: false,
	};
	// Bound nested rows before allocating/serializing the complete candidate.
	let mut budget = 4 * 1024;
	for mentioned in message.mentions.iter().filter(|u| u.id.0 != 0) {
		let id = mentioned.id.0.to_string();
		if detail.mention_ids.contains(&id) {
			continue;
		}
		if !push(
			&mut detail.mention_ids,
			id,
			&mut budget,
			MAX_MESSAGE_MENTIONS,
		) {
			detail.mentions_truncated = true;
			break;
		}
	}
	for attachment in &message.attachments {
		let id = attachment.id.0.to_string();
		if attachment.id.0 == 0 || detail.attachments.iter().any(|a| a.id == id) {
			detail.attachments_truncated = true;
			continue;
		}
		let filename: String = text(&attachment.filename, 256)
			.chars()
			.filter(|c| !c.is_control())
			.collect();
		let content_type = attachment
			.content_type
			.as_deref()
			.map(|s| {
				text(s, 128)
					.chars()
					.filter(|c| !c.is_control())
					.collect::<String>()
			})
			.filter(|s| !s.is_empty());
		if !push(
			&mut detail.attachments,
			AttachmentSnapshot {
				id,
				filename: if filename.is_empty() {
					"Attachment".into()
				} else {
					filename
				},
				size: attachment.size,
				content_type,
				spoiler: attachment.spoiler,
				url: include_urls
					.then_some(attachment.media.url.as_deref())
					.flatten()
					.filter(|url| model::valid_discord_attachment_url(url))
					.map(str::to_owned),
			},
			&mut budget,
			MAX_MESSAGE_ATTACHMENTS,
		) {
			detail.attachments_truncated = true;
			break;
		}
	}
	if let (Some(source), Some(reactions)) = (&message.reactions, &mut detail.reactions) {
		for reaction in source {
			if reaction.count == 0
				|| !reaction.emoji.valid()
				|| reaction.emoji.id.is_some_and(|id| id.0 == 0)
			{
				detail.reactions_truncated = true;
				continue;
			}
			if !push(
				reactions,
				ReactionSnapshot {
					emoji_id: reaction.emoji.id.map(|id| id.0.to_string()),
					emoji_name: reaction.emoji.name.clone(),
					count: reaction.count,
					me: reaction.me,
					me_burst: reaction.me_burst,
				},
				&mut budget,
				MAX_MESSAGE_REACTIONS,
			) {
				detail.reactions_truncated = true;
				break;
			}
		}
	}
	detail
}

fn channel_metadata(state: &State) -> Option<ChannelMetadataSnapshot> {
	use model::permissions as p;
	if !state.gateway_connected || state.freshness != Freshness::Fresh {
		return None;
	}
	let id = state.selected?;
	let current = state.channel(id)?;
	let guild = current.guild?;
	if !state.can_view(id) || !state.can_read_history(id) {
		return None;
	}
	let related = |id| {
		state
			.channel(id)
			.filter(|c| c.guild == Some(guild) && state.can_view(c.id))
	};
	let parent = current.parent_id.and_then(related);
	let category = parent.and_then(|parent| {
		if parent.kind == 4 {
			Some(parent)
		} else {
			parent.parent_id.and_then(related).filter(|c| c.kind == 4)
		}
	});
	let loaded = state.channel_details(id);
	let post = state.post_details(id);
	let mut permissions = std::collections::BTreeMap::new();
	for (permission, bits) in [
		(ChannelPermission::ViewChannel, p::VIEW_CHANNEL),
		(
			ChannelPermission::ReadMessageHistory,
			p::READ_MESSAGE_HISTORY,
		),
		(ChannelPermission::SendMessages, p::SEND_MESSAGES),
		(
			ChannelPermission::SendMessagesInThreads,
			p::SEND_MESSAGES_IN_THREADS,
		),
		(ChannelPermission::AttachFiles, p::ATTACH_FILES),
		(ChannelPermission::EmbedLinks, p::EMBED_LINKS),
		(ChannelPermission::AddReactions, p::ADD_REACTIONS),
		(ChannelPermission::MentionEveryone, p::MENTION_EVERYONE),
		(ChannelPermission::UseExternalEmojis, p::USE_EXTERNAL_EMOJIS),
		(
			ChannelPermission::UseExternalStickers,
			p::USE_EXTERNAL_STICKERS,
		),
		(
			ChannelPermission::UseApplicationCommands,
			p::USE_APPLICATION_COMMANDS,
		),
		(ChannelPermission::ManageChannels, p::MANAGE_CHANNELS),
		(ChannelPermission::ManageMessages, p::MANAGE_MESSAGES),
		(ChannelPermission::ManageRoles, p::MANAGE_ROLES),
		(ChannelPermission::ManageThreads, p::MANAGE_THREADS),
		(
			ChannelPermission::CreatePublicThreads,
			p::CREATE_PUBLIC_THREADS,
		),
		(
			ChannelPermission::CreatePrivateThreads,
			p::CREATE_PRIVATE_THREADS,
		),
		(ChannelPermission::ManageWebhooks, p::MANAGE_WEBHOOKS),
		(ChannelPermission::Connect, p::CONNECT),
		(ChannelPermission::Speak, p::SPEAK),
		(ChannelPermission::Stream, p::STREAM),
		(ChannelPermission::MuteMembers, p::MUTE_MEMBERS),
		(ChannelPermission::DeafenMembers, p::DEAFEN_MEMBERS),
		(ChannelPermission::MoveMembers, p::MOVE_MEMBERS),
		(ChannelPermission::UseVad, p::USE_VAD),
		(ChannelPermission::PinMessages, p::PIN_MESSAGES),
	] {
		permissions.insert(permission, state.permission(id, p::VIEW_CHANNEL | bits));
	}
	Some(ChannelMetadataSnapshot {
		channel_id: id.0.to_string(),
		guild_id: guild.0.to_string(),
		parent: parent.map(|value| channel(state, value)),
		category: category.map(|value| channel(state, value)),
		topic: loaded.map(|d| text(&d.topic, 2048)),
		topic_truncated: loaded.is_some_and(|d| d.topic.len() > 2048),
		slowmode_seconds: loaded.map(|d| d.slowmode),
		nsfw: loaded.map(|d| d.nsfw),
		thread: matches!(current.kind, 10..=12).then(|| ThreadMetadataSnapshot {
			owner_id: post
				.and_then(|p| p.owner)
				.filter(|id| id.0 != 0)
				.map(|id| id.0.to_string()),
			message_count: current.message_count,
			archived: post.map(|p| p.archived),
			locked: post.map(|p| p.locked),
			pinned: post.map(|p| p.pinned),
		}),
		permissions,
	})
}

const PAIRED_MESSAGE_ROWS: usize = 12;
/// Channel directory bytes reserved for the focus server, beyond the shared 10 KiB.
const FOCUS_CHANNEL_BYTES: usize = 48 * 1024;

/// The server whose channels the channel directory lists in full: the dock item an
/// interface click names, else the selected dock item of the plugin's last restated
/// interface, else the natively selected server.
pub fn focus_guild(
	state: &State,
	invocation: &Invocation,
	interface: Option<&InterfaceUi>,
) -> Option<Id> {
	let dock = interface.map_or(&[][..], |tree| &tree.dock);
	let guild = |item: &InterfaceDockItem| {
		item.guild_id
			.as_deref()
			.and_then(|id| id.parse::<u64>().ok())
			.filter(|id| *id != 0)
			.map(Id)
	};
	let clicked = (invocation.action == INTERFACE_CLICK_ACTION)
		.then(|| invocation.values.get("id"))
		.flatten();
	clicked
		.and_then(|id| dock.iter().find(|item| item.id == *id))
		.and_then(guild)
		.or_else(|| dock.iter().filter(|item| item.selected).find_map(guild))
		.or_else(|| {
			state
				.selected
				.and_then(|id| state.channel(id))
				.and_then(|c| c.guild)
		})
}

/// `focus` is the server whose channels the directory lists first and in full
/// ([`focus_guild`]); `None` lists every channel on the shared bounds.
pub fn snapshot_for_action(
	state: &State,
	messaging: &ui::MessagingUi,
	manifest: &Manifest,
	focus: Option<Id>,
	target: Option<&SelectedMessageRef>,
) -> Option<Box<AppSnapshot>> {
	if !available(state) || !uses_app(&manifest.capabilities) {
		return None;
	}
	let granted = |capability| manifest.capabilities.contains(&capability);
	let connected = state.gateway_connected;
	let selected = state
		.selected
		.filter(|id| connected && state.freshness != Freshness::Unavailable && state.can_view(*id));
	let readable = selected.filter(|id| {
		state.can_read_history(*id)
			&& state.freshness == Freshness::Fresh
			&& state.channel(*id).is_some_and(|c| c.supports_text())
	});
	let mut app = AppSnapshot::default();
	if granted(Capability::AppContext) {
		app.context = Some(AppContextSnapshot {
			connected,
			user: state.user.as_ref().map(user),
			channel: selected
				.and_then(|id| state.channel(id))
				.map(|value| channel(state, value)),
		});
	}
	if connected && granted(Capability::AccountProfile) {
		let current = state.user.as_ref()?;
		let profile = state
			.own_profile
			.data
			.as_ref()
			.filter(|profile| {
				profile.user.id == current.id
					&& !profile.limited
					&& !state.own_profile.loading
					&& !state.own_profile.reload_required
					&& state.own_profile.error.is_none()
			})
			.map(|profile| OwnProfileSnapshot {
				display_name: profile.global_name.as_deref().map(name),
				bio: text(&profile.bio, 2048),
				pronouns: text(&profile.pronouns, 256)
					.chars()
					.filter(|c| !c.is_control())
					.collect(),
			});
		app.account_profile = Some(AccountProfileSnapshot {
			user: user(current),
			avatar: asset_hash(&current.avatar),
			profile,
		});
	}
	if connected && granted(Capability::GuildDirectory) {
		let mut directory = GuildDirectorySnapshot {
			items: Vec::new(),
			truncated: false,
		};
		let mut budget = 8 * 1024;
		for guild in state.guilds.iter().filter(|guild| guild.id.0 != 0) {
			if !push(
				&mut directory.items,
				GuildSnapshot {
					id: guild.id.0.to_string(),
					name: name(&guild.name),
					icon: asset_hash(&guild.icon),
				},
				&mut budget,
				MAX_APP_GUILDS,
			) {
				directory.truncated = true;
				break;
			}
		}
		app.guilds = Some(directory);
	}
	if granted(Capability::ChannelDetails)
		&& state.freshness == Freshness::Fresh
		&& let Some(value) = selected.and_then(|id| state.channel(id))
	{
		let mut recipients = Vec::new();
		let mut recipients_truncated = false;
		let mut budget = 6 * 1024;
		for recipient in value.recipients.iter().filter(|user| user.id.0 != 0) {
			if recipients
				.iter()
				.any(|item: &UserSnapshot| item.id == recipient.id.0.to_string())
			{
				continue;
			}
			if !push(
				&mut recipients,
				user(recipient),
				&mut budget,
				MAX_CHANNEL_RECIPIENTS,
			) {
				recipients_truncated = true;
				break;
			}
		}
		let can_read_history = state.can_read_history(value.id);
		app.channel_details = Some(ChannelDetailsSnapshot {
			channel: channel(state, value),
			parent_id: value
				.parent_id
				.filter(|id| state.can_view(*id))
				.map(|id| id.0.to_string()),
			position: value.position,
			last_message_id: value
				.last_message
				.filter(|id| id.0 != 0 && can_read_history)
				.map(|id| id.0.to_string()),
			message_count: can_read_history.then_some(value.message_count).flatten(),
			recipients,
			recipients_truncated,
			can_send: state.can_send(value.id),
			can_read_history,
		});
	}
	if connected && granted(Capability::ChannelDirectory) {
		let mut directory = ChannelDirectorySnapshot {
			items: Vec::new(),
			truncated: false,
		};
		let listed = |c: &&model::Channel| {
			state.can_view(c.id)
				&& !(state.selected == Some(c.id) && state.freshness == Freshness::Unavailable)
		};
		// The focus server comes first on its own budget, so it stays complete however many
		// other servers are loaded. Items otherwise keep the client's loaded order.
		if let Some(focus) = focus {
			let mut budget = FOCUS_CHANNEL_BYTES;
			for value in state
				.channels
				.iter()
				.filter(|c| c.guild == Some(focus))
				.filter(listed)
			{
				if !push(
					&mut directory.items,
					channel(state, value),
					&mut budget,
					MAX_APP_FOCUS_CHANNELS,
				) {
					directory.truncated = true;
					break;
				}
			}
		}
		let max = directory.items.len() + MAX_APP_CHANNELS;
		let mut budget = 10 * 1024;
		for value in state
			.channels
			.iter()
			.filter(|c| focus.is_none() || c.guild != focus)
			.filter(listed)
		{
			if !push(
				&mut directory.items,
				channel(state, value),
				&mut budget,
				max,
			) {
				directory.truncated = true;
				break;
			}
		}
		app.channels = Some(directory);
	}
	if let Some(id) = readable
		&& granted(Capability::Timeline)
	{
		let mut timeline = TimelineSnapshot {
			channel_id: id.0.to_string(),
			messages: Vec::new(),
			truncated: state.history_before.is_some()
				|| state.history_after.is_some()
				|| !state.older_exhausted,
		};
		// Paired text/metadata rows cost more to decode. Leave App Toolbox fuel headroom
		// for host discovery and other granted groups without changing the sandbox budget.
		let max_messages = if granted(Capability::MessageDetails) {
			PAIRED_MESSAGE_ROWS
		} else {
			MAX_APP_MESSAGES
		};
		let mut budget = 20 * 1024;
		for message in
			state.timeline.iter().rev().filter(|m| {
				m.channel == id && !m.ephemeral && m.flags & 64 == 0 && m.author.id.0 != 0
			}) {
			if message.content.len() > 4096 {
				timeline.truncated = true;
				continue;
			}
			if !push(
				&mut timeline.messages,
				MessageSnapshot {
					id: message.id.0.to_string(),
					author: user(&message.author),
					content: message.content.clone(),
					attachment_count: message.attachments.len().min(u16::MAX as usize) as u16,
					edited: message.edited,
				},
				&mut budget,
				max_messages,
			) {
				timeline.truncated = true;
				break;
			}
		}
		timeline.messages.reverse();
		app.timeline = Some(timeline);
	}
	if let Some(id) = selected {
		let members = state
			.members
			.as_ref()
			.filter(|members| members.channel == id && members.freshness == Freshness::Fresh);
		let recipients = state.channel(id).filter(|c| c.guild.is_none());
		if granted(Capability::Members) && (members.is_some() || recipients.is_some()) {
			let mut group = MembersSnapshot {
				channel_id: id.0.to_string(),
				items: Vec::new(),
				truncated: false,
			};
			let mut budget = 6 * 1024;
			let users = members
				.into_iter()
				.flat_map(|m| {
					m.slots.iter().flatten().filter_map(|slot| match slot {
						model::MemberSlot::Person(member) => Some(&member.user),
						_ => None,
					})
				})
				.chain(
					recipients
						.filter(|_| members.is_none())
						.into_iter()
						.flat_map(|c| &c.recipients),
				);
			for value in users.filter(|u| u.id.0 != 0) {
				let value = user(value);
				if group.items.iter().any(|item| item.id == value.id) {
					continue;
				}
				if !push(&mut group.items, value, &mut budget, MAX_APP_MEMBERS) {
					group.truncated = true;
					break;
				}
			}
			group.truncated |= members.is_some_and(|m| m.total > group.items.len() as u64);
			app.members = Some(group);
		}
		if granted(Capability::Presence) && (members.is_some() || recipients.is_some()) {
			let mut presence = PresenceSnapshot {
				items: Vec::new(),
				truncated: false,
			};
			let mut budget = 6 * 1024;
			let statuses = members
				.into_iter()
				.flat_map(|m| {
					m.slots
						.iter()
						.flatten()
						.filter_map(|slot| match slot {
							model::MemberSlot::Person(member) => Some(member),
							_ => None,
						})
						.filter_map(|m| m.status.as_deref().map(|status| (m.user.id, status)))
				})
				.chain(
					recipients
						.filter(|_| members.is_none())
						.into_iter()
						.flat_map(|c| &c.recipients)
						.filter_map(|u| {
							state
								.presence_for(u.id)
								.and_then(|p| p.status.as_deref())
								.map(|s| (u.id, s))
						}),
				);
			for (user, status) in statuses {
				let user_id = user.0.to_string();
				if presence.items.iter().any(|item| item.user_id == user_id) {
					continue;
				}
				if !push(
					&mut presence.items,
					PresenceEntry {
						user_id,
						status: status.into(),
					},
					&mut budget,
					MAX_APP_PRESENCES,
				) {
					presence.truncated = true;
					break;
				}
			}
			presence.truncated |= members.is_some_and(|m| m.total > presence.items.len() as u64);
			app.presence = Some(presence);
		}
	}
	if granted(Capability::VoiceState) {
		let call = state.voice.active.as_ref().filter(|call| {
			state.can_view(call.channel)
				&& !(state.selected == Some(call.channel)
					&& state.freshness == Freshness::Unavailable)
		});
		let mut roster = Vec::new();
		// The roster keeps its own byte budget, like the other groups, so names cannot
		// squeeze the call summary out of the snapshot.
		let mut budget = 16 * 1024;
		for row in voice_roster(state, messaging) {
			let entry = VoiceRosterEntry {
				guild_id: row.entry.guild.0.to_string(),
				channel_id: row.entry.channel.0.to_string(),
				user_id: row.entry.participant.user.0.to_string(),
				// One gateway nickname with control characters or nothing printable must
				// not invalidate the whole snapshot; such a name is left out instead.
				name: row.name.and_then(bounded_name),
				muted: row.shown.muted,
				deafened: row.shown.deafened,
				server_muted: row.shown.server_muted,
				server_deafened: row.shown.server_deafened,
				speaking: row.speaking,
				avatar: row
					.avatar
					.filter(|hash| hash.len() <= 128 && model::valid_avatar_hash(hash))
					.map(str::to_owned),
			};
			if !push(&mut roster, entry, &mut budget, MAX_VOICE_ROSTER) {
				break;
			}
		}
		app.voice = Some(VoiceSnapshot {
			channel_id: call.map(|c| c.channel.0.to_string()),
			phase: call.map_or("idle", |c| phase(c.phase)).into(),
			muted: call.is_some_and(|c| c.muted),
			deafened: call.is_some_and(|c| c.deafened),
			camera: call.is_some_and(|c| c.camera),
			streaming: call.is_some() && messaging.screen.busy,
			participants: call
				.into_iter()
				.flat_map(|c| &c.participants)
				.filter(|p| p.user.0 != 0)
				.take(MAX_VOICE_PARTICIPANTS)
				.map(|p| p.user.0.to_string())
				.collect(),
			roster,
		});
	}
	if granted(Capability::ReadState) {
		app.read_state = Some(ReadSnapshot {
			channel_id: selected.map(|id| id.0.to_string()),
			unread: selected.and_then(|id| state.unread(id)),
			mentions: selected.map_or(0, |id| state.mention_count(id)),
		});
	}
	if granted(Capability::LocalSettings) {
		app.settings = Some(messaging.extension_local_settings());
	}
	if granted(Capability::NotificationSettings) {
		app.notification_settings = Some(messaging.extension_notification_settings());
	}
	if granted(Capability::AudioSettings) {
		let settings = messaging.extension_audio_settings();
		if settings.validate().is_ok() {
			app.audio_settings = Some(settings);
		}
	}
	if granted(Capability::AccountControl) {
		let presence = messaging.extension_own_presence();
		if presence.validate().is_ok() {
			app.own_presence = Some(presence);
		}
	}
	// With the focus server's extra directory budget the fixed-budget groups can exceed the
	// snapshot cap; drop directory items from the end (other servers first) until it fits.
	// The snapshot is measured once and each popped item's serialized bytes subtracted from
	// that measure, so trimming does not re-serialize everything per pop; a final exact
	// re-check trims any drift the estimate can hide.
	let mut measured = app
		.bytes()
		.unwrap_or_else(|_| serde_json::to_vec(&app).map_or(usize::MAX, |bytes| bytes.len()));
	while measured > MAX_APP_SNAPSHOT_BYTES
		&& let Some(group) = app.channels.as_mut()
		&& let Some(item) = group.items.pop()
	{
		group.truncated = true;
		measured =
			measured.saturating_sub(serde_json::to_vec(&item).map_or(0, |bytes| bytes.len() + 1));
	}
	while matches!(app.bytes(), Err(Error::Limit))
		&& let Some(group) = app.channels.as_mut()
		&& group.items.pop().is_some()
	{
		group.truncated = true;
	}
	if granted(Capability::MessageDetails)
		&& let Some(id) = readable
	{
		let mut group = MessageDetailsSnapshot {
			channel_id: id.0.to_string(),
			items: Vec::new(),
			truncated: state.history_before.is_some()
				|| state.history_after.is_some()
				|| !state.older_exhausted,
		};
		// Leave room for group keys/scalars; item budgets include serialized bytes and storage.
		let mut budget = (MAX_APP_SNAPSHOT_BYTES
			.saturating_sub(app.bytes().ok()?)
			.saturating_sub(512))
		.min(8 * 1024);
		// A URL grant is scoped to the clicked message. Searching the loaded
		// timeline for that row also works when it falls outside the recent window.
		let target = target.filter(|_| granted(Capability::AttachmentUrls));
		let target_id = target.and_then(|t| t.message_id.parse::<Id>().ok());
		for message in state.timeline.iter().rev().filter(|m| {
			m.channel == id
				&& m.id.0 != 0
				&& !m.ephemeral
				&& m.flags & 64 == 0
				&& m.author.id.0 != 0
		}) {
			if let Some(target) = target
				&& (Some(message.id) != target_id || group.channel_id != target.channel_id)
			{
				group.truncated = true;
				continue;
			}
			if !push(
				&mut group.items,
				message_detail(message, target.is_some()),
				&mut budget,
				if granted(Capability::Timeline) {
					PAIRED_MESSAGE_ROWS
				} else {
					MAX_MESSAGE_DETAILS
				},
			) {
				group.truncated = true;
				break;
			}
		}
		group.items.reverse();
		app.message_details = Some(group);
	}
	if connected
		&& granted(Capability::Relationships)
		&& (state.friends_known()
			|| state.friend_requests_known()
			|| state.restricted_users_known())
	{
		let mut group = RelationshipsSnapshot {
			items: Vec::new(),
			truncated: false,
			friends_known: state.friends_known(),
			requests_known: state.friend_requests_known(),
			restricted_known: state.restricted_users_known(),
		};
		let mut budget = (MAX_APP_SNAPSHOT_BYTES
			.saturating_sub(app.bytes().ok()?)
			.saturating_sub(512))
		.min(4 * 1024);
		let entries = state
			.friends()
			.filter(|_| group.friends_known)
			.map(|u| (u, RelationshipKind::Friend))
			.chain(
				state
					.pending_friends()
					.filter(|_| group.requests_known)
					.map(|(u, _, incoming)| {
						(
							u,
							if *incoming {
								RelationshipKind::IncomingRequest
							} else {
								RelationshipKind::OutgoingRequest
							},
						)
					}),
			)
			.chain(
				state
					.restricted_users()
					.filter(|_| group.restricted_known)
					.map(|(u, _, ignored)| {
						(
							u,
							if *ignored {
								RelationshipKind::Ignored
							} else {
								RelationshipKind::Blocked
							},
						)
					}),
			);
		for (value, kind) in entries.filter(|(u, _)| u.id.0 != 0) {
			let value = user(value);
			if group
				.items
				.iter()
				.any(|row: &RelationshipSnapshot| row.user.id == value.id)
			{
				continue;
			}
			if !push(
				&mut group.items,
				RelationshipSnapshot { user: value, kind },
				&mut budget,
				MAX_RELATIONSHIPS,
			) {
				group.truncated = true;
				break;
			}
		}
		app.relationships = Some(group);
	}
	if granted(Capability::ChannelMetadata) {
		app.channel_metadata = channel_metadata(state);
		if matches!(app.bytes(), Err(Error::Limit)) {
			app.channel_metadata = None;
		}
	}
	if granted(Capability::MemberDetails) {
		app.member_details = crate::extension_member_details::snapshot(state);
		while matches!(app.bytes(), Err(Error::Limit)) {
			let group = app.member_details.as_mut()?;
			if group.items.pop().is_some() {
				group.truncated = true;
			} else if group
				.roles
				.as_mut()
				.is_some_and(|roles| roles.pop().is_some())
			{
				group.roles_truncated = true;
			} else {
				app.member_details = None;
				break;
			}
		}
	}
	if granted(Capability::MessageContent) {
		app.message_content = crate::extension_message_content::snapshot(state);
		while matches!(app.bytes(), Err(Error::Limit)) {
			let group = app.message_content.as_mut()?;
			if group.items.pop().is_some() {
				group.truncated = true;
			} else {
				app.message_content = None;
				break;
			}
		}
	}
	if granted(Capability::ForumData) {
		app.forum_data = crate::extension_forum_data::snapshot(state);
		while matches!(app.bytes(), Err(Error::Limit)) {
			let group = app.forum_data.as_mut()?;
			if group.posts.pop().is_some() {
				group.truncated = true;
			} else {
				app.forum_data = None;
				break;
			}
		}
	}
	if granted(Capability::ConversationActivity) {
		app.conversation_activity = conversation_activity(state);
		if matches!(app.bytes(), Err(Error::Limit)) {
			app.conversation_activity = None;
		}
	}
	// Keep the boundary authoritative if model data or serialization changes later.
	app.validate(manifest).ok()?;
	Some(Box::new(app))
}

pub fn query_snapshot(state: &State, manifest: &Manifest) -> Option<Box<QuerySnapshot>> {
	if !available(state) || !manifest.capabilities.contains(&Capability::DataQueries) {
		return None;
	}
	let messages = state.search.as_ref().map(|view| {
		let page = view.page.as_ref();
		MessageQuerySnapshot {
			channel_id: view.channel.0.to_string(),
			pins: view.pins,
			query: view.query.clone(),
			loading: view.loading,
			error: view.error.map(str::to_owned),
			total: page.map_or(0, |page| page.total),
			partial: page.is_some_and(|page| page.partial),
			next: page.and_then(|page| {
				if view.pins {
					page.pin_cursor.map(|cursor| cursor.to_string())
				} else {
					page.partial
						.then(|| page.hits.last().map(|hit| hit.id.0.to_string()))
						.flatten()
				}
			}),
			items: page
				.into_iter()
				.flat_map(|page| page.hits.iter())
				.take(20)
				.map(|hit| MessageQueryItem {
					id: hit.id.0.to_string(),
					author: user(&hit.author),
					excerpt: text(&hit.excerpt, 512),
				})
				.collect(),
		}
	});
	let archives = state.archives.as_ref().map(|view| ArchiveQuerySnapshot {
		parent_id: view.parent.0.to_string(),
		kind: match view.kind {
			model::archives::Kind::Public => ArchiveQueryKind::Public,
			model::archives::Kind::Private => ArchiveQueryKind::Private,
			model::archives::Kind::JoinedPrivate => ArchiveQueryKind::JoinedPrivate,
		},
		loading: view.loading,
		error: view.error.map(str::to_owned),
		items: view
			.page
			.as_ref()
			.into_iter()
			.flat_map(|page| page.threads.iter())
			.take(20)
			.map(|value| channel(state, value))
			.collect(),
		next: view.page.as_ref().and_then(|page| {
			page.next.map(|cursor| match cursor {
				model::archives::Cursor::Time(value) => value.to_string(),
				model::archives::Cursor::Id(value) => value.0.to_string(),
			})
		}),
	});
	let member_view = &state.member_search[0];
	let members = member_view
		.request
		.as_ref()
		.map(|request| MemberQuerySnapshot {
			channel_id: request.channel.0.to_string(),
			query: request.query.clone(),
			loading: !member_view.finished && member_view.error.is_none(),
			error: member_view.error.map(str::to_owned),
			truncated: member_view.rows.len() > 20,
			items: member_view
				.rows
				.iter()
				.take(20)
				.map(|member| MemberQueryItem {
					user: user(&member.user),
					nickname: member.nick.as_ref().map(|value| text(value, 256)),
					role_ids: member
						.roles
						.iter()
						.take(32)
						.map(|id| id.0.to_string())
						.collect(),
				})
				.collect(),
		});
	let profile = state.profile.as_ref().map(|view| ProfileQuerySnapshot {
		user_id: view.user.0.to_string(),
		guild_id: view.guild.map(|id| id.0.to_string()),
		loading: view.loading,
		error: view.error.map(str::to_owned),
		data: view.data.as_ref().map(|profile| ProfileQueryData {
			user: user(&profile.user),
			display_name: profile.global_name.as_ref().map(|value| text(value, 256)),
			bio: text(&profile.bio, 4096),
			pronouns: text(&profile.pronouns, 256),
			nickname: profile
				.guild
				.as_ref()
				.and_then(|guild| guild.nick.as_ref())
				.map(|value| text(value, 256)),
			role_ids: profile
				.guild
				.as_ref()
				.into_iter()
				.flat_map(|guild| guild.roles.iter())
				.take(32)
				.map(|id| id.0.to_string())
				.collect(),
			limited: profile.limited,
		}),
	});
	let gifs = state.gifs.view.as_ref().map(|view| {
		let page = view.page.as_ref();
		GifQuerySnapshot {
			query: view.query.clone(),
			loading: view.loading,
			error: view.error.map(str::to_owned),
			truncated: page.is_some_and(|page| page.gifs.len() > 10 || page.categories.len() > 20),
			items: page
				.into_iter()
				.flat_map(|page| page.gifs.iter())
				.take(10)
				.map(|gif| GifQueryItem {
					id: gif.id.clone(),
					title: gif.title.clone(),
					url: gif.url.clone(),
					preview: gif.preview.clone(),
					width: gif.width,
					height: gif.height,
				})
				.collect(),
			categories: page
				.into_iter()
				.flat_map(|page| page.categories.iter())
				.take(20)
				.map(|category| category.name.clone())
				.collect(),
		}
	});
	let snapshot = QuerySnapshot {
		messages,
		archives,
		members,
		profile,
		gifs,
	};
	snapshot.validate().ok()?;
	Some(Box::new(snapshot))
}

pub fn messaging_settings_snapshot(
	state: &State,
	manifest: &Manifest,
) -> Option<Box<MessagingSettingsSnapshot>> {
	if !available(state)
		|| !manifest
			.capabilities
			.contains(&Capability::MessagingSettings)
	{
		return None;
	}
	let value = state.messaging_permissions.snapshot.as_ref()?;
	let truncated = value.restricted_guilds.len() > MAX_MESSAGING_SETTINGS_IDS
		|| value.unfiltered_guilds.len() > MAX_MESSAGING_SETTINGS_IDS;
	let snapshot = MessagingSettingsSnapshot {
		spam_filter: value.spam_filter.try_into().ok()?,
		default_allow_dms: value.default_allow_dms,
		restricted_guild_ids: value
			.restricted_guilds
			.iter()
			.take(MAX_MESSAGING_SETTINGS_IDS)
			.map(|id| id.0.to_string())
			.collect(),
		default_filter_requests: value.default_filter_requests,
		unfiltered_guild_ids: value
			.unfiltered_guilds
			.iter()
			.take(MAX_MESSAGING_SETTINGS_IDS)
			.map(|id| id.0.to_string())
			.collect(),
		friend_source_flags: value.friend_source_flags,
		personalized_requests: value.personalized_requests,
		game_friend_dms: value.game_friend_dms,
		game_dms: value.game_dms.try_into().ok()?,
		truncated,
	};
	snapshot.validate().ok()?;
	Some(Box::new(snapshot))
}

pub fn extended_change_key(state: &State) -> u64 {
	use std::hash::{Hash, Hasher};
	let mut hash = std::collections::hash_map::DefaultHasher::new();
	if let Some(view) = &state.search {
		(
			view.request,
			view.loading,
			view.error,
			view.pins,
			view.channel,
		)
			.hash(&mut hash);
		if let Some(page) = &view.page {
			(page.total, page.partial, page.pin_cursor).hash(&mut hash);
			for hit in &page.hits {
				hit.id.hash(&mut hash);
			}
		}
	}
	if let Some(view) = &state.archives {
		(view.request, view.loading, view.error, view.parent).hash(&mut hash);
		if let Some(page) = &view.page {
			for channel in &page.threads {
				channel.id.hash(&mut hash);
			}
		}
	}
	let members = &state.member_search[0];
	(members.finished, members.error).hash(&mut hash);
	if let Some(request) = &members.request {
		(request.nonce, request.channel, request.query.as_str()).hash(&mut hash);
	}
	for member in &members.rows {
		member.user.id.hash(&mut hash);
	}
	if let Some(view) = &state.profile {
		(
			view.request,
			view.loading,
			view.error,
			view.user,
			view.guild,
		)
			.hash(&mut hash);
	}
	if let Some(view) = &state.gifs.view {
		(view.request, view.loading, view.error, &view.query).hash(&mut hash);
		if let Some(page) = &view.page {
			for gif in &page.gifs {
				gif.id.hash(&mut hash);
			}
			for category in &page.categories {
				category.name.hash(&mut hash);
			}
		}
	}
	if let Some(value) = &state.messaging_permissions.snapshot {
		(
			value.spam_filter,
			value.default_allow_dms,
			value.default_filter_requests,
			value.friend_source_flags,
			value.personalized_requests,
			value.game_friend_dms,
			value.game_dms,
		)
			.hash(&mut hash);
		value.restricted_guilds.hash(&mut hash);
		value.unfiltered_guilds.hash(&mut hash);
	}
	if let Some(value) = &state.guild_folders {
		value.version.hash(&mut hash);
		for folder in &value.folders {
			(folder.id, &folder.guild_ids, &folder.name, folder.color).hash(&mut hash);
		}
	}
	hash.finish()
}

pub fn guild_folders_snapshot(
	state: &State,
	manifest: &Manifest,
) -> Option<Box<GuildFoldersSnapshot>> {
	if !available(state) || !manifest.capabilities.contains(&Capability::GuildFolders) {
		return None;
	}
	let value = state.guild_folders.as_ref()?;
	let snapshot = GuildFoldersSnapshot {
		folders: value
			.folders
			.iter()
			.map(|folder| GuildFolderInput {
				id: folder.id,
				guild_ids: folder.guild_ids.iter().map(|id| id.0.to_string()).collect(),
				name: folder.name.clone(),
				color: folder.color,
			})
			.collect(),
		version: value.version,
	};
	snapshot.validate().ok()?;
	Some(Box::new(snapshot))
}

fn conversation_activity(state: &State) -> Option<ConversationActivitySnapshot> {
	if !available(state) || !state.gateway_connected || state.freshness != Freshness::Fresh {
		return None;
	}
	let id = state.selected?;
	if !state.can_view(id) || !state.can_read_history(id) {
		return None;
	}
	let pins = state
		.search
		.as_ref()
		.filter(|view| view.pins && view.channel == id && !view.loading && view.error.is_none())
		.and_then(|view| view.page.as_ref());
	let pinned_message_ids = pins.map(|page| {
		page.hits
			.iter()
			.filter(|hit| hit.channel == id && hit.id.0 != 0)
			.take(20)
			.map(|hit| hit.id.0.to_string())
			.collect()
	});
	let group = ConversationActivitySnapshot {
		channel_id: id.0.to_string(),
		typing_user_ids: state
			.typing_users(std::time::Instant::now())
			.take(8)
			.filter(|id| id.0 != 0)
			.map(|id| id.0.to_string())
			.collect(),
		pinned_message_ids,
		pins_truncated: pins.is_some_and(|page| {
			page.partial
				|| page.pin_cursor.is_some()
				|| page.hits.len() > 20
				|| page.total > page.hits.len() as u64
		}),
	};
	group.validate().ok()?;
	Some(group)
}

fn phase(phase: client_core::voice::Phase) -> &'static str {
	use client_core::voice::Phase::*;
	match phase {
		Connecting => "connecting",
		ConnectingTransport => "connecting_transport",
		Discovering => "discovering",
		OpeningAudio => "opening_audio",
		Ringing => "ringing",
		Securing => "securing",
		Connected => "connected",
		Waiting => "waiting",
		Failed => "failed",
	}
}

/// Roster rows plugins may see: real ids in voice channels. Viewability is already
/// filtered by [`ui::MessagingUi::voice_roster`], like the directory and the call summary.
fn voice_roster<'a>(
	state: &'a State,
	messaging: &'a ui::MessagingUi,
) -> impl Iterator<Item = ui::VoiceRosterRow<'a>> + 'a {
	messaging.voice_roster(state).filter(move |row| {
		row.entry.guild.0 != 0 && row.entry.channel.0 != 0 && row.entry.participant.user.0 != 0
	})
}

/// Fixed-size change key: no copied messages, user names, or per-frame plugin execution.
#[derive(PartialEq, Eq)]
pub struct ChangeKey {
	channel: Option<Id>,
	connected: bool,
	context: (Freshness, bool, Option<Freshness>),
	voice: Option<VoiceKey>,
	/// Hash of every visible voice channel's people, flags and speaking indicators.
	roster: u64,
	settings: LocalSettingsSnapshot,
	notification_settings: NotificationSettingsSnapshot,
	audio_settings: (ui::VoiceGain, model::voice_settings::VoiceProcessing, bool),
	own_presence: u64,
}
#[derive(PartialEq, Eq)]
struct VoiceKey {
	channel: Id,
	request: u64,
	phase: client_core::voice::Phase,
	muted: bool,
	deafened: bool,
	camera: bool,
	streaming: bool,
	participants: u64,
}
impl ChangeKey {
	pub fn capture(state: &State, messaging: &ui::MessagingUi) -> Self {
		use std::hash::{Hash, Hasher};
		Self {
			channel: state.selected,
			connected: state.gateway_connected,
			context: (
				state.freshness,
				state.history_pending,
				state
					.members
					.as_ref()
					.filter(|members| Some(members.channel) == state.selected)
					.map(|members| members.freshness),
			),
			roster: {
				let mut roster = std::collections::hash_map::DefaultHasher::new();
				for row in voice_roster(state, messaging).take(MAX_VOICE_ROSTER) {
					(
						row.entry.channel.0,
						row.entry.participant.user.0,
						row.name,
						row.shown.muted,
						row.shown.deafened,
						row.shown.server_muted,
						row.shown.server_deafened,
						row.speaking,
						row.avatar,
					)
						.hash(&mut roster);
				}
				roster.finish()
			},
			voice: state.voice.active.as_ref().map(|call| {
				let mut participants = std::collections::hash_map::DefaultHasher::new();
				for p in call.participants.iter().take(MAX_VOICE_PARTICIPANTS) {
					(p.user.0, p.muted, p.deafened, p.video, p.streaming).hash(&mut participants);
				}
				VoiceKey {
					channel: call.channel,
					request: call.request,
					phase: call.phase,
					muted: call.muted,
					deafened: call.deafened,
					camera: call.camera,
					streaming: messaging.screen.busy,
					participants: participants.finish(),
				}
			}),
			settings: messaging.extension_local_settings(),
			notification_settings: messaging.extension_notification_settings(),
			audio_settings: (
				messaging.voice_gain,
				messaging.voice_processing,
				messaging.voice_push_to_talk,
			),
			own_presence: {
				let mut hash = std::collections::hash_map::DefaultHasher::new();
				(
					messaging.own_presence.status.wire(),
					messaging.own_presence.custom_status.as_str(),
					messaging.own_presence_expires,
					messaging.share_game_activity,
				)
					.hash(&mut hash);
				hash.finish()
			},
		}
	}
	pub fn changed(&self, old: &Self) -> Option<AppEventKind> {
		if self.connected != old.connected {
			Some(AppEventKind::Connection)
		} else if self.channel != old.channel {
			Some(AppEventKind::Navigation)
		} else if self.context != old.context {
			Some(AppEventKind::Context)
		} else if self.voice != old.voice || self.roster != old.roster {
			Some(AppEventKind::Voice)
		} else if self.settings != old.settings
			|| self.notification_settings != old.notification_settings
			|| self.audio_settings != old.audio_settings
			|| self.own_presence != old.own_presence
		{
			Some(AppEventKind::Settings)
		} else {
			None
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	fn snapshot(
		state: &State,
		messaging: &ui::MessagingUi,
		manifest: &Manifest,
		focus: Option<Id>,
	) -> Option<Box<AppSnapshot>> {
		snapshot_for_action(state, messaging, manifest, focus, None)
	}
	fn manifest(capabilities: Vec<Capability>) -> Manifest {
		Manifest {
			api_version: API_VERSION,
			id: "snapshot-test".into(),
			name: "Synthetic test".into(),
			version: "1".into(),
			author: "Tests".into(),
			license: "MIT".into(),
			source: "https://example.org/source".into(),
			kind: ExtensionKind::Plugin,
			capabilities,
			actions: vec![Action {
				id: "show".into(),
				label: "Show".into(),
				surface: Surface::Panel,
				icon: None,
				placement: None,
				menu: None,
				toggle: false,
				icon_on: None,
				needs_draft: false,
			}],
		}
	}

	#[test]
	fn voice_roster_snapshot_carries_loaded_avatars() {
		let mut state = test_support::voice_demo_state();
		let messaging = ui::MessagingUi::default();
		let before = ChangeKey::capture(&state, &messaging);
		for row in &mut state.voice.roster {
			if row.participant.user == Id(2) {
				row.member.as_mut().unwrap().user.avatar =
					Some("a_0123456789abcdef0123456789abcdef".into());
			}
			if row.participant.user == Id(3) {
				row.member.as_mut().unwrap().user.avatar = Some("not-a-hash".into());
			}
		}
		assert_eq!(
			ChangeKey::capture(&state, &messaging).changed(&before),
			Some(AppEventKind::Voice),
			"a loaded avatar notifies voice subscribers"
		);
		let voice = manifest(vec![Capability::VoiceState]);
		let app = snapshot(&state, &messaging, &voice, None).unwrap();
		let roster = &app.voice.as_ref().unwrap().roster;
		let row = |user: &str| roster.iter().find(|row| row.user_id == user).unwrap();
		assert_eq!(
			row("2").avatar.as_deref(),
			Some("a_0123456789abcdef0123456789abcdef")
		);
		assert!(row("1").avatar.is_none(), "no avatar, no field");
		assert!(row("3").avatar.is_none(), "a malformed hash is left out");
		app.validate(&voice)
			.expect("avatars pass the host validator");
	}

	/// Regression for #1111: the roster is kept in update order, so on busy accounts the
	/// call just joined sat past the cap and plugins never saw it or its speaking changes.
	#[test]
	fn active_call_survives_a_full_roster() {
		let mut state = test_support::voice_demo_state();
		let other = state
			.voice
			.roster
			.iter()
			.find(|entry| entry.channel == Id(37))
			.unwrap()
			.clone();
		let filler = (0..2 * MAX_VOICE_ROSTER as u64).map(|i| {
			let mut entry = other.clone();
			entry.participant.user = Id(1000 + i);
			entry
		});
		state.voice.roster.splice(0..0, filler);
		let mut messaging = ui::MessagingUi::default();
		let voice = manifest(vec![Capability::VoiceState]);
		let before = ChangeKey::capture(&state, &messaging);
		messaging.voice_speaking = vec![Id(1)];
		let app = snapshot(&state, &messaging, &voice, None).unwrap();
		let you = app
			.voice
			.unwrap()
			.roster
			.into_iter()
			.find(|row| row.user_id == "1")
			.expect("the call stays in a full roster");
		assert!(you.channel_id == "25" && you.speaking);
		assert_eq!(
			ChangeKey::capture(&state, &messaging).changed(&before),
			Some(AppEventKind::Voice)
		);
	}

	/// Checks that the voice roster lists every viewable voice channel's people with their
	/// names and flags, keeps denied channels out, lights speaking only as the client's own
	/// indicator does, honours local mutes, and raises a voice event when someone starts
	/// talking.
	#[test]
	fn voice_roster_snapshot_carries_names_flags_and_speaking() {
		let state = test_support::voice_demo_state();
		let mut messaging = ui::MessagingUi::default();
		messaging.voice_speaking = vec![Id(1), Id(2), Id(4)];
		let voice = manifest(vec![Capability::VoiceState]);
		let app = snapshot(&state, &messaging, &voice, None).unwrap();
		let roster = &app.voice.as_ref().unwrap().roster;
		assert_eq!(roster.len(), 5, "every voice channel, not just the call");
		let row = |user: &str| roster.iter().find(|row| row.user_id == user).unwrap();
		assert_eq!(row("1").name.as_deref(), Some("You (synthetic)"));
		assert_eq!(row("1").channel_id, "25");
		assert_eq!(row("4").channel_id, "37");
		assert!(row("2").muted && row("2").deafened);
		assert!(row("3").muted && !row("3").deafened);
		assert!(row("1").speaking, "talking in the call");
		assert!(!row("2").speaking, "muted people never light up");
		assert!(!row("4").speaking, "only the active call reports speaking");
		let before = ChangeKey::capture(&state, &messaging);
		messaging.set_voice_user_mutes(&[1]);
		let app = snapshot(&state, &messaging, &voice, None).unwrap();
		let roster = &app.voice.as_ref().unwrap().roster;
		assert!(
			!roster
				.iter()
				.find(|row| row.user_id == "1")
				.unwrap()
				.speaking,
			"a local mute silences the indicator"
		);
		assert_eq!(
			ChangeKey::capture(&state, &messaging).changed(&before),
			Some(AppEventKind::Voice)
		);
		assert!(
			snapshot(
				&state,
				&messaging,
				&manifest(vec![Capability::AppContext]),
				None
			)
			.unwrap()
			.voice
			.is_none(),
			"roster needs the voice grant"
		);
		// A nickname with control characters is cleaned, an empty one is left out and a long
		// one is bounded, so one bad name never invalidates the whole snapshot.
		let mut state = state;
		let long = "é".repeat(200);
		for (user, nick) in [(4, "Ash\u{0}\u{1b}"), (5, ""), (3, long.as_str())] {
			let entry = state
				.voice
				.roster
				.iter_mut()
				.find(|entry| entry.participant.user == Id(user))
				.unwrap();
			entry.member.as_mut().unwrap().nick = Some(nick.into());
		}
		let app =
			snapshot(&state, &messaging, &voice, None).expect("bad nicknames keep the snapshot");
		let roster = &app.voice.as_ref().unwrap().roster;
		let row = |user: &str| roster.iter().find(|row| row.user_id == user).unwrap();
		assert_eq!(roster.len(), 5, "every entry still listed");
		assert_eq!(row("4").name.as_deref(), Some("Ash"));
		assert_eq!(row("5").name, None, "an empty nickname is left out");
		let bounded = row("3").name.as_deref().unwrap();
		assert!(bounded.len() <= 128 && long.starts_with(bounded));
		// A channel whose view is denied keeps its people out of the roster, like the
		// directory; only a positive view grant lists a channel.
		let mut permissions = test_support::permission_snapshot(&state);
		for channel in &mut permissions.channels {
			if channel.id == Id(37) {
				channel.overwrites = Some(vec![model::permissions::Overwrite {
					id: Id(10),
					kind: 0,
					allow: 0,
					deny: model::permissions::VIEW_CHANNEL,
				}]);
			}
		}
		state.permissions.replace(permissions).unwrap();
		let roster = &snapshot(&state, &messaging, &voice, None)
			.unwrap()
			.voice
			.unwrap()
			.roster;
		assert_eq!(roster.len(), 3, "denied channels leave the roster");
		assert!(roster.iter().all(|row| row.channel_id == "25"));
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		// The channel directory keeps the loaded order and carries each channel's visible
		// parent and position for plugins to sort by.
		state.gateway_connected = true;
		let directory = |state: &State, focus| {
			snapshot(
				state,
				&messaging,
				&manifest(vec![Capability::ChannelDirectory]),
				focus,
			)
			.unwrap()
			.channels
			.unwrap()
		};
		let plain = directory(&state, None);
		let visible: Vec<&model::Channel> = state
			.channels
			.iter()
			.filter(|c| state.can_view(c.id))
			.collect();
		assert!(!plain.truncated);
		assert_eq!(plain.items.len(), visible.len());
		for (item, known) in plain.items.iter().zip(&visible) {
			assert_eq!(item.id, known.id.0.to_string(), "loaded order");
			assert_eq!(
				item.parent_id,
				known
					.parent_id
					.filter(|id| state.can_view(*id))
					.map(|id| id.0.to_string())
			);
			assert_eq!(item.position, known.position);
		}
		let room = plain.items.iter().find(|item| item.id == "37").unwrap();
		assert_eq!((room.parent_id.as_deref(), room.position), (Some("24"), 2));
		// Past the shared bounds, the focus server is still listed in full, beyond the
		// shared item cap, and the other servers fill the rest.
		let template = state.channel(Id(21)).unwrap().clone();
		for guild in [200, 201, 202] {
			state.guilds.push(model::Guild {
				banner: None,
				default_message_notifications: None,
				stickers: None,
				id: Id(guild),
				name: format!("Synthetic {guild}"),
				icon: None,
				emojis: None,
			});
			for index in 0..if guild == 202 { 110 } else { 40 } {
				let mut value = template.clone();
				value.id = Id(guild * 1000 + index);
				value.guild = Some(Id(guild));
				value.parent_id = None;
				value.position = index as i32;
				value.name = "c".into();
				state.channels.push(value);
			}
		}
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		let in_focus = |directory: &ChannelDirectorySnapshot| {
			directory
				.items
				.iter()
				.filter(|item| item.guild_id.as_deref() == Some("202"))
				.count()
		};
		let plain = directory(&state, None);
		assert!(plain.truncated && plain.items.len() <= MAX_APP_CHANNELS);
		assert!(
			in_focus(&plain) < 110,
			"without focus the late server is cut"
		);
		// A dock click picks the focus over the selected dock item, which in turn beats the
		// natively selected server.
		let tree: InterfaceUi = serde_json::from_value(serde_json::json!({
			"nodes": [],
			"dock": [
				{"id": "server:200", "label": "Two hundred", "guild_id": "200", "selected": true},
				{"id": "server:202", "label": "Two hundred two", "guild_id": "202"}
			]
		}))
		.unwrap();
		let click = |id: &str| Invocation {
			action: INTERFACE_CLICK_ACTION.into(),
			values: [("id".into(), id.into())].into(),
			..Default::default()
		};
		let event = Invocation {
			action: "app-event".into(),
			app_event: Some(AppEventKind::Channels),
			..Default::default()
		};
		let focus = focus_guild(&state, &click("server:202"), Some(&tree));
		assert_eq!(
			focus,
			Some(Id(202)),
			"a dock click beats the selected dock item"
		);
		assert_eq!(
			focus_guild(&state, &click("channel:25"), Some(&tree)),
			Some(Id(200)),
			"a row click keeps the selected dock item"
		);
		assert_eq!(focus_guild(&state, &event, Some(&tree)), Some(Id(200)));
		assert_eq!(
			focus_guild(&state, &click("server:202"), None),
			Some(Id(10)),
			"without an interface the natively selected server"
		);
		let focused = directory(&state, focus);
		assert_eq!(in_focus(&focused), 110);
		assert!(
			focused.items[..110]
				.iter()
				.all(|item| item.guild_id.as_deref() == Some("202")),
			"the focus server comes first"
		);
		assert!(focused.truncated, "the other servers still overflow");
		assert!(focused.items.len() - 110 <= MAX_APP_CHANNELS);
		state
			.channels
			.retain(|c| !matches!(c.guild, Some(Id(200 | 201))));
		let focused = directory(&state, focus);
		assert!(!focused.truncated, "everything fits");
		assert_eq!(
			focused.items.len(),
			state
				.channels
				.iter()
				.filter(|c| state.can_view(c.id))
				.count()
		);
	}

	#[test]
	fn extension_app_account_audio_snapshots_are_granted_and_track_preference_changes() {
		let state = test_support::demo_state();
		let mut messaging = ui::MessagingUi::default();
		messaging.voice_processing.profile = model::voice_settings::InputProfile::Studio;
		messaging.own_presence.custom_status = "Synthetic status".into();
		let ungranted = snapshot(
			&state,
			&messaging,
			&manifest(vec![Capability::AppContext]),
			None,
		)
		.unwrap();
		assert!(ungranted.audio_settings.is_none() && ungranted.own_presence.is_none());
		let audio = manifest(vec![Capability::AudioSettings]);
		assert!(uses_app(&audio.capabilities));
		let app = snapshot(&state, &messaging, &audio, None).unwrap();
		assert!(app.own_presence.is_none());
		let settings = app.audio_settings.unwrap();
		assert_eq!(settings.input_profile, "studio");
		assert_eq!(settings.suppression, "off");
		assert_eq!(settings.sensitivity_db, None);
		let account = manifest(vec![Capability::AccountControl]);
		assert!(uses_app(&account.capabilities));
		let app = snapshot(&state, &messaging, &account, None).unwrap();
		assert!(app.audio_settings.is_none());
		assert_eq!(app.own_presence.unwrap().custom_status, "Synthetic status");
		let before = ChangeKey::capture(&state, &messaging);
		messaging.voice_gain.output_percent = 75;
		assert_eq!(
			ChangeKey::capture(&state, &messaging).changed(&before),
			Some(AppEventKind::Settings)
		);
		let before = ChangeKey::capture(&state, &messaging);
		messaging.own_presence.custom_status.clear();
		assert_eq!(
			ChangeKey::capture(&state, &messaging).changed(&before),
			Some(AppEventKind::Settings)
		);
		let before = ChangeKey::capture(&state, &messaging);
		messaging.share_game_activity = !messaging.share_game_activity;
		assert_eq!(
			ChangeKey::capture(&state, &messaging).changed(&before),
			Some(AppEventKind::Settings)
		);
		messaging.own_presence.custom_status = "x".repeat(129);
		assert!(
			snapshot(&state, &messaging, &account, None)
				.unwrap()
				.own_presence
				.is_none()
		);

		{
			let state = test_support::demo_state();
			let mut messaging = ui::MessagingUi::default();
			let reading = snapshot(
				&state,
				&messaging,
				&manifest(vec![Capability::LocalSettings]),
				None,
			)
			.unwrap();
			assert!(reading.notification_settings.is_none());
			assert_eq!(reading.settings.unwrap().scroll_speed_percent, Some(100));
			let caps = manifest(vec![Capability::NotificationSettings]);
			assert!(uses_app(&caps.capabilities));
			let app = snapshot(&state, &messaging, &caps, None).unwrap();
			assert!(app.settings.is_none() && app.context.is_none());
			assert_eq!(
				app.notification_settings.unwrap(),
				messaging.extension_notification_settings()
			);
			let before = ChangeKey::capture(&state, &messaging);
			messaging.notification_options.volume = 10;
			assert_eq!(
				ChangeKey::capture(&state, &messaging).changed(&before),
				Some(AppEventKind::Settings)
			);
			let mut preferences = crate::app_settings::Settings::default();
			preferences.observe(&messaging);
			assert!(preferences.state.dirty);
			let mut restored = ui::MessagingUi::default();
			preferences.apply(&mut restored);
			assert_eq!(
				restored.notification_options,
				messaging.notification_options
			);
			let before = ChangeKey::capture(&state, &messaging);
			messaging.reading_preferences.scroll_speed_percent = 150;
			assert_eq!(
				ChangeKey::capture(&state, &messaging).changed(&before),
				Some(AppEventKind::Settings)
			);
		}
	}

	#[test]
	fn extension_app_message_metadata_and_relationships_are_scoped_and_bounded() {
		let mut state = test_support::demo_state();
		let messaging = ui::MessagingUi::default();
		let caps = manifest(vec![Capability::MessageDetails, Capability::Relationships]);
		let mut message = test_support::message(9000, Id(20));
		message.reply_to = Some(Id(8999));
		message.mentions = (1..=40)
			.map(|id| model::User {
				id: Id(id),
				..state.user.clone().unwrap()
			})
			.collect();
		message.attachments = vec![model::Attachment {
			id: Id(70),
			filename: "report.txt".into(),
			description: Some("PRIVATE_DESCRIPTION".into()),
			content_type: Some("text/plain".into()),
			size: 123,
			media: model::EmbedMedia {
				url: Some("https://example.org/PRIVATE_URL".into()),
				..Default::default()
			},
			spoiler: true,
			duration_ms: None,
			waveform: vec![],
		}];
		message.reactions = Some(
			(0..20)
				.map(|id| model::Reaction {
					emoji: model::ReactionEmoji {
						id: Some(Id(100 + id)),
						name: Some("test".into()),
					},
					count: 2,
					me: true,
					me_burst: false,
				})
				.collect(),
		);
		let detail = message_detail(&message, false);
		assert_eq!(detail.mention_ids.len(), MAX_MESSAGE_MENTIONS);
		assert!(detail.mentions_truncated && detail.reactions_truncated);
		assert!(detail.reactions.as_ref().unwrap().len() <= MAX_MESSAGE_REACTIONS);
		assert_eq!(detail.attachments[0].filename, "report.txt");
		assert_eq!(detail.reply_to.as_deref(), Some("8999"));
		let wire = serde_json::to_string(&detail).unwrap();
		assert!(!wire.contains("PRIVATE_") && !wire.contains(&message.content));
		let mut malformed = message.clone();
		malformed.attachments[0].filename = "\n\t".into();
		malformed.attachments[0].content_type = Some("\n".into());
		malformed.attachments.push(malformed.attachments[0].clone());
		let sanitized = message_detail(&malformed, false);
		assert_eq!(sanitized.attachments.len(), 1);
		assert_eq!(sanitized.attachments[0].filename, "Attachment");
		assert!(sanitized.attachments[0].content_type.is_none() && sanitized.attachments_truncated);
		AppSnapshot {
			message_details: Some(MessageDetailsSnapshot {
				channel_id: "20".into(),
				items: vec![sanitized],
				truncated: false,
			}),
			..Default::default()
		}
		.validate(&caps)
		.unwrap();
		message.mentions.clear();
		state
			.timeline
			.insert(message.clone(), false, false)
			.unwrap();
		let mut private = message.clone();
		private.id = Id(9001);
		private.ephemeral = true;
		private.flags |= 64;
		state.timeline.insert(private, false, false).unwrap();
		state.set_preserve_deleted_messages(true);
		let mut deleted = message;
		deleted.id = Id(9002);
		state.timeline.insert(deleted, false, false).unwrap();
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::Delete {
				channel: Id(20),
				id: Id(9002),
			},
		});
		let person = |id| model::User {
			id: Id(id),
			..state.user.clone().unwrap()
		};
		let people: Vec<_> = (800..805).map(person).collect();
		use client_core::user_actions::Event as U;
		for event in [
			U::Relationships(Some(vec![
				(Id(800), false),
				(Id(801), false),
				(Id(802), false),
				(Id(803), true),
				(Id(804), false),
			])),
			U::Friends(Some(vec![(people[0].clone(), "friend".into())])),
			U::Requests(Some(vec![
				(people[1].clone(), "incoming".into(), true),
				(people[2].clone(), "outgoing".into(), false),
			])),
			U::Restrictions(Some(vec![
				(people[3].clone(), "blocked".into(), false),
				(people[4].clone(), "ignored".into(), true),
			])),
		] {
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: client_core::Event::UserAction(event),
			});
		}
		let app = snapshot(&state, &messaging, &caps, None).unwrap();
		assert!(app.bytes().unwrap() <= MAX_APP_SNAPSHOT_BYTES);
		let details = app.message_details.as_ref().unwrap();
		assert!(details.items.iter().any(|m| m.id == "9000"));
		assert!(
			!details
				.items
				.iter()
				.any(|m| matches!(m.id.as_str(), "9001" | "9002"))
		);
		let relationships = app.relationships.as_ref().unwrap();
		assert!(
			relationships.friends_known
				&& relationships.requests_known
				&& relationships.restricted_known
		);
		assert_eq!(relationships.items.len(), 5);
		assert_eq!(relationships.items[0].kind, RelationshipKind::Friend);
		assert_eq!(relationships.items[4].kind, RelationshipKind::Ignored);
		let no_grants = snapshot(
			&state,
			&messaging,
			&manifest(vec![Capability::AppContext]),
			None,
		)
		.unwrap();
		assert!(no_grants.message_details.is_none() && no_grants.relationships.is_none());
		state.freshness = Freshness::Stale;
		assert!(
			snapshot(&state, &messaging, &caps, None)
				.unwrap()
				.message_details
				.is_none()
		);
		state.gateway_connected = false;
		let disconnected = snapshot(&state, &messaging, &caps, None).unwrap();
		assert!(disconnected.message_details.is_none() && disconnected.relationships.is_none());
	}
	#[test]
	fn attachment_urls_require_the_grant_and_a_discord_media_host() {
		let mut message = test_support::message(9000, Id(20));
		message.attachments = vec![model::Attachment {
			id: Id(70),
			filename: "shot.png".into(),
			description: None,
			content_type: Some("image/png".into()),
			size: 123,
			media: model::EmbedMedia {
				url: Some("https://cdn.discordapp.com/attachments/1/2/shot.png?ex=1".into()),
				..Default::default()
			},
			spoiler: false,
			duration_ms: None,
			waveform: vec![],
		}];
		let hidden = message_detail(&message, false);
		assert!(hidden.attachments[0].url.is_none());
		let exposed = message_detail(&message, true);
		assert_eq!(
			exposed.attachments[0].url.as_deref(),
			Some("https://cdn.discordapp.com/attachments/1/2/shot.png?ex=1")
		);
		let snapshot = AppSnapshot {
			message_details: Some(MessageDetailsSnapshot {
				channel_id: "20".into(),
				items: vec![exposed],
				truncated: false,
			}),
			..Default::default()
		};
		assert!(
			snapshot
				.validate(&manifest(vec![Capability::MessageDetails]))
				.is_err()
		);
		assert!(
			snapshot
				.validate(&manifest(vec![
					Capability::MessageDetails,
					Capability::AttachmentUrls
				]))
				.is_ok()
		);
		let mut state = test_support::demo_state();
		state
			.timeline
			.insert(message.clone(), false, false)
			.unwrap();
		let mut other = message.clone();
		other.id = Id(9001);
		state.timeline.insert(other, false, false).unwrap();
		let target = SelectedMessageRef {
			channel_id: "20".into(),
			message_id: "9000".into(),
			author_id: message.author.id.to_string(),
			guild_id: None,
		};
		let caps = manifest(vec![
			Capability::MessageDetails,
			Capability::AttachmentUrls,
			Capability::SelectedMessage,
		]);
		let messaging = ui::MessagingUi::default();
		let details = |target| {
			snapshot_for_action(&state, &messaging, &caps, None, target)
				.unwrap()
				.message_details
				.unwrap()
		};
		assert!(
			details(None)
				.items
				.iter()
				.flat_map(|m| &m.attachments)
				.all(|a| a.url.is_none())
		);
		let chosen = details(Some(&target));
		assert_eq!(chosen.items.len(), 1);
		assert_eq!(chosen.items[0].id, "9000");
		assert!(chosen.items[0].attachments[0].url.is_some());
		let mut foreign = message;
		foreign.attachments[0].media.url = Some("https://example.org/shot.png".into());
		assert!(message_detail(&foreign, true).attachments[0].url.is_none());
	}

	#[test]
	fn extension_app_new_data_requires_grants_and_stays_bounded_and_current() {
		let mut state = test_support::demo_state();
		let messaging = ui::MessagingUi::default();
		let current = state.user.clone().unwrap();
		state.own_profile.data = Some(model::UserProfile {
			user: current.clone(),
			username: current.name.clone(),
			global_name: Some("Synthetic display".into()),
			banner: None,
			accent_color: None,
			bio: "\\".repeat(4096),
			pronouns: "they/them".into(),
			badges: vec![],
			connections: vec![],
			mutual_guilds: vec![],
			mutual_friends: vec![],
			guild: None,
			theme_colors: None,
			clan: None,
			board: None,
			effect_sku: None,
			frame_sku: None,
			effect: None,
			frame: None,
			badge_catalog: None,
			private: false,
			limited: false,
		});
		let guild = state.guilds[0].clone();
		state.guilds.extend((1..=150).map(|id| model::Guild {
			id: Id(10000 + id),
			name: "Synthetic server ".repeat(20),
			..guild.clone()
		}));
		let friends = (1000..1150)
			.map(|id| {
				(
					model::User {
						id: Id(id),
						..current.clone()
					},
					format!("friend{id}"),
				)
			})
			.collect();
		for event in [
			client_core::user_actions::Event::Relationships(Some(
				(1000..1150).map(|id| (Id(id), false)).collect(),
			)),
			client_core::user_actions::Event::Friends(Some(friends)),
		] {
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: client_core::Event::UserAction(event),
			});
		}
		let selected = state.selected.unwrap();
		state
			.channels
			.iter_mut()
			.find(|c| c.id == selected)
			.unwrap()
			.recipients = (1..=50)
			.map(|id| model::User {
				id: Id(20000 + id),
				name: "Synthetic recipient ".repeat(20),
				..current.clone()
			})
			.collect();
		let caps = manifest(vec![
			Capability::AccountProfile,
			Capability::MessageDetails,
			Capability::Relationships,
			Capability::GuildDirectory,
			Capability::ChannelDetails,
			Capability::AppContext,
			Capability::ChannelDirectory,
			Capability::Timeline,
			Capability::Members,
			Capability::Presence,
			Capability::VoiceState,
			Capability::ReadState,
			Capability::LocalSettings,
			Capability::NotificationSettings,
		]);
		let app = snapshot(&state, &messaging, &caps, None).unwrap();
		assert!(app.relationships.as_ref().unwrap().truncated);
		assert!(app.message_details.is_some());

		let account = app.account_profile.as_ref().unwrap();
		assert_eq!(account.user.id, current.id.0.to_string());
		assert_eq!(account.profile.as_ref().unwrap().bio.len(), 2048);
		assert!(app.guilds.as_ref().unwrap().truncated);
		assert!(app.guilds.as_ref().unwrap().items.len() <= MAX_APP_GUILDS);
		let details = app.channel_details.as_ref().unwrap();
		assert!(details.recipients_truncated && details.recipients.len() <= MAX_CHANNEL_RECIPIENTS);
		assert!(app.bytes().unwrap() <= MAX_APP_SNAPSHOT_BYTES);
		let ungranted = snapshot(
			&state,
			&messaging,
			&manifest(vec![Capability::AppContext]),
			None,
		)
		.unwrap();
		assert!(
			ungranted.account_profile.is_none()
				&& ungranted.guilds.is_none()
				&& ungranted.channel_details.is_none()
		);
		state.own_profile.data.as_mut().unwrap().user.id = Id(999);
		assert!(
			snapshot(&state, &messaging, &caps, None)
				.unwrap()
				.account_profile
				.as_ref()
				.unwrap()
				.profile
				.is_none()
		);
		state.freshness = Freshness::Unavailable;
		assert!(
			snapshot(&state, &messaging, &caps, None)
				.unwrap()
				.channel_details
				.is_none()
		);
		state.gateway_connected = false;
		let app = snapshot(&state, &messaging, &caps, None).unwrap();
		assert!(
			app.account_profile.is_none() && app.guilds.is_none() && app.channel_details.is_none()
		);
	}

	#[test]
	fn extension_activity_distinguishes_unloaded_pins_and_live_typing() {
		let mut state = test_support::demo_state();
		state.demo = false;
		state.auth = AuthState::Authenticated;
		state.history_pending = false;
		let channel = state.selected.unwrap();
		let now = std::time::Instant::now();
		let wall = std::time::SystemTime::now();
		state.observe_typing_at(
			client_core::typing::Signal {
				channel,
				user: Id(9876),
				timestamp: wall
					.duration_since(std::time::UNIX_EPOCH)
					.unwrap()
					.as_secs(),
			},
			wall,
			now,
		);
		let activity = conversation_activity(&state).unwrap();
		assert_eq!(activity.typing_user_ids, vec!["9876"]);
		assert!(activity.pinned_message_ids.is_none());
		let before_pins = crate::extension_data_events::DataKey::capture(&state);
		state.search = Some(client_core::search::SearchView {
			pins: true,
			channel,
			guild: None,
			query: String::new(),
			before: None,
			oldest: false,
			offset: 0,
			total: None,
			pin_before: None,
			request: 0,
			loading: false,
			error: None,
			page: Some(model::SearchPage {
				hits: vec![],
				total: 0,
				partial: false,
				pin_cursor: None,
			}),
		});
		assert!(
			crate::extension_data_events::DataKey::capture(&state)
				.changed(&before_pins)
				.kinds(&[Capability::ConversationActivity])
				.any(|kind| kind == AppEventKind::Pins)
		);
		assert_eq!(
			conversation_activity(&state).unwrap().pinned_message_ids,
			Some(vec![])
		);
		state.search.as_mut().unwrap().loading = true;
		assert!(
			conversation_activity(&state)
				.unwrap()
				.pinned_message_ids
				.is_none()
		);
		let inspector = parse_package(include_bytes!(
			"../../../examples/extensions/packages/conversation-inspector.serein-extension"
		))
		.unwrap();
		let app = snapshot(
			&state,
			&ui::MessagingUi::default(),
			&inspector.manifest,
			None,
		)
		.unwrap();
		assert!(
			app.message_content.is_some()
				&& app.forum_data.is_some()
				&& app.conversation_activity.is_some()
		);
		let output = invoke(
			&inspector,
			&Invocation {
				action: "show".into(),
				app: Some(app),
				..Default::default()
			},
		)
		.expect("real loaded state fits Conversation Inspector sandbox");
		assert!(!output.panel.is_empty() && output.effects.is_empty());
		let granted = snapshot(
			&state,
			&ui::MessagingUi::default(),
			&manifest(vec![Capability::ConversationActivity]),
			None,
		)
		.unwrap();
		assert!(granted.conversation_activity.is_some());
		assert!(
			snapshot(
				&state,
				&ui::MessagingUi::default(),
				&manifest(vec![Capability::AppContext]),
				None,
			)
			.unwrap()
			.conversation_activity
			.is_none()
		);
	}

	#[test]
	fn extension_channel_metadata_exposes_only_loaded_topics_and_scoped_parents() {
		use client_core::channel_actions::{Action, Edit, Event, Outcome};
		let mut state = test_support::demo_state();
		let id = state.selected.unwrap();
		let original = state.channel(id).unwrap().clone();
		let guild = original.guild.unwrap();
		let mut category = original.clone();
		category.id = Id(88001);
		category.kind = 4;
		category.name = "Category".into();
		category.parent_id = None;
		state.channels.push(category);
		state.permissions.channels.insert(
			Id(88001),
			model::permissions::Channel {
				id: Id(88001),
				guild,
				overwrites: Some(vec![]),
			},
		);
		state.permissions.guilds.get_mut(&guild).unwrap().owner =
			state.user.as_ref().map(|user| user.id);
		state.permissions.clear_cache();
		let index = state.channel_index(id).unwrap();
		state.channels[index].parent_id = Some(Id(88001));
		let unknown = channel_metadata(&state).unwrap();
		assert!(unknown.topic.is_none() && unknown.thread.is_none());
		assert_eq!(unknown.category.as_ref().unwrap().name, "Category");
		let client_core::Command::ChannelAction { request, .. } =
			state.request_channel_action(id, Action::Load).unwrap()
		else {
			panic!("expected synthetic load command")
		};
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::ChannelAction(Event::Finished {
				guild,
				channel: id,
				request,
				result: Ok(Outcome::Details(Edit {
					name: original.name,
					topic: "\u{e9}".repeat(1200),
					slowmode: 5,
					nsfw: false,
					overwrites: vec![],
					forum: None,
				})),
			}),
		});
		let loaded = channel_metadata(&state).unwrap();
		loaded.validate().unwrap();
		assert_eq!(loaded.topic.as_ref().unwrap().len(), 2048);
		assert!(loaded.topic_truncated);
		assert_eq!(loaded.slowmode_seconds, Some(5));
		let messaging = ui::MessagingUi::default();
		let granted = snapshot(
			&state,
			&messaging,
			&manifest(vec![Capability::ChannelMetadata]),
			None,
		)
		.unwrap();
		assert!(granted.channel_metadata.is_some());
		let inspector = parse_package(include_bytes!(
			"../../../examples/extensions/packages/guild-inspector.serein-extension"
		))
		.unwrap();
		let output = invoke(
			&inspector,
			&Invocation {
				action: "show".into(),
				app: Some(granted),
				..Default::default()
			},
		)
		.expect("loaded channel metadata fits the real Guild Inspector sandbox");
		assert!(!output.panel.is_empty() && output.effects.is_empty());
		let denied = snapshot(
			&state,
			&messaging,
			&manifest(vec![Capability::ChannelDetails]),
			None,
		)
		.unwrap();
		assert!(denied.channel_metadata.is_none());
		state.demo = false;
		state.auth = AuthState::Authenticated;
		let before_reload = crate::extension_data_events::DataKey::capture(&state);
		state.request_channel_action(id, Action::Load).unwrap();
		assert!(channel_metadata(&state).unwrap().topic.is_none());
		assert!(
			crate::extension_data_events::DataKey::capture(&state)
				.changed(&before_reload)
				.kinds(&[Capability::ChannelMetadata])
				.any(|kind| kind == AppEventKind::Channels)
		);
		let mut parent = state.channel(id).unwrap().clone();
		parent.id = Id(88002);
		state.channels.push(parent);
		state.permissions.channels.insert(
			Id(88002),
			model::permissions::Channel {
				id: Id(88002),
				guild,
				overwrites: Some(vec![]),
			},
		);
		state.channels[index].kind = 11;
		state.channels[index].parent_id = Some(Id(88002));
		state.channels[index].message_count = Some(7);
		let thread = channel_metadata(&state).unwrap();
		assert_eq!(thread.category.as_ref().unwrap().id, "88001");
		let thread = thread.thread.unwrap();
		assert_eq!(thread.message_count, Some(7));
		assert!(thread.archived.is_none() && thread.locked.is_none());
		state.channels.last_mut().unwrap().guild = Some(Id(999));
		assert!(channel_metadata(&state).is_none());
	}

	#[test]
	fn extension_app_snapshot_is_granted_current_and_byte_bounded() {
		let mut state = test_support::demo_state();
		let messaging = ui::MessagingUi::default();
		assert!(
			snapshot(
				&state,
				&messaging,
				&manifest(vec![Capability::Storage]),
				None
			)
			.is_none()
		);
		let caps = manifest(vec![
			Capability::AccountProfile,
			Capability::MessageDetails,
			Capability::Relationships,
			Capability::GuildDirectory,
			Capability::ChannelDetails,
			Capability::AppContext,
			Capability::Timeline,
			Capability::ChannelDirectory,
			Capability::Members,
			Capability::Presence,
			Capability::VoiceState,
			Capability::ReadState,
			Capability::LocalSettings,
			Capability::NotificationSettings,
		]);
		let app = snapshot(&state, &messaging, &caps, None).unwrap();
		assert_eq!(
			app.context.as_ref().unwrap().channel.as_ref().unwrap().id,
			"20"
		);
		assert!(app.bytes().unwrap() <= MAX_APP_SNAPSHOT_BYTES);
		assert_eq!(
			app.timeline.as_ref().unwrap().messages.len(),
			PAIRED_MESSAGE_ROWS
		);
		assert_eq!(
			app.message_details.as_ref().unwrap().items.len(),
			PAIRED_MESSAGE_ROWS
		);
		assert!(app.message_details.as_ref().unwrap().truncated);
		assert!(app.timeline.as_ref().unwrap().truncated);
		let toolbox = parse_package(include_bytes!(
			"../../../examples/extensions/packages/app-toolbox.serein-extension"
		))
		.unwrap();
		let output = invoke(
			&toolbox,
			&Invocation {
				action: "show".into(),
				app: Some(app),
				..Default::default()
			},
		)
		.expect("the real demo snapshot must fit App Toolbox's sandbox fuel budget");
		assert!(!output.panel.is_empty() && output.effects.is_empty());
		let app = snapshot(
			&state,
			&messaging,
			&manifest(vec![Capability::LocalSettings]),
			None,
		)
		.unwrap();
		assert!(app.context.is_none() && app.channels.is_none() && app.timeline.is_none());
		assert!(app.settings.is_some());
		let member = model::Member {
			user: state.user.clone().unwrap(),
			roles: Vec::new(),
			nick: None,
			status: Some("online".into()),
			custom_status: None,
			clients: model::ClientPlatforms::default(),
			activities: Vec::new(),
		};
		state.members = Some(model::MemberList {
			guild: Some(Id(10)),
			channel: Id(20),
			request: state.member_request,
			start: 0,
			slots: vec![
				Some(model::MemberSlot::Person(member.clone())),
				Some(model::MemberSlot::Person(member)),
			],
			lazy: false,
			groups: vec![],
			ranges: vec![],
			total: 2,
			freshness: Freshness::Loading,
		});
		let loading = ChangeKey::capture(&state, &messaging);
		state.members.as_mut().unwrap().freshness = Freshness::Fresh;
		assert_eq!(
			ChangeKey::capture(&state, &messaging).changed(&loading),
			Some(AppEventKind::Context)
		);
		let app = snapshot(&state, &messaging, &caps, None).unwrap();
		assert_eq!(app.members.as_ref().unwrap().items.len(), 1);
		assert_eq!(app.presence.as_ref().unwrap().items.len(), 1);
		state.freshness = Freshness::Unavailable;
		let app = snapshot(&state, &messaging, &caps, None).unwrap();
		assert!(app.context.as_ref().unwrap().channel.is_none());
		assert!(app.members.is_none() && app.presence.is_none() && app.timeline.is_none());
		assert!(
			app.channels
				.as_ref()
				.unwrap()
				.items
				.iter()
				.all(|channel| channel.id != "20")
		);
		state.gateway_connected = false;
		let app = snapshot(&state, &messaging, &caps, None).unwrap();
		assert!(!app.context.as_ref().unwrap().connected);
		assert!(
			app.channels.is_none()
				&& app.timeline.is_none()
				&& app.members.is_none()
				&& app.presence.is_none()
		);
		state.demo = false;
		state.auth = AuthState::Unauthenticated;
		assert!(snapshot(&state, &messaging, &caps, None).is_none());
	}
	#[test]
	fn extension_app_timeline_excludes_private_deleted_and_oversized_rows() {
		let mut state = test_support::demo_state();
		state.set_preserve_deleted_messages(true);
		let caps = manifest(vec![Capability::Timeline]);
		for (id, text, ephemeral) in [
			(2001, "private".into(), true),
			(2002, "x".repeat(4097), false),
			(2003, "removed".into(), false),
			(2004, "visible".into(), false),
		] {
			let mut message = test_support::message(id, Id(20));
			message.content = text;
			message.ephemeral = ephemeral;
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: client_core::Event::Message(message),
			});
		}
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::Delete {
				channel: Id(20),
				id: Id(2003),
			},
		});
		let app = snapshot(&state, &ui::MessagingUi::default(), &caps, None).unwrap();
		let timeline = app.timeline.as_ref().unwrap();
		assert!(timeline.messages.iter().any(|m| m.id == "2004"));
		assert!(
			timeline
				.messages
				.iter()
				.all(|m| !["2001", "2002", "2003"].contains(&m.id.as_str()))
		);
		assert!(timeline.truncated);
		state.freshness = Freshness::Unavailable;
		assert!(
			snapshot(&state, &ui::MessagingUi::default(), &caps, None)
				.unwrap()
				.timeline
				.is_none()
		);
	}
	#[test]
	fn extension_app_change_key_is_idle_until_meaningful_change() {
		let mut state = test_support::demo_state();
		let mut messaging = ui::MessagingUi::default();
		let first = ChangeKey::capture(&state, &messaging);
		state.revision += 1;
		assert_eq!(ChangeKey::capture(&state, &messaging).changed(&first), None);
		state.history_pending = !state.history_pending;
		assert_eq!(
			ChangeKey::capture(&state, &messaging).changed(&first),
			Some(AppEventKind::Context)
		);
		state.history_pending = !state.history_pending;
		state.freshness = Freshness::Loading;
		let loading = ChangeKey::capture(&state, &messaging);
		state.freshness = Freshness::Fresh;
		assert_eq!(
			ChangeKey::capture(&state, &messaging).changed(&loading),
			Some(AppEventKind::Context)
		);
		messaging.reading_preferences.zoom_percent = 110;
		assert_eq!(
			ChangeKey::capture(&state, &messaging).changed(&first),
			Some(AppEventKind::Settings)
		);
		state.selected = None;
		assert_eq!(
			ChangeKey::capture(&state, &messaging).changed(&first),
			Some(AppEventKind::Navigation)
		);
		state.gateway_connected = false;
		assert_eq!(
			ChangeKey::capture(&state, &messaging).changed(&first),
			Some(AppEventKind::Connection)
		);
	}
}
