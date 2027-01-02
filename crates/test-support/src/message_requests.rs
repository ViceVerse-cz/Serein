use client_core::{Envelope, Event, State, user_actions};
use model::{Id, ProfileGuild, UserProfile};

/// Home with several message requests, their opening messages and mutual servers.
pub fn message_requests_demo_state() -> State {
	const HOUR: u64 = 3_600_000;
	/// Id, name, username, age in hours, mutual servers, opening message.
	type Person = (
		u64,
		&'static str,
		&'static str,
		u64,
		&'static [u64],
		&'static str,
	);
	const PEOPLE: [Person; 5] = [
		(
			7001,
			"Marlow",
			"marlow.synthetic",
			2,
			&[10, 12],
			"Hi! Saw your post in getting-started, could you share the config you used?",
		),
		(
			7002,
			"Juniper Vale",
			"junipervale",
			19 * 24,
			&[10, 11, 13],
			"hey, are you coming to the meetup next week?",
		),
		(
			7003,
			"Tove",
			"tove.synthetic",
			90 * 24,
			&[14],
			"<@1> are you there?",
		),
		(
			7004,
			"Ilse",
			"ilse_synthetic",
			0,
			&[],
			"Sent from a server we no longer share.",
		),
		(
			7005,
			"Prize desk",
			"prizedesk",
			30,
			&[10],
			"You were selected as a winner, reply to claim.",
		),
	];
	let mut state = crate::demo_state();
	crate::seed_demo_folder_mosaic(&mut state);
	let now = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map_or(0, |age| age.as_millis() as u64);
	// Discord ids carry their time, counted from 2015.
	let sent = |hours: u64| Id((now - 1_420_070_400_000 - hours * HOUR - 60_000) << 22);
	let template = state
		.channel(Id(43))
		.expect("spam fixture conversation")
		.clone();
	let mut messages = Vec::new();
	for (id, name, username, hours, mutual, text) in PEOPLE {
		let mut channel = template.clone();
		channel.id = Id(id);
		channel.name = name.into();
		channel.last_message = Some(sent(hours));
		let user = &mut channel.recipients[0];
		user.id = Id(id + 100);
		user.name = name.into();
		user.username = Some(username.into());
		let mut message = crate::message(sent(hours).0, Id(id));
		message.author = user.clone();
		message.content = text.into();
		messages.push(message);
		let user = user.clone();
		state.channels.push(channel);
		// Offline this only opens the view that the profile below answers.
		state.request_profile(user.id, None);
		let request = state.profile.as_ref().map_or(0, |view| view.request);
		let profile = UserProfile {
			username: username.into(),
			global_name: Some(name.into()),
			banner: None,
			accent_color: None,
			bio: String::new(),
			pronouns: String::new(),
			badges: vec![],
			connections: vec![],
			mutual_guilds: mutual
				.iter()
				.map(|guild| ProfileGuild {
					id: Id(*guild),
					nick: None,
				})
				.collect(),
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
			limited: false,
			edit_incomplete: false,
			private: false,
			user,
		};
		state.apply(Envelope {
			generation: state.generation,
			event: Event::Profile {
				user: Id(id + 100),
				guild: None,
				request,
				result: Ok(Box::new(profile)),
			},
		});
		state.clear_profile();
	}
	state.invalidate_navigation();
	let ids: Vec<_> = PEOPLE.iter().map(|person| Id(person.0)).collect();
	for event in [
		user_actions::Event::MessageRequests(Some(ids[..4].to_vec())),
		user_actions::Event::MessageSpams(Some(ids[4..].to_vec())),
	] {
		state.apply(Envelope {
			generation: state.generation,
			event: Event::UserAction(event),
		});
	}
	state.apply(Envelope {
		generation: state.generation,
		event: Event::MessageRequestPreviews {
			channels: ids,
			request: 0,
			result: Ok(messages),
		},
	});
	state
}
