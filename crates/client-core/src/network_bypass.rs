//! Userspace DPI bypass (TLS ClientHello fragmentation + DoH), Cloudflare WARP, and SOCKS5/HTTP
//! proxy routing scoped strictly to Serein's own connections (no WinDivert or system-wide hooks).
use model::{NetworkBypass, NetworkBypassMode};
use std::{
	collections::BTreeMap,
	net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
	sync::{
		Arc, Mutex, OnceLock,
		atomic::{AtomicU16, AtomicU64, Ordering},
	},
	time::{Duration, Instant},
};
use tokio::{
	io::{AsyncReadExt, AsyncWriteExt},
	net::{TcpListener, TcpStream},
	sync::{Semaphore, watch},
};
use zeroize::Zeroizing;

const MAX_CONCURRENT_TUNNELS: usize = 256;
const MAX_CONNECT_HEADER_BYTES: usize = 8192;
const MAX_TLS_HELLO_BYTES: usize = 16384;
const MAX_DNS_CACHE_ENTRIES: usize = 256;
const MAX_DNS_RESPONSE_BYTES: usize = 4096;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DOH_TIMEOUT: Duration = Duration::from_secs(5);

type ActiveHttpProxy = Mutex<Option<(String, Option<BypassCredentials>)>>;
type DohContext<'a> = (
	&'a str,
	Option<&'a wreq::Client>,
	&'a Mutex<BTreeMap<String, CachedDns>>,
);

static ACTIVE_PORT: AtomicU16 = AtomicU16::new(0);
static GENERATION: AtomicU64 = AtomicU64::new(1);
static ACTIVE_HTTP_PROXY: OnceLock<ActiveHttpProxy> = OnceLock::new();

#[derive(Clone)]
pub struct BypassCredentials {
	pub username: Zeroizing<String>,
	pub password: Zeroizing<String>,
}

impl PartialEq for BypassCredentials {
	fn eq(&self, other: &Self) -> bool {
		*self.username == *other.username && *self.password == *other.password
	}
}
impl Eq for BypassCredentials {}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct BypassRuntimeConfig {
	pub settings: NetworkBypass,
	pub credentials: Option<BypassCredentials>,
}

/// Local HTTP CONNECT URL (`http://127.0.0.1:<port>`) when the userspace relay is active,
/// or an `https://` upstream proxy URL if configured directly.
pub fn active_proxy_url() -> Option<String> {
	let port = ACTIVE_PORT.load(Ordering::Acquire);
	if port != 0 {
		return Some(format!("http://127.0.0.1:{port}"));
	}
	None
}

/// Monotonic counter incremented whenever network bypass settings change, so long-lived
/// workers (e.g. avatar/media pools) know when to rebuild their `wreq::Client`.
pub fn active_generation() -> u64 {
	GENERATION.load(Ordering::Acquire)
}

/// Applies the active Serein network bypass proxy (if any) to a `wreq::ClientBuilder`.
/// Always disables OS environment proxy fallback via `.no_proxy()` first.
pub fn apply_to_builder(builder: wreq::ClientBuilder) -> wreq::ClientBuilder {
	let builder = builder.no_proxy();
	if let Some(url) = active_proxy_url()
		&& let Ok(proxy) = wreq::Proxy::all(&url)
	{
		return builder.proxy(proxy);
	}
	if let Some(lock) = ACTIVE_HTTP_PROXY.get()
		&& let Ok(guard) = lock.lock()
		&& let Some((url, creds)) = &*guard
		&& let Ok(mut proxy) = wreq::Proxy::all(url)
	{
		if let Some(creds) = creds {
			proxy = proxy.basic_auth(creds.username.as_str(), creds.password.as_str());
		}
		return builder.proxy(proxy);
	}
	builder
}

pub struct BypassRelay {
	port: u16,
	tx: watch::Sender<Arc<BypassRuntimeConfig>>,
	task: tokio::task::JoinHandle<()>,
}

