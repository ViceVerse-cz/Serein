//! Linked-account Spotify polling and opt-in playback control. The bearer stays in
//! zeroizing session memory, is redacted from Debug, and goes only to api.spotify.com;
//! it is never persisted or sent to Discord.
//! Discord's token route is unofficial (discord.py-self HTTPClient.get_connection_token).
//! Reading playback needs user-read-playback-state and controlling it
//! user-modify-playback-state; linked-token scope support is live-unverified.
use crate::{DiscordApi, Failure};
use discord_protocol::spotify::{
	Activity, ControllerState, FriendTrack, MAX_PLAYBACK_BYTES, decode_controller, decode_playback,
};
use model::Id;
use serde::Deserialize;
use std::fmt;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wreq::{
	Client, Method, StatusCode,
	header::{AUTHORIZATION, HeaderValue},
};
use zeroize::Zeroizing;

const MAX_CONNECTION_BYTES: usize = 64 * 1024;
const MAX_TOKEN_BYTES: usize = 16 * 1024;

pub struct Playback {
	client: Client,
	account: Option<(Id, String)>,
	token: Option<Zeroizing<String>>,
	token_until: Instant,
	retry_at: Option<Instant>,
}

impl fmt::Debug for Playback {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("Playback")
			.field("account_linked", &self.account.is_some())
			.field("token_present", &self.token.is_some())
			.field("cooldown", &self.retry_at.is_some())
			.finish_non_exhaustive()
	}
}

impl Playback {
	/// Invisible drops credentials without resetting the service's Retry-After deadline.
	pub fn clear_token(&mut self) {
		self.token = None;
	}

	/// The service cooldown deadline, if one is running. Retries are scheduled no
	/// earlier than this, so an attempt is spent on a real request, not a local block.
	pub fn cooldown_until(&self) -> Option<Instant> {
		self.retry_at.filter(|at| *at > Instant::now())
	}

	pub fn new() -> Result<Self, Failure> {
		Ok(Self {
			client: Client::builder()
				.https_only(true)
				.no_proxy()
				.redirect(wreq::redirect::Policy::none())
				.retry(wreq::retry::Policy::never())
				.timeout(Duration::from_secs(10))
				.connect_timeout(Duration::from_secs(5))
				.build()
				.map_err(|_| Failure::Network)?,
			account: None,
			token: None,
			token_until: Instant::now(),
			retry_at: Some(Instant::now()),
		})
	}

	/// Latest shared activity plus the account's own controller state, paused included.
	pub async fn poll_state(
		&mut self,
		api: &DiscordApi,
		user: Id,
		controls: bool,
	) -> Result<(Option<Activity>, Option<ControllerState>), Failure> {
		self.poll_inner(api, user, controls).await
	}

