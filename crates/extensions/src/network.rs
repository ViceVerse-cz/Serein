//! Host-mediated, origin-scoped network reads for plugins that the user granted the
//! `network` capability. A plugin never opens a connection: it returns a fetch
//! request, the host performs one hardened HTTPS GET against an origin the
//! manifest declared and the user enabled, and re-invokes the plugin with the
//! bounded result. Requests carry no Discord credentials, cookies or tokens.

use crate::{Error, Manifest};
use serde::{Deserialize, Serialize};

/// Distinct website origins one plugin may declare.
pub const MAX_ORIGINS: usize = 8;
/// Largest response body delivered into one invocation, in UTF-8 bytes.
pub const MAX_FETCH_BYTES: usize = 48 * 1024;
/// Fetch requests one action may chain, each answered before the next starts.
pub const MAX_FETCH_ROUNDS: usize = 2;
/// Largest fetch URL accepted in an output.
pub const MAX_FETCH_URL_BYTES: usize = 2048;

/// Surfaces whose user-initiated actions may request fetches. Activation, event
/// handlers, draft hooks and ticks run without a click, so they never fetch.
pub(crate) fn surface_may_fetch(surface: crate::Surface) -> bool {
	matches!(
		surface,
		crate::Surface::Message
			| crate::Surface::Composer
			| crate::Surface::Panel
			| crate::Surface::User
			| crate::Surface::Channel
			| crate::Surface::Server
			| crate::Surface::Role
	)
}

/// A declared `https://host` origin a plugin may read from. Exactly the
/// scheme and a bare lowercase public DNS host: no path, query, fragment,
/// credentials, port, IPv6 address or trailing slash.
pub fn valid_origin(value: &str) -> bool {
	let Some(host) = value.strip_prefix("https://") else {
		return false;
	};
	!host.is_empty()
		&& host.len() <= 253
		&& host.contains('.')
		// The textual form is checked before parsing: `url::Url` normalizes a
		// trailing slash and the default port away, so `https://host/` and
		// `https://host:443` would otherwise pass as the bare origin.
		&& host
			.chars()
			.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.'))
		&& !host.starts_with('.') && !host.ends_with('.') && !host.starts_with('-')
		&& host.split('.').all(|label| {
			!label.is_empty() && !label.starts_with('-') && !label.ends_with('-')
		})
}

/// The `scheme://host` prefix of a URL, for origin comparisons.
fn url_origin(value: &str) -> Option<String> {
	url::Url::parse(value)
		.ok()
		.filter(|url| url.scheme() == "https")
		.and_then(|url| {
			url.host_str().map(|host| {
				let mut origin = String::from("https://");
				origin.push_str(host);
				origin
			})
		})
}

/// A plugin's request for one host-mediated HTTPS GET. The action is re-invoked
/// with the result in `fetches`; the plugin's other output fields stay unset
/// until its final round.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FetchRequest {
	pub url: String,
}

impl FetchRequest {
	/// Checks the request against a manifest that declared and was granted the
	/// `network` capability: a public HTTPS URL on one of its declared origins.
	pub fn validate(&self, manifest: &Manifest) -> Result<(), Error> {
		if !crate::valid_https_url(&self.url) || self.url.len() > MAX_FETCH_URL_BYTES {
			return Err(Error::Invalid);
		}
		let origin = url_origin(&self.url).ok_or(Error::Invalid)?;
		if !manifest.origins.contains(&origin) {
			return Err(Error::Capability);
		}
		Ok(())
	}
}

/// The bounded answer to one fetch request, delivered as invocation input. A
/// transport or origin failure is a result with `status: 0`, not a failed
/// invocation; plugins surface it to the user themselves.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FetchResult {
	pub url: String,
	/// HTTP status code; `0` when the request never completed.
	pub status: u16,
	/// Response `Content-Type` as the host received it, without parameters.
	#[serde(default)]
	pub content_type: String,
	/// Body as UTF-8, only for text-like content types; truncated at the cap.
	#[serde(default)]
	pub body: String,
	/// Whether the response body exceeded the cap and was cut short.
	#[serde(default)]
	pub truncated: bool,
	/// Host-side failure text, such as a timeout or refused connection.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub error: Option<String>,
}

