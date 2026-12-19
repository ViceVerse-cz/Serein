/*
 * Message Cleaner — a Serein port of EquicordPlus's MessageCleaner plugin.
 * Upstream: https://github.com/Chaython/EquicordPlus
 * at commit 81419e965380b30c5345c79097a1d9d7d2cbdad5
 * (src/userplugins/messageCleaner/index.tsx), GPL-3.0-or-later.
 * Copyright (c) 2026 Bash, Chaython and EquicordPlus contributors
 * Copyright (c) 2026 Serein port contributors
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 *
 * This program is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
 * GNU General Public License for more details.
 *
 * You should have received a copy of the GNU General Public License
 * along with this program. If not, see <https://www.gnu.org/licenses/>.
 */

use serde::{Deserialize, Serialize};
use serein_extension_sdk::{
	AppAction, AppInvocation, AppOutput, AppSnapshot, Element, HostEffect, Output, serde_json,
};

/// Timeline snapshots carry at most 50 loaded messages; the panel lists a prefix of them.
const LISTED: usize = 10;
/// Discord's snowflake epoch in Unix milliseconds.
const SNOWFLAKE_EPOCH_MS: u64 = 1_420_070_400_000;
const CORRUPT_STORAGE: &str = "Saved data is invalid. Nothing was changed; the stored value \
was left untouched. Clear skipped messages to reset it.";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Saved {
	#[serde(default)]
	only_own: bool,
	#[serde(default)]
	max_age_days: u32,
	#[serde(default)]
	skipped: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Candidate {
	channel_id: String,
	message_id: String,
	own: bool,
	age_days: u64,
}

/// Unix milliseconds encoded in a Discord snowflake message ID.
fn snowflake_ms(id: &str) -> Option<u64> {
	let snowflake: u64 = id.parse().ok()?;
	Some((snowflake >> 22).saturating_add(SNOWFLAKE_EPOCH_MS))
}

/// Own messages of the loaded timeline, oldest first, respecting the saved filters.
fn candidates(input: &AppInvocation, saved: &Saved, now: u64) -> Vec<Candidate> {
	let Some(app) = input.app.as_ref() else {
		return Vec::new();
	};
	let (Some(context), Some(timeline)) = (app.context.as_ref(), app.timeline.as_ref()) else {
		return Vec::new();
	};
	let Some(channel_id) = context.channel.as_ref().map(|channel| channel.id.clone()) else {
		return Vec::new();
	};
	let self_id = context.user.as_ref().map(|user| user.id.clone());
	let mut result: Vec<Candidate> = timeline
		.messages
		.iter()
		.filter(|message| !saved.skipped.contains(&message.id))
		.filter(|message| !saved.only_own || self_id.as_deref() == Some(message.author.id.as_str()))
		.filter(|message| {
			saved.max_age_days == 0
				|| snowflake_ms(&message.id).is_some_and(|sent| {
					now.saturating_sub(sent) <= u64::from(saved.max_age_days) * 86_400_000
				})
		})
		.map(|message| Candidate {
			channel_id: channel_id.clone(),
			message_id: message.id.clone(),
			own: self_id.as_deref() == Some(message.author.id.as_str()),
			age_days: snowflake_ms(&message.id)
				.map(|sent| now.saturating_sub(sent) / 86_400_000)
				.unwrap_or(0),
		})
		.collect();
	// Snowflakes encode their creation time, so sorting by them is oldest-first
	// regardless of how the host ordered the loaded messages.
	result.sort_by_key(|item| item.message_id.parse::<u64>().unwrap_or(u64::MAX));
	result
}

/// Wasm has no wall clock, so ages are measured against the newest loaded message.
fn now_ms(input: &AppInvocation) -> u64 {
	input
		.app
		.as_ref()
		.and_then(|app: &AppSnapshot| app.timeline.as_ref())
		.map(|timeline| {
			timeline
				.messages
				.iter()
				.filter_map(|message| snowflake_ms(&message.id))
				.max()
				.unwrap_or(0)
		})
		.unwrap_or(0)
}

fn note(text: impl Into<String>) -> AppOutput {
	AppOutput {
		output: Output {
			panel: vec![Element::Text { text: text.into() }],
			..Output::default()
		},
		..AppOutput::default()
	}
}

fn saved_from(input: &AppInvocation) -> Result<Saved, ()> {
	match input.invocation.storage.as_deref() {
		None => Ok(Saved::default()),
		Some(storage) => serde_json::from_str(storage).map_err(|_| ()),
	}
}

fn encode(output: &mut AppOutput, saved: &Saved) -> bool {
	match serde_json::to_string(saved) {
		Ok(encoded) if encoded.len() <= 16 * 1024 => {
			output.output.storage = Some(encoded);
			true
		}
		_ => false,
	}
}

fn conversation_label(input: &AppInvocation) -> String {
	input
		.app
		.as_ref()
		.and_then(|app| app.context.as_ref())
		.and_then(|context| context.channel.as_ref())
		.map(|channel| format!("{} (ID {})", channel.name, channel.id))
		.unwrap_or_else(|| "none selected".into())
}

fn form(input: &AppInvocation, saved: &Saved) -> AppOutput {
	let now = now_ms(input);
	let items = candidates(input, saved, now);
	let mut panel = vec![
		Element::Heading {
			text: "Message Cleaner".into(),
		},
		Element::Text {
			text: format!(
				"Lists loaded messages of the selected conversation and deletes them one \
				reviewed proposal at a time. This port cannot bulk-delete in the background. \
				Selected conversation: {}.",
				conversation_label(input)
			),
		},
		Element::Checkbox {
			id: "only-own".into(),
			label: "Delete only my own messages".into(),
			checked: saved.only_own,
		},
		Element::Slider {
			id: "max-age".into(),
			label: "Maximum age in days (0 = no limit)".into(),
			min: 0,
			max: 365,
			value: saved.max_age_days.min(365) as i32,
		},
		Element::Button {
			id: "reload".into(),
			label: "Refresh with these filters".into(),
		},
		Element::Separator,
		Element::Text {
			text: format!(
				"{} message(s) match. Ages are measured against the newest loaded message; \
				loading older history updates the list.",
				items.len()
			),
		},
	];
	for item in items.iter().take(LISTED) {
		panel.push(Element::Text {
			text: format!(
				"Message {} — {} — about {} day(s) old.",
				item.message_id,
				if item.own { "yours" } else { "another author" },
				item.age_days
			),
		});
	}
	if items.len() > LISTED {
		panel.push(Element::Text {
			text: format!("… and {} more matching messages.", items.len() - LISTED),
		});
	}
	if items.is_empty() {
		panel.push(Element::Text {
			text: "Nothing to delete: open a conversation, or loosen the filters. Skipped \
				messages stay hidden until cleared."
				.into(),
		});
	} else {
		panel.push(Element::Button {
			id: "delete-next".into(),
			label: "Propose deleting the oldest matching message".into(),
		});
		panel.push(Element::Button {
			id: "skip-next".into(),
			label: "Skip the oldest matching message".into(),
		});
	}
	panel.push(Element::Button {
		id: "clear-skips".into(),
		label: "Clear skipped messages".into(),
	});
	AppOutput {
		output: Output {
			panel,
			..Output::default()
		},
		..AppOutput::default()
	}
}

fn handle(input: AppInvocation) -> AppOutput {
	if input.app_event.is_some() || input.message_event.is_some() {
		return AppOutput::default();
	}
	let Ok(mut saved) = saved_from(&input) else {
		return note(CORRUPT_STORAGE);
	};
	let next_candidate =
		|saved: &Saved| candidates(&input, saved, now_ms(&input)).into_iter().next();
	match input.invocation.action.as_str() {
		"open" => form(&input, &saved),
		"reload" => {
			let only_own = match input.invocation.parse_value::<bool>("only-own") {
				Ok(Some(value)) => value,
				_ => return note("The own-messages checkbox was missing or malformed."),
			};
			let max_age = match input.invocation.parse_value::<i32>("max-age") {
				Ok(Some(value)) if (0..=365).contains(&value) => value as u32,
				_ => return note("Choose a maximum age from 0 through 365 days."),
			};
			saved.only_own = only_own;
			saved.max_age_days = max_age;
			let mut output = form(&input, &saved);
			if !encode(&mut output, &saved) {
				return note("The saved data could not be encoded; nothing was changed.");
			}
			output
		}
		"delete-next" => {
			let Some(item) = next_candidate(&saved) else {
				return note("Nothing to delete: open a conversation or loosen the filters.");
			};
			let mut output = form(&input, &saved);
			output.output.panel.push(Element::Text {
				text: format!(
					"Review the proposal and choose Apply to delete message {}. Deleting \
					cannot be undone; run the tool again for the next message.",
					item.message_id
				),
			});
			output.effects = vec![HostEffect::AppAction {
				action: AppAction::DeleteMessage {
					channel_id: item.channel_id,
					message_id: item.message_id,
				},
			}];
			output
		}
		"skip-next" => {
			let Some(item) = next_candidate(&saved) else {
				return note("Nothing to skip: no message currently matches the filters.");
			};
			saved.skipped.push(item.message_id.clone());
			if saved.skipped.len() > 200 {
				let overflow = saved.skipped.len() - 200;
				saved.skipped.drain(..overflow);
			}
			let mut output = form(&input, &saved);
			if !encode(&mut output, &saved) {
				return note("The saved data could not be encoded; nothing was changed.");
			}
			output.output.panel.push(Element::Text {
				text: format!("Skipped message {}.", item.message_id),
			});
			output
		}
		"clear-skips" => {
			if saved.skipped.is_empty() {
				return note("No skipped messages are saved.");
			}
			saved.skipped.clear();
			let mut output = form(&input, &saved);
			if !encode(&mut output, &saved) {
				return note("The saved data could not be encoded; nothing was changed.");
			}
			output.output.panel.push(Element::Text {
				text: "Skipped messages cleared.".into(),
			});
			output
		}
		_ => AppOutput::default(),
	}
}

serein_extension_sdk::export!(handle);

#[cfg(test)]
mod tests {
	use super::*;
	use serein_extension_sdk::{dispatch_typed, serde_json};

	fn invoke(value: serde_json::Value) -> AppOutput {
		let bytes = dispatch_typed(value.to_string().as_bytes(), handle).unwrap();
		serde_json::from_slice(&bytes).unwrap()
	}

	fn make_id(ms: u64) -> String {
		(((ms.saturating_sub(SNOWFLAKE_EPOCH_MS)) << 22) + 1).to_string()
	}

	/// Input JSON with the standard context plus a timeline of two loaded messages.
	fn input_json(
		action: &str,
		own: &str,
		foreign: &str,
		storage: Option<String>,
	) -> serde_json::Value {
		let mut value = serde_json::json!({
			"action": action,
			"app": {
				"context": {
					"connected": true,
					"user": {"id": "7", "name": "me"},
					"channel": {"id": "20", "name": "general", "kind": 0}
				},
				"timeline": {
					"channel_id": "20",
					"messages": [
						{
							"id": foreign,
							"author": {"id": "8", "name": "other"},
							"content": "x",
							"attachment_count": 0,
							"edited": false
						},
						{
							"id": own,
							"author": {"id": "7", "name": "me"},
							"content": "mine",
							"attachment_count": 0,
							"edited": false
						}
					],
					"truncated": false
				}
			}
		});
		if let Some(storage) = storage {
			value["storage"] = serde_json::Value::String(storage);
		}
		value
	}

	fn matching(output: &AppOutput, needle: &str) -> bool {
		output
			.output
			.panel
			.iter()
			.any(|element| matches!(element, Element::Text { text } if text.contains(needle)))
	}

	#[test]
	fn snowflake_epoch_matches_discord() {
		assert_eq!(snowflake_ms("1"), Some(SNOWFLAKE_EPOCH_MS));
		assert_eq!(snowflake_ms("x"), None);
	}

	#[test]
	fn open_lists_matching_messages() {
		let output = invoke(input_json(
			"open",
			&make_id(1_600_000_000_000),
			&make_id(1_600_100_000_000),
			None,
		));
		assert!(matching(&output, "2 message(s) match"));
	}

	#[test]
	fn own_filter_excludes_other_authors() {
		let output = invoke(input_json(
			"open",
			&make_id(1_600_000_000_000),
			&make_id(1_600_100_000_000),
			Some(r#"{"only_own":true,"max_age_days":0}"#.into()),
		));
		assert!(matching(&output, "1 message(s) match"));
	}

	#[test]
	fn age_filter_keeps_recent_messages() {
		let output = invoke(input_json(
			"open",
			&make_id(1_500_000_000_000),
			&make_id(1_600_100_000_000),
			Some(r#"{"only_own":false,"max_age_days":30}"#.into()),
		));
		// The old own message is beyond 30 days, so only the recent one matches.
		assert!(matching(&output, "1 message(s) match"));
	}

	#[test]
	fn delete_next_targets_oldest_matching_message() {
		let own = make_id(1_500_000_000_000);
		let output = invoke(input_json(
			"delete-next",
			&own,
			&make_id(1_600_100_000_000),
			None,
		));
		assert_eq!(output.effects.len(), 1);
		assert!(matches!(
			&output.effects[0],
			HostEffect::AppAction { action: AppAction::DeleteMessage { channel_id, message_id } }
				if channel_id == "20" && message_id == &own
		));
	}

	#[test]
	fn delete_next_without_context_explains() {
		let output = invoke(serde_json::json!({"action": "delete-next"}));
		assert!(output.effects.is_empty());
	}

	#[test]
	fn skip_next_hides_message_and_saves() {
		let own = make_id(1_500_000_000_000);
		let output = invoke(input_json(
			"skip-next",
			&own,
			&make_id(1_600_100_000_000),
			None,
		));
		let saved =
			serde_json::from_str::<Saved>(output.output.storage.as_deref().unwrap()).unwrap();
		assert_eq!(saved.skipped, [own]);
	}

	#[test]
	fn skipped_messages_are_not_deleted() {
		let own = make_id(1_500_000_000_000);
		let foreign = make_id(1_600_100_000_000);
		let storage = format!(r#"{{"only_own":false,"max_age_days":0,"skipped":["{own}"]}}"#);
		let output = invoke(input_json("delete-next", &own, &foreign, Some(storage)));
		assert!(matches!(
			&output.effects[0],
			HostEffect::AppAction { action: AppAction::DeleteMessage { message_id, .. } }
				if message_id == &foreign
		));
	}

	#[test]
	fn clear_skips_resets_the_list() {
		let own = make_id(1_500_000_000_000);
		let storage = format!(r#"{{"only_own":false,"max_age_days":0,"skipped":["{own}"]}}"#);
		let output = invoke(input_json(
			"clear-skips",
			&own,
			&make_id(1_600_100_000_000),
			Some(storage),
		));
		let saved =
			serde_json::from_str::<Saved>(output.output.storage.as_deref().unwrap()).unwrap();
		assert!(saved.skipped.is_empty());
	}

	#[test]
	fn reload_saves_filters() {
		let output = invoke(serde_json::json!({
			"action": "reload",
			"values": {"only-own": "true", "max-age": "14"}
		}));
		let saved =
			serde_json::from_str::<Saved>(output.output.storage.as_deref().unwrap()).unwrap();
		assert!(saved.only_own);
		assert_eq!(saved.max_age_days, 14);
	}

	#[test]
	fn reload_rejects_out_of_range_age() {
		let output = invoke(serde_json::json!({
			"action": "reload",
			"values": {"only-own": "true", "max-age": "9000"}
		}));
		assert!(output.output.storage.is_none());
		assert!(
			matches!(&output.output.panel[0], Element::Text { text } if text.contains("0 through 365"))
		);
	}

	#[test]
	fn corrupt_storage_is_reported() {
		let output = invoke(serde_json::json!({"action": "open", "storage": "{oops"}));
		assert!(output.output.storage.is_none());
		assert!(
			matches!(&output.output.panel[0], Element::Text { text } if text.contains("invalid"))
		);
	}
}
