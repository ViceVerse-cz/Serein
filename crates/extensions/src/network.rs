//! Plugin HTTPS requests limited to the host names a manifest declares.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{Error, MAX_IO_BYTES};

/// Most host names one manifest may declare in `network_hosts`.
pub const MAX_NETWORK_HOSTS: usize = 8;
/// Most requests one output may start.
pub const MAX_FETCHES: usize = 4;
/// Most request headers a plugin may set.
pub const MAX_FETCH_HEADERS: usize = 16;
/// Largest response body handed back to a plugin; it must also fit one invocation.
pub const MAX_FETCH_RESPONSE_BYTES: usize = 192 * 1024;
/// Largest request body a plugin may send.
pub const MAX_FETCH_BODY_BYTES: usize = 64 * 1024;
const MAX_URL_BYTES: usize = 4096;
const MAX_HEADER_VALUE_BYTES: usize = 4096;
const _: () = assert!(MAX_FETCH_RESPONSE_BYTES < MAX_IO_BYTES);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum FetchMethod {
	Get,
	Post,
}

/// One HTTPS request to a host the manifest lists. The host adds no cookies or Discord
/// credentials; `headers` may carry the plugin's own API key.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FetchRequest {
	/// Chosen by the plugin and echoed in the matching [`FetchResult`].
	pub request_id: String,
	pub method: FetchMethod,
	pub url: String,
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub headers: BTreeMap<String, String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub body: Option<String>,
}

/// Leaves out the URL, header values and body, which may carry an API key or the user's text.
impl std::fmt::Debug for FetchRequest {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("FetchRequest")
			.field("request_id", &self.request_id)
			.field("method", &self.method)
			.field("headers", &self.headers.keys())
			.finish_non_exhaustive()
	}
}

/// Why a request produced no HTTP response.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FetchError {
	/// The host could not be resolved, reached or completed the exchange.
	Unavailable,
	TimedOut,
	/// The response, or the response beside the plugin's input and stored data, was larger
	/// than an invocation allows.
	TooLarge,
	/// The response was compressed or not UTF-8 text.
	NotText,
	/// A redirect or address left the declared hosts or the public internet, a redirect was
	/// invalid or would carry a body to another host, or there were more than four redirects.
	Blocked,
	/// Too many requests were already running.
	Cancelled,
}

/// The outcome of one [`FetchRequest`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FetchResult {
	pub request_id: String,
	/// The HTTP status; absent when `error` is set.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub status: Option<u16>,
	/// The response's `Content-Type`, when it sent one.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub content_type: Option<String>,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub body: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub error: Option<FetchError>,
}

/// Discord's domains a plugin may not declare: it never calls Discord, even without the user's
/// login. The SDK docs repeat this list.
const DISCORD_DOMAINS: [&str; 14] = [
	"dis.gd",
	"discord-activities.com",
	"discord.co",
	"discord.com",
	"discord.dev",
	"discord.gg",
	"discord.gift",
	"discord.media",
	"discord.new",
	"discordapp.com",
	"discordapp.net",
	"discordcdn.com",
	"discordsays.com",
	"discordstatus.com",
];

/// Whether `host` is a lowercase DNS name with at least two labels, not an address and not
/// one of `DISCORD_DOMAINS`.
pub fn valid_network_host(host: &str) -> bool {
	!DISCORD_DOMAINS.iter().any(|domain| {
		host.strip_suffix(domain)
			.is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
	}) && host.len() <= 253
		&& host.contains('.')
		// URL parsing also reads hex and octal IPv4 forms as addresses.
		&& matches!(url::Host::parse(host), Ok(url::Host::Domain(_)))
		&& host.split('.').all(|label| {
			!label.is_empty()
				&& label.len() <= 63
				&& !label.starts_with('-')
				&& !label.ends_with('-')
				&& label
					.bytes()
					.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
		})
		&& host
			.rsplit('.')
			.next()
			.is_some_and(|tld| !tld.bytes().all(|b| b.is_ascii_digit()))
}

/// The host name of a credential-free `https` URL on the default port, if it is one.
pub fn https_host(url: &str) -> Option<String> {
	if url.len() > MAX_URL_BYTES
		|| url
			.chars()
			.any(|c| c.is_control() || c.is_whitespace() || c == '\\')
	{
		return None;
	}
	// Any user part, even an empty one, makes the visible host misleading.
	let authority = url.split_once("://")?.1.split(['/', '?', '#']).next()?;
	if authority.contains('@') {
		return None;
	}
	let parsed = url::Url::parse(url).ok()?;
	if parsed.scheme() != "https"
		|| !parsed.username().is_empty()
		|| parsed.password().is_some()
		|| parsed.port().is_some()
		|| parsed.fragment().is_some()
	{
		return None;
	}
	match parsed.host()? {
		url::Host::Domain(host) => Some(host.to_owned()),
		_ => None,
	}
}

