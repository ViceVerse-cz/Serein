use super::*;

fn state() -> State {
	let mut owner = test_support::message(1, Id(10)).author;
	owner.id = Id(1);
	State {
		user: Some(owner),
		auth: client_core::auth::AuthState::Authenticated,
		gateway_connected: true,
		freshness: Freshness::Fresh,
		selected: Some(Id(10)),
		channels: vec![model::Channel {
			user_limit: None,
			bitrate: None,
			topic: None,
			slowmode: 0,
			id: Id(10),
			guild: None,
			parent_id: None,
			position: 0,
			name: "Synthetic search conversation".into(),
			kind: 1,
			recipients: vec![test_support::message(2, Id(10)).author],
			icon: None,
			obfuscated: false,
			member_list_id: None,
			tags: None,
			message_count: None,
			last_message: None,
			owner: None,
		}],
		..State::default()
	}
}
fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
	egui::Event::Key {
		key,
		physical_key: None,
		pressed: true,
		repeat: false,
		modifiers,
	}
}
fn primary() -> egui::Modifiers {
	egui::Modifiers {
		command: true,
		ctrl: !cfg!(target_os = "macos"),
		mac_cmd: cfg!(target_os = "macos"),
		..Default::default()
	}
}
fn frame(
	ctx: &egui::Context,
	view: &mut MessagingUi,
	state: &mut State,
	events: Vec<egui::Event>,
	pane: bool,
	modal: bool,
) -> (Vec<Command>, Vec<(String, egui::Rect)>) {
	frame_with_width(ctx, view, state, events, pane, modal, 420.0)
}
fn frame_with_width(
	ctx: &egui::Context,
	view: &mut MessagingUi,
	state: &mut State,
	events: Vec<egui::Event>,
	pane: bool,
	modal: bool,
	pane_width: f32,
) -> (Vec<Command>, Vec<(String, egui::Rect)>) {
	let mut commands = Vec::new();
	let output = ctx.run_ui(
		egui::RawInput {
			screen_rect: Some(egui::Rect::from_min_size(
				egui::Pos2::ZERO,
				if pane {
					egui::vec2(pane_width, 700.0)
				} else {
					egui::vec2(1200.0, 800.0)
				},
			)),
			events,
			..Default::default()
		},
		|ui| {
			if modal {
				egui::Modal::new(egui::Id::unique("synthetic-search-guard")).show(ctx, |ui| {
					ui.label("Synthetic confirmation");
				});
			}
			if pane {
				view.search.sync(ctx, state, &mut commands, true);
				view.search.pane(
					ui,
					state,
					&mut commands,
					&mut view.avatars,
					search::MediaUi {
						download: &mut view.timeline.download,
						audio: &mut view.timeline.audio,
						video: &mut view.timeline.video,
					},
					&mut view.profile,
				);
			} else {
				commands.extend(view.show(ui, state));
			}
		},
	);
	fn collect(shape: &egui::Shape, labels: &mut Vec<(String, egui::Rect)>) {
		match shape {
			egui::Shape::Text(text) => labels.push((
				text.galley.text().to_owned(),
				egui::Rect::from_min_size(text.pos, text.galley.size()),
			)),
			egui::Shape::Vec(shapes) => {
				for shape in shapes {
					collect(shape, labels);
				}
			}
			_ => {}
		}
	}
	let mut labels = Vec::new();
	for shape in &output.shapes {
		collect(&shape.shape, &mut labels);
	}
	output.drop_without_applying_deltas();
	ctx.input_mut(|input| input.keys_down.clear());
	(commands, labels)
}
fn page(state: &mut State, total: u64) {
	page_with(state, total, "Synthetic result to revisit");
}
fn page_with(state: &mut State, total: u64, excerpt: &str) {
	let request = state.search.as_ref().unwrap().request;
	state.apply_search(
		Id(10),
		request,
		Ok(client_core::search::Outcome::Page(model::SearchPage {
			hits: vec![model::SearchHit {
				id: Id(90),
				channel: Id(10),
				author: test_support::message(90, Id(10)).author,
				mentions: vec![],
				excerpt: excerpt.into(),
				attachments: vec![],
				embeds: vec![],
				forwarded: false,
				forward_origin: None,
			}],
			total,
			partial: false,
			pin_cursor: None,
		})),
	);
}
fn click(
	ctx: &egui::Context,
	view: &mut MessagingUi,
	state: &mut State,
	point: egui::Pos2,
) -> Vec<Command> {
	let mut commands = Vec::new();
	for pressed in [true, false] {
		commands.extend(
			frame(
				ctx,
				view,
				state,
				vec![
					egui::Event::PointerMoved(point),
					egui::Event::PointerButton {
						pos: point,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					},
				],
				true,
				false,
			)
			.0,
		);
	}
	commands
}

