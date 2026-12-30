//! HTTPS requests to the host names a `network` plugin declares in `network_hosts`. Preview.
//!
//! A request returns at once. Its [`FetchResult`] arrives later by running the same action
//! again with the same input plus `fetch_result`; that run may not start more requests. A result
//! is discarded when the plugin, account, conversation or draft changes first, when access
//! changes and the input held app data or a chosen message, when the
//! chosen message is deleted (an edit does not discard it), when the settings page that asked
//! is left, when the same action runs again, when too many answers are already waiting, when
//! the input and storage leave no room for an answer, or when the plugin host restarts while
//! the answer is prepared. The site may still have received the request.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Most host names one manifest may declare.
pub const MAX_NETWORK_HOSTS: usize = 8;
/// Most requests one output may start.
pub const MAX_FETCHES: usize = 4;
/// Most request headers a plugin may set; `Cookie`, `Host` and framing headers are refused.
pub const MAX_FETCH_HEADERS: usize = 16;
/// Largest response body handed back; larger responses fail with [`FetchError::TooLarge`].
pub const MAX_FETCH_RESPONSE_BYTES: usize = 192 * 1024;
/// Largest request body a plugin may send.
pub const MAX_FETCH_BODY_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum FetchMethod {
	Get,
	Post,
}

/// One HTTPS request to a host the manifest lists. The host adds no cookies or Discord
/// credentials; `headers` may carry the plugin's own API key.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchRequest {
	/// Chosen by the plugin, at most 64 bytes, and echoed in the matching [`FetchResult`].
	pub request_id: String,
	pub method: FetchMethod,
	pub url: String,
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub headers: BTreeMap<String, String>,
	/// Not allowed with `GET`.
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

impl FetchRequest {
	/// A `GET` request with no headers.
	pub fn get(request_id: impl Into<String>, url: impl Into<String>) -> Self {
		Self {
			request_id: request_id.into(),
			method: FetchMethod::Get,
			url: url.into(),
			headers: BTreeMap::new(),
			body: None,
		}
	}

	/// A `POST` request with a JSON body.
	pub fn post_json(
		request_id: impl Into<String>,
		url: impl Into<String>,
		body: impl Into<String>,
	) -> Self {
		Self {
			request_id: request_id.into(),
			method: FetchMethod::Post,
			url: url.into(),
			headers: BTreeMap::from([("Content-Type".into(), "application/json".into())]),
			body: Some(body.into()),
		}
	}

	/// Sets a header, such as an API key, replacing one of the same name in any case; it is
	/// sent only to the host the URL names.
	pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
		let name = name.into();
		self.headers
			.retain(|existing, _| !existing.eq_ignore_ascii_case(&name));
		self.headers.insert(name, value.into());
		self
	}
}

/// Why a request produced no HTTP response.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FetchError {
	Unavailable,
	TimedOut,
	TooLarge,
	NotText,
	/// A redirect or address left the declared hosts or the public internet.
	Blocked,
	/// Too many requests were already running or waiting for delivery: 8 in all, or 4 of
	/// this plugin's.
	Cancelled,
}

/// The outcome of one [`FetchRequest`]: an HTTP status with its body, or an error.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchResult {
	pub request_id: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub status: Option<u16>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub content_type: Option<String>,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub body: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub error: Option<FetchError>,
}

impl FetchResult {
	/// Decode a successful (2xx) JSON body. Failures and other statuses are `None`.
	pub fn json<T: serde::de::DeserializeOwned>(&self) -> Option<T> {
		self.status
			.filter(|status| (200..300).contains(status))
			.and_then(|_| serde_json::from_str(&self.body).ok())
	}
}

/// A manifest with the exact HTTPS host names a `network` plugin may reach, preserving the
/// wrapped manifest and its unknown-field check. No other host is reachable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NetworkManifest<M = crate::Manifest> {
	#[serde(flatten)]
	pub manifest: M,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub network_hosts: Vec<String>,
}

impl<'de, M: serde::de::DeserializeOwned> Deserialize<'de> for NetworkManifest<M> {
	fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		use serde::de::Error;
		// Flattening would hide unknown fields from the wrapped manifest, so split them here.
		let mut fields = deserializer.deserialize_map(UniqueFields)?;
		let network_hosts = fields
			.remove("network_hosts")
			.map(serde_json::from_value)
			.transpose()
			.map_err(D::Error::custom)?
			.unwrap_or_default();
		let manifest =
			serde_json::from_value(serde_json::Value::Object(fields)).map_err(D::Error::custom)?;
		Ok(Self {
			manifest,
			network_hosts,
		})
	}
}

/// Any action's input that may carry a web response; `T` is the input type the action
/// already decodes, such as `Invocation` or `MessageActionInvocation`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkInvocation<T = crate::Invocation> {
	#[serde(flatten)]
	pub invocation: T,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub fetch_result: Option<FetchResult>,
}

/// Output that starts web requests, preserving the wrapped output. Requires `network`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkOutput<O = crate::Output> {
	#[serde(flatten)]
	pub output: O,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub fetches: Vec<FetchRequest>,
}

/// Reads a JSON object and refuses a repeated field, as the desktop app's manifest parser does.
struct UniqueFields;

impl<'de> serde::de::Visitor<'de> for UniqueFields {
	type Value = serde_json::Map<String, serde_json::Value>;

	fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
		formatter.write_str("a manifest object")
	}

	fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
		use serde::de::Error;
		let mut fields = serde_json::Map::new();
		while let Some((key, value)) = map.next_entry::<String, serde_json::Value>()? {
			if fields.contains_key(&key) {
				return Err(A::Error::custom(format!("duplicate field `{key}`")));
			}
			fields.insert(key, value);
		}
		Ok(fields)
	}
}