	async fn poll_inner(
		&mut self,
		api: &DiscordApi,
		user: Id,
		controls: bool,
	) -> Result<(Option<Activity>, Option<ControllerState>), Failure> {
		if api.stopped() || user.0 == 0 {
			self.token = None;
			return Err(Failure::Expired);
		}
		let bytes = Zeroizing::new(
			api.request_limited(
				Method::GET,
				"/users/@me/connections",
				None,
				MAX_CONNECTION_BYTES,
			)
			.await?,
		);
		let sharing = sharing_connection(&bytes)?;
		// Controls act on the signed-in account's own device, so the opt-in reads
		// playback through any linked account even when activity sharing is off;
		// the published activity below still requires sharing.
		let connection = match sharing.clone() {
			Some(connection) => Some(connection),
			None if controls => linked_spotify(&bytes)?,
			None => None,
		};
		let Some(connection) = connection else {
			self.token = None;
			self.account = None;
			return Ok((None, None));
		};
		self.adopt_account(user, &connection);
		if self.retry_at.is_some_and(|at| Instant::now() < at) {
			return Err(Failure::RateLimited);
		}
		if Instant::now() >= self.token_until {
			self.token = None;
		}
		if self.token.is_none() {
			let connection = self.account.as_ref().ok_or(Failure::Protocol)?.1.clone();
			self.fetch_token(api, &connection).await?;
		}
		let bearer = Zeroizing::new(format!(
			"Bearer {}",
			self.token.as_ref().ok_or(Failure::Protocol)?.as_str()
		));
		let mut authorization = HeaderValue::from_str(&bearer).map_err(|_| Failure::Protocol)?;
		authorization.set_sensitive(true);
		let response = self
			.client
			.get("https://api.spotify.com/v1/me/player")
			.header(AUTHORIZATION, authorization)
			.send()
			.await
			.map_err(|_| Failure::Network)?;
		match response.status() {
			StatusCode::NO_CONTENT => return Ok((None, None)),
			StatusCode::UNAUTHORIZED => {
				self.token = None;
				return Err(Failure::ProtocolAt(
					"Spotify access expired; retrying shortly",
				));
			}
			StatusCode::FORBIDDEN => {
				self.token = None;
				self.retry_at = Some(Instant::now() + Duration::from_secs(300));
				return Err(Failure::ProtocolAt(
					"Spotify playback access is unavailable for this connection",
				));
			}
			StatusCode::TOO_MANY_REQUESTS => {
				self.retry_at = Some(cooldown_deadline(
					response
						.headers()
						.get("retry-after")
						.and_then(|v| v.to_str().ok()),
				));
				return Err(Failure::RateLimited);
			}
			StatusCode::OK => {}
			_ => return Err(Failure::Network),
		}
		if response
			.content_length()
			.is_some_and(|n| n > MAX_PLAYBACK_BYTES as u64)
		{
			return Err(Failure::Capacity);
		}
		let mut bytes = Vec::new();
		let mut body = std::pin::pin!(response.bytes_stream());
		while let Some(chunk) = futures_util::StreamExt::next(&mut body)
			.await
			.transpose()
			.map_err(|_| Failure::Network)?
		{
			if bytes.len() + chunk.len() > MAX_PLAYBACK_BYTES {
				return Err(Failure::Capacity);
			}
			bytes.extend_from_slice(&chunk);
		}
		let now_ms = SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.map_err(|_| Failure::Protocol)?
			.as_millis();
		let now_ms = u64::try_from(now_ms).map_err(|_| Failure::Protocol)?;
		// Decode independently: a presence-only rejection (e.g. too many album
		// images) must not discard a usable controller state, and vice versa.
		let activity = decode_playback(&bytes, user, now_ms);
		let controller = decode_controller(&bytes);
		let published = |activity: Option<Activity>| {
			if sharing.is_some() { activity } else { None }
		};
		Ok(match (activity, controller) {
			(Ok(activity), Ok(controller)) => (published(activity), controller),
			(Ok(activity), Err(_)) => (published(activity), None),
			(Err(_), Ok(controller)) => (None, controller),
			(Err(_), Err(_)) => {
				return Err(Failure::ProtocolAt(
					"Spotify playback response is unsupported",
				));
			}
		})
	}

	fn adopt_account(&mut self, user: Id, connection: &str) {
		if self
			.account
			.as_ref()
			.is_none_or(|(owner, id)| *owner != user || id != connection)
		{
			self.token = None;
			self.account = Some((user, connection.to_owned()));
		}
	}

