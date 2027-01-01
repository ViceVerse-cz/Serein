use crate::{Command, Envelope, Event, Reply, State, permissions::Event as PermissionEvent};
use model::{
	Channel, ChannelPatch, Freshness, Guild, Id, Message, MessagePatch, Patch, User,
	permissions as p,
};

const BITS: u128 = p::VIEW_CHANNEL
	| p::READ_MESSAGE_HISTORY
	| p::SEND_MESSAGES
	| p::SEND_MESSAGES_IN_THREADS
	| p::ATTACH_FILES
	| p::ADD_REACTIONS
	| p::CONNECT
	| p::SPEAK
	| p::USE_VAD;

#[test]
fn profile_roles_follow_hierarchy_when_the_gateway_list_does_not() {
	let mut state = state();
	let role = |id, position, name: &str| p::Role {
		id: Id(id),
		bits: 0,
		name: name.into(),
		position,
		color: 1,
		secondary_color: None,
		tertiary_color: None,
		hoist: false,
		managed: false,
	};
	// Stored order is neither ascending nor descending position. Reversing it would
	// put "Tied older" ahead of "High".
	for role in [
		role(30, 1, "Low"),
		role(50, 5, "Tied newer"),
		role(20, 9, "High"),
		role(40, 5, "Tied older"),
		role(60, 8, "Unassigned"),
	] {
		permission(
			&mut state,
			PermissionEvent::Role {
				guild: Id(10),
				role,
			},
		);
	}
	permission(
		&mut state,
		PermissionEvent::Member {
			guild: Id(10),
			roles: Patch::Value(vec![Id(10), Id(50), Id(30), Id(20), Id(40)]),
			timeout_until: Patch::Absent,
		},
	);
	let profile = model::GuildProfile {
		guild: Id(10),
		roles: vec![Id(60)],
		nick: None,
		avatar: None,
		banner: None,
		bio: String::new(),
		pronouns: String::new(),
		joined_at: None,
	};
	let names = |state: &State| -> Vec<String> {
		state
			.profile_roles(Id(2), &profile)
			.iter()
			.map(|role| role.name.clone())
			.collect()
	};
	assert_eq!(names(&state), ["High", "Tied older", "Tied newer", "Low"]);
	let promoted = role(30, 12, "Low");
	permission(
		&mut state,
		PermissionEvent::Role {
			guild: Id(10),
			role: promoted,
		},
	);
	assert_eq!(
		names(&state),
		["Low", "High", "Tied older", "Tied newer"],
		"a position update reorders the chips without moving the stored role"
	);
}

#[test]
fn author_gradients_follow_role_hierarchy_and_reject_invalid_stops() {
	let mut state = state();
	let mut role = state.guild_roles(Id(10)).unwrap()[1].clone();
	role.position = 2;
	role.color = 0x112233;
	role.secondary_color = Some(0x445566);
	role.tertiary_color = Some(0x778899);
	let colors = role.colors();
	let role_id = role.id;
	permission(
		&mut state,
		PermissionEvent::Role {
			guild: Id(10),
			role: role.clone(),
		},
	);
	let mut chat = message(100, Id(20));
	chat.author_roles = vec![role_id];
	assert_eq!(state.message_author_colors(&chat), Some(colors));
	assert_eq!(
		state.forum_author_colors(Id(20), chat.author.id, false, &chat.author_roles),
		Some(colors)
	);
	let mut lower = role.clone();
	lower.id = Id(12);
	lower.position = 1;
	lower.secondary_color = None;
	lower.tertiary_color = None;
	permission(
		&mut state,
		PermissionEvent::Role {
			guild: Id(10),
			role: lower,
		},
	);
	chat.author_roles.push(Id(12));
	assert_eq!(state.message_author_colors(&chat), Some(colors));
	assert_eq!(
		state.forum_author_colors(Id(20), chat.author.id, false, &chat.author_roles),
		Some(colors)
	);
	chat.author.webhook = true;
	assert_eq!(state.message_author_colors(&chat), None);
	assert_eq!(
		state.forum_author_colors(Id(20), chat.author.id, true, &chat.author_roles),
		None
	);
	for tertiary in [false, true] {
		let mut invalid = role.clone();
		if tertiary {
			invalid.tertiary_color = Some(0x1000000);
		} else {
			invalid.secondary_color = Some(0x1000000);
		}
		assert!(
			state
				.permissions
				.update(PermissionEvent::Role {
					guild: Id(10),
					role: invalid
				})
				.is_err()
		);
		assert_eq!(
			state
				.guild_roles(Id(10))
				.unwrap()
				.iter()
				.find(|role| role.id == role_id)
				.unwrap()
				.colors(),
			colors
		);
	}
}

fn large_startup() -> crate::Startup {
	let mut startup = crate::Startup {
		premium_type: 0,
		user: user(),
		guilds: vec![],
		channels: vec![],
		permissions: p::Snapshot::default(),
		read_state: crate::read_state::Event::Snapshot {
			entries: None,
			version: None,
			partial: false,
		},
		notifications: None,
		session_dnd: Some(false),
		warnings: Default::default(),
		threads: Vec::new(),
	};
	let mut reads = Vec::new();
	let mut settings = Vec::new();
	for guild in 100..300 {
		let mut permission_guild = snapshot().guilds.remove(0);
		permission_guild.id = Id(guild);
		permission_guild.roles.as_mut().unwrap()[0].id = Id(guild);
		startup.permissions.guilds.push(permission_guild);
		startup.guilds.push(Guild {
			banner: None,
			default_message_notifications: None,
			stickers: None,
			id: Id(guild),
			name: "Synthetic large account".into(),
			icon: None,
			emojis: Some(vec![]),
			premium_tier: None,
			premium_subscription_count: None,
			premium_progress_bar_enabled: None,
		});
		let mut setting = crate::notifications::Setting {
			guild: Some(Id(guild)),
			muted: Some(false),
			level: Some(0),
			..Default::default()
		};
		for index in 0..100 {
			let id = guild * 1000 + index;
			let mut item = channel(id, 0, None);
			item.guild = Some(Id(guild));
			item.name = "Synthetic account channel ".repeat(4);
			item.last_message = Some(Id(id + 1));
			startup.channels.push(item);
			startup.permissions.channels.push(p::Channel {
				id: Id(id),
				guild: Id(guild),
				overwrites: Some(vec![]),
			});
			reads.push((Id(id), Some(Id(id)), 0));
			setting.channels.push((Id(id), Some(false), Some(0)));
		}
		settings.push(setting);
	}
	startup.read_state = crate::read_state::Event::Snapshot {
		entries: Some(reads),
		version: Some(1),
		partial: false,
	};
	startup.notifications = Some(crate::notifications::Event::Settings {
		entries: settings,
		replace: true,
	});
	startup
}

