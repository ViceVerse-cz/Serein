/*
 * Serein adaptation of EquicordPlus CopyUserMention.
 * Upstream: https://github.com/Chaython/EquicordPlus
 * at commit 81419e965380b30c5345c79097a1d9d7d2cbdad5
 * (src/equicordplugins/copyUserMention/index.tsx), GPL-3.0-or-later.
 * Copyright (c) 2024 Vendicated and contributors
 * Copyright (c) 2026 Serein port contributors
 */

use serein_extension_sdk::{AppOutput, Element, HostEffect, MenuInvocation, MenuTarget, Output};

fn handle(input: MenuInvocation) -> AppOutput {
	if input.invocation.invocation.action != "copy-mention" {
		return AppOutput::default();
	}
	let Some(MenuTarget::User { user_id, .. }) = input.menu_target else {
		return AppOutput::default();
	};
	let mention = format!("<@{user_id}>");
	AppOutput {
		output: Output {
			panel: vec![
				Element::Heading {
					text: "Copy User Mention".into(),
				},
				Element::Text {
					text: format!("Copy {mention} to the clipboard after Apply."),
				},
			],
			..Output::default()
		},
		effects: vec![HostEffect::CopyText { text: mention }],
	}
}

serein_extension_sdk::export!(handle);

#[cfg(test)]
mod tests {
	use super::*;
	use serein_extension_sdk::{dispatch_typed, serde_json};

	fn run(value: serde_json::Value) -> AppOutput {
		let bytes = dispatch_typed(&serde_json::to_vec(&value).unwrap(), handle).unwrap();
		serde_json::from_slice(&bytes).unwrap()
	}

	#[test]
	fn user_action_proposes_only_the_selected_user_mention() {
		let output = run(serde_json::json!({
			"action": "copy-mention",
			"menu_target": {
				"kind": "user",
				"user_id": "123456789012345678"
			}
		}));
		assert!(matches!(
			output.effects.as_slice(),
			[HostEffect::CopyText { text }] if text == "<@123456789012345678>"
		));
	}

	#[test]
	fn non_user_targets_produce_no_clipboard_effect() {
		let output = run(serde_json::json!({
			"action": "copy-mention",
			"menu_target": {
				"kind": "server",
				"guild_id": "123456789012345678"
			}
		}));
		assert!(output.effects.is_empty());
	}
}