	async fn fetch_token(&mut self, api: &DiscordApi, connection: &str) -> Result<(), Failure> {
		let bytes = Zeroizing::new(
			api.request_limited(
				Method::GET,
				&format!("/users/@me/connections/spotify/{connection}/access-token"),
				None,
				MAX_TOKEN_BYTES,
			)
			.await?,
		);
		#[derive(Deserialize)]
		struct Token<'a> {
			access_token: &'a str,
		}
		let token: Token<'_> = serde_json::from_slice(&bytes).map_err(|_| Failure::Protocol)?;
		if token.access_token.is_empty()
			|| token.access_token.len() > 8192
			|| !token.access_token.bytes().all(|b| b.is_ascii_graphic())
		{
			return Err(Failure::Protocol);
		}
		self.token = Some(Zeroizing::new(token.access_token.to_owned()));
		self.token_until = Instant::now() + Duration::from_secs(50 * 60);
		Ok(())
	}

	/// The linked account playback control acts on, sharing preference aside: control
	/// serves the signed-in account's own device, not its published presence.
	async fn linked_connection(
		&mut self,
		api: &DiscordApi,
		user: Id,
	) -> Result<Option<String>, Failure> {
		let bytes = Zeroizing::new(
			api.request_limited(
				Method::GET,
				"/users/@me/connections",
				None,
				MAX_CONNECTION_BYTES,
			)
			.await?,
		);
		let connection = linked_spotify(&bytes)?;
		if let Some(connection) = &connection {
			self.adopt_account(user, connection);
		}
		Ok(connection)
	}

	/// Start `track_id` on the account's active device at the offset implied by
	/// the announcement's `started_at`, calculated at dispatch time.
	pub async fn play_track(
		&mut self,
		api: &DiscordApi,
		user: Id,
		track_id: &str,
		started_at: Option<u64>,
	) -> Result<(), ControlError> {
		let uri = track_uri(track_id).ok_or(ControlError::Protocol)?;
		let authorization = self.prepare(api, user).await?;
		// The offset is calculated here, at dispatch, from the announcement's
		// start time: Discord admission/token lookups above may have taken
		// seconds, and a position computed at announcement time would start late.
		let position_ms = started_at.map_or(0, |start| now_ms().saturating_sub(start));
		let body = serde_json::json!({ "uris": [uri], "position_ms": position_ms });
		self.dispatch(Method::PUT, "play", Some(body), authorization)
			.await
	}

	pub async fn pause(&mut self, api: &DiscordApi, user: Id) -> Result<(), ControlError> {
		self.control(api, user, Method::PUT, "pause", None).await
	}

	pub async fn next(&mut self, api: &DiscordApi, user: Id) -> Result<(), ControlError> {
		self.control(api, user, Method::POST, "next", None).await
	}

	pub async fn previous(&mut self, api: &DiscordApi, user: Id) -> Result<(), ControlError> {
		self.control(api, user, Method::POST, "previous", None)
			.await
	}

	/// Resume the account's current playback on its active device.
	pub async fn resume(&mut self, api: &DiscordApi, user: Id) -> Result<(), ControlError> {
		self.control(api, user, Method::PUT, "play", Some(serde_json::json!({})))
			.await
	}

	async fn control(
		&mut self,
		api: &DiscordApi,
		user: Id,
		method: Method,
		action: &str,
		body: Option<serde_json::Value>,
	) -> Result<(), ControlError> {
		let authorization = self.prepare(api, user).await?;
		self.dispatch(method, action, body, authorization).await
	}

	/// Everything before dispatch: session/cooldown guards, the linked-connection
	/// and bearer lookups. Split from `dispatch` so `play_track` can compute its
	/// playback offset after these potentially slow lookups, at send time.
	async fn prepare(&mut self, api: &DiscordApi, user: Id) -> Result<HeaderValue, ControlError> {
		if api.stopped() || user.0 == 0 {
			self.token = None;
			return Err(ControlError::Expired);
		}
		if self.retry_at.is_some_and(|at| Instant::now() < at) {
			return Err(ControlError::RateLimited);
		}
		let Some(connection) = self
			.linked_connection(api, user)
			.await
			.map_err(control_error)?
		else {
			return Err(ControlError::Unavailable);
		};
		if Instant::now() >= self.token_until {
			self.token = None;
		}
		if self.token.is_none() {
			self.fetch_token(api, &connection)
				.await
				.map_err(control_error)?;
		}
		let bearer = Zeroizing::new(format!(
			"Bearer {}",
			self.token.as_ref().ok_or(ControlError::Protocol)?.as_str()
		));
		let mut authorization =
			HeaderValue::from_str(&bearer).map_err(|_| ControlError::Protocol)?;
		authorization.set_sensitive(true);
		Ok(authorization)
	}

	async fn dispatch(
		&mut self,
		method: Method,
		action: &str,
		body: Option<serde_json::Value>,
		authorization: HeaderValue,
	) -> Result<(), ControlError> {
		let url = format!("https://api.spotify.com/v1/me/player/{action}");
		let mut request = self
			.client
			.request(method, &url)
			.header(AUTHORIZATION, authorization);
		if let Some(body) = body {
			request = request
				.header(wreq::header::CONTENT_TYPE, "application/json")
				.body(serde_json::to_vec(&body).map_err(|_| ControlError::Protocol)?);
		}
		let response = request.send().await.map_err(|_| ControlError::Network)?;
		match response.status() {
			status if status.is_success() => Ok(()),
			StatusCode::UNAUTHORIZED => {
				self.token = None;
				Err(ControlError::Expired)
			}
			StatusCode::FORBIDDEN => Err(ControlError::PremiumRequired),
			StatusCode::TOO_MANY_REQUESTS => {
				self.retry_at = Some(cooldown_deadline(
					response
						.headers()
						.get("retry-after")
						.and_then(|v| v.to_str().ok()),
				));
				Err(ControlError::RateLimited)
			}
			StatusCode::NOT_FOUND => {
				let reason = error_reason(response).await;
				Err(if reason.as_deref() == Some("NO_ACTIVE_DEVICE") {
					ControlError::NoActiveDevice
				} else {
					ControlError::Protocol
				})
			}
			_ => Err(ControlError::Protocol),
		}
	}
}