#[test]
fn saved_startup_shows_disconnected_until_the_live_ready_replaces_it() {
	use crate::{auth::AuthState, startup_cache::StartupCache, user_actions::Event as Social};
	let friend = User {
		id: Id(40),
		name: "Synthetic friend".into(),
		..user()
	};
	let second = User {
		id: Id(42),
		..friend.clone()
	};
	let account = || {
		let mut direct = channel(4000, 1, None);
		direct.guild = None;
		direct.recipients = vec![friend.clone()];
		direct.last_message = Some(Id(4002));
		let mut request = direct.clone();
		request.id = Id(4100);
		request.recipients[0].id = Id(41);
		let mut startup = large_startup();
		startup.channels.extend([direct, request]);
		let crate::read_state::Event::Snapshot {
			entries: Some(reads),
			..
		} = &mut startup.read_state
		else {
			unreachable!()
		};
		reads[0].2 = 3;
		reads.push((Id(4000), Some(Id(4001)), 1));
		Event::Startup(Box::new(startup.prepare().unwrap()))
	};
	let presence = |user, status: &str| {
		Event::DirectPresence(vec![crate::presence::Update {
			user: Id(user),
			avatar: Patch::Absent,
			status: Patch::Value(status.into()),
			custom_status: Patch::Absent,
			activities: Patch::Absent,
			clients: Patch::Absent,
		}])
	};
	let status = |state: &State, user| state.presence_for(Id(user)).and_then(|p| p.status.clone());
	let mut live = State::default();
	apply(&mut live, account());
	for change in [
		Social::Relationships(Some(vec![])),
		Social::Friends(Some(vec![
			(friend.clone(), "synthetic_friend".into()),
			(second.clone(), "synthetic_second".into()),
		])),
		Social::MessageRequests(Some(vec![Id(4100)])),
	] {
		apply(&mut live, Event::UserAction(change));
	}
	live.guild_folders = Some(model::guild_folders::Settings {
		folders: vec![model::guild_folders::Folder {
			id: Some(7),
			guild_ids: vec![Id(299), Id(100)],
			..Default::default()
		}],
		version: 1,
	});
	apply(&mut live, presence(40, "idle"));
	apply(&mut live, presence(42, "online"));
	let encoded = serde_json::to_vec(&live.startup_cache().unwrap()).unwrap();
	let decode = || serde_json::from_slice::<StartupCache>(&encoded).unwrap();
	// A copy is only ever shown for the account its saved login names.
	assert!(decode().prepare(Id(77)).is_none());
	// A copy in any other format is ignored, never migrated.
	let mut tampered: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
	tampered["format"] = serde_json::json!(crate::startup_cache::FORMAT + 1);
	let stale: StartupCache = serde_json::from_value(tampered).unwrap();
	assert!(stale.prepare(user().id).is_none());
	// A decoded copy over the byte bound, or with more presences than the item cap,
	// is refused even though its account and format are right.
	let mut oversized: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
	oversized["user"]["name"] = serde_json::json!("x".repeat(crate::startup_cache::MAX_BYTES + 1));
	let oversized: StartupCache = serde_json::from_value(oversized).unwrap();
	assert!(oversized.prepare(user().id).is_none());
	let mut many: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
	let first = many["presences"][0].clone();
	many["presences"] = serde_json::json!(vec![first; crate::presence::MAX_DIRECT_PRESENCES + 1]);
	let many: StartupCache = serde_json::from_value(many).unwrap();
	assert!(many.prepare(user().id).is_none());
	let connecting = || {
		let mut state = State {
			auth: AuthState::Authenticating,
			..State::default()
		};
		state.apply_cached_startup(decode().prepare(user().id).unwrap());
		state
	};
	let mut state = connecting();
	assert_eq!(state.auth, AuthState::Authenticated);
	assert!(state.cached_startup && !state.gateway_connected);
	// While the copy is shown, sends refuse until READY confirms the session; the
	// composer draft itself is kept for the retry after READY.
	let mut stale = connecting();
	stale.select(Id(100_000));
	assert!(stale.can_compose(Id(100_000)));
	assert!(!stale.can_send(Id(100_000)));
	stale.drafts.insert(Id(100_000), "unconfirmed draft".into());
	assert!(stale.prepare_send().is_none());
	assert!(stale.prepare_text_send("explicit").is_none());
	assert_eq!(stale.drafts[&Id(100_000)], "unconfirmed draft");
	assert_eq!((state.guilds.len(), state.channels.len()), (200, 20_002));
	// A same-account READY that lacks the copy's DM channels removes them as well.
	let mut same = connecting();
	apply(
		&mut same,
		Event::Startup(Box::new(large_startup().prepare().unwrap())),
	);
	assert_eq!(same.user.as_ref().map(|shown| shown.id), Some(user().id));
	assert!(same.channel(Id(4000)).is_none() && same.channel(Id(4100)).is_none());
	assert_eq!(same.guilds.len(), 200);
	// Everything the rail, home and DM list show matches the session it was saved from.
	assert_eq!(state.mention_count(Id(100_000)), 3);
	assert_eq!(state.unread_directs(None), live.unread_directs(None));
	assert_eq!(state.unread_directs(None), [Id(4000)]);
	assert!(state.message_request(Id(4100)) && live.message_request(Id(4100)));
	assert_eq!(state.home_request_count(), live.home_request_count());
	assert!(state.friend(Id(40)).is_some());
	assert_eq!(state.guild_folders, live.guild_folders);
	assert!(state.folders_stale, "folders are read again once connected");
	assert_eq!(status(&state, 40).as_deref(), Some("idle"));
	for item in state.channels.iter().step_by(997) {
		assert!(state.can_view(item.id));
		assert_eq!(state.read_marker(item.id), live.read_marker(item.id));
		assert_eq!(state.mention_count(item.id), live.mention_count(item.id));
		assert_eq!(
			state.lights_guild_rail(item, 0),
			live.lights_guild_rail(item, 0)
		);
		if let Some(guild) = item.guild {
			let (saved, current) = (
				state.server_notification_settings(guild),
				live.server_notification_settings(guild),
			);
			assert_eq!((saved.level, saved.muted), (current.level, current.muted));
			assert_eq!(saved.level, Some(0));
		}
	}
	// A copy is never saved again as if READY had confirmed it, nor shown over a session.
	assert!(state.startup_cache().is_none());
	live.apply_cached_startup(decode().prepare(user().id).unwrap());
	assert!(!live.cached_startup && live.gateway_connected);
	// The live READY keeps what it is about to deliver again on screen, so nothing flashes
	// empty: lists until its own events replace them, statuses until confirmed or settled.
	apply(&mut state, account());
	assert!(!state.cached_startup && state.gateway_connected);
	assert!(state.friend(Id(40)).is_some() && state.message_request(Id(4100)));
	assert_eq!(status(&state, 42).as_deref(), Some("online"));
	let friends = vec![(friend.clone(), "synthetic_friend".into())];
	apply(
		&mut state,
		Event::UserAction(Social::Friends(Some(friends))),
	);
	apply(
		&mut state,
		Event::UserAction(Social::MessageRequests(Some(vec![]))),
	);
	assert!(state.friend(Id(42)).is_none() && !state.message_request(Id(4100)));
	apply(&mut state, presence(40, "dnd"));
	assert_eq!(status(&state, 40).as_deref(), Some("dnd"));
	apply(&mut state, Event::PresenceBootstrapped);
	assert_eq!(status(&state, 40).as_deref(), Some("dnd"));
	assert!(state.direct_presences.iter().all(|p| p.user != Id(42)));
	assert!(state.startup_cache().is_some());
	// READY for another account replaces the copy instead of being rejected as a switch.
	let mut state = connecting();
	let mut other = large_startup();
	other.user.id = Id(77);
	apply(
		&mut state,
		Event::Startup(Box::new(other.prepare().unwrap())),
	);
	assert_eq!(state.auth, AuthState::Authenticated);
	assert_eq!(state.user.as_ref().map(|user| user.id), Some(Id(77)));
	assert!(!state.cached_startup);
	// Entities only the copy knew (its DM channels) vanish with that replacement.
	assert!(state.channel(Id(4000)).is_none() && state.channel(Id(4100)).is_none());
}

#[test]
fn the_last_open_conversation_reopens_and_falls_back_when_ready_lost_it() {
	use crate::{auth::AuthState, startup_cache::StartupCache};
	let (guild, open, first) = (Id(150), Id(150_007), Id(150_000));
	type Change<'a> = &'a dyn Fn(&mut crate::Startup);
	let ready = |change: Change| {
		let mut startup = large_startup();
		change(&mut startup);
		Event::Startup(Box::new(startup.prepare().unwrap()))
	};
	let mut live = State::default();
	apply(&mut live, ready(&|_| {}));
	let encoded = serde_json::to_vec(&live.startup_cache().unwrap()).unwrap();
	let restarted = |channel| {
		let mut state = State {
			auth: AuthState::Authenticating,
			..State::default()
		};
		let copy = serde_json::from_slice::<StartupCache>(&encoded).unwrap();
		state.apply_cached_startup(copy.prepare(user().id).unwrap());
		state.seed_last_open(Some((Some(guild), channel)));
		let command = state.reopen_last();
		(state, command)
	};
	let deleted = |startup: &mut crate::Startup| {
		startup.channels.retain(|channel| channel.id != open);
		startup.permissions.channels.retain(|c| c.id != open);
	};
	let hidden = |startup: &mut crate::Startup| {
		let channel = startup
			.permissions
			.channels
			.iter_mut()
			.find(|channel| channel.id == open)
			.unwrap();
		channel.overwrites = Some(vec![p::Overwrite {
			id: guild,
			kind: 0,
			allow: 0,
			deny: p::VIEW_CHANNEL,
		}]);
	};
	let left = |startup: &mut crate::Startup| {
		startup.guilds.retain(|item| item.id != guild);
		startup.channels.retain(|item| item.guild != Some(guild));
		startup.permissions.guilds.retain(|item| item.id != guild);
		startup
			.permissions
			.channels
			.retain(|item| item.guild != guild);
	};
	let cases: [(Change, Option<Id>); 4] = [
		(&|_| {}, Some(open)),
		(&deleted, Some(first)),
		(&hidden, Some(first)),
		(&left, None),
	];
	for (change, expected) in cases {
		let (mut state, command) = restarted(open);
		assert!(matches!(command, Some(Command::History { channel, .. }) if channel == open));
		apply(&mut state, ready(change));
		state.reopen_last();
		assert_eq!((state.selected, state.status), (expected, ""));
	}
	// A conversation newer than the copy waits for READY instead of falling back early.
	let (mut state, command) = restarted(Id(150_500));
	assert!(command.is_none() && state.selected.is_none());
	apply(&mut state, ready(&|_| {}));
	state.reopen_last();
	assert_eq!(state.selected, Some(first));
	// Anywhere the user went meanwhile wins.
	let (mut state, _) = restarted(open);
	state.open_home();
	apply(&mut state, ready(&|_| {}));
	assert!(state.reopen_last().is_none() && state.selected.is_none());
}

