//! Right-click menu for editable text: spelling, cut, copy, paste and select all, like Discord's.
use crate::icons::{self, Icon};
use egui::text::{CCursor, CCursorRange};

/// Composer-specific spellcheck context. Other text menus do not offer spelling changes.
pub(crate) struct ComposerSpelling<'a> {
	pub spelling: &'a mut crate::spelling::Spelling,
	pub content_limit: usize,
	pub allow_silent: bool,
}

fn correction_fits(
	text: &str,
	range: &std::ops::Range<usize>,
	correction: &str,
	content_limit: usize,
	allow_silent: bool,
) -> bool {
	let body_start = if allow_silent {
		text.len() - model::message_options::content(text).0.len()
	} else {
		0
	};
	// Keep the allowance only when the correction leaves the leading marker intact.
	let start = if range.start >= body_start {
		body_start
	} else {
		0
	};
	text[start..range.start].chars().count()
		+ correction.chars().count()
		+ text[range.end..].chars().count()
		<= content_limit
}

fn refocus_id(id: egui::Id) -> egui::Id {
	id.with("text-menu-refocus")
}

fn menu_fields_curr_id() -> egui::Id {
	egui::Id::unique("text-menu-fields-curr")
}

fn held_opener_id() -> egui::Id {
	egui::Id::unique("text-menu-held-opener")
}

/// Marks `id` as a field whose text menu is shown this frame, so a later frame's opener for it
/// can be kept away from unrelated shortcuts before the field renders.
pub(crate) fn mark_field(ctx: &egui::Context, id: egui::Id) {
	ctx.data_mut(|data| {
		let mut fields = data
			.get_temp::<Vec<egui::Id>>(menu_fields_curr_id())
			.unwrap_or_default();
		if !fields.contains(&id) && fields.len() < 32 {
			fields.push(id);
			data.insert_temp(menu_fields_curr_id(), fields);
		}
	});
}

/// Starts a frame: when one of the fields with a text menu holds focus, holds this frame's
/// opener out of input while shortcut handlers run. A shortcut bound to the opener must not
/// consume it before the focused field's text menu runs.
pub(crate) fn begin_frame(ctx: &egui::Context, focused: Option<egui::Id>) {
	let fields = ctx.data(|data| {
		data.get_temp::<Vec<egui::Id>>(menu_fields_curr_id())
			.unwrap_or_default()
	});
	if focused.is_some_and(|id| fields.contains(&id)) {
		hold_opener(ctx);
	}
}

fn hold_opener(ctx: &egui::Context) {
	if !ctx.input(menu_key_pressed) {
		return;
	}
	let mut held = Vec::new();
	ctx.input_mut(|input| {
		input.events.retain(|event| {
			if menu_key_event(event) {
				held.push(event.clone());
				false
			} else {
				true
			}
		});
	});
	if !held.is_empty() {
		ctx.data_mut(|data| {
			data.insert_temp(opener_held_id(), true);
			data.insert_temp(held_opener_id(), held);
		});
	}
}

fn opener_held_id() -> egui::Id {
	egui::Id::unique("text-menu-opener-held")
}

/// Whether this frame's menu opener is being held for a focused text field.
pub(crate) fn opener_held(ctx: &egui::Context) -> bool {
	ctx.data(|data| data.get_temp::<bool>(opener_held_id()).unwrap_or(false))
}

/// Whether the focused text field's menu owns this frame's keys.
pub(crate) fn menu_opening(ctx: &egui::Context) -> bool {
	opener_held(ctx) || ctx.input(menu_key_pressed)
}

/// Puts a held opener back into input before the focused field renders its text menu.
pub(crate) fn restore_opener(ctx: &egui::Context) {
	if !opener_held(ctx) {
		return;
	}
	ctx.data_mut(|data| data.remove_temp::<bool>(opener_held_id()));
	let Some(events) = ctx.data_mut(|data| data.remove_temp::<Vec<egui::Event>>(held_opener_id()))
	else {
		return;
	};
	ctx.input_mut(|input| input.events.extend(events));
}

/// The Menu key, or Shift+F10 where there is none, opens the focused field's menu at the caret.
/// Repeat presses from a held key do not count, so holding the key cannot reopen the menu
/// or steal focus back to its first row.
pub(crate) fn menu_key_event(event: &egui::Event) -> bool {
	matches!(event, egui::Event::Key { key: egui::Key::Menu, pressed: true, repeat: false, modifiers, .. } if modifiers.is_none())
		|| matches!(event, egui::Event::Key { key: egui::Key::F10, pressed: true, repeat: false, modifiers, .. } if modifiers.shift_only())
}