/// Why a playback control request did not run, stated without any credential or
/// response-body text. The desktop task turns each kind into one fixed toast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlError {
	/// Spotify answered 403: Premium, or the linked token lacks playback scope.
	PremiumRequired,
	/// Spotify answered 404 naming no active device.
	NoActiveDevice,
	/// Spotify answered 401; the cached bearer was dropped.
	Expired,
	/// A Retry-After deadline (ours or Spotify's) has not passed yet.
	RateLimited,
	/// No linked Spotify account, or Discord refused the token route.
	Unavailable,
	/// Transport failure with no response.
	Network,
	/// Unexpected status, track identity or response shape.
	Protocol,
}

impl ControlError {
	/// Worth one delayed retry: the bearer refetches after a 401, and a cooldown or a
	/// dropped connection may clear. Premium, device and linking faults do not.
	pub fn retryable(self) -> bool {
		matches!(self, Self::RateLimited | Self::Network | Self::Expired)
	}
}

/// Retries scheduled after the first failed follow play before the follow gives up.
const MAX_FOLLOW_RETRIES: u32 = 2;

/// Delay before retrying a failed follow play, with linear backoff (5 s, 10 s, or
/// 15 s, 30 s when rate limited) and never earlier than `cooldown`, the remaining
/// service cooldown: a bare-429 default cooldown (60 s) outlasts both backoff
/// steps, and firing inside it would burn the attempt on a local rejection
/// without reaching Spotify. `attempts` counts retries already scheduled for
/// this follow; `None` means the error is not retryable or the cap is exhausted.
pub fn follow_retry_delay(
	error: ControlError,
	attempts: u32,
	cooldown: Duration,
) -> Option<Duration> {
	if !error.retryable() || attempts >= MAX_FOLLOW_RETRIES {
		return None;
	}
	let base = if error == ControlError::RateLimited {
		15
	} else {
		5
	};
	Some(Duration::from_secs(base * u64::from(attempts + 1)).max(cooldown))
}

/// Whether stopping a follow should pause the device: only while it still plays
/// the followed track, never content the user switched to themselves.
pub fn should_pause_owned(device_sync_id: Option<&str>, followed_sync_id: &str) -> bool {
	device_sync_id == Some(followed_sync_id)
}

fn control_error(failure: Failure) -> ControlError {
	match failure {
		Failure::RateLimited => ControlError::RateLimited,
		Failure::Expired => ControlError::Expired,
		Failure::Network => ControlError::Network,
		_ => ControlError::Unavailable,
	}
}