/// Headers the host owns: connection framing, cookies and anything naming another origin.
fn reserved_header(name: &str) -> bool {
	let name = name.to_ascii_lowercase();
	matches!(
		name.as_str(),
		"host"
			| "cookie"
			| "connection"
			| "content-length"
			| "transfer-encoding"
			| "te"
			| "trailer"
			| "upgrade"
			| "keep-alive"
			| "accept-encoding"
			| "origin"
			| "referer"
			| "expect"
			| "via"
	) || name.starts_with("sec-")
		|| name.starts_with("proxy-")
}

/// Whether `name` is a plain header name of at most 64 characters.
fn valid_header_name(name: &str) -> bool {
	!name.is_empty()
		&& name.len() <= 64
		&& name
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// Checks the manifest's `network_hosts` against the `network` capability.
pub(crate) fn validate_hosts(hosts: &[String], granted: bool) -> Result<(), Error> {
	if granted == hosts.is_empty() {
		return Err(Error::Capability);
	}
	if hosts.len() > MAX_NETWORK_HOSTS {
		return Err(Error::Limit);
	}
	let mut seen = std::collections::BTreeSet::new();
	if hosts
		.iter()
		.any(|host| !valid_network_host(host) || !seen.insert(host))
	{
		return Err(Error::Invalid);
	}
	Ok(())
}

impl FetchRequest {
	/// Checks the request against the plugin's declared `hosts` and the size and header limits.
	pub fn validate(&self, hosts: &[String]) -> Result<(), Error> {
		crate::app::label(&self.request_id, 64)?;
		if self.request_id.trim().is_empty() {
			return Err(Error::Invalid);
		}
		// The limit holds for the URL as sent, after percent-encoding.
		let sent = url::Url::parse(&self.url).map_or(self.url.len(), |url| url.as_str().len());
		if self.url.len().max(sent) > MAX_URL_BYTES {
			return Err(Error::Limit);
		}
		let host = https_host(&self.url).ok_or(Error::Invalid)?;
		if !hosts.contains(&host) {
			return Err(Error::Capability);
		}
		if self.headers.len() > MAX_FETCH_HEADERS {
			return Err(Error::Limit);
		}
		let mut seen = std::collections::BTreeSet::new();
		for (name, value) in &self.headers {
			if name.len() > 64 || value.len() > MAX_HEADER_VALUE_BYTES {
				return Err(Error::Limit);
			}
			if !valid_header_name(name)
				|| reserved_header(name)
				|| !seen.insert(name.to_ascii_lowercase())
				|| !value.bytes().all(|b| (0x20..0x7f).contains(&b))
				|| value.trim() != value
			{
				return Err(Error::Invalid);
			}
		}
		match &self.body {
			Some(body) if body.len() > MAX_FETCH_BODY_BYTES => Err(Error::Limit),
			Some(_) if self.method == FetchMethod::Get => Err(Error::Invalid),
			_ => Ok(()),
		}
	}
}

impl FetchResult {
	/// Checks that the result carries either a status or an error, within the size limits.
	pub fn validate(&self) -> Result<(), Error> {
		crate::app::label(&self.request_id, 64)?;
		if self.request_id.trim().is_empty() {
			return Err(Error::Invalid);
		}
		if self.status.is_some() == self.error.is_some()
			|| self
				.status
				.is_some_and(|status| !(100..=599).contains(&status))
			|| self.error.is_some() && (!self.body.is_empty() || self.content_type.is_some())
			|| self
				.content_type
				.as_ref()
				.is_some_and(|kind| kind.chars().any(char::is_control))
		{
			return Err(Error::Invalid);
		}
		if self.body.len() > MAX_FETCH_RESPONSE_BYTES
			|| self
				.content_type
				.as_ref()
				.is_some_and(|kind| kind.len() > 256)
		{
			return Err(Error::Limit);
		}
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn request(url: &str) -> FetchRequest {
		FetchRequest {
			request_id: "r1".into(),
			method: FetchMethod::Get,
			url: url.into(),
			headers: BTreeMap::new(),
			body: None,
		}
	}

	/// Only HTTPS URLs on the default port naming exactly a declared host are accepted.
	#[test]
	fn requests_reach_only_declared_https_hosts() {
		let hosts = vec!["api.example.com".to_owned()];
		assert!(
			request("https://api.example.com/v1?q=a")
				.validate(&hosts)
				.is_ok()
		);
		assert!(
			request("https://api.example.com:443/v1")
				.validate(&hosts)
				.is_ok()
		);
		for (url, error) in [
			("https://other.example.com/", Error::Capability),
			("https://api.example.com.evil.test/", Error::Capability),
			("http://api.example.com/", Error::Invalid),
			("https://api.example.com:8443/", Error::Invalid),
			("https://user@api.example.com/", Error::Invalid),
			("https://@api.example.com/", Error::Invalid),
			(
				"https://api.example.com\\@other.example.com/",
				Error::Invalid,
			),
			("https://93.184.215.14/", Error::Invalid),
			("https://api.example.com/#frag", Error::Invalid),
			("https://api.example.com/ x", Error::Invalid),
		] {
			let got = request(url).validate(&hosts).unwrap_err();
			assert_eq!(
				std::mem::discriminant(&got),
				std::mem::discriminant(&error),
				"{url}"
			);
		}
	}

	/// A plugin may send its own key but not cookies, host-owned headers or a GET body.
	#[test]
	fn requests_cannot_set_host_owned_headers_or_a_get_body() {
		let hosts = vec!["api.example.com".to_owned()];
		let mut keyed = request("https://api.example.com/");
		keyed
			.headers
			.insert("Authorization".into(), "Bearer key".into());
		assert!(keyed.validate(&hosts).is_ok());
		for name in [
			"Cookie",
			"Host",
			"sec-fetch-mode",
			"Proxy-Authorization",
			"Bad Name",
		] {
			let mut bad = request("https://api.example.com/");
			bad.headers.insert(name.into(), "x".into());
			assert!(bad.validate(&hosts).is_err(), "{name}");
		}
		let mut repeated = keyed.clone();
		repeated
			.headers
			.insert("authorization".into(), "Bearer other".into());
		assert!(repeated.validate(&hosts).is_err());
		keyed.headers.insert("X-Note".into(), "caf\u{e9}".into());
		assert!(keyed.validate(&hosts).is_err());
		let mut body = request("https://api.example.com/");
		body.body = Some("{}".into());
		assert!(body.validate(&hosts).is_err());
		body.method = FetchMethod::Post;
		assert!(body.validate(&hosts).is_ok());
		body.body = Some("x".repeat(MAX_FETCH_BODY_BYTES + 1));
		assert!(matches!(body.validate(&hosts), Err(Error::Limit)));
	}

	/// Declared hosts must be exact lowercase DNS names, never addresses or wildcards.
	#[test]
	fn declared_hosts_are_exact_dns_names() {
		assert!(validate_hosts(&["api.example.com".into()], true).is_ok());
		assert!(validate_hosts(&["api.example.com".into()], false).is_err());
		assert!(validate_hosts(&[], true).is_err());
		for host in [
			"localhost",
			"API.example.com",
			"127.0.0.1",
			"a..com",
			"a.123",
			"*.example.com",
			"discord.com",
			"canary.discord.com",
			"cdn.discordapp.com",
			"dis.gd",
			"0x7f.0x0.0x0.0x1",
		] {
			assert!(validate_hosts(&[host.into()], true).is_err(), "{host}");
		}
		assert!(validate_hosts(&["notdiscord.com".into()], true).is_ok());
		let repeated = ["api.example.com".to_owned(), "api.example.com".to_owned()];
		assert!(matches!(
			validate_hosts(&repeated, true),
			Err(Error::Invalid)
		));
		let many: Vec<_> = (0..=MAX_NETWORK_HOSTS)
			.map(|index| format!("h{index}.example.com"))
			.collect();
		assert!(matches!(validate_hosts(&many, true), Err(Error::Limit)));
	}

	/// A result carries exactly one of a valid status or an error, within the body limit.
	#[test]
	fn results_carry_either_a_status_or_an_error() {
		let ok = FetchResult {
			request_id: "r1".into(),
			status: Some(200),
			content_type: Some("application/json".into()),
			body: "{}".into(),
			error: None,
		};
		assert!(ok.validate().is_ok());
		for bad in [
			FetchResult {
				error: Some(FetchError::Blocked),
				..ok.clone()
			},
			FetchResult {
				status: None,
				..ok.clone()
			},
			FetchResult {
				status: Some(42),
				..ok.clone()
			},
			FetchResult {
				body: "x".repeat(MAX_FETCH_RESPONSE_BYTES + 1),
				..ok.clone()
			},
		] {
			assert!(bad.validate().is_err(), "{bad:?}");
		}
	}
}
