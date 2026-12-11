/*
 * Media Favorites
 * Copyright (c) 2026 Serein contributors.
 *
 * Stores attachment metadata for messages the user marks. Media bytes and URLs never
 * reach the plugin: Serein exposes only loaded attachment names, sizes and content types.
 *
 * This program is free software: you can redistribute it and/or modify it under the
 * terms of the MIT License or the Apache License, Version 2.0, at your option.
 */
use serde::{Deserialize, Serialize};
use serein_extension_sdk::{
	AppOutput, Element, HostEffect, Invocation, MAX_IO_BYTES, MessageActionInvocation,
	MessageDetailSnapshot, Output, SelectedMessageRef, serde_json,
};
use std::collections::BTreeSet;

/// The host's invocation budget is 256 KiB; keep the saved store well below it.
const MAX_STORAGE_BYTES: usize = 128 * 1024;
const MAX_FAVORITES: usize = 100;
const MAX_ATTACHMENTS: usize = 10;
const MAX_OPTION_BYTES: usize = 128;
const MAX_PANEL_FAVORITES: usize = 32;
const CORRUPT: &str = "Saved favorites are invalid or too large. Nothing was changed; the original store was preserved.";
const STORAGE_LIMIT: &str = "The favorite store is full. Remove a favorite before saving another.";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
	favorites: Vec<Favorite>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Favorite {
	channel_id: String,
	message_id: String,
	attachments: Vec<Attachment>,
	#[serde(default, skip_serializing_if = "is_false")]
	attachments_truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Attachment {
	filename: String,
	size: u64,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	content_type: Option<String>,
}

fn is_false(value: &bool) -> bool {
	!value
}

fn valid_id(value: &str) -> bool {
	!value.is_empty()
		&& value.len() <= 20
		&& value.bytes().all(|byte| byte.is_ascii_digit())
		&& value.parse::<u64>().is_ok_and(|id| id != 0)
}

fn valid_label(value: &str, max: usize) -> bool {
	!value.trim().is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

fn clean_label(value: &str, max: usize) -> String {
	let clean: String = value
		.chars()
		.filter(|character| !character.is_control())
		.collect();
	truncate_utf8(&clean, max).to_owned()
}

fn truncate_utf8(value: &str, max: usize) -> &str {
	if value.len() <= max {
		return value;
	}
	let mut end = max;
	while !value.is_char_boundary(end) {
		end -= 1;
	}
	&value[..end]
}

impl Saved {
	fn validate(&self) -> bool {
		if self.favorites.len() > MAX_FAVORITES {
			return false;
		}
		let mut seen = BTreeSet::new();
		for favorite in &self.favorites {
			if !valid_id(&favorite.channel_id) || !valid_id(&favorite.message_id) {
				return false;
			}
			if !seen.insert((favorite.channel_id.as_str(), favorite.message_id.as_str())) {
				return false;
			}
			if favorite.attachments.is_empty() || favorite.attachments.len() > MAX_ATTACHMENTS {
				return false;
			}
			for attachment in &favorite.attachments {
				if !valid_label(&attachment.filename, 256) {
					return false;
				}
				if let Some(content_type) = &attachment.content_type
					&& !valid_label(content_type, 128)
				{
					return false;
				}
			}
		}
		true
	}
}

fn load(storage: Option<&str>) -> Result<Saved, &'static str> {
	let Some(raw) = storage.filter(|value| !value.is_empty()) else {
		return Ok(Saved::default());
	};
	if raw.len() > MAX_STORAGE_BYTES {
		return Err(CORRUPT);
	}
	let saved: Saved = serde_json::from_str(raw).map_err(|_| CORRUPT)?;
	saved.validate().then_some(saved).ok_or(CORRUPT)
}

fn handle(input: MessageActionInvocation) -> AppOutput {
	let action = input.invocation.invocation.action.clone();
	match action.as_str() {
		"toggle" => toggle(input),
		"open" | "open-selected" | "remove-selected" => {
			panel_action(action.as_str(), &input.invocation.invocation)
		}
		_ => AppOutput::default(),
	}
}

fn toggle(input: MessageActionInvocation) -> AppOutput {
	let invocation = &input.invocation.invocation;
	let mut saved = match load(invocation.storage.as_deref()) {
		Ok(saved) => saved,
		Err(message) => return app(error(message)),
	};
	let Some(reference) = input.selected_message_ref.as_ref() else {
		return app(error(
			"This host did not provide the message identity. Nothing was saved.",
		));
	};
	let previous = saved.clone();
	if let Some(position) = saved.favorites.iter().position(|favorite| {
		favorite.channel_id == reference.channel_id && favorite.message_id == reference.message_id
	}) {
		saved.favorites.remove(position);
		return save(
			&previous,
			saved,
			"Removed this message's attachments from favorites.",
		);
	}
	let Some(message) = message_details(&input, reference) else {
		return app(error(
			"The message's attachment details are not loaded. Scroll the conversation to it and try again.",
		));
	};
	let Some(favorite) = favorite_from(message, reference) else {
		return app(panel(
			&saved,
			"This message has no file attachments to save.",
		));
	};
	if saved.favorites.len() >= MAX_FAVORITES {
		return app(panel(&saved, STORAGE_LIMIT));
	}
	let count = favorite.attachments.len();
	saved.favorites.insert(0, favorite);
	let notice = format!(
		"Saved {count} attachment{}. Open media favorites from the plugin settings to jump back to this message.",
		if count == 1 { "" } else { "s" }
	);
	save(&previous, saved, &notice)
}

fn message_details<'a>(
	input: &'a MessageActionInvocation,
	reference: &SelectedMessageRef,
) -> Option<&'a MessageDetailSnapshot> {
	let details = input.invocation.app.as_ref()?.message_details.as_ref()?;
	if details.channel_id != reference.channel_id {
		return None;
	}
	details
		.items
		.iter()
		.find(|message| message.id == reference.message_id)
}