pub(crate) fn menu_key_pressed(input: &egui::InputState) -> bool {
	input.events.iter().any(menu_key_event)
}

/// Whether the menu key opens the text menu of the field `response` this frame.
pub(crate) fn opens_from_keyboard(response: &egui::Response) -> bool {
	response.has_focus() && !response.context_menu_opened() && response.ctx.input(menu_key_pressed)
}

/// Whether the text menu of edit `id` takes this frame's Escape: it is open, or the menu key
/// was pressed for the field this frame. Escape handlers that run before the field is shown
/// check this. egui drops focus on Escape before the app runs, hence last frame's focus.
pub(crate) fn takes_escape(ctx: &egui::Context, id: egui::Id) -> bool {
	ctx.read_response(id)
		.is_some_and(|response| response.context_menu_opened())
		|| (ctx.memory(|memory| memory.has_focus(id) || memory.had_focus_last_frame(id))
			&& ctx.input(menu_key_pressed))
}

/// Focuses the first enabled row of a menu opened from the keyboard, so arrows and Enter work.
/// Pass `enabled` explicitly: a new popup's sizing pass reports every row as disabled.
pub(crate) fn focus_first(row: &egui::Response, enabled: bool, pending: &mut bool) {
	if enabled && std::mem::take(pending) {
		row.request_focus();
	}
}

/// Gives `id` focus back if closing its text menu asked for that. Call before any check that
/// depends on the field owning focus, and before showing the field again.
pub(crate) fn apply_refocus(ctx: &egui::Context, id: egui::Id) {
	if ctx
		.data_mut(|data| data.remove_temp::<bool>(refocus_id(id)))
		.is_some()
	{
		ctx.memory_mut(|memory| memory.request_focus(id));
	}
}

/// Call before showing the text edit `id`. Returns the selection a menu opening this frame keeps.
pub(crate) fn selection_for_menu(ctx: &egui::Context, id: egui::Id) -> Option<CCursorRange> {
	// The click on a menu item lands outside the field, which surrenders its focus that frame,
	// so the field takes focus back here, before it is shown again.
	apply_refocus(ctx, id);
	(ctx.input(|input| input.pointer.button_pressed(egui::PointerButton::Secondary))
		|| ctx
			.read_response(id)
			.is_some_and(|response| response.context_menu_opened()))
	.then(|| egui::TextEdit::load_state(ctx, id)?.cursor.char_range())
	.flatten()
	.filter(|range| !range.is_empty())
}

