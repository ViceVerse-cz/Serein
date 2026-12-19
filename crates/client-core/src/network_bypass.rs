//! Routes Serein's own connections through a device-local proxy or a userspace DPI bypass
//! (TLS ClientHello fragmentation and DNS-over-HTTPS). Nothing outside the process changes:
//! no drivers, system proxy, VPN or WARP mode.
//!
//! One published [`Snapshot`] is the only route source. Every client reads it when built, and
//! long-lived pools rebuild through [`RoutedClient`] once its generation moves.
use futures_util::StreamExt;
pub use model::network_bypass::Probe;
use model::network_bypass::{NetworkBypass, NetworkBypassMode, ProxyEndpoint, ProxyScheme};
use std::{
	collections::BTreeMap,
	net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
	sync::{Arc, LazyLock, Mutex, MutexGuard},
	time::{Duration, Instant},
};
use tokio::{
	io::{AsyncReadExt, AsyncWriteExt},
	net::{TcpListener, TcpStream},
	runtime::Handle,
	sync::{Semaphore, watch},
};
use zeroize::Zeroizing;

const MAX_CONCURRENT_TUNNELS: usize = 256;
const MAX_PENDING_REQUESTS: usize = 32;
const MAX_REQUEST_HEADER_BYTES: usize = 8192;
const MAX_TLS_HELLO_BYTES: usize = 16384;
const MAX_DNS_CACHE_ENTRIES: usize = 256;
const MAX_DNS_RESPONSE_BYTES: usize = 4096;
const MAX_PROBE_BYTES: usize = 4096;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DOH_TIMEOUT: Duration = Duration::from_secs(5);
const RELAY_USER: &str = "serein";
const PROBE_URL: &str = "https://discord.com/api/v10/gateway";
/// Cloudflare WARP's default local proxy listener.
const WARP_ADDR: (Ipv4Addr, u16) = (Ipv4Addr::LOCALHOST, 40000);

/// Proxy credentials; never logged or shown.
#[derive(Clone)]
pub struct Credentials {
	pub username: Arc<Zeroizing<String>>,
	pub password: Arc<Zeroizing<String>>,
}
impl PartialEq for Credentials {
	fn eq(&self, other: &Self) -> bool {
		self.username.as_str() == other.username.as_str()
			&& self.password.as_str() == other.password.as_str()
	}
}
impl Eq for Credentials {}
impl std::fmt::Debug for Credentials {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("Credentials([redacted])")
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
	/// Direct connections; environment proxy variables are ignored.
	Direct,
	/// Environment proxy variables (HTTP_PROXY, HTTPS_PROXY, ALL_PROXY, NO_PROXY).
	System,
	/// An HTTP(S) proxy: an upstream proxy or the loopback relay with its session token.
	Proxy {
		url: String,
		credentials: Option<Credentials>,
	},
	/// The selected route cannot run (invalid saved settings, relay failure, settings not yet
	/// applied). Connections fail instead of going direct.
	Unavailable,
}
impl Route {
	/// HTTP and HTTPS proxies are dialed by the HTTP clients themselves; SOCKS needs the relay.
	pub fn upstream(endpoint: &ProxyEndpoint, credentials: Option<Credentials>) -> Option<Self> {
		matches!(endpoint.scheme, ProxyScheme::Http | ProxyScheme::Https).then(|| Self::Proxy {
			url: endpoint.url.clone(),
			credentials,
		})
	}
}

pub struct Snapshot {
	/// Changes with every published route; pooled clients compare it.
	pub generation: u64,
	pub route: Route,
	/// False while the route waits for credentials or an Auto check. Discord REST waits rather
	/// than connecting without them.
	pub ready: bool,
	/// The SOCKS5 upstream behind the route, when one is active. HTTP(S) proxies, the relay's
	/// HTTP CONNECT tunnels and the DPI bypass carry only TCP, so voice media (RTP and DTLS
	/// over UDP) dials the SOCKS5 proxy itself with RFC 1928 UDP ASSOCIATE instead.
	pub socks_udp: Option<SocksUdp>,
}

/// A SOCKS5 endpoint voice media may use for UDP ASSOCIATE, with the credentials it was
/// published with. Routes built before a settings change keep theirs until rebuilt.
#[derive(Clone, PartialEq, Eq)]
pub struct SocksUdp {
	pub endpoint: ProxyEndpoint,
	pub credentials: Option<Credentials>,
}
impl std::fmt::Debug for SocksUdp {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("SocksUdp")
			.field("endpoint", &self.endpoint)
			.finish_non_exhaustive()
	}
}

fn published() -> &'static watch::Sender<Arc<Snapshot>> {
	static PUBLISHED: LazyLock<watch::Sender<Arc<Snapshot>>> = LazyLock::new(|| {
		watch::channel(Arc::new(Snapshot {
			generation: 0,
			route: Route::Direct,
			ready: true,
			socks_udp: None,
		}))
		.0
	});
	&PUBLISHED
}

pub fn current() -> Arc<Snapshot> {
	published().borrow().clone()
}

pub fn subscribe() -> watch::Receiver<Arc<Snapshot>> {
	published().subscribe()
}

/// Replaces the route for new connections. Clients already built keep theirs until rebuilt.
pub fn publish(route: Route, ready: bool, socks_udp: Option<SocksUdp>) {
	published().send_if_modified(|current| {
		if current.route == route && current.ready == ready && current.socks_udp == socks_udp {
			return false;
		}
		*current = Arc::new(Snapshot {
			generation: current.generation + 1,
			route,
			ready,
			socks_udp,
		});
		true
	});
}

/// Moves the generation without changing the route, so pooled clients drop connections made
/// before the relay behind an unchanged route was reconfigured.
pub fn renew() {
	published().send_modify(|current| {
		*current = Arc::new(Snapshot {
			generation: current.generation + 1,
			route: current.route.clone(),
			ready: current.ready,
			socks_udp: current.socks_udp.clone(),
		});
	});
}

/// Applies `route` to a client builder. Call after any emulation, which resets proxy options.
pub fn apply_route(builder: wreq::ClientBuilder, route: &Route) -> wreq::ClientBuilder {
	match route {
		Route::Direct => builder.no_proxy(),
		Route::System => builder,
		Route::Proxy { url, credentials } => {
			let proxy = wreq::Proxy::all(url.as_str()).map(|proxy| match credentials {
				Some(credentials) => {
					proxy.basic_auth(credentials.username.as_str(), credentials.password.as_str())
				}
				None => proxy,
			});
			match proxy {
				Ok(proxy) => builder.no_proxy().proxy(proxy),
				Err(_) => closed(builder),
			}
		}
		Route::Unavailable => closed(builder),
	}
}

/// Sends every connection to a closed loopback port, so it fails rather than going direct.
fn closed(builder: wreq::ClientBuilder) -> wreq::ClientBuilder {
	match wreq::Proxy::all("http://127.0.0.1:1") {
		Ok(proxy) => builder.no_proxy().proxy(proxy),
		Err(_) => builder.no_proxy(),
	}
}

/// Applies the currently published route.
pub fn apply_to_builder(builder: wreq::ClientBuilder) -> wreq::ClientBuilder {
	apply_route(builder, &current().route)
}

/// A pooled client that is rebuilt for new requests after the route changes; requests in
/// flight finish on the client they started with.
#[derive(Default)]
pub struct RoutedClient {
	built: Option<(u64, wreq::Client)>,
}
impl RoutedClient {
	pub fn get<E>(
		&mut self,
		build: impl FnOnce(&Route) -> Result<wreq::Client, E>,
	) -> Result<wreq::Client, E> {
		self.get_for(&current(), build)
	}
	/// Builds for `snapshot`, e.g. the ready one a caller waited for.
	pub fn get_for<E>(
		&mut self,
		snapshot: &Snapshot,
		build: impl FnOnce(&Route) -> Result<wreq::Client, E>,
	) -> Result<wreq::Client, E> {
		if let Some((generation, client)) = &self.built
			&& *generation == snapshot.generation
		{
			return Ok(client.clone());
		}
		self.built = None;
		let client = build(&snapshot.route)?;
		self.built = Some((snapshot.generation, client.clone()));
		Ok(client)
	}
}

/// What the relay dials for each tunnel.
struct Upstream {
	settings: NetworkBypass,
	/// SOCKS proxy for CloudflareWarp or CustomProxy; None dials the target directly.
	socks: Option<ProxyEndpoint>,
	credentials: Option<Credentials>,
}
impl Upstream {
	fn new(settings: &NetworkBypass, credentials: Option<Credentials>) -> Self {
		let socks = settings.proxy_endpoint().ok().flatten().filter(|endpoint| {
			matches!(endpoint.scheme, ProxyScheme::Socks5 | ProxyScheme::Socks5h)
		});
		Self {
			settings: settings.clone(),
			socks,
			credentials,
		}
	}
}

type DnsCache = Mutex<BTreeMap<String, CachedDns>>;

/// Loopback HTTP CONNECT relay for SOCKS proxies and the DPI bypass. Only callers holding the
/// per-process token can use it, so other local programs cannot borrow Serein's route or its
/// proxy credentials.
pub struct Relay {
	port: u16,
	token: Arc<Zeroizing<String>>,
	upstream: watch::Sender<Arc<Upstream>>,
	task: tokio::task::JoinHandle<()>,
}

