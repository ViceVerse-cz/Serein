//! Device-local composer text replacements and author-row display choices.
//! These types only describe saved preferences; the UI applies them.

use serde::{Deserialize, Serialize};

/// At most this many find/replace rules are kept per device.
pub const MAX_TEXT_REPLACE_RULES: usize = 32;
/// Longest rule search text, in characters.
pub const MAX_TEXT_REPLACE_FIND_CHARS: usize = 256;
/// Longest rule replacement text, in characters.
pub const MAX_TEXT_REPLACE_REPLACEMENT_CHARS: usize = 1024;
/// Most bytes across every rule's search and replacement text together. Kept
/// below the preferences row's serialized cap with room for the other capped
/// preference lists, which share that row: serialized rules also pay JSON
/// overhead and escaping per rule on top of these bytes.
pub const MAX_TEXT_REPLACE_TOTAL_BYTES: usize = 2048;

/// One literal find/replace rule for outgoing messages. Matching is plain text,
/// never a pattern; `whole_word` additionally requires non-word characters (or
/// the text edges) around each match.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextReplaceRule {
	pub find: String,
	#[serde(default)]
	pub replace: String,
	#[serde(default)]
	pub whole_word: bool,
}

impl TextReplaceRule {
	pub fn new(find: String, replace: String) -> Self {
		Self {
			find,
			replace,
			whole_word: false,
		}
	}

	/// Bounded and usable: a search text is present and both sides stay within
	/// the character limits (byte ceilings keep a malformed saved row from
	/// carrying an outsized allocation).
	pub fn valid(&self) -> bool {
		!self.find.is_empty()
			&& self.find.len() <= MAX_TEXT_REPLACE_FIND_CHARS * 4
			&& self.replace.len() <= MAX_TEXT_REPLACE_REPLACEMENT_CHARS * 4
			&& self.find.chars().count() <= MAX_TEXT_REPLACE_FIND_CHARS
			&& self.replace.chars().count() <= MAX_TEXT_REPLACE_REPLACEMENT_CHARS
			&& !self.find.chars().any(char::is_control)
			&& !self.replace.chars().any(char::is_control)
	}

	/// Bytes this rule contributes to [`MAX_TEXT_REPLACE_TOTAL_BYTES`].
	pub fn bytes(&self) -> usize {
		self.find.len() + self.replace.len()
	}
}

/// How a member's account username appears next to (or instead of) the display
/// name in message author rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsernameDisplay {
	/// Only the display name, as Discord shows it.
	#[default]
	Off,
	/// The display name, with `@username` in muted text beside it when the two differ.
	Beside,
	/// `@username` in place of the display name.
	Replace,
}

impl UsernameDisplay {
	/// Every choice, in settings order.
	pub const ALL: [Self; 3] = [Self::Off, Self::Beside, Self::Replace];

	/// Position in [`Self::ALL`], for segmented settings controls.
	pub fn index(self) -> usize {
		match self {
			Self::Off => 0,
			Self::Beside => 1,
			Self::Replace => 2,
		}
	}

	/// The choice at a segmented-control index; anything else leaves the setting unchanged.
	pub fn from_index(index: usize) -> Option<Self> {
		Self::ALL.get(index).copied()
	}
}
