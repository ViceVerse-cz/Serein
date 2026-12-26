//! Unofficial normal-user interaction submission; HTTP acceptance is not bot completion.
use crate::{DiscordApi, Failure};
use client_core::interactions::{Data, Request};
use serde_json::{Value, json};

fn component(c: &model::Component, depth: usize) -> Result<Value, Failure> {
	if depth > 8 {
		return Err(Failure::Capacity);
	}
	let mut out = json!({"type":c.kind});
	if c.id != 0 {
		out["id"] = json!(c.id);
	}
	match c.kind {
		1 => {
			out["components"] = c
				.components
				.iter()
				.filter(|c| c.kind != 10)
				.map(|c| component(c, depth + 1))
				.collect::<Result<Vec<_>, _>>()?
				.into()
		}
		18 => {
			out["component"] =
				component(c.component.as_deref().ok_or(Failure::Protocol)?, depth + 1)?
		}
		3..=8 | 19 | 21..=23 => {
			out["custom_id"] = json!(c.custom_id.as_ref().ok_or(Failure::Protocol)?);
			match c.kind {
				4 => out["value"] = json!(c.value.as_deref().unwrap_or_default()),
				21 => out["value"] = json!(c.value),
				23 => out["value"] = json!(c.checked.unwrap_or(false)),
				_ => out["values"] = json!(c.values),
			}
		}
		_ => return Err(Failure::Protocol),
	}
	Ok(out)
}

pub(crate) fn valid_uploads(request: &Request, count: usize) -> bool {
	fn walk_files(
		c: &model::Component,
		count: usize,
		seen: &mut std::collections::BTreeSet<usize>,
	) -> bool {
		if c.kind == 19
			&& !c.values.iter().all(|v| {
				v.parse::<usize>()
					.ok()
					.is_some_and(|i| i < count && i.to_string() == *v && seen.insert(i))
			}) {
			return false;
		}
		c.components
			.iter()
			.chain(c.component.as_deref())
			.all(|c| walk_files(c, count, seen))
	}
	match &request.data {
		Data::Modal { components, .. } => {
			let mut seen = std::collections::BTreeSet::new();
			components.iter().all(|c| walk_files(c, count, &mut seen)) && seen.len() == count
		}
		Data::ApplicationCommand { invocation } => invocation.attachment_count() == Some(count),
		_ => count == 0,
	}
}

fn command_json(command: &model::application_commands::Command) -> Value {
	if !command.raw.is_empty()
		&& let Ok(raw) = serde_json::from_str(&command.raw)
	{
		return raw;
	}
	json!(command)
}