#[test]
fn server_list_shortcut_works_while_typing_and_keeps_the_saved_width() {
	let ctx = egui::Context::default();
	let mut state = state();
	let mut view = MessagingUi::default();
	let toggle = key(
		egui::Key::S,
		egui::Modifiers {
			shift: !cfg!(target_os = "macos"),
			alt: cfg!(target_os = "macos"),
			..primary()
		},
	);
	// Hiding the rail widens the list by the rail's width, but the saved width stays the same.
	for saved in [240, 190] {
		view.reading_preferences.sidebar_width = saved;
		for _ in 0..3 {
			frame(&ctx, &mut view, &mut state, vec![], false, false);
		}
		frame(
			&ctx,
			&mut view,
			&mut state,
			vec![egui::Event::Text("Draft".into())],
			false,
			false,
		);
		for hidden in [true, false] {
			frame(
				&ctx,
				&mut view,
				&mut state,
				vec![toggle.clone()],
				false,
				false,
			);
			assert_eq!(view.hide_server_list, hidden);
			for _ in 0..3 {
				frame(&ctx, &mut view, &mut state, vec![], false, false);
			}
			assert_eq!(
				view.reading_preferences.sidebar_width, saved,
				"showing or hiding the rail never rewrites the saved width"
			);
		}
		assert_eq!(state.drafts.remove(&Id(10)).as_deref(), Some("Draft"));
	}
}

#[test]
fn conversation_search_shortcut_focuses_from_composer_and_preserves_results() {
	let ctx = egui::Context::default();
	let mut state = state();
	let mut view = MessagingUi::default();
	for _ in 0..3 {
		frame(&ctx, &mut view, &mut state, vec![], false, false);
	}
	frame(
		&ctx,
		&mut view,
		&mut state,
		vec![egui::Event::Text("Draft stays".into())],
		false,
		false,
	);
	assert_eq!(
		state.drafts.get(&Id(10)).map(String::as_str),
		Some("Draft stays")
	);
	frame(
		&ctx,
		&mut view,
		&mut state,
		vec![key(egui::Key::F, primary())],
		false,
		false,
	);
	assert!(view.search.open);
	frame(
		&ctx,
		&mut view,
		&mut state,
		vec![egui::Event::Text("needle".into())],
		false,
		false,
	);
	let (commands, _) = frame(
		&ctx,
		&mut view,
		&mut state,
		vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
		false,
		false,
	);
	assert!(commands.iter().any(|command| matches!(command, Command::Search { channel: Id(10), guild: None, query, offset: 0, .. } if query == "needle")));
	assert!(
		!commands
			.iter()
			.any(|command| matches!(command, Command::Send { .. }))
	);
	page(&mut state, 75);
	state.request_search_page(1).unwrap();
	page(&mut state, 75);
	let request = state.search.as_ref().unwrap().request;
	frame(
		&ctx,
		&mut view,
		&mut state,
		vec![key(egui::Key::F, primary())],
		false,
		false,
	);
	let search = state.search.as_ref().unwrap();
	assert_eq!(
		(search.request, search.offset, search.query.as_str()),
		(request, 25, "needle")
	);
	assert_eq!(search.page.as_ref().unwrap().hits[0].id, Id(90));
	assert_eq!(state.drafts[&Id(10)], "Draft stays");
}

#[test]
fn conversation_search_shortcut_respects_guards_and_remapping() {
	for guard in 0..4 {
		let ctx = egui::Context::default();
		let mut state = state();
		let mut view = MessagingUi::default();
		frame(&ctx, &mut view, &mut state, vec![], false, false);
		view.settings.open = guard == 0;
		view.ime_active = guard == 1;
		if guard == 3 {
			frame(&ctx, &mut view, &mut state, vec![], false, true);
		}
		let mut events = vec![key(egui::Key::F, primary())];
		if guard == 2 {
			events.insert(
				0,
				egui::Event::Ime(egui::ImeEvent::Preedit {
					text: "語".into(),
					active_range_chars: None,
				}),
			);
		}
		frame(&ctx, &mut view, &mut state, events, false, guard == 3);
		assert!(!view.search.open, "guard {guard} opened background search");
		assert!(state.search.is_none());
	}
	let ctx = egui::Context::default();
	let mut state = state();
	let mut view = MessagingUi::default();
	view.keybinds.search_conversation = model::KeyChord::new("J", model::keybinds::PRIMARY);
	frame(&ctx, &mut view, &mut state, vec![], false, false);
	frame(
		&ctx,
		&mut view,
		&mut state,
		vec![key(egui::Key::F, primary())],
		false,
		false,
	);
	assert!(!view.search.open);
	frame(
		&ctx,
		&mut view,
		&mut state,
		vec![key(egui::Key::J, primary())],
		false,
		false,
	);
	assert!(view.search.open);
	let ctx = egui::Context::default();
	let mut state = self::state();
	let mut view = MessagingUi::default();
	frame(&ctx, &mut view, &mut state, vec![], false, false);
	frame(
		&ctx,
		&mut view,
		&mut state,
		vec![
			egui::Event::Ime(egui::ImeEvent::Preedit {
				text: String::new(),
				active_range_chars: None,
			}),
			key(egui::Key::F, primary()),
		],
		false,
		false,
	);
	assert!(
		view.search.open,
		"idle IME must not block the search shortcut"
	);
}