impl Relay {
	pub fn start(
		runtime: &Handle,
		settings: &NetworkBypass,
		credentials: Option<Credentials>,
	) -> std::io::Result<Self> {
		let mut secret = [0u8; 24];
		getrandom::fill(&mut secret)
			.map_err(|_| std::io::Error::other("randomness unavailable"))?;
		let token: String = secret.iter().map(|byte| format!("{byte:02x}")).collect();
		secret.fill(0);
		let expected = Arc::new(Zeroizing::new(format!(
			"Basic {}",
			base64_encode(format!("{RELAY_USER}:{token}").as_bytes())
		)));
		let std_listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
		std_listener.set_nonblocking(true)?;
		let port = std_listener.local_addr()?.port();
		let _guard = runtime.enter();
		let listener = TcpListener::from_std(std_listener)?;
		let (upstream, receiver) = watch::channel(Arc::new(Upstream::new(settings, credentials)));
		let doh_client = wreq::Client::builder()
			.no_proxy()
			.redirect(wreq::redirect::Policy::none())
			.timeout(DOH_TIMEOUT)
			.connect_timeout(DOH_TIMEOUT)
			.build()
			.ok();
		let task = runtime.spawn(accept_loop(
			listener,
			receiver,
			expected,
			Arc::new(Resolver {
				client: doh_client,
				cache: Mutex::new(BTreeMap::new()),
			}),
			Arc::new(Semaphore::new(MAX_CONCURRENT_TUNNELS)),
		));
		Ok(Self {
			port,
			token: Arc::new(Zeroizing::new(token)),
			upstream,
			task,
		})
	}

	/// New tunnels use these settings; open tunnels keep their upstream.
	pub fn set_upstream(&self, settings: &NetworkBypass, credentials: Option<Credentials>) {
		self.upstream
			.send_replace(Arc::new(Upstream::new(settings, credentials)));
	}

	/// The route that sends clients through this relay.
	pub fn route(&self) -> Route {
		Route::Proxy {
			url: format!("http://127.0.0.1:{}", self.port),
			credentials: Some(Credentials {
				username: Arc::new(Zeroizing::new(RELAY_USER.to_owned())),
				password: self.token.clone(),
			}),
		}
	}
}

impl Drop for Relay {
	fn drop(&mut self) {
		self.task.abort();
	}
}

pub struct ProbeHandle {
	task: tokio::task::JoinHandle<()>,
	pub status: watch::Receiver<Probe>,
}
impl Drop for ProbeHandle {
	fn drop(&mut self) {
		self.task.abort();
	}
}

/// Checks Direct, then DPI bypass profiles, then an already running WARP proxy. Each trial uses
/// its own client and relay, so ordinary traffic never runs on an unverified route.
pub fn start_probe(runtime: &Handle, wake: impl Fn() + Send + 'static) -> ProbeHandle {
	let (sender, status) = watch::channel(Probe::Checking);
	let task = runtime.spawn(async move {
		sender.send_replace(probe_routes().await);
		wake();
	});
	ProbeHandle { task, status }
}

async fn probe_routes() -> Probe {
	if reaches_discord(&Route::Direct, Duration::from_secs(3)).await {
		return Probe::Direct;
	}
	let runtime = Handle::current();
	for (chunk, doh, doh_url) in [
		(2, true, ""),
		(1, true, ""),
		(4, true, "https://1.0.0.1/dns-query"),
		(2, false, ""),
	] {
		let settings = NetworkBypass {
			mode: NetworkBypassMode::DpiBypass,
			dpi_split_sni: true,
			dpi_chunk_size: chunk,
			doh_enabled: doh,
			doh_url: doh_url.to_owned(),
			..NetworkBypass::default()
		};
		let Ok(relay) = Relay::start(&runtime, &settings, None) else {
			return Probe::Failed;
		};
		if reaches_discord(&relay.route(), Duration::from_secs(4)).await {
			return Probe::Dpi(settings);
		}
	}
	// Serein never switches WARP's mode: that would move every other app off the tunnel.
	let warp_listening =
		tokio::time::timeout(Duration::from_millis(400), TcpStream::connect(WARP_ADDR))
			.await
			.is_ok_and(|connected| connected.is_ok());
	if warp_listening
		&& let Some(settings) = Probe::Warp.settings()
		&& let Ok(relay) = Relay::start(&runtime, &settings, None)
		&& reaches_discord(&relay.route(), Duration::from_secs(5)).await
	{
		return Probe::Warp;
	}
	Probe::Failed
}

/// True only for Discord's Gateway document: block pages can answer with any status.
async fn reaches_discord(route: &Route, timeout: Duration) -> bool {
	let Ok(client) = apply_route(
		wreq::Client::builder().emulation(crate::fingerprint::emulation()),
		route,
	)
	.redirect(wreq::redirect::Policy::none())
	.timeout(timeout)
	.connect_timeout(timeout)
	.build() else {
		return false;
	};
	let check = async {
		let response = client.get(PROBE_URL).send().await.ok()?;
		if response.status() != wreq::StatusCode::OK {
			return None;
		}
		let body = read_bounded(response, MAX_PROBE_BYTES).await?;
		// The Gateway document names a `wss://` URL with a host; a page that merely mentions
		// one fails.
		let document = serde_json::from_slice::<serde_json::Value>(&body).ok()?;
		let url = url::Url::parse(document.get("url")?.as_str()?).ok()?;
		Some(url.scheme() == "wss" && url.host_str().is_some_and(|host| !host.is_empty()))
	};
	tokio::time::timeout(timeout, check)
		.await
		.ok()
		.flatten()
		.unwrap_or(false)
}

/// Reads a body, stopping before it crosses `limit` bytes.
async fn read_bounded(response: wreq::Response, limit: usize) -> Option<Vec<u8>> {
	if response
		.content_length()
		.is_some_and(|len| len > limit as u64)
	{
		return None;
	}
	let mut body = Vec::new();
	let mut stream = std::pin::pin!(response.bytes_stream());
	while let Some(chunk) = stream.next().await {
		let chunk = chunk.ok()?;
		if body.len() + chunk.len() > limit {
			return None;
		}
		body.extend_from_slice(&chunk);
	}
	Some(body)
}

#[derive(Clone)]
struct CachedDns {
	addrs: Vec<IpAddr>,
	expires_at: Instant,
}

struct Resolver {
	client: Option<wreq::Client>,
	/// Keyed by resolver URL and host, so a changed endpoint never reuses another's answers.
	cache: DnsCache,
}

async fn accept_loop(
	listener: TcpListener,
	upstream: watch::Receiver<Arc<Upstream>>,
	expected: Arc<Zeroizing<String>>,
	resolver: Arc<Resolver>,
	tunnels: Arc<Semaphore>,
) {
	// Unauthenticated callers get their own small budget, so they cannot crowd out tunnels.
	let admission = Arc::new(Semaphore::new(MAX_PENDING_REQUESTS));
	loop {
		let stream = match listener.accept().await {
			Ok((stream, _)) => stream,
			// Usually a full descriptor table or an aborted handshake: back off and keep the
			// published port listening.
			Err(_) => {
				tokio::time::sleep(Duration::from_millis(100)).await;
				continue;
			}
		};
		let Ok(pending) = admission.clone().try_acquire_owned() else {
			drop(stream);
			continue;
		};
		let upstream = upstream.clone();
		let expected = expected.clone();
		let resolver = resolver.clone();
		let tunnels = tunnels.clone();
		tokio::spawn(async move {
			let _ = stream.set_nodelay(true);
			let _ = handle_client(stream, &expected, &upstream, &resolver, &tunnels, pending).await;
		});
	}
}

#[derive(Debug, PartialEq, Eq)]
enum RequestError {
	Unauthorized,
	Invalid,
}

/// Parses one CONNECT request head. The relay token must match before anything is dialed.
/// Plain HTTP forwarding is refused: Serein's traffic is HTTPS and WSS, and forwarding would
/// have to strip the token from every request on a reused connection.
fn parse_request(buf: &[u8], expected: &str) -> Result<(String, u16), RequestError> {
	let header_end = buf
		.windows(4)
		.position(|window| window == b"\r\n\r\n")
		.ok_or(RequestError::Invalid)?;
	let head = std::str::from_utf8(&buf[..header_end]).map_err(|_| RequestError::Invalid)?;
	let mut lines = head.split("\r\n");
	let first_line = lines.next().ok_or(RequestError::Invalid)?;
	let authorized = lines.any(|line| {
		line.split_once(':').is_some_and(|(name, value)| {
			name.eq_ignore_ascii_case("proxy-authorization")
				&& constant_time_eq(value.trim().as_bytes(), expected.as_bytes())
		})
	});
	if !authorized {
		return Err(RequestError::Unauthorized);
	}
	let mut parts = first_line.split_whitespace();
	let method = parts.next().ok_or(RequestError::Invalid)?;
	let target = parts.next().ok_or(RequestError::Invalid)?;
	parts.next().ok_or(RequestError::Invalid)?;
	if !method.eq_ignore_ascii_case("CONNECT") {
		return Err(RequestError::Invalid);
	}
	parse_host_port(target, 443).map_err(|_| RequestError::Invalid)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
	a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn read_request_head(client: &mut TcpStream) -> Result<Vec<u8>, &'static str> {
	let mut buf = Vec::with_capacity(512);
	let mut tmp = [0u8; 1024];
	let read = async {
		loop {
			if let Some(end) = buf.windows(4).position(|window| window == b"\r\n\r\n") {
				return if end + 4 <= MAX_REQUEST_HEADER_BYTES {
					Ok(())
				} else {
					Err("Proxy request header too large")
				};
			}
			if buf.len() >= MAX_REQUEST_HEADER_BYTES {
				return Err("Proxy request header too large");
			}
			let n = client
				.read(&mut tmp)
				.await
				.map_err(|_| "Proxy read failed")?;
			if n == 0 {
				return Err("Client closed before request");
			}
			buf.extend_from_slice(&tmp[..n]);
		}
	};
	tokio::time::timeout(CONNECT_TIMEOUT, read)
		.await
		.map_err(|_| "Proxy request timed out")??;
	Ok(buf)
}

