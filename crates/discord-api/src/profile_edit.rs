use crate::{DiscordApi, Failure};
use discord_protocol::{UserDto, profile};
use model::{Id, ProfileEdit, ServerProfileEdit, UserProfile};
use wreq::Method;

impl DiscordApi {
	/// Read-only optional enrichment in the existing cancellable profile worker.
	pub(super) async fn load_profile_board_games(
		&self,
		profile: &mut UserProfile,
	) -> Result<(), Failure> {
		let Some(board) = &profile.board else {
			return Ok(());
		};
		let mut ids: Vec<Id> = board
			.iter()
			.flat_map(|widget| widget.games.iter().map(|game| game.id))
			.collect();
		ids.sort_unstable();
		ids.dedup();
		for batch in ids.chunks(25) {
			let path = board_games_path(batch);
			let bytes = match self
				.request_limited(Method::GET, &path, None, profile::MAX_PROFILE_WIRE)
				.await
			{
				Ok(bytes) => bytes,
				Err(failure) if failure.ends_session() => return Err(failure),
				// Optional metadata failures must not hide the rest of the profile.
				Err(_) => break,
			};
			let mut enriched = profile.clone();
			if profile::apply_board_games(&mut enriched, &bytes, batch).is_ok() {
				*profile = enriched;
			}
		}
		Ok(())
	}

	pub(super) async fn fetch_profile(
		&self,
		user: Id,
		guild: Option<Id>,
		with_mutuals: bool,
	) -> Result<UserProfile, Failure> {
		let mut path = format!(
			"/users/{user}/profile?with_mutual_guilds={with_mutuals}&with_mutual_friends={with_mutuals}&with_mutual_friends_count=false"
		);
		if let Some(guild) = guild {
			path.push_str(&format!("&guild_id={guild}"));
		}
		let bytes = self
			.request_limited(Method::GET, &path, None, profile::MAX_PROFILE_WIRE)
			.await?;
		let profile =
			profile::decode_profile(&bytes, guild, with_mutuals).map_err(|_| Failure::Protocol)?;
		if profile.user.id != user {
			return Err(Failure::Protocol);
		}
		Ok(profile)
	}

	pub(super) async fn edit_profile(
		&self,
		user: Id,
		changes: Option<ProfileEdit>,
	) -> Result<Box<UserProfile>, Failure> {
		if user.0 == 0 {
			return Err(Failure::Protocol);
		}
		if let Some(changes) = &changes {
			let body = profile::encode_edit(changes).map_err(|_| Failure::Protocol)?;
			if changes != &ProfileEdit::default() {
				// One explicitly requested write, without retries. Account responses may
				// contain tokens; ignore those fields and clear the owned response buffer.
				let bytes = zeroize::Zeroizing::new(
					self.request_limited(
						Method::PATCH,
						"/users/@me",
						Some(body),
						profile::MAX_PROFILE_WIRE,
					)
					.await?,
				);
				let saved: UserDto = discord_protocol::decode(&bytes).map_err(|_| {
					Failure::ProtocolAt(
						"Profile save could not be confirmed; reload before retrying",
					)
				})?;
				if saved.id != user || saved.bot {
					return Err(Failure::Protocol);
				}
			}
		}
		let path = format!(
			"/users/{user}/profile?with_mutual_guilds=false&with_mutual_friends=false&with_mutual_friends_count=false"
		);
		let bytes = self
			.request_limited(Method::GET, &path, None, profile::MAX_PROFILE_WIRE)
			.await?;
		let saved = profile::decode_profile(&bytes, None, false).map_err(|_| Failure::Protocol)?;
		if saved.user.id != user || saved.edit_incomplete || saved.guild.is_some() {
			return Err(Failure::ProtocolAt(
				"Full account profile is unavailable; reload before editing",
			));
		}
		if let Some(changes) = changes
			&& (changes
				.global_name
				.as_ref()
				.is_some_and(|name| *name != saved.global_name)
				|| changes.bio.as_ref().is_some_and(|bio| *bio != saved.bio)
				|| changes
					.pronouns
					.as_ref()
					.is_some_and(|pronouns| *pronouns != saved.pronouns)
				|| changes
					.accent_color
					.is_some_and(|color| color != saved.accent_color)
				|| changes
					.avatar
					.as_ref()
					.is_some_and(|avatar| avatar.is_some() != saved.user.avatar.is_some()))
		{
			return Err(Failure::ProtocolAt(
				"Profile changes were not confirmed; reload before retrying",
			));
		}
		Ok(Box::new(saved))
	}