#[test]
fn large_startup_retains_permissions_read_state_and_subsequent_channel_threads() {
	{
		let startup = large_startup();
		assert!(startup.bytes() > crate::MAX_EVENT_BYTES);
		let mut state = State::default();
		apply(
			&mut state,
			Event::Startup(Box::new(startup.prepare().unwrap())),
		);
		assert_eq!(state.auth, crate::auth::AuthState::Authenticated);
		assert_eq!((state.guilds.len(), state.channels.len()), (200, 20_000));
		for item in &state.channels {
			assert!(state.can_view(item.id));
			assert_eq!(state.read_marker(item.id), Some(Some(item.id)));
		}
		assert!(state.notification_allowed(Id(299_099)));
		let latest = state
			.channels
			.iter()
			.map(|channel| (channel.id, Patch::Value(Id(channel.id.0 + 2))))
			.collect();
		apply(
			&mut state,
			Event::ReadState(crate::read_state::Event::Latest(latest)),
		);
		assert_eq!(
			state.channel(Id(299_099)).unwrap().last_message,
			Some(Id(299_101))
		);
		let mut new_channel = channel(999_000, 0, None);
		new_channel.guild = Some(Id(299));
		apply(&mut state, Event::ChannelCreated(new_channel));
		permission(
			&mut state,
			PermissionEvent::Channel {
				channel: Id(999_000),
				guild: Some(Id(299)),
				overwrites: Patch::Value(vec![]),
			},
		);
		assert!(state.can_view(Id(999_000)));
		let mut thread = channel(999_001, 11, Some(Id(999_000)));
		thread.guild = Some(Id(299));
		apply(
			&mut state,
			Event::ThreadsSync {
				guild: Id(299),
				parents: Some(vec![Id(999_000)]),
				threads: vec![thread],
				removed: vec![],
			},
		);
		assert_eq!(state.channels.len(), 20_002);
		assert!(state.can_view(Id(999_001)));
		permission(
			&mut state,
			PermissionEvent::Channel {
				channel: Id(999_000),
				guild: Some(Id(299)),
				overwrites: Patch::Value(vec![p::Overwrite {
					id: Id(2),
					kind: 1,
					allow: 0,
					deny: p::VIEW_CHANNEL,
				}]),
			},
		);
		assert!(!state.can_view(Id(999_000)) && !state.can_view(Id(999_001)));
	}
	{
		let mut startup = large_startup();
		startup.read_state = crate::read_state::Event::Snapshot {
			entries: Some(vec![(Id(100_000), None, 0); 2]),
			version: None,
			partial: false,
		};
		startup.notifications = Some(crate::notifications::Event::Settings {
			entries: vec![crate::notifications::Setting::default(); 2],
			replace: true,
		});
		startup.warnings.sessions = true;
		let mut state = State::default();
		apply(
			&mut state,
			Event::Startup(Box::new(startup.prepare().unwrap())),
		);
		assert_eq!(state.auth, crate::auth::AuthState::Authenticated);
		assert!(
			state.startup_warnings.read_state
				&& state.startup_warnings.notifications
				&& state.startup_warnings.sessions
		);
		assert_eq!(state.read_marker(Id(100_000)), None);
		assert!(!state.notification_allowed(Id(100_000)));
		state
			.apply_read_state(crate::read_state::Event::Snapshot {
				entries: Some(vec![(Id(100_000), Some(Id(5)), 0)]),
				version: None,
				partial: true,
			})
			.unwrap();
		assert!(state.startup_warnings.read_state);
		assert_eq!(state.read_marker(Id(100_000)), Some(Some(Id(5))));
		assert_eq!(state.read_marker(Id(100_001)), None);
		let replacement = large_startup();
		state.apply_read_state(replacement.read_state).unwrap();
		state
			.apply_notification_preferences(replacement.notifications.unwrap())
			.unwrap();
		assert!(!state.startup_warnings.read_state && !state.startup_warnings.notifications);
		assert!(!state.notification_allowed(Id(100_000)));
		state
			.apply_notification_preferences(crate::notifications::Event::Presence(Some(false)))
			.unwrap();
		assert!(state.notification_allowed(Id(100_000)));
		apply(
			&mut state,
			Event::StartupWarnings(model::account::Warnings {
				presence: true,
				..Default::default()
			}),
		);
		apply(
			&mut state,
			Event::StartupWarnings(model::account::Warnings {
				emojis: true,
				..Default::default()
			}),
		);
		assert!(state.startup_warnings.presence && state.startup_warnings.emojis);
		apply(&mut state, Event::Resync);
		assert_eq!(state.startup_warnings, Default::default());
		assert!(!state.notification_preferences_known());
		let generation = state.generation;
		state.logout();
		state.apply(Envelope {
			generation,
			event: Event::Startup(Box::new(large_startup().prepare().unwrap())),
		});
		assert!(state.channels.is_empty());
		assert_eq!(state.startup_warnings, Default::default());
	}
	{
		let mut startup = large_startup();
		startup.channels[1].id = startup.channels[0].id;
		assert!(startup.prepare().is_err());
		let mut state = State::default();
		apply(
			&mut state,
			Event::Ready {
				user: user(),
				guilds: vec![],
				channels: Vec::with_capacity(model::account::MAX_BYTES / size_of::<Channel>() + 1),
				permissions: p::Snapshot::default(),
			},
		);
		assert_eq!(state.auth, crate::auth::AuthState::Failed);
		assert!(state.channels.is_empty());
	}
}

fn user() -> User {
	User {
		username: None,
		primary_guild: None,
		cosmetics: None,
		id: Id(2),
		name: "Synthetic member".into(),
		avatar: None,
		webhook: false,
		kind: Default::default(),
		discriminator: 0,
	}
}
fn channel(id: u64, kind: u8, parent: Option<Id>) -> Channel {
	Channel {
		user_limit: None,
		bitrate: None,
		topic: None,
		slowmode: 0,
		id: Id(id),
		guild: Some(Id(10)),
		parent_id: parent,
		kind,
		name: "Synthetic conversation".into(),
		position: 0,
		recipients: vec![],
		last_message: None,
		icon: None,
		member_list_id: None,
		tags: None,
		message_count: None,
		owner: None,
	}
}
fn message(id: u64, channel: Id) -> Message {
	Message {
		poll: None,
		sticker_items: Vec::new(),
		id: Id(id),
		channel,
		kind: 0,
		author: user(),
		content: "Synthetic server content".into(),
		reactions: Some(vec![]),
		edited: false,
		edited_at: None,
		revision: 0,
		nonce: None,
		reply_to: None,
		reply_deleted: false,
		interaction: None,
		forwarded: false,
		forward_origin: None,
		unsupported: false,
		components: vec![],
		application_id: None,
		flags: 0,
		ephemeral: false,
		extra_content: Default::default(),
		embeds: vec![],
		attachments: vec![],
		author_nick: None,
		author_roles: vec![],
		mention_roles: vec![],
		mention_everyone: false,
		suppress_notifications: false,
		mentions: vec![],
		embeds_suppressed: false,
	}
}
fn snapshot() -> p::Snapshot {
	p::Snapshot {
		guilds: vec![p::Guild {
			id: Id(10),
			owner: Some(Id(999)),
			roles: Some(vec![
				p::Role {
					name: String::new(),
					color: 0,
					secondary_color: None,
					tertiary_color: None,
					position: 0,
					hoist: false,
					managed: false,
					id: Id(10),
					bits: BITS,
				},
				p::Role {
					name: String::new(),
					color: 0,
					secondary_color: None,
					tertiary_color: None,
					position: 0,
					hoist: false,
					managed: false,
					id: Id(11),
					bits: 0,
				},
			]),
			member: Some(p::Member {
				roles: vec![],
				timeout_until: None,
			}),
		}],
		channels: vec![
			p::Channel {
				id: Id(20),
				guild: Id(10),
				overwrites: Some(vec![p::Overwrite {
					id: Id(11),
					kind: 0,
					allow: 0,
					deny: p::SEND_MESSAGES,
				}]),
			},
			p::Channel {
				id: Id(21),
				guild: Id(10),
				overwrites: Some(vec![p::Overwrite {
					id: Id(2),
					kind: 1,
					allow: 0,
					deny: p::VIEW_CHANNEL,
				}]),
			},
			p::Channel {
				id: Id(22),
				guild: Id(10),
				overwrites: Some(vec![]),
			},
		],
	}
}
fn apply(state: &mut State, event: Event) {
	state.apply(Envelope {
		generation: state.generation,
		event,
	});
}
fn permission(state: &mut State, event: PermissionEvent) {
	apply(state, Event::Permissions(event));
}
fn deny(state: &mut State, bits: u128) {
	permission(
		state,
		PermissionEvent::Channel {
			channel: Id(20),
			guild: Some(Id(10)),
			overwrites: Patch::Value(vec![p::Overwrite {
				id: Id(2),
				kind: 1,
				allow: 0,
				deny: bits,
			}]),
		},
	);
}
fn history(state: &mut State, channel: Id, request: u64, id: u64) {
	apply(
		state,
		Event::History {
			channel,
			request,
			older: false,
			messages: vec![message(id, channel)],
		},
	);
}
fn state() -> State {
	let mut state = State::default();
	apply(
		&mut state,
		Event::Ready {
			user: user(),
			guilds: vec![Guild {
				banner: None,
				default_message_notifications: None,
				stickers: None,
				id: Id(10),
				name: "Synthetic guild".into(),
				icon: None,
				emojis: None,
				premium_tier: None,
				premium_subscription_count: None,
				premium_progress_bar_enabled: None,
			}],
			channels: vec![
				channel(20, 0, None),
				channel(21, 0, None),
				channel(22, 2, None),
				channel(30, 11, Some(Id(20))),
			],
			permissions: snapshot(),
		},
	);
	let Some(Command::History { request, .. }) = state.select(Id(20)) else {
		panic!("Known non-admin member can open history")
	};
	history(&mut state, Id(20), request, 100);
	assert!(state.can_send(Id(20)) && state.can_read_history(Id(20)));
	state
}