impl BypassRelay {
	pub fn start(
		runtime: &tokio::runtime::Handle,
		initial: BypassRuntimeConfig,
	) -> std::io::Result<Self> {
		let std_listener = std::net::TcpListener::bind("127.0.0.1:0")?;
		std_listener.set_nonblocking(true)?;
		let port = std_listener.local_addr()?.port();
		let _guard = runtime.enter();
		let listener = TcpListener::from_std(std_listener)?;
		let (tx, rx) = watch::channel(Arc::new(initial.clone()));
		publish_active(port, &initial);
		let doh_client = wreq::Client::builder()
			.no_proxy()
			.redirect(wreq::redirect::Policy::none())
			.timeout(DOH_TIMEOUT)
			.connect_timeout(DOH_TIMEOUT)
			.build()
			.ok();
		let dns_cache = Arc::new(Mutex::new(BTreeMap::new()));
		let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_TUNNELS));
		let task = runtime.spawn(accept_loop(listener, rx, doh_client, dns_cache, semaphore));
		Ok(Self { port, tx, task })
	}

	pub fn update(&self, config: BypassRuntimeConfig) {
		publish_active(self.port, &config);
		let _ = self.tx.send(Arc::new(config));
		GENERATION.fetch_add(1, Ordering::Release);
	}

	pub fn local_url(&self) -> String {
		format!("http://127.0.0.1:{}", self.port)
	}

	/// Probes Discord connectivity on startup (Direct -> DPI bypass profiles -> Cloudflare WARP SOCKS5).
	pub fn start_auto_probe(
		&self,
		runtime: &tokio::runtime::Handle,
		auto_start_warp: bool,
		on_change: impl Fn() + Send + Sync + 'static,
	) -> AutoProbeHandle {
		let (status_tx, status) = watch::channel(Some("Checking Discord connection...".to_owned()));
		let port = self.port;
		let tx = self.tx.clone();
		let task = runtime.spawn(async move {
			run_auto_probe(port, tx, status_tx, auto_start_warp, on_change).await;
		});
		AutoProbeHandle { task, status }
	}
}

pub struct AutoProbeHandle {
	task: tokio::task::JoinHandle<()>,
	pub status: watch::Receiver<Option<String>>,
}

impl Drop for AutoProbeHandle {
	fn drop(&mut self) {
		self.task.abort();
	}
}

async fn run_auto_probe(
	port: u16,
	tx: watch::Sender<Arc<BypassRuntimeConfig>>,
	status_tx: watch::Sender<Option<String>>,
	auto_start_warp: bool,
	on_change: impl Fn() + Send + Sync + 'static,
) {
	let set_status = |msg: &str| {
		let _ = status_tx.send(Some(msg.to_owned()));
		on_change();
	};
	let apply = |settings: NetworkBypass| {
		let cfg = BypassRuntimeConfig {
			settings,
			credentials: None,
		};
		publish_active(port, &cfg);
		let _ = tx.send(Arc::new(cfg));
		GENERATION.fetch_add(1, Ordering::Release);
	};

	set_status("Auto: Testing direct Discord connection...");
	apply(NetworkBypass {
		mode: NetworkBypassMode::Direct,
		..NetworkBypass::default()
	});
	if probe_discord(Duration::from_secs(3)).await {
		set_status("Auto: Connected directly");
		return;
	}

	let profiles: [(&str, u8, bool, &str); 4] = [
		("2 B + Cloudflare DoH", 2, true, ""),
		("1 B + Cloudflare DoH", 1, true, ""),
		("4 B + 1.0.0.1 DoH", 4, true, "https://1.0.0.1/dns-query"),
		("2 B + System DNS", 2, false, ""),
	];
	for (label, chunk_size, doh_enabled, doh_url) in profiles {
		set_status(&format!("Auto: Trying DPI Bypass ({label})..."));
		apply(NetworkBypass {
			mode: NetworkBypassMode::DpiBypass,
			dpi_split_sni: true,
			dpi_chunk_size: chunk_size,
			doh_enabled,
			doh_url: doh_url.to_owned(),
			route_all_discord: true,
			..NetworkBypass::default()
		});
		if probe_discord(Duration::from_secs(4)).await {
			set_status(&format!("Auto: Connected via DPI Bypass ({label})"));
			return;
		}
	}

	if auto_start_warp {
		set_status("Auto: DPI bypass failed, starting Cloudflare WARP SOCKS5...");
		if ensure_warp_proxy_running().await {
			apply(NetworkBypass {
				mode: NetworkBypassMode::CloudflareWarp,
				route_all_discord: true,
				..NetworkBypass::default()
			});
			if probe_discord(Duration::from_secs(5)).await {
				set_status("Auto: Connected via Cloudflare WARP SOCKS5 (127.0.0.1:40000)");
				return;
			}
		}
		set_status("Auto: Discord unreachable (Direct, DPI Bypass, and WARP SOCKS5 failed)");
	} else {
		set_status("Auto: Direct and DPI Bypass failed (WARP auto-start disabled)");
	}
}

