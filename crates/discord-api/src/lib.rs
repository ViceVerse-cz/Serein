// Origin-fixed REST adapter. No redirects, logging or bot SDK; the only persistence is the
// bounded Discord device state in `device`.
mod activity_sharing;
mod admission;
mod archives;
mod badges;
mod channel_actions;
mod collectibles;
pub mod detectable;
pub mod device;
pub mod external_assets;
mod forum;
mod gif_favorites;
mod group_actions;
mod guild_folders;
mod interactions;
pub mod login;
mod message_options;
mod messaging_permissions;
mod onboarding;
mod profile_edit;
mod restrictions;
#[cfg(debug_assertions)]
pub use profile_edit::debug_profile_board_request_check;
pub mod rpc;
mod server_actions;
mod server_admin;
mod server_audit_log;
mod server_integrations;
mod server_invites;
mod server_roles;
mod server_settings;
mod server_tools;
pub mod spotify;
pub mod upload;
mod user_actions;
use client_core::{
	Command, Event, Reply,
	auth::{Expiry, ExpirySlot, Failure, SessionSecret},
};
use discord_protocol::*;
use model::Id;
use std::{sync::Arc, time::Duration};
use tokio::{
	sync::{Mutex, Semaphore},
	time::{Instant, sleep_until},
};
use wreq::{
	Client, Method, StatusCode,
	header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue},
};

tokio::task_local! {
	/// Set while a hover preload runs.
	static SPECULATIVE: ();
}
/// REST permits a preload must leave free for requests the user is waiting for.
const FOREGROUND_PERMITS: usize = 2;
const READ_RATE_LIMIT_RETRIES: u8 = 2;
/// Longer JSON limits fail the read at once, so sign-in never stalls silently.
const MAX_READ_RATE_LIMIT_WAIT: Duration = Duration::from_secs(10);
/// v9, as the desktop client calls it (observed 2026-11-19), not the bot API's v10.
const API_ORIGIN: &str = "https://discord.com/api/v9";
/// A 429 without a readable penalty (a block page or a body without `retry_after`). Not
/// `RateLimited`, so a message is not resent automatically into an unexplained block.
pub(crate) const BLOCKED_FOR_NOW: &str =
	"Discord is limiting requests from this client. Wait a minute and try again.";
/// One thread channel, or one message, stays far below this documented read budget.
const THREAD_PREVIEW_BYTES: usize = 64 * 1024;
const MESSAGE_REQUEST_BYTES: usize = 512 * 1024;

/// `GET /channels/{id}/messages` for a report: digits become `{id}`, and any segment that is not
/// a lowercase path word becomes `{}`. Codes, emoji and webhook tokens are `{}` even when they
/// happen to be lowercase words. Bounded by segment count.
fn route_label(method: &Method, path: &str) -> Box<str> {
	const MAX_SEGMENTS: usize = 8;
	const MAX_WORD: usize = 32;
	let path = path.split('?').next().unwrap_or(path);
	let mut label = format!("{method} ");
	let (mut previous, mut before) = ("", "");
	for (index, part) in path.split('/').filter(|part| !part.is_empty()).enumerate() {
		if index == MAX_SEGMENTS {
			label.push_str("/…");
			break;
		}
		label.push('/');
		let free_form = matches!(
			previous,
			"invites" | "templates" | "gift-codes" | "reactions"
		) || before == "webhooks";
		(before, previous) = (previous, part);
		if part.bytes().all(|byte| byte.is_ascii_digit()) {
			label.push_str("{id}");
		} else if !free_form
			&& part.len() <= MAX_WORD
			&& part
				.bytes()
				.all(|byte| byte.is_ascii_lowercase() || matches!(byte, b'-' | b'_' | b'@'))
		{
			label.push_str(part);
		} else {
			label.push_str("{}");
		}
	}
	label.into()
}

/// The one REST origin. A block or rate limit never moves requests to another host.
pub fn api_base() -> &'static str {
	API_ORIGIN
}

pub struct DiscordApi {
	interaction_session: std::sync::Mutex<Option<zeroize::Zeroizing<String>>>,
	ack_token: Mutex<zeroize::Zeroizing<Option<String>>>,
	proxy: Mutex<ProxyState>,
	upload_client: std::sync::Mutex<client_core::network_bypass::RoutedClient>,
	/// At most one attachment send waits on a user-solved challenge.
	upload_verification: std::sync::Mutex<Option<upload::Waiting>>,
	secret: Arc<SessionSecret>,
	cooldown: Mutex<Instant>,
	admission: admission::Admission,
	restrictions: std::sync::Mutex<restrictions::Restrictions>,
	requests: Semaphore,
	terminal: tokio::sync::watch::Sender<Option<Failure>>,
	expiry: ExpirySlot,
	catalog: std::sync::Mutex<collectibles::Catalog>,
	#[cfg(test)]
	base: String,
	#[cfg(test)]
	upload_origin: Option<std::net::SocketAddr>,
	/// Test clock for a timeout expiry. Production always uses the wall clock.
	#[cfg(test)]
	timeout_clock: std::sync::Mutex<Option<std::sync::Arc<dyn Fn() -> i64 + Send + Sync>>>,
}
/// Discord REST follows Serein's published route and waits while it is not ready, so a
/// credentialed proxy never races ahead on a connection without its credentials.
struct ProxyState {
	receiver: tokio::sync::watch::Receiver<Arc<client_core::network_bypass::Snapshot>>,
	client: client_core::network_bypass::RoutedClient,
}

impl ProxyState {
	fn new() -> Self {
		Self {
			receiver: client_core::network_bypass::subscribe(),
			client: client_core::network_bypass::RoutedClient::default(),
		}
	}
	fn ready(&self) -> bool {
		self.receiver.borrow().ready
	}
	/// The client for the published route, waiting until the route is ready.
	async fn client(&mut self) -> Result<Client, Failure> {
		// Build from the very snapshot that was ready, not a later one.
		let snapshot = loop {
			let snapshot = self.receiver.borrow_and_update().clone();
			if snapshot.ready {
				break snapshot;
			}
			self.receiver
				.changed()
				.await
				.map_err(|_| Failure::ProtocolAt("Network route unavailable"))?;
		};
		self.client.get_for(&snapshot, api_client)
	}
}
/// Asks Discord for this device's installation ID and keeps it. Best effort and bounded.
async fn read_installation(client: &Client, base: &str) {
	#[derive(serde::Deserialize)]
	struct Apex {
		installation: String,
	}
	let fetch = async {
		let response = current_identity(client.get(format!("{base}/apex/experiments?surface=2")))
			.send()
			.await
			.ok()?;
		if !response.status().is_success()
			|| response
				.content_length()
				.is_some_and(|n| n > MAX_WIRE as u64)
		{
			return None;
		}
		let mut bytes = Vec::new();
		let mut body = std::pin::pin!(response.bytes_stream());
		while let Some(chunk) = futures_util::StreamExt::next(&mut body)
			.await
			.transpose()
			.ok()?
		{
			if bytes.len() + chunk.len() > MAX_WIRE {
				return None;
			}
			bytes.extend_from_slice(&chunk);
		}
		decode::<Apex>(&bytes).ok()
	};
	if let Ok(Some(apex)) = tokio::time::timeout(Duration::from_secs(5), fetch).await {
		device::set_installation(&apex.installation);
	}
}
/// The document the desktop client loads at every start. Its text names the current web build.
#[cfg(not(test))]
const APP_PAGE: &str = "https://discord.com/app";
/// The page was 77 KiB on 2026-11-20; a far larger answer is not it.
#[cfg(not(test))]
const MAX_APP_PAGE: usize = 1024 * 1024;
/// Reads the current web build from Discord's `/app` page once per process, before the
/// identity is first sent, so it does not report a build that Discord has since replaced
/// (the number moved by about 1,300 in a day). The desktop client gets its own from this
/// document; the request carries a page load's headers and no credential. A cold start's
/// exact headers are unverified: the recording was a reload. Best effort and bounded.
async fn read_build_number() {
	static READ: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();
	READ.get_or_init(|| async {
		// Tests stay offline and keep the built-in number.
		#[cfg(not(test))]
		{
			let fetch = async {
				let builder = browser_transport(Client::builder())
					.redirect(wreq::redirect::Policy::none())
					.retry(wreq::retry::Policy::never())
					.cookie_provider(device::store().clone());
				let response = client_core::network_bypass::apply_to_builder(builder)
					.build()
					.ok()?
					.get(APP_PAGE)
					.header(
						wreq::header::ACCEPT,
						"text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8,application/signed-exchange;v=b3;q=0.7",
					)
					.header(
						wreq::header::ACCEPT_ENCODING,
						client_core::fingerprint::accept_encoding(),
					)
					.header(
						wreq::header::ACCEPT_LANGUAGE,
						client_core::fingerprint::accept_language(),
					)
					.header("priority", "u=0, i")
					.header("sec-fetch-dest", "document")
					.header("sec-fetch-mode", "navigate")
					.header("sec-fetch-site", "none")
					.header("upgrade-insecure-requests", "1")
					.send()
					.await
					.ok()?;
				if !response.status().is_success()
					|| response
						.content_length()
						.is_some_and(|n| n > MAX_APP_PAGE as u64)
				{
					return None;
				}
				let mut page = Vec::new();
				let mut body = std::pin::pin!(response.bytes_stream());
				while let Some(chunk) = futures_util::StreamExt::next(&mut body)
					.await
					.transpose()
					.ok()?
				{
					if page.len() + chunk.len() > MAX_APP_PAGE {
						return None;
					}
					page.extend_from_slice(&chunk);
				}
				Some(client_core::fingerprint::adopt_build_number(
					&String::from_utf8_lossy(&page),
				))
			};
			let _ = tokio::time::timeout(Duration::from_secs(5), fetch).await;
		}
	})
	.await;
}
/// Learns the current web build before a session's REST client is built and its Gateway
/// identifies, so both report it from their first request; see [`read_build_number`].
pub async fn ensure_build_number() {
	// Without a ready route the read could only wait; a later session makes it instead.
	if client_core::network_bypass::current().ready {
		read_build_number().await;
	}
}
/// Puts the identity as it is now on `request`. A client's default headers hold it as it was
/// when the client was built; the web build, focus and heartbeat session change after that.
/// The transport replaces the default header in place, so the header order is unchanged.
pub(crate) fn current_identity(request: wreq::RequestBuilder) -> wreq::RequestBuilder {
	match HeaderValue::from_str(&client_core::fingerprint::super_properties()) {
		Ok(value) => request.header("x-super-properties", value),
		Err(_) => request,
	}
}

/// The typed extras one request may carry. Headers come only from these fields; no caller
/// can add an arbitrary one.
#[derive(Default)]
struct Extras<'a> {
	/// A user-solved challenge to submit with this attempt.
	retry: Option<&'a client_core::captcha::Retry>,
	/// Where a challenge the user can solve is reported instead of ending the session.
	challenge: Option<&'a mut Option<client_core::captcha::Challenge>>,
	/// Sent as `X-Context-Properties` for a messaging action.
	context: Option<client_core::fingerprint::MessageContext>,
	/// Builds the JSON body after cooldown and route admission.
	prepare: Option<&'a mut (dyn FnMut() -> Result<serde_json::Value, Failure> + Send)>,
	/// A rejected token returns `Expired` without ending the session; the Gateway decides.
	advisory: bool,
	/// Records the final HTTP status of a successful response.
	status_slot: Option<&'a mut Option<StatusCode>>,
}

enum RequestContent {
	Json(serde_json::Value),
	Multipart { content_type: String, body: Vec<u8> },
}