impl DiscordApi {
	async fn command_index(
		&self,
		path: &str,
		guild: Option<model::Id>,
	) -> Result<Vec<model::application_commands::Command>, Failure> {
		let mut retried = 0u8;
		let bytes = loop {
			let (status, bytes) = self
				.request_limited_status(wreq::Method::GET, path, None, discord_protocol::MAX_WIRE)
				.await
				.map_err(|failure| match failure {
					Failure::Capacity => {
						Failure::ProtocolAt("Application commands exceed the catalog limit")
					}
					failure => failure,
				})?;
			if status != wreq::StatusCode::ACCEPTED {
				break bytes;
			}
			if retried == 3 {
				return Err(Failure::ProtocolAt(
					"Discord is still building the application command list; try again",
				));
			}
			retried += 1;
			tokio::time::sleep(std::time::Duration::from_secs(5)).await;
		};
		discord_protocol::application_commands::decode(&bytes, guild).map_err(|_| {
			Failure::ProtocolAt("Application commands are unsupported or exceed the catalog limit")
		})
	}
	pub(crate) async fn application_commands(
		&self,
		channel: model::Id,
		guild: Option<model::Id>,
		channel_index: bool,
	) -> Result<(Vec<model::application_commands::Command>, Option<Failure>), Failure> {
		if channel.0 == 0 || guild.is_some_and(|id| id.0 == 0) {
			return Err(Failure::Protocol);
		}
		// The channel index route exists only for guilds and one-to-one bot/app
		// DMs. Asking it for a regular or group DM is refused, and that refusal
		// must not discard the account index, which carries the PRIVATE_CHANNEL
		// commands usable there. A refused channel index therefore falls back
		// to the account index alone; only session-ending failures propagate.
		let mut conversation_failure = None;
		let mut commands = match (channel_index, guild) {
			(false, _) => Vec::new(),
			(true, Some(guild)) => match self
				.command_index(
					&format!("/guilds/{guild}/application-command-index"),
					Some(guild),
				)
				.await
			{
				Ok(commands) => commands,
				Err(failure) if failure.ends_session() => return Err(failure),
				Err(failure) => {
					conversation_failure = Some(failure);
					Vec::new()
				}
			},
			(true, None) => match self
				.command_index(
					&format!("/channels/{channel}/application-command-index"),
					None,
				)
				.await
			{
				Ok(commands) => commands,
				Err(failure) if failure.ends_session() => return Err(failure),
				Err(failure) => {
					conversation_failure = Some(failure);
					Vec::new()
				}
			},
		};
		// User-installed discovery is best-effort: its failure (including 202
		// exhaustion) must not discard an otherwise valid conversation catalog.
		// Only session-ending failures propagate.
		let mut user_failure = None;
		let mut user_ok = false;
		let user = match self
			.command_index("/users/@me/application-command-index", guild)
			.await
		{
			Ok(commands) => {
				user_ok = true;
				commands
			}
			Err(failure) if failure.ends_session() => return Err(failure),
			Err(failure) => {
				user_failure = Some(failure);
				Vec::new()
			}
		};
		// A skipped channel index is not a success. When the conversation
		// index was not requested, the account index is the sole source: its
		// failure is an error, never an empty catalog, so core keeps the
		// failure visible instead of caching a complete-looking picker.
		let partial = if !channel_index {
			if !user_ok {
				let failure = user_failure.expect("a failed source records its failure");
				// The bare protocol label gives the picker nothing actionable;
				// name the failed discovery when the refusal carried no stage.
				return Err(if failure == Failure::Protocol {
					Failure::ProtocolAt("Application commands are unavailable in this conversation")
				} else {
					failure
				});
			}
			None
		} else if conversation_failure.is_none() && user_ok {
			None
		} else if conversation_failure.is_none() {
			// Conversation answered, account failed: keep the conversation
			// catalog, marked partial.
			user_failure
		} else if user_ok {
			// Conversation refused, account answered: keep the account catalog,
			// marked partial. This is the regular-DM fallback.
			conversation_failure
		} else {
			// Neither source answered: report the conversation refusal when
			// there was one, otherwise the account refusal.
			let failure = conversation_failure
				.or(user_failure)
				.expect("a failed source records its failure");
			// The bare protocol label gives the picker nothing actionable;
			// name the failed discovery when the refusal carried no stage.
			return Err(if failure == Failure::Protocol {
				Failure::ProtocolAt("Application commands are unavailable in this conversation")
			} else {
				failure
			});
		};
		// Provenance: only conversation-index commands are marked
		// `from_channel`, so core can admit BOT_DM commands in a DM whose
		// recipient is unreadable without trusting account-index copies.
		for command in &mut commands {
			command.from_channel = true;
		}
		let mut ids: std::collections::BTreeSet<model::Id> =
			commands.iter().map(|command| command.id).collect();
		for command in user {
			if ids.insert(command.id) {
				commands.push(command);
			}
		}
		// Drop inapplicable/overflowing merged entries instead of rejecting the
		// conversation catalog core already validated.
		commands.retain(|command| command.valid());
		while (commands.len() > model::application_commands::MAX_COMMANDS
			|| model::application_commands::catalog_bytes(&commands)
				> model::application_commands::MAX_CATALOG_BYTES)
			&& commands.pop().is_some()
		{}
		commands.shrink_to_fit();
		if !model::application_commands::valid_catalog(&commands) {
			return Err(Failure::ProtocolAt(
				"Application commands exceed the catalog limit",
			));
		}
		Ok((commands, partial))
	}
	pub fn interaction_session(
		&self,
		session: Option<zeroize::Zeroizing<String>>,
	) -> Result<(), Failure> {
		*self
			.interaction_session
			.lock()
			.map_err(|_| Failure::Protocol)? = session;
		Ok(())
	}
	pub(crate) async fn interaction(
		&self,
		request: &Request,
		attachments: Option<Vec<Value>>,
	) -> Result<(), Failure> {
		if !request.valid() || !valid_uploads(request, attachments.as_ref().map_or(0, Vec::len)) {
			return Err(Failure::ProtocolAt("Invalid interaction; nothing was sent"));
		}
		let session = self
			.interaction_session
			.lock()
			.map_err(|_| Failure::Protocol)?
			.clone()
			.ok_or(Failure::ProtocolAt(
				"Interaction unavailable while reconnecting",
			))?;
		let (kind, mut data, analytics) = match &request.data {
			Data::ApplicationCommand { invocation } => {
				let command = &invocation.command;
				let mut data = json!({"type":command.kind,"id":command.id,"version":command.version,
					"name":command.name,"application_command":command_json(command),
					"options":invocation.options,"attachments":[]});
				if let Some(guild) = command.guild_id {
					data["guild_id"] = json!(guild);
				}
				(2, data, true)
			}
			Data::ContextCommand { command, target_id } => {
				let mut data = json!({"type":command.kind,"id":command.id,"version":command.version,
					"name":command.name,"application_command":command_json(command),
					"options":[],"target_id":target_id,"attachments":[]});
				if let Some(guild) = command.guild_id {
					data["guild_id"] = json!(guild);
				}
				(2, data, true)
			}
			Data::Autocomplete { command, options } => {
				let mut data = json!({"type":command.kind,"id":command.id,"version":command.version,
					"name":command.name,"application_command":command_json(command),
					"options":options,"attachments":[]});
				if let Some(guild) = command.guild_id {
					data["guild_id"] = json!(guild);
				}
				(4, data, true)
			}
			Data::Component {
				custom_id,
				component_type,
				values,
			} => {
				let mut data = json!({"custom_id":custom_id,"component_type":component_type});
				if *component_type != 2 {
					data["values"] = json!(values);
				}
				(3, data, false)
			}
			Data::Modal {
				id,
				custom_id,
				components,
			} => {
				let components = components
					.iter()
					.filter(|c| c.kind != 10)
					.map(|c| component(c, 0))
					.collect::<Result<Vec<_>, _>>()?;
				(
					5,
					json!({"id":id,"custom_id":custom_id,"components":components}),
					false,
				)
			}
		};
		if let Some(attachments) = attachments {
			match &request.data {
				Data::Modal { .. } if kind == 5 => {
					data["attachments"] = attachments.into();
				}
				Data::ApplicationCommand { invocation }
					if kind == 2 && invocation.attachment_count() == Some(attachments.len()) =>
				{
					data["attachments"] = attachments.into();
				}
				_ => return Err(Failure::Protocol),
			}
		}
		let mut body = json!({"type":kind,"application_id":request.application_id,"channel_id":request.channel_id,"session_id":session.as_str(),"nonce":request.nonce,"data":data});
		if analytics {
			body["analytics_location"] = json!("slash_ui");
		}
		if let Some(guild) = request.guild_id {
			body["guild_id"] = json!(guild);
		}
		if kind == 3 {
			body["message_id"] = json!(request.message_id.ok_or(Failure::Protocol)?);
			body["message_flags"] = json!(request.message_flags);
		}
		if serde_json::to_vec(&body)
			.map_err(|_| Failure::Protocol)?
			.len()
			> 256 * 1024
		{
			return Err(Failure::ProtocolAt(
				"Interaction is too large; nothing was sent",
			));
		}
		self.request_limited(wreq::Method::POST, "/interactions", Some(body), 64 * 1024)
			.await
			.map(|_| ())
	}
}