fn favorite_from(
	message: &MessageDetailSnapshot,
	reference: &SelectedMessageRef,
) -> Option<Favorite> {
	let attachments: Vec<Attachment> = message
		.attachments
		.iter()
		.take(MAX_ATTACHMENTS)
		.map(|attachment| {
			let filename = clean_label(&attachment.filename, 256);
			Attachment {
				filename: if filename.trim().is_empty() {
					"Attachment".into()
				} else {
					filename
				},
				size: attachment.size,
				content_type: attachment
					.content_type
					.as_deref()
					.map(|value| clean_label(value, 128))
					.filter(|value| !value.trim().is_empty()),
			}
		})
		.collect();
	if attachments.is_empty() {
		return None;
	}
	Some(Favorite {
		channel_id: reference.channel_id.clone(),
		message_id: reference.message_id.clone(),
		attachments,
		attachments_truncated: message.attachments_truncated
			|| message.attachments.len() > MAX_ATTACHMENTS,
	})
}

fn panel_action(action: &str, input: &Invocation) -> AppOutput {
	let mut saved = match load(input.storage.as_deref()) {
		Ok(saved) => saved,
		Err(message) => return app(error(message)),
	};
	match action {
		"open" => app(panel(&saved, "")),
		"open-selected" => {
			let Some(index) = selected_index(input, &saved) else {
				return app(panel(&saved, "No saved favorite is selected."));
			};
			let favorite = &saved.favorites[index];
			AppOutput {
				output: panel(&saved, "The selected message opens after Apply."),
				effects: vec![HostEffect::JumpToMessage {
					channel_id: favorite.channel_id.clone(),
					message_id: favorite.message_id.clone(),
				}],
			}
		}
		"remove-selected" => {
			let Some(index) = selected_index(input, &saved) else {
				return app(panel(&saved, "No saved favorite is selected."));
			};
			let previous = saved.clone();
			saved.favorites.remove(index);
			save(&previous, saved, "Removed the selected favorite.")
		}
		_ => AppOutput::default(),
	}
}

fn selected_index(input: &Invocation, saved: &Saved) -> Option<usize> {
	let index = selection_index(input.value("favorite")?)?;
	(index < saved.favorites.len() && index < MAX_PANEL_FAVORITES).then_some(index)
}

/// Options start with their one-based position, so the prefix survives truncation.
fn selection_index(value: &str) -> Option<usize> {
	let (prefix, _) = value.split_once('.')?;
	prefix.trim().parse::<usize>().ok()?.checked_sub(1)
}

fn save(previous: &Saved, next: Saved, notice: &str) -> AppOutput {
	let encoded = match serde_json::to_string(&next) {
		Ok(encoded) => encoded,
		Err(_) => {
			return app(panel(
				previous,
				"Could not encode favorites. Nothing was saved.",
			));
		}
	};
	if encoded.len() > MAX_STORAGE_BYTES {
		return app(panel(previous, STORAGE_LIMIT));
	}
	let mut output = panel(&next, notice);
	output.storage = Some(encoded);
	let result = app(output);
	if serde_json::to_vec(&result).is_ok_and(|bytes| bytes.len() <= MAX_IO_BYTES) {
		result
	} else {
		app(panel(
			previous,
			"The saved response is too large. Nothing was saved.",
		))
	}
}