impl FetchResult {
	/// Checks sizes and that a failed request carries no body and no success
	/// status. URLs are re-validated so a corrupt stored result cannot smuggle
	/// bytes into a later invocation.
	pub fn validate(&self) -> Result<(), Error> {
		if !crate::valid_https_url(&self.url) || self.url.len() > MAX_FETCH_URL_BYTES {
			return Err(Error::Invalid);
		}
		if self.content_type.len() > 64
			|| self.content_type.chars().any(char::is_control)
			|| self.body.len() > MAX_FETCH_BYTES
			|| self.body.chars().any(|c| c == '\0')
		{
			return Err(Error::Limit);
		}
		match (self.status, &self.error, self.body.is_empty()) {
			(0, Some(error), _) if error.len() <= 128 && !error.chars().any(char::is_control) => {
				Ok(())
			}
			(0, _, _) => Err(Error::Invalid),
			(_, Some(_), _) => Err(Error::Invalid),
			(_, None, _) => Ok(()),
		}
	}
}

/// Validates the origin list of a manifest that requests the `network`
/// capability: HTTPS origins only, each unique, none without the capability
/// and no capability without at least one origin.
pub(crate) fn validate_origins(manifest: &Manifest) -> Result<(), Error> {
	if manifest.origins.len() > MAX_ORIGINS {
		return Err(Error::Limit);
	}
	let declared = manifest.capabilities.contains(&crate::Capability::Network);
	if manifest.origins.is_empty() {
		if declared {
			return Err(Error::Capability);
		}
		return Ok(());
	}
	if !declared {
		return Err(Error::Capability);
	}
	let mut seen = std::collections::BTreeSet::new();
	if manifest
		.origins
		.iter()
		.any(|origin| !valid_origin(origin) || !seen.insert(origin))
	{
		return Err(Error::Invalid);
	}
	Ok(())
}

/// Checks fetch results passed to an invocation: granted, user-initiated,
/// within the round budget and individually valid.
pub(crate) fn validate_fetches(
	fetches: &[FetchResult],
	manifest: &Manifest,
	surface: crate::Surface,
) -> Result<(), Error> {
	if fetches.is_empty() {
		return Ok(());
	}
	if !manifest.capabilities.contains(&crate::Capability::Network)
		|| !surface_may_fetch(surface)
		|| fetches.len() > MAX_FETCH_ROUNDS
	{
		return Err(Error::Capability);
	}
	fetches.iter().try_for_each(FetchResult::validate)
}

/// Contract tests for the fetch surface: origins, grants, surfaces and budgets.
#[cfg(test)]
pub(crate) mod tests {
	use super::*;

	fn network_manifest(origins: Vec<String>) -> Manifest {
		Manifest {
			api_version: crate::API_VERSION,
			id: "network-check".into(),
			name: "Network check".into(),
			version: "1.0.0".into(),
			author: "Serein contributors".into(),
			license: "MIT".into(),
			source: "https://example.org/source".into(),
			kind: crate::ExtensionKind::Plugin,
			capabilities: vec![
				crate::Capability::Network,
				crate::Capability::SelectedMessage,
			],
			origins,
			actions: vec![crate::Action {
				id: "check".into(),
				label: "Check".into(),
				surface: crate::Surface::Message,
				icon: None,
				placement: None,
				menu: None,
				toggle: false,
				icon_on: None,
				needs_draft: false,
			}],
		}
	}

	#[test]
	fn origin_rules() {
		assert!(valid_origin("https://api.github.com"));
		assert!(valid_origin("https://cdn.example-host.org"));
		// Trailing slash, path, port, credentials, IPv6, one-label hosts and
		// uppercase hosts are all not the bare origin form the manifest uses.
		assert!(!valid_origin("https://api.github.com/"));
		assert!(!valid_origin("https://api.github.com/repos"));
		assert!(!valid_origin("https://api.github.com:443"));
		assert!(!valid_origin("https://user@api.github.com"));
		assert!(!valid_origin("http://api.github.com"));
		assert!(!valid_origin("https://localhost"));
		assert!(!valid_origin("https://API.GitHub.com"));
		assert!(!valid_origin("https://api..github.com"));
		assert!(!valid_origin("https://.api.github.com"));
	}

