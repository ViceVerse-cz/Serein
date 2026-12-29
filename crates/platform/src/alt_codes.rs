//! Characters typed as Windows Alt codes: Alt held, digits on the keypad, Alt released.
//!
//! Windows converts the code itself and posts the character when Alt is released. winit 0.30
//! reads a `WM_CHAR` only as the text of the key press before it, so it drops that one.
use std::{cell::RefCell, rc::Rc};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_MENU;
use windows::Win32::UI::WindowsAndMessaging::{MSG, WM_CHAR, WM_KEYUP, WM_SYSKEYUP};
use winit::event_loop::EventLoopBuilder;
use winit::platform::windows::EventLoopBuilderExtWindows;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

/// Far more characters than anyone types between two frames.
const MAX_PENDING: usize = 64;

/// A character an Alt code typed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Typed {
	pub character: char,
	/// How often Alt was released after the release that typed this character.
	pub releases_since: usize,
}

/// Collects the Alt code characters of one window until its next frame takes them.
#[derive(Clone, Default)]
pub struct AltCodes(Rc<RefCell<Input>>);

#[derive(Default)]
struct Input {
	target: Option<Target>,
	decoder: Decoder,
	typed: Vec<Typed>,
}

struct Target {
	hwnd: isize,
	wake: Box<dyn Fn()>,
}

impl AltCodes {
	/// Reads the event loop's messages before winit does. Nothing is collected until `attach`.
	#[allow(unsafe_code)]
	pub fn install<T>(&self, builder: &mut EventLoopBuilder<T>) {
		let input = self.0.clone();
		builder.with_msg_hook(move |message| {
			// SAFETY: winit passes a pointer to the MSG it just read, valid for this call.
			let message = unsafe { &*message.cast::<MSG>() };
			input.borrow_mut().take_message(message)
		});
	}

	/// Collects the characters typed into `window`, calling `wake` for each.
	pub fn attach(&self, window: &Window, wake: impl Fn() + 'static) {
		let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|h| h.as_raw()) else {
			return;
		};
		self.0.borrow_mut().target = Some(Target {
			hwnd: handle.hwnd.get(),
			wake: Box::new(wake),
		});
	}

	/// The characters typed since the last call, oldest first.
	pub fn take(&self) -> Vec<Typed> {
		std::mem::take(&mut self.0.borrow_mut().typed)
	}
}

impl Input {
	/// Whether the message was an Alt code's character. It is then kept from winit, so a
	/// version that does report it cannot type it twice.
	fn take_message(&mut self, message: &MSG) -> bool {
		let Some(target) = &self.target else {
			return false;
		};
		if message.hwnd.0 as isize != target.hwnd {
			return false;
		}
		if matches!(message.message, WM_KEYUP | WM_SYSKEYUP)
			&& message.wParam.0 == usize::from(VK_MENU.0)
		{
			for typed in &mut self.typed {
				typed.releases_since += 1;
			}
			return false;
		}
		let Some(character) =
			self.decoder
				.observe(message.message, message.wParam.0, message.lParam.0)
		else {
			return false;
		};
		if self.typed.len() < MAX_PENDING {
			self.typed.push(Typed {
				character,
				releases_since: 0,
			});
		}
		(target.wake)();
		true
	}
}

/// Picks the characters of Alt codes out of one window's queued messages.
#[derive(Default)]
struct Decoder {
	/// The first half of a character outside the basic plane.
	high: Option<u16>,
}

impl Decoder {
	/// Feeds the next message; returns the character it completes, if any.
	fn observe(&mut self, message: u32, wparam: usize, lparam: isize) -> Option<char> {
		if message != WM_CHAR || !from_alt_release(lparam) {
			return None;
		}
		let unit = wparam as u16;
		let high = self.high.take();
		if (0xD800..0xDC00).contains(&unit) {
			self.high = Some(unit);
			return None;
		}
		char::decode_utf16(high.into_iter().chain([unit]))
			.last()?
			.ok()
			.filter(|character| !character.is_control())
	}
}

/// A character carries the `lParam` of the key message it came from. Ordinary ones come from a
/// key press; only an Alt code's comes from a release, that of Alt (either side).
fn from_alt_release(lparam: isize) -> bool {
	const ALT_SCAN_CODE: u32 = 0x38;
	let flags = lparam as u32;
	flags >> 31 == 1 && (flags >> 16) & 0xFF == ALT_SCAN_CODE
}

#[cfg(test)]
mod tests {
	use super::{Decoder, Input, Target, Typed};
	use windows::Win32::Foundation::{LPARAM, WPARAM};
	use windows::Win32::UI::WindowsAndMessaging::{MSG, WM_CHAR, WM_KEYUP, WM_SYSCHAR};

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
	fn characters_count_the_alt_releases_after_them() {
		let mut input = Input {
			target: Some(Target {
				hwnd: 0,
				wake: Box::new(|| {}),
			}),
			..Default::default()
		};
		for (message, wparam) in [
			(WM_KEYUP, 0x12),
			(WM_CHAR, 0x2014),
			(WM_KEYUP, 0x12),
			(WM_CHAR, 0xB0),
		] {
			input.take_message(&MSG {
				message,
				wParam: WPARAM(wparam),
				lParam: LPARAM(ALT_RELEASE),
				..Default::default()
			});
		}
		let typed = |character, releases_since| Typed {
			character,
			releases_since,
		};
		assert_eq!(input.typed, [typed('\u{2014}', 1), typed('\u{B0}', 0)]);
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
