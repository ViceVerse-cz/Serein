/*
 * Activity Rotator — a Serein plugin demonstrating the preview `scheduled`
 * tick capability. It keeps the shape of the rotation family of client mods
 * (Equicord's statusPresets and friends): a saved list of activity texts and
 * an interval; while enabled, the contributed custom activity advances
 * through the list.
 *
 * Upstream reference: https://github.com/Chaython/EquicordPlus
 * at commit 81419e965380b30c5345c79097a1d9d7d2cbdad5,
 * Copyright (c) 2026 Serein port contributors, GPL-3.0-or-later.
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
 *
 * Serein has no persistent plugin process: a `scheduled` tick is a fresh,
 * completion-paced invocation. The tick self-throttles through `tick_ms`
 * and only returns when the interval has passed, rotating the activity
 * stored in `rich_presence` and saving the new position in `storage`.
 * Publication still follows the account's activity-sharing preference.
 */

use serein_extension_sdk::{
	CustomRichPresence, Element, Invocation, Output, RichPresenceKind, RichPresenceOutput,
	RichPresenceUpdate, TickInvocation,
};

/// Rotation entries per saved list, kept small so the panel stays readable.
const MAX_ACTIVITIES: usize = 8;
/// Rotation interval bounds, in minutes.
const MIN_INTERVAL: u64 = 1;
const MAX_INTERVAL: u64 = 1440;

/// The saved rotation: application identity, texts, interval and position.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Rotation {
	application_id: String,
	application_name: String,
	activities: Vec<String>,
	interval_minutes: u64,
	index: usize,
	last_rotation_ms: u64,
}

fn presence(rotation: &Rotation, details: &str) -> CustomRichPresence {
	CustomRichPresence {
		application_id: rotation.application_id.clone(),
		name: rotation.application_name.clone(),
		kind: RichPresenceKind::Playing,
		details: Some(details.to_owned()),
		..CustomRichPresence::default()
	}
}

impl Rotation {
	fn parse(storage: Option<&str>) -> Option<Rotation> {
		let value: serde_json::Value = serde_json::from_str(storage?).ok()?;
		let activities = value
			.get("activities")?
			.as_array()?
			.iter()
			.filter_map(|entry| entry.as_str().map(str::to_owned))
			.take(MAX_ACTIVITIES)
			.collect::<Vec<_>>();
		let interval = value.get("interval_minutes")?.as_u64()?;
		if activities.is_empty() || !(MIN_INTERVAL..=MAX_INTERVAL).contains(&interval) {
			return None;
		}
		Some(Rotation {
			application_id: value.get("application_id")?.as_str()?.to_owned(),
			application_name: value.get("application_name")?.as_str()?.to_owned(),
			activities,
			interval_minutes: interval,
			index: value
				.get("index")
				.and_then(|index| index.as_u64())
				.unwrap_or_default() as usize,
			last_rotation_ms: value
				.get("last_rotation_ms")
				.and_then(|at| at.as_u64())
				.unwrap_or_default(),
		})
	}

	fn store(&self) -> String {
		serde_json::json!({
			"application_id": self.application_id,
			"application_name": self.application_name,
			"activities": self.activities,
			"interval_minutes": self.interval_minutes,
			"index": self.index,
			"last_rotation_ms": self.last_rotation_ms,
		})
		.to_string()
	}

	fn valid(&self) -> bool {
		!self.application_id.is_empty()
			&& self.application_id.len() <= 20
			&& self.application_id.bytes().all(|b| b.is_ascii_digit())
			&& !self.application_name.is_empty()
			&& self.application_name.len() <= 128
			&& self.activities.iter().all(|entry| {
				!entry.is_empty() && entry.len() <= 128 && !entry.chars().any(char::is_control)
			})
	}
}

fn text(value: impl Into<String>) -> Element {
	Element::Text { text: value.into() }
}

/// The settings form; `save` is the button action that receives its values.
fn form(rotation: Option<&Rotation>) -> Vec<Element> {
	let (application_id, application_name, activities, interval) = match rotation {
		Some(rotation) => (
			rotation.application_id.clone(),
			rotation.application_name.clone(),
			rotation.activities.join(", "),
			rotation.interval_minutes.to_string(),
		),
		None => Default::default(),
	};
	vec![
		Element::Heading {
			text: "Activity rotator".into(),
		},
		text("Rotate a custom activity through a saved list while the plugin is enabled."),
		Element::TextInput {
			id: "application-id".into(),
			label: "Application ID".into(),
			value: application_id,
		},
		Element::TextInput {
			id: "application-name".into(),
			label: "Application name".into(),
			value: application_name,
		},
		Element::TextInput {
			id: "activities".into(),
			label: "Activity texts (comma-separated)".into(),
			value: activities,
		},
		Element::TextInput {
			id: "interval".into(),
			label: "Interval (minutes)".into(),
			value: interval,
		},
		Element::Button {
			id: "save".into(),
			label: "Save rotation".into(),
		},
	]
}

