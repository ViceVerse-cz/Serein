use extensions::*;

fn plugin(wasm: &str) -> Package {
	Package {
		manifest: Manifest {
			api_version: API_VERSION,
			id: "test-plugin".into(),
			name: "Test plugin".into(),
			version: "1.0.0".into(),
			author: "Serein".into(),
			license: "MIT".into(),
			source: "https://github.com/example/plugin".into(),
			kind: ExtensionKind::Plugin,
			capabilities: vec![Capability::Composer],
			actions: vec![Action {
				id: "run".into(),
				label: "Run".into(),
				surface: Surface::Composer,
				icon: None,
				placement: None,
				menu: None,
				toggle: false,
				icon_on: None,
				needs_draft: false,
			}],
		},
		theme: None,
		background_image: Vec::new(),
		cover_image: Vec::new(),
		wasm: wat::parse_str(wasm).unwrap(),
	}
}

fn returning(json: &str) -> Package {
	let data: String = json.bytes().map(|b| format!("\\{b:02x}")).collect();
	plugin(&format!(
		r#"(module (memory (export "memory") 1 256)
		(data (i32.const 32768) "{data}")
		(func (export "serein_alloc") (param i32) (result i32) (i32.const 0))
		(func (export "serein_invoke") (param i32 i32) (result i64) (i64.const {})))"#,
		(32768_u64 << 32) | json.len() as u64
	))
}

fn input() -> Invocation {
	Invocation {
		action: "run".into(),
		composer: Some("hello".into()),
		..Default::default()
	}
}

#[test]
fn rejects_imports_start_and_excessive_memory() {
	assert!(
		plugin(r#"(module (import "wasi_snapshot_preview1" "fd_write" (func)))"#)
			.validate()
			.is_err()
	);
	assert!(
		plugin(r#"(module (func $start) (start $start))"#)
			.validate()
			.is_err()
	);
	let package = plugin(
		r#"(module (memory (export "memory") 257) (func (export "serein_alloc") (param i32) (result i32) i32.const 0) (func (export "serein_invoke") (param i32 i32) (result i64) i64.const 0))"#,
	);
	assert!(invoke(&package, &input()).is_err());
}

#[test]
fn fuel_interrupts_infinite_loop_and_memory_growth_traps() {
	for (body, expected) in [
		("(loop $spin (br $spin)) (i64.const 0)", Error::Fuel),
		(
			"(drop (memory.grow (i32.const 256))) (i64.const 0)",
			Error::Memory,
		),
	] {
		let package = plugin(&format!(
			r#"(module (memory (export "memory") 1) (func (export "serein_alloc") (param i32) (result i32) i32.const 0) (func (export "serein_invoke") (param i32 i32) (result i64) {body}))"#
		));
		let error = invoke(&package, &input()).unwrap_err();
		assert_eq!(
			std::mem::discriminant(&error),
			std::mem::discriminant(&expected)
		);
	}
}

/// The loop below burns roughly 36M fuel: more than the base budget for a
/// small invocation, well inside the budget a 60 KiB input scales to.
#[test]
fn fuel_budget_scales_with_input_size() {
	let mut package = plugin(
		r#"(module (memory (export "memory") 2 256)
		(data (i32.const 65536) "\7b\7d")
		(func (export "serein_alloc") (param i32) (result i32) (i32.const 0))
		(func (export "serein_invoke") (param i32 i32) (result i64)
			(local $i i32)
			(block $done
				(loop $spin
					(br_if $done (i32.ge_u (local.get $i) (i32.const 4000000)))
					(local.set $i (i32.add (local.get $i) (i32.const 1)))
					(br $spin)))
			(i64.const 281474976710658)))"#,
	);
	package.manifest.capabilities.push(Capability::Storage);
	let mut small = input();
	assert!(matches!(invoke(&package, &small), Err(Error::Fuel)));
	small.storage = Some("x".repeat(60 * 1024));
	assert!(invoke(&package, &small).is_ok());
}

#[test]
fn diagnostics_distinguish_safe_runtime_input_and_output_failures() {
	let trap = plugin(
		r#"(module (memory (export "memory") 1)
        (func (export "serein_alloc") (param i32) (result i32) i32.const 0)
        (func (export "serein_invoke") (param i32 i32) (result i64) unreachable))"#,
	);
	assert!(matches!(invoke(&trap, &input()), Err(Error::Trap)));
	let recursive = plugin(
		r#"(module (memory (export "memory") 1)
        (func (export "serein_alloc") (param i32) (result i32) i32.const 0)
        (func $recurse (result i64) call $recurse i64.const 1 i64.add)
        (func (export "serein_invoke") (param i32 i32) (result i64) call $recurse))"#,
	);
	assert!(matches!(invoke(&recursive, &input()), Err(Error::Stack)));
	assert!(matches!(
		invoke(&returning(""), &input()),
		Err(Error::Handler)
	));
	let private = "private fixture must never appear in diagnostics";
	let malformed = invoke(&returning(private), &input()).unwrap_err();
	assert!(matches!(malformed, Error::Output));
	assert!(!malformed.to_string().contains(private));
	assert!(!format!("{malformed:?}").contains(private));

	let mut request = input();
	request.action = private.into();
	let error = invoke(&returning("{}"), &request).unwrap_err();
	assert!(matches!(error, Error::Input));
	assert!(!error.to_string().contains(private));
	request = input();
	request.composer = Some("x".repeat(MAX_IO_BYTES + 1));
	assert!(matches!(
		invoke(&returning("{}"), &request),
		Err(Error::InputLimit)
	));
	let oversized = plugin(&format!(
		r#"(module (memory (export "memory") 1)
        (func (export "serein_alloc") (param i32) (result i32) i32.const 0)
        (func (export "serein_invoke") (param i32 i32) (result i64) i64.const {}))"#,
		MAX_IO_BYTES + 1
	));
	assert!(matches!(
		invoke(&oversized, &input()),
		Err(Error::OutputLimit)
	));
	let panel = serde_json::json!({"panel": vec![serde_json::json!({"type":"text","text":"x"}); MAX_PANEL_ELEMENTS + 1]});
	assert!(matches!(
		invoke(&returning(&panel.to_string()), &input()),
		Err(Error::OutputLimit)
	));
}