#[test]
fn result_jump_and_numeric_pager_keep_scope_and_allow_explicit_retry() {
	let ctx = egui::Context::default();
	let mut state = state();
	let mut view = MessagingUi::default();
	view.search
		.open_extension(Id(10), false, Some("needle".into()));
	state.request_search("needle".into(), None).unwrap();
	page(&mut state, 75);
	let request = state.search.as_ref().unwrap().request;
	let mut labels = Vec::new();
	for _ in 0..3 {
		labels = frame(&ctx, &mut view, &mut state, vec![], true, false).1;
	}
	let result = labels
		.iter()
		.find(|(text, _)| text == "Synthetic result to revisit")
		.unwrap()
		.1;
	// Hovering the result exposes its explicit jump control above the selectable text.
	let labels = frame(
		&ctx,
		&mut view,
		&mut state,
		vec![egui::Event::PointerMoved(result.center())],
		true,
		false,
	)
	.1;
	let jump = labels
		.iter()
		.find(|(text, _)| text == "Jump")
		.unwrap()
		.1
		.center();
	let commands = click(&ctx, &mut view, &mut state, jump);
	assert!(commands.iter().any(|command| matches!(
		command,
		Command::History {
			channel: Id(10),
			before: Some(Id(91)),
			..
		}
	)));
	assert!(view.search.open);
	assert_eq!(state.search.as_ref().unwrap().request, request);
	assert_eq!(state.search.as_ref().unwrap().query, "needle");
	let page_button = |labels: &[(String, egui::Rect)], page: &str| {
		labels
			.iter()
			.find(|(text, _)| text == page)
			.unwrap_or_else(|| panic!("page {page} in {labels:?}"))
			.1
			.center()
	};
	let labels = frame(&ctx, &mut view, &mut state, vec![], true, false).1;
	let loaded = page_button(&labels, "1");
	let commands = click(&ctx, &mut view, &mut state, page_button(&labels, "3"));
	assert!(commands.iter().any(|command| matches!(command, Command::Search { channel: Id(10), query, before: None, offset: 50, .. } if query == "needle")));
	// The next page has no results yet; the pager must stay at the pane's foot.
	let labels = frame(&ctx, &mut view, &mut state, vec![], true, false).1;
	let loading = page_button(&labels, "1");
	assert!(
		(loading.y - loaded.y).abs() < 1.0 && loaded.y > 600.0,
		"pager moved from {loaded:?} to {loading:?} while the page loaded"
	);
	let loading_request = state.search.as_ref().unwrap().request;
	let commands = frame(
		&ctx,
		&mut view,
		&mut state,
		vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
		true,
		false,
	)
	.0;
	assert!(
		!commands
			.iter()
			.any(|command| matches!(command, Command::Search { .. }))
	);
	state.apply_search(
		Id(10),
		loading_request,
		Err(client_core::auth::Failure::Network),
	);
	let labels = frame(&ctx, &mut view, &mut state, vec![], true, false).1;
	let commands = click(&ctx, &mut view, &mut state, page_button(&labels, "2"));
	assert!(
		commands
			.iter()
			.any(|command| matches!(command, Command::Search { offset: 25, .. }))
	);
	page(&mut state, 75);
	for dark in [false, true] {
		ctx.set_visuals(if dark {
			egui::Visuals::dark()
		} else {
			egui::Visuals::light()
		});
		for width in [200.0, 220.0] {
			let mut labels = Vec::new();
			for _ in 0..3 {
				labels =
					frame_with_width(&ctx, &mut view, &mut state, vec![], true, false, width).1;
			}
			let pager: Vec<_> = labels
				.iter()
				.filter(|(text, _)| matches!(text.as_str(), "1" | "2" | "3"))
				.collect();
			assert_eq!(pager.len(), 3, "every page stays visible: {labels:?}");
			assert!(
				pager.iter().all(|(_, rect)| rect.left() >= 0.0
					&& rect.right() <= width
					&& rect.bottom() <= 700.0),
				"pager exceeds {width}px pane: {pager:?}"
			);
		}
	}
}

