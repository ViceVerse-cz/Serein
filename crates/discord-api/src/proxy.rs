//! Explicit REST routing. Automatic reads environment proxies, not browser PAC scripts.
use serde::{Deserialize, Serialize};
use url::Url;
use wreq::{ClientBuilder, Proxy};

#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum ApiProxy {
	Direct,
	Automatic,
	Url {
		url: String,
	},
	// Host-only credentials: never part of the plugin wire format or ordinary storage.
	#[serde(skip)]
	Authenticated {
		url: String,
		username: std::sync::Arc<zeroize::Zeroizing<String>>,
		password: std::sync::Arc<zeroize::Zeroizing<String>>,
	},
}

// Internally tagged unit variants ignore extra fields in serde; empty structs enforce the schema.
impl<'de> Deserialize<'de> for ApiProxy {
	fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		#[derive(Deserialize)]
		#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
		enum Wire {
			Direct {},
			Automatic {},
			Url { url: String },
		}
		Ok(match Wire::deserialize(deserializer)? {
			Wire::Direct {} => Self::Direct,
			Wire::Automatic {} => Self::Automatic,
			Wire::Url { url } => Self::Url { url },
		})
	}
}

fn validate_url(value: &str) -> Result<(), &'static str> {
	if value.len() > 2048
		|| value.contains('@')
		|| value
			.bytes()
			.any(|b| b.is_ascii_whitespace() || b.is_ascii_control() || b == b'\\')
	{
		return Err("API proxy URL rejected");
	}
	// Check the raw suffix too: URL normalization could turn /a/.. into an allowed root.
	let (_, address) = value.split_once("://").ok_or("API proxy URL rejected")?;
	if let Some(suffix) = address.find(['/', '?', '#'])
		&& &address[suffix..] != "/"
	{
		return Err("Use an HTTP(S) proxy address without credentials, path, query or fragment");
	}
	let url = Url::parse(value).map_err(|_| "API proxy URL rejected")?;
	if !matches!(url.scheme(), "http" | "https")
		|| url.host_str().is_none()
		|| !url.username().is_empty()
		|| url.password().is_some()
		|| url.path() != "/"
		|| url.query().is_some()
		|| url.fragment().is_some()
	{
		return Err("Use an HTTP(S) proxy address without credentials, path, query or fragment");
	}
	Ok(())
}

fn validate_environment_proxy(value: &str) -> Result<(), &'static str> {
	if value.contains("://") {
		validate_url(value)
	} else {
		validate_url(&format!("http://{value}"))
	}
}

impl ApiProxy {
	pub fn validate(&self) -> Result<(), &'static str> {
		match self {
			Self::Direct => Ok(()),
			Self::Url { url } => validate_url(url),
			Self::Authenticated {
				url,
				username,
				password,
			} => {
				validate_url(url)?;
				if username.is_empty()
					|| username.len() > 256
					|| password.len() > 1024
					|| username.contains(':')
					|| username
						.chars()
						.chain(password.chars())
						.any(char::is_control)
				{
					return Err("Proxy credentials rejected");
				}
				Ok(())
			}
			Self::Automatic => {
				// Reject credentials even in an unused lowercase override; never echo environment values.
				for name in [
					"HTTP_PROXY",
					"http_proxy",
					"HTTPS_PROXY",
					"https_proxy",
					"ALL_PROXY",
					"all_proxy",
				] {
					match std::env::var(name) {
						Ok(value) if !value.is_empty() => validate_environment_proxy(&value)?,
						Err(std::env::VarError::NotUnicode(_)) => {
							return Err("API proxy environment setting rejected");
						}
						_ => {}
					}
				}
				Ok(())
			}
		}
	}

	/// Explicit proxies have no direct fallback. Automatic retains wreq's NO_PROXY handling.
	pub fn client_builder(&self, builder: ClientBuilder) -> Result<ClientBuilder, &'static str> {
		self.validate()?;
		Ok(match self {
			Self::Direct => builder.no_proxy(),
			Self::Automatic => builder,
			Self::Authenticated {
				url,
				username,
				password,
			} => builder.no_proxy().proxy(
				Proxy::all(url)
					.map_err(|_| "API proxy URL rejected")?
					.basic_auth(username.as_str(), password.as_str()),
			),
			Self::Url { url } => builder
				.no_proxy()
				.proxy(Proxy::all(url).map_err(|_| "API proxy URL rejected")?),
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn accepts_only_bounded_credential_free_http_proxy_addresses() {
		for url in [
			"http://127.0.0.1:8080",
			"https://proxy.example/",
			"http://[::1]:8080/",
		] {
			assert!(ApiProxy::Url { url: url.into() }.validate().is_ok());
		}
		for url in [
			"",
			"socks5://proxy.example",
			"http://user:secret@proxy.example",
			"http://@proxy.example",
			"http://proxy.example/path",
			"http://proxy.example/a/..",
			"http://proxy.example/./",
			"http://proxy.example?token=secret",
			"http://proxy.example#fragment",
			"http://proxy.example\\evil",
			"http://proxy.example\n",
		] {
			assert!(ApiProxy::Url { url: url.into() }.validate().is_err());
		}
		for url in [
			"192.168.1.1:3128",
			"http://192.168.1.1:3128",
			"https://proxy.example",
		] {
			assert!(validate_environment_proxy(url).is_ok());
		}
		for url in [
			"",
			"user:secret@192.168.1.1:3128",
			"192.168.1.1:3128/path",
			"192.168.1.1:3128?token=secret",
			"socks5://proxy.example:1080",
		] {
			assert!(validate_environment_proxy(url).is_err());
		}
		assert!(
			ApiProxy::Url {
				url: format!("http://{}/", "x".repeat(2048))
			}
			.validate()
			.is_err()
		);
		let route: ApiProxy =
			serde_json::from_str(r#"{"mode":"url","url":"http://proxy.example:8080"}"#).unwrap();
		assert!(route.validate().is_ok());
		for value in [
			r#"{"mode":"direct","password":"secret"}"#,
			r#"{"mode":"automatic","url":"http://proxy.example"}"#,
			r#"{"mode":"url","url":"http://proxy.example","password":"secret"}"#,
		] {
			assert!(serde_json::from_str::<ApiProxy>(value).is_err());
		}
		assert!(matches!(
			serde_json::from_str::<ApiProxy>(r#"{"mode":"direct"}"#).unwrap(),
			ApiProxy::Direct
		));
		assert!(matches!(
			serde_json::from_str::<ApiProxy>(r#"{"mode":"automatic"}"#).unwrap(),
			ApiProxy::Automatic
		));
	}
}