#[test]
fn cross_server_emoji_checks_destination_and_known_source_roles() {
	let mut state = state();
	let mut emoji = model::CustomEmoji {
		id: Id(400),
		name: "party".into(),
		animated: true,
		available: true,
		managed: false,
		roles: Some(vec![]),
	};
	state.guilds.push(Guild {
		banner: None,
		default_message_notifications: None,
		stickers: None,
		id: Id(40),
		name: "Emoji source".into(),
		icon: None,
		premium_tier: None,
		premium_subscription_count: None,
		premium_progress_bar_enabled: None,
		emojis: Some(vec![emoji.clone()]),
	});
	state.channels.push(Channel {
		guild: None,
		..channel(41, 1, None)
	});
	let (source, found) = state.custom_emoji(emoji.id).unwrap();
	assert_eq!(source.id, Id(40));
	assert_eq!(found, &emoji);
	assert!(state.custom_emoji(Id(999)).is_none());
	assert_eq!(
		state.custom_emoji_unavailable_reason(Id(41), Id(40), &emoji),
		None
	);
	assert!(
		state
			.custom_emoji_unavailable_reason(Id(20), Id(40), &emoji)
			.is_some()
	);
	assert!(
		state
			.custom_emoji_unavailable_reason(Id(30), Id(40), &emoji)
			.is_some()
	);
	state.guilds[0].emojis = Some(vec![model::CustomEmoji {
		id: Id(401),
		..emoji.clone()
	}]);
	let (local, local_emoji) = state.custom_emoji(Id(401)).unwrap();
	assert_eq!(
		state.custom_emoji_unavailable_reason(Id(20), local.id, local_emoji),
		None
	);
	// Without Nitro only the conversation's own server's static emoji are native.
	let local = local.id;
	let local_emoji = model::CustomEmoji {
		animated: false,
		..local_emoji.clone()
	};
	let animated = model::CustomEmoji {
		animated: true,
		..local_emoji.clone()
	};
	assert!(!state.custom_emoji_requires_nitro(Id(20), local, &local_emoji));
	assert!(state.custom_emoji_requires_nitro(Id(20), local, &animated));
	assert!(state.custom_emoji_requires_nitro(Id(41), Id(40), &emoji));
	for premium_type in [1, 2, 3] {
		state.premium_type = premium_type;
		assert!(!state.custom_emoji_requires_nitro(Id(20), local, &animated));
		assert!(!state.custom_emoji_requires_nitro(Id(41), Id(40), &emoji));
	}
	state.premium_type = 0;
	permission(
		&mut state,
		PermissionEvent::Channel {
			channel: Id(20),
			guild: Some(Id(10)),
			overwrites: Patch::Value(vec![p::Overwrite {
				id: Id(2),
				kind: 1,
				allow: p::USE_EXTERNAL_EMOJIS,
				deny: 0,
			}]),
		},
	);
	for target in [Id(20), Id(30), Id(41)] {
		assert_eq!(
			state.custom_emoji_unavailable_reason(target, Id(40), &emoji),
			None
		);
	}
	assert!(
		state
			.custom_emoji_unavailable_reason(Id(21), Id(40), &emoji)
			.is_some()
	);
	assert!(
		state
			.custom_emoji_unavailable_reason(Id(999), Id(40), &emoji)
			.is_some()
	);
	assert!(
		state
			.custom_emoji_unavailable_reason(Id(41), Id(999), &emoji)
			.is_some()
	);

	emoji.roles = Some(vec![Id(42)]);
	assert!(
		state
			.custom_emoji_unavailable_reason(Id(41), Id(40), &emoji)
			.is_some()
	);
	permission(
		&mut state,
		PermissionEvent::Guild(p::Guild {
			id: Id(40),
			owner: Some(Id(999)),
			roles: None,
			member: Some(p::Member {
				roles: vec![Id(42)],
				timeout_until: None,
			}),
		}),
	);
	assert_eq!(
		state.custom_emoji_unavailable_reason(Id(41), Id(40), &emoji),
		None
	);
	permission(
		&mut state,
		PermissionEvent::Member {
			guild: Id(40),
			roles: Patch::Value(vec![]),
			timeout_until: Patch::Absent,
		},
	);
	assert!(
		state
			.custom_emoji_unavailable_reason(Id(41), Id(40), &emoji)
			.is_some()
	);
	emoji.roles = Some(vec![Id(40)]);
	assert_eq!(
		state.custom_emoji_unavailable_reason(Id(41), Id(40), &emoji),
		None
	);
	emoji.roles = None;
	assert!(
		state
			.custom_emoji_unavailable_reason(Id(41), Id(40), &emoji)
			.is_some()
	);
	emoji.roles = Some(vec![]);
	emoji.managed = true;
	assert!(
		state
			.custom_emoji_unavailable_reason(Id(41), Id(40), &emoji)
			.is_some()
	);
	emoji.managed = false;
	emoji.available = false;
	assert!(
		state
			.custom_emoji_unavailable_reason(Id(41), Id(40), &emoji)
			.is_some()
	);
}

#[test]
fn new_custom_reactions_require_eligibility_but_existing_and_removal_stay_separate() {
	let mut state = state();
	let emoji = model::ReactionEmoji {
		id: Some(Id(400)),
		name: Some("party".into()),
	};
	assert!(!state.can_react(Id(100), Some(&emoji), true));
	assert!(state.prepare_reaction(Id(100), emoji.clone()).is_none());
	state.guilds.push(Guild {
		banner: None,
		default_message_notifications: None,
		stickers: None,
		id: Id(40),
		name: "Emoji source".into(),
		icon: None,
		premium_tier: None,
		premium_subscription_count: None,
		premium_progress_bar_enabled: None,
		emojis: Some(vec![model::CustomEmoji {
			id: Id(400),
			name: "party".into(),
			animated: false,
			available: true,
			managed: false,
			roles: Some(vec![]),
		}]),
	});
	assert!(!state.can_react(Id(100), Some(&emoji), true));
	permission(
		&mut state,
		PermissionEvent::Channel {
			channel: Id(20),
			guild: Some(Id(10)),
			overwrites: Patch::Value(vec![p::Overwrite {
				id: Id(2),
				kind: 1,
				allow: p::USE_EXTERNAL_EMOJIS,
				deny: 0,
			}]),
		},
	);
	assert!(state.can_react(Id(100), Some(&emoji), true));
	state.guilds.last_mut().unwrap().emojis = None;
	assert!(!state.can_react(Id(100), Some(&emoji), true));
	deny(&mut state, p::ADD_REACTIONS | p::USE_EXTERNAL_EMOJIS);
	state
		.timeline
		.set_reactions(
			Id(100),
			Some(vec![model::Reaction {
				emoji: emoji.clone(),
				count: 1,
				me: false,
				me_burst: false,
			}]),
		)
		.unwrap();
	assert!(state.can_react(Id(100), Some(&emoji), true));
	assert!(state.can_react(Id(100), Some(&emoji), false));
	permission(
		&mut state,
		PermissionEvent::Member {
			guild: Id(10),
			roles: Patch::Absent,
			timeout_until: Patch::Value(State::permission_time() + 60),
		},
	);
	assert!(!state.can_react(Id(100), Some(&emoji), true));
	assert!(state.can_react(Id(100), Some(&emoji), false));
}

#[test]
fn role_rest_catalog_and_self_membership_revoke_selected_history_immediately() {
	use model::{server_admin as admin, server_roles as roles};
	for self_assignment in [false, true] {
		let mut state = state();
		state.auth = crate::auth::AuthState::Authenticated;
		state.gateway_connected = true;
		let mut metadata = snapshot().guilds.remove(0);
		let list = metadata.roles.as_mut().unwrap();
		list[0].name = "@everyone".into();
		list[0].bits = 0;
		list[1].name = "History access".into();
		list[1].bits = BITS;
		list[1].position = 1;
		list.push(p::Role {
			id: Id(13),
			name: "Manager".into(),
			bits: p::MANAGE_ROLES | p::MANAGE_GUILD,
			color: 0,
			secondary_color: None,
			tertiary_color: None,
			position: 3,
			hoist: false,
			managed: false,
		});
		metadata.member.as_mut().unwrap().roles = vec![Id(11), Id(13)];
		permission(&mut state, PermissionEvent::Guild(metadata.clone()));
		assert!(state.can_read_history(Id(20)) && !state.timeline.is_empty());
		state.server_admin.guild = Some(Id(10));
		let mut member = admin::Member {
			user: user(),
			nick: None,
			roles: vec![Id(11), Id(13)],
			joined_at: None,
			join_source: None,
			invite_code: None,
			flags: None,
			unusual_dm_until: None,
			timeout_until: None,
		};
		state.server_admin.members = Some(admin::Members {
			items: vec![member.clone()],
			roles: metadata
				.roles
				.as_ref()
				.unwrap()
				.iter()
				.map(|role| admin::Role {
					role: role.clone(),
					managed: false,
				})
				.collect(),
			total: 1,
			..Default::default()
		});
		let action = if self_assignment {
			admin::Action::SetRole {
				user: Id(2),
				role: Id(11),
				assigned: false,
			}
		} else {
			admin::Action::Roles(roles::Action::Load)
		};
		let Command::ServerAdmin { guild, request, .. } =
			state.request_server_admin(Id(10), action).unwrap()
		else {
			panic!()
		};
		let result = if self_assignment {
			member.roles = vec![Id(13)];
			admin::Result::Member(member)
		} else {
			let items = metadata
				.roles
				.unwrap()
				.into_iter()
				.map(|role| roles::Role {
					id: role.id,
					name: role.name,
					permissions: if role.id == Id(11) { 0 } else { role.bits },
					position: role.position,
					..Default::default()
				})
				.collect();
			admin::Result::Roles(roles::Result::Catalog {
				catalog: roles::Catalog {
					guild,
					items,
					features: vec![],
				},
				selected: None,
			})
		};
		apply(
			&mut state,
			Event::ServerAdmin(crate::server_admin::Event {
				guild,
				request,
				result: Ok(result),
			}),
		);
		assert!(
			!state.can_view(Id(20)),
			"self assignment: {self_assignment}"
		);
		assert!(
			state.timeline.is_empty(),
			"self assignment: {self_assignment}"
		);
		assert_eq!(state.freshness, Freshness::Unavailable);
	}
}

