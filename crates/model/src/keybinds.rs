//! Device-local keyboard bindings shared by the settings UI and native host.

const MAX_KEY_NAME_BYTES: usize = 24;

pub const PRIMARY: u8 = 1;
pub const SHIFT: u8 = 2;
pub const ALT: u8 = 4;
pub const CTRL: u8 = 8;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct KeyChord {
	/// An egui logical key name, for example `K`, `Slash`, or `ArrowUp`.
	pub key: String,
	/// A bounded bitset of [`PRIMARY`], [`SHIFT`], [`ALT`], and [`CTRL`].
	pub modifiers: u8,
}

impl Default for KeyChord {
	fn default() -> Self {
		Self {
			key: "V".into(),
			modifiers: 0,
		}
	}
}

impl KeyChord {
	pub fn new(key: &str, modifiers: u8) -> Self {
		Self {
			key: key.into(),
			modifiers,
		}
	}

	pub fn is_valid(&self) -> bool {
		!self.key.is_empty()
			&& self.key.len() <= MAX_KEY_NAME_BYTES
			&& self.key.bytes().all(|byte| byte.is_ascii_alphanumeric())
			&& self.modifiers & !(PRIMARY | SHIFT | ALT | CTRL) == 0
	}
}

/// Mouse buttons a binding may use. Left and right click stay reserved for ordinary pointing.
pub fn is_mouse_button(name: &str) -> bool {
	matches!(name, "MouseMiddle" | "MouseExtra1" | "MouseExtra2")
}

/// Left/right modifier keys a voice binding may use on their own. egui reports them only as
/// physical key presses that focused shortcuts never match, so the platform key poller fires
/// them, even while Serein is focused.
pub const SIDE_MODIFIERS: [&str; 6] = [
	"ControlLeft",
	"ControlRight",
	"ShiftLeft",
	"ShiftRight",
	"AltLeft",
	"AltRight",
];

pub fn is_side_modifier(name: &str) -> bool {
	SIDE_MODIFIERS.contains(&name)
}

/// Upper bound on user-defined extra bindings, keeping saved preferences small.
pub const MAX_CUSTOM_BINDINGS: usize = 32;

const DEFAULT_TOGGLE_MUTE: (&str, u8) = ("M", PRIMARY | SHIFT);
const DEFAULT_TOGGLE_DEAFEN: (&str, u8) = ("D", PRIMARY | SHIFT);

/// Discord's push-to-talk release delay range and default, in milliseconds.
pub const MAX_PUSH_TO_TALK_RELEASE_MS: u16 = 2000;
pub const DEFAULT_PUSH_TO_TALK_RELEASE_MS: u16 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeybindAction {
	ShowShortcuts,
	SwitchConversation,
	SearchConversation,
	CloseOverlay,
	NavigateBack,
	NavigateForward,
	PreviousChannel,
	NextChannel,
	PreviousUnreadChannel,
	NextUnreadChannel,
	PreviousServer,
	NextServer,
	ToggleServerList,
	MarkChannelRead,
	OpenEmojiPicker,
	OpenGifPicker,
	OpenStickerPicker,
	SendMessage,
	InsertNewLine,
	EditLastMessage,
	Bold,
	Italic,
	Underline,
	Strikethrough,
	InlineCode,
	CodeBlock,
	Spoiler,
	PushToTalk,
	PushToMute,
	ToggleMute,
	ToggleDeafen,
	LeaveVoice,
	CopyIssueDiagnostics,
}

impl KeybindAction {
	pub const ALL: [Self; 33] = [
		Self::ShowShortcuts,
		Self::SwitchConversation,
		Self::SearchConversation,
		Self::CloseOverlay,
		Self::NavigateBack,
		Self::NavigateForward,
		Self::PreviousChannel,
		Self::NextChannel,
		Self::PreviousUnreadChannel,
		Self::NextUnreadChannel,
		Self::PreviousServer,
		Self::NextServer,
		Self::ToggleServerList,
		Self::MarkChannelRead,
		Self::OpenEmojiPicker,
		Self::OpenGifPicker,
		Self::OpenStickerPicker,
		Self::SendMessage,
		Self::InsertNewLine,
		Self::EditLastMessage,
		Self::Bold,
		Self::Italic,
		Self::Underline,
		Self::Strikethrough,
		Self::InlineCode,
		Self::CodeBlock,
		Self::Spoiler,
		Self::PushToTalk,
		Self::PushToMute,
		Self::ToggleMute,
		Self::ToggleDeafen,
		Self::LeaveVoice,
		Self::CopyIssueDiagnostics,
	];