fn with_panel(rotation: Option<&Rotation>, extra: Option<String>) -> RichPresenceOutput {
	let mut panel = form(rotation);
	if let Some(extra) = extra {
		panel.push(text(extra));
	}
	RichPresenceOutput {
		output: Output {
			panel,
			..Output::default()
		},
		rich_presence: None,
	}
}

/// Reads the tick's flattened base invocation, including its granted storage.
fn restore(input: &Invocation) -> Option<Rotation> {
	Rotation::parse(input.storage.as_deref()).filter(Rotation::valid)
}

fn handle(input: TickInvocation) -> RichPresenceOutput {
	let invocation = &input.invocation;
	match invocation.action.as_str() {
		"activate" => {
			let Some(rotation) = restore(invocation) else {
				// Nothing saved yet, or the saved value is corrupt: the open
				// panel explains how to set one up.
				return with_panel(None, None);
			};
			let details = rotation
				.activities
				.get(rotation.index % rotation.activities.len())
				.expect("rotation keeps at least one activity");
			RichPresenceOutput {
				output: Output::default(),
				rich_presence: Some(RichPresenceUpdate::Set {
					presence: Box::new(presence(&rotation, details)),
				}),
			}
		}
		"open" => with_panel(restore(invocation).as_ref(), None),
		"save" => {
			let application_id = invocation
				.value("application-id")
				.unwrap_or_default()
				.trim()
				.to_owned();
			let application_name = invocation
				.value("application-name")
				.unwrap_or_default()
				.trim()
				.to_owned();
			let activities: Vec<String> = invocation
				.value("activities")
				.unwrap_or_default()
				.split(',')
				.map(|entry| entry.trim().to_owned())
				.filter(|entry| !entry.is_empty())
				.take(MAX_ACTIVITIES)
				.collect();
			let interval = invocation
				.value("interval")
				.and_then(|value| value.parse::<u64>().ok())
				.unwrap_or_default();
			let rotation = Rotation {
				application_id,
				application_name,
				activities,
				interval_minutes: interval,
				index: 0,
				last_rotation_ms: 0,
			};
			if !rotation.valid()
				|| !(MIN_INTERVAL..=MAX_INTERVAL).contains(&rotation.interval_minutes)
			{
				return with_panel(
					None,
					Some("Save needs an application ID (digits), a name, 1-8 activity texts and an interval of 1-1440 minutes.".into()),
				);
			}
			RichPresenceOutput {
				output: Output {
					panel: form(Some(&rotation))
						.into_iter()
						.chain([text("Saved. The rotation begins at the next tick.")])
						.collect(),
					storage: Some(rotation.store()),
					..Output::default()
				},
				rich_presence: Some(RichPresenceUpdate::Set {
					presence: Box::new(presence(&rotation, &rotation.activities[0])),
				}),
			}
		}
		"rotate" => {
			// A tick self-throttles: until the interval passes it returns
			// nothing, costing one fresh Wasm run and no presence update.
			let Some(elapsed) = input.tick_ms else {
				return RichPresenceOutput::default();
			};
			let Some(rotation) = restore(invocation) else {
				return RichPresenceOutput::default();
			};
			if elapsed.saturating_sub(rotation.last_rotation_ms)
				< rotation.interval_minutes * 60_000
			{
				return RichPresenceOutput::default();
			}
			let mut rotation = rotation;
			rotation.index = (rotation.index + 1) % rotation.activities.len();
			rotation.last_rotation_ms = elapsed;
			let details = rotation
				.activities
				.get(rotation.index)
				.expect("rotation keeps at least one activity")
				.clone();
			RichPresenceOutput {
				output: Output {
					storage: Some(rotation.store()),
					..Output::default()
				},
				rich_presence: Some(RichPresenceUpdate::Set {
					presence: Box::new(presence(&rotation, &details)),
				}),
			}
		}
		_ => RichPresenceOutput::default(),
	}
}

serein_extension_sdk::export!(handle);

#[cfg(test)]
mod tests {
	use super::*;
	use serein_extension_sdk::dispatch_typed;

	fn invoke(json: serde_json::Value) -> RichPresenceOutput {
		let bytes = dispatch_typed(json.to_string().as_bytes(), handle).expect("valid dispatch");
		serde_json::from_slice(&bytes).expect("valid output")
	}

