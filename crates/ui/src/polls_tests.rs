use super::*;
use crate::avatars::Avatars;
use egui::{Pos2, Rect, Vec2};

fn fixture() -> (State, Message) {
	let mut state = test_support::demo_state();
	state.auth = client_core::auth::AuthState::Authenticated;
	state.gateway_connected = true;
	state.freshness = model::Freshness::Fresh;
	let mut message = test_support::message(99101, state.selected.unwrap());
	message.author = state.user.clone().unwrap();
	message.content.clear();
	message.poll = Some(Box::new(
		Create {
			question: "What should we play tonight?".into(),
			answers: ["Minecraft", "Stardew Valley", "Terraria"]
				.into_iter()
				.map(|text| Media {
					text: text.into(),
					emoji: None,
				})
				.collect(),
			duration: 24,
			multiselect: false,
		}
		.fixture(now_ms()),
	));
	message.extra_content.poll = true;
	state.timeline.clear();
	state.timeline.insert(message.clone(), true, false).unwrap();
	assert!(state.can_vote_poll(&message));
	(state, message)
}

fn context(light: bool) -> egui::Context {
	crate::i18n::set_current(crate::i18n::Language::English);
	let ctx = egui::Context::default();
	design::apply(&ctx);
	ctx.set_visuals(if light {
		egui::Visuals::light()
	} else {
		egui::Visuals::dark()
	});
	ctx
}

fn input(size: Vec2, events: Vec<egui::Event>) -> egui::RawInput {
	egui::RawInput {
		screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
		events,
		..Default::default()
	}
}

fn click(pos: Pos2) -> Vec<egui::Event> {
	vec![
		egui::Event::PointerMoved(pos),
		egui::Event::PointerButton {
			pos,
			button: egui::PointerButton::Primary,
			pressed: true,
			modifiers: egui::Modifiers::NONE,
		},
		egui::Event::PointerButton {
			pos,
			button: egui::PointerButton::Primary,
			pressed: false,
			modifiers: egui::Modifiers::NONE,
		},
	]
}

fn labels(shape: &egui::Shape, clip: Rect, output: &mut Vec<(String, Rect)>) {
	match shape {
		egui::Shape::Text(text) => {
			let rect = text.visual_bounding_rect();
			if clip.intersects(rect) {
				output.push((text.galley.job.text.clone(), rect));
			}
		}
		egui::Shape::Vec(shapes) => {
			for shape in shapes {
				labels(shape, clip, output);
			}
		}
		_ => {}
	}
}

fn card_frame(
	ctx: &egui::Context,
	cards: &mut Cards,
	state: &State,
	message: &Message,
	width: f32,
	events: Vec<egui::Event>,
) -> (Option<Action>, Rect, Vec<(String, Rect)>) {
	let mut action = None;
	let mut bounds = Rect::NOTHING;
	let output = ctx.run_ui(input(Vec2::new(width, 3000.0), events), |ui| {
		ui.set_width(width - 16.0);
		let mut surface = crate::select::Surface::new(ui, "poll-row");
		let shown = ui.scope(|ui| cards.show(ui, state, message, &mut Avatars::default()));
		surface.exclude(shown.response.rect);
		action = shown.inner;
		bounds = ui.min_rect();
		surface.cover(bounds);
		surface.finish(ui);
	});
	let mut text = Vec::new();
	for shape in &output.shapes {
		labels(&shape.shape, shape.clip_rect, &mut text);
	}
	output.drop_without_applying_deltas();
	(action, bounds, text)
}

fn position(text: &[(String, Rect)], target: &str) -> Pos2 {
	text.iter()
		.find(|(label, _)| label == target)
		.unwrap_or_else(|| panic!("missing rendered label {target}"))
		.1
		.center()
}

/// A thread's starter shows its poll outside the poll's channel, where no request can be sent.
#[test]
fn poll_outside_the_open_channel_cannot_show_results() {
	let (state, mut message) = fixture();
	message.channel = model::Id(message.channel.0 + 1);
	let ctx = context(false);
	let mut cards = Cards::default();
	let (_, _, text) = card_frame(&ctx, &mut cards, &state, &message, 500.0, vec![]);
	let show = position(&text, "Show results");
	let (action, _, _) = card_frame(&ctx, &mut cards, &state, &message, 500.0, click(show));
	assert!(action.is_none());
	let (_, _, text) = card_frame(&ctx, &mut cards, &state, &message, 500.0, vec![]);
	position(&text, "Show results");
}