	pub const fn label(self) -> &'static str {
		match self {
			Self::ShowShortcuts => "Show Keyboard Shortcuts List",
			Self::SwitchConversation => "Switch Conversation",
			Self::SearchConversation => "Search Current Conversation",
			Self::CloseOverlay => "Close Settings or Dialog",
			Self::NavigateBack => "Navigate Back",
			Self::NavigateForward => "Navigate Forward",
			Self::PreviousChannel => "Previous Channel",
			Self::NextChannel => "Next Channel",
			Self::PreviousUnreadChannel => "Previous Unread Channel",
			Self::NextUnreadChannel => "Next Unread Channel",
			Self::PreviousServer => "Previous Server",
			Self::NextServer => "Next Server",
			Self::ToggleServerList => "Toggle Server List",
			Self::MarkChannelRead => "Mark Channel as Read",
			Self::OpenEmojiPicker => "Open Emoji Picker",
			Self::OpenGifPicker => "Open GIF Picker",
			Self::OpenStickerPicker => "Open Sticker Picker",
			Self::SendMessage => "Send Message",
			Self::InsertNewLine => "Insert New Line",
			Self::EditLastMessage => "Edit Last Editable Message",
			Self::Bold => "Bold",
			Self::Italic => "Italic",
			Self::Underline => "Underline",
			Self::Strikethrough => "Strikethrough",
			Self::InlineCode => "Inline Code",
			Self::CodeBlock => "Code Block",
			Self::Spoiler => "Spoiler",
			Self::PushToTalk => "Push to Talk",
			Self::PushToMute => "Push to Mute",
			Self::ToggleMute => "Toggle Mute",
			Self::ToggleDeafen => "Toggle Deafen",
			Self::LeaveVoice => "Leave Voice Channel",
			Self::CopyIssueDiagnostics => "Copy Issue Diagnostics",
		}
	}

	/// Actions that may stay unassigned, stored as an empty key.
	pub const fn is_optional(self) -> bool {
		matches!(
			self,
			Self::PushToMute
				| Self::LeaveVoice
				| Self::CopyIssueDiagnostics
				| Self::OpenEmojiPicker
				| Self::ToggleServerList
		)
	}

	pub const fn is_global(self) -> bool {
		matches!(
			self,
			Self::PushToTalk
				| Self::PushToMute
				| Self::ToggleMute
				| Self::ToggleDeafen
				| Self::LeaveVoice
		)
	}
	pub const fn allows_side_modifier(self) -> bool {
		matches!(
			self,
			Self::PushToTalk | Self::PushToMute | Self::ToggleMute | Self::ToggleDeafen
		)
	}
}

/// `remote = "Self"` keeps the derived code as inherent functions, so the trait impls below can
/// fix up a loaded profile after the derived code reads it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default, remote = "Self")]
pub struct Keybinds {
	pub global_enabled: bool,
	pub show_shortcuts: KeyChord,
	pub switch_conversation: KeyChord,
	pub search_conversation: KeyChord,
	pub close_overlay: KeyChord,
	pub navigate_back: KeyChord,
	pub navigate_forward: KeyChord,
	pub previous_channel: KeyChord,
	pub next_channel: KeyChord,
	pub previous_unread_channel: KeyChord,
	pub next_unread_channel: KeyChord,
	pub previous_server: KeyChord,
	pub next_server: KeyChord,
	/// Missing from profiles saved before the action existed; see [`Keybinds::settle_new_actions`].
	#[serde(default = "unset_chord")]
	pub toggle_server_list: KeyChord,
	pub mark_channel_read: KeyChord,
	/// Unassigned by default: Discord's Ctrl+E is Serein's Inline Code.
	pub open_emoji_picker: KeyChord,
	pub open_gif_picker: KeyChord,
	pub open_sticker_picker: KeyChord,
	pub send_message: KeyChord,
	pub insert_new_line: KeyChord,
	pub edit_last_message: KeyChord,
	pub bold: KeyChord,
	pub italic: KeyChord,
	pub underline: KeyChord,
	pub strikethrough: KeyChord,
	pub inline_code: KeyChord,
	pub code_block: KeyChord,
	pub spoiler: KeyChord,
	pub push_to_talk: KeyChord,
	/// Unassigned by default, like [`Self::copy_issue_diagnostics`].
	pub push_to_mute: KeyChord,
	pub toggle_mute: KeyChord,
	pub toggle_deafen: KeyChord,
	/// Unassigned by default; leaving voice can only use a full key or mouse chord.
	pub leave_voice: KeyChord,
	/// Unassigned by default; the empty key is valid only for optional actions.
	pub copy_issue_diagnostics: KeyChord,
	/// How long push-to-talk keeps transmitting after its key is released, so the end of a
	/// word is not cut off. Clamped to [`MAX_PUSH_TO_TALK_RELEASE_MS`] where it is used.
	pub push_to_talk_release_ms: u16,
	/// Extra user-defined bindings for any action; unassigned rows are not saved.
	#[serde(
		default,
		deserialize_with = "deserialize_custom",
		serialize_with = "serialize_custom"
	)]
	pub custom: Vec<CustomBinding>,
}

