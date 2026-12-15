//! Soundboard REST routes and the bounded CDN byte fetch for heard sounds.
use crate::{DiscordApi, Failure};
use discord_protocol::soundboard as wire;
use model::{Id, MAX_SOUND_BYTES, SoundboardSound};
use wreq::Method;

/// A full 512-entry catalog with names and emoji stays well under this.
const MAX_CATALOG_BYTES: usize = 512 * 1024;
const MAX_SEND_RESPONSE: usize = 4 * 1024;

impl DiscordApi {
	pub async fn guild_soundboard_sounds(
		&self,
		guild: Id,
	) -> Result<Vec<SoundboardSound>, Failure> {
		if guild.0 == 0 {
			return Err(Failure::Protocol);
		}
		let bytes = self
			.request_limited(
				Method::GET,
				&format!("/guilds/{guild}/soundboard-sounds"),
				None,
				MAX_CATALOG_BYTES,
			)
			.await?;
		wire::guild_sounds(&bytes, guild).map_err(|_| Failure::Protocol)
	}

	pub async fn default_soundboard_sounds(&self) -> Result<Vec<SoundboardSound>, Failure> {
		let bytes = self
			.request_limited(
				Method::GET,
				"/soundboard-default-sounds",
				None,
				MAX_CATALOG_BYTES,
			)
			.await?;
		wire::default_sounds(&bytes).map_err(|_| Failure::Protocol)
	}

	/// Sends one sound to the voice channel this account is connected to. Discord
	/// answers with the `VOICE_CHANNEL_EFFECT_SEND` dispatch every member hears.
	pub async fn send_soundboard_sound(
		&self,
		channel: Id,
		sound: Id,
		source_guild: Option<Id>,
	) -> Result<(), Failure> {
		if channel.0 == 0 || sound.0 == 0 || source_guild.is_some_and(|guild| guild.0 == 0) {
			return Err(Failure::Protocol);
		}
		let mut body = serde_json::json!({ "sound_id": sound.to_string() });
		if let Some(guild) = source_guild {
			body["source_guild_id"] = guild.to_string().into();
		}
		self.request_limited(
			Method::POST,
			&format!("/channels/{channel}/send-soundboard-sound"),
			Some(body),
			MAX_SEND_RESPONSE,
		)
		.await?;
		Ok(())
	}

