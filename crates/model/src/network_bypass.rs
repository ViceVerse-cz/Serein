//! Device-local DPI bypass and proxy routing configuration.
use serde::{Deserialize, Serialize};

pub const DEFAULT_WARP_SOCKS_URL: &str = "socks5h://127.0.0.1:40000";
pub const DEFAULT_DOH_URL: &str = "https://1.1.1.1/dns-query";
pub const MAX_URL_LEN: usize = 2048;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkBypassMode {
	/// Probe Direct, then userspace DPI bypass profiles, then Cloudflare WARP SOCKS5 on startup.
	#[default]
	Auto,
	/// Direct OS routing (or an installed API proxy extension).
	Direct,
	/// Userspace TLS ClientHello fragmentation + optional DNS-over-HTTPS (no WinDivert).
	DpiBypass,
	/// Cloudflare WARP local SOCKS5 proxy mode (defaults to socks5h://127.0.0.1:40000).
	CloudflareWarp,
	/// Custom SOCKS5, SOCKS5h, HTTP, or HTTPS proxy.
	CustomProxy,
}

impl NetworkBypassMode {
	pub const ALL: [Self; 5] = [
		Self::Auto,
		Self::Direct,
		Self::DpiBypass,
		Self::CloudflareWarp,
		Self::CustomProxy,
	];
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkBypass {
	pub mode: NetworkBypassMode,
	/// Proxy endpoint for CloudflareWarp or CustomProxy. Empty in CloudflareWarp uses DEFAULT_WARP_SOCKS_URL.
	pub proxy_url: String,
	/// Fragment TLS ClientHello in userspace to bypass SNI-based DPI.
	pub dpi_split_sni: bool,
	/// Fragment size in bytes for TLS ClientHello splitting (1..=64).
	pub dpi_chunk_size: u8,
	/// Resolve blocked Discord domains via DNS-over-HTTPS instead of ISP DNS.
	pub doh_enabled: bool,
	/// Custom DoH endpoint (HTTPS). Empty uses Cloudflare 1.1.1.1.
	pub doh_url: String,
	/// Route Gateway, Voice WebSocket, CDN media, downloads, and login WebViews as well as REST API.
	pub route_all_discord: bool,
	/// In Auto mode, start `warp-cli mode proxy` + `warp-cli connect` if Direct and DPI bypasses fail.
	pub auto_start_warp: bool,
}

impl Default for NetworkBypass {
	fn default() -> Self {
		Self {
			mode: NetworkBypassMode::Auto,
			proxy_url: String::new(),
			dpi_split_sni: true,
			dpi_chunk_size: 2,
			doh_enabled: true,
			doh_url: String::new(),
			route_all_discord: true,
			auto_start_warp: true,
		}
	}
}

impl NetworkBypass {
	pub fn effective_proxy_url(&self) -> Option<&str> {
		match self.mode {
			NetworkBypassMode::Auto | NetworkBypassMode::Direct | NetworkBypassMode::DpiBypass => {
				None
			}
			NetworkBypassMode::CloudflareWarp => {
				let trimmed = self.proxy_url.trim();
				if trimmed.is_empty() {
					Some(DEFAULT_WARP_SOCKS_URL)
				} else {
					Some(trimmed)
				}
			}
			NetworkBypassMode::CustomProxy => {
				let trimmed = self.proxy_url.trim();
				(!trimmed.is_empty()).then_some(trimmed)
			}
		}
	}

	pub fn effective_doh_url(&self) -> &str {
		let trimmed = self.doh_url.trim();
		if trimmed.is_empty() {
			DEFAULT_DOH_URL
		} else {
			trimmed
		}
	}

	pub fn is_active(&self) -> bool {
		match self.mode {
			NetworkBypassMode::Auto | NetworkBypassMode::Direct => false,
			NetworkBypassMode::DpiBypass => self.dpi_split_sni || self.doh_enabled,
			NetworkBypassMode::CloudflareWarp => true,
			NetworkBypassMode::CustomProxy => !self.proxy_url.trim().is_empty(),
		}
	}

	pub fn validate(&self) -> Result<(), &'static str> {
		if !(1..=64).contains(&self.dpi_chunk_size) {
			return Err("DPI fragment size must be between 1 and 64 bytes");
		}
		let proxy = self.proxy_url.trim();
		if !proxy.is_empty() {
			validate_proxy_url(proxy)?;
		}
		if self.mode == NetworkBypassMode::CustomProxy && proxy.is_empty() {
			return Err("Enter a proxy URL (e.g. socks5h://127.0.0.1:1080)");
		}
		let doh = self.doh_url.trim();
		if !doh.is_empty() {
			validate_doh_url(doh)?;
		}
		Ok(())
	}

	pub fn is_valid(&self) -> bool {
		self.validate().is_ok()
	}
}

pub fn validate_proxy_url(value: &str) -> Result<(), &'static str> {
	if value.len() > MAX_URL_LEN
		|| value.contains('@')
		|| value
			.bytes()
			.any(|b| b.is_ascii_whitespace() || b.is_ascii_control() || b == b'\\')
	{
		return Err("Proxy URL rejected");
	}
	let (scheme, rest) = value.split_once("://").ok_or("Proxy URL needs a scheme")?;
	if !matches!(scheme, "socks5" | "socks5h" | "http" | "https") {
		return Err("Use socks5://, socks5h://, http://, or https://");
	}
	if let Some(suffix) = rest.find(['/', '?', '#'])
		&& &rest[suffix..] != "/"
	{
		return Err("Proxy URL cannot contain a path, query, or fragment");
	}
	let host_port = rest.trim_end_matches('/');
	if host_port.is_empty() {
		return Err("Proxy URL is missing a host");
	}
	Ok(())
}

fn validate_doh_url(value: &str) -> Result<(), &'static str> {
	if value.len() > MAX_URL_LEN
		|| value.contains('@')
		|| value
			.bytes()
			.any(|b| b.is_ascii_whitespace() || b.is_ascii_control() || b == b'\\')
	{
		return Err("DoH URL rejected");
	}
	if !value.starts_with("https://") || value.len() <= "https://".len() {
		return Err("DoH endpoint must use https://");
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn defaults_and_warp_preset_validate() {
		assert!(NetworkBypass::default().is_valid());
		let warp = NetworkBypass {
			mode: NetworkBypassMode::CloudflareWarp,
			..NetworkBypass::default()
		};
		assert!(warp.is_valid());
		assert_eq!(warp.effective_proxy_url(), Some(DEFAULT_WARP_SOCKS_URL));
	}

	#[test]
	fn rejects_credentials_and_unsupported_schemes() {
		for bad in [
			"ftp://127.0.0.1:1080",
			"socks5://user:pass@127.0.0.1:1080",
			"socks5://127.0.0.1:1080/path",
			"http://127.0.0.1:8080?x=1",
		] {
			assert!(validate_proxy_url(bad).is_err(), "{bad}");
		}
		for good in [
			"socks5://127.0.0.1:40000",
			"socks5h://127.0.0.1:40000",
			"http://127.0.0.1:8080",
			"https://proxy.example:443/",
		] {
			assert!(validate_proxy_url(good).is_ok(), "{good}");
		}
	}
}