/// Shows the menu for the text edit `id` holding `text`. Cut and corrections mark the response
/// changed; Paste returns true so the caller can read the system clipboard, which also carries
/// files and images copied in other apps. Spell-checked edits pass `spelling`, whose rows come first.
pub(crate) fn show(
	response: &mut egui::Response,
	id: egui::Id,
	text: &mut String,
	paste_enabled: bool,
	selection: Option<CCursorRange>,
	caret_anchor: Option<egui::Pos2>,
	mut spelling: Option<ComposerSpelling<'_>>,
) -> bool {
	// TextEdit clears selections on secondary presses and when focus moves to the menu.
	if (response.contains_pointer() || response.context_menu_opened())
		&& let Some(selection) = selection
	{
		let mut state = egui::TextEdit::load_state(&response.ctx, id).unwrap_or_default();
		state.cursor.set_char_range(Some(selection));
		state.store(&response.ctx, id);
	}
	let mut paste = false;
	let mut changed = false;
	let ctx = response.ctx.clone();
	mark_field(&ctx, id);
	let popup = egui::Popup::default_response_id(response);
	let caret = popup.with("caret");
	let mut keyboard = opens_from_keyboard(response);
	if keyboard {
		ctx.input_mut(|input| {
			input.consume_key(egui::Modifiers::NONE, egui::Key::Menu);
			input.consume_key(egui::Modifiers::SHIFT, egui::Key::F10);
		});
		let at = caret_anchor
			.or_else(|| ctx.output(|output| output.ime.map(|ime| ime.cursor_rect.left_bottom())))
			.unwrap_or(response.rect.left_bottom());
		ctx.data_mut(|data| data.insert_temp(caret, at));
		egui::Popup::open_id(&ctx, popup);
	} else if response.secondary_clicked() || !egui::Popup::is_id_open(&ctx, popup) {
		ctx.data_mut(|data| data.remove_temp::<egui::Pos2>(caret));
	}
	// Escape closes the menu and drops focus; give it back to the field. Menu and Escape in one
	// frame open no menu, but egui has already dropped the focus too.
	let escape = ctx.input(|input| input.key_pressed(egui::Key::Escape));
	if escape && egui::Popup::is_id_open(&ctx, popup) {
		ctx.data_mut(|data| data.insert_temp(refocus_id(id), true));
	} else if escape
		&& ctx.input(menu_key_pressed)
		&& ctx.memory(|memory| memory.had_focus_last_frame(id))
	{
		ctx.memory_mut(|memory| memory.request_focus(id));
	}
	let menu = egui::Popup::context_menu(response).frame(crate::design::menu_frame_for(&ctx));
	let menu = match ctx.data(|data| data.get_temp::<egui::Pos2>(caret)) {
		Some(at) => menu.at_position(at),
		None => menu,
	};
	menu.show(|ui| {
		crate::design::menu_scroll(ui, |ui| {
			let mut state = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
			let selected = state
				.cursor
				.char_range()
				.map(|range| {
					let [start, end] = range.sorted_cursors();
					byte(text, start.index.0)..byte(text, end.index.0)
				})
				.filter(|range| !range.is_empty());
			let refocus = |ui: &mut egui::Ui| {
				ctx.memory_mut(|memory| memory.request_focus(id));
				ctx.data_mut(|data| data.insert_temp(refocus_id(id), true));
				ui.close();
			};
			if let Some(spelling) = spelling.as_mut()
				&& let Some((range, correction)) =
					spelling
						.spelling
						.menu(ui, id, text, &mut keyboard, |range, correction| {
							correction_fits(
								text,
								range,
								correction,
								spelling.content_limit,
								spelling.allow_silent,
							)
						}) {
				let caret = text[..range.start].chars().count() + correction.chars().count();
				text.replace_range(range, &correction);
				changed = true;
				state
					.cursor
					.set_char_range(Some(CCursorRange::one(CCursor::new(caret))));
				state.clone().store(&ctx, id);
				refocus(ui);
				return;
			}
			// A spelling row that closes the menu without an edit, such as Add to dictionary.
			if ui.will_parent_close() {
				refocus(ui);
				return;
			}
			// The glyph follows the row's text colour, so it dims when disabled.
			let mut item = |ui: &mut egui::Ui, icon: Icon, key: &str, enabled: bool| {
				let button = crate::design::menu_finish(
					ui,
					egui::Button::new((
						egui::Atom::paint(egui::Vec2::splat(16.0), move |ui, args| {
							icons::paint(ui.painter(), icon, args.rect, args.fallback_text_color);
						}),
						crate::design::menu_text(
							ui,
							&crate::i18n::translate(key),
							crate::design::palette(ui).text,
						),
					)),
				);
				let response = ui.add_enabled(enabled, button);
				focus_first(&response, enabled, &mut keyboard);
				response.clicked()
			};
			if item(ui, Icon::Cut, "text-menu-cut", selected.is_some())
				&& let Some(range) = selected.clone()
			{
				ctx.copy_text(text[range.clone()].to_owned());
				let start = text[..range.start].chars().count();
				text.replace_range(range, "");
				changed = true;
				state
					.cursor
					.set_char_range(Some(CCursorRange::one(CCursor::new(start))));
				state.clone().store(&ctx, id);
				refocus(ui);
			}
			if item(ui, Icon::Copy, "text-menu-copy", selected.is_some())
				&& let Some(range) = selected.clone()
			{
				ctx.copy_text(text[range].to_owned());
				refocus(ui);
			}
			if item(ui, Icon::Paste, "text-menu-paste", paste_enabled) {
				paste = true;
				refocus(ui);
			}
			ui.separator();
			if item(
				ui,
				Icon::SelectAll,
				"text-menu-select-all",
				!text.is_empty(),
			) {
				state.cursor.set_char_range(Some(CCursorRange::two(
					CCursor::new(0),
					CCursor::end_of_str(text),
				)));
				state.clone().store(&ctx, id);
				refocus(ui);
			}
		});
	});
	if changed {
		response.mark_changed();
	}
	paste
}

fn byte(text: &str, chars: usize) -> usize {
	text.char_indices()
		.nth(chars)
		.map_or(text.len(), |(index, _)| index)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn corrections_respect_the_send_limit_and_recognize_only_a_real_silent_marker() {
		assert!(correction_fits("ăxx", &(2..4), "éa", 3, true));
		assert!(!correction_fits("ăxx", &(2..4), "éaa", 3, true));
		assert!(correction_fits("@silent xx", &(8..10), "xyz", 3, true));
		assert!(!correction_fits("@silent xx", &(8..10), "xyz", 3, false));
		assert!(!correction_fits("@silnt xx", &(7..9), "xyz", 3, true));
	}
}
