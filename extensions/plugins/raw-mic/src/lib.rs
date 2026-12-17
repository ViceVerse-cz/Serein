/*
 * Raw Mic — a Serein port of EquicordPlus's BetterMic plugin.
 * Upstream: https://github.com/Chaython/EquicordPlus
 * at commit 81419e965380b30c5345c79097a1d9d7d2cbdad5
 * (src/userplugins/betterMic/index.ts), GPL-3.0-or-later.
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
	AppAction, AppInvocation, AppOutput, AudioSettingsPatch, AudioSettingsSnapshot, Element,
	HostEffect, Output,
};

/// Saved tool preferences. Upstream defaults match BetterMic's all-on defaults.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
	#[serde(default = "default_true")]
	disable_echo_cancellation: bool,
	#[serde(default = "default_true")]
	disable_noise_suppression: bool,
	#[serde(default = "default_true")]
	disable_auto_gain: bool,
}

fn default_true() -> bool {
	true
}

impl Default for Settings {
	fn default() -> Self {
		Self {
			disable_echo_cancellation: true,
			disable_noise_suppression: true,
			disable_auto_gain: true,
		}
	}
}

/// The patch proposed for the raw-microphone choice, or `None` when nothing is selected.
fn raw_patch(settings: &Settings) -> Option<AudioSettingsPatch> {
	let mut patch = AudioSettingsPatch::default();
	if settings.disable_echo_cancellation {
		patch.echo_cancellation = Some(false);
	}
	if settings.disable_noise_suppression {
		patch.suppression = Some("off".into());
	}
	if settings.disable_auto_gain {
		patch.automatic_gain = Some(false);
	}
	if patch.echo_cancellation.is_none()
		&& patch.suppression.is_none()
		&& patch.automatic_gain.is_none()
	{
		return None;
	}
	Some(patch)
}

/// The fixed patch that restores Serein's default processing chain.
fn default_patch() -> AudioSettingsPatch {
	AudioSettingsPatch {
		echo_cancellation: Some(true),
		suppression: Some("auto".into()),
		automatic_gain: Some(true),
		..AudioSettingsPatch::default()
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

fn status(snapshot: Option<&AudioSettingsSnapshot>) -> Vec<Element> {
	let mut elements = vec![Element::Heading {
		text: "Raw microphone settings".into(),
	}];
	if let Some(current) = snapshot {
		elements.push(Element::Text {
			text: format!(
				"Current host audio: input {}%, output {}%, profile {}, suppression {}, echo cancellation {}, automatic gain {}.",
				current.input_percent,
				current.output_percent,
				current.input_profile,
				current.suppression,
				if current.echo_cancellation { "on" } else { "off" },
				if current.automatic_gain { "on" } else { "off" }
			),
		});
	} else {
		elements.push(Element::Text {
			text: "Current audio preferences are unavailable right now; the proposal is still available."
				.into(),
		});
	}
	elements
}

fn form(settings: &Settings, snapshot: Option<&AudioSettingsSnapshot>) -> AppOutput {
	let mut output = AppOutput {
		output: Output {
			panel: status(snapshot),
			..Output::default()
		},
		..AppOutput::default()
	};
	output.output.panel.extend([
		Element::Checkbox {
			id: "echo".into(),
			label: "Disable echo cancellation".into(),
			checked: settings.disable_echo_cancellation,
		},
		Element::Checkbox {
			id: "noise".into(),
			label: "Disable noise suppression".into(),
			checked: settings.disable_noise_suppression,
		},
		Element::Checkbox {
			id: "gain".into(),
			label: "Disable automatic gain control".into(),
			checked: settings.disable_auto_gain,
		},
		Element::Separator,
		Element::Button {
			id: "apply-raw".into(),
			label: "Propose raw microphone settings".into(),
		},
		Element::Button {
			id: "apply-processing".into(),
			label: "Propose default audio processing".into(),
		},
	]);
	output
}

fn audio_snapshot(input: &AppInvocation) -> Option<&AudioSettingsSnapshot> {
	input.app.as_ref()?.audio_settings.as_ref()
}

fn handle(input: AppInvocation) -> AppOutput {
	if input.app_event.is_some() || input.message_event.is_some() {
		return AppOutput::default();
	}
	let settings = match input.invocation.storage_json::<Settings>() {
		Ok(None) => Settings::default(),
		Ok(Some(value)) => value,
		Err(_) => {
			return note(
				"Saved settings are invalid. Reopen the tool and save a new choice; the stored value was left untouched.",
			);
		}
	};
	let snapshot = audio_snapshot(&input);
	match input.invocation.action.as_str() {
		"open" => form(&settings, snapshot),
		"apply-raw" => {
			let checkbox = |id: &str| match input.invocation.parse_value::<bool>(id) {
				Ok(Some(value)) => Some(value),
				_ => None,
			};
			let (
				Some(disable_echo_cancellation),
				Some(disable_noise_suppression),
				Some(disable_auto_gain),
			) = (checkbox("echo"), checkbox("noise"), checkbox("gain"))
			else {
				return note(
					"The processing checkboxes were missing or malformed; nothing was proposed.",
				);
			};
			let settings = Settings {
				disable_echo_cancellation,
				disable_noise_suppression,
				disable_auto_gain,
			};
			let Some(patch) = raw_patch(&settings) else {
				return note("Select at least one processing option to disable.");
			};
			let mut output = form(&settings, snapshot);
			if output.output.set_storage_json(&settings).is_err() {
				return note("The settings could not be encoded; nothing was saved.");
			}
			output.output.panel.push(Element::Text {
				text: "Review the proposed raw microphone settings and choose Apply. Changing a processing field switches the input profile to custom."
					.into(),
			});
			output.effects = vec![HostEffect::AppAction {
				action: AppAction::SetAudioSettings { settings: patch },
			}];
			output
		}
		"apply-processing" => {
			let mut output = form(&settings, snapshot);
			output.output.panel.push(Element::Text {
				text: "Review the proposed default processing and choose Apply.".into(),
			});
			output.effects = vec![HostEffect::AppAction {
				action: AppAction::SetAudioSettings {
					settings: default_patch(),
				},
			}];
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

	fn invoke(json: &[u8]) -> AppOutput {
		let bytes = dispatch_typed(json, handle).unwrap();
		serde_json::from_slice(&bytes).unwrap()
	}

	#[test]
	fn raw_patch_disables_selected_processing() {
		let patch = raw_patch(&Settings::default()).unwrap();
		assert_eq!(patch.echo_cancellation, Some(false));
		assert_eq!(patch.suppression.as_deref(), Some("off"));
		assert_eq!(patch.automatic_gain, Some(false));
	}

	#[test]
	fn raw_patch_requires_one_option() {
		let settings = Settings {
			disable_echo_cancellation: false,
			disable_noise_suppression: false,
			disable_auto_gain: false,
		};
		assert!(raw_patch(&settings).is_none());
	}

	#[test]
	fn default_patch_restores_processing() {
		let patch = default_patch();
		assert_eq!(patch.echo_cancellation, Some(true));
		assert_eq!(patch.suppression.as_deref(), Some("auto"));
		assert_eq!(patch.automatic_gain, Some(true));
	}

	#[test]
	fn open_shows_current_snapshot() {
		let output = invoke(
			br#"{"action":"open","app":{"audio_settings":{"input_percent":120,"output_percent":80,"push_to_talk":false,"input_profile":"voice_isolation","suppression":"rnnoise","suppression_level":2,"echo_cancellation":true,"automatic_gain":false,"sensitivity_db":null}}}"#,
		);
		assert!(!output.output.panel.is_empty());
	}

	#[test]
	fn apply_raw_proposes_patch_and_saves_settings() {
		let output = invoke(
			br#"{"action":"apply-raw","values":{"echo":"true","noise":"false","gain":"true"}}"#,
		);
		assert_eq!(output.effects.len(), 1);
		let settings = output.output.storage.as_deref().unwrap();
		assert_eq!(
			serde_json::from_str::<Settings>(settings).unwrap(),
			Settings {
				disable_echo_cancellation: true,
				disable_noise_suppression: false,
				disable_auto_gain: true,
			}
		);
	}

	#[test]
	fn apply_raw_without_selection_explains() {
		let output = invoke(
			br#"{"action":"apply-raw","values":{"echo":"false","noise":"false","gain":"false"}}"#,
		);
		assert!(output.effects.is_empty());
		assert!(matches!(
			&output.output.panel[0],
			Element::Text { text } if text.contains("at least one")
		));
	}

	#[test]
	fn apply_processing_proposes_fixed_patch() {
		let output = invoke(br#"{"action":"apply-processing","values":{}}"#);
		assert_eq!(output.effects.len(), 1);
	}

	#[test]
	fn corrupt_storage_is_reported_without_reset() {
		let output = invoke(br#"{"action":"open","storage":"{oops"}"#);
		assert!(output.output.storage.is_none());
		assert!(matches!(
			&output.output.panel[0],
			Element::Text { text } if text.contains("invalid")
		));
	}

	#[test]
	fn event_results_stay_empty() {
		let output = invoke(br#"{"action":"open","app_event":"ready"}"#);
		assert!(output.output.panel.is_empty());
		assert!(output.effects.is_empty());
	}
}