async fn probe_discord(timeout: Duration) -> bool {
	let Ok(client) = apply_to_builder(wreq::Client::builder())
		.redirect(wreq::redirect::Policy::none())
		.timeout(timeout)
		.connect_timeout(timeout)
		.build()
	else {
		return false;
	};
	tokio::time::timeout(
		timeout,
		client.get("https://discord.com/api/v10/gateway").send(),
	)
	.await
	.is_ok_and(|res| res.is_ok())
}

async fn ensure_warp_proxy_running() -> bool {
	if is_warp_socks_listening().await {
		return true;
	}
	let started = tokio::task::spawn_blocking(run_warp_cli_proxy)
		.await
		.unwrap_or(false);
	if !started {
		return false;
	}
	for _ in 0..16 {
		if is_warp_socks_listening().await {
			return true;
		}
		tokio::time::sleep(Duration::from_millis(500)).await;
	}
	false
}

async fn is_warp_socks_listening() -> bool {
	tokio::time::timeout(
		Duration::from_millis(400),
		TcpStream::connect("127.0.0.1:40000"),
	)
	.await
	.is_ok_and(|res| res.is_ok())
}

fn run_warp_cli_proxy() -> bool {
	let candidates: &[&str] = if cfg!(target_os = "windows") {
		&[
			"warp-cli",
			r"C:\Program Files\Cloudflare\Cloudflare WARP\warp-cli.exe",
		]
	} else {
		&["warp-cli"]
	};
	for bin in candidates {
		if run_warp_cmd(bin, &["mode", "proxy"]) && run_warp_cmd(bin, &["connect"]) {
			return true;
		}
	}
	false
}

fn run_warp_cmd(bin: &str, args: &[&str]) -> bool {
	let mut cmd = std::process::Command::new(bin);
	cmd.args(args)
		.stdin(std::process::Stdio::null())
		.stdout(std::process::Stdio::null())
		.stderr(std::process::Stdio::null());
	#[cfg(target_os = "windows")]
	{
		use std::os::windows::process::CommandExt;
		const CREATE_NO_WINDOW: u32 = 0x0800_0000;
		cmd.creation_flags(CREATE_NO_WINDOW);
	}
	cmd.status().is_ok_and(|status| status.success())
}

impl Drop for BypassRelay {
	fn drop(&mut self) {
		ACTIVE_PORT.store(0, Ordering::Release);
		if let Some(lock) = ACTIVE_HTTP_PROXY.get()
			&& let Ok(mut guard) = lock.lock()
		{
			*guard = None;
		}
		self.task.abort();
	}
}

fn publish_active(port: u16, config: &BypassRuntimeConfig) {
	let lock = ACTIVE_HTTP_PROXY.get_or_init(|| Mutex::new(None));
	if !config.settings.is_active() || config.settings.validate().is_err() {
		ACTIVE_PORT.store(0, Ordering::Release);
		if let Ok(mut guard) = lock.lock() {
			*guard = None;
		}
		return;
	}
	if config.settings.mode == NetworkBypassMode::CustomProxy
		&& let Some(url) = config.settings.effective_proxy_url()
		&& url.starts_with("https://")
	{
		ACTIVE_PORT.store(0, Ordering::Release);
		if let Ok(mut guard) = lock.lock() {
			*guard = Some((url.to_owned(), config.credentials.clone()));
		}
		return;
	}
	if let Ok(mut guard) = lock.lock() {
		*guard = None;
	}
	ACTIVE_PORT.store(port, Ordering::Release);
}