/// One extra binding on top of the fixed row for [`KeybindAction`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CustomBinding {
	pub action: KeybindAction,
	/// The empty key marks a row the user has not recorded yet.
	pub chord: KeyChord,
}

/// Unassigned rows only exist while the user is picking a key, so they never reach the file.
fn serialize_custom<S>(custom: &[CustomBinding], serializer: S) -> Result<S::Ok, S::Error>
where
	S: serde::Serializer,
{
	serializer.collect_seq(
		custom
			.iter()
			.filter(|binding| !binding.chord.key.is_empty()),
	)
}

/// Drops a row naming an action this build does not have instead of failing every preference.
fn deserialize_custom<'de, D>(deserializer: D) -> Result<Vec<CustomBinding>, D::Error>
where
	D: serde::Deserializer<'de>,
{
	#[derive(serde::Deserialize)]
	#[serde(untagged)]
	enum Entry {
		Known(CustomBinding),
		Dropped(serde::de::IgnoredAny),
	}
	let entries = <Vec<Entry> as serde::Deserialize>::deserialize(deserializer)?;
	Ok(entries
		.into_iter()
		.filter_map(|entry| match entry {
			Entry::Known(binding) => Some(binding),
			Entry::Dropped(_) => None,
		})
		.collect())
}

impl Default for Keybinds {
	fn default() -> Self {
		// Discord's defaults; history uses Cmd+[ and Cmd+] on macOS, where Alt+arrows move by word.
		let (back, forward) = if cfg!(target_os = "macos") {
			(
				KeyChord::new("OpenBracket", PRIMARY),
				KeyChord::new("CloseBracket", PRIMARY),
			)
		} else {
			(
				KeyChord::new("ArrowLeft", ALT),
				KeyChord::new("ArrowRight", ALT),
			)
		};
		Self {
			global_enabled: true,
			show_shortcuts: KeyChord::new("Slash", PRIMARY),
			switch_conversation: KeyChord::new("K", PRIMARY),
			search_conversation: KeyChord::new("F", PRIMARY),
			close_overlay: KeyChord::new("Escape", 0),
			navigate_back: back,
			navigate_forward: forward,
			previous_channel: KeyChord::new("ArrowUp", ALT),
			next_channel: KeyChord::new("ArrowDown", ALT),
			previous_unread_channel: KeyChord::new("ArrowUp", ALT | SHIFT),
			next_unread_channel: KeyChord::new("ArrowDown", ALT | SHIFT),
			previous_server: KeyChord::new("ArrowUp", PRIMARY | ALT),
			next_server: KeyChord::new("ArrowDown", PRIMARY | ALT),
			// Not Ctrl+Alt+S: on Windows and Linux that is AltGr+S, which types a letter in
			// some layouts. Cmd+Shift+S is "Save As" in many macOS apps.
			toggle_server_list: KeyChord::new(
				"S",
				if cfg!(target_os = "macos") {
					PRIMARY | ALT
				} else {
					PRIMARY | SHIFT
				},
			),
			mark_channel_read: KeyChord::new("PageDown", SHIFT),
			open_emoji_picker: KeyChord::new("", 0),
			open_gif_picker: KeyChord::new("G", PRIMARY),
			open_sticker_picker: KeyChord::new("S", PRIMARY),
			send_message: KeyChord::new("Enter", 0),
			insert_new_line: KeyChord::new("Enter", SHIFT),
			edit_last_message: KeyChord::new("ArrowUp", 0),
			bold: KeyChord::new("B", PRIMARY),
			italic: KeyChord::new("I", PRIMARY),
			underline: KeyChord::new("U", PRIMARY),
			strikethrough: KeyChord::new("X", PRIMARY | SHIFT),
			inline_code: KeyChord::new("E", PRIMARY),
			code_block: KeyChord::new("C", PRIMARY | SHIFT),
			spoiler: KeyChord::new("P", PRIMARY | SHIFT),
			push_to_talk: KeyChord::new("V", 0),
			push_to_mute: KeyChord::new("", 0),
			toggle_mute: KeyChord::new(DEFAULT_TOGGLE_MUTE.0, DEFAULT_TOGGLE_MUTE.1),
			toggle_deafen: KeyChord::new(DEFAULT_TOGGLE_DEAFEN.0, DEFAULT_TOGGLE_DEAFEN.1),
			leave_voice: KeyChord::new("", 0),
			copy_issue_diagnostics: KeyChord::new("", 0),
			push_to_talk_release_ms: DEFAULT_PUSH_TO_TALK_RELEASE_MS,
			custom: Vec::new(),
		}
	}
}

