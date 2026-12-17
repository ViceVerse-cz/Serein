/*
 * System Message Previews — a Serein port of EquicordPlus's SpoofSystemV2 plugin.
 * Upstream: https://github.com/Chaython/EquicordPlus
 * at commit 81419e965380b30c5345c79097a1d9d7d2cbdad5
 * (src/userplugins/spoofmsgv2/index.ts), GPL-3.0-or-later.
 * Copyright (c) 2024 x2b, Vendicated and contributors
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
	Element, Invocation, LocalMessage, LocalMessageOutput, MAX_LOCAL_MESSAGE_BYTES, Output,
};

/// Template choices mirror upstream's spoof commands.
const KINDS: [&str; 8] = [
	"boost", "clyde", "join", "pin", "call", "system", "purchase", "automod",
];
/// Every text field is bounded well below the SDK's 4 KiB input limit.
const MAX_FIELD_BYTES: usize = 256;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Draft {
	kind: String,
	user: String,
	tier: String,
	direction: String,
	message: String,
	item: String,
	price: String,
	rule: String,
	auto_action: String,
}

fn bounded(text: &str) -> String {
	text.chars().take(256).collect()
}

fn draft_from(input: &Invocation) -> Draft {
	let value = |id: &str| input.value(id).map(bounded).unwrap_or_default();
	Draft {
		kind: value("kind"),
		user: value("user"),
		tier: value("tier"),
		direction: value("direction"),
		message: value("message"),
		item: value("item"),
		price: value("price"),
		rule: value("rule"),
		auto_action: value("auto-action"),
	}
}

fn boost_benefits(tier: &str) -> String {
	match tier {
		"3" => "✓ 50 Emoji Slots\n✓ 100 Emoji Slots\n✓ Animated Server Icon".into(),
		"2" => "✓ 50 Emoji Slots\n✓ 100 Emoji Slots".into(),
		_ => "✓ 50 Emoji Slots".into(),
	}
}

/// Renders the selected template as plain text, mirroring upstream's embeds.
fn render(draft: &Draft) -> Result<String, String> {
	let user = draft.user.trim();
	let message = draft.message.trim();
	let tier = draft.tier.trim();
	let direction = draft.direction.trim();
	let item = draft.item.trim();
	let price = draft.price.trim();
	let rule = draft.rule.trim();
	let action = draft.auto_action.trim();
	let rendered = match draft.kind.as_str() {
		"boost" if user.is_empty() => {
			return Err("Enter who boosted the server.".into());
		}
		"boost" => format!(
			"✨ Server Boosted!\n{user} just boosted the server!\nServer Level: Level {tier}\n\
			Benefits Unlocked: {}\nThank you for boosting!",
			boost_benefits(tier)
		),
		"clyde" if message.is_empty() => return Err("Enter Clyde's message.".into()),
		"clyde" => format!("Clyde\n{message}"),
		"join" if user.is_empty() => return Err("Enter who joined the server.".into()),
		"join" => format!("{user} joined the server."),
		"pin" if user.is_empty() => {
			return Err("Enter who pinned the message.".into());
		}
		"pin" => format!("{user} pinned a message to this channel. See all the pins."),
		"call" if user.is_empty() => {
			return Err("Enter who started or ended the call.".into());
		}
		"call" => {
			if direction == "end" {
				format!("{user} ended the call.")
			} else {
				format!("{user} started a call.")
			}
		}
		"system" if message.is_empty() => return Err("Enter the system message text.".into()),
		"system" => format!("Discord\n{message}"),
		"purchase" if user.is_empty() || item.is_empty() || price.is_empty() => {
			return Err("Enter who purchased, the item and the price.".into());
		}
		"purchase" => format!(
			"🛒 Purchase Complete\n{user} purchased {item}.\nItem: {item}\nAmount: {price}\n\
			Discord Shop"
		),
		"automod" if rule.is_empty() => return Err("Enter the AutoMod rule that triggered.".into()),
		"automod" => {
			let action = match action {
				"alert" => "Alert sent to moderators",
				"timeout" => "User timed out",
				_ => "Message blocked",
			};
			let who = if user.is_empty() {
				"A message was blocked by AutoMod".to_owned()
			} else {
				format!("{user} triggered an AutoMod rule")
			};
			format!(
				"🚨 AutoMod Action\n{who}\nRule Triggered: {rule}\nAction Taken: {action}\n\
				Discord AutoMod"
			)
		}
		_ => return Err("Choose a message template.".into()),
	};
	if rendered.trim().is_empty() {
		return Err("The rendered message is empty.".into());
	}
	if rendered.len() > MAX_LOCAL_MESSAGE_BYTES {
		return Err("The rendered message exceeds the 8 KiB preview limit.".into());
	}
	Ok(rendered)
}

fn form(draft: &Draft) -> LocalMessageOutput {
	LocalMessageOutput {
		output: Output {
			panel: vec![
				Element::Heading {
					text: "System Message Previews".into(),
				},
				Element::Text {
					text: "Compose a system-style message and add it to this conversation \
						as a dismissible local preview labeled \"Only you can see this\". \
						Nothing is sent to Discord or shown to anyone else; the templates \
						are the local-equivalent of upstream SpoofSystemV2's spoof commands."
						.into(),
				},
				Element::Select {
					id: "kind".into(),
					label: "Template".into(),
					options: KINDS.iter().map(ToString::to_string).collect(),
					value: if KINDS.contains(&draft.kind.as_str()) {
						draft.kind.clone()
					} else {
						"boost".into()
					},
				},
				Element::TextInput {
					id: "user".into(),
					label: "Who (user name)".into(),
					value: draft.user.clone(),
				},
				Element::Select {
					id: "tier".into(),
					label: "Boost tier".into(),
					options: vec!["1".into(), "2".into(), "3".into()],
					value: if draft.tier == "2" || draft.tier == "3" {
						draft.tier.clone()
					} else {
						"1".into()
					},
				},
				Element::Select {
					id: "direction".into(),
					label: "Call direction".into(),
					options: vec!["start".into(), "end".into()],
					value: if draft.direction == "end" {
						"end".into()
					} else {
						"start".into()
					},
				},
				Element::TextInput {
					id: "message".into(),
					label: "Message text (Clyde/system)".into(),
					value: draft.message.clone(),
				},
				Element::TextInput {
					id: "item".into(),
					label: "Purchased item".into(),
					value: draft.item.clone(),
				},
				Element::TextInput {
					id: "price".into(),
					label: "Price".into(),
					value: draft.price.clone(),
				},
				Element::TextInput {
					id: "rule".into(),
					label: "AutoMod rule".into(),
					value: draft.rule.clone(),
				},
				Element::Select {
					id: "auto-action".into(),
					label: "AutoMod action".into(),
					options: vec!["block".into(), "alert".into(), "timeout".into()],
					value: if draft.auto_action == "alert" || draft.auto_action == "timeout" {
						draft.auto_action.clone()
					} else {
						"block".into()
					},
				},
				Element::Button {
					id: "add".into(),
					label: "Add the preview to this conversation".into(),
				},
			],
			..Output::default()
		},
		local_message: None,
	}
}

fn note(text: impl Into<String>) -> LocalMessageOutput {
	LocalMessageOutput {
		output: Output {
			panel: vec![Element::Text { text: text.into() }],
			..Output::default()
		},
		local_message: None,
	}
}

fn handle(input: Invocation) -> LocalMessageOutput {
	match input.action.as_str() {
		"open" => {
			let draft = match input.storage_json::<Draft>() {
				Ok(None) => Draft::default(),
				Ok(Some(draft)) if draft.kind.len() <= MAX_FIELD_BYTES => draft,
				_ => {
					return note(
						"Saved draft data is invalid; nothing was changed. Compose and add \
						a new preview to replace it.",
					);
				}
			};
			form(&draft)
		}
		"add" => {
			let draft = draft_from(&input);
			let content = match render(&draft) {
				Ok(content) => content,
				Err(error) => return note(error),
			};
			let mut output = form(&draft);
			if output.output.set_storage_json(&draft).is_err() {
				return note("The draft could not be encoded; the preview was still added.");
			}
			output.output.panel.push(Element::Text {
				text: "Preview added below the conversation. It is dismissible, visible \
					only to you, and never sent to Discord."
					.into(),
			});
			output.local_message = Some(LocalMessage {
				channel_id: String::new(),
				content,
			});
			output
		}
		_ => LocalMessageOutput::default(),
	}
}

serein_extension_sdk::export!(handle);

#[cfg(test)]
mod tests {
	use super::*;
	use serein_extension_sdk::{dispatch_typed, serde_json};

	fn invoke(value: serde_json::Value) -> LocalMessageOutput {
		let bytes = dispatch_typed(value.to_string().as_bytes(), handle).unwrap();
		serde_json::from_slice(&bytes).unwrap()
	}

	fn add(values: serde_json::Value) -> LocalMessageOutput {
		invoke(serde_json::json!({"action": "add", "values": values}))
	}

	#[test]
	fn boost_template_renders_like_upstream() {
		let output = add(serde_json::json!({
			"kind": "boost", "user": "Ada", "tier": "2"
		}));
		let content = output.local_message.as_ref().unwrap().content.clone();
		assert!(content.starts_with("✨ Server Boosted!\nAda just boosted the server!"));
		assert!(content.contains("Server Level: Level 2"));
		assert!(content.contains("✓ 100 Emoji Slots"));
		assert!(!content.contains("Animated Server Icon"));
	}

	#[test]
	fn tier_three_unlocks_every_benefit() {
		let content = render(&Draft {
			kind: "boost".into(),
			user: "Ada".into(),
			tier: "3".into(),
			..Draft::default()
		})
		.unwrap();
		assert!(content.contains("✓ Animated Server Icon"));
	}

	#[test]
	fn clyde_and_system_templates_render() {
		let clyde = render(&Draft {
			kind: "clyde".into(),
			message: "Hello there".into(),
			..Draft::default()
		})
		.unwrap();
		assert_eq!(clyde, "Clyde\nHello there");

		let system = render(&Draft {
			kind: "system".into(),
			message: "Maintenance soon".into(),
			..Draft::default()
		})
		.unwrap();
		assert_eq!(system, "Discord\nMaintenance soon");
	}

	#[test]
	fn call_direction_switches_wording() {
		let start = render(&Draft {
			kind: "call".into(),
			user: "Ada".into(),
			..Draft::default()
		})
		.unwrap();
		let end = render(&Draft {
			kind: "call".into(),
			user: "Ada".into(),
			direction: "end".into(),
			..Draft::default()
		})
		.unwrap();
		assert_eq!(start, "Ada started a call.");
		assert_eq!(end, "Ada ended the call.");
	}

	#[test]
	fn automod_renders_action_text() {
		let content = render(&Draft {
			kind: "automod".into(),
			rule: "bad-words".into(),
			auto_action: "timeout".into(),
			user: "Ada".into(),
			..Draft::default()
		})
		.unwrap();
		assert!(content.contains("🚨 AutoMod Action"));
		assert!(content.contains("User timed out"));
		assert!(content.contains("Ada triggered an AutoMod rule"));
	}

	#[test]
	fn missing_required_fields_explain() {
		let output = add(serde_json::json!({"kind": "boost", "user": ""}));
		assert!(output.local_message.is_none());
		assert!(matches!(
			&output.output.panel[0],
			Element::Text { text } if text.contains("Enter who boosted")
		));
	}

	#[test]
	fn unknown_template_explains() {
		let output = add(serde_json::json!({"kind": "nope"}));
		assert!(output.local_message.is_none());
		assert!(matches!(
			&output.output.panel[0],
			Element::Text { text } if text.contains("Choose a message template")
		));
	}

	#[test]
	fn add_saves_draft_storage() {
		let output = add(serde_json::json!({
			"kind": "pin", "user": "Ada"
		}));
		assert!(output.local_message.is_some());
		let draft =
			serde_json::from_str::<Draft>(output.output.storage.as_deref().unwrap()).unwrap();
		assert_eq!(draft.kind, "pin");
		assert_eq!(draft.user, "Ada");
	}

	#[test]
	fn long_fields_are_bounded() {
		let long = "x".repeat(600);
		let output = add(serde_json::json!({
			"kind": "system", "message": long
		}));
		let content = output.local_message.as_ref().unwrap().content.clone();
		// The 600-character field was cut to 256 characters before rendering.
		assert!(content.len() < 300);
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
}
