//! Characters typed as Windows Alt codes: Alt held, digits on the keypad, Alt released.

/// Picks the characters of Alt codes out of one window's queued messages.
#[derive(Default)]
pub struct Decoder {}

impl Decoder {
	/// Feeds the next message; returns the character it completes, if any.
	pub fn observe(&mut self, _message: u32, _wparam: usize, _lparam: isize) -> Option<char> {
		None
	}
}

#[cfg(test)]
mod tests {
	use super::Decoder;
	use windows::Win32::UI::WindowsAndMessaging::{WM_CHAR, WM_KEYUP, WM_SYSCHAR};

	// `lParam` of the key message each character came from. Windows 11 was seen to send
	// `ALT_RELEASE` and `A_PRESS`; the other two add the documented extended and Alt bits.
	const ALT_RELEASE: isize = 0xC038_0001;
	const RIGHT_ALT_RELEASE: isize = 0xC138_0001;
	const A_PRESS: isize = 0x001E_0001;
	const A_PRESS_WITH_ALT: isize = 0x201E_0001;

	fn typed(messages: &[(u32, usize, isize)]) -> String {
		let mut decoder = Decoder::default();
		messages
			.iter()
			.filter_map(|&(message, wparam, lparam)| decoder.observe(message, wparam, lparam))
			.collect()
	}

	#[test]
	fn alt_release_types_its_character() {
		assert_eq!(
			typed(&[
				(WM_KEYUP, 0x12, ALT_RELEASE),
				(WM_CHAR, 0x2014, ALT_RELEASE),
				(WM_KEYUP, 0x12, RIGHT_ALT_RELEASE),
				(WM_CHAR, 0xB0, RIGHT_ALT_RELEASE),
				// A character outside the basic plane is two UTF-16 halves.
				(WM_CHAR, 0xD83D, ALT_RELEASE),
				(WM_CHAR, 0xDE00, ALT_RELEASE),
			]),
			"\u{2014}\u{B0}\u{1F600}"
		);
	}

	#[test]
	fn other_characters_are_left_alone() {
		assert_eq!(
			typed(&[
				(WM_CHAR, 0x61, A_PRESS),
				(WM_SYSCHAR, 0x61, A_PRESS_WITH_ALT),
				// Alt+013 is a carriage return, not text.
				(WM_CHAR, 0x0D, ALT_RELEASE),
			]),
			""
		);
	}
}