fn parse_host_port(authority: &str, default_port: u16) -> Result<(String, u16), &'static str> {
	if authority.is_empty()
		|| authority.len() > 260
		|| authority
			.bytes()
			.any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
	{
		return Err("Invalid CONNECT target");
	}
	if let Some(rest) = authority.strip_prefix('[') {
		let (ip, after) = rest.split_once(']').ok_or("Invalid IPv6 authority")?;
		let port = match after.strip_prefix(':') {
			Some(p) => p.parse::<u16>().map_err(|_| "Invalid port")?,
			None if after.is_empty() => default_port,
			None => return Err("Invalid IPv6 authority"),
		};
		if port == 0 {
			return Err("Invalid port");
		}
		return Ok((ip.to_owned(), port));
	}
	match authority.rsplit_once(':') {
		Some((host, port_str)) if !host.is_empty() => {
			let port = port_str.parse::<u16>().map_err(|_| "Invalid port")?;
			if port == 0 {
				return Err("Invalid port");
			}
			Ok((host.to_owned(), port))
		}
		_ => Ok((authority.to_owned(), default_port)),
	}
}

async fn handle_client(
	mut client: TcpStream,
	expected: &str,
	upstream: &watch::Receiver<Arc<Upstream>>,
	resolver: &Resolver,
	tunnels: &Arc<Semaphore>,
	pending: tokio::sync::OwnedSemaphorePermit,
) -> Result<(), &'static str> {
	let request = read_request_head(&mut client)
		.await
		.map(|head| parse_request(&head, expected));
	drop(pending);
	let (host, port) = match request {
		Ok(Ok(target)) => target,
		Ok(Err(RequestError::Unauthorized)) => {
			let _ = client
				.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"serein\"\r\nContent-Length: 0\r\n\r\n")
				.await;
			return Err("Relay token rejected");
		}
		Ok(Err(RequestError::Invalid)) | Err(_) => {
			let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
			return Err("Invalid proxy request");
		}
	};
	let Ok(_tunnel) = tunnels.clone().try_acquire_owned() else {
		let _ = client
			.write_all(b"HTTP/1.1 503 Service Unavailable\r\n\r\n")
			.await;
		return Err("Too many tunnels");
	};
	// Read after authentication, so the tunnel uses the settings current when it was asked for.
	let upstream = upstream.borrow().clone();
	let mut remote = match connect_upstream(&host, port, &upstream, resolver).await {
		Ok(stream) => stream,
		Err(err) => {
			let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n").await;
			return Err(err);
		}
	};
	let _ = remote.set_nodelay(true);
	client
		.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
		.await
		.map_err(|_| "Client handshake write failed")?;
	if upstream.settings.mode == NetworkBypassMode::DpiBypass && upstream.settings.dpi_split_sni {
		relay_with_dpi_split(&mut client, &mut remote, upstream.settings.dpi_chunk_size).await?;
	}
	let _ = tokio::io::copy_bidirectional(&mut client, &mut remote).await;
	Ok(())
}

async fn connect_upstream(
	host: &str,
	port: u16,
	upstream: &Upstream,
	resolver: &Resolver,
) -> Result<TcpStream, &'static str> {
	if let Some(socks) = &upstream.socks {
		return tokio::time::timeout(
			CONNECT_TIMEOUT,
			connect_socks5(socks, host, port, upstream.credentials.as_ref()),
		)
		.await
		.map_err(|_| "SOCKS5 handshake timed out")?;
	}
	if matches!(
		upstream.settings.mode,
		NetworkBypassMode::CloudflareWarp | NetworkBypassMode::CustomProxy
	) {
		// A proxy mode without a usable SOCKS endpoint must not fall back to direct dialing.
		return Err("Proxy unavailable");
	}
	let doh = (upstream.settings.mode == NetworkBypassMode::DpiBypass
		&& upstream.settings.doh_enabled)
		.then(|| upstream.settings.effective_doh_url());
	let addrs = resolve_host_addrs(host, doh, resolver).await?;
	connect_any(&addrs, port).await
}

async fn connect_any(addrs: &[IpAddr], port: u16) -> Result<TcpStream, &'static str> {
	// Alternate families with a short per-address wait, so a silently dropped family does
	// not use up the whole deadline before the other is tried.
	let (v6, v4): (Vec<IpAddr>, Vec<IpAddr>) = addrs.iter().partition(|ip| ip.is_ipv6());
	let mut ordered = Vec::with_capacity(addrs.len());
	for index in 0..v4.len().max(v6.len()) {
		ordered.extend(v4.get(index));
		ordered.extend(v6.get(index));
	}
	let each = if ordered.len() > 1 {
		Duration::from_secs(3)
	} else {
		CONNECT_TIMEOUT
	};
	for ip in ordered {
		if let Ok(Ok(stream)) =
			tokio::time::timeout(each, TcpStream::connect(SocketAddr::new(ip, port))).await
		{
			return Ok(stream);
		}
	}
	Err("TCP connection failed")
}

/// Reads the first TLS record from `client` and sends it as two valid handshake records in
/// separate TCP segments, so first-packet SNI inspection cannot read the hostname.
async fn relay_with_dpi_split(
	client: &mut TcpStream,
	upstream: &mut TcpStream,
	chunk_size: u8,
) -> Result<(), &'static str> {
	let mut first = Vec::with_capacity(2048);
	let mut tmp = [0u8; 4096];
	let read = async {
		// The record header can arrive split across reads; its length bounds the rest.
		loop {
			let target = if first.len() >= 5 {
				if first[0] != 0x16 {
					return Ok(());
				}
				5 + usize::from(u16::from_be_bytes([first[3], first[4]]))
			} else {
				5
			};
			if first.len() >= target || target > MAX_TLS_HELLO_BYTES {
				return Ok(());
			}
			let n = client
				.read(&mut tmp)
				.await
				.map_err(|_| "ClientHello read failed")?;
			if n == 0 {
				return if first.is_empty() {
					Err("Client closed before ClientHello")
				} else {
					Ok(())
				};
			}
			first.extend_from_slice(&tmp[..n]);
		}
	};
	tokio::time::timeout(CONNECT_TIMEOUT, read)
		.await
		.map_err(|_| "ClientHello read timed out")??;
	if let Some((part1, part2)) = split_tls_client_hello(&first, usize::from(chunk_size)) {
		upstream
			.write_all(&part1)
			.await
			.map_err(|_| "Upstream fragment write failed")?;
		upstream
			.flush()
			.await
			.map_err(|_| "Upstream fragment flush failed")?;
		// A short pause lets the OS emit the first fragment in its own TCP segment.
		tokio::time::sleep(Duration::from_millis(1)).await;
		upstream
			.write_all(&part2)
			.await
			.map_err(|_| "Upstream fragment write failed")?;
	} else {
		upstream
			.write_all(&first)
			.await
			.map_err(|_| "Upstream write failed")?;
	}
	upstream.flush().await.map_err(|_| "Upstream flush failed")
}

/// Splits a TLS Handshake `ClientHello` record into two valid TLSPlaintext records of type `0x16`.
/// Per RFC 5246 §6.2.1 and RFC 8446 §5.1, Handshake messages may span multiple TLS records.
pub fn split_tls_client_hello(buf: &[u8], chunk_size: usize) -> Option<(Vec<u8>, Vec<u8>)> {
	if buf.len() < 7 || buf[0] != 0x16 || buf[1] != 0x03 || buf[2] > 0x04 {
		return None;
	}
	let rec_len = u16::from_be_bytes([buf[3], buf[4]]) as usize;
	if rec_len < 2 || buf.len() < 5 + rec_len || buf[5] != 0x01 {
		return None;
	}
	let payload = &buf[5..5 + rec_len];
	let trailing = &buf[5 + rec_len..];
	let split_at = chunk_size.clamp(1, rec_len - 1);

	let (head, tail) = payload.split_at(split_at);
	let mut part1 = Vec::with_capacity(5 + head.len());
	part1.extend_from_slice(&[0x16, buf[1], buf[2]]);
	part1.extend_from_slice(&(head.len() as u16).to_be_bytes());
	part1.extend_from_slice(head);

	let mut part2 = Vec::with_capacity(5 + tail.len() + trailing.len());
	part2.extend_from_slice(&[0x16, buf[1], buf[2]]);
	part2.extend_from_slice(&(tail.len() as u16).to_be_bytes());
	part2.extend_from_slice(tail);
	part2.extend_from_slice(trailing);

	Some((part1, part2))
}