/// Checks that a menu action without its target, or with another kind of target, is
/// rejected as bad input before the handler runs: the handler here traps if it is reached.
#[test]
fn menu_actions_reject_missing_or_mismatched_targets_before_running() {
	let mut trap = plugin(
		r#"(module (memory (export "memory") 1)
        (func (export "serein_alloc") (param i32) (result i32) i32.const 0)
        (func (export "serein_invoke") (param i32 i32) (result i64) unreachable))"#,
	);
	trap.manifest.capabilities = vec![Capability::ContextMenus];
	trap.manifest.actions = vec![Action {
		id: "run".into(),
		label: "Run".into(),
		surface: Surface::User,
		icon: None,
		placement: None,
		menu: None,
		toggle: false,
		icon_on: None,
		needs_draft: false,
	}];
	let user = MenuTarget::User {
		user_id: "4".into(),
		guild_id: None,
		channel_id: None,
	};
	let request = |target: Option<MenuTarget>| Invocation {
		action: "run".into(),
		menu_target: target.map(Box::new),
		..Default::default()
	};
	assert!(matches!(
		invoke(&trap, &request(Some(user))),
		Err(Error::Trap)
	));
	for target in [
		None,
		Some(MenuTarget::Server {
			guild_id: "5".into(),
		}),
	] {
		assert!(matches!(invoke(&trap, &request(target)), Err(Error::Input)));
	}
}