#[derive(Clone)]
struct CachedDns {
	addrs: Vec<IpAddr>,
	expires_at: Instant,
}

async fn accept_loop(
	listener: TcpListener,
	rx: watch::Receiver<Arc<BypassRuntimeConfig>>,
	doh_client: Option<wreq::Client>,
	dns_cache: Arc<Mutex<BTreeMap<String, CachedDns>>>,
	semaphore: Arc<Semaphore>,
) {
	loop {
		let Ok((stream, _)) = listener.accept().await else {
			break;
		};
		let Ok(permit) = semaphore.clone().try_acquire_owned() else {
			drop(stream);
			continue;
		};
		let config = rx.borrow().clone();
		let doh = doh_client.clone();
		let cache = dns_cache.clone();
		tokio::spawn(async move {
			let _permit = permit;
			let _ = stream.set_nodelay(true);
			let _ = handle_client(stream, config, doh, cache).await;
		});
	}
}

enum ClientRequest {
	Connect {
		host: String,
		port: u16,
	},
	PlainHttp {
		host: String,
		port: u16,
		raw: Vec<u8>,
	},
}

async fn read_client_request(client: &mut TcpStream) -> Result<ClientRequest, &'static str> {
	let mut buf = Vec::with_capacity(512);
	let mut tmp = [0u8; 1024];
	let header_end = loop {
		if buf.len() >= MAX_CONNECT_HEADER_BYTES {
			return Err("Proxy request header too large");
		}
		let n = tokio::time::timeout(CONNECT_TIMEOUT, client.read(&mut tmp))
			.await
			.map_err(|_| "Proxy request timed out")?
			.map_err(|_| "Proxy read failed")?;
		if n == 0 {
			return Err("Client closed before request");
		}
		buf.extend_from_slice(&tmp[..n]);
		if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
			break pos + 4;
		}
	};

	let head = std::str::from_utf8(&buf[..header_end]).map_err(|_| "Invalid UTF-8 request")?;
	let first_line = head.lines().next().ok_or("Empty request")?;
	let mut parts = first_line.split_whitespace();
	let method = parts.next().ok_or("Missing method")?;
	let target = parts.next().ok_or("Missing target")?;
	let _version = parts.next().ok_or("Missing HTTP version")?;

	if method.eq_ignore_ascii_case("CONNECT") {
		let (host, port) = parse_host_port(target, 443)?;
		Ok(ClientRequest::Connect { host, port })
	} else {
		let url = url::Url::parse(target).map_err(|_| "Invalid proxy URL target")?;
		let host = url.host_str().ok_or("Missing target host")?.to_owned();
		let port = url.port_or_known_default().unwrap_or(80);
		Ok(ClientRequest::PlainHttp {
			host,
			port,
			raw: buf,
		})
	}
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
	config: Arc<BypassRuntimeConfig>,
	doh_client: Option<wreq::Client>,
	dns_cache: Arc<Mutex<BTreeMap<String, CachedDns>>>,
) -> Result<(), &'static str> {
	let request = match read_client_request(&mut client).await {
		Ok(req) => req,
		Err(err) => {
			let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").await;
			return Err(err);
		}
	};

	let (host, port, plain_http) = match request {
		ClientRequest::Connect { host, port } => (host, port, None),
		ClientRequest::PlainHttp { host, port, raw } => (host, port, Some(raw)),
	};

	let upstream_result =
		connect_upstream(&host, port, &config, doh_client.as_ref(), &dns_cache).await;

	let mut upstream = match upstream_result {
		Ok(stream) => stream,
		Err(err) => {
			let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n").await;
			return Err(err);
		}
	};
	let _ = upstream.set_nodelay(true);

	if let Some(raw_http) = plain_http {
		upstream
			.write_all(&raw_http)
			.await
			.map_err(|_| "Upstream HTTP write failed")?;
		let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
		return Ok(());
	}

	client
		.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
		.await
		.map_err(|_| "Client handshake write failed")?;
	client
		.flush()
		.await
		.map_err(|_| "Client handshake flush failed")?;

	if config.settings.mode == NetworkBypassMode::DpiBypass && config.settings.dpi_split_sni {
		relay_with_dpi_split(&mut client, &mut upstream, config.settings.dpi_chunk_size).await?;
	}

	let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
	Ok(())
}

