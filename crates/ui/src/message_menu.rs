//! A message's action menu: what it offers and the one thing the reader picked from it.
use crate::{
	extensions_ui::{self, MenuAction},
	i18n,
	icons::Icon,
	menu::{self, Item},
	reactions,
};
use extensions::Placement;
use model::{Id, Message, ReactionEmoji, application_commands::Command};

/// The longest a message can be; nothing longer is read aloud.
pub(super) const MAX_SPOKEN_CHARS: usize = 4000;

/// Everything the menu needs to know about its message; rows the reader may not use are left out.
#[derive(Default)]
pub(super) struct Offer<'a> {
	/// Quick reactions with whether each is already mine and whether it toggles now.
	pub quick: Vec<(&'static str, bool, bool)>,
	pub can_react: bool,
	pub link: Option<&'a str>,
	pub extensions: &'a [MenuAction],
	/// The first reaction, while the people behind the reactions can be listed.
	pub reactions: Option<ReactionEmoji>,
	pub own: bool,
	pub can_reply: bool,
	pub can_forward: bool,
	pub can_thread: bool,
	pub can_edit: bool,
	pub can_delete: bool,
	pub can_clear_embeds: bool,
	/// Whether pinning is allowed here, and whether the message is pinned already.
	pub pin: (bool, bool),
	pub can_mark_read: bool,
	pub can_mark_unread: bool,
	pub can_speak: bool,
	pub can_translate: bool,
	pub commands: Vec<Command>,
	/// Whether the application command catalog is loading, and whether a retry would help.
	pub catalog: (bool, bool),
}

