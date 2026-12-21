/*
 * Serein's manually invoked adaptation of EquicordPlus ShowRolesInChat.
 * Upstream: https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5/src/equicordplugins/showRolesInChat
 * SPDX-License-Identifier: GPL-3.0-or-later
 * Copyright (c) 2024 Vendicated and contributors
 * Copyright (c) 2026 Serein port contributors
 */

use serein_extension_sdk::{
	AppOutput, Element, MemberDetailsSnapshot, MemberRoleSnapshot, MenuInvocation, MenuTarget,
	Output,
};

fn note(text: &str) -> AppOutput {
	AppOutput {
		output: Output {
			panel: vec![
				Element::Heading {
					text: "Show Roles in Chat".into(),
				},
				Element::Text { text: text.into() },
			],
			..Output::default()
		},
		..AppOutput::default()
	}
}

fn highest_role<'a>(
	details: &'a MemberDetailsSnapshot,
	user_id: &str,
) -> Result<Option<&'a MemberRoleSnapshot>, &'static str> {
	let member = details
		.items
		.iter()
		.find(|member| member.user.id.as_str() == user_id)
		.ok_or(if details.truncated {
			"The selected user is not in the partial loaded member list."
		} else {
			"The selected user is not in the loaded member list."
		})?;
	if member.roles_truncated {
		return Err("The selected user's role IDs are partial; the highest role is unknown.");
	}
	let roles = details
		.roles
		.as_deref()
		.ok_or("Loaded role labels are unavailable; the highest role is unknown.")?;
	if details.roles_truncated {
		return Err("The loaded role catalog is partial; the highest role is unknown.");
	}
	if member.role_ids.is_empty() {
		return Ok(None);
	}

	let mut member_roles = Vec::with_capacity(member.role_ids.len());
	for role_id in &member.role_ids {
		let Some(role) = roles
			.iter()
			.find(|role| role.id.as_str() == role_id.as_str())
		else {
			return Err(
				"At least one assigned role has no loaded label; the highest role is unknown.",
			);
		};
		member_roles.push(role);
	}
	let Some(highest_position) = member_roles.iter().map(|role| role.position).max() else {
		return Ok(None);
	};
	let mut highest = member_roles
		.into_iter()
		.filter(|role| role.position == highest_position);
	let Some(role) = highest.next() else {
		return Ok(None);
	};
	if highest.next().is_some() {
		return Err(
			"Multiple assigned roles tie at the highest loaded position; no single role is shown.",
		);
	}
	Ok(Some(role))
}

fn handle(input: MenuInvocation) -> AppOutput {
	if input.invocation.invocation.action != "show-highest-role" {
		return AppOutput::default();
	}
	let Some(MenuTarget::User {
		user_id,
		guild_id: Some(guild_id),
		channel_id: Some(channel_id),
	}) = input.menu_target.as_ref()
	else {
		return note("Choose a user from a guild channel to inspect loaded roles.");
	};
	let Some(details) = input
		.invocation
		.app
		.as_ref()
		.and_then(|app| app.member_details.as_ref())
	else {
		return note("Matching loaded member details are unavailable.");
	};
	if details.channel_id.as_str() != channel_id.as_str()
		|| details.guild_id.as_str() != guild_id.as_str()
	{
		return note("Loaded member details do not match this user-menu context.");
	}
	match highest_role(details, user_id) {
		Ok(Some(role)) => note(&format!(
			"Highest loaded role by position: {} (position {}, color #{:06X}).",
			role.name, role.position, role.color
		)),
		Ok(None) => note("No role IDs are listed for this user in the loaded member record."),
		Err(reason) => note(reason),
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

	fn role(id: &str, name: &str, position: i32) -> serde_json::Value {
		serde_json::json!({
			"id": id,
			"name": name,
			"color": 1122867,
			"position": position
		})
	}

	fn details(
		channel_id: &str,
		guild_id: &str,
		role_ids: &[&str],
		roles: Vec<serde_json::Value>,
	) -> serde_json::Value {
		serde_json::json!({
			"channel_id": channel_id,
			"guild_id": guild_id,
			"items": [{
				"user": {"id": "42", "name": "Example"},
				"display_name": "Example",
				"role_ids": role_ids,
				"roles_truncated": false
			}],
			"truncated": false,
			"roles": roles,
			"roles_truncated": false
		})
	}

	fn input(member_details: serde_json::Value) -> serde_json::Value {
		serde_json::json!({
			"action": "show-highest-role",
			"menu_target": {
				"kind": "user",
				"user_id": "42",
				"guild_id": "30",
				"channel_id": "10"
			},
			"app": {"member_details": member_details}
		})
	}

	fn panel_text(output: &AppOutput) -> String {
		output
			.output
			.panel
			.iter()
			.filter_map(|element| match element {
				Element::Text { text } => Some(text.as_str()),
				_ => None,
			})
			.collect::<Vec<_>>()
			.join(" ")
	}

	#[test]
	fn selects_the_highest_position_for_only_the_selected_member() {
		let output = run(input(details(
			"10",
			"30",
			&["100", "101"],
			vec![
				role("100", "Member", 1),
				role("101", "Moderator", 4),
				role("999", "Unassigned admin", 99),
			],
		)));
		let text = panel_text(&output);
		assert!(text.contains("Moderator"));
		assert!(text.contains("position 4"));
		assert!(text.contains("#112233"));
		assert!(!text.contains("Unassigned admin"));
		assert!(output.effects.is_empty());
		assert!(output.output.storage.is_none());
	}

	#[test]
	fn refuses_to_guess_when_member_data_or_role_labels_are_partial() {
		let missing_label = run(input(details(
			"10",
			"30",
			&["100", "101"],
			vec![role("100", "Member", 1)],
		)));
		assert!(panel_text(&missing_label).contains("no loaded label"));
		assert!(!panel_text(&missing_label).contains("Member"));

		let partial_catalog = run(input(serde_json::json!({
			"channel_id": "10",
			"guild_id": "30",
			"items": [{
				"user": {"id": "42", "name": "Example"},
				"display_name": "Example",
				"role_ids": ["100"],
				"roles_truncated": false
			}],
			"truncated": false,
			"roles": [role("100", "Member", 1)],
			"roles_truncated": true
		})));
		assert!(panel_text(&partial_catalog).contains("catalog is partial"));
	}

	#[test]
	fn mismatched_context_and_tied_roles_do_not_disclose_a_highest_role() {
		for member_details in [
			details("11", "30", &["100"], vec![role("100", "Private role", 1)]),
			details("10", "31", &["100"], vec![role("100", "Private role", 1)]),
		] {
			assert!(!panel_text(&run(input(member_details))).contains("Private role"));
		}

		let tied = run(input(details(
			"10",
			"30",
			&["100", "101"],
			vec![role("100", "Alpha", 2), role("101", "Beta", 2)],
		)));
		let text = panel_text(&tied);
		assert!(text.contains("tie"));
		assert!(!text.contains("Alpha"));
		assert!(!text.contains("Beta"));
	}
}