pub(crate) fn valid_file_types(request: &Request, sources: &[crate::upload::Source]) -> bool {
	fn valid(component: &model::Component, sources: &[crate::upload::Source]) -> bool {
		(component.kind != 19
			|| component.values.iter().all(|value| {
				value
					.parse::<usize>()
					.ok()
					.and_then(|i| sources.get(i))
					.is_some_and(|source| component.accepts_file(source.filename()))
			}))
			&& component
				.components
				.iter()
				.chain(component.component.as_deref())
				.all(|c| valid(c, sources))
	}
	match &request.data {
		Data::Modal { components, .. } => components.iter().all(|c| valid(c, sources)),
		Data::ApplicationCommand { invocation } => {
			invocation.attachment_count() == Some(sources.len())
		}
		_ => sources.is_empty(),
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[tokio::test]
	async fn slash_catalog_and_submission_use_typed_bounded_account_transport() {
		use client_core::{Command, Event, auth::SessionSecret};
		use model::{
			Id,
			application_commands::{Argument, Invocation, Value as ArgumentValue},
		};
		use std::{sync::Arc, time::Duration};
		use tokio::{
			io::{AsyncReadExt, AsyncWriteExt},
			net::TcpListener,
		};
		tokio::time::timeout(Duration::from_secs(10), async {
			let definition = json!({"type":1,"id":"10","version":"11","application_id":"12",
				"name":"inspect","description":"Inspect a synthetic member","contexts":[0],
				"default_member_permissions":"0",
				"permissions":{"user":true,"roles":{"20":false,"55":true},"channels":{"19":false,"21":true}},
				"options":[{"type":2,"name":"utility","description":"Tools","options":[
					{"type":1,"name":"member","description":"Member","options":[
						{"type":3,"name":"label","description":"Label","required":true,"max_length":20},
						{"type":5,"name":"private","description":"Private"},
						{"type":6,"name":"user","description":"User"}]}]}]});
			let index =
				json!({"application_commands":[definition,{"type":2,"id":"50","version":"1","application_id":"12","name":"Ctx","description":""}, {"type":1,"nsfw":true},
				{"type":1,"contexts":[1]}, {"type":1,"guild_id":"99"}],
				"applications":[{"id":"12","name":"Synthetic App","icon":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
					"permissions":{"user":false,"roles":{"20":true},"channels":{"19":true}}}]})
				.to_string();
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_SLASH_TOKEN".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{}", listener.local_addr().unwrap());
			api.interaction_session(Some(zeroize::Zeroizing::new("synthetic-session".into())))
				.unwrap();
			let server =
				tokio::spawn(async move {
					for step in 0..4 {
						let (mut socket, _) = listener.accept().await.unwrap();
						let mut bytes = Vec::new();
						let (header_end, length) = loop {
							let mut chunk = [0; 1024];
							let read = socket.read(&mut chunk).await.unwrap();
							assert!(read > 0);
							bytes.extend_from_slice(&chunk[..read]);
							assert!(bytes.len() <= 16 * 1024);
							if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
								let headers = std::str::from_utf8(&bytes[..end]).unwrap();
								let length = headers
									.lines()
									.find_map(|line| {
										let (key, value) = line.split_once(':')?;
										key.eq_ignore_ascii_case("content-length")
											.then(|| value.trim().parse::<usize>().unwrap())
									})
									.unwrap_or(0);
								if bytes.len() >= end + 4 + length {
									break (end + 4, length);
								}
							}
						};
						let headers = std::str::from_utf8(&bytes[..header_end]).unwrap();
						assert!(headers.contains("SYNTHETIC_SLASH_TOKEN"));
						if step == 3 {
							assert!(headers.starts_with(
								"GET /guilds/20/application-command-index HTTP/1.1\r\n"
							));
							socket
								.write_all(
									format!(
										"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
										discord_protocol::MAX_WIRE + 1
									)
									.as_bytes(),
								)
								.await
								.unwrap();
							continue;
						}
						let (status, response) = if step == 0 {
							assert!(headers.starts_with(
								"GET /guilds/20/application-command-index HTTP/1.1\r\n"
							));
							("200 OK", index.as_str())
						} else if step == 1 {
							assert!(headers.starts_with(
								"GET /users/@me/application-command-index HTTP/1.1\r\n"
							));
							("200 OK", "{\"application_commands\":[{\"type\":1,\"id\":\"99\",\"version\":\"1\",\"application_id\":\"12\",\"name\":\"usercmd\",\"description\":\"User cmd\",\"contexts\":[0]}],\"applications\":[{\"id\":\"12\",\"name\":\"Synthetic App\"}]}")
						} else {
							assert!(headers.starts_with("POST /interactions HTTP/1.1\r\n"));
							let body: Value =
								serde_json::from_slice(&bytes[header_end..header_end + length])
									.unwrap();
							assert_eq!(body["type"], 2);
							assert_eq!(body["application_id"], "12");
							assert_eq!(body["guild_id"], "20");
							assert_eq!(body["channel_id"], "21");
							assert_eq!(body["session_id"], "synthetic-session");
							assert_eq!(body["nonce"], "123");
							assert_eq!(body["data"]["type"], 1);
							assert_eq!(body["data"]["id"], "10");
							assert_eq!(body["data"]["version"], "11");
							assert_eq!(body["data"]["name"], "inspect");
							assert!(body["data"].get("guild_id").is_none());
							assert!(body.get("message_id").is_none());
							assert!(
								body["data"]["application_command"]
									.get("application_name")
									.is_none()
							);
							assert!(
								body["data"]["application_command"]
									.get("application_icon")
									.is_none()
							);
							assert_eq!(body["data"]["application_command"]["name"], "inspect");
							assert_eq!(body["analytics_location"], "slash_ui");
							assert_eq!(body["data"]["attachments"], json!([]));
							assert_eq!(
								body["data"]["options"],
								json!([{"type":2,"name":"utility","options":[
							{"type":1,"name":"member","options":[{"type":3,"name":"label","value":"Hello"},
							{"type":5,"name":"private","value":false},{"type":6,"name":"user","value":"55"}]}]}])
							);
							("204 No Content", "")
						};
						socket
							.write_all(
								format!(
									"HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
									response.len()
								)
								.as_bytes(),
							)
							.await
							.unwrap();
					}
				});
			let catalog_event = api
				.execute(Command::ApplicationCommands {
					channel: Id(21),
					guild: Some(Id(20)),
					channel_index: true,
					request: 7,
				})
				.await;
			let Event::ApplicationCommands {
				channel: Id(21),
				request: 7,
				result: Ok((mut commands, partial)),
			} = catalog_event
			else {
				panic!("catalog failed")
			};
			assert_eq!(commands.len(), 3);
			assert_eq!(partial, None);
			let command = commands.remove(0);
			assert_eq!(command.application_name, "Synthetic App");
			assert_eq!(
				command.application_icon.as_deref(),
				Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
			);
			assert_eq!(command.default_member_permissions, Some(0));
			assert_eq!(command.permissions.user, Some(true));
			assert_eq!(command.permissions.roles.get(&Id(20)), Some(&false));
			assert_eq!(command.permissions.roles.get(&Id(55)), Some(&true));
			assert_eq!(command.permissions.channels.get(&Id(19)), Some(&false));
			assert_eq!(command.permissions.channels.get(&Id(21)), Some(&true));
			assert_eq!(command.application_permissions.user, Some(false));
			assert_eq!(
				command.application_permissions.roles.get(&Id(20)),
				Some(&true)
			);
			assert_eq!(
				command.application_permissions.channels.get(&Id(19)),
				Some(&true)
			);
			let mut no_permissions = command.clone();
			no_permissions.permissions = Default::default();
			no_permissions.application_permissions = Default::default();
			assert!(command.bytes() > no_permissions.bytes());
			let value = |kind, name: &str, value| Argument {
				kind,
				name: name.into(),
				value: Some(value),
				options: vec![],
				focused: false,
			};
			let invocation = Invocation {
				command,
				options: vec![Argument {
					kind: 2,
					name: "utility".into(),
					value: None,
					focused: false,
					options: vec![Argument {
						kind: 1,
						name: "member".into(),
						value: None,
						focused: false,
						options: vec![
							value(3, "label", ArgumentValue::String("Hello".into())),
							value(5, "private", ArgumentValue::Boolean(false)),
							value(6, "user", ArgumentValue::String("55".into())),
						],
					}],
				}],
			};
			let request = Request {
				request: 8,
				nonce: "123".into(),
				application_id: Id(12),
				channel_id: Id(21),
				guild_id: Some(Id(20)),
				message_id: None,
				message_flags: 0,
				data: Data::ApplicationCommand {
					invocation: Box::new(invocation),
				},
			};
			assert!(api.interaction(&request, None).await.is_ok());
			assert!(matches!(
				api.application_commands(Id(21), Some(Id(20)), true).await,
				Err(Failure::ProtocolAt(
					"Application commands exceed the catalog limit"
				))
			));
			assert!(!api.stopped());
			server.await.unwrap();
			let invalid_icon = serde_json::to_vec(&json!({"application_commands":[{
				"id":"10","version":"11","application_id":"12","type":1,"name":"ping","description":"Ping"}],
				"applications":[{"id":"12","name":"Synthetic App","icon":"../other"}]}))
			.unwrap();
			assert!(
				discord_protocol::application_commands::decode(&invalid_icon, Some(Id(20)))
					.unwrap()[0]
					.application_icon
					.is_none()
			);
			let mut permission_index: Value = serde_json::from_slice(&invalid_icon).unwrap();
			let decode_permissions = |index: &Value| {
				discord_protocol::application_commands::decode(
					&serde_json::to_vec(index).unwrap(),
					Some(Id(20)),
				)
			};
			let bare = decode_permissions(&permission_index).unwrap().remove(0);
			assert_eq!(bare.default_member_permissions, None);
			assert_eq!(bare.permissions, Default::default());
			assert_eq!(bare.application_permissions, Default::default());
			for bits in [
				Value::Null,
				json!(0),
				json!("0"),
				json!(u128::MAX.to_string()),
			] {
				permission_index["application_commands"][0]["default_member_permissions"] = bits;
				assert!(decode_permissions(&permission_index).is_ok());
			}
			for bits in [
				json!(-1),
				json!(""),
				json!("-1"),
				json!(format!("{}0", u128::MAX)),
			] {
				permission_index["application_commands"][0]["default_member_permissions"] = bits;
				assert!(decode_permissions(&permission_index).is_err());
			}
			permission_index["application_commands"][0]["default_member_permissions"] = Value::Null;
			let roles: serde_json::Map<_, _> =
				(1..=100).map(|id| (id.to_string(), json!(true))).collect();
			for application_layer in [false, true] {
				let (rows, other) = if application_layer {
					("applications", "application_commands")
				} else {
					("application_commands", "applications")
				};
				permission_index[other][0]["permissions"] = Value::Null;
				permission_index[rows][0]["permissions"] = json!({"roles":roles});
				assert!(decode_permissions(&permission_index).is_ok());
				permission_index[rows][0]["permissions"]["roles"]["101"] = json!(true);
				assert!(decode_permissions(&permission_index).is_err());
				permission_index[rows][0]["permissions"] = json!({"roles":roles});
				permission_index[rows][0]["permissions"]["user"] = json!(false);
				assert!(decode_permissions(&permission_index).is_err());
				permission_index[rows][0]["permissions"] = json!({"roles":{"0":true}});
				assert!(decode_permissions(&permission_index).is_err());
				permission_index[rows][0]["permissions"] = json!({"roles":{"20":true}});
				let duplicate = serde_json::to_string(&permission_index)
					.unwrap()
					.replace("\"20\":true", "\"20\":true,\"20\":false");
				assert!(
					discord_protocol::application_commands::decode(
						duplicate.as_bytes(),
						Some(Id(20))
					)
					.is_err()
				);
			}
			permission_index["applications"][0]["permissions"] = json!({"roles":roles});
			permission_index["application_commands"][0]["permissions"] = Value::Null;
			let repeated = (100..900)
				.map(|id| {
					let mut command = permission_index["application_commands"][0].clone();
					command["id"] = json!(id.to_string());
					command
				})
				.collect::<Vec<_>>();
			permission_index["application_commands"] = json!(repeated);
			assert!(decode_permissions(&permission_index).is_err());
			assert!(
				discord_protocol::application_commands::decode(
					&vec![b' '; discord_protocol::MAX_WIRE + 1],
					Some(Id(20))
				)
				.is_err()
			);
			assert!(
				discord_protocol::application_commands::decode(
					&serde_json::to_vec(&json!({
				"application_commands":vec![json!({"type":2});2001]}))
					.unwrap(),
					Some(Id(20))
				)
				.is_err()
			);
		})
		.await
		.unwrap();
	}
	/// Regression: a regular DM has no channel index. Discord refuses
	/// `GET /channels/{id}/application-command-index` there, and that refusal
	/// must not discard the account index carrying PRIVATE_CHANNEL commands.
	/// The transport asks core whether a channel index exists, falls back to
	/// the account index alone when it does not (or is refused), and reports
	/// partial failures instead of silently caching an empty catalog.
	#[tokio::test]
	async fn regular_dm_catalog_skips_channel_index_and_uses_account_index() {
		use client_core::auth::SessionSecret;
		use model::Id;
		use std::{sync::Arc, time::Duration};
		use tokio::{
			io::{AsyncReadExt, AsyncWriteExt},
			net::TcpListener,
		};
		// One scripted server serves every call in order: each entry is
		// (expected request-line fragment, status, body). The recorded
		// request sequence is asserted whole, so swapped routing fails here.
		async fn serve(
			listener: &TcpListener,
			steps: &[(&'static str, &'static str, &'static str)],
		) -> Vec<String> {
			let mut seen = Vec::new();
			for &(fragment, status, response) in steps {
				let (mut socket, _) = listener.accept().await.unwrap();
				let mut bytes = Vec::new();
				loop {
					let mut chunk = [0; 1024];
					let read = socket.read(&mut chunk).await.unwrap();
					assert!(read > 0);
					bytes.extend_from_slice(&chunk[..read]);
					if bytes.windows(4).position(|w| w == b"\r\n\r\n").is_some() {
						break;
					}
				}
				let headers = std::str::from_utf8(&bytes).unwrap();
				let line = headers.lines().next().unwrap_or_default().to_owned();
				assert!(line.contains(fragment), "expected {fragment} in {line}");
				seen.push(line);
				socket
					.write_all(
						format!(
							"HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
							response.len()
						)
						.as_bytes(),
					)
					.await
					.unwrap();
			}
			seen
		}
		tokio::time::timeout(Duration::from_secs(10), async {
			let user_index = "{\"application_commands\":[{\"type\":1,\"id\":\"99\",\"version\":\"1\",\"application_id\":\"12\",\"name\":\"usercmd\",\"description\":\"User cmd\",\"contexts\":[2]}],\"applications\":[{\"id\":\"12\",\"name\":\"Synthetic App\"}]}";
			let unknown_channel = "{\"message\":\"Unknown Channel\",\"code\":10003}";
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_SLASH_TOKEN".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{}", listener.local_addr().unwrap());
			let steps: &[(&str, &str, &str)] = &[
				// Regular DM: account index only.
				(
					"/users/@me/application-command-index",
					"200 OK",
					user_index,
				),
				// Bot DM: channel index refused, account index still loads.
				(
					"/channels/21/application-command-index",
					"404 Not Found",
					unknown_channel,
				),
				(
					"/users/@me/application-command-index",
					"200 OK",
					user_index,
				),
				// Regular DM with the account index failing: the failure must
				// surface, not an empty success.
				(
					"/users/@me/application-command-index",
					"404 Not Found",
					unknown_channel,
				),
			];
			let server_steps = steps.to_vec();
			let server = tokio::spawn(async move { serve(&listener, &server_steps).await });
			// Regular DM: no channel index requested; account commands load
			// cleanly (no partial failure).
			let (commands, partial) = api
				.application_commands(Id(21), None, false)
				.await
				.expect("regular DM catalog from the account index");
			assert_eq!(commands.len(), 1);
			assert_eq!(commands[0].name, "usercmd");
			assert_eq!(partial, None);
			// Bot DM whose channel index is refused: fall back to the account
			// index, marked partial so the picker can offer Refresh.
			let (fallback, partial) = api
				.application_commands(Id(21), None, true)
				.await
				.expect("refused channel index falls back to the account index");
			assert_eq!(fallback.len(), 1);
			assert_eq!(fallback[0].name, "usercmd");
			assert_eq!(
				partial.map(|failure| failure.label()),
				Some("Discord sent a response Serein cannot read."),
				"a dropped channel index is surfaced, not hidden"
			);
			// Account-only discovery that fails: error, not an empty catalog.
			// The refusal carried no stage, so it is named for the picker.
			let failed = api.application_commands(Id(21), None, false).await;
			assert!(
				matches!(
					failed,
					Err(Failure::ProtocolAt(
						"Application commands are unavailable in this conversation"
					))
				),
				"sole-source failure surfaces: {failed:?}"
			);
			let seen = server.await.unwrap();
			assert_eq!(
				seen.len(),
				4,
				"request sequence must be account, channel, account, account: {seen:?}"
			);
			assert!(seen[0].contains("/users/@me/application-command-index"), "{seen:?}");
			assert!(
				seen[1].contains("/channels/21/application-command-index"),
				"{seen:?}"
			);
			assert!(seen[2].contains("/users/@me/application-command-index"), "{seen:?}");
			assert!(seen[3].contains("/users/@me/application-command-index"), "{seen:?}");
		})
		.await
		.unwrap();
	}
	#[test]
	fn modal_submission_projects_input_values_without_schema_metadata() {
		let input = model::Component {
			kind: 23,
			custom_id: Some("agree".into()),
			checked: Some(true),
			label: Some("Terms".into()),
			..Default::default()
		};
		let label = model::Component {
			kind: 18,
			component: Some(Box::new(input)),
			..Default::default()
		};
		assert_eq!(
			component(&label, 0).unwrap(),
			json!({"type":18,"component":{"type":23,"custom_id":"agree","value":true}})
		);
		assert!(
			component(
				&model::Component {
					kind: 255,
					..Default::default()
				},
				0
			)
			.is_err()
		);
	}
}
