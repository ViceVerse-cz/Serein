use crate::{DiscordApi, Failure};
use client_core::server_admin::Event;
use discord_protocol::server_admin::{self as wire, MAX_WIRE};
use model::{
	Id,
	server_admin::{Action, Result as Outcome, VoiceChange},
};
use serde_json::json;
use wreq::Method;

impl DiscordApi {
	pub(super) async fn server_admin(&self, guild: Id, request: u64, action: &Action) -> Event {
		let result = self.server_admin_action(guild, action).await;
		Event {
			guild,
			request,
			result,
		}
	}
	pub(super) async fn admin_metadata(&self, guild: Id) -> Result<wire::GuildMetadata, Failure> {
		let bytes = self
			.request_limited(Method::GET, &format!("/guilds/{guild}"), None, MAX_WIRE)
			.await?;
		wire::guild_metadata(&bytes, guild).map_err(|_| Failure::Protocol)
	}
	async fn admin_emojis(&self, guild: Id) -> Result<Outcome, Failure> {
		let bytes = self
			.request_limited(
				Method::GET,
				&format!("/guilds/{guild}/emojis"),
				None,
				MAX_WIRE,
			)
			.await?;
		wire::emojis(&bytes)
			.map(Outcome::Emojis)
			.map_err(|_| Failure::Protocol)
	}
	async fn admin_stickers(&self, guild: Id) -> Result<Outcome, Failure> {
		let bytes = self
			.request_limited(
				Method::GET,
				&format!("/guilds/{guild}/stickers"),
				None,
				MAX_WIRE,
			)
			.await?;
		wire::stickers(&bytes, guild)
			.map(Outcome::Stickers)
			.map_err(|_| Failure::Protocol)
	}
	async fn admin_member(
		&self,
		guild: Id,
		user: Id,
	) -> Result<model::server_admin::Member, Failure> {
		let bytes = self
			.request_limited(
				Method::GET,
				&format!("/guilds/{guild}/members/{user}"),
				None,
				64 * 1024,
			)
			.await?;
		wire::member(&bytes, user).map_err(|_| Failure::Protocol)
	}
	async fn server_admin_action(&self, guild: Id, action: &Action) -> Result<Outcome, Failure> {
		if guild.0 == 0 || !action.valid() {
			return Err(Failure::Protocol);
		}
		match action {
			Action::Voice { user, change, .. } => {
				let body = match change {
					VoiceChange::Move(channel) => {
						json!({"channel_id":channel.map(|id| id.to_string())})
					}
					VoiceChange::Mute(muted) => json!({"mute":muted}),
				};
				let bytes = self
					.request_limited(
						Method::PATCH,
						&format!("/guilds/{guild}/members/{user}"),
						Some(body),
						64 * 1024,
					)
					.await
					.map_err(write_failure)?;
				let member: serde_json::Value =
					serde_json::from_slice(&bytes).map_err(|_| Failure::Ambiguous)?;
				if member["user"]["id"]
					.as_str()
					.and_then(|id| id.parse::<u64>().ok())
					!= Some(user.0)
					|| matches!(change, VoiceChange::Mute(muted) if member["mute"].as_bool() != Some(*muted))
				{
					return Err(Failure::Ambiguous);
				}
				Ok(Outcome::VoiceUpdated(*user))
			}
			Action::AuditLog(query) => self
				.server_audit_log(guild, query)
				.await
				.map(Outcome::AuditLog),
			Action::Integrations(model::server_integrations::Action::CopyWebhookUrl {
				webhook,
				channel,
				..
			}) => self
				.copy_webhook_url(guild, *webhook, *channel)
				.await
				.map(Outcome::WebhookUrl),
			Action::Integrations(action) => self
				.server_integration_action(guild, action)
				.await
				.map(Outcome::Integrations),
			Action::Invites(action) => self
				.server_invite_action(guild, action)
				.await
				.map(Outcome::Invites),
			Action::Roles(action) => self
				.server_role_action(guild, action)
				.await
				.map(Outcome::Roles),
			Action::Tools(action) => self
				.server_tool_action(guild, action)
				.await
				.map(Outcome::Tools),
			Action::LoadEmojis => self.admin_emojis(guild).await,
			Action::CreateEmoji { name, image } => {
				if !wire::valid_emoji_data_uri(image) {
					return Err(Failure::Protocol);
				}
				let bytes = self
					.request_limited(
						Method::POST,
						&format!("/guilds/{guild}/emojis"),
						Some(json!({"name":name,"image":image})),
						64 * 1024,
					)
					.await
					.map_err(write_failure)?;
				let created = wire::emoji(&bytes).map_err(|_| Failure::Ambiguous)?;
				if created.emoji.name != *name {
					return Err(Failure::Ambiguous);
				}
				self.admin_emojis(guild).await.map_err(reconcile_failure)
			}
			Action::RenameEmoji { id, name } => {
				let bytes = self
					.request_limited(
						Method::PATCH,
						&format!("/guilds/{guild}/emojis/{id}"),
						Some(json!({"name":name})),
						64 * 1024,
					)
					.await
					.map_err(write_failure)?;
				let renamed = wire::emoji(&bytes).map_err(|_| Failure::Ambiguous)?;
				if renamed.emoji.id != *id || renamed.emoji.name != *name {
					return Err(Failure::Ambiguous);
				}
				self.admin_emojis(guild).await.map_err(reconcile_failure)
			}
			Action::DeleteEmoji { id } => {
				let bytes = self
					.request_limited(
						Method::DELETE,
						&format!("/guilds/{guild}/emojis/{id}"),
						None,
						4096,
					)
					.await
					.map_err(write_failure)?;
				if !bytes.is_empty() {
					return Err(Failure::Ambiguous);
				}
				self.admin_emojis(guild).await.map_err(reconcile_failure)
			}
			Action::LoadStickers => self.admin_stickers(guild).await,
			Action::CreateSticker {
				name,
				description,
				tags,
				filename,
				content_type,
				file,
			} => {
				if !wire::valid_sticker_file(filename, content_type, file) {
					return Err(Failure::Protocol);
				}
				let (content_type_header, body) =
					sticker_multipart(name, description, tags, filename, content_type, file)?;
				let bytes = self
					.request_multipart_limited(
						&format!("/guilds/{guild}/stickers"),
						content_type_header,
						body,
						64 * 1024,
					)
					.await
					.map_err(write_failure)?;
				let created = wire::sticker(&bytes, guild).map_err(|_| Failure::Ambiguous)?;
				if created.sticker.name != *name
					|| created.sticker.description != *description
					|| created.sticker.tags != *tags
				{
					return Err(Failure::Ambiguous);
				}
				self.admin_stickers(guild).await.map_err(reconcile_failure)
			}
			Action::EditSticker {
				id,
				name,
				description,
				tags,
			} => {
				let bytes = self
					.request_limited(
						Method::PATCH,
						&format!("/guilds/{guild}/stickers/{id}"),
						Some(json!({"name":name,"description":description,"tags":tags})),
						64 * 1024,
					)
					.await
					.map_err(write_failure)?;
				let edited = wire::sticker(&bytes, guild).map_err(|_| Failure::Ambiguous)?;
				if edited.sticker.id != *id
					|| edited.sticker.name != *name
					|| edited.sticker.description != *description
					|| edited.sticker.tags != *tags
				{
					return Err(Failure::Ambiguous);
				}
				self.admin_stickers(guild).await.map_err(reconcile_failure)
			}
			Action::DeleteSticker { id } => {
				let bytes = self
					.request_limited(
						Method::DELETE,
						&format!("/guilds/{guild}/stickers/{id}"),
						None,
						4096,
					)
					.await
					.map_err(write_failure)?;
				if !bytes.is_empty() {
					return Err(Failure::Ambiguous);
				}
				self.admin_stickers(guild).await.map_err(reconcile_failure)
			}
			Action::LoadMembers(query) => {
				let now = std::time::SystemTime::now()
					.duration_since(std::time::UNIX_EPOCH)
					.map_or(0, |value| value.as_millis().min(i64::MAX as u128) as i64);
				let body = wire::query(query, now).map_err(|_| Failure::Protocol)?;
				// This POST is an on-demand search, not a write and not the bot-only GET member route.
				let bytes = self
					.request_limited(
						Method::POST,
						&format!("/guilds/{guild}/members-search"),
						Some(body),
						MAX_WIRE,
					)
					.await?;
				let metadata = self.admin_metadata(guild).await?;
				wire::members(&bytes, guild, metadata)
					.map(Outcome::Members)
					.map_err(|_| {
						Failure::ProtocolAt(
							"Member search is unavailable or still indexing; reload later",
						)
					})
			}
			Action::SetRole {
				user,
				role,
				assigned,
			} => {
				let bytes = self
					.request_limited(
						if *assigned {
							Method::PUT
						} else {
							Method::DELETE
						},
						&format!("/guilds/{guild}/members/{user}/roles/{role}"),
						None,
						4096,
					)
					.await
					.map_err(write_failure)?;
				if !bytes.is_empty() {
					return Err(Failure::Ambiguous);
				}
				let member = self
					.admin_member(guild, *user)
					.await
					.map_err(reconcile_failure)?;
				if member.roles.contains(role) != *assigned {
					return Err(Failure::Ambiguous);
				}
				Ok(Outcome::Member(member))
			}
			Action::SetNickname { user, nick } => {
				let bytes = self
					.request_limited(
						Method::PATCH,
						&format!("/guilds/{guild}/members/{user}"),
						Some(json!({"nick":if nick.is_empty() { None } else { Some(nick) }})),
						64 * 1024,
					)
					.await
					.map_err(write_failure)?;
				let member = wire::member(&bytes, *user).map_err(|_| Failure::Ambiguous)?;
				if member.nick.as_deref().unwrap_or("") != nick {
					return Err(Failure::Ambiguous);
				}
				Ok(Outcome::Member(member))
			}
			Action::Kick { user } => {
				let bytes = self
					.request_limited(
						Method::DELETE,
						&format!("/guilds/{guild}/members/{user}"),
						None,
						4096,
					)
					.await
					.map_err(write_failure)?;
				if !bytes.is_empty() {
					return Err(Failure::Ambiguous);
				}
				Ok(Outcome::Kicked(*user))
			}
			Action::Ban {
				user,
				delete_seconds,
			} => {
				let bytes = self
					.request_limited(
						Method::PUT,
						&format!("/guilds/{guild}/bans/{user}"),
						Some(json!({"delete_message_seconds":delete_seconds})),
						4096,
					)
					.await
					.map_err(write_failure)?;
				if !bytes.is_empty() {
					return Err(Failure::Ambiguous);
				}
				Ok(Outcome::Kicked(*user))
			}
			Action::BanMany {
				users,
				delete_seconds,
			} => {
				let bytes = self
					.request_limited(
						Method::POST,
						&format!("/guilds/{guild}/bulk-ban"),
						Some(json!({"user_ids":users,"delete_message_seconds":delete_seconds})),
						64 * 1024,
					)
					.await
					.map_err(write_failure)?;
				let (users, failed) =
					wire::banned(&bytes, users).map_err(|_| Failure::Ambiguous)?;
				Ok(Outcome::Banned { users, failed })
			}
			Action::Timeout { user, seconds } => {
				// The duration starts when the request is admitted, after any shared cooldown.
				let seconds = *seconds;
				#[cfg(test)]
				let clock = self
					.timeout_clock
					.lock()
					.map_err(|_| Failure::Protocol)?
					.clone();
				let mut prepare = move || {
					#[cfg(test)]
					let now = clock
						.as_ref()
						.map(|clock| clock())
						.unwrap_or_else(crate::sample_unix_millis);
					#[cfg(not(test))]
					let now = crate::sample_unix_millis();
					wire::timeout(seconds, now).map_err(|_| Failure::Protocol)
				};
				let bytes = self
					.request_prepared(
						Method::PATCH,
						&format!("/guilds/{guild}/members/{user}"),
						&mut prepare,
						64 * 1024,
					)
					.await
					.map_err(write_failure)?;
				let member = wire::member(&bytes, *user).map_err(|_| Failure::Ambiguous)?;
				if member.timeout_until.is_some() != seconds.is_some() {
					return Err(Failure::Ambiguous);
				}
				Ok(Outcome::Member(member))
			}
			Action::Prune { days, execute } => {
				let (method, path, body) = if *execute {
					(
						Method::POST,
						format!("/guilds/{guild}/prune"),
						Some(json!({"days":days,"compute_prune_count":false})),
					)
				} else {
					(
						Method::GET,
						format!("/guilds/{guild}/prune?days={days}"),
						None,
					)
				};
				let bytes = self
					.request_limited(method, &path, body, 4096)
					.await
					.map_err(|failure| {
						if *execute {
							write_failure(failure)
						} else {
							failure
						}
					})?;
				let count = wire::pruned(&bytes).map_err(|_| {
					if *execute {
						Failure::Ambiguous
					} else {
						Failure::Protocol
					}
				})?;
				if !execute && count.is_none() {
					return Err(Failure::Protocol);
				}
				Ok(Outcome::Pruned(count))
			}
			Action::ShowMembers { enabled } => {
				let (_, mut features) = self
					.admin_metadata(guild)
					.await?
					.checked_roles()
					.map_err(|_| Failure::Protocol)?;
				if features.iter().any(|value| value == "COMMUNITY") {
					return Err(Failure::Forbidden);
				}
				features.retain(|value| value != model::server_admin::MEMBER_CHANNEL_FEATURE);
				if *enabled {
					features.push(model::server_admin::MEMBER_CHANNEL_FEATURE.into());
				}
				let bytes = self
					.request_limited(
						Method::PATCH,
						&format!("/guilds/{guild}"),
						Some(json!({"features":features})),
						MAX_WIRE,
					)
					.await
					.map_err(write_failure)?;
				let (_, saved) = wire::guild_metadata(&bytes, guild)
					.and_then(wire::GuildMetadata::checked_roles)
					.map_err(|_| Failure::Ambiguous)?;
				if saved
					.iter()
					.any(|value| value == model::server_admin::MEMBER_CHANNEL_FEATURE)
					!= *enabled
				{
					return Err(Failure::Ambiguous);
				}
				Ok(Outcome::ChannelList(*enabled))
			}
		}
	}
}
fn sticker_multipart(
	name: &str,
	description: &str,
	tags: &str,
	filename: &str,
	file_content_type: &str,
	file: &[u8],
) -> Result<(String, Vec<u8>), Failure> {
	let mut suffix = 0u32;
	let boundary = loop {
		let candidate = format!("----------------serein-sticker-{suffix:x}");
		if !file
			.windows(candidate.len())
			.any(|window| window == candidate.as_bytes())
			&& [name, description, tags]
				.into_iter()
				.all(|value| !value.contains(&candidate))
		{
			break candidate;
		}
		suffix = suffix.checked_add(1).ok_or(Failure::Protocol)?;
	};
	let mut body = Vec::with_capacity(file.len().saturating_add(2048));
	for (field, value) in [("name", name), ("description", description), ("tags", tags)] {
		body.extend_from_slice(
			format!(
				"--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"\r\n\r\n{value}\r\n"
			)
			.as_bytes(),
		);
	}
	body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: {file_content_type}\r\n\r\n").as_bytes());
	body.extend_from_slice(file);
	body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
	if body.len() > model::server_admin::MAX_STICKER_FILE_BYTES + 4096 {
		return Err(Failure::Capacity);
	}
	Ok((format!("multipart/form-data; boundary={boundary}"), body))
}
fn write_failure(failure: Failure) -> Failure {
	if failure == Failure::Capacity {
		Failure::Ambiguous
	} else {
		failure
	}
}
fn reconcile_failure(failure: Failure) -> Failure {
	if failure.ends_session() {
		failure
	} else {
		Failure::Ambiguous
	}
}