	pub(super) async fn edit_server_profile(
		&self,
		user: Id,
		guild: Id,
		changes: Option<ServerProfileEdit>,
	) -> Result<Box<UserProfile>, Failure> {
		if user.0 == 0 || guild.0 == 0 {
			return Err(Failure::Protocol);
		}
		let mut ack_avatar = None;
		if let Some(changes) = &changes {
			if !changes.valid() {
				return Err(Failure::Protocol);
			}
			if changes.has_member_changes() {
				let body =
					profile::encode_server_member_edit(changes).map_err(|_| Failure::Protocol)?;
				let bytes = self
					.request_limited(
						Method::PATCH,
						&format!("/guilds/{guild}/members/@me"),
						Some(body),
						profile::MAX_PROFILE_WIRE,
					)
					.await?;
				ack_avatar = profile::decode_server_member_ack(&bytes, user).map_err(|_| {
					Failure::ProtocolAt(
						"Server profile save could not be confirmed; reload before retrying",
					)
				})?;
			}
			if changes.has_profile_changes() {
				let body =
					profile::encode_server_profile_edit(changes).map_err(|_| Failure::Protocol)?;
				let bytes = self
					.request_limited(
						Method::PATCH,
						&format!("/guilds/{guild}/profile/@me"),
						Some(body),
						profile::MAX_PROFILE_WIRE,
					)
					.await?;
				profile::decode_server_profile_ack(&bytes, guild).map_err(|_| {
					Failure::ProtocolAt(
						"Server profile save could not be confirmed; reload before retrying",
					)
				})?;
			}
		}
		let path = format!(
			"/users/{user}/profile?with_mutual_guilds=false&with_mutual_friends=false&with_mutual_friends_count=false&guild_id={guild}"
		);
		let bytes = self
			.request_limited(Method::GET, &path, None, profile::MAX_PROFILE_WIRE)
			.await?;
		let saved =
			profile::decode_profile(&bytes, Some(guild), false).map_err(|_| Failure::Protocol)?;
		let Some(saved_guild) = &saved.guild else {
			return Err(Failure::ProtocolAt(
				"Full server profile is unavailable; reload before editing",
			));
		};
		if saved.user.id != user || saved.edit_incomplete || saved_guild.guild != guild {
			return Err(Failure::ProtocolAt(
				"Full server profile is unavailable; reload before editing",
			));
		}
		if let Some(changes) = changes
			&& (changes
				.nick
				.as_ref()
				.is_some_and(|nick| *nick != saved_guild.nick)
				|| changes
					.bio
					.as_ref()
					.is_some_and(|bio| *bio != saved_guild.bio)
				|| changes
					.pronouns
					.as_ref()
					.is_some_and(|pronouns| *pronouns != saved_guild.pronouns)
				|| changes.avatar.as_ref().is_some_and(|avatar| match avatar {
					Some(_) => saved_guild.avatar.is_none() || saved_guild.avatar != ack_avatar,
					None => saved_guild.avatar.is_some(),
				})) {
			return Err(Failure::ProtocolAt(
				"Server profile changes were not confirmed; reload before retrying",
			));
		}
		Ok(Box::new(saved))
	}
}

// The client serializes array query parameters as repeated keys, not CSV.
fn board_games_path(ids: &[Id]) -> String {
	let query = ids
		.iter()
		.map(|id| format!("game_ids={id}"))
		.collect::<Vec<_>>()
		.join("&");
	format!("/games?{query}")
}

#[cfg(debug_assertions)]
pub fn debug_profile_board_request_check() {
	assert_eq!(
		board_games_path(&[Id(2), Id(3)]),
		"/games?game_ids=2&game_ids=3"
	);
	assert_eq!(board_games_path(&[Id(2)]), "/games?game_ids=2");
}

#[cfg(test)]
mod tests {
	use super::*;
	use client_core::{Command, Event, auth::SessionSecret};
	use serde_json::{Value, json};
	use std::{sync::Arc, time::Duration};
	use tokio::{
		io::{AsyncReadExt, AsyncWriteExt},
		net::TcpListener,
	};

