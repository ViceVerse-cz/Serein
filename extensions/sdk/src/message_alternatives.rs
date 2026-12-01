//! Preview: reversible alternative text for loaded messages.
use serde::{Deserialize, Serialize};

/// Longest alternative text in UTF-8 bytes.
pub const MAX_ALTERNATIVE_TEXT_BYTES: usize = 8 * 1024;
/// The host accepts an alternative only for the message that triggered the invocation.
pub const MAX_ALTERNATIVES: usize = 1;

/// Alternative for the selected or event message, with a tooltip explaining the change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageAlternative {
	pub channel_id: String,
	pub message_id: String,
	pub text: String,
	pub note: String,
	/// When true the alternative is initially displayed. The reader can switch back.
	#[serde(default)]
	pub show: bool,
}

/// Output from a message action or event handler with the `message_alternatives` grant.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageAlternativesOutput<T = crate::Output> {
	/// Other output fields already returned by the handler.
	#[serde(flatten)]
	pub output: T,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub alternatives: Vec<MessageAlternative>,
}