	/// Fetches one sound file from Discord's CDN. The host and path are built here
	/// from the numeric id alone (never from received text), redirects are refused
	/// by the client policy, no credential is sent, and the body is capped at
	/// Discord's documented maximum file size while streaming.
	pub async fn soundboard_sound_bytes(&self, sound: Id) -> Result<Vec<u8>, Failure> {
		if sound.0 == 0 {
			return Err(Failure::Protocol);
		}
		let client = self.proxy.lock().await.client().await?;
		#[cfg(not(test))]
		let origin = "https://cdn.discordapp.com";
		#[cfg(test)]
		let origin = self.cdn_base.as_str();
		let response = client
			.get(format!("{origin}/soundboard-sounds/{sound}"))
			.send()
			.await
			.map_err(|_| Failure::Network)?;
		if !response.status().is_success() {
			return Err(Failure::Protocol);
		}
		if response
			.content_length()
			.is_some_and(|length| length > MAX_SOUND_BYTES as u64)
		{
			return Err(Failure::Protocol);
		}
		let mut bytes = Vec::new();
		let mut body = std::pin::pin!(response.bytes_stream());
		while let Some(chunk) = futures_util::StreamExt::next(&mut body).await {
			let chunk = chunk.map_err(|_| Failure::Network)?;
			if bytes.len() + chunk.len() > MAX_SOUND_BYTES {
				return Err(Failure::Protocol);
			}
			bytes.extend_from_slice(&chunk);
		}
		Ok(bytes)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::SessionSecret;
	use std::sync::Arc;
	use tokio::{
		io::{AsyncReadExt, AsyncWriteExt},
		net::TcpListener,
		time::{Duration, timeout},
	};

	#[tokio::test]
	async fn catalog_and_send_routes_parse_bounded_replies() {
		timeout(Duration::from_secs(10), async {
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_SOUNDBOARD".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{}", listener.local_addr().unwrap());
			// (expected request line, expected JSON body, response body)
			let script: [(&str, Option<serde_json::Value>, &str); 4] = [
				(
					"GET /guilds/10/soundboard-sounds HTTP/1.1",
					None,
					r#"{"items":[{"name":"Yay","sound_id":"5","volume":1,"emoji_id":null,"emoji_name":"🎉","guild_id":"10","available":true}]}"#,
				),
				(
					"GET /soundboard-default-sounds HTTP/1.1",
					None,
					r#"[{"name":"quack","sound_id":1,"volume":1.0,"emoji_id":null,"emoji_name":"🦆","available":true}]"#,
				),
				(
					"POST /channels/20/send-soundboard-sound HTTP/1.1",
					Some(serde_json::json!({"sound_id":"5"})),
					"",
				),
				(
					"POST /channels/20/send-soundboard-sound HTTP/1.1",
					Some(serde_json::json!({"sound_id":"6","source_guild_id":"99"})),
					"",
				),
			];
			let server = tokio::spawn(async move {
				for (line, body, response) in script {
					let (mut socket, _) = listener.accept().await.unwrap();
					let mut request = Vec::new();
					let header_end = loop {
						let mut chunk = [0; 4096];
						let count = socket.read(&mut chunk).await.unwrap();
						assert!(count > 0);
						request.extend_from_slice(&chunk[..count]);
						if let Some(end) = request.windows(4).position(|v| v == b"\r\n\r\n") {
							break end + 4;
						}
					};
					let headers = std::str::from_utf8(&request[..header_end]).unwrap();
					assert!(headers.starts_with(line), "{headers}");
					let length = headers
						.lines()
						.find_map(|line| {
							line.to_ascii_lowercase()
								.strip_prefix("content-length: ")
								.and_then(|value| value.parse::<usize>().ok())
						})
						.unwrap_or(0);
					while request.len() < header_end + length {
						let mut chunk = [0; 4096];
						let count = socket.read(&mut chunk).await.unwrap();
						assert!(count > 0);
						request.extend_from_slice(&chunk[..count]);
					}
					if let Some(expected) = body {
						let sent: serde_json::Value =
							serde_json::from_slice(&request[header_end..header_end + length])
								.unwrap();
						assert_eq!(sent, expected);
					}
					socket
						.write_all(
							format!(
								"HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
								response.len(),
								response
							)
							.as_bytes(),
						)
						.await
						.unwrap();
				}
			});
			let guild = api.guild_soundboard_sounds(Id(10)).await.unwrap();
			assert_eq!(guild.len(), 1);
			assert_eq!(guild[0].guild_id, Some(Id(10)));
			let defaults = api.default_soundboard_sounds().await.unwrap();
			assert_eq!(defaults[0].id, Id(1));
			api.send_soundboard_sound(Id(20), Id(5), None).await.unwrap();
			api.send_soundboard_sound(Id(20), Id(6), Some(Id(99)))
				.await
				.unwrap();
			server.await.unwrap();
		})
		.await
		.unwrap();
	}

	#[tokio::test]
	async fn cdn_fetch_bounds_status_length_and_chunked_body() {
		timeout(Duration::from_secs(15), async {
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_SOUNDBOARD_CDN".into()).unwrap(),
			))
			.unwrap();
			api.cdn_base = format!("http://{}", listener.local_addr().unwrap());
			let oversize = vec![b'x'; model::MAX_SOUND_BYTES + 1024];
			let mut chunked = format!(
				"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n{:x}\r\n",
				oversize.len()
			)
			.into_bytes();
			chunked.extend_from_slice(&oversize);
			chunked.extend_from_slice(b"\r\n0\r\n\r\n");
			let responses: Vec<Vec<u8>> = vec![
				b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
					.to_vec(),
				format!(
					"HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\ntiny",
					model::MAX_SOUND_BYTES + 1
				)
				.into_bytes(),
				chunked,
				b"HTTP/1.1 200 OK\r\ncontent-length: 4\r\nconnection: close\r\n\r\nfake".to_vec(),
			];
			let server = tokio::spawn(async move {
				for response in responses {
					let (mut socket, _) = listener.accept().await.unwrap();
					let mut request = Vec::new();
					loop {
						let mut chunk = [0; 4096];
						let count = socket.read(&mut chunk).await.unwrap();
						assert!(count > 0);
						request.extend_from_slice(&chunk[..count]);
						if request.windows(4).position(|v| v == b"\r\n\r\n").is_some() {
							break;
						}
					}
					let head = std::str::from_utf8(&request).unwrap();
					assert!(head.starts_with("GET /soundboard-sounds/"), "{head}");
					socket.write_all(&response).await.unwrap();
				}
			});
			assert!(
				api.soundboard_sound_bytes(Id(5)).await.is_err(),
				"non-2xx refused"
			);
			assert!(
				api.soundboard_sound_bytes(Id(5)).await.is_err(),
				"oversized content-length refused"
			);
			assert!(
				api.soundboard_sound_bytes(Id(5)).await.is_err(),
				"oversized chunked body refused"
			);
			assert_eq!(api.soundboard_sound_bytes(Id(5)).await.unwrap(), b"fake");
			server.await.unwrap();
		})
		.await
		.unwrap();
	}
}
