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
			obfuscated: false,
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
	static JOINED_AT: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
	let joined_at = *JOINED_AT.get_or_init(|| {
		std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.unwrap()
			.as_secs() as i64
			- 60
	});
	gate_at(state, pending, joined_at, false);
}
fn gate_at(state: &mut State, pending: bool, joined_at: i64, snapshot: bool) {
	apply(
		state,
		Event::Onboarding(onboarding::Event::Gates {
			snapshot,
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
					joined_at: Some(joined_at),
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
	// A fresh authoritative snapshot may omit the member while guide stays enabled.
	apply(
		&mut state,
		Event::Onboarding(onboarding::Event::Gates {
			snapshot: true,
			gates: vec![GuildGate {
				guild: GUILD,
				features: Some(Features {
					community: true,
					onboarding: true,
					guide: true,
					..Default::default()
				}),
				member: None,
				level: None,
				look: None,
			}],
		}),
	);
	assert!(state.server_pages(GUILD).guide);
	assert!(!state.new_member(GUILD));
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
	apply(
		&mut state,
		Event::Onboarding(onboarding::Event::Gates {
			snapshot: true,
			gates: vec![GuildGate {
				guild: GUILD,
				features: Some(Features {
					community: true,
					onboarding: true,
					guide: true,
					..Default::default()
				}),
				member: None,
				level: None,
				look: None,
			}],
		}),
	);
	assert!(state.server_pages(GUILD).guide);
	assert!(!state.guide_command_allowed(GUILD, request));
	gate(&mut state, false);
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

fn prompts() -> model::onboarding::Onboarding {
	use model::onboarding::{Onboarding, Prompt, PromptOption};
	Onboarding {
		prompts: vec![Prompt {
			id: Id(10),
			title: "Choose".into(),
			single_select: false,
			required: false,
			joining: false,
			fresh: false,
			options: vec![PromptOption {
				id: Id(11),
				title: "Option".into(),
				description: None,
				emoji: None,
				roles: vec![],
				channels: vec![],
				members: None,
			}],
		}],
		responses: vec![],
		responses_known: true,
		default_channels: vec![],
	}
}
fn outage(state: &mut State) {
	apply(
		state,
		Event::Permissions(permissions::Event::TemporarilyUnavailableGuild(GUILD)),
	);
}
fn recover(state: &mut State) {
	permissions(state, true);
	gate(state, false);
}
#[test]
fn outage_preserves_unsent_draft_only_after_authoritative_read() {
	let mut state = state();
	gate(&mut state, false);
	let (r, server_guide::Action::Prompts) =
		poll(&mut state, Some(server_guide::Page::Customize)).unwrap()
	else {
		panic!("questions");
	};
	respond(
		&mut state,
		r,
		server_guide::Outcome::Prompts(Some(Box::new(prompts()))),
	);
	state.choose_answer(GUILD, Id(10), Id(11));
	outage(&mut state);
	assert!(!state.can_save_answers(GUILD));
	assert!(
		state
			.server_guide(GUILD)
			.is_some_and(|e| e.unsaved() && e.prompts.is_none())
	);
	recover(&mut state);
	let (r, _) = poll(&mut state, Some(server_guide::Page::Customize)).unwrap();
	let mut unknown = prompts();
	unknown.responses_known = false;
	respond(
		&mut state,
		r,
		server_guide::Outcome::Prompts(Some(Box::new(unknown))),
	);
	assert!(!state.can_save_answers(GUILD));
	state.retry_server_guide(GUILD);
	let (r, _) = poll(&mut state, Some(server_guide::Page::Customize)).unwrap();
	respond(
		&mut state,
		r,
		server_guide::Outcome::Prompts(Some(Box::new(prompts()))),
	);
	assert_eq!(state.server_guide(GUILD).unwrap().chosen, [Id(11)]);
	assert!(state.can_save_answers(GUILD));
	state.discard_answers(GUILD);
	assert!(!state.can_save_answers(GUILD));
}
#[test]
fn outage_marks_an_inflight_answer_or_confirmation_ambiguous() {
	for acknowledged in [false, true] {
		let mut state = state();
		gate(&mut state, false);
		let (r, _) = poll(&mut state, Some(server_guide::Page::Customize)).unwrap();
		respond(
			&mut state,
			r,
			server_guide::Outcome::Prompts(Some(Box::new(prompts()))),
		);
		state.choose_answer(GUILD, Id(10), Id(11));
		let Command::Onboarding { request, .. } = state.save_answers(GUILD).unwrap() else {
			panic!("save");
		};
		if acknowledged {
			respond(&mut state, request, server_guide::Outcome::Written);
		}
		outage(&mut state);
		assert!(state.server_guide(GUILD).unwrap().prompts_error.is_some());
		recover(&mut state);
		assert!(state.save_answers(GUILD).is_none());
		// An ordinary guide read may be pending, but no replay of an Answer or Confirm.
		if let Some((r, action)) = poll(&mut state, Some(server_guide::Page::Customize)) {
			assert!(matches!(action, server_guide::Action::Load { .. }));
			respond(
				&mut state,
				r,
				server_guide::Outcome::Guide(Box::new(guide())),
			);
		}
		state.retry_server_guide(GUILD);
		let (r, server_guide::Action::Prompts) =
			poll(&mut state, Some(server_guide::Page::Customize)).unwrap()
		else {
			panic!("manual read");
		};
		respond(
			&mut state,
			r,
			server_guide::Outcome::Prompts(Some(Box::new(prompts()))),
		);
		assert!(!state.can_save_answers(GUILD));
	}
}
#[test]
fn rotating_guide_tasks_stop_at_bounded_attempt_history_without_replay() {
	let mut state = state();
	// Synthetic demo navigation permits arbitrary new task identifiers without touching a real account.
	state.demo = true;
	for n in 1..=101 {
		if n == 2 {
			state.selected = None;
			gate(&mut state, false);
			let (r, _) = poll(&mut state, Some(server_guide::Page::Guide)).unwrap();
			let mut prior = guide();
			prior.tasks.truncate(1);
			prior.tasks[0].channel = Id(1001);
			respond(&mut state, r, server_guide::Outcome::Guide(Box::new(prior)));
			state.selected = Some(Id(1001));
			assert!(
				poll(&mut state, None).is_none(),
				"ambiguous old ID cannot replay on reappearance"
			);
			outage(&mut state);
		}
		state.selected = None;
		gate(&mut state, false);
		let (r, _) = poll(&mut state, Some(server_guide::Page::Guide)).unwrap();
		let mut g = guide();
		g.tasks.truncate(1);
		g.tasks[0].channel = Id(1000 + n);
		respond(&mut state, r, server_guide::Outcome::Guide(Box::new(g)));
		state.selected = Some(Id(1000 + n));
		let cmd = poll(&mut state, None);
		if n <= 100 {
			let (r, server_guide::Action::Complete(id)) = cmd.expect("attempt below cap") else {
				panic!("complete");
			};
			assert_eq!(id, Id(1000 + n));
			// Leave the acknowledgement ambiguous; no previous task may be replayed.
			apply(
				&mut state,
				Event::Onboarding(onboarding::Event::Guide {
					guild: GUILD,
					request: r,
					result: Err(client_core::auth::Failure::Network),
				}),
			);
		} else {
			assert!(cmd.is_none(), "history limit");
		}
		outage(&mut state);
	}
	assert!(state.guide_completion_history_full(GUILD));
	assert!(!state.guide_completion_history_full(Id(200)));
	let mut other = guild();
	other.id = Id(200);
	state.guilds.push(other);
	state.invalidate_navigation();
	let mut other_gate = state
		.onboarding
		.gates
		.get(&GUILD)
		.copied()
		.unwrap_or_default();
	other_gate.features = Features {
		community: true,
		guide: true,
		onboarding: true,
		..Default::default()
	};
	other_gate.member = Some(MemberGate {
		pending: false,
		flags: 0,
		joined_at: Some(
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.unwrap()
				.as_secs() as i64
				- 60,
		),
	});
	state.onboarding.gates.insert(Id(200), other_gate);
	state.selected = None;
	let Command::Onboarding { request, .. } = state
		.poll_server_guide(Some(Id(200)), Some(server_guide::Page::Guide))
		.unwrap()
	else {
		panic!("other guide")
	};
	let g = guide();
	apply(
		&mut state,
		Event::Onboarding(onboarding::Event::Guide {
			guild: Id(200),
			request,
			result: Ok(server_guide::Outcome::Guide(Box::new(g))),
		}),
	);
	state.selected = Some(Id(1));
	assert!(matches!(
		state.poll_server_guide(Some(Id(200)), None),
		Some(Command::Onboarding {
			action: onboarding::Action::Guide(server_guide::Action::Complete(Id(1))),
			..
		})
	));
}

#[test]
fn definitive_disable_drops_queued_task_even_if_later_reenabled() {
	let mut state = state();
	gate(&mut state, false);
	let (r, _) = poll(&mut state, None).unwrap();
	respond(
		&mut state,
		r,
		server_guide::Outcome::Guide(Box::new(guide())),
	);
	state.selected = Some(Id(1));
	assert!(poll(&mut state, None).is_some());
	state.selected = Some(Id(2));
	assert!(poll(&mut state, None).is_none());
	outage(&mut state);
	state.selected = None;
	// Definitive feature disable followed by re-enable cannot revive old queued evidence.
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
	recover(&mut state);
	let (r, _) = poll(&mut state, None).unwrap();
	respond(
		&mut state,
		r,
		server_guide::Outcome::Guide(Box::new(guide())),
	);
	assert!(poll(&mut state, None).is_none());
}

#[test]
fn outage_does_not_restore_draft_when_current_schema_or_baseline_changed() {
	for changed in [0, 1, 2] {
		let mut state = state();
		gate(&mut state, false);
		let (r, _) = poll(&mut state, Some(server_guide::Page::Customize)).unwrap();
		respond(
			&mut state,
			r,
			server_guide::Outcome::Prompts(Some(Box::new(prompts()))),
		);
		state.choose_answer(GUILD, Id(10), Id(11));
		outage(&mut state);
		recover(&mut state);
		let (r, _) = poll(&mut state, Some(server_guide::Page::Customize)).unwrap();
		let mut current = prompts();
		match changed {
			0 => current.prompts[0].options[0].roles.push(Id(77)),
			1 => current.prompts[0].id = Id(99),
			_ => current.responses = vec![Id(11)],
		}
		respond(
			&mut state,
			r,
			server_guide::Outcome::Prompts(Some(Box::new(current.clone()))),
		);
		let entry = state.server_guide(GUILD).unwrap();
		assert_eq!(entry.chosen, current.responses);
		assert!(entry.prompts_error.is_some());
		assert!(!state.can_save_answers(GUILD));
	}
}
#[test]
fn attempted_id_survives_actual_guide_cache_eviction() {
	let mut state = state();
	state.demo = true;
	gate(&mut state, false);
	let (r, _) = poll(&mut state, Some(server_guide::Page::Guide)).unwrap();
	respond(
		&mut state,
		r,
		server_guide::Outcome::Guide(Box::new(guide())),
	);
	state.selected = Some(Id(1));
	let (r, _) = poll(&mut state, None).unwrap();
	apply(
		&mut state,
		Event::Onboarding(onboarding::Event::Guide {
			guild: GUILD,
			request: r,
			result: Err(client_core::auth::Failure::Network),
		}),
	);
	state.selected = None;
	let template = state.onboarding.gates[&GUILD];
	for n in 0..server_guide::MAX_SERVERS {
		let id = Id(200 + n as u64);
		let mut g = guild();
		g.id = id;
		state.guilds.push(g);
		state.invalidate_navigation();
		state.onboarding.gates.insert(id, template);
		let Command::Onboarding { request, .. } = state
			.poll_server_guide(Some(id), Some(server_guide::Page::Guide))
			.unwrap()
		else {
			panic!("load")
		};
		apply(
			&mut state,
			Event::Onboarding(onboarding::Event::Guide {
				guild: id,
				request,
				result: Ok(server_guide::Outcome::Guide(Box::new(guide()))),
			}),
		);
	}
	assert!(state.server_guide(GUILD).is_none());
	let (r, _) = poll(&mut state, Some(server_guide::Page::Guide)).unwrap();
	respond(
		&mut state,
		r,
		server_guide::Outcome::Guide(Box::new(guide())),
	);
	state.selected = Some(Id(1));
	assert!(
		poll(&mut state, None).is_none(),
		"evicted guide cannot replay an ambiguous attempted ID"
	);
}

#[test]
fn matching_incomplete_required_draft_survives_outage_but_cannot_save() {
	let mut state = state();
	gate(&mut state, false);
	let mut questions = prompts();
	questions.prompts[0].required = true;
	let mut second = questions.prompts[0].clone();
	second.id = Id(20);
	second.options[0].id = Id(21);
	questions.prompts.push(second);
	let (r, _) = poll(&mut state, Some(server_guide::Page::Customize)).unwrap();
	respond(
		&mut state,
		r,
		server_guide::Outcome::Prompts(Some(Box::new(questions.clone()))),
	);
	state.choose_answer(GUILD, Id(10), Id(11));
	assert_eq!(state.server_guide(GUILD).unwrap().chosen, [Id(11)]);
	assert!(!state.can_save_answers(GUILD));
	outage(&mut state);
	recover(&mut state);
	let (r, _) = poll(&mut state, Some(server_guide::Page::Customize)).unwrap();
	respond(
		&mut state,
		r,
		server_guide::Outcome::Prompts(Some(Box::new(questions))),
	);
	assert_eq!(state.server_guide(GUILD).unwrap().chosen, [Id(11)]);
	assert!(!state.can_save_answers(GUILD));
	assert!(state.save_answers(GUILD).is_none());
	state.choose_answer(GUILD, Id(20), Id(21));
	assert!(state.can_save_answers(GUILD));
}
#[test]
fn reconnect_snapshot_omitting_guide_drops_ordinary_queued_completion() {
	let mut state = state();
	gate(&mut state, false);
	let (r, _) = poll(&mut state, None).unwrap();
	respond(
		&mut state,
		r,
		server_guide::Outcome::Guide(Box::new(guide())),
	);
	state.selected = Some(Id(1));
	assert!(poll(&mut state, None).is_some());
	state.selected = Some(Id(2));
	assert!(poll(&mut state, None).is_none());
	apply(&mut state, Event::Disconnected);
	state.selected = None;
	apply(
		&mut state,
		Event::Onboarding(onboarding::Event::Gates {
			snapshot: true,
			gates: vec![],
		}),
	);
	state.gateway_connected = true;
	assert!(
		poll(&mut state, None).is_none(),
		"disabled guide must not send old work"
	);
	gate(&mut state, false);
	assert!(
		poll(&mut state, None).is_none(),
		"old evidence must be cleared even after later re-enable"
	);
	// A legitimate new view can issue the task: the ignored obsolete work consumed no attempt.
	state.selected = Some(Id(2));
	assert!(matches!(
		poll(&mut state, None),
		Some((_, server_guide::Action::Complete(Id(2))))
	));
}

#[test]
fn guide_only_revocation_preserves_dirty_member_draft_on_reply_or_rejection() {
	for rejected in [false, true] {
		let mut state = state();
		gate(&mut state, false);
		let (r, _) = poll(&mut state, Some(server_guide::Page::Customize)).unwrap();
		respond(
			&mut state,
			r,
			server_guide::Outcome::Prompts(Some(Box::new(prompts()))),
		);
		state.choose_answer(GUILD, Id(10), Id(11));
		let (r, _) = poll(&mut state, None).unwrap();
		respond(
			&mut state,
			r,
			server_guide::Outcome::Guide(Box::new(guide())),
		);
		state.selected = Some(Id(1));
		let (r, server_guide::Action::Complete(Id(1))) = poll(&mut state, None).unwrap() else {
			panic!("completion");
		};
		apply(
			&mut state,
			Event::Onboarding(onboarding::Event::Gates {
				snapshot: false,
				gates: vec![GuildGate {
					guild: GUILD,
					features: Some(Features {
						community: true,
						onboarding: true,
						guide: false,
						..Default::default()
					}),
					member: None,
					level: None,
					look: None,
				}],
			}),
		);
		assert!(!state.guide_command_allowed(GUILD, r));
		assert!(state.member_questions_allowed(GUILD));
		if rejected {
			state.command_rejected(Command::Onboarding {
				guild: GUILD,
				request: r,
				action: onboarding::Action::Guide(server_guide::Action::Complete(Id(1))),
			});
		} else {
			respond(&mut state, r, server_guide::Outcome::Written);
		}
		let entry = state.server_guide(GUILD).expect("dirty draft must survive");
		assert_eq!(entry.chosen, [Id(11)]);
		assert!(entry.unsaved());
		assert!(
			entry.guide.is_none(),
			"obsolete guide cache must be cleared"
		);
		assert!(state.can_save_answers(GUILD));
		// A stale result cannot restore guide completion state or replay an attempt.
		respond(&mut state, r, server_guide::Outcome::Written);
		gate(&mut state, false);
		state.selected = None;
		if let Some((fresh, server_guide::Action::Load { .. })) = poll(&mut state, None) {
			respond(
				&mut state,
				fresh,
				server_guide::Outcome::Guide(Box::new(guide())),
			);
		}
		state.selected = Some(Id(1));
		assert!(poll(&mut state, None).is_none());
		// Actual permanent removal still purges the retained draft.
		apply(
			&mut state,
			Event::Permissions(permissions::Event::UnavailableGuild(GUILD)),
		);
		assert!(state.server_guide(GUILD).is_none());
	}
}

fn ready_again(state: &mut State, include_guild: bool, same_account: bool) {
	let mut user = state.user.clone().unwrap();
	if !same_account {
		user.id = Id(88);
	}
	let (guilds, channels, permissions) = if include_guild {
		(
			state.guilds.clone(),
			state.channels.clone(),
			model::permissions::Snapshot {
				guilds: state.permissions.guilds.values().cloned().collect(),
				channels: state.permissions.channels.values().cloned().collect(),
			},
		)
	} else {
		(vec![], vec![], Default::default())
	};
	apply(
		state,
		Event::Ready {
			user,
			guilds,
			channels,
			permissions,
		},
	);
}
fn dirty_draft() -> State {
	let mut state = state();
	gate(&mut state, false);
	let (r, _) = poll(&mut state, Some(server_guide::Page::Customize)).unwrap();
	respond(
		&mut state,
		r,
		server_guide::Outcome::Prompts(Some(Box::new(prompts()))),
	);
	state.choose_answer(GUILD, Id(10), Id(11));
	state
}
#[test]
fn same_account_ready_keeps_unsent_draft_private_until_fresh_confirmation() {
	let mut state = dirty_draft();
	apply(&mut state, Event::Disconnected);
	ready_again(&mut state, true, true);
	assert!(
		state
			.server_guide(GUILD)
			.is_some_and(|e| e.unsaved() && e.prompts.is_none())
	);
	assert!(!state.can_save_answers(GUILD));
	assert!(poll(&mut state, Some(server_guide::Page::Customize)).is_none());
	gate(&mut state, false);
	let (r, _) = poll(&mut state, Some(server_guide::Page::Customize)).unwrap();
	respond(
		&mut state,
		r,
		server_guide::Outcome::Prompts(Some(Box::new(prompts()))),
	);
	assert_eq!(state.server_guide(GUILD).unwrap().chosen, [Id(11)]);
	assert!(state.can_save_answers(GUILD));
}
#[test]
fn ready_does_not_preserve_draft_for_different_account_or_absent_guild() {
	for (include_guild, same_account) in [(true, false), (false, true)] {
		let mut state = dirty_draft();
		apply(&mut state, Event::Disconnected);
		ready_again(&mut state, include_guild, same_account);
		assert!(state.server_guide(GUILD).is_none());
		assert!(!state.can_save_answers(GUILD));
	}
}

#[test]
fn same_account_ready_discards_changed_schema_or_disabled_questions() {
	for outcome in [0, 1, 2, 3] {
		let mut state = dirty_draft();
		ready_again(&mut state, true, true);
		assert!(state.server_guide(GUILD).is_some_and(|e| e.unsaved()));
		if outcome == 0 {
			apply(
				&mut state,
				Event::Onboarding(onboarding::Event::Gates {
					snapshot: true,
					gates: vec![],
				}),
			);
			assert!(state.server_guide(GUILD).is_none());
			gate(&mut state, false);
			assert!(!state.can_save_answers(GUILD));
		} else if outcome == 1 {
			apply(
				&mut state,
				Event::Onboarding(onboarding::Event::Gates {
					snapshot: true,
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
			assert!(state.server_guide(GUILD).is_none());
			assert!(!state.can_save_answers(GUILD));
		} else {
			gate(&mut state, false);
			let (r, _) = poll(&mut state, Some(server_guide::Page::Customize)).unwrap();
			let mut changed = prompts();
			if outcome == 2 {
				changed.prompts[0].options[0].roles.push(Id(99));
			} else {
				changed.responses.push(Id(11));
			}
			respond(
				&mut state,
				r,
				server_guide::Outcome::Prompts(Some(Box::new(changed.clone()))),
			);
			assert_eq!(state.server_guide(GUILD).unwrap().chosen, changed.responses);
			assert!(!state.can_save_answers(GUILD));
		}
	}
}
#[test]
fn same_account_ready_keeps_attempt_history_but_not_stale_guide_work() {
	let mut state = dirty_draft();
	let (r, _) = poll(&mut state, None).unwrap();
	respond(
		&mut state,
		r,
		server_guide::Outcome::Guide(Box::new(guide())),
	);
	state.selected = Some(Id(1));
	let (old, _) = poll(&mut state, None).unwrap();
	state.selected = Some(Id(2));
	assert!(poll(&mut state, None).is_none());
	apply(&mut state, Event::Disconnected);
	state.selected = None;
	ready_again(&mut state, true, true);
	assert!(!state.guide_command_allowed(GUILD, old));
	respond(&mut state, old, server_guide::Outcome::Written);
	gate(&mut state, false);
	let (fresh, _) = poll(&mut state, None).unwrap();
	assert_ne!(old, fresh);
	respond(
		&mut state,
		fresh,
		server_guide::Outcome::Guide(Box::new(guide())),
	);
	assert!(
		poll(&mut state, None).is_none(),
		"stale queued guide evidence discarded"
	);
	state.selected = Some(Id(1));
	assert!(
		poll(&mut state, None).is_none(),
		"attempted ID never replayed on READY"
	);
}
#[test]
fn rejected_navigation_does_not_admit_or_restore_ready_draft() {
	let mut state = dirty_draft();
	let user = state.user.clone().unwrap();
	let guilds = vec![guild(), guild()];
	apply(
		&mut state,
		Event::Ready {
			user,
			guilds,
			channels: vec![],
			permissions: Default::default(),
		},
	);
	assert_eq!(state.auth, AuthState::Failed);
	assert_eq!(state.server_guide(GUILD).unwrap().chosen, [Id(11)]);
	assert!(!state.can_save_answers(GUILD));
}

#[test]
fn matching_partial_draft_survives_same_account_ready() {
	let mut state = state();
	gate(&mut state, false);
	let mut questions = prompts();
	questions.prompts[0].required = true;
	let mut second = questions.prompts[0].clone();
	second.id = Id(20);
	second.options[0].id = Id(21);
	questions.prompts.push(second);
	let (r, _) = poll(&mut state, Some(server_guide::Page::Customize)).unwrap();
	respond(
		&mut state,
		r,
		server_guide::Outcome::Prompts(Some(Box::new(questions.clone()))),
	);
	state.choose_answer(GUILD, Id(10), Id(11));
	assert!(!state.can_save_answers(GUILD));
	ready_again(&mut state, true, true);
	gate(&mut state, false);
	let (r, _) = poll(&mut state, Some(server_guide::Page::Customize)).unwrap();
	respond(
		&mut state,
		r,
		server_guide::Outcome::Prompts(Some(Box::new(questions))),
	);
	assert_eq!(state.server_guide(GUILD).unwrap().chosen, [Id(11)]);
	assert!(!state.can_save_answers(GUILD));
	state.choose_answer(GUILD, Id(20), Id(21));
	assert!(state.can_save_answers(GUILD));
}
#[test]
fn cached_startup_marker_cannot_restore_a_draft_on_ready() {
	let mut state = dirty_draft();
	// Even if a fixture has staged local choices, a cache-only startup is not
	// authoritative proof that they belong to the authenticated session.
	state.cached_startup = true;
	ready_again(&mut state, true, true);
	assert!(state.server_guide(GUILD).is_none());
	assert!(!state.can_save_answers(GUILD));
}

#[test]
fn admission_submission_receives_late_result_only_after_temporary_outage() {
	use model::onboarding::{Answer, Field, FieldKind, Form, Outcome, Submission, Verification};

	for (temporary, result) in [
		(true, Ok(Outcome::Submitted)),
		(true, Err(client_core::auth::Failure::Ambiguous)),
		(false, Ok(Outcome::Submitted)),
	] {
		let mut state = state();
		gate(&mut state, true);
		state.open_onboarding(GUILD);
		let Some(Command::Onboarding { request, .. }) = state.load_onboarding() else {
			panic!("load admission form");
		};
		apply(
			&mut state,
			Event::Onboarding(onboarding::Event::Loaded {
				guild: GUILD,
				request,
				result: Ok(Box::new(Form {
					verification: Some(Verification {
						version: None,
						description: None,
						fields: vec![Field {
							kind: FieldKind::Terms,
							wire_kind: "TERMS".into(),
							label: "Rules".into(),
							description: None,
							placeholder: None,
							rules: vec!["Be kind".into()],
							choices: vec![],
							required: true,
						}],
					}),
					onboarding: None,
				})),
			}),
		);
		let submission = Submission {
			onboarding: None,
			verification: Some(vec![Answer::Terms(true)]),
		};
		let Some(Command::Onboarding { request, .. }) = state.submit_onboarding(submission.clone())
		else {
			panic!("submit admission");
		};
		assert!(state.onboarding_command_allowed(GUILD, request));
		apply(
			&mut state,
			Event::Permissions(if temporary {
				permissions::Event::TemporarilyUnavailableGuild(GUILD)
			} else {
				permissions::Event::UnavailableGuild(GUILD)
			}),
		);
		assert!(!state.onboarding_command_allowed(GUILD, request));
		assert!(state.load_onboarding().is_none());
		assert!(state.submit_onboarding(submission.clone()).is_none());
		apply(
			&mut state,
			Event::Onboarding(onboarding::Event::Submitted {
				guild: GUILD,
				request,
				result,
			}),
		);
		if temporary {
			let flow = state
				.onboarding
				.flow
				.as_ref()
				.expect("late result for an admitted submission");
			assert!(!flow.submitting);
			assert_eq!(flow.outcome, result.ok());
			assert_eq!(
				flow.error,
				result.err().map(client_core::auth::Failure::label)
			);
			assert!(state.load_onboarding().is_none());
			assert!(state.submit_onboarding(submission).is_none());
		} else {
			assert!(state.onboarding.flow.is_none());
		}
	}
}

#[test]
fn same_account_ready_replaces_admission_membership_scoped_state_on_rejoin() {
	for changed in [false, true] {
		let mut state = dirty_draft();
		let before = state.onboarding.gates[&GUILD]
			.member
			.unwrap()
			.joined_at
			.unwrap();
		let (guide_read, _) = poll(&mut state, None).unwrap();
		respond(
			&mut state,
			guide_read,
			server_guide::Outcome::Guide(Box::new(guide())),
		);
		state.selected = Some(Id(1));
		let (old, server_guide::Action::Complete(Id(1))) = poll(&mut state, None).unwrap() else {
			panic!("old membership task");
		};
		apply(&mut state, Event::Disconnected);
		state.selected = None;
		ready_again(&mut state, true, true);
		gate_at(&mut state, false, before + i64::from(changed), true);
		assert!(!state.guide_command_allowed(GUILD, old));
		let (prompt_request, server_guide::Action::Prompts) =
			poll(&mut state, Some(server_guide::Page::Customize)).unwrap()
		else {
			panic!("fresh questions");
		};
		respond(
			&mut state,
			prompt_request,
			server_guide::Outcome::Prompts(Some(Box::new(prompts()))),
		);
		let chosen = state.server_guide(GUILD).unwrap().chosen.clone();
		let (guide_read, _) = poll(&mut state, None).unwrap();
		respond(
			&mut state,
			guide_read,
			server_guide::Outcome::Guide(Box::new(guide())),
		);
		state.selected = Some(Id(1));
		if changed {
			assert!(
				state.server_guide(GUILD).unwrap().chosen.is_empty(),
				"old membership draft"
			);
			assert!(
				matches!(
					poll(&mut state, None),
					Some((_, server_guide::Action::Complete(Id(1))))
				),
				"new membership can attempt the same task"
			);
		} else {
			assert_eq!(chosen, [Id(11)]);
			assert!(
				poll(&mut state, None).is_none(),
				"no replay for the same membership"
			);
		}
	}
}
