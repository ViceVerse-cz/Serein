/*
 * Stream Preview Plus — a Serein port of EquicordPlus's WebcamZoom plugin.
 * Upstream: https://github.com/Chaython/EquicordPlus
 * at commit 81419e965380b30c5345c79097a1d9d7d2cbdad5
 * (src/userplugins/webcamZoom/index.ts), GPL-3.0-or-later.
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
use serein_extension_sdk::{Element, InterfaceTweak, InterfaceTweaksOutput, Invocation, Output};

/// Saved tool preference: whether the larger stream preview stays on.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Settings {
	#[serde(default)]
	large_preview: bool,
}

fn tweaks(large_preview: bool) -> Vec<InterfaceTweak> {
	if large_preview {
		vec![InterfaceTweak::LargeStreamPreview]
	} else {
		Vec::new()
	}
}

fn note(text: impl Into<String>) -> InterfaceTweaksOutput {
	InterfaceTweaksOutput {
		output: Output {
			panel: vec![Element::Text { text: text.into() }],
			..Output::default()
		},
		interface_tweaks: None,
	}
}

fn form(settings: &Settings) -> InterfaceTweaksOutput {
	InterfaceTweaksOutput {
		output: Output {
			panel: vec![
				Element::Heading {
					text: "Stream Preview Plus".into(),
				},
				Element::Text {
					text: "Serein renders the call natively, so a plugin cannot pan, zoom or \
						pop out a camera tile. What the host does offer is a built-in tweak \
						that doubles the size of the stream preview shown while hovering a \
						live participant, up to the preview image's own resolution. This \
						switch stays on while this plugin is enabled."
						.into(),
				},
				Element::Checkbox {
					id: "large-preview".into(),
					label: "Double the stream preview size".into(),
					checked: settings.large_preview,
				},
				Element::Button {
					id: "save".into(),
					label: "Save settings".into(),
				},
			],
			..Output::default()
		},
		interface_tweaks: None,
	}
}

fn handle(input: Invocation) -> InterfaceTweaksOutput {
	match input.action.as_str() {
		"activate" => {
			let large_preview = match input.storage_json::<Settings>() {
				Ok(Some(Settings { large_preview })) => large_preview,
				Ok(None) => false,
				// Corrupt storage cannot disable or enable anything silently.
				Err(_) => return InterfaceTweaksOutput::default(),
			};
			InterfaceTweaksOutput {
				output: Output::default(),
				interface_tweaks: Some(tweaks(large_preview)),
			}
		}
		"open" => match input.storage_json::<Settings>() {
			Ok(settings) => form(&settings.unwrap_or_default()),
			Err(_) => note(
				"Saved settings are invalid; nothing was changed. Save a new choice to \
				replace them.",
			),
		},
		"save" => {
			let large_preview = match input.parse_value::<bool>("large-preview") {
				Ok(Some(value)) => value,
				_ => return note("The large preview checkbox was missing or malformed."),
			};
			let settings = Settings { large_preview };
			let mut output = form(&settings);
			if output.output.set_storage_json(&settings).is_err() {
				return note("The settings could not be encoded; nothing was saved.");
			}
			output.interface_tweaks = Some(tweaks(large_preview));
			output.output.panel.push(Element::Text {
				text: if large_preview {
					"Saved. The stream preview stays double-sized while this plugin is \
						enabled."
						.into()
				} else {
					"Saved. The stream preview returns to its normal size.".into()
				},
			});
			output
		}
		_ => InterfaceTweaksOutput::default(),
	}
}

serein_extension_sdk::export!(handle);

#[cfg(test)]
mod tests {
	use super::*;
	use serein_extension_sdk::{dispatch_typed, serde_json};

	fn invoke(value: serde_json::Value) -> InterfaceTweaksOutput {
		let bytes = dispatch_typed(value.to_string().as_bytes(), handle).unwrap();
		serde_json::from_slice(&bytes).unwrap()
	}

	#[test]
	fn activate_restores_saved_tweak() {
		let output = invoke(serde_json::json!({
			"action": "activate",
			"storage": "{\"large_preview\":true}"
		}));
		assert_eq!(
			output.interface_tweaks,
			Some(vec![InterfaceTweak::LargeStreamPreview])
		);
	}

	#[test]
	fn activate_with_empty_storage_disables_tweak() {
		let output = invoke(serde_json::json!({"action": "activate"}));
		assert_eq!(output.interface_tweaks, Some(Vec::new()));
	}

	#[test]
	fn save_turns_the_tweak_on_and_off() {
		let on = invoke(serde_json::json!({
			"action": "save",
			"values": {"large-preview": "true"}
		}));
		assert_eq!(
			on.interface_tweaks,
			Some(vec![InterfaceTweak::LargeStreamPreview])
		);
		assert_eq!(
			serde_json::from_str::<Settings>(on.output.storage.as_deref().unwrap()).unwrap(),
			Settings {
				large_preview: true
			}
		);

		let off = invoke(serde_json::json!({
			"action": "save",
			"values": {"large-preview": "false"}
		}));
		assert_eq!(off.interface_tweaks, Some(Vec::new()));
	}

	#[test]
	fn save_rejects_missing_checkbox() {
		let output = invoke(serde_json::json!({"action": "save", "values": {}}));
		assert!(output.output.storage.is_none());
		assert!(output.interface_tweaks.is_none());
		assert!(matches!(
			&output.output.panel[0],
			Element::Text { text } if text.contains("missing or malformed")
		));
	}

	#[test]
	fn corrupt_storage_is_reported() {
		let output = invoke(serde_json::json!({"action": "open", "storage": "{oops"}));
		assert!(output.output.storage.is_none());
		assert!(matches!(
			&output.output.panel[0],
			Element::Text { text } if text.contains("invalid")
		));
	}

	#[test]
	fn unknown_actions_do_nothing() {
		let output = invoke(serde_json::json!({"action": "other"}));
		assert!(output.output.panel.is_empty());
		assert!(output.interface_tweaks.is_none());
	}
}
