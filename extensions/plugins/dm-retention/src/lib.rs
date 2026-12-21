/*
 * DM Retention — a Serein port of EquicordPlus's AutoDeleteDMs plugin.
 * Upstream: https://github.com/Chaython/EquicordPlus
 * at commit 81419e965380b30c5345c79097a1d9d7d2cbdad5
 * (src/userplugins/autoDeleteDms/index.tsx), GPL-3.0-or-later.
 * Copyright (c) 2026 Chaython and EquicordPlus contributors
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
	AppAction, AppInvocation, AppOutput, AppSnapshot, Element, HostEffect, MessageEventKind,
	Output, serde_json,
};

/// Tracked messages are capped like a bounded queue: the oldest are dropped first.
const MAX_ITEMS: usize = 200;
/// At most this many due items are listed on the panel.
const LISTED_DUE: usize = 8;
/// Discord's snowflake epoch in Unix milliseconds.
const SNOWFLAKE_EPOCH_MS: u64 = 1_420_070_400_000;

const CORRUPT_STORAGE: &str = "Saved settings are invalid. Nothing was changed; the stored \
value was left untouched. Save settings again to replace them.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Unit {
	Seconds,
	Minutes,
	Hours,
}

impl Unit {
	fn milliseconds(self, value: u32) -> u64 {
		match self {
			Self::Seconds => u64::from(value) * 1_000,
			Self::Minutes => u64::from(value) * 60_000,
			Self::Hours => u64::from(value) * 3_600_000,
		}
	}

	fn label(self) -> &'static str {
		match self {
			Self::Seconds => "seconds",
			Self::Minutes => "minutes",
			Self::Hours => "hours",
		}
	}
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
	#[serde(default)]
	enabled: bool,
	#[serde(default = "default_value")]
	value: u32,
	#[serde(default = "default_unit")]
	unit: Unit,
}

fn default_value() -> u32 {
	24
}

fn default_unit() -> Unit {
	Unit::Hours
}

impl Default for Settings {
	fn default() -> Self {
		Self {
			enabled: true,
			value: default_value(),
			unit: default_unit(),
		}
	}
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
	channel_id: String,
	message_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Saved {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	self_id: Option<String>,
	#[serde(default)]
	settings: Settings,
	#[serde(default)]
	items: Vec<Item>,
}

/// Unix milliseconds encoded in a Discord snowflake message ID.
fn snowflake_ms(id: &str) -> Option<u64> {
	let snowflake: u64 = id.parse().ok()?;
	Some((snowflake >> 22).saturating_add(SNOWFLAKE_EPOCH_MS))
}

/// The freshest snowflake visible to the handler: Wasm has no wall clock, so item ages
/// are measured against the newest loaded or tracked message.
fn now_ms(saved: &Saved, app: Option<&AppSnapshot>) -> u64 {
	let mut now = 0;
	for item in &saved.items {
		if let Some(ms) = snowflake_ms(&item.message_id) {
			now = now.max(ms);
		}
	}
	if let Some(timeline) = app.and_then(|app| app.timeline.as_ref()) {
		for message in &timeline.messages {
			if let Some(ms) = snowflake_ms(&message.id) {
				now = now.max(ms);
			}
		}
	}
	now
}

fn is_due(item: &Item, now: u64, retention_ms: u64) -> bool {
	snowflake_ms(&item.message_id).is_some_and(|sent| now >= sent.saturating_add(retention_ms))
}

fn due_items(saved: &Saved, now: u64, retention_ms: u64) -> Vec<&Item> {
	saved
		.items
		.iter()
		.filter(|item| is_due(item, now, retention_ms))
		.collect()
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
	let mut text = serde_json::to_string(saved).ok();
	if let Some(encoded) = text.take().filter(|encoded| encoded.len() <= 32 * 1024) {
		output.output.storage = Some(encoded);
		true
	} else {
		false
	}
}

fn channel_label(input: &AppInvocation) -> String {
	input
		.app
		.as_ref()
		.and_then(|app| app.context.as_ref())
		.and_then(|context| context.channel.as_ref())
		.map(|channel| format!("{} (ID {})", channel.name, channel.id))
		.unwrap_or_else(|| "no selected conversation".into())
}

fn handle(input: AppInvocation) -> AppOutput {
	if let Some(event) = input.message_event.as_ref() {
		return track_event(&input, event);
	}
	if input.app_event.is_some() {
		return AppOutput::default();
	}
	match input.invocation.action.as_str() {
		"open" => open(&input),
		"save" => save(&input),
		"delete-next" => delete_next(&input),
		"forget-oldest" => forget_oldest(&input),
		_ => AppOutput::default(),
	}
}

/// Records the user's own messages from the active conversation and drops deleted ones.
fn track_event(input: &AppInvocation, event: &serein_extension_sdk::MessageEvent) -> AppOutput {
	let Ok(mut saved) = saved_from(input) else {
		return AppOutput::default();
	};
	let mut output = AppOutput::default();
	match event.kind {
		MessageEventKind::Create => {
			let own = event
				.author_id
				.as_deref()
				.is_some_and(|author| saved.self_id.as_deref() == Some(author));
			if !own || !saved.settings.enabled {
				return AppOutput::default();
			}
			if saved
				.items
				.iter()
				.any(|item| item.message_id == event.message_id)
			{
				return AppOutput::default();
			}
			saved.items.push(Item {
				channel_id: event.channel_id.clone(),
				message_id: event.message_id.clone(),
			});
			if saved.items.len() > MAX_ITEMS {
				let overflow = saved.items.len() - MAX_ITEMS;
				saved.items.drain(..overflow);
			}
			encode(&mut output, &saved);
			output
		}
		MessageEventKind::Delete => {
			let before = saved.items.len();
			saved
				.items
				.retain(|item| item.message_id != event.message_id);
			if saved.items.len() == before {
				return AppOutput::default();
			}
			encode(&mut output, &saved);
			output
		}
		MessageEventKind::Update | MessageEventKind::Shown => AppOutput::default(),
	}
}

fn form(input: &AppInvocation, saved: &Saved) -> AppOutput {
	let now = now_ms(saved, input.app.as_ref());
	let retention_ms = saved.settings.unit.milliseconds(saved.settings.value);
	let due = due_items(saved, now, retention_ms);
	let mut panel = vec![
		Element::Heading {
			text: "DM Retention".into(),
		},
		Element::Text {
			text: format!(
				"Tracks the messages you send in the conversation you have open, and \
				reminds you to delete them once they are older than the retention time. \
				Deletion is always one reviewed proposal at a time; this port cannot \
				delete anything automatically. Selected conversation: {}.",
				channel_label(input)
			),
		},
		Element::Checkbox {
			id: "enabled".into(),
			label: "Track messages I send in the open conversation".into(),
			checked: saved.settings.enabled,
		},
		Element::Slider {
			id: "value".into(),
			label: "Delete after (value)".into(),
			min: 1,
			max: 168,
			value: saved.settings.value.clamp(1, 168) as i32,
		},
		Element::Select {
			id: "unit".into(),
			label: "Time unit".into(),
			options: vec!["seconds".into(), "minutes".into(), "hours".into()],
			value: saved.settings.unit.label().into(),
		},
		Element::Button {
			id: "save".into(),
			label: "Save settings".into(),
		},
		Element::Separator,
		Element::Text {
			text: format!(
				"{} tracked message(s); {} due. Ages are measured against the newest \
				loaded or tracked message, so open a conversation to refresh the estimate.",
				saved.items.len(),
				due.len()
			),
		},
	];
	for item in due.iter().take(LISTED_DUE) {
		panel.push(Element::Text {
			text: format!(
				"Message {} in conversation {} is due.",
				item.message_id, item.channel_id
			),
		});
	}
	if due.len() > LISTED_DUE {
		panel.push(Element::Text {
			text: format!("… and {} more due messages.", due.len() - LISTED_DUE),
		});
	}
	if !due.is_empty() {
		panel.push(Element::Button {
			id: "delete-next".into(),
			label: "Propose deleting the oldest due message".into(),
		});
	}
	panel.push(Element::Button {
		id: "forget-oldest".into(),
		label: "Forget the oldest tracked message".into(),
	});
	AppOutput {
		output: Output {
			panel,
			..Output::default()
		},
		..AppOutput::default()
	}
}

/// The panel's headline button runs `delete-next`; rendering only reads the input.
fn open(input: &AppInvocation) -> AppOutput {
	let Ok(mut saved) = saved_from(input) else {
		return note(CORRUPT_STORAGE);
	};
	let self_id = input
		.app
		.as_ref()
		.and_then(|app| app.context.as_ref())
		.and_then(|context| context.user.as_ref())
		.map(|user| user.id.clone());
	if let Some(self_id) = self_id
		&& saved.self_id.as_deref() != Some(self_id.as_str())
	{
		saved.self_id = Some(self_id.clone());
		let mut output = form(input, &saved);
		if !encode(&mut output, &saved) {
			return note("The saved state could not be encoded; nothing was changed.");
		}
		return output;
	}
	if saved.self_id.is_none() {
		let mut panel = form(input, &saved).output.panel;
		panel.insert(
			1,
			Element::Text {
				text: "The current account is unavailable, so tracking cannot start yet. \
					Reopen this tool while connected."
					.into(),
			},
		);
		return AppOutput {
			output: Output {
				panel,
				..Output::default()
			},
			..AppOutput::default()
		};
	}
	form(input, &saved)
}

fn save(input: &AppInvocation) -> AppOutput {
	let Ok(mut saved) = saved_from(input) else {
		return note(CORRUPT_STORAGE);
	};
	let enabled = match input.invocation.parse_value::<bool>("enabled") {
		Ok(Some(value)) => value,
		_ => return note("The enabled checkbox was missing or malformed."),
	};
	let value = match input.invocation.parse_value::<i32>("value") {
		Ok(Some(value)) if (1..=168).contains(&value) => value as u32,
		_ => return note("Choose a retention value from 1 through 168."),
	};
	let unit = match input.invocation.value("unit") {
		Some("seconds") => Unit::Seconds,
		Some("minutes") => Unit::Minutes,
		Some("hours") => Unit::Hours,
		_ => return note("Choose seconds, minutes or hours as the time unit."),
	};
	saved.settings = Settings {
		enabled,
		value,
		unit,
	};
	let mut output = form(input, &saved);
	if !encode(&mut output, &saved) {
		return note("The saved state could not be encoded; nothing was changed.");
	}
	output.output.panel.push(Element::Text {
		text: "Settings saved.".into(),
	});
	output
}

/// Proposes deleting the oldest due message in the selected conversation. The host
/// requires the message to still be loaded there, so other conversations' items wait.
fn delete_next(input: &AppInvocation) -> AppOutput {
	let Ok(saved) = saved_from(input) else {
		return note(CORRUPT_STORAGE);
	};
	let Some(channel_id) = input
		.app
		.as_ref()
		.and_then(|app| app.context.as_ref())
		.and_then(|context| context.channel.as_ref())
		.map(|channel| channel.id.clone())
	else {
		return note("Open the conversation whose due messages you want to delete first.");
	};
	let retention_ms = saved.settings.unit.milliseconds(saved.settings.value);
	let now = now_ms(&saved, input.app.as_ref());
	let Some(item) = saved
		.items
		.iter()
		.find(|item| item.channel_id == channel_id && is_due(item, now, retention_ms))
	else {
		return note(
			"No due message in the selected conversation. Deletion targets the \
			conversation you have open.",
		);
	};
	let mut output = form(input, &saved);
	output.output.panel.push(Element::Text {
		text: format!(
			"Review the proposal and choose Apply to delete message {}. Choose Apply \
			again on the next proposal for the following message; deletion cannot be undone.",
			item.message_id
		),
	});
	output.effects = vec![HostEffect::AppAction {
		action: AppAction::DeleteMessage {
			channel_id: item.channel_id.clone(),
			message_id: item.message_id.clone(),
		},
	}];
	output
}

fn forget_oldest(input: &AppInvocation) -> AppOutput {
	let Ok(mut saved) = saved_from(input) else {
		return note(CORRUPT_STORAGE);
	};
	if saved.items.is_empty() {
		return note("No tracked message to forget.");
	}
	let removed = saved.items.remove(0);
	let mut output = form(input, &saved);
	if !encode(&mut output, &saved) {
		return note("The saved state could not be encoded; nothing was changed.");
	}
	output.output.panel.push(Element::Text {
		text: format!(
			"Forgot message {} in conversation {}.",
			removed.message_id, removed.channel_id
		),
	});
	output
}

serein_extension_sdk::export!(handle);

#[cfg(test)]
mod tests {
	use super::*;
	use serein_extension_sdk::dispatch_typed;

	fn invoke(json: &str) -> AppOutput {
		let bytes = dispatch_typed(json.as_bytes(), handle).unwrap();
		serde_json::from_slice(&bytes).unwrap()
	}

	fn make_id(ms: u64) -> String {
		(((ms.saturating_sub(SNOWFLAKE_EPOCH_MS)) << 22) + 1).to_string()
	}

	#[test]
	fn snowflake_epoch_matches_discord() {
		assert_eq!(snowflake_ms("1"), Some(SNOWFLAKE_EPOCH_MS));
		assert_eq!(snowflake_ms("0"), Some(SNOWFLAKE_EPOCH_MS));
		assert_eq!(snowflake_ms("abc"), None);
	}

	#[test]
	fn track_appends_own_message_and_saves() {
		let storage =
			r#"{"self_id":"7","settings":{"enabled":true,"value":24,"unit":"hours"},"items":[]}"#;
		let output = invoke(&format!(
			r#"{{"action":"track","storage":{storage:?},"message_event":{{"kind":"create","channel_id":"20","message_id":"{}","author_id":"7","content":"hi"}}}}"#,
			make_id(1_500_000_000_000)
		));
		let saved =
			serde_json::from_str::<Saved>(output.output.storage.as_deref().unwrap()).unwrap();
		assert_eq!(saved.items.len(), 1);
		assert_eq!(saved.items[0].channel_id, "20");
	}

	#[test]
	fn track_ignores_other_authors_and_duplicates() {
		let foreign = invoke(
			r#"{"action":"track","storage":"{\"self_id\":\"7\",\"items\":[{\"channel_id\":\"20\",\"message_id\":\"900\"}]}","message_event":{"kind":"create","channel_id":"20","message_id":"901","author_id":"8","content":"hi"}}"#,
		);
		assert!(foreign.output.storage.is_none());

		let duplicate = invoke(
			r#"{"action":"track","storage":"{\"self_id\":\"7\",\"items\":[{\"channel_id\":\"20\",\"message_id\":\"900\"}]}","message_event":{"kind":"create","channel_id":"20","message_id":"900","author_id":"7","content":"hi"}}"#,
		);
		assert!(duplicate.output.storage.is_none());
	}

	#[test]
	fn track_respects_disabled_setting() {
		let output = invoke(
			r#"{"action":"track","storage":"{\"self_id\":\"7\",\"settings\":{\"enabled\":false,\"value\":24,\"unit\":\"hours\"}}","message_event":{"kind":"create","channel_id":"20","message_id":"900","author_id":"7","content":"hi"}}"#,
		);
		assert!(output.output.storage.is_none());
	}

	#[test]
	fn track_caps_the_queue() {
		let mut items = String::from("[");
		for index in 0..MAX_ITEMS {
			if index > 0 {
				items.push(',');
			}
			items.push_str(&format!(
				r#"{{"channel_id":"20","message_id":"{}"}}"#,
				make_id(1_500_000_000_000 + index as u64)
			));
		}
		items.push(']');
		let storage = format!(r#"{{"self_id":"7","items":{items}}}"#);
		let output = invoke(&format!(
			r#"{{"action":"track","storage":{storage:?},"message_event":{{"kind":"create","channel_id":"20","message_id":"{}","author_id":"7","content":"hi"}}}}"#,
			make_id(1_500_000_000_000 + 500)
		));
		let saved =
			serde_json::from_str::<Saved>(output.output.storage.as_deref().unwrap()).unwrap();
		assert_eq!(saved.items.len(), MAX_ITEMS);
		// The oldest message was dropped to keep the newest ones.
		assert_eq!(
			saved.items.first().unwrap().message_id,
			make_id(1_500_000_000_001)
		);
	}

	#[test]
	fn delete_event_removes_tracked_item() {
		let output = invoke(
			r#"{"action":"track","storage":"{\"self_id\":\"7\",\"items\":[{\"channel_id\":\"20\",\"message_id\":\"900\"}]}","message_event":{"kind":"delete","channel_id":"20","message_id":"900"}}"#,
		);
		let saved =
			serde_json::from_str::<Saved>(output.output.storage.as_deref().unwrap()).unwrap();
		assert!(saved.items.is_empty());
	}

	#[test]
	fn event_results_have_no_panel_or_effects() {
		let output = invoke(
			r#"{"action":"track","storage":"{\"self_id\":\"7\",\"items\":[]}","message_event":{"kind":"create","channel_id":"20","message_id":"900","author_id":"7","content":"hi"}}"#,
		);
		assert!(output.output.panel.is_empty());
		assert!(output.effects.is_empty());
	}

	#[test]
	fn delete_next_proposes_oldest_due_in_selected_channel() {
		let old = make_id(1_500_000_000_000);
		let recent = make_id(1_600_000_000_000);
		let storage = format!(
			r#"{{"self_id":"7","settings":{{"enabled":true,"value":1,"unit":"hours"}},"items":[{{"channel_id":"20","message_id":"{old}"}},{{"channel_id":"21","message_id":"{old}"}},{{"channel_id":"20","message_id":"{recent}"}}]}}"#
		);
		let output = invoke(&format!(
			r#"{{"action":"delete-next","storage":{storage:?},"app":{{"context":{{"connected":true,"channel":{{"id":"20","name":"dm","kind":1}}}},"timeline":{{"channel_id":"20","messages":[{{"id":"{recent}","author":{{"id":"7","name":"me"}},"content":"latest","attachment_count":0,"edited":false}}],"truncated":false}}}}}}"#
		));
		assert_eq!(output.effects.len(), 1);
		assert!(matches!(
			&output.effects[0],
			HostEffect::AppAction { action: AppAction::DeleteMessage { channel_id, message_id } }
				if channel_id == "20" && message_id == &old
		));
	}

	#[test]
	fn delete_next_explains_when_nothing_due() {
		let output = invoke(
			r#"{"action":"delete-next","storage":"{\"self_id\":\"7\",\"items\":[]}","app":{"context":{"connected":true,"channel":{"id":"20","name":"dm","kind":1}}}}"#,
		);
		assert!(output.effects.is_empty());
		assert!(
			matches!(&output.output.panel[0], Element::Text { text } if text.contains("No due message"))
		);
	}

	#[test]
	fn delete_next_requires_selected_channel() {
		let output =
			invoke(r#"{"action":"delete-next","storage":"{\"self_id\":\"7\",\"items\":[]}"}"#);
		assert!(output.effects.is_empty());
	}

	#[test]
	fn save_round_trips_settings() {
		let output = invoke(
			r#"{"action":"save","values":{"enabled":"true","value":"30","unit":"minutes"},"storage":"{\"self_id\":\"7\"}"}"#,
		);
		let saved =
			serde_json::from_str::<Saved>(output.output.storage.as_deref().unwrap()).unwrap();
		assert_eq!(
			saved.settings,
			Settings {
				enabled: true,
				value: 30,
				unit: Unit::Minutes
			}
		);
	}

	#[test]
	fn save_rejects_out_of_range_value() {
		let output = invoke(
			r#"{"action":"save","values":{"enabled":"true","value":"500","unit":"minutes"}}"#,
		);
		assert!(output.output.storage.is_none());
		assert!(
			matches!(&output.output.panel[0], Element::Text { text } if text.contains("1 through 168"))
		);
	}

	#[test]
	fn forget_oldest_removes_and_reports() {
		let output = invoke(
			r#"{"action":"forget-oldest","storage":"{\"self_id\":\"7\",\"items\":[{\"channel_id\":\"20\",\"message_id\":\"100\"},{\"channel_id\":\"20\",\"message_id\":\"200\"}]}"}"#,
		);
		let saved =
			serde_json::from_str::<Saved>(output.output.storage.as_deref().unwrap()).unwrap();
		assert_eq!(saved.items.len(), 1);
		assert_eq!(saved.items[0].message_id, "200");
	}

	#[test]
	fn corrupt_storage_is_reported() {
		let output = invoke(r#"{"action":"open","storage":"{oops"}"#);
		assert!(output.output.storage.is_none());
		assert!(
			matches!(&output.output.panel[0], Element::Text { text } if text.contains("invalid"))
		);
	}
}
