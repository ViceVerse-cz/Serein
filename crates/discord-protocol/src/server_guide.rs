//! Server Guide responses. Unofficial normal-user endpoints; shapes observed in Discord's own
//! client on 2026-12-22 and described by discord-userdoccers.
use crate::{
	DecodeError, decode,
	lossy::null_default,
	onboarding::{WireEmoji, text},
	permissions::List,
};
use model::{
	Id,
	server_guide::{
		Guide, ImageHash, MAX_MESSAGE, MAX_RESOURCES, MAX_TASKS, MAX_TITLE, Resource, Task,
		TaskKind,
	},
};
use serde::Deserialize;
use std::collections::BTreeMap;

pub const MAX_WIRE: usize = 128 * 1024;

#[derive(Default, Deserialize)]
struct Welcome {
	#[serde(default, deserialize_with = "null_default")]
	author_ids: List<Id, 25>,
	#[serde(default)]
	message: Option<String>,
}
#[derive(Deserialize)]
struct Row {
	channel_id: Id,
	#[serde(default)]
	action_type: u8,
	#[serde(default)]
	title: Option<String>,
	#[serde(default)]
	description: Option<String>,
	#[serde(default)]
	emoji: Option<WireEmoji>,
	#[serde(default)]
	icon: Option<String>,
}
#[derive(Deserialize)]
struct Wire {
	#[serde(default)]
	enabled: bool,
	#[serde(default, deserialize_with = "null_default")]
	welcome_message: Welcome,
	#[serde(default, deserialize_with = "null_default")]
	new_member_actions: List<Row, MAX_TASKS>,
	#[serde(default, deserialize_with = "null_default")]
	resource_channels: List<Row, MAX_RESOURCES>,
}
/// `GET /guilds/{id}/new-member-welcome`. An empty body or a disabled guide has nothing to show.
pub fn welcome(bytes: &[u8]) -> Result<Guide, DecodeError> {
	if bytes.len() > MAX_WIRE {
		return Err(DecodeError);
	}
	if bytes.is_empty() {
		return Ok(Guide::default());
	}
	let wire: Wire = decode(bytes)?;
	if !wire.enabled {
		return Ok(Guide::default());
	}
	let icon = |value: &Option<String>| value.as_deref().and_then(ImageHash::parse);
	Ok(Guide {
		author: None,
		profile: None,
		author_id: wire
			.welcome_message
			.author_ids
			.0
			.into_iter()
			.find(|id| id.0 != 0),
		message: text(wire.welcome_message.message, MAX_MESSAGE),
		tasks: wire
			.new_member_actions
			.0
			.into_iter()
			.filter(|row| row.channel_id.0 != 0)
			.filter_map(|row| {
				Some(Task {
					channel: row.channel_id,
					kind: if row.action_type == 1 {
						TaskKind::Chat
					} else {
						TaskKind::View
					},
					title: text(row.title, MAX_TITLE)?,
					icon: icon(&row.icon),
					emoji: row.emoji.and_then(WireEmoji::into_model),
				})
			})
			.collect(),
		resources: wire
			.resource_channels
			.0
			.into_iter()
			.filter(|row| row.channel_id.0 != 0)
			.filter_map(|row| {
				Some(Resource {
					channel: row.channel_id,
					title: text(row.title, MAX_TITLE)?,
					description: text(row.description, MAX_MESSAGE),
					icon: icon(&row.icon),
					emoji: row.emoji.and_then(WireEmoji::into_model),
				})
			})
			.collect(),
		completed: Vec::new(),
	})
}
/// `GET /guilds/{id}/new-member-actions`; Discord answers with no body before the first task.
pub fn completed(bytes: &[u8]) -> Result<Vec<Id>, DecodeError> {
	#[derive(Deserialize)]
	struct State {
		#[serde(default)]
		completed: bool,
	}
	#[derive(Deserialize)]
	struct Wire {
		#[serde(default, deserialize_with = "null_default")]
		channel_actions: BTreeMap<Id, State>,
	}
	if bytes.len() > MAX_WIRE {
		return Err(DecodeError);
	}
	if bytes.is_empty() {
		return Ok(Vec::new());
	}
	let wire: Wire = decode(bytes)?;
	Ok(wire
		.channel_actions
		.into_iter()
		.filter(|(_, state)| state.completed)
		.map(|(id, _)| id)
		.take(MAX_TASKS)
		.collect())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn guide_decodes_tasks_resources_and_progress_without_trusting_the_wire() {
		let guide = welcome(
			br#"{"guild_id":"1","enabled":true,
			"welcome_message":{"author_ids":["9"],"message":"Hi [@username]"},
			"new_member_actions":[
				{"channel_id":"2","action_type":0,"title":"Look around","description":""},
				{"channel_id":"3","action_type":1,"title":"Say hi","emoji":{"id":"8","name":"wave","animated":false}},
				{"channel_id":"4","action_type":0,"title":"   "}],
			"resource_channels":[{"channel_id":"5","title":"Rules","icon":"../../x","description":"Read them"}]}"#,
		)
		.unwrap();
		assert_eq!(guide.author_id, Some(Id(9)));
		assert_eq!(guide.tasks.len(), 2);
		assert_eq!(guide.tasks[1].kind, TaskKind::Chat);
		assert_eq!(guide.tasks[1].emoji.as_ref().unwrap().id, Some(Id(8)));
		assert_eq!(guide.resources[0].icon, None);
		let off =
			welcome(br#"{"enabled":false,"new_member_actions":[{"channel_id":"2","title":"x"}]}"#);
		assert!(off.unwrap().tasks.is_empty());
		let many = (1..=MAX_TASKS + 1)
			.map(|id| format!(r#"{{"channel_id":"{id}","title":"x"}}"#))
			.collect::<Vec<_>>()
			.join(",");
		assert!(
			welcome(format!(r#"{{"enabled":true,"new_member_actions":[{many}]}}"#).as_bytes())
				.is_err()
		);
		assert_eq!(
			completed(br#"{"channel_actions":{"2":{"completed":true},"3":{"completed":false}}}"#)
				.unwrap(),
			[Id(2)]
		);
		assert!(completed(b"").unwrap().is_empty());
	}
}
