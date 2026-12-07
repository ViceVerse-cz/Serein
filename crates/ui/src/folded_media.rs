//! Chat media and link previews that the reader's preferences fold away. A folded item draws
//! as a row naming it, and nothing it would show is downloaded until the reader opens it.
use model::{Id, LinkMediaPreferences};
use std::collections::VecDeque;

const PREFERENCES: &str = "link-media-preferences";
const OPENED: &str = "link-media-opened";
/// Items opened this session, oldest forgotten first, so folding resumes for old messages.
const MAX_OPENED: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
	LinkPreview,
	LinkedMedia,
	Attachment,
}

/// One foldable item of a message: an embed group by its position, or an attachment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Item {
	Embed(usize),
	Attachment(Id),
}

#[derive(Clone, Default)]
struct Opened(VecDeque<(Id, Item)>);

/// Publishes this frame's preferences for [`folded`] to read; unpublished means all shown.
pub(crate) fn publish(ctx: &egui::Context, preferences: LinkMediaPreferences) {
	ctx.data_mut(|data| data.insert_temp(egui::Id::unique(PREFERENCES), preferences));
}

/// Whether `item` of `message` draws as a folded row instead of its media or card.
pub(crate) fn folded(ctx: &egui::Context, kind: Kind, message: Id, item: Item) -> bool {
	let preferences = ctx
		.data(|data| data.get_temp::<LinkMediaPreferences>(egui::Id::unique(PREFERENCES)))
		.unwrap_or_default();
	let shown = match kind {
		Kind::LinkPreview => preferences.link_previews,
		Kind::LinkedMedia => preferences.linked_media,
		Kind::Attachment => preferences.attachment_media,
	};
	!shown
		&& !ctx.data_mut(|data| {
			data.get_temp_mut_or_default::<Opened>(egui::Id::unique(OPENED))
				.0
				.contains(&(message, item))
		})
}

fn open(ctx: &egui::Context, message: Id, item: Item) {
	ctx.data_mut(|data| {
		let opened = &mut data
			.get_temp_mut_or_default::<Opened>(egui::Id::unique(OPENED))
			.0;
		if !opened.contains(&(message, item)) {
			if opened.len() == MAX_OPENED {
				opened.pop_front();
			}
			opened.push_back((message, item));
		}
	});
}

/// The folded row's button; opening draws the item from the next frame on.
pub(crate) fn open_button(ui: &mut egui::Ui, message: Id, item: Item) -> egui::Response {
	let button = ui.button(crate::i18n::translate("folded-media-show-preview"));
	if button.clicked() {
		open(ui.ctx(), message, item);
		ui.ctx().request_repaint();
	}
	button
}

/// The host of an `http(s)` address, for a folded row to name where it leads.
pub(crate) fn host(url: &str) -> Option<&str> {
	let rest = url
		.strip_prefix("https://")
		.or_else(|| url.strip_prefix("http://"))?;
	let authority = rest.split(['/', '?', '#']).next()?;
	let host = authority.rsplit('@').next()?;
	let host = host.split(':').next()?;
	(!host.is_empty()).then_some(host)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn opening_is_per_item_and_bounded_and_only_folds_hidden_kinds() {
		let ctx = egui::Context::default();
		let message = Id(1);
		let first = Item::Embed(0);
		assert!(
			!folded(&ctx, Kind::LinkPreview, message, first),
			"unpublished shows all"
		);
		publish(
			&ctx,
			LinkMediaPreferences {
				link_previews: false,
				linked_media: true,
				attachment_media: false,
			},
		);
		assert!(folded(&ctx, Kind::LinkPreview, message, first));
		assert!(!folded(&ctx, Kind::LinkedMedia, message, first));
		open(&ctx, message, first);
		assert!(!folded(&ctx, Kind::LinkPreview, message, first));
		assert!(folded(&ctx, Kind::LinkPreview, message, Item::Embed(1)));
		assert!(folded(&ctx, Kind::LinkPreview, Id(2), first));
		for id in 2..=MAX_OPENED as u64 + 1 {
			open(&ctx, Id(id), Item::Attachment(Id(id)));
		}
		assert!(
			folded(&ctx, Kind::LinkPreview, message, first),
			"the oldest opening is forgotten past the bound"
		);
		assert!(!folded(
			&ctx,
			Kind::Attachment,
			Id(MAX_OPENED as u64 + 1),
			Item::Attachment(Id(MAX_OPENED as u64 + 1))
		));
	}

	#[test]
	fn host_names_only_the_server() {
		// A deceptive user part must not pass for the destination.
		assert_eq!(
			host("https://example.org@evil.test:8443/a?b#c"),
			Some("evil.test")
		);
		assert_eq!(host("http://example.org"), Some("example.org"));
		assert_eq!(host("ftp://example.org/x"), None);
		assert_eq!(host("https:///path"), None);
	}
}
