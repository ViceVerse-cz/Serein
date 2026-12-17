/*
 * Serein's manual adaptation of EquicordPlus FriendTags.
 * Upstream: https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5/src/equicordplugins/friendTags
 * SPDX-License-Identifier: GPL-3.0-or-later
 * Copyright (c) 2024 Vendicated and contributors
 * Copyright (c) 2026 Serein port contributors
 */

use serde::{Deserialize, Serialize};
use serein_extension_sdk::{
	AppOutput, Element, Invocation, MAX_IO_BYTES, MenuInvocation, MenuTarget, Output, serde_json,
};
use std::collections::BTreeSet;

const MAX_TAGS: usize = 16;
const MAX_TAG_NAME_BYTES: usize = 32;
const MAX_USERS_PER_TAG: usize = 64;
const MAX_STORAGE_BYTES: usize = 16 * 1024;
const MAX_DISPLAYED_USERS: usize = 8;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Saved {
	tags: Vec<Tag>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Tag {
	name: String,
	user_ids: Vec<String>,
}

fn valid_tag_name(name: &str) -> bool {
	let bytes = name.as_bytes();
	(1..=MAX_TAG_NAME_BYTES).contains(&bytes.len())
		&& bytes[0].is_ascii_lowercase()
		&& bytes
			.iter()
			.skip(1)
			.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

fn valid_user_id(value: &str) -> bool {
	!value.is_empty()
		&& value.len() <= 20
		&& value.bytes().all(|byte| byte.is_ascii_digit())
		&& value
			.parse::<u64>()
			.is_ok_and(|id| id != 0 && id.to_string() == value)
}

fn validate_saved(saved: &Saved) -> Result<(), &'static str> {
	if saved.tags.len() > MAX_TAGS {
		return Err("Saved tag data is invalid or exceeds its limits.");
	}
	let mut names = BTreeSet::new();
	for tag in &saved.tags {
		if !valid_tag_name(&tag.name)
			|| !names.insert(tag.name.as_str())
			|| tag.user_ids.len() > MAX_USERS_PER_TAG
		{
			return Err("Saved tag data is invalid or exceeds its limits.");
		}
		let mut users = BTreeSet::new();
		if !tag
			.user_ids
			.iter()
			.all(|user_id| valid_user_id(user_id) && users.insert(user_id.as_str()))
		{
			return Err("Saved tag data is invalid or exceeds its limits.");
		}
	}
	Ok(())
}

fn load_saved(storage: Option<&str>) -> Result<Saved, &'static str> {
	let Some(storage) = storage else {
		return Ok(Saved::default());
	};
	if storage.len() > MAX_STORAGE_BYTES {
		return Err("Saved tag data is invalid or exceeds its limits.");
	}
	let saved: Saved = serde_json::from_str(storage)
		.map_err(|_| "Saved tag data is invalid or exceeds its limits.")?;
	validate_saved(&saved)?;
	Ok(saved)
}

fn safe_field(value: &str, max_bytes: usize) -> String {
	let mut output = String::new();
	for character in value.chars() {
		let character = if character.is_control() {
			' '
		} else {
			character
		};
		if output.len() + character.len_utf8() > max_bytes {
			break;
		}
		output.push(character);
	}
	output
}

fn button(id: &str, label: &str) -> Element {
	Element::Button {
		id: id.into(),
		label: label.into(),
	}
}

fn note(text: &str) -> AppOutput {
	AppOutput {
		output: Output {
			panel: vec![
				Element::Heading {
					text: "Friend Tags".into(),
				},
				Element::Text { text: text.into() },
			],
			..Output::default()
		},
		..AppOutput::default()
	}
}

fn selected_tag<'a>(saved: &'a Saved, input: &Invocation) -> Option<&'a Tag> {
	input
		.value("tag")
		.and_then(|name| saved.tags.iter().find(|tag| tag.name == name))
		.or_else(|| saved.tags.first())
}