#[test]
fn selection_preview_and_pending_cards_preserve_vote_actions() {
	let (mut state, mut message) = fixture();
	let ctx = context(false);
	let mut cards = Cards::default();
	let (_, _, text) = card_frame(&ctx, &mut cards, &state, &message, 500.0, vec![]);
	let (action, _, _) = card_frame(
		&ctx,
		&mut cards,
		&state,
		&message,
		500.0,
		click(position(&text, "Minecraft")),
	);
	assert!(action.is_none());
	assert_eq!(cards.selection.as_ref().unwrap().2, vec![1]);
	let (_, _, text) = card_frame(&ctx, &mut cards, &state, &message, 500.0, vec![]);
	card_frame(
		&ctx,
		&mut cards,
		&state,
		&message,
		500.0,
		click(position(&text, "Stardew Valley")),
	);
	assert_eq!(cards.selection.as_ref().unwrap().2, vec![2]);
	let (_, _, text) = card_frame(&ctx, &mut cards, &state, &message, 500.0, vec![]);
	let (action, _, _) = card_frame(
		&ctx,
		&mut cards,
		&state,
		&message,
		500.0,
		click(position(&text, "Show results")),
	);
	assert!(matches!(action, Some(Action::Read)));
	let (_, _, text) = card_frame(&ctx, &mut cards, &state, &message, 500.0, vec![]);
	let (action, _, _) = card_frame(
		&ctx,
		&mut cards,
		&state,
		&message,
		500.0,
		click(position(&text, "Back to voting")),
	);
	assert!(action.is_none());
	assert_eq!(cards.selection.as_ref().unwrap().2, vec![2]);
	state.polls.pending = Some((message.channel, Some(message.id), 1));
	let (_, _, text) = card_frame(&ctx, &mut cards, &state, &message, 500.0, vec![]);
	let (action, _, _) = card_frame(
		&ctx,
		&mut cards,
		&state,
		&message,
		500.0,
		click(position(&text, "Vote")),
	);
	assert!(action.is_none());
	state.polls.pending = None;
	let (_, _, text) = card_frame(&ctx, &mut cards, &state, &message, 500.0, vec![]);
	let (action, _, _) = card_frame(
		&ctx,
		&mut cards,
		&state,
		&message,
		500.0,
		click(position(&text, "Vote")),
	);
	assert!(matches!(action, Some(Action::Vote(ids)) if ids == vec![2]));
	message.poll.as_mut().unwrap().answers[1].me = true;
	let (_, _, text) = card_frame(&ctx, &mut cards, &state, &message, 500.0, vec![]);
	let (action, _, _) = card_frame(
		&ctx,
		&mut cards,
		&state,
		&message,
		500.0,
		click(position(&text, "Remove Vote")),
	);
	assert!(matches!(action, Some(Action::Vote(ids)) if ids.is_empty()));
	let selection = cards.selection.as_ref().unwrap();
	assert!(selection.2.is_empty() && !selection.3);
}

#[test]
fn result_rows_open_voters_without_voting() {
	let (state, mut message) = fixture();
	let poll = message.poll.as_mut().unwrap();
	poll.results_known = true;
	poll.answers[0].votes = 2;
	let ctx = context(false);
	let mut cards = Cards::default();
	// Before voting a row only selects.
	let (_, _, text) = card_frame(&ctx, &mut cards, &state, &message, 500.0, vec![]);
	let (action, _, _) = card_frame(
		&ctx,
		&mut cards,
		&state,
		&message,
		500.0,
		click(position(&text, "Minecraft")),
	);
	assert!(action.is_none());
	assert_eq!(cards.selection.as_ref().unwrap().2, vec![1]);
	assert_eq!(cards.voters, None);
	// Its footer count is the way to the voters without voting.
	let (_, _, text) = card_frame(&ctx, &mut cards, &state, &message, 500.0, vec![]);
	// Built by the card's own helper: Fluent wraps the number in isolation marks.
	let votes = vote_label(2);
	let count = text
		.iter()
		.find(|(label, _)| label.starts_with(&votes))
		.expect("footer vote count")
		.1;
	let (action, _, _) = card_frame(
		&ctx,
		&mut cards,
		&state,
		&message,
		500.0,
		click(count.left_center() + Vec2::new(8.0, 0.0)),
	);
	assert!(action.is_none());
	assert_eq!(cards.voters.take(), Some((message.id, 1)));
	// In results a row opens that answer's voters and never votes.
	message.poll.as_mut().unwrap().answers[0].me = true;
	let (_, _, text) = card_frame(&ctx, &mut cards, &state, &message, 500.0, vec![]);
	let (action, _, _) = card_frame(
		&ctx,
		&mut cards,
		&state,
		&message,
		500.0,
		click(position(&text, "Minecraft")),
	);
	assert!(action.is_none());
	assert_eq!(cards.voters.take(), Some((message.id, 1)));
}

#[test]
fn an_open_voter_list_closes_when_its_poll_is_deleted() {
	let (mut state, mut message) = fixture();
	let poll = message.poll.as_mut().unwrap();
	poll.results_known = true;
	poll.answers[0].votes = 1;
	state.timeline.clear();
	state.timeline.insert(message.clone(), true, false).unwrap();
	assert!(state.request_poll_voters(message.id, 1).is_some());
	let ctx = context(false);
	let mut commands = Vec::new();
	let mut frame = |state: &mut State| {
		let output = ctx.run_ui(input(Vec2::new(900.0, 700.0), vec![]), |ui| {
			show_voters(ui.ctx(), state, &mut Avatars::default(), &mut commands);
		});
		output.drop_without_applying_deltas();
	};
	frame(&mut state);
	assert!(state.polls.voters.is_some());
	state.timeline.delete(message.id).unwrap();
	frame(&mut state);
	assert!(state.polls.voters.is_none());
}