#[test]
fn message_deletion_uses_manage_messages_without_granting_edit_or_requiring_send() {
	{
		let mut state = state();
		let mut other = message(101, Id(20));
		other.author.id = Id(3);
		apply(&mut state, Event::Message(other));
		assert!(state.can_delete(Id(20), Id(100)));
		assert!(!state.can_delete(Id(20), Id(101)));
		let mut role = snapshot().guilds[0].roles.as_ref().unwrap()[1].clone();
		role.bits = p::MANAGE_MESSAGES;
		permission(
			&mut state,
			PermissionEvent::Role {
				guild: Id(10),
				role,
			},
		);
		permission(
			&mut state,
			PermissionEvent::Member {
				guild: Id(10),
				roles: Patch::Value(vec![Id(11)]),
				timeout_until: Patch::Absent,
			},
		);
		// The role's existing channel overwrite denies SEND_MESSAGES only.
		assert!(!state.can_send(Id(20)));
		assert!(!state.can_edit(Id(20), Id(101)));
		assert!(matches!(
			state.prepare_delete(Id(20), Id(101)),
			Some(Command::Delete {
				channel: Id(20),
				message: Id(101)
			})
		));
		assert!(!state.can_delete(Id(21), Id(101)));
		assert!(!state.can_delete(Id(20), Id(999)));
		let user = state.user.take();
		assert!(!state.can_delete(Id(20), Id(101)));
		state.user = user;
		state.gateway_connected = false;
		assert!(!state.can_delete(Id(20), Id(101)));
		state.gateway_connected = true;
		state.auth = crate::auth::AuthState::Expired;
		assert!(!state.can_delete(Id(20), Id(101)));
		state.auth = crate::auth::AuthState::Unauthenticated;
		assert!(!state.can_delete(Id(20), Id(101)));
		state.auth = crate::auth::AuthState::Authenticated;
		deny(&mut state, p::MANAGE_MESSAGES);
		assert!(state.can_delete(Id(20), Id(100)));
		assert!(state.prepare_delete(Id(20), Id(101)).is_none());
		permission(
			&mut state,
			PermissionEvent::Channel {
				channel: Id(20),
				guild: Some(Id(10)),
				overwrites: Patch::Null,
			},
		);
		assert!(!state.can_delete(Id(20), Id(100)));
		state.permissions.replace(snapshot()).unwrap();
		state
			.timeline
			.insert(message(100, Id(20)), false, false)
			.unwrap();
		deny(&mut state, p::VIEW_CHANNEL);
		assert!(!state.can_delete(Id(20), Id(100)));
	}
	{
		let mut state = state();
		let Some(Command::History { request, .. }) = state.select(Id(30)) else {
			panic!()
		};
		history(&mut state, Id(30), request, 100);
		let mut other = message(101, Id(30));
		other.author.id = Id(3);
		apply(&mut state, Event::Message(other));
		permission(
			&mut state,
			PermissionEvent::Channel {
				channel: Id(20),
				guild: Some(Id(10)),
				overwrites: Patch::Value(vec![p::Overwrite {
					id: Id(2),
					kind: 1,
					allow: p::MANAGE_MESSAGES,
					deny: p::SEND_MESSAGES_IN_THREADS,
				}]),
			},
		);
		assert!(state.can_delete(Id(30), Id(101)));
		assert!(!state.can_send(Id(30)));
		permission(
			&mut state,
			PermissionEvent::Member {
				guild: Id(10),
				roles: Patch::Absent,
				timeout_until: Patch::Value(i64::MAX),
			},
		);
		assert!(!state.can_delete(Id(30), Id(101)));
		assert!(state.can_delete(Id(30), Id(100)));
		permission(
			&mut state,
			PermissionEvent::Member {
				guild: Id(10),
				roles: Patch::Absent,
				timeout_until: Patch::Null,
			},
		);
		deny(&mut state, p::MANAGE_MESSAGES);
		assert!(!state.can_delete(Id(30), Id(101)));
		let mut role = snapshot().guilds[0].roles.as_ref().unwrap()[0].clone();
		role.bits = p::ADMINISTRATOR;
		permission(
			&mut state,
			PermissionEvent::Role {
				guild: Id(10),
				role,
			},
		);
		assert!(state.can_delete(Id(30), Id(101)));
		assert!(!state.can_edit(Id(30), Id(101)));
	}
	{
		for kind in [1, 3] {
			let mut state = state();
			let mut private = channel(40, kind, None);
			private.guild = None;
			state.channels.push(private);
			let Some(Command::History { request, .. }) = state.select(Id(40)) else {
				panic!()
			};
			history(&mut state, Id(40), request, 100);
			let mut other = message(101, Id(40));
			other.author.id = Id(3);
			apply(&mut state, Event::Message(other));
			// Generic private-channel permissions are permissive; ownership must still be required.
			assert_eq!(state.permission(Id(40), p::MANAGE_MESSAGES), Some(true));
			assert!(state.can_delete(Id(40), Id(100)));
			assert!(!state.can_delete(Id(40), Id(101)));
			assert!(!state.can_edit(Id(40), Id(101)));
			let mut automod = message(102, Id(40));
			automod.kind = 24;
			state.timeline.insert(automod, false, false).unwrap();
			assert!(!state.can_delete(Id(40), Id(102)));
			state.channels.retain(|channel| channel.id != Id(40));
			assert!(!state.can_delete(Id(40), Id(100)));
		}
	}
	{
		let mut state = state();
		for manage in [false, true] {
			let mut metadata = snapshot();
			if manage {
				metadata.guilds[0].roles.as_mut().unwrap()[0].bits |= p::MANAGE_MESSAGES;
			}
			state.permissions.replace(metadata).unwrap();
			for (kind, allowed) in [
				(0, true),
				(7, true),
				(19, true),
				(46, true),
				(3, false),
				(21, false),
				(13, false),
				(255, false),
				(24, manage),
			] {
				state.timeline.clear();
				let mut message = message(100, Id(20));
				message.kind = kind;
				state.timeline.insert(message, false, false).unwrap();
				assert_eq!(
					state.can_delete(Id(20), Id(100)),
					allowed,
					"kind {kind}, manage {manage}"
				);
			}
		}
	}
}

#[test]
fn revoked_view_cannot_return_through_stale_gateway_content_or_old_history() {
	{
		for resync in [false, true] {
			let mut state = state();
			state.drafts.insert(Id(20), "Keep my draft".into());
			let Command::History { request, .. } = state.history(None) else {
				panic!()
			};
			deny(&mut state, p::VIEW_CHANNEL);
			assert!(state.timeline.is_empty());
			assert!(!state.history_pending);
			apply(
				&mut state,
				if resync {
					Event::Resync
				} else {
					Event::Disconnected
				},
			);
			history(&mut state, Id(20), request, 200);
			apply(&mut state, Event::Message(message(201, Id(20))));
			apply(
				&mut state,
				Event::SendResult {
					nonce: "synthetic late confirmation".into(),
					result: Ok(message(202, Id(20))),
				},
			);
			apply(
				&mut state,
				Event::Patch(MessagePatch {
					poll: model::Patch::Absent,
					sticker_items: model::Patch::Absent,
					components: model::Patch::Absent,
					flags: model::Patch::Absent,
					application_id: model::Patch::Absent,
					extra_content: Default::default(),
					id: Id(203),
					channel: Id(20),
					content: Patch::Value("Late inaccessible edit".into()),
					reactions: Patch::Absent,
					mentions: Patch::Absent,
					edited: Patch::Absent,
					embeds: Patch::Absent,
					embeds_suppressed: Patch::Absent,
					attachments: Patch::Absent,
				}),
			);
			assert!(!state.can_view(Id(20)));
			assert!(
				state.timeline.is_empty(),
				"Stale is not permission to display content"
			);
			assert_eq!(state.drafts[&Id(20)], "Keep my draft");

			permission(&mut state, PermissionEvent::Snapshot(snapshot()));
			apply(&mut state, Event::Resumed);
			let Command::History { request, .. } = state.history(None) else {
				panic!()
			};
			history(&mut state, Id(20), request, 203);
			assert_eq!(
				state.timeline.get(Id(203)).unwrap().content,
				"Synthetic server content"
			);
			assert_eq!(state.freshness, Freshness::Fresh);
		}
	}
	{
		let mut state = state();
		let Command::History { request, .. } = state.history(None) else {
			panic!()
		};
		deny(&mut state, p::READ_MESSAGE_HISTORY);
		assert!(state.can_view(Id(20)) && state.can_send(Id(20)));
		assert!(!state.can_read_history(Id(20)));
		assert!(state.timeline.is_empty());
		assert!(matches!(state.history(None), Command::CancelSearch));
		history(&mut state, Id(20), request, 200);
		assert!(state.timeline.is_empty());
		apply(&mut state, Event::Message(message(201, Id(20))));
		permission(
			&mut state,
			PermissionEvent::Role {
				guild: Id(10),
				role: p::Role {
					name: String::new(),
					color: 0,
					secondary_color: None,
					tertiary_color: None,
					position: 0,
					hoist: false,
					managed: false,
					id: Id(11),
					bits: p::ATTACH_FILES,
				},
			},
		);
		assert!(
			state.timeline.get(Id(201)).is_some(),
			"Unchanged read denial must not erase the live stream"
		);
		state.drafts.insert(Id(20), "New outgoing message".into());
		assert!(matches!(
			state.prepare_send(),
			Some(Command::Send {
				channel: Id(20),
				..
			})
		));
		assert!(!state.history_pending);
	}
}

#[test]
fn repeated_member_sync_keeps_cached_decisions() {
	let mut state = state();
	let member = || PermissionEvent::Member {
		guild: Id(10),
		roles: Patch::Value(vec![Id(11)]),
		timeout_until: Patch::Absent,
	};
	permission(&mut state, member());
	// Channel 21 is not selected, so only this query can populate its decisions.
	state.can_view(Id(21));
	let warm = state.permissions.cached_decisions(Id(21));
	assert!(warm > 0, "Decision queries populate the cache");
	permission(&mut state, member());
	assert_eq!(
		state.permissions.cached_decisions(Id(21)),
		warm,
		"An identical sync must not discard valid decisions"
	);
	permission(
		&mut state,
		PermissionEvent::Member {
			guild: Id(10),
			roles: Patch::Value(vec![]),
			timeout_until: Patch::Absent,
		},
	);
	assert_eq!(
		state.permissions.cached_decisions(Id(21)),
		0,
		"A changed role set invalidates the guild's decisions"
	);
}

#[test]
fn removing_a_channel_keeps_other_channels_cached_decisions() {
	let mut state = state();
	state.can_view(Id(21));
	state.can_view(Id(22));
	let sibling = state.permissions.cached_decisions(Id(21));
	assert!(sibling > 0 && state.permissions.cached_decisions(Id(22)) > 0);
	apply(&mut state, Event::Unavailable(Id(22)));
	assert_eq!(state.permissions.cached_decisions(Id(22)), 0);
	assert_eq!(state.permissions.cached_decisions(Id(21)), sibling);
}