/// Encodes `address` as a SOCKS5 request address (ATYP, ADDR, PORT).
fn push_socks5_address(request: &mut Vec<u8>, address: SocketAddr) {
	match address.ip() {
		IpAddr::V4(ip) => {
			request.push(0x01);
			request.extend_from_slice(&ip.octets());
		}
		IpAddr::V6(ip) => {
			request.push(0x04);
			request.extend_from_slice(&ip.octets());
		}
	}
	request.extend_from_slice(&address.port().to_be_bytes());
}

/// RFC 1928 method negotiation with optional RFC 1929 authentication, shared by CONNECT and
/// UDP ASSOCIATE. Returns after the proxy has accepted a method and, when chosen, the
/// username/password subnegotiation.
async fn negotiate_socks5_method(
	stream: &mut TcpStream,
	credentials: Option<&Credentials>,
) -> Result<(), &'static str> {
	let greeting: &[u8] = if credentials.is_some() {
		&[0x05, 0x02, 0x00, 0x02]
	} else {
		&[0x05, 0x01, 0x00]
	};
	stream
		.write_all(greeting)
		.await
		.map_err(|_| "SOCKS5 greeting failed")?;
	let mut method_reply = [0u8; 2];
	stream
		.read_exact(&mut method_reply)
		.await
		.map_err(|_| "SOCKS5 greeting failed")?;
	if method_reply[0] != 0x05 {
		return Err("Invalid SOCKS5 version");
	}
	match method_reply[1] {
		0x00 => {}
		0x02 => {
			let credentials = credentials.ok_or("SOCKS5 proxy requires authentication")?;
			let user = credentials.username.as_bytes();
			let pass = credentials.password.as_bytes();
			if user.is_empty() || user.len() > 255 || pass.len() > 255 {
				return Err("SOCKS5 credentials exceed protocol bounds");
			}
			let mut auth = Zeroizing::new(Vec::with_capacity(3 + user.len() + pass.len()));
			auth.push(0x01);
			auth.push(user.len() as u8);
			auth.extend_from_slice(user);
			auth.push(pass.len() as u8);
			auth.extend_from_slice(pass);
			stream
				.write_all(&auth)
				.await
				.map_err(|_| "SOCKS5 auth write failed")?;
			let mut reply = [0u8; 2];
			stream
				.read_exact(&mut reply)
				.await
				.map_err(|_| "SOCKS5 auth read failed")?;
			if reply[1] != 0x00 {
				return Err("SOCKS5 authentication rejected");
			}
		}
		_ => return Err("SOCKS5 authentication method rejected"),
	}
	Ok(())
}

/// A reply address; CONNECT discards it, UDP ASSOCIATE needs the relay's own.
enum SocksReplyAddress {
	Ip(SocketAddr),
	/// Some relays name the relay socket with a hostname; it resolves like any target.
	Domain {
		host: String,
		port: u16,
	},
}

async fn read_socks5_reply_address(
	stream: &mut TcpStream,
	atyp: u8,
) -> Result<SocksReplyAddress, &'static str> {
	match atyp {
		0x01 => {
			let mut bytes = [0u8; 6];
			stream
				.read_exact(&mut bytes)
				.await
				.map_err(|_| "SOCKS5 reply truncated")?;
			Ok(SocksReplyAddress::Ip(SocketAddr::new(
				IpAddr::V4(Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3])),
				u16::from_be_bytes([bytes[4], bytes[5]]),
			)))
		}
		0x04 => {
			let mut bytes = [0u8; 18];
			stream
				.read_exact(&mut bytes)
				.await
				.map_err(|_| "SOCKS5 reply truncated")?;
			Ok(SocksReplyAddress::Ip(SocketAddr::new(
				IpAddr::V6(Ipv6Addr::from(
					<[u8; 16]>::try_from(&bytes[..16]).expect("16 bytes read"),
				)),
				u16::from_be_bytes([bytes[16], bytes[17]]),
			)))
		}
		0x03 => {
			let mut len = [0u8; 1];
			stream
				.read_exact(&mut len)
				.await
				.map_err(|_| "SOCKS5 reply truncated")?;
			let mut bytes = vec![0u8; usize::from(len[0]) + 2];
			stream
				.read_exact(&mut bytes)
				.await
				.map_err(|_| "SOCKS5 reply truncated")?;
			let (name, port) = bytes.split_at(usize::from(len[0]));
			let host = String::from_utf8(name.to_vec())
				.map_err(|_| "SOCKS5 relay address is not valid UTF-8")?;
			Ok(SocksReplyAddress::Domain {
				host,
				port: u16::from_be_bytes([port[0], port[1]]),
			})
		}
		_ => Err("Unsupported SOCKS5 address type"),
	}
}

/// RFC 1928 CONNECT with optional RFC 1929 authentication. `socks5` resolves the target
/// locally; `socks5h` lets the proxy resolve it. The caller bounds the whole handshake.
async fn connect_socks5(
	proxy: &ProxyEndpoint,
	target_host: &str,
	target_port: u16,
	credentials: Option<&Credentials>,
) -> Result<TcpStream, &'static str> {
	let proxy_host = proxy.host.trim_start_matches('[').trim_end_matches(']');
	let mut stream = TcpStream::connect((proxy_host, proxy.port))
		.await
		.map_err(|_| "SOCKS5 proxy connection failed")?;
	let _ = stream.set_nodelay(true);
	negotiate_socks5_method(&mut stream, credentials).await?;
	let mut request = Vec::with_capacity(22 + target_host.len());
	request.extend_from_slice(&[0x05, 0x01, 0x00]);
	let target_ip = match target_host.parse::<IpAddr>() {
		Ok(ip) => Some(ip),
		Err(_) if proxy.scheme == ProxyScheme::Socks5 => {
			let addrs = tokio::net::lookup_host((target_host, target_port))
				.await
				.map_err(|_| "DNS lookup failed")?;
			Some(
				addrs
					.map(|addr| addr.ip())
					.next()
					.ok_or("DNS returned no addresses")?,
			)
		}
		Err(_) => None,
	};
	match target_ip {
		Some(IpAddr::V4(v4)) => {
			request.push(0x01);
			request.extend_from_slice(&v4.octets());
		}
		Some(IpAddr::V6(v6)) => {
			request.push(0x04);
			request.extend_from_slice(&v6.octets());
		}
		None => {
			let bytes = target_host.as_bytes();
			if bytes.is_empty() || bytes.len() > 255 {
				return Err("Target hostname too long for SOCKS5");
			}
			request.push(0x03);
			request.push(bytes.len() as u8);
			request.extend_from_slice(bytes);
		}
	}
	request.extend_from_slice(&target_port.to_be_bytes());
	stream
		.write_all(&request)
		.await
		.map_err(|_| "SOCKS5 CONNECT write failed")?;
	let mut head = [0u8; 4];
	stream
		.read_exact(&mut head)
		.await
		.map_err(|_| "SOCKS5 CONNECT read failed")?;
	if head[0] != 0x05 || head[1] != 0x00 {
		return Err("SOCKS5 CONNECT rejected");
	}
	read_socks5_reply_address(&mut stream, head[3]).await?;
	Ok(stream)
}

/// The proxy carries no UDP at all (RFC 1928 reply code 7): media cannot use it, and
/// retrying with fresh credentials cannot help. Surfaced while a failed candidate waits.
pub const NO_UDP_ASSOCIATE: &str =
	"SOCKS5 proxy does not support UDP ASSOCIATE; voice media cannot use this proxy";

/// Maps an RFC 1928 UDP ASSOCIATE rejection to a message users can act on. Code 7 means the
/// proxy (or its chain) does not carry UDP at all; media must not fall back to going direct.
fn associate_rejection(code: u8) -> &'static str {
	match code {
		0x07 => NO_UDP_ASSOCIATE,
		0x01 => "SOCKS5 UDP ASSOCIATE failed: general SOCKS server failure",
		0x02 => "SOCKS5 UDP ASSOCIATE is not allowed by the proxy ruleset",
		0x03 => "SOCKS5 UDP ASSOCIATE failed: network unreachable",
		0x04 => "SOCKS5 UDP ASSOCIATE failed: host unreachable",
		0x05 => "SOCKS5 UDP ASSOCIATE failed: connection refused",
		0x06 => "SOCKS5 UDP ASSOCIATE failed: TTL expired",
		0x08 => "SOCKS5 UDP ASSOCIATE failed: address type not supported",
		_ => "SOCKS5 UDP ASSOCIATE rejected by the proxy",
	}
}

/// Whether a media-path error names the SOCKS5 proxy: every error the SOCKS paths
/// produce names SOCKS5, and no direct-route error does. Callers use it to surface
/// the actionable proxy reason instead of a generic waiting text.
pub fn is_socks_error(error: &str) -> bool {
	error.contains("SOCKS5")
}

/// RFC 1928 UDP datagram header (RSV, FRAG, ATYP, DST.ADDR, DST.PORT) before the payload.
const UDP_DATAGRAM_HEADER_MAX: usize = 4 + 16 + 2;

/// Prepends the SOCKS5 UDP datagram header for `destination`. Fragmentation is never set:
/// Discord media datagrams stay far below the path MTU.
fn push_udp_datagram_header(frame: &mut Vec<u8>, destination: SocketAddr) {
	frame.extend_from_slice(&[0x00, 0x00, 0x00]);
	push_socks5_address(frame, destination);
}