impl serde::Serialize for Keybinds {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		Keybinds::serialize(self, serializer)
	}
}

impl<'de> serde::Deserialize<'de> for Keybinds {
	fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		let mut keybinds = Keybinds::deserialize(deserializer)?;
		keybinds.settle_new_actions();
		Ok(keybinds)
	}
}

/// Marks a field the saved profile did not have. Never valid, so it is never saved as is.
fn unset_chord() -> KeyChord {
	KeyChord::new("", u8::MAX)
}

impl Keybinds {
	/// Gives an action added after this profile was saved its default chord, unless the profile
	/// already uses that chord. Two actions on one chord would both stop working, so the new
	/// action stays unassigned instead.
	fn settle_new_actions(&mut self) {
		if self.toggle_server_list == unset_chord() {
			let chord = Self::default().toggle_server_list;
			let taken = self
				.conflict(&chord, Some(KeybindAction::ToggleServerList), None)
				.is_some();
			self.toggle_server_list = if taken { KeyChord::new("", 0) } else { chord };
		}
	}

	pub fn chord(&self, action: KeybindAction) -> &KeyChord {
		match action {
			KeybindAction::ShowShortcuts => &self.show_shortcuts,
			KeybindAction::SwitchConversation => &self.switch_conversation,
			KeybindAction::SearchConversation => &self.search_conversation,
			KeybindAction::CloseOverlay => &self.close_overlay,
			KeybindAction::NavigateBack => &self.navigate_back,
			KeybindAction::NavigateForward => &self.navigate_forward,
			KeybindAction::PreviousChannel => &self.previous_channel,
			KeybindAction::NextChannel => &self.next_channel,
			KeybindAction::PreviousUnreadChannel => &self.previous_unread_channel,
			KeybindAction::NextUnreadChannel => &self.next_unread_channel,
			KeybindAction::PreviousServer => &self.previous_server,
			KeybindAction::NextServer => &self.next_server,
			KeybindAction::ToggleServerList => &self.toggle_server_list,
			KeybindAction::MarkChannelRead => &self.mark_channel_read,
			KeybindAction::OpenEmojiPicker => &self.open_emoji_picker,
			KeybindAction::OpenGifPicker => &self.open_gif_picker,
			KeybindAction::OpenStickerPicker => &self.open_sticker_picker,
			KeybindAction::SendMessage => &self.send_message,
			KeybindAction::InsertNewLine => &self.insert_new_line,
			KeybindAction::EditLastMessage => &self.edit_last_message,
			KeybindAction::Bold => &self.bold,
			KeybindAction::Italic => &self.italic,
			KeybindAction::Underline => &self.underline,
			KeybindAction::Strikethrough => &self.strikethrough,
			KeybindAction::InlineCode => &self.inline_code,
			KeybindAction::CodeBlock => &self.code_block,
			KeybindAction::Spoiler => &self.spoiler,
			KeybindAction::PushToTalk => &self.push_to_talk,
			KeybindAction::PushToMute => &self.push_to_mute,
			KeybindAction::ToggleMute => &self.toggle_mute,
			KeybindAction::ToggleDeafen => &self.toggle_deafen,
			KeybindAction::LeaveVoice => &self.leave_voice,
			KeybindAction::CopyIssueDiagnostics => &self.copy_issue_diagnostics,
		}
	}

