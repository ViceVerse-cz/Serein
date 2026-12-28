//! Offline rules screening and onboarding fixture; Discord is never contacted.
use client_core::{
	Envelope, Event, State,
	onboarding::{Action, Event as OnboardingEvent},
	server_guide::{self, Page},
};
use model::{
	Id, ReactionEmoji,
	onboarding::{
		Features, Field, FieldKind, Form, GuildGate, MemberGate, Onboarding, Outcome, Prompt,
		PromptOption, Verification,
	},
	server_guide::{Guide, ImageHash, Look, Resource, Task, TaskKind},
};

fn option(id: u64, emoji: &str, title: &str, description: &str) -> PromptOption {
	PromptOption {
		id: Id(id),
		title: title.into(),
		description: (!description.is_empty()).then(|| description.into()),
		emoji: Some(ReactionEmoji {
			id: None,
			name: Some(emoji.into()),
		}),
		roles: Vec::new(),
		channels: Vec::new(),
		members: Some(id * 41 % 997),
	}
}

fn form(state: &State, guild: Id) -> Form {
	let mut onboarding = questions();
	// Any fixture role shows which roles an answer grants.
	let mut roles = state
		.guild_roles(guild)
		.into_iter()
		.flatten()
		.filter(|role| role.id != guild)
		.map(|role| role.id);
	for option in onboarding
		.prompts
		.iter_mut()
		.flat_map(|p| &mut p.options)
		.skip(4)
	{
		option.roles.extend(roles.next());
	}
	Form {
		verification: Some(Verification {
			version: None,
			description: Some("A calm synthetic workspace for trying Serein offline.".into()),
			fields: vec![Field {
				kind: FieldKind::Terms,
				wire_kind: "TERMS".into(),
				label: "Read and agree to the server rules".into(),
				description: None,
				placeholder: None,
				rules: vec![
					"Be kind and assume good intent.".into(),
					"Keep conversations in the matching channel.".into(),
					"No spam, advertising or unsolicited DMs.".into(),
				],
				choices: Vec::new(),
				required: true,
			}],
		}),
		onboarding: (!flag("--demo-onboarding=rules"))
			.then(|| onboarding.joining())
			.flatten(),
	}
}

/// Every question; the first is asked only in Channels & Roles.
fn questions() -> Onboarding {
	Onboarding {
		prompts: vec![
			Prompt {
				id: Id(9003),
				title: "What color would you like your name to be?".into(),
				single_select: true,
				required: false,
				joining: false,
				fresh: true,
				options: vec![
					option(9301, "🌸", "Pink", ""),
					option(9302, "🔮", "Purple", ""),
					option(9303, "🌊", "Blue", ""),
					option(9304, "🌿", "Green", ""),
				],
			},
			Prompt {
				id: Id(9001),
				title: "What brings you here?".into(),
				single_select: false,
				required: true,
				joining: true,
				fresh: false,
				options: vec![
					option(
						9101,
						"🎨",
						"Design",
						"Mockups, icons, themes and long talks about spacing",
					),
					option(9102, "🦀", "Rust", "Native code and performance"),
					option(9103, "🎧", "Hanging out", "Voice chat and music"),
				],
			},
			Prompt {
				id: Id(9002),
				title: "Pick a notification style".into(),
				single_select: true,
				required: false,
				joining: true,
				fresh: false,
				options: vec![
					option(9201, "🔔", "Everything", "Get pinged for announcements"),
					option(9202, "🌙", "Quiet", "Only direct mentions"),
				],
			},
		],
		responses: vec![Id(9101), Id(9103)],
		responses_known: true,
		default_channels: vec![],
	}
}

fn guide(state: &State, guild: Id) -> Guide {
	let mut channels = state
		.channels
		.iter()
		.filter(|c| c.guild == Some(guild) && matches!(c.kind, 0 | 5));
	let mut next = || channels.next().map_or(Id(1), |c| c.id);
	let task = |channel, kind, title: &str| Task {
		channel,
		kind,
		title: title.into(),
		emoji: None,
		icon: None,
	};
	let tasks = vec![
		task(next(), TaskKind::View, "Learn more about our server"),
		task(next(), TaskKind::Chat, "Say hello to everyone"),
		task(next(), TaskKind::View, "See what we are building"),
	];
	let resource = |title: &str, description: &str, emoji: &str| Resource {
		channel: tasks[0].channel,
		title: title.into(),
		description: Some(description.into()),
		emoji: Some(ReactionEmoji {
			id: None,
			name: Some(emoji.into()),
		}),
		icon: None,
	};
	Guide {
		author: state.user.clone(),
		author_id: state.user.as_ref().map(|user| user.id),
		profile: Some(model::GuildTagProfile {
			guild,
			name: "Serein Workspace".into(),
			icon: None,
			brand_color: Some(0x245ae8),
			description: "A synthetic workspace for friends, games and conversation.".into(),
			tag: None,
			badge: None,
			member_count: Some(1204),
			online_count: Some(311),
			traits: vec![model::server_settings::Trait {
				label: "Games".into(),
				emoji: Some("🎮".into()),
			}],
		}),
		message: Some(
			"Hi [@username], welcome to the synthetic server! Here you can find the latest news and chat with other people."
				.into(),
		),
		resources: vec![
			resource("Rules", "What we expect from each other", "📜"),
			resource("FAQ", "Answers to the questions we hear most", "💡"),
		],
		completed: vec![tasks[0].channel],
		tasks,
	}
}