/// One results-pane frame that returns the drawn text and the text it copied.
fn pane_frame(
	ctx: &egui::Context,
	view: &mut MessagingUi,
	state: &mut State,
	events: Vec<egui::Event>,
) -> (Vec<(String, egui::Rect)>, Vec<String>) {
	let mut commands = Vec::new();
	let output = ctx.run_ui(
		egui::RawInput {
			screen_rect: Some(egui::Rect::from_min_size(
				egui::Pos2::ZERO,
				egui::vec2(420.0, 700.0),
			)),
			events,
			..Default::default()
		},
		|ui| {
			view.search.sync(ctx, state, &mut commands, true);
			view.search.pane(
				ui,
				state,
				&mut commands,
				&mut view.avatars,
				search::MediaUi {
					download: &mut view.timeline.download,
					audio: &mut view.timeline.audio,
					video: &mut view.timeline.video,
				},
				&mut view.profile,
			);
		},
	);
	let copied = output
		.platform_output
		.commands
		.iter()
		.filter_map(|command| match command {
			egui::OutputCommand::CopyText(text) => Some(text.clone()),
			_ => None,
		})
		.collect();
	let mut labels = Vec::new();
	let mut stack: Vec<_> = output.shapes.iter().map(|clipped| &clipped.shape).collect();
	while let Some(shape) = stack.pop() {
		match shape {
			egui::Shape::Text(text) => labels.push((
				text.galley.text().to_owned(),
				egui::Rect::from_min_size(text.pos, text.galley.size()),
			)),
			egui::Shape::Vec(shapes) => stack.extend(shapes),
			_ => {}
		}
	}
	output.drop_without_applying_deltas();
	(labels, copied)
}

/// Checks that right-clicking a result opens its menu, that each copy entry copies the
/// result's text, ID or link, and that a plugin message action is requested for that message.
#[test]
fn result_context_menu_copies_and_offers_plugin_message_actions() {
	let ctx = egui::Context::default();
	let mut state = state();
	let mut view = MessagingUi::default();
	view.search
		.open_extension(Id(10), false, Some("needle".into()));
	state.request_search("needle".into(), None).unwrap();
	page(&mut state, 1);
	let plugin = crate::extensions_ui::MenuAction {
		plugin: "synthetic.words".into(),
		plugin_name: "Synthetic".into(),
		action: "count".into(),
		label: "Count words".into(),
		icon: None,
		slot: None,
		menu: None,
		toggle: false,
		icon_on: None,
		needs_draft: false,
	};
	view.search.extension_actions = std::sync::Arc::new(vec![plugin.clone()]);
	let mut labels = Vec::new();
	for _ in 0..3 {
		labels = pane_frame(&ctx, &mut view, &mut state, vec![]).0;
	}
	let result = labels
		.iter()
		.find(|(text, _)| text == "Synthetic result to revisit")
		.expect("result is drawn")
		.1;
	// The card's own background, right of the excerpt, receives the secondary click.
	let card = egui::pos2(result.right() + 8.0, result.center().y);
	let press = |button, at: egui::Pos2| {
		[true, false]
			.into_iter()
			.map(|pressed| egui::Event::PointerButton {
				pos: at,
				button,
				pressed,
				modifiers: egui::Modifiers::NONE,
			})
			.collect::<Vec<_>>()
	};
	let open = |view: &mut MessagingUi, state: &mut State| {
		// A menu closed by the last click still counts as open for one frame.
		pane_frame(&ctx, view, state, vec![]);
		let mut events = vec![egui::Event::PointerMoved(card)];
		events.extend(press(egui::PointerButton::Secondary, card));
		pane_frame(&ctx, view, state, events);
		pane_frame(&ctx, view, state, vec![]).0
	};
	let entry = |labels: &[(String, egui::Rect)], key: &str| {
		let label = crate::i18n::translate(key);
		labels
			.iter()
			.find(|(text, _)| *text == label)
			.unwrap_or_else(|| panic!("{label} in menu"))
			.1
			.center()
	};
	for (key, expected) in [
		(
			"message-menu-copy",
			"Synthetic result to revisit".to_owned(),
		),
		("timeline-message-actions-copy-message-id", "90".to_owned()),
		(
			"timeline-message-actions-copy-message-link",
			"https://discord.com/channels/@me/10/90".to_owned(),
		),
	] {
		let labels = open(&mut view, &mut state);
		let (_, copied) = pane_frame(
			&ctx,
			&mut view,
			&mut state,
			press(egui::PointerButton::Primary, entry(&labels, key)),
		);
		assert_eq!(copied, vec![expected], "{key}");
	}
	assert!(view.search.extension_request.is_none());
	let labels = open(&mut view, &mut state);
	let submenu = entry(&labels, "timeline-message-actions-extensions");
	let mut events = vec![egui::Event::PointerMoved(submenu)];
	events.extend(press(egui::PointerButton::Primary, submenu));
	let mut labels = pane_frame(&ctx, &mut view, &mut state, events).0;
	// Grouped plugins sit under their own name inside "Extensions".
	for _ in 0..3 {
		if labels.iter().any(|(text, _)| *text == plugin.plugin_name) {
			break;
		}
		labels = pane_frame(&ctx, &mut view, &mut state, vec![]).0;
	}
	let group = labels
		.iter()
		.find(|(text, _)| *text == plugin.plugin_name)
		.expect("plugin listed by name")
		.1
		.center();
	let mut events = vec![egui::Event::PointerMoved(group)];
	events.extend(press(egui::PointerButton::Primary, group));
	labels = pane_frame(&ctx, &mut view, &mut state, events).0;
	for _ in 0..3 {
		if labels.iter().any(|(text, _)| *text == plugin.label) {
			break;
		}
		labels = pane_frame(&ctx, &mut view, &mut state, vec![]).0;
	}
	let item = labels
		.iter()
		.find(|(text, _)| *text == plugin.label)
		.expect("plugin action listed")
		.1
		.center();
	pane_frame(
		&ctx,
		&mut view,
		&mut state,
		press(egui::PointerButton::Primary, item),
	);
	let (action, text, target) = view
		.search
		.extension_request
		.clone()
		.expect("plugin action requested");
	// A full client frame hands the request to the plugin host with the message's IDs.
	frame(&ctx, &mut view, &mut state, vec![], false, false);
	assert!(view.search.extension_request.is_none());
	let [crate::extensions_ui::ExtensionRequest::Invoke { id, invocation, .. }] =
		view.extensions.requests.as_slice()
	else {
		panic!("one plugin invocation queued")
	};
	assert_eq!(id, "synthetic.words");
	assert_eq!(invocation.action, "count");
	assert_eq!(
		invocation.selected_message.as_deref(),
		Some("Synthetic result to revisit")
	);
	let reference = invocation.selected_message_ref.as_deref().unwrap();
	assert_eq!(
		(reference.channel_id.as_str(), reference.message_id.as_str()),
		("10", "90")
	);
	assert_eq!(reference.guild_id, None);
	assert_eq!(
		(action.plugin, action.action),
		(plugin.plugin.clone(), plugin.action.clone())
	);
	assert_eq!(text, "Synthetic result to revisit");
	assert_eq!(
		(target.channel, target.message, target.author),
		(Id(10), Id(90), test_support::message(90, Id(10)).author.id)
	);
}