/// Spotify's Retry-After. Valid values are preserved as representable deadlines
/// (7200 s stays 7200 s); only absurd values clamp, at one year, so a deadline
/// always computes. Invalid or missing values yield `None`; callers fall back to
/// a finite default cooldown (`cooldown_delay`) instead of halting forever.
fn retry_after(value: Option<&str>) -> Option<Duration> {
	value
		.and_then(|value| value.parse::<u64>().ok())
		.map(|seconds| Duration::from_secs(seconds.min(31_536_000)))
}

/// Cooldown length for a 429 on either path: Spotify's Retry-After with a 15 s
/// floor, or a finite 60 s default when the header is missing or unparsable.
fn cooldown_delay(value: Option<&str>) -> Duration {
	retry_after(value)
		.map(|delay| delay.max(Duration::from_secs(15)))
		.unwrap_or(Duration::from_secs(60))
}

fn cooldown_deadline(value: Option<&str>) -> Instant {
	Instant::now()
		.checked_add(cooldown_delay(value))
		.unwrap_or_else(|| Instant::now() + Duration::from_secs(31_536_000))
}

fn now_ms() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0, |elapsed| {
			u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
		})
}

fn track_uri(track_id: &str) -> Option<String> {
	(track_id.len() == 22 && track_id.bytes().all(|b| b.is_ascii_alphanumeric()))
		.then(|| format!("spotify:track:{track_id}"))
}

/// The machine-readable reason in a bounded Spotify error body, when it parses.
async fn error_reason(response: wreq::Response) -> Option<String> {
	#[derive(Deserialize)]
	struct ErrorBody {
		error: Reason,
	}
	#[derive(Deserialize)]
	struct Reason {
		reason: Option<String>,
	}
	let mut bytes = Vec::new();
	let mut body = std::pin::pin!(response.bytes_stream());
	while let Some(chunk) = futures_util::StreamExt::next(&mut body)
		.await
		.transpose()
		.ok()?
	{
		if bytes.len() + chunk.len() > 8 * 1024 {
			return None;
		}
		bytes.extend_from_slice(&chunk);
	}
	serde_json::from_slice::<ErrorBody>(&bytes)
		.ok()?
		.error
		.reason
}

/// What a following state decided after a friend's activity changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListenAction {
	Play {
		sync_id: String,
		started_at: Option<u64>,
	},
	Pause,
}

/// Pure Listen Along following: start at the friend's offset, restart only when the
/// announced track or its start changes, and pause when the friend stops. Presence
/// refreshes that repeat the same announcement are not restarts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ListenAlong {
	#[default]
	Idle,
	Listening {
		user: Id,
		sync_id: String,
		started_at: Option<u64>,
	},
}

impl ListenAlong {
	pub fn user(&self) -> Option<Id> {
		match self {
			Self::Idle => None,
			Self::Listening { user, .. } => Some(*user),
		}
	}

	/// The followed track's identity while listening, for deciding whether a stop
	/// should pause the device.
	pub fn sync_id(&self) -> Option<&str> {
		match self {
			Self::Idle => None,
			Self::Listening { sync_id, .. } => Some(sync_id),
		}
	}

	/// Begin following `track`; an already-ended announcement starts nothing.
	pub fn start(&mut self, user: Id, track: &FriendTrack, now_ms: u64) -> Option<ListenAction> {
		track.position_ms(now_ms)?;
		*self = Self::Listening {
			user,
			sync_id: track.sync_id.clone(),
			started_at: track.started_at,
		};
		Some(ListenAction::Play {
			sync_id: track.sync_id.clone(),
			started_at: track.started_at,
		})
	}

	/// Follow the listened friend's latest announcement (`None`: stopped sharing).
	pub fn on_track(&mut self, track: Option<&FriendTrack>, now_ms: u64) -> Option<ListenAction> {
		let Self::Listening {
			sync_id,
			started_at,
			..
		} = self
		else {
			return None;
		};
		let Some(track) = track.filter(|track| track.position_ms(now_ms).is_some()) else {
			*self = Self::Idle;
			return Some(ListenAction::Pause);
		};
		if track.sync_id == *sync_id && track.started_at == *started_at {
			return None;
		}
		*sync_id = track.sync_id.clone();
		*started_at = track.started_at;
		Some(ListenAction::Play {
			sync_id: track.sync_id.clone(),
			started_at: track.started_at,
		})
	}