#[test]
fn rejects_oversized_or_invalid_pointers_and_json_responses() {
	for packed in [MAX_IO_BYTES as u64 + 1, (u32::MAX as u64) << 32 | 4] {
		let package = plugin(&format!(
			r#"(module (memory (export "memory") 1) (func (export "serein_alloc") (param i32) (result i32) i32.const 0) (func (export "serein_invoke") (param i32 i32) (result i64) i64.const {packed}))"#
		));
		assert!(invoke(&package, &input()).is_err());
	}
	assert!(invoke(&returning("not json"), &input()).is_err());
	assert!(invoke(&returning(r#"{"send":"not allowed"}"#), &input()).is_err());

	{
		let package = returning(r#"{"replacement":"HELLO","panel":[]}"#);
		let roundtrip = parse_package(&serde_json::to_vec(&package).unwrap()).unwrap();
		for _ in 0..20 {
			assert_eq!(
				invoke(&roundtrip, &input()).unwrap().replacement.as_deref(),
				Some("HELLO")
			);
		}
	}
}

#[test]
fn enforces_capabilities_and_restricts_context_to_action_surface() {
	assert!(matches!(
		invoke(&returning(r#"{"storage":"private"}"#), &input()),
		Err(Error::Capability)
	));
	let mut request = input();
	request.selected_message = Some("not granted".into());
	assert!(matches!(
		invoke(&returning("{}"), &request),
		Err(Error::Capability)
	));
	let mut package = returning(r#"{"replacement":"changed"}"#);
	package.manifest.actions[0].surface = Surface::Panel;
	request = Invocation {
		action: "run".into(),
		..Default::default()
	};
	assert!(matches!(invoke(&package, &request), Err(Error::Capability)));
}

#[test]
fn tick_requires_elapsed_time_and_only_returns_appearance() {
	let mut package = returning(r#"{"appearance":{}}"#);
	package.manifest.capabilities.push(Capability::Appearance);
	package.manifest.actions[0].surface = Surface::Tick;
	let mut request = Invocation {
		action: "run".into(),
		tick_ms: Some(250),
		..Default::default()
	};
	assert!(invoke(&package, &request).is_ok());
	request.tick_ms = None;
	assert!(matches!(invoke(&package, &request), Err(Error::Capability)));
	request.tick_ms = Some(250);
	for response in [
		r#"{"panel":[{"type":"text","text":"no"}]}"#,
		r#"{"storage":"no"}"#,
		r#"{"effects":[] ,"image_sharing":true}"#,
	] {
		package.wasm = returning(response).wasm;
		assert!(matches!(invoke(&package, &request), Err(Error::Capability)));
	}
}

#[test]
fn rejects_panel_complexity_duplicate_ids_and_unknown_actions() {
	let mut package = returning("{}");
	package.manifest.actions.push(Action {
		id: "panel".into(),
		label: "Panel".into(),
		surface: Surface::Panel,
		icon: None,
		placement: None,
		menu: None,
		toggle: false,
		icon_on: None,
		needs_draft: false,
	});
	for panel in [
		vec![Element::Text { text: "x".into() }; MAX_PANEL_ELEMENTS + 1],
		vec![Element::Button {
			id: "missing".into(),
			label: "Button".into(),
		}],
		vec![
			Element::Checkbox {
				id: "same".into(),
				label: "Same".into(),
				checked: false
			};
			2
		],
	] {
		assert!(
			Output {
				panel,
				..Default::default()
			}
			.validate(&package.manifest, &input())
			.is_err()
		);
	}
	let mut tree = vec![Element::Text {
		text: "nested".into(),
	}];
	for _ in 0..10 {
		tree = vec![Element::Row { children: tree }];
	}
	assert!(
		Output {
			panel: tree,
			..Default::default()
		}
		.validate(&package.manifest, &input())
		.is_err()
	);
}

#[test]
fn validates_themes_catalog_and_path_safe_identifiers() {
	for id in ["../test", "CON", "/tmp", "a/b", "", "test.plugin"] {
		assert!(!valid_id(id));
	}
	assert_eq!(parse_color("#11223380").unwrap(), [17, 34, 51, 128]);
	for color in ["red", "#xyzxyz", "#123", "#abcdef😀"] {
		assert!(parse_color(color).is_err());
	}
	let mut theme = Theme::default();
	theme.dark.colors.insert("chat".into(), "#101010".into());
	assert!(theme.validate().is_ok());
	theme.dark.colors.insert("image".into(), "#101010".into());
	assert!(theme.validate().is_err());
	assert!(parse_package(&vec![b' '; MAX_PACKAGE_BYTES + 1]).is_err());
	assert!(parse_catalog(br#"{"api_version":2,"entries":[]}"#).is_err());
	let entry = CatalogEntry {
		description: String::new(),
		preview: None,
		manifest: returning("{}").manifest,
		release_url: "https://example.com/p.json".into(),
		sha256: "a".repeat(64),
		download_bytes: 100,
		source_commit: "a".repeat(40),
	};
	let catalog = Catalog {
		api_version: API_VERSION,
		entries: vec![entry.clone(), entry],
	};
	assert!(parse_catalog(&serde_json::to_vec(&catalog).unwrap()).is_err());

	{
		let mut theme = Theme::default();
		theme.dark.background = Some(Background {
			opacity: 100,
			sections: Some(SectionOpacity::default()),
			..Default::default()
		});
		let decoded: Theme = serde_json::from_slice(&serde_json::to_vec(&theme).unwrap()).unwrap();
		assert_eq!(decoded, theme);
		assert!(theme.validate().is_ok());
		theme
			.dark
			.background
			.as_mut()
			.unwrap()
			.sections
			.as_mut()
			.unwrap()
			.member_list = 101;
		assert!(theme.validate().is_err());
	}

	{
		let mut package = returning("{}");
		package.cover_image = vec![1];
		assert!(package.validate().is_err());
		package.manifest.kind = ExtensionKind::Theme;
		package.manifest.capabilities.clear();
		package.manifest.actions.clear();
		package.theme = Some(Theme::default());
		package.wasm.clear();
		assert!(package.validate().is_ok());
		package.cover_image.resize(MAX_BACKGROUND_BYTES + 1, 0);
		assert!(package.validate().is_err());
	}
}

#[test]
fn catalog_preview_metadata_is_optional_and_bounded() {
	let mut catalog: serde_json::Value =
		serde_json::from_slice(include_bytes!("../../../extensions/catalog.json")).unwrap();
	for entry in catalog["entries"].as_array_mut().unwrap() {
		entry.as_object_mut().unwrap().remove("description");
		entry.as_object_mut().unwrap().remove("preview");
	}
	let parsed = parse_catalog(&serde_json::to_vec(&catalog).unwrap()).unwrap();
	assert!(
		parsed
			.entries
			.iter()
			.all(|entry| entry.preview.is_none() && entry.description.is_empty())
	);
	catalog["entries"][0]["description"] = serde_json::json!("A preview of the creator's theme.");
	catalog["entries"][0]["preview"] = serde_json::json!({"url": "https://example.org/theme.png", "sha256": "a".repeat(64), "download_bytes": 100});
	assert!(parse_catalog(&serde_json::to_vec(&catalog).unwrap()).is_ok());
	for value in [
		serde_json::json!("http://example.org/preview.png"),
		serde_json::json!("https://name:secret@example.org/preview.png"),
	] {
		let mut invalid = catalog.clone();
		invalid["entries"][0]["preview"]["url"] = value;
		assert!(parse_catalog(&serde_json::to_vec(&invalid).unwrap()).is_err());
	}
	for (field, value) in [
		("sha256", serde_json::json!("invalid")),
		("download_bytes", serde_json::json!(0)),
		(
			"download_bytes",
			serde_json::json!(extensions::MAX_PREVIEW_BYTES + 1),
		),
	] {
		let mut invalid = catalog.clone();
		invalid["entries"][0]["preview"][field] = value;
		assert!(parse_catalog(&serde_json::to_vec(&invalid).unwrap()).is_err());
	}
	for description in ["x".repeat(257), "\u{1F980}".repeat(257), "bad\ntext".into()] {
		let mut invalid = catalog.clone();
		invalid["entries"][0]["description"] = serde_json::json!(description);
		assert!(parse_catalog(&serde_json::to_vec(&invalid).unwrap()).is_err());
	}
}

#[test]
fn image_sharing_plugin_requires_activation_and_capability() {
	let mut package = returning(r#"{"image_sharing":true}"#);
	package.manifest.capabilities = vec![Capability::ImageSharing];
	package.manifest.actions[0].id = "activate".into();
	package.manifest.actions[0].surface = Surface::Activation;
	let input = Invocation {
		action: "activate".into(),
		..Default::default()
	};
	let output = invoke(&package, &input).unwrap();
	assert!(output.image_sharing);
	assert!(output.replacement.is_none() && output.panel.is_empty());
	package.manifest.capabilities.clear();
	assert!(output.validate(&package.manifest, &input).is_err());
	package.manifest.capabilities.push(Capability::ImageSharing);
	package.manifest.actions[0].surface = Surface::Panel;
	assert!(output.validate(&package.manifest, &input).is_err());
	assert!(!serde_json::from_str::<Output>("{}").unwrap().image_sharing);

	{
		let protector = parse_package(include_bytes!(
			"../../../extensions/plugins/packages/message-delete-protector.serein-extension"
		))
		.unwrap();
		let input = Invocation {
			action: "activate".into(),
			..Default::default()
		};
		assert!(
			invoke(&protector, &input).is_ok(),
			"bundled protector package still executes through the ABI"
		);
	}
}

#[test]
fn rgb_cycle_package_executes_through_the_real_abi() {
	let package = parse_package(include_bytes!(
		"../../../examples/extensions/packages/rgb-cycle.serein-extension"
	))
	.unwrap();
	let output = invoke(
		&package,
		&Invocation {
			action: "tick".into(),
			storage: Some(r#"{"base":false}"#.into()),
			tick_ms: Some(250),
			..Default::default()
		},
	)
	.unwrap();
	assert!(!output.appearance.unwrap().dark.colors.contains_key("base"));
}

fn message_event() -> MessageEvent {
	MessageEvent {
		kind: MessageEventKind::Create,
		channel_id: "1".into(),
		message_id: "2".into(),
		author_id: Some("3".into()),
		content: Some("hello".into()),
	}
}

fn event_package(response: &str) -> Package {
	let mut package = returning(response);
	package.manifest.capabilities = vec![Capability::MessageEvents];
	package.manifest.actions[0].surface = Surface::MessageEvent;
	package
}

#[test]
fn message_event_payloads_bound_ids_content_and_partial_fields() {
	let event = message_event();
	event.validate().unwrap();
	for invalid in [
		"",
		"0",
		"000",
		"+1",
		"-1",
		" 1",
		"1.0",
		"18446744073709551616",
		"000000000000000000001",
	] {
		for field in 0..3 {
			let mut invalid_event = event.clone();
			match field {
				0 => invalid_event.channel_id = invalid.into(),
				1 => invalid_event.message_id = invalid.into(),
				_ => invalid_event.author_id = Some(invalid.into()),
			}
			assert!(matches!(invalid_event.validate(), Err(Error::Invalid)));
		}
	}
	let mut event = event;
	event.message_id = u64::MAX.to_string();
	event.content = Some("\u{1F980}".repeat(MAX_EVENT_CONTENT_BYTES / 4));
	event.validate().unwrap();
	event.content.as_mut().unwrap().push('x');
	assert!(matches!(event.validate(), Err(Error::Limit)));
	event.content = None;
	assert!(matches!(event.validate(), Err(Error::Invalid)));
	event.kind = MessageEventKind::Update;
	event.validate().unwrap();
	event.author_id = None;
	event.validate().unwrap();
	event.kind = MessageEventKind::Delete;
	event.validate().unwrap();
	for (author_id, content) in [(Some("3".into()), None), (None, Some(String::new()))] {
		event.author_id = author_id;
		event.content = content;
		assert!(matches!(event.validate(), Err(Error::Invalid)));
	}
}

#[test]
fn message_events_require_a_unique_granted_surface_without_other_context() {
	let mut package = event_package("{}");
	let input = Invocation {
		action: "run".into(),
		message_event: Some(Box::new(message_event())),
		..Default::default()
	};
	package.validate().unwrap();
	invoke(&package, &input).unwrap();
	package.manifest.capabilities.clear();
	assert!(matches!(
		package.manifest.validate(),
		Err(Error::Capability)
	));
	assert!(matches!(
		input.validate(&package.manifest),
		Err(Error::Capability)
	));
	package.manifest.capabilities = vec![
		Capability::MessageEvents,
		Capability::SelectedMessage,
		Capability::Composer,
	];
	package.manifest.actions.push(Action {
		id: "second".into(),
		label: "Second".into(),
		surface: Surface::MessageEvent,
		icon: None,
		placement: None,
		menu: None,
		toggle: false,
		icon_on: None,
		needs_draft: false,
	});
	assert!(matches!(package.manifest.validate(), Err(Error::Invalid)));
	package.manifest.actions.pop();
	for surface in [
		Surface::Panel,
		Surface::Activation,
		Surface::Message,
		Surface::Composer,
	] {
		package.manifest.actions[0].surface = surface;
		assert!(matches!(invoke(&package, &input), Err(Error::Capability)));
	}
	package.manifest.actions[0].surface = Surface::MessageEvent;
	for field in 0..4 {
		let mut invalid = input.clone();
		match field {
			0 => invalid.message_event = None,
			1 => invalid.selected_message = Some("private".into()),
			2 => invalid.composer = Some("draft".into()),
			_ => {
				invalid.values.insert("field".into(), "value".into());
			}
		}
		assert!(invoke(&package, &invalid).is_err());
	}
}

#[test]
fn event_effects_allow_granted_storage_and_appearance_without_unsolicited_ui() {
	let input = Invocation {
		action: "run".into(),
		message_event: Some(Box::new(message_event())),
		..Default::default()
	};
	for response in [r#"{"storage":"1"}"#, r#"{"appearance":{}}"#] {
		let mut package = event_package(response);
		assert!(matches!(invoke(&package, &input), Err(Error::Capability)));
		package
			.manifest
			.capabilities
			.extend([Capability::Storage, Capability::Appearance]);
		invoke(&package, &input).unwrap();
	}
	for response in [
		r#"{"panel":[{"type":"text","text":"unsolicited"}]}"#,
		r#"{"replacement":"unsolicited"}"#,
		r#"{"image_sharing":true}"#,
		r#"{"preserve_deleted_messages":true}"#,
	] {
		let mut package = event_package(response);
		package.manifest.capabilities.extend([
			Capability::Composer,
			Capability::ImageSharing,
			Capability::DeletedMessages,
		]);
		assert!(matches!(invoke(&package, &input), Err(Error::Capability)));
	}
}

/// The published Custom RPC package through the real offline sandbox.
#[test]
fn custom_rpc_package_preserves_drafts_and_controls_presence() {
	let bytes = include_bytes!("../../../extensions/plugins/packages/custom-rpc.serein-extension");
	let package = parse_package(bytes).expect("package validates");
	let mut input = Invocation {
		action: "open".into(),
		..Default::default()
	};
	let opened = invoke(&package, &input).expect("native editor panel validates");
	assert!(opened.rich_presence.is_none());
	assert!(opened.storage.is_none());
	input.values.extend([
		("application-id".into(), "123456789".into()),
		("name".into(), "Synthetic Custom RPC".into()),
		("details".into(), "Offline sandbox check".into()),
		("large-key".into(), "cover".into()),
		("button1-label".into(), "Example".into()),
		("button1-url".into(), "https://example.com".into()),
		("timer".into(), "Custom timestamps".into()),
		("start".into(), "2024-03-01 00:00".into()),
	]);
	input.action = "preview".into();
	let preview = invoke(&package, &input).expect("preview validates");
	assert!(preview.rich_presence.is_none() && preview.storage.is_none());
	assert!(
		preview
			.panel
			.iter()
			.any(|e| matches!(e, Element::ActivityPreview { .. }))
	);
	input.action = "apply".into();
	let applied = invoke(&package, &input).expect("apply validates");
	assert!(matches!(
		applied.rich_presence,
		Some(RichPresenceUpdate::Set { .. })
	));
	input.storage = applied.storage;
	input.values.clear();
	input.action = "activate".into();
	assert!(
		invoke(&package, &input)
			.expect("restore validates")
			.rich_presence
			.is_some()
	);
	input.action = "stop".into();
	let stopped = invoke(&package, &input).expect("stop validates");
	assert!(matches!(
		stopped.rich_presence,
		Some(RichPresenceUpdate::Clear)
	));
	input.storage = stopped.storage;
	input.action = "activate".into();
	assert!(
		invoke(&package, &input)
			.expect("stopped activation validates")
			.rich_presence
			.is_none()
	);
	input.action = "apply".into();
	input
		.values
		.insert("button1-url".into(), "javascript:alert(1)".into());
	let invalid = invoke(&package, &input).expect("invalid field stays a valid editor panel");
	assert!(invalid.rich_presence.is_none() && invalid.storage.is_none());
}

/// Native SDK tests do not exercise the Wasm fuel budget or the packaged bytes.
#[test]
fn media_favorites_full_picker_can_remove_and_reopen_under_fuel_limit() {
	use serde_json::json;
	let package = parse_package(include_bytes!(
		"../../../extensions/plugins/packages/media-favorites.serein-extension"
	))
	.unwrap();
	let rows = (1..=300)
		.map(|id| {
			json!({
				"channel_id":"10", "message_id":id.to_string(),
				"attachments":[{"id":"30","filename":"shot.png","size":1000,
				"url":format!("https://cdn.discordapp.com/attachments/10/{id}/shot.png?ex={}", "a".repeat(90))}]
			})
		})
		.collect::<Vec<_>>();
	let storage = json!({"favorites":rows}).to_string();
	let mut input = Invocation {
		action: "open-picker".into(),
		storage: Some(storage.clone()),
		..Default::default()
	};
	let picker = invoke(&package, &input).unwrap().media_picker.unwrap();
	// The first page stops at the host's item cap; the store itself is larger.
	assert_eq!(picker.items.len(), 200);
	assert!(picker.truncated);
	assert_eq!(picker.load_more_action.as_deref(), Some("picker-load-more"));
	// The follow-up page rides the cursor and carries the remaining items.
	let page = invoke(
		&package,
		&Invocation {
			action: "picker-load-more".into(),
			storage: Some(storage),
			values: [("media-cursor".into(), picker.next_cursor.clone().unwrap())].into(),
			..Default::default()
		},
	)
	.unwrap()
	.media_picker
	.unwrap();
	assert_eq!(page.items.len(), 100);
	assert!(!page.truncated);
	assert!(page.next_cursor.is_none());
	assert!(
		page.items
			.iter()
			.all(|item| !picker.items.iter().any(|first| first.id == item.id))
	);
	input.action = "remove-selected".into();
	input
		.values
		.insert("media".into(), picker.items[17].id.clone());
	let saved = invoke(&package, &input).unwrap().storage.unwrap();
	let reopened = invoke(
		&package,
		&Invocation {
			action: "activate".into(),
			storage: Some(saved.clone()),
			..Default::default()
		},
	)
	.unwrap();
	let marks = reopened.attachment_marks.unwrap();
	assert_eq!(marks.len(), 299);
	assert!(!marks.iter().any(|m| m.message_id == "18"));

	// Growing the 299-item store still fits the scaled budget and the
	// serialized write response (storage plus marks).
	let added = invoke(
		&package,
		&Invocation {
			action: "toggle-attachment".into(),
			storage: Some(saved),
			selected_attachment_ref: Some(Box::new(SelectedAttachmentRef {
				channel_id: "10".into(),
				message_id: "999999".into(),
				attachment: AttachmentSnapshot {
					id: "31".into(),
					filename: "new.png".into(),
					size: 5,
					content_type: Some("image/png".into()),
					spoiler: false,
					url: Some(format!(
						"https://cdn.discordapp.com/attachments/10/999999/new.png?ex={}",
						"b".repeat(90)
					)),
				},
			})),
			..Default::default()
		},
	)
	.unwrap();
	assert_eq!(added.attachment_marks.unwrap().len(), 300);
	assert!(added.storage.is_some());
}
