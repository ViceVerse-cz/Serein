/*
 * Serein's manually invoked adaptation of EquicordPlus NoReplyMention.
 * Upstream: https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5/src/plugins/noReplyMention
 * SPDX-License-Identifier: GPL-3.0-or-later
 * Copyright (c) 2022 Vendicated and contributors
 * Copyright (c) 2026 Serein port contributors
 * Licensed under GPL-3.0-or-later.
 */

use serde::{Deserialize, Serialize};
use serein_extension_sdk::{
	AppAction, AppOutput, Element, HostEffect, MessageActionInvocation, Output, serde_json,
};
use std::collections::BTreeSet;

const MAX_USERS: usize = 64;
const MAX_USER_LIST_BYTES: usize = 2048;
const MAX_REPLY_BYTES: usize = 4096;
const MAX_STORAGE_BYTES: usize = 4096;
const ONLY_LISTED: &str = "Only ping listed users";
const EXCEPT_LISTED: &str = "Do not ping listed users";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PendingReply {
	channel_id: String,
	message_id: String,
	author_id: String,
}

impl PendingReply {
	fn valid(&self) -> bool {
		valid_id(&self.channel_id) && valid_id(&self.message_id) && valid_id(&self.author_id)
	}
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
	users: Vec<String>,
	#[serde(default = "default_only_ping_listed")]
	only_ping_listed: bool,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pending: Option<PendingReply>,
}

impl Default for Settings {
	fn default() -> Self {
		Self {
			users: Vec::new(),
			only_ping_listed: true,
			pending: None,
		}
	}
}

fn default_only_ping_listed() -> bool {
	true
}

impl Settings {
	fn valid(&self) -> bool {
		if self.users.len() > MAX_USERS
			|| self
				.pending
				.as_ref()
				.is_some_and(|pending| !pending.valid())
		{
			return false;
		}
		let mut unique = BTreeSet::new();
		self.users
			.iter()
			.all(|user| valid_id(user) && unique.insert(user.as_str()))
	}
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

fn parse_user_ids(value: &str) -> Result<Vec<String>, ()> {
	if value.len() > MAX_USER_LIST_BYTES {
		return Err(());
	}
	let mut users = BTreeSet::new();
	for user in value
		.split(|character: char| character == ',' || character.is_whitespace())
		.filter(|user| !user.is_empty())
	{
		if !valid_id(user) {
			return Err(());
		}
		users.insert(user.to_owned());
		if users.len() > MAX_USERS {
			return Err(());
		}
	}
	Ok(users.into_iter().collect())
}

fn form(
	settings: &Settings,
	values: &std::collections::BTreeMap<String, String>,
	notice: &str,
) -> AppOutput {
	let user_ids = values
		.get("user-ids")
		.cloned()
		.unwrap_or_else(|| settings.users.join(", "));
	let mode = values.get("mode").cloned().unwrap_or_else(|| {
		if settings.only_ping_listed {
			ONLY_LISTED.to_owned()
		} else {
			EXCEPT_LISTED.to_owned()
		}
	});
	let reply = values.get("reply").cloned().unwrap_or_default();
	let pending_text = settings.pending.as_ref().map_or_else(
		|| {
			"No message is prepared. Choose “Reply using ping rules” from a message menu first."
				.to_owned()
		},
		|pending| {
			format!(
				"Prepared for message {} by user {}. Cancel it or choose a new message to replace it.",
				pending.message_id, pending.author_id
			)
		},
	);
	let mut panel = vec![
		Element::Heading {
			text: "Reply Ping Rules".into(),
		},
		Element::Text {
			text: "This creates one explicit reply proposal; it never changes ordinary replies or sends automatically. Every reply still requires Apply.".into(),
		},
		Element::Text {
			text: "Rules match exact user IDs only. Role rules, Shift-key overrides, and automatic reply interception are unavailable to extensions.".into(),
		},
		Element::Text { text: pending_text },
	];
	if !notice.is_empty() {
		panel.push(Element::Text {
			text: notice.to_owned(),
		});
	}
	panel.extend([
		Element::TextInput {
			id: "user-ids".into(),
			label: "User IDs (comma- or space-separated; up to 64)".into(),
			value: user_ids,
		},
		Element::Select {
			id: "mode".into(),
			label: "Ping behavior".into(),
			options: vec![ONLY_LISTED.into(), EXCEPT_LISTED.into()],
			value: if mode == EXCEPT_LISTED {
				EXCEPT_LISTED.into()
			} else {
				ONLY_LISTED.into()
			},
		},
		Element::TextInput {
			id: "reply".into(),
			label: "Reply text (up to 2,000 characters)".into(),
			value: reply,
		},
		Element::Button {
			id: "save".into(),
			label: "Save ping rules".into(),
		},
		Element::Button {
			id: "propose".into(),
			label: "Propose reply".into(),
		},
		Element::Button {
			id: "cancel".into(),
			label: "Cancel prepared reply".into(),
		},
		Element::Button {
			id: "clear".into(),
			label: "Clear rules and reply".into(),
		},
	]);
	AppOutput {
		output: Output {
			panel,
			..Output::default()
		},
		..AppOutput::default()
	}
}

fn panel_with_storage(
	settings: &Settings,
	values: &std::collections::BTreeMap<String, String>,
	notice: &str,
) -> AppOutput {
	let mut output = form(settings, values, notice);
	match serde_json::to_string(settings) {
		Ok(storage) if storage.len() <= MAX_STORAGE_BYTES => {
			output.output.storage = Some(storage);
		}
		_ => {
			return form(
				settings,
				values,
				"Settings could not be saved within the storage limit.",
			);
		}
	}
	output
}

fn values_settings(
	current: &Settings,
	values: &std::collections::BTreeMap<String, String>,
) -> Result<Settings, &'static str> {
	let users = values
		.get("user-ids")
		.ok_or("The user ID list is missing.")?;
	let mode = values.get("mode").ok_or("The ping behavior is missing.")?;
	if mode != ONLY_LISTED && mode != EXCEPT_LISTED {
		return Err("Choose a valid ping behavior.");
	}
	let mut updated = current.clone();
	updated.users = parse_user_ids(users)
		.map_err(|_| "Enter up to 64 unique, nonzero decimal user IDs (maximum 20 digits each).")?;
	updated.only_ping_listed = mode == ONLY_LISTED;
	Ok(updated)
}

