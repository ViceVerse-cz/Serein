/*
 * Serein's bounded, user-reviewed adaptation of EquicordPlus SendToAllDMs.
 * Copyright (c) 2026 Serein port contributors.
 * Licensed under GPL-3.0-or-later.
 */

use serde::{Deserialize, Serialize};
use serein_extension_sdk::{
	AppAction, AppOutput, AppSnapshot, ChannelDirectorySnapshot, ChannelSnapshot, Element,
	HostEffect, MessageActionInvocation, Output,
};
use std::collections::BTreeSet;

const MAX_TARGETS: usize = 5;
const MAX_CHOICES: usize = 31;
const MAX_NAME_BYTES: usize = 96;
const MAX_STORAGE_BYTES: usize = 512;
const NONE_OPTION: &str = "None";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
	targets: Vec<String>,
}

impl Settings {
	fn valid(&self) -> bool {
		if self.targets.len() > MAX_TARGETS {
			return false;
		}
		let mut unique = BTreeSet::new();
		self.targets
			.iter()
			.all(|target| valid_id(target) && unique.insert(target.as_str()))
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Choice {
	id: String,
	label: String,
}

fn valid_id(value: &str) -> bool {
	!value.is_empty()
		&& value.len() <= 20
		&& value.bytes().all(|byte| byte.is_ascii_digit())
		&& value.parse::<u64>().is_ok_and(|id| id != 0)
}

fn parse_settings(storage: Option<&str>) -> Result<Settings, ()> {
	let Some(storage) = storage else {
		return Ok(Settings::default());
	};
	if storage.len() > MAX_STORAGE_BYTES {
		return Err(());
	}
	let settings: Settings = serde_json::from_str(storage).map_err(|_| ())?;
	settings.valid().then_some(settings).ok_or(())
}

fn one_to_one_dm(channel: &ChannelSnapshot) -> bool {
	channel.kind == 1 && channel.guild_id.is_none() && valid_id(&channel.id)
}

fn visible_name(value: &str) -> String {
	let mut name = String::new();
	for character in value.chars().filter(|character| !character.is_control()) {
		if name.len() + character.len_utf8() > MAX_NAME_BYTES {
			break;
		}
		name.push(character);
	}
	if name.trim().is_empty() {
		"Unnamed DM".to_owned()
	} else {
		name
	}
}

fn choices(directory: &ChannelDirectorySnapshot) -> (Vec<Choice>, bool) {
	let mut choices = Vec::new();
	let mut seen = BTreeSet::new();
	let mut total = 0;
	for channel in &directory.items {
		if !one_to_one_dm(channel) || !seen.insert(channel.id.as_str()) {
			continue;
		}
		total += 1;
		if choices.len() < MAX_CHOICES {
			choices.push(Choice {
				id: channel.id.clone(),
				label: format!("{} | {}", channel.id, visible_name(&channel.name)),
			});
		}
	}
	(choices, directory.truncated || total > MAX_CHOICES)
}

fn panel_output(
	settings: &Settings,
	app: Option<&AppSnapshot>,
	notice: Option<&str>,
	storage: Option<String>,
) -> AppOutput {
	let mut panel = vec![
		Element::Heading {
			text: "Manual Message Forwarder".into(),
		},
		Element::Text {
			text: "Choose up to five visible one-to-one DMs. The message action proposes forwarding one selected message; nothing is sent until Apply.".into(),
		},
	];
	if let Some(notice) = notice {
		panel.push(Element::Text {
			text: notice.to_owned(),
		});
	}
	let Some(directory) = app.and_then(|app| app.channels.as_ref()) else {
		panel.push(Element::Text {
			text: "The current channel directory is unavailable. Settings were not changed.".into(),
		});
		if !settings.targets.is_empty() {
			panel.push(Element::Button {
				id: "clear".into(),
				label: "Clear saved destinations".into(),
			});
		}
		return AppOutput {
			output: Output { panel, storage },
			..AppOutput::default()
		};
	};
	let (choices, limited) = choices(directory);
	if choices.is_empty() {
		panel.push(Element::Text {
			text: "No one-to-one DMs are visible in the current channel directory. Open a DM and reopen this panel; settings were not changed.".into(),
		});
		if !settings.targets.is_empty() {
			panel.push(Element::Button {
				id: "clear".into(),
				label: "Clear saved destinations".into(),
			});
		}
		return AppOutput {
			output: Output { panel, storage },
			..AppOutput::default()
		};
	}

	let options = std::iter::once(NONE_OPTION.to_owned())
		.chain(choices.iter().map(|choice| choice.label.clone()))
		.collect::<Vec<_>>();
	let mut unavailable_saved_target = false;
	for slot in 0..MAX_TARGETS {
		let selected = settings.targets.get(slot).and_then(|target| {
			choices
				.iter()
				.find(|choice| &choice.id == target)
				.map(|choice| choice.label.clone())
		});
		if settings.targets.get(slot).is_some() && selected.is_none() {
			unavailable_saved_target = true;
		}
		panel.push(Element::Select {
			id: format!("destination-{}", slot + 1),
			label: format!("Destination {}", slot + 1),
			options: options.clone(),
			value: selected.unwrap_or_else(|| NONE_OPTION.to_owned()),
		});
	}
	if limited {
		panel.push(Element::Text {
			text: "The picker is limited to the first 31 visible one-to-one DMs; a truncated directory may omit other conversations.".into(),
		});
	}
	if unavailable_saved_target {
		panel.push(Element::Text {
			text: "A saved destination is not in the current directory. Saving replaces the saved list with the selections shown here.".into(),
		});
	}
	panel.push(Element::Button {
		id: "save".into(),
		label: "Save destinations".into(),
	});
	if !settings.targets.is_empty() {
		panel.push(Element::Button {
			id: "clear".into(),
			label: "Clear saved destinations".into(),
		});
	}
	AppOutput {
		output: Output { panel, storage },
		..AppOutput::default()
	}
}

fn message(text: &str) -> AppOutput {
	AppOutput {
		output: Output {
			panel: vec![
				Element::Heading {
					text: "Manual Message Forwarder".into(),
				},
				Element::Text {
					text: text.to_owned(),
				},
			],
			..Output::default()
		},
		..AppOutput::default()
	}
}

fn save(input: &MessageActionInvocation) -> AppOutput {
	let invocation = &input.invocation.invocation;
	let current = parse_settings(invocation.storage.as_deref()).unwrap_or_default();
	let Some(app) = input.invocation.app.as_ref() else {
		return panel_output(
			&current,
			None,
			Some("The current channel directory is unavailable. Nothing was saved."),
			None,
		);
	};
	let Some(directory) = app.channels.as_ref() else {
		return panel_output(
			&current,
			Some(app),
			Some("The current channel directory is unavailable. Nothing was saved."),
			None,
		);
	};
	let (choices, _) = choices(directory);
	if choices.is_empty() {
		return panel_output(
			&current,
			Some(app),
			Some("No one-to-one DMs are visible. Nothing was saved."),
			None,
		);
	}
	let mut targets = Vec::new();
	for slot in 0..MAX_TARGETS {
		let key = format!("destination-{}", slot + 1);
		let Some(value) = invocation.values.get(&key) else {
			return panel_output(
				&current,
				Some(app),
				Some("A destination selection was missing. Nothing was saved."),
				None,
			);
		};
		if value == NONE_OPTION {
			continue;
		}
		let Some(choice) = choices.iter().find(|choice| choice.label == *value) else {
			return panel_output(
				&current,
				Some(app),
				Some(
					"A destination is no longer available. Reopen this panel and choose visible DMs.",
				),
				None,
			);
		};
		if targets.iter().any(|target| target == &choice.id) {
			return panel_output(
				&current,
				Some(app),
				Some("Choose each destination once. Nothing was saved."),
				None,
			);
		}
		targets.push(choice.id.clone());
	}
	let settings = Settings { targets };
	let Ok(storage) = serde_json::to_string(&settings) else {
		return panel_output(
			&current,
			Some(app),
			Some("Could not encode the settings. Nothing was saved."),
			None,
		);
	};
	if storage.len() > MAX_STORAGE_BYTES {
		return panel_output(
			&current,
			Some(app),
			Some("The settings exceed the storage limit. Nothing was saved."),
			None,
		);
	}
	panel_output(
		&settings,
		Some(app),
		Some("Destinations saved. Each forward still requires Apply."),
		Some(storage),
	)
}

fn forward(input: &MessageActionInvocation) -> AppOutput {
	let invocation = &input.invocation.invocation;
	let settings = match parse_settings(invocation.storage.as_deref()) {
		Ok(settings) if !settings.targets.is_empty() => settings,
		Ok(_) => {
			return message("Open the plugin panel and save one or more DM destinations first.");
		}
		Err(()) => {
			return message(
				"Saved destinations are invalid. Reopen the panel and save them again.",
			);
		}
	};
	let Some(reference) = input.selected_message_ref.as_ref() else {
		return message(
			"The host did not provide a selected message reference. Nothing was proposed.",
		);
	};
	let Some(directory) = input
		.invocation
		.app
		.as_ref()
		.and_then(|app| app.channels.as_ref())
	else {
		return message("The current channel directory is unavailable. Nothing was proposed.");
	};
	let (choices, _) = choices(directory);
	let mut labels = Vec::with_capacity(settings.targets.len());
	for target in &settings.targets {
		if target == &reference.channel_id {
			return message(
				"The source conversation cannot also be a destination. Nothing was proposed.",
			);
		}
		let Some(choice) = choices.iter().find(|choice| &choice.id == target) else {
			return message(
				"A saved destination is not currently visible. Reopen the panel and choose available DMs.",
			);
		};
		labels.push(choice.label.as_str());
	}
	let summary = format!(
		"Forward the selected message to {} one-to-one DM(s): {}. Serein will show the native proposal; nothing sends until you choose Apply.",
		labels.len(),
		labels.join(", ")
	);
	AppOutput {
		output: Output {
			panel: vec![
				Element::Heading {
					text: "Review message forward".into(),
				},
				Element::Text { text: summary },
			],
			..Output::default()
		},
		effects: vec![HostEffect::AppAction {
			action: AppAction::ForwardMessage {
				channel_id: reference.channel_id.clone(),
				message_id: reference.message_id.clone(),
				target_channel_ids: settings.targets,
				note: String::new(),
			},
		}],
	}
}

fn clear() -> AppOutput {
	let settings = Settings::default();
	let Ok(storage) = serde_json::to_string(&settings) else {
		return message("Could not clear the saved destinations.");
	};
	AppOutput {
		output: Output {
			panel: vec![
				Element::Heading {
					text: "Manual Message Forwarder".into(),
				},
				Element::Text {
					text: "Saved destinations cleared.".into(),
				},
			],
			storage: Some(storage),
			..Output::default()
		},
		..AppOutput::default()
	}
}

fn handle(input: MessageActionInvocation) -> AppOutput {
	let invocation = &input.invocation.invocation;
	match invocation.action.as_str() {
		"forward" => forward(&input),
		"open" => {
			let settings = match parse_settings(invocation.storage.as_deref()) {
				Ok(settings) => settings,
				Err(()) => {
					let settings = Settings::default();
					return panel_output(
						&settings,
						input.invocation.app.as_ref(),
						Some(
							"Saved destinations are invalid; they were not changed. Save a valid selection to replace them.",
						),
						None,
					);
				}
			};
			panel_output(&settings, input.invocation.app.as_ref(), None, None)
		}
		"save" => save(&input),
		"clear" => clear(),
		_ => AppOutput::default(),
	}
}

serein_extension_sdk::export!(handle);

#[cfg(test)]
mod tests {
	use super::*;
	use serein_extension_sdk::{dispatch_typed, serde_json};

	fn run(value: serde_json::Value) -> AppOutput {
		let bytes = dispatch_typed(&serde_json::to_vec(&value).unwrap(), handle).unwrap();
		serde_json::from_slice(&bytes).unwrap()
	}

	fn directory() -> serde_json::Value {
		serde_json::json!({
			"channels": {
				"items": [
					{"id":"10","name":"Source DM","kind":1,"guild_id":null,"parent_id":null,"position":0},
					{"id":"20","name":"Friend","kind":1,"guild_id":null,"parent_id":null,"position":0},
					{"id":"30","name":"Group","kind":3,"guild_id":null,"parent_id":null,"position":0},
					{"id":"40","name":"Server channel","kind":0,"guild_id":"4","parent_id":null,"position":0},
					{"id":"0","name":"Invalid DM","kind":1,"guild_id":null,"parent_id":null,"position":0}
				],
				"truncated": false
			}
		})
	}

	fn effect_action(output: &AppOutput) -> &AppAction {
		assert_eq!(output.effects.len(), 1);
		match &output.effects[0] {
			HostEffect::AppAction { action } => action,
			other => panic!("unexpected effect: {other:?}"),
		}
	}

	#[test]
	fn destination_picker_only_offers_one_to_one_direct_messages() {
		let value = serde_json::json!({
			"action": "open",
			"app": directory()
		});
		let output = run(value);
		assert!(output.effects.is_empty());
		let options = output
			.output
			.panel
			.iter()
			.find_map(|element| match element {
				Element::Select { id, options, .. } if id == "destination-1" => Some(options),
				_ => None,
			});
		let options = options.expect("destination picker");
		assert!(options.iter().any(|option| option == "20 | Friend"));
		assert!(!options.iter().any(|option| option.contains("Group")));
		assert!(
			!options
				.iter()
				.any(|option| option.contains("Server channel"))
		);
		assert!(!options.iter().any(|option| option.contains("Invalid DM")));
	}

	#[test]
	fn forward_proposes_only_saved_visible_destinations() {
		let output = run(serde_json::json!({
			"action": "forward",
			"selected_message": "selected text",
			"selected_message_ref": {
				"channel_id": "10",
				"message_id": "100",
				"author_id": "2"
			},
			"storage": r#"{"targets":["20"]}"#,
			"app": directory()
		}));
		assert!(matches!(
			effect_action(&output),
			AppAction::ForwardMessage {
				channel_id,
				message_id,
				target_channel_ids,
				note,
			} if channel_id == "10"
				&& message_id == "100"
				&& target_channel_ids.len() == 1
				&& target_channel_ids[0] == "20"
				&& note.is_empty()
		));
	}

	#[test]
	fn stale_group_and_source_targets_never_produce_a_forward() {
		for target in ["10", "30", "99"] {
			let output = run(serde_json::json!({
				"action": "forward",
				"selected_message": "selected text",
				"selected_message_ref": {
					"channel_id": "10",
					"message_id": "100",
					"author_id": "2"
				},
				"storage": format!(r#"{{"targets":["{target}"]}}"#),
				"app": directory()
			}));
			assert!(output.effects.is_empty(), "target {target}");
		}
	}

	#[test]
	fn duplicate_destinations_are_rejected_without_overwriting_storage() {
		let value = serde_json::json!({
			"action": "save",
			"app": directory(),
			"values": {
				"destination-1": "20 | Friend",
				"destination-2": "20 | Friend",
				"destination-3": "None",
				"destination-4": "None",
				"destination-5": "None"
			},
			"storage": r#"{"targets":["10"]}"#
		});
		let output = run(value);
		assert!(output.effects.is_empty());
		assert!(output.output.storage.is_none());
		assert!(output.output.panel.iter().any(|element| {
			matches!(element, Element::Text { text } if text.contains("Choose each destination once"))
		}));
	}
}
