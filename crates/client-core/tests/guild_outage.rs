use client_core::{
	Command, Envelope, Event, State, auth::AuthState, onboarding, permissions, server_guide,
};
use model::{
	Guild, Id, InvitePreview, JoinedTarget,
	onboarding::{COMPLETED_ONBOARDING, Features, GuildGate, MemberGate},
	server_guide::{Guide, Task, TaskKind},
};

const GUILD: Id = Id(100);
fn apply(state: &mut State, event: Event) {
	state.apply(Envelope {
		generation: state.generation,
		event,
	});
}
fn guild() -> Guild {
	Guild {
		id: GUILD,
		name: "Synthetic".into(),
		icon: None,
		banner: None,
		default_message_notifications: None,
		stickers: None,
		emojis: None,
		premium_tier: None,
		premium_subscription_count: None,
		premium_progress_bar_enabled: None,
	}
}
fn authenticate(state: &mut State) {
	state.auth = AuthState::Authenticated;
	state.gateway_connected = true;
}
fn state() -> State {
	let mut state = State::default();
	authenticate(&mut state);
	state.guilds.push(guild());
	state.user = Some(model::User {
		kind: Default::default(),
		webhook: false,
		id: Id(55),
		name: "Synthetic".into(),
		username: None,
		avatar: None,
		discriminator: 0,
		primary_guild: None,
		cosmetics: None,
	});
	state.channels = [1, 2]
		.map(|id| model::Channel {
			icon: None,
			last_message: None,
			id: Id(id),
			guild: Some(GUILD),
			parent_id: None,
			position: 0,
			name: "Synthetic".into(),
			kind: 0,
			recipients: Vec::new(),
			owner: None,
			member_list_id: None,
			message_count: None,
			user_limit: None,
			bitrate: None,
			topic: None,
			slowmode: 0,
			tags: None,
		})
		.to_vec();
	state.invalidate_navigation();
	permissions(&mut state, true);
	state
}
fn permissions(state: &mut State, allowed: bool) {
	use model::permissions as p;
	apply(
		state,
		Event::Permissions(permissions::Event::Snapshot(p::Snapshot {
			guilds: vec![p::Guild {
				id: GUILD,
				owner: Some(Id(99)),
				roles: Some(vec![p::Role {
					id: GUILD,
					bits: if allowed { p::VIEW_CHANNEL } else { 0 },
					name: "everyone".into(),
					color: 0,
					secondary_color: None,
					tertiary_color: None,
					position: 0,
					hoist: false,
					managed: false,
				}]),
				member: Some(p::Member {
					roles: Vec::new(),
					timeout_until: None,
				}),
			}],
			channels: [1, 2]
				.map(|id| p::Channel {
					id: Id(id),
					guild: GUILD,
					overwrites: Some(Vec::new()),
				})
				.to_vec(),
		})),
	);
}
fn gate(state: &mut State, pending: bool) {
	apply(
		state,
		Event::Onboarding(onboarding::Event::Gates {
			snapshot: false,
			gates: vec![GuildGate {
				guild: GUILD,
				features: Some(Features {
					community: true,
					onboarding: true,
					guide: true,
					verification: pending,
					..Default::default()
				}),
				member: Some(MemberGate {
					pending,
					flags: if pending { 0 } else { COMPLETED_ONBOARDING },
					joined_at: Some(
						std::time::SystemTime::now()
							.duration_since(std::time::UNIX_EPOCH)
							.unwrap()
							.as_secs() as i64
							- 60,
					),
				}),
				level: None,
				look: None,
			}],
		}),
	);
}
fn guide() -> Guide {
	Guide {
		tasks: [1, 2]
			.map(|id| Task {
				channel: Id(id),
				kind: TaskKind::View,
				title: "View".into(),
				emoji: None,
				icon: None,
			})
			.to_vec(),
		..Default::default()
	}
}
fn poll(
	state: &mut State,
	page: Option<server_guide::Page>,
) -> Option<(u64, server_guide::Action)> {
	match state.poll_server_guide(Some(GUILD), page)? {
		Command::Onboarding {
			request,
			action: onboarding::Action::Guide(action),
			..
		} => Some((request, action)),
		_ => panic!("unexpected guide command"),
	}
}
fn respond(state: &mut State, request: u64, outcome: server_guide::Outcome) {
	apply(
		state,
		Event::Onboarding(onboarding::Event::Guide {
			guild: GUILD,
			request,
			result: Ok(outcome),
		}),
	);
}
#[test]
fn outage_preserves_queued_guide_task() {
	let mut state = state();
	gate(&mut state, false);
	let (request, server_guide::Action::Load { .. }) =
		poll(&mut state, Some(server_guide::Page::Guide)).unwrap()
	else {
		panic!("load");
	};
	respond(
		&mut state,
		request,
		server_guide::Outcome::Guide(Box::new(guide())),
	);
	// A pending completion prevents dispatching the second completed task.
	state.selected = Some(Id(1));
	let (request, server_guide::Action::Complete(Id(1))) = poll(&mut state, None).unwrap() else {
		panic!("task one");
	};
	state.selected = Some(Id(2));
	assert!(poll(&mut state, None).is_none());
	apply(
		&mut state,
		Event::Permissions(permissions::Event::TemporarilyUnavailableGuild(GUILD)),
	);
	assert!(!state.guide_command_allowed(GUILD, request));
	assert!(!state.can_view(Id(2)));
	assert!(state.server_guide(GUILD).is_some_and(|e| e.guide.is_none()));
	assert!(poll(&mut state, Some(server_guide::Page::Guide)).is_none());
	respond(&mut state, request, server_guide::Outcome::Written);
	state.selected = None;
	gate(&mut state, false);
	assert!(
		poll(&mut state, None).is_none(),
		"no recovery before fresh permissions"
	);
	permissions(&mut state, true);
	let (fresh, server_guide::Action::Load { .. }) = poll(&mut state, None).unwrap() else {
		panic!("fresh guide");
	};
	assert_ne!(request, fresh);
	respond(
		&mut state,
		fresh,
		server_guide::Outcome::Guide(Box::new(guide())),
	);
	let (second, server_guide::Action::Complete(Id(2))) = poll(&mut state, None).unwrap() else {
		panic!("resume only unsent task");
	};
	respond(&mut state, second, server_guide::Outcome::Written);
	assert!(poll(&mut state, None).is_none());
}
#[test]
fn outage_preserves_automatic_admission_obligation() {
	let mut state = State::default();
	authenticate(&mut state);
	let code = "SyntheticInvite".to_owned();
	state.request_join_preview(code.clone()).unwrap();
	state.apply_invite(
		code.clone(),
		Ok(InvitePreview {
			guild: Some(GUILD),
			channel: None,
			embed: Default::default(),
			about: None,
			guild_icon: None,
			voice_channel: None,
		}),
	);
	let Command::JoinInvite { request, .. } = state.join_invite(code).unwrap() else {
		panic!("join");
	};
	apply(
		&mut state,
		Event::JoinInvite {
			request,
			result: Ok(JoinedTarget::Guild(GUILD)),
		},
	);
	apply(&mut state, Event::GuildJoined(guild()));
	gate(&mut state, true);
	let Command::Onboarding { request, .. } = state.load_onboarding().unwrap() else {
		panic!("form");
	};
	apply(
		&mut state,
		Event::Permissions(permissions::Event::TemporarilyUnavailableGuild(GUILD)),
	);
	assert!(!state.onboarding_command_allowed(GUILD, request));
	assert!(state.load_onboarding().is_none());
	apply(
		&mut state,
		Event::Onboarding(onboarding::Event::Loaded {
			guild: GUILD,
			request,
			result: Ok(Box::default()),
		}),
	);
	gate(&mut state, true);
	let Command::Onboarding { request: fresh, .. } =
		state.load_onboarding().expect("automatic form must reopen")
	else {
		panic!("form");
	};
	assert_ne!(request, fresh);
	apply(
		&mut state,
		Event::Permissions(permissions::Event::UnavailableGuild(GUILD)),
	);
	gate(&mut state, true);
	assert!(
		state.load_onboarding().is_none(),
		"permanent departure must clear admission watch"
	);
}

