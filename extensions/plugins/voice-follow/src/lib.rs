/*
 * Voice Follow — a Serein port of EquicordPlus's FollowUser plugin.
 * Upstream: https://github.com/Chaython/EquicordPlus
 * at commit 81419e965380b30c5345c79097a1d9d7d2cbdad5
 * (src/userplugins/vc-followUser/index.tsx), GPL-3.0-or-later.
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
	AppAction, AppOutput, AppSnapshot, Element, HostEffect, MenuInvocation, MenuTarget, Output,
	VoiceRosterEntry, serde_json,
};

/// Bounded change log of the followed user's voice moves.
const MAX_LOG: usize = 20;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Saved {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	following: Option<String>,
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

/// Where the followed user currently is, from the tracked voice roster.
fn followed_channel(app: Option<&AppSnapshot>, following: &str) -> Option<VoiceRosterEntry> {
	app.and_then(|app| app.voice.as_ref())?
		.roster
		.iter()
		.find(|entry| entry.user_id == following)
		.cloned()
}

fn channel_name(input: &MenuInvocation, entry: &VoiceRosterEntry) -> String {
	input
		.invocation
		.app
		.as_ref()
		.and_then(|app| app.channels.as_ref())
		.and_then(|channels| {
			channels
				.items
				.iter()
				.find(|channel| channel.id == entry.channel_id)
				.map(|channel| channel.name.clone())
		})
		.unwrap_or_else(|| format!("channel {}", entry.channel_id))
}

fn form(input: &MenuInvocation, saved: &Saved) -> AppOutput {
	let mut panel = vec![Element::Heading {
		text: "Voice Follow".into(),
	}];
	match saved.following.as_deref() {
		None => {
			panel.push(Element::Text {
				text: "Follow someone from their user context menu: right-click a member \
					and choose Follow user in voice. Their current channel shows here, \
					and one button joins it."
					.into(),
			});
		}
		Some(following) => {
			match followed_channel(input.invocation.app.as_ref(), following) {
				Some(entry) => {
					panel.push(Element::Text {
						text: format!(
							"Following user {}: they are in {}.",
							entry.name.as_deref().unwrap_or(following),
							channel_name(input, &entry)
						),
					});
					panel.push(Element::Button {
						id: "join".into(),
						label: "Join their channel".into(),
					});
				}
				None => {
					panel.push(Element::Text {
						text: format!(
							"Following user {following}: they are not in any tracked voice \
							channel you can view."
						),
					});
				}
			}
			panel.push(Element::Button {
				id: "stop".into(),
				label: "Stop following".into(),
			});
		}
	}
	if !saved.log.is_empty() {
		panel.push(Element::Separator);
		panel.push(Element::Text {
			text: format!("Recent moves ({} shown):", saved.log.len()),
		});
		for line in saved.log.iter().rev().take(10) {
			panel.push(Element::Text { text: line.clone() });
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
		return observe(&input);
	}
	match invocation.action.as_str() {
		"select-follow" => {
			let Some(MenuTarget::User { user_id, .. }) = input.menu_target.as_ref() else {
				return AppOutput::default();
			};
			let Ok(mut saved) = saved_from(&input) else {
				return note("Saved data is invalid; nothing was changed.");
			};
			if saved.following.as_deref() == Some(user_id.as_str()) {
				saved.following = None;
			} else {
				saved.following = Some(user_id.clone());
			}
			saved.log.clear();
			let mut output = form(&input, &saved);
			if !encode(&mut output, &saved) {
				return note("The saved data could not be encoded; nothing was changed.");
			}
			output.output.panel.insert(
				0,
				Element::Text {
					text: if saved.following.is_some() {
						"Following. Open Voice Follow to see their channel and join it.".into()
					} else {
						"Stopped following.".into()
					},
				},
			);
			output
		}
		"open" => {
			let Ok(saved) = saved_from(&input) else {
				return note("Saved data is invalid; nothing was changed.");
			};
			form(&input, &saved)
		}
		"join" => {
			let Ok(saved) = saved_from(&input) else {
				return note("Saved data is invalid; nothing was changed.");
			};
			let Some(following) = saved.following.clone() else {
				return note("Nobody is being followed yet.");
			};
			let Some(entry) = followed_channel(input.invocation.app.as_ref(), &following) else {
				return note(
					"The followed user is not in a tracked voice channel right now. Open \
					the panel again after they join.",
				);
			};
			let (muted, deafened) = input
				.invocation
				.app
				.as_ref()
				.and_then(|app| app.voice.as_ref())
				.map(|voice| (voice.muted, voice.deafened))
				.unwrap_or((false, false));
			let mut output = form(&input, &saved);
			output.output.panel.push(Element::Text {
				text: format!(
					"Review the proposal and choose Apply to join {}. Switching from \
					another call keeps the client's own switch confirmation.",
					channel_name(&input, &entry)
				),
			});
			output.effects = vec![HostEffect::AppAction {
				action: AppAction::JoinVoice {
					channel_id: entry.channel_id.clone(),
					ring: false,
					muted,
					deafened,
				},
			}];
			output
		}
		"stop" => {
			let Ok(mut saved) = saved_from(&input) else {
				return note("Saved data is invalid; nothing was changed.");
			};
			if saved.following.is_none() {
				return note("Nobody is being followed yet.");
			}
			saved.following = None;
			saved.log.clear();
			let mut output = form(&input, &saved);
			if !encode(&mut output, &saved) {
				return note("The saved data could not be encoded; nothing was changed.");
			}
			output.output.panel.push(Element::Text {
				text: "Stopped following.".into(),
			});
			output
		}
		_ => AppOutput::default(),
	}
}

/// Records the followed user's voice-channel moves so the panel can show recent history.
fn observe(input: &MenuInvocation) -> AppOutput {
	let Ok(mut saved) = saved_from(input) else {
		return AppOutput::default();
	};
	let Some(following) = saved.following.clone() else {
		return AppOutput::default();
	};
	let Some(entry) = followed_channel(input.invocation.app.as_ref(), &following) else {
		return AppOutput::default();
	};
	let name = entry
		.name
		.as_deref()
		.unwrap_or(following.as_str())
		.to_owned();
	let channel = channel_name(input, &entry);
	let line = format!("{name} is in {channel}.");
	if saved.log.last().is_some_and(|last| *last == line) {
		return AppOutput::default();
	}
	saved.log.push(line);
	if saved.log.len() > MAX_LOG {
		let overflow = saved.log.len() - MAX_LOG;
		saved.log.drain(..overflow);
	}
	let mut output = AppOutput::default();
	if !encode(&mut output, &saved) {
		return AppOutput::default();
	}
	output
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

	/// App snapshot with a two-entry voice roster and a channel directory.
	fn app_json() -> serde_json::Value {
		serde_json::json!({
			"context": {
				"connected": true,
				"user": {"id": "7", "name": "me"},
				"channel": {"id": "10", "name": "general", "kind": 0}
			},
			"channels": {
				"items": [
					{"id": "30", "guild_id": "1", "name": "Lounge", "kind": 2, "parent_id": null, "position": 0}
				],
				"truncated": false
			},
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
						"speaking": true
					},
					{
						"guild_id": "1",
						"channel_id": "30",
						"user_id": "7",
						"name": "me",
						"muted": false,
						"deafened": false,
						"server_muted": false,
						"server_deafened": false,
						"speaking": false
					}
				]
			}
		})
	}

	fn storage_following() -> String {
		r#"{"following":"9","log":[]}"#.into()
	}

	fn matching(output: &AppOutput, needle: &str) -> bool {
		output
			.output
			.panel
			.iter()
			.any(|element| matches!(element, Element::Text { text } if text.contains(needle)))
	}

	#[test]
	fn select_follow_from_user_menu_saves_target() {
		let output = invoke(serde_json::json!({
			"action": "select-follow",
			"menu_target": {"kind": "user", "user_id": "9"}
		}));
		let saved =
			serde_json::from_str::<Saved>(output.output.storage.as_deref().unwrap()).unwrap();
		assert_eq!(saved.following.as_deref(), Some("9"));
	}

	#[test]
	fn select_follow_toggles_off() {
		let output = invoke(serde_json::json!({
			"action": "select-follow",
			"storage": storage_following(),
			"menu_target": {"kind": "user", "user_id": "9"}
		}));
		let saved =
			serde_json::from_str::<Saved>(output.output.storage.as_deref().unwrap()).unwrap();
		assert!(saved.following.is_none());
	}

	#[test]
	fn open_shows_followed_channel() {
		let output = invoke(serde_json::json!({
			"action": "open",
			"storage": storage_following(),
			"app": app_json()
		}));
		assert!(matching(&output, "Friend"));
		assert!(matching(&output, "Lounge"));
	}

	#[test]
	fn open_without_target_explains() {
		let output = invoke(serde_json::json!({"action": "open"}));
		assert!(matching(&output, "context menu"));
	}

	#[test]
	fn join_proposes_the_followed_channel() {
		let output = invoke(serde_json::json!({
			"action": "join",
			"storage": storage_following(),
			"app": app_json()
		}));
		assert_eq!(output.effects.len(), 1);
		assert!(matches!(
			&output.effects[0],
			HostEffect::AppAction { action: AppAction::JoinVoice { channel_id, ring, muted, deafened } }
				if channel_id == "30" && !ring && !muted && !deafened
		));
	}

	#[test]
	fn join_without_channel_explains() {
		let output = invoke(serde_json::json!({
			"action": "join",
			"storage": r#"{"following":"40","log":[]}"#,
			"app": app_json()
		}));
		assert!(output.effects.is_empty());
		assert!(matching(&output, "not in a tracked voice channel"));
	}

	#[test]
	fn stop_clears_following() {
		let output = invoke(serde_json::json!({
			"action": "stop",
			"storage": storage_following()
		}));
		let saved =
			serde_json::from_str::<Saved>(output.output.storage.as_deref().unwrap()).unwrap();
		assert!(saved.following.is_none());
	}

	#[test]
	fn observe_records_moves_without_panel() {
		let output = invoke(serde_json::json!({
			"action": "observe",
			"app_event": "voice",
			"storage": storage_following(),
			"app": app_json()
		}));
		assert!(output.output.panel.is_empty());
		assert!(output.effects.is_empty());
		let saved =
			serde_json::from_str::<Saved>(output.output.storage.as_deref().unwrap()).unwrap();
		assert_eq!(saved.log, ["Friend is in Lounge."]);
	}

	#[test]
	fn observe_skips_duplicate_lines() {
		let storage = r#"{"following":"9","log":["Friend is in Lounge."]}"#;
		let output = invoke(serde_json::json!({
			"action": "observe",
			"app_event": "voice",
			"storage": storage,
			"app": app_json()
		}));
		assert!(output.output.storage.is_none());
	}

	#[test]
	fn observe_without_following_stays_quiet() {
		let output = invoke(serde_json::json!({
			"action": "observe",
			"app_event": "voice",
			"app": app_json()
		}));
		assert!(output.output.storage.is_none());
	}

	#[test]
	fn corrupt_storage_is_reported() {
		let output = invoke(serde_json::json!({"action": "open", "storage": "{oops"}));
		assert!(output.output.storage.is_none());
		assert!(matching(&output, "invalid"));
	}
}