#[test]
fn deleting_an_unassigned_role_prunes_its_overwrites_and_invalidates_cached_decisions() {
	{
		let mut state = state();
		// These queries populate the decision cache before each mutation.
		assert!(state.can_view(Id(20)) && state.can_send(Id(20)));
		permission(
			&mut state,
			PermissionEvent::RoleRemoved {
				guild: Id(10),
				id: Id(11),
			},
		);
		assert!(state.can_view(Id(20)) && state.can_send(Id(20)));
		assert!(state.timeline.get(Id(100)).is_some());
		assert!(
			state.permissions.channels[&Id(20)]
				.overwrites
				.as_ref()
				.unwrap()
				.is_empty()
		);
		permission(
			&mut state,
			PermissionEvent::Role {
				guild: Id(10),
				role: p::Role {
					name: String::new(),
					color: 0,
					secondary_color: None,
					tertiary_color: None,
					position: 0,
					hoist: false,
					managed: false,
					id: Id(10),
					bits: BITS & !p::SEND_MESSAGES,
				},
			},
		);
		assert!(
			!state.can_send(Id(20)),
			"Role changes must not reuse an earlier cached allow"
		);
		assert!(state.can_read_history(Id(20)) && state.timeline.get(Id(100)).is_some());
	}
	{
		for parent in [Id(21), Id(22)] {
			for kind in 0..3 {
				let mut state = state();
				let Some(Command::History { request, .. }) = state.select(Id(30)) else {
					panic!()
				};
				history(&mut state, Id(30), request, 300);
				state.reply = Some(Reply::to(Id(300)));
				state.drafts.insert(Id(30), "Keep thread draft".into());
				let Command::History { request, .. } = state.history(None) else {
					panic!()
				};
				let replacement = channel(30, 11, Some(parent));
				let event = match kind {
					0 => Event::ThreadChanged {
						guild: Id(10),
						patch: ChannelPatch {
							user_limit: Patch::Absent,
							bitrate: Patch::Absent,
							topic: Patch::Absent,
							slowmode: Patch::Absent,
							icon: model::Patch::Absent,
							id: Id(30),
							parent_id: Patch::Value(parent),
							kind: Patch::Absent,
							message_count: Patch::Absent,
							tags: Patch::Absent,
							name: Patch::Absent,
							position: Patch::Absent,
							last_message: Patch::Absent,
							owner: model::Patch::Absent,
						},
					},
					1 => Event::ChannelCreated(replacement),
					_ => Event::ThreadsSync {
						guild: Id(10),
						parents: None,
						threads: vec![replacement],
						removed: vec![],
					},
				};
				apply(&mut state, event);
				assert!(
					!state.can_view(Id(30)),
					"A denied or unsupported parent cannot supply thread access"
				);
				assert!(
					state.timeline.is_empty() && !state.history_pending && state.reply.is_none()
				);
				assert_eq!(state.drafts[&Id(30)], "Keep thread draft");
				history(&mut state, Id(30), request, 301);
				assert!(state.timeline.is_empty());
			}
		}
	}
}

#[test]
fn malformed_snapshots_are_atomic_and_rejected_permission_events_fail_closed() {
	let mut state = state();
	let original = state.permissions.clone();
	let mut oversized = snapshot();
	oversized.guilds[0].roles = Some(
		(1..=513)
			.map(|id| p::Role {
				name: String::new(),
				color: 0,
				secondary_color: None,
				tertiary_color: None,
				position: 0,
				hoist: false,
				managed: false,
				id: Id(id),
				bits: BITS,
			})
			.collect(),
	);
	let mut duplicate = snapshot();
	duplicate.channels.push(duplicate.channels[0].clone());
	for bad in [oversized.clone(), duplicate] {
		assert!(
			state
				.permissions
				.update(PermissionEvent::Snapshot(bad))
				.is_err()
		);
		assert_eq!(state.permissions.guilds, original.guilds);
		assert_eq!(state.permissions.channels, original.channels);
		assert!(state.can_view(Id(20)));
	}
	permission(
		&mut state,
		PermissionEvent::Channel {
			channel: Id(20),
			guild: None,
			overwrites: Patch::Absent,
		},
	);
	assert!(
		state.can_read_history(Id(20)),
		"Absent overwrite metadata preserves known state"
	);
	permission(
		&mut state,
		PermissionEvent::Channel {
			channel: Id(20),
			guild: None,
			overwrites: Patch::Null,
		},
	);
	assert_eq!(state.permission(Id(20), p::VIEW_CHANNEL), None);
	assert!(
		state.timeline.is_empty(),
		"Explicit unknown metadata invalidates a cached allow"
	);
	// An unknown owner may hold the owner bypass, so a role-derived denial is unproven,
	// while a role-derived grant still reports Some(true).
	{
		let mut unknown_owner = snapshot();
		unknown_owner.guilds[0].owner = None;
		permission(&mut state, PermissionEvent::Snapshot(unknown_owner));
		assert_eq!(state.permission(Id(20), p::VIEW_CHANNEL), Some(true));
		assert_eq!(state.permission(Id(21), p::VIEW_CHANNEL), None);
		permission(&mut state, PermissionEvent::Snapshot(snapshot()));
	}
	permission(&mut state, PermissionEvent::Snapshot(snapshot()));
	assert!(state.can_view(Id(20)));
	permission(&mut state, PermissionEvent::Snapshot(oversized));
	assert!(!state.can_view(Id(20)) && !state.can_send(Id(20)));
	apply(&mut state, Event::Message(message(400, Id(20))));
	assert!(
		state.timeline.is_empty(),
		"Rejected reducer updates cannot keep granting old access"
	);
}

#[test]
fn member_requests_survive_guild_hydration_and_follow_current_permissions() {
	{
		let mut state = state();
		state.channels[0].member_list_id = Some("everyone".into());
		let request = |state: &mut State| {
			let Some(Command::Members {
				guild: Some(Id(10)),
				list_id: Some(id),
				request,
				..
			}) = state.request_members()
			else {
				panic!("Known channel permissions must produce a member subscription")
			};
			(id, request)
		};
		let (id, first) = request(&mut state);
		assert_eq!(id, "everyone");
		// Subscribing can hydrate a guild: permission snapshot precedes recreated channels.
		permission(&mut state, PermissionEvent::Snapshot(snapshot()));
		apply(&mut state, Event::ChannelCreated(channel(20, 0, None)));
		assert_eq!(state.members.as_ref().unwrap().request, first);
		let mut loaded = model::MemberList {
			guild: Some(Id(10)),
			channel: Id(20),
			request: first,
			total: 1,
			start: 0,
			slots: vec![Some(model::MemberSlot::Person(model::Member {
				activities: vec![],
				clients: model::ClientPlatforms::default(),
				roles: vec![],
				user: user(),
				nick: None,
				status: None,
				custom_status: None,
			}))],
			lazy: false,
			groups: vec![],
			ranges: vec![],
			freshness: Freshness::Fresh,
		};
		apply(&mut state, Event::Members(loaded.clone()));
		assert_eq!(state.members.as_ref().unwrap().freshness, Freshness::Fresh);
		let (id, reloaded) = request(&mut state);
		assert_eq!(
			id, "everyone",
			"Reload after GUILD_CREATE must retain a usable identity"
		);
		loaded.request = reloaded;
		apply(&mut state, Event::Members(loaded.clone()));

		// Changing another role's VIEW overwrite changes the list, but not our access.
		permission(
			&mut state,
			PermissionEvent::Channel {
				channel: Id(20),
				guild: Some(Id(10)),
				overwrites: Patch::Value(vec![p::Overwrite {
					id: Id(11),
					kind: 0,
					allow: 0,
					deny: p::VIEW_CHANNEL,
				}]),
			},
		);
		assert!(state.can_view(Id(20)) && state.members.is_none());
		apply(&mut state, Event::Members(loaded));
		assert!(
			state.members.is_none(),
			"Late old-list rows must not return"
		);
		assert_ne!(request(&mut state).0, "everyone");
		permission(
			&mut state,
			PermissionEvent::Channel {
				channel: Id(20),
				guild: Some(Id(10)),
				overwrites: Patch::Null,
			},
		);
		assert!(state.members.is_none());
		// Owner access doesn't make missing list metadata known.
		permission(
			&mut state,
			PermissionEvent::Owner {
				guild: Id(10),
				owner: Patch::Value(Id(2)),
			},
		);
		assert!(matches!(
			state.request_members(),
			Some(Command::Members {
				guild: None,
				list_id: None,
				..
			})
		));
		assert_eq!(
			state.members.as_ref().unwrap().freshness,
			Freshness::Unavailable
		);
		permission(&mut state, PermissionEvent::Snapshot(snapshot()));
		assert!(
			state.members.is_none(),
			"Hydration must wake an unavailable open pane"
		);
		state.history(None);
		let current = state.request;
		history(&mut state, Id(20), current, 100);
		assert_eq!(request(&mut state).0, "everyone");
		assert!(
			state
				.member_list_id(&channel(30, 11, Some(Id(20))))
				.is_none()
		);
	}
	{
		let mut state = state();
		let mut member = model::Member {
			activities: vec![],
			clients: model::ClientPlatforms::default(),
			roles: vec![Id(13), Id(12), Id(11), Id(10)],
			user: user(),
			nick: None,
			status: Some("online".into()),
			custom_status: None,
		};
		let role = |id, position, color, hoist| p::Role {
			id: Id(id),
			bits: 0,
			name: format!("Role {id}"),
			position,
			color,
			secondary_color: None,
			tertiary_color: None,
			hoist,
			managed: false,
		};
		for role in [
			role(11, 2, 0x112233, true),
			role(12, 2, 0x445566, true),
			role(13, 3, 0, false),
		] {
			permission(
				&mut state,
				PermissionEvent::Role {
					guild: Id(10),
					role,
				},
			);
		}
		let resolved = |state: &State, member: &model::Member| {
			let (group, color) = state.member_roles(Id(10), member);
			(group.map(|role| role.id), color.map(|role| role.color))
		};
		assert_eq!(resolved(&state, &member), (Some(Id(11)), Some(0x112233)));
		let mut chat = message(100, Id(20));
		chat.author_roles = member.roles.clone();
		assert_eq!(state.message_author_color(&chat), Some(0x112233));
		chat.author.webhook = true;
		assert_eq!(state.message_author_color(&chat), None);
		chat.author.webhook = false;
		state.members = Some(crate::MemberList {
			guild: Some(Id(10)),
			channel: Id(20),
			request: 1,
			total: 1,
			start: 0,
			slots: vec![Some(model::MemberSlot::Person(model::Member {
				roles: vec![],
				..member.clone()
			}))],
			lazy: false,
			groups: vec![],
			ranges: vec![],
			freshness: Freshness::Fresh,
		});
		assert_eq!(
			state.message_author_color(&chat),
			Some(0x112233),
			"empty live membership keeps the message snapshot"
		);
		state.members = Some(crate::MemberList {
			guild: Some(Id(10)),
			channel: Id(20),
			request: 1,
			total: 1,
			start: 0,
			slots: vec![Some(model::MemberSlot::Person(model::Member {
				roles: vec![Id(12)],
				..member.clone()
			}))],
			lazy: false,
			groups: vec![],
			ranges: vec![],
			freshness: Freshness::Fresh,
		});
		assert_eq!(
			state.message_author_color(&chat),
			Some(0x445566),
			"populated live membership refreshes the name color"
		);
		state.members = None;

		permission(
			&mut state,
			PermissionEvent::Role {
				guild: Id(10),
				role: role(12, 4, 0x778899, false),
			},
		);
		assert_eq!(resolved(&state, &member), (Some(Id(11)), Some(0x778899)));
		assert_eq!(state.message_author_color(&chat), Some(0x778899));
		permission(
			&mut state,
			PermissionEvent::RoleRemoved {
				guild: Id(10),
				id: Id(11),
			},
		);
		assert_eq!(resolved(&state, &member), (None, Some(0x778899)));
		member.roles = vec![Id(13), Id(999)];
		assert_eq!(resolved(&state, &member), (None, None));
		assert!(state.member_roles(Id(99), &member).0.is_none());
		// The default role never gives an individual a group or color, even if malformed.
		let mut everyone = role(10, 999, 0xff_ffff, true);
		everyone.bits = BITS;
		permission(
			&mut state,
			PermissionEvent::Role {
				guild: Id(10),
				role: everyone,
			},
		);
		member.roles = vec![Id(10)];
		assert_eq!(resolved(&state, &member), (None, None));
		let before = state.permissions.bytes();
		let mut named = role(14, 0, 0, false);
		named.name.reserve(512);
		let event = PermissionEvent::Role {
			guild: Id(10),
			role: named,
		};
		assert!(event.bytes() >= size_of::<PermissionEvent>() + 512);
		permission(&mut state, event);
		assert!(state.permissions.bytes() >= before + 512);
	}
}