#[test]
fn a_voter_list_cut_at_the_byte_limit_says_so() {
	let (mut state, mut message) = fixture();
	let poll = message.poll.as_mut().unwrap();
	poll.results_known = true;
	poll.answers[0].votes = 3;
	state.timeline.clear();
	state.timeline.insert(message.clone(), true, false).unwrap();
	let Some(client_core::Command::PollVoters(read)) = state.request_poll_voters(message.id, 1)
	else {
		panic!("no voters request")
	};
	// Two of these fit in 256 KiB and the third does not. Usernames are not drawn here.
	let users = (1..=3)
		.map(|id| {
			let mut user = message.author.clone();
			user.id = model::Id(id);
			user.username = Some("x".repeat(100 * 1024).into());
			user
		})
		.collect();
	state.apply(client_core::Envelope {
		generation: state.generation,
		event: client_core::Event::PollVoters(client_core::polls::VotersPage {
			channel: read.channel,
			message: read.message,
			answer: read.answer,
			request: read.request,
			result: Ok(users),
		}),
	});
	assert_eq!(state.polls.voters.as_ref().unwrap().users.len(), 2);
	let ctx = context(false);
	let mut text = Vec::new();
	// The first frame of a dialog only measures it.
	for _ in 0..3 {
		let output = ctx.run_ui(input(Vec2::new(900.0, 700.0), vec![]), |ui| {
			show_voters(
				ui.ctx(),
				&mut state,
				&mut Avatars::default(),
				&mut Vec::new(),
			);
		});
		text.clear();
		for shape in &output.shapes {
			labels(&shape.shape, shape.clip_rect, &mut text);
		}
		output.drop_without_applying_deltas();
	}
	let notice = crate::i18n::translate("reactions-show-users-too-long");
	assert!(text.iter().any(|(label, _)| *label == notice));
}

#[test]
fn a_voter_list_offers_paging_only_while_its_poll_is_readable() {
	let (mut state, mut message) = fixture();
	let poll = message.poll.as_mut().unwrap();
	poll.results_known = true;
	poll.answers[0].votes = 1;
	state.timeline.clear();
	state.timeline.insert(message.clone(), true, false).unwrap();
	let Some(client_core::Command::PollVoters(read)) = state.request_poll_voters(message.id, 1)
	else {
		panic!("no voters request")
	};
	state.apply(client_core::Envelope {
		generation: state.generation,
		event: client_core::Event::PollVoters(client_core::polls::VotersPage {
			channel: read.channel,
			message: read.message,
			answer: read.answer,
			request: read.request,
			result: Err(client_core::auth::Failure::Network),
		}),
	});
	let ctx = context(false);
	ctx.enable_accesskit();
	let label = crate::i18n::translate("reactions-show-users-retry");
	for (freshness, connected) in [
		(model::Freshness::Fresh, true),
		(model::Freshness::Stale, true),
		(model::Freshness::Fresh, false),
	] {
		state.freshness = freshness;
		state.gateway_connected = connected;
		let mut disabled = None;
		// The first frame of a dialog only measures it.
		for _ in 0..3 {
			let output = ctx.run_ui(input(Vec2::new(900.0, 700.0), vec![]), |ui| {
				show_voters(
					ui.ctx(),
					&mut state,
					&mut Avatars::default(),
					&mut Vec::new(),
				);
			});
			disabled = output
				.platform_output
				.accesskit_update
				.iter()
				.flat_map(|update| update.nodes.iter())
				.find(|(_, node)| {
					node.role() == egui::accesskit::Role::Button
						&& node.label() == Some(label.as_str())
				})
				.map(|(_, node)| node.is_disabled());
			output.drop_without_applying_deltas();
		}
		let readable = connected && freshness == model::Freshness::Fresh;
		assert_eq!(disabled, Some(!readable));
	}
}

#[test]
fn creator_forwards_hide_nitro_emojis_to_its_picker() {
	let (mut state, _) = fixture();
	let channel = state.selected.unwrap();
	let ctx = context(false);
	let mut avatars = Avatars::default();
	let mut creator = Creator::default();
	creator.open(&state, channel);
	for hide in [true, false] {
		let output = ctx.run_ui(input(Vec2::new(640.0, 640.0), vec![]), |_| {
			assert!(creator.show(&ctx, &mut state, &mut avatars, hide).is_none());
		});
		output.drop_without_applying_deltas();
		assert_eq!(creator.picker.hide_nitro_emojis, hide);
	}
}