/// Parses a SOCKS5 UDP datagram header, returning `(peer, header_length)`. Fragmented,
/// malformed or name-addressed datagrams are rejected; callers skip one and keep reading.
pub fn parse_udp_datagram(frame: &[u8]) -> Result<(SocketAddr, usize), &'static str> {
	if frame.len() < 4 {
		return Err("SOCKS5 UDP datagram header truncated");
	}
	if frame[..3] != [0x00, 0x00, 0x00] {
		return Err("SOCKS5 UDP datagram has RSV or FRAG set");
	}
	let (peer, header) = match frame[3] {
		0x01 => {
			let bytes = frame
				.get(4..10)
				.ok_or("SOCKS5 UDP datagram header truncated")?;
			let peer = SocketAddr::new(
				IpAddr::V4(Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3])),
				u16::from_be_bytes([bytes[4], bytes[5]]),
			);
			(peer, 10)
		}
		0x04 => {
			let bytes = frame
				.get(4..20)
				.ok_or("SOCKS5 UDP datagram header truncated")?;
			let port = frame
				.get(20..22)
				.ok_or("SOCKS5 UDP datagram header truncated")?;
			let peer = SocketAddr::new(
				IpAddr::V6(Ipv6Addr::from(
					<[u8; 16]>::try_from(bytes).expect("16 bytes checked"),
				)),
				u16::from_be_bytes([port[0], port[1]]),
			);
			(peer, 22)
		}
		_ => return Err("SOCKS5 UDP datagram does not name an address"),
	};
	if frame.len() <= header {
		return Err("SOCKS5 UDP datagram has no payload");
	}
	Ok((peer, header))
}

/// An RFC 1928 section 7 UDP ASSOCIATE relay socket. The TCP control connection stays open
/// for the association's lifetime, so this type owns it; dropping the socket releases the
/// association. Datagrams are framed with the SOCKS5 header on send and de-framed on
/// receive, so callers keep their ordinary send/recv shape. The staging buffers are
/// reused because the voice transport loop is single-task; a poisoned lock is recovered
/// from, since every frame overwrites its buffer from the start.
pub struct SocksUdpSocket {
	/// The association lives as long as this control connection: dropping the socket
	/// releases it, and `control_closed` watches the proxy ending it early.
	control: TcpStream,
	udp: tokio::net::UdpSocket,
	/// The voice server's endpoint that datagrams go to and `recv` accepts.
	peer: SocketAddr,
	staging: Mutex<Vec<u8>>,
	/// The receive staging buffer, taken out of the lock for the awaited read.
	rx: Mutex<Vec<u8>>,
}
impl std::fmt::Debug for SocksUdpSocket {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("SocksUdpSocket([redacted])")
	}
}

/// The receive staging buffer handed back to the socket when the guard drops. The media
/// loop re-selects between the read and its timers, so a read future being cancelled
/// mid-await is routine; the guard returns the buffer to its reuse slot even then,
/// instead of losing it and re-allocating on the next call.
struct StagedFrame<'a> {
	rx: &'a Mutex<Vec<u8>>,
	frame: Option<Vec<u8>>,
}
impl StagedFrame<'_> {
	fn frame(&mut self) -> &mut [u8] {
		self.frame
			.as_mut()
			.expect("frame kept until drop")
			.as_mut_slice()
	}
}
impl Drop for StagedFrame<'_> {
	fn drop(&mut self) {
		if let Some(frame) = self.frame.take() {
			*self
				.rx
				.lock()
				.unwrap_or_else(|poisoned| poisoned.into_inner()) = frame;
		}
	}
}

impl SocksUdpSocket {
	/// Associates `endpoint`'s UDP relay and binds a matching local socket. `peer` names
	/// the voice server's endpoint that datagrams go to and the only source `recv`
	/// accepts; the ASSOCIATE request names that endpoint as its destination, so a
	/// restrictive relay can limit the association to Discord. `bind_failed` describes
	/// failure in the caller's flow. The whole setup shares the TCP paths'
	/// CONNECT_TIMEOUT, so a stalled proxy reports a SOCKS-specific timeout.
	pub async fn associate(
		endpoint: &ProxyEndpoint,
		credentials: Option<&Credentials>,
		peer: SocketAddr,
		bind_failed: &'static str,
	) -> Result<Self, &'static str> {
		tokio::time::timeout(
			CONNECT_TIMEOUT,
			Self::setup(endpoint, credentials, peer, bind_failed),
		)
		.await
		.map_err(|_| "SOCKS5 UDP ASSOCIATE handshake timed out")
		.flatten()
	}

	/// The RFC 1928 UDP ASSOCIATE handshake and relay bind.
	async fn setup(
		endpoint: &ProxyEndpoint,
		credentials: Option<&Credentials>,
		peer: SocketAddr,
		bind_failed: &'static str,
	) -> Result<Self, &'static str> {
		let proxy_host = endpoint.host.trim_start_matches('[').trim_end_matches(']');
		let mut control = TcpStream::connect((proxy_host, endpoint.port))
			.await
			.map_err(|_| "SOCKS5 proxy connection failed")?;
		let _ = control.set_nodelay(true);
		negotiate_socks5_method(&mut control, credentials).await?;
		let mut request = Vec::with_capacity(23);
		// RFC 1928 section 7: DST.ADDR/DST.PORT name where the client sends its datagrams,
		// so the request names the voice server's endpoint and a restrictive relay can
		// limit the association to Discord while a permissive relay ignores it. The
		// datagrams frame the same endpoint, and recv only accepts that source (#1399).
		request.extend_from_slice(&[0x05, 0x03, 0x00]);
		push_socks5_address(&mut request, peer);
		control
			.write_all(&request)
			.await
			.map_err(|_| "SOCKS5 UDP ASSOCIATE write failed")?;
		let mut head = [0u8; 4];
		control
			.read_exact(&mut head)
			.await
			.map_err(|_| "SOCKS5 UDP ASSOCIATE read failed")?;
		if head[0] != 0x05 {
			return Err("Invalid SOCKS5 version");
		}
		if head[1] != 0x00 {
			return Err(associate_rejection(head[1]));
		}
		let relay = match read_socks5_reply_address(&mut control, head[3]).await? {
			SocksReplyAddress::Ip(addr) => {
				if addr.port() == 0 {
					return Err("SOCKS5 UDP relay port missing");
				}
				// A proxy may leave BND.ADDR unspecified, meaning the address the control
				// connection arrived from.
				let unspecified = match addr.ip() {
					IpAddr::V4(ip) => ip.is_unspecified(),
					IpAddr::V6(ip) => ip.is_unspecified(),
				};
				if unspecified {
					SocketAddr::new(
						control
							.peer_addr()
							.map_err(|_| "SOCKS5 UDP relay unavailable")?
							.ip(),
						addr.port(),
					)
				} else {
					addr
				}
			}
			// The relay socket must be usable from here: resolve a named one like any target.
			SocksReplyAddress::Domain { host, port } => {
				if port == 0 {
					return Err("SOCKS5 UDP relay port missing");
				}
				tokio::net::lookup_host((host.as_str(), port))
					.await
					.map_err(|_| "SOCKS5 UDP relay address did not resolve")?
					.next()
					.ok_or("SOCKS5 UDP relay address did not resolve")?
			}
		};
		let udp = tokio::net::UdpSocket::bind(match relay {
			SocketAddr::V4(_) => "0.0.0.0:0",
			SocketAddr::V6(_) => "[::]:0",
		})
		.await
		.map_err(|_| bind_failed)?;
		udp.connect(relay).await.map_err(|_| bind_failed)?;
		Ok(Self {
			control,
			udp,
			peer,
			staging: Mutex::new(Vec::with_capacity(UDP_DATAGRAM_HEADER_MAX + 128)),
			rx: Mutex::new(Vec::new()),
		})
	}

	/// Returns an association-lost error once the proxy has ended the association by
	/// closing or failing the control connection; datagrams can keep "succeeding" after
	/// that, so the media loop checks this on its tick. `None` keeps the call going.
	pub fn control_closed(&self) -> Option<&'static str> {
		let mut scratch = [0u8; 64];
		let closed = "SOCKS5 proxy closed the UDP media association";
		match self.control.try_read(&mut scratch) {
			// EOF or a failed connection ends the association; RFC 1928 defines no
			// control-channel traffic, so stray bytes are ignored.
			Ok(0) => Some(closed),
			Ok(_) => None,
			Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => None,
			Err(_) => Some(closed),
		}
	}

	/// The frame for `destination`, built in the reused staging buffer.
	fn framed(&self, destination: SocketAddr, payload: &[u8]) -> MutexGuard<'_, Vec<u8>> {
		let mut staging = self
			.staging
			.lock()
			.unwrap_or_else(|poisoned| poisoned.into_inner());
		staging.clear();
		push_udp_datagram_header(&mut staging, destination);
		staging.extend_from_slice(payload);
		staging
	}

	/// Sends one datagram through the relay without waiting for capacity, mirroring
	/// `UdpSocket::try_send` on a connected socket.
	pub fn try_send(&self, destination: SocketAddr, payload: &[u8]) -> std::io::Result<usize> {
		let frame = self.framed(destination, payload);
		self.udp.try_send(&frame)
	}

	/// Sends one datagram through the relay, waiting for socket capacity. Only rare one-off
	/// sends wait, so this path builds a fresh frame instead of borrowing the shared
	/// staging buffer across the await.
	pub async fn send(&self, destination: SocketAddr, payload: &[u8]) -> std::io::Result<usize> {
		let mut frame = Vec::with_capacity(UDP_DATAGRAM_HEADER_MAX + payload.len());
		push_udp_datagram_header(&mut frame, destination);
		frame.extend_from_slice(payload);
		self.udp.send(&frame).await
	}

	/// Receives the next datagram's payload, de-framed. Datagrams with a fragmented,
	/// malformed or name-addressed header, and datagrams naming a source other than the
	/// voice server, are skipped: losing one datagram never ends a call, and the next
	/// read carries a fresh header. The frame is read into a reused buffer sized for
	/// the caller's maximum payload plus the framing, so a full-size payload is never
	/// truncated by the caller's buffer; the buffer is taken out of the lock for the
	/// awaited read, since no lock is held across it, and the [`StagedFrame`] guard
	/// returns it to the reuse slot even when the read is cancelled.
	pub async fn recv(&self, packet: &mut [u8]) -> std::io::Result<usize> {
		let wanted = packet.len() + UDP_DATAGRAM_HEADER_MAX;
		let mut staged = {
			let mut rx = self
				.rx
				.lock()
				.unwrap_or_else(|poisoned| poisoned.into_inner());
			if rx.len() < wanted {
				rx.resize(wanted, 0);
			}
			StagedFrame {
				rx: &self.rx,
				frame: Some(std::mem::take(&mut *rx)),
			}
		};
		let result = self.recv_frame(packet, staged.frame()).await;
		drop(staged);
		result
	}

	/// The receive loop proper, on a frame buffer owned by the caller.
	async fn recv_frame(&self, packet: &mut [u8], frame: &mut [u8]) -> std::io::Result<usize> {
		loop {
			let length = self.udp.recv(frame).await?;
			match parse_udp_datagram(&frame[..length]) {
				Ok((source, header)) if source == self.peer => {
					let payload = (length - header).min(packet.len());
					packet[..payload].copy_from_slice(&frame[header..header + payload]);
					return Ok(payload);
				}
				// A foreign source, which a direct route's connected socket would have
				// dropped in the kernel, or a malformed header: skip and keep reading.
				_ => continue,
			}
		}
	}
}

