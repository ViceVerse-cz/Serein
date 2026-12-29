//! Puts characters typed as Windows Alt codes among a frame's other input.
use eframe::egui::{Event, Key};
use platform::alt_codes::Typed;

/// Adds each character right after the release of Alt that typed it. Counting releases from the
/// end finds that one; when it is not here, an earlier frame had it and all of this came later.
pub fn insert(events: &mut Vec<Event>, typed: Vec<Typed>) {
	for typed in typed.into_iter().rev() {
		let release = events
			.iter()
			.enumerate()
			.rev()
			.filter(|(_, event)| is_alt_release(event))
			.map(|(index, _)| index)
			.nth(typed.releases_since);
		let place = release.map_or(0, |index| index + 1);
		events.insert(place, Event::Text(typed.character.into()));
	}
}

fn is_alt_release(event: &Event) -> bool {
	matches!(
		event,
		Event::Key {
			key: Key::AltLeft | Key::AltRight,
			pressed: false,
			..
		}
	)
}

#[cfg(test)]
mod tests {
	use super::insert;
	use eframe::egui::{Event, Key, Modifiers};
	use platform::alt_codes::Typed;

	/// The order of `events` with the characters in it: `^` is a release of Alt, `<` a
	/// Backspace, anything else is text.
	fn order(events: &str, typed: &[(char, usize)]) -> String {
		let key = |key, pressed| Event::Key {
			key,
			physical_key: Some(key),
			pressed,
			repeat: false,
			modifiers: Modifiers::NONE,
		};
		let mut events: Vec<Event> = events
			.chars()
			.map(|event| match event {
				'^' => key(Key::AltLeft, false),
				'<' => key(Key::Backspace, true),
				text => Event::Text(text.into()),
			})
			.collect();
		let typed = typed
			.iter()
			.map(|&(character, releases_since)| Typed {
				character,
				releases_since,
			})
			.collect();
		insert(&mut events, typed);
		events
			.iter()
			.map(|event| match event {
				Event::Key {
					key: Key::AltLeft, ..
				} => "^",
				Event::Key { .. } => "<",
				Event::Text(text) => text.as_str(),
				_ => "?",
			})
			.collect()
	}

	#[test]
	fn characters_keep_their_place_among_other_keys() {
		assert_eq!(order("x^a<", &[('\u{2014}', 0)]), "x^\u{2014}a<");
		// Two codes, then Alt released once more by a shortcut.
		assert_eq!(
			order("^a^b^c", &[('\u{2014}', 2), ('\u{B0}', 1)]),
			"^\u{2014}a^\u{B0}b^c"
		);
		// The release was in the frame before, so everything here came later.
		assert_eq!(order("a<", &[('\u{2014}', 0)]), "\u{2014}a<");
	}
}