#[test]
fn outage_requires_current_task_and_permanent_departure_discards_evidence() {
	for (permanent, denied) in [(false, false), (false, true), (true, false)] {
		let mut state = state();
		gate(&mut state, false);
		let (request, _) = poll(&mut state, Some(server_guide::Page::Guide)).unwrap();
		respond(
			&mut state,
			request,
			server_guide::Outcome::Guide(Box::new(guide())),
		);
		state.selected = Some(Id(1));
		assert!(poll(&mut state, None).is_some());
		state.selected = Some(Id(2));
		assert!(poll(&mut state, None).is_none());
		apply(
			&mut state,
			Event::Permissions(permissions::Event::TemporarilyUnavailableGuild(GUILD)),
		);
		state.selected = None;
		if permanent {
			apply(
				&mut state,
				Event::Permissions(permissions::Event::UnavailableGuild(GUILD)),
			);
		}
		gate(&mut state, false);
		permissions(&mut state, !denied);
		let (request, server_guide::Action::Load { .. }) = poll(&mut state, None).unwrap() else {
			panic!("fresh guide");
		};
		let mut updated = guide();
		if !permanent && !denied {
			updated.tasks[1].kind = TaskKind::Chat;
		}
		respond(
			&mut state,
			request,
			server_guide::Outcome::Guide(Box::new(updated)),
		);
		assert!(poll(&mut state, None).is_none());
	}
}