/// Checks that a primary click on a result never opens its menu, and that a result shown only
/// as the preview-limit notice offers its link and ID but no text copy or plugin actions.
#[test]
fn result_menu_withholds_text_actions_for_the_preview_notice() {
	let ctx = egui::Context::default();
	let mut state = state();
	let mut view = MessagingUi::default();
	view.search
		.open_extension(Id(10), false, Some("needle".into()));
	state.request_search("needle".into(), None).unwrap();
	page_with(&mut state, 1, model::PREVIEW_LIMIT_NOTICE);
	view.search.extension_actions = std::sync::Arc::new(vec![crate::extensions_ui::MenuAction {
		plugin: "synthetic.words".into(),
		plugin_name: "Synthetic".into(),
		action: "count".into(),
		label: "Count words".into(),
		icon: None,
		slot: None,
		menu: None,
		toggle: false,
		icon_on: None,
		needs_draft: false,
	}]);
	let mut labels = Vec::new();
	for _ in 0..3 {
		labels = pane_frame(&ctx, &mut view, &mut state, vec![]).0;
	}
	let result = labels
		.iter()
		.find(|(text, _)| text == model::PREVIEW_LIMIT_NOTICE)
		.expect("notice is drawn")
		.1;
	let card = egui::pos2(result.right() + 8.0, result.center().y);
	let press = |button| {
		let mut events = vec![egui::Event::PointerMoved(card)];
		events.extend([true, false].map(|pressed| egui::Event::PointerButton {
			pos: card,
			button,
			pressed,
			modifiers: egui::Modifiers::NONE,
		}));
		events
	};
	let id_label = crate::i18n::translate("timeline-message-actions-copy-message-id");
	let has = |labels: &[(String, egui::Rect)], key: &str| {
		let label = crate::i18n::translate(key);
		labels.iter().any(|(text, _)| *text == label)
	};
	pane_frame(
		&ctx,
		&mut view,
		&mut state,
		press(egui::PointerButton::Primary),
	);
	let labels = pane_frame(&ctx, &mut view, &mut state, vec![]).0;
	assert!(
		!labels.iter().any(|(text, _)| *text == id_label),
		"a primary click does not open the menu"
	);
	pane_frame(
		&ctx,
		&mut view,
		&mut state,
		press(egui::PointerButton::Secondary),
	);
	let labels = pane_frame(&ctx, &mut view, &mut state, vec![]).0;
	assert!(has(&labels, "timeline-message-actions-copy-message-id"));
	assert!(has(&labels, "timeline-message-actions-copy-message-link"));
	assert!(
		!has(&labels, "message-menu-copy"),
		"the notice is not copied as the message"
	);
	assert!(
		!has(&labels, "timeline-message-actions-extensions"),
		"plugins never receive the notice as message text"
	);
}

