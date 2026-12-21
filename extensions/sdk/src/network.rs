//! Host-mediated network reads for plugin actions with the `network`
//! capability. Your plugin never opens a connection: return a
//! [`FetchRequest`] from a user-invoked action, and the host GETs the URL on
//! one of the origins your manifest declared and the user granted, then
//! re-invokes the same action with the bounded [`FetchResult`] in `fetches`.
//!
//! A fetch round carries no other output; the final round, without `fetch`,
//! renders normally. At most [`MAX_FETCH_ROUNDS`] fetches chain per action.
//!
//! ```
//! use serein_extension_sdk::{FetchInvocation, FetchOutput, FetchRequest, Element};
//! fn handle(input: FetchInvocation) -> FetchOutput {
//!     if let Some(result) = input.fetches.as_deref().and_then(|results| results.first()) {
//!         // The final round renders the fetched answer.
//!         FetchOutput {
//!             output: serein_extension_sdk::Output {
//!                 panel: vec![Element::Text {
//!                     text: format!("{}: {}", result.url, result.body),
//!                 }],
//!                 ..Default::default()
//!             },
//!             fetch: None,
//!         }
//!     } else {
//!         // The first round asks the host to read.
//!         FetchOutput {
//!             fetch: Some(FetchRequest {
//!                 url: "https://api.github.com/repos/ViceVerse-cz/Serein".into(),
//!             }),
//!             ..Default::default()
//!         }
//!     }
//! }
//! ```

use serde::{Deserialize, Serialize};

use crate::Invocation;

/// Largest response body delivered into one invocation, in UTF-8 bytes.
pub const MAX_FETCH_BYTES: usize = 48 * 1024;
/// Fetch requests one action may chain, each answered before the next starts.
pub const MAX_FETCH_ROUNDS: usize = 2;

/// A request for one host-mediated HTTPS GET on a declared origin. The
/// manifest's `origins` list, not this URL, is what the user granted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FetchRequest {
	pub url: String,
}

/// The bounded answer to one fetch request, delivered as invocation input.
/// `status: 0` means the request never completed; read `error` for why.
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

/// Opt-in fetch context, preserving the original `Invocation` struct-literal
/// API. Use this input type with `export!` and `dispatch_typed` when the
/// action requests fetches.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchInvocation {
	#[serde(flatten)]
	pub invocation: Invocation,
	/// Bounded results of the fetch requests this action already made; absent
	/// in the first round.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub fetches: Option<Vec<FetchResult>>,
}

/// Result of an action that may request fetches. Wraps the base [`Output`]
/// without changing its struct-literal API, like `RichPresenceOutput`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchOutput {
	#[serde(flatten)]
	pub output: crate::Output,
	/// Ask the host to GET one URL on a declared origin and re-invoke this
	/// action with the result. The round carrying it holds no other output.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub fetch: Option<FetchRequest>,
}