#[test]
fn recovered_dispatch_rechecks_permission_and_does_not_replay() {
	let mut state = state();
	gate(&mut state, false);
	let (request, _) = poll(&mut state, Some(server_guide::Page::Guide)).unwrap();
	respond(
		&mut state,
		request,
		server_guide::Outcome::Guide(Box::new(guide())),
	);
	state.selected = Some(Id(1));
	assert!(poll(&mut state, None).is_some());
	state.selected = Some(Id(2));
	assert!(poll(&mut state, None).is_none());
	apply(
		&mut state,
		Event::Permissions(permissions::Event::TemporarilyUnavailableGuild(GUILD)),
	);
	state.selected = None;
	permissions(&mut state, true);
	gate(&mut state, false);
	let (read, _) = poll(&mut state, None).unwrap();
	assert!(state.guide_command_allowed(GUILD, read));
	// A fresh member observation may become unknown or ineligible before dispatch.
	apply(
		&mut state,
		Event::Onboarding(onboarding::Event::Gates {
			snapshot: false,
			gates: vec![GuildGate {
				guild: GUILD,
				features: Some(Features {
					community: true,
					..Default::default()
				}),
				member: None,
				level: None,
				look: None,
			}],
		}),
	);
	assert!(!state.guide_command_allowed(GUILD, read));
	state.command_rejected(Command::Onboarding {
		guild: GUILD,
		request: read,
		action: onboarding::Action::Guide(server_guide::Action::Load {
			started: false,
			full: false,
		}),
	});
	respond(
		&mut state,
		read,
		server_guide::Outcome::Guide(Box::new(guide())),
	);
	gate(&mut state, false);
	let (read, _) = poll(&mut state, None).unwrap();
	assert!(state.guide_command_allowed(GUILD, read));
	respond(
		&mut state,
		read,
		server_guide::Outcome::Guide(Box::new(guide())),
	);
	let (request, server_guide::Action::Complete(Id(2))) = poll(&mut state, None).unwrap() else {
		panic!("queued task")
	};
	assert!(state.guide_command_allowed(GUILD, request));
	permissions(&mut state, false);
	assert!(!state.guide_command_allowed(GUILD, request));
	// Exactly the desktop rejection path; a late result for that same request is ignored.
	state.command_rejected(Command::Onboarding {
		guild: GUILD,
		request,
		action: onboarding::Action::Guide(server_guide::Action::Complete(Id(2))),
	});
	respond(&mut state, request, server_guide::Outcome::Written);
	assert!(state.server_guide(GUILD).is_some_and(|e| e.guide.is_none()));
	permissions(&mut state, true);
	let (fresh, server_guide::Action::Load { .. }) = poll(&mut state, None).unwrap() else {
		panic!("fresh guide")
	};
	respond(
		&mut state,
		fresh,
		server_guide::Outcome::Guide(Box::new(guide())),
	);
	state.selected = Some(Id(2));
	assert!(
		poll(&mut state, None).is_none(),
		"rejected/ambiguous completion must not replay"
	);
}