/// Checks that a text selection dragged in a result counts as that result's selection, which
/// its menu may copy, and not as a selection of any other item.
#[test]
fn a_selection_belongs_to_the_result_it_was_made_in() {
	let ctx = egui::Context::default();
	// The client's style installs the selection pointer that records where a range began.
	crate::design::apply(&ctx);
	let mut state = state();
	let mut view = MessagingUi::default();
	view.search
		.open_extension(Id(10), false, Some("needle".into()));
	state.request_search("needle".into(), None).unwrap();
	page(&mut state, 1);
	let mut labels = Vec::new();
	for _ in 0..3 {
		labels = pane_frame(&ctx, &mut view, &mut state, vec![]).0;
	}
	let text = labels
		.iter()
		.find(|(text, _)| text == "Synthetic result to revisit")
		.expect("result is drawn")
		.1;
	let (start, end) = (
		egui::pos2(text.left() + 1.0, text.center().y),
		egui::pos2(text.right() - 1.0, text.center().y),
	);
	let button = |at: egui::Pos2, button, pressed| egui::Event::PointerButton {
		pos: at,
		button,
		pressed,
		modifiers: egui::Modifiers::NONE,
	};
	for events in [
		vec![
			egui::Event::PointerMoved(start),
			button(start, egui::PointerButton::Primary, true),
		],
		vec![egui::Event::PointerMoved(text.center())],
		vec![egui::Event::PointerMoved(end)],
		vec![button(end, egui::PointerButton::Primary, false)],
	] {
		pane_frame(&ctx, &mut view, &mut state, events);
	}
	assert!(
		crate::select::has_selection(&ctx),
		"the result text is selected"
	);
	assert!(crate::select::has_selection_in(&ctx, text.expand(4.0)));
	let elsewhere = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(4.0, 4.0));
	assert!(
		!crate::select::has_selection_in(&ctx, elsewhere),
		"the selection does not belong to another item"
	);
}

const THREAD: Id = Id(9100);

/// One full client frame at `width`, returning the accessibility nodes it drew.
fn shell_frame(
	ctx: &egui::Context,
	view: &mut MessagingUi,
	state: &mut State,
	width: f32,
	events: Vec<egui::Event>,
) -> Vec<egui::accesskit::Node> {
	let output = ctx.run_ui(
		egui::RawInput {
			screen_rect: Some(egui::Rect::from_min_size(
				egui::Pos2::ZERO,
				egui::vec2(width, 700.0),
			)),
			events,
			..Default::default()
		},
		|ui| {
			view.show(ui, state);
		},
	);
	let nodes = output
		.platform_output
		.accesskit_update
		.iter()
		.flat_map(|update| update.nodes.iter())
		.map(|(_, node)| node.clone())
		.collect();
	output.drop_without_applying_deltas();
	ctx.input_mut(|input| input.keys_down.clear());
	nodes
}

fn button<'a>(nodes: &'a [egui::accesskit::Node], key: &str) -> Option<&'a egui::accesskit::Node> {
	let label = crate::i18n::translate(key);
	nodes.iter().find(|node| {
		node.role() == egui::accesskit::Role::Button && node.label() == Some(label.as_str())
	})
}

fn search_field_value(nodes: &[egui::accesskit::Node]) -> Option<&str> {
	let label = crate::i18n::translate("search-pane-search-this-conversation");
	nodes
		.iter()
		.find(|node| {
			node.role() == egui::accesskit::Role::TextInput && node.label() == Some(label.as_str())
		})
		.and_then(|node| node.value())
}

/// A settled client whose open conversation is a thread of a text channel.
fn thread_client(width: f32) -> (egui::Context, MessagingUi, State) {
	let mut state = test_support::demo_state();
	state.auth = client_core::auth::AuthState::Authenticated;
	state.gateway_connected = true;
	let mut thread = state.channel(Id(20)).unwrap().clone();
	thread.id = THREAD;
	thread.parent_id = Some(Id(20));
	thread.kind = 11;
	thread.name = "synthetic-thread".into();
	thread.member_list_id = None;
	state.channels.push(thread);
	state.invalidate_navigation();
	state.select(THREAD);
	state.freshness = Freshness::Fresh;
	let ctx = egui::Context::default();
	ctx.enable_accesskit();
	let mut view = MessagingUi::default();
	for _ in 0..4 {
		shell_frame(&ctx, &mut view, &mut state, width, vec![]);
	}
	assert_eq!(state.selected, Some(THREAD));
	assert!(state.can_search());
	assert!(view.split.pair().is_some_and(|pair| pair.thread == THREAD));
	(ctx, view, state)
}

