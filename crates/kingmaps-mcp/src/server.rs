//! Localhost-only (`127.0.0.1`) MCP Streamable HTTP + legacy SSE HTTP/1.1 server
//! with constant-time Bearer token auth and zero extra HTTP framework dependencies.
use crate::bridge::McpBridge;
use crate::protocol::handle_jsonrpc;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, broadcast, mpsc, oneshot};

pub const DEFAULT_MCP_PORT: u16 = 3847;
const MAX_HTTP_HEADER_BYTES: usize = 32 * 1024;
const MAX_HTTP_BODY_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RuntimeDiscovery {
	pub url: String,
	pub sse_url: String,
	pub host: String,
	pub port: u16,
	pub token: String,
	pub pid: u32,
}

#[derive(Clone, Debug)]
pub struct McpServerInfo {
	pub addr: SocketAddr,
	pub token: String,
	pub discovery_path: Option<PathBuf>,
}

impl McpServerInfo {
	pub fn mcp_url(&self) -> String {
		format!("http://{}/mcp", self.addr)
	}

	pub fn sse_url(&self) -> String {
		format!("http://{}/sse", self.addr)
	}

	pub fn masked_token(&self) -> String {
		if self.token.len() <= 10 {
			return "********".to_owned();
		}
		format!(
			"{}…{}",
			&self.token[..6],
			&self.token[self.token.len() - 4..]
		)
	}

	/// Generates a ready-to-paste MCP client configuration snippet (HTTP + stdio bridge options).
	pub fn mcp_config_json(&self, bridge_binary_hint: &str) -> String {
		serde_json::to_string_pretty(&serde_json::json!({
			"mcpServers": {
				"serein-kingmaps": {
					"command": bridge_binary_hint,
					"env": {
						"SEREIN_MCP_URL": self.mcp_url(),
						"SEREIN_MCP_TOKEN": self.token
					}
				},
				"serein-kingmaps-http": {
					"url": self.mcp_url(),
					"headers": {
						"Authorization": format!("Bearer {}", self.token)
					}
				}
			}
		}))
		.unwrap_or_default()
	}
}

struct ServerState {
	bridge: Arc<McpBridge>,
	token: String,
	sse_sessions: Mutex<HashMap<String, mpsc::UnboundedSender<String>>>,
	global_events: broadcast::Sender<String>,
}

pub struct RunningMcpServer {
	pub info: McpServerInfo,
	shutdown_tx: Option<oneshot::Sender<()>>,
}

impl RunningMcpServer {
	pub fn shutdown(&mut self) {
		if let Some(tx) = self.shutdown_tx.take() {
			let _ = tx.send(());
		}
		if let Some(path) = &self.info.discovery_path {
			let _ = std::fs::remove_file(path);
		}
	}
}

impl Drop for RunningMcpServer {
	fn drop(&mut self) {
		self.shutdown();
	}
}

pub fn generate_token() -> String {
	let mut bytes = [0u8; 32];
	let _ = getrandom::fill(&mut bytes);
	let mut hex = String::with_capacity(64);
	for b in bytes {
		use std::fmt::Write as _;
		let _ = write!(&mut hex, "{b:02x}");
	}
	hex
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
	if a.len() != b.len() {
		return false;
	}
	let mut diff = 0u8;
	for (x, y) in a.iter().zip(b.iter()) {
		diff |= x ^ y;
	}
	diff == 0
}

pub async fn start_server(
	bridge: Arc<McpBridge>,
	preferred_port: u16,
	token: String,
	discovery_path: Option<PathBuf>,
) -> std::io::Result<RunningMcpServer> {
	let primary = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), preferred_port);
	let listener = match TcpListener::bind(primary).await {
		Ok(l) => l,
		Err(_) if preferred_port != 0 => {
			TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).await?
		}
		Err(e) => return Err(e),
	};
	let addr = listener.local_addr()?;

	if let Some(path) = &discovery_path {
		write_discovery_file(path, addr, &token);
	}

	let (global_events, _) = broadcast::channel(64);
	let state = Arc::new(ServerState {
		bridge,
		token: token.clone(),
		sse_sessions: Mutex::new(HashMap::new()),
		global_events,
	});

	let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

	tokio::spawn(async move {
		loop {
			tokio::select! {
				_ = &mut shutdown_rx => break,
				accepted = listener.accept() => {
					let Ok((stream, _peer)) = accepted else { continue };
					let state = Arc::clone(&state);
					tokio::spawn(async move {
						let _ = handle_connection(stream, state).await;
					});
				}
			}
		}
	});

	Ok(RunningMcpServer {
		info: McpServerInfo {
			addr,
			token,
			discovery_path,
		},
		shutdown_tx: Some(shutdown_tx),
	})
}