pub fn execute(state: &State, guild: Id, request: u64, action: Action) -> Event {
	Event::Onboarding(match action {
		Action::Load { .. } => OnboardingEvent::Loaded {
			guild,
			request,
			result: Ok(Box::new(form(state, guild))),
		},
		Action::Submit { .. } => OnboardingEvent::Submitted {
			guild,
			request,
			result: Ok(Outcome::Approved),
		},
		Action::Guide(action) => OnboardingEvent::Guide {
			guild,
			request,
			result: Ok(match action {
				server_guide::Action::Load { .. } => {
					server_guide::Outcome::Guide(Box::new(guide(state, guild)))
				}
				server_guide::Action::Prompts => {
					let mut questions = questions();
					questions.default_channels = state
						.channels
						.iter()
						.filter(|c| {
							c.guild == Some(guild)
								&& matches!(c.kind, 0 | 5)
								&& state.can_view(c.id)
						})
						.take(2)
						.map(|c| c.id)
						.collect();
					let mut roles = state
						.guild_roles(guild)
						.into_iter()
						.flatten()
						.filter(|role| role.id != guild)
						.map(|role| role.id);
					for option in questions.prompts.iter_mut().flat_map(|p| &mut p.options) {
						option.roles.extend(roles.next());
					}
					if let Some(chosen) = state.demo_onboarding_responses(guild, request) {
						questions.responses = chosen.to_vec();
					}
					server_guide::Outcome::Prompts(Some(Box::new(questions)))
				}
				server_guide::Action::Answer { .. } | server_guide::Action::Complete(_) => {
					server_guide::Outcome::Written
				}
			}),
		},
	})
}

fn flag(name: &str) -> bool {
	std::env::args().any(|arg| arg == name)
}

/// Turns the first fixture server into a community. `--demo-onboarding` joins it behind its
/// rules (`=rules` skips the questions, `=closed` waits for the composer's button);
/// `--demo-server-guide`, `--demo-channels-roles` and `--demo-browse-channels` open that
/// page, with `--demo-returning-member` for someone who joined long ago.
pub fn open(state: &mut State, messaging: &mut ui::MessagingUi) {
	let guild = state.guilds[0].id;
	let joining = std::env::args().any(|arg| arg.starts_with("--demo-onboarding"));
	let now = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map_or(0, |d| d.as_secs() as i64);
	let age = if flag("--demo-returning-member") {
		90 * 24 * 60 * 60
	} else {
		60 * 60
	};
	state.apply(Envelope {
		generation: state.generation,
		event: Event::Onboarding(OnboardingEvent::Gates {
			snapshot: false,
			gates: vec![GuildGate {
				guild,
				features: Some(Features {
					verification: true,
					onboarding: true,
					community: true,
					guide: true,
					prompts: true,
					verified: true,
					partnered: false,
					members: true,
				}),
				level: None,
				member: Some(MemberGate {
					pending: joining,
					flags: if joining {
						0
					} else {
						model::onboarding::COMPLETED_ONBOARDING
					},
					joined_at: Some(now - age),
				}),
				look: Some(Look {
					home_header: ImageHash::parse("dddddddddddddddddddddddddddddddd"),
					..Look::default()
				}),
			}],
		}),
	});
	for (name, page) in [
		("--demo-server-guide", Page::Guide),
		("--demo-channels-roles", Page::Customize),
		("--demo-browse-channels", Page::Browse),
	] {
		if flag(name) {
			messaging.open_server_page(state, guild, page);
		}
	}
	if joining && !flag("--demo-onboarding=closed") {
		state.open_onboarding(guild);
	}
	state.status = "Offline fixture · community server opened at startup";
}
