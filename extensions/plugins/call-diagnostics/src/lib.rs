/*
 * Call Diagnostics — a Serein port of EquicordPlus's BetterScreenshare plugin.
 * Upstream: https://github.com/Chaython/EquicordPlus
 * at commit 81419e965380b30c5345c79097a1d9d7d2cbdad5
 * (src/userplugins/betterScreenshare/index.ts), GPL-3.0-or-later.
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

use serein_extension_sdk::{
	AppAction, AppInvocation, AppOutput, Element, HostEffect, Output, VoiceSnapshot,
};

/// At most this many roster rows are listed on the panel.
const LISTED: usize = 10;

fn note(text: impl Into<String>) -> AppOutput {
	AppOutput {
		output: Output {
			panel: vec![Element::Text { text: text.into() }],
			..Output::default()
		},
		..AppOutput::default()
	}
}

fn voice(input: &AppInvocation) -> Option<&VoiceSnapshot> {
	input.app.as_ref()?.voice.as_ref()
}

fn flag(on: bool) -> &'static str {
	if on { "on" } else { "off" }
}

/// The status view the voice grant exposes: call phase, own media state, participants.
fn form(input: &AppInvocation) -> AppOutput {
	let mut panel = vec![
		Element::Heading {
			text: "Call Diagnostics".into(),
		},
		Element::Text {
			text: "The voice grant exposes the call phase, your camera and screen-share \
				state and the tracked participant roster. Raw WebRTC statistics such as \
				bitrate, codec or round-trip time stay inside the host and are not \
				available to plugins."
				.into(),
		},
	];
	let mut buttons = Vec::new();
	match voice(input) {
		None => {
			panel.push(Element::Text {
				text: "Voice state is unavailable right now. Join a call and reopen the tool."
					.into(),
			});
		}
		Some(voice) => {
			panel.push(Element::Text {
				text: format!(
					"Call phase: {}. Channel: {}. Participants: {} tracked, {} listed by the \
					call. Your mute {}, deafen {}, camera {}, screen share {}.",
					voice.phase,
					voice.channel_id.as_deref().unwrap_or("none"),
					voice.roster.len(),
					voice.participants.len(),
					flag(voice.muted),
					flag(voice.deafened),
					flag(voice.camera),
					flag(voice.streaming)
				),
			});
			if !voice.roster.is_empty() {
				panel.push(Element::Separator);
				panel.push(Element::Text {
					text: "Tracked participants (speaking / mute / deafen):".into(),
				});
				for entry in voice.roster.iter().take(LISTED) {
					let name = entry.name.as_deref().unwrap_or(entry.user_id.as_str());
					panel.push(Element::Text {
						text: format!(
							"{} — {}{}{}{}",
							name,
							if entry.speaking { "speaking " } else { "" },
							if entry.muted { "muted " } else { "" },
							if entry.deafened { "deafened " } else { "" },
							if entry.server_muted {
								"server-muted"
							} else {
								""
							},
						),
					});
				}
				if voice.roster.len() > LISTED {
					panel.push(Element::Text {
						text: format!("… and {} more participants.", voice.roster.len() - LISTED),
					});
				}
			}
			buttons.push(Element::Button {
				id: "toggle-camera".into(),
				label: format!(
					"Propose turning the camera {}",
					if voice.camera { "off" } else { "on" }
				),
			});
			buttons.push(Element::Button {
				id: "share-screen".into(),
				label: "Open the screen share picker".into(),
			});
			buttons.push(Element::Button {
				id: "stop-share".into(),
				label: "Stop screen share".into(),
			});
		}
	}
	buttons.push(Element::Button {
		id: "refresh-devices".into(),
		label: "Refresh media devices".into(),
	});
	panel.push(Element::Separator);
	panel.extend(buttons);
	AppOutput {
		output: Output {
			panel,
			..Output::default()
		},
		..AppOutput::default()
	}
}

fn call_missing() -> AppOutput {
	note("No current call was found for that operation. Join a call and reopen the tool.")
}

fn handle(input: AppInvocation) -> AppOutput {
	if input.app_event.is_some() || input.message_event.is_some() {
		return AppOutput::default();
	}
	let mut output = match input.invocation.action.as_str() {
		"open" => form(&input),
		"toggle-camera" => {
			let Some(voice) = voice(&input) else {
				return call_missing();
			};
			if voice.phase == "idle" {
				return call_missing();
			}
			let mut output = form(&input);
			output.effects = vec![HostEffect::AppAction {
				action: AppAction::SetCamera {
					enabled: !voice.camera,
				},
			}];
			output
		}
		"share-screen" | "stop-share" => {
			if voice(&input).is_none() {
				return call_missing();
			}
			let mut output = form(&input);
			output.effects = vec![HostEffect::AppAction {
				action: if input.invocation.action == "share-screen" {
					AppAction::OpenScreenSharePicker
				} else {
					AppAction::StopScreenShare
				},
			}];
			output
		}
		"refresh-devices" => {
			let mut output = form(&input);
			output.effects = vec![HostEffect::AppAction {
				action: AppAction::RefreshMediaDevices,
			}];
			output
		}
		_ => AppOutput::default(),
	};
	if !output.effects.is_empty() {
		output.output.panel.push(Element::Text {
			text: "Review the proposal and choose Apply.".into(),
		});
	}
	output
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

	fn voice_json(phase: &str, camera: bool, streaming: bool) -> serde_json::Value {
		serde_json::json!({
			"voice": {
				"channel_id": "30",
				"phase": phase,
				"muted": true,
				"deafened": false,
				"camera": camera,
				"streaming": streaming,
				"participants": ["9", "7"],
				"roster": [
					{
						"guild_id": "1",
						"channel_id": "30",
						"user_id": "9",
						"name": "Friend",
						"muted": false,
						"deafened": false,
						"server_muted": true,
						"server_deafened": false,
						"speaking": true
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
	fn open_shows_call_state_and_roster() {
		let output = invoke(serde_json::json!({
			"action": "open",
			"app": voice_json("connected", true, false)
		}));
		assert!(matching(&output, "Call phase: connected"));
		assert!(matching(&output, "camera on"));
		assert!(matching(&output, "screen share off"));
		assert!(matching(&output, "Friend — speaking server-muted"));
	}

	#[test]
	fn open_without_voice_explains() {
		let output = invoke(serde_json::json!({"action": "open"}));
		assert!(matching(&output, "unavailable"));
	}

	#[test]
	fn toggle_camera_proposes_the_opposite() {
		let off = invoke(serde_json::json!({
			"action": "toggle-camera",
			"app": voice_json("connected", false, false)
		}));
		assert!(matches!(
			&off.effects[0],
			HostEffect::AppAction {
				action: AppAction::SetCamera { enabled: true }
			}
		));

		let on = invoke(serde_json::json!({
			"action": "toggle-camera",
			"app": voice_json("connected", true, false)
		}));
		assert!(matches!(
			&on.effects[0],
			HostEffect::AppAction {
				action: AppAction::SetCamera { enabled: false }
			}
		));
	}

	#[test]
	fn toggle_camera_without_a_call_explains() {
		let output = invoke(serde_json::json!({
			"action": "toggle-camera",
			"app": voice_json("idle", false, false)
		}));
		assert!(output.effects.is_empty());
		assert!(matching(&output, "No current call"));
	}

	#[test]
	fn screen_share_buttons_propose_native_actions() {
		let share = invoke(serde_json::json!({
			"action": "share-screen",
			"app": voice_json("connected", false, false)
		}));
		assert!(matches!(
			&share.effects[0],
			HostEffect::AppAction {
				action: AppAction::OpenScreenSharePicker
			}
		));

		let stop = invoke(serde_json::json!({
			"action": "stop-share",
			"app": voice_json("connected", false, true)
		}));
		assert!(matches!(
			&stop.effects[0],
			HostEffect::AppAction {
				action: AppAction::StopScreenShare
			}
		));
	}

	#[test]
	fn refresh_devices_works_without_a_call() {
		let output = invoke(serde_json::json!({"action": "refresh-devices"}));
		assert!(matches!(
			&output.effects[0],
			HostEffect::AppAction {
				action: AppAction::RefreshMediaDevices
			}
		));
	}

	#[test]
	fn event_results_stay_empty() {
		let output = invoke(serde_json::json!({
			"action": "open",
			"app_event": "voice",
			"app": voice_json("connected", false, false)
		}));
		assert!(output.output.panel.is_empty());
		assert!(output.effects.is_empty());
	}
}
