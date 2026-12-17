/*
 * Server Mute Watch — a Serein port of EquicordPlus's AutoUnmute plugin.
 * Upstream: https://github.com/Chaython/EquicordPlus
 * at commit 81419e965380b30c5345c79097a1d9d7d2cbdad5
 * (src/userplugins/autoUnmute/index.ts), GPL-3.0-or-later.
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
	AppInvocation, AppOutput, AppSnapshot, Element, Output, VoiceRosterEntry, serde_json,
};

/// Bounded mute-state change log.
const MAX_LOG: usize = 30;
const LISTED: usize = 10;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Saved {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	self_id: Option<String>,
	#[serde(default)]
	log: Vec<String>,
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

fn note(text: impl Into<String>) -> AppOutput {
	AppOutput {
		output: Output {
			panel: vec![Element::Text { text: text.into() }],
			..Output::default()
		},
		..AppOutput::default()
	}
}

/// Your own roster row, if you are in a voice channel the host tracks.
fn own_entry(app: Option<&AppSnapshot>, self_id: &str) -> Option<VoiceRosterEntry> {
	app.and_then(|app| app.voice.as_ref())?
		.roster
		.iter()
		.find(|entry| entry.user_id == self_id)
		.cloned()
}

/// Appends a change line when your server mute or deafen state differs from the last
/// recorded one. Returns whether the log grew.
fn record(saved: &mut Saved, app: Option<&AppSnapshot>) -> bool {
	let Some(self_id) = saved.self_id.clone() else {
		return false;
	};
	let Some(entry) = own_entry(app, &self_id) else {
		return false;
	};
	let muted = entry.server_muted;
	let deafened = entry.server_deafened;
	let line = format!(
		"Server {} at {}.",
		if muted && deafened {
			"mute and deafen".to_owned()
		} else if muted {
			"mute".to_owned()
		} else if deafened {
			"deafen".to_owned()
		} else {
			"mute lifted".to_owned()
		},
		entry.channel_id
	);
	// The last line's channel plus flags mark the previous state.
	if saved.log.last().is_some_and(|last| *last == line) {
		return false;
	}
	saved.log.push(line);
	if saved.log.len() > MAX_LOG {
		let overflow = saved.log.len() - MAX_LOG;
		saved.log.drain(..overflow);
	}
	true
}

fn form(saved: &Saved) -> AppOutput {
	let mut panel = vec![
		Element::Heading {
			text: "Server Mute Watch".into(),
		},
		Element::Text {
			text: "Upstream AutoUnmute removed server mutes through the Discord API. \
				Serein plugins cannot moderate members, so this port watches your own \
				server mute and deafen state and records every change here. Ask a \
				moderator (or use the server's own controls) to lift a server mute."
				.into(),
		},
	];
	if saved.log.is_empty() {
		panel.push(Element::Text {
			text: "No server mute changes recorded yet.".into(),
		});
	} else {
		panel.push(Element::Text {
			text: format!("Recorded changes ({} shown):", saved.log.len().min(LISTED)),
		});
		for line in saved.log.iter().rev().take(LISTED) {
			panel.push(Element::Text { text: line.clone() });
		}
		if saved.log.len() > LISTED {
			panel.push(Element::Text {
				text: format!("… and {} earlier changes.", saved.log.len() - LISTED),
			});
		}
		panel.push(Element::Button {
			id: "clear-log".into(),
			label: "Clear the mute log".into(),
		});
	}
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
		let Ok(mut saved) = saved_from(&input) else {
			return AppOutput::default();
		};
		// Voice events carry the snapshots your grants allow; app_context supplies the
		// account ID without a separate read of message data.
		if saved.self_id.is_none()
			&& let Some(user) = input
				.app
				.as_ref()
				.and_then(|app| app.context.as_ref())
				.and_then(|context| context.user.as_ref())
		{
			saved.self_id = Some(user.id.clone());
		}
		if record(&mut saved, input.app.as_ref()) {
			let mut output = AppOutput::default();
			if !encode(&mut output, &saved) {
				return AppOutput::default();
			}
			return output;
		}
		return AppOutput::default();
	}
	match input.invocation.action.as_str() {
		"open" => {
			let Ok(mut saved) = saved_from(&input) else {
				return note("Saved data is invalid; nothing was changed.");
			};
			if saved.self_id.is_none()
				&& let Some(user) = input
					.app
					.as_ref()
					.and_then(|app| app.context.as_ref())
					.and_then(|context| context.user.as_ref())
			{
				saved.self_id = Some(user.id.clone());
			}
			match (&saved.self_id, input.app.as_ref()) {
				(Some(self_id), app) => {
					if let Some(entry) = app.and_then(|app| own_entry(Some(app), self_id)) {
						let status = if entry.server_muted || entry.server_deafened {
							format!(
								"You are currently server-muted{}.",
								if entry.server_deafened {
									" and deafened"
								} else {
									""
								}
							)
						} else {
							"You are not server-muted.".to_owned()
						};
						let mut output = form(&saved);
						output
							.output
							.panel
							.insert(1, Element::Text { text: status });
						output
					} else {
						form(&saved)
					}
				}
				(None, _) => form(&saved),
			}
		}
		"clear-log" => {
			let Ok(mut saved) = saved_from(&input) else {
				return note("Saved data is invalid; nothing was changed.");
			};
			if saved.log.is_empty() {
				return note("The mute log is already empty.");
			}
			saved.log.clear();
			let mut output = form(&saved);
			if !encode(&mut output, &saved) {
				return note("The saved data could not be encoded; nothing was changed.");
			}
			output.output.panel.push(Element::Text {
				text: "Mute log cleared.".into(),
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

	/// Voice state with your own roster row; flags configurable per test.
	fn app_json(server_muted: bool, server_deafened: bool) -> serde_json::Value {
		serde_json::json!({
			"context": {
				"connected": true,
				"user": {"id": "7", "name": "me"},
				"channel": {"id": "10", "name": "general", "kind": 0}
			},
			"voice": {
				"channel_id": "30",
				"phase": "connected",
				"muted": false,
				"deafened": false,
				"camera": false,
				"streaming": false,
				"participants": ["7"],
				"roster": [
					{
						"guild_id": "1",
						"channel_id": "30",
						"user_id": "7",
						"name": "me",
						"muted": false,
						"deafened": false,
						"server_muted": server_muted,
						"server_deafened": server_deafened,
						"speaking": false
					}
				]
			}
		})
	}

	fn matching(output: &AppOutput, needle: &str) -> bool {
		output
			.output
			.panel
			.iter()
			.any(|element| matches!(element, Element::Text { text } if text.contains(needle)))
	}

	#[test]
	fn observe_records_server_mute() {
		let output = invoke(serde_json::json!({
			"action": "observe",
			"app_event": "voice",
			"app": app_json(true, false)
		}));
		assert!(output.output.panel.is_empty());
		let saved =
			serde_json::from_str::<Saved>(output.output.storage.as_deref().unwrap()).unwrap();
		assert_eq!(saved.self_id.as_deref(), Some("7"));
		assert_eq!(saved.log, ["Server mute at 30."]);
	}

	#[test]
	fn observe_records_lifted_and_deafened_states() {
		let lifted = invoke(serde_json::json!({
			"action": "observe",
			"app_event": "voice",
			"storage": r#"{"self_id":"7","log":["Server mute at 30."]}"#,
			"app": app_json(false, false)
		}));
		let saved =
			serde_json::from_str::<Saved>(lifted.output.storage.as_deref().unwrap()).unwrap();
		assert_eq!(saved.log.last().unwrap(), "Server mute lifted at 30.");

		let deafened = invoke(serde_json::json!({
			"action": "observe",
			"app_event": "voice",
			"storage": serde_json::to_string(&saved).unwrap(),
			"app": app_json(true, true)
		}));
		let saved =
			serde_json::from_str::<Saved>(deafened.output.storage.as_deref().unwrap()).unwrap();
		assert_eq!(saved.log.last().unwrap(), "Server mute and deafen at 30.");
	}

	#[test]
	fn observe_skips_duplicate_state() {
		let first = invoke(serde_json::json!({
			"action": "observe",
			"app_event": "voice",
			"app": app_json(true, false)
		}));
		let second = invoke(serde_json::json!({
			"action": "observe",
			"app_event": "voice",
			"storage": first.output.storage.clone().unwrap(),
			"app": app_json(true, false)
		}));
		assert!(second.output.storage.is_none());
	}

	#[test]
	fn open_reports_current_status() {
		let output = invoke(serde_json::json!({
			"action": "open",
			"storage": r#"{"self_id":"7","log":["Server mute at 30."]}"#,
			"app": app_json(true, false)
		}));
		assert!(matching(&output, "You are currently server-muted"));
	}

	#[test]
	fn open_without_voice_state_still_shows_log() {
		let output = invoke(serde_json::json!({
			"action": "open",
			"storage": r#"{"self_id":"7","log":["Server mute at 30."]}"#
		}));
		assert!(matching(&output, "Server mute at 30."));
	}

	#[test]
	fn clear_log_empties_history() {
		let output = invoke(serde_json::json!({
			"action": "clear-log",
			"storage": r#"{"self_id":"7","log":["Server mute at 30."]}"#
		}));
		let saved =
			serde_json::from_str::<Saved>(output.output.storage.as_deref().unwrap()).unwrap();
		assert!(saved.log.is_empty());
	}

	#[test]
	fn corrupt_storage_is_reported() {
		let output = invoke(serde_json::json!({"action": "open", "storage": "{oops"}));
		assert!(output.output.storage.is_none());
		assert!(matching(&output, "invalid"));
	}
}