#[test]
fn narrow_thread_header_search_accepts_typing() {
	let (ctx, mut view, mut state) = thread_client(600.0);
	let nodes = shell_frame(&ctx, &mut view, &mut state, 600.0, vec![]);
	assert!(
		button(&nodes, "split-more").is_none(),
		"no split at this width"
	);
	let bounds = button(&nodes, "search-conversation")
		.and_then(|node| node.bounds())
		.expect("the header draws the search icon");
	let icon = egui::pos2(
		((bounds.x0 + bounds.x1) / 2.0) as f32,
		((bounds.y0 + bounds.y1) / 2.0) as f32,
	);
	for pressed in [true, false] {
		shell_frame(
			&ctx,
			&mut view,
			&mut state,
			600.0,
			vec![
				egui::Event::PointerMoved(icon),
				egui::Event::PointerButton {
					pos: icon,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: egui::Modifiers::NONE,
				},
			],
		);
	}
	assert!(view.search.open, "the click opens search");
	for _ in 0..2 {
		shell_frame(&ctx, &mut view, &mut state, 600.0, vec![]);
	}
	shell_frame(
		&ctx,
		&mut view,
		&mut state,
		600.0,
		vec![egui::Event::Text("needle".into())],
	);
	let nodes = shell_frame(&ctx, &mut view, &mut state, 600.0, vec![]);
	let query = search_field_value(&nodes);
	assert!(
		query.is_some_and(|query| query.ends_with("needle")),
		"the search field takes the typed text, got {query:?}"
	);
}

#[test]
fn split_thread_search_opens_a_focusable_field() {
	let (ctx, mut view, mut state) = thread_client(1200.0);
	let nodes = shell_frame(&ctx, &mut view, &mut state, 1200.0, vec![]);
	assert!(
		button(&nodes, "split-more").is_some(),
		"the split is drawn at this width"
	);
	shell_frame(
		&ctx,
		&mut view,
		&mut state,
		1200.0,
		vec![key(egui::Key::F, primary())],
	);
	assert!(view.search.open, "the shortcut opens search");
	for _ in 0..2 {
		shell_frame(&ctx, &mut view, &mut state, 1200.0, vec![]);
	}
	shell_frame(
		&ctx,
		&mut view,
		&mut state,
		1200.0,
		vec![egui::Event::Text("needle".into())],
	);
	let nodes = shell_frame(&ctx, &mut view, &mut state, 1200.0, vec![]);
	let query = search_field_value(&nodes);
	assert!(
		query.is_some_and(|query| query.ends_with("needle")),
		"the search field takes the typed text, got {query:?}"
	);
	assert!(
		button(&nodes, "split-more").is_none(),
		"open search takes the split's room"
	);
	shell_frame(
		&ctx,
		&mut view,
		&mut state,
		1200.0,
		vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
	);
	assert!(!view.search.open);
	let mut nodes = Vec::new();
	for _ in 0..3 {
		nodes = shell_frame(&ctx, &mut view, &mut state, 1200.0, vec![]);
	}
	assert!(
		button(&nodes, "split-more").is_some(),
		"closing search brings the split back"
	);
}

/// Where the divider between the conversation and the split's chat column is.
fn split_divider(nodes: &[egui::accesskit::Node]) -> egui::Pos2 {
	// The sidebar's divider is further left.
	nodes
		.iter()
		.filter(|node| node.role() == egui::accesskit::Role::Splitter)
		.filter_map(|node| node.bounds())
		.map(|bounds| {
			egui::pos2(
				((bounds.x0 + bounds.x1) / 2.0) as f32,
				((bounds.y0 + bounds.y1) / 2.0) as f32,
			)
		})
		.max_by(|a, b| a.x.total_cmp(&b.x))
		.expect("the split draws its divider")
}