fn write_discovery_file(path: &Path, addr: SocketAddr, token: &str) {
	if let Some(parent) = path.parent() {
		let _ = std::fs::create_dir_all(parent);
	}
	let doc = RuntimeDiscovery {
		url: format!("http://{addr}/mcp"),
		sse_url: format!("http://{addr}/sse"),
		host: addr.ip().to_string(),
		port: addr.port(),
		token: token.to_owned(),
		pid: std::process::id(),
	};
	if let Ok(json) = serde_json::to_vec_pretty(&doc) {
		let _ = std::fs::write(path, json);
	}
}

struct ParsedHttpRequest {
	method: String,
	path: String,
	query: HashMap<String, String>,
	headers: HashMap<String, String>,
	body: Vec<u8>,
}

async fn read_http_request(stream: &mut TcpStream) -> std::io::Result<Option<ParsedHttpRequest>> {
	let mut buf = Vec::with_capacity(4096);
	let mut tmp = [0u8; 4096];

	let header_end = loop {
		if let Some(pos) = find_double_crlf(&buf) {
			break pos;
		}
		if buf.len() >= MAX_HTTP_HEADER_BYTES {
			return Err(std::io::Error::new(
				std::io::ErrorKind::InvalidData,
				"HTTP headers too large",
			));
		}
		let n = stream.read(&mut tmp).await?;
		if n == 0 {
			return Ok(None);
		}
		buf.extend_from_slice(&tmp[..n]);
	};

	let header_str = std::str::from_utf8(&buf[..header_end])
		.map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "Non-UTF8 headers"))?;
	let mut lines = header_str.split("\r\n");
	let request_line = lines.next().unwrap_or("");
	let mut parts = request_line.split_whitespace();
	let method = parts.next().unwrap_or("").to_owned();
	let raw_target = parts.next().unwrap_or("/");

	let (path, query) = split_target(raw_target);
	let mut headers = HashMap::new();
	for line in lines {
		if let Some((k, v)) = line.split_once(':') {
			headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
		}
	}

	let content_length = headers
		.get("content-length")
		.and_then(|v| v.parse::<usize>().ok())
		.unwrap_or(0);
	if content_length > MAX_HTTP_BODY_BYTES {
		return Err(std::io::Error::new(
			std::io::ErrorKind::InvalidData,
			"HTTP body too large",
		));
	}

	let mut body = buf[header_end + 4..].to_vec();
	while body.len() < content_length {
		let n = stream.read(&mut tmp).await?;
		if n == 0 {
			break;
		}
		let need = (content_length - body.len()).min(n);
		body.extend_from_slice(&tmp[..need]);
	}
	body.truncate(content_length);

	Ok(Some(ParsedHttpRequest {
		method,
		path,
		query,
		headers,
		body,
	}))
}