fn panel(saved: &Saved, input: &Invocation, target_user_id: Option<&str>, notice: &str) -> Output {
	let tag_name = safe_field(
		input.value("tag-name").unwrap_or_default(),
		MAX_TAG_NAME_BYTES,
	);
	let user_id = safe_field(
		input
			.value("user-id")
			.unwrap_or_else(|| target_user_id.unwrap_or_default()),
		20,
	);
	let mut elements = vec![
		Element::Heading {
			text: "Friend Tags".into(),
		},
		Element::Text {
			text: "Manage local user-ID tags and browse one group at a time. This does not change the native quick switcher.".into(),
		},
	];
	if !notice.is_empty() {
		elements.push(Element::Text {
			text: notice.into(),
		});
	}
	elements.extend([
		Element::Heading {
			text: format!("Tags ({}/{MAX_TAGS})", saved.tags.len()),
		},
		Element::TextInput {
			id: "tag-name".into(),
			label: "New tag (1-32 lowercase letters, digits or hyphens)".into(),
			value: tag_name,
		},
		button("create-tag", "Create tag"),
		Element::TextInput {
			id: "user-id".into(),
			label: "User ID (prefilled from a user menu; editable)".into(),
			value: user_id,
		},
	]);
	if !saved.tags.is_empty() {
		let options: Vec<String> = saved.tags.iter().map(|tag| tag.name.clone()).collect();
		let Some(selected) = selected_tag(saved, input) else {
			return Output {
				panel: elements,
				..Output::default()
			};
		};
		elements.extend([
			Element::Select {
				id: "tag".into(),
				label: "Tag".into(),
				value: selected.name.clone(),
				options,
			},
			Element::Row {
				children: vec![
					button("assign", "Add user"),
					button("remove-user", "Remove user"),
					button("delete-tag", "Delete selected tag"),
				],
			},
			Element::Text {
				text: format!("{} user IDs in {}.", selected.user_ids.len(), selected.name),
			},
		]);
		for user_id in selected.user_ids.iter().take(MAX_DISPLAYED_USERS) {
			elements.push(Element::Text {
				text: user_id.clone(),
			});
		}
		if selected.user_ids.len() > MAX_DISPLAYED_USERS {
			elements.push(Element::Text {
				text: format!(
					"Showing {MAX_DISPLAYED_USERS} of {} user IDs.",
					selected.user_ids.len()
				),
			});
		}
	} else {
		elements.push(Element::Text {
			text: "Create a tag before assigning users.".into(),
		});
	}
	elements.push(button("clear", "Clear all tags"));
	Output {
		panel: elements,
		..Output::default()
	}
}

fn save(previous: &Saved, saved: &Saved, input: &Invocation, notice: &str) -> AppOutput {
	let encoded = match serde_json::to_string(saved) {
		Ok(encoded) if encoded.len() <= MAX_STORAGE_BYTES => encoded,
		_ => {
			return AppOutput {
				output: panel(
					previous,
					input,
					input.value("user-id"),
					"Tag data could not be saved within the storage limit. Nothing was changed.",
				),
				..AppOutput::default()
			};
		}
	};
	let mut output = panel(saved, input, input.value("user-id"), notice);
	output.storage = Some(encoded);
	match serde_json::to_vec(&output) {
		Ok(bytes) if bytes.len() <= MAX_IO_BYTES => AppOutput {
			output,
			..AppOutput::default()
		},
		_ => AppOutput {
			output: panel(
				previous,
				input,
				input.value("user-id"),
				"The updated panel exceeds the SDK response limit. Nothing was saved.",
			),
			..AppOutput::default()
		},
	}
}