#[cfg(test)]
mod sticker_tests {
	use super::*;

	#[tokio::test]
	async fn voice_moderation_http_sends_only_requested_member_change() {
		use crate::SessionSecret;
		use std::{sync::Arc, time::Duration};
		use tokio::{
			io::{AsyncReadExt, AsyncWriteExt},
			net::TcpListener,
		};
		tokio::time::timeout(Duration::from_secs(10), async {
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_VOICE_MODERATOR".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{}", listener.local_addr().unwrap());
			let server = tokio::spawn(async move {
				for (expected, reply) in [
					(json!({"mute":true}), json!({"user":{"id":"7"},"mute":true})),
					(json!({"channel_id":"4"}), json!({"user":{"id":"7"}})),
					(json!({"channel_id":null}), json!({"user":{"id":"7"}})),
					(
						json!({"mute":false}),
						json!({"user":{"id":"8"},"mute":false}),
					),
				] {
					let (mut stream, _) = listener.accept().await.unwrap();
					let mut bytes = Vec::new();
					let end = loop {
						let mut chunk = [0; 4096];
						let n = stream.read(&mut chunk).await.unwrap();
						assert!(n > 0);
						bytes.extend_from_slice(&chunk[..n]);
						assert!(bytes.len() <= 16_384);
						if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
							break end + 4;
						}
					};
					let headers = std::str::from_utf8(&bytes[..end]).unwrap();
					assert!(headers.starts_with("PATCH /guilds/2/members/7 HTTP/1.1\r\n"));
					let length = headers
						.lines()
						.find_map(|line| {
							let (name, value) = line.split_once(':')?;
							name.eq_ignore_ascii_case("content-length")
								.then(|| value.trim().parse::<usize>().unwrap())
						})
						.unwrap();
					assert!(length < 128);
					while bytes.len() < end + length {
						let mut chunk = [0; 128];
						let n = stream.read(&mut chunk).await.unwrap();
						assert!(n > 0);
						bytes.extend_from_slice(&chunk[..n]);
					}
					assert_eq!(
						serde_json::from_slice::<serde_json::Value>(&bytes[end..end + length])
							.unwrap(),
						expected
					);
					let body = reply.to_string();
					stream
						.write_all(
							format!(
								"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
								body.len()
							)
							.as_bytes(),
						)
						.await
						.unwrap();
				}
			});
			for change in [
				VoiceChange::Mute(true),
				VoiceChange::Move(Some(Id(4))),
				VoiceChange::Move(None),
			] {
				assert!(matches!(
					api.server_admin_action(
						Id(2),
						&Action::Voice {
							user: Id(7),
							channel: Id(3),
							change
						}
					)
					.await,
					Ok(Outcome::VoiceUpdated(Id(7)))
				));
			}
			assert!(matches!(
				api.server_admin_action(
					Id(2),
					&Action::Voice {
						user: Id(7),
						channel: Id(3),
						change: VoiceChange::Mute(false)
					}
				)
				.await,
				Err(Failure::Ambiguous)
			));
			server.await.unwrap();
		})
		.await
		.unwrap();
	}

	#[tokio::test]
	async fn timeout_expiry_is_measured_after_the_shared_cooldown() {
		use crate::SessionSecret;
		use std::{sync::Arc, time::Duration};
		use tokio::{
			io::{AsyncReadExt, AsyncWriteExt},
			net::TcpListener,
			time::Instant,
		};
		// Paused time stays put until this test advances it. A one-millisecond step lets the
		// request reach the cooldown without opening it, so a sample taken before the wait
		// still sees `before`. The hour step is the admission gate.
		tokio::time::pause();
		let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let mut api = DiscordApi::new(Arc::new(
			SessionSecret::from_owner_input("SYNTHETIC_TIMEOUT_CLOCK".into()).unwrap(),
		))
		.unwrap();
		api.base = format!("http://{}", listener.local_addr().unwrap());
		let before = 1_700_000_000_000;
		let after = before + 120_000;
		let admitted = Instant::now() + Duration::from_secs(3600);
		*api.cooldown.lock().await = admitted;
		*api.timeout_clock.lock().unwrap() = Some(Arc::new(move || {
			if Instant::now() >= admitted {
				after
			} else {
				before
			}
		}));
		let server = tokio::spawn(async move {
			let (mut stream, _) = listener.accept().await.unwrap();
			let mut bytes = Vec::new();
			let end = loop {
				let mut chunk = [0; 4096];
				let n = stream.read(&mut chunk).await.unwrap();
				assert!(n > 0);
				bytes.extend_from_slice(&chunk[..n]);
				assert!(bytes.len() <= 16_384);
				if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
					break end + 4;
				}
			};
			let headers = std::str::from_utf8(&bytes[..end]).unwrap();
			assert!(headers.starts_with("PATCH /guilds/2/members/7 HTTP/1.1\r\n"));
			let length = headers
				.lines()
				.find_map(|line| {
					let (name, value) = line.split_once(':')?;
					name.eq_ignore_ascii_case("content-length")
						.then(|| value.trim().parse::<usize>().unwrap())
				})
				.unwrap();
			while bytes.len() < end + length {
				let mut chunk = [0; 256];
				let n = stream.read(&mut chunk).await.unwrap();
				assert!(n > 0);
				bytes.extend_from_slice(&chunk[..n]);
			}
			assert_eq!(
				serde_json::from_slice::<serde_json::Value>(&bytes[end..end + length]).unwrap(),
				wire::timeout(Some(60), after).unwrap()
			);
			let body = r#"{"user":{"id":"7","username":"Member"},"roles":[],"communication_disabled_until":"2023-11-14T22:14:20Z"}"#;
			stream
				.write_all(
					format!(
						"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
						body.len()
					)
					.as_bytes(),
				)
				.await
				.unwrap();
		});
		let action = tokio::spawn(async move {
			api.server_admin_action(
				Id(2),
				&Action::Timeout {
					user: Id(7),
					seconds: Some(60),
				},
			)
			.await
		});
		tokio::time::advance(Duration::from_millis(1)).await;
		tokio::time::advance(Duration::from_secs(3600)).await;
		// Real socket I/O follows. Paused time would auto-advance into the client's
		// request timeout whenever the runtime idles on the loopback socket.
		tokio::time::resume();
		assert!(matches!(action.await.unwrap(), Ok(Outcome::Member(_))));
		server.await.unwrap();
	}

	#[test]
	fn sticker_multipart_keeps_fields_file_and_collision_free_boundary() {
		let file = b"----------------serein-sticker-0 image";
		let (content_type, body) = sticker_multipart(
			"Wave",
			"A friendly wave",
			"wave",
			"wave.png",
			"image/png",
			file,
		)
		.unwrap();
		assert!(content_type.ends_with("serein-sticker-1"));
		let body = String::from_utf8_lossy(&body);
		for expected in [
			"name=\"name\"\r\n\r\nWave",
			"name=\"description\"\r\n\r\nA friendly wave",
			"name=\"tags\"\r\n\r\nwave",
			"name=\"file\"; filename=\"wave.png\"",
			"Content-Type: image/png",
		] {
			assert!(body.contains(expected));
		}
		assert!(body.ends_with("--\r\n"));
	}
}