	const GET: &str = "GET /users/1/profile?with_mutual_guilds=false&with_mutual_friends=false&with_mutual_friends_count=false";
	const PATCH: &str = "PATCH /users/@me";
	const USER: &str =
		r#"{"id":"1","username":"synthetic","global_name":null,"avatar":null,"discriminator":"0"}"#;
	const PROFILE: &str = r#"{"user":{"id":"1","username":"synthetic","global_name":null,"avatar":null,"discriminator":"0"},"user_profile":{"bio":"hello","pronouns":"","accent_color":null},"mutual_guilds":null,"mutual_friends":null}"#;

	async fn respond(
		listener: &TcpListener,
		route: &str,
		body: Option<Value>,
		status: u16,
		response: &str,
	) {
		let (mut socket, _) = listener.accept().await.unwrap();
		let mut bytes = Vec::new();
		loop {
			let mut chunk = [0; 1024];
			let count = socket.read(&mut chunk).await.unwrap();
			assert!(count > 0);
			bytes.extend_from_slice(&chunk[..count]);
			assert!(bytes.len() <= 8192);
			if let Some(end) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
				let headers = std::str::from_utf8(&bytes[..end]).unwrap();
				let length = headers
					.lines()
					.find_map(|line| {
						line.to_ascii_lowercase()
							.strip_prefix("content-length: ")
							.and_then(|length| length.parse::<usize>().ok())
					})
					.unwrap_or_default();
				if bytes.len() < end + 4 + length {
					continue;
				}
				assert!(headers.starts_with(&format!("{route} HTTP/1.1\r\n")));
				assert_eq!(
					if length == 0 {
						None
					} else {
						Some(
							serde_json::from_slice::<Value>(&bytes[end + 4..end + 4 + length])
								.unwrap(),
						)
					},
					body
				);
				break;
			}
		}
		socket.write_all(format!("HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nRetry-After: 0.001\r\nConnection: close\r\n\r\n{response}", response.len()).as_bytes()).await.unwrap();
	}

	#[tokio::test]
	async fn profile_edits_send_only_changes_confirm_readback_and_do_not_retry() {
		tokio::time::timeout(Duration::from_secs(10), async {
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_PROFILE_EDIT_TOKEN".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{}", listener.local_addr().unwrap());
			let edit = ProfileEdit {
				global_name: Some(None),
				bio: Some("hello".into()),
				pronouns: Some(String::new()),
				accent_color: Some(None),
				avatar: None,
			};
			let server = async {
				respond(
					&listener,
					PATCH,
					Some(
						json!({"global_name":null,"bio":"hello","pronouns":"","accent_color":null}),
					),
					200,
					USER,
				)
				.await;
				respond(&listener, GET, None, 200, PROFILE).await;
			};
			let (event, ()) = tokio::join!(
				api.execute(Command::EditProfile {
					user: Id(1),
					request: 42,
					changes: Some(edit)
				}),
				server
			);
			let Event::ProfileEdited {
				user,
				request,
				result,
			} = event
			else {
				panic!("wrong event")
			};
			assert_eq!((user, request), (Id(1), 42));
			assert_eq!(result.unwrap().bio, "hello");
			let set = ProfileEdit {
				global_name: Some(Some("New name".into())),
				bio: Some(String::new()),
				pronouns: Some("they/them".into()),
				accent_color: Some(Some(0x123456)),
				avatar: None,
			};
			let server = async {
				respond(&listener, PATCH, Some(json!({"global_name":"New name","bio":"","pronouns":"they/them","accent_color":0x123456})), 200, USER).await;
				let saved = json!({"user":{"id":"1","username":"synthetic","global_name":"New name"},"user_profile":{"bio":"","pronouns":"they/them","accent_color":0x123456}}).to_string();
				respond(&listener, GET, None, 200, &saved).await;
			};
			let (result, ()) = tokio::join!(api.edit_profile(Id(1), Some(set)), server);
			assert_eq!(result.unwrap().user.name, "New name");

			let only_bio = ProfileEdit {
				bio: Some("hello".into()),
				..Default::default()
			};
			for changes in [None, Some(ProfileEdit::default()), Some(only_bio.clone())] {
				let server = async {
					if changes.as_ref().is_some_and(|edit| edit.bio.is_some()) {
						respond(&listener, PATCH, Some(json!({"bio":"hello"})), 200, USER).await;
					}
					respond(&listener, GET, None, 200, PROFILE).await;
				};
				let (result, ()) = tokio::join!(api.edit_profile(Id(1), changes.clone()), server);
				assert_eq!(result.unwrap().bio, "hello");
			}

			for (status, body, expected) in [
				(401, "{}", Failure::Expired),
				(403, "{}", Failure::Forbidden),
				(429, r#"{"retry_after":0.001}"#, Failure::RateLimited),
				(500, "{}", Failure::Ambiguous),
				(200, r#"{"id":"2","username":"other"}"#, Failure::Protocol),
			] {
				let mut api = DiscordApi::new(Arc::new(
					SessionSecret::from_owner_input("SYNTHETIC_PROFILE_EDIT_TOKEN".into()).unwrap(),
				))
				.unwrap();
				api.base = format!("http://{}", listener.local_addr().unwrap());
				let (result, ()) = tokio::join!(
					api.edit_profile(Id(1), Some(only_bio.clone())),
					respond(&listener, PATCH, Some(json!({"bio":"hello"})), status, body)
				);
				assert_eq!(result.err(), Some(expected));
			}
			let server = async {
				respond(&listener, PATCH, Some(json!({"bio":"hello"})), 200, USER).await;
				respond(
					&listener,
					GET,
					None,
					200,
					&PROFILE.replace("hello", "old value"),
				)
				.await;
			};
			let (result, ()) = tokio::join!(api.edit_profile(Id(1), Some(only_bio)), server);
			assert!(matches!(result, Err(Failure::ProtocolAt(_))));
			for body in [format!(r#"{{"user":{USER}}}"#), PROFILE.replace(r#""id":"1""#, r#""id":"2""#)] {
				let (result, ()) = tokio::join!(api.edit_profile(Id(1), None), respond(&listener, GET, None, 200, &body));
				assert!(matches!(result, Err(Failure::ProtocolAt(_))));
			}

			let too_long = ProfileEdit {
				bio: Some("x".repeat(191)),
				..Default::default()
			};
			assert_eq!(
				api.edit_profile(Id(1), Some(too_long)).await.err(),
				Some(Failure::Protocol)
			);
			assert_eq!(
				api.edit_profile(Id(0), None).await.err(),
				Some(Failure::Protocol)
			);
			assert!(
				tokio::time::timeout(Duration::from_millis(10), listener.accept())
					.await
					.is_err(),
				"invalid edits and retry attempts must not reach the transport"
			);
		})
		.await
		.unwrap();
	}

	#[tokio::test]
	async fn server_profile_edits_send_only_changed_routes_and_confirm_readback() {
		const SERVER_GET: &str = "GET /users/1/profile?with_mutual_guilds=false&with_mutual_friends=false&with_mutual_friends_count=false&guild_id=10";
		const MEMBER_PATCH: &str = "PATCH /guilds/10/members/@me";
		const PROFILE_PATCH: &str = "PATCH /guilds/10/profile/@me";
		tokio::time::timeout(Duration::from_secs(10), async {
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_SERVER_PROFILE_EDIT_TOKEN".into())
					.unwrap(),
			))
			.unwrap();
			api.base = format!("http://{}", listener.local_addr().unwrap());

			let edit = ServerProfileEdit {
				nick: Some(Some("Server Nick".into())),
				bio: Some("Server bio".into()),
				pronouns: Some("they/them".into()),
				avatar: Some(None),
			};
			let saved_body = json!({
				"user": {"id":"1","username":"synthetic","global_name":"Display","avatar":null,"discriminator":"0"},
				"user_profile": {"bio":"Global","pronouns":"","accent_color":null},
				"guild_member": {"roles":[],"nick":"Server Nick","avatar":null},
				"guild_member_profile": {"guild_id":"10","bio":"Server bio","pronouns":"they/them"},
				"mutual_guilds": null,
				"mutual_friends": null
			})
			.to_string();
			let server = async {
				respond(
					&listener,
					MEMBER_PATCH,
					Some(json!({"nick":"Server Nick","avatar":null})),
					200,
					&format!(r#"{{"user":{USER},"nick":"Server Nick","roles":[]}}"#),
				)
				.await;
				respond(
					&listener,
					PROFILE_PATCH,
					Some(json!({"bio":"Server bio","pronouns":"they/them"})),
					200,
					r#"{"guild_id":"10","bio":"Server bio","pronouns":"they/them"}"#,
				)
				.await;
				respond(&listener, SERVER_GET, None, 200, &saved_body).await;
			};
			let (event, ()) = tokio::join!(
				api.execute(Command::EditServerProfile {
					user: Id(1),
					guild: Id(10),
					request: 7,
					changes: Some(edit),
				}),
				server
			);
			let Event::ServerProfileEdited {
				user,
				guild,
				request,
				result,
			} = event
			else {
				panic!("wrong event");
			};
			assert_eq!((user, guild, request), (Id(1), Id(10), 7));
			let profile = result.unwrap();
			let guild_profile = profile.guild.as_ref().unwrap();
			assert_eq!(guild_profile.nick.as_deref(), Some("Server Nick"));
			assert_eq!(guild_profile.bio, "Server bio");
			assert_eq!(guild_profile.pronouns, "they/them");

			// Readback mismatch is flagged instead of silently succeeding.
			let only_nick = ServerProfileEdit {
				nick: Some(Some("Expected".into())),
				..Default::default()
			};
			let server = async {
				respond(
					&listener,
					MEMBER_PATCH,
					Some(json!({"nick":"Expected"})),
					200,
					&format!(r#"{{"user":{USER},"nick":"Expected","roles":[]}}"#),
				)
				.await;
				respond(&listener, SERVER_GET, None, 200, &saved_body).await;
			};
			let (result, ()) = tokio::join!(
				api.edit_server_profile(Id(1), Id(10), Some(only_nick)),
				server
			);
			assert!(matches!(result, Err(Failure::ProtocolAt(_))));

			// Acknowledged server avatar hash must match the readback profile.
			let new_avatar = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
			let old_avatar = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
			let avatar_edit = ServerProfileEdit {
				avatar: Some(Some("data:image/png;base64,iVBORw0KGgo=".into())),
				..Default::default()
			};
			let matching_body = json!({
				"user": {"id":"1","username":"synthetic","global_name":"Display","avatar":null,"discriminator":"0"},
				"user_profile": {"bio":"Global","pronouns":"","accent_color":null},
				"guild_member": {"roles":[],"nick":"Server Nick","avatar":new_avatar},
				"guild_member_profile": {"guild_id":"10","bio":"Server bio","pronouns":"they/them"},
				"mutual_guilds": null,
				"mutual_friends": null
			})
			.to_string();
			let stale_body = json!({
				"user": {"id":"1","username":"synthetic","global_name":"Display","avatar":null,"discriminator":"0"},
				"user_profile": {"bio":"Global","pronouns":"","accent_color":null},
				"guild_member": {"roles":[],"nick":"Server Nick","avatar":old_avatar},
				"guild_member_profile": {"guild_id":"10","bio":"Server bio","pronouns":"they/them"},
				"mutual_guilds": null,
				"mutual_friends": null
			})
			.to_string();
			let server = async {
				respond(
					&listener,
					MEMBER_PATCH,
					Some(json!({"avatar":"data:image/png;base64,iVBORw0KGgo="})),
					200,
					&format!(r#"{{"user":{USER},"avatar":"{new_avatar}","roles":[]}}"#),
				)
				.await;
				respond(&listener, SERVER_GET, None, 200, &matching_body).await;
				respond(
					&listener,
					MEMBER_PATCH,
					Some(json!({"avatar":"data:image/png;base64,iVBORw0KGgo="})),
					200,
					&format!(r#"{{"user":{USER},"avatar":"{new_avatar}","roles":[]}}"#),
				)
				.await;
				respond(&listener, SERVER_GET, None, 200, &stale_body).await;
			};
			let ((ok_res, err_res), ()) = tokio::join!(
				async {
					let first = api
						.edit_server_profile(Id(1), Id(10), Some(avatar_edit.clone()))
						.await;
					let second = api
						.edit_server_profile(Id(1), Id(10), Some(avatar_edit))
						.await;
					(first, second)
				},
				server
			);
			assert_eq!(
				ok_res.unwrap().guild.as_ref().and_then(|g| g.avatar.as_deref()),
				Some(new_avatar)
			);
			assert!(matches!(err_res, Err(Failure::ProtocolAt(_))));
		})
		.await
		.unwrap();
	}
}