#[test]
fn history_freshness_does_not_disable_authorized_sending() {
	let mut state = state();
	let _ = state.history(Some(Id(100)));
	assert_eq!(state.freshness, Freshness::Loading);
	assert!(state.can_send(Id(20)) && state.can_attach(Id(20)));
	state.gateway_connected = false;
	assert!(state.can_send(Id(20)) && !state.can_attach(Id(20)));
	state.gateway_connected = true;
	state.freshness = Freshness::Stale;
	assert!(state.can_send(Id(20)));
	state.freshness = Freshness::Loading;
	state.permissions.guilds.clear();
	assert!(!state.can_send(Id(20)) && !state.can_attach(Id(20)));
}

#[test]
fn optimistic_edits_and_pins_roll_back_without_overwriting_newer_content() {
	let mut state = state();
	let original = state.timeline.get(Id(100)).unwrap().content.clone();
	let Some(edit @ Command::Edit { .. }) =
		state.prepare_edit(Id(20), Id(100), "Local edit".into())
	else {
		panic!()
	};
	assert_eq!(state.timeline.get(Id(100)).unwrap().content, "Local edit");
	// A full write queue turns the edit away: it rolls back without ending the session (#1297).
	let auth = state.auth;
	apply(&mut state, Event::Rejected(Box::new(edit)));
	assert_eq!(state.auth, auth);
	assert!(state.gateway_connected);
	assert_eq!(state.timeline.get(Id(100)).unwrap().content, original);
	assert_eq!(
		state.message_actions.failed_edits.pop().unwrap().2,
		"Local edit"
	);
	let Some(Command::Edit { request, .. }) =
		state.prepare_edit(Id(20), Id(100), "Second edit".into())
	else {
		panic!()
	};
	let mut newer = state.timeline.get(Id(100)).unwrap().clone();
	newer.content = "Newer server edit".into();
	newer.edited_at = Some(2);
	newer.edited = true;
	apply(&mut state, Event::Message(newer));
	state.apply_edit_result(
		Id(20),
		Id(100),
		request,
		Err(crate::auth::Failure::Forbidden),
	);
	assert_eq!(
		state.timeline.get(Id(100)).unwrap().content,
		"Newer server edit"
	);
	let request = state.optimistic_pin(Id(20), Id(100), true).unwrap();
	assert!(state.is_pinned(Id(20), Id(100)));
	state.apply_pin_result(
		Id(20),
		Id(100),
		true,
		request,
		Err(crate::auth::Failure::Forbidden),
	);
	assert!(!state.is_pinned(Id(20), Id(100)));
	let Some(Command::Edit { request: old, .. }) =
		state.prepare_edit(Id(20), Id(100), "Interrupted edit".into())
	else {
		panic!()
	};
	apply(&mut state, Event::Disconnected);
	assert_eq!(
		state.timeline.get(Id(100)).unwrap().content,
		"Newer server edit"
	);
	assert_eq!(
		state.message_actions.failed_edits.pop().unwrap().2,
		"Interrupted edit"
	);
	state.gateway_connected = true;
	state.freshness = Freshness::Fresh;
	let Some(Command::Edit { request: new, .. }) =
		state.prepare_edit(Id(20), Id(100), "Retry".into())
	else {
		panic!()
	};
	assert_ne!(old, new);
	state.apply_edit_result(Id(20), Id(100), old, Err(crate::auth::Failure::Forbidden));
	assert!(state.message_actions.edit_pending(Id(20), Id(100)));
	assert_eq!(state.timeline.get(Id(100)).unwrap().content, "Retry");
	state.apply_edit_result(Id(20), Id(100), new, Err(crate::auth::Failure::Forbidden));
	assert_eq!(
		state.timeline.get(Id(100)).unwrap().content,
		"Newer server edit"
	);
	// A rewritten submission reopens with the raw editor text, not the payload.
	assert_eq!(state.message_actions.failed_edits.pop().unwrap().2, "Retry");
	let Some(Command::Edit { request, .. }) = state.prepare_edit(Id(20), Id(100), "cat!".into())
	else {
		panic!()
	};
	state
		.message_actions
		.remember_edit_draft(Id(20), Id(100), "cat".into());
	state.apply_edit_result(
		Id(20),
		Id(100),
		request,
		Err(crate::auth::Failure::Forbidden),
	);
	assert_eq!(
		state.timeline.get(Id(100)).unwrap().content,
		"Newer server edit"
	);
	assert_eq!(state.message_actions.failed_edits.pop().unwrap().2, "cat");
	// Empty edits are refused without attachments, allowed with them.
	assert!(state.prepare_edit(Id(20), Id(100), String::new()).is_none());
	let mut attached = state.timeline.get(Id(100)).unwrap().clone();
	attached.attachments = vec![model::Attachment {
		id: Id(900),
		filename: "notes.txt".into(),
		description: None,
		content_type: Some("text/plain".into()),
		size: 1,
		media: Default::default(),
		spoiler: false,
		duration_ms: None,
		waveform: Vec::new(),
	}];
	state.timeline.insert(attached, false, false).unwrap();
	let Some(Command::Edit { request, .. }) = state.prepare_edit(Id(20), Id(100), String::new())
	else {
		panic!()
	};
	assert_eq!(state.timeline.get(Id(100)).unwrap().content, "");
	state.apply_edit_result(
		Id(20),
		Id(100),
		request,
		Err(crate::auth::Failure::Forbidden),
	);
	assert_eq!(state.message_actions.failed_edits.pop().unwrap().2, "");
	let old = state.optimistic_pin(Id(20), Id(100), true).unwrap();
	state.cancel_message_actions();
	let new = state.optimistic_pin(Id(20), Id(100), true).unwrap();
	state.apply_pin_result(
		Id(20),
		Id(100),
		true,
		old,
		Err(crate::auth::Failure::Forbidden),
	);
	assert!(state.is_pinned(Id(20), Id(100)));
	assert!(state.message_actions.pin_pending(Id(20), Id(100)));
	state.apply_pin_result(
		Id(20),
		Id(100),
		true,
		new,
		Err(crate::auth::Failure::Forbidden),
	);
	assert!(!state.is_pinned(Id(20), Id(100)));
}