fn handle(input: MenuInvocation) -> AppOutput {
	let invocation = &input.invocation.invocation;
	let target_user_id = match invocation.action.as_str() {
		"manage-user" => {
			let Some(MenuTarget::User { user_id, .. }) = input.menu_target.as_ref() else {
				return AppOutput::default();
			};
			if !valid_user_id(user_id) {
				return note("The selected user ID is invalid.");
			}
			Some(user_id.as_str())
		}
		"open" => None,
		"create-tag" | "assign" | "remove-user" | "delete-tag" | "clear" => None,
		_ => return AppOutput::default(),
	};
	if invocation.action == "clear" {
		return save(
			&Saved::default(),
			&Saved::default(),
			invocation,
			"All saved user tags were cleared.",
		);
	}
	let saved = match load_saved(invocation.storage.as_deref()) {
		Ok(saved) => saved,
		Err(error) => {
			return AppOutput {
				output: panel(&Saved::default(), invocation, target_user_id, error),
				..AppOutput::default()
			};
		}
	};
	match invocation.action.as_str() {
		"manage-user" | "open" => AppOutput {
			output: panel(&saved, invocation, target_user_id, ""),
			..AppOutput::default()
		},
		"create-tag" => {
			let name = invocation.value("tag-name").unwrap_or_default().trim();
			if !valid_tag_name(name) {
				return AppOutput {
					output: panel(
						&saved,
						invocation,
						target_user_id,
						"Use 1-32 lowercase ASCII letters, digits or hyphens, starting with a letter. Nothing was saved.",
					),
					..AppOutput::default()
				};
			}
			if saved.tags.iter().any(|tag| tag.name == name) {
				return AppOutput {
					output: panel(
						&saved,
						invocation,
						target_user_id,
						"That tag already exists. Nothing was saved.",
					),
					..AppOutput::default()
				};
			}
			if saved.tags.len() >= MAX_TAGS {
				return AppOutput {
					output: panel(
						&saved,
						invocation,
						"The tag limit has been reached. Delete a tag before creating another.",
					),
					..AppOutput::default()
				};
			}
			let previous = saved.clone();
			let mut updated = saved;
			updated.tags.push(Tag {
				name: name.into(),
				user_ids: Vec::new(),
			});
			save(&previous, &updated, invocation, "Tag created.")
		}
		"assign" | "remove-user" => {
			let Some(tag_name) = selected_tag(&saved, invocation).map(|tag| tag.name.clone())
			else {
				return AppOutput {
					output: panel(
						&saved,
						invocation,
						target_user_id,
						"Create or select a tag first. Nothing was changed.",
					),
					..AppOutput::default()
				};
			};
			let user_id = invocation
				.value("user-id")
				.unwrap_or_else(|| target_user_id.unwrap_or_default())
				.trim();
			if !valid_user_id(user_id) {
				return AppOutput {
					output: panel(
						&saved,
						invocation,
						target_user_id,
						"Enter a nonzero decimal user ID of at most 20 digits. Nothing was changed.",
					),
					..AppOutput::default()
				};
			}
			let previous = saved.clone();
			let mut updated = saved;
			let Some(tag) = updated.tags.iter_mut().find(|tag| tag.name == tag_name) else {
				return AppOutput::default();
			};
			if invocation.action == "assign" {
				if tag.user_ids.iter().any(|id| id == user_id) {
					return AppOutput {
						output: panel(
							&updated,
							invocation,
							target_user_id,
							"That user is already in this tag. Nothing was changed.",
						),
						..AppOutput::default()
					};
				}
				if tag.user_ids.len() >= MAX_USERS_PER_TAG {
					return AppOutput {
						output: panel(
							&updated,
							invocation,
							target_user_id,
							"The per-tag user limit has been reached. Nothing was changed.",
						),
						..AppOutput::default()
					};
				}
				tag.user_ids.push(user_id.into());
				save(&previous, &updated, invocation, "User added to tag.")
			} else {
				let Some(index) = tag.user_ids.iter().position(|id| id == user_id) else {
					return AppOutput {
						output: panel(
							&updated,
							invocation,
							target_user_id,
							"That user is not in this tag. Nothing was changed.",
						),
						..AppOutput::default()
					};
				};
				tag.user_ids.remove(index);
				save(&previous, &updated, invocation, "User removed from tag.")
			}
		}
		"delete-tag" => {
			let Some(tag_name) = selected_tag(&saved, invocation).map(|tag| tag.name.clone())
			else {
				return AppOutput {
					output: panel(&saved, invocation, target_user_id, "No tag is selected."),
					..AppOutput::default()
				};
			};
			let previous = saved.clone();
			let mut updated = saved;
			updated.tags.retain(|tag| tag.name != tag_name);
			save(&previous, &updated, invocation, "Tag deleted.")
		}
		_ => AppOutput::default(),
	}
}

serein_extension_sdk::export!(handle);

#[cfg(test)]
mod tests {
	use super::*;
	use serein_extension_sdk::dispatch_typed;

	fn run(value: serde_json::Value) -> AppOutput {
		let bytes = dispatch_typed(&serde_json::to_vec(&value).unwrap(), handle).unwrap();
		serde_json::from_slice(&bytes).unwrap()
	}