fn base64_encode(input: &[u8]) -> String {
	const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
	let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
	for chunk in input.chunks(3) {
		let b0 = chunk[0];
		let b1 = *chunk.get(1).unwrap_or(&0);
		let b2 = *chunk.get(2).unwrap_or(&0);
		let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
		out.push(TABLE[((n >> 18) & 63) as usize] as char);
		out.push(TABLE[((n >> 12) & 63) as usize] as char);
		out.push(if chunk.len() > 1 {
			TABLE[((n >> 6) & 63) as usize] as char
		} else {
			'='
		});
		out.push(if chunk.len() > 2 {
			TABLE[(n & 63) as usize] as char
		} else {
			'='
		});
	}
	out
}

/// Resolves through DoH when `doh` names a resolver, otherwise through the system resolver.
/// A failed DoH lookup fails the connection: falling back would ask the DNS it replaces.
async fn resolve_host_addrs(
	host: &str,
	doh: Option<&str>,
	resolver: &Resolver,
) -> Result<Vec<IpAddr>, &'static str> {
	if let Ok(ip) = host.parse::<IpAddr>() {
		return Ok(vec![ip]);
	}
	let host = host.to_ascii_lowercase();
	let Some(doh_url) = doh else {
		let addrs: Vec<IpAddr> = tokio::net::lookup_host((host.as_str(), 443))
			.await
			.map_err(|_| "DNS lookup failed")?
			.map(|addr| addr.ip())
			.collect();
		return if addrs.is_empty() {
			Err("DNS returned no addresses")
		} else {
			Ok(addrs)
		};
	};
	let client = resolver.client.as_ref().ok_or("DoH unavailable")?;
	let key = format!("{doh_url}\n{host}");
	if let Ok(cache) = resolver.cache.lock()
		&& let Some(entry) = cache.get(&key)
		&& entry.expires_at > Instant::now()
	{
		return Ok(entry.addrs.clone());
	}
	// Both families, so an unreachable IPv4 answer still leaves IPv6 to try. TTLs count from
	// before either query, so no answer outlives its own.
	let asked = Instant::now();
	let (v4, v6) = tokio::join!(
		query_doh(client, doh_url, &host, 1),
		query_doh(client, doh_url, &host, 28)
	);
	let mut addrs = Vec::new();
	let mut ttl = 300;
	for (found, found_ttl) in [v4, v6].into_iter().flatten() {
		addrs.extend(found);
		ttl = ttl.min(found_ttl);
	}
	if addrs.is_empty() {
		return Err("DoH lookup failed");
	}
	if ttl > 0
		&& let Ok(mut cache) = resolver.cache.lock()
	{
		if cache.len() >= MAX_DNS_CACHE_ENTRIES {
			let now = Instant::now();
			cache.retain(|_, entry| entry.expires_at > now);
			if cache.len() >= MAX_DNS_CACHE_ENTRIES
				&& let Some(first) = cache.keys().next().cloned()
			{
				cache.remove(&first);
			}
		}
		cache.insert(
			key,
			CachedDns {
				addrs: addrs.clone(),
				expires_at: asked + Duration::from_secs(u64::from(ttl)),
			},
		);
	}
	Ok(addrs)
}

async fn query_doh(
	client: &wreq::Client,
	doh_url: &str,
	host: &str,
	qtype: u16,
) -> Result<(Vec<IpAddr>, u32), &'static str> {
	let query = encode_dns_query(host, qtype, 0x4242)?;
	let response = client
		.post(doh_url)
		.header("content-type", "application/dns-message")
		.header("accept", "application/dns-message")
		.body(query)
		.send()
		.await
		.map_err(|_| "DoH request failed")?;
	if !response.status().is_success() {
		return Err("DoH server returned error");
	}
	let bytes = read_bounded(response, MAX_DNS_RESPONSE_BYTES)
		.await
		.ok_or("DoH response too large")?;
	decode_dns_response(&bytes, 0x4242).ok_or("Invalid DoH DNS response")
}

/// Builds an RFC 1035 / RFC 8484 DNS query packet for `host` (`qtype`: 1 = A, 28 = AAAA).
pub fn encode_dns_query(host: &str, qtype: u16, id: u16) -> Result<Vec<u8>, &'static str> {
	let host = host.trim_end_matches('.');
	if host.is_empty() || host.len() > 253 {
		return Err("Invalid DNS hostname");
	}
	let mut packet = Vec::with_capacity(18 + host.len());
	packet.extend_from_slice(&id.to_be_bytes());
	packet.extend_from_slice(&[0x01, 0x00]); // Standard query, recursion desired
	packet.extend_from_slice(&1u16.to_be_bytes()); // QDCOUNT = 1
	packet.extend_from_slice(&[0u8; 6]); // ANCOUNT, NSCOUNT, ARCOUNT = 0
	for label in host.split('.') {
		let bytes = label.as_bytes();
		if bytes.is_empty() || bytes.len() > 63 {
			return Err("Invalid DNS label");
		}
		packet.push(bytes.len() as u8);
		packet.extend_from_slice(bytes);
	}
	packet.push(0); // Root label
	packet.extend_from_slice(&qtype.to_be_bytes());
	packet.extend_from_slice(&1u16.to_be_bytes()); // QCLASS = IN
	Ok(packet)
}

/// Parses an RFC 1035 DNS response packet, returning `(addrs, min_ttl_secs)`.
pub fn decode_dns_response(packet: &[u8], expected_id: u16) -> Option<(Vec<IpAddr>, u32)> {
	if packet.len() < 12 {
		return None;
	}
	let id = u16::from_be_bytes([packet[0], packet[1]]);
	if id != expected_id || (packet[2] & 0x80) == 0 || (packet[3] & 0x0F) != 0 {
		return None;
	}
	let qdcount = u16::from_be_bytes([packet[4], packet[5]]);
	let ancount = u16::from_be_bytes([packet[6], packet[7]]);
	let mut pos = 12;
	for _ in 0..qdcount {
		pos = skip_dns_name(packet, pos)?;
		pos = pos.checked_add(4)?;
		if pos > packet.len() {
			return None;
		}
	}
	let mut addrs = Vec::new();
	let mut min_ttl = 300u32;
	for _ in 0..ancount {
		pos = skip_dns_name(packet, pos)?;
		if pos + 10 > packet.len() {
			return None;
		}
		let rtype = u16::from_be_bytes([packet[pos], packet[pos + 1]]);
		let rclass = u16::from_be_bytes([packet[pos + 2], packet[pos + 3]]);
		let ttl = u32::from_be_bytes([
			packet[pos + 4],
			packet[pos + 5],
			packet[pos + 6],
			packet[pos + 7],
		]);
		let rdlength = u16::from_be_bytes([packet[pos + 8], packet[pos + 9]]) as usize;
		pos += 10;
		if pos + rdlength > packet.len() {
			return None;
		}
		if rclass == 1 {
			match (rtype, rdlength) {
				(1, 4) => {
					let ip = Ipv4Addr::new(
						packet[pos],
						packet[pos + 1],
						packet[pos + 2],
						packet[pos + 3],
					);
					addrs.push(IpAddr::V4(ip));
					min_ttl = min_ttl.min(ttl.min(300));
				}
				(28, 16) => {
					let mut octets = [0u8; 16];
					octets.copy_from_slice(&packet[pos..pos + 16]);
					addrs.push(IpAddr::V6(Ipv6Addr::from(octets)));
					min_ttl = min_ttl.min(ttl.min(300));
				}
				_ => {}
			}
		}
		pos += rdlength;
	}
	Some((addrs, min_ttl))
}

