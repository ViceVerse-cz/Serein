//! Bounded localhost JSON-RPC forwarding for the KingMaps account coordinator.
//! Discovery files stay in each worker's private data directory and are never logged.
use crate::server::RuntimeDiscovery;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::time::Duration;

const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug)]
pub struct AccountEndpoint {
	address: SocketAddr,
	token: String,
}

impl AccountEndpoint {
	pub fn from_discovery(path: &Path) -> Result<Self, String> {
		let file =
			std::fs::File::open(path).map_err(|_| "account worker is not available".to_owned())?;
		let discovery: RuntimeDiscovery =
			serde_json::from_reader(std::io::Read::take(file, 16 * 1024))
				.map_err(|_| "account worker discovery is invalid".to_owned())?;
		if discovery.host != Ipv4Addr::LOCALHOST.to_string() || discovery.token.len() != 64 {
			return Err("account worker discovery is not localhost".into());
		}
		Ok(Self {
			address: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), discovery.port),
			token: discovery.token,
		})
	}

	/// Forwards one complete request and returns only its parsed JSON value. Calls are deliberately
	/// bounded in time and bytes; a failed worker is reported, never replaced with the active account.
	pub fn call(&self, request: &Value) -> Result<Value, String> {
		let body = serde_json::to_vec(request).map_err(|e| e.to_string())?;
		if body.len() > 1024 * 1024 {
			return Err("account request is too large".into());
		}
		let mut stream = TcpStream::connect_timeout(&self.address, IO_TIMEOUT)
			.map_err(|_| "account worker did not accept the request".to_owned())?;
		stream
			.set_read_timeout(Some(IO_TIMEOUT))
			.map_err(|e| e.to_string())?;
		stream
			.set_write_timeout(Some(IO_TIMEOUT))
			.map_err(|e| e.to_string())?;
		let head = format!(
			"POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
			self.token,
			body.len()
		);
		stream
			.write_all(head.as_bytes())
			.map_err(|e| e.to_string())?;
		stream.write_all(&body).map_err(|e| e.to_string())?;
		let mut bytes = Vec::new();
		std::io::Read::take(stream, (MAX_RESPONSE_BYTES + 1) as u64)
			.read_to_end(&mut bytes)
			.map_err(|_| "account worker response was interrupted or too large".to_owned())?;
		if bytes.len() > MAX_RESPONSE_BYTES {
			return Err("account worker response is too large".into());
		}
		let split = bytes
			.windows(4)
			.position(|window| window == b"\r\n\r\n")
			.ok_or_else(|| "account worker returned an invalid response".to_owned())?;
		let header = std::str::from_utf8(&bytes[..split]).map_err(|e| e.to_string())?;
		if !header.starts_with("HTTP/1.1 200 ") {
			return Err("account worker rejected the request".into());
		}
		serde_json::from_slice(&bytes[split + 4..]).map_err(|e| e.to_string())
	}
}