	/// Stop following and pause the playback this state started.
	pub fn stop(&mut self) -> Option<ListenAction> {
		if matches!(self, Self::Idle) {
			None
		} else {
			*self = Self::Idle;
			Some(ListenAction::Pause)
		}
	}

	pub fn force_idle(&mut self) {
		*self = Self::Idle;
	}

	/// The play this state would issue for `track` now, for a delayed retry after a
	/// transient control failure.
	pub fn play_for(&self, track: &FriendTrack, now_ms: u64) -> Option<ListenAction> {
		let Self::Listening { sync_id, .. } = self else {
			return None;
		};
		if track.sync_id != *sync_id {
			return None;
		}
		track.position_ms(now_ms)?;
		Some(ListenAction::Play {
			sync_id: track.sync_id.clone(),
			started_at: track.started_at,
		})
	}
}

#[derive(Deserialize)]
struct Connection {
	id: String,
	#[serde(rename = "type")]
	kind: String,
	show_activity: Option<bool>,
	revoked: Option<bool>,
}

fn parse_connections(bytes: &[u8]) -> Result<Vec<Connection>, Failure> {
	let connections: Vec<Connection> =
		serde_json::from_slice(bytes).map_err(|_| Failure::Protocol)?;
	if connections.len() > 64 {
		return Err(Failure::Capacity);
	}
	Ok(connections)
}

