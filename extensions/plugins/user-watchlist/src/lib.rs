/*
 * User Watchlist — a Serein port of EquicordPlus's NotifyUserChanges plugin
 * (originally Vencord's vc-notifyUserChanges by D3SOX).
 * Upstream: https://github.com/Chaython/EquicordPlus
 * at commit 81419e965380b30c5345c79097a1d9d7d2cbdad5
 * (src/userplugins/vc-notifyUserChanges/index.tsx), GPL-3.0-or-later.
 * Copyright (c) 2024 D3SOX, Vendicated and contributors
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
	AppOutput, AppSnapshot, Element, MenuInvocation, MenuTarget, Output, PresenceEntry,
	VoiceRosterEntry, serde_json,
};

/// Bounded watchlist and change log.
const MAX_WATCHED: usize = 50;
const MAX_LOG: usize = 50;
const LISTED: usize = 12;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Saved {
	#[serde(default)]
	watched: Vec<String>,
	#[serde(default)]
	log: Vec<String>,
}

fn saved_from(input: &MenuInvocation) -> Result<Saved, ()> {
	match input.invocation.invocation.storage.as_deref() {
		None => Ok(Saved::default()),
		Some(storage) => serde_json::from_str(storage).map_err(|_| ()),
	}
}

fn encode(output: &mut AppOutput, saved: &Saved) -> bool {
	match serde_json::to_string(saved) {
		Ok(encoded) if encoded.len() <= 24 * 1024 => {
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

fn display_name(entry: &VoiceRosterEntry) -> String {
	entry.name.clone().unwrap_or_else(|| entry.user_id.clone())
}

/// The current known channel per watched user from the voice roster.
fn roster_channels(app: Option<&AppSnapshot>) -> Vec<(String, String)> {
	app.and_then(|app| app.voice.as_ref())
		.map(|voice| {
			voice
				.roster
				.iter()
				.map(|entry| (entry.user_id.clone(), entry.channel_id.clone()))
				.collect()
		})
		.unwrap_or_default()
}

/// The current known status per watched user from cached presence.
fn statuses(app: Option<&AppSnapshot>) -> Vec<(String, String)> {
	app.and_then(|app| app.presence.as_ref())
		.map(|presence| {
			presence
				.items
				.iter()
				.map(|PresenceEntry { user_id, status }: &PresenceEntry| {
					(user_id.clone(), status.clone())
				})
				.collect()
		})
		.unwrap_or_default()
}

/// Compares the granted snapshot with the saved baseline and extends the change log.
fn record_changes(saved: &mut Saved, app: Option<&AppSnapshot>) -> bool {
	let mut changed = false;
	let roster = roster_channels(app);
	let presence = statuses(app);
	for user in &saved.watched {
		let label = roster
			.iter()
			.find(|(id, _)| id == user)
			.map(|(_, channel)| {
				let name = app
					.and_then(|app| app.voice.as_ref())
					.and_then(|voice| {
						voice
							.roster
							.iter()
							.find(|entry| &entry.user_id == user)
							.map(display_name)
					})
					.unwrap_or_else(|| user.clone());
				(name, channel.clone())
			});
		if let Some((name, channel)) = label {
			let line = format!("{name} is in voice channel {channel}.");
			if !saved.log.contains(&line) {
				saved.log.push(line);
				changed = true;
			}
		}
		if let Some((_, status)) = presence.iter().find(|(id, _)| id == user) {
			let line = format!("{user}'s status is now {status}.");
			if !saved.log.contains(&line) {
				saved.log.push(line);
				changed = true;
			}
		}
	}
	if saved.log.len() > MAX_LOG {
		let overflow = saved.log.len() - MAX_LOG;
		saved.log.drain(..overflow);
	}
	changed
}

fn form(saved: &Saved) -> AppOutput {
	let mut panel = vec![
		Element::Heading {
			text: "User Watchlist".into(),
		},
		Element::Text {
			text: "Watch friends from their user context menu. This port records voice \
				channel and status changes into this log, because Serein plugins cannot \
				raise operating-system notifications from event handlers; open the tool \
				to review what changed."
				.into(),
		},
	];
	if saved.watched.is_empty() {
		panel.push(Element::Text {
			text: "Nobody is on the watchlist yet.".into(),
		});
	} else {
		panel.push(Element::Text {
			text: format!("Watching {} user(s):", saved.watched.len()),
		});
		for user in saved.watched.iter().take(LISTED) {
			panel.push(Element::Text { text: user.clone() });
		}
		if saved.watched.len() > LISTED {
			panel.push(Element::Text {
				text: format!("… and {} more.", saved.watched.len() - LISTED),
			});
		}
		panel.push(Element::Separator);
		if saved.log.is_empty() {
			panel.push(Element::Text {
				text: "No changes recorded yet.".into(),
			});
		} else {
			panel.push(Element::Text {
				text: format!("Recorded changes ({} shown):", saved.log.len()),
			});
			for line in saved.log.iter().rev().take(LISTED) {
				panel.push(Element::Text { text: line.clone() });
			}
			panel.push(Element::Button {
				id: "clear-log".into(),
				label: "Clear the change log".into(),
			});
		}
	}
	AppOutput {
		output: Output {
			panel,
			..Output::default()
		},
		..AppOutput::default()
	}
}

fn handle(input: MenuInvocation) -> AppOutput {
	let invocation = &input.invocation.invocation;
	if input.invocation.message_event.is_some() || input.invocation.app_event.is_some() {
		let Ok(mut saved) = saved_from(&input) else {
			return AppOutput::default();
		};
		if record_changes(&mut saved, input.invocation.app.as_ref()) {
			let mut output = AppOutput::default();
			if !encode(&mut output, &saved) {
				return AppOutput::default();
			}
			return output;
		}
		return AppOutput::default();
	}
	match invocation.action.as_str() {
		"toggle-watch" => {
			let Some(MenuTarget::User { user_id, .. }) = input.menu_target.as_ref() else {
				return AppOutput::default();
			};
			let Ok(mut saved) = saved_from(&input) else {
				return note("Saved data is invalid; nothing was changed.");
			};
			if let Some(index) = saved.watched.iter().position(|id| id == user_id) {
				saved.watched.remove(index);
			} else {
				saved.watched.push(user_id.clone());
				if saved.watched.len() > MAX_WATCHED {
					let overflow = saved.watched.len() - MAX_WATCHED;
					saved.watched.drain(..overflow);
				}
			}
			let mut output = form(&saved);
			if !encode(&mut output, &saved) {
				return note("The saved data could not be encoded; nothing was changed.");
			}
			output.output.panel.insert(
				0,
				Element::Text {
					text: if saved.watched.contains(user_id) {
						"Added to the watchlist.".into()
					} else {
						"Removed from the watchlist.".into()
					},
				},
			);
			output
		}
		"open" => {
			let Ok(mut saved) = saved_from(&input) else {
				return note("Saved data is invalid; nothing was changed.");
			};
			record_changes(&mut saved, input.invocation.app.as_ref());
			form(&saved)
		}
		"clear-log" => {
			let Ok(mut saved) = saved_from(&input) else {
				return note("Saved data is invalid; nothing was changed.");
			};
			if saved.log.is_empty() {
				return note("The change log is already empty.");
			}
			saved.log.clear();
			let mut output = form(&saved);
			if !encode(&mut output, &saved) {
				return note("The saved data could not be encoded; nothing was changed.");
			}
			output.output.panel.push(Element::Text {
				text: "Change log cleared.".into(),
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
	use serein_extension_sdk::dispatch_typed;

	fn invoke(value: serde_json::Value) -> AppOutput {
		let bytes = dispatch_typed(value.to_string().as_bytes(), handle).unwrap();
		serde_json::from_slice(&bytes).unwrap()
	}

	fn app_json() -> serde_json::Value {
		serde_json::json!({
			"voice": {
				"channel_id": null,
				"phase": "idle",
				"muted": false,
				"deafened": false,
				"camera": false,
				"streaming": false,
				"participants": [],
				"roster": [
					{
						"guild_id": "1",
						"channel_id": "30",
						"user_id": "9",
						"name": "Friend",
						"muted": false,
						"deafened": false,
						"server_muted": false,
						"server_deafened": false,
						"speaking": false
					}
				]
			},
			"presence": {
				"items": [{"user_id": "9", "status": "idle"}],
				"truncated": false
			}
		})
	}

	fn storage_watching() -> String {
		r#"{"watched":["9"],"log":[]}"#.into()
	}

	fn matching(output: &AppOutput, needle: &str) -> bool {
		output
			.output
			.panel
			.iter()
			.any(|element| matches!(element, Element::Text { text } if text.contains(needle)))
	}

	#[test]
	fn toggle_watch_adds_and_removes() {
		let add = invoke(serde_json::json!({
			"action": "toggle-watch",
			"menu_target": {"kind": "user", "user_id": "9"}
		}));
		let saved = serde_json::from_str::<Saved>(add.output.storage.as_deref().unwrap()).unwrap();
		assert_eq!(saved.watched, ["9"]);

		let remove = invoke(serde_json::json!({
			"action": "toggle-watch",
			"storage": storage_watching(),
			"menu_target": {"kind": "user", "user_id": "9"}
		}));
		let saved =
			serde_json::from_str::<Saved>(remove.output.storage.as_deref().unwrap()).unwrap();
		assert!(saved.watched.is_empty());
	}

	#[test]
	fn open_records_and_lists_changes() {
		let output = invoke(serde_json::json!({
			"action": "open",
			"storage": storage_watching(),
			"app": app_json()
		}));
		assert!(matching(&output, "Friend is in voice channel 30."));
		assert!(matching(&output, "status is now idle"));
	}

	#[test]
	fn observe_records_without_panel_and_no_duplicates() {
		let first = invoke(serde_json::json!({
			"action": "observe",
			"app_event": "voice",
			"storage": storage_watching(),
			"app": app_json()
		}));
		assert!(first.output.panel.is_empty());
		let saved =
			serde_json::from_str::<Saved>(first.output.storage.as_deref().unwrap()).unwrap();
		assert_eq!(saved.log.len(), 2);

		// A second identical snapshot must not duplicate the lines.
		let second = invoke(serde_json::json!({
			"action": "observe",
			"app_event": "voice",
			"storage": serde_json::to_string(&saved).unwrap(),
			"app": app_json()
		}));
		assert!(second.output.storage.is_none());
	}

	#[test]
	fn observe_without_watched_users_stays_quiet() {
		let output = invoke(serde_json::json!({
			"action": "observe",
			"app_event": "voice",
			"app": app_json()
		}));
		assert!(output.output.storage.is_none());
	}

	#[test]
	fn clear_log_empties_history() {
		let output = invoke(serde_json::json!({
			"action": "clear-log",
			"storage": r#"{"watched":["9"],"log":["Friend is in voice channel 30."]}"#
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
