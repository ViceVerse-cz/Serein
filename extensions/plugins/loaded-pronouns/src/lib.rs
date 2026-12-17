/*
 * Serein's manually invoked adaptation of EquicordPlus UserMessagesPronouns.
 * Upstream: https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5/src/plugins/userMessagesPronouns
 * SPDX-License-Identifier: GPL-3.0-or-later
 * Copyright (c) 2022 Vendicated and contributors
 * Copyright (c) 2026 Serein port contributors
 */

use serein_extension_sdk::{
	AppOutput, Element, MemberDetailsSnapshot, MessageActionInvocation, Output,
};

fn note(text: &str) -> AppOutput {
	AppOutput {
		output: Output {
			panel: vec![
				Element::Heading {
					text: "Loaded Pronouns".into(),
				},
				Element::Text { text: text.into() },
			],
			..Output::default()
		},
		..AppOutput::default()
	}
}

fn normalized_pronouns(value: &str) -> String {
	value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn find_pronouns<'a>(
	details: &'a MemberDetailsSnapshot,
	channel_id: &str,
	guild_id: &str,
	author_id: &str,
) -> Option<&'a str> {
	if details.channel_id != channel_id || details.guild_id != guild_id {
		return None;
	}
	details
		.items
		.iter()
		.find(|member| member.user.id == author_id)?
		.profile
		.as_ref()
		.map(|profile| profile.pronouns.as_str())
}

fn handle(input: MessageActionInvocation) -> AppOutput {
	if input.invocation.invocation.action != "show-pronouns" {
		return AppOutput::default();
	}
	let Some(reference) = input.selected_message_ref.as_ref() else {
		return note("The selected message reference is unavailable.");
	};
	let Some(guild_id) = reference.guild_id.as_deref() else {
		return note(
			"No server profile is available for this message. The extension does not request global profiles.",
		);
	};
	let Some(details) = input
		.invocation
		.app
		.as_ref()
		.and_then(|app| app.member_details.as_ref())
	else {
		return note(
			"Loaded member details are unavailable for this channel. No profile was requested.",
		);
	};
	let Some(pronouns) = find_pronouns(
		details,
		&reference.channel_id,
		guild_id,
		&reference.author_id,
	) else {
		let reason = if details.channel_id != reference.channel_id || details.guild_id != guild_id {
			"Member details do not match this channel. No profile was read."
		} else if details.truncated {
			"The author is not present in the partial loaded member details. Pronouns are unknown."
		} else {
			"The author's profile is not present in the loaded member details. No profile was requested."
		};
		return note(reason);
	};
	let pronouns = normalized_pronouns(pronouns);
	if pronouns.is_empty() {
		return note("The loaded profile has no pronouns set.");
	}
	if pronouns.len() > 256 {
		return note("The loaded pronouns exceed the display limit.");
	}
	note(&format!("Author pronouns: {pronouns}"))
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

	fn loaded_profile(channel_id: &str, guild_id: &str, pronouns: &str) -> serde_json::Value {
		serde_json::json!({
			"channel_id": channel_id,
			"guild_id": guild_id,
			"items": [{
				"user": {"id": "42", "name": "Example"},
				"display_name": "Example",
				"role_ids": [],
				"roles_truncated": false,
				"profile": {
					"bio": "",
					"pronouns": pronouns
				}
			}],
			"truncated": false,
			"roles": [],
			"roles_truncated": false
		})
	}

	fn message_input(details: serde_json::Value) -> serde_json::Value {
		serde_json::json!({
			"action": "show-pronouns",
			"selected_message": "message content is not needed",
			"selected_message_ref": {
				"channel_id": "10",
				"message_id": "20",
				"author_id": "42",
				"guild_id": "30"
			},
			"app": {"member_details": details}
		})
	}

	#[test]
	fn shows_only_the_selected_author_pronouns_from_matching_loaded_details() {
		let output = run(message_input(loaded_profile("10", "30", "they/them\n")));
		assert!(matches!(
			output.output.panel.as_slice(),
			[
				Element::Heading { .. },
				Element::Text { text }
			] if text == "Author pronouns: they/them"
		));
		assert!(output.effects.is_empty());
		assert!(output.output.storage.is_none());
	}

	#[test]
	fn ignores_other_loaded_members_profiles() {
		let mut details = loaded_profile("10", "30", "they/them");
		details["items"].as_array_mut().unwrap().insert(
			0,
			serde_json::json!({
				"user": {"id": "43", "name": "Other"},
				"display_name": "Other",
				"role_ids": [],
				"roles_truncated": false,
				"profile": {
					"bio": "",
					"pronouns": "other-person-value"
				}
			}),
		);
		let output = run(message_input(details));
		assert!(matches!(
			output.output.panel.as_slice(),
			[
				Element::Heading { .. },
				Element::Text { text }
			] if text == "Author pronouns: they/them"
		));
	}

	#[test]
	fn mismatched_channel_and_guild_details_are_not_used() {
		for details in [
			loaded_profile("11", "30", "private-value"),
			loaded_profile("10", "31", "private-value"),
		] {
			let output = run(message_input(details));
			assert!(output.output.panel.iter().all(
				|element| !matches!(element, Element::Text { text } if text.contains("private-value"))
			));
		}
	}

	#[test]
	fn missing_profile_and_direct_message_profiles_are_not_fetched() {
		let missing_profile = serde_json::json!({
			"channel_id": "10",
			"guild_id": "30",
			"items": [{
				"user": {"id": "42", "name": "Example"},
				"display_name": "Example",
				"role_ids": [],
				"roles_truncated": false
			}],
			"truncated": false,
			"roles": [],
			"roles_truncated": false
		});
		let output = run(message_input(missing_profile));
		assert!(output.output.panel.iter().any(
			|element| matches!(element, Element::Text { text } if text.contains("No profile was requested"))
		));

		let mut dm = message_input(loaded_profile("10", "30", "they/them"));
		dm["selected_message_ref"]
			.as_object_mut()
			.unwrap()
			.remove("guild_id");
		let output = run(dm);
		assert!(output.output.panel.iter().any(
			|element| matches!(element, Element::Text { text } if text.contains("does not request global profiles"))
		));
	}
}
