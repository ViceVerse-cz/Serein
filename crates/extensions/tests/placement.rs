//! Placement fields: composer toggles and draft-only buttons.
use extensions::{Action, Capability, ExtensionKind, Manifest, Surface};

fn action(id: &str, surface: Surface) -> Action {
	Action {
		id: id.into(),
		label: id.into(),
		surface,
		icon: None,
		placement: None,
		menu: None,
		toggle: false,
		icon_on: None,
		needs_draft: false,
	}
}

fn manifest(capabilities: Vec<Capability>, actions: Vec<Action>) -> Manifest {
	Manifest {
		api_version: extensions::API_VERSION,
		id: "chat-check".into(),
		name: "Chat check".into(),
		version: "1.0.0".into(),
		author: "Serein contributors".into(),
		license: "MIT".into(),
		source: "https://example.org/source".into(),
		kind: ExtensionKind::Plugin,
		capabilities,
		origins: Vec::new(),
		actions,
	}
}

#[test]
fn toggle_icons_and_draft_only_buttons_belong_to_composer_actions() {
	let mut toggle = action("silent", Surface::Composer);
	toggle.toggle = true;
	toggle.icon_on = Some("<svg/>".into());
	assert!(
		manifest(vec![Capability::Composer], vec![toggle.clone()])
			.validate()
			.is_ok()
	);
	toggle.toggle = false;
	assert!(
		manifest(vec![Capability::Composer], vec![toggle])
			.validate()
			.is_err(),
		"an on-icon needs a toggle"
	);
	let mut preview = action("preview", Surface::Message);
	preview.needs_draft = true;
	assert!(
		manifest(vec![Capability::SelectedMessage], vec![preview])
			.validate()
			.is_err()
	);
}

#[test]
fn iconless_toolbar_and_bar_actions_can_fall_back_to_menus() {
	use extensions::Placement;
	let mut toolbar = action("toolbar-action", Surface::Message);
	toolbar.placement = Some(Placement::Toolbar);
	let mut bar = action("bar-action", Surface::Composer);
	bar.placement = Some(Placement::Bar);
	assert!(
		manifest(
			vec![Capability::SelectedMessage, Capability::Composer],
			vec![toolbar, bar]
		)
		.validate()
		.is_ok()
	);
}

/// Existing SDK literals keep their shape; the opt-in manifest carries placement to the host.
#[test]
fn placed_sdk_actions_keep_existing_manifest_literals_compatible() {
	use serein_extension_sdk as sdk;
	let old = sdk::Action {
		id: "translate".into(),
		label: "Translate".into(),
		surface: sdk::Surface::Message,
	};
	let old_wire = serde_json::to_value(&old).unwrap();
	let plain: Action = serde_json::from_value(old_wire).unwrap();
	assert_eq!(plain.placement, None);
	let placed = sdk::PlacementManifest {
		api_version: extensions::API_VERSION,
		id: "placement-example".into(),
		name: "Placement example".into(),
		version: "1.0.0".into(),
		author: "Synthetic test".into(),
		license: "MIT".into(),
		source: "https://example.org/source".into(),
		kind: sdk::ExtensionKind::Plugin,
		capabilities: vec![sdk::Capability::SelectedMessage],
		origins: Vec::new(),
		actions: vec![sdk::PlacedAction {
			id: old.id,
			label: old.label,
			surface: old.surface,
			placement: Some(sdk::Placement::Top),
			icon: None,
			menu: None,
			toggle: false,
			icon_on: None,
			needs_draft: false,
		}],
	};
	let wire = serde_json::to_value(&placed).unwrap();
	let host: Manifest = serde_json::from_value(wire.clone()).unwrap();
	host.validate().unwrap();
	assert_eq!(host.actions[0].placement, Some(extensions::Placement::Top));
	assert_eq!(
		serde_json::from_value::<sdk::PlacementManifest>(wire).unwrap(),
		placed
	);
}