#[test]
fn clear_embeds_are_optimistic_and_roll_back_without_a_failed_edit() {
	let mut state = state();
	let embed = model::Embed {
		title: Some("A link".into()),
		..Default::default()
	};
	let mut own = state.timeline.get(Id(100)).unwrap().clone();
	own.embeds = vec![embed.clone()];
	own.flags = model::HAS_THREAD;
	apply(&mut state, Event::Message(own));
	assert!(state.can_clear_embeds(Id(20), Id(100)));
	let Some(Command::ClearEmbeds { request, flags, .. }) =
		state.prepare_clear_embeds(Id(20), Id(100))
	else {
		panic!()
	};
	// Previously set bits are echoed alongside SUPPRESS_EMBEDS.
	assert_eq!(flags, model::HAS_THREAD | (1 << 2));
	{
		let message = state.timeline.get(Id(100)).unwrap();
		assert!(message.embeds.is_empty() && message.embeds_suppressed);
	}
	assert!(state.prepare_clear_embeds(Id(20), Id(100)).is_none());
	state.apply_edit_result(
		Id(20),
		Id(100),
		request,
		Err(crate::auth::Failure::Forbidden),
	);
	{
		let message = state.timeline.get(Id(100)).unwrap();
		assert_eq!(message.embeds.len(), 1);
		assert!(!message.embeds_suppressed);
	}
	assert!(state.message_actions.failed_edits.is_empty());
	assert!(!state.message_actions.edit_pending(Id(20), Id(100)));
	let Some(Command::ClearEmbeds { request, .. }) = state.prepare_clear_embeds(Id(20), Id(100))
	else {
		panic!()
	};
	let mut updated = state.timeline.get(Id(100)).unwrap().clone();
	updated.embeds = vec![];
	updated.embeds_suppressed = true;
	updated.edited_at = Some(2);
	updated.edited = true;
	state.apply_edit_result(Id(20), Id(100), request, Ok(updated));
	{
		let message = state.timeline.get(Id(100)).unwrap();
		assert!(message.embeds.is_empty() && message.embeds_suppressed);
	}
	assert!(state.message_actions.failed_edits.is_empty());
	assert!(!state.message_actions.edit_pending(Id(20), Id(100)));
	let mut other = message(101, Id(20));
	other.author.id = Id(3);
	other.embeds = vec![embed.clone()];
	apply(&mut state, Event::Message(other));
	assert!(!state.can_clear_embeds(Id(20), Id(101)));
	apply(&mut state, Event::Message(message(102, Id(20))));
	assert!(!state.can_clear_embeds(Id(20), Id(102)));
	let mut suppressed = message(103, Id(20));
	suppressed.embeds = vec![embed.clone()];
	suppressed.embeds_suppressed = true;
	apply(&mut state, Event::Message(suppressed));
	assert!(!state.can_clear_embeds(Id(20), Id(103)));
	let mut components_v2 = message(104, Id(20));
	components_v2.embeds = vec![embed];
	components_v2.flags |= 1 << 15;
	apply(&mut state, Event::Message(components_v2));
	assert!(!state.can_clear_embeds(Id(20), Id(104)));
}

#[test]
fn clear_embeds_seen_via_gateway_survives_a_late_error() {
	let mut state = state();
	let embed = model::Embed {
		title: Some("A link".into()),
		..Default::default()
	};
	let mut own = state.timeline.get(Id(100)).unwrap().clone();
	own.embeds = vec![embed.clone()];
	apply(&mut state, Event::Message(own));
	let Some(Command::ClearEmbeds { request, .. }) = state.prepare_clear_embeds(Id(20), Id(100))
	else {
		panic!()
	};
	// The gateway update lands before the REST result reports an ambiguous
	// failure: the clear is server-observed, so the late error must not
	// resurrect the embeds.
	let mut updated = state.timeline.get(Id(100)).unwrap().clone();
	updated.embeds = vec![];
	updated.embeds_suppressed = true;
	updated.edited = true;
	updated.edited_at = Some(2);
	apply(&mut state, Event::Message(updated));
	state.apply_edit_result(
		Id(20),
		Id(100),
		request,
		Err(crate::auth::Failure::Ambiguous),
	);
	{
		let message = state.timeline.get(Id(100)).unwrap();
		assert!(message.embeds.is_empty() && message.embeds_suppressed);
	}
	assert_eq!(
		state.status,
		"Embed removal could not be confirmed; reload this conversation"
	);
	assert!(state.message_actions.failed_edits.is_empty());
	assert!(!state.message_actions.edit_pending(Id(20), Id(100)));
	// The same holds when the gateway update arrives as a patch.
	let mut restored = state.timeline.get(Id(100)).unwrap().clone();
	restored.embeds = vec![embed];
	restored.embeds_suppressed = false;
	apply(&mut state, Event::Message(restored));
	let Some(Command::ClearEmbeds { request, .. }) = state.prepare_clear_embeds(Id(20), Id(100))
	else {
		panic!()
	};
	apply(
		&mut state,
		Event::Patch(crate::message_actions::embeds_patch(
			Id(20),
			Id(100),
			vec![],
			true,
		)),
	);
	state.apply_edit_result(
		Id(20),
		Id(100),
		request,
		Err(crate::auth::Failure::Ambiguous),
	);
	{
		let message = state.timeline.get(Id(100)).unwrap();
		assert!(message.embeds.is_empty() && message.embeds_suppressed);
	}
}

#[test]
fn clear_embeds_failure_without_rollback_does_not_claim_restoration() {
	let mut state = state();
	let embed = model::Embed {
		title: Some("A link".into()),
		..Default::default()
	};
	let mut own = state.timeline.get(Id(100)).unwrap().clone();
	own.embeds = vec![embed];
	apply(&mut state, Event::Message(own));
	let Some(Command::ClearEmbeds { request, .. }) = state.prepare_clear_embeds(Id(20), Id(100))
	else {
		panic!()
	};
	// Navigating away before the result lands skips the selected-channel
	// rollback, so the status must not claim the embeds were restored.
	state.select(Id(30));
	state.apply_edit_result(
		Id(20),
		Id(100),
		request,
		Err(crate::auth::Failure::Forbidden),
	);
	assert_eq!(
		state.status,
		"Could not remove embeds; reload this conversation"
	);
}

#[test]
fn thread_members_load_without_parent_list_and_reject_retired_replies() {
	let mut state = state();
	state.select(Id(30));
	let request = state.request;
	history(&mut state, Id(30), request, 101);
	let Some(Command::Members {
		thread: true,
		guild: Some(Id(10)),
		channel: Some(Id(30)),
		list_id: None,
		request,
		..
	}) = state.request_members()
	else {
		panic!("Threads must request their own participants");
	};
	assert_eq!(
		state.members.as_ref().unwrap().freshness,
		Freshness::Loading
	);
	let mut reply = state.members.clone().unwrap();
	reply.freshness = Freshness::Fresh;
	apply(&mut state, Event::Members(reply.clone()));
	assert_eq!(state.members.as_ref().unwrap().freshness, Freshness::Fresh);
	// Reload retires both successful and failed replies from the previous read.
	state.request_members();
	assert_ne!(state.members.as_ref().unwrap().request, request);
	for freshness in [Freshness::Fresh, Freshness::Unavailable] {
		reply.freshness = freshness;
		apply(&mut state, Event::Members(reply.clone()));
		assert_eq!(
			state.members.as_ref().unwrap().freshness,
			Freshness::Loading
		);
	}
	reply.request = state.members.as_ref().unwrap().request;
	apply(&mut state, Event::Members(reply.clone()));
	assert_eq!(
		state.members.as_ref().unwrap().freshness,
		Freshness::Unavailable
	);
	state.request_members();
	reply = state.members.clone().unwrap();
	reply.freshness = Freshness::Fresh;
	state.close_members();
	apply(&mut state, Event::Members(reply.clone()));
	assert!(state.members.is_none());
	state.request_members();
	deny(&mut state, p::VIEW_CHANNEL);
	assert!(!state.can_view(Id(30)));
	apply(&mut state, Event::Members(reply));
	assert!(
		state
			.members
			.as_ref()
			.is_none_or(|list| list.freshness != Freshness::Fresh)
	);
	assert!(state.request_members().is_none());
}

#[test]
fn server_verification_level_holds_the_composer_only_on_known_requirements() {
	use crate::onboarding::{ComposeBlock, Event as Onboarding};
	use model::onboarding::{AccountGate, BYPASSES_VERIFICATION, GuildGate, MemberGate};
	let mut state = state();
	let now = State::permission_time();
	let gate = |level, joined_at, flags| {
		Event::Onboarding(Onboarding::Gates {
			snapshot: false,
			gates: vec![GuildGate {
				guild: Id(10),
				features: None,
				look: None,
				level: Some(level),
				member: Some(MemberGate {
					pending: false,
					flags,
					joined_at,
				}),
			}],
		})
	};
	assert!(state.can_compose(Id(22)));
	apply(&mut state, gate(3, None, 0));
	assert!(
		state.can_compose(Id(22)),
		"an unknown join time never blocks"
	);
	apply(&mut state, gate(3, Some(now - 60), 0));
	// A later member update without a join time keeps the known one.
	apply(&mut state, gate(3, None, 0));
	assert!(!state.can_compose(Id(22)));
	assert_eq!(
		state.compose_block(Id(22)),
		Some(ComposeBlock::MemberAge { until: now + 540 })
	);
	apply(
		&mut state,
		Event::Onboarding(Onboarding::Account(AccountGate {
			email_verified: Some(false),
			phone: Some(true),
		})),
	);
	assert_eq!(state.compose_block(Id(22)), Some(ComposeBlock::Email));
	// The highest level asks for a phone instead of an email.
	apply(&mut state, gate(4, None, 0));
	assert!(matches!(
		state.compose_block(Id(22)),
		Some(ComposeBlock::MemberAge { .. })
	));
	apply(&mut state, gate(2, None, 0));
	assert_eq!(state.compose_block(Id(22)), Some(ComposeBlock::Email));
	// So does the documented bypass flag, without any role.
	apply(&mut state, gate(2, None, BYPASSES_VERIFICATION));
	assert_eq!(state.compose_block(Id(22)), None);
	assert!(state.can_compose(Id(22)));
	apply(&mut state, gate(2, None, 0));
	assert_eq!(state.compose_block(Id(22)), Some(ComposeBlock::Email));
	// Any role bypasses the verification level.
	permission(
		&mut state,
		PermissionEvent::Member {
			guild: Id(10),
			roles: Patch::Value(vec![Id(11)]),
			timeout_until: Patch::Absent,
		},
	);
	assert_eq!(state.compose_block(Id(22)), None);
	assert!(state.can_compose(Id(22)));
	permission(
		&mut state,
		PermissionEvent::Member {
			guild: Id(10),
			roles: Patch::Absent,
			timeout_until: Patch::Value(now + 60),
		},
	);
	assert!(!state.can_compose(Id(22)));
	assert_eq!(
		state.compose_block(Id(22)),
		Some(ComposeBlock::Timeout { until: now + 60 })
	);
}