	pub fn chord_mut(&mut self, action: KeybindAction) -> &mut KeyChord {
		match action {
			KeybindAction::ShowShortcuts => &mut self.show_shortcuts,
			KeybindAction::SwitchConversation => &mut self.switch_conversation,
			KeybindAction::SearchConversation => &mut self.search_conversation,
			KeybindAction::CloseOverlay => &mut self.close_overlay,
			KeybindAction::NavigateBack => &mut self.navigate_back,
			KeybindAction::NavigateForward => &mut self.navigate_forward,
			KeybindAction::PreviousChannel => &mut self.previous_channel,
			KeybindAction::NextChannel => &mut self.next_channel,
			KeybindAction::PreviousUnreadChannel => &mut self.previous_unread_channel,
			KeybindAction::NextUnreadChannel => &mut self.next_unread_channel,
			KeybindAction::PreviousServer => &mut self.previous_server,
			KeybindAction::NextServer => &mut self.next_server,
			KeybindAction::ToggleServerList => &mut self.toggle_server_list,
			KeybindAction::MarkChannelRead => &mut self.mark_channel_read,
			KeybindAction::OpenEmojiPicker => &mut self.open_emoji_picker,
			KeybindAction::OpenGifPicker => &mut self.open_gif_picker,
			KeybindAction::OpenStickerPicker => &mut self.open_sticker_picker,
			KeybindAction::SendMessage => &mut self.send_message,
			KeybindAction::InsertNewLine => &mut self.insert_new_line,
			KeybindAction::EditLastMessage => &mut self.edit_last_message,
			KeybindAction::Bold => &mut self.bold,
			KeybindAction::Italic => &mut self.italic,
			KeybindAction::Underline => &mut self.underline,
			KeybindAction::Strikethrough => &mut self.strikethrough,
			KeybindAction::InlineCode => &mut self.inline_code,
			KeybindAction::CodeBlock => &mut self.code_block,
			KeybindAction::Spoiler => &mut self.spoiler,
			KeybindAction::PushToTalk => &mut self.push_to_talk,
			KeybindAction::PushToMute => &mut self.push_to_mute,
			KeybindAction::ToggleMute => &mut self.toggle_mute,
			KeybindAction::ToggleDeafen => &mut self.toggle_deafen,
			KeybindAction::LeaveVoice => &mut self.leave_voice,
			KeybindAction::CopyIssueDiagnostics => &mut self.copy_issue_diagnostics,
		}
	}

	/// The built-in chord when assigned, then every custom chord for `action`.
	pub fn chords(&self, action: KeybindAction) -> impl Iterator<Item = &KeyChord> {
		std::iter::once(self.chord(action))
			.filter(|chord| chord.is_valid())
			.chain(
				self.custom
					.iter()
					.filter(move |binding| binding.action == action)
					.map(|binding| &binding.chord)
					.filter(|chord| chord.is_valid()),
			)
	}

	/// Whether the built-in chord of `action` is registered system-wide. Like Discord, the default
	/// mute and deafen chords only work while Serein is focused, so they do not take Ctrl/Cmd+Shift+M
	/// from other apps. A rebound built-in chord or a custom chord is global.
	pub fn builtin_is_global(&self, action: KeybindAction) -> bool {
		let default = match action {
			KeybindAction::ToggleMute => DEFAULT_TOGGLE_MUTE,
			KeybindAction::ToggleDeafen => DEFAULT_TOGGLE_DEAFEN,
			_ => return action.is_global(),
		};
		let chord = self.chord(action);
		(chord.key.as_str(), chord.modifiers) != default
	}