	fn rotation_json(index: usize, last: u64) -> String {
		serde_json::json!({
			"application_id": "123456789012345678",
			"application_name": "Rotating",
			"activities": ["first activity", "second activity"],
			"interval_minutes": 10,
			"index": index,
			"last_rotation_ms": last
		})
		.to_string()
	}

	#[test]
	fn save_validates_every_field() {
		let saved = invoke(serde_json::json!({
			"action": "save",
			"values": {
				"application-id": "123456789012345678",
				"application-name": "Rotating",
				"activities": "alpha, beta, gamma",
				"interval": "15"
			}
		}));
		let stored: serde_json::Value =
			serde_json::from_str(&saved.output.storage.expect("storage saved")).unwrap();
		assert_eq!(stored["activities"].as_array().map(Vec::len), Some(3));
		assert_eq!(stored["interval_minutes"], 15);
		assert!(saved.rich_presence.is_some());

		let rejected = invoke(serde_json::json!({
			"action": "save",
			"values": {
				"application-id": "not-digits",
				"application-name": "",
				"activities": "",
				"interval": "0"
			}
		}));
		assert!(rejected.output.storage.is_none());
		assert!(rejected.rich_presence.is_none());
	}

	#[test]
	fn save_clips_overlong_lists() {
		let nine: Vec<String> = (0..9).map(|i| format!("activity {i}")).collect();
		let saved = invoke(serde_json::json!({
			"action": "save",
			"values": {
				"application-id": "123456789012345678",
				"application-name": "Rotating",
				"activities": nine.join(","),
				"interval": "5"
			}
		}));
		let stored: serde_json::Value =
			serde_json::from_str(&saved.output.storage.expect("storage saved")).unwrap();
		assert_eq!(stored["activities"].as_array().map(Vec::len), Some(8));
	}

	#[test]
	fn activation_restores_the_saved_activity() {
		let output = invoke(serde_json::json!({
			"action": "activate",
			"storage": rotation_json(1, 0)
		}));
		match output.rich_presence {
			Some(RichPresenceUpdate::Set { presence }) => {
				assert_eq!(presence.details.as_deref(), Some("second activity"));
				assert_eq!(presence.application_id, "123456789012345678");
			}
			other => panic!("expected a restored presence, got {other:?}"),
		}
	}

	#[test]
	fn corrupt_storage_falls_back_to_the_form() {
		let output = invoke(serde_json::json!({
			"action": "activate",
			"storage": "{\"activities\":[]}"
		}));
		assert!(output.rich_presence.is_none());
		assert!(!output.output.panel.is_empty());
	}

	#[test]
	fn tick_waits_for_the_interval() {
		let early = invoke(serde_json::json!({
			"action": "rotate",
			"tick_ms": 60_000,
			"storage": rotation_json(0, 0)
		}));
		assert_eq!(early, RichPresenceOutput::default());
	}

	#[test]
	fn tick_rotates_after_the_interval_and_saves_position() {
		let late = invoke(serde_json::json!({
			"action": "rotate",
			"tick_ms": 600_001,
			"storage": rotation_json(0, 0)
		}));
		match &late.rich_presence {
			Some(RichPresenceUpdate::Set { presence }) => {
				assert_eq!(presence.details.as_deref(), Some("second activity"));
			}
			other => panic!("expected a rotation, got {other:?}"),
		}
		let stored: serde_json::Value =
			serde_json::from_str(&late.output.storage.expect("position saved")).unwrap();
		assert_eq!(stored["index"], 1);
		assert_eq!(stored["last_rotation_ms"], 600_001);
	}

	#[test]
	fn tick_wraps_around_the_list() {
		let wrapped = invoke(serde_json::json!({
			"action": "rotate",
			"tick_ms": 1_200_000,
			"storage": rotation_json(1, 0)
		}));
		match &wrapped.rich_presence {
			Some(RichPresenceUpdate::Set { presence }) => {
				assert_eq!(presence.details.as_deref(), Some("first activity"));
			}
			other => panic!("expected a wrap, got {other:?}"),
		}
	}

	#[test]
	fn tick_without_storage_does_nothing() {
		assert_eq!(
			invoke(serde_json::json!({"action": "rotate", "tick_ms": 600_000})),
			RichPresenceOutput::default()
		);
	}

	#[test]
	fn open_shows_the_form_with_saved_values() {
		let output = invoke(serde_json::json!({
			"action": "open",
			"storage": rotation_json(0, 0)
		}));
		let rendered = serde_json::to_string(&output.output.panel).expect("serializable");
		assert!(rendered.contains("application-id"));
		assert!(rendered.contains("first activity"));
	}

	#[test]
	fn unknown_actions_do_nothing() {
		assert_eq!(
			invoke(serde_json::json!({"action": "nonsense"})),
			RichPresenceOutput::default()
		);
	}
}