async fn connect_upstream(
	host: &str,
	port: u16,
	config: &BypassRuntimeConfig,
	doh_client: Option<&wreq::Client>,
	dns_cache: &Mutex<BTreeMap<String, CachedDns>>,
) -> Result<TcpStream, &'static str> {
	match config.settings.mode {
		NetworkBypassMode::Auto | NetworkBypassMode::Direct | NetworkBypassMode::DpiBypass => {
			let addrs = resolve_host_addrs(
				host,
				config.settings.mode == NetworkBypassMode::DpiBypass && config.settings.doh_enabled,
				config.settings.effective_doh_url(),
				doh_client,
				dns_cache,
			)
			.await?;
			connect_any(&addrs, port).await
		}
		NetworkBypassMode::CloudflareWarp | NetworkBypassMode::CustomProxy => {
			let proxy_url = config
				.settings
				.effective_proxy_url()
				.ok_or("Proxy URL not configured")?;
			let parsed = url::Url::parse(proxy_url).map_err(|_| "Invalid proxy URL")?;
			let proxy_host = parsed.host_str().ok_or("Missing proxy host")?;
			let default_port = match parsed.scheme() {
				"socks5" | "socks5h" => 1080,
				"https" => 443,
				_ => 8080,
			};
			let proxy_port = parsed.port().unwrap_or(default_port);

			match parsed.scheme() {
				"socks5" | "socks5h" => {
					let remote_dns = parsed.scheme() == "socks5h";
					let doh = config.settings.doh_enabled.then_some((
						config.settings.effective_doh_url(),
						doh_client,
						dns_cache,
					));
					connect_socks5(
						proxy_host,
						proxy_port,
						host,
						port,
						remote_dns,
						config.credentials.as_ref(),
						doh,
					)
					.await
				}
				"http" => {
					connect_http_proxy(
						proxy_host,
						proxy_port,
						host,
						port,
						config.credentials.as_ref(),
					)
					.await
				}
				_ => Err("Unsupported proxy scheme in local relay"),
			}
		}
	}
}

async fn connect_any(addrs: &[IpAddr], port: u16) -> Result<TcpStream, &'static str> {
	for &ip in addrs {
		if let Ok(Ok(stream)) = tokio::time::timeout(
			CONNECT_TIMEOUT,
			TcpStream::connect(SocketAddr::new(ip, port)),
		)
		.await
		{
			return Ok(stream);
		}
	}
	Err("TCP connection failed")
}