#[test]
fn dragged_split_width_survives_a_restart_and_a_narrow_window() {
	let (ctx, mut view, mut state) = thread_client(1200.0);
	let nodes = shell_frame(&ctx, &mut view, &mut state, 1200.0, vec![]);
	// Press inside the seam, clear of both columns' rows.
	let from = split_divider(&nodes) + egui::vec2(2.0, 0.0);
	let to = from - egui::vec2(100.0, 0.0);
	let button = |pos, pressed| egui::Event::PointerButton {
		pos,
		button: egui::PointerButton::Primary,
		pressed,
		modifiers: egui::Modifiers::NONE,
	};
	for event in [
		egui::Event::PointerMoved(from),
		button(from, true),
		egui::Event::PointerMoved(to),
		button(to, false),
	] {
		shell_frame(&ctx, &mut view, &mut state, 1200.0, vec![event]);
	}
	// The divider's place after the client settles at `width`.
	let mut settle = |ctx: &egui::Context, width: f32| {
		let mut nodes = Vec::new();
		for _ in 0..4 {
			nodes = shell_frame(ctx, &mut view, &mut state, width, vec![]);
		}
		split_divider(&nodes).x
	};
	let dragged = settle(&ctx, 1200.0);
	assert!((dragged - to.x).abs() <= 1.0, "the drag moves the divider");

	// egui's own memory is not saved, so a restart begins with an empty context.
	let ctx = egui::Context::default();
	ctx.enable_accesskit();
	let restarted = settle(&ctx, 1200.0);
	assert!(
		(restarted - dragged).abs() <= 1.0,
		"a restart keeps the dragged width: {restarted} instead of {dragged}"
	);

	let narrow = settle(&ctx, 1100.0);
	assert!(
		1100.0 - narrow < 1200.0 - dragged,
		"the narrow window limits the column"
	);
	let widened = settle(&ctx, 1200.0);
	assert!(
		(widened - dragged).abs() <= 1.0,
		"a narrow window only limits the width for a while: {widened} instead of {dragged}"
	);
}

#[test]
fn only_a_real_drag_replaces_the_saved_split_width() {
	let (ctx, mut view, mut state) = thread_client(1100.0);
	// Any hold counts as a drag, like keeping the button down for longer than a click.
	ctx.options_mut(|options| options.input_options.max_click_duration = 0.0);
	// Wider than this window allows.
	view.split_chat_widths = [480, 400];
	let nodes = shell_frame(&ctx, &mut view, &mut state, 1100.0, vec![]);
	let from = split_divider(&nodes) + egui::vec2(2.0, 0.0);
	let to = from + egui::vec2(40.0, 0.0);
	let button = |pos, pressed| egui::Event::PointerButton {
		pos,
		button: egui::PointerButton::Primary,
		pressed,
		modifiers: egui::Modifiers::NONE,
	};
	let mut frame = |view: &mut MessagingUi, events| {
		shell_frame(&ctx, view, &mut state, 1100.0, events);
		ctx.dragged_id().is_some()
	};
	frame(&mut view, vec![egui::Event::PointerMoved(from)]);
	frame(&mut view, vec![button(from, true)]);
	assert!(frame(&mut view, vec![]), "holding starts a drag");
	frame(&mut view, vec![button(from, false)]);
	frame(&mut view, vec![]);
	assert_eq!(
		view.split_chat_widths,
		[480, 400],
		"a press without a move leaves the wider choice alone"
	);

	frame(&mut view, vec![button(from, true)]);
	frame(&mut view, vec![egui::Event::PointerMoved(to)]);
	frame(&mut view, vec![button(to, false)]);
	let [thread, voice] = view.split_chat_widths;
	assert!(
		thread != 0 && thread < 480,
		"the drag is saved, got {thread}"
	);
	assert_eq!(voice, 400, "voice chat keeps its own width");

	// After a hold, a move too short to rule out a click still resizes.
	let from = to + egui::vec2(2.0, 0.0);
	let to = from + egui::vec2(4.0, 0.0);
	frame(&mut view, vec![egui::Event::PointerMoved(from)]);
	frame(&mut view, vec![button(from, true)]);
	assert!(frame(&mut view, vec![]), "holding starts a drag");
	frame(&mut view, vec![egui::Event::PointerMoved(to)]);
	frame(&mut view, vec![button(to, false)]);
	let nudged = view.split_chat_widths[0];
	assert!(
		nudged < thread,
		"a short move is saved, got {nudged} after {thread}"
	);

	// Escape cancels the drag even when the button comes up in the same frame.
	let from = to + egui::vec2(2.0, 0.0);
	let to = from + egui::vec2(30.0, 0.0);
	frame(&mut view, vec![egui::Event::PointerMoved(from)]);
	frame(&mut view, vec![button(from, true)]);
	assert!(
		frame(&mut view, vec![egui::Event::PointerMoved(to)]),
		"moving starts a drag"
	);
	let escape = egui::Event::Key {
		key: egui::Key::Escape,
		physical_key: None,
		pressed: true,
		repeat: false,
		modifiers: egui::Modifiers::NONE,
	};
	frame(&mut view, vec![escape, button(to, false)]);
	assert_eq!(
		view.split_chat_widths[0], nudged,
		"a cancelled drag keeps the width"
	);
}
