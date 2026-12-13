//! Lightweight stdio-to-HTTP MCP bridge for connecting MCP clients (T3 Code, Claude, Gemini CLI)
//! directly to a running Serein desktop client (`127.0.0.1`).
use kingmaps_mcp::RuntimeDiscovery;
use std::io::{self, BufRead, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;

struct Target {
	host_port: String,
	path: String,
	token: String,
}

fn discovery_path() -> Option<PathBuf> {
	if let Ok(explicit) = std::env::var("SEREIN_MCP_DISCOVERY")
		&& !explicit.trim().is_empty()
	{
		return Some(PathBuf::from(explicit));
	}
	local_store::data_dir()
		.ok()
		.map(|dir| dir.join("mcp-runtime.json"))
}

fn resolve_target() -> Result<Target, String> {
	let env_url = std::env::var("SEREIN_MCP_URL")
		.ok()
		.filter(|s| !s.trim().is_empty());
	let env_token = std::env::var("SEREIN_MCP_TOKEN")
		.ok()
		.filter(|s| !s.trim().is_empty());

	let (url, token) = match (env_url, env_token) {
		(Some(u), Some(t)) => (u, t),
		(opt_u, opt_t) => {
			let path = discovery_path()
				.ok_or_else(|| "Could not determine Serein data directory".to_owned())?;
			let raw = std::fs::read(&path).map_err(|e| {
				format!(
					"Serein MCP runtime file not found at {} ({e}). Start Serein first or set SEREIN_MCP_URL and SEREIN_MCP_TOKEN.",
					path.display()
				)
			})?;
			let discovered: RuntimeDiscovery = serde_json::from_slice(&raw)
				.map_err(|e| format!("Invalid mcp-runtime.json at {}: {e}", path.display()))?;
			(
				opt_u.unwrap_or(discovered.url),
				opt_t.unwrap_or(discovered.token),
			)
		}
	};

	let stripped = url.strip_prefix("http://").ok_or_else(|| {
		format!("SEREIN_MCP_URL must be a local http://127.0.0.1 URL (got {url})")
	})?;
	let (host_port, path) = match stripped.split_once('/') {
		Some((hp, rest)) => (hp.to_owned(), format!("/{rest}")),
		None => (stripped.to_owned(), "/mcp".to_owned()),
	};

	if !host_port.starts_with("127.0.0.1:") && !host_port.starts_with("localhost:") {
		return Err(format!(
			"Refusing to bridge non-localhost MCP endpoint: {host_port}"
		));
	}

	Ok(Target {
		host_port,
		path,
		token,
	})
}

fn forward_jsonrpc(target: &Target, body: &str) -> Result<Option<String>, String> {
	let mut stream = TcpStream::connect(&target.host_port).map_err(|e| {
		format!(
			"Failed to connect to Serein MCP at {}: {e}",
			target.host_port
		)
	})?;
	let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
	let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

	let request = format!(
		"POST {} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
		target.path,
		target.host_port,
		target.token,
		body.len(),
		body
	);
	stream
		.write_all(request.as_bytes())
		.map_err(|e| format!("Write failed: {e}"))?;
	stream.flush().map_err(|e| format!("Flush failed: {e}"))?;

	let mut response = Vec::new();
	stream
		.read_to_end(&mut response)
		.map_err(|e| format!("Read failed: {e}"))?;

	let header_end = response
		.windows(4)
		.position(|w| w == b"\r\n\r\n")
		.ok_or_else(|| "Malformed HTTP response from Serein MCP".to_owned())?;
	let headers = std::str::from_utf8(&response[..header_end])
		.map_err(|_| "Non-UTF8 HTTP response headers".to_owned())?;
	let status_line = headers.lines().next().unwrap_or("");
	let body_bytes = &response[header_end + 4..];

	if status_line.contains(" 202 ") && body_bytes.is_empty() {
		return Ok(None);
	}
	if !status_line.contains(" 200 ") && !status_line.contains(" 202 ") {
		let detail = String::from_utf8_lossy(body_bytes);
		return Err(format!("Serein MCP HTTP error ({status_line}): {detail}"));
	}

	let text = String::from_utf8(body_bytes.to_vec())
		.map_err(|_| "Non-UTF8 JSON-RPC response body".to_owned())?;
	let trimmed = text.trim();
	if trimmed.is_empty() {
		Ok(None)
	} else {
		Ok(Some(trimmed.to_owned()))
	}
}

fn main() {
	let stdin = io::stdin();
	let mut stdout = io::stdout().lock();

	for line in stdin.lock().lines() {
		let Ok(line) = line else { break };
		let trimmed = line.trim();
		if trimmed.is_empty() {
			continue;
		}

		let target = match resolve_target() {
			Ok(t) => t,
			Err(err) => {
				if let Some(err_json) = make_error_response(trimmed, -32000, &err) {
					let _ = writeln!(stdout, "{err_json}");
					let _ = stdout.flush();
				}
				continue;
			}
		};

		match forward_jsonrpc(&target, trimmed) {
			Ok(Some(reply)) => {
				let _ = writeln!(stdout, "{reply}");
				let _ = stdout.flush();
			}
			Ok(None) => {}
			Err(err) => {
				if let Some(err_json) = make_error_response(trimmed, -32001, &err) {
					let _ = writeln!(stdout, "{err_json}");
					let _ = stdout.flush();
				}
			}
		}
	}
}

fn make_error_response(raw_request: &str, code: i64, message: &str) -> Option<String> {
	let parsed: serde_json::Value = serde_json::from_str(raw_request).ok()?;
	let id = parsed.get("id")?.clone();
	serde_json::to_string(&serde_json::json!({
		"jsonrpc": "2.0",
		"id": id,
		"error": {
			"code": code,
			"message": message
		}
	}))
	.ok()
}