fn notice_panel(storage: Option<&str>, notice: &str) -> AppOutput {
	match parse_settings(storage) {
		Ok(settings) => form(&settings, &Default::default(), notice),
		Err(()) => AppOutput {
			output: Output {
				panel: vec![
					Element::Heading {
						text: "Reply Ping Rules".into(),
					},
					Element::Text {
						text: format!(
							"{notice} Saved data is invalid; clear it before continuing."
						),
					},
					Element::Button {
						id: "clear".into(),
						label: "Clear rules and reply".into(),
					},
				],
				..Output::default()
			},
			..AppOutput::default()
		},
	}
}

fn prepare(input: &MessageActionInvocation) -> AppOutput {
	let Some(reference) = input.selected_message_ref.as_ref() else {
		return notice_panel(
			input.invocation.invocation.storage.as_deref(),
			"The host did not provide a selected message reference. Nothing was prepared.",
		);
	};
	let mut settings = match parse_settings(input.invocation.invocation.storage.as_deref()) {
		Ok(settings) => settings,
		Err(()) => {
			return notice_panel(
				input.invocation.invocation.storage.as_deref(),
				"Saved data is invalid. No message was prepared.",
			);
		}
	};
	settings.pending = Some(PendingReply {
		channel_id: reference.channel_id.clone(),
		message_id: reference.message_id.clone(),
		author_id: reference.author_id.clone(),
	});
	panel_with_storage(
		&settings,
		&Default::default(),
		"Message selected. Configure the exact user rules and reply text, then choose Propose reply.",
	)
}

fn save(input: &MessageActionInvocation) -> AppOutput {
	let invocation = &input.invocation.invocation;
	let mut settings = match parse_settings(invocation.storage.as_deref()) {
		Ok(settings) => settings,
		Err(()) => {
			return notice_panel(
				invocation.storage.as_deref(),
				"Saved data is invalid. Nothing was saved.",
			);
		}
	};
	settings = match values_settings(&settings, &invocation.values) {
		Ok(settings) => settings,
		Err(notice) => return form(&settings, &invocation.values, notice),
	};
	panel_with_storage(&settings, &invocation.values, "Ping rules saved.")
}