pub(super) enum Choice {
	/// Toggle one of [`Offer::quick`]; the flag is whether it was already mine.
	React(&'static str, bool),
	AddReaction,
	Reactions(ReactionEmoji),
	Edit,
	Reply,
	Forward,
	Thread,
	Pin(bool),
	MarkRead,
	MarkUnread,
	Speak,
	Translate,
	/// Remove every embed; `true` skips the confirmation.
	ClearEmbeds(bool),
	Delete,
	Command(Id),
	Extension(MenuAction),
}

pub(super) fn show(popup: egui::Popup<'_>, message: &Message, offer: Offer<'_>) -> Option<Choice> {
	let copy_selection = crate::select::menu_copy(
		popup.ctx(),
		popup.get_id(),
		crate::select::has_selection(popup.ctx()),
	);
	menu::show(popup, |ui| rows(ui, message, offer, copy_selection))?.inner
}

fn rows(
	ui: &mut egui::Ui,
	message: &Message,
	offer: Offer<'_>,
	copy_selection: bool,
) -> Option<Choice> {
	let mut choice = None;
	let mut row = |ui: &mut egui::Ui, shown: bool, key: &str, icon: Icon, picked: Choice| {
		if shown && Item::key(key).icon(icon).pick(ui) {
			choice = Some(picked);
		}
	};
	let mut extension = extensions_ui::message_menu_group(ui, offer.extensions);
	let mut slot = |ui: &mut egui::Ui, place| {
		if let Some(action) = extensions_ui::message_menu_slot(ui, offer.extensions, place) {
			extension = Some(action);
		}
	};
	slot(ui, Placement::Top);
	menu::separator(ui);
	let mut quick = None;
	if !offer.quick.is_empty() {
		menu::flush(ui);
		ui.horizontal(|ui| {
			ui.spacing_mut().item_spacing.x = 8.0;
			let count = offer.quick.len() as f32;
			let width = (ui.available_width() - 8.0 * (count - 1.0)) / count;
			for (index, (text, mine, enabled)) in offer.quick.iter().enumerate() {
				let button = ui
					.push_id(("quick", index), |ui| {
						ui.add_enabled_ui(*enabled, |ui| {
							reactions::quick_tile(ui, text, *mine, egui::vec2(width, 44.0))
						})
						.inner
					})
					.inner;
				if button.clicked() {
					quick = Some(Choice::React(text, *mine));
					ui.close();
				}
			}
		});
		ui.add_space(6.0);
	}
	row(
		ui,
		offer.can_react,
		"message-menu-add-reaction",
		Icon::Smile,
		Choice::AddReaction,
	);
	if let Some(emoji) = offer.reactions {
		row(
			ui,
			true,
			"timeline-message-actions-view-reactions",
			Icon::People,
			Choice::Reactions(emoji),
		);
	}
	menu::separator(ui);
	row(
		ui,
		offer.own && offer.can_edit,
		"timeline-message-actions-edit-message",
		Icon::Pencil,
		Choice::Edit,
	);
	row(
		ui,
		offer.can_reply,
		"timeline-message-actions-reply",
		Icon::Reply,
		Choice::Reply,
	);
	row(
		ui,
		offer.can_forward,
		"timeline-message-actions-forward",
		Icon::Forward,
		Choice::Forward,
	);
	row(
		ui,
		offer.can_thread,
		"timeline-message-actions-create-thread",
		Icon::Threads,
		Choice::Thread,
	);
	menu::separator(ui);
	if copy_selection
		&& Item::key("timeline-message-actions-copy")
			.icon(Icon::Copy)
			.pick(ui)
	{
		crate::select::request_copy(ui.ctx());
	}
	if Item::key("message-menu-copy").icon(Icon::Copy).pick(ui) {
		ui.ctx().copy_text(i18n::message_text(message).into_owned());
	}
	row(
		ui,
		offer.can_translate,
		"timeline-message-actions-translate",
		Icon::Translate,
		Choice::Translate,
	);
	// Plugin entries placed after the copy entries, where Discord places Translate.
	slot(ui, Placement::AfterCopy);
	let (can_pin, pinned) = offer.pin;
	row(
		ui,
		can_pin,
		if pinned {
			"timeline-message-actions-unpin-message"
		} else {
			"timeline-message-actions-pin-message"
		},
		Icon::Pin,
		Choice::Pin(!pinned),
	);
	let mut command = None;
	if offer.commands.is_empty() {
		let (loading, retry) = offer.catalog;
		crate::user_menu::catalog_status(ui, message.channel, loading, retry);
	} else {
		// Context preparation requires a clean catalog: a partial,
		// invalidated, or failed one stays visible but unpickable, with
		// Refresh below it (same rule as the user menu).
		let (loading, retry) = offer.catalog;
		menu::apps(
			ui,
			Item::key("timeline-message-actions-apps").icon(Icon::Apps),
			&offer.commands,
			!loading && !retry,
			&mut |picked| command = Some(Choice::Command(picked.id)),
		);
		crate::user_menu::catalog_status(ui, message.channel, loading, retry);
	}
	row(
		ui,
		offer.can_mark_read,
		"timeline-message-actions-mark-read-through-here",
		Icon::Check,
		Choice::MarkRead,
	);
	row(
		ui,
		offer.can_mark_unread,
		"timeline-message-actions-mark-unread",
		Icon::MarkUnread,
		Choice::MarkUnread,
	);
	if let Some(link) = offer.link
		&& Item::key("timeline-message-actions-copy-message-link")
			.icon(Icon::Link)
			.pick(ui)
	{
		ui.ctx().copy_text(link.to_owned());
	}
	row(
		ui,
		offer.can_speak,
		"message-menu-speak",
		Icon::Speaker,
		Choice::Speak,
	);
	menu::separator(ui);
	slot(ui, Placement::Bottom);
	menu::separator(ui);
	if offer.own
		&& offer.can_clear_embeds
		&& !message.embeds.is_empty()
		&& !message.embeds_suppressed
	{
		let direct = ui.input(|input| input.modifiers.shift);
		row(
			ui,
			true,
			"timeline-message-actions-remove-all-embeds",
			Icon::Close,
			Choice::ClearEmbeds(direct),
		);
	}
	if offer.can_delete
		&& Item::key("timeline-message-actions-delete-message")
			.icon(Icon::Trash)
			.danger()
			.pick(ui)
	{
		choice = Some(Choice::Delete);
	}
	menu::separator(ui);
	crate::user_menu::copy_id_item(ui, "timeline-message-actions-copy-message-id", message.id);
	extension
		.map(Choice::Extension)
		.or(command)
		.or(quick)
		.or(choice)
}
