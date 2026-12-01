//! A foreground result shown in the active conversation without sending a message.
use serde::{Deserialize, Serialize};

/// Maximum UTF-8 bytes in a local message preview.
pub const MAX_LOCAL_MESSAGE_BYTES: usize = 8 * 1024;

/// A dismissible preview visible only to the signed-in user on this device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalMessage {
	/// Empty uses the conversation where the action ran. An explicit ID must match it.
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub channel_id: String,
	/// Nonempty preview text, bounded by [`MAX_LOCAL_MESSAGE_BYTES`].
	pub content: String,
}

/// Output for a message, composer or panel action with the `local_messages` grant.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalMessageOutput<T = crate::Output> {
	/// Other output fields this action already returns, such as a panel or storage change.
	#[serde(flatten)]
	pub output: T,
	/// Omitting this field does not add a preview.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub local_message: Option<LocalMessage>,
}