	/// The chords of `action` to register system-wide, see [`Self::builtin_is_global`].
	pub fn global_chords(&self, action: KeybindAction) -> impl Iterator<Item = &KeyChord> {
		std::iter::once(self.chord(action))
			.filter(move |chord| self.builtin_is_global(action) && chord.is_valid())
			.chain(
				self.custom
					.iter()
					.filter(move |binding| action.is_global() && binding.action == action)
					.map(|binding| &binding.chord)
					.filter(|chord| chord.is_valid()),
			)
	}

	/// First action already bound to `chord`, ignoring one built-in action and one custom row.
	pub fn conflict(
		&self,
		chord: &KeyChord,
		ignore_builtin: Option<KeybindAction>,
		ignore_custom: Option<usize>,
	) -> Option<KeybindAction> {
		KeybindAction::ALL
			.into_iter()
			.filter(|action| Some(*action) != ignore_builtin)
			.find(|action| self.chord(*action) == chord)
			.or_else(|| {
				self.custom
					.iter()
					.enumerate()
					.find(|(index, binding)| {
						Some(*index) != ignore_custom && binding.chord == *chord
					})
					.map(|(_, binding)| binding.action)
			})
	}

	/// The action that custom row `index` clashes with when it uses `chord`, if any. A row may
	/// repeat its own action's in-app default chord, which is how a global bind is added beside it.
	pub fn custom_conflict(&self, index: usize, chord: &KeyChord) -> Option<KeybindAction> {
		let ignore_builtin = self
			.custom
			.get(index)
			.map(|binding| binding.action)
			.filter(|action| action.is_global() && !self.builtin_is_global(*action));
		self.conflict(chord, ignore_builtin, Some(index))
	}

	/// The release delay within Discord's range.
	pub fn push_to_talk_release(&self) -> std::time::Duration {
		std::time::Duration::from_millis(u64::from(
			self.push_to_talk_release_ms
				.min(MAX_PUSH_TO_TALK_RELEASE_MS),
		))
	}

