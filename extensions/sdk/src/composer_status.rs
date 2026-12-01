//! Opt-in, read-only draft hooks and their composer status.
use serde::{Deserialize, Serialize};

/// Why an unattended composer action ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hook {
	/// The current draft changed.
	Draft,
}

/// An invocation with its hook kind, without changing the base input type.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HookInvocation<T = crate::Invocation> {
	#[serde(flatten)]
	pub invocation: T,
	/// Absent on ordinary actions.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub hook: Option<Hook>,
}

/// Result of a `draft` action with the `composer_status` capability.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposerStatusOutput {
	/// At most 64 UTF-8 bytes. Empty clears the status; other output fields are not accepted.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub composer_status: Option<String>,
}