fn sample_unix_millis() -> i64 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map_or(0, |value| value.as_millis().min(i64::MAX as u128) as i64)
}
fn stream_preview_url(bytes: &[u8], key: &str) -> Result<String, Failure> {
	#[derive(serde::Deserialize)]
	struct Preview {
		url: String,
	}
	let url = decode::<Preview>(bytes).map_err(|_| Failure::Protocol)?.url;
	let path = [
		format!("https://cdn.discordapp.com/streams/{key}/"),
		format!("https://media.discordapp.net/streams/{key}/"),
	]
	.into_iter()
	.find_map(|prefix| url.strip_prefix(&prefix));
	let Some(path) = path else {
		return Err(Failure::Protocol);
	};
	let hash = path.split_once('?').map_or(path, |(path, _)| path);
	let hash = hash.strip_suffix(".png").unwrap_or(hash);
	if url.len() > 2048
		|| url
			.bytes()
			.any(|byte| byte.is_ascii_control() || byte == b'\\')
		|| !(16..=128).contains(&hash.len())
		|| !hash.bytes().all(|byte| byte.is_ascii_hexdigit())
	{
		return Err(Failure::Protocol);
	}
	Ok(url)
}
// Unofficial wire fields: discord.py-self errors.py CaptchaRequired and http.py request.
// Borrow ordinary fields; escaped JSON strings are bounded by the 64 KiB wire cap.
fn invite_captcha(bytes: &[u8]) -> Option<client_core::captcha::Challenge> {
	use std::borrow::Cow;
	#[derive(serde::Deserialize)]
	struct Captcha<'a> {
		#[serde(borrow)]
		captcha_service: Cow<'a, str>,
		#[serde(borrow)]
		captcha_sitekey: Cow<'a, str>,
		#[serde(borrow)]
		captcha_rqdata: Option<Cow<'a, str>>,
		#[serde(borrow)]
		captcha_rqtoken: Option<Cow<'a, str>>,
		#[serde(borrow)]
		captcha_session_id: Option<Cow<'a, str>>,
		#[serde(default)]
		should_serve_invisible: bool,
	}
	impl Drop for Captcha<'_> {
		fn drop(&mut self) {
			for value in [
				&mut self.captcha_rqdata,
				&mut self.captcha_rqtoken,
				&mut self.captcha_session_id,
			] {
				if let Some(Cow::Owned(value)) = value {
					zeroize::Zeroize::zeroize(value);
				}
			}
		}
	}
	let mut c: Captcha<'_> = serde_json::from_slice(bytes).ok()?;
	(c.captcha_service == "hcaptcha").then_some(())?;
	client_core::captcha::Challenge::new(
		c.captcha_sitekey.to_string(),
		c.captcha_rqdata.take().map(Cow::into_owned),
		c.captcha_rqtoken.take().map(Cow::into_owned),
		c.captcha_session_id.take().map(Cow::into_owned),
		c.should_serve_invisible,
	)
}
/// The JSON error code of a rejected request, read from at most 4 KiB of body. `None` when
/// the body is missing, larger or not the service's error shape.
async fn error_code(response: wreq::Response) -> Option<u64> {
	const MAX_BYTES: usize = 4096;
	let mut bytes = Vec::new();
	let mut body = std::pin::pin!(response.bytes_stream());
	while let Some(chunk) = futures_util::StreamExt::next(&mut body).await {
		let chunk = chunk.ok()?;
		if bytes.len() + chunk.len() > MAX_BYTES {
			return None;
		}
		bytes.extend_from_slice(&chunk);
	}
	decode::<ErrorBody>(&bytes).ok()?.code
}
/// Headers the web client was observed sending on every REST call (unofficial). How the
/// service weighs them is unverified. Locale and timezone are the operating system's.
fn fingerprint_headers() -> Result<wreq::header::HeaderMap, Failure> {
	let mut headers = wreq::header::HeaderMap::new();
	headers.insert(
		"x-super-properties",
		HeaderValue::from_str(&client_core::fingerprint::super_properties())
			.map_err(|_| Failure::Network)?,
	);
	headers.insert(
		"x-discord-locale",
		HeaderValue::from_static(client_core::fingerprint::discord_locale()),
	);
	headers.insert(
		"x-discord-timezone",
		HeaderValue::from_str(client_core::fingerprint::timezone())
			.map_err(|_| Failure::Network)?,
	);
	headers.insert(
		wreq::header::ACCEPT_LANGUAGE,
		HeaderValue::from_str(client_core::fingerprint::accept_language())
			.map_err(|_| Failure::Network)?,
	);
	headers.insert(
		wreq::header::REFERER,
		HeaderValue::from_static("https://discord.com/channels/@me"),
	);
	headers.insert(wreq::header::ACCEPT, HeaderValue::from_static("*/*"));
	headers.insert(
		wreq::header::ACCEPT_ENCODING,
		HeaderValue::from_static(client_core::fingerprint::accept_encoding()),
	);
	headers.insert(
		"x-debug-options",
		HeaderValue::from_static("bugReporterEnabled"),
	);
	// Same-origin fetch() metadata; the emulation's own headers describe a page navigation.
	headers.insert("sec-fetch-dest", HeaderValue::from_static("empty"));
	headers.insert("sec-fetch-mode", HeaderValue::from_static("cors"));
	headers.insert("sec-fetch-site", HeaderValue::from_static("same-origin"));
	if let Some(hints) = client_core::fingerprint::client_hints() {
		for (name, value) in hints {
			headers.insert(
				name,
				HeaderValue::from_str(&value).map_err(|_| Failure::Network)?,
			);
		}
		headers.insert("priority", HeaderValue::from_static("u=1, i"));
	}
	Ok(headers)
}
/// Applies the advertised browser's TLS and HTTP/2 handshake and its user agent. Emulation
/// resets TLS/HTTP options, so this must wrap the builder before any other option is set.
pub(crate) fn browser_transport(builder: wreq::ClientBuilder) -> wreq::ClientBuilder {
	builder
		.emulation(client_core::fingerprint::emulation())
		.user_agent(client_core::fingerprint::user_agent())
}
fn api_client(route: &client_core::network_bypass::Route) -> Result<Client, Failure> {
	let builder = browser_transport(Client::builder())
		.redirect(wreq::redirect::Policy::none())
		// Keep writes single-attempt, including attachment slot allocation.
		.retry(wreq::retry::Policy::never())
		.timeout(Duration::from_secs(20))
		.connect_timeout(Duration::from_secs(10))
		.default_headers(fingerprint_headers()?)
		.cookie_provider(device::store().clone());
	client_core::network_bypass::apply_route(builder, route)
		.build()
		.map_err(|_| Failure::ProtocolAt("Network route unavailable"))
}
/// How long a profile card waits for its optional board-game names and collectible artwork;
/// a card without them is still complete, so it opens rather than waiting on a slow read.
/// Matches the badge catalog wait it runs beside, so it adds no latency of its own.
const PROFILE_EXTRAS: Duration = Duration::from_secs(2);
impl DiscordApi {
	/// Requests follow Serein's published network route and wait while it is not ready.
	pub fn new(secret: Arc<SessionSecret>) -> Result<Self, Failure> {
		Ok(Self {
			interaction_session: std::sync::Mutex::new(None),
			upload_client: std::sync::Mutex::default(),
			upload_verification: std::sync::Mutex::new(None),
			ack_token: Mutex::new(zeroize::Zeroizing::new(None)),
			proxy: Mutex::new(ProxyState::new()),
			secret,
			cooldown: Mutex::new(Instant::now()),
			admission: admission::Admission::default(),
			restrictions: std::sync::Mutex::default(),
			requests: Semaphore::new(4),
			terminal: tokio::sync::watch::channel(None).0,
			expiry: ExpirySlot::default(),
			catalog: std::sync::Mutex::default(),
			#[cfg(test)]
			base: API_ORIGIN.into(),
			#[cfg(test)]
			upload_origin: None,
			#[cfg(test)]
			timeout_clock: std::sync::Mutex::new(None),
		})
	}
	/// Asks Discord once for this device's installation ID and keeps it, before the Gateway
	/// identifies. Unofficial: SakuraCord's desktop sign-in reads it from an unauthenticated
	/// `GET /apex/experiments?surface=2`. Best effort and bounded; Serein works without it.
	pub async fn ensure_installation(&self) {
		// One attempt per process: a reconnect must not wait on an endpoint that gave no ID.
		static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
		// Without a route yet the request could only wait; a later connection asks instead.
		if client_core::fingerprint::installation_id().is_some()
			|| !self.proxy.lock().await.ready()
			|| ASKED.swap(true, std::sync::atomic::Ordering::Relaxed)
		{
			return;
		}
		#[cfg(not(test))]
		let base = API_ORIGIN;
		#[cfg(test)]
		let base = self.base.as_str();
		if let Ok(client) = self.rest_client().await {
			read_installation(&client, base).await;
		}
	}
	/// Credential-free client snapshot for Discord REST; authorization is added per request.
	pub async fn rest_client(&self) -> Result<Client, Failure> {
		self.proxy.lock().await.client().await
	}
	/// A block page or unreadable 429 holds every request for at least a minute. A 429 is a
	/// documented transient rate limit, so only a 403 block ends authenticated traffic.
	async fn block_response(&self, status: StatusCode, retry_after: Option<f64>) -> Failure {
		let delay = safe_delay(retry_after)
			.unwrap_or(Duration::from_secs(60))
			.max(Duration::from_secs(60));
		let mut next = self.cooldown.lock().await;
		*next = (*next).max(Instant::now() + delay);
		if status == StatusCode::TOO_MANY_REQUESTS {
			return Failure::ProtocolAt(BLOCKED_FOR_NOW);
		}
		self.stop_with(Failure::ServiceBlocked);
		Failure::ServiceBlocked
	}
	async fn wait_cooldown(&self, speculative: bool) -> Result<(), Failure> {
		let mut terminal = self.terminal.subscribe();
		loop {
			if let Some(failure) = self.stop_reason() {
				return Err(failure);
			}
			let next = *self.cooldown.lock().await;
			if Instant::now() >= next {
				return Ok(());
			}
			if speculative {
				return Err(Failure::Capacity);
			}
			tokio::select! {
				() = sleep_until(next) => {},
				_ = terminal.changed() => {},
			}
		}
	}
	async fn admit_request(
		&self,
		method: &Method,
		path: &str,
		speculative: bool,
		verification_expired: impl Fn() -> bool,
	) -> Result<admission::Ticket<'_>, Failure> {
		let ticket = tokio::select! {
			result = self.admission.acquire(method, path, speculative) => result?,
			failure = self.terminal_failure() => return Err(failure),
		};
		self.wait_cooldown(speculative).await?;
		if verification_expired() {
			return Err(Failure::ProtocolAt(
				"Verification expired; start the check again",
			));
		}
		Ok(ticket)
	}
	pub fn stop(&self) {
		self.stop_with(Failure::Expired);
	}
	/// Records why the session expired into a slot the app also reads.
	pub fn reporting_expiry(mut self, slot: ExpirySlot) -> Self {
		self.expiry = slot;
		self
	}
	/// Keeps the first cause only, so later teardown cannot mask the response that ended it.
	pub fn note_expiry(&self, source: &'static str, route: Option<Box<str>>) {
		let _ = self.expiry.set(Expiry {
			source,
			code: None,
			route,
		});
	}
	fn expire(
		&self,
		source: &'static str,
		code: Option<u64>,
		method: &Method,
		path: &str,
	) -> Failure {
		let _ = self.expiry.set(Expiry {
			source,
			// A JSON error code is a small number; anything larger is not one.
			code: code.and_then(|code| u32::try_from(code).ok()),
			route: Some(route_label(method, path)),
		});
		self.stop();
		Failure::Expired
	}
	pub fn stop_with(&self, failure: Failure) {
		self.terminal.send_if_modified(|current| {
			if current.is_some() {
				false
			} else {
				*current = Some(failure);
				true
			}
		});
	}
	pub fn stop_reason(&self) -> Option<Failure> {
		*self.terminal.borrow()
	}
	pub fn stopped(&self) -> bool {
		self.stop_reason().is_some()
	}
	/// Independent of event forwarding: even background reads must stop the whole connection.
	pub async fn terminal_failure(&self) -> Failure {
		let mut terminal = self.terminal.subscribe();
		let _ = terminal.wait_for(Option::is_some).await;
		(*terminal.borrow()).unwrap_or(Failure::Expired)
	}
	async fn request(
		&self,
		method: Method,
		path: &str,
		body: Option<serde_json::Value>,
	) -> Result<Vec<u8>, Failure> {
		self.request_limited(method, path, body, MAX_WIRE).await
	}
	/// Like [`Self::request_limited`], but builds the JSON body after the shared cooldown
	/// and route admission. A timeout deadline must not be spent while this request waits.
	async fn request_prepared(
		&self,
		method: Method,
		path: &str,
		prepare: &mut (dyn FnMut() -> Result<serde_json::Value, Failure> + Send),
		max_bytes: usize,
	) -> Result<Vec<u8>, Failure> {
		self.request_with_content(
			method,
			path,
			None,
			max_bytes,
			Extras {
				prepare: Some(prepare),
				..Extras::default()
			},
		)
		.await
	}
	async fn request_limited(
		&self,
		method: Method,
		path: &str,
		body: Option<serde_json::Value>,
		max_bytes: usize,
	) -> Result<Vec<u8>, Failure> {
		self.request_with_content(
			method,
			path,
			body.map(RequestContent::Json),
			max_bytes,
			Extras::default(),
		)
		.await
	}
	/// Like [`Self::request_limited`], also reporting the successful HTTP status.
	async fn request_limited_status(
		&self,
		method: Method,
		path: &str,
		body: Option<serde_json::Value>,
		max_bytes: usize,
	) -> Result<(StatusCode, Vec<u8>), Failure> {
		let mut status = None;
		let bytes = self
			.request_with_content(
				method,
				path,
				body.map(RequestContent::Json),
				max_bytes,
				Extras {
					status_slot: Some(&mut status),
					..Extras::default()
				},
			)
			.await?;
		Ok((status.unwrap_or(StatusCode::OK), bytes))
	}
	async fn request_multipart_limited(
		&self,
		path: &str,
		content_type: String,
		body: Vec<u8>,
		max_bytes: usize,
	) -> Result<Vec<u8>, Failure> {
		self.request_with_content(
			Method::POST,
			path,
			Some(RequestContent::Multipart { content_type, body }),
			max_bytes,
			Extras::default(),
		)
		.await
	}
	/// One typed request with an optional captcha retry and challenge output slot.
	async fn request_with_captcha(
		&self,
		method: Method,
		path: &str,
		body: Option<serde_json::Value>,
		max_bytes: usize,
		retry: Option<&client_core::captcha::Retry>,
		challenge: Option<&mut Option<client_core::captcha::Challenge>>,
	) -> Result<Vec<u8>, Failure> {
		self.request_with_content(
			method,
			path,
			body.map(RequestContent::Json),
			max_bytes,
			Extras {
				retry,
				challenge,
				..Extras::default()
			},
		)
		.await
	}
	/// One message create. Unofficial: the web client names where the send started.
	async fn create_message(
		&self,
		channel: model::Id,
		body: serde_json::Value,
		context: client_core::fingerprint::MessageContext,
		retry: Option<&client_core::captcha::Retry>,
		challenge: Option<&mut Option<client_core::captcha::Challenge>>,
	) -> Result<model::Message, Failure> {
		let bytes = self
			.request_with_content(
				Method::POST,
				&format!("/channels/{channel}/messages"),
				Some(RequestContent::Json(body)),
				MAX_WIRE,
				Extras {
					retry,
					challenge,
					context: Some(context),
					..Extras::default()
				},
			)
			.await?;
		let message = decode::<MessageDto>(&bytes).map_err(|_| Failure::Ambiguous)?;
		if message.channel_id != channel {
			return Err(Failure::Ambiguous);
		}
		Ok(message.into_model())
	}
	async fn request_with_content(
		&self,
		method: Method,
		path: &str,
		body: Option<RequestContent>,
		max_bytes: usize,
		extras: Extras<'_>,
	) -> Result<Vec<u8>, Failure> {
		let Extras {
			retry,
			mut challenge,
			context,
			mut prepare,
			advisory,
			mut status_slot,
		} = extras;
		// Only typed adapter methods construct paths. Never accept a URL or route from UI/content.
		if !path.starts_with('/')
			|| path.contains("://")
			|| path.contains('\\')
			|| path.contains("..")
		{
			return Err(Failure::Protocol);
		}
		// A write Discord put on hold is refused here, before it can reach the service again.
		self.restrictions
			.lock()
			.map_err(|_| Failure::Protocol)?
			.check(&method, path, Instant::now())?;
		let speculative = SPECULATIVE.try_with(|()| ()).is_ok();
		let _permit = if speculative {
			// A hover preload takes only spare capacity, so it never delays a click.
			if self.requests.available_permits() <= FOREGROUND_PERMITS {
				return Err(Failure::Capacity);
			}
			self.requests.try_acquire().map_err(|_| Failure::Capacity)?
		} else {
			self.requests
				.acquire()
				.await
				.map_err(|_| Failure::Network)?
		};
		// Four permits bound concurrent REST work. A slow profile body must not hold the
		// cooldown mutex and delay a message write; only service rate admission is shared.
		let idempotent =
			method == Method::GET && body.is_none() && prepare.is_none() && !speculative;
		let mut body = body;
		let mut rate_limits = 0u8;
		loop {
			self.restrictions
				.lock()
				.map_err(|_| Failure::Protocol)?
				.check(&method, path, Instant::now())?;
			if let Some(failure) = self.stop_reason() {
				return Err(failure);
			}
			self.wait_cooldown(speculative).await?;
			self.restrictions
				.lock()
				.map_err(|_| Failure::Protocol)?
				.check(&method, path, Instant::now())?;
			if let Some(failure) = self.stop_reason() {
				return Err(failure);
			}
			let mut authorization = HeaderValue::from_str(self.secret.expose())
				.map_err(|_| Failure::InvalidCredential)?;
			authorization.set_sensitive(true);
			#[cfg(not(test))]
			let base = API_ORIGIN;
			// Loopback tests point at a stand-in server.
			#[cfg(test)]
			let base = self.base.as_str();
			let write = method != Method::GET;
			let mut request = self
				.rest_client()
				.await?
				.request(method.clone(), format!("{base}{path}"))
				.header(AUTHORIZATION, authorization);
			if write {
				request = request.header(wreq::header::ORIGIN, "https://discord.com");
			}
			if let Some(installation) = client_core::fingerprint::installation_id() {
				request = request.header(
					"x-installation-id",
					HeaderValue::from_str(&installation).map_err(|_| Failure::Protocol)?,
				);
			}
			if let Some(context) = context {
				request = request.header(
					"x-context-properties",
					HeaderValue::from_str(&client_core::fingerprint::context_properties(context))
						.map_err(|_| Failure::Protocol)?,
				);
			}
			if let Some(retry) = retry {
				if retry.expired() {
					return Err(Failure::ProtocolAt(
						"Verification expired; start the check again",
					));
				}
				for (name, value) in [
					("x-captcha-key", Some(retry.passcode())),
					("x-captcha-rqtoken", retry.rqtoken()),
					("x-captcha-session-id", retry.session_id()),
				] {
					if let Some(value) = value {
						let mut value =
							HeaderValue::from_str(value).map_err(|_| Failure::Protocol)?;
						value.set_sensitive(true);
						request = request.header(name, value);
					}
				}
			}
			if let Some(content) = body.take() {
				request = match content {
					RequestContent::Json(body) => request.json(&body),
					RequestContent::Multipart { content_type, body } => request
						.header(
							CONTENT_TYPE,
							HeaderValue::from_str(&content_type).map_err(|_| Failure::Protocol)?,
						)
						.body(body),
				};
			}
			// Another response can extend the shared cooldown during route/proxy waits.
			let mut admission = self
				.admit_request(&method, path, speculative, || {
					retry.is_some_and(|retry| retry.expired())
				})
				.await?;
			// Proxy configuration and route admission may have awaited. Recheck immediately
			// before dispatch so a queued request cannot bypass a new security stop.
			self.restrictions
				.lock()
				.map_err(|_| Failure::Protocol)?
				.check(&method, path, Instant::now())?;
			if let Some(failure) = self.stop_reason() {
				return Err(failure);
			}
			if let Some(prepare) = &mut prepare {
				request = request.json(&prepare()?);
			}
			let response = current_identity(request).send().await.map_err(|_| {
				if write {
					Failure::Ambiguous
				} else {
					Failure::Network
				}
			})?;
			admission.feedback(response.headers());
			let status = response.status();
			let exhausted = response
				.headers()
				.get("x-ratelimit-remaining")
				.and_then(|v| v.to_str().ok())
				== Some("0");
			let reset = response
				.headers()
				.get("x-ratelimit-reset-after")
				.and_then(|v| v.to_str().ok())
				.and_then(|s| s.parse::<f64>().ok());
			let retry_header = response
				.headers()
				.get("retry-after")
				.and_then(|v| v.to_str().ok())
				.and_then(|s| s.parse::<f64>().ok());

			if status == StatusCode::UNAUTHORIZED {
				if advisory {
					return Err(Failure::Expired);
				}
				let code = error_code(response).await;
				// Unofficial: a route that wants a fresh MFA check answers a valid token with
				// 401 and code 60003. That is a challenge, not an expired session.
				if code == Some(60003) {
					self.stop_with(Failure::Challenged);
					return Err(Failure::Challenged);
				}
				return Err(self.expire("REST HTTP 401", code, &method, path));
			}
			let cloudflare_block = response
				.headers()
				.get(CONTENT_TYPE)
				.and_then(|value| value.to_str().ok())
				.is_some_and(|value| {
					value.starts_with("text/html") || value.starts_with("text/plain")
				});
			if cloudflare_block
				&& matches!(
					status,
					StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS
				) {
				return Err(self
					.block_response(status, usable_delay([retry_header, reset]))
					.await);
			}
			if exhausted && status != StatusCode::TOO_MANY_REQUESTS {
				admission.hold(safe_delay(reset)?);
			}
			if response
				.content_length()
				.is_some_and(|n| n > max_bytes as u64)
			{
				if status == StatusCode::TOO_MANY_REQUESTS {
					return Err(self
						.block_response(status, usable_delay([retry_header, reset]))
						.await);
				}
				return Err(Failure::Capacity);
			}
			let mut bytes = zeroize::Zeroizing::new(Vec::with_capacity(
				response.content_length().unwrap_or(0).min(max_bytes as u64) as usize,
			));
			let mut body = std::pin::pin!(response.bytes_stream());
			while let Some(chunk) = futures_util::StreamExt::next(&mut body)
				.await
				.transpose()
				.map_err(|_| {
					if write {
						Failure::Ambiguous
					} else {
						Failure::Network
					}
				})? {
				if bytes.len() + chunk.len() > max_bytes {
					if status == StatusCode::TOO_MANY_REQUESTS {
						return Err(self
							.block_response(status, usable_delay([retry_header, reset]))
							.await);
					}
					return Err(Failure::Capacity);
				}
				bytes.extend_from_slice(&chunk);
			}
			if !status.is_success() {
				let error = decode::<ErrorBody>(&bytes).unwrap_or_default();
				if matches!(error.code, Some(40001)) {
					if advisory {
						return Err(Failure::Expired);
					}
					return Err(self.expire("REST code 40001", None, &method, path));
				}

				if error.code == Some(40012) {
					return Err(Failure::ProtocolAt(
						"Discord revoked this connection; reconnect the linked service in the official client",
					));
				}

				if matches!(error.code, Some(40002 | 40004)) {
					let failure = self
						.restrictions
						.lock()
						.map_err(|_| Failure::Protocol)?
						.rejected(&method, path, error.code, error.retry_after, Instant::now())
						.unwrap_or(Failure::AccountRestricted);
					self.stop_with(failure);
					return Err(failure);
				}

				if error.captcha_key.is_some() || matches!(error.code, Some(60003 | 50014)) {
					let auth_challenge = matches!(error.code, Some(60003 | 50014));
					if !auth_challenge
						&& error.captcha_key.is_some()
						&& matches!(status, StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN)
						&& let Some(output) = challenge.as_mut()
					{
						if let Some(parsed) = invite_captcha(&bytes) {
							**output = Some(parsed);
							return Err(Failure::Challenged);
						}
						return Err(Failure::ProtocolAt(
							"This verification is unavailable; complete the action in the official client",
						));
					}
					if !auth_challenge && write && challenge.is_none() {
						// The service can require a captcha for one write (for example a friend
						// request). No solver is wired for this action, but it is not a session
						// challenge: keep the connection and report a bounded local reason.
						return Err(Failure::ProtocolAt(
							"Discord requires verification for this action; complete it in the official client",
						));
					}

					self.stop_with(Failure::Challenged);
					return Err(Failure::Challenged);
				}
				// Scoped restriction codes hold back the relevant writes and never reach
				// the automatic resend of a rate-limited message. They run before the
				// malformed-429 check so a 429 without `retry_after` still keeps its route hold.
				let readable_penalty = usable_delay([error.retry_after]).is_some();
				let restricted = self
					.restrictions
					.lock()
					.map_err(|_| Failure::Protocol)?
					.rejected(&method, path, error.code, error.retry_after, Instant::now());
				if let Some(failure) = restricted {
					if status == StatusCode::TOO_MANY_REQUESTS {
						let delay =
							safe_delay(usable_delay([error.retry_after, retry_header, reset]))
								.unwrap_or(Duration::from_secs(60));
						// Without a readable penalty, hold as long as any malformed 429.
						let delay = if readable_penalty {
							delay
						} else {
							delay.max(Duration::from_secs(60))
						};
						let mut next = self.cooldown.lock().await;
						*next = (*next).max(Instant::now() + delay);
					}
					return Err(failure);
				}
				if error.code == Some(40333)
					|| (status == StatusCode::TOO_MANY_REQUESTS && !readable_penalty)
				{
					let retry_after = usable_delay([error.retry_after, retry_header, reset]);
					return Err(self.block_response(status, retry_after).await);
				}

				if status == StatusCode::TOO_MANY_REQUESTS {
					// The body is the penalty Discord documents. A missing or shorter reset
					// header must not send the retry early.
					let delay = safe_delay(error.retry_after.or(retry_header).or(reset))?;
					{
						let mut next = self.cooldown.lock().await;
						*next = (*next).max(Instant::now() + delay);
					}
					if idempotent
						&& delay <= MAX_READ_RATE_LIMIT_WAIT
						&& rate_limits < READ_RATE_LIMIT_RETRIES
					{
						rate_limits += 1;
						continue;
					}
					return Err(Failure::RateLimited);
				}
				// A missing private note is empty, not a missing user profile. No other 404 is converted.
				if !write
					&& status == StatusCode::NOT_FOUND
					&& path.starts_with("/users/@me/notes/")
				{
					return Ok(br#"{"note":""}"#.to_vec());
				}
				if error.code == Some(160004) {
					return Err(Failure::ProtocolAt(
						client_core::channel_actions::THREAD_ALREADY_OPENED,
					));
				}
				// Documented content filter codes; the official client explains these inline.
				match error.code {
					Some(200000 | 200001) => {
						return Err(Failure::ProtocolAt(client_core::AUTOMOD_BLOCKED));
					}
					Some(240000) => {
						return Err(Failure::ProtocolAt(client_core::HARMFUL_LINK_BLOCKED));
					}
					_ => {}
				}
				return Err(if status == StatusCode::FORBIDDEN {
					Failure::Forbidden
				} else if status.is_server_error() && write {
					Failure::Ambiguous
				} else {
					Failure::Protocol
				});
			}
			if let Some(slot) = status_slot.as_deref_mut() {
				*slot = Some(status);
			}
			return Ok(std::mem::take(&mut *bytes));
		}
	}
	/// Unofficial normal-user DM endpoint; no retry of ambiguous ringing writes.
	pub async fn ring_call(
		&self,
		channel: model::Id,
		recipient: Option<model::Id>,
		stop: bool,
	) -> Result<(), Failure> {
		let route = if stop { "stop-ringing" } else { "ring" };
		let body = match recipient {
			Some(recipient) => serde_json::json!({"recipients":[recipient]}),
			None if stop => serde_json::json!({}),
			None => serde_json::json!({"recipients":null}),
		};
		self.request(
			Method::POST,
			&format!("/channels/{channel}/call/{route}"),
			Some(body),
		)
		.await
		.map(|_| ())
	}
	// https://docs.discord.com/developers/resources/invite#get-invite
	async fn invite(&self, code: &str) -> Result<model::InvitePreview, Failure> {
		if !client_core::invites::valid_code(code) {
			return Err(Failure::Protocol);
		}
		let bytes = self
			.request_limited(
				Method::GET,
				&format!("/invites/{code}?with_counts=true"),
				None,
				64 * 1024,
			)
			.await?;
		discord_protocol::invites::decode(&bytes).map_err(|_| Failure::Protocol)
	}
	// Unofficial user endpoint; observed in discord.py-self/http.py accept_invite (2026-09-11).
	// One explicit human solution may resume this specific write; never loop/retry automatically.
	/// Accepts one invite, optionally resuming a single user-solved challenge.
	async fn join_invite(
		&self,
		code: &str,
		request: u64,
		captcha: Option<Box<client_core::captcha::Retry>>,
	) -> Event {
		let mut challenge = None;
		let result = if client_core::invites::valid_code(code)
			&& captcha.as_ref().is_none_or(|c| {
				c.matches(
					&client_core::captcha::Target::Invite {
						code: code.to_owned(),
					},
					request,
				)
			}) {
			self.request_with_captcha(
				Method::POST,
				&format!("/invites/{code}"),
				Some(serde_json::json!({})),
				64 * 1024,
				captcha.as_deref(),
				Some(&mut challenge),
			)
			.await
			.and_then(|bytes| {
				let preview =
					discord_protocol::invites::decode(&bytes).map_err(|_| Failure::Ambiguous)?;
				if let Some(guild) = preview.guild {
					Ok(model::JoinedTarget::Guild(guild))
				} else if let Some(channel) = preview.channel {
					Ok(model::JoinedTarget::Channel(channel))
				} else {
					Err(Failure::Ambiguous)
				}
			})
		} else {
			Err(Failure::Protocol)
		};
		if let Some(challenge) = challenge {
			Event::InviteChallenge {
				request,
				challenge: Box::new(challenge),
			}
		} else {
			Event::JoinInvite {
				request,
				result: result.map_err(|f| {
					f.protocol_at(
						"Invite rejected - it may be expired, invalid, or require joining in Discord",
					)
				}),
			}
		}
	}
	// Unofficial normal-user endpoint; observed in discord.py-self/http.py create_guild
	// (2026-09-23). This non-idempotent write is deliberately attempted only once.
	async fn create_guild(
		&self,
		request: &client_core::guild_creation::Request,
	) -> Result<model::Id, Failure> {
		#[derive(serde::Deserialize)]
		struct CreatedGuild {
			id: model::Id,
		}
		if !request.valid() {
			return Err(Failure::Protocol);
		}
		let bytes = self
			.request_limited(
				Method::POST,
				"/guilds",
				Some(serde_json::json!({
					"name": request.name(),
					"icon": request.icon(),
					"system_channel_id": null,
					"channels": [],
					"guild_template_code": "2TffvPucqHkN",
				})),
				64 * 1024,
			)
			.await?;
		let guild = decode::<CreatedGuild>(&bytes).map_err(|_| Failure::Ambiguous)?;
		(guild.id.0 != 0)
			.then_some(guild.id)
			.ok_or(Failure::Ambiguous)
	}
	/// A thread card's latest message, plus the thread's channel when this session lacks it.
	///
	/// Both reads are documented and bounded: the channel route proves the thread and names it,
	/// and the message route returns at most one message. An answer that describes another
	/// thread, or a message of another channel, is rejected rather than shown.
	async fn thread_preview(
		&self,
		guild: Id,
		thread: Id,
		needs_channel: bool,
	) -> Result<client_core::thread_previews::Loaded, Failure> {
		if thread.0 == 0 || guild.0 == 0 {
			return Err(Failure::Protocol);
		}
		let channel = if needs_channel {
			let bytes = self
				.request_limited(
					Method::GET,
					&format!("/channels/{thread}"),
					None,
					THREAD_PREVIEW_BYTES,
				)
				.await?;
			let dto: ChannelDto = decode(&bytes).map_err(|_| Failure::Protocol)?;
			if dto.id != thread || dto.guild_id.is_some_and(|id| id != guild) {
				return Err(Failure::Protocol);
			}
			let named = dto
				.name
				.as_deref()
				.is_some_and(|name| !name.trim().is_empty());
			let channel = discord_protocol::threads::into_thread(dto, guild)
				.map_err(|_| Failure::Protocol)?;
			named.then_some(channel)
		} else {
			None
		};
		let bytes = self
			.request_limited(
				Method::GET,
				&format!("/channels/{thread}/messages?limit=1"),
				None,
				THREAD_PREVIEW_BYTES,
			)
			.await?;
		let mut messages: Vec<MessageDto> = decode(&bytes).map_err(|_| Failure::Protocol)?;
		if messages.len() > 1 {
			return Err(Failure::Capacity);
		}
		let last = messages.pop().map(MessageDto::into_model);
		if last
			.as_ref()
			.is_some_and(|message| message.id.0 == 0 || message.channel != thread)
		{
			return Err(Failure::Protocol);
		}
		Ok(client_core::thread_previews::Loaded {
			channel: channel.map(Box::new),
			last,
		})
	}
	/// The opening messages of up to 25 pending message requests.
	///
	/// Unofficial: docs.discord.food documents the route, its 25-id limit and the two fields. The
	/// answer may leave requests out; a message of another conversation is dropped.
	async fn message_request_previews(
		&self,
		channels: &[Id],
	) -> Result<Vec<model::Message>, Failure> {
		use client_core::message_requests::MAX_BATCH;
		#[derive(serde::Deserialize)]
		struct Supplemental {
			channel_id: Id,
			#[serde(default)]
			message_preview: Option<MessageDto>,
		}
		if channels.is_empty() || channels.len() > MAX_BATCH {
			return Err(Failure::Protocol);
		}
		let query = channels
			.iter()
			.map(|channel| format!("channel_ids={channel}"))
			.collect::<Vec<_>>()
			.join("&");
		let bytes = self
			.request_limited(
				Method::GET,
				&format!("/users/@me/message-requests/supplemental-data?{query}"),
				None,
				MESSAGE_REQUEST_BYTES,
			)
			.await?;
		let entries: Vec<Supplemental> = decode(&bytes).map_err(|_| Failure::Protocol)?;
		if entries.len() > MAX_BATCH {
			return Err(Failure::Capacity);
		}
		Ok(entries
			.into_iter()
			.filter_map(|entry| {
				let message = entry.message_preview?.into_model();
				(message.id.0 != 0
					&& message.channel == entry.channel_id
					&& channels.contains(&entry.channel_id))
				.then_some(message)
			})
			.collect())
	}
	/// One bounded 50-message history page, before or after a cursor or at the latest message.
	async fn history(
		&self,
		channel: Id,
		before: Option<Id>,
		after: Option<Id>,
		request: u64,
	) -> Event {
		if before.is_some() && after.is_some() {
			return Event::Failure(Failure::Protocol);
		}
		let mut path = format!("/channels/{channel}/messages?limit=50");
		if let Some(before) = before {
			path.push_str(&format!("&before={before}"));
		}
		if let Some(after) = after {
			path.push_str(&format!("&after={after}"));
		}
		match self
			.request(Method::GET, &path, None)
			.await
			.and_then(|bytes| decode::<Vec<MessageDto>>(&bytes).map_err(|_| Failure::Protocol))
		{
			Ok(messages) if messages.len() <= 50 => Event::History {
				channel,
				request,
				older: before.is_some(),
				messages: messages.into_iter().map(MessageDto::into_model).collect(),
			},
			Ok(_) => Event::Failure(Failure::Capacity),
			Err(Failure::Forbidden) => Event::Unavailable(channel),
			Err(f) => Event::Failure(f),
		}
	}
	/// Runs one typed command and returns its typed event.
	/// [`Self::execute`] for the write queue. Like the official client, a message Discord
	/// rate-limits (documented: a 429 request is not processed, so nothing was created) stays
	/// pending and is resent with the same nonce once the service's wait has passed; `execute`
	/// sleeps out that shared cooldown first. `throttled` hears each wait. Ambiguous outcomes are
	/// never resent.
	pub async fn execute_write(&self, command: Command, mut throttled: impl FnMut(&str)) -> Event {
		/// Resends of one message, each after the wait Discord asked for.
		const MAX_SEND_RETRIES: usize = 30;
		let resend = match &command {
			Command::Send {
				sticker,
				channel,
				content,
				nonce,
				reply,
			} => Some((*sticker, *channel, content.clone(), nonce.clone(), *reply)),
			_ => None,
		};
		let mut event = self.execute(command).await;
		let Some((sticker, channel, content, nonce, reply)) = resend else {
			return event;
		};
		for _ in 0..MAX_SEND_RETRIES {
			if !matches!(
				event,
				Event::SendResult {
					result: Err(Failure::RateLimited),
					..
				}
			) || self.stopped()
			{
				break;
			}
			throttled(&nonce);
			event = self
				.execute(Command::Send {
					sticker,
					channel,
					content: content.clone(),
					nonce: nonce.clone(),
					reply,
				})
				.await;
		}
		event
	}
	pub async fn execute(&self, command: Command) -> Event {
		match command {
			Command::ApplicationCommands {
				channel,
				guild,
				channel_index,
				request,
			} => Event::ApplicationCommands {
				channel,
				request,
				result: self
					.application_commands(channel, guild, channel_index)
					.await,
			},
			Command::Interaction(request) => {
				Event::Interaction(client_core::interactions::Event::Submitted {
					result: self.interaction(&request, None).await,
					nonce: request.nonce,
				})
			}
			Command::MessagingPermissions { request, change } => Event::MessagingPermissions {
				request,
				result: self.account_messaging_permissions(change).await,
			},
			Command::ServerAdmin {
				guild,
				request,
				action,
			} => Event::ServerAdmin(self.server_admin(guild, request, &action).await),
			Command::ServerSettings {
				guild,
				request,
				edit,
			} => Event::ServerSettings(self.server_settings(guild, request, edit).await),
			Command::Onboarding {
				guild,
				request,
				action,
			} => Event::Onboarding(self.onboarding(guild, request, action).await),
			Command::SendServerInvite {
				guild,
				user,
				code,
				nonce,
				request,
			} => Event::ServerAction(client_core::server_actions::Event::InviteSent {
				guild,
				user,
				request,
				result: self
					.send_server_invite(user, &code, &nonce)
					.await
					.map(Box::new),
			}),
			Command::GroupAction { action, request } => {
				Event::GroupAction(client_core::group_actions::Event::Written {
					channel: action.channel(),
					request,
					result: self.group_action(action).await,
				})
			}
			Command::JoinInvite {
				code,
				request,
				captcha,
			} => self.join_invite(&code, request, captcha).await,
			Command::CreateGuild { request, sequence } => Event::GuildCreated {
				sequence,
				result: self.create_guild(&request).await,
			},
			Command::GuildFolders(settings) => Event::GuildFolders(match settings {
				Some((base, settings)) => self.save_guild_folders(base, settings).await,
				None => self.guild_folders().await,
			}),
			Command::ChannelAction {
				guild,
				channel,
				request,
				action,
			} => Event::ChannelAction(client_core::channel_actions::Event::Finished {
				guild,
				channel,
				request,
				result: self.channel_action(guild, channel, &action).await,
			}),
			Command::ServerAction { action, request } => {
				Event::ServerAction(client_core::server_actions::Event::Written {
					action,
					request,
					result: self.server_action(action).await,
				})
			}
			Command::ChannelList {
				request,
				write,
				latest,
			} => Event::ChannelList(client_core::channel_list::Event::Written {
				guild: write.guild,
				request,
				result: self.channel_list_write(&write, &latest).await.map(Box::new),
			}),
			Command::UserAction {
				action,
				request,
				captcha,
			} => {
				if let client_core::user_actions::Action::OpenDm(user) = action {
					let mut challenge = None;
					let result = self
						.open_dm(user, captcha.as_deref(), Some(&mut challenge))
						.await;
					if let Some(challenge) = challenge {
						return Event::UserAction(client_core::user_actions::Event::Challenge {
							action,
							request,
							challenge: Box::new(challenge),
						});
					}
					return Event::UserAction(client_core::user_actions::Event::DmOpened {
						user,
						request,
						result: result.map(Box::new),
					});
				}
				if let client_core::user_actions::Action::CreateGroup { recipients } = action {
					return Event::UserAction(client_core::user_actions::Event::GroupCreated {
						request,
						result: self.create_group(&recipients).await.map(Box::new),
						recipients,
					});
				}
				if let client_core::user_actions::Action::LoadNote(user) = action {
					return Event::UserAction(client_core::user_actions::Event::NoteLoaded {
						user,
						request,
						result: self.user_note(user).await,
					});
				}
				let mut challenge = None;
				let slot =
					client_core::user_actions::challengeable(&action).then_some(&mut challenge);
				let result = self.user_action(&action, captcha.as_deref(), slot).await;
				if let Some(challenge) = challenge {
					return Event::UserAction(client_core::user_actions::Event::Challenge {
						action,
						request,
						challenge: Box::new(challenge),
					});
				}
				Event::UserAction(client_core::user_actions::Event::Written {
					action,
					request,
					result,
				})
			}
			Command::Invite { code } => {
				let result = self.invite(&code).await.map(Box::new);
				Event::Invite { code, result }
			}
			Command::CreatePost {
				parent,
				guild,
				title,
				content,
				attachments,
				tags,
				request,
			} => {
				// Files are staged by the upload worker, which owns the whole post request.
				let result = if attachments.is_empty() {
					self.create_post(parent, guild, (&title, &tags), &content, None)
						.await
				} else {
					Err(Failure::ProtocolAt(
						"Upload unavailable; reselect the file to retry",
					))
				};
				Event::PostCreated {
					parent,
					request,
					result,
				}
			}
			Command::ForumSummaries { channels, request } => {
				Event::ForumSummaries {
					request,
					results: futures_util::future::join_all(channels.into_iter().map(
						|channel| async move { (channel, self.forum_summary(channel).await) },
					))
					.await,
				}
			}
			Command::ForumPosts {
				parent,
				guild,
				offset,
				request,
			} => {
				let result = self.forum_posts(parent, guild, offset).await;
				Event::ForumPosts {
					parent,
					request,
					result,
				}
			}
			Command::Archives {
				parent,
				guild,
				kind,
				before,
				request,
			} => {
				let result = self.archives(parent, guild, kind, before).await;
				Event::Archives {
					parent,
					request,
					result,
				}
			}
			Command::ThreadStarter {
				thread,
				parent,
				request,
			} => {
				// A thread shares its id with its starter. Normal-user sessions read one
				// message through history, not the bot-only single-message endpoint.
				// Never use a neighbor.
				let result = self
					.request(
						Method::GET,
						&format!("/channels/{parent}/messages?limit=1&around={thread}"),
						None,
					)
					.await
					.and_then(|bytes| {
						let [dto] =
							decode::<[MessageDto; 1]>(&bytes).map_err(|_| Failure::Protocol)?;
						if dto.id != thread || dto.channel_id != parent {
							return Err(Failure::Protocol);
						}
						Ok(dto.into_model())
					});
				Event::ThreadStarter {
					thread,
					request,
					result,
				}
			}
			Command::ThreadPreview {
				guild,
				thread,
				needs_channel,
				request,
			} => Event::ThreadPreview {
				thread,
				request,
				result: self.thread_preview(guild, thread, needs_channel).await,
			},
			Command::MessageRequestPreviews { channels, request } => {
				let result = self.message_request_previews(&channels).await;
				Event::MessageRequestPreviews {
					channels,
					request,
					result,
				}
			}
			Command::Pins {
				channel,
				before,
				request,
			} => {
				let result = self.pins(channel, before).await;
				Event::Search {
					channel,
					request,
					result,
				}
			}
			Command::Search {
				channel,
				guild,
				query,
				before,
				offset,
				oldest,
				request,
			} => {
				let result = self
					.search(channel, guild, &query, before, offset, oldest)
					.await;
				Event::Search {
					channel,
					request,
					result,
				}
			}
			Command::CancelSearch => Event::Failure(Failure::Protocol),
			Command::Gifs { query, request } => Event::Gifs {
				request,
				result: self.gifs(query.as_deref()).await,
			},
			Command::CancelGifs => Event::Failure(Failure::Protocol),
			Command::GifFavorites { request, change } => {
				let (result, frequent_emoji) = match self.gif_favorites(change).await {
					Ok((gifs, emoji)) => (Ok(gifs), emoji),
					Err(failure) => (Err(failure), Default::default()),
				};
				Event::GifFavorites {
					request,
					result,
					frequent_emoji,
				}
			}
			Command::EmojiFrecency { request, uses } => Event::EmojiFrecency {
				request,
				result: self.emoji_frecency(uses).await,
			},
			Command::MarkRead {
				channel,
				message,
				request,
				manual,
				mention_count,
			} => {
				let result = self
					.mark_read(channel, message, manual, mention_count)
					.await;
				Event::ReadState(client_core::read_state::Event::Result {
					channel,
					message,
					request,
					result,
				})
			}
			Command::Typing { channel } => Event::TypingSent(self.trigger_typing(channel).await),
			Command::MarkGuildRead { guild, request } => {
				let result = self.mark_guild_read(guild).await;
				Event::ReadState(client_core::read_state::Event::GuildAck {
					guild,
					request,
					result,
				})
			}
			Command::MarkAllRead { request, channels } => {
				let (acked, result) = self.mark_all_read(&channels).await;
				Event::ReadState(client_core::read_state::Event::AllAck {
					request,
					acked,
					result,
				})
			}
			Command::Polls(command) => {
				use client_core::polls::{Action, Event as E};
				let channel = command.channel;
				let message = command.message;
				let result = async {
					if channel == Id(0) {
						return Err(Failure::Protocol);
					}
					let bytes = match command.action {
						Action::Create(create) => {
							if message.is_some() || !create.valid() {
								return Err(Failure::Protocol);
							}
							let answers: Vec<_> = create
								.answers
								.iter()
								.map(|a| {
									let emoji = a.emoji.as_ref().map(|e| match e.id {
										Some(id) => serde_json::json!({"id": id.to_string()}),
										None => serde_json::json!({"name": e.name}),
									});
									let mut media = serde_json::json!({"text":a.text});
									if let Some(emoji) = emoji {
										media["emoji"] = emoji;
									}
									serde_json::json!({"poll_media":media})
								})
								.collect();
							self.request(
								Method::POST,
								&format!("/channels/{channel}/messages"),
								Some(serde_json::json!({
									"poll":{"question":{"text":create.question},"answers":answers,"duration":create.duration,
									"allow_multiselect":create.multiselect,"layout_type":1}, "nonce":command.nonce,
									"allowed_mentions":{"parse":[],"replied_user":false}
								})),
							)
							.await?
						}
						action => {
							let id = message.filter(|id| *id != Id(0)).ok_or(Failure::Protocol)?;
							match action {
								Action::End => {
									return self
										.request(
											Method::POST,
											&format!("/channels/{channel}/polls/{id}/expire"),
											None,
										)
										.await
										.and_then(|bytes| {
											decode::<MessageDto>(&bytes)
												.map(MessageDto::into_model)
												.map_err(|_| Failure::Protocol)
										});
								}
								Action::Vote(answers) => {
									if answers.len() > model::polls::MAX_ANSWERS
										|| answers
											.iter()
											.enumerate()
											.any(|(i, a)| *a == 0 || answers[..i].contains(a))
									{
										return Err(Failure::Protocol);
									}
									self.request(
										Method::PUT,
										&format!("/channels/{channel}/polls/{id}/answers/@me"),
										Some(serde_json::json!({"answer_ids":answers})),
									)
									.await?;
								}
								Action::Read => {}
								Action::Create(_) => unreachable!(),
							}
							let bytes = self
								.request(
									Method::GET,
									&format!("/channels/{channel}/messages?limit=1&around={id}"),
									None,
								)
								.await?;
							let [dto] =
								decode::<[MessageDto; 1]>(&bytes).map_err(|_| Failure::Protocol)?;
							if dto.id != id || dto.channel_id != channel {
								return Err(Failure::Protocol);
							}
							return Ok(dto.into_model());
						}
					};
					decode::<MessageDto>(&bytes)
						.map(MessageDto::into_model)
						.map_err(|_| Failure::Protocol)
				}
				.await;
				Event::Polls(E::Result {
					channel,
					message,
					request: command.request,
					result: result.map(Box::new),
				})
			}
			Command::PollVoters(request) => {
				let path = poll_voters_path(
					request.channel,
					request.message,
					request.answer,
					request.after,
				);
				let result = match path {
					Some(path) => self
						.request(Method::GET, &path, None)
						.await
						.and_then(|bytes| {
							let page = decode::<discord_protocol::polls::Voters>(&bytes)
								.map_err(|_| Failure::Protocol)?;
							if page.users.len() > client_core::reactions::REACTION_USER_PAGE {
								return Err(Failure::Protocol);
							}
							Ok(page.users.into_iter().map(UserDto::into_model).collect())
						}),
					None => Err(Failure::Protocol),
				};
				Event::PollVoters(client_core::polls::VotersPage {
					channel: request.channel,
					message: request.message,
					answer: request.answer,
					request: request.request,
					result,
				})
			}
			Command::Reactions(command) => {
				use client_core::reactions::{Command as R, Event as E};
				Event::Reactions(match command {
					R::Read {
						channel,
						message,
						request,
					} => {
						let result = self
							.request(
								Method::GET,
								&format!("/channels/{channel}/messages?limit=1&around={message}"),
								None,
							)
							.await
							.and_then(|bytes| {
								// Normal-user sessions read a message through history, not
								// the bot-only single-message endpoint. Never use a neighbor.
								let [dto] = decode::<[MessageDto; 1]>(&bytes)
									.map_err(|_| Failure::Protocol)?;
								if dto.id != message || dto.channel_id != channel {
									return Err(Failure::Protocol);
								}
								Ok(dto.into_model().reactions.unwrap_or_default())
							});
						E::Read {
							channel,
							message,
							request,
							result,
						}
					}
					R::Set {
						channel,
						message,
						emoji,
						add,
						request,
					} => {
						let result = match reaction_path(channel, message, &emoji) {
							Some(path) => self
								.request(
									if add { Method::PUT } else { Method::DELETE },
									&path,
									None,
								)
								.await
								.map(|_| ()),
							None => Err(Failure::Protocol),
						};
						E::Written {
							channel,
							message,
							request,
							result,
						}
					}
					R::Users {
						channel,
						message,
						emoji,
						after,
						request,
					} => {
						let result = match reaction_users_path(channel, message, &emoji, after) {
							Some(path) => {
								self.request(Method::GET, &path, None)
									.await
									.and_then(|bytes| {
										let users = decode::<Vec<UserDto>>(&bytes)
											.map_err(|_| Failure::Protocol)?;
										if users.len() > client_core::reactions::REACTION_USER_PAGE
										{
											return Err(Failure::Protocol);
										}
										Ok(users.into_iter().map(UserDto::into_model).collect())
									})
							}
							None => Err(Failure::Protocol),
						};
						E::Users {
							channel,
							message,
							emoji,
							request,
							result,
						}
					}
				})
			}
			Command::Profile {
				user,
				guild,
				request,
				with_mutuals,
				cosmetics,
			} => {
				let result = async {
					let mut profile = match self.fetch_profile(user, guild, with_mutuals).await {
						Ok(profile) => profile,
						// A guild-scoped read can fail for someone no longer in that server
						// (or with no mutual server); the global card is still fetchable.
						// Only a refused or unreadable answer: a block or outage must not send
						// a second request.
						Err(failure)
							if guild.is_some()
								&& matches!(failure, Failure::Forbidden | Failure::Protocol) =>
						{
							// The fallback's own failure is the current, actionable one.
							self.fetch_profile(user, None, with_mutuals).await?
						}
						Err(failure) => return Err(failure),
					};
					// Optional names/artwork must not hold the entire profile behind slow reads
					// or a shared service cooldown. Dropping these reads is safe: they never write.
					let effect = profile.effect_sku.filter(|_| cosmetics.effects);
					let frame = profile.frame_sku.filter(|_| cosmetics.frames);
					let (board, catalog, badges) = tokio::join!(
						tokio::time::timeout(
							PROFILE_EXTRAS,
							self.load_profile_board_games(&mut profile),
						),
						tokio::time::timeout(
							PROFILE_EXTRAS,
							self.load_profile_collectibles(effect, frame),
						),
						// Only the account's own profile is requested without mutuals.
						tokio::time::timeout(
							Duration::from_secs(2),
							self.load_badge_catalog(user, !with_mutuals)
						),
					);
					if let Ok(result) = board {
						result?;
					}
					if let Ok(result) = badges {
						profile.badge_catalog = result?.map(Box::new);
						if !profile.valid() {
							profile.badge_catalog = None;
						}
					}
					if let Ok(result) = catalog {
						let (effect, frame) = result?;
						profile.effect = effect.map(Box::new);
						profile.frame = frame.map(Box::new);
						// Artwork that would exceed the profile bound is dropped, not the profile.
						if !profile.valid() {
							profile.effect = None;
							profile.frame = None;
						}
					}
					Ok(Box::new(profile))
				}
				.await;
				Event::Profile {
					user,
					guild,
					request,
					result,
				}
			}
			Command::GuildTagProfile { guild, request } => {
				let path = format!("/guilds/{guild}/profile");
				let result = async {
					if guild.0 == 0 {
						return Err(Failure::Protocol);
					}
					let bytes = self
						.request_limited(Method::GET, &path, None, profile::MAX_PROFILE_WIRE)
						.await?;
					let data = profile::decode_guild_tag_profile(guild, &bytes)
						.map_err(|_| Failure::Protocol)?;
					Ok(Box::new(data))
				}
				.await;
				Event::GuildTagProfile {
					guild,
					request,
					result,
				}
			}
			Command::BadgeSettings { request, settings } => Event::BadgeSettings {
				request,
				result: self.save_badge_settings(settings).await,
			},
			Command::StreamPreview {
				guild,
				channel,
				user,
				request,
			} => {
				let key = format!("guild:{guild}:{channel}:{user}");
				let result = self
					.request_limited(Method::GET, &format!("/streams/{key}/preview"), None, 4096)
					.await
					.and_then(|bytes| stream_preview_url(&bytes, &key));
				Event::StreamPreview {
					guild,
					channel,
					user,
					request,
					result,
				}
			}
			Command::EditProfile {
				user,
				request,
				changes,
			} => Event::ProfileEdited {
				user,
				request,
				result: self.edit_profile(user, changes).await,
			},
			Command::EditServerProfile {
				user,
				guild,
				request,
				changes,
			} => Event::ServerProfileEdited {
				user,
				guild,
				request,
				result: self.edit_server_profile(user, guild, changes).await,
			},
			Command::Stage(cmd) => {
				let request = cmd.request();
				Event::Voice(client_core::voice::Event::StageActionResult {
					request,
					result: self.stage_command(cmd).await,
				})
			}
			Command::CancelProfile => Event::Failure(Failure::Protocol),
			Command::MemberSearch(_) | Command::Voice(_) | Command::Members { .. } => {
				Event::Failure(Failure::Protocol)
			}
			Command::History {
				channel,
				before,
				after,
				request,
			} => self.history(channel, before, after, request).await,
			// The same request a click sends, but it gives way: without spare capacity or during
			// a cooldown it fails with Capacity at once, and a click that adopted it sends its own.
			Command::Prefetch(command) => {
				Box::pin(SPECULATIVE.scope((), self.execute(*command))).await
			}
			Command::StickerPacks => Event::StickerPacks(
				self.request_limited(
					Method::GET,
					"/sticker-packs",
					None,
					client_core::stickers::MAX_PACK_BYTES,
				)
				.await
				.and_then(|b| {
					discord_protocol::stickers::sticker_packs(&b).map_err(|_| Failure::Protocol)
				}),
			),
			Command::Sticker(id) => Event::Sticker {
				id,
				result: if id.0 == 0 {
					Err(Failure::Protocol)
				} else {
					self.request_limited(Method::GET, &format!("/stickers/{id}"), None, 16 * 1024)
						.await
						.and_then(|b| {
							discord_protocol::stickers::sticker(&b).map_err(|_| Failure::Protocol)
						})
				},
			},
			Command::Forward {
				source,
				message,
				guild,
				channel,
				nonce,
			} => {
				let result = if source.0 == 0
					|| message.0 == 0
					|| channel.0 == 0
					|| guild.is_some_and(|id| id.0 == 0)
				{
					Err(Failure::Protocol)
				} else {
					let mut reference =
						serde_json::json!({"type":1,"channel_id":source,"message_id":message});
					if let Some(guild) = guild {
						reference["guild_id"] = serde_json::json!(guild);
					}
					// Unofficial: the web client forwards through its ordinary message create, so
					// the body carries the same fixed fields as a typed message. A captcha stays a
					// bounded local failure: no challenge slot, so nothing resends this as text.
					let body = serde_json::json!({
						"mobile_network_type": "unknown",
						"content": "",
						"nonce": nonce,
						"tts": false,
						"flags": 0,
						"message_reference": reference,
						"allowed_mentions": {"parse":[],"replied_user":false},
					});
					self.create_message(
						channel,
						body,
						client_core::fingerprint::MessageContext::Forwarding,
						None,
						None,
					)
					.await
				};
				Event::SendResult { nonce, result }
			}
			Command::Send {
				sticker,
				channel,
				content,
				nonce,
				reply,
			} => {
				self.send_text(channel, &content, nonce, reply, sticker, None)
					.await
			}
			Command::VerifiedSend {
				sticker,
				channel,
				content,
				nonce,
				reply,
				captcha,
			} => {
				let target = client_core::captcha::Target::Message {
					channel,
					nonce: nonce.clone(),
				};
				if captcha.matches_target(&target) {
					self.send_text(channel, &content, nonce, reply, sticker, Some(&captcha))
						.await
				} else {
					Event::SendResult {
						nonce,
						result: Err(Failure::ProtocolAt(
							"Verification expired; retry the message",
						)),
					}
				}
			}
			// Only `resume_upload` may consume this solution: the files are held by the upload
			// that was challenged, and a text resend here would post the caption without them.
			Command::VerifiedUpload { nonce, .. } => Event::SendResult {
				nonce,
				result: Err(Failure::ProtocolAt(
					"Verification expired; retry the message",
				)),
			},
			Command::Edit {
				request,
				channel,
				message,
				content,
				allow_empty,
			} => {
				if (content.trim().is_empty() && !allow_empty)
					|| content.chars().count() > client_core::MAX_PREMIUM_CONTENT
				{
					return Event::Edited {
						request,
						channel,
						message,
						result: Err(Failure::Capacity),
					};
				}
				let body = serde_json::json!({"content": content, "allowed_mentions": allowed_mentions(&content, None)});
				let result = self
					.request(
						Method::PATCH,
						&format!("/channels/{channel}/messages/{message}"),
						Some(body),
					)
					.await
					.and_then(|bytes| {
						decode::<MessageDto>(&bytes)
							.map(MessageDto::into_model)
							.map_err(|_| Failure::Ambiguous)
					});
				Event::Edited {
					request,
					channel,
					message,
					result,
				}
			}
			Command::ClearEmbeds {
				request,
				channel,
				message,
				flags,
			} => {
				// The message keeps its text; embeds are dropped. `flags` already carries
				// every previously set bit OR SUPPRESS_EMBEDS, as Edit Message requires.
				let result = self
					.request(
						Method::PATCH,
						&format!("/channels/{channel}/messages/{message}"),
						Some(serde_json::json!({"flags": flags})),
					)
					.await
					.and_then(|bytes| {
						decode::<MessageDto>(&bytes)
							.map(MessageDto::into_model)
							.map_err(|_| Failure::Ambiguous)
					});
				Event::Edited {
					request,
					channel,
					message,
					result,
				}
			}
			Command::Delete { channel, message } => {
				match self
					.request(
						Method::DELETE,
						&format!("/channels/{channel}/messages/{message}"),
						None,
					)
					.await
				{
					Ok(_) => Event::Delete {
						channel,
						id: message,
					},
					Err(Failure::Forbidden) => Event::Unavailable(channel),
					Err(f) => Event::Failure(f),
				}
			}
			Command::Pin {
				request,
				channel,
				message,
				pinned,
			} => {
				// Documented message pin routes; a failed pin never affects channel access.
				let result = self
					.request(
						if pinned { Method::PUT } else { Method::DELETE },
						&format!("/channels/{channel}/messages/pins/{message}"),
						None,
					)
					.await
					.map(|_| ());
				Event::Pinned {
					request,
					channel,
					message,
					pinned,
					result,
				}
			}
		}
	}
}
impl DiscordApi {
	async fn mark_read(
		&self,
		channel: model::Id,
		message: model::Id,
		manual: bool,
		mention_count: Option<u32>,
	) -> Result<(), Failure> {
		#[derive(serde::Deserialize)]
		struct Reply {
			#[serde(default)]
			token: Option<String>,
		}
		// Legacy acknowledgement tokens are session-only, redacted by ownership, and never cached.
		// Manual mark-unread omits the token, matching the unofficial normal-user ack body.
		let mut token = self.ack_token.lock().await;
		let body = if manual {
			let mut body = serde_json::json!({"manual": true});
			if let Some(count) = mention_count {
				body["mention_count"] = count.into();
			}
			body
		} else {
			serde_json::json!({"token":token.as_deref(),"manual":false})
		};
		let bytes = zeroize::Zeroizing::new(
			self.request_limited(
				Method::POST,
				&format!("/channels/{channel}/messages/{message}/ack"),
				Some(body),
				4096,
			)
			.await?,
		);
		let next = zeroize::Zeroizing::new(if bytes.is_empty() {
			None
		} else {
			decode::<Reply>(&bytes)
				.map_err(|_| Failure::Ambiguous)?
				.token
		});
		if next
			.as_ref()
			.is_some_and(|t| t.len() > 2048 || t.chars().any(char::is_control))
		{
			return Err(Failure::Ambiguous);
		}
		*token = next;
		Ok(())
	}
	/// Documented Trigger Typing Indicator; Discord shows it to others for ten seconds or until
	/// this account's next message.
	pub async fn trigger_typing(&self, channel: model::Id) -> Result<(), Failure> {
		self.request_limited(
			Method::POST,
			&format!("/channels/{channel}/typing"),
			None,
			4096,
		)
		.await
		.map(|_| ())
	}
	async fn mark_guild_read(&self, guild: model::Id) -> Result<(), Failure> {
		self.request_limited(Method::POST, &format!("/guilds/{guild}/ack"), None, 4096)
			.await
			.map(|_| ())
	}
	/// Unofficial normal-user bulk acknowledgement in 100-channel requests (unverified limit).
	/// Returns how many leading channels were confirmed, even when a later request fails.
	async fn mark_all_read(
		&self,
		channels: &[(model::Id, model::Id)],
	) -> (usize, Result<(), Failure>) {
		if channels.len() > client_core::MAX_BULK_ACK {
			return (0, Err(Failure::Protocol));
		}
		let mut acked = 0;
		for chunk in channels.chunks(100) {
			let read_states = chunk
				.iter()
				.map(|(channel, message)| {
					serde_json::json!({
						"channel_id": channel.to_string(),
						"message_id": message.to_string(),
						"read_state_type": 0,
					})
				})
				.collect::<Vec<_>>();
			if let Err(failure) = self
				.request_limited(
					Method::POST,
					"/read-states/ack-bulk",
					Some(serde_json::json!({ "read_states": read_states })),
					4096,
				)
				.await
			{
				return (acked, Err(failure));
			}
			acked += chunk.len();
		}
		(acked, Ok(()))
	}
}
impl DiscordApi {
	async fn pins(
		&self,
		channel: model::Id,
		before: Option<i128>,
	) -> Result<client_core::search::Outcome, Failure> {
		let mut path = format!("/channels/{channel}/messages/pins?limit=25");
		if let Some(cursor) = before {
			let timestamp = pins::format_cursor(cursor).map_err(|_| Failure::Protocol)?;
			let encoded: String = timestamp
				.bytes()
				.map(|byte| format!("%{byte:02X}"))
				.collect();
			path.push_str(&format!("&before={encoded}"));
		}
		let bytes = self
			.request_limited(Method::GET, &path, None, search::MAX_WIRE)
			.await?;
		decode::<discord_protocol::pins::Reply>(&bytes)
			.map_err(|_| Failure::Protocol)?
			.into_page(channel, before)
			.map(client_core::search::Outcome::Pins)
			.map_err(|_| Failure::Protocol)
	}
	async fn search(
		&self,
		channel: model::Id,
		guild: Option<model::Id>,
		query: &str,
		before: Option<model::Id>,
		offset: u32,
		oldest: bool,
	) -> Result<client_core::search::Outcome, Failure> {
		if !model::valid_search_query(query) || offset > model::MAX_SEARCH_OFFSET {
			return Err(Failure::Protocol);
		}
		let (content, filters) = model::search_terms(query).map_err(|_| Failure::Protocol)?;
		// Encode values separately; user input cannot add arbitrary query parameters.
		let encoded: String = content.bytes().map(|b| format!("%{b:02X}")).collect();
		// Server searches span every readable channel unless `in:` narrows them.
		let mut path = match guild {
			Some(guild) => format!("/guilds/{guild}/messages/search?"),
			None => format!("/channels/{channel}/messages/search?"),
		};
		// Discord sorts the whole result set; ascending puts the earliest match on page one.
		path.push_str(&format!(
			"content={encoded}&limit=25&sort_by=timestamp&sort_order={}",
			if oldest { "asc" } else { "desc" }
		));
		// The cursor continues past the previous page's last hit: older for newest-first,
		// newer for oldest-first.
		let (mut maximum, mut minimum) = if oldest {
			(None, before.map(|id| id.0))
		} else {
			(before.map(|id| id.0), None)
		};
		for (key, value) in filters {
			if key == "channel_id" && guild.is_none() {
				return Err(Failure::Protocol);
			}
			if key == "max_id" {
				let id = value.parse::<u64>().map_err(|_| Failure::Protocol)?;
				maximum = Some(maximum.map_or(id, |current| current.min(id)));
			} else if key == "min_id" {
				let id = value.parse::<u64>().map_err(|_| Failure::Protocol)?;
				minimum = Some(minimum.map_or(id, |current| current.max(id)));
			} else {
				let encoded: String = value.bytes().map(|b| format!("%{b:02X}")).collect();
				path.push_str(&format!("&{key}={encoded}"));
			}
		}
		if let Some(before) = maximum {
			path.push_str(&format!("&max_id={before}"));
		}
		if let Some(after) = minimum {
			path.push_str(&format!("&min_id={after}"));
		}
		if offset != 0 {
			path.push_str(&format!("&offset={offset}"));
		}
		let bytes = self
			.request_limited(Method::GET, &path, None, search::MAX_WIRE)
			.await?;
		let reply = decode::<search::Reply>(&bytes).map_err(|_| Failure::Protocol)?;
		if reply
			.code
			.is_some_and(|code| (110000..119999).contains(&code))
		{
			let mut next = self.cooldown.lock().await;
			*next = (*next).max(Instant::now() + safe_delay(reply.retry_after)?);
			return Ok(client_core::search::Outcome::Indexing);
		}
		reply
			.into_page(
				guild.is_none().then_some(channel),
				if oldest { minimum } else { maximum }.map(model::Id),
				oldest,
			)
			.map(client_core::search::Outcome::Page)
			.map_err(|_| Failure::Protocol)
	}
	/// Unofficial normal-client relay of KLIPY search/trending. Only the query text is encoded
	/// into a fixed route; previews stay static and are loaded by the credential-free worker.
	/// Trending needs two routes: `/gifs/trending` returns the categories with a single sample
	/// GIF, while the Trending GIFs grid is `/gifs/trending-gifs`.
	async fn gifs(&self, query: Option<&str>) -> Result<model::GifPage, Failure> {
		const OPTIONS: &str = "media_format=tinygif&provider=klipy&locale=en-US";
		match query {
			Some(query) => {
				if !model::valid_search_query(query) {
					return Err(Failure::Protocol);
				}
				let encoded: String = query.bytes().map(|b| format!("%{b:02X}")).collect();
				let bytes = self
					.request_limited(
						Method::GET,
						&format!(
							"/gifs/search?q={encoded}&limit={}&{OPTIONS}",
							model::GIF_PAGE_SIZE
						),
						None,
						gifs::MAX_WIRE,
					)
					.await?;
				decode::<gifs::SearchReply>(&bytes)
					.map_err(|_| Failure::Protocol)?
					.into_page()
					.map_err(|_| Failure::Protocol)
			}
			None => {
				let categories_path = format!("/gifs/trending?{OPTIONS}");
				let grid_path = format!(
					"/gifs/trending-gifs?limit={}&{OPTIONS}",
					model::GIF_PAGE_SIZE
				);
				let (categories, grid) = tokio::join!(
					self.request_limited(Method::GET, &categories_path, None, gifs::MAX_WIRE),
					self.request_limited(Method::GET, &grid_path, None, gifs::MAX_WIRE),
				);
				let categories =
					decode::<gifs::TrendingReply>(&categories?).map_err(|_| Failure::Protocol)?;
				// A failed grid keeps the categories and their sample GIF usable.
				match grid
					.ok()
					.and_then(|bytes| decode::<gifs::SearchReply>(&bytes).ok())
				{
					Some(grid) => categories.into_page_with(grid),
					None => categories.into_page(),
				}
				.map_err(|_| Failure::Protocol)
			}
		}
	}
	/// One text send that reports a service captcha instead of a terminal rejection.
	async fn send_text(
		&self,
		channel: model::Id,
		content: &str,
		nonce: String,
		reply: Option<Reply>,
		sticker: Option<model::Id>,
		retry: Option<&client_core::captcha::Retry>,
	) -> Event {
		let mut challenge = None;
		let result = self
			.send_message_with_captcha(
				channel,
				content,
				&nonce,
				(reply, None, sticker),
				retry,
				Some(&mut challenge),
			)
			.await;
		match challenge {
			Some(challenge) => Event::SendChallenge {
				nonce,
				reply,
				challenge: Box::new(challenge),
			},
			None => Event::SendResult { nonce, result },
		}
	}
	async fn send_message(
		&self,
		channel: model::Id,
		content: &str,
		nonce: &str,
		reply: Option<Reply>,
		attachment: Option<Vec<serde_json::Value>>,
		sticker: Option<model::Id>,
	) -> Result<model::Message, Failure> {
		self.send_message_with_captcha(
			channel,
			content,
			nonce,
			(reply, attachment, sticker),
			None,
			None,
		)
		.await
	}
	async fn send_message_with_captcha(
		&self,
		channel: model::Id,
		content: &str,
		nonce: &str,
		(reply, attachment, sticker): (
			Option<Reply>,
			Option<Vec<serde_json::Value>>,
			Option<model::Id>,
		),
		retry: Option<&client_core::captcha::Retry>,
		challenge: Option<&mut Option<client_core::captcha::Challenge>>,
	) -> Result<model::Message, Failure> {
		if !message_options::valid(
			content,
			client_core::MAX_PREMIUM_CONTENT,
			attachment.as_ref().is_some_and(|items| !items.is_empty()) || sticker.is_some(),
		) {
			return Err(Failure::Capacity);
		}
		let (content, silent) = message_options::content(content);
		if sticker.is_some_and(|id| id.0 == 0) {
			return Err(Failure::Protocol);
		}
		// Unofficial: the web client's message create always carries these three fields.
		let mut body = serde_json::json!({
			"mobile_network_type": "unknown",
			"content": content,
			"nonce": nonce,
			"tts": false,
			"flags": if silent { message_options::SUPPRESS_NOTIFICATIONS } else { 0 },
			"allowed_mentions": allowed_mentions(content, reply),
		});
		if let Some(sticker) = sticker {
			body["sticker_ids"] = serde_json::json!([sticker]);
		}
		if let Some(reply) = reply {
			body["message_reference"] =
				serde_json::json!({"message_id":reply.target(),"channel_id":channel});
		}
		if let Some(attachment) = attachment {
			body["attachments"] = serde_json::json!(attachment);
		}
		// No enforce_nonce claim until normal-user semantics are live verified. Never auto-retry writes.
		self.create_message(
			channel,
			body,
			client_core::fingerprint::MessageContext::ChatInput,
			retry,
			challenge,
		)
		.await
	}
}
impl DiscordApi {
	async fn stage_command(
		&self,
		command: client_core::voice::StageCommand,
	) -> Result<Option<model::StageInstance>, Failure> {
		use client_core::voice::StageCommand;
		let write_failure = |failure| {
			if failure == Failure::Capacity {
				Failure::Ambiguous
			} else {
				failure
			}
		};
		match command {
			StageCommand::SelfVoiceState {
				guild,
				channel,
				suppress,
				request_to_speak,
				..
			} => {
				if guild.0 == 0 || channel.0 == 0 {
					return Err(Failure::Protocol);
				}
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
						.unwrap_or_else(sample_unix_millis);
					#[cfg(not(test))]
					let now = sample_unix_millis();
					discord_protocol::stage_self_voice_state_body(
						channel,
						suppress,
						request_to_speak,
						now,
					)
					.map_err(|_| Failure::Protocol)
				};
				let bytes = self
					.request_prepared(
						Method::PATCH,
						&format!("/guilds/{guild}/voice-states/@me"),
						&mut prepare,
						4096,
					)
					.await
					.map_err(write_failure)?;
				if !bytes.is_empty() {
					return Err(Failure::Ambiguous);
				}
				Ok(None)
			}
			StageCommand::ModerateSpeaker {
				guild,
				channel,
				user,
				suppress,
				..
			} => {
				if guild.0 == 0 || channel.0 == 0 || user.0 == 0 {
					return Err(Failure::Protocol);
				}
				let bytes = self
					.request_limited(
						Method::PATCH,
						&format!("/guilds/{guild}/voice-states/{user}"),
						Some(serde_json::json!({
							"channel_id": channel.to_string(),
							"suppress": suppress,
						})),
						4096,
					)
					.await
					.map_err(write_failure)?;
				if !bytes.is_empty() {
					return Err(Failure::Ambiguous);
				}
				Ok(None)
			}
			StageCommand::Start {
				guild,
				channel,
				topic,
				..
			} => {
				if guild.0 == 0 || channel.0 == 0 || !model::valid_stage_topic(&topic) {
					return Err(Failure::Protocol);
				}
				let bytes = self
					.request_limited(
						Method::POST,
						"/stage-instances",
						Some(serde_json::json!({
							"channel_id": channel.to_string(),
							"topic": topic,
							"privacy_level": model::STAGE_PRIVACY_GUILD_ONLY,
						})),
						8192,
					)
					.await
					.map_err(write_failure)?;
				let inst = discord_protocol::decode_stage_instance(&bytes)
					.map_err(|_| Failure::Ambiguous)?;
				if inst.guild_id != guild || inst.channel_id != channel {
					return Err(Failure::Ambiguous);
				}
				Ok(Some(inst))
			}
			StageCommand::UpdateTopic {
				guild,
				channel,
				topic,
				..
			} => {
				if guild.0 == 0 || channel.0 == 0 || !model::valid_stage_topic(&topic) {
					return Err(Failure::Protocol);
				}
				let bytes = self
					.request_limited(
						Method::PATCH,
						&format!("/stage-instances/{channel}"),
						Some(serde_json::json!({ "topic": topic })),
						8192,
					)
					.await
					.map_err(write_failure)?;
				let inst = discord_protocol::decode_stage_instance(&bytes)
					.map_err(|_| Failure::Ambiguous)?;
				if inst.guild_id != guild || inst.channel_id != channel {
					return Err(Failure::Ambiguous);
				}
				Ok(Some(inst))
			}
			StageCommand::End { guild, channel, .. } => {
				if guild.0 == 0 || channel.0 == 0 {
					return Err(Failure::Protocol);
				}
				let bytes = self
					.request_limited(
						Method::DELETE,
						&format!("/stage-instances/{channel}"),
						None,
						4096,
					)
					.await
					.map_err(write_failure)?;
				if !bytes.is_empty() {
					return Err(Failure::Ambiguous);
				}
				Ok(None)
			}
		}
	}
}
impl DiscordApi {
	/// Documented forum post creation: one thread with its starter message. Never auto-retried.
	pub(crate) async fn create_post(
		&self,
		parent: model::Id,
		guild: model::Id,
		(title, tags): (&str, &[model::Id]),
		content: &str,
		attachments: Option<Vec<serde_json::Value>>,
	) -> Result<model::Channel, Failure> {
		let title = title.trim();
		if title.is_empty()
			|| title.chars().count() > client_core::forum::MAX_TITLE
			|| tags.len() > model::forum::MAX_APPLIED_TAGS
			|| !message_options::valid(
				content,
				client_core::MAX_PREMIUM_CONTENT,
				attachments.as_ref().is_some_and(|items| !items.is_empty()),
			) {
			return Err(Failure::Capacity);
		}
		let (content, silent) = message_options::content(content);
		let mut message = serde_json::json!({
			"content": content,
			"allowed_mentions": allowed_mentions(content, None),
		});
		if silent {
			message["flags"] = serde_json::json!(message_options::SUPPRESS_NOTIFICATIONS);
		}
		if let Some(attachments) = attachments {
			message["attachments"] = serde_json::json!(attachments);
		}
		let mut body = serde_json::json!({
			"name": title,
			"auto_archive_duration": 4320,
			"message": message,
		});
		if !tags.is_empty() {
			body["applied_tags"] = serde_json::json!(tags);
		}
		self.request(
			Method::POST,
			&format!("/channels/{parent}/threads"),
			Some(body),
		)
		.await
		.and_then(|bytes| {
			let post = decode::<ChannelDto>(&bytes).map_err(|_| Failure::Ambiguous)?;
			if post.parent_id != Some(parent) || post.guild_id.is_some_and(|id| id != guild) {
				return Err(Failure::Ambiguous);
			}
			let mut post = post.into_model();
			post.guild = Some(guild);
			post.name = post.name.chars().take(128).collect();
			Ok(post)
		})
	}
}
fn reaction_path(
	channel: model::Id,
	message: model::Id,
	emoji: &model::ReactionEmoji,
) -> Option<String> {
	if !emoji.valid() {
		return None;
	}
	let name = emoji.name.as_ref()?;
	let value = emoji
		.id
		.map_or_else(|| name.clone(), |id| format!("{name}:{id}"));
	// Encode the complete emoji as one path component, including custom-name separators.
	let encoded: String = value.bytes().map(|byte| format!("%{byte:02X}")).collect();
	Some(format!(
		"/channels/{channel}/messages/{message}/reactions/{encoded}/@me"
	))
}
fn reaction_users_path(
	channel: model::Id,
	message: model::Id,
	emoji: &model::ReactionEmoji,
	after: Option<model::Id>,
) -> Option<String> {
	let mut path = reaction_path(channel, message, emoji)?;
	path.truncate(path.len() - "/@me".len());
	path.push_str("?limit=100");
	if let Some(after) = after {
		path.push_str(&format!("&after={after}"));
	}
	Some(path)
}
fn poll_voters_path(
	channel: model::Id,
	message: model::Id,
	answer: u32,
	after: Option<model::Id>,
) -> Option<String> {
	if channel.0 == 0 || message.0 == 0 || answer == 0 {
		return None;
	}
	let mut path = format!("/channels/{channel}/polls/{message}/answers/{answer}?limit=100");
	if let Some(after) = after {
		path.push_str(&format!("&after={after}"));
	}
	Some(path)
}
/// The first service delay that is a real wait, so an invalid field cannot hide a usable one.
fn usable_delay<const N: usize>(candidates: [Option<f64>; N]) -> Option<f64> {
	candidates
		.into_iter()
		.flatten()
		.find(|seconds| seconds.is_finite() && *seconds > 0.0 && *seconds <= 86400.0)
}
fn safe_delay(seconds: Option<f64>) -> Result<Duration, Failure> {
	let seconds = seconds.unwrap_or(1.0);
	if !seconds.is_finite() || !(0.0..=86400.0).contains(&seconds) {
		return Err(Failure::Protocol);
	}
	Ok(Duration::from_secs_f64(seconds.max(0.05)))
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn stream_preview_accepts_only_the_requested_discord_cdn_path() {
		let key = "guild:1:2:3";
		let good =
			br#"{"url":"https://cdn.discordapp.com/streams/guild:1:2:3/0123456789abcdef.png"}"#;
		assert!(stream_preview_url(good, key).is_ok());
		for bad in [
			br#"{"url":"https://evil.example/streams/guild:1:2:3/0123456789abcdef.png"}"#
				.as_slice(),
			br#"{"url":"https://cdn.discordapp.com/streams/guild:1:2:4/0123456789abcdef.png"}"#,
			br#"{"url":"https://cdn.discordapp.com/streams/guild:1:2:3/../token.png"}"#,
		] {
			assert_eq!(stream_preview_url(bad, key), Err(Failure::Protocol));
		}
	}

	#[tokio::test]
	async fn typing_indicator_posts_an_empty_documented_request() {
		use tokio::{
			io::{AsyncReadExt, AsyncWriteExt},
			net::TcpListener,
		};
		// Loopback tests must not depend on another test publishing a network route.
		let previous_route = client_core::network_bypass::current().route.clone();
		client_core::network_bypass::publish(client_core::network_bypass::Route::Direct, true);
		let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let mut api = DiscordApi::new(Arc::new(
			SessionSecret::from_owner_input("SYNTHETIC_TYPING_TOKEN".into()).unwrap(),
		))
		.unwrap();
		api.base = format!("http://{}", listener.local_addr().unwrap());
		let server = tokio::spawn(async move {
			let (mut socket, _) = listener.accept().await.unwrap();
			let mut request = Vec::new();
			while !request.windows(4).any(|w| w == b"\r\n\r\n") {
				let mut bytes = [0; 1024];
				let n = socket.read(&mut bytes).await.unwrap();
				assert!(n > 0 && request.len() < 4096);
				request.extend_from_slice(&bytes[..n]);
			}
			let header = String::from_utf8(request).unwrap();
			assert!(header.starts_with("POST /channels/7/typing HTTP/1.1\r\n"));
			assert!(
				!header
					.to_ascii_lowercase()
					.contains("content-type: application/json")
			);
			socket
				.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
				.await
				.unwrap();
		});
		let event = tokio::time::timeout(
			Duration::from_secs(10),
			api.execute(Command::Typing {
				channel: model::Id(7),
			}),
		)
		.await
		.unwrap();
		assert!(matches!(event, Event::TypingSent(Ok(()))));
		server.await.unwrap();
		client_core::network_bypass::publish(previous_route, true);
	}
	#[tokio::test]
	async fn preloads_give_way_to_clicks_instead_of_waiting() {
		let api = DiscordApi::new(Arc::new(
			SessionSecret::from_owner_input("SYNTHETIC_PRELOAD_TOKEN".into()).unwrap(),
		))
		.unwrap();
		let preload = || {
			Command::Prefetch(Box::new(Command::History {
				channel: model::Id(21),
				before: None,
				after: None,
				request: 1 << 63,
			}))
		};
		let gave_way = |event: Event| {
			matches!(
				event,
				Event::Failure(Failure::Capacity)
					| Event::HistoryFailed {
						failure: Failure::Capacity,
						..
					}
			)
		};
		// During a service cooldown a preload fails at once instead of waiting it out.
		*api.cooldown.lock().await = Instant::now() + Duration::from_secs(30);
		let event = tokio::time::timeout(Duration::from_secs(1), api.execute(preload()))
			.await
			.expect("a preload never waits for the cooldown");
		assert!(gave_way(event));
		// Without spare permits it leaves the remaining ones to requests the user waits for.
		*api.cooldown.lock().await = Instant::now();
		let _held = api.requests.acquire_many(2).await.unwrap();
		let event = tokio::time::timeout(Duration::from_secs(1), api.execute(preload()))
			.await
			.expect("a preload never waits for a permit");
		assert!(gave_way(event));
		assert_eq!(api.requests.available_permits(), FOREGROUND_PERMITS);
	}
	#[tokio::test]
	async fn guild_creation_posts_once_and_waits_for_gateway_state() {
		use tokio::{
			io::{AsyncReadExt, AsyncWriteExt},
			net::TcpListener,
		};
		let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let mut api = DiscordApi::new(Arc::new(
			SessionSecret::from_owner_input("SYNTHETIC_GUILD_CREATE_TOKEN".into()).unwrap(),
		))
		.unwrap();
		api.base = format!("http://{}", listener.local_addr().unwrap());
		let server = tokio::spawn(async move {
			let (mut stream, _) = listener.accept().await.unwrap();
			let mut bytes = Vec::new();
			loop {
				let mut chunk = [0; 1024];
				let count = stream.read(&mut chunk).await.unwrap();
				assert!(count > 0);
				bytes.extend_from_slice(&chunk[..count]);
				let Some(headers_end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") else {
					continue;
				};
				let headers = std::str::from_utf8(&bytes[..headers_end]).unwrap();
				let length = headers
					.lines()
					.find_map(|line| {
						line.to_ascii_lowercase()
							.strip_prefix("content-length: ")
							.and_then(|value| value.parse::<usize>().ok())
					})
					.unwrap();
				if bytes.len() >= headers_end + 4 + length {
					assert!(headers.starts_with("POST /guilds HTTP/1.1"));
					let body: serde_json::Value =
						serde_json::from_slice(&bytes[headers_end + 4..headers_end + 4 + length])
							.unwrap();
					assert_eq!(
						body,
						serde_json::json!({
							"name": "Synthetic server",
							"icon": null,
							"system_channel_id": null,
							"channels": [],
							"guild_template_code": "2TffvPucqHkN",
						})
					);
					break;
				}
			}
			let body = r#"{"id":"42","name":"Synthetic server"}"#;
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
		let mut state = client_core::State {
			auth: client_core::auth::AuthState::Authenticated,
			gateway_connected: true,
			..Default::default()
		};
		let command = state
			.create_guild("  Synthetic server  ".into(), None)
			.unwrap();
		let event = api.execute(command).await;
		assert!(matches!(
			event,
			Event::GuildCreated {
				result: Ok(model::Id(42)),
				..
			}
		));
		state.apply(client_core::Envelope {
			generation: state.generation,
			event,
		});
		assert_eq!(state.guild_creation.result, Some(Ok(model::Id(42))));
		assert!(state.guild(model::Id(42)).is_none());
		server.await.unwrap();
	}
	#[tokio::test]
	async fn invite_captcha_preserves_fatal_auth_and_malformed_challenges() {
		{
			assert_eq!(invite_captcha(br#"{"captcha_service":"hcaptcha","captcha_sitekey":"synthetic-sitekey","captcha_rqdata":"escaped\/data"}"#).unwrap().rqdata(), Some("escaped/data"));
			for (status, code, service) in [
				("403 Forbidden", 0, "hcaptcha"),
				("400 Bad Request", 60003, "hcaptcha"),
				("400 Bad Request", 50014, "hcaptcha"),
				("400 Bad Request", 0, "unsupported"),
			] {
				let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
				let mut api = DiscordApi::new(Arc::new(
					SessionSecret::from_owner_input("SYNTHETIC_INVITE_OWNER_TOKEN".into()).unwrap(),
				))
				.unwrap();
				api.base = format!("http://{}", listener.local_addr().unwrap());
				let server = tokio::spawn(async move {
					let (mut stream, _) = listener.accept().await.unwrap();
					let mut buffer = [0; 4096];
					assert!(stream.read(&mut buffer).await.unwrap() > 0);
					let body = serde_json::json!({"code":code,"captcha_key":["required"],"captcha_service":service,"captcha_sitekey":"synthetic-sitekey"}).to_string();
					stream
						.write_all(
							format!(
								"HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
								body.len()
							)
							.as_bytes(),
						)
						.await
						.unwrap();
				});
				let event = api
					.execute(Command::JoinInvite {
						code: "synthetic".into(),
						request: 1,
						captcha: None,
					})
					.await;
				if matches!(code, 60003 | 50014) {
					assert!(matches!(
						event,
						Event::JoinInvite {
							result: Err(Failure::Challenged),
							..
						}
					));
					assert!(api.stopped());
				} else {
					if service == "hcaptcha" {
						assert!(matches!(event, Event::InviteChallenge { .. }));
					} else {
						assert!(matches!(
							event,
							Event::JoinInvite {
								result: Err(Failure::ProtocolAt(_)),
								..
							}
						));
					}
					assert!(!api.stopped());
				}
				server.await.unwrap();
			}
			assert!(
				invite_captcha(
					br#"{"captcha_service":"hcaptcha","captcha_sitekey":"bad/sitekey"}"#
				)
				.is_none()
			);
		}
		{
			let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_INVITE_OWNER_TOKEN".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{}", listener.local_addr().unwrap());
			let server = tokio::spawn(async move {
				for attempt in 0..3 {
					let (mut stream, _) = listener.accept().await.unwrap();
					let mut bytes = Vec::new();
					while !bytes.windows(4).any(|w| w == b"\r\n\r\n") {
						let mut buf = [0; 1024];
						let n = stream.read(&mut buf).await.unwrap();
						assert!(n > 0);
						bytes.extend_from_slice(&buf[..n]);
						assert!(bytes.len() < 16384);
					}
					let request = std::str::from_utf8(&bytes).unwrap();
					assert!(request.starts_with("POST /invites/synthetic HTTP/1.1"));
					assert_eq!(
						request.contains("x-captcha-key: synthetic-solution"),
						attempt == 1
					);
					assert_eq!(
						request.contains("x-captcha-rqtoken: synthetic-rqtoken"),
						attempt == 1
					);
					assert_eq!(
						request.contains("x-captcha-session-id: synthetic-session"),
						attempt == 1
					);
					let (status, body) = match attempt {
						0 => (
							"400 Bad Request",
							r#"{"captcha_key":["required"],"captcha_service":"hcaptcha","captcha_sitekey":"synthetic-sitekey","captcha_rqdata":"synthetic-rqdata","captcha_rqtoken":"synthetic-rqtoken","captcha_session_id":"synthetic-session"}"#,
						),
						1 => ("200 OK", r#"{"guild":{"id":"2","name":"Synthetic"}}"#),
						_ => (
							"400 Bad Request",
							r#"{"captcha_key":["required"],"captcha_service":"unsupported"}"#,
						),
					};
					stream
						.write_all(
							format!(
								"HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
								body.len()
							)
							.as_bytes(),
						)
						.await
						.unwrap();
				}
			});
			let mut state = client_core::State {
				auth: client_core::auth::AuthState::Authenticated,
				gateway_connected: true,
				..Default::default()
			};
			state.invites.insert(
				"synthetic".into(),
				(
					std::time::Instant::now(),
					Some(Ok(model::InvitePreview {
						guild: Some(model::Id(2)),
						about: None,
						guild_icon: None,
						voice_channel: None,
						channel: None,
						embed: Default::default(),
					})),
				),
			);
			let event = api
				.execute(state.join_invite("synthetic".into()).unwrap())
				.await;
			assert!(matches!(event, Event::InviteChallenge { .. }));
			assert!(!api.stopped());
			state.apply(client_core::Envelope {
				generation: state.generation,
				event,
			});
			let request = state.invite_challenge().unwrap().0;
			let command = state
				.resume_invite_challenge(
					request,
					client_core::captcha::Solution::new("synthetic-solution".into()).unwrap(),
				)
				.unwrap();
			assert!(matches!(
				api.execute(command).await,
				Event::JoinInvite {
					result: Ok(model::JoinedTarget::Guild(model::Id(2))),
					..
				}
			));
			assert!(!api.stopped());
			assert!(matches!(
				api.execute(Command::JoinInvite {
					code: "synthetic".into(),
					request: 99,
					captcha: None
				})
				.await,
				Event::JoinInvite {
					result: Err(Failure::ProtocolAt(_)),
					..
				}
			));
			assert!(!api.stopped());
			server.await.unwrap();
		}
	}
	use tokio::{
		io::{AsyncReadExt, AsyncWriteExt},
		net::TcpListener,
	};
	/// Trending merges both unofficial routes; synthetic replies only, no live service.
	#[tokio::test]
	async fn trending_gifs_load_categories_and_the_full_grid() {
		tokio::time::timeout(Duration::from_secs(10), async {
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_GIF_TOKEN".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{}", listener.local_addr().unwrap());
			let gif = |id: &str| {
				format!(
					r#"{{"id":"{id}","title":"Synthetic","url":"https://klipy.com/gifs/synthetic-{id}","gif_src":"https://static.klipy.com/s/{id}.webp","width":320,"height":240,"preview":"https://static.klipy.com/s/{id}.gif"}}"#
				)
			};
			let categories = format!(
				r#"{{"categories":[{{"name":"happy","src":"https://static.klipy.com/c/happy.gif"}}],"gifs":[{}]}}"#,
				gif("sample")
			);
			let grid = format!("[{},{},{}]", gif("t1"), gif("t2"), gif("t3"));
			let server = tokio::spawn(async move {
				let mut paths = Vec::new();
				for _ in 0..2 {
					let (mut socket, _) = listener.accept().await.unwrap();
					let mut request = Vec::new();
					while !request.windows(4).any(|w| w == b"\r\n\r\n") {
						let mut bytes = [0; 1024];
						let n = socket.read(&mut bytes).await.unwrap();
						assert!(n > 0 && request.len() < 4096);
						request.extend_from_slice(&bytes[..n]);
					}
					let request = String::from_utf8(request).unwrap();
					let path = request.split(' ').nth(1).unwrap().to_owned();
					assert!(
						path.contains("provider=klipy")
							&& path.contains("locale=en-US")
							&& path.contains("media_format=tinygif"),
						"{path}"
					);
					let body = if path.starts_with("/gifs/trending-gifs?") {
						&grid
					} else {
						assert!(path.starts_with("/gifs/trending?"), "{path}");
						&categories
					};
					socket
						.write_all(
							format!(
								"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
								body.len()
							)
							.as_bytes(),
						)
						.await
						.unwrap();
					paths.push(path);
				}
				paths
			});
			let page = api.gifs(None).await.unwrap();
			assert_eq!(
				page.gifs
					.iter()
					.map(|gif| gif.id.as_str())
					.collect::<Vec<_>>(),
				["t1", "t2", "t3"]
			);
			assert_eq!(page.categories.len(), 1);
			let mut paths = server.await.unwrap();
			paths.sort();
			assert!(paths[0].starts_with("/gifs/trending-gifs?limit="));
			assert!(paths[1].starts_with("/gifs/trending?"));
		})
		.await
		.unwrap();
	}
	#[tokio::test]
	async fn single_message_delete_confirms_only_success_and_never_retries_ambiguity() {
		{
			use model::Id;
			tokio::time::timeout(Duration::from_secs(10), async {
				let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
				let mut api = DiscordApi::new(Arc::new(
					SessionSecret::from_owner_input("SYNTHETIC_DELETE_TOKEN".into()).unwrap(),
				))
				.unwrap();
				api.base = format!("http://{}", listener.local_addr().unwrap());
				let server = tokio::spawn(async move {
					for status in [
						"204 No Content",
						"403 Forbidden",
						"500 Internal Server Error",
					] {
						let (mut socket, _) = listener.accept().await.unwrap();
						let mut request = Vec::new();
						loop {
							let mut bytes = [0; 1024];
							let n = socket.read(&mut bytes).await.unwrap();
							assert!(n > 0);
							request.extend_from_slice(&bytes[..n]);
							assert!(request.len() < 4096);
							if request.windows(4).any(|w| w == b"\r\n\r\n") {
								break;
							}
						}
						let request = std::str::from_utf8(&request).unwrap();
						assert!(
							request.starts_with("DELETE /channels/20/messages/100 HTTP/1.1\r\n")
						);
						assert!(request.contains("SYNTHETIC_DELETE_TOKEN"));
						socket
							.write_all(
								format!(
									"HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
								)
								.as_bytes(),
							)
							.await
							.unwrap();
					}
				});
				let command = || Command::Delete {
					channel: Id(20),
					message: Id(100),
				};
				assert!(matches!(
					api.execute(command()).await,
					Event::Delete {
						channel: Id(20),
						id: Id(100)
					}
				));
				assert!(matches!(
					api.execute(command()).await,
					Event::Unavailable(Id(20))
				));
				assert!(matches!(
					api.execute(command()).await,
					Event::Failure(Failure::Ambiguous)
				));
				server.await.unwrap();
			})
			.await
			.unwrap();
		}
		{
			tokio::time::timeout(Duration::from_secs(5), async {
				let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
				let mut api = DiscordApi::new(Arc::new(
					SessionSecret::from_owner_input("SYNTHETIC_SEND_TOKEN".into()).unwrap(),
				))
				.unwrap();
				api.base = format!("http://{}", listener.local_addr().unwrap());
				let server = tokio::spawn(async move {
					for channel in [2, 9] {
						let (mut socket, _) = listener.accept().await.unwrap();
						let mut request = Vec::new();
						loop {
							let mut bytes = [0; 1024];
							let count = socket.read(&mut bytes).await.unwrap();
							assert!(count > 0);
							request.extend_from_slice(&bytes[..count]);
							assert!(request.len() < 4096);
							if request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
								break;
							}
						}
						assert!(request.starts_with(b"POST /channels/2/messages HTTP/1.1\r\n"));
						let body = serde_json::json!({
							"id":"100", "channel_id":channel.to_string(),
							"author":{"id":"1","username":"Synthetic"},
							"type":19, "content":"Synthetic reply", "nonce":"local",
							"message_reference":{"type":0,"channel_id":channel.to_string(),"message_id":"50"},
							"referenced_message":null,
						})
						.to_string();
						socket
							.write_all(
								format!(
									"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
									body.len(),
								)
								.as_bytes(),
							)
							.await
							.unwrap();
					}
				});
				for accepted in [true, false] {
					let Event::SendResult { nonce, result } = api
						.execute(Command::Send {
							sticker: None,
							channel: model::Id(2),
							content: "Synthetic reply".into(),
							nonce: "local".into(),
							reply: Some(Reply::to(model::Id(50))),
						})
						.await
					else {
						panic!("send response");
					};
					assert_eq!(nonce, "local");
					if accepted {
						let message = result.unwrap();
						assert_eq!(message.channel, model::Id(2));
						assert!(message.reply_deleted);
					} else {
						assert!(matches!(result, Err(Failure::Ambiguous)));
					}
				}
				server.await.unwrap();
				assert!(!api.stopped());
			})
			.await
			.unwrap();
		}
	}
	#[tokio::test]
	async fn clear_embeds_patches_suppress_flag_and_returns_edited_message() {
		use tokio::{
			io::{AsyncReadExt, AsyncWriteExt},
			net::TcpListener,
		};
		tokio::time::timeout(Duration::from_secs(10), async {
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_CLEAR_EMBEDS_TOKEN".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{}", listener.local_addr().unwrap());
			let server = tokio::spawn(async move {
				let (mut socket, _) = listener.accept().await.unwrap();
				let mut request = Vec::new();
				loop {
					let mut bytes = [0; 1024];
					let count = socket.read(&mut bytes).await.unwrap();
					assert!(count > 0);
					request.extend_from_slice(&bytes[..count]);
					assert!(request.len() < 4096);
					let Some(headers_end) = request.windows(4).position(|w| w == b"\r\n\r\n") else {
						continue;
					};
					let headers = std::str::from_utf8(&request[..headers_end]).unwrap();
					let length = headers
						.lines()
						.find_map(|line| {
							line.to_ascii_lowercase()
								.strip_prefix("content-length: ")
								.and_then(|value| value.parse::<usize>().ok())
						})
						.unwrap();
					if request.len() >= headers_end + 4 + length {
						assert!(
							headers.starts_with("PATCH /channels/20/messages/100 HTTP/1.1\r\n")
						);
						assert_eq!(
							&request[headers_end + 4..headers_end + 4 + length],
							br#"{"flags":36}"#
						);
						break;
					}
				}
				let body = r#"{"id":"100","channel_id":"20","author":{"id":"1","username":"Synthetic"},"content":"https://example.invalid","flags":36,"embeds":[]}"#;
				socket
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
			let event = api
				.execute(Command::ClearEmbeds {
					request: 7,
					channel: model::Id(20),
					message: model::Id(100),
					// HAS_THREAD (32) already set on the message, plus SUPPRESS_EMBEDS.
					flags: 36,
				})
				.await;
			assert!(matches!(
				&event,
				Event::Edited {
					request: 7,
					channel: model::Id(20),
					message: model::Id(100),
					result: Ok(updated),
				} if updated.flags == 36 && updated.embeds_suppressed && updated.embeds.is_empty()
			));
			server.await.unwrap();
		})
		.await
		.unwrap();
	}
	#[tokio::test]
	async fn history_after_includes_zero_and_rejects_combined_cursors() {
		{
			use model::Id;
			tokio::time::timeout(Duration::from_secs(10), async {
				let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
				let mut api = DiscordApi::new(Arc::new(
					SessionSecret::from_owner_input("SYNTHETIC_HISTORY_TOKEN".into()).unwrap(),
				))
				.unwrap();
				api.base = format!("http://{}", listener.local_addr().unwrap());
				let server = tokio::spawn(async move {
					for (cursor, ids) in [
						("after=0", vec![2, 1]),
						("after=9", vec![11, 10]),
						("before=9", vec![8, 7]),
						("after=99", (100..151).collect()),
					] {
						let (mut socket, _) = listener.accept().await.unwrap();
						let mut request = Vec::new();
						loop {
							let mut buffer = [0; 1024];
							let n = socket.read(&mut buffer).await.unwrap();
							assert!(n > 0);
							request.extend_from_slice(&buffer[..n]);
							assert!(request.len() < 4096);
							if request.windows(4).any(|w| w == b"\r\n\r\n") {
								break;
							}
						}
						assert!(std::str::from_utf8(&request).unwrap().starts_with(&format!(
							"GET /channels/1/messages?limit=50&{cursor} HTTP/1.1\r\n"
						),));
						let body = serde_json::to_string(
							&ids.into_iter()
								.map(|id| {
									serde_json::json!({
										"id": id.to_string(), "channel_id": "1", "author": {"id":"3","username":"Synthetic"},
										"content":"Synthetic history",
									})
								})
								.collect::<Vec<_>>(),
						)
						.unwrap();
						socket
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
				assert!(matches!(
					api.execute(Command::History {
						channel: Id(1),
						before: Some(Id(9)),
						after: Some(Id(0)),
						request: 1,
					})
					.await,
					Event::Failure(Failure::Protocol)
				));
				for (before, after, first) in [
					(None, Some(Id(0)), Id(2)),
					(None, Some(Id(9)), Id(11)),
					(Some(Id(9)), None, Id(8)),
				] {
					let Event::History {
						channel,
						request,
						older,
						messages,
					} = api
						.execute(Command::History {
							channel: Id(1),
							before,
							after,
							request: 7,
						})
						.await
					else {
						panic!("expected bounded history page");
					};
					assert_eq!((channel, request, older), (Id(1), 7, before.is_some()));
					assert_eq!(messages.len(), 2);
					assert_eq!(messages[0].id, first);
				}
				assert!(matches!(
					api.execute(Command::History {
						channel: Id(1),
						before: None,
						after: Some(Id(99)),
						request: 8,
					})
					.await,
					Event::Failure(Failure::Capacity)
				));
				server.await.unwrap();
			})
			.await
			.unwrap();
		}
		{
			use model::Id;
			tokio::time::timeout(Duration::from_secs(10), async {
				let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
				let mut api = DiscordApi::new(Arc::new(
					SessionSecret::from_owner_input("SYNTHETIC_READ_TOKEN".into()).unwrap(),
				))
				.unwrap();
				api.base = format!("http://{}", listener.local_addr().unwrap());
				let server = tokio::spawn(async move {
					for (expected, body) in [
						(None, r#"{"token":"synthetic-ack"}"#),
						(Some("synthetic-ack"), r#"{"token":null}"#),
						(None, "invalid"),
					] {
						let (mut socket, _) = listener.accept().await.unwrap();
						let mut request = Vec::new();
						let payload = loop {
							let mut bytes = [0; 1024];
							let n = socket.read(&mut bytes).await.unwrap();
							assert!(n > 0);
							request.extend_from_slice(&bytes[..n]);
							assert!(request.len() < 4096);
							if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
								let header = std::str::from_utf8(&request[..end]).unwrap();
								assert!(
									header.starts_with(
										"POST /channels/1/messages/2/ack HTTP/1.1\r\n"
									)
								);
								let length: usize = header
									.lines()
									.find_map(|line| {
										line.to_ascii_lowercase()
											.strip_prefix("content-length: ")
											.map(str::to_owned)
									})
									.unwrap()
									.parse()
									.unwrap();
								if request.len() >= end + 4 + length {
									break serde_json::from_slice::<serde_json::Value>(
										&request[end + 4..end + 4 + length],
									)
									.unwrap();
								}
							}
						};
						assert_eq!(
							payload,
							serde_json::json!({"manual":false,"token":expected})
						);
						socket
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
				for (request, expected) in [(1, Ok(())), (2, Ok(())), (3, Err(Failure::Ambiguous))]
				{
					let Event::ReadState(client_core::read_state::Event::Result {
						channel,
						message,
						request: actual,
						result,
					}) = api
						.execute(Command::MarkRead {
							channel: Id(1),
							message: Id(2),
							request,
							manual: false,
							mention_count: None,
						})
						.await
					else {
						panic!()
					};
					assert_eq!((channel, message, actual), (Id(1), Id(2), request));
					assert_eq!(result, expected);
				}
				server.await.unwrap();
			})
			.await
			.unwrap();
		}
	}
	#[tokio::test]
	async fn search_routes_are_encoded_scoped_and_indexing_never_auto_retries() {
		use client_core::search::Outcome;
		use model::Id;
		tokio::time::timeout(Duration::from_secs(10),async {
            let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut api=DiscordApi::new(Arc::new(SessionSecret::from_owner_input("SYNTHETIC_SEARCH_TOKEN".into()).unwrap())).unwrap();
            api.base=format!("http://{}",listener.local_addr().unwrap());
            let server=tokio::spawn(async move {
                for (route,status,body) in [
                    ("/guilds/2/messages/search?content=%78%26%23%3F%2E%2E&limit=25&sort_by=timestamp&sort_order=desc","200 OK",r#"{"messages":[[{"id":"9","channel_id":"1","author":{"id":"3","username":"Synthetic"},"content":"match"}]],"total_results":1}"#),
                    ("/channels/1/messages/search?content=%78&limit=25&sort_by=timestamp&sort_order=asc&min_id=9","200 OK",r#"{"messages":[[{"id":"10","channel_id":"1","author":{"id":"3","username":"Synthetic"},"content":"next"}]],"total_results":2}"#),
                    ("/guilds/2/messages/search?content=%78&limit=25&sort_by=timestamp&sort_order=desc&max_id=8&offset=25","200 OK",r#"{"messages":[],"total_results":50}"#),
                    ("/channels/1/messages/search?content=%78&limit=25&sort_by=timestamp&sort_order=desc&offset=9975","200 OK",r#"{"messages":[],"total_results":10000}"#),
                    ("/channels/1/messages/search?content=%78&limit=25&sort_by=timestamp&sort_order=desc&max_id=9&offset=25","200 OK",r#"{"messages":[[{"id":"9","channel_id":"1","author":{"id":"3","username":"Synthetic"},"content":"outside filter"}]],"total_results":50}"#),
                    ("/channels/1/messages/search?content=%78&limit=25&sort_by=timestamp&sort_order=desc","403 Forbidden",r#"{"code":50001}"#),
                    ("/channels/1/messages/pins?limit=25","200 OK",r#"{"items":[{"pinned_at":"2026-09-10T12:00:00Z","message":{"id":"9","channel_id":"1","author":{"id":"3","username":"Synthetic"},"content":"pin"}}],"has_more":true}"#),
                    ("/channels/1/messages/pins?limit=25&before=%32%30%32%36%2D%30%39%2D%31%30%54%31%32%3A%30%30%3A%30%30%5A","200 OK",r#"{"items":[{"pinned_at":"2026-09-10T11:00:00Z","message":{"id":"99","channel_id":"1","author":{"id":"3","username":"Synthetic"},"content":"older pin, newer message"}}],"has_more":false}"#),
                    ("/channels/1/messages/pins?limit=25&before=%32%30%32%36%2D%30%39%2D%31%30%54%31%32%3A%30%30%3A%30%30%5A","200 OK",r#"{"items":[{"pinned_at":"2026-09-10T12:00:00Z","message":{"id":"99","channel_id":"1","author":{"id":"3","username":"Synthetic"}}}],"has_more":true}"#),
                    ("/channels/1/messages/pins?limit=25","403 Forbidden",r#"{"code":50001}"#),
                    ("/channels/1/messages/search?content=%78&limit=25&sort_by=timestamp&sort_order=desc","202 Accepted",r#"{"code":110000,"retry_after":1}"#),
                ] {
                    let (mut socket,_)=listener.accept().await.unwrap();let mut request=Vec::new();
                    loop {let mut buffer=[0;1024];let n=socket.read(&mut buffer).await.unwrap();assert!(n>0);request.extend_from_slice(&buffer[..n]);assert!(request.len()<4096);if request.windows(4).any(|w|w==b"\r\n\r\n") {break;}}
                    let text=std::str::from_utf8(&request).unwrap();
                    assert!(text.starts_with(&format!("GET {route} HTTP/1.1\r\n")));
                    assert!(text.contains("SYNTHETIC_SEARCH_TOKEN"));
                    socket.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
                }
            });
            let Event::Search {channel:Id(1),request:8,result:Ok(Outcome::Page(page))}=api.execute(Command::Search {channel:Id(1),guild:Some(Id(2)),query:"x&#?..".into(),before:None,offset:0,oldest:false,request:8}).await else {panic!()};
            assert_eq!(page.hits[0].id,Id(9));
            // Oldest first, the cursor is a lower bound: the next page holds newer IDs.
            assert!(matches!(api.search(Id(1),None,"x",Some(Id(9)),0,true).await,Ok(Outcome::Page(p)) if p.hits.len()==1 && p.hits[0].id==Id(10)));
            assert!(matches!(api.search(Id(1),Some(Id(2)),"x before_id:8",Some(Id(9)),25,false).await,Ok(Outcome::Page(p)) if p.total == 50));
            assert!(matches!(api.search(Id(1),None,"x",None,9975,false).await,Ok(Outcome::Page(p)) if p.total == 10000));
            assert!(matches!(api.search(Id(1),None,"x before_id:9",None,25,false).await,Err(Failure::Protocol)));
            assert!(matches!(api.search(Id(1),None,"x",None,9976,false).await,Err(Failure::Protocol)));
            assert!(matches!(api.search(Id(1),None,"x",None,0,false).await,Err(Failure::Forbidden)));
            let Event::Search { channel:Id(1),request:9,result:Ok(Outcome::Pins(page)) } = api.execute(Command::Pins { channel:Id(1),before:None,request:9 }).await else {panic!()};
            assert!(page.hits[0].id == Id(9) && page.partial);
            let cursor = page.pin_cursor.unwrap();
            assert!(matches!(api.pins(Id(1),Some(cursor)).await,Ok(Outcome::Pins(p)) if p.hits[0].id == Id(99) && p.pin_cursor.is_none() && !p.partial));
            assert!(matches!(api.pins(Id(1),Some(cursor)).await,Err(Failure::Protocol)));
            assert!(matches!(api.pins(Id(1),Some(i128::MAX)).await,Err(Failure::Protocol)));
            assert!(matches!(api.pins(Id(1),None).await,Err(Failure::Forbidden)));
            assert!(matches!(api.search(Id(1),None,"x",None,0,false).await,Ok(Outcome::Indexing)));
            assert!(*api.cooldown.lock().await>Instant::now());
            server.await.unwrap();
        }).await.unwrap();
	}
	#[tokio::test]
	async fn reaction_routes_encode_one_component_and_read_back_scoped_counts() {
		{
			use client_core::reactions::{Command as R, Event as E};
			use model::{Id, ReactionEmoji};
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_REACTION_TOKEN".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{}", listener.local_addr().unwrap());
			let server = tokio::spawn(async move {
				for (expected, body) in [
					(
						"PUT /channels/1/messages/2/reactions/%F0%9F%91%8D/@me",
						None,
					),
					(
						"DELETE /channels/1/messages/2/reactions/%61%2F%62%3A%33/@me",
						None,
					),
					(
						"GET /channels/1/messages?limit=1&around=2",
						Some(
							r#"[{"id":"2","channel_id":"1","author":{"id":"4","username":"Synthetic"},"reactions":[{"emoji":{"id":null,"name":"x"},"count":2,"me":true}]}]"#,
						),
					),
					(
						"GET /channels/1/messages?limit=1&around=2",
						Some(
							r#"[{"id":"9","channel_id":"1","author":{"id":"4","username":"Synthetic"}}]"#,
						),
					),
					(
						"GET /channels/1/messages?limit=1&around=2",
						Some(
							r#"[{"id":"2","channel_id":"9","author":{"id":"4","username":"Synthetic"}}]"#,
						),
					),
					("GET /channels/1/messages?limit=1&around=2", Some("[]")),
					(
						"GET /channels/1/messages?limit=1&around=2",
						Some(
							r#"[{"id":"2","channel_id":"1","author":{"id":"4","username":"Synthetic"}},{"id":"3","channel_id":"1","author":{"id":"4","username":"Synthetic"}}]"#,
						),
					),
					(
						"GET /channels/1/messages?limit=1&around=2",
						Some(
							r#"{"id":"2","channel_id":"1","author":{"id":"4","username":"Synthetic"}}"#,
						),
					),
				] {
					let (mut socket, _) = listener.accept().await.unwrap();
					let mut request = vec![];
					loop {
						let mut bytes = [0; 1024];
						let n = socket.read(&mut bytes).await.unwrap();
						assert!(n > 0);
						request.extend_from_slice(&bytes[..n]);
						assert!(request.len() < 4096);
						if request.windows(4).any(|w| w == b"\r\n\r\n") {
							break;
						}
					}
					let request = std::str::from_utf8(&request).unwrap();
					assert!(
						request.starts_with(&format!("{expected} HTTP/1.1\r\n")),
						"{request}"
					);
					assert!(request.contains("SYNTHETIC_REACTION_TOKEN"));
					let response = match body {
						Some(body) => format!(
							"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
							body.len()
						),
						None => "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".into(),
					};
					socket.write_all(response.as_bytes()).await.unwrap();
				}
			});
			for (emoji, add) in [
				(
					ReactionEmoji {
						id: None,
						name: Some("👍".into()),
					},
					true,
				),
				(
					ReactionEmoji {
						id: Some(Id(3)),
						name: Some("a/b".into()),
					},
					false,
				),
			] {
				assert!(matches!(
					api.execute(Command::Reactions(R::Set {
						channel: Id(1),
						message: Id(2),
						emoji,
						add,
						request: 1
					}))
					.await,
					Event::Reactions(E::Written { result: Ok(()), .. })
				));
			}
			let read = || {
				Command::Reactions(R::Read {
					channel: Id(1),
					message: Id(2),
					request: 2,
				})
			};
			assert!(
				matches!(api.execute(read()).await,Event::Reactions(E::Read{result:Ok(r),..}) if r.len()==1 && r[0].count==2 && r[0].me)
			);
			// Missing/deleted targets and neighbors cannot overwrite the selected message.
			for _ in 0..5 {
				assert!(matches!(
					api.execute(read()).await,
					Event::Reactions(E::Read {
						result: Err(Failure::Protocol),
						..
					})
				));
			}
			server.await.unwrap();
			assert!(
				reaction_path(
					Id(1),
					Id(2),
					&ReactionEmoji {
						id: None,
						name: None
					}
				)
				.is_none()
			);
		}
		{
			assert_eq!(
				reaction_users_path(
					model::Id(1),
					model::Id(2),
					&model::ReactionEmoji {
						id: Some(model::Id(3)),
						name: Some("a/b".into()),
					},
					Some(model::Id(4)),
				)
				.as_deref(),
				Some("/channels/1/messages/2/reactions/%61%2F%62%3A%33?limit=100&after=4")
			);
		}
	}

	#[tokio::test]
	async fn sticker_send_writes_one_id_and_preserves_reply() {
		tokio::time::timeout(Duration::from_secs(5), async {
            let listener=TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut api=DiscordApi::new(Arc::new(SessionSecret::from_owner_input("SYNTHETIC_STICKER_TOKEN".into()).unwrap())).unwrap();
            api.base=format!("http://{}",listener.local_addr().unwrap());
            let server=tokio::spawn(async move {
                let (mut socket,_)=listener.accept().await.unwrap();
                let mut request=Vec::new();
                loop {
                    let mut bytes=[0;1024];let n=socket.read(&mut bytes).await.unwrap();assert!(n>0);request.extend_from_slice(&bytes[..n]);assert!(request.len()<4096);
                    if let Some(end)=request.windows(4).position(|w|w==b"\r\n\r\n") {
                        let headers=String::from_utf8_lossy(&request[..end]);
                        let length:usize=headers.lines().find_map(|line|line.to_ascii_lowercase().strip_prefix("content-length: ").map(str::to_owned)).unwrap().parse().unwrap();
                        if request.len()>=end+4+length {
                            assert!(headers.starts_with("POST /channels/2/messages HTTP/1.1"));
                            let body:serde_json::Value=serde_json::from_slice(&request[end+4..]).unwrap();
                            assert_eq!(body["sticker_ids"],serde_json::json!(["9"]));assert_eq!(body["content"],"");assert_eq!(body["message_reference"]["message_id"],"50");break;
                        }
                    }
                }
                let body=r#"{"id":"100","channel_id":"2","author":{"id":"1","username":"Synthetic"},"content":"","nonce":"local","sticker_items":[{"id":"9","name":"Wave","format_type":1}]}"#;
                socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
            });
            let result=api.execute(Command::Send{channel:model::Id(2),content:String::new(),nonce:"local".into(),reply:Some(Reply::to(model::Id(50))),sticker:Some(model::Id(9))}).await;
            assert!(matches!(result,Event::SendResult{result:Ok(message),..} if message.sticker_items.len()==1));
            server.await.unwrap();
        }).await.unwrap();
	}
	#[tokio::test]
	async fn optional_badge_capacity_preserves_profiles_but_expiry_ends_session() {
		tokio::time::timeout(Duration::from_secs(5), async {
			for case in 0..3 {
				let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
				let mut api = DiscordApi::new(Arc::new(
					SessionSecret::from_owner_input("SYNTHETIC_BADGE_TOKEN".into()).unwrap(),
				))
				.unwrap();
				api.base = format!("http://{}", listener.local_addr().unwrap());
				let server = tokio::spawn(async move {
					let (mut stream, _) = listener.accept().await.unwrap();
					let mut buffer = [0; 4096];
					let n = stream.read(&mut buffer).await.unwrap();
					assert!(std::str::from_utf8(&buffer[..n]).unwrap().starts_with("GET /users/5/profile?"));
					let body = r#"{"user":{"id":"5","username":"Synthetic"},"badges":[{"id":"premium","description":"Subscriber"}]}"#;
					stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
					let (mut stream, _) = listener.accept().await.unwrap();
					let n = stream.read(&mut buffer).await.unwrap();
					assert!(std::str::from_utf8(&buffer[..n]).unwrap().starts_with("GET /users/5/badges HTTP/1.1"));
					let header = match case {
						0 => format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", discord_protocol::badges::MAX_CATALOG_WIRE + 1),
						1 => "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".into(),
						_ => "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
					};
					stream.write_all(header.as_bytes()).await.unwrap();
					if case == 1 {
						// The reader may close the socket as soon as the streaming bound is hit.
						let _ = stream.write_all(&vec![b' '; discord_protocol::badges::MAX_CATALOG_WIRE + 1]).await;
					}
				});
				let event = api.execute(Command::Profile {
					user: model::Id(5),
					guild: None,
					request: 1,
					with_mutuals: true,
					cosmetics: Default::default(),
				}).await;
				if case == 2 {
					assert!(matches!(event, Event::Profile { result: Err(Failure::Expired), .. }));
					assert!(api.stopped());
				} else {
					let Event::Profile { result: Ok(profile), .. } = event else {
						panic!("oversized optional catalog must preserve the profile");
					};
					assert!(profile.badge_catalog.is_none());
					assert_eq!(profile.badges.len(), 1);
					assert_eq!(profile.badges[0].id, "premium");
					assert!(!api.stopped());
				}
				server.await.unwrap();
			}
		}).await.unwrap();
	}

	#[tokio::test]
	async fn profiles_are_scoped_capped_and_do_not_block_message_writes() {
		let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let mut api = DiscordApi::new(Arc::new(
			SessionSecret::from_owner_input("SYNTHETIC_PROFILE_TOKEN".into()).unwrap(),
		))
		.unwrap();
		api.base = format!("http://{}", listener.local_addr().unwrap());
		let api = Arc::new(api);
		let started = Arc::new(tokio::sync::Notify::new());
		let release = Arc::new(tokio::sync::Notify::new());
		let server_started = started.clone();
		let server_release = release.clone();
		let server = tokio::spawn(async move {
			let (mut profile, _) = listener.accept().await.unwrap();
			let mut buffer = [0; 4096];
			let n = profile.read(&mut buffer).await.unwrap();
			let request = std::str::from_utf8(&buffer[..n]).unwrap();
			assert!(request.starts_with("GET /users/5/profile?with_mutual_guilds=true&with_mutual_friends=true&with_mutual_friends_count=false&guild_id=2 HTTP/1.1"));
			assert!(request.contains("SYNTHETIC_PROFILE_TOKEN"));
			let body = r#"{"user":{"id":"5","username":"Synthetic"},"user_profile":{"bio":"About","banner":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}"#;
			profile
				.write_all(
					format!(
						"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
						body.len()
					)
					.as_bytes(),
				)
				.await
				.unwrap();
			server_started.notify_one();
			let (mut write, _) = listener.accept().await.unwrap();
			let n = write.read(&mut buffer).await.unwrap();
			assert!(
				std::str::from_utf8(&buffer[..n])
					.unwrap()
					.starts_with("POST /channels/2/messages HTTP/1.1")
			);
			let sent = r#"{"id":"6","channel_id":"2","author":{"id":"1","username":"Synthetic"},"content":"Synthetic local test"}"#;
			write
				.write_all(
					format!(
						"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sent}",
						sent.len()
					)
					.as_bytes(),
				)
				.await
				.unwrap();
			server_release.notified().await;
			profile.write_all(body.as_bytes()).await.unwrap();
			// The optional badge catalog follows the profile body.
			let (mut catalog, _) = listener.accept().await.unwrap();
			let n = catalog.read(&mut buffer).await.unwrap();
			assert!(
				std::str::from_utf8(&buffer[..n])
					.unwrap()
					.starts_with("GET /users/5/badges HTTP/1.1")
			);
			let badges = r#"{"badges":[{"badge_id":18,"name":"Account Age","owned":true}]}"#;
			catalog
				.write_all(
					format!(
						"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{badges}",
						badges.len()
					)
					.as_bytes(),
				)
				.await
				.unwrap();
			for response in [
				format!(
					"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
					profile::MAX_PROFILE_WIRE + 1
				),
				{
					let body = r#"{"user":{"id":"7","username":"Wrong identity"}}"#;
					format!(
						"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
						body.len()
					)
				},
			] {
				let (mut stream, _) = listener.accept().await.unwrap();
				let _ = stream.read(&mut buffer).await.unwrap();
				stream.write_all(response.as_bytes()).await.unwrap();
			}
		});
		let profile_api = api.clone();
		let pending = tokio::spawn(async move {
			profile_api
				.execute(Command::Profile {
					user: model::Id(5),
					guild: Some(model::Id(2)),
					request: 9,
					with_mutuals: true,
					cosmetics: Default::default(),
				})
				.await
		});
		tokio::time::timeout(Duration::from_secs(2), started.notified())
			.await
			.unwrap();
		let sent = tokio::time::timeout(
			Duration::from_secs(2),
			api.execute(Command::Send {
				sticker: None,
				channel: model::Id(2),
				content: "Synthetic local test".into(),
				nonce: "local".into(),
				reply: None,
			}),
		)
		.await
		.unwrap();
		assert!(matches!(sent, Event::SendResult { result: Ok(_), .. }));
		release.notify_one();
		let Event::Profile {
			user: model::Id(5),
			guild: Some(model::Id(2)),
			request: 9,
			result: Ok(profile),
		} = pending.await.unwrap()
		else {
			panic!("profile expected");
		};
		assert_eq!(
			profile
				.badge_catalog
				.as_ref()
				.map(|catalog| catalog.badges.len()),
			Some(1)
		);
		assert!(matches!(
			api.execute(Command::Profile {
				user: model::Id(5),
				guild: None,
				request: 10,
				with_mutuals: true,
				cosmetics: Default::default(),
			})
			.await,
			Event::Profile {
				result: Err(Failure::Capacity),
				request: 10,
				..
			}
		));
		assert!(!api.stopped());
		assert!(matches!(
			api.execute(Command::Profile {
				user: model::Id(5),
				guild: None,
				request: 11,
				with_mutuals: true,
				cosmetics: Default::default(),
			})
			.await,
			Event::Profile {
				result: Err(Failure::Protocol),
				request: 11,
				..
			}
		));
		server.await.unwrap();
		assert_eq!(api.requests.available_permits(), 4);
	}
	#[tokio::test]
	async fn guild_scoped_profile_failure_falls_back_to_global_profile() {
		let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let mut api = DiscordApi::new(Arc::new(
			SessionSecret::from_owner_input("SYNTHETIC_FALLBACK_TOKEN".into()).unwrap(),
		))
		.unwrap();
		api.base = format!("http://{}", listener.local_addr().unwrap());
		let server = tokio::spawn(async move {
			let replies = [
				(
					"guild_id=2",
					"403 Forbidden",
					"{\"message\":\"Missing Permissions\",\"code\":50001}",
				),
				(
					"guilds=true&with_mutual_friends=true&with_mutual_friends_count=false HTTP/1.1",
					"200 OK",
					"{\"user\":{\"id\":\"5\",\"username\":\"Synthetic\"},\"user_profile\":{\"bio\":\"About\"},\"mutual_guilds\":null,\"mutual_friends\":null}",
				),
				("GET /users/5/badges", "404 Not Found", "{\"code\":0}"),
			];
			for (needle, status, body) in replies {
				let (mut stream, _) = listener.accept().await.unwrap();
				let mut buffer = [0; 4096];
				let n = stream.read(&mut buffer).await.unwrap();
				let request = std::str::from_utf8(&buffer[..n]).unwrap();
				assert!(request.contains(needle), "{request}");
				stream
					.write_all(
						format!(
							"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
							body.len()
						)
						.as_bytes(),
					)
					.await
					.unwrap();
			}
		});
		let event = api
			.execute(Command::Profile {
				user: model::Id(5),
				guild: Some(model::Id(2)),
				request: 3,
				with_mutuals: true,
				cosmetics: Default::default(),
			})
			.await;
		let Event::Profile {
			result: Ok(profile),
			..
		} = event
		else {
			panic!("global fallback profile expected");
		};
		assert_eq!(profile.user.id, model::Id(5));
		assert!(profile.guild.is_none());
		assert_eq!(profile.bio, "About");
		assert!(!profile.limited && !profile.edit_incomplete);
		server.await.unwrap();
	}
	#[tokio::test]
	async fn explicit_dm_ring_and_decline_use_only_scoped_routes() {
		let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let mut api = DiscordApi::new(Arc::new(
			SessionSecret::from_owner_input("SYNTHETIC_OWNER_TOKEN".into()).unwrap(),
		))
		.unwrap();
		api.base = format!("http://{}", listener.local_addr().unwrap());
		let server = tokio::spawn(async move {
			for (route, body) in [
				("ring", serde_json::json!({"recipients":null})),
				("stop-ringing", serde_json::json!({"recipients":["1"]})),
				("stop-ringing", serde_json::json!({})),
			] {
				let (mut stream, _) = listener.accept().await.unwrap();
				let mut bytes = vec![0; 4096];
				let n = stream.read(&mut bytes).await.unwrap();
				let text = std::str::from_utf8(&bytes[..n]).unwrap();
				assert!(text.starts_with(&format!("POST /channels/2/call/{route} HTTP/1.1")));
				let actual: serde_json::Value =
					serde_json::from_str(text.split_once("\r\n\r\n").unwrap().1).unwrap();
				assert_eq!(actual, body);
				stream.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
			}
		});
		api.ring_call(model::Id(2), None, false).await.unwrap();
		api.ring_call(model::Id(2), Some(model::Id(1)), true)
			.await
			.unwrap();
		api.ring_call(model::Id(2), None, true).await.unwrap();
		server.await.unwrap();
	}
	/// A forward is an ordinary message create on the wire, and a captcha answer to it fails
	/// locally: nothing may resend it as a text message without the reference.
	#[tokio::test]
	async fn forward_matches_a_message_create_and_a_captcha_never_resends_it() {
		let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let address = listener.local_addr().unwrap();
		let server = tokio::spawn(async move {
			let (mut socket, _) = listener.accept().await.unwrap();
			let mut request = Vec::new();
			let (header, body) = loop {
				let mut bytes = [0; 1024];
				let n = socket.read(&mut bytes).await.unwrap();
				assert!(n > 0 && request.len() < 8192);
				request.extend_from_slice(&bytes[..n]);
				let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") else {
					continue;
				};
				let header = String::from_utf8(request[..end].to_vec())
					.unwrap()
					.to_ascii_lowercase();
				let length: usize = header
					.lines()
					.find_map(|line| line.strip_prefix("content-length: "))
					.unwrap()
					.parse()
					.unwrap();
				if request.len() >= end + 4 + length {
					break (
						header,
						serde_json::from_slice::<serde_json::Value>(&request[end + 4..]).unwrap(),
					);
				}
			};
			let challenge = r#"{"captcha_key":["captcha-required"],"captcha_service":"hcaptcha","captcha_sitekey":"synthetic"}"#;
			socket
				.write_all(
					format!(
						"HTTP/1.1 400 Bad Request\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{challenge}",
						challenge.len()
					)
					.as_bytes(),
				)
				.await
				.unwrap();
			// A second request would be the forward resent in some other shape.
			assert!(
				tokio::time::timeout(Duration::from_millis(100), listener.accept())
					.await
					.is_err()
			);
			(header, body)
		});
		let mut api = DiscordApi::new(Arc::new(
			SessionSecret::from_owner_input("SYNTHETIC_SECRET_MARKER".into()).unwrap(),
		))
		.unwrap();
		api.base = format!("http://{address}");
		let event = api
			.execute_write(
				Command::Forward {
					source: Id(3),
					message: Id(4),
					guild: Some(Id(5)),
					channel: Id(2),
					nonce: "forward".into(),
				},
				|_| panic!("a forward is never resent"),
			)
			.await;
		assert!(matches!(
			event,
			Event::SendResult {
				result: Err(Failure::ProtocolAt(_)),
				..
			}
		));
		assert!(!api.stopped());
		let (header, body) = server.await.unwrap();
		assert!(header.starts_with("post /channels/2/messages http/1.1\r\n"));
		// base64 of {"location":"forwarding"}
		assert!(header.contains("x-context-properties: eyjsb2nhdglvbii6imzvcndhcmrpbmcifq==\r\n"));
		assert_eq!(
			body,
			serde_json::json!({
				"mobile_network_type": "unknown", "content": "", "nonce": "forward", "tts": false,
				"flags": 0,
				"message_reference": {"type": 1, "channel_id": "3", "message_id": "4", "guild_id": "5"},
				"allowed_mentions": {"parse": [], "replied_user": false},
			})
		);
	}
	/// A message Discord rate-limits is resent with its nonce after the wait, not failed.
	#[tokio::test]
	async fn rate_limited_sends_wait_and_resend_with_the_same_nonce() {
		let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let address = listener.local_addr().unwrap();
		let server = tokio::spawn(async move {
			let mut nonces = Vec::new();
			for response in [
				(
					"429 Too Many Requests",
					r#"{"message":"You are being rate limited.","retry_after":0.05,"global":false}"#,
				),
				(
					"200 OK",
					r#"{"id":"6","channel_id":"2","author":{"id":"1","username":"Synthetic"},"content":"e","nonce":"spam"}"#,
				),
			] {
				let (mut socket, _) = listener.accept().await.unwrap();
				let mut request = Vec::new();
				let payload = loop {
					let mut bytes = [0; 1024];
					let n = socket.read(&mut bytes).await.unwrap();
					assert!(n > 0);
					request.extend_from_slice(&bytes[..n]);
					assert!(request.len() < 8192);
					if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
						let header = std::str::from_utf8(&request[..end]).unwrap();
						assert!(header.starts_with("POST /channels/2/messages HTTP/1.1\r\n"));
						let length: usize = header
							.lines()
							.find_map(|line| {
								line.to_ascii_lowercase()
									.strip_prefix("content-length: ")
									.map(str::to_owned)
							})
							.unwrap()
							.parse()
							.unwrap();
						if request.len() >= end + 4 + length {
							break serde_json::from_slice::<serde_json::Value>(
								&request[end + 4..end + 4 + length],
							)
							.unwrap();
						}
					}
				};
				nonces.push(payload["nonce"] == "spam");
				let (status, body) = response;
				// An exhausted bucket without wait headers still waits only the body's delay.
				let exhausted = if status.starts_with("429") {
					"X-RateLimit-Remaining: 0\r\n"
				} else {
					""
				};
				socket
					.write_all(
						format!(
							"HTTP/1.1 {status}\r\n{exhausted}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
							body.len()
						)
						.as_bytes(),
					)
					.await
					.unwrap();
			}
			nonces
		});
		let mut api = DiscordApi::new(Arc::new(
			SessionSecret::from_owner_input("SYNTHETIC_SECRET_MARKER".into()).unwrap(),
		))
		.unwrap();
		api.base = format!("http://{address}");
		let mut throttled = Vec::new();
		let event = tokio::time::timeout(
			Duration::from_secs(5),
			api.execute_write(
				Command::Send {
					sticker: None,
					channel: model::Id(2),
					content: "e".into(),
					nonce: "spam".into(),
					reply: None,
				},
				|nonce| throttled.push(nonce.to_owned()),
			),
		)
		.await
		.unwrap();
		assert!(matches!(event, Event::SendResult { result: Ok(_), .. }));
		assert_eq!(throttled, ["spam"]);
		assert_eq!(server.await.unwrap(), [true, true]);
	}
	#[tokio::test]
	async fn oversized_blocks_are_not_mistaken_for_capacity() {
		for (status, kind, chunked) in [
			("403 Forbidden", "text/html", false),
			("429 Too Many Requests", "application/json", false),
			("429 Too Many Requests", "application/json", true),
		] {
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_SECRET_MARKER".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{}", listener.local_addr().unwrap());
			let server = tokio::spawn(async move {
				let (mut socket, _) = listener.accept().await.unwrap();
				let mut request = [0; 4096];
				assert!(socket.read(&mut request).await.unwrap() > 0);
				let framing = if chunked {
					"Transfer-Encoding: chunked".to_owned()
				} else {
					"Content-Length: 256".to_owned()
				};
				let body = if chunked {
					format!("100\r\n{}\r\n0\r\n\r\n", "x".repeat(256))
				} else {
					"x".repeat(256)
				};
				let response = format!(
					"HTTP/1.1 {status}\r\nContent-Type: {kind}\r\n{framing}\r\nConnection: close\r\n\r\n{body}"
				);
				let _ = socket.write_all(response.as_bytes()).await;
			});
			let blocked = status.starts_with("403");
			assert_eq!(
				api.request_with_content(
					Method::POST,
					"/channels/1/typing",
					None,
					8,
					Extras::default()
				)
				.await,
				Err(if blocked {
					Failure::ServiceBlocked
				} else {
					Failure::ProtocolAt(BLOCKED_FOR_NOW)
				})
			);
			// Only a 403 block ends the session; an oversized 429 is held out as a cooldown.
			assert_eq!(
				api.stop_reason(),
				blocked.then_some(Failure::ServiceBlocked)
			);
			assert!(*api.cooldown.lock().await > Instant::now() + Duration::from_secs(30));
			server.await.unwrap();
		}
	}

	#[tokio::test]
	async fn local_http_checks_redirect_expiry_rate_limits_and_response_cap() {
		async fn read(api: &DiscordApi) -> Result<Vec<u8>, Failure> {
			api.request(Method::GET, "/users/@me", None).await
		}
		for (status, body, expected) in [
			("302 Found", "", Failure::Protocol),
			(
				"401 Unauthorized",
				"{\"message\":\"401: Unauthorized\",\"code\":0}",
				Failure::Expired,
			),
			// A valid token asked for a fresh MFA check is challenged, not expired.
			("401 Unauthorized", "{\"code\":60003}", Failure::Challenged),
			(
				"403 Forbidden",
				"{\"captcha_key\":[\"challenge\"]}",
				Failure::Challenged,
			),
		] {
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let address = listener.local_addr().unwrap();
			let task = tokio::spawn(async move {
				let (mut socket, _) = listener.accept().await.unwrap();
				let mut buffer = [0; 4096];
				let n = socket.read(&mut buffer).await.unwrap();
				let request = String::from_utf8_lossy(&buffer[..n]);
				assert!(request.contains("SYNTHETIC_SECRET_MARKER"));
				let response = format!(
					"HTTP/1.1 {status}\r\nContent-Length: {}\r\nLocation: http://127.0.0.1:1/never\r\nConnection: close\r\n\r\n{body}",
					body.len()
				);
				socket.write_all(response.as_bytes()).await.unwrap();
			});
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_SECRET_MARKER".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{address}");
			assert_eq!(read(&api).await.unwrap_err(), expected);
			if expected.ends_session() {
				assert!(api.stopped());
			}
			// Only a real expiry records a cause, with the code that tells one 401 from another.
			assert_eq!(
				api.expiry.get().map(|expiry| expiry.code),
				(expected == Failure::Expired).then_some(Some(0))
			);
			task.await.unwrap();
		}
		// Regression (#1003): a 401 on the advisory pre-READY status read must not end the
		// session before the Gateway answers; the same 401 on an ordinary read still does.
		{
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let address = listener.local_addr().unwrap();
			let task = tokio::spawn(async move {
				for _ in 0..2 {
					let (mut socket, _) = listener.accept().await.unwrap();
					let mut buffer = [0; 4096];
					let _ = socket.read(&mut buffer).await.unwrap();
					socket
						.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
						.await
						.unwrap();
				}
			});
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_SECRET_MARKER".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{address}");
			assert_eq!(
				api.account_status_before_ready().await.unwrap_err(),
				Failure::Expired
			);
			assert!(!api.stopped());
			assert_eq!(api.account_status().await.unwrap_err(), Failure::Expired);
			assert!(api.stopped());
			task.await.unwrap();
		}
		fn limited(status: &str, body: &str) -> String {
			format!(
				"HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
				body.len()
			)
		}
		{
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let address = listener.local_addr().unwrap();
			let attempts = usize::from(READ_RATE_LIMIT_RETRIES) + 1;
			let task = tokio::spawn(async move {
				for _ in 0..attempts {
					let (mut socket, _) = listener.accept().await.unwrap();
					let mut buffer = [0; 4096];
					let _ = socket.read(&mut buffer).await.unwrap();
					let body = r#"{"retry_after":0.05,"global":true}"#;
					socket
						.write_all(limited("429 Too Many Requests", body).as_bytes())
						.await
						.unwrap();
				}
			});
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_SECRET_MARKER".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{address}");
			assert_eq!(read(&api).await.unwrap_err(), Failure::RateLimited);
			assert!(!api.stopped());
			task.await.unwrap();
		}
		{
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let address = listener.local_addr().unwrap();
			let task = tokio::spawn(async move {
				for (status, body) in [
					(
						"429 Too Many Requests",
						r#"{"retry_after":0.05,"global":true}"#,
					),
					("200 OK", r#"{"id":"42"}"#),
				] {
					let (mut socket, _) = listener.accept().await.unwrap();
					let mut buffer = [0; 4096];
					let _ = socket.read(&mut buffer).await.unwrap();
					socket
						.write_all(limited(status, body).as_bytes())
						.await
						.unwrap();
				}
			});
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_SECRET_MARKER".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{address}");
			assert_eq!(read(&api).await.unwrap(), br#"{"id":"42"}"#);
			task.await.unwrap();
		}
		for (status, content_type, block_body) in [
			("429 Too Many Requests", "text/html", "<html>blocked</html>"),
			("429 Too Many Requests", "application/json", "{}"),
			(
				"429 Too Many Requests",
				"application/json",
				r#"{"code":40333,"retry_after":120}"#,
			),
			("403 Forbidden", "text/html", "<html>blocked</html>"),
			("403 Forbidden", "application/json", r#"{"code":40333}"#),
		] {
			// A Cloudflare block page (an HTML 429) is waited out on the same host: one request,
			// no immediate retry, and the next call sends nothing while the cooldown runs.
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let address = listener.local_addr().unwrap();
			let (seen, mut requests) = tokio::sync::mpsc::unbounded_channel();
			let server = tokio::spawn(async move {
				loop {
					let (mut socket, _) = listener.accept().await.unwrap();
					let mut buffer = [0; 4096];
					let _ = socket.read(&mut buffer).await.unwrap();
					seen.send(()).unwrap();
					let body = block_body;
					socket
						.write_all(
							format!(
								"HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
								body.len()
							)
							.as_bytes(),
						)
						.await
						.unwrap();
				}
			});
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_SECRET_MARKER".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{address}");
			let event = tokio::time::timeout(
				Duration::from_secs(2),
				api.execute_write(
					Command::Send {
						sticker: None,
						channel: model::Id(2),
						content: "synthetic".into(),
						nonce: "blocked".into(),
						reply: None,
					},
					|_| panic!("block page reached automatic resend"),
				),
			)
			.await
			.unwrap();
			// A 429 is a transient limit: the session stays up, but the message is not resent
			// automatically and the cooldown still holds every request. A 403 block page ends it.
			let failure = if status.starts_with("429") {
				Failure::ProtocolAt(BLOCKED_FOR_NOW)
			} else {
				Failure::ServiceBlocked
			};
			assert!(matches!(
				event,
				Event::SendResult {
					result: Err(f),
					..
				} if f == failure
			));
			// A readable body penalty longer than the floor is honoured, not cut to a minute.
			let floor = if block_body.contains("120") { 100 } else { 30 };
			assert!(*api.cooldown.lock().await > Instant::now() + Duration::from_secs(floor));
			assert_eq!(
				api.stop_reason(),
				(failure == Failure::ServiceBlocked).then_some(failure)
			);
			if failure == Failure::ServiceBlocked {
				// The second read fails locally, without releasing queued traffic.
				assert_eq!(read(&api).await, Err(Failure::ServiceBlocked));
			}
			server.abort();
			assert!(requests.recv().await.is_some());
			assert!(requests.recv().await.is_none(), "a block page was retried");
		}
		assert!(safe_delay(Some(f64::NAN)).is_err());
		assert!(safe_delay(Some(-1.0)).is_err());
		// A zero, negative or non-finite field must not hide a later usable wait.
		assert_eq!(
			usable_delay([Some(0.0), Some(-1.0), Some(f64::NAN), Some(120.0)]),
			Some(120.0)
		);
	}

	#[tokio::test]
	async fn poll_voters_read_uses_answer_route_and_wrapped_users() {
		use tokio::{
			io::{AsyncReadExt, AsyncWriteExt},
			net::TcpListener,
		};
		let user = |id: u64| format!(r#"{{"id":"{id}","username":"Synthetic"}}"#);
		let oversized = (1..=101).map(user).collect::<Vec<_>>().join(",");
		for (body, accepted) in [
			(format!(r#"{{"users":[{}]}}"#, user(9)), true),
			(format!("[{}]", user(9)), false),
			(format!(r#"{{"users":[{oversized}]}}"#), false),
		] {
			tokio::time::timeout(Duration::from_secs(5), async {
				let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
				let mut api = DiscordApi::new(Arc::new(
					SessionSecret::from_owner_input("SYNTHETIC_POLL_VOTERS_TOKEN".into()).unwrap(),
				))
				.unwrap();
				api.base = format!("http://{}", listener.local_addr().unwrap());
				let server = tokio::spawn(async move {
					let (mut socket, _) = listener.accept().await.unwrap();
					let mut request = Vec::new();
					while !request.windows(4).any(|window| window == b"\r\n\r\n") {
						let mut bytes = [0; 1024];
						let n = socket.read(&mut bytes).await.unwrap();
						assert!(n > 0 && request.len() < 64 * 1024);
						request.extend_from_slice(&bytes[..n]);
					}
					let request = String::from_utf8(request).unwrap();
					assert!(
						request.starts_with(
							"GET /channels/1/polls/2/answers/3?limit=100&after=4 HTTP/1.1\r\n"
						),
						"{request}"
					);
					socket
						.write_all(
							format!(
								"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
								body.len()
							)
							.as_bytes(),
						)
						.await
						.unwrap();
				});
				let event = api
					.execute(Command::PollVoters(client_core::polls::VotersRequest {
						channel: model::Id(1),
						message: model::Id(2),
						answer: 3,
						after: Some(model::Id(4)),
						request: 7,
					}))
					.await;
				let Event::PollVoters(page) = event else {
					panic!("a voters read produced another event")
				};
				assert_eq!(
					(page.channel, page.message, page.answer, page.request),
					(model::Id(1), model::Id(2), 3, 7)
				);
				// Checked before joining the server, which waits forever if nothing was sent.
				if accepted {
					assert!(
						matches!(&page.result, Ok(users) if users.len() == 1 && users[0].id == model::Id(9)),
						"wrapped voters were not decoded"
					);
				} else {
					assert!(matches!(page.result, Err(Failure::Protocol)));
				}
				server.await.unwrap();
			})
			.await
			.unwrap();
		}
	}

	#[tokio::test]
	async fn thread_cards_read_the_channel_then_one_message_and_reject_foreign_answers() {
		use tokio::{
			io::{AsyncReadExt, AsyncWriteExt},
			net::TcpListener,
		};
		async fn serve(listener: &TcpListener, path: &str, body: &str) {
			let (mut socket, _) = listener.accept().await.unwrap();
			let mut request = Vec::new();
			loop {
				let mut bytes = [0; 1024];
				let n = socket.read(&mut bytes).await.unwrap();
				assert!(n > 0 && request.len() < 64 * 1024);
				request.extend_from_slice(&bytes[..n]);
				if request.windows(4).any(|window| window == b"\r\n\r\n") {
					break;
				}
			}
			let request = String::from_utf8(request).unwrap();
			assert!(
				request.starts_with(&format!("GET {path} HTTP/1.1\r\n")),
				"{request}"
			);
			socket
				.write_all(
					format!(
						"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
						body.len()
					)
					.as_bytes(),
				)
				.await
				.unwrap();
		}
		let channel = r#"{"id":"70","guild_id":"1","parent_id":"20","type":11,"name":"Synthetic thread","message_count":3,"last_message_id":"81"}"#;
		for (channel_id, accepted) in [("70", true), ("71", false)] {
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_THREAD_CARD_TOKEN".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{}", listener.local_addr().unwrap());
			let body = format!(
				r#"[{{"id":"81","channel_id":"{channel_id}","author":{{"id":"9","username":"Synthetic"}},"content":"Latest reply"}}]"#
			);
			let server = tokio::spawn(async move {
				serve(&listener, "/channels/70", channel).await;
				serve(&listener, "/channels/70/messages?limit=1", &body).await;
			});
			let event = tokio::time::timeout(
				Duration::from_secs(10),
				api.execute(Command::ThreadPreview {
					guild: Id(1),
					thread: Id(70),
					needs_channel: true,
					request: 7,
				}),
			)
			.await
			.unwrap();
			server.await.unwrap();
			let Event::ThreadPreview {
				thread,
				request,
				result,
			} = event
			else {
				panic!("ThreadPreview")
			};
			assert_eq!((thread, request), (Id(70), 7));
			if accepted {
				let loaded = result.expect("both documented reads answer");
				assert_eq!(
					loaded
						.channel
						.expect("the thread channel names the card")
						.name,
					"Synthetic thread"
				);
				assert_eq!(
					loaded
						.last
						.expect("the latest message fills the card")
						.content,
					"Latest reply"
				);
			} else {
				assert_eq!(result.err(), Some(Failure::Protocol));
			}
		}
		// One read names every request; empty and foreign previews are left out.
		let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let mut api = DiscordApi::new(Arc::new(
			SessionSecret::from_owner_input("SYNTHETIC_REQUEST_PREVIEW_TOKEN".into()).unwrap(),
		))
		.unwrap();
		api.base = format!("http://{}", listener.local_addr().unwrap());
		let server = tokio::spawn(async move {
			serve(
				&listener,
				"/users/@me/message-requests/supplemental-data?channel_ids=70&channel_ids=71&channel_ids=72",
				r#"[{"channel_id":"70","message_preview":{"id":"81","channel_id":"70","author":{"id":"9","username":"Synthetic"},"content":"Hello"}},{"channel_id":"71","message_preview":null},{"channel_id":"72","message_preview":{"id":"82","channel_id":"99","author":{"id":"9","username":"Synthetic"},"content":"Foreign"}}]"#,
			)
			.await;
		});
		let event = tokio::time::timeout(
			Duration::from_secs(10),
			api.execute(Command::MessageRequestPreviews {
				channels: vec![Id(70), Id(71), Id(72)],
				request: 7,
			}),
		)
		.await
		.unwrap();
		server.await.unwrap();
		let Event::MessageRequestPreviews {
			result: Ok(messages),
			..
		} = event
		else {
			panic!("MessageRequestPreviews")
		};
		assert_eq!(messages.len(), 1);
		assert_eq!(messages[0].content, "Hello");
		// A normal-user session reads the starter through history, never the single-message
		// route, and a neighboring message must not stand in for a missing starter.
		for (message_id, accepted) in [("70", true), ("71", false)] {
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_THREAD_STARTER_TOKEN".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{}", listener.local_addr().unwrap());
			let body = format!(
				r#"[{{"id":"{message_id}","channel_id":"20","author":{{"id":"9","username":"Synthetic"}},"content":"Starter text"}}]"#
			);
			let server = tokio::spawn(async move {
				serve(&listener, "/channels/20/messages?limit=1&around=70", &body).await;
			});
			let event = tokio::time::timeout(
				Duration::from_secs(10),
				api.execute(Command::ThreadStarter {
					thread: Id(70),
					parent: Id(20),
					request: 7,
				}),
			)
			.await
			.unwrap();
			server.await.unwrap();
			let Event::ThreadStarter {
				thread,
				request,
				result,
			} = event
			else {
				panic!("ThreadStarter")
			};
			assert_eq!((thread, request), (Id(70), 7));
			if accepted {
				let starter = result.expect("the exact starter answers");
				assert_eq!((starter.id, starter.channel), (Id(70), Id(20)));
			} else {
				assert_eq!(result.err(), Some(Failure::Protocol));
			}
		}
	}
}

fn allowed_mentions(content: &str, reply: Option<client_core::Reply>) -> serde_json::Value {
	let everyone: &[&str] = if model::has_mass_mention(content) {
		&["everyone"]
	} else {
		&[]
	};
	serde_json::json!({"parse":everyone,"users":model::mentioned_user_ids(content),"roles":model::mentioned_role_ids(content),"replied_user":reply.is_some_and(|r| r.mention)})
}
#[cfg(test)]
mod mention_tests {
	#[test]
	fn mass_mentions_and_explicit_users_are_allowed() {
		assert_eq!(
			super::allowed_mentions("hello test", None),
			serde_json::json!({"parse":[],"users":[],"roles":[],"replied_user":false})
		);
		assert_eq!(
			super::allowed_mentions("@everyone <@&4> <@7> <@!7> <@9>", None),
			serde_json::json!({"parse":["everyone"],"users":["7","9"],"roles":["4"],"replied_user":false})
		);
		assert_eq!(
			super::allowed_mentions("@here", None),
			serde_json::json!({"parse":["everyone"],"users":[],"roles":[],"replied_user":false})
		);
	}
}
#[cfg(test)]
mod stage_tests {
	use super::*;
	use client_core::voice::StageCommand;
	use std::{sync::Arc, time::Duration};
	use tokio::{
		io::{AsyncReadExt, AsyncWriteExt},
		net::TcpListener,
	};

	#[tokio::test]
	async fn stage_rest_commands_route_encode_and_decode_stage_responses() {
		tokio::time::timeout(Duration::from_secs(10), async {
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_STAGE_REST_TOKEN".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{}", listener.local_addr().unwrap());
			*api.timeout_clock.lock().unwrap() = Some(Arc::new(|| 1_700_000_000_000));

			let server = tokio::spawn(async move {
				let mut captured = Vec::new();
				let responses = [
					("204 No Content", ""),
					("204 No Content", ""),
					(
						"200 OK",
						r#"{"id":"9","guild_id":"10","channel_id":"38","topic":"Roadmap Q&A","privacy_level":2}"#,
					),
					(
						"200 OK",
						r#"{"id":"9","guild_id":"10","channel_id":"38","topic":"New Topic","privacy_level":2}"#,
					),
					("204 No Content", ""),
				];
				for (status, resp_body) in responses {
					let (mut socket, _) = listener.accept().await.unwrap();
					let mut buf = Vec::new();
					loop {
						let mut chunk = [0; 2048];
						let n = socket.read(&mut chunk).await.unwrap();
						assert!(n > 0);
						buf.extend_from_slice(&chunk[..n]);
						if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
							let headers = String::from_utf8_lossy(&buf[..end]);
							let content_len = headers
								.lines()
								.find_map(|line| {
									let (k, v) = line.split_once(':')?;
									k.eq_ignore_ascii_case("content-length")
										.then(|| v.trim().parse::<usize>().ok())?
								})
								.unwrap_or(0);
							while buf.len() < end + 4 + content_len {
								let n = socket.read(&mut chunk).await.unwrap();
								assert!(n > 0);
								buf.extend_from_slice(&chunk[..n]);
							}
							let head = buf[..end]
								.split(|b| *b == b'\r')
								.next()
								.map(|s| String::from_utf8_lossy(s).into_owned())
								.unwrap();
							let body =
								String::from_utf8(buf[end + 4..end + 4 + content_len].to_vec())
									.unwrap();
							captured.push((head, body));
							break;
						}
					}
					let extra = if resp_body.is_empty() {
						""
					} else {
						"Content-Type: application/json\r\n"
					};
					let reply = format!(
						"HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
						resp_body.len()
					);
					socket.write_all(reply.as_bytes()).await.unwrap();
				}
				captured
			});

			let r1 = api
				.execute(Command::Stage(StageCommand::SelfVoiceState {
					guild: model::Id(10),
					channel: model::Id(38),
					request: 1,
					suppress: None,
					request_to_speak: Some(true),
				}))
				.await;
			assert!(matches!(
				r1,
				Event::Voice(client_core::voice::Event::StageActionResult {
					request: 1,
					result: Ok(None),
				})
			));

			let r2 = api
				.execute(Command::Stage(StageCommand::ModerateSpeaker {
					guild: model::Id(10),
					channel: model::Id(38),
					user: model::Id(42),
					request: 2,
					suppress: false,
				}))
				.await;
			assert!(matches!(
				r2,
				Event::Voice(client_core::voice::Event::StageActionResult {
					request: 2,
					result: Ok(None),
				})
			));

			let r3 = api
				.execute(Command::Stage(StageCommand::Start {
					guild: model::Id(10),
					channel: model::Id(38),
					request: 3,
					topic: "Roadmap Q&A".into(),
				}))
				.await;
			assert!(matches!(
				r3,
				Event::Voice(client_core::voice::Event::StageActionResult {
					request: 3,
					result: Ok(Some(ref inst)),
				}) if inst.topic == "Roadmap Q&A"
			));

			let r4 = api
				.execute(Command::Stage(StageCommand::UpdateTopic {
					guild: model::Id(10),
					channel: model::Id(38),
					request: 4,
					topic: "New Topic".into(),
				}))
				.await;
			assert!(matches!(
				r4,
				Event::Voice(client_core::voice::Event::StageActionResult {
					request: 4,
					result: Ok(Some(ref inst)),
				}) if inst.topic == "New Topic"
			));

			let r5 = api
				.execute(Command::Stage(StageCommand::End {
					guild: model::Id(10),
					channel: model::Id(38),
					request: 5,
				}))
				.await;
			assert!(matches!(
				r5,
				Event::Voice(client_core::voice::Event::StageActionResult {
					request: 5,
					result: Ok(None),
				})
			));

			let captured = server.await.unwrap();
			assert!(
				captured[0]
					.0
					.starts_with("PATCH /guilds/10/voice-states/@me ")
			);
			assert_eq!(
				serde_json::from_str::<serde_json::Value>(&captured[0].1).unwrap(),
				serde_json::json!({
					"channel_id": "38",
					"request_to_speak_timestamp": "2023-11-14T22:13:20Z"
				})
			);
			assert!(
				captured[1]
					.0
					.starts_with("PATCH /guilds/10/voice-states/42 ")
			);
			assert_eq!(
				serde_json::from_str::<serde_json::Value>(&captured[1].1).unwrap(),
				serde_json::json!({"channel_id": "38", "suppress": false})
			);
			assert!(captured[2].0.starts_with("POST /stage-instances "));
			assert_eq!(
				serde_json::from_str::<serde_json::Value>(&captured[2].1).unwrap(),
				serde_json::json!({
					"channel_id": "38",
					"topic": "Roadmap Q&A",
					"privacy_level": 2
				})
			);
			assert!(captured[3].0.starts_with("PATCH /stage-instances/38 "));
			assert_eq!(
				serde_json::from_str::<serde_json::Value>(&captured[3].1).unwrap(),
				serde_json::json!({"topic": "New Topic"})
			);
			assert!(captured[4].0.starts_with("DELETE /stage-instances/38 "));
			assert!(captured[4].1.is_empty());
		})
		.await
		.unwrap();
	}

	#[tokio::test]
	async fn stage_rest_maps_403_without_destroying_session() {
		tokio::time::timeout(Duration::from_secs(10), async {
			let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
			let mut api = DiscordApi::new(Arc::new(
				SessionSecret::from_owner_input("SYNTHETIC_STAGE_403_TOKEN".into()).unwrap(),
			))
			.unwrap();
			api.base = format!("http://{}", listener.local_addr().unwrap());
			let server = tokio::spawn(async move {
				let (mut socket, _) = listener.accept().await.unwrap();
				let mut req = [0; 2048];
				assert!(socket.read(&mut req).await.unwrap() > 0);
				let body = r#"{"message":"Missing Permissions","code":50013}"#;
				let reply = format!(
					"HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
					body.len()
				);
				socket.write_all(reply.as_bytes()).await.unwrap();
			});
			let event = api
				.execute(Command::Stage(StageCommand::Start {
					guild: model::Id(10),
					channel: model::Id(38),
					request: 9,
					topic: "Unauthorized".into(),
				}))
				.await;
			server.await.unwrap();
			assert!(matches!(
				event,
				Event::Voice(client_core::voice::Event::StageActionResult {
					request: 9,
					result: Err(Failure::Forbidden),
				})
			));
		})
		.await
		.unwrap();
	}
}