fn valid_connection_id(id: &str) -> bool {
	!id.is_empty()
		&& id.len() <= 128
		&& id
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn sharing_connection(bytes: &[u8]) -> Result<Option<String>, Failure> {
	let connections = parse_connections(bytes)?;
	let Some(connection) = connections
		.into_iter()
		.find(|c| c.kind == "spotify" && c.show_activity == Some(true) && c.revoked != Some(true))
	else {
		return Ok(None);
	};
	if !valid_connection_id(&connection.id) {
		return Err(Failure::Protocol);
	}
	Ok(Some(connection.id))
}

/// The connection control uses: the sharing one when it is shared, otherwise the
/// first unrevoked Spotify link, because control is about the signed-in account's
/// own device rather than its published presence.
fn linked_spotify(bytes: &[u8]) -> Result<Option<String>, Failure> {
	let connections = parse_connections(bytes)?;
	let sharing = connections
		.iter()
		.find(|c| c.kind == "spotify" && c.show_activity == Some(true) && c.revoked != Some(true));
	let connection = sharing.or_else(|| {
		connections
			.iter()
			.find(|c| c.kind == "spotify" && c.revoked != Some(true))
	});
	match connection {
		None => Ok(None),
		Some(connection) if valid_connection_id(&connection.id) => Ok(Some(connection.id.clone())),
		Some(_) => Err(Failure::Protocol),
	}
}

/// Offline assertions for the desktop debug command; never performs an HTTP request.
#[cfg(debug_assertions)]
pub fn debug_check() {
	assert_eq!(
		sharing_connection(br#"[{"id":"synthetic_123","type":"spotify","show_activity":true}]"#)
			.unwrap(),
		Some("synthetic_123".into())
	);
	for bytes in [
		br#"[{"id":"synthetic","type":"spotify","show_activity":true,"revoked":true}]"#.as_slice(),
		br#"[{"id":"synthetic","type":"spotify","show_activity":false}]"#.as_slice(),
		br#"[{"id":"synthetic","type":"spotify"}]"#.as_slice(),
		br#"[{"id":"synthetic","type":"twitch","show_activity":true}]"#.as_slice(),
	] {
		assert_eq!(sharing_connection(bytes).unwrap(), None);
	}
	for id in [
		"",
		"../other",
		"a/b",
		"a?query",
		"a#fragment",
		"a%2fb",
		"a b",
	] {
		let bytes =
			serde_json::json!([{"id":id,"type":"spotify","show_activity":true}]).to_string();
		assert!(sharing_connection(bytes.as_bytes()).is_err());
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn friend(sync_id: &str, started_at: Option<u64>, ends_at: Option<u64>) -> FriendTrack {
		FriendTrack {
			sync_id: sync_id.to_owned(),
			started_at,
			ends_at,
		}
	}

	#[test]
	fn retry_after_parses_caps_and_rejects_garbage() {
		assert_eq!(retry_after(Some("30")), Some(Duration::from_secs(30)));
		assert_eq!(retry_after(Some("0")), Some(Duration::ZERO));
		assert_eq!(
			retry_after(Some("999999")),
			Some(Duration::from_secs(999_999))
		);
		// Representable deadlines are preserved, not clamped to an hour.
		assert_eq!(retry_after(Some("7200")), Some(Duration::from_secs(7200)));
		assert_eq!(
			retry_after(Some("999999999")),
			Some(Duration::from_secs(31_536_000))
		);
		assert_eq!(retry_after(Some("soon")), None);
		assert_eq!(retry_after(Some("-5")), None);
		assert_eq!(retry_after(None), None);
	}

	#[test]
	fn cooldown_delay_defaults_when_retry_after_is_unusable() {
		assert_eq!(cooldown_delay(None), Duration::from_secs(60));
		assert_eq!(cooldown_delay(Some("soon")), Duration::from_secs(60));
		assert_eq!(cooldown_delay(Some("-5")), Duration::from_secs(60));
		assert_eq!(cooldown_delay(Some("0")), Duration::from_secs(15));
		assert_eq!(cooldown_delay(Some("30")), Duration::from_secs(30));
		assert_eq!(cooldown_delay(Some("7200")), Duration::from_secs(7200));
	}

	#[test]
	fn follow_retry_backs_off_then_gives_up() {
		let none = Duration::ZERO;
		assert_eq!(
			follow_retry_delay(ControlError::Network, 0, none),
			Some(Duration::from_secs(5))
		);
		assert_eq!(
			follow_retry_delay(ControlError::Network, 1, none),
			Some(Duration::from_secs(10))
		);
		assert_eq!(follow_retry_delay(ControlError::Network, 2, none), None);
		assert_eq!(
			follow_retry_delay(ControlError::RateLimited, 0, none),
			Some(Duration::from_secs(15))
		);
		assert_eq!(
			follow_retry_delay(ControlError::RateLimited, 1, none),
			Some(Duration::from_secs(30))
		);
		assert_eq!(follow_retry_delay(ControlError::RateLimited, 2, none), None);
		assert_eq!(
			follow_retry_delay(ControlError::Expired, 0, none),
			Some(Duration::from_secs(5))
		);
		assert_eq!(
			follow_retry_delay(ControlError::PremiumRequired, 0, none),
			None
		);
		assert_eq!(
			follow_retry_delay(ControlError::NoActiveDevice, 0, none),
			None
		);
		// A bare-429 default cooldown (60 s) outlasts both backoff steps: the retry
		// must not fire (and burn the attempt) inside it.
		assert_eq!(
			follow_retry_delay(ControlError::RateLimited, 0, Duration::from_secs(60)),
			Some(Duration::from_secs(60))
		);
		assert_eq!(
			follow_retry_delay(ControlError::RateLimited, 1, Duration::from_secs(60)),
			Some(Duration::from_secs(60))
		);
		assert_eq!(
			follow_retry_delay(ControlError::Network, 0, Duration::from_secs(60)),
			Some(Duration::from_secs(60))
		);
		// A shorter remaining cooldown never shortens the backoff.
		assert_eq!(
			follow_retry_delay(ControlError::Network, 1, Duration::from_secs(3)),
			Some(Duration::from_secs(10))
		);
	}

	#[test]
	fn follow_pause_only_when_the_device_still_plays_the_followed_track() {
		let followed = "AAAAAAAAAAAAAAAAAAAAAA";
		assert!(should_pause_owned(Some(followed), followed));
		assert!(!should_pause_owned(
			Some("BBBBBBBBBBBBBBBBBBBBBB"),
			followed
		));
		assert!(!should_pause_owned(None, followed));
	}

	#[test]
	fn track_uri_only_accepts_track_id_shape() {
		assert_eq!(
			track_uri("0uabcDEF1234567890ABCD").as_deref(),
			Some("spotify:track:0uabcDEF1234567890ABCD")
		);
		for bad in ["", "short", "0uabcDEF1234567890AB-", "../other"] {
			assert_eq!(track_uri(bad), None, "{bad}");
		}
	}

	#[test]
	fn linked_spotify_falls_back_when_sharing_is_off() {
		assert_eq!(
			linked_spotify(br#"[{"id":"a","type":"spotify","show_activity":false}]"#).unwrap(),
			Some("a".into())
		);
		assert_eq!(
			linked_spotify(
				br#"[{"id":"hidden","type":"spotify","show_activity":false},{"id":"shown","type":"spotify","show_activity":true}]"#
			)
			.unwrap(),
			Some("shown".into())
		);
		assert_eq!(
			linked_spotify(br#"[{"id":"a","type":"spotify","revoked":true}]"#).unwrap(),
			None
		);
		assert!(linked_spotify(br#"[{"id":"a/b","type":"spotify"}]"#).is_err());
	}

	#[test]
	fn playback_debug_never_shows_the_bearer_or_connection() {
		let mut playback = Playback::new().unwrap();
		playback.token = Some(Zeroizing::new("synthetic-secret-token".into()));
		playback.account = Some((Id(7), "connection-7".into()));
		let debug = format!("{playback:?}");
		assert!(!debug.contains("synthetic-secret-token"), "{debug}");
		assert!(!debug.contains("connection-7"), "{debug}");
	}

	#[test]
	fn listen_along_starts_follows_changes_and_stops() {
		let first = friend("AAAAAAAAAAAAAAAAAAAAAA", Some(10_000), Some(190_000));
		let second = friend("BBBBBBBBBBBBBBBBBBBBBB", Some(41_000), Some(220_000));
		let mut listen = ListenAlong::Idle;
		assert_eq!(listen.on_track(Some(&first), 40_000), None);
		assert_eq!(
			listen.start(Id(9), &first, 40_000),
			Some(ListenAction::Play {
				sync_id: first.sync_id.clone(),
				started_at: first.started_at,
			})
		);
		assert_eq!(listen.user(), Some(Id(9)));
		// A presence refresh repeating the announcement is not a restart.
		assert_eq!(listen.on_track(Some(&first), 41_000), None);
		assert_eq!(
			listen.play_for(&first, 50_000),
			Some(ListenAction::Play {
				sync_id: first.sync_id.clone(),
				started_at: first.started_at,
			})
		);
		assert_eq!(
			listen.on_track(Some(&second), 71_000),
			Some(ListenAction::Play {
				sync_id: second.sync_id.clone(),
				started_at: second.started_at,
			})
		);
		assert_eq!(listen.on_track(None, 72_000), Some(ListenAction::Pause));
		assert_eq!(listen, ListenAlong::Idle);
		assert_eq!(listen.stop(), None);
		listen.start(Id(9), &second, 80_000);
		assert_eq!(listen.stop(), Some(ListenAction::Pause));
		assert_eq!(listen, ListenAlong::Idle);
	}

	#[test]
	fn listen_along_never_starts_or_follows_an_ended_announcement() {
		let ended = friend("AAAAAAAAAAAAAAAAAAAAAA", Some(200_000), Some(300_000));
		let mut listen = ListenAlong::Idle;
		assert_eq!(listen.start(Id(9), &ended, 300_000), None);
		assert_eq!(listen, ListenAlong::Idle);
		listen.start(Id(9), &ended, 250_000);
		assert_eq!(
			listen.on_track(Some(&ended), 300_000),
			Some(ListenAction::Pause)
		);
		assert_eq!(listen, ListenAlong::Idle);
	}
}
