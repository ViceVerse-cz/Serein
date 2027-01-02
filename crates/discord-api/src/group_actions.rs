use crate::{DiscordApi, Extras, Failure};
use client_core::fingerprint::MessageContext;
use client_core::group_actions::Action;
use model::{ChannelPatch, Patch};
use wreq::Method;

impl DiscordApi {
	// Documented channel routes; ordinary-user session interoperability remains unverified.
	pub(super) async fn group_action(
		&self,
		action: Action,
	) -> Result<Option<ChannelPatch>, Failure> {
		if !action.valid() {
			return Err(Failure::Protocol);
		}
		let channel = action.channel();
		// Normal-account route observed in discord.py-self. The documented OAuth
		// route uses a gdm.join token and has a different request body.
		if let Action::AddRecipient { user, .. } = action {
			let body = self
				.request_with_content(
					Method::PUT,
					&format!("/channels/{channel}/recipients/{user}"),
					None,
					1024,
					Extras {
						context: Some(MessageContext::AddFriendsToDm),
						..Default::default()
					},
				)
				.await
				.map_err(|failure| {
					if failure == Failure::Capacity {
						Failure::Ambiguous
					} else {
						failure
					}
				})?;
			return body.is_empty().then_some(None).ok_or(Failure::Ambiguous);
		}
		// Documented route (Remove Group DM Recipient); normal-account acceptance is unverified.
		if let Action::RemoveRecipient { user, .. } = action {
			let body = self
				.request_with_content(
					Method::DELETE,
					&format!("/channels/{channel}/recipients/{user}"),
					None,
					1024,
					Extras::default(),
				)
				.await
				.map_err(|failure| {
					if failure == Failure::Capacity {
						Failure::Ambiguous
					} else {
						failure
					}
				})?;
			return body.is_empty().then_some(None).ok_or(Failure::Ambiguous);
		}
		let leaving = matches!(action, Action::Leave(_));
		let renaming = matches!(&action, Action::Edit { name: Some(_), .. });
		let payload = match action {
			Action::Leave(_) => None,
			Action::AddRecipient { .. } | Action::RemoveRecipient { .. } => unreachable!(),
			Action::Edit { name, icon, .. } => {
				let mut body = serde_json::json!({});
				if let Some(name) = name {
					body["name"] = name.into();
				}
				match icon {
					Patch::Absent => {}
					Patch::Null => body["icon"] = serde_json::Value::Null,
					Patch::Value(data) => {
						if !discord_protocol::group_actions::valid_icon_data_uri(&data) {
							return Err(Failure::Protocol);
						}
						body["icon"] = data.into();
					}
				}
				Some(body)
			}
		};
		let bytes = self
			.request_limited(
				if leaving {
					Method::DELETE
				} else {
					Method::PATCH
				},
				&format!("/channels/{channel}"),
				payload,
				64 * 1024,
			)
			.await
			.map_err(|f| {
				if f == Failure::Capacity {
					Failure::Ambiguous
				} else {
					f
				}
			})?;
		if leaving && bytes.is_empty() {
			return Ok(None);
		}
		let dto: discord_protocol::ChannelDto =
			discord_protocol::decode(&bytes).map_err(|_| Failure::Ambiguous)?;
		if dto.id != channel || dto.guild_id.is_some() || dto.kind != 3 {
			return Err(Failure::Ambiguous);
		}
		if leaving {
			return Ok(None);
		}
		let name = match dto.name {
			Some(name)
				if !name.is_empty() && name.chars().count() <= 100 && name.capacity() <= 400 =>
			{
				Patch::Value(name)
			}
			None if !renaming => Patch::Absent,
			_ => return Err(Failure::Ambiguous),
		};
		let icon = match dto.icon {
			Some(hash) if model::valid_avatar_hash(&hash) && hash.capacity() <= 128 => {
				Patch::Value(hash)
			}
			Some(_) => return Err(Failure::Ambiguous),
			None => Patch::Null,
		};
		Ok(Some(ChannelPatch {
			user_limit: Patch::Absent,
			bitrate: Patch::Absent,
			topic: Patch::Absent,
			obfuscated: Patch::Absent,
			slowmode: Patch::Absent,
			id: channel,
			name,
			icon,
			last_message: Patch::Absent,
			parent_id: Patch::Absent,
			position: Patch::Absent,
			kind: Patch::Absent,
			message_count: Patch::Absent,
			tags: Patch::Absent,
			owner: Patch::Absent,
		}))
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use client_core::{Command, Event, auth::SessionSecret};
	use model::Id;
	use std::sync::Arc;
	use tokio::{
		io::{AsyncReadExt, AsyncWriteExt},
		net::TcpListener,
	};
	#[tokio::test]
	async fn group_routes_validate_outcomes_and_never_retry_uncertain_writes() {
		let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let mut api = DiscordApi::new(Arc::new(
			SessionSecret::from_owner_input("SYNTHETIC_GROUP_TOKEN".into()).unwrap(),
		))
		.unwrap();
		api.base = format!("http://{}", listener.local_addr().unwrap());
		for (action, method, payload, status, body, success) in [
			(
				Action::Edit {
					channel: Id(10),
					name: None,
					icon: Patch::Null,
				},
				"PATCH",
				Some(serde_json::json!({"icon":null})),
				200,
				r#"{"id":"10","type":3,"name":null,"icon":null}"#,
				true,
			),
			(
				Action::Edit {
					channel: Id(10),
					name: Some("Renamed".into()),
					icon: Patch::Absent,
				},
				"PATCH",
				Some(serde_json::json!({"name":"Renamed"})),
				200,
				r#"{"id":"10","type":3,"name":null,"icon":null}"#,
				false,
			),
			(
				Action::Edit {
					channel: Id(10),
					name: Some("Renamed".into()),
					icon: Patch::Absent,
				},
				"PATCH",
				Some(serde_json::json!({"name":"Renamed"})),
				200,
				r#"{"id":"10","type":3,"name":"Renamed","icon":null}"#,
				true,
			),
			(
				Action::Edit {
					channel: Id(10),
					name: Some("Renamed".into()),
					icon: Patch::Null,
				},
				"PATCH",
				Some(serde_json::json!({"name":"Renamed","icon":null})),
				200,
				r#"{"id":"11","type":3,"name":"Wrong"}"#,
				false,
			),
			(
				Action::Leave(Id(10)),
				"DELETE",
				None,
				200,
				r#"{"id":"10","type":3}"#,
				true,
			),
			(Action::Leave(Id(10)), "DELETE", None, 500, r#"{}"#, false),
			(
				Action::AddRecipient {
					channel: Id(10),
					user: Id(22),
				},
				"PUT",
				None,
				204,
				"",
				true,
			),
			(
				Action::AddRecipient {
					channel: Id(10),
					user: Id(22),
				},
				"PUT",
				None,
				403,
				"{}",
				false,
			),
			(
				Action::AddRecipient {
					channel: Id(10),
					user: Id(22),
				},
				"PUT",
				None,
				200,
				"{}",
				false,
			),
			(
				Action::RemoveRecipient {
					channel: Id(10),
					user: Id(22),
				},
				"DELETE",
				None,
				204,
				"",
				true,
			),
			(
				Action::RemoveRecipient {
					channel: Id(10),
					user: Id(22),
				},
				"DELETE",
				None,
				403,
				"{}",
				false,
			),
		] {
			let recipient_route = matches!(
				action,
				Action::AddRecipient { .. } | Action::RemoveRecipient { .. }
			);
			let server = async {
				let (mut socket, _) = listener.accept().await.unwrap();
				let mut bytes = Vec::new();
				loop {
					let mut chunk = [0; 1024];
					let n = socket.read(&mut chunk).await.unwrap();
					assert!(n > 0);
					bytes.extend_from_slice(&chunk[..n]);
					assert!(bytes.len() <= 4096);
					if let Some(end) = bytes.windows(4).position(|b| b == b"\r\n\r\n") {
						let headers = std::str::from_utf8(&bytes[..end]).unwrap();
						let len = headers
							.lines()
							.find_map(|h| {
								h.to_ascii_lowercase()
									.strip_prefix("content-length: ")
									.map(str::to_owned)
							})
							.map_or(0, |n| n.parse::<usize>().unwrap());
						if bytes.len() < end + 4 + len {
							continue;
						}
						if method == "PUT" {
							assert!(
								headers.starts_with("PUT /channels/10/recipients/22 HTTP/1.1\r\n")
							);
							assert!(headers.lines().any(|header| {
								header.split_once(": ").is_some_and(|(name, value)| {
									name.eq_ignore_ascii_case("x-context-properties")
										&& value == "eyJsb2NhdGlvbiI6IkFkZCBGcmllbmRzIHRvIERNIn0="
								})
							}));
						} else if recipient_route {
							assert!(headers.starts_with(&format!(
								"{method} /channels/10/recipients/22 HTTP/1.1\r\n"
							)));
						} else {
							assert!(
								headers.starts_with(&format!("{method} /channels/10 HTTP/1.1\r\n"))
							);
						}
						assert_eq!(
							if len == 0 {
								None
							} else {
								Some(
									serde_json::from_slice::<serde_json::Value>(&bytes[end + 4..])
										.unwrap(),
								)
							},
							payload
						);
						break;
					}
				}
				socket
					.write_all(
						format!(
							"HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
							body.len()
						)
						.as_bytes(),
					)
					.await
					.unwrap();
			};
			let (event, ()) = tokio::join!(
				api.execute(Command::GroupAction { action, request: 1 }),
				server
			);
			let Event::GroupAction(client_core::group_actions::Event::Written { result, .. }) =
				event
			else {
				panic!("wrong event");
			};
			assert_eq!(result.is_ok(), success);
			if success && body.contains("\"name\":null") {
				assert!(matches!(
					result,
					Ok(Some(ChannelPatch {
						name: Patch::Absent,
						..
					}))
				));
			}
		}
		assert!(matches!(
			api.group_action(Action::Edit {
				channel: Id(10),
				name: Some("Valid".into()),
				icon: Patch::Value("data:image/png;base64,bad".into())
			})
			.await,
			Err(Failure::Protocol)
		));
		assert!(
			tokio::time::timeout(std::time::Duration::from_millis(10), listener.accept())
				.await
				.is_err()
		);
	}
}