fn propose(input: &MessageActionInvocation) -> AppOutput {
	let invocation = &input.invocation.invocation;
	let settings = match parse_settings(invocation.storage.as_deref()) {
		Ok(settings) => settings,
		Err(()) => {
			return notice_panel(
				invocation.storage.as_deref(),
				"Saved data is invalid. No reply was proposed.",
			);
		}
	};
	let mut settings = match values_settings(&settings, &invocation.values) {
		Ok(settings) => settings,
		Err(notice) => return form(&settings, &invocation.values, notice),
	};
	let Some(pending) = settings.pending.clone() else {
		return form(
			&settings,
			&invocation.values,
			"No message is prepared. Choose Reply using ping rules from a message menu.",
		);
	};
	let Some(content) = invocation.values.get("reply") else {
		return form(&settings, &invocation.values, "Reply text is missing.");
	};
	if content.trim().is_empty()
		|| content.len() > MAX_REPLY_BYTES
		|| content.chars().count() > 2000
		|| content
			.chars()
			.any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
	{
		return form(
			&settings,
			&invocation.values,
			"Reply text must be nonblank, use at most 2,000 characters, and fit the panel's 4,096-byte limit. Unsupported control characters are not allowed.",
		);
	}
	let listed = settings.users.iter().any(|user| user == &pending.author_id);
	let mention = if settings.only_ping_listed {
		listed
	} else {
		!listed
	};
	let pending_settings = settings.clone();
	settings.pending = None;
	let Ok(storage) = serde_json::to_string(&settings) else {
		return form(
			&pending_settings,
			&invocation.values,
			"Could not save the rules. No reply was proposed.",
		);
	};
	if storage.len() > MAX_STORAGE_BYTES {
		return form(
			&pending_settings,
			&invocation.values,
			"Settings exceed the storage limit. No reply was proposed.",
		);
	}
	AppOutput {
		output: Output {
			panel: vec![
				Element::Heading {
					text: "Review rule-based reply".into(),
				},
				Element::Text {
					text: format!(
						"The reply is configured to {} the selected author. Serein will send nothing unless you Apply.",
						if mention { "mention" } else { "not mention" }
					),
				},
			],
			storage: Some(storage),
			..Output::default()
		},
		effects: vec![HostEffect::AppAction {
			action: AppAction::SendReply {
				channel_id: pending.channel_id,
				message_id: pending.message_id,
				content: content.clone(),
				mention,
			},
		}],
	}
}

fn cancel(input: &MessageActionInvocation) -> AppOutput {
	let invocation = &input.invocation.invocation;
	let mut settings = match parse_settings(invocation.storage.as_deref()) {
		Ok(settings) => settings,
		Err(()) => {
			return notice_panel(
				invocation.storage.as_deref(),
				"Saved data is invalid. Use Clear rules and reply to remove it.",
			);
		}
	};
	settings.pending = None;
	panel_with_storage(&settings, &Default::default(), "Prepared reply canceled.")
}

fn clear() -> AppOutput {
	panel_with_storage(
		&Settings::default(),
		&Default::default(),
		"Rules and the prepared reply were cleared.",
	)
}