/// Reads the initial TLS ClientHello from `client` and fragments it into multiple TLS Handshake
/// records sent in separate TCP segments (`TCP_NODELAY` + `flush` + 1 ms pacing) so stateless
/// and first-packet SNI DPI cannot inspect the hostname in a single packet.
async fn relay_with_dpi_split(
	client: &mut TcpStream,
	upstream: &mut TcpStream,
	chunk_size: u8,
) -> Result<(), &'static str> {
	let mut first = Vec::with_capacity(2048);
	let mut tmp = [0u8; 4096];
	let n = tokio::time::timeout(CONNECT_TIMEOUT, client.read(&mut tmp))
		.await
		.map_err(|_| "ClientHello read timed out")?
		.map_err(|_| "ClientHello read failed")?;
	if n == 0 {
		return Err("Client closed before ClientHello");
	}
	first.extend_from_slice(&tmp[..n]);

	// If this is a TLS Handshake record, ensure we have the complete first record before splitting.
	if first.len() >= 5 && first[0] == 0x16 && first[1] == 0x03 && first[2] <= 0x04 {
		let rec_len = u16::from_be_bytes([first[3], first[4]]) as usize;
		let target_len = 5 + rec_len;
		if target_len <= MAX_TLS_HELLO_BYTES {
			while first.len() < target_len {
				let more = tokio::time::timeout(CONNECT_TIMEOUT, client.read(&mut tmp))
					.await
					.map_err(|_| "ClientHello read timed out")?
					.map_err(|_| "ClientHello read failed")?;
				if more == 0 {
					break;
				}
				first.extend_from_slice(&tmp[..more]);
			}
		}
	}

	if let Some((part1, part2)) = split_tls_client_hello(&first, usize::from(chunk_size)) {
		upstream
			.write_all(&part1)
			.await
			.map_err(|_| "Upstream fragment write failed")?;
		upstream
			.flush()
			.await
			.map_err(|_| "Upstream fragment flush failed")?;
		// Brief yield ensures the OS TCP stack emits part1 in its own TCP segment before part2.
		tokio::time::sleep(Duration::from_millis(1)).await;
		upstream
			.write_all(&part2)
			.await
			.map_err(|_| "Upstream fragment write failed")?;
		upstream
			.flush()
			.await
			.map_err(|_| "Upstream fragment flush failed")?;
	} else {
		upstream
			.write_all(&first)
			.await
			.map_err(|_| "Upstream write failed")?;
	}
	Ok(())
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

async fn connect_socks5(
	proxy_host: &str,
	proxy_port: u16,
	target_host: &str,
	target_port: u16,
	remote_dns: bool,
	creds: Option<&BypassCredentials>,
	doh: Option<DohContext<'_>>,
) -> Result<TcpStream, &'static str> {
	let mut stream = tokio::time::timeout(
		CONNECT_TIMEOUT,
		TcpStream::connect((proxy_host, proxy_port)),
	)
	.await
	.map_err(|_| "SOCKS5 proxy connection timed out")?
	.map_err(|_| "SOCKS5 proxy connection failed")?;
	let _ = stream.set_nodelay(true);

	// RFC 1928 Greeting
	if creds.is_some() {
		stream
			.write_all(&[0x05, 0x02, 0x00, 0x02])
			.await
			.map_err(|_| "SOCKS5 greeting failed")?;
	} else {
		stream
			.write_all(&[0x05, 0x01, 0x00])
			.await
			.map_err(|_| "SOCKS5 greeting failed")?;
	}
	let mut method_reply = [0u8; 2];
	tokio::time::timeout(CONNECT_TIMEOUT, stream.read_exact(&mut method_reply))
		.await
		.map_err(|_| "SOCKS5 greeting timed out")?
		.map_err(|_| "SOCKS5 greeting failed")?;
	if method_reply[0] != 0x05 {
		return Err("Invalid SOCKS5 version");
	}
	match method_reply[1] {
		0x00 => {}
		0x02 => {
			let creds = creds.ok_or("SOCKS5 proxy requires authentication")?;
			let user = creds.username.as_bytes();
			let pass = creds.password.as_bytes();
			if user.is_empty() || user.len() > 255 || pass.len() > 255 {
				return Err("SOCKS5 credentials exceed protocol bounds");
			}
			let mut auth_req = Vec::with_capacity(3 + user.len() + pass.len());
			auth_req.push(0x01);
			auth_req.push(user.len() as u8);
			auth_req.extend_from_slice(user);
			auth_req.push(pass.len() as u8);
			auth_req.extend_from_slice(pass);
			stream
				.write_all(&auth_req)
				.await
				.map_err(|_| "SOCKS5 auth write failed")?;
			let mut auth_reply = [0u8; 2];
			tokio::time::timeout(CONNECT_TIMEOUT, stream.read_exact(&mut auth_reply))
				.await
				.map_err(|_| "SOCKS5 auth timed out")?
				.map_err(|_| "SOCKS5 auth read failed")?;
			if auth_reply[1] != 0x00 {
				return Err("SOCKS5 authentication rejected");
			}
		}
		_ => return Err("SOCKS5 authentication method rejected"),
	}

	// RFC 1928 CONNECT request
	let mut req = Vec::with_capacity(16 + target_host.len());
	req.extend_from_slice(&[0x05, 0x01, 0x00]);
	if let Ok(ip) = target_host.parse::<IpAddr>() {
		append_socks5_addr(&mut req, ip);
	} else if !remote_dns
		&& let Some((doh_url, doh_client, dns_cache)) = doh
		&& let Ok(addrs) =
			resolve_host_addrs(target_host, true, doh_url, doh_client, dns_cache).await
		&& let Some(&ip) = addrs.first()
	{
		append_socks5_addr(&mut req, ip);
	} else {
		let bytes = target_host.as_bytes();
		if bytes.is_empty() || bytes.len() > 255 {
			return Err("Target hostname too long for SOCKS5");
		}
		req.push(0x03);
		req.push(bytes.len() as u8);
		req.extend_from_slice(bytes);
	}
	req.extend_from_slice(&target_port.to_be_bytes());
	stream
		.write_all(&req)
		.await
		.map_err(|_| "SOCKS5 CONNECT write failed")?;

	let mut head = [0u8; 4];
	tokio::time::timeout(CONNECT_TIMEOUT, stream.read_exact(&mut head))
		.await
		.map_err(|_| "SOCKS5 CONNECT timed out")?
		.map_err(|_| "SOCKS5 CONNECT read failed")?;
	if head[0] != 0x05 || head[1] != 0x00 {
		return Err("SOCKS5 CONNECT rejected");
	}
	consume_socks5_bound_addr(&mut stream, head[3]).await?;
	Ok(stream)
}

