/*
 * Hardened Messages — a Serein port of EquicordPlus's HardenedDiscord plugin.
 * Upstream: https://github.com/Chaython/EquicordPlus
 * at commit 81419e965380b30c5345c79097a1d9d7d2cbdad5
 * (src/userplugins/HardenedDiscord/index.tsx), GPL-3.0-or-later.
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
	AppAction, Element, HostEffect, InterfaceTweak, MessageActionInvocation, Output, serde_json,
};

/// Saved tool preferences.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
	#[serde(default)]
	silent_typing: bool,
}

/// One result type covering the plain `Output`, `InterfaceTweaksOutput` and `AppOutput`
/// shapes: only the fields needed by the current action are serialized.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct HardenedOutput {
	#[serde(flatten)]
	output: Output,
	#[serde(skip_serializing_if = "Option::is_none")]
	interface_tweaks: Option<Vec<InterfaceTweak>>,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	effects: Vec<HostEffect>,
}

/// The invisible zero-width and tracking characters removed by upstream's
/// ZeroWidthSanitizer. The set matches `INVISIBLE_CHARS_REGEX` there.
fn is_invisible(character: char) -> bool {
	matches!(
		character,
		'\u{00AD}'
			| '\u{200B}'..='\u{200F}'
			| '\u{202A}'..='\u{202E}'
			| '\u{2060}'..='\u{2064}'
			| '\u{206A}'..='\u{206F}'
			| '\u{FEFF}'
	)
}

/// Removes every invisible character and reports how many were found.
fn sanitize(text: &str) -> (String, usize) {
	let mut found = 0;
	let mut result = String::with_capacity(text.len());
	for character in text.chars() {
		if is_invisible(character) {
			found += 1;
		} else {
			result.push(character);
		}
	}
	(result, found)
}

const NATIVE_HARDENING: &str = "Hardening Serein already performs natively: it is a native \
client without an embedded browser engine, so there is no page JavaScript to fence off, \
no gamepad, battery or client-hint surface, and plugins never receive credentials, \
arbitrary file access or a network API. External links always open through the host's \
own review flow.";

fn note(text: impl Into<String>) -> HardenedOutput {
	HardenedOutput {
		output: Output {
			panel: vec![Element::Text { text: text.into() }],
			..Output::default()
		},
		..HardenedOutput::default()
	}
}

fn form(settings: &Settings) -> HardenedOutput {
	HardenedOutput {
		output: Output {
			panel: vec![
				Element::Heading {
					text: "Hardened Messages".into(),
				},
				Element::Text {
					text: "Two ported hardening behaviors: the invisible-character sanitizer \
						runs as a composer and message tool, and silent typing stops your \
						draft edits from broadcasting a typing indicator."
						.into(),
				},
				Element::Checkbox {
					id: "silent-typing".into(),
					label: "Silent typing (hide my typing indicator)".into(),
					checked: settings.silent_typing,
				},
				Element::Button {
					id: "save".into(),
					label: "Save settings".into(),
				},
				Element::Separator,
				Element::Text {
					text: NATIVE_HARDENING.into(),
				},
			],
			..Output::default()
		},
		..HardenedOutput::default()
	}
}

fn saved_settings(input: &MessageActionInvocation) -> Option<Result<Settings, ()>> {
	let storage = input.invocation.invocation.storage.as_deref()?;
	Some(serde_json::from_str(storage).map_err(|_| ()))
}

fn handle(input: MessageActionInvocation) -> HardenedOutput {
	let invocation = &input.invocation.invocation;
	match invocation.action.as_str() {
		"activate" => {
			let silent_typing = match saved_settings(&input) {
				Some(Ok(Settings { silent_typing })) => silent_typing,
				Some(Err(())) => {
					return HardenedOutput::default();
				}
				None => false,
			};
			HardenedOutput {
				interface_tweaks: Some(if silent_typing {
					vec![InterfaceTweak::SilentTyping]
				} else {
					Vec::new()
				}),
				..HardenedOutput::default()
			}
		}
		"open" => match saved_settings(&input) {
			Some(Ok(settings)) => form(&settings),
			Some(Err(())) => note(
				"Saved settings are invalid; nothing was changed. Save a new choice to replace them.",
			),
			None => form(&Settings::default()),
		},
		"save" => {
			let silent_typing = match invocation.parse_value::<bool>("silent-typing") {
				Ok(Some(value)) => value,
				_ => return note("The silent typing checkbox was missing or malformed."),
			};
			let settings = Settings { silent_typing };
			let mut output = form(&settings);
			if output.output.set_storage_json(&settings).is_err() {
				return note("The settings could not be encoded; nothing was saved.");
			}
			output.output.panel.push(Element::Text {
				text: "Settings saved. Silent typing takes effect immediately for this plugin."
					.into(),
			});
			output.interface_tweaks = Some(if silent_typing {
				vec![InterfaceTweak::SilentTyping]
			} else {
				Vec::new()
			});
			output
		}
		"sanitize-draft" => {
			let Some(draft) = invocation.composer.as_deref() else {
				return note("No draft was supplied.");
			};
			let (clean, found) = sanitize(draft);
			if found == 0 {
				return note("No invisible tracking characters were found in the draft.");
			}
			HardenedOutput {
				output: Output {
					replacement: Some(clean),
					panel: vec![Element::Text {
						text: format!(
							"Found and removed {found} invisible tracking characters. Choose \
							Apply to Draft to keep the cleaned text."
						),
					}],
					..Output::default()
				},
				..HardenedOutput::default()
			}
		}
		"sanitize-message" => {
			let Some(text) = invocation.selected_message.as_deref() else {
				return note("No selected message was supplied.");
			};
			let Some(reference) = input.selected_message_ref.as_ref() else {
				return note("This host does not supply message IDs to message tools yet.");
			};
			let (clean, found) = sanitize(text);
			if found == 0 {
				return note("No invisible tracking characters were found in this message.");
			}
			if clean.trim().is_empty() {
				return note(
					"Removing the invisible characters would leave this message empty, so \
					nothing was proposed.",
				);
			}
			let own = input
				.invocation
				.app
				.as_ref()
				.and_then(|app| app.context.as_ref())
				.and_then(|context| context.user.as_ref())
				.is_some_and(|user| user.id == reference.author_id);
			if !own {
				return note(
					"Only your own messages can be edited, and this one was written by \
					someone else.",
				);
			}
			HardenedOutput {
				output: Output {
					panel: vec![Element::Text {
						text: format!(
							"Found {found} invisible tracking characters. Choose Apply to \
							replace the message text with the cleaned version."
						),
					}],
					..Output::default()
				},
				effects: vec![HostEffect::AppAction {
					action: AppAction::EditMessage {
						channel_id: reference.channel_id.clone(),
						message_id: reference.message_id.clone(),
						content: clean,
					},
				}],
				..HardenedOutput::default()
			}
		}
		_ => HardenedOutput::default(),
	}
}

serein_extension_sdk::export!(handle);

#[cfg(test)]
mod tests {
	use super::*;
	use serein_extension_sdk::{dispatch_typed, serde_json};

	fn invoke(json: &[u8]) -> HardenedOutput {
		let bytes = dispatch_typed(json, handle).unwrap();
		serde_json::from_slice(&bytes).unwrap()
	}

	#[test]
	fn sanitizer_strips_upstream_character_set() {
		let (clean, found) = sanitize("a\u{200B}b\u{FEFF}c\u{00AD}d\u{2063}e\u{202E}f");
		assert_eq!(clean, "abcdef");
		assert_eq!(found, 5);
	}

	#[test]
	fn sanitizer_keeps_ordinary_text() {
		let (clean, found) = sanitize("Hello, world! 👋\n\ttab");
		assert_eq!(clean, "Hello, world! 👋\n\ttab");
		assert_eq!(found, 0);
	}

	#[test]
	fn sanitize_draft_proposes_replacement() {
		let output = invoke(br#"{"action":"sanitize-draft","composer":"invi\u200bsible"}"#);
		assert_eq!(output.output.replacement.as_deref(), Some("invisible"));
	}

	#[test]
	fn sanitize_draft_without_characters_explains() {
		let output = invoke(br#"{"action":"sanitize-draft","composer":"already clean"}"#);
		assert!(output.output.replacement.is_none());
		assert!(
			matches!(&output.output.panel[0], Element::Text { text } if text.contains("No invisible"))
		);
	}

	#[test]
	fn sanitize_draft_without_draft_explains() {
		let output = invoke(br#"{"action":"sanitize-draft"}"#);
		assert!(output.output.replacement.is_none());
		assert!(
			matches!(&output.output.panel[0], Element::Text { text } if text.contains("No draft"))
		);
	}

	#[test]
	fn sanitize_message_proposes_edit_for_own_message() {
		let output = invoke(
			br#"{"action":"sanitize-message","selected_message":"hi\u200B","selected_message_ref":{"channel_id":"20","message_id":"200","author_id":"7"},"app":{"context":{"connected":true,"user":{"id":"7","name":"me"},"channel":{"id":"20","name":"general","kind":0}}}}"#,
		);
		assert_eq!(output.effects.len(), 1);
		assert!(matches!(
			&output.effects[0],
			HostEffect::AppAction { action: AppAction::EditMessage { content, .. } } if content == "hi"
		));
	}

	#[test]
	fn sanitize_message_skips_other_authors() {
		let output = invoke(
			br#"{"action":"sanitize-message","selected_message":"hi\u200B","selected_message_ref":{"channel_id":"20","message_id":"200","author_id":"9"},"app":{"context":{"connected":true,"user":{"id":"7","name":"me"},"channel":{"id":"20","name":"general","kind":0}}}}"#,
		);
		assert!(output.effects.is_empty());
	}

	#[test]
	fn save_round_trips_silent_typing() {
		let output = invoke(br#"{"action":"save","values":{"silent-typing":"true"}}"#);
		assert_eq!(
			output.interface_tweaks,
			Some(vec![InterfaceTweak::SilentTyping])
		);
		assert!(
			serde_json::from_str::<Settings>(output.output.storage.as_deref().unwrap())
				.unwrap()
				.silent_typing
		);
	}

	#[test]
	fn save_can_turn_tweaks_off() {
		let output = invoke(br#"{"action":"save","values":{"silent-typing":"false"}}"#);
		assert_eq!(output.interface_tweaks, Some(Vec::new()));
	}

	#[test]
	fn activate_restores_saved_tweak() {
		let output = invoke(br#"{"action":"activate","storage":"{\"silent_typing\":true}"}"#);
		assert_eq!(
			output.interface_tweaks,
			Some(vec![InterfaceTweak::SilentTyping])
		);
	}

	#[test]
	fn activate_with_clean_storage_disables_tweaks() {
		let output = invoke(br#"{"action":"activate"}"#);
		assert_eq!(output.interface_tweaks, Some(Vec::new()));
	}

	#[test]
	fn corrupt_storage_is_reported() {
		let output = invoke(br#"{"action":"open","storage":"{oops"}"#);
		assert!(output.output.storage.is_none());
		assert!(
			matches!(&output.output.panel[0], Element::Text { text } if text.contains("invalid"))
		);
	}
}