fn find_double_crlf(buf: &[u8]) -> Option<usize> {
	buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn split_target(target: &str) -> (String, HashMap<String, String>) {
	let mut query = HashMap::new();
	match target.split_once('?') {
		Some((p, q)) => {
			for pair in q.split('&') {
				if let Some((k, v)) = pair.split_once('=') {
					query.insert(k.to_owned(), v.to_owned());
				}
			}
			(p.to_owned(), query)
		}
		None => (target.to_owned(), query),
	}
}

fn is_authorized(req: &ParsedHttpRequest, expected_token: &str) -> bool {
	if let Some(auth) = req.headers.get("authorization")
		&& let Some(bearer) = auth
			.strip_prefix("Bearer ")
			.or_else(|| auth.strip_prefix("bearer "))
		&& constant_time_eq(bearer.trim().as_bytes(), expected_token.as_bytes())
	{
		return true;
	}
	if let Some(qtok) = req.query.get("token")
		&& constant_time_eq(qtok.as_bytes(), expected_token.as_bytes())
	{
		return true;
	}
	false
}

async fn write_json_response(
	stream: &mut TcpStream,
	status: &str,
	body: &[u8],
	extra_headers: &[(&str, &str)],
) -> std::io::Result<()> {
	let mut head = format!(
		"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
		body.len()
	);
	for (k, v) in extra_headers {
		head.push_str(k);
		head.push_str(": ");
		head.push_str(v);
		head.push_str("\r\n");
	}
	head.push_str("\r\n");
	stream.write_all(head.as_bytes()).await?;
	stream.write_all(body).await?;
	stream.flush().await
}

async fn write_empty_response(stream: &mut TcpStream, status: &str) -> std::io::Result<()> {
	let head = format!(
		"HTTP/1.1 {status}\r\nContent-Length: 0\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n"
	);
	stream.write_all(head.as_bytes()).await?;
	stream.flush().await
}

async fn handle_connection(mut stream: TcpStream, state: Arc<ServerState>) -> std::io::Result<()> {
	let req = match read_http_request(&mut stream).await {
		Ok(Some(r)) => r,
		Ok(None) => return Ok(()),
		Err(e) => {
			let body = serde_json::json!({ "error": e.to_string() }).to_string();
			let _ = write_json_response(&mut stream, "400 Bad Request", body.as_bytes(), &[]).await;
			return Ok(());
		}
	};

	if req.method == "GET" && req.path == "/health" {
		let snap = state.bridge.snapshot();
		let body = serde_json::json!({
			"status": "ok",
			"server": crate::protocol::SERVER_NAME,
			"version": crate::protocol::SERVER_VERSION,
			"gateway_connected": snap.gateway_connected,
			"guild_count": snap.guilds.len(),
			"channel_count": snap.channels.len()
		})
		.to_string();
		return write_json_response(&mut stream, "200 OK", body.as_bytes(), &[]).await;
	}

	if req.method == "OPTIONS" {
		return write_empty_response(&mut stream, "204 No Content").await;
	}

	if !is_authorized(&req, &state.token) {
		let body = br#"{"error":"Unauthorized: provide Authorization: Bearer <token>"}"#;
		return write_json_response(&mut stream, "401 Unauthorized", body, &[]).await;
	}

	match (req.method.as_str(), req.path.as_str()) {
		// Streamable HTTP MCP endpoint
		("POST", "/mcp") => {
			let text = String::from_utf8_lossy(&req.body);
			match handle_jsonrpc(&state.bridge, &text) {
				Some(resp) => {
					let payload = serde_json::to_vec(&resp).unwrap_or_default();
					write_json_response(
						&mut stream,
						"200 OK",
						&payload,
						&[("Mcp-Session-Id", "serein-local")],
					)
					.await
				}
				None => write_empty_response(&mut stream, "202 Accepted").await,
			}
		}
		// Streamable HTTP SSE stream
		("GET", "/mcp") => {
			let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\nMcp-Session-Id: serein-local\r\n\r\n: connected\n\n";
			stream.write_all(head.as_bytes()).await?;
			stream.flush().await?;
			let mut rx = state.global_events.subscribe();
			let mut keepalive = tokio::time::interval(std::time::Duration::from_secs(20));
			loop {
				tokio::select! {
					_ = keepalive.tick() => {
						if stream.write_all(b": ping\n\n").await.is_err() {
							break;
						}
					}
					msg = rx.recv() => {
						match msg {
							Ok(data) => {
								let frame = format!("event: message\ndata: {data}\n\n");
								if stream.write_all(frame.as_bytes()).await.is_err() {
									break;
								}
							}
							Err(_) => break,
						}
					}
				}
			}
			Ok(())
		}
		("DELETE", "/mcp") => write_empty_response(&mut stream, "204 No Content").await,
		// Legacy MCP SSE transport (`GET /sse` + `POST /messages?sessionId=...`)
		("GET", "/sse") => {
			let session_id = generate_token()[..16].to_owned();
			let (tx, mut rx) = mpsc::unbounded_channel::<String>();
			state
				.sse_sessions
				.lock()
				.await
				.insert(session_id.clone(), tx);

			let endpoint = format!("/messages?sessionId={session_id}&token={}", state.token);
			let head = format!(
				"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\n\r\nevent: endpoint\ndata: {endpoint}\n\n"
			);
			if stream.write_all(head.as_bytes()).await.is_ok() {
				let _ = stream.flush().await;
				let mut keepalive = tokio::time::interval(std::time::Duration::from_secs(20));
				loop {
					tokio::select! {
						_ = keepalive.tick() => {
							if stream.write_all(b": ping\n\n").await.is_err() {
								break;
							}
						}
						Some(payload) = rx.recv() => {
							let frame = format!("event: message\ndata: {payload}\n\n");
							if stream.write_all(frame.as_bytes()).await.is_err() {
								break;
							}
						}
						else => break,
					}
				}
			}
			state.sse_sessions.lock().await.remove(&session_id);
			Ok(())
		}
		("POST", "/messages") => {
			let text = String::from_utf8_lossy(&req.body);
			let response = handle_jsonrpc(&state.bridge, &text);
			if let Some(session_id) = req.query.get("sessionId")
				&& let Some(resp) = &response
				&& let Ok(serialized) = serde_json::to_string(resp)
				&& let Some(tx) = state.sse_sessions.lock().await.get(session_id)
			{
				let _ = tx.send(serialized);
			}
			match response {
				Some(resp) => {
					let payload = serde_json::to_vec(&resp).unwrap_or_default();
					write_json_response(&mut stream, "202 Accepted", &payload, &[]).await
				}
				None => write_empty_response(&mut stream, "202 Accepted").await,
			}
		}
		_ => {
			let body = br#"{"error":"Not Found"}"#;
			write_json_response(&mut stream, "404 Not Found", body, &[]).await
		}
	}
}