fn append_socks5_addr(buf: &mut Vec<u8>, ip: IpAddr) {
	match ip {
		IpAddr::V4(v4) => {
			buf.push(0x01);
			buf.extend_from_slice(&v4.octets());
		}
		IpAddr::V6(v6) => {
			buf.push(0x04);
			buf.extend_from_slice(&v6.octets());
		}
	}
}

async fn consume_socks5_bound_addr(stream: &mut TcpStream, atyp: u8) -> Result<(), &'static str> {
	match atyp {
		0x01 => {
			let mut tail = [0u8; 6];
			stream
				.read_exact(&mut tail)
				.await
				.map_err(|_| "SOCKS5 reply truncated")?;
		}
		0x04 => {
			let mut tail = [0u8; 18];
			stream
				.read_exact(&mut tail)
				.await
				.map_err(|_| "SOCKS5 reply truncated")?;
		}
		0x03 => {
			let mut len = [0u8; 1];
			stream
				.read_exact(&mut len)
				.await
				.map_err(|_| "SOCKS5 reply truncated")?;
			let mut tail = vec![0u8; usize::from(len[0]) + 2];
			stream
				.read_exact(&mut tail)
				.await
				.map_err(|_| "SOCKS5 reply truncated")?;
		}
		_ => return Err("Unsupported SOCKS5 address type"),
	}
	Ok(())
}

async fn connect_http_proxy(
	proxy_host: &str,
	proxy_port: u16,
	target_host: &str,
	target_port: u16,
	creds: Option<&BypassCredentials>,
) -> Result<TcpStream, &'static str> {
	let mut stream = tokio::time::timeout(
		CONNECT_TIMEOUT,
		TcpStream::connect((proxy_host, proxy_port)),
	)
	.await
	.map_err(|_| "HTTP proxy connection timed out")?
	.map_err(|_| "HTTP proxy connection failed")?;
	let _ = stream.set_nodelay(true);

	let target = if target_host.contains(':') {
		format!("[{target_host}]:{target_port}")
	} else {
		format!("{target_host}:{target_port}")
	};
	let mut req = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
	if let Some(creds) = creds {
		let raw = format!("{}:{}", creds.username.as_str(), creds.password.as_str());
		let encoded = base64_encode(raw.as_bytes());
		req.push_str(&format!("Proxy-Authorization: Basic {encoded}\r\n"));
	}
	req.push_str("\r\n");
	stream
		.write_all(req.as_bytes())
		.await
		.map_err(|_| "HTTP proxy CONNECT write failed")?;

	let mut buf = Vec::with_capacity(512);
	let mut tmp = [0u8; 512];
	loop {
		if buf.len() >= MAX_CONNECT_HEADER_BYTES {
			return Err("HTTP proxy response too large");
		}
		let n = tokio::time::timeout(CONNECT_TIMEOUT, stream.read(&mut tmp))
			.await
			.map_err(|_| "HTTP proxy response timed out")?
			.map_err(|_| "HTTP proxy read failed")?;
		if n == 0 {
			return Err("HTTP proxy closed during CONNECT");
		}
		buf.extend_from_slice(&tmp[..n]);
		if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
			let head = std::str::from_utf8(&buf[..pos]).map_err(|_| "Invalid proxy response")?;
			let status_line = head.lines().next().unwrap_or("");
			if !status_line.contains(" 200 ") {
				return Err("HTTP proxy CONNECT rejected");
			}
			break;
		}
	}
	Ok(stream)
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