fn handle(input: MessageActionInvocation) -> AppOutput {
	match input.invocation.invocation.action.as_str() {
		"prepare" => prepare(&input),
		"open" => notice_panel(
			input.invocation.invocation.storage.as_deref(),
			"Configure saved user rules below.",
		),
		"save" => save(&input),
		"propose" => propose(&input),
		"cancel" => cancel(&input),
		"clear" => clear(),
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

	fn prepared(storage: &str, values: serde_json::Value) -> serde_json::Value {
		serde_json::json!({
			"action": "propose",
			"storage": storage,
			"values": values
		})
	}

	fn form_values(users: &str, mode: &str, reply: &str) -> serde_json::Value {
		serde_json::json!({
			"user-ids": users,
			"mode": mode,
			"reply": reply
		})
	}

	#[test]
	fn exact_user_rules_create_one_reviewed_reply_and_clear_pending_target() {
		let input = prepared(
			r#"{"users":["42"],"only_ping_listed":true,"pending":{"channel_id":"10","message_id":"20","author_id":"42"}}"#,
			form_values("42", ONLY_LISTED, "Hello"),
		);
		let output = run(input);
		assert!(matches!(
			output.effects.as_slice(),
			[HostEffect::AppAction {
				action: AppAction::SendReply {
					channel_id,
					message_id,
					content,
					mention: true
				}
			}] if channel_id == "10" && message_id == "20" && content == "Hello"
		));
		let saved: Settings =
			serde_json::from_str(output.output.storage.as_deref().unwrap()).unwrap();
		assert!(saved.pending.is_none());
	}

	#[test]
	fn excluded_user_does_not_get_a_mention() {
		let output = run(prepared(
			r#"{"users":["42"],"only_ping_listed":false,"pending":{"channel_id":"10","message_id":"20","author_id":"42"}}"#,
			form_values("42", EXCEPT_LISTED, "Hello"),
		));
		assert!(matches!(
			output.effects.as_slice(),
			[HostEffect::AppAction {
				action: AppAction::SendReply { mention: false, .. }
			}]
		));
	}

	#[test]
	fn invalid_ids_and_overlong_or_blank_replies_never_propose() {
		let cases = [
			("142invalid".to_owned(), "Hello".to_owned()),
			("42".to_owned(), String::new()),
			("42".to_owned(), "x".repeat(MAX_REPLY_BYTES + 1)),
		];
		for (users, reply) in cases {
			let output = run(prepared(
				r#"{"users":[],"pending":{"channel_id":"10","message_id":"20","author_id":"42"}}"#,
				form_values(&users, ONLY_LISTED, &reply),
			));
			assert!(output.effects.is_empty());
		}
	}

	#[test]
	fn malformed_or_missing_pending_target_never_proposes() {
		for storage in [
			r#"{"users":[],"pending":{"channel_id":"0","message_id":"20","author_id":"42"}}"#,
			r#"{"users":[]}"#,
		] {
			let output = run(prepared(storage, form_values("", ONLY_LISTED, "Hello")));
			assert!(output.effects.is_empty());
		}
	}

	#[test]
	fn preparing_a_message_stores_only_its_bounded_reference() {
		let output = run(serde_json::json!({
			"action": "prepare",
			"selected_message": "message body is not needed",
			"selected_message_ref": {
				"channel_id": "10",
				"message_id": "20",
				"author_id": "42"
			}
		}));
		let storage = output.output.storage.unwrap();
		assert!(!storage.contains("message body"));
		let settings: Settings = serde_json::from_str(&storage).unwrap();
		assert_eq!(
			settings.pending,
			Some(PendingReply {
				channel_id: "10".into(),
				message_id: "20".into(),
				author_id: "42".into(),
			})
		);
		assert!(output.effects.is_empty());
	}

	#[test]
	fn default_behavior_only_pings_an_exactly_listed_user() {
		let default_output = run(serde_json::json!({"action":"open"}));
		assert!(default_output.output.panel.iter().any(
			|element| matches!(element, Element::Select { id, value, .. } if id == "mode" && value == ONLY_LISTED)
		));

		let output = run(prepared(
			r#"{"users":["142"],"only_ping_listed":true,"pending":{"channel_id":"10","message_id":"20","author_id":"42"}}"#,
			form_values("142", ONLY_LISTED, "Hello"),
		));
		assert!(matches!(
			output.effects.as_slice(),
			[HostEffect::AppAction {
				action: AppAction::SendReply { mention: false, .. }
			}]
		));
	}

	#[test]
	fn rule_list_item_limit_is_enforced() {
		let users = (1..=MAX_USERS + 1)
			.map(|id| id.to_string())
			.collect::<Vec<_>>()
			.join(",");
		let output = run(prepared(
			r#"{"users":[],"pending":{"channel_id":"10","message_id":"20","author_id":"42"}}"#,
			form_values(&users, ONLY_LISTED, "Hello"),
		));
		assert!(output.effects.is_empty());
	}
}