fn panel(saved: &Saved, notice: &str) -> Output {
	let mut elements = vec![
		Element::Heading {
			text: "Media Favorites".into(),
		},
		Element::Text {
			text: "Saves file attachments by name and message ID in Serein's persistent plugin store. The store survives restarts and is cleared when the plugin is disabled or the account logs out. Media bytes and links are never read by the plugin.".into(),
		},
	];
	if !notice.is_empty() {
		elements.push(Element::Text {
			text: notice.into(),
		});
	}
	if saved.favorites.is_empty() {
		elements.push(Element::Text {
			text: "No saved media yet. Right-click a message with file attachments and choose Favorite message attachments.".into(),
		});
	} else {
		elements.push(Element::Text {
			text: format!(
				"{} saved message{}.",
				saved.favorites.len(),
				if saved.favorites.len() == 1 { "" } else { "s" }
			),
		});
		let options: Vec<String> = saved
			.favorites
			.iter()
			.take(MAX_PANEL_FAVORITES)
			.enumerate()
			.map(|(index, favorite)| favorite_option(index, favorite))
			.collect();
		elements.push(Element::Select {
			id: "favorite".into(),
			label: "Saved media".into(),
			value: options.first().cloned().unwrap_or_default(),
			options,
		});
		elements.push(Element::Row {
			children: vec![
				button("open-selected", "Open selected message"),
				button("remove-selected", "Remove selected"),
			],
		});
		if saved.favorites.len() > MAX_PANEL_FAVORITES {
			elements.push(Element::Text {
				text: format!(
					"Only the newest {MAX_PANEL_FAVORITES} favorites are listed. Remove one to reach older entries."
				),
			});
		}
	}
	elements.push(Element::Separator);
	elements.push(Element::Text {
		text: "Links, embeds and media bytes are not available to extensions, so only file attachments can be saved.".into(),
	});
	Output {
		panel: elements,
		..Default::default()
	}
}

fn favorite_option(index: usize, favorite: &Favorite) -> String {
	let first = favorite
		.attachments
		.first()
		.map_or("Attachment", |attachment| attachment.filename.as_str());
	let extra = favorite.attachments.len().saturating_sub(1);
	let more = match extra {
		0 => String::new(),
		1 => " +1 file".into(),
		count => format!(" +{count} files"),
	};
	let mut option = format!("{}. {first}{more}", index + 1);
	if favorite.attachments.len() == 1
		&& let Some(content_type) = favorite.attachments[0].content_type.as_deref()
	{
		option.push_str(" · ");
		option.push_str(content_type);
	}
	let total = favorite
		.attachments
		.iter()
		.fold(0_u64, |total, attachment| {
			total.saturating_add(attachment.size)
		});
	option.push_str(" · ");
	option.push_str(&human_size(total));
	if favorite.attachments_truncated {
		option.push_str(" (first 10)");
	}
	bounded_option(option)
}

fn human_size(bytes: u64) -> String {
	const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
	let mut value = bytes;
	let mut unit = 0;
	while value >= 1024 && unit + 1 < UNITS.len() {
		value /= 1024;
		unit += 1;
	}
	format!("{value} {}", UNITS[unit])
}

fn bounded_option(option: String) -> String {
	if option.len() <= MAX_OPTION_BYTES {
		return option;
	}
	let clipped = truncate_utf8(&option, MAX_OPTION_BYTES - '…'.len_utf8());
	format!("{clipped}…")
}

fn button(id: &str, label: &str) -> Element {
	Element::Button {
		id: id.into(),
		label: label.into(),
	}
}

fn error(message: &str) -> Output {
	Output {
		panel: vec![
			Element::Heading {
				text: "Media Favorites".into(),
			},
			Element::Text {
				text: message.into(),
			},
		],
		..Default::default()
	}
}

fn app(output: Output) -> AppOutput {
	AppOutput {
		output,
		..Default::default()
	}
}

serein_extension_sdk::export!(handle);

#[cfg(test)]
mod tests {
	use super::*;
	use serein_extension_sdk::dispatch_typed;

	fn run(input: serde_json::Value) -> AppOutput {
		let bytes = dispatch_typed(&serde_json::to_vec(&input).unwrap(), handle).unwrap();
		serde_json::from_slice(&bytes).unwrap()
	}