fn skip_dns_name(packet: &[u8], mut pos: usize) -> Option<usize> {
	for _ in 0..128 {
		let len = *packet.get(pos)?;
		if len == 0 {
			return Some(pos + 1);
		}
		if (len & 0xC0) == 0xC0 {
			packet.get(pos + 1)?;
			return Some(pos + 2);
		}
		if len > 63 {
			return None;
		}
		pos = pos.checked_add(1 + usize::from(len))?;
		if pos > packet.len() {
			return None;
		}
	}
	None
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn splits_tls_client_hello_into_two_valid_handshake_records() {
		let mut hello = vec![0x16, 0x03, 0x01, 0x00, 0x10, 0x01];
		hello.extend_from_slice(&[0xAA; 15]);
		let (p1, p2) = split_tls_client_hello(&hello, 2).expect("valid ClientHello splits");
		assert_eq!(&p1[..5], &[0x16, 0x03, 0x01, 0x00, 0x02]);
		assert_eq!(&p1[5..], &[0x01, 0xAA]);
		assert_eq!(&p2[..5], &[0x16, 0x03, 0x01, 0x00, 0x0E]);
		assert_eq!(&p2[5..], &[0xAA; 14]);
		assert!(
			split_tls_client_hello(&[0x16, 0x03, 0x03, 0x00, 0x05, 0x02, 1, 2, 3, 4], 2).is_none()
		);
	}

	#[test]
	fn decodes_dns_answers_and_rejects_truncated_packets() {
		let query = encode_dns_query("discord.com", 1, 0x1234).unwrap();
		let mut response = query.clone();
		response[2] = 0x81;
		response[3] = 0x80;
		response[7] = 1; // ANCOUNT = 1
		// Compressed name pointer to offset 12, A record, IN class, TTL 120, IP 162.159.135.232
		response.extend_from_slice(&[
			0xC0, 0x0C, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x78, 0x00, 0x04, 162, 159, 135,
			232,
		]);
		let (addrs, ttl) = decode_dns_response(&response, 0x1234).unwrap();
		assert_eq!(addrs, vec![IpAddr::V4(Ipv4Addr::new(162, 159, 135, 232))]);
		assert_eq!(ttl, 120);
		for cut in 12..response.len() {
			assert!(
				decode_dns_response(&response[..cut], 0x1234).is_none(),
				"{cut}"
			);
		}
	}

	#[test]
	fn relay_requires_its_token_and_only_tunnels() {
		let expected = format!("Basic {}", base64_encode(b"serein:token"));
		let connect = format!(
			"CONNECT discord.com:443 HTTP/1.1\r\nHost: discord.com:443\r\nProxy-Authorization: {expected}\r\n\r\n"
		);
		assert_eq!(
			parse_request(connect.as_bytes(), &expected),
			Ok(("discord.com".into(), 443))
		);
		for head in [
			"CONNECT discord.com:443 HTTP/1.1\r\nHost: discord.com:443\r\n\r\n".to_owned(),
			connect.replace(
				&expected,
				&format!("Basic {}", base64_encode(b"serein:other")),
			),
			format!("CONNECT discord.com:443 HTTP/1.1\r\nProxy-Authorization: {expected}x\r\n\r\n"),
		] {
			assert_eq!(
				parse_request(head.as_bytes(), &expected),
				Err(RequestError::Unauthorized)
			);
		}
		// Plain HTTP would forward the token to the origin on a reused connection.
		let plain = format!(
			"GET http://example.test/a HTTP/1.1\r\nHost: example.test\r\nProxy-Authorization: {expected}\r\n\r\n"
		);
		assert_eq!(
			parse_request(plain.as_bytes(), &expected),
			Err(RequestError::Invalid)
		);
	}

	#[tokio::test]
	async fn stalled_socks_reply_releases_the_tunnel() {
		// A proxy that accepts the greeting and CONNECT header, then never sends the address.
		let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
		let port = listener.local_addr().unwrap().port();
		tokio::spawn(async move {
			let (mut peer, _) = listener.accept().await.unwrap();
			let mut buf = [0u8; 64];
			let _ = peer.read(&mut buf).await;
			peer.write_all(&[0x05, 0x00]).await.unwrap();
			let _ = peer.read(&mut buf).await;
			peer.write_all(&[0x05, 0x00, 0x00, 0x01]).await.unwrap();
			tokio::time::sleep(Duration::from_secs(3600)).await;
		});
		let settings = NetworkBypass {
			mode: NetworkBypassMode::CustomProxy,
			proxy_url: format!("socks5h://127.0.0.1:{port}"),
			..NetworkBypass::default()
		};
		let resolver = Resolver {
			client: None,
			cache: Mutex::new(BTreeMap::new()),
		};
		tokio::time::pause();
		let result = connect_upstream(
			"discord.com",
			443,
			&Upstream::new(&settings, None),
			&resolver,
		)
		.await;
		assert_eq!(result.err(), Some("SOCKS5 handshake timed out"));
	}
	#[test]
	fn udp_datagrams_frame_and_parse_round_trip() {
		let peers = [
			"127.0.0.1:50000".parse::<SocketAddr>().unwrap(),
			"[::1]:50001".parse::<SocketAddr>().unwrap(),
		];
		for peer in peers {
			let mut frame = Vec::new();
			push_udp_datagram_header(&mut frame, peer);
			let payload = [0xABu8; 74];
			frame.extend_from_slice(&payload);
			let (parsed, header) = parse_udp_datagram(&frame).unwrap();
			assert_eq!(parsed, peer);
			assert_eq!(&frame[header..], &payload);
		}
	}

	#[test]
	fn udp_datagrams_reject_broken_headers() {
		let peer: SocketAddr = "127.0.0.1:50000".parse().unwrap();
		let mut frame = Vec::new();
		push_udp_datagram_header(&mut frame, peer);
		frame.extend_from_slice(b"payload");
		for corrupted in [
			// RSV set.
			{
				let mut frame = frame.clone();
				frame[0] = 0x01;
				frame
			},
			// Fragmentation set: Discord media never fragments.
			{
				let mut frame = frame.clone();
				frame[2] = 0x01;
				frame
			},
			// Domain addressing cannot name a peer.
			{
				let mut frame = frame.clone();
				frame[3] = 0x03;
				frame
			},
			// Header without payload.
			frame[..10].to_vec(),
			frame[..3].to_vec(),
		] {
			assert!(parse_udp_datagram(&corrupted).is_err(), "{corrupted:?}");
		}
	}

	/// A minimal RFC 1928 UDP ASSOCIATE relay: the control connection answers the
	/// handshake and names a local UDP socket, which echoes framed datagrams back.
	async fn spawn_udp_relay() -> u16 {
		let control_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
		let control_port = control_listener.local_addr().unwrap().port();
		let relay = tokio::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
			.await
			.unwrap();
		let relay_port = relay.local_addr().unwrap().port();
		tokio::spawn(async move {
			let (mut control, _) = control_listener.accept().await.unwrap();
			let mut buffer = [0u8; 64];
			// Greeting: one offered method, answered with "no authentication".
			let greeting = control.read(&mut buffer).await.unwrap();
			assert_eq!(&buffer[..greeting], &[0x05, 0x01, 0x00]);
			control.write_all(&[0x05, 0x00]).await.unwrap();
			// ASSOCIATE: the request names the voice server endpoint as DST.ADDR/DST.PORT,
			// per RFC 1928 section 7, so a restrictive relay can limit it to Discord.
			let request = control.read(&mut buffer).await.unwrap();
			assert_eq!(
				&buffer[..request],
				&[0x05, 0x03, 0x00, 0x01, 192, 0, 2, 55, 0x30, 0x39]
			);
			control
				.write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1])
				.await
				.unwrap();
			control.write_all(&relay_port.to_be_bytes()).await.unwrap();
			// Echo every datagram, re-framed as coming from the voice server the
			// datagrams were addressed to, like a real relay's forwarded datagram.
			loop {
				let mut frame = [0u8; 4096];
				let (length, sender) = relay.recv_from(&mut frame).await.unwrap();
				let (peer, header) = parse_udp_datagram(&frame[..length]).unwrap();
				assert_eq!(peer, SocketAddr::from(([192, 0, 2, 55], 0x3039)));
				let mut reply = Vec::new();
				push_udp_datagram_header(&mut reply, peer);
				reply.extend_from_slice(&frame[header..length]);
				relay.send_to(&reply, sender).await.unwrap();
			}
		});
		control_port
	}

	#[tokio::test]
	async fn socks_udp_associate_relays_datagrams_both_ways() {
		let control_port = spawn_udp_relay().await;
		let endpoint =
			model::network_bypass::parse_proxy_url(&format!("socks5h://127.0.0.1:{control_port}"))
				.unwrap();
		let peer = SocketAddr::from(([192, 0, 2, 55], 0x3039));
		let socket = SocksUdpSocket::associate(&endpoint, None, peer, "bind failed")
			.await
			.unwrap();
		let payload = b"discVoiceProbe";
		// The first datagram waits for capacity, which also marks the relay writable
		// for the runtime, exactly like the transport's initial discovery probe.
		socket.send(peer, payload).await.unwrap();
		socket.try_send(peer, payload).unwrap();
		let mut packet = [0u8; 128];
		let length = tokio::time::timeout(Duration::from_secs(5), socket.recv(&mut packet))
			.await
			.unwrap()
			.unwrap();
		assert_eq!(&packet[..length], payload);
		// The control connection outlives datagrams; the association stays open.
		assert!(socket.control_closed().is_none());
	}

	#[tokio::test]
	async fn socks_udp_associate_reports_unsupported_commands() {
		let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
		let port = listener.local_addr().unwrap().port();
		tokio::spawn(async move {
			let (mut control, _) = listener.accept().await.unwrap();
			let mut buffer = [0u8; 64];
			let _ = control.read(&mut buffer).await.unwrap();
			control.write_all(&[0x05, 0x00]).await.unwrap();
			let _ = control.read(&mut buffer).await.unwrap();
			// Command not supported: the proxy carries no UDP.
			control
				.write_all(&[0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
				.await
				.unwrap();
		});
		let endpoint =
			model::network_bypass::parse_proxy_url(&format!("socks5h://127.0.0.1:{port}")).unwrap();
		let error = SocksUdpSocket::associate(
			&endpoint,
			None,
			SocketAddr::from(([192, 0, 2, 55], 1234)),
			"bind failed",
		)
		.await
		.unwrap_err();
		assert_eq!(error, NO_UDP_ASSOCIATE);
	}

	#[test]
	fn socks_errors_are_named_by_the_helper() {
		for error in [
			NO_UDP_ASSOCIATE,
			"SOCKS5 UDP ASSOCIATE is not allowed by the proxy ruleset",
			"SOCKS5 UDP ASSOCIATE handshake timed out",
			"Invalid SOCKS5 version",
		] {
			assert!(is_socks_error(error));
		}
		for error in ["Could not bind voice UDP socket", "bind failed"] {
			assert!(!is_socks_error(error));
		}
	}

	#[tokio::test]
	async fn stalled_associate_reply_reports_a_socks_timeout() {
		// A proxy that answers the greeting but never the ASSOCIATE request.
		let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
		let port = listener.local_addr().unwrap().port();
		tokio::spawn(async move {
			let (mut control, _) = listener.accept().await.unwrap();
			let mut buffer = [0u8; 64];
			let _ = control.read(&mut buffer).await.unwrap();
			control.write_all(&[0x05, 0x00]).await.unwrap();
			let _ = control.read(&mut buffer).await.unwrap();
			tokio::time::sleep(Duration::from_secs(3600)).await;
		});
		let endpoint =
			model::network_bypass::parse_proxy_url(&format!("socks5h://127.0.0.1:{port}")).unwrap();
		tokio::time::pause();
		let result = SocksUdpSocket::associate(
			&endpoint,
			None,
			SocketAddr::from(([192, 0, 2, 55], 1234)),
			"bind failed",
		)
		.await;
		assert_eq!(
			result.err(),
			Some("SOCKS5 UDP ASSOCIATE handshake timed out")
		);
	}

	#[tokio::test]
	async fn socks_udp_associate_notices_a_closed_control_connection() {
		// A relay that completes the handshake and immediately ends the association:
		// datagrams would keep "succeeding" while the relay is gone.
		let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
		let port = listener.local_addr().unwrap().port();
		let relay = tokio::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
			.await
			.unwrap();
		let relay_port = relay.local_addr().unwrap().port();
		tokio::spawn(async move {
			let (mut control, _) = listener.accept().await.unwrap();
			let mut buffer = [0u8; 64];
			let _ = control.read(&mut buffer).await.unwrap();
			control.write_all(&[0x05, 0x00]).await.unwrap();
			let _ = control.read(&mut buffer).await.unwrap();
			control
				.write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1])
				.await
				.unwrap();
			control.write_all(&relay_port.to_be_bytes()).await.unwrap();
			drop(control);
		});
		let endpoint =
			model::network_bypass::parse_proxy_url(&format!("socks5h://127.0.0.1:{port}")).unwrap();
		let socket = SocksUdpSocket::associate(
			&endpoint,
			None,
			SocketAddr::from(([192, 0, 2, 55], 1234)),
			"bind failed",
		)
		.await
		.unwrap();
		for _ in 0..200 {
			if socket.control_closed().is_some() {
				return;
			}
			tokio::time::sleep(Duration::from_millis(10)).await;
		}
		panic!("the closed control connection was never noticed");
	}

	#[tokio::test]
	async fn socks_udp_associate_resolves_a_domain_relay() {
		// A relay that names itself with a hostname instead of an address.
		let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
		let port = listener.local_addr().unwrap().port();
		let relay = tokio::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
			.await
			.unwrap();
		let relay_port = relay.local_addr().unwrap().port();
		tokio::spawn(async move {
			let (mut control, _) = listener.accept().await.unwrap();
			let mut buffer = [0u8; 64];
			let _ = control.read(&mut buffer).await.unwrap();
			control.write_all(&[0x05, 0x00]).await.unwrap();
			let _ = control.read(&mut buffer).await.unwrap();
			// BND.ADDR of ATYP 3 names the relay socket.
			let host = relay.local_addr().unwrap().ip().to_string();
			let mut bound = vec![0x05, 0x00, 0x00, 0x03, host.len() as u8];
			bound.extend_from_slice(host.as_bytes());
			control.write_all(&bound).await.unwrap();
			control.write_all(&relay_port.to_be_bytes()).await.unwrap();
			let mut frame = [0u8; 4096];
			let (length, sender) = relay.recv_from(&mut frame).await.unwrap();
			let (_, header) = parse_udp_datagram(&frame[..length]).unwrap();
			let mut reply = Vec::new();
			push_udp_datagram_header(&mut reply, SocketAddr::from(([192, 0, 2, 55], 0x3039)));
			reply.extend_from_slice(&frame[header..length]);
			relay.send_to(&reply, sender).await.unwrap();
		});
		let endpoint =
			model::network_bypass::parse_proxy_url(&format!("socks5h://127.0.0.1:{port}")).unwrap();
		let peer = SocketAddr::from(([192, 0, 2, 55], 0x3039));
		let socket = SocksUdpSocket::associate(&endpoint, None, peer, "bind failed")
			.await
			.unwrap();
		socket.send(peer, b"payload").await.unwrap();
		let mut packet = [0u8; 128];
		let length = tokio::time::timeout(Duration::from_secs(5), socket.recv(&mut packet))
			.await
			.unwrap()
			.unwrap();
		assert_eq!(&packet[..length], b"payload");
	}

	#[tokio::test]
	async fn socks_udp_recv_skips_foreign_sources() {
		// A relay forwarding one frame that claims another origin: the connected socket
		// of a direct route would never have delivered it either.
		let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
		let port = listener.local_addr().unwrap().port();
		let relay = tokio::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
			.await
			.unwrap();
		let relay_port = relay.local_addr().unwrap().port();
		tokio::spawn(async move {
			let (mut control, _) = listener.accept().await.unwrap();
			let mut buffer = [0u8; 64];
			let _ = control.read(&mut buffer).await.unwrap();
			control.write_all(&[0x05, 0x00]).await.unwrap();
			let _ = control.read(&mut buffer).await.unwrap();
			control
				.write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1])
				.await
				.unwrap();
			control.write_all(&relay_port.to_be_bytes()).await.unwrap();
			let mut frame = [0u8; 4096];
			let (length, sender) = relay.recv_from(&mut frame).await.unwrap();
			let (_, header) = parse_udp_datagram(&frame[..length]).unwrap();
			let mut forged = Vec::new();
			push_udp_datagram_header(&mut forged, SocketAddr::from(([203, 0, 113, 9], 9999)));
			forged.extend_from_slice(b"spoofed");
			relay.send_to(&forged, sender).await.unwrap();
			let mut reply = Vec::new();
			push_udp_datagram_header(&mut reply, SocketAddr::from(([192, 0, 2, 55], 0x3039)));
			reply.extend_from_slice(&frame[header..length]);
			relay.send_to(&reply, sender).await.unwrap();
		});
		let endpoint =
			model::network_bypass::parse_proxy_url(&format!("socks5h://127.0.0.1:{port}")).unwrap();
		let peer = SocketAddr::from(([192, 0, 2, 55], 0x3039));
		let socket = SocksUdpSocket::associate(&endpoint, None, peer, "bind failed")
			.await
			.unwrap();
		socket.send(peer, b"payload").await.unwrap();
		let mut packet = [0u8; 128];
		let length = tokio::time::timeout(Duration::from_secs(5), socket.recv(&mut packet))
			.await
			.unwrap()
			.unwrap();
		assert_eq!(&packet[..length], b"payload");
	}
}