async fn resolve_host_addrs(
	host: &str,
	use_doh: bool,
	doh_url: &str,
	doh_client: Option<&wreq::Client>,
	dns_cache: &Mutex<BTreeMap<String, CachedDns>>,
) -> Result<Vec<IpAddr>, &'static str> {
	if let Ok(ip) = host.parse::<IpAddr>() {
		return Ok(vec![ip]);
	}
	let key = host.to_ascii_lowercase();
	if use_doh {
		let now = Instant::now();
		if let Ok(cache) = dns_cache.lock()
			&& let Some(entry) = cache.get(&key)
			&& entry.expires_at > now
		{
			return Ok(entry.addrs.clone());
		}
		if let Some(client) = doh_client
			&& let Ok((addrs, ttl)) = query_doh(client, doh_url, &key).await
			&& !addrs.is_empty()
		{
			if let Ok(mut cache) = dns_cache.lock() {
				if cache.len() >= MAX_DNS_CACHE_ENTRIES {
					let now = Instant::now();
					cache.retain(|_, v| v.expires_at > now);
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
						expires_at: Instant::now() + Duration::from_secs(u64::from(ttl)),
					},
				);
			}
			return Ok(addrs);
		}
	}
	let addrs: Vec<IpAddr> = tokio::net::lookup_host((host, 443))
		.await
		.map_err(|_| "DNS lookup failed")?
		.map(|addr| addr.ip())
		.collect();
	if addrs.is_empty() {
		return Err("DNS returned no addresses");
	}
	Ok(addrs)
}

async fn query_doh(
	client: &wreq::Client,
	doh_url: &str,
	host: &str,
) -> Result<(Vec<IpAddr>, u32), &'static str> {
	let query = encode_dns_query(host, 1, 0x4242)?;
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
	let bytes = response.bytes().await.map_err(|_| "DoH body failed")?;
	if bytes.len() > MAX_DNS_RESPONSE_BYTES {
		return Err("DoH response too large");
	}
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
					min_ttl = min_ttl.min(ttl.clamp(30, 300));
				}
				(28, 16) => {
					let mut octets = [0u8; 16];
					octets.copy_from_slice(&packet[pos..pos + 16]);
					addrs.push(IpAddr::V6(Ipv6Addr::from(octets)));
					min_ttl = min_ttl.min(ttl.clamp(30, 300));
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
	}

	#[test]
	fn ignores_non_handshake_or_non_client_hello_records() {
		assert!(
			split_tls_client_hello(&[0x17, 0x03, 0x03, 0x00, 0x05, 1, 2, 3, 4, 5], 2).is_none()
		);
		assert!(
			split_tls_client_hello(&[0x16, 0x03, 0x03, 0x00, 0x05, 0x02, 1, 2, 3, 4], 2).is_none()
		);
	}

	#[test]
	fn encodes_and_decodes_dns_packet_safely() {
		let query = encode_dns_query("discord.com", 1, 0x1234).unwrap();
		assert_eq!(&query[0..2], &[0x12, 0x34]);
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
	}
}