	fn toggle_input(storage: Option<&str>, attachments: serde_json::Value) -> serde_json::Value {
		serde_json::json!({
			"action": "toggle",
			"selected_message_ref": {
				"channel_id": "10", "message_id": "20", "author_id": "30", "guild_id": "40"
			},
			"storage": storage,
			"app": {
				"message_details": {
					"channel_id": "10",
					"items": [{
						"id": "20",
						"kind": 0,
						"mention_ids": [],
						"mentions_truncated": false,
						"mention_everyone": false,
						"attachments": attachments,
						"attachments_truncated": false,
						"reactions_truncated": false
					}],
					"truncated": false
				}
			}
		})
	}

	fn attachments() -> serde_json::Value {
		serde_json::json!([
			{
				"id": "1", "filename": "shot.png", "size": 2048,
				"content_type": "image/png", "spoiler": false
			},
			{
				"id": "2", "filename": "clip.mp4", "size": 4096,
				"content_type": "video/mp4", "spoiler": false
			}
		])
	}

	fn selected_option(output: &AppOutput) -> String {
		output
			.output
			.panel
			.iter()
			.find_map(|element| match element {
				Element::Select { value, .. } => Some(value.clone()),
				_ => None,
			})
			.unwrap()
	}

	#[test]
	fn toggle_saves_attachment_metadata_that_survives_a_reload() {
		let saved = run(toggle_input(None, attachments()));
		assert!(saved.effects.is_empty());
		assert!(saved.output.panel.iter().any(|element| matches!(
			element,
			Element::Text { text } if text.contains("Saved 2 attachments")
		)));
		let storage = saved.output.storage.clone().unwrap();
		let store: Saved = serde_json::from_str(&storage).unwrap();
		assert_eq!(store.favorites.len(), 1);
		assert_eq!(store.favorites[0].channel_id, "10");
		assert_eq!(store.favorites[0].message_id, "20");
		assert_eq!(store.favorites[0].attachments.len(), 2);
		assert_eq!(store.favorites[0].attachments[0].filename, "shot.png");

		let opened = run(serde_json::json!({"action": "open", "storage": storage}));
		assert!(opened.output.storage.is_none());
		assert!(opened.effects.is_empty());
		assert!(selected_option(&opened).starts_with("1. shot.png +1 file"));
	}

	#[test]
	fn toggling_the_same_message_removes_it_again() {
		let saved = run(toggle_input(None, attachments()));
		let storage = saved.output.storage.unwrap();
		let removed = run(toggle_input(Some(&storage), serde_json::json!([])));
		let store: Saved =
			serde_json::from_str(removed.output.storage.as_deref().unwrap()).unwrap();
		assert!(store.favorites.is_empty());
		assert!(removed.output.panel.iter().any(|element| matches!(
			element,
			Element::Text { text } if text.contains("Removed this message")
		)));
	}

	#[test]
	fn messages_without_attachments_are_not_saved() {
		let output = run(toggle_input(None, serde_json::json!([])));
		assert!(output.output.storage.is_none());
		assert!(output.output.panel.iter().any(|element| matches!(
			element,
			Element::Text { text } if text.contains("no file attachments")
		)));
	}

	#[test]
	fn corrupt_or_oversized_storage_is_preserved() {
		for storage in [
			"{invalid".to_owned(),
			"x".repeat(MAX_STORAGE_BYTES + 1),
			serde_json::json!({
				"favorites": [{
					"channel_id": "10",
					"message_id": "20",
					"attachments": (0..=MAX_ATTACHMENTS).map(|index| serde_json::json!({
						"filename": format!("file-{index}.bin"), "size": 1
					})).collect::<Vec<_>>()
				}]
			})
			.to_string(),
		] {
			let output = run(toggle_input(Some(&storage), attachments()));
			assert!(output.output.storage.is_none(), "{storage}");
			assert!(output.output.panel.iter().any(|element| matches!(
				element,
				Element::Text { text } if text.contains("invalid or too large")
			)));
		}
	}

	#[test]
	fn opening_and_removing_the_selected_favorite_uses_its_ids() {
		let saved = run(toggle_input(None, attachments()));
		let storage = saved.output.storage.unwrap();
		let opened = run(serde_json::json!({"action": "open", "storage": storage}));
		let option = selected_option(&opened);

		let jumped = run(serde_json::json!({
			"action": "open-selected",
			"storage": storage,
			"values": {"favorite": option}
		}));
		assert_eq!(
			jumped.effects,
			vec![HostEffect::JumpToMessage {
				channel_id: "10".into(),
				message_id: "20".into()
			}]
		);

		let removed = run(serde_json::json!({
			"action": "remove-selected",
			"storage": storage,
			"values": {"favorite": option}
		}));
		let store: Saved =
			serde_json::from_str(removed.output.storage.as_deref().unwrap()).unwrap();
		assert!(store.favorites.is_empty());
	}
}