	pub fn is_valid(&self) -> bool {
		KeybindAction::ALL.into_iter().all(|action| {
			let chord = self.chord(action);
			chord.is_valid()
				&& (action != KeybindAction::LeaveVoice
					|| action.allows_side_modifier()
					|| !is_side_modifier(&chord.key))
				|| (action.is_optional() && chord.key.is_empty() && chord.modifiers == 0)
		}) && self.custom.len() <= MAX_CUSTOM_BINDINGS
			&& self.custom.iter().all(|binding| {
				// A row the user added but has not recorded yet is not an invalid preference.
				binding.chord.is_valid()
					&& (binding.action != KeybindAction::LeaveVoice
						|| binding.action.allows_side_modifier()
						|| !is_side_modifier(&binding.chord.key))
					|| (binding.chord.key.is_empty() && binding.chord.modifiers == 0)
			})
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn diagnostics_is_optional_without_relaxing_other_binding_validation() {
		let mut bindings = Keybinds::default();
		assert!(bindings.is_valid());
		assert!(bindings.copy_issue_diagnostics.key.is_empty());
		assert!(!KeybindAction::CopyIssueDiagnostics.is_global());
		assert!(bindings.push_to_mute.key.is_empty());
		bindings.push_to_mute = KeyChord::new("MouseExtra1", 0);
		assert!(bindings.is_valid());
		bindings.copy_issue_diagnostics.modifiers = CTRL;
		assert!(!bindings.is_valid());
		bindings.copy_issue_diagnostics = KeyChord::new("D", CTRL | SHIFT);
		assert!(bindings.is_valid());
		bindings.send_message = KeyChord::new("", 0);
		assert!(!bindings.is_valid());
	}
	#[test]
	fn leave_voice_is_optional_but_rejects_lone_modifier_bindings() {
		let mut bindings = Keybinds::default();
		assert!(bindings.leave_voice.key.is_empty());
		assert!(bindings.is_valid());

		bindings.leave_voice = KeyChord::new("ControlLeft", 0);
		assert!(!bindings.is_valid());
		bindings.leave_voice = KeyChord::new("K", CTRL);
		bindings.custom.push(CustomBinding {
			action: KeybindAction::LeaveVoice,
			chord: KeyChord::new("ControlRight", 0),
		});
		assert!(!bindings.is_valid());
		bindings.custom[0].chord = KeyChord::new("L", CTRL);
		assert!(bindings.is_valid());
	}

	#[test]
	fn default_mute_and_deafen_stay_in_app_while_rebound_and_custom_chords_are_global() {
		let global = |bindings: &Keybinds, action: KeybindAction| {
			bindings
				.global_chords(action)
				.cloned()
				.collect::<Vec<KeyChord>>()
		};
		let mut bindings = Keybinds::default();
		for action in [KeybindAction::ToggleMute, KeybindAction::ToggleDeafen] {
			assert!(global(&bindings, action).is_empty());
			assert!(!bindings.builtin_is_global(action));
			assert_eq!(bindings.chords(action).count(), 1);
		}
		assert_eq!(
			global(&bindings, KeybindAction::PushToTalk),
			vec![KeyChord::new("V", 0)]
		);

		let default_mute = bindings.toggle_mute.clone();
		bindings.custom = vec![
			CustomBinding {
				action: KeybindAction::ToggleMute,
				chord: default_mute.clone(),
			},
			CustomBinding {
				action: KeybindAction::Bold,
				chord: KeyChord::new("F9", 0),
			},
		];
		assert_eq!(
			global(&bindings, KeybindAction::ToggleMute),
			vec![default_mute]
		);
		assert!(global(&bindings, KeybindAction::Bold).is_empty());

		// A profile saved with a chosen mute key keeps it global.
		bindings.toggle_mute = KeyChord::new("F13", 0);
		assert!(bindings.builtin_is_global(KeybindAction::ToggleMute));
		assert_eq!(global(&bindings, KeybindAction::ToggleMute).len(), 2);
	}

	#[test]
	fn custom_bindings_extend_actions_and_skip_unrecorded_rows() {
		let mut bindings = Keybinds {
			custom: vec![
				CustomBinding {
					action: KeybindAction::PushToTalk,
					chord: KeyChord::new("Y", 0),
				},
				CustomBinding {
					action: KeybindAction::PushToTalk,
					chord: KeyChord::new("", 0),
				},
				CustomBinding {
					action: KeybindAction::Bold,
					chord: KeyChord::new("G", CTRL),
				},
			],
			..Default::default()
		};
		assert!(bindings.is_valid());
		assert_eq!(
			bindings
				.chords(KeybindAction::PushToTalk)
				.cloned()
				.collect::<Vec<_>>(),
			vec![KeyChord::new("V", 0), KeyChord::new("Y", 0)]
		);
		assert_eq!(
			bindings.conflict(&KeyChord::new("Y", 0), None, None),
			Some(KeybindAction::PushToTalk)
		);
		assert_eq!(
			bindings.conflict(&KeyChord::new("Y", 0), None, Some(0)),
			None
		);
		assert_eq!(
			bindings.conflict(
				&KeyChord::new("V", 0),
				Some(KeybindAction::PushToTalk),
				None
			),
			None
		);
		bindings.custom = (0..=MAX_CUSTOM_BINDINGS)
			.map(|index| CustomBinding {
				action: KeybindAction::Bold,
				chord: KeyChord::new(&format!("G{index}"), 0),
			})
			.collect();
		assert!(!bindings.is_valid());
	}

	/// Default bindings plus one custom row.
	fn with_custom_row(action: KeybindAction, chord: &KeyChord) -> Keybinds {
		Keybinds {
			custom: vec![CustomBinding {
				action,
				chord: chord.clone(),
			}],
			..Default::default()
		}
	}

	#[test]
	fn custom_deafen_row_clashes_with_the_default_mute_chord() {
		let mute = Keybinds::default().toggle_mute;
		let bindings = with_custom_row(KeybindAction::ToggleDeafen, &mute);
		assert_eq!(
			bindings.custom_conflict(0, &mute),
			Some(KeybindAction::ToggleMute)
		);
	}

	#[test]
	fn custom_mute_row_clashes_with_the_default_deafen_chord() {
		let deafen = Keybinds::default().toggle_deafen;
		let bindings = with_custom_row(KeybindAction::ToggleMute, &deafen);
		assert_eq!(
			bindings.custom_conflict(0, &deafen),
			Some(KeybindAction::ToggleDeafen)
		);
	}

	#[test]
	fn custom_mute_row_may_repeat_the_in_app_default_mute_chord() {
		let mute = Keybinds::default().toggle_mute;
		let bindings = with_custom_row(KeybindAction::ToggleMute, &mute);
		assert_eq!(bindings.custom_conflict(0, &mute), None);
	}
}