	fn values(tag: &str, user_id: &str, tag_name: &str) -> serde_json::Value {
		serde_json::json!({
			"tag": tag,
			"user-id": user_id,
			"tag-name": tag_name
		})
	}

	fn panel_text(output: &AppOutput) -> String {
		output
			.output
			.panel
			.iter()
			.filter_map(|element| match element {
				Element::Text { text } | Element::Heading { text } => Some(text.as_str()),
				_ => None,
			})
			.collect::<Vec<_>>()
			.join(" ")
	}

	fn saved(output: &AppOutput) -> Saved {
		serde_json::from_str(output.output.storage.as_deref().unwrap()).unwrap()
	}

	#[test]
	fn user_menu_prefills_the_selected_id_without_writing_storage() {
		let output = run(serde_json::json!({
			"action": "manage-user",
			"menu_target": {"kind": "user", "user_id": "42"}
		}));
		assert!(output.output.panel.iter().any(
			|element| matches!(element, Element::TextInput { id, value, .. } if id == "user-id" && value == "42")
		));
		assert!(output.output.storage.is_none());
		assert!(output.effects.is_empty());
	}

	#[test]
	fn tag_creation_assignment_and_repeat_assignment_are_bounded_and_idempotent() {
		let created = run(serde_json::json!({
			"action": "create-tag",
			"values": values("", "42", "family")
		}));
		let storage = created.output.storage.unwrap();
		let assigned = run(serde_json::json!({
			"action": "assign",
			"storage": storage,
			"values": values("family", "42", "")
		}));
		assert_eq!(saved(&assigned).tags[0].user_ids, vec!["42".to_owned()]);

		let duplicate = run(serde_json::json!({
			"action": "assign",
			"storage": assigned.output.storage.as_deref().unwrap(),
			"values": values("family", "42", "")
		}));
		assert!(duplicate.output.storage.is_none());
		assert!(panel_text(&duplicate).contains("already in this tag"));
	}

	#[test]
	fn malformed_ids_and_invalid_tag_names_never_change_storage() {
		for input in [
			serde_json::json!({
				"action": "create-tag",
				"values": values("", "42", "UPPER")
			}),
			serde_json::json!({
				"action": "assign",
				"storage": r#"{"tags":[{"name":"family","user_ids":[]}]}"#,
				"values": values("family", "042", "")
			}),
		] {
			let output = run(input);
			assert!(output.output.storage.is_none());
		}
	}

	#[test]
	fn corrupt_storage_is_preserved_until_the_user_clears_it() {
		let invalid = run(serde_json::json!({
			"action": "open",
			"storage": "{broken"
		}));
		assert!(invalid.output.storage.is_none());
		assert!(panel_text(&invalid).contains("invalid or exceeds its limits"));

		let oversized = run(serde_json::json!({
			"action": "open",
			"storage": "x".repeat(MAX_STORAGE_BYTES + 1)
		}));
		assert!(oversized.output.storage.is_none());
		assert!(panel_text(&oversized).contains("invalid or exceeds its limits"));

		let cleared = run(serde_json::json!({
			"action": "clear",
			"storage": "{broken"
		}));
		assert_eq!(saved(&cleared), Saved::default());
	}

	#[test]
	fn unassign_and_delete_only_change_the_selected_tag() {
		let storage = r#"{"tags":[{"name":"family","user_ids":["42","43"]},{"name":"work","user_ids":["42"]}]}"#;
		let removed = run(serde_json::json!({
			"action": "remove-user",
			"storage": storage,
			"values": values("family", "42", "")
		}));
		let saved_removed = saved(&removed);
		assert_eq!(saved_removed.tags[0].user_ids, vec!["43".to_owned()]);
		assert_eq!(saved_removed.tags[1].user_ids, vec!["42".to_owned()]);

		let deleted = run(serde_json::json!({
			"action": "delete-tag",
			"storage": removed.output.storage.as_deref().unwrap(),
			"values": values("family", "", "")
		}));
		let saved_deleted = saved(&deleted);
		assert_eq!(saved_deleted.tags.len(), 1);
		assert_eq!(saved_deleted.tags[0].name, "work");
	}
}