	#[test]
	fn origins_need_the_capability_and_vice_versa() {
		let one = vec!["https://api.github.com".to_owned()];
		// A manifest is only valid when the capability and list agree.
		network_manifest(one.clone()).validate().unwrap();
		assert!(matches!(
			network_manifest(Vec::new()).validate(),
			Err(crate::Error::Capability)
		));
		let without_capability = Manifest {
			capabilities: vec![crate::Capability::SelectedMessage],
			..network_manifest(one.clone())
		};
		assert!(matches!(
			without_capability.validate(),
			Err(crate::Error::Capability)
		));
		let duplicates = Manifest {
			origins: vec![one[0].clone(), one[0].clone()],
			..network_manifest(one.clone())
		};
		assert!(matches!(duplicates.validate(), Err(crate::Error::Invalid)));
		let mut nine = Vec::new();
		for index in 0..9 {
			nine.push(format!("https://host{index}.example.com"));
		}
		let too_many = Manifest {
			origins: nine,
			..network_manifest(one)
		};
		assert!(matches!(too_many.validate(), Err(crate::Error::Limit)));
	}

	#[test]
	fn request_must_stay_on_declared_origins() {
		let mut manifest = network_manifest(vec!["https://api.github.com".into()]);
		let request = FetchRequest {
			url: "https://api.github.com/repos/ViceVerse-cz/Serein".into(),
		};
		request.validate(&manifest).unwrap();
		FetchRequest {
			url: "https://example.org/repos".into(),
		}
		.validate(&manifest)
		.unwrap_err();
		FetchRequest {
			url: "https://evil.github.com.attack.example/repos".into(),
		}
		.validate(&manifest)
		.unwrap_err();
		manifest.origins.clear();
		request.validate(&manifest).unwrap_err();
	}

	#[test]
	fn failed_results_carry_their_failure() {
		FetchResult {
			url: "https://api.github.com".into(),
			status: 0,
			content_type: String::new(),
			body: String::new(),
			truncated: false,
			error: Some("Request timed out".into()),
		}
		.validate()
		.unwrap();
		FetchResult {
			url: "https://api.github.com".into(),
			status: 0,
			content_type: String::new(),
			body: String::new(),
			truncated: false,
			error: None,
		}
		.validate()
		.unwrap_err();
		FetchResult {
			url: "https://api.github.com".into(),
			status: 200,
			content_type: "application/json".into(),
			body: "{}".into(),
			truncated: false,
			error: Some("Unneeded".into()),
		}
		.validate()
		.unwrap_err();
	}

	#[test]
	fn fetches_need_the_grant_and_a_user_click() {
		let manifest = network_manifest(vec!["https://api.github.com".into()]);
		let result = FetchResult {
			url: "https://api.github.com".into(),
			status: 200,
			content_type: "application/json".into(),
			body: "{}".into(),
			truncated: false,
			error: None,
		};
		validate_fetches(
			std::slice::from_ref(&result),
			&manifest,
			crate::Surface::Message,
		)
		.unwrap();
		// Activation and event handlers never fetch: they run without a click.
		validate_fetches(&[result], &manifest, crate::Surface::Activation).unwrap_err();
		validate_fetches(
			&[FetchResult {
				url: "https://api.github.com".into(),
				status: 200,
				content_type: "application/json".into(),
				body: "{}".into(),
				truncated: false,
				error: None,
			}],
			&manifest,
			crate::Surface::Tick,
		)
		.unwrap_err();
		let without_grant = Manifest {
			capabilities: vec![crate::Capability::SelectedMessage],
			origins: vec!["https://api.github.com".into()],
			..network_manifest(Vec::new())
		};
		validate_fetches(
			&[FetchResult {
				url: "https://api.github.com".into(),
				status: 200,
				content_type: "application/json".into(),
				body: "{}".into(),
				truncated: false,
				error: None,
			}],
			&without_grant,
			crate::Surface::Message,
		)
		.unwrap_err();
	}

	#[test]
	fn fetch_round_budget_is_bounded() {
		let manifest = network_manifest(vec!["https://api.github.com".into()]);
		let result = || FetchResult {
			url: "https://api.github.com".into(),
			status: 200,
			content_type: "application/json".into(),
			body: "{}".into(),
			truncated: false,
			error: None,
		};
		validate_fetches(&[result(), result()], &manifest, crate::Surface::Message).unwrap();
		validate_fetches(
			&[result(), result(), result()],
			&manifest,
			crate::Surface::Message,
		)
		.unwrap_err();
	}
}
