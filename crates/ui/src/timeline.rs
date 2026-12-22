use crate::design::LazyHover;
use crate::markdown::{FormatCache, Formatted, discord_url};
use client_core::State;
use egui::RichText;
use model::{Id, Message};
use std::{
	collections::{BTreeMap, BTreeSet, HashMap},
	hash::{DefaultHasher, Hash, Hasher},
};

#[derive(Clone, Copy)]
enum TargetReveal {
	StayIfVisible,
	Center,
}

const REVEAL_SCROLL_SECS: f32 = 0.3;
/// Smooth return to the live edge from the jump-to-present control.
const PRESENT_SCROLL_SECS: f32 = 0.32;
/// Screens of history a reader must leave behind before the control appears.
const PRESENT_CONTROL_SCREENS: f32 = 6.0;

#[derive(Clone, Copy)]
struct RevealScroll {
	/// The message to center, or the conversation's top.
	target: Option<Id>,
	from: f32,
	elapsed: f32,
}

#[derive(Default)]
pub struct TimelineView {
	polls: crate::polls::Cards,
	pub(super) poll_action: Option<(Id, client_core::polls::Action)>,
	pub(super) forward_request: Option<Id>,
	pub(super) context_request: Option<(Id, Id, Id)>,
	pub(super) context_catalog_request: Option<Id>,
	pub(super) sticker_request: Option<Id>,
	pub(super) browse_sticker: Option<model::Sticker>,
	pub(super) component_viewing: Option<(Id, u64)>,
	pub(super) components: crate::components::Components,
	pub(super) component_action: Option<crate::components::Action>,
	/// A private command response the reader dismissed this frame.
	pub(super) dismiss_ephemeral: Option<Id>,
	pub(super) extension_actions: std::sync::Arc<Vec<crate::extensions_ui::MenuAction>>,
	pub(super) extension_request: Option<(
		crate::extensions_ui::MenuAction,
		String,
		crate::extensions_ui::MessageTarget,
	)>,
	pub(super) alternatives: std::sync::Arc<BTreeMap<Id, crate::extensions_ui::AlternativeView>>,
	alternatives_measured: std::sync::Arc<BTreeMap<Id, crate::extensions_ui::AlternativeView>>,
	pub(super) alternative_toggle: Option<Id>,
	pub(super) observe_shown: bool,
	pub(super) shown: Vec<Id>,
	/// Eligible visible rows skipped before `shown` starts filling, so a viewport with more
	/// rows than one frame reports is covered over successive frames.
	shown_offset: usize,
	shown_visible: usize,
	pub(super) user_action: Option<crate::user_menu::Action>,
	pub(super) restore_pending: Option<String>,
	/// A failed own row the reader dismissed this frame.
	pub(super) dismiss_pending: Option<String>,
	pub(super) cancel_upload: bool,
	pending_heights: BTreeMap<String, f32>,
	pub(super) hide_media_links: bool,
	pub(super) instant_scrolling: bool,
	applied_hide_media_links: bool,
	pub(super) hide_blocked_messages: bool,
	pub(super) hide_ignored_messages: bool,
	/// Compact rows narrow the body beside a tagged name, so toggling re-measures rows.
	pub(super) hide_server_tags: bool,
	applied_hide_server_tags: bool,
	applied_hide_blocked_messages: bool,
	applied_hide_ignored_messages: bool,
	pub(super) compact_messages: bool,
	applied_compact_messages: bool,
	/// Author rows may show the account username beside or instead of the display name.
	pub(super) username_display: model::UsernameDisplay,
	applied_username_display: model::UsernameDisplay,
	/// Author rows may show the author's active device kinds.
	pub(super) show_device_indicator: bool,
	applied_show_device_indicator: bool,
	pub(super) spoiler_media_style: model::SpoilerMediaStyle,
	applied_spoiler_media_style: model::SpoilerMediaStyle,
	pub(super) gif_favorite: Option<model::Gif>,
	pub(super) invite_requests: Vec<String>,
	pub(super) invite_action: Option<crate::invites::Action>,
	pub(super) edit_started: bool,
	pub(super) reply_started: bool,
	pub(super) quick_delete: Option<(Id, Id)>,
	pub(super) clear_embeds: Option<(Id, Id)>,
	pub(super) clear_embeds_direct: Option<(Id, Id)>,
	pub(super) channel_reference: Option<Id>,
	pub(super) channel_reference_load: Option<Id>,
	pub(super) pending_channel_reference: Option<Id>,
	pub(super) reply_target: Option<Id>,
	pending_reveal: Option<TargetReveal>,
	reveal_scroll: Option<RevealScroll>,
	/// The view rests on the conversation's top because of a jump to the start, so a thread
	/// starter that joins the rows later shows from its top. Any other movement ends it.
	start_pinned: bool,
	/// Animated return to the live edge: offset it started from and elapsed seconds.
	present_scroll: Option<(f32, f32)>,
	/// Where the jump-to-present control was painted this frame, for hit tests in tests.
	pub(super) present_control: Option<egui::Rect>,
	highlighted: Option<(Id, f64)>,
	target_browsing: bool,
	hold_read_ack: bool,
	initial_read_checked: bool,
	pub(super) unread_jump: bool,
	pub(super) load_newer: bool,
	/// The loaded window does not fill the view; fetch newer messages without leaving it.
	pub(super) fill_newer: bool,
	pub(super) mark_read: Option<Id>,
	pub(super) mark_unread: Option<Id>,
	pub(super) auto_read_attempt: Option<Id>,
	at_current_latest: bool,
	/// The last rendered frame placed the viewport within the three-point bottom tolerance.
	at_bottom: bool,
	/// The last rendered frame passed the settled-arrival gate for the newest message.
	settled_arrival: bool,
	/// The unread banner was raised during this visit; it stays until the reader leaves.
	unread_session: bool,
	/// Newest live-edge message the reader had on screen at the bottom during this visit.
	seen_latest: Option<Id>,
	/// Channel left this frame and the message to acknowledge there.
	pub(super) leave_read: Option<(Id, Id)>,
	/// The reader dismissed the unread banner while this was the channel's latest message.
	unread_dismissed: Option<Option<Id>>,
	/// The reader scrolled down to the live edge; the banner goes once the latest message shows.
	dismiss_on_arrival: bool,
	/// The unread banner was on screen last pass.
	unread_shown: bool,
	/// The unread banner asked to acknowledge this channel up to its latest message.
	/// Channels waiting for a read acknowledgement (banner button or Escape) with the latest
	/// message each had when it was asked for, oldest first. A read already in flight defers
	/// them, so they are kept, deduplicated, and drained in order; at `MARK_READ_QUEUE` entries
	/// the oldest is dropped. Later arrivals are never acknowledged by an earlier request.
	pub(super) mark_channel_reads: Vec<(Id, Id)>,
	/// Escape asked to return to the present in this channel; the next paint decides how far.
	pub(super) present_requested: Option<Id>,
	pub(super) reaction_picker: Option<(Id, egui::Rect, egui::Id)>,
	pub(super) reaction: Option<(Id, Option<model::ReactionEmoji>)>,
	pub(super) reaction_users: Option<(Id, model::ReactionEmoji, bool)>,
	/// Hover-bar reactions, most used first; `None` uses the defaults.
	pub(super) quick_reactions: Option<[&'static str; 3]>,
	/// Explicit preset for the double-click gesture; `None` disables it.
	pub(super) double_click_reaction: Option<&'static str>,
	/// A quick reaction the reader added this frame, for the usage ranking.
	pub(super) quick_reaction_used: Option<&'static str>,
	/// Requested pin change: channel, message, pinned.
	pub(super) pin_request: Option<(Id, Id, bool)>,
	/// Requested new thread: parent channel and the message that starts it.
	pub(super) thread_request: Option<(Id, Id)>,
	/// Starter message of the first visible thread card whose latest message is unknown.
	pub(super) thread_preview_request: Option<Id>,
	/// Channel whose Threads dialog a system row asked to open.
	pub(super) threads_request: Option<Id>,
	/// The starter message shown as a pseudo-row at the top of an exhausted thread.
	starter_row: Option<Id>,
	/// Whether the direct-message introduction leads the rows of an exhausted conversation.
	intro_row: bool,
	/// Whether a placeholder for the pending older page leads the rows.
	older_row: bool,
	suppressed_deleted_highlight: BTreeSet<Id>,
	pub(super) remove_preserved: Option<Id>,
	toolbar: Option<(Id, egui::Rect)>,
	/// The message row the pointer was over last pass; its author's name style shows.
	name_hover: Option<Id>,
	copy_feedback: Option<(egui::Id, f64)>,
	heights: BTreeMap<Id, (u64, f32)>,
	/// Each row's layout key at the last rebuild. Unlike `heights`, a zoom keeps it, so a
	/// selection kept out of view always learns which rows changed.
	row_keys: HashMap<Id, u64>,
	/// Selection orders of the pending rows last shown.
	pending_orders: Vec<u64>,
	// Heights can remain resize estimates; only these bounded active-row IDs were
	// measured with the current dimensions and state revision.
	measured_rows: BTreeSet<Id>,
	#[cfg(test)]
	leading_rendered: usize,
	pub(super) reflow_frames: u64,
	pub(super) consecutive_reflows: u64,
	width: f32,
	rows: Vec<(Id, f32)>,
	revision: u64,
	layout_fingerprint: u64,
	/// Whether the last layout left out blocked users' messages.
	hidden_blocked: bool,
	/// Relationship view the last layout filtered with; pending blocks change it too.
	relationship_view: u64,
	/// Folded rows of the last layout by their first message; bounded by `rows`.
	folds: HashMap<Id, Fold>,
	/// Message IDs whose folded run the reader opened this visit; at most `EXPANDED_FOLDS`.
	/// A channel switch resets the view and so closes every run again. Oldest opened first.
	expanded_folds: Vec<Id>,
	/// A run opened or closed since the last layout.
	folds_dirty: bool,
	channel: Option<Id>,
	anchor: Option<(Id, f32)>,
	scroll_offset: f32,
	following: bool,
	/// The reader scrolled up from the live edge and has not returned toward it since.
	left_live_edge: bool,
	/// The timeline's own scroll area, to tell its wheel input from a nested embed's.
	scroll_id: Option<egui::Id>,
	formatted: FormatCache,
	pending_formatted: FormatCache,
	// A fingerprint of the revealed content prevents a reload that resets model revisions from
	// revealing edits, without cloning payloads. Pruned with the active window: at most 500 records.
	revealed: BTreeMap<Id, Revealed>,
	pub(super) viewing: Option<(Id, Id)>,
	pub(super) embed_viewing: Option<(Id, u64, model::Attachment)>,
	/// Fixture-only: viewer to open once its message has arrived in the timeline.
	pending_viewer: Option<(Id, Id)>,
	pub(super) download: crate::attachments::DownloadUi,
	pub(super) audio: crate::audio::AudioUi,
	pub(super) video: crate::video::VideoUi,
	pub(super) opening: Option<String>,
	pub(super) browser_opening: Option<String>,
	/// The translation link whose message text was cut to fit. It applies only while it is
	/// still the pending `browser_opening`, so any other link that replaces it drops the notice.
	pub(super) truncated_translation: Option<String>,
	/// Row whose menu Shift+F10 opened; it stays anchored to the row until it closes, even
	/// after Shift is released and the More button returns.
	keyboard_menu_row: Option<Id>,
	text_size: f32,
	font_revision: (usize, usize, u32),
	scale: f32,
	pub(super) load_older: bool,
	pub(super) latest: bool,
	pub(super) visible_authors: Vec<Id>,
	jump: bool,
	unread_boundary: Option<Id>,
}
struct Revealed {
	/// Fingerprint of the content, embeds and attachments that were revealed.
	content: u64,
	text: u32,
	media: bool,
	/// Individually revealed spoiler attachments (bounded by `model::MAX_ATTACHMENTS`).
	attachments: Vec<Id>,
}
impl Revealed {
	fn fingerprint(message: &Message) -> u64 {
		let mut hasher = DefaultHasher::new();
		message.content.hash(&mut hasher);
		message.embeds.hash(&mut hasher);
		message.attachments.hash(&mut hasher);
		hasher.finish()
	}
	#[cfg(test)]
	fn new(message: &Message, text: u32, media: bool) -> Self {
		Self::with_attachments(message, text, media, Vec::new())
	}
	fn with_attachments(message: &Message, text: u32, media: bool, attachments: Vec<Id>) -> Self {
		Self {
			content: Self::fingerprint(message),
			text,
			media,
			attachments,
		}
	}
	fn matches(&self, message: &Message) -> bool {
		self.content == Self::fingerprint(message)
	}
	fn attachment_revealed(&self, attachment_id: Id) -> bool {
		self.media || self.attachments.contains(&attachment_id)
	}
}
pub fn visible_range(rows: &[(Id, f32)], min: f32, max: f32) -> (usize, usize, f32) {
	let mut top = 0.0;
	let mut first = 0;
	while first < rows.len() && top + rows[first].1 <= min {
		top += rows[first].1;
		first += 1;
	}
	let mut end = first;
	let mut bottom = top;
	while end < rows.len() && bottom < max {
		bottom += rows[end].1;
		end += 1;
	}
	(first, end, top)
}
fn channel_welcome(ui: &mut egui::Ui, channel: &model::Channel, height: f32) {
	let colors = crate::design::palette(ui);
	let width = (ui.available_width() - 32.0).max(1.0);
	let heading = egui::WidgetText::from(
		crate::design::semibold(
			ui,
			crate::i18n::translate_args(
				"timeline-channel-welcome-title",
				&[("channel", &channel.name)],
			),
			28.0,
		)
		.color(colors.text_strong),
	)
	.into_galley(
		ui,
		Some(egui::TextWrapMode::Wrap),
		width,
		egui::TextStyle::Heading,
	);
	let description = egui::WidgetText::from(
		RichText::new(crate::i18n::translate(
			"timeline-channel-welcome-this-is-the-beginning-of-the-conversation",
		))
		.color(colors.muted),
	)
	.into_galley(
		ui,
		Some(egui::TextWrapMode::Wrap),
		width,
		egui::TextStyle::Body,
	);
	// Scroll contents have unbounded available height. Use the finite viewport and
	// measured, wrapped text so short channels sit above the composer at every width.
	let content_height = 32.0 + 64.0 + 16.0 + heading.size().y + 8.0 + description.size().y;
	ui.add_space((height - content_height).max(0.0));
	egui::Frame::NONE
		.inner_margin(egui::Margin::same(16))
		.show(ui, |ui| {
			let (badge, _) = ui.allocate_exact_size(egui::Vec2::splat(64.0), egui::Sense::hover());
			ui.painter()
				.circle_filled(badge.center(), 32.0, colors.raised);
			crate::icons::paint(
				ui.painter(),
				match channel.kind {
					5 => crate::icons::Icon::Megaphone,
					10..=12 => crate::icons::Icon::Thread,
					_ => crate::icons::Icon::Hash,
				},
				badge.shrink(14.0),
				colors.text_strong,
			);
			ui.add_space(16.0);
			ui.add(egui::Label::new(heading));
			ui.add_space(8.0);
			ui.add(egui::Label::new(description));
		});
}

/// Placeholder rows standing in for a pending older page.
const OLDER_ROWS: usize = 2;
/// Most visible rows reported to message-alternative providers per frame.
const MAX_SHOWN_ROWS: usize = 64;
fn loading_messages(ui: &mut egui::Ui, compact: bool) {
	let height = ui.available_height().max(0.0);
	let pitch = placeholder_pitch(compact);
	// A partial last row fills the view; the region stops at `height` and clips it, so it never
	// paints over the composer below.
	let count = ((height.max(pitch) / pitch).ceil() as usize).min(crate::skeleton::MAX_ITEMS);
	placeholder_messages(
		ui,
		&crate::i18n::translate("timeline-loading-messages-loading-messages"),
		compact,
		count,
		Some(height),
	);
}
/// Height of one [`placeholder_messages`] row.
fn placeholder_pitch(compact: bool) -> f32 {
	if compact { 28.0 } else { 68.0 }
}
/// `count` placeholder conversation rows: cozy (40px avatar, name, two lines) or compact (one
/// line, no avatar). `height` caps the region; rows beyond it are clipped.
fn placeholder_messages(
	ui: &mut egui::Ui,
	label: &str,
	compact: bool,
	count: usize,
	height: Option<f32>,
) -> egui::Response {
	use crate::skeleton::{bar, circle, width_factor};
	use egui::{pos2, vec2};
	let pitch = placeholder_pitch(compact);
	let width = ui.available_width();
	let rows = pitch * count as f32;
	crate::skeleton::custom(
		ui,
		label,
		vec2(width, height.map_or(rows, |height| height.min(rows))),
		|painter, rect, fill| {
			for index in 0..count {
				let factor = width_factor(index);
				if compact {
					let origin = rect.min + vec2(16.0, 9.0 + index as f32 * pitch);
					let body_left = 16.0 + 44.0 + compact_author_width(width) + 8.0;
					bar(painter, fill, origin, vec2(36.0, 10.0));
					bar(
						painter,
						fill,
						origin + vec2(44.0, 0.0),
						vec2(64.0 + 40.0 * factor, 10.0),
					);
					let body = (width - body_left - 16.0).clamp(0.0, 480.0) * factor;
					bar(
						painter,
						fill,
						pos2(rect.left() + body_left, origin.y),
						vec2(body, 10.0),
					);
				} else {
					let text_width = (width - 88.0).clamp(0.0, 480.0);
					let origin = rect.min + vec2(16.0, 12.0 + index as f32 * pitch);
					circle(painter, fill, origin + vec2(20.0, 20.0), 20.0);
					for (y, line_width, height) in [
						(0.0, text_width.min(96.0), 12.0),
						(22.0, text_width * factor, 10.0),
						(40.0, text_width * factor * 0.7, 10.0),
					] {
						bar(
							painter,
							fill,
							origin + vec2(56.0, y),
							vec2(line_width, height),
						);
					}
				}
			}
		},
	)
}
fn ease_out_cubic(t: f32) -> f32 {
	let rest = 1.0 - t;
	1.0 - rest * rest * rest
}
fn centered_offset(rows: &[(Id, f32)], id: Id, viewport_h: f32, packed: f32) -> f32 {
	let row_top = anchor_offset(rows, id, 0.0);
	let row_h = rows
		.iter()
		.find(|(row, _)| *row == id)
		.map_or(0.0, |(_, height)| *height);
	(row_top - (viewport_h - row_h.min(viewport_h)) * 0.5)
		.clamp(0.0, (packed - viewport_h).max(0.0))
}
fn anchor_offset(rows: &[(Id, f32)], id: Id, inset: f32) -> f32 {
	if rows.is_empty() {
		return 0.0;
	}
	// Keep the next surviving message at the top; fall back to the previous one at the end.
	let index = rows
		.partition_point(|(row, _)| *row < id)
		.min(rows.len() - 1);
	let within = if rows[index].0 == id {
		// A short bottom-aligned page stores leading space as a negative inset.
		// Keep that space when older rows arrive; only the final scroll offset is nonnegative.
		inset.min(rows[index].1.max(0.0))
	} else {
		0.0
	};
	(rows[..index].iter().map(|(_, height)| *height).sum::<f32>() + within).max(0.0)
}
fn layout_key(message: &Message) -> u64 {
	// A layout fingerprint only; spoiler visibility uses exact text instead.
	let mut key = DefaultHasher::new();
	message.content.hash(&mut key);
	for user in &message.mentions {
		user.id.hash(&mut key);
		user.name.hash(&mut key);
	}
	message.author.name.hash(&mut key);
	message.author.kind.hash(&mut key);
	message.author.webhook.hash(&mut key);
	// A tag widens the compact name column and so the body's wrap width.
	if let Some(tag) = &message.author.primary_guild {
		tag.tag.hash(&mut key);
		tag.badge.is_some().hash(&mut key);
	}
	message.edited.hash(&mut key);
	(message.flags & (1 << 12) != 0).hash(&mut key);
	message.reply_to.hash(&mut key);
	if let Some(interaction) = &message.interaction {
		interaction.user.id.hash(&mut key);
		interaction.user.name.hash(&mut key);
		interaction.command.hash(&mut key);
	}
	message.forwarded.hash(&mut key);
	message.forward_origin.hash(&mut key);
	message.reply_deleted.hash(&mut key);
	message.unsupported.hash(&mut key);
	message.extra_content.hash(&mut key);
	message.poll.hash(&mut key);
	message.sticker_items.hash(&mut key);
	message.components.hash(&mut key);
	message.kind.hash(&mut key);
	message.attachments.hash(&mut key);
	message.embeds.hash(&mut key);
	message.embeds_suppressed.hash(&mut key);
	match message.reactions.as_deref() {
		Some(reactions) => {
			true.hash(&mut key);
			for reaction in reactions {
				reaction.emoji.hash(&mut key);
			}
		}
		None => false.hash(&mut key),
	}
	key.finish()
}
pub(crate) const MESSAGE_LINE: f32 = 22.0;

/// Widest author name in a compact row; the body takes the rest beside it.
pub(crate) fn compact_author_width(available: f32) -> f32 {
	(available * 0.35).clamp(72.0, 150.0)
}

/// Width of the compact time column: the widest clock in the active format, rounded up so
/// authors and media line up across every minute and 12/24-hour style.
pub(crate) fn compact_time_column(ui: &egui::Ui, color: egui::Color32) -> f32 {
	crate::local_time::widest_clocks()
		.into_iter()
		.map(|clock| {
			ui.painter()
				.layout_no_wrap(clock.to_owned(), egui::FontId::proportional(12.0), color)
				.size()
				.x
		})
		.fold(0.0, f32::max)
		.ceil()
}

/// Match the first body-text baseline, including custom fonts and reading text sizes.
pub(crate) fn compact_header(
	ui: &mut egui::Ui,
	width: f32,
	font: egui::FontId,
	add: impl FnOnce(&mut egui::Ui),
) {
	let body = ui.painter().layout_no_wrap(
		" ".into(),
		egui::TextStyle::Body.resolve(ui.style()),
		egui::Color32::TRANSPARENT,
	);
	let header = ui
		.painter()
		.layout_no_wrap(" ".into(), font, egui::Color32::TRANSPARENT);
	let offset = body.rows[0].glyphs[0].pos.y - header.rows[0].glyphs[0].pos.y;
	let at = ui.next_widget_position();
	let mut header_ui = ui.new_child(
		egui::UiBuilder::new()
			.max_rect(egui::Rect::from_min_size(
				at + egui::vec2(0.0, offset),
				egui::vec2(width, body.size().y),
			))
			.layout(egui::Layout::left_to_right(egui::Align::Min)),
	);
	add(&mut header_ui);
	let used = header_ui.min_rect();
	// Negative font offsets must not move the next column's origin above this row.
	ui.advance_cursor_after_rect(egui::Rect::from_min_size(
		at,
		egui::vec2(
			used.width(),
			body.size().y.max(used.height()).max(used.bottom() - at.y),
		),
	));
}
/// A column for what sits below a compact row's text. It starts at `origin`, the time column's
/// edge below the header line, instead of after the author, so embeds and uploads do not
/// wander with the name's width.
pub(crate) fn compact_media(ui: &mut egui::Ui, origin: Option<egui::Pos2>) -> Option<egui::Ui> {
	let origin = origin?;
	let top = ui.cursor().top().max(origin.y);
	let max_rect =
		egui::Rect::from_min_max(egui::pos2(origin.x, top), ui.max_rect().right_bottom());
	let layout = *ui.layout();
	Some(ui.new_child(egui::UiBuilder::new().max_rect(max_rect).layout(layout)))
}

/// Reserve what [`compact_media`] used, as `Ui::scope` would.
pub(crate) fn finish_compact_media(ui: &mut egui::Ui, media: Option<egui::Ui>) {
	if let Some(media) = media
		&& media.min_rect().height() > 0.0
	{
		ui.advance_cursor_after_rect(media.min_rect());
	}
}
const GROUPED_ROW_SAVINGS: f32 = 52.0;

/// Space above a new message group: cozy by default, tighter when compact spacing is on.
pub(crate) fn group_gap(compact_messages: bool) -> i8 {
	if compact_messages { 4 } else { 16 }
}

fn reserved_chrome(ui: &egui::Ui, message: &Message, width: f32) -> f32 {
	let reactions = crate::reactions::estimated_height(
		ui,
		message.reactions.as_deref(),
		(width - 88.0).max(40.0),
	);
	let components = 40.0 * (message.components.len().min(5) as f32);
	let stickers =
		crate::attachments::STICKER_DISPLAY_EDGE * (message.sticker_items.len().min(4) as f32);
	reactions
		+ components
		+ stickers
		+ message
			.poll
			.as_ref()
			.map_or(0.0, |p| 140.0 + 64.0 * p.answers.len() as f32)
}

pub(crate) fn fill_header_line(ui: &mut egui::Ui, compact: bool, text_line: egui::Rect) {
	let slack = MESSAGE_LINE - text_line.height();
	if !compact && slack > 0.0 && ui.min_rect().bottom() - text_line.bottom() < 1.0 {
		ui.expand_to_include_y(text_line.bottom() + slack);
	}
}
// Discord snowflakes carry milliseconds since 2015-01-01. All u64 IDs fit time's range.
fn snowflake_seconds(id: Id) -> i64 {
	((id.0 >> 22) / 1000) as i64
}

fn timestamp(id: Id) -> time::OffsetDateTime {
	crate::local_time::local(
		time::OffsetDateTime::from_unix_timestamp(snowflake_seconds(id) + 1_420_070_400)
			.expect("snowflake timestamp is in range"),
	)
}
/// Discord's Nitro boost pink; not part of any theme palette.
const BOOST: egui::Color32 = egui::Color32::from_rgb(0xff, 0x73, 0xfa);

/// Joins and boosts (including boost tiers) are short timeline notices.
fn compact_system_notice(kind: u8) -> bool {
	matches!(kind, 7..=11)
}

/// Gutter glyph and tint for a system message type, mirroring Discord's system rows.
fn system_icon(kind: u8, colors: &crate::design::Palette) -> (crate::icons::Icon, egui::Color32) {
	use crate::icons::Icon;
	match kind {
		1 | 7 => (Icon::ArrowRight, colors.positive),
		2 => (Icon::ArrowLeft, colors.danger),
		3 | 65 => (Icon::Phone, colors.positive),
		4 => (Icon::Pencil, colors.muted),
		5 => (Icon::Image, colors.muted),
		6 => (Icon::Pin, colors.muted),
		8..=11 => (Icon::Sparkle, BOOST),
		12 | 27..=31 => (Icon::Megaphone, colors.muted),
		14 | 15 => (Icon::Compass, colors.positive),
		16 | 17 => (Icon::Compass, colors.warning),
		18 | 21 => (Icon::Thread, colors.muted),
		22 => (Icon::AddPeople, colors.muted),
		24 | 36 | 38 => (Icon::ShieldWarning, colors.danger),
		37 | 39 | 62 => (Icon::ShieldWarning, colors.positive),
		58 => (Icon::Trash, colors.muted),
		59..=61 => (Icon::ShieldWarning, colors.danger),
		55 => (Icon::ScreenShare, colors.accent),
		67 => (Icon::Check, colors.positive),
		25 | 26 | 32 => (Icon::Crown, colors.warning),
		44 => (Icon::ShoppingCart, colors.accent),
		46 => (Icon::ChartBar, colors.muted),
		_ => (Icon::Help, colors.muted),
	}
}
/// "N messages · last activity" summary for a thread row, built from synced metadata only.
pub(crate) fn thread_activity(thread: &model::Channel) -> String {
	let count = match thread.message_count {
		Some(0) => crate::i18n::translate("timeline-thread-activity-no-replies"),
		Some(1) => crate::i18n::translate("timeline-thread-activity-one-message"),
		Some(n) => crate::i18n::translate_args(
			"timeline-thread-activity-many-messages",
			&[("count", &n.to_string())],
		),
		None => crate::i18n::translate("timeline-thread-activity-thread"),
	};
	let Some(last) = thread.last_message else {
		return count;
	};
	crate::i18n::translate_args(
		"timeline-thread-activity-last-active",
		&[
			("count", &count),
			("time", &crate::local_time::ago(timestamp(last))),
		],
	)
}
/// A thread card's identity and the message it previews.
struct ThreadCard<'a> {
	/// The thread's name, once this session knows its channel.
	name: Option<&'a str>,
	/// The service's message count for the thread.
	count: Option<u32>,
	/// The thread's latest message, once its bounded read landed.
	last: Option<&'a Message>,
	/// One safe line of that message, with mentions named and spoilers hidden.
	text: Option<&'a str>,
	/// The latest message this session knows of, so the card shows its time before the body.
	latest: Option<Id>,
}
/// "3 messages" for a thread card, phrased like the archive cards.
fn thread_count(count: u32) -> String {
	match count {
		0 => crate::i18n::translate("timeline-thread-activity-no-replies"),
		1 => crate::i18n::translate("timeline-thread-activity-one-message"),
		count => crate::i18n::translate_args(
			"timeline-thread-activity-many-messages",
			&[("count", &count.to_string())],
		),
	}
}
/// One safe line of a thread's latest message: mentions by name, hidden spoilers, and what a
/// message without text carries. `channel` is the channel the card sits in, which resolves the
/// guild's nicks and roles even when the thread itself is not loaded.
fn thread_preview_text(
	ui: &egui::Ui,
	state: &State,
	formatted: &mut FormatCache,
	channel: Id,
	message: &Message,
) -> String {
	if crate::embeds::has_spoilers(message) {
		return crate::i18n::translate("attachments-spoiler-label");
	}
	let text = if message.is_system() {
		// A service row carries its meaning in the summary, not in the raw content.
		crate::i18n::message_text(message).into_owned()
	} else {
		let mut job = egui::text::LayoutJob::default();
		let source = crate::mentions::MentionSource { state, channel };
		let emojis = formatted
			.get(message.id, &message.content)
			.append_inline_preview(
				&mut job,
				ui,
				&message.mentions,
				Some(&source),
				crate::mentions::known_roles(state, channel),
				&state.channels,
			);
		Formatted::inline_preview_text(&job, &emojis)
	};
	let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
	if !text.is_empty() {
		return text;
	}
	if let Some(attachment) = message.attachments.first() {
		return attachment.filename.clone();
	}
	if let Some(embed) = message.embeds.first() {
		let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
		if let Some(title) = embed.title.as_deref() {
			let title = one_line(title);
			if !title.is_empty() {
				return title;
			}
		}
		if let Some(description) = embed.description.as_deref() {
			let description = one_line(description);
			if !description.is_empty() {
				return description;
			}
		}
		if let Some(url) = embed.url.as_deref() {
			return url.to_owned();
		}
	}
	if let Some(sticker) = message.sticker_items.first() {
		return sticker.name.clone();
	}
	if let Some(poll) = message.poll.as_deref() {
		return poll
			.question
			.split_whitespace()
			.collect::<Vec<_>>()
			.join(" ");
	}
	String::new()
}
/// The rule that ties a starter's avatar to the thread card under its message, as Discord draws
/// it: down the gutter, around a rounded corner, into the card's left edge.
fn thread_connector(
	ui: &egui::Ui,
	avatar: egui::Rect,
	card: egui::Rect,
	colors: &crate::design::Palette,
) {
	let x = avatar.center().x;
	let top = avatar.bottom() + 4.0;
	let y = card.center().y;
	if y <= top + 6.0 || card.left() <= x + 6.0 {
		return;
	}
	let stroke = egui::Stroke::new(2.0, colors.muted.gamma_multiply(0.5));
	ui.painter()
		.line_segment([egui::pos2(x, top), egui::pos2(x, y - 6.0)], stroke);
	ui.painter()
		.add(egui::epaint::QuadraticBezierShape::from_points_stroke(
			[
				egui::pos2(x, y - 6.0),
				egui::pos2(x, y),
				egui::pos2(x + 6.0, y),
			],
			false,
			egui::Color32::TRANSPARENT,
			stroke,
		));
	ui.painter().line_segment(
		[egui::pos2(x + 6.0, y), egui::pos2(card.left() - 1.0, y)],
		stroke,
	);
}
/// Discord-style card under a message that started a thread: the thread's name and message
/// count, then who spoke last and what they said. The whole card opens the thread; its height
/// is fixed, so a read that lands later only fills the card instead of moving the rows below it.
fn thread_card(
	ui: &mut egui::Ui,
	state: &State,
	avatars: &mut crate::avatars::Avatars,
	card: ThreadCard<'_>,
	colors: &crate::design::Palette,
) -> (egui::Response, bool) {
	const PADDING: f32 = 10.0;
	const COUNT_GAP: f32 = 7.0;
	const TIME_GAP: f32 = 10.0;
	const AVATAR: f32 = 16.0;
	const AVATAR_AND_GAP: f32 = AVATAR + 6.0;
	const PREVIEW_GAP: f32 = 5.0;
	let available = ui.available_width().max(0.0);
	let inner = (available - 2.0 * PADDING).max(0.0);
	let layout = |text: RichText, width: f32| {
		egui::WidgetText::from(text).into_galley(
			ui,
			Some(egui::TextWrapMode::Truncate),
			width.max(0.0),
			egui::FontSelection::Default,
		)
	};
	let time = card.latest.filter(|id| id.0 != 0).map(|id| {
		layout(
			RichText::new(crate::local_time::ago(timestamp(id)))
				.size(12.0)
				.color(colors.muted),
			inner * 0.4,
		)
	});
	let time_space = time.as_ref().map_or(0.0, |time| time.size().x + TIME_GAP);
	let heading_time = if card.last.is_none() { time_space } else { 0.0 };
	let heading = inner - heading_time;
	let count = card.count.map(|count| {
		// An empty thread has no count yet; a chevron would promise a list it cannot open.
		let (label, color) = if count == 0 {
			(thread_count(0), colors.muted)
		} else {
			(format!("{} ›", thread_count(count)), colors.link)
		};
		layout(RichText::new(label).size(12.5).color(color), heading * 0.5)
	});
	let count_space = count
		.as_ref()
		.map_or(0.0, |count| count.size().x + COUNT_GAP);
	let title = card.name.map(|name| {
		layout(
			crate::design::semibold(ui, name, 14.5).color(colors.text_strong),
			heading - count_space,
		)
	});
	// Lay out each row at the available width, then size the card to the wider row.
	let last = card.last.map(|message| {
		let color = state
			.message_author_colors(message)
			.map_or(colors.text_strong, |role| {
				crate::design::role_name_color(role.primary, colors.chat, colors.text_strong)
			});
		let preview_space = inner - time_space - AVATAR_AND_GAP - PREVIEW_GAP;
		let author = layout(
			crate::design::medium(ui, state.message_author_name(message), 12.5).color(color),
			preview_space * 0.45,
		);
		let text_left = AVATAR_AND_GAP + author.size().x + PREVIEW_GAP;
		let text = layout(
			RichText::new(card.text.unwrap_or_default())
				.size(12.5)
				.color(colors.text),
			preview_space - author.size().x,
		);
		(author, color, text, text_left)
	});
	let heading_width = title
		.as_ref()
		.map_or(0.0, |title| title.size().x + count_space + heading_time);
	let preview_width = last.as_ref().map_or(0.0, |(_, _, text, text_left)| {
		text_left + text.size().x + time_space
	});
	let loading = title.is_none() && last.is_none();
	let content_width = if loading {
		20.0
	} else {
		heading_width.max(preview_width)
	};
	let width = (2.0 * PADDING + content_width).min(available);
	let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 54.0), egui::Sense::click());
	let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
	let visible = ui.is_rect_visible(rect);
	if visible {
		let frame = crate::design::interactive_card_frame(ui, &response).corner_radius(6);
		ui.painter().add(frame.paint(rect));
		let painter = ui.painter().with_clip_rect(rect);
		let left = rect.left() + PADDING;
		let right = rect.right() - PADDING;
		if loading {
			let icon = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(16.0));
			crate::icons::paint(&painter, crate::icons::Icon::Thread, icon, colors.muted);
		}
		let title_height = title.as_ref().map_or(0.0, |title| title.size().y);
		let title_y = match (title.as_ref(), last.as_ref()) {
			(Some(_), Some(_)) => rect.top() + 7.0,
			(Some(_), None) => rect.center().y - title_height / 2.0,
			_ => 0.0,
		};
		let preview_center = if title.is_some() {
			rect.bottom() - 17.0
		} else {
			rect.center().y
		};
		if let Some(title) = title {
			painter.galley(egui::pos2(left, title_y), title.clone(), colors.text_strong);
			if let Some(count) = count {
				painter.galley(
					egui::pos2(
						left + title.size().x + COUNT_GAP,
						title_y + (title.size().y - count.size().y) / 2.0,
					),
					count.clone(),
					colors.link,
				);
			}
			// A card whose preview has not landed yet still shows when the thread was last used.
			if last.is_none()
				&& let Some(time) = &time
			{
				painter.galley(
					egui::pos2(
						right - time.size().x,
						title_y + (title.size().y - time.size().y) / 2.0,
					),
					time.clone(),
					colors.muted,
				);
			}
		}
		if let (Some(message), Some((author, color, text, text_left))) = (card.last, last) {
			if left + AVATAR <= right {
				avatars.paint_user(
					ui,
					&message.author,
					AVATAR,
					egui::Rect::from_min_size(
						egui::pos2(left, preview_center - AVATAR / 2.0),
						egui::Vec2::splat(AVATAR),
					),
					state.demo,
				);
			}
			painter.galley(
				egui::pos2(
					left + AVATAR_AND_GAP,
					preview_center - author.size().y / 2.0,
				),
				author.clone(),
				color,
			);
			painter.galley(
				egui::pos2(left + text_left, preview_center - text.size().y / 2.0),
				text.clone(),
				colors.text,
			);
			if let Some(time) = time {
				painter.galley(
					egui::pos2(right - time.size().x, preview_center - time.size().y / 2.0),
					time.clone(),
					colors.muted,
				);
			}
		}
	}
	let label = card.name.map_or_else(
		|| crate::i18n::translate("timeline-thread-activity-thread"),
		str::to_owned,
	);
	// The card is painted, so its parts exist only as shapes; name them for screen readers.
	let mut named = Vec::new();
	if let Some(name) = card.name {
		named.push(name.to_owned());
	}
	if let Some(count) = card.count {
		named.push(thread_count(count));
	}
	if let (Some(last), Some(text)) = (card.last, card.text) {
		named.push(format!("{}: {text}", state.message_author_name(last)));
	}
	if let Some(latest) = card.latest {
		named.push(crate::local_time::ago(timestamp(latest)));
	}
	let named = if named.is_empty() {
		label.clone()
	} else {
		named.join(" · ")
	};
	response.widget_info(|| {
		egui::WidgetInfo::labeled(egui::Role::Link, ui.is_enabled(), named.clone())
	});
	(
		response.on_hover_text(crate::i18n::translate_args(
			"timeline-open-thread",
			&[("thread", &label)],
		)),
		visible,
	)
}
/// The author's known account username, when the service sent one this session.
/// Cached authors may have none; their display name is not a username and is
/// never presented as one. Webhooks have no account username at all.
fn author_handle(message: &Message) -> Option<&str> {
	if message.author.webhook {
		return None;
	}
	message
		.author
		.username
		.as_deref()
		.filter(|handle| !handle.is_empty())
}

/// The author name a row shows: with username replacement on, `@username` stands
/// in for the display name when a username is known (never for webhooks, whose
/// name is the proxied sender). Beside mode is drawn by the rows themselves.
fn shown_author_name<'a>(
	state: &'a State,
	message: &'a Message,
	mode: model::UsernameDisplay,
) -> std::borrow::Cow<'a, str> {
	if mode == model::UsernameDisplay::Replace
		&& let Some(handle) = author_handle(message)
	{
		std::borrow::Cow::Owned(format!("@{handle}"))
	} else {
		std::borrow::Cow::Borrowed(state.message_author_name(message))
	}
}

/// The message a thread hangs off, shown above its replies like Discord's thread view.
fn starter_row(
	ui: &mut egui::Ui,
	message: &Message,
	state: &State,
	avatars: &mut crate::avatars::Avatars,
	width: f32,
	mode: model::UsernameDisplay,
	show_devices: bool,
) {
	let colors = crate::design::palette(ui);
	egui::Frame::NONE
		.inner_margin(egui::Margin {
			left: 16,
			right: 16,
			top: group_gap(false),
			bottom: 6,
		})
		.show(ui, |ui| {
			ui.set_min_width((width - 32.0).max(1.0));
			ui.spacing_mut().item_spacing = egui::vec2(16.0, 4.0);
			ui.horizontal_top(|ui| {
				avatars.show_plain(ui, &message.author, 40.0, state.demo);
				ui.vertical(|ui| {
					ui.set_width(ui.available_width());
					ui.allocate_ui_with_layout(
						egui::vec2(ui.available_width(), 22.0),
						egui::Layout::left_to_right(egui::Align::Center),
						|ui| {
							ui.spacing_mut().item_spacing.x = 8.0;
							// Reserve room for the beside handle, device icons and
							// time so a long name cannot push them out of the row.
							let time = timestamp(message.id);
							let time_width = ui
								.painter()
								.layout_no_wrap(
									crate::local_time::header(time),
									egui::FontId::proportional(12.0),
									colors.muted,
								)
								.size()
								.x;
							let beside_width = match (mode, author_handle(message)) {
								(model::UsernameDisplay::Beside, Some(handle))
									if state.message_author_name(message) != handle =>
								{
									ui.painter()
										.layout_no_wrap(
											format!("@{handle}"),
											egui::FontId::proportional(12.5),
											colors.muted,
										)
										.size()
										.x
										+ 8.0
								}
								_ => 0.0,
							};
							let devices_width = if show_devices && !message.author.webhook {
								let guild = state
									.channel(message.channel)
									.and_then(|channel| channel.guild);
								let (status, _, _, clients) =
									crate::profiles::presence(state, message.author.id, guild);
								crate::profiles::platform_badges_width(status, clients, 8.0)
							} else {
								0.0
							};
							crate::account_badge::name(
								ui,
								&message.author,
								&shown_author_name(state, message, mode),
								15.5,
								(
									colors.text_strong,
									state.message_author_colors(message),
									colors.chat,
								),
								egui::Sense::hover(),
								time_width + beside_width + devices_width,
							);
							if mode == model::UsernameDisplay::Beside
								&& let Some(handle) = author_handle(message)
							{
								let display = state.message_author_name(message);
								if display != handle {
									ui.label(
										RichText::new(format!("@{handle}"))
											.size(12.5)
											.color(colors.muted),
									);
								}
							}
							if show_devices && !message.author.webhook {
								let guild = state
									.channel(message.channel)
									.and_then(|channel| channel.guild);
								let (status, _, _, clients) =
									crate::profiles::presence(state, message.author.id, guild);
								crate::profiles::platform_badges(ui, status, clients);
							}
							ui.label(
								RichText::new(crate::local_time::header(time))
									.size(12.0)
									.color(colors.muted),
							)
							.on_hover_text_with(|| crate::local_time::full(time));
						},
					);
					ui.add(
						egui::Label::new(
							RichText::new(crate::i18n::message_text(message)).color(colors.text),
						)
						.wrap()
						.selectable(false),
					);
				});
			});
			ui.add_space(10.0);
			// A labelled rule separates the starter from the replies that followed it.
			ui.horizontal(|ui| {
				ui.spacing_mut().item_spacing.x = 8.0;
				let (line, _) = ui.allocate_exact_size(
					egui::vec2((ui.available_width() - 220.0).max(24.0), 1.0),
					egui::Sense::hover(),
				);
				ui.painter().hline(
					line.x_range(),
					line.center().y,
					egui::Stroke::new(1.0, colors.border),
				);
				crate::icons::inline(ui, crate::icons::Icon::Thread, 14.0, colors.muted);
				ui.label(
					RichText::new(crate::i18n::translate(
						"timeline-starter-row-thread-started-from-this-message",
					))
					.size(12.0)
					.color(colors.muted),
				);
				let (line, _) = ui.allocate_exact_size(
					egui::vec2(ui.available_width(), 1.0),
					egui::Sense::hover(),
				);
				ui.painter().hline(
					line.x_range(),
					line.center().y,
					egui::Stroke::new(1.0, colors.border),
				);
			});
		});
}
/// Row id of the direct-message introduction; no message uses snowflake 0.
const INTRO: Id = Id(0);
/// Row id of the pending older page's placeholder. It shares the introduction's slot (the
/// introduction only leads a complete history, which has no older page left to load) and,
/// like the introduction, is anchored as negative inset on the first message.
const OLDER: Id = INTRO;
const INTRO_ESTIMATE: f32 = 236.0;

/// What leads a conversation once its whole history is loaded, as in the official client.
#[derive(Clone)]
enum Intro {
	/// The other person in a one-to-one conversation.
	Direct(model::User),
	/// A group direct message, looked up when painted.
	Group(Id),
	/// A server channel, thread or forum post with messages.
	Channel { name: String, kind: u8, post: bool },
}

/// The loaded window reaches the first message. Finished older pages keep
/// `history_before` set, so it does not disqualify the window.
/// The loaded rows begin at the conversation's first message. Newer messages need not be
/// loaded: scrolling up through a long history, or opening a search result, still reaches it.
fn history_complete(state: &State) -> bool {
	state.freshness == model::Freshness::Fresh
		&& !state.history_pending
		&& state.older_exhausted
		&& !state.timeline.older_evicted()
}

/// A cached window shown while its first network page loads, already known to reach the start.
fn cached_start(state: &State) -> bool {
	state.freshness == model::Freshness::Loading
		&& state.history_pending
		&& !state.history_targeted
		&& state.history_after.is_none()
		&& state.older_exhausted
		&& state.timeline.row_count() != 0
}

fn intro(state: &State, empty: bool) -> Option<Intro> {
	let channel = state.selected.and_then(|id| state.channel(id))?;
	if !history_complete(state) && !cached_start(state) {
		return None;
	}
	let named = |post| Intro::Channel {
		name: channel.name.clone(),
		kind: channel.kind,
		post,
	};
	match channel.kind {
		1 => channel.recipients.first().cloned().map(Intro::Direct),
		3 if channel.guild.is_none() => Some(Intro::Group(channel.id)),
		// An empty server channel keeps its full-height welcome instead.
		0 | 5 if channel.guild.is_some() && !empty => Some(named(false)),
		10..=12 if !empty => {
			let post = channel
				.parent_id
				.and_then(|parent| state.channel(parent))
				.is_some_and(|parent| matches!(parent.kind, 15 | 16));
			Some(named(post))
		}
		_ => None,
	}
}

/// Height key for the introduction: its layout depends on what it names.
fn intro_key(intro: &Intro, state: &State) -> u64 {
	let mut hasher = DefaultHasher::new();
	match intro {
		Intro::Direct(user) => {
			user.id.hash(&mut hasher);
			user.name.hash(&mut hasher);
			let heading = state.user_display_name(user);
			heading.hash(&mut hasher);
			intro_username(state, user, heading).hash(&mut hasher);
			state
				.known_profile(user.id)
				.map(|profile| profile.mutual_guilds.len())
				.hash(&mut hasher);
		}
		Intro::Channel { name, kind, post } => {
			(name, kind, post).hash(&mut hasher);
		}
		Intro::Group(id) => {
			id.hash(&mut hasher);
			if let Some(channel) = state.channel(*id) {
				state.conversation_name(channel).hash(&mut hasher);
			}
		}
	}
	hasher.finish()
}

/// "Welcome to #name!" for a server channel, or a thread's or forum post's title.
fn channel_intro(ui: &mut egui::Ui, name: &str, kind: u8, post: bool, width: f32) {
	let colors = crate::design::palette(ui);
	egui::Frame::NONE
		.inner_margin(egui::Margin {
			left: 16,
			right: 16,
			top: 16,
			bottom: 4,
		})
		.show(ui, |ui| {
			ui.set_min_width((width - 32.0).max(1.0));
			ui.spacing_mut().item_spacing.y = 8.0;
			let (badge, _) = ui.allocate_exact_size(egui::Vec2::splat(68.0), egui::Sense::hover());
			let icon = match kind {
				5 => crate::icons::Icon::Megaphone,
				10..=12 if post => crate::icons::Icon::Forum,
				10..=12 => crate::icons::Icon::Thread,
				_ => crate::icons::Icon::Hash,
			};
			if !post {
				ui.painter()
					.circle_filled(badge.center(), 34.0, colors.raised);
			}
			crate::icons::paint(
				ui.painter(),
				icon,
				badge.shrink(if post { 8.0 } else { 16.0 }),
				colors.text_strong,
			);
			let thread = matches!(kind, 10..=12);
			let title = if thread {
				name.to_owned()
			} else {
				crate::i18n::translate_args("timeline-channel-intro-title", &[("channel", name)])
			};
			ui.add(
				egui::Label::new(
					crate::design::semibold(ui, title, if thread { 30.0 } else { 32.0 })
						.color(colors.text_strong),
				)
				.wrap()
				.selectable(false),
			);
			if !thread {
				ui.label(
					RichText::new(crate::i18n::translate_args(
						"timeline-channel-intro-start",
						&[("channel", name)],
					))
					.size(15.0)
					.color(colors.muted),
				);
			}
		});
}

fn intro_username(state: &State, user: &model::User, heading: &str) -> Option<String> {
	crate::profiles::known_username(state, user.id).filter(|username| username != heading)
}

/// One intro sentence with the conversation's name in bold.
fn intro_sentence(ui: &mut egui::Ui, key: &str, name: &str) {
	let colors = crate::design::palette(ui);
	let text = crate::i18n::translate_args(key, &[("name", name)]);
	let mut job = egui::text::LayoutJob::default();
	let plain = egui::TextFormat::simple(egui::FontId::proportional(15.0), colors.text);
	let bold = egui::TextFormat::simple(
		egui::FontId::new(15.0, crate::design::semibold_family(ui.ctx())),
		colors.text_strong,
	);
	match text.rfind(name).filter(|_| !name.is_empty()) {
		Some(at) => {
			job.append(&text[..at], 0.0, plain.clone());
			job.append(name, 0.0, bold);
			job.append(&text[at + name.len()..], 0.0, plain);
		}
		None => job.append(&text, 0.0, plain),
	}
	ui.add(egui::Label::new(job).wrap().selectable(false));
}

/// "Welcome to the beginning of the … group" header, as in the official client.
fn group_intro(
	ui: &mut egui::Ui,
	channel: &model::Channel,
	state: &State,
	avatars: &mut crate::avatars::Avatars,
	width: f32,
) {
	let colors = crate::design::palette(ui);
	egui::Frame::NONE
		.inner_margin(egui::Margin {
			left: 16,
			right: 16,
			top: 16,
			bottom: 4,
		})
		.show(ui, |ui| {
			ui.set_min_width((width - 32.0).max(1.0));
			ui.spacing_mut().item_spacing.y = 8.0;
			avatars.show_group(ui, channel, 80.0, state.demo);
			let name = state.conversation_name(channel);
			ui.add(
				egui::Label::new(crate::design::semibold(ui, name, 30.0).color(colors.text_strong))
					.wrap()
					.selectable(false),
			);
			intro_sentence(ui, "timeline-group-intro", name);
		});
}

/// "This is the beginning of your direct message history" header, as in the official client.
fn dm_intro(
	ui: &mut egui::Ui,
	user: &model::User,
	state: &State,
	avatars: &mut crate::avatars::Avatars,
	profile: &mut crate::profiles::ProfileSession,
	width: f32,
) -> Option<crate::user_menu::Action> {
	use crate::user_menu::Action;
	let colors = crate::design::palette(ui);
	let mut action = None;
	egui::Frame::NONE
		.inner_margin(egui::Margin {
			left: 16,
			right: 16,
			top: 16,
			bottom: 4,
		})
		.show(ui, |ui| {
			ui.set_min_width((width - 32.0).max(1.0));
			ui.spacing_mut().item_spacing.y = 8.0;
			let avatar = avatars.show(ui, user, 80.0, state.demo);
			profile.person_click(ui, &avatar, None, user);
			let name = state.user_display_name(user).to_owned();
			let heading = ui.add(
				egui::Label::new(
					crate::design::semibold(ui, name.as_str(), 30.0).color(colors.text_strong),
				)
				.sense(egui::Sense::click())
				.selectable(false),
			);
			profile.person_click(ui, &heading, None, user);
			// The username is shown only when known and when it adds to the heading.
			if let Some(username) = intro_username(state, user, &name) {
				ui.label(RichText::new(username).size(20.0).color(colors.text));
			}
			intro_sentence(ui, "timeline-dm-intro", &name);
			ui.horizontal_wrapped(|ui| {
				ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
				if let Some(known) = state.known_profile(user.id)
					&& !known.mutual_guilds.is_empty()
				{
					ui.horizontal(|ui| {
						ui.spacing_mut().item_spacing.x = -4.0;
						for mutual in known.mutual_guilds.iter().take(3) {
							if let Some(guild) = state.guilds.iter().find(|g| g.id == mutual.id) {
								let (rect, _) = ui.allocate_exact_size(
									egui::Vec2::splat(24.0),
									egui::Sense::hover(),
								);
								ui.painter().circle_filled(rect.center(), 13.0, colors.chat);
								avatars.paint_guild(ui, guild, rect, state.demo, 12);
							}
						}
					});
					let count = known.mutual_guilds.len();
					let label = crate::i18n::translate(if count == 1 {
						"profiles-show-mutual-server"
					} else {
						"profiles-show-mutual-servers"
					});
					ui.label(
						RichText::new(format!("{count} {label}"))
							.size(14.0)
							.color(colors.muted),
					);
					ui.label(RichText::new("•").color(colors.muted));
				}
				let enabled = crate::profiles::actions_enabled(state);
				let button = |ui: &mut egui::Ui,
				              label: &str,
				              fill: egui::Color32,
				              text: egui::Color32,
				              on: bool| {
					ui.add_enabled(
						on,
						egui::Button::new(RichText::new(label).size(14.0).color(text))
							.fill(fill)
							.corner_radius(8)
							.min_size(egui::vec2(0.0, 32.0)),
					)
				};
				let blocked = state.user_blocked(user.id) == Some(true);
				if crate::profiles::friend_target(state, user) && !blocked {
					let friend = state.friends().any(|friend| friend.id == user.id);
					let request = state
						.pending_friends()
						.find(|(person, _, _)| person.id == user.id)
						.map(|(_, _, incoming)| *incoming);
					let known = state.friends_known() && state.friend_requests_known();
					if !friend {
						let (label, wanted, primary) = match request {
							Some(true) => (
								"profiles-friend-action-accept",
								Some(Action::AcceptFriend(user.id)),
								true,
							),
							Some(false) => ("profiles-friend-action-sent", None, false),
							None => ("friends-add", Some(Action::AddFriend(user.clone())), true),
						};
						let (fill, text) = if primary {
							(colors.accent, colors.accent_text)
						} else {
							(colors.raised, colors.text)
						};
						if button(
							ui,
							&crate::i18n::translate(label),
							fill,
							text,
							enabled && known && wanted.is_some(),
						)
						.clicked()
						{
							action = wanted;
						}
					}
				}
				if crate::profiles::friend_target(state, user)
					&& state.user_blocked(user.id).is_some()
				{
					let label = crate::i18n::translate(if blocked {
						"user-menu-contents-unblock"
					} else {
						"user-menu-contents-block"
					});
					if button(ui, &label, colors.raised, colors.text_strong, enabled).clicked() {
						action = Some(Action::Block {
							user: user.id,
							blocked: !blocked,
						});
					}
				}
			});
		});
	action
}

/// Main and thread-starter rows share the same opt-in presentation filter. Ignored authors are
/// included only when the primary blocked filter is enabled, matching the dependent Chat control.
fn message_visible(state: &State, author: Id, hide_blocked: bool, hide_ignored: bool) -> bool {
	!(hide_blocked && state.user_blocked(author) == Some(true))
		&& !(hide_blocked && hide_ignored && state.user_ignored(author) == Some(true))
}

/// Relationship whose visible messages fold into one "N Blocked/Ignored Messages" row, as in
/// Discord. Blocked wins when an author is both.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum FoldKind {
	Blocked,
	Ignored,
}

/// The row leading a run of consecutive folded messages; its ID is the run's first message.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct Fold {
	kind: FoldKind,
	count: usize,
	last: Id,
	expanded: bool,
}

/// Runs opened during one channel visit, remembered by any member's message ID so a run that
/// grows with older history stays open. The oldest entry is dropped beyond this count.
const EXPANDED_FOLDS: usize = 64;
/// Height estimate of a folded run's bar before it is measured.
const FOLD_BAR_ESTIMATE: f32 = 30.0;

/// Only known relationship state folds a message; unknown state and private command
/// responses always render as ordinary rows.
fn fold_kind(state: &State, message: &Message) -> Option<FoldKind> {
	if message.ephemeral {
		return None;
	}
	if state.user_blocked(message.author.id) == Some(true) {
		Some(FoldKind::Blocked)
	} else if state.user_ignored(message.author.id) == Some(true) {
		Some(FoldKind::Ignored)
	} else {
		None
	}
}

/// A folded row's layout depends on its run as well as on its message.
fn fold_key(key: u64, fold: Option<Fold>) -> u64 {
	fold.map_or(key, |fold| {
		let mut hasher = DefaultHasher::new();
		key.hash(&mut hasher);
		fold.hash(&mut hasher);
		hasher.finish()
	})
}

/// Loaded and private (ephemeral) messages of the selected conversation in id order. The
/// relationship filter is presentation-only and borrows existing bounded rows; unknown state
/// never hides an author, and no per-message IDs or account lists are retained here.
fn display_rows<'a>(
	state: &'a State,
	hide_blocked: bool,
	hide_ignored: bool,
) -> impl Iterator<Item = &'a Message> + 'a {
	let mut private: Vec<&Message> = state
		.interactions
		.ephemeral
		.iter()
		.filter(|message| Some(message.channel) == state.selected)
		.collect();
	private.sort_by_key(|message| message.id);
	let mut shared = state.timeline.display_iter().peekable();
	let mut private = private.into_iter().peekable();
	std::iter::from_fn(move || match (shared.peek(), private.peek()) {
		(Some(shared_next), Some(private_next)) if private_next.id < shared_next.id => {
			private.next()
		}
		(Some(_), _) => shared.next(),
		(None, _) => private.next(),
	})
	.filter(move |message| message_visible(state, message.author.id, hide_blocked, hide_ignored))
}
/// A row payload, including retained deleted bodies and private command responses.
fn display_message(state: &State, id: Id) -> Option<&Message> {
	state.timeline.get_display(id).or_else(|| {
		state
			.interactions
			.ephemeral
			.iter()
			.find(|message| message.id == id && Some(message.channel) == state.selected)
	})
}
fn queue_missing_channel_reference(
	queued: &mut Option<Id>,
	formatted: &Formatted,
	state: &State,
	revealed: u32,
) {
	if queued.is_none() {
		*queued = formatted.missing_channel_reference(state, revealed);
	}
}
/// An 18 px reply or command line led by the spine; `horizontal` would take the
/// theme's taller control height and push the author line down.
fn reference_row(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
	let colors = crate::design::palette(ui);
	ui.allocate_ui_with_layout(
		egui::vec2(ui.available_width(), 18.0),
		egui::Layout::left_to_right(egui::Align::Center),
		|ui| {
			ui.spacing_mut().interact_size.y = 18.0;
			ui.spacing_mut().item_spacing.x = 6.0;
			reference_spine(ui, &colors);
			add_contents(ui);
		},
	);
}
/// The curved gutter connector shared by reply and command-invocation headers.
fn reference_spine(ui: &mut egui::Ui, colors: &crate::design::Palette) {
	let (gutter, _) = ui.allocate_exact_size(egui::vec2(50.0, 18.0), egui::Sense::hover());
	let x = gutter.left() + 20.0;
	let y = gutter.center().y;
	let stroke = egui::Stroke::new(2.0, colors.muted.gamma_multiply(0.5));
	ui.painter().line_segment(
		[egui::pos2(x, gutter.bottom() + 2.0), egui::pos2(x, y + 5.0)],
		stroke,
	);
	ui.painter()
		.add(egui::epaint::QuadraticBezierShape::from_points_stroke(
			[
				egui::pos2(x, y + 5.0),
				egui::pos2(x, y),
				egui::pos2(x + 5.0, y),
			],
			false,
			egui::Color32::TRANSPARENT,
			stroke,
		));
	ui.painter().line_segment(
		[egui::pos2(x + 5.0, y), egui::pos2(gutter.right(), y)],
		stroke,
	);
}
#[derive(Clone, Copy)]
struct RowGrouping {
	starts_day: bool,
	grouped: bool,
}
impl RowGrouping {
	const FIRST: Self = Self {
		starts_day: true,
		grouped: false,
	};

	fn new(
		previous: Option<&Message>,
		message: &Message,
		boundary: Option<Id>,
		starts_day: bool,
	) -> Self {
		let grouped = !starts_day
			&& previous.is_some_and(|previous| {
				previous.author.id == message.author.id
					&& previous.author.account_label() == message.author.account_label()
					// One webhook posts for many senders (PluralKit, bridges), so its ID alone
					// does not name the sender: the shown name and avatar do.
					&& (!message.author.webhook
						|| (previous.author.name == message.author.name
							&& previous.author.avatar == message.author.avatar))
					&& (previous.author.kind == model::AccountKind::VerifiedBot)
						== (message.author.kind == model::AccountKind::VerifiedBot)
					&& message.reply_to.is_none()
					&& message.interaction.is_none()
					&& !message.ephemeral
					&& !previous.ephemeral
					&& !message.unsupported
					&& !previous.unsupported
					&& !message.extra_content.any()
					&& !previous.extra_content.any()
					&& boundary != Some(message.id)
					&& snowflake_seconds(message.id) - snowflake_seconds(previous.id) < 300
			});
		Self {
			starts_day,
			grouped,
		}
	}
}

pub(crate) fn mentions_viewer(message: &Message, state: &State) -> bool {
	let viewer = state.user.as_ref().map(|user| user.id);
	if viewer.is_some_and(|viewer| message.author.id == viewer) {
		return false;
	}
	message.mention_everyone
		|| viewer.is_some_and(|viewer| message.mentions.iter().any(|mention| mention.id == viewer))
		|| (viewer.is_some()
			&& state
				.channel(message.channel)
				.and_then(|channel| channel.guild)
				.and_then(|guild| state.permissions.guilds.get(&guild))
				.and_then(|guild| guild.member.as_ref())
				.is_some_and(|member| {
					message
						.mention_roles
						.iter()
						.any(|role| member.roles.contains(role))
				}))
}
/// Selection order for a pending row: after every snowflake (which stay below 2^63), in the
/// order its snowflake-shaped nonce was made.
fn pending_order(nonce: &str) -> u64 {
	nonce
		.parse::<u64>()
		.map_or(u64::MAX, |nonce| nonce | 1 << 63)
}

fn row_key(message: &Message, grouping: RowGrouping, boundary: Option<Id>, state: &State) -> u64 {
	let mut key = DefaultHasher::new();
	layout_key(message).hash(&mut key);
	grouping.grouped.hash(&mut key);
	grouping.starts_day.hash(&mut key);
	(boundary == Some(message.id)).hash(&mut key);
	crate::mentions::presentation_fingerprint(state, message).hash(&mut key);
	key.finish()
}
struct RowLayout<'a> {
	message: &'a Message,
	key: u64,
	deleted: bool,
	grouped: bool,
	/// Set on the first row of a run of blocked or ignored authors' messages.
	fold: Option<Fold>,
}
/// A folded row leads its own group: the run's bar sits between it and the row above.
fn fold_grouping(mut grouping: RowGrouping, fold: Option<Fold>) -> RowGrouping {
	if fold.is_some() {
		grouping.grouped = false;
	}
	grouping
}
/// Rows as laid out: consecutive messages from known blocked (or ignored) authors fold into
/// their first message's row unless one of them is in `expanded`. A run ends at a day or
/// unread divider so both stay visible, and the thread starter never folds.
fn inspect_layout<'a>(
	state: &'a State,
	starter: Option<&'a Message>,
	(hide_blocked, hide_ignored): (bool, bool),
	boundary: Option<Id>,
	expanded: &[Id],
) -> Vec<RowLayout<'a>> {
	let starter_id = starter.map(|message| message.id);
	let messages: Vec<&Message> = starter
		.into_iter()
		.chain(display_rows(state, hide_blocked, hide_ignored))
		.collect();
	let mut rows = Vec::with_capacity(messages.len());
	let mut previous = None;
	let mut previous_day = None;
	let mut index = 0;
	while let Some(&head) = messages.get(index) {
		let day = timestamp(head.id).date();
		let kind = (Some(head.id) != starter_id)
			.then(|| fold_kind(state, head))
			.flatten();
		let end = kind.map_or(index + 1, |kind| {
			let rest = messages[index + 1..]
				.iter()
				.take_while(|next| {
					fold_kind(state, next) == Some(kind)
						&& timestamp(next.id).date() == day
						&& boundary != Some(next.id)
				})
				.count();
			index + 1 + rest
		});
		let run = &messages[index..end];
		let fold = kind.map(|kind| Fold {
			kind,
			count: run.len(),
			last: run[run.len() - 1].id,
			expanded: run.iter().any(|message| expanded.contains(&message.id)),
		});
		let shown = if fold.is_some_and(|fold| !fold.expanded) {
			&run[..1]
		} else {
			run
		};
		for (offset, &message) in shown.iter().enumerate() {
			let fold = fold.filter(|_| offset == 0);
			let day = timestamp(message.id).date();
			let starts_day = previous_day.replace(day) != Some(day);
			let grouping = fold_grouping(
				RowGrouping::new(previous.replace(message), message, boundary, starts_day),
				fold,
			);
			rows.push(RowLayout {
				message,
				key: fold_key(row_key(message, grouping, boundary, state), fold),
				deleted: state.timeline.is_deleted(message.id),
				grouped: grouping.grouped,
				fold,
			});
		}
		index = end;
	}
	rows
}
/// Discord's bar for a run of blocked or ignored authors' messages: "N Blocked Messages —
/// Show messages", or "Hide" while the run is open. Returns whether the action was used and
/// the bar's outer bounds.
fn fold_bar(ui: &mut egui::Ui, fold: Fold, compact: bool) -> (bool, egui::Rect) {
	let colors = crate::design::palette(ui);
	let label = match fold.kind {
		FoldKind::Blocked => "timeline-folded-blocked-messages",
		FoldKind::Ignored => "timeline-folded-ignored-messages",
	};
	let action = if fold.expanded {
		"timeline-folded-messages-hide"
	} else {
		"timeline-folded-messages-show"
	};
	let vertical = if compact { 2 } else { 4 };
	let shown = egui::Frame::NONE
		.inner_margin(egui::Margin {
			left: 16,
			right: 16,
			top: vertical,
			bottom: vertical,
		})
		.show(ui, |ui| {
			ui.allocate_ui_with_layout(
				egui::vec2(ui.available_width(), 22.0),
				egui::Layout::left_to_right(egui::Align::Center),
				|ui| {
					ui.spacing_mut().item_spacing.x = 8.0;
					// The glyph takes the avatar's column so the text lines up with names.
					let (gutter, _) = ui.allocate_exact_size(
						egui::vec2(if compact { 16.0 } else { 40.0 }, 16.0),
						egui::Sense::hover(),
					);
					crate::icons::paint(
						ui.painter(),
						crate::icons::Icon::EyeSlash,
						egui::Rect::from_center_size(gutter.center(), egui::vec2(16.0, 16.0)),
						colors.muted,
					);
					ui.add(
						egui::Label::new(
							RichText::new(crate::i18n::translate_count(label, fold.count, &[]))
								.size(14.0)
								.color(colors.muted),
						)
						.truncate(),
					);
					ui.label(RichText::new("\u{2014}").size(14.0).color(colors.muted));
					ui.add(egui::Link::new(
						RichText::new(crate::i18n::translate_count(action, fold.count, &[]))
							.size(14.0)
							.color(colors.link),
					))
					.clicked()
				},
			)
			.inner
		});
	(shown.inner, shown.response.rect)
}
fn divider(
	ui: &mut egui::Ui,
	label: String,
	unread: bool,
	compact: bool,
	order: Option<egui::text_selection::SelectionOrder>,
) {
	let colors = crate::design::palette(ui);
	let color = if unread { colors.danger } else { colors.muted };
	ui.add_space(if compact { 8.0 } else { 16.0 });
	// `horizontal` would take the theme's taller control height.
	ui.allocate_ui_with_layout(
		egui::vec2(ui.available_width(), 20.0),
		egui::Layout::left_to_right(egui::Align::Center),
		|ui| {
			ui.add_space(16.0);
			let font = egui::FontId::new(12.0, crate::design::semibold_family(ui.ctx()));
			let text = ui.painter().layout_no_wrap(label.clone(), font, color);
			let (rect, response) = ui.allocate_exact_size(
				egui::vec2((ui.available_width() - 16.0).max(0.0), 20.0),
				crate::select::band_sense(),
			);
			response.widget_info(|| {
				egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), &label)
			});
			let pos = egui::pos2(
				rect.center().x - text.size().x / 2.0,
				rect.center().y - text.size().y / 2.0,
			);
			let gap = (rect.width() - text.size().x - 24.0).max(0.0) / 2.0;
			for (a, b) in [
				(rect.left(), rect.left() + gap),
				(rect.right() - gap, rect.right()),
			] {
				ui.painter().line_segment(
					[
						egui::pos2(a, rect.center().y),
						egui::pos2(b, rect.center().y),
					],
					egui::Stroke::new(1.0, if unread { color } else { colors.border }),
				);
			}
			// Like chat text, a rule joins the selection only when shown and no menu owns the
			// pointer: a selection treats an end missing between shown labels as removed.
			if egui::Popup::is_any_open(ui.ctx()) || !ui.is_rect_visible(response.rect) {
				ui.painter().galley(pos, text, color);
			} else {
				egui::text_selection::LabelSelectionState::ordered_label_text_selection(
					ui,
					&response,
					pos,
					text,
					color,
					egui::Stroke::NONE,
					order,
				);
			}
			if response.hovered() {
				ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
			}
		},
	);
	ui.add_space(if compact { 2.0 } else { 4.0 });
}
/// A hover-bar reaction: its emoji, whether the reader already reacted, and whether it toggles now.
fn quick_reaction(
	state: &State,
	message: &Message,
	text: &str,
) -> (model::ReactionEmoji, bool, bool) {
	let emoji = model::ReactionEmoji {
		id: None,
		name: Some(text.to_owned()),
	};
	let reactions = state.reactions.display(message);
	let reacted = reactions
		.and_then(|items| items.iter().find(|r| r.emoji.same(&emoji)))
		.is_some_and(|r| r.me);
	let enabled = reactions.is_some()
		&& !state.reactions.busy()
		&& state.can_react(message.id, Some(&emoji), !reacted);
	(emoji, reacted, enabled)
}
fn action_button(ui: &mut egui::Ui, icon: crate::icons::Icon, label: &str) -> egui::Response {
	crate::icons::button_immediate(ui, icon, 28.0, label)
}

/// Whether Translate has text to send. The URL itself is built only when Translate is
/// clicked, so hovering a message never serializes its text.
fn translatable(message: &Message) -> bool {
	!crate::i18n::message_text(message).trim().is_empty()
}

/// Uses the existing reviewed external-link flow; no message text leaves Serein silently.
/// Very large messages are bounded before constructing a browser URL; the flag is true when
/// only the start of the text fits, so the confirmation can say so.
fn translation_url(message: &Message) -> Option<(String, bool)> {
	fn candidate(text: &str) -> Option<String> {
		let mut url = url::Url::parse("https://translate.google.com/").ok()?;
		url.query_pairs_mut()
			.append_pair("sl", "auto")
			.append_pair("tl", "en")
			.append_pair("op", "translate")
			.append_pair("text", text);
		Some(url.into())
	}
	let text = crate::i18n::message_text(message);
	let text = text.trim();
	if text.is_empty() {
		return None;
	}
	let mut high = text.len().min(2048);
	while !text.is_char_boundary(high) {
		high -= 1;
	}
	let mut boundaries: Vec<usize> = text
		.char_indices()
		.map(|(index, _)| index)
		.filter(|index| *index <= high)
		.chain(std::iter::once(high))
		.collect();
	boundaries.dedup();
	high = boundaries.len() - 1;
	let mut low = 0;
	while low < high {
		let middle = (low + high).div_ceil(2);
		let end = boundaries[middle];
		if candidate(&text[..end])?.len() <= 2048 {
			low = middle;
		} else {
			high = middle - 1;
		}
	}
	(low > 0).then(|| {
		let end = boundaries[low];
		(
			candidate(&text[..end]).expect("validated translation URL"),
			end < text.len(),
		)
	})
}

/// One transient confirmation for all direct copy actions; never retains copied text.
fn copy_action_button(
	ui: &mut egui::Ui,
	icon: crate::icons::Icon,
	label: &str,
	key: egui::Id,
	feedback: &mut Option<(egui::Id, f64)>,
	text: impl FnOnce() -> String,
) -> egui::Response {
	let now = ui.input(|input| input.time);
	if feedback.is_some_and(|(_, at)| now - at >= 1.5) {
		*feedback = None;
	}
	let age = feedback
		.filter(|(id, _)| *id == key)
		.map(|(_, at)| now - at);
	let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(28.0), egui::Sense::click());
	let clicked = response.clicked();
	if clicked {
		ui.ctx().copy_text(text());
		*feedback = Some((key, now));
	}
	let age = if clicked { Some(0.0) } else { age };
	let colors = crate::design::palette(ui);
	if response.hovered() || response.has_focus() {
		ui.painter().rect_filled(rect, 6, colors.hover);
	}
	let label = crate::i18n::translate(if age.is_some() {
		"updates-update-settings-copied"
	} else {
		label
	});
	let (icon, scale, color) = if let Some(age) = age {
		let t = (age as f32 / 0.2).clamp(0.0, 1.0);
		let scale =
			0.65 + 0.35 * (1.0 - (1.0 - t).powi(3)) + 0.12 * (std::f32::consts::PI * t).sin();
		if age < 0.2 {
			ui.ctx().request_repaint();
		} else {
			ui.ctx()
				.request_repaint_after(std::time::Duration::from_secs_f64(1.5 - age));
		}
		(crate::icons::Icon::Check, scale, colors.positive)
	} else {
		(
			icon,
			1.0,
			if response.hovered() || response.has_focus() {
				colors.text_strong
			} else {
				colors.muted
			},
		)
	};
	crate::icons::paint(
		ui.painter(),
		icon,
		egui::Rect::from_center_size(
			rect.center(),
			egui::Vec2::splat(crate::icons::button_glyph_size(28.0) * scale),
		),
		color,
	);
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
	crate::icons::immediate_tooltip(response, &label)
}

#[cfg(all(debug_assertions, feature = "demo"))]
pub fn debug_copy_feedback_check() {
	let ctx = egui::Context::default();
	crate::design::apply(&ctx);
	let key = egui::Id::unique("debug-copy");
	let mut feedback = None;
	let mut frame = |time, events| {
		ctx.run_ui(
			egui::RawInput {
				time: Some(time),
				events,
				..Default::default()
			},
			|ui| {
				copy_action_button(
					ui,
					crate::icons::Icon::Copy,
					"message-menu-copy",
					key,
					&mut feedback,
					|| "Synthetic copied message".into(),
				);
			},
		)
	};
	let initial = frame(0.0, vec![]);
	let point = egui::pos2(14.0, 14.0);
	frame(
		0.1,
		vec![
			egui::Event::PointerMoved(point),
			egui::Event::PointerButton {
				pos: point,
				button: egui::PointerButton::Primary,
				pressed: true,
				modifiers: egui::Modifiers::SHIFT,
			},
		],
	)
	.drop_without_applying_deltas();
	let copied = frame(
		0.2,
		vec![egui::Event::PointerButton {
			pos: point,
			button: egui::PointerButton::Primary,
			pressed: false,
			modifiers: egui::Modifiers::SHIFT,
		}],
	);
	assert!(copied.platform_output.commands.iter().any(|command|
		matches!(command, egui::OutputCommand::CopyText(text) if text == "Synthetic copied message")));
	let settled = frame(0.5, vec![]);
	let expired = frame(1.8, vec![]);
	let icon = |output: &egui::FullOutput| {
		output
			.shapes
			.iter()
			.find_map(|shape| match &shape.shape {
				egui::Shape::Mesh(mesh) => Some((mesh.vertices[0].uv, mesh.calc_bounds().width())),
				_ => None,
			})
			.expect("copy action icon")
	};
	assert_ne!(
		icon(&initial).0,
		icon(&copied).0,
		"copy changes to a checkmark"
	);
	assert!(
		icon(&copied).1 < icon(&settled).1,
		"checkmark grows into place"
	);
	assert_eq!(
		icon(&initial).0,
		icon(&expired).0,
		"copy icon returns after confirmation"
	);
	assert!(settled.platform_output.commands.is_empty());
	assert!(expired.platform_output.commands.is_empty());
	for output in [initial, copied, settled, expired] {
		output.drop_without_applying_deltas();
	}
	println!("Copy action clipboard, animated checkmark and expiry checks passed.");
}

enum DeletedLocalAction {
	ToggleHighlight,
	Remove,
}

fn deleted_message_actions(popup: egui::Popup<'_>, action: &mut Option<DeletedLocalAction>) {
	popup.show(|ui| {
		crate::design::menu_scroll(ui, |ui| {
			if ui
				.add(crate::design::menu_btn(
					ui,
					&crate::i18n::translate(
						"timeline-deleted-message-actions-toggle-deleted-highlight",
					),
				))
				.clicked()
			{
				*action = Some(DeletedLocalAction::ToggleHighlight);
				ui.close();
			}
			if ui
				.add(crate::design::menu_btn(
					ui,
					&crate::i18n::translate("timeline-deleted-message-actions-remove-message"),
				))
				.clicked()
			{
				*action = Some(DeletedLocalAction::Remove);
				ui.close();
			}
		});
	});
}
/// Whether the first paragraph's first strong character reads right to left (bidi P2).
fn starts_rtl(text: &str) -> bool {
	use unicode_bidi::BidiClass::{AL, B, L, R};
	text.chars()
		.map(unicode_bidi::bidi_class)
		.find(|class| matches!(class, L | R | AL | B))
		.is_some_and(|class| matches!(class, R | AL))
}

/// Fills a message's action menu, including plugin message actions, and records the chosen
/// plugin action with the message it applies to.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn message_actions(
	popup: egui::Popup<'_>,
	(message, link, extension_actions, extension_request): (
		&Message,
		Option<&str>,
		&[crate::extensions_ui::MenuAction],
		&mut Option<(
			crate::extensions_ui::MenuAction,
			String,
			crate::extensions_ui::MessageTarget,
		)>,
	),
	actions: (bool, bool, bool, bool, bool),
	selection: (
		Option<&mut Option<Id>>,
		Option<&mut Option<Id>>,
		&mut Option<Id>,
	),
	editing: (&mut Option<(Id, Id, String)>, &mut bool),
	deleting: &mut Option<(Id, Id)>,
	clearing: (&mut Option<(Id, Id)>, &mut Option<(Id, Id)>),
	pin: (bool, bool, &mut Option<(Id, Id, bool)>),
	thread: (bool, &mut Option<(Id, Id)>),
	forward: (bool, &mut Option<Id>),
	context_commands: Vec<model::application_commands::Command>,
	context_request: &mut Option<(Id, Id, Id)>,
	catalog_state: (bool, Option<&'static str>, bool),
	view_reactions: Option<(
		model::ReactionEmoji,
		&mut Option<(Id, model::ReactionEmoji, bool)>,
	)>,
) {
	let (mark_read, mark_unread, reply) = selection;
	let (editing, edit_started) = editing;
	let (own, can_reply, can_edit, can_delete, can_clear_embeds) = actions;
	let (clear_embeds, clear_embeds_direct) = clearing;
	let (can_pin, pinned, pin_request) = pin;
	let (can_thread, thread_request) = thread;
	let copy_selection = crate::select::menu_copy(
		popup.ctx(),
		popup.get_id(),
		crate::select::has_selection(popup.ctx()),
	);
	popup.show(|ui| {
		crate::design::menu_scroll(ui, |ui| {
			let target = crate::extensions_ui::MessageTarget {
				channel: message.channel,
				message: message.id,
				author: message.author.id,
			};
			let mut chosen = crate::extensions_ui::message_menu_group(ui, extension_actions);
			chosen = chosen.or(crate::extensions_ui::message_menu_slot(
				ui,
				extension_actions,
				extensions::Placement::Top,
			));
			if copy_selection
				&& ui
					.add(crate::design::menu_btn(
						ui,
						&crate::i18n::translate("timeline-message-actions-copy"),
					))
					.clicked()
			{
				crate::select::request_copy(ui.ctx());
				ui.close();
			}
			if ui
				.add(crate::design::menu_btn(
					ui,
					&crate::i18n::translate("message-menu-copy"),
				))
				.clicked()
			{
				ui.ctx()
					.copy_text(crate::i18n::message_text(message).into_owned());
				ui.close();
			}
			// Plugin entries placed after the copy entries, where Discord places Translate.
			chosen = chosen.or(crate::extensions_ui::message_menu_slot(
				ui,
				extension_actions,
				extensions::Placement::AfterCopy,
			));
			if let Some(link) = link
				&& ui
					.add(crate::design::menu_btn(
						ui,
						&crate::i18n::translate("timeline-message-actions-copy-message-link"),
					))
					.clicked()
			{
				ui.ctx().copy_text(link.to_owned());
				ui.close();
			}
			if ui
				.add(crate::design::menu_btn(
					ui,
					&crate::i18n::translate("timeline-message-actions-copy-message-id"),
				))
				.clicked()
			{
				ui.ctx().copy_text(message.id.to_string());
				ui.close();
			}
			if ui
				.add_enabled(
					can_reply,
					crate::design::menu_btn(
						ui,
						&crate::i18n::translate("timeline-message-actions-reply"),
					),
				)
				.clicked()
			{
				*reply = Some(message.id);
				ui.close();
			}
			if ui
				.add_enabled(
					forward.0,
					crate::design::menu_btn(
						ui,
						&crate::i18n::translate("timeline-message-actions-forward"),
					),
				)
				.clicked()
			{
				*forward.1 = Some(message.id);
				ui.close();
			}
			if can_thread
				&& ui
					.add(crate::design::menu_btn(
						ui,
						&crate::i18n::translate("timeline-message-actions-create-thread"),
					))
					.clicked()
			{
				*thread_request = Some((message.channel, message.id));
				ui.close();
			}
			if let Some((emoji, view)) = view_reactions
				&& ui
					.add(crate::design::menu_btn(
						ui,
						&crate::i18n::translate("timeline-message-actions-view-reactions"),
					))
					.clicked()
			{
				*view = Some((message.id, emoji, true));
				ui.close();
			}
			if ui
				.add_enabled(
					mark_read.is_some(),
					crate::design::menu_btn(
						ui,
						&crate::i18n::translate("timeline-message-actions-mark-read-through-here"),
					),
				)
				.clicked()
			{
				if let Some(mark_read) = mark_read {
					*mark_read = Some(message.id);
				}
				ui.close();
			}
			if ui
				.add_enabled(
					mark_unread.is_some(),
					crate::design::menu_btn(
						ui,
						&crate::i18n::translate("timeline-message-actions-mark-unread"),
					),
				)
				.clicked()
			{
				if let Some(mark_unread) = mark_unread {
					*mark_unread = Some(message.id);
				}
				ui.close();
			}
			if ui
				.add_enabled(
					can_pin,
					crate::design::menu_btn(
						ui,
						&crate::i18n::translate_if_key(if pinned {
							"timeline-message-actions-unpin-message"
						} else {
							"timeline-message-actions-pin-message"
						}),
					),
				)
				.clicked()
			{
				*pin_request = Some((message.channel, message.id, !pinned));
				ui.close();
			}
			if own || can_delete {
				ui.separator();
			}
			if own
				&& ui
					.add_enabled(
						can_edit,
						crate::design::menu_btn(
							ui,
							&crate::i18n::translate("timeline-message-actions-edit-message"),
						),
					)
					.clicked()
			{
				*editing = Some((message.channel, message.id, message.content.clone()));
				*edit_started = true;
				ui.close();
			}
			if own
				&& can_clear_embeds
				&& !message.embeds.is_empty()
				&& !message.embeds_suppressed
				&& ui
					.add(crate::design::menu_btn(
						ui,
						&crate::i18n::translate("timeline-message-actions-remove-all-embeds"),
					))
					.clicked()
			{
				if ui.input(|i| i.modifiers.shift) {
					*clear_embeds_direct = Some((message.channel, message.id));
				} else {
					*clear_embeds = Some((message.channel, message.id));
				}
				ui.close();
			}
			if (own || can_delete)
				&& ui
					.add_enabled(
						can_delete,
						crate::design::menu_btn_rich(
							ui,
							crate::design::regular(
								ui,
								crate::i18n::translate("timeline-message-actions-delete-message"),
								crate::design::MENU_TEXT_SIZE,
							)
							.color(crate::design::palette(ui).danger),
						),
					)
					.clicked()
			{
				*deleting = Some((message.channel, message.id));
				ui.close();
			}
			if context_commands.is_empty() && (catalog_state.0 || catalog_state.2) {
				ui.separator();
				if catalog_state.0 {
					ui.small(crate::i18n::translate(
						"slash-commands-list-loading-application-commands",
					));
				} else if ui
					.add(crate::design::menu_btn(
						ui,
						&crate::i18n::translate(
							"slash-commands-footer-refresh-application-commands",
						),
					))
					.clicked()
				{
					ui.ctx().data_mut(|data| {
						data.insert_temp(
							egui::Id::unique("context-catalog-request"),
							Some(message.channel),
						);
					});
					ui.close();
				}
			}
			if !context_commands.is_empty() {
				ui.separator();
				let mut picked: Option<model::Id> = None;
				crate::design::apps_submenu(
					ui,
					&crate::i18n::translate("timeline-message-actions-apps"),
					&context_commands,
					true,
					&mut |cmd| picked = Some(cmd.id),
				);
				if let Some(command_id) = picked {
					*context_request = Some((message.channel, command_id, message.id));
					ui.close();
				}
			}
			if extension_actions
				.iter()
				.any(|action| action.slot == Some(extensions::Placement::Bottom))
			{
				ui.separator();
				chosen = chosen.or(crate::extensions_ui::message_menu_slot(
					ui,
					extension_actions,
					extensions::Placement::Bottom,
				));
			}
			if let Some(action) = chosen {
				*extension_request = Some((action, message.display_text().into_owned(), target));
			}
		});
	});
}
/// Flat strip painted over the timeline edge; `add` lays out its contents left to right.
fn overlay_bar(
	ui: &mut egui::Ui,
	rect: egui::Rect,
	fill: egui::Color32,
	radius: egui::CornerRadius,
	add: impl FnOnce(&mut egui::Ui),
) {
	if radius.sw == 0 {
		// Bottom bars cast a soft shadow upward onto the messages behind them.
		ui.painter().rect_filled(
			rect.expand2(egui::vec2(1.0, 0.0))
				.translate(egui::vec2(0.0, -1.0)),
			egui::CornerRadius {
				nw: 9,
				ne: 9,
				sw: 0,
				se: 0,
			},
			egui::Color32::from_black_alpha(48),
		);
	}
	ui.painter().rect_filled(rect, radius, fill);
	let mut bar = ui.new_child(
		egui::UiBuilder::new()
			.scope_id(ui.make_persistent_id(("timeline-overlay", radius.sw == 0)))
			.max_rect(rect.shrink2(egui::vec2(12.0, 0.0)))
			.layout(egui::Layout::left_to_right(egui::Align::Center)),
	);
	bar.spacing_mut().item_spacing.x = 8.0;
	add(&mut bar);
}
/// "Back to the live edge" control floating over the bottom-right of the conversation: a round
/// arrow, or an accent pill naming the messages that arrived below while the reader was away.
fn present_control(
	ui: &mut egui::Ui,
	area: egui::Rect,
	unread: bool,
	new_below: Option<&str>,
) -> (egui::Rect, bool) {
	let colors = crate::design::palette(ui);
	let size = 38.0;
	let galley = new_below.map(|label| {
		egui::WidgetText::from(crate::design::medium(ui, label, 14.0).color(colors.accent_text))
			.into_galley(
				ui,
				Some(egui::TextWrapMode::Truncate),
				(area.width() - 32.0 - size).max(size),
				egui::TextStyle::Body,
			)
	});
	let width = galley
		.as_ref()
		.map_or(size, |galley| 16.0 + galley.size().x + 6.0 + 18.0 + 12.0);
	let rect = egui::Rect::from_min_size(
		egui::pos2(
			area.right() - 16.0 - width,
			area.bottom() - crate::typing::OVERLAY_HEIGHT - 10.0 - size,
		),
		egui::vec2(width, size),
	);
	let response = ui.interact(
		rect,
		ui.make_persistent_id("timeline-present"),
		egui::Sense::click(),
	);
	let painter = ui.painter();
	let radius = egui::CornerRadius::same((size / 2.0) as u8);
	painter.rect_filled(
		rect.translate(egui::vec2(0.0, 1.5)),
		radius,
		egui::Color32::from_black_alpha(52),
	);
	let accent = unread || galley.is_some();
	let fill = if accent {
		colors.accent
	} else {
		colors.raised.to_opaque()
	};
	let fill = if response.hovered() {
		fill.gamma_multiply(1.12)
	} else {
		fill
	};
	painter.rect_filled(rect, radius, fill);
	if !accent {
		painter.rect_stroke(
			rect,
			radius,
			egui::Stroke::new(1.0, colors.border),
			egui::StrokeKind::Inside,
		);
	}
	let color = if accent {
		colors.accent_text
	} else {
		colors.text_strong
	};
	let arrow_center = if let Some(galley) = &galley {
		let text_pos = egui::pos2(rect.left() + 16.0, rect.center().y - galley.size().y / 2.0);
		painter.galley(text_pos, galley.clone(), color);
		egui::pos2(rect.right() - 12.0 - 9.0, rect.center().y)
	} else {
		rect.center()
	};
	crate::icons::paint(
		painter,
		crate::icons::Icon::ArrowDown,
		egui::Rect::from_center_size(arrow_center, egui::Vec2::splat(18.0)),
		color,
	);
	if response.has_focus() {
		painter.rect_stroke(
			rect.expand(2.0),
			egui::CornerRadius::same((size / 2.0 + 2.0) as u8),
			egui::Stroke::new(1.0, colors.accent),
			egui::StrokeKind::Outside,
		);
	}
	let name = crate::i18n::translate("timeline-present-control-jump-to-present");
	let name = new_below.map_or(name.clone(), |label| format!("{label} · {name}"));
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
	let clicked = response
		.on_hover_text(if unread || new_below.is_some() {
			crate::i18n::translate("timeline-present-control-new-messages-below-jump-to-present")
		} else {
			crate::i18n::translate("timeline-present-control-jump-to-present")
		})
		.clicked();
	(rect, clicked)
}
/// Frameless text action with a trailing arrow glyph, for use inside [`overlay_bar`].
fn bar_button(
	ui: &mut egui::Ui,
	label: &str,
	icon: crate::icons::Icon,
	color: egui::Color32,
) -> egui::Response {
	// Right-to-left layouts place the first item at the right edge, so the glyph goes first.
	let rtl = ui.layout().horizontal_placement() == egui::Align::Max;
	let glyph = |ui: &mut egui::Ui| {
		crate::icons::inline(ui, icon, 14.0, color);
	};
	if rtl {
		glyph(ui);
	}
	ui.spacing_mut().item_spacing.x = 4.0;
	let response = ui.add(
		egui::Button::new(crate::design::medium(ui, label, 13.0).color(color))
			.frame(false)
			.small(),
	);
	if !rtl {
		glyph(ui);
	}
	ui.spacing_mut().item_spacing.x = 12.0;
	response
}

fn banner_rect(area: egui::Rect) -> egui::Rect {
	egui::Rect::from_min_size(
		egui::pos2(area.left() + 16.0, area.top()),
		egui::vec2((area.width() - 32.0).max(120.0), 28.0),
	)
}

/// Returns whether the reader asked to jump to unread or mark the channel read.
/// Discord's unread bar; `summary` is "N new messages since HH:MM" once the divider is loaded.
fn unread_banner(
	ui: &mut egui::Ui,
	rect: egui::Rect,
	jump: bool,
	summary: Option<&str>,
) -> (bool, bool) {
	let colors = crate::design::palette(ui);
	let mut jump_unread = false;
	let mut mark_read = false;
	let text = colors.accent_text;
	overlay_bar(
		ui,
		rect,
		colors.accent,
		egui::CornerRadius {
			nw: 0,
			ne: 0,
			sw: 8,
			se: 8,
		},
		|ui| {
			// Buttons first, so a long summary truncates into the space they leave.
			ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
				let mark = crate::i18n::translate("timeline-unread-banner-mark-as-read");
				if bar_button(ui, &mark, crate::icons::Icon::Check, text).clicked() {
					mark_read = true;
				}
				let jump_label = crate::i18n::translate("timeline-unread-banner-jump-to-unread");
				if jump && bar_button(ui, &jump_label, crate::icons::Icon::ArrowUp, text).clicked()
				{
					jump_unread = true;
				}
				ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
					ui.add(
						egui::Label::new(
							crate::design::medium(
								ui,
								summary.map_or_else(
									|| {
										crate::i18n::translate(
											"timeline-unread-banner-unread-messages",
										)
									},
									str::to_owned,
								),
								13.0,
							)
							.color(text),
						)
						.truncate(),
					);
				});
			});
		},
	);
	(jump_unread, mark_read)
}
/// Discord-style system row: muted sentence, strong clickable names, inline timestamp.
#[allow(clippy::too_many_arguments)]
fn show_system(
	ui: &mut egui::Ui,
	system: &model::SystemMessage,
	compact_notice: bool,
	time: time::OffsetDateTime,
	state: &State,
	profile: &mut crate::profiles::ProfileSession,
	user_action: &mut Option<crate::user_menu::Action>,
	surface: &mut crate::select::Surface,
	// A "started a thread" row: the known thread, its channel, and where clicks go.
	thread: Option<(Option<Id>, Id)>,
	targets: (&mut Option<Id>, &mut Option<Id>),
) {
	let (open_thread, open_all) = targets;
	{
		let colors = crate::design::palette(ui);
		let body_size = egui::TextStyle::Body.resolve(ui.style()).size;
		let control_height = ui.spacing().interact_size.y;
		if compact_notice {
			ui.spacing_mut().interact_size.y = MESSAGE_LINE;
		}
		ui.horizontal_wrapped(|ui| {
			ui.spacing_mut().item_spacing = egui::vec2(0.0, 2.0);
			for segment in &crate::i18n::system_segments(system) {
				if !segment.strong {
					let (pos, galley, response) =
						egui::Label::new(RichText::new(&segment.text).color(colors.muted))
							.wrap()
							.selectable(false)
							.layout_in_ui(ui);
					surface.run(ui, &response, pos, galley, Vec::new());
					continue;
				}
				let text =
					crate::design::medium(ui, &segment.text, body_size).color(colors.text_strong);
				let Some(user) = &segment.user else {
					// The thread name in a "started a thread" row opens the thread itself.
					if let Some((Some(id), _)) = thread {
						let response = ui
							.add(egui::Label::new(text).sense(egui::Sense::click()))
							.on_hover_cursor(egui::CursorIcon::PointingHand)
							.on_hover_text(crate::i18n::translate_args(
								"timeline-open-thread",
								&[("thread", &segment.text)],
							));
						surface.keep(&response);
						if response.clicked() {
							*open_thread = Some(id);
						}
						continue;
					}
					let (pos, galley, response) = egui::Label::new(text)
						.wrap()
						.selectable(false)
						.layout_in_ui(ui);
					surface.run(ui, &response, pos, galley, Vec::new());
					continue;
				};
				let response = ui
					.add(egui::Label::new(text).sense(egui::Sense::click()))
					.on_hover_cursor(egui::CursorIcon::PointingHand);
				surface.keep(&response);
				crate::user_menu::show(
					&response,
					state,
					user,
					crate::user_menu::Place::Open,
					profile,
					user_action,
				);
				profile.person_click(ui, &response, None, user);
			}
			if let Some((_, parent)) = thread {
				let (pos, galley, response) = egui::Label::new(
					RichText::new(crate::i18n::translate("timeline-show-system-see-all"))
						.color(colors.muted),
				)
				.wrap()
				.selectable(false)
				.layout_in_ui(ui);
				surface.run(ui, &response, pos, galley, Vec::new());
				ui.add_space(4.0);
				let all = ui
					.add(
						egui::Label::new(
							crate::design::medium(
								ui,
								crate::i18n::translate("timeline-threads"),
								body_size,
							)
							.color(colors.text_strong),
						)
						.sense(egui::Sense::click()),
					)
					.on_hover_cursor(egui::CursorIcon::PointingHand)
					.on_hover_text(crate::i18n::translate(
						"timeline-show-system-open-this-channels-threads",
					));
				surface.keep(&all);
				if all.clicked() {
					*open_all = Some(parent);
				}
				let (pos, galley, response) =
					egui::Label::new(RichText::new(".").color(colors.muted))
						.wrap()
						.selectable(false)
						.layout_in_ui(ui);
				surface.run(ui, &response, pos, galley, Vec::new());
			}
			ui.add_space(8.0);
			let stamp = ui
				.label(
					RichText::new(crate::local_time::header(time))
						.size(12.0)
						.color(colors.muted),
				)
				.on_hover_text_with(|| crate::local_time::full(time));
			surface.exclude(stamp.rect);
		});
		if compact_notice {
			ui.spacing_mut().interact_size.y = control_height;
		}
	}
}
const MARK_READ_QUEUE: usize = 4;

impl TimelineView {
	pub(super) fn show_fullscreen_video(&mut self, ctx: &egui::Context, state: &State) -> bool {
		if self.video.is_fullscreen() {
			// Runs before the timeline lays out, so the tweak is read directly.
			let hide_blocked =
				crate::interface_tweaks::on(ctx, extensions::InterfaceTweak::HiddenBlockedMessages);
			let origin = self.video.origin;
			let current = self
				.video
				.active
				.as_ref()
				.and_then(|(channel, id, attachment)| {
					state
						.timeline
						.get(*id)
						.or_else(|| {
							state
								.interactions
								.ephemeral
								.iter()
								.find(|message| message.id == *id)
						})
						.filter(|message| {
							state.selected == Some(*channel)
								&& !(hide_blocked
									&& state.user_blocked(message.author.id) == Some(true))
								&& message.channel == *channel
								&& crate::video::holds(message, attachment, origin)
								&& self.fullscreen_consent(message, attachment, origin)
						})
						.map(|message| (message, attachment.clone()))
				});
			if let Some((message, attachment)) = current {
				self.video.show_fullscreen(
					ctx,
					message,
					&attachment,
					&mut self.download,
					&mut self.opening,
					state.demo,
				);
				return true;
			} else {
				self.video.stop();
			}
		}
		false
	}

	/// Whether the card still shows the fullscreen stage's media: revealed, or not a spoiler. An
	/// embed's file name comes from its link, not a Discord spoiler, so an embed stage follows its
	/// card's spoiler-marked text and the file-name rule stays with attachments.
	fn fullscreen_consent(
		&self,
		message: &Message,
		attachment: &model::Attachment,
		origin: crate::video::VideoOrigin,
	) -> bool {
		self.revealed.get(&message.id).is_some_and(|reveal| {
			reveal.matches(message)
				&& match origin {
					crate::video::VideoOrigin::Embed => reveal.media,
					crate::video::VideoOrigin::Attachment => {
						reveal.attachment_revealed(attachment.id)
					}
				}
		}) || match origin {
			crate::video::VideoOrigin::Embed => !crate::embeds::has_embed_spoilers(message),
			crate::video::VideoOrigin::Attachment => {
				!crate::embeds::attachment_spoiler(attachment)
					|| self.component_viewing
						== Some((
							message.id,
							egui::Id::unique((&message.components, &message.attachments)).value(),
						))
			}
		}
	}

	/// Fixture-only: open the media viewer on one attachment.
	#[cfg(any(test, feature = "demo"))]
	pub(super) fn preview_image_viewer(&mut self, message: Id, attachment: Id) {
		self.pending_viewer = Some((message, attachment));
	}
	/// Test-only: read `channel` at its live edge, as after scrolling to the bottom. `held`
	/// keeps its unread section above the loaded page, which holds the automatic read.
	#[cfg(test)]
	pub(super) fn read_at_live_edge(&mut self, channel: Id, held: bool) {
		self.channel = Some(channel);
		self.following = true;
		self.at_current_latest = true;
		self.at_bottom = true;
		self.settled_arrival = true;
		self.hold_read_ack = held;
	}
	pub(super) fn viewing_latest(&self, channel: Id) -> bool {
		self.channel == Some(channel)
			&& self.following
			&& self.at_current_latest
			&& self.present_scroll.is_none()
	}
	/// Whether notifications for `channel` should present as the conversation the focused
	/// window is already showing. This keeps the bottom tolerance current during a Present
	/// glide for the notification bridge without suppressing alerts for an unseen arrival.
	pub(super) fn notification_current(&self, channel: Id) -> bool {
		self.channel == Some(channel)
			&& self.at_current_latest
			&& !self.target_browsing
			&& self.at_bottom
	}
	/// Each message arriving in `channel` is read on the frame it lands, if the window has
	/// focus. A held read or an unsettled arrival keeps its unread section and its rail entry.
	pub(super) fn reads_arrivals(&self, channel: Id) -> bool {
		self.viewing_latest(channel) && self.settled_arrival && !self.hold_read_ack
	}
	/// An explicit "Mark unread" starts a new section at the chosen message.
	pub(super) fn reset_unread_divider(&mut self) {
		self.unread_boundary = None;
		self.unread_session = false;
		self.unread_dismissed = None;
		self.dismiss_on_arrival = false;
		self.unread_shown = false;
		self.revision = u64::MAX;
	}
	/// Newest message the reader has already read during this visit, when it lies inside the
	/// divider's section: the banner counts only what arrived after it.
	fn read_through(&self) -> Option<Id> {
		self.unread_dismissed.flatten().filter(|read| {
			self.unread_boundary
				.is_some_and(|boundary| boundary <= *read)
		})
	}
	/// "12 new messages since 14:05" for the divider's section; "50+" when older unread
	/// messages are not loaded yet. Messages read during the visit are not counted again.
	fn unread_summary(&self, state: &State) -> Option<String> {
		let boundary = self.unread_boundary?;
		let read_through = self.read_through();
		let start = match read_through {
			Some(read) => state.timeline.iter().find(|m| m.id > read)?.id,
			None => boundary,
		};
		let count = state.timeline.iter().filter(|m| m.id >= start).count();
		let first_loaded = state.timeline.iter().next().map(|m| m.id) == Some(boundary);
		let marker_loaded = state
			.selected
			.and_then(|channel| state.read_marker(channel))
			.flatten()
			.is_some_and(|read| state.timeline.get(read).is_some());
		let more =
			read_through.is_none() && first_loaded && !marker_loaded && !state.older_exhausted;
		let at = timestamp(start);
		let clock = crate::local_time::clock(at);
		let time = if at.date() == crate::local_time::now().date() {
			clock
		} else {
			format!("{} {}, {clock}", at.month(), at.day())
		};
		Some(crate::i18n::translate_count(
			if more {
				"timeline-unread-banner-new-since-more"
			} else {
				"timeline-unread-banner-new-since"
			},
			count,
			&[("time", &time)],
		))
	}
	/// Leaving the latest page is deliberate reading; nothing is acknowledged automatically.
	pub(super) fn browse_away(&mut self) {
		self.start_pinned = false;
		self.target_browsing = true;
		self.following = false;
		self.jump = false;
		self.reveal_scroll = None;
		self.present_scroll = None;
		self.pending_reveal = None;
		self.auto_read_attempt = None;
		self.mark_read = None;
		self.mark_unread = None;
		self.seen_latest = None;
		self.dismiss_on_arrival = false;
	}
	/// Opens the selected conversation at its very top. The first message is only the scroll
	/// cue: a thread's starter and the introduction sit above it.
	pub(super) fn jump_to_start(&mut self, state: &mut State) -> Option<client_core::Command> {
		self.browse_away();
		state.open_start()
	}
	/// Queues an acknowledgement of the selected channel up to its latest message now. A repeat
	/// for the same channel replaces the earlier entry: the reader has seen at least as much.
	pub(super) fn queue_mark_channel_read(&mut self, state: &State) {
		let Some(channel) = state.selected else {
			return;
		};
		let Some(message) = state.channel(channel).and_then(|c| c.last_message) else {
			return;
		};
		self.mark_channel_reads
			.retain(|(queued, _)| *queued != channel);
		if self.mark_channel_reads.len() >= MARK_READ_QUEUE {
			self.mark_channel_reads.remove(0);
		}
		self.mark_channel_reads.push((channel, message));
	}
	/// Escape: dismiss the unread banner like its "Mark as read" button and head back to the
	/// present like the round control. Returns the channel to acknowledge when one is selected.
	pub(super) fn escape_to_present(&mut self, state: &State) -> Option<Id> {
		let channel = state.selected?;
		let latest = state.channel(channel).and_then(|c| c.last_message);
		self.unread_dismissed = Some(latest);
		self.hold_read_ack = false;
		self.mark_read = None;
		// The same hand-off as the banner's button, so the acknowledgement is queued in the
		// place that already waits out a pending one.
		self.queue_mark_channel_read(state);
		self.present_requested = Some(channel);
		Some(channel)
	}
	pub(super) fn follow_latest(&mut self, state: &State) {
		self.latest |= state.history_targeted
			|| state.history_before.is_some()
			|| state.history_after.is_some();
		self.start_pinned = false;
		self.target_browsing = false;
		self.hold_read_ack = false;
		self.auto_read_attempt = None;
		self.following = true;
		self.left_live_edge = false;
		self.jump = true;
		self.anchor = None;
		self.reveal_scroll = None;
		self.present_scroll = None;
		self.pending_reveal = None;
	}
	/// Opens the folded run holding `id` for the rest of this visit.
	fn expand_fold(&mut self, id: Id) {
		if !self.expanded_folds.contains(&id) {
			if self.expanded_folds.len() >= EXPANDED_FOLDS {
				self.expanded_folds.remove(0);
			}
			self.expanded_folds.push(id);
			self.folds_dirty = true;
		}
	}
	/// Closes the run led by `head`, whichever of its messages opened it.
	fn collapse_fold(&mut self, head: Id, fold: Fold) {
		self.expanded_folds
			.retain(|id| *id < head || *id > fold.last);
		self.folds_dirty = true;
	}
	pub(super) fn request_reply_target(&mut self, id: Id) {
		self.present_scroll = None;
		self.reply_target = Some(id);
		self.pending_reveal = Some(if self.following && self.at_current_latest {
			TargetReveal::StayIfVisible
		} else {
			TargetReveal::Center
		});
	}
	/// Render the message timeline using a default scroll session (test helper).
	#[cfg(test)]
	pub fn show(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		editing: &mut Option<(Id, Id, String)>,
		deleting: &mut Option<(Id, Id)>,
		(avatars, profile): (
			&mut crate::avatars::Avatars,
			&mut crate::profiles::ProfileSession,
		),
		upload: Option<&crate::pending::Upload>,
	) {
		let mut scroll = crate::scroll::Session::default();
		self.show_with_scroll(
			ui,
			state,
			editing,
			deleting,
			(avatars, profile),
			upload,
			&mut scroll,
		);
	}

	/// Render the message timeline within the active scroll session.
	#[allow(clippy::too_many_arguments)]
	pub fn show_with_scroll(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		editing: &mut Option<(Id, Id, String)>,
		deleting: &mut Option<(Id, Id)>,
		(avatars, profile): (
			&mut crate::avatars::Avatars,
			&mut crate::profiles::ProfileSession,
		),
		upload: Option<&crate::pending::Upload>,
		session: &mut crate::scroll::Session,
	) {
		let width = ui.available_width();
		// Escape's request is for this paint only; a loading or hidden view drops it.
		let escaped = self
			.present_requested
			.take()
			.is_some_and(|channel| state.selected == Some(channel));
		let channel_changed = self.channel != state.selected;
		if channel_changed {
			self.start_pinned = false;
			// A keyboard switch leaves the pointer resting where the old timeline was.
			crate::scroll::drop_queued_swipe(ui.ctx());
			if let Some(previous) = self.channel {
				// A Present glide follows before it arrives; leaving mid-glide keeps the place shown.
				let cursor = if self.following && self.present_scroll.is_none() {
					client_core::ReadingCursor {
						message: None,
						inset: 0.0,
					}
				} else {
					client_core::ReadingCursor {
						message: self.anchor.map(|(id, _)| id),
						inset: self.anchor.map(|(_, inset)| inset).unwrap_or(0.0),
					}
				};
				state.remember_reading(previous, cursor);
			}
			let restored = state.selected.and_then(|id| state.reading(id));
			let following = restored.is_none_or(|cursor| cursor.message.is_none());
			let mark_channel_reads = std::mem::take(&mut self.mark_channel_reads);
			let leave_read = self
				.channel
				.filter(|channel| {
					!mark_channel_reads
						.iter()
						.any(|(queued, _)| queued == channel)
				})
				.zip(self.seen_latest);
			*self = Self {
				extension_actions: self.extension_actions.clone(),
				// Set by the caller before this pass; the first frame of the new
				// conversation must already show alternatives and report shown rows.
				alternatives: self.alternatives.clone(),
				observe_shown: self.observe_shown,
				quick_reactions: self.quick_reactions,
				double_click_reaction: self.double_click_reaction,
				compact_messages: self.compact_messages,
				hide_media_links: self.hide_media_links,
				hide_blocked_messages: self.hide_blocked_messages,
				hide_ignored_messages: self.hide_ignored_messages,
				hide_server_tags: self.hide_server_tags,
				spoiler_media_style: self.spoiler_media_style,
				applied_spoiler_media_style: self.spoiler_media_style,
				instant_scrolling: self.instant_scrolling,
				suppressed_deleted_highlight: std::mem::take(
					&mut self.suppressed_deleted_highlight,
				),
				channel: state.selected,
				following,
				left_live_edge: !following,
				anchor: restored.and_then(|cursor| cursor.message.map(|id| (id, cursor.inset))),
				download: std::mem::take(&mut self.download),
				// Posters survive the switch so idle stages repaint from cache.
				// Playback still halts: the unseen player hits the idle stop.
				video: {
					let mut video = std::mem::take(&mut self.video);
					video.stop();
					video.command = None;
					video
				},
				opening: self.opening.take(),
				browser_opening: self.browser_opening.take(),
				truncated_translation: self.truncated_translation.take(),
				pending_viewer: self.pending_viewer.take(),
				jump: following,
				leave_read,
				mark_channel_reads,
				..Self::default()
			};
		}
		if !self.initial_read_checked
			&& state.freshness == model::Freshness::Fresh
			&& !state.history_pending
			&& let Some(channel) = state.selected
			&& let Some(unread) = state.unread(channel)
		{
			self.initial_read_checked = true;
			if unread {
				self.mark_read = None;
				// Opening an unread conversation at its latest messages reads it, as in the
				// official client: the banner clears while the divider keeps its place for
				// this visit. Only an unread section that starts above the loaded page keeps
				// its banner, since Jump to unread is then the way to its first message.
				let arrived_on_live_edge = self.following
					&& state
						.channel(channel)
						.is_some_and(|channel| channel.supports_text())
					&& state.timeline.iter().next().is_some();
				let section_loaded = state.older_exhausted
					|| matches!(state.read_marker(channel), Some(Some(read))
						if state.timeline.iter().next().is_some_and(|first| first.id <= read));
				if arrived_on_live_edge && !section_loaded {
					self.hold_read_ack = true;
				}
			}
		}
		let can_load_newer = state.can_load_newer();
		if state
			.selected
			.is_some_and(|channel| state.missed(channel) == Some(false))
		{
			self.hold_read_ack = false;
		}
		if self.unread_jump || self.load_newer {
			self.browse_away();
		}
		// Incoming messages being watched at the live edge are not a new unread section.
		// Keep service read state unchanged while its acknowledgement is in flight.
		let watching_latest = self.following
			&& self.at_current_latest
			&& state.live_edge_latest().is_some()
			&& ui.input(|input| input.focused);
		let first_unread = state
			.selected
			.and_then(|channel| state.read_marker(channel))
			.and_then(|read| {
				state
					.timeline
					.iter()
					.find(|m| read.is_none_or(|id| m.id > id))
					.map(|m| m.id)
			});
		let kept = self
			.unread_boundary
			.filter(|id| state.timeline.get(*id).is_some());
		// The divider is fixed for the visit. Acknowledging moves the read marker to the latest
		// message, so the next arrival would otherwise look like a new first unread message;
		// only older unread history loading above it may move the divider up. Once the reader
		// has read past it, messages that then arrive unseen start a new section.
		let unseen_after_read = first_unread.filter(|first| {
			!watching_latest
				&& self
					.read_through()
					.is_some_and(|read| kept.is_some_and(|kept| kept <= read) && *first > read)
		});
		let boundary = match kept {
			Some(_) if unseen_after_read.is_some() => unseen_after_read,
			Some(kept) => Some(first_unread.map_or(kept, |first| first.min(kept))),
			None => first_unread.filter(|_| !watching_latest),
		};
		if self.unread_boundary != boundary {
			self.unread_boundary = boundary;
			self.revision = u64::MAX;
		}
		let text_size = egui::TextStyle::Body.resolve(ui.style()).size;
		let font_revision = crate::fonts::revision(ui.ctx());
		let scale = ui.ctx().pixels_per_point();
		let width_changed = (self.width - width).abs() > 1.0;
		let content_dimensions_changed = self.text_size != text_size
			|| self.font_revision != font_revision
			|| self.scale != scale
			|| self.hide_media_links != self.applied_hide_media_links
			|| self.hide_blocked_messages != self.applied_hide_blocked_messages
			|| self.hide_ignored_messages != self.applied_hide_ignored_messages
			|| self.compact_messages != self.applied_compact_messages
			|| self.hide_server_tags != self.applied_hide_server_tags
			|| self.username_display != self.applied_username_display
			|| self.show_device_indicator != self.applied_show_device_indicator
			|| self.spoiler_media_style != self.applied_spoiler_media_style;
		let dimensions_changed = width_changed || content_dimensions_changed;
		self.applied_hide_media_links = self.hide_media_links;
		self.applied_hide_blocked_messages = self.hide_blocked_messages;
		self.applied_hide_ignored_messages = self.hide_ignored_messages;
		self.applied_compact_messages = self.compact_messages;
		self.applied_hide_server_tags = self.hide_server_tags;
		self.applied_spoiler_media_style = self.spoiler_media_style;
		self.applied_username_display = self.username_display;
		self.applied_show_device_indicator = self.show_device_indicator;
		// The extension tweak and the device preference are alternatives for the same filter; a
		// plugin can only turn blocked rows off, and only the preference widens it to ignored
		// authors.
		let hide_blocked = self.hide_blocked_messages
			|| crate::interface_tweaks::on(
				ui.ctx(),
				extensions::InterfaceTweak::HiddenBlockedMessages,
			);
		let hide_ignored = self.hide_blocked_messages && self.hide_ignored_messages;
		// A thread's starter joins the rows only once the whole thread history is loaded. It
		// follows the same local presentation filter as the conversation rows below.
		let starter = state
			.thread_starter()
			.filter(|_| history_complete(state))
			.filter(|message| {
				message_visible(state, message.author.id, hide_blocked, hide_ignored)
			});
		let starter_id = starter.map(|m| m.id);
		let intro_empty = state.timeline.display_iter().next().is_none()
			&& !state
				.pending
				.iter()
				.any(|p| Some(p.channel) == state.selected);
		let intro = intro(state, intro_empty);
		let intro_height_key = intro.as_ref().map(|intro| intro_key(intro, state));
		// An older page on its way shows placeholder rows above the first loaded message. They
		// join the rows like the introduction, so the reading anchor absorbs their height.
		let older_row = intro.is_none()
			&& state.history_pending
			&& state.history_before.is_some()
			&& state.timeline.display_iter().next().is_some();
		let boundary = self.unread_boundary;
		// Jumping to a message inside a folded run opens that run, so the target has a row.
		if let Some(target) = state.search_target
			&& display_message(state, target).is_some_and(|message| {
				Some(target) != starter_id && fold_kind(state, message).is_some()
			}) {
			self.expand_fold(target);
		}
		let expanded = self.expanded_folds.clone();
		let inspect = || {
			inspect_layout(
				state,
				starter,
				(hide_blocked, hide_ignored),
				boundary,
				&expanded,
			)
		};
		let mut layout_changed = false;
		let inspected = (self.revision != state.revision || self.folds_dirty).then(|| {
			// Member/presence and other unrelated updates must not restore the scroll
			// anchor or reintroduce estimates for already settled message geometry.
			let rows = inspect();
			let mut fingerprint = DefaultHasher::new();
			for row in &rows {
				row.message.id.hash(&mut fingerprint);
				row.key.hash(&mut fingerprint);
				row.deleted.hash(&mut fingerprint);
			}
			let fingerprint = fingerprint.finish();
			layout_changed = self.layout_fingerprint != fingerprint;
			self.layout_fingerprint = fingerprint;
			rows
		});
		let changed = self.revision == u64::MAX
			|| layout_changed
			|| self.hidden_blocked != hide_blocked
			// Relationships decide both the filter and which runs fold.
			|| self.relationship_view != state.relationship_view()
			|| self.folds_dirty
			|| dimensions_changed
			|| self.starter_row != starter_id
			|| self.intro_row != intro.is_some()
			|| self.older_row != older_row
			|| intro_height_key
				.is_some_and(|key| self.heights.get(&INTRO).is_some_and(|(old, _)| *old != key));
		// A starter joining the rows after a jump to the start is the conversation's beginning:
		// keep the top in view instead of the reply anchor below it. Older pages reaching the
		// start under a reader who scrolled there keep that reader's anchor.
		let starter_at_top = self.start_pinned
			&& starter_id.is_some()
			&& self.starter_row != starter_id
			&& self.scroll_offset < 1.0;
		self.starter_row = starter_id;
		self.intro_row = intro.is_some();
		self.older_row = older_row;
		self.hidden_blocked = hide_blocked;
		self.relationship_view = state.relationship_view();
		self.folds_dirty = false;
		if changed || self.revision != state.revision || self.width != width {
			self.measured_rows.clear();
		}
		let mut offset = None;
		let mut lead_rows = None;
		if changed {
			if content_dimensions_changed {
				self.heights.clear();
				self.pending_heights.clear();
			}
			// Keep measured heights as estimates during resize. Visible rows are
			// remeasured below; resetting everything makes the scroll extent jump.
			self.width = width;
			self.text_size = text_size;
			self.font_revision = font_revision;
			self.scale = scale;
			let rows = inspected.unwrap_or_else(inspect);
			let contains_row = |id: &Id| {
				(*id == INTRO && intro.is_some())
					|| rows.binary_search_by_key(id, |row| row.message.id).is_ok()
			};
			self.heights.retain(|id, _| contains_row(id));
			self.suppressed_deleted_highlight.retain(contains_row);
			self.formatted
				.retain(|id| display_message(state, id).is_some());
			self.toolbar = self
				.toolbar
				.filter(|(id, _)| display_message(state, *id).is_some());
			self.revealed.retain(|id, content| {
				display_message(state, *id).is_some_and(|m| content.matches(m))
			});
			let mut lead_basis = 0.0;
			let mut stale_heights = Vec::new();
			let mut row_keys = HashMap::with_capacity(self.row_keys.len());
			let mut folds = HashMap::new();
			self.rows = rows
				.into_iter()
				.map(|row| {
					let m = row.message;
					let key = row.key ^ u64::from(row.deleted);
					row_keys.insert(m.id, key);
					let sticker = crate::embeds::message_sticker(m);
					let emoji = crate::embeds::message_emoji(m).is_some();
					let text = if emoji || sticker.is_some() {
						""
					} else {
						&m.content
					};
					let lines = text
						.lines()
						.map(|line| {
							(line.chars().count() as f32 / ((width - 80.0) / 8.0).max(1.0))
								.ceil()
								.max(1.0)
						})
						.sum::<f32>();
					let compact_notice = compact_system_notice(m.kind);
					let base = if compact_notice {
						MESSAGE_LINE + 14.0
					} else {
						58.0
					};
					let mut estimate = (if m.embeds_suppressed {
						0.0
					} else if emoji {
						crate::attachments::EMOJI_DISPLAY_EDGE
					} else {
						let alternative = self
							.alternatives
							.get(&m.id)
							.is_some_and(|view| !row.deleted && view.show && view.matches(m));
						let original = !m.embeds.is_empty()
							&& !alternative
							&& sticker.is_none()
							&& !m
								.system_message()
								.is_some_and(|system| system.content_shown)
							&& !(self.hide_media_links && crate::embeds::standalone_media_links(m));
						crate::embeds::estimated_height(
							m,
							sticker.as_ref().map(|s| s.id),
							&mut self.formatted,
							original
								.then(|| self.revealed.get(&m.id).map_or(0, |reveal| reveal.text)),
						) + crate::invites::estimated_height(m)
					}) + crate::attachments::estimated_height(
						&m.attachments,
						// Compact media starts under the time column, not an avatar gutter.
						(width - if self.compact_messages { 76.0 } else { 88.0 }).max(1.0),
					) + base
						+ 18.0 * lines.min(128.0);
					if !compact_notice && (self.compact_messages || row.grouped) {
						estimate = (estimate - GROUPED_ROW_SAVINGS).max(24.0);
					}
					estimate += reserved_chrome(ui, m, width);
					if sticker.is_some_and(|s| !m.sticker_items.iter().any(|item| item.id == s.id))
					{
						estimate += crate::attachments::STICKER_DISPLAY_EDGE;
					}
					if let Some(fold) = row.fold {
						folds.insert(m.id, fold);
						// A closed run is only its bar; an open one adds the bar above.
						estimate = if fold.expanded {
							estimate + FOLD_BAR_ESTIMATE
						} else {
							FOLD_BAR_ESTIMATE
						};
					}
					let height = match self.heights.get(&m.id) {
						Some((old_key, height)) if *old_key == key => *height,
						Some(_) => {
							stale_heights.push(m.id);
							estimate
						}
						None => estimate,
					};
					lead_basis += if height * 8.0 < estimate {
						estimate
					} else {
						height
					};
					(m.id, height)
				})
				.collect();
			self.folds = folds;
			let old_keys = std::mem::replace(&mut self.row_keys, row_keys);
			if crate::select::has_selection(ui.ctx()) {
				// A kept selection must not copy rows edited, inserted or removed out of view.
				let removed: Vec<u64> = old_keys
					.keys()
					.filter(|id| !self.row_keys.contains_key(id))
					.map(|id| id.0)
					.collect();
				let changed: Vec<u64> = self
					.row_keys
					.iter()
					.filter(|(id, key)| old_keys.get(id) != Some(key))
					.map(|(id, _)| id.0)
					.collect();
				crate::select::forget_items(ui.ctx(), &removed, true);
				crate::select::forget_items(ui.ctx(), &changed, false);
			}
			for id in stale_heights {
				self.heights.remove(&id);
			}
			if let Some(key) = intro_height_key {
				let height = match self.heights.get(&INTRO) {
					Some((old, height)) if *old == key => *height,
					_ => INTRO_ESTIMATE,
				};
				self.rows.insert(0, (INTRO, height));
				lead_basis += height;
			}
			if older_row {
				let height = placeholder_pitch(self.compact_messages) * OLDER_ROWS as f32;
				self.rows.insert(0, (OLDER, height));
				lead_basis += height;
			}
			lead_rows = Some(lead_basis);
			if !self.following
				&& let Some((id, inset)) = self.anchor
			{
				offset = Some(if starter_at_top {
					0.0
				} else {
					anchor_offset(&self.rows, id, inset)
				});
			}
		}
		self.revision = state.revision;
		let history_available = state
			.selected
			.is_some_and(|channel| state.can_read_history(channel));
		let empty = state.timeline.display_iter().next().is_none()
			&& !state
				.pending
				.iter()
				.any(|p| Some(p.channel) == state.selected);
		// An empty historical page or a pending refresh is not proof of a new channel.
		let welcome = empty
			&& history_available
			&& state.freshness == model::Freshness::Fresh
			&& !state.history_pending
			&& !state.history_targeted
			&& state.history_before.is_none()
			&& state.history_after.is_none()
			&& state.older_exhausted
			&& state
				.selected
				.and_then(|id| state.channel(id))
				.is_some_and(|channel| channel.guild.is_some() && channel.supports_text());
		if !history_available {
			ui.weak(crate::i18n::translate(
				"timeline-show-with-scroll-message-history-is-unavailable-with-current-permission-information",
			));
		}
		if history_available && state.freshness == model::Freshness::Loading && empty {
			let area = ui.available_rect_before_wrap().intersect(ui.clip_rect());
			loading_messages(ui, self.compact_messages);
			session.bind(ui, ui.scope_id().with(("timeline", state.selected)), area);
			let latest = state
				.selected
				.and_then(|channel| state.channel(channel))
				.and_then(|channel| channel.last_message);
			if state.show_missed_banner() && self.unread_dismissed != Some(latest) {
				let (jump_unread, mark_read) =
					unread_banner(ui, banner_rect(area), state.can_jump_unread(), None);
				if jump_unread {
					self.unread_jump = true;
					self.browse_away();
				}
				if jump_unread || mark_read {
					self.unread_dismissed = Some(latest);
				}
				if mark_read {
					self.hold_read_ack = false;
					self.queue_mark_channel_read(state);
				}
			}
			return;
		} else if empty
			&& history_available
			&& !welcome
			&& !matches!(intro, Some(Intro::Direct(_) | Intro::Group(_)))
		{
			ui.label(crate::i18n::translate_if_key(match state.freshness {
				model::Freshness::Loading => "timeline-show-with-scroll-loading-messages",
				model::Freshness::Unavailable => {
					"timeline-show-with-scroll-you-cannot-view-this-conversation"
				}
				model::Freshness::Stale => {
					"timeline-show-with-scroll-history-is-not-available-yet-use-reload-to-try-again"
				}
				model::Freshness::Fresh => {
					"timeline-show-with-scroll-no-messages-yet-start-the-conversation-below"
				}
			}));
		}
		let area = ui.available_rect_before_wrap().intersect(ui.clip_rect());
		let selection_scroll = crate::select::edge_scroll(ui, area);
		let autoscroll_delta =
			session.bind(ui, ui.scope_id().with(("timeline", state.selected)), area)
				+ selection_scroll;
		if autoscroll_delta > 0.0 {
			self.following = false;
		}
		let total: f32 = self.rows.iter().map(|(_, height)| height).sum();
		// The typing indicator floats in the reserved strip above the composer; the gap keeps
		// it from covering the last message, and stays there when nobody is typing.
		let end_padding = 8.0 + crate::typing::OVERLAY_HEIGHT;
		self.pending_heights.retain(|nonce, _| {
			state
				.pending
				.iter()
				.any(|p| &p.nonce == nonce && Some(p.channel) == state.selected)
		});
		// Kept apart from `pending_heights`, which a zoom clears: a sent or dropped pending
		// row must not stay in a selection.
		let pending_orders: Vec<u64> = state
			.pending
			.iter()
			.filter(|p| Some(p.channel) == state.selected)
			.map(|p| pending_order(&p.nonce))
			.collect();
		if pending_orders != self.pending_orders {
			let sent: Vec<u64> = self
				.pending_orders
				.iter()
				.filter(|order| !pending_orders.contains(order))
				.copied()
				.collect();
			crate::select::forget_items(ui.ctx(), &sent, true);
			self.pending_orders = pending_orders;
		}
		let pending_rows: Vec<_> = state
			.pending
			.iter()
			.filter(|p| Some(p.channel) == state.selected)
			.map(|p| {
				let height = self
					.pending_heights
					.get(&p.nonce)
					.copied()
					.unwrap_or_else(|| {
						80.0 + p
							.content
							.lines()
							.map(|line| {
								(line.chars().count() as f32 / ((width - 88.0) / 8.0).max(1.0))
									.ceil()
									.max(1.0)
									* 20.0
							})
							.sum::<f32>()
							+ if p.attachments.is_empty() { 0.0 } else { 320.0 }
					});
				self.pending_heights
					.entry(p.nonce.clone())
					.or_insert(height);
				(p, height)
			})
			.collect();
		let pending_height = pending_rows.iter().map(|(_, height)| *height).sum::<f32>();
		let packed = total + pending_height + end_padding;
		let lead_packed = lead_rows.unwrap_or(total) + pending_height + end_padding;
		// Short content rests on the composer only at the newest messages. A window opened at a
		// target or paging towards newer messages starts at the top, like Discord, so the
		// history's start is not pushed down and loading newer pages does not shift it.
		let live_edge =
			!state.history_targeted && state.history_after.is_none() && !state.newer_may_have_more;
		if state.freshness == model::Freshness::Fresh && !state.history_pending {
			// A landed jump to the start opens the conversation's top, above a thread starter
			// and the introduction, so no message is centered or highlighted.
			if std::mem::take(&mut state.start_jump) {
				self.start_pinned = true;
				self.target_browsing = true;
				self.mark_read = None;
				self.following = false;
				self.jump = false;
				let current_offset = self
					.scroll_offset
					.clamp(0.0, (packed - area.height()).max(0.0));
				if self.instant_scrolling || current_offset < 1.0 {
					offset = Some(0.0);
					self.reveal_scroll = None;
				} else {
					self.reveal_scroll = Some(RevealScroll {
						target: None,
						from: current_offset,
						elapsed: 0.0,
					});
				}
			}
			if let Some(target) = state.search_target.take() {
				self.start_pinned = false;
				let saved = state
					.restore_scroll
					.then(|| {
						state
							.selected
							.and_then(|channel| state.reading(channel))
							.filter(|cursor| cursor.message == Some(target))
					})
					.flatten();
				state.restore_scroll = false;
				let reveal = self.pending_reveal.take().unwrap_or(TargetReveal::Center);
				if state.timeline.get(target).is_some() {
					if saved.is_none() {
						self.highlighted = Some((target, ui.input(|input| input.time) + 2.0));
					}
					let viewport_h = area.height();
					let current_offset = self
						.scroll_offset
						.clamp(0.0, (packed - viewport_h).max(0.0));
					let (first, end, _) =
						visible_range(&self.rows, current_offset, current_offset + viewport_h);
					let visible = self.rows[first..end].iter().any(|(id, _)| *id == target);
					let stay = saved.is_none()
						&& match reveal {
							TargetReveal::StayIfVisible => visible,
							TargetReveal::Center => false,
						};
					if !stay {
						self.target_browsing = true;
						self.mark_read = None;
						self.following = false;
						self.jump = false;
						let to = if let Some(cursor) = saved {
							anchor_offset(&self.rows, target, cursor.inset)
								.clamp(0.0, (packed - viewport_h).max(0.0))
						} else {
							centered_offset(&self.rows, target, viewport_h, packed)
						};
						if saved.is_some()
							|| self.instant_scrolling
							|| (to - current_offset).abs() < 1.0
						{
							offset = Some(to);
							self.reveal_scroll = None;
						} else {
							self.reveal_scroll = Some(RevealScroll {
								target: Some(target),
								from: current_offset,
								elapsed: 0.0,
							});
						}
					}
				} else {
					self.target_browsing = true;
					self.mark_read = None;
					state.status =
						"Message was not returned; it may have been removed or become unavailable";
				}
			} else {
				state.restore_scroll = false;
			}
		}
		if let Some((_, until)) = self.highlighted {
			let remaining = until - ui.input(|input| input.time);
			if remaining > 0.0 {
				ui.ctx()
					.request_repaint_after(std::time::Duration::from_secs_f64(remaining));
			} else {
				self.highlighted = None;
			}
		}
		let mut scroll = egui::ScrollArea::vertical()
			.id_salt(("timeline", state.selected))
			.auto_shrink([false, false])
			.animated(!self.instant_scrolling)
			.stick_to_bottom(self.following);
		let live_edge_offset =
			(total + end_padding + pending_rows.iter().map(|(_, height)| height).sum::<f32>()
				- ui.available_height())
			.max(0.0);
		let mut jumped_to = None;
		if std::mem::take(&mut self.jump) && self.following {
			self.reveal_scroll = None;
			self.present_scroll = None;
			offset = Some(live_edge_offset);
			jumped_to = Some(live_edge_offset);
		}
		let wheel = ui.input(|input| input.smooth_scroll_delta());
		let user_scroll = wheel.y + autoscroll_delta;
		if user_scroll != 0.0 && self.reveal_scroll.take().is_some() {
			offset = None;
		}
		if user_scroll != 0.0 {
			self.start_pinned = false;
		}
		// Cancel Jump to Present before the live-edge snap. Snapping first would make
		// this wheel start at the bottom instead of the glide's current place. Only a new
		// gesture at the timeline cancels it: leftover smoothing and wheels over other panels
		// also show up in the global delta. A wheel cancels it after layout, once a nested
		// embed has taken what it scrolls.
		let fresh_wheel = wheel.y != 0.0
			&& ui.rect_contains_pointer(area)
			&& ui.input(|input| {
				input
					.raw
					.events
					.iter()
					.any(|event| matches!(event, egui::Event::MouseWheel { .. }))
			});
		if autoscroll_delta != 0.0 && self.present_scroll.take().is_some() {
			self.following = false;
			self.left_live_edge = true;
			offset = None;
		}
		if self.following {
			// egui sticks after painting; use this frame's height while the call panel resizes.
			offset = Some(live_edge_offset);
		}
		let glide = self.present_scroll.map(|(from, elapsed)| {
			let elapsed = elapsed + ui.input(|input| input.stable_dt).clamp(1.0 / 240.0, 0.05);
			let t = elapsed / PRESENT_SCROLL_SECS;
			let to = if t >= 1.0 {
				live_edge_offset
			} else {
				from + (live_edge_offset - from) * ease_out_cubic(t)
			};
			(from, elapsed, to, t >= 1.0)
		});
		// An embed under the pointer that took the last wheel input is scrolling itself, so the
		// glide goes on beneath it. An embed with no geometric room left in this wheel's
		// direction may pass the wheel to the timeline, which must then hold the glide. So must
		// an embed that this glide step would carry out from under the pointer.
		let glide_shift = glide.map_or(0.0, |(_, _, to, _)| to - self.scroll_offset);
		let embed_scrolling =
			egui::scroll_area::WheelConsumer::load(ui.ctx()).is_some_and(|taker| {
				let room = if wheel.y > 0.0 {
					taker.can_scroll_back.y
				} else {
					taker.can_scroll_forward.y
				};
				room && taker.frame + 1 >= ui.ctx().cumulative_frame_nr()
					&& Some(taker.id) != self.scroll_id
					&& ui
						.input(|input| input.pointer.hover_pos())
						.is_some_and(|pos| {
							area.contains(pos)
								&& taker.rect.contains(pos)
								&& taker
									.rect
									.translate(egui::vec2(0.0, -glide_shift))
									.contains(pos)
						})
			});
		// An animated reveal moves the offset only on later frames, after the key event is
		// gone, so a key that moves a selection up stops a glide when pressed, from where it
		// is shown. Layout corrections during a glide can look like a selection scroll, so a
		// scroll alone does not stop it.
		let selection_key_up = self.present_scroll.is_some()
			&& crate::select::has_selection(ui.ctx())
			&& ui.input(|input| {
				input.events.iter().any(|event| {
					matches!(
						event,
						egui::Event::Key {
							key: egui::Key::ArrowUp | egui::Key::PageUp | egui::Key::Home,
							pressed: true,
							..
						}
					)
				})
			});
		// Jump to present glides back to the live edge instead of teleporting there.
		if selection_key_up {
			offset = Some(self.scroll_offset);
		} else if fresh_wheel && !embed_scrolling && self.present_scroll.is_some() {
			// Whether this wheel reaches the timeline is known only after layout. Hold the
			// glide where it is shown, so a wheel that cancels it moves from that place.
			offset = Some(self.scroll_offset);
			ui.ctx().request_repaint();
		} else if let Some((from, elapsed, to, done)) = glide {
			offset = Some(to);
			if done {
				self.present_scroll = None;
				self.follow_latest(state);
				self.jump = false;
			} else {
				self.present_scroll = Some((from, elapsed));
			}
			ui.ctx().request_repaint();
		}
		if let Some(motion) = &mut self.reveal_scroll {
			motion.elapsed += ui.input(|input| input.stable_dt).clamp(1.0 / 240.0, 0.05);
			let t = motion.elapsed / REVEAL_SCROLL_SECS;
			let to = motion.target.map_or(0.0, |target| {
				centered_offset(&self.rows, target, area.height(), packed)
			});
			if t >= 1.0 {
				offset = Some(to);
				self.reveal_scroll = None;
			} else {
				offset = Some(motion.from + (to - motion.from) * ease_out_cubic(t));
				ui.ctx().request_repaint();
			}
		}
		if autoscroll_delta != 0.0 {
			// Set the viewport before virtualization. A global scroll delta can be consumed
			// by nested embed scroll areas and moves past the rows laid out this frame.
			let max_offset = live_edge_offset;
			let next =
				(offset.unwrap_or(self.scroll_offset) - autoscroll_delta).clamp(0.0, max_offset);
			offset = Some(next);
			if next != self.scroll_offset {
				ui.ctx().request_repaint();
			}
		}
		if let Some(offset) = offset {
			scroll = scroll.vertical_scroll_offset(offset);
		}
		self.visible_authors.clear();
		self.shown.clear();
		self.shown_offset = if self.shown_visible > self.shown_offset + MAX_SHOWN_ROWS {
			self.shown_offset + MAX_SHOWN_ROWS
		} else {
			0
		};
		self.shown_visible = 0;
		if !std::sync::Arc::ptr_eq(&self.alternatives, &self.alternatives_measured) {
			let changed = self
				.alternatives
				.iter()
				.filter_map(|(id, view)| {
					(self.alternatives_measured.get(id) != Some(view)).then_some(id)
				})
				.chain(
					self.alternatives_measured
						.keys()
						.filter(|id| !self.alternatives.contains_key(id)),
				);
			for id in changed {
				self.heights.remove(id);
				self.measured_rows.remove(id);
			}
			self.alternatives_measured = self.alternatives.clone();
		}
		#[cfg(test)]
		{
			self.leading_rendered = 0;
		}
		let mut measurements = Vec::new();
		let mut intro_action = None;
		let mut selected_reply = None;
		let mut fold_toggle = None;
		// ScrollArea consumes wheel input while applying it; retain the viewing gesture.
		let scroll_delta = wheel.y + autoscroll_delta;
		let before_offset = offset.unwrap_or(self.scroll_offset);
		let mut timeline_wheel = 0.0;
		let mut pending_reflowing = false;
		let newest_displayable = state
			.timeline
			.iter()
			.rev()
			.find(|message| message_visible(state, message.author.id, hide_blocked, hide_ignored))
			.map(|message| message.id);
		let mut newest_visible = newest_displayable.is_none();
		let allow_hover = !session.holding()
			&& !ui.input(|input| input.is_scrolling())
			&& ui.ctx().dragged_id().is_none();
		let output = scroll.show_viewport(ui, |ui, viewport| {
			ui.spacing_mut().item_spacing.y = 0.0;
			if welcome && let Some(channel) = state.selected.and_then(|id| state.channel(id)) {
				channel_welcome(ui, channel, viewport.height() - end_padding);
			}
			let lead = if welcome || !live_edge {
				0.0
			} else {
				(viewport.height() - lead_packed).max(0.0)
			};
			ui.add_space(lead);
			let overscan = 360.0;
			let (first, _, top) = visible_range(
				&self.rows,
				(viewport.min.y - overscan - lead).max(0.0),
				(viewport.max.y + overscan - lead).max(0.0),
			);
			let (anchor, _, anchor_top) = visible_range(
				&self.rows,
				(viewport.min.y - lead).max(0.0),
				(viewport.max.y - lead).max(0.0),
			);
			let content_top = ui.cursor().top();
			let clip = ui.clip_rect();
			// Measure leading overscan without changing the visible rows or parent bounds.
			// Its new heights take effect together with anchor restoration next pass.
			// The scroll content's box is only one viewport tall. A child that starts
			// there and then skips to `top` lays those rows past the box, so they
			// collapse and the live edge snaps when the real height comes back.
			let origin = ui.cursor().min;
			let mut leading = ui.new_child(
				egui::UiBuilder::new()
					.id_salt("leading-measurements")
					.max_rect(egui::Rect::from_min_size(
						origin,
						egui::vec2(
							ui.available_width(),
							(top + viewport.height() + overscan).max(ui.available_height()),
						),
					)),
			);
			leading.set_clip_rect(clip.with_max_y(clip.min.y));
			leading.add_space(top);
			ui.add_space(anchor_top);
			let keyboard_focus = ui
				.memory(|m| m.focused())
				.and_then(|id| ui.ctx().read_response(id));
			let retained_toolbar = self.toolbar.filter(|(_, rect)| {
				egui::Popup::is_any_open(ui.ctx())
					|| keyboard_focus
						.as_ref()
						.is_some_and(|r| rect.contains_rect(r.rect))
			});
			// A row (or one of its controls) holding keyboard focus owns Shift+F10, so a row
			// that is merely hovered never opens its menu in place of the focused one.
			// `contains_rect` keeps a focused composer touching the timeline's edge out.
			let timeline_keyboard_focus = keyboard_focus
				.as_ref()
				.is_some_and(|r| clip.contains_rect(r.rect));
			let reuse_leading = keyboard_focus.is_none()
				&& retained_toolbar.is_none()
				&& !egui::Popup::is_any_open(ui.ctx())
				&& !crate::select::has_selection(ui.ctx())
				&& !ui.input(|input| input.pointer.any_down() || input.pointer.any_released());
			let name_hover = self.name_hover.take();
			let mut end = first;
			for index in first..self.rows.len() {
				let row_id = ui.make_persistent_id(self.rows[index].0.0);
				let ui = if index < anchor {
					&mut leading
				} else {
					&mut *ui
				};
				if index >= anchor && ui.cursor().top() > content_top + viewport.max.y + overscan {
					break;
				}
				end = index + 1;
				let id = self.rows[index].0;
				if id == OLDER && older_row {
					let response = placeholder_messages(
						ui,
						&crate::i18n::translate("timeline-loading-messages-loading-messages"),
						self.compact_messages,
						OLDER_ROWS,
						None,
					);
					// Keep one result per row: visible height updates below zip by index.
					measurements.push((id, 0, response.rect.height()));
					continue;
				}
				if id == INTRO
					&& let Some(intro) = intro.as_ref()
				{
					let response = ui
						.scope_builder(egui::UiBuilder::new().scope_id(row_id), |ui| match intro {
							Intro::Direct(user) => {
								intro_action = dm_intro(ui, user, state, avatars, profile, width)
									.or(intro_action.take());
							}
							Intro::Channel { name, kind, post } => {
								channel_intro(ui, name, *kind, *post, width);
							}
							Intro::Group(id) => {
								if let Some(channel) = state.channel(*id) {
									group_intro(ui, channel, state, avatars, width);
								}
							}
						})
						.response;
					measurements.push((id, intro_key(intro, state), response.rect.height()));
					continue;
				}
				if Some(id) == self.starter_row
					&& let Some(starter) = state.thread_starter()
				{
					let response = ui
						.scope_builder(egui::UiBuilder::new().scope_id(row_id), |ui| {
							starter_row(
								ui,
								starter,
								state,
								avatars,
								width,
								self.username_display,
								self.show_device_indicator,
							);
						})
						.response;
					measurements.push((
						id,
						row_key(starter, RowGrouping::FIRST, self.unread_boundary, state)
							^ u64::from(state.timeline.is_deleted(id)),
						response.rect.height(),
					));
					continue;
				}
				let can_mark_read = state.can_mark_read(id);
				let can_mark_unread = state.can_mark_unread(id);
				let Some(message) = display_message(state, id) else {
					continue;
				};
				let fold = self.folds.get(&id).copied();
				let folded = fold.is_some_and(|fold| !fold.expanded);
				if !folded
					&& !message.author.webhook
					&& self.visible_authors.len() < client_core::member_search::LIMIT
					&& !self.visible_authors.contains(&message.author.id)
				{
					self.visible_authors.push(message.author.id);
				}
				// The starter is stored apart from the timeline but is the first reply's previous
				// row, as in `inspect_layout`.
				let previous = index.checked_sub(1).and_then(|i| {
					let previous = self.rows[i].0;
					if Some(previous) == self.starter_row {
						state.thread_starter()
					} else {
						display_message(state, previous)
					}
				});
				let deleted = state.timeline.is_deleted(id);
				let time = timestamp(id);
				let day = time.date();
				let starts_day =
					previous.is_none_or(|previous| timestamp(previous.id).date() != day);
				let alternative = self
					.alternatives
					.get(&id)
					.filter(|view| !deleted && view.matches(message))
					.cloned();
				let grouping = fold_grouping(
					RowGrouping::new(previous, message, self.unread_boundary, starts_day),
					fold,
				);
				let key = fold_key(
					row_key(message, grouping, self.unread_boundary, state),
					fold,
				) ^ u64::from(deleted);
				// ponytail: reuse only settled ordinary text; dynamic media, references,
				// spoilers and reactions need explicit layout invalidation before caching.
				if index < anchor
					&& reuse_leading
					&& self.measured_rows.contains(&id)
					&& message.kind == 0
					&& !message.unsupported
					&& !message.extra_content.any()
					&& message.reply_to.is_none()
					&& message.interaction.is_none()
					&& message.attachments.is_empty()
					&& message.embeds.is_empty()
					&& message.components.is_empty()
					&& !message.content.contains(['<', '|', '/'])
					&& state
						.reactions
						.display(message)
						.is_some_and(<[_]>::is_empty)
					&& state.interactions.pending.is_none()
					&& alternative.is_none()
					&& let Some(&(measured_key, height)) = self.heights.get(&id)
					&& measured_key == key
				{
					ui.add_space(height);
					// Keep one result per row: visible height updates below zip by index.
					measurements.push((id, key, height));
					continue;
				}
				#[cfg(test)]
				if index < anchor {
					self.leading_rendered += 1;
				}

				let compact = self.compact_messages || grouping.grouped;
				let compact_notice = compact_system_notice(message.kind);
				// Snowflakes rank rows as shown, so a selection outlives its rows' layout.
				let order = |index| egui::text_selection::SelectionOrder { item: id.0, index };
				// The message itself starts below its date and unread dividers.
				// What represents this row to the newest-message check: the fold bar for a closed
				// run, otherwise the message card below any dividers or fold bar.
				let mut shown_rect = egui::Rect::NOTHING;
				let response = ui.scope_builder(egui::UiBuilder::new().scope_id(row_id), |ui| {
					if starts_day {
						divider(
							ui,
							format!("{} {}, {}", day.month(), day.day(), day.year()),
							false,
							self.compact_messages,
							Some(order(0)),
						);
					}
					let unread_boundary = self.unread_boundary == Some(id);
					if unread_boundary {
						divider(
							ui,
							crate::i18n::translate("timeline-new-messages-divider"),
							true,
							self.compact_messages,
							Some(order(1)),
						);
					}
					// Like Discord, the gap above a group sits outside the row highlight;
					// a divider already separates the group.
					let group_lift = if compact || compact_notice || starts_day || unread_boundary {
						0
					} else {
						group_gap(false) - 2
					};
					ui.add_space(f32::from(group_lift));
					if let Some(fold) = fold {
						let (clicked, bar_rect) = fold_bar(ui, fold, self.compact_messages);
						if clicked {
							fold_toggle = Some((id, fold));
						}
						// A closed run is only its bar; its messages have no rows.
						if folded {
							shown_rect = bar_rect;
							return;
						}
					}
					let colors = crate::design::palette(ui);
					let background = ui.painter().add(egui::Shape::Noop);
					let mut time_rect = None;
					// A reaction claims its own right click: the row menu must stay closed.
					let mut reaction_menu = false;
					// A double-click away from text, links and media uses the selected reaction preset.
					let mut double_click = None;
					// Join and boost notices get a little air so a run of them stays readable.
					let notice_air = if compact_notice { 3 } else { 0 };
					let row = egui::Frame::NONE
						.inner_margin(egui::Margin {
							left: 16,
							right: 16,
							top: notice_air
								+ if self.compact_messages {
									3
								} else if compact {
									1
								} else {
									2
								},
							bottom: 1 + notice_air,
						})
						.show(ui, |ui| {
							let mut surface =
								crate::select::Surface::new(ui, "row").ordered(id.0, 2);
							ui.spacing_mut().item_spacing =
								egui::vec2(16.0, if self.compact_messages { 2.0 } else { 4.0 });
							if let Some(interaction) = message
								.interaction
								.as_deref()
								.filter(|_| message.reply_to.is_none())
							{
								reference_row(ui, |ui| {
									let avatar =
										avatars.show(ui, &interaction.user, 16.0, state.demo);
									surface.keep(&avatar);
									let name = ui.add(
										egui::Label::new(
											RichText::new(&interaction.user.name)
												.size(13.0)
												.family(crate::design::semibold_family(ui.ctx()))
												.color(colors.text),
										)
										.truncate(),
									);
									surface.keep(&name);
									let used = ui.add(
										egui::Label::new(
											RichText::new(crate::i18n::translate(
												"timeline-command-used",
											))
											.size(13.0)
											.color(colors.muted),
										)
										.truncate(),
									);
									surface.keep(&used);
									let label = if interaction.command.is_empty() {
										crate::i18n::translate("timeline-command-a-command")
									} else {
										format!("/{}", interaction.command)
									};
									let command = egui::Frame::NONE
										.fill(colors.mention_bg)
										.corner_radius(3)
										.inner_margin(egui::Margin::symmetric(4, 0))
										.show(ui, |ui| {
											ui.add(
												egui::Label::new(
													RichText::new(label)
														.size(13.0)
														.family(crate::design::semibold_family(
															ui.ctx(),
														))
														.color(colors.mention_text),
												)
												.truncate(),
											)
										})
										.inner;
									surface.keep(&command);
								});
							}
							// A poll result's reference opens through its result card instead.
							if let Some(reply) = message.reply_to.filter(|_| message.kind != 46) {
								reference_row(ui, |ui| {
									// Reuse only loaded content; never fetch a thread while painting.
									// Like Discord, a reply never previews a known blocked
									// author's message, whether their rows fold or are hidden.
									let blocked =
										state.timeline.get(reply).is_some_and(|original| {
											state.user_blocked(original.author.id) == Some(true)
										});
									if blocked {
										// While the original only folds, clicking still jumps to
										// it, which opens its run; hidden rows have nowhere to go.
										let jumps = !self.hidden_blocked
											&& state.can_open_reply_target(reply);
										let label = egui::Label::new(
											RichText::new(crate::i18n::translate(
												"timeline-show-with-scroll-message-blocked",
											))
											.size(13.0)
											.italics()
											.color(colors.muted),
										)
										.truncate();
										let label = if jumps {
											ui.add(label.sense(egui::Sense::click()))
												.on_hover_cursor(egui::CursorIcon::PointingHand)
										} else {
											ui.add(label)
										};
										if jumps && label.clicked() {
											self.request_reply_target(reply);
										}
										surface.keep(&label);
									} else if message.reply_deleted
										|| state.timeline.is_deleted(reply)
									{
										let deleted = ui.add(
											egui::Label::new(
												RichText::new(crate::i18n::translate(
													"timeline-show-with-scroll-message-deleted",
												))
												.size(13.0)
												.italics()
												.color(colors.muted),
											)
											.truncate(),
										);
										surface.keep(&deleted);
									} else {
										ui.scope(|ui| {
											ui.visuals_mut().disabled_alpha = 1.0;
											ui.add_enabled_ui(
												state.can_open_reply_target(reply),
												|ui| {
													let mut preview =
														egui::text::LayoutJob::default();
													let mut preview_emojis = Vec::new();
													let mut attachment_icon = None;
													if let Some(original) =
														state.timeline.get(reply)
													{
														let reply_avatar = avatars.show(
															ui,
															&original.author,
															16.0,
															state.demo,
														);
														if reply_avatar.clicked() {
															self.request_reply_target(reply);
														}
														surface.keep(&reply_avatar);
														attachment_icon = (!original
															.attachments
															.is_empty())
														.then(|| {
															if original.attachments.iter().any(
																|attachment| {
																	attachment.is_image()
																		|| attachment.is_video()
																},
															) {
																crate::icons::Icon::Image
															} else {
																crate::icons::Icon::File
															}
														});
														preview.append(
															&format!(
																"@{}  ",
																state.message_author_name(original)
															),
															0.0,
															egui::TextFormat {
																font_id: egui::FontId::new(
																	13.0,
																	crate::design::semibold_family(
																		ui.ctx(),
																	),
																),
																color: colors.muted,
																..Default::default()
															},
														);
														if crate::embeds::has_spoilers(original) {
															preview.append(
																&crate::i18n::translate(
																	"attachments-spoiler-label",
																),
																0.0,
																egui::TextFormat {
																	font_id:
																		egui::FontId::proportional(
																			13.0,
																		),
																	color: colors.muted,
																	..Default::default()
																},
															);
														} else if attachment_icon.is_some()
															&& original.content.trim().is_empty()
														{
															preview.append(
																&crate::i18n::translate(
																	"timeline-show-with-scroll-click-to-see-attachment",
																),
																0.0,
																egui::TextFormat {
																	font_id:
																		egui::FontId::proportional(
																			13.0,
																		),
																	color: colors.muted,
																	italics: true,
																	..Default::default()
																},
															);
														} else {
															let source =
																crate::mentions::MentionSource {
																	state,
																	channel: original.channel,
																};
															let formatted = self
																.formatted
																.get(reply, &original.content);
															queue_missing_channel_reference(
																&mut self.channel_reference_load,
																formatted,
																state,
																u32::MAX,
															);
															preview_emojis = formatted
																.append_inline_preview(
																	&mut preview,
																	ui,
																	&original.mentions,
																	Some(&source),
																	crate::mentions::known_roles(
																		state,
																		original.channel,
																	),
																	&state.channels,
																);
														}
													} else {
														preview.append(
															&crate::i18n::translate(
																"timeline-earlier-message-view-original",
															),
															0.0,
															egui::TextFormat {
																font_id: egui::FontId::proportional(
																	13.0,
																),
																color: colors.muted,
																..Default::default()
															},
														);
													}
													let accessible = Formatted::inline_preview_text(
														&preview,
														&preview_emojis,
													);
													// Keep room for the trailing attachment glyph when truncating.
													let icon_size = 16.0;
													let label_width = ui.available_width()
														- attachment_icon.map_or(0.0, |_| {
															icon_size + ui.spacing().item_spacing.x
														});
													let (
														preview_pos,
														preview_galley,
														reply_preview,
													) = ui
														.allocate_ui(
															egui::vec2(
																label_width.max(0.0),
																ui.available_height(),
															),
															|ui| {
																egui::Label::new(preview)
																	.truncate()
																	.sense(egui::Sense::click())
																	.layout_in_ui(ui)
															},
														)
														.inner;
													if let Some(icon) = attachment_icon {
														crate::icons::inline(
															ui,
															icon,
															icon_size,
															colors.muted,
														);
													}
													reply_preview.widget_info(|| {
														egui::WidgetInfo::labeled(
															egui::Role::Link,
															ui.is_enabled(),
															&accessible,
														)
													});
													surface.embed(
														&reply_preview,
														preview_pos,
														preview_galley.clone(),
													);
													Formatted::paint_inline_preview_emojis(
														ui,
														preview_pos,
														&preview_galley,
														&preview_emojis,
													);
													let reply_preview = reply_preview
														.on_hover_cursor(
															egui::CursorIcon::PointingHand,
														)
														.on_hover_text(crate::i18n::translate(
															"timeline-show-with-scroll-view-original-message",
														))
														.on_disabled_hover_text(
															crate::i18n::translate(
																"timeline-show-with-scroll-wait-for-readable-current-message-history",
															),
														);
													surface.keep(&reply_preview);
													if reply_preview.clicked() {
														self.request_reply_target(reply);
													}
												},
											);
										});
									}
								});
							}
							let system = message.system_message();
							let server_tag = message
								.author
								.primary_guild
								.as_deref()
								.filter(|_| !self.hide_server_tags);
							let author_colors = state.message_author_colors(message);
							let name_color = author_colors.map_or(colors.text_strong, |role| {
								crate::design::role_name_color(
									role.primary,
									colors.chat,
									colors.text_strong,
								)
							});
							let mut body_bottom = f32::NAN;
							// Hovering the avatar underlines the author, like hovering the name.
							let mut avatar_hot = false;
							// The starter's avatar and its thread card, joined by a gutter rule.
							let mut thread_gutter = None;
							let mut thread_card_rect = None;
							// Compact rows put media under the text, from the time column's edge.
							let mut media_origin = None;
							ui.horizontal_top(|ui| {
								if system.is_some() {
									let (gutter, _) = ui.allocate_exact_size(
										egui::vec2(40.0, MESSAGE_LINE),
										egui::Sense::hover(),
									);
									let (icon, tint) = system_icon(message.kind, &colors);
									crate::icons::paint(
										ui.painter(),
										icon,
										egui::Rect::from_center_size(
											gutter.center() + egui::vec2(0.0, 1.5),
											egui::Vec2::splat(18.0),
										),
										tint,
									);
								} else if self.compact_messages {
									// Compact rows drop the avatar gutter: time, author, then
									// the body in its own column so wrapped lines never run under the name.
									let body_spacing = ui.spacing().item_spacing.x;
									ui.spacing_mut().item_spacing.x = 8.0;
									// The time column is as wide as the widest clock, so authors
									// line up whatever the minutes are.
									let column = compact_time_column(ui, colors.muted);
									compact_header(
										ui,
										ui.available_width(),
										egui::FontId::proportional(12.0),
										|ui| {
											ui.set_min_width(column);
											let time = ui
												.label(
													RichText::new(crate::local_time::clock(time))
														.size(12.0)
														.color(colors.muted),
												)
												.on_hover_text_with(|| {
													crate::local_time::full(time)
												});
											surface.exclude(time.rect);
										},
									);
									let media_left = ui.next_widget_position().x;
									let width = compact_author_width(ui.available_width());
									compact_header(
										ui,
										width,
										egui::FontId::new(
											15.5,
											crate::design::medium_family(ui.ctx()),
										),
										|ui| {
											ui.set_max_width(width);
											// The narrow name column keeps the tag only while
											// the name still gets a readable share of it.
											let tag_width = |tag: &model::ClanTag| {
												crate::profiles::server_tag_width(ui, Some(tag))
													+ ui.spacing().item_spacing.x
											};
											let server_tag = server_tag
												.filter(|tag| width - tag_width(tag) >= 48.0);
											let trailing = server_tag.map_or(0.0, tag_width);
											let author = crate::name_styles::in_row(
												name_hover == Some(message.id),
												|| {
													crate::account_badge::name(
														ui,
														&message.author,
														&shown_author_name(
															state,
															message,
															self.username_display,
														),
														15.5,
														(
															colors.text_strong,
															author_colors,
															colors.chat,
														),
														egui::Sense::click(),
														trailing,
													)
												},
											)
											.on_hover_cursor(egui::CursorIcon::PointingHand);
											if author.hovered() {
												ui.painter().hline(
													author.rect.x_range(),
													author.rect.bottom() - 1.0,
													egui::Stroke::new(1.0, name_color),
												);
											}
											crate::user_menu::show(
												&author,
												state,
												&message.author,
												crate::user_menu::Place::Open,
												profile,
												&mut self.user_action,
											);
											profile.person_click(
												ui,
												&author,
												None,
												&message.author,
											);
											surface.keep(&author);
											if let Some(tag) = server_tag {
												// This header is top-aligned; centre the chip on the name.
												let tag_resp = ui
													.allocate_ui_with_layout(
														egui::vec2(
															ui.available_width(),
															author.rect.height(),
														),
														egui::Layout::left_to_right(
															egui::Align::Center,
														),
														|ui| {
															crate::profiles::server_tag(
																ui, tag, avatars, state.demo,
															)
														},
													)
													.inner;
												profile.guild_tag_click(&tag_resp, tag);
												surface.keep(&tag_resp);
											}
										},
									);
									// A forwarded body keeps its indent and rail.
									media_origin = (!message.forwarded).then(|| {
										egui::pos2(
											media_left,
											ui.min_rect().bottom() + ui.spacing().item_spacing.y,
										)
									});
									ui.spacing_mut().item_spacing.x = body_spacing;
								} else if compact {
									time_rect = Some(
										ui.allocate_exact_size(
											egui::vec2(40.0, MESSAGE_LINE),
											egui::Sense::hover(),
										)
										.0,
									);
								} else {
									let avatar = avatars
										.show(ui, &message.author, 40.0, state.demo)
										.on_hover_cursor(egui::CursorIcon::PointingHand);
									avatar_hot = avatar.hovered();
									thread_gutter = Some(avatar.rect);
									crate::user_menu::show(
										&avatar,
										state,
										&message.author,
										crate::user_menu::Place::Open,
										profile,
										&mut self.user_action,
									);
									profile.person_click(ui, &avatar, None, &message.author);
									surface.keep(&avatar);
								}
								ui.vertical(|ui| {
									ui.set_width(ui.available_width());
									let mut text_line = egui::Rect::NOTHING;
									if !compact && system.is_none() {
										ui.allocate_ui_with_layout(
											egui::vec2(ui.available_width(), MESSAGE_LINE),
											egui::Layout::left_to_right(egui::Align::Center),
											|ui| {
												ui.spacing_mut().item_spacing.x = 8.0;
												// The name truncates first; the tag goes when even a short
												// name, the tag and the time cannot share the row.
												let time_width = ui
													.painter()
													.layout_no_wrap(
														crate::local_time::header(time),
														egui::FontId::proportional(12.0),
														colors.muted,
													)
													.size()
													.x;
												let tag_width = |tag: &model::ClanTag| {
													crate::profiles::server_tag_width(ui, Some(tag))
														+ 8.0
												};
												// Reserve room for the trailing username handle and
												// device icons so a long name cannot push them
												// into the time at the row's end.
												let beside_width = match (
													self.username_display,
													author_handle(message),
												) {
													(
														model::UsernameDisplay::Beside,
														Some(handle),
													) if state.message_author_name(message)
														!= handle =>
													{
														ui.painter()
															.layout_no_wrap(
																format!("@{handle}"),
																egui::FontId::proportional(12.5),
																colors.muted,
															)
															.size()
															.x
															+ 8.0
													}
													_ => 0.0,
												};
												let devices_width = if self.show_device_indicator
													&& !message.author.webhook
												{
													let guild = state
														.channel(message.channel)
														.and_then(|channel| channel.guild);
													let (status, _, _, clients) =
														crate::profiles::presence(
															state,
															message.author.id,
															guild,
														);
													crate::profiles::platform_badges_width(
														status, clients, 8.0,
													)
												} else {
													0.0
												};
												let server_tag = server_tag.filter(|tag| {
													ui.available_width()
														- tag_width(tag)
														- time_width
														- beside_width
														- devices_width
														- 8.0
														>= 48.0
												});
												let tag_trailing =
													server_tag.map_or(0.0, tag_width);
												let author = crate::name_styles::in_row(
													name_hover == Some(message.id),
													|| {
														crate::account_badge::name(
															ui,
															&message.author,
															&shown_author_name(
																state,
																message,
																self.username_display,
															),
															15.5,
															(
																colors.text_strong,
																author_colors,
																colors.chat,
															),
															egui::Sense::click(),
															48.0 + tag_trailing
																+ beside_width
																+ devices_width,
														)
													},
												)
												.on_hover_cursor(egui::CursorIcon::PointingHand);
												if avatar_hot || author.hovered() {
													let line = author.rect.bottom() - 1.0;
													ui.painter().hline(
														author.rect.x_range(),
														line,
														egui::Stroke::new(1.0, name_color),
													);
												}
												crate::user_menu::show(
													&author,
													state,
													&message.author,
													crate::user_menu::Place::Open,
													profile,
													&mut self.user_action,
												);
												profile.person_click(
													ui,
													&author,
													None,
													&message.author,
												);
												surface.keep(&author);
												if let Some(tag) = server_tag {
													let tag_resp = crate::profiles::server_tag(
														ui, tag, avatars, state.demo,
													);
													profile.guild_tag_click(&tag_resp, tag);
													surface.keep(&tag_resp);
												}
												if self.username_display
													== model::UsernameDisplay::Beside
													&& let Some(handle) = author_handle(message)
												{
													let display =
														state.message_author_name(message);
													if display != handle {
														ui.label(
															RichText::new(format!("@{handle}"))
																.size(12.5)
																.color(colors.muted),
														);
													}
												}
												if self.show_device_indicator
													&& !message.author.webhook
												{
													let guild = state
														.channel(message.channel)
														.and_then(|channel| channel.guild);
													let (status, _, _, clients) =
														crate::profiles::presence(
															state,
															message.author.id,
															guild,
														);
													crate::profiles::platform_badges(
														ui, status, clients,
													);
												}
												if let Some(view) = &alternative {
													let switch = view.switch(ui);
													surface.keep(&switch);
													if switch.clicked() {
														self.alternative_toggle = Some(id);
													}
												}
												let time = ui
													.label(
														RichText::new(crate::local_time::header(
															time,
														))
														.size(12.0)
														.color(colors.muted),
													)
													.on_hover_text_with(|| {
														crate::local_time::full(time)
													});
												surface.exclude(time.rect);
											},
										);
									}
									if let Some(system) = &system {
										// Only a thread-start row carries the thread affordances.
										let thread = (message.kind == 18 && system.content_shown)
											.then(|| {
												(
													state.thread_of(message).map(|c| c.id),
													message.channel,
												)
											});
										show_system(
											ui,
											system,
											compact_notice,
											time,
											state,
											profile,
											&mut self.user_action,
											&mut surface,
											thread,
											(
												&mut self.channel_reference,
												&mut self.threads_request,
											),
										);
									}
									// Retained wire flags also cover cached history; notification targeting stays session-only.
									if message.flags & (1 << 12) != 0 {
										crate::timestamp_picker::silent_indicator(ui);
									}
									let body = egui::Frame::NONE
										.inner_margin(egui::Margin {
											left: if message.forwarded { 16 } else { 0 },
											..Default::default()
										})
										.show(ui, |ui| {
											if compact && let Some(view) = &alternative {
												let switch = view.switch(ui);
												surface.keep(&switch);
												if switch.clicked() {
													self.alternative_toggle = Some(id);
												}
											}
											if message.forwarded {
												ui.label(
													RichText::new(crate::i18n::translate(
														"timeline-show-with-scroll-forwarded",
													))
													.size(13.0)
													.italics()
													.color(colors.muted),
												);
												ui.add_space(4.0);
											}
											let body_color = if deleted
												&& !self.suppressed_deleted_highlight.contains(&id)
											{
												Some(colors.danger)
											} else {
												None
											};
											let formatted =
												self.formatted.get(id, &message.content);
											let reveal = self
												.revealed
												.get(&id)
												.filter(|reveal| reveal.matches(message));
											let before = reveal.map_or_else(
												|| (0, false, Vec::new()),
												|reveal| {
													(
														reveal.text,
														reveal.media,
														reveal.attachments.clone(),
													)
												},
											);
											let mut text =
												if formatted.spoilers { before.0 } else { 0 };
											queue_missing_channel_reference(
												&mut self.channel_reference_load,
												formatted,
												state,
												text,
											);
											let mut media = before.1;
											let mut revealed_attachments = before.2.clone();
											let linked_sticker =
												crate::embeds::message_sticker(message);
											let content_shown =
												system.as_ref().is_some_and(|s| s.content_shown);
											let mut body_revealed = None;
											let mut edit_marker = message.edited.then_some(
												crate::markdown::EditMarker(message.edited_at),
											);
											if let Some(view) =
												alternative.as_ref().filter(|view| view.show)
											{
												text_line = view.paint(ui, &mut surface);
											} else if !content_shown
												&& linked_sticker.is_none()
												&& crate::embeds::message_emoji(message).is_none()
												&& (!compact_notice
													|| deleted
													|| !message.content.is_empty())
												&& !(self.hide_media_links
													&& crate::embeds::standalone_media_links(
														message,
													)) {
												body_revealed = Some(text);
												let jumbo = formatted.jumbo();
												text_line = ui
													.scope(|ui| {
														if jumbo {
															crate::design::jumbo_emoji(ui);
														}
														if let Some(color) = body_color {
															ui.visuals_mut().override_text_color =
																Some(color);
														}
														if deleted && message.content.is_empty() {
															ui.label(
																RichText::new(
																	crate::i18n::translate(
																		"timeline-show-with-scroll-deleted-message-had-no-text",
																	),
																)
																.size(16.0)
																.color(
																	body_color
																		.unwrap_or(colors.text),
																),
															);
														} else {
															let source =
																crate::mentions::MentionSource {
																	state,
																	channel: message.channel,
																};
															formatted.show_body(
																ui,
																&mut self.opening,
																&message.mentions,
																Some(&source),
																profile,
																(
																	&state.channels,
																	&mut self.channel_reference,
																	&state.guilds,
																	crate::mentions::known_roles(
																		state,
																		message.channel,
																	),
																),
																(avatars, state.demo, &mut text),
																&mut surface,
																"",
																crate::design::MessageCardSurface::Conversation,
																edit_marker.take(),
															);
														}
													})
													.response
													.rect;
											}
											if let Some(marker) = edit_marker {
												marker.show(ui);
											}
											if formatted.limited
												&& !alternative
													.as_ref()
													.is_some_and(|view| view.show)
											{
												ui.label(
													RichText::new(crate::i18n::translate(
														"timeline-show-with-scroll-display-limited-copy-message-for-the-full-text",
													))
													.small()
													.color(colors.muted),
												);
											}
											// Everything from here down is media; in a compact row it
											// starts under the time column, not after the author.
											let parent = ui;
											let mut below = compact_media(parent, media_origin);
											let ui = match below.as_mut() {
												Some(column) => column,
												None => &mut *parent,
											};
											let blur_spoilers = self.spoiler_media_style
												== model::SpoilerMediaStyle::Blur;
											let is_blur_media = |a: &model::Attachment| {
												a.is_image() || a.is_video()
											};
											let embed_concealed =
												crate::embeds::has_embed_spoilers(message)
													&& !media;
											let button_concealed_attachment =
												|a: &model::Attachment| {
													!media
														&& crate::embeds::attachment_spoiler(a)
														&& !before.2.contains(&a.id)
														&& !(blur_spoilers && is_blur_media(a))
												};
											let show_reveal_button = embed_concealed
												|| (!message.extra_content.components_v2
													&& message
														.attachments
														.iter()
														.any(button_concealed_attachment));
											if !message.extra_content.components_v2 {
												let previous_view = self.viewing;
												// Unmarked attachments stay visible; in blur mode, spoilered
												// images and videos stay inline behind a blurred overlay while
												// other spoilered files wait for the reveal button.
												for run in message
													.attachments
													.split(button_concealed_attachment)
													.filter(|run| !run.is_empty())
												{
													crate::attachments::show_subset(
														ui,
														message,
														run,
														avatars,
														&mut self.viewing,
														&mut self.opening,
														&mut self.download,
														&mut self.audio,
														&mut self.video,
														state.demo,
														&mut surface,
														crate::design::MessageCardSurface::Conversation,
														(blur_spoilers && !media)
															.then_some(&mut revealed_attachments),
													);
												}
												if self.viewing != previous_view {
													self.component_viewing = None;
													self.embed_viewing = None;
												}
											}
											if show_reveal_button {
												let reveal = ui.button(crate::i18n::translate(
													"timeline-show-with-scroll-reveal-spoiler-media",
												));
												surface.keep(&reveal);
												if reveal.clicked() {
													media = true;
													revealed_attachments.clear();
												}
											}
											if !embed_concealed {
												let invite_top = ui.cursor().top();
												crate::invites::show(
													ui,
													message,
													state,
													avatars,
													&mut self.invite_requests,
													&mut self.invite_action,
												);
												surface.exclude(egui::Rect::from_min_max(
													egui::pos2(ui.max_rect().left(), invite_top),
													egui::pos2(
														ui.max_rect().right(),
														ui.min_rect().bottom(),
													),
												));
												let embed_top = ui.cursor().top();
												let poll =
													message.reply_to.filter(|_| message.kind == 46);
												if crate::embeds::poll_result(
													ui,
													message,
													poll.is_some_and(|id| {
														state.can_open_reply_target(id)
													}),
												) && let Some(poll) = poll
												{
													self.request_reply_target(poll);
												}
												let (gif, first_card_rect) = crate::embeds::show(
													ui,
													message,
													&mut self.formatted,
													avatars,
													&mut self.opening,
													&mut self.channel_reference,
													&mut self.download,
													&mut self.audio,
													Some(&mut self.video),
													profile,
													state,
													crate::design::MessageCardSurface::Conversation,
													body_revealed,
													linked_sticker.as_ref().map(|s| s.id),
												);
												if let Some(gif) = gif {
													self.gif_favorite = Some(gif);
												}
												surface.exclude(egui::Rect::from_min_max(
													egui::pos2(ui.max_rect().left(), embed_top),
													egui::pos2(
														ui.max_rect().right(),
														ui.min_rect().bottom(),
													),
												));
												let own = state
													.user
													.as_ref()
													.is_some_and(|u| u.id == message.author.id);
												if own
													&& state.can_clear_embeds(
														message.channel,
														message.id,
													)
													&& !message.embeds.is_empty()
													&& ui.cursor().top() > embed_top
													&& !message.embeds_suppressed
												{
													let block = egui::Rect::from_min_max(
														egui::pos2(ui.max_rect().left(), embed_top),
														egui::pos2(
															ui.max_rect().right(),
															ui.cursor().bottom(),
														),
													);

													// Anchor to the first rendered embed card's actual right edge, not
													// the column edge: rich/link cards cap at 480px and inline-media
													// embeds at MEDIA_MAX_WIDTH, but narrow media render far narrower
													// than the cap. The renderer returns the first card's painted
													// rect; the cap only applies when it painted no card.
													let inline_media = message
														.embeds
														.first()
														.is_some_and(|embed| {
															matches!(
																embed.kind.as_str(),
																"image" | "gifv"
															) && (embed.image.is_some()
																|| embed.thumbnail.is_some()
																|| (embed.kind == "gifv"
																	&& embed.video.is_some()))
														});
													let cap = if inline_media {
														crate::avatars::media::MEDIA_MAX_WIDTH
													} else {
														480.0
													};
													let card_right = first_card_rect.map_or_else(
														|| block.left() + block.width().min(cap),
														|rect| rect.right(),
													);
													let close_rect = egui::Rect::from_min_size(
														egui::pos2(card_right, block.top() - 4.0),
														egui::vec2(24.0, 24.0),
													);
													// The button sits outside the card's right edge,
													// overlapping its top edge; keep it hovered there too.
													let hovered = ui.rect_contains_pointer(
														block.union(close_rect),
													);
													if hovered {
														// The selection surface registers its row interact
														// after this block; keep the straddling button out
														// of its hit area or it eats the button's top half.
														surface.exclude(close_rect);
														let mut close_ui = ui.new_child(
															egui::UiBuilder::new()
																.id_salt((
																	"embed-close",
																	message.id,
																))
																.max_rect(close_rect),
														);
														let clicked = crate::icons::button(
															&mut close_ui,
															crate::icons::Icon::Close,
															24.0,
															"timeline-message-actions-remove-all-embeds",
														)
														.clicked();
														if clicked {
															if ui.input(|i| i.modifiers.shift) {
																self.clear_embeds_direct = Some((
																	message.channel,
																	message.id,
																));
															} else {
																self.clear_embeds = Some((
																	message.channel,
																	message.id,
																));
															}
														}
													}
												}
											}
											if before != (text, media, revealed_attachments.clone())
											{
												if text == 0
													&& !media
													&& revealed_attachments.is_empty()
												{
													self.revealed.remove(&id);
												} else {
													self.revealed.insert(
														id,
														Revealed::with_attachments(
															message,
															text,
															media,
															revealed_attachments,
														),
													);
												}
												self.heights.remove(&id);
												ui.ctx().request_repaint();
											}
											if !message.components.is_empty() {
												let shown = ui.scope(|ui| {
													self.components.show(
														ui,
														message,
														state,
														avatars,
														&mut self.opening,
														&mut crate::components::MediaUi {
															component_viewing: &mut self
																.component_viewing,
															viewing: &mut self.viewing,
															download: &mut self.download,
															audio: &mut self.audio,
															video: &mut self.video,
															blur_spoilers: self.spoiler_media_style
																== model::SpoilerMediaStyle::Blur,
														},
													)
												});
												surface.exclude(shown.response.rect);
												if shown.inner.is_some() {
													self.component_action = shown.inner;
												}
											}
											if state.interactions.pending.as_ref().is_some_and(
												|pending| pending.message == Some(message.id),
											) {
												ui.small(crate::i18n::translate(
													"timeline-show-with-scroll-application-interaction-pending",
												));
											}
											if !message.components.is_empty()
												&& let Some(error) = state.interactions.error
											{
												ui.colored_label(colors.danger, error);
											}
											if message.ephemeral {
												ui.horizontal(|ui| {
													ui.spacing_mut().item_spacing.x = 4.0;
													let (icon, _) = ui.allocate_exact_size(
														egui::Vec2::splat(16.0),
														egui::Sense::hover(),
													);
													crate::icons::paint(
														ui.painter(),
														crate::icons::Icon::EyeSlash,
														icon,
														colors.muted,
													);
													ui.label(
														RichText::new(crate::i18n::translate(
															"timeline-show-with-scroll-only-you-can-see-this",
														))
														.size(13.0)
														.color(colors.muted),
													);
													let dismiss = ui
														.add(
															egui::Button::new(
																RichText::new(
																	crate::i18n::translate(
																		"timeline-show-with-scroll-dismiss-message",
																	),
																)
																.size(13.0)
																.color(colors.link),
															)
															.frame(false),
														)
														.on_hover_cursor(
															egui::CursorIcon::PointingHand,
														);
													surface.keep(&dismiss);
													if dismiss.clicked() {
														self.dismiss_ephemeral = Some(id);
													}
												});
											}

											let extra = linked_sticker.as_ref().filter(|linked| {
												!message
													.sticker_items
													.iter()
													.any(|item| item.id == linked.id)
											});
											for sticker in message.sticker_items.iter().chain(extra)
											{
												let response = ui
													.push_id(sticker.id, |ui| {
														crate::stickers::message(
															ui,
															sticker,
															state,
															avatars,
															&mut self.sticker_request,
															&mut self.browse_sticker,
														)
													})
													.inner;
												surface.keep(&response);
											}
											if message.poll.is_some() {
												let shown = ui.scope(|ui| {
													self.polls.show(ui, state, message, avatars)
												});
												surface.exclude(shown.response.rect);
												if let Some(action) = shown.inner {
													self.poll_action = Some((message.id, action));
												}
											}
											let unknown_system = message.unsupported
												&& message.system_summary().is_none();
											if unknown_system
												|| (message.extra_content.poll
													&& message.poll.is_none())
												|| ((message.extra_content.sticker_items
													|| message.extra_content.stickers)
													&& message.sticker_items.is_empty())
												|| ((message.extra_content.components
													|| message.extra_content.components_v2)
													&& message.components.is_empty())
											{
												if unknown_system {
													ui.label(
														RichText::new(crate::i18n::translate_args(
															"timeline-unsupported-message-type",
															&[("kind", &message.kind.to_string())],
														))
														.small()
														.color(colors.muted),
													);
												}
												for (present, label) in [
													(
														message.extra_content.poll
															&& message.poll.is_none(),
														"timeline-poll-preview-unavailable",
													),
													(
														(message.extra_content.sticker_items
															|| message.extra_content.stickers)
															&& message.sticker_items.is_empty(),
														"timeline-sticker-preview-unavailable",
													),
													(
														(message.extra_content.components
															|| message.extra_content.components_v2)
															&& message.components.is_empty(),
														"timeline-components-preview-unavailable",
													),
												] {
													if present {
														ui.label(
															RichText::new(crate::i18n::translate(
																label,
															))
															.small()
															.color(colors.muted),
														);
													}
												}
												let target = state
													.channels
													.iter()
													.find(|c| {
														c.id == message.channel
															&& state.can_view(c.id)
													})
													.and_then(|c| discord_url(c, Some(message.id)));
												let open = ui.add_enabled(
													target.is_some(),
													egui::Button::new(crate::i18n::translate(
														"timeline-show-with-scroll-open-in-discord",
													)),
												);
												surface.keep(&open);
												if open.clicked() {
													self.browser_opening = target;
												}
											}
											if message.forwarded
												&& let Some(origin) = &message.forward_origin
											{
												ui.add_space(4.0);
												if let Some(link) = crate::forwarding::origin(
													ui,
													state,
													id,
													origin,
													avatars,
													state.demo,
													&mut surface,
												) {
													self.opening = Some(link);
												}
											}
											finish_compact_media(parent, below);
										});
									body_bottom = body.response.rect.bottom();
									if message.forwarded {
										let rail = egui::Rect::from_min_max(
											body.response.rect.min,
											egui::pos2(
												body.response.rect.left() + 3.0,
												body.response.rect.bottom(),
											),
										);
										ui.painter().rect_filled(rail, 2.0, colors.selected);
									}
									// The thread card and reactions share the media column.
									let parent = ui;
									let mut below = compact_media(parent, media_origin);
									let ui = match below.as_mut() {
										Some(column) => column,
										None => &mut *parent,
									};
									// A "started a thread" row already links the thread inline.
									if system.is_none()
										&& let Some(thread) = state
											.thread_of(message)
											.map(|thread| thread.id)
											.or_else(|| state.unloaded_thread(message))
									{
										// The name and count come from the thread's channel; its
										// latest message only exists once the bounded read lands.
										let channel = state.channel(thread);
										let preview = state.thread_preview(thread);
										let name = channel
											.map(|channel| channel.name.as_str())
											.or_else(|| {
												preview.as_ref().and_then(|preview| {
													preview
														.channel
														.map(|channel| channel.name.as_str())
												})
											});
										let count = channel
											.and_then(|channel| channel.message_count)
											.or_else(|| {
												preview.as_ref().and_then(|preview| {
													preview
														.channel
														.and_then(|channel| channel.message_count)
												})
											});
										// A blocked author's latest reply stays out of the card
										// while the tweak hides their messages.
										let loaded =
											preview.as_ref().and_then(|preview| preview.last);
										let last = loaded.filter(|reply| {
											!self.hidden_blocked
												|| state.user_blocked(reply.author.id) != Some(true)
										});
										// The hidden reply's own ID is no fallback for the
										// card's activity time either.
										let hidden =
											loaded.filter(|_| last.is_none()).map(|reply| reply.id);
										let text = last.map(|reply| {
											thread_preview_text(
												ui,
												state,
												&mut self.formatted,
												message.channel,
												reply,
											)
										});
										let latest = last
											.map(|message| message.id)
											.or_else(|| {
												channel.and_then(|channel| channel.last_message)
											})
											.or_else(|| {
												preview.as_ref().and_then(|preview| {
													preview
														.channel
														.and_then(|channel| channel.last_message)
												})
											})
											.filter(|id| Some(*id) != hidden);
										ui.add_space(5.0);
										let (card, visible) = thread_card(
											ui,
											state,
											avatars,
											ThreadCard {
												name,
												count,
												last,
												text: text.as_deref(),
												latest,
											},
											&colors,
										);
										surface.keep(&card);
										if card.clicked() {
											self.channel_reference = Some(thread);
										}
										thread_card_rect = Some(card.rect);
										if visible && state.thread_preview_needs_read(thread) {
											self.thread_preview_request.get_or_insert(message.id);
										}
									}
									let reactions_top = ui.cursor().top();
									if deleted {
										crate::reactions::show_frozen(
											ui,
											state.reactions.display(message),
											(avatars, state.demo),
										);
									} else if let Some(action) = crate::reactions::show(
										ui,
										state.reactions.display(message),
										state.gateway_connected
											&& state.freshness == model::Freshness::Fresh
											&& state.can_read_history(message.channel),
										state.reactions.busy(),
										(state.history_pending && state.history_before.is_none())
											|| state.reactions.invalidated(message.id),
										(avatars, state.demo),
										message.id,
										state.reactions.users.as_ref(),
										|emoji, add| state.can_react(id, Some(emoji), add),
									) {
										match action {
											crate::reactions::Action::Reload => {
												self.reaction = Some((id, None));
											}
											crate::reactions::Action::Toggle(emoji) => {
												self.reaction = Some((id, Some(emoji)));
											}
											crate::reactions::Action::Inspect(emoji, open) => {
												reaction_menu |= open;
												self.reaction_users = Some((id, emoji, open));
											}
										}
									}
									surface.exclude(egui::Rect::from_min_max(
										egui::pos2(ui.max_rect().left(), reactions_top),
										egui::pos2(ui.max_rect().right(), ui.min_rect().bottom()),
									));
									fill_header_line(ui, compact, text_line);
									finish_compact_media(parent, below);
								});
							});
							// Discord ties the starter's avatar to the thread card under it.
							if let (Some(avatar), Some(card)) = (thread_gutter, thread_card_rect) {
								thread_connector(ui, avatar, card, &colors);
							}
							let mut cover = ui.min_rect();
							if body_bottom.is_finite() {
								cover.max.y = body_bottom;
							}
							double_click = ui
								.input(|input| {
									input
										.pointer
										.button_double_clicked(egui::PointerButton::Primary)
										.then(|| input.pointer.interact_pos())
										.flatten()
								})
								.filter(|pos| surface.blank_at(*pos));
							surface.cover(cover);
							surface.finish(ui);
						});
					let rect = row.response.rect;
					shown_rect = rect;
					// A group start's toolbar rises into the gap above it but stops short of the
					// previous message, as in Discord.
					let toolbar_top = rect.top() - if compact { 10.0 } else { 12.0 };
					// Right-aligned RTL text starts under the toolbar on a headerless row,
					// so the toolbar sits fully above it there.
					let toolbar_top = if compact && starts_rtl(&message.content) {
						(rect.top() - 27.0)
							.max(ui.clip_rect().top())
							.min(toolbar_top)
					} else {
						toolbar_top
					};
					let double_click = double_click.filter(|pos| {
						!deleted
							&& rect.contains(*pos)
							&& self
								.toolbar
								.is_none_or(|(_, toolbar)| !toolbar.contains(*pos))
							&& ui.ctx().layer_id_at(*pos) == Some(ui.layer_id())
							&& !egui::Popup::is_any_open(ui.ctx())
							&& ui.is_enabled()
					});
					if double_click.is_some()
						&& crate::interface_tweaks::on(
							ui.ctx(),
							extensions::InterfaceTweak::DoubleClickReplyEdit,
						) {
						let own = state
							.user
							.as_ref()
							.is_some_and(|u| u.id == message.author.id);
						if own && !message.unsupported && state.can_edit(message.channel, id) {
							crate::select::clear(ui.ctx());
							*editing = Some((message.channel, id, message.content.clone()));
							self.edit_started = true;
						} else if !own && state.can_send(message.channel) && !message.ephemeral {
							crate::select::clear(ui.ctx());
							selected_reply = Some(id);
						}
					} else if double_click.is_some()
						&& let Some(text) = self.double_click_reaction
					{
						let (emoji, reacted, enabled) = quick_reaction(state, message, text);
						if enabled {
							// The second click selected the nearest word in the blank band.
							crate::select::clear(ui.ctx());
							self.reaction = Some((id, Some(emoji)));
							if !reacted {
								self.quick_reaction_used = Some(text);
							}
						}
					}
					let mentioned = mentions_viewer(message, state);
					// Mentions mark the row in the warning colour; a private command response in
					// the house accent, as in the official client.
					let marked = if mentioned {
						Some(colors.warning)
					} else if message.ephemeral {
						Some(colors.accent)
					} else {
						None
					};
					if let Some(mark) = marked {
						ui.painter().set(
							background,
							egui::Shape::rect_filled(
								rect,
								0.0,
								crate::design::row_highlight(ui, mark, 0.10),
							),
						);
						ui.painter().rect_filled(
							egui::Rect::from_min_size(rect.min, egui::vec2(3.0, rect.height())),
							0.0,
							mark,
						);
					}
					let focus = ui.interact(
						rect,
						ui.scope_id().with("message-focus"),
						egui::Sense::focusable_noninteractive(),
					);
					focus.widget_info(|| {
						egui::WidgetInfo::labeled(
							egui::Role::Label,
							true,
							crate::i18n::translate_args(
								if mentioned {
									"timeline-message-label-mentioned"
								} else {
									"timeline-message-label"
								},
								&[("name", &message.author.name)],
							),
						)
					});
					let retained = retained_toolbar.is_some_and(|(active, _)| active == id);
					// The floating toolbar overlaps the row above; pointer inside it keeps this row active.
					let toolbar_hover = self
						.toolbar
						.filter(|(active, toolbar)| {
							*active == id && ui.rect_contains_pointer(*toolbar)
						})
						.is_some();
					let other_toolbar_hover = self
						.toolbar
						.filter(|(active, toolbar)| {
							*active != id && ui.rect_contains_pointer(*toolbar)
						})
						.is_some();
					let hovered = allow_hover
						&& (ui.rect_contains_pointer(rect) || toolbar_hover)
						&& !other_toolbar_hover
						&& !egui::Popup::is_any_open(ui.ctx())
						&& retained_toolbar.is_none_or(|(active, _)| active == id);
					if hovered {
						self.name_hover = Some(id);
					}
					let pointer_menu = (ui.rect_contains_pointer(rect) || toolbar_hover)
						&& !other_toolbar_hover
						&& !reaction_menu
						&& !egui::Popup::is_any_open(ui.ctx())
						&& (ui.input(|i| i.pointer.secondary_clicked())
							|| crate::select::open_menu(ui.ctx()));
					// Focus on a control inside the row (a link, or this row's own toolbar) counts
					// as the row's focus; a toolbar overlapping the row above stays with its row.
					let focus_within = if retained_toolbar.is_some() {
						retained && keyboard_focus.is_some()
					} else {
						keyboard_focus
							.as_ref()
							.is_some_and(|r| rect.contains(r.rect.center()))
					};
					let keyboard_menu = (focus.has_focus()
						|| focus_within
						|| (hovered && !timeline_keyboard_focus))
						&& !reaction_menu
						&& !egui::Popup::is_any_open(ui.ctx())
						&& ui.input_mut(|input| {
							input.consume_key(egui::Modifiers::SHIFT, egui::Key::F10)
						});
					let context_menu = pointer_menu || keyboard_menu;
					if context_menu
						|| hovered
						|| focus.has_focus()
						|| keyboard_focus.as_ref().is_some_and(|r| r.id == focus.id)
						|| retained
					{
						ui.painter().set(
							background,
							egui::Shape::rect_filled(
								rect,
								0.0,
								if let Some(mark) = marked {
									crate::design::row_highlight(ui, mark, 0.16)
								} else {
									crate::design::row_highlight(ui, colors.hover, 0.7)
								},
							),
						);
						if let Some(rect) = time_rect {
							ui.painter().text(
								rect.center(),
								egui::Align2::CENTER_CENTER,
								crate::local_time::clock(time),
								egui::FontId::proportional(11.0),
								colors.muted,
							);
							ui.interact(
								rect,
								ui.scope_id().with("timestamp"),
								egui::Sense::hover(),
							)
							.on_hover_text_with(|| crate::local_time::full(time));
						}
						let own = state
							.user
							.as_ref()
							.is_some_and(|u| u.id == message.author.id);
						if deleted {
							let toolbar_rect = egui::Rect::from_min_size(
								egui::pos2(rect.right() - 46.0, toolbar_top),
								egui::vec2(36.0, 28.0),
							);
							let mut toolbar = ui.new_child(
								egui::UiBuilder::new()
									.id_salt("hover-actions")
									.max_rect(toolbar_rect)
									.layout(egui::Layout::left_to_right(egui::Align::Center)),
							);
							toolbar.spacing_mut().item_spacing = egui::vec2(2.0, 0.0);
							toolbar.spacing_mut().button_padding = egui::vec2(4.0, 2.0);
							toolbar.spacing_mut().interact_size.y = 28.0;
							toolbar
								.painter()
								.rect_filled(toolbar_rect, 6.0, colors.raised);
							toolbar.painter().rect_stroke(
								toolbar_rect,
								6.0,
								egui::Stroke::new(1.0, colors.border),
								egui::StrokeKind::Inside,
							);
							let menu = action_button(
								&mut toolbar,
								crate::icons::Icon::More,
								"profiles-show-more",
							);
							menu.widget_info(|| {
								egui::WidgetInfo::labeled(
									egui::Role::Button,
									toolbar.is_enabled(),
									crate::i18n::translate_args(
										"timeline-deleted-message-actions-for",
										&[("user", &message.author.name)],
									),
								)
							});
							let mut popup =
								egui::Popup::menu(&menu).frame(crate::design::menu_frame(ui));
							if context_menu {
								popup = popup.open_memory(Some(egui::SetOpenCommand::Bool(true)));
							}
							if pointer_menu
								|| (!keyboard_menu
									&& !menu.clicked()
									&& egui::Popup::position_of_id(toolbar.ctx(), popup.get_id())
										.is_some())
							{
								popup = popup.at_pointer_fixed();
							}
							let mut action = None;
							deleted_message_actions(popup, &mut action);
							match action {
								Some(DeletedLocalAction::ToggleHighlight) => {
									if !self.suppressed_deleted_highlight.remove(&id) {
										self.suppressed_deleted_highlight.insert(id);
									}
								}
								Some(DeletedLocalAction::Remove) => {
									self.remove_preserved = Some(id);
								}
								None => {}
							}
							self.toolbar = Some((id, toolbar_rect));
						} else {
							let react = state.can_react(id, None, true)
								|| message.reactions.as_ref().is_some_and(|items| {
									items
										.iter()
										.any(|r| state.can_react(id, Some(&r.emoji), true))
								});
							// Holding Shift exposes direct utility actions and quick delete; More stays on normal hover.
							let shift = ui.input(|input| input.modifiers.shift);
							let can_pin = state.can_pin(message.channel, id);
							let can_delete = state.can_delete(message.channel, id);
							let link = state
								.channel(message.channel)
								.and_then(|channel| discord_url(channel, Some(id)));
							let plugin_buttons = self
								.extension_actions
								.iter()
								.filter(|a| a.slot == Some(extensions::Placement::Toolbar))
								.count();
							let translate = translatable(message);
							let buttons = if shift {
								4 + usize::from(link.is_some())
									+ usize::from(can_mark_unread)
									+ usize::from(can_pin)
									+ usize::from(translate)
									+ usize::from(own)
									+ usize::from(can_delete)
							} else {
								(if react { 4 } else { 1 })
									+ 2
									+ usize::from(translate)
									+ usize::from(own)
							} + plugin_buttons;
							let width = buttons as f32 * 30.0;
							let toolbar_rect = egui::Rect::from_min_size(
								egui::pos2(
									(rect.right() - 16.0 - width).max(rect.left()),
									toolbar_top,
								),
								egui::vec2(width, 28.0),
							);
							// A child overlay keeps hover from changing wrapping or cached row heights.
							let mut toolbar = ui.new_child(
								egui::UiBuilder::new()
									.id_salt("hover-actions")
									.max_rect(toolbar_rect)
									.layout(egui::Layout::left_to_right(egui::Align::Center)),
							);
							toolbar.spacing_mut().item_spacing = egui::vec2(2.0, 0.0);
							toolbar.spacing_mut().button_padding = egui::vec2(4.0, 2.0);
							toolbar.spacing_mut().interact_size.y = 28.0;
							toolbar
								.painter()
								.rect_filled(toolbar_rect, 6.0, colors.raised);
							toolbar.painter().rect_stroke(
								toolbar_rect,
								6.0,
								egui::Stroke::new(1.0, colors.border),
								egui::StrokeKind::Inside,
							);
							if shift {
								copy_action_button(
									&mut toolbar,
									crate::icons::Icon::Hash,
									"timeline-message-actions-copy-message-id",
									egui::Id::unique(("copy-id", state.generation, id)),
									&mut self.copy_feedback,
									|| id.to_string(),
								);
								if let Some(link) = &link {
									copy_action_button(
										&mut toolbar,
										crate::icons::Icon::Link,
										"timeline-message-actions-copy-message-link",
										egui::Id::unique(("copy-link", state.generation, id)),
										&mut self.copy_feedback,
										|| link.clone(),
									);
								}
								if can_mark_unread
									&& action_button(
										&mut toolbar,
										crate::icons::Icon::Inbox,
										"timeline-message-actions-mark-unread",
									)
									.clicked()
								{
									self.mark_unread = Some(id);
								}
								let pinned = state.is_pinned(message.channel, id);
								if can_pin
									&& action_button(
										&mut toolbar,
										crate::icons::Icon::Pin,
										if pinned {
											"timeline-message-actions-unpin-message"
										} else {
											"timeline-message-actions-pin-message"
										},
									)
									.clicked()
								{
									self.pin_request = Some((message.channel, id, !pinned));
								}
								if toolbar
									.add_enabled_ui(
										state.can_send(message.channel) && !message.ephemeral,
										|ui| {
											action_button(
												ui,
												crate::icons::Icon::Reply,
												"timeline-message-actions-reply",
											)
										},
									)
									.inner
									.clicked()
								{
									selected_reply = Some(id);
								}
								if translate
									&& action_button(
										&mut toolbar,
										crate::icons::Icon::Globe,
										"timeline-message-actions-translate",
									)
									.clicked()
									&& let Some((url, truncated)) = translation_url(message)
								{
									self.truncated_translation = truncated.then(|| url.clone());
									self.browser_opening = Some(url);
								}
							}
							if react && !shift {
								let quick = self
									.quick_reactions
									.unwrap_or(crate::reactions::QUICK_DEFAULTS);
								let mut last = egui::Rect::NOTHING;
								for (index, text) in quick.into_iter().enumerate() {
									let (emoji, reacted, enabled) =
										quick_reaction(state, message, text);
									let response = toolbar
										.push_id(("quick-reaction", index), |ui| {
											ui.add_enabled_ui(enabled, |ui| {
												crate::reactions::quick_button(ui, text, reacted)
											})
											.inner
										})
										.inner;
									last = response.rect;
									if response.clicked() {
										self.reaction = Some((id, Some(emoji)));
										if !reacted {
											self.quick_reaction_used = Some(text);
										}
									}
								}
								let x = last.right() + 1.0;
								toolbar.painter().vline(
									x,
									last.y_range().shrink(6.0),
									egui::Stroke::new(1.0, colors.border),
								);
							}
							if !shift
								&& translate
								&& action_button(
									&mut toolbar,
									crate::icons::Icon::Globe,
									"timeline-message-actions-translate",
								)
								.clicked()
								&& let Some((url, truncated)) = translation_url(message)
							{
								self.truncated_translation = truncated.then(|| url.clone());
								self.browser_opening = Some(url);
							}
							if let Some((anchor, trigger)) = crate::reactions::add_button(
								&mut toolbar,
								react,
								state.reactions.busy(),
							) {
								self.reaction_picker = Some((id, anchor, trigger));
							}
							let can_reply = state.can_send(message.channel) && !message.ephemeral;
							let can_edit =
								!message.unsupported && state.can_edit(message.channel, id);
							if own
								&& toolbar
									.add_enabled_ui(can_edit, |ui| {
										action_button(
											ui,
											crate::icons::Icon::Pencil,
											"timeline-message-actions-edit-message",
										)
									})
									.inner
									.clicked()
							{
								*editing = Some((message.channel, id, message.content.clone()));
								self.edit_started = true;
							}
							if shift
								&& toolbar
									.add_enabled_ui(state.can_forward(id), |ui| {
										action_button(
											ui,
											crate::icons::Icon::Forward,
											"timeline-message-actions-forward",
										)
									})
									.inner
									.clicked()
							{
								self.forward_request = Some(id);
							}
							if !shift
								&& toolbar
									.add_enabled_ui(can_reply, |ui| {
										action_button(
											ui,
											crate::icons::Icon::Reply,
											"timeline-message-actions-reply",
										)
									})
									.inner
									.clicked()
							{
								selected_reply = Some(id);
							}
							// Plugin buttons placed in the toolbar, after Reply as in Discord.
							for action in self
								.extension_actions
								.iter()
								.filter(|a| a.slot == Some(extensions::Placement::Toolbar))
							{
								if toolbar
									.push_id(("plugin", &action.plugin, &action.action), |ui| {
										crate::extensions_ui::action_icon_button(
											ui, action, 28.0, false,
										)
									})
									.inner
									.clicked()
								{
									self.extension_request = Some((
										action.clone(),
										message.display_text().into_owned(),
										crate::extensions_ui::MessageTarget {
											channel: message.channel,
											message: id,
											author: message.author.id,
										},
									));
								}
							}
							if can_delete
								&& shift
								&& toolbar
									.push_id("quick-delete", |ui| {
										action_button(
											ui,
											crate::icons::Icon::Trash,
											"timeline-message-actions-delete-message",
										)
									})
									.inner
									.clicked()
							{
								self.quick_delete = Some((message.channel, id));
							}
							let popup_id = egui::Id::unique(("message-menu", state.generation, id));
							if keyboard_menu {
								self.keyboard_menu_row = Some(id);
							} else if self.keyboard_menu_row == Some(id)
								&& !egui::Popup::is_id_open(toolbar.ctx(), popup_id)
							{
								self.keyboard_menu_row = None;
							}
							// Shift hides the More icon; right-click and Shift+F10 still use the row anchor.
							let more = (!shift).then(|| {
								action_button(
									&mut toolbar,
									crate::icons::Icon::More,
									"profiles-show-more",
								)
							});
							let menu = match &more {
								Some(more) if self.keyboard_menu_row != Some(id) => more.clone(),
								_ => focus.clone(),
							};
							if let Some(more) = &more {
								more.widget_info(|| {
									egui::WidgetInfo::labeled(
										egui::Role::Button,
										toolbar.is_enabled(),
										crate::i18n::translate_args(
											"timeline-message-actions-for",
											&[("user", &message.author.name)],
										),
									)
								});
							}
							let mut popup = egui::Popup::menu(&menu)
								.frame(crate::design::menu_frame(ui))
								.id(popup_id);
							if context_menu {
								popup = popup.open_memory(Some(egui::SetOpenCommand::Bool(true)));
							}
							if pointer_menu
								|| (!keyboard_menu
									&& !menu.clicked()
									&& egui::Popup::position_of_id(toolbar.ctx(), popup.get_id())
										.is_some())
							{
								popup = popup.at_pointer_fixed();
							}
							let can_clear_embeds =
								!message.unsupported && state.can_clear_embeds(message.channel, id);
							if state.selected == Some(message.channel)
								&& (!state.application_commands_cover(message.channel)
									|| state.application_commands.stale)
								&& !state.application_commands.loading
							{
								self.context_catalog_request = Some(message.channel);
							}
							message_actions(
								popup,
								(
									message,
									link.as_deref(),
									&self.extension_actions,
									&mut self.extension_request,
								),
								(own, can_reply, can_edit, can_delete, can_clear_embeds),
								(
									can_mark_read.then_some(&mut self.mark_read),
									can_mark_unread.then_some(&mut self.mark_unread),
									&mut selected_reply,
								),
								(editing, &mut self.edit_started),
								deleting,
								(&mut self.clear_embeds, &mut self.clear_embeds_direct),
								(
									can_pin,
									state.is_pinned(message.channel, id),
									&mut self.pin_request,
								),
								(
									state.can_create_thread(message.channel)
										&& state.thread_of(message).is_none(),
									&mut self.thread_request,
								),
								(state.can_forward(id), &mut self.forward_request),
								state
									.application_commands
									.commands
									.iter()
									.filter(|command| {
										command.kind == 3
											&& state.can_use_application_command(
												message.channel,
												command,
											)
									})
									.cloned()
									.collect(),
								&mut self.context_request,
								(
									state.application_commands.loading,
									state.application_commands.error,
									state.application_commands.stale
										|| state.application_commands.error.is_some(),
								),
								message
									.reactions
									.as_ref()
									.filter(|_| state.can_read_history(message.channel))
									.and_then(|items| items.first())
									.map(|reaction| {
										(reaction.emoji.clone(), &mut self.reaction_users)
									}),
							);
							self.toolbar = Some((id, toolbar_rect));
						}
					}
					if selected_reply.or(state.reply_target()) == Some(id)
						|| self.highlighted.is_some_and(|(target, _)| target == id)
					{
						ui.painter().set(
							background,
							egui::Shape::rect_filled(
								rect,
								0.0,
								crate::design::row_highlight(ui, colors.accent, 0.25),
							),
						);
					}
				});
				if self.observe_shown
					&& !deleted
					&& !message.ephemeral
					&& !message.content.is_empty()
					&& ui.is_rect_visible(response.response.rect)
				{
					if self.shown_visible >= self.shown_offset && self.shown.len() < MAX_SHOWN_ROWS
					{
						self.shown.push(id);
					}
					self.shown_visible += 1;
				}
				measurements.push((id, key, response.response.rect.height()));
				// A closed run shows only its bar; seeing the bar counts as seeing the run.
				let shows_newest = newest_displayable.is_some_and(|newest| {
					newest == id
						|| (folded && fold.is_some_and(|fold| (id..=fold.last).contains(&newest)))
				});
				if index >= anchor && shows_newest && shown_rect.intersect(clip).is_positive() {
					newest_visible = true;
				}
			}
			// Visible rows occupy their measured height immediately; leading overscan
			// still occupies its old height until the next anchored pass.
			for (index, (_, _, height)) in (first..end).zip(&measurements) {
				if index >= anchor {
					self.rows[index].1 = *height;
				}
			}
			// Names follow the hovered row a pass late; draw that pass even if the pointer stops.
			if self.name_hover != name_hover {
				ui.ctx().request_repaint();
			}
			// Rendered rows already took their new heights above; only unrendered rows remain.
			let trailing: f32 = self.rows[end..].iter().map(|(_, height)| *height).sum();
			ui.add_space(trailing);
			for (index, (pending, height)) in pending_rows.iter().enumerate() {
				let compact = index > 0
					|| state.timeline.iter().next_back().is_some_and(|previous| {
						let now = crate::local_time::now();
						state
							.user
							.as_ref()
							.is_some_and(|user| user.id == previous.author.id)
							&& !previous.unsupported
							&& !previous.extra_content.any()
							&& timestamp(previous.id).date() == now.date()
							&& (now - timestamp(previous.id)).whole_seconds() < 300
					});
				let top = ui.cursor().top() - content_top;
				if top + height < viewport.min.y - 100.0 || top > viewport.max.y + 100.0 {
					ui.add_space(*height);
					continue;
				}
				let response = ui.push_id(("pending", &pending.nonce), |ui| {
					crate::pending::show(
						ui,
						pending,
						(
							compact,
							group_gap(self.compact_messages),
							self.compact_messages,
							pending_order(&pending.nonce),
						),
						state,
						(
							avatars,
							&mut self.opening,
							profile,
							&mut self.channel_reference,
							&mut self.pending_formatted,
						),
						upload,
						(
							&mut self.restore_pending,
							&mut self.dismiss_pending,
							&mut self.cancel_upload,
						),
					);
				});
				let measured = response.response.rect.height();
				if (measured - height).abs() > 1.0 {
					pending_reflowing = true;
					ui.ctx().request_discard("Pending message height settled");
					ui.ctx().request_repaint();
				}
				self.pending_heights.insert(pending.nonce.clone(), measured);
			}
			// Only the end of the conversation has extra space; it scrolls with the messages.
			ui.add_space(end_padding);
			// Nested embeds have consumed their wheel input; the rest moves the timeline.
			timeline_wheel = ui.input(|input| input.smooth_scroll_delta().y);
			viewport.min.y
		});
		self.scroll_offset = output.state.clamped_offset().y;
		self.scroll_id = Some(output.id);
		if jumped_to.is_some_and(|target| (self.scroll_offset - target).abs() > 1.0) {
			self.jump = false;
			ui.ctx().request_discard("Timeline live edge settled");
		}
		// ScrollArea applies wheel input after laying out its contents. Preserve that
		// movement when new row measurements rebuild the timeline on the next pass.
		let spare = if welcome || !live_edge {
			0.0
		} else {
			(output.inner_rect.height() - lead_packed).max(0.0)
		};
		let lead = spare;
		let (anchor, _, anchor_top) = visible_range(
			&self.rows,
			(output.state.clamped_offset().y - lead).max(0.0),
			(output.state.clamped_offset().y + output.inner_rect.height() - lead).max(0.0),
		);
		let inset = output.state.clamped_offset().y - lead - anchor_top;
		// The introduction or older-page placeholder is not a message, so a saved reading
		// cursor could not restore it; anchor on the first message with it as negative inset.
		self.anchor = match self.rows.get(anchor) {
			Some(&(INTRO, height)) => self
				.rows
				.get(anchor + 1)
				.map(|(id, _)| (*id, inset - height)),
			row => row.map(|(id, _)| (*id, inset)),
		};
		if let Some((head, fold)) = fold_toggle {
			if fold.expanded {
				self.collapse_fold(head, fold);
			} else {
				self.expand_fold(head);
			}
			// The bar stays where it was on screen while its run opens or closes below it.
			// At the live edge the view keeps following the newest message instead.
			if !self.following {
				let top = anchor_offset(&self.rows, head, 0.0);
				self.anchor = Some((head, output.state.clamped_offset().y - lead - top));
			}
			ui.ctx().request_repaint();
		}
		if selected_reply.is_some() {
			state.reply = selected_reply.map(client_core::Reply::to);
			self.reply_started = true;
		}
		let distance_from_bottom =
			(output.content_size.y - output.state.clamped_offset().y - output.inner_rect.height())
				.max(0.0);
		let whole_conversation_visible =
			state.older_exhausted && packed <= output.inner_rect.height() + 3.0;
		let at_bottom = distance_from_bottom <= 3.0 || whole_conversation_visible;
		self.at_bottom = at_bottom;
		// The live edge counts even when service latest metadata outlived a deleted message;
		// otherwise the unread banners could never resolve for that channel.
		self.at_current_latest = state.live_edge_latest().is_some()
			|| state.timeline.iter().next_back().is_some_and(|message| {
				state.channels.iter().any(|channel| {
					Some(channel.id) == state.selected && channel.last_message == Some(message.id)
				})
			});
		let channel_latest = state
			.selected
			.and_then(|channel| state.channel(channel))
			.and_then(|channel| channel.last_message);
		let scrolled_toward_bottom = ui.input(|input| {
			(timeline_wheel + autoscroll_delta < 0.0
				&& (session.holding()
					|| selection_scroll != 0.0
					|| input
						.pointer
						.hover_pos()
						.is_some_and(|pos| output.inner_rect.contains(pos))))
				|| (input.pointer.any_down() && output.state.clamped_offset().y > output.inner)
		});
		// A window that does not fill the view cannot be scrolled, so it fetches newer pages
		// until it does, like Discord after jumping to an early message.
		let underfilled = output.content_size.y <= output.inner_rect.height() + 1.0;
		if at_bottom && (can_load_newer || self.at_current_latest) {
			if can_load_newer {
				if underfilled && !scrolled_toward_bottom {
					self.fill_newer = true;
				} else if scrolled_toward_bottom {
					self.load_newer = true;
					self.browse_away();
					if autoscroll_delta == 0.0 {
						ui.ctx().request_repaint();
					}
				}
			} else if scrolled_toward_bottom {
				self.target_browsing = false;
				self.hold_read_ack = false;
				// Scrolling down to the live edge reads the section, so its banner goes away
				// once the latest message is actually on screen.
				self.dismiss_on_arrival = true;
				if state.history_targeted || state.history_after.is_some() {
					self.latest = true;
				}
				if autoscroll_delta == 0.0 {
					ui.ctx().request_repaint();
				}
			}
		}
		if fresh_wheel && timeline_wheel != 0.0 && self.present_scroll.take().is_some() {
			self.following = false;
			self.left_live_edge = true;
		}
		let was_following = self.following;
		let timeline_scrolled_up =
			output.state.clamped_offset().y < before_offset - 0.001 || autoscroll_delta > 0.0;
		// A pointer moved the timeline only when it dragged the scrollbar (a track click
		// jumps before it counts as a drag) or dragged the content itself. A text selection
		// or a resize elsewhere can coincide with a layout correction that lowers the offset.
		let bar = output.id.with(1_usize);
		let content_drag = output.id.with("area");
		let dragged = ui
			.ctx()
			.dragged_id()
			.is_some_and(|id| id == bar || id == content_drag)
			|| ui
				.ctx()
				.read_response(bar)
				.is_some_and(|response| response.is_pointer_button_down_on());
		let timeline_scrolled_down = output.state.clamped_offset().y > before_offset + 0.001;
		let dragged_up = dragged && timeline_scrolled_up;
		let dragged_down = dragged && timeline_scrolled_down;
		// A drag that stops short of the bottom picks a place, whichever way it went.
		let dragged_away = dragged_up || (dragged_down && !at_bottom);
		// Layout corrections also move the offset up while a jump settles. Only a wheel
		// the timeline received, autoscroll, a scrollbar or content drag, or a selection
		// scroll that actually moved up counts as leaving it.
		let pointer_on_timeline = ui.input(|input| {
			input
				.pointer
				.hover_pos()
				.is_some_and(|pos| output.inner_rect.contains(pos))
		});
		let user_scrolled_up = timeline_scrolled_up
			&& ((timeline_wheel > 0.0 && pointer_on_timeline)
				|| (autoscroll_delta > 0.0 && (session.holding() || selection_scroll != 0.0)));
		// Keyboard selection asks the scroll area to reveal the cursor. That moves the
		// offset with no wheel or drag. A layout clamp while still at the bottom does not.
		let selection_scrolled_up = timeline_scrolled_up
			&& !at_bottom
			&& user_scroll == 0.0
			&& !dragged
			&& crate::select::has_selection(ui.ctx());
		if user_scrolled_up || dragged_away || selection_scrolled_up || selection_key_up {
			self.left_live_edge = true;
		}
		if dragged_away || selection_key_up {
			// A glide in flight would pull the reader back down from the place they moved
			// to. A wheel cancels it above.
			self.present_scroll = None;
		}
		if (scrolled_toward_bottom && !dragged_away) || (timeline_scrolled_down && at_bottom) {
			self.left_live_edge = false;
		}
		self.following = !self.target_browsing
			&& (whole_conversation_visible
				|| (was_following
					&& !user_scrolled_up
					&& !dragged_away
					&& !selection_scrolled_up
					&& !selection_key_up)
				|| self.present_scroll.is_some()
				|| (at_bottom && !self.left_live_edge));
		// A Present glide follows before it arrives. Messages below it are not seen until it
		// lands, and a wheel can still cancel it short of them.
		// Rows that measure differently from their estimates move the view next frame, so the
		// latest message may not be painted yet. Reading waits until it is painted in a settled
		// layout.
		let settles = |heights: &BTreeMap<Id, (u64, f32)>, id: Id, key: u64, height: f32| {
			heights
				.get(&id)
				.is_none_or(|(old_key, old)| *old_key != key || (*old - height).abs() > 1.0)
		};
		let reflowing = pending_reflowing
			|| measurements.iter().any(|&(id, key, height)| {
				!(id == OLDER && older_row) && settles(&self.heights, id, key, height)
			});
		let arrived = self.following
			&& self.present_scroll.is_none()
			&& at_bottom
			&& newest_visible
			&& !reflowing;
		self.settled_arrival = arrived;
		if self.left_live_edge {
			self.dismiss_on_arrival = false;
		} else if arrived && self.dismiss_on_arrival {
			self.dismiss_on_arrival = false;
			self.unread_dismissed = Some(channel_latest);
		}
		if arrived
			&& self.at_current_latest
			&& !state.history_targeted
			&& state.history_after.is_none()
			&& ui.input(|i| i.focused)
			&& let Some(latest) = state.live_edge_latest()
		{
			self.seen_latest = Some(latest);
			// A focused reader at the live edge reads each arrival as it lands: nothing they
			// watched may raise the banner or add to its count. An unacknowledged join keeps
			// its banner until the reader scrolls toward the bottom or marks it read.
			if !self.hold_read_ack && ui.is_enabled() {
				self.unread_dismissed = Some(channel_latest);
			}
		}
		if arrived
			&& !self.hold_read_ack
			&& ui.is_enabled()
			&& self.mark_unread.is_none()
			&& !state.history_targeted
			&& state.history_after.is_none()
			&& ui.input(|i| i.focused)
			&& let Some(latest) = state.live_edge_latest()
			&& self.auto_read_attempt != Some(latest)
			&& self.at_current_latest
			&& state.can_mark_read(latest)
		{
			// One automatic attempt per viewed latest message; failed ACKs remain manually retryable.
			self.auto_read_attempt = Some(latest);
			self.mark_read = Some(latest);
		}
		let mut reflow = false;
		if let Some(action) = intro_action {
			self.user_action = Some(action);
		}
		for (id, key, height) in measurements {
			if id == OLDER && older_row {
				// The placeholder has a fixed height and nothing to settle.
				continue;
			}
			self.measured_rows.insert(id);
			if settles(&self.heights, id, key, height) {
				self.heights.insert(id, (key, height));
				reflow = true;
			}
		}
		if reflow {
			self.reflow_frames = self.reflow_frames.saturating_add(1);
			self.consecutive_reflows = self.consecutive_reflows.saturating_add(1);
			self.revision = u64::MAX;
			let user_scrolling = scroll_delta != 0.0 || session.holding();
			// The glide already aims at this frame's live edge; a jump would cut it short.
			if was_following
				&& !user_scrolling
				&& !self.left_live_edge
				&& self.present_scroll.is_none()
			{
				self.following = true;
				self.jump = true;
				// An anchored reader keeps this frame's places. The next frame
				// applies the new leading height through the scroll anchor.
				if !dimensions_changed || channel_changed {
					ui.ctx().request_discard("Timeline message heights settled");
				}
			}
			ui.ctx().request_repaint();
		}
		if !reflow {
			self.consecutive_reflows = 0;
		}
		// Explicit upward input requests one page even when a short view cannot scroll.
		// Idle layout still never drains history merely to fill the viewport.
		self.load_older = output.state.clamped_offset().y < 160.0
			&& ui.input(|i| {
				timeline_wheel + autoscroll_delta > 0.0
					&& (session.holding()
						|| selection_scroll != 0.0
						|| i.pointer
							.hover_pos()
							.is_some_and(|pos| output.inner_rect.contains(pos)))
			})
			&& state.can_load_older();
		if self.load_older {
			self.browse_away();
		}
		// Discord-style overlays: an unread strip hangs from the top edge, the typing indicator
		// floats in the reserved strip above the composer, and a round control offers the way
		// back to the live edge. They are painted after the scroll area so they sit above the
		// messages and win the hit-test.
		let area = output.inner_rect;
		let now = std::time::Instant::now();
		let typing = state
			.selected
			.filter(|channel| crate::typing::active(state, *channel, now));
		// The bottom edge fades into the composer: one continuous ramp from nothing down to the
		// chat surface, with no flat band anywhere in it. While someone is typing the ramp runs
		// tall enough to carry the indicator, and denser once the reader has scrolled away from
		// the live edge, so the line stays legible over the messages behind it.
		//
		// A see-through surface (window transparency or a background image) cannot hide messages
		// without also tinting what shows through, so its ramp only ever reaches the surface's
		// own tint, and at the live edge, where the reserved strip is empty, it is skipped.
		let surface = crate::design::section_surface(
			ui,
			crate::design::window_palette(ui).chat,
			crate::design::ImageSection::MessageList,
		);
		let see_through = surface.a() < 255;
		let slowmode = state
			.selected
			.filter(|channel| state.slowmode(*channel).is_some() && state.can_compose(*channel));
		let fade_height = if see_through && self.following {
			0.0
		} else if typing.is_some() || slowmode.is_some() {
			crate::typing::OVERLAY_HEIGHT + 8.0
		} else {
			20.0
		};
		let dense = if see_through {
			surface
		} else if self.following {
			surface.gamma_multiply(0.88)
		} else {
			surface.to_opaque()
		};
		let fade_rect = egui::Rect::from_min_max(
			egui::pos2(area.left(), (area.bottom() - fade_height).max(area.top())),
			area.right_bottom(),
		);
		let mut fade = egui::Mesh::default();
		// Stacked strips approximate a smooth ease instead of a straight ramp, which reads as a
		// visible edge where it starts.
		const FADE_STEPS: usize = 12;
		for step in 0..=FADE_STEPS {
			let t = step as f32 / FADE_STEPS as f32;
			let y = fade_rect.top() + fade_rect.height() * t;
			let color = dense.gamma_multiply(t * t * (3.0 - 2.0 * t));
			fade.colored_vertex(egui::pos2(fade_rect.left(), y), color);
			fade.colored_vertex(egui::pos2(fade_rect.right(), y), color);
			if step > 0 {
				let base = (step as u32 - 1) * 2;
				fade.add_triangle(base, base + 1, base + 3);
				fade.add_triangle(base, base + 3, base + 2);
			}
		}
		ui.painter()
			.with_clip_rect(area)
			.add(egui::Shape::mesh(fade));
		let mut strip = egui::Rect::from_min_max(
			egui::pos2(
				area.left() + 16.0,
				(area.bottom() - crate::typing::OVERLAY_HEIGHT).max(area.top()),
			),
			egui::pos2(area.right() - 16.0, area.bottom()),
		);
		if let Some(channel) = slowmode {
			// The typing line stops short of the slowmode notice at the strip's end.
			let taken = crate::slowmode::overlay(ui, strip, state, channel, now);
			strip.max.x = (strip.max.x - taken - 12.0).max(strip.min.x);
		}
		if let Some(channel) = typing {
			crate::typing::overlay(ui, strip, state, channel, now, dense.to_opaque());
		}
		let browsing_history = state.history_targeted
			|| state.history_before.is_some()
			|| state.history_after.is_some();
		let missed = state.show_missed_banner();
		let opening_unread =
			missed && state.freshness == model::Freshness::Loading && state.history_pending;
		let watching_latest = self.following
			&& self.at_current_latest
			&& newest_visible
			&& state.live_edge_latest().is_some()
			&& ui.input(|input| input.focused);
		// A banner already on screen stays through a glide until the view settles at the
		// arrival; watching the live edge keeps a new one from appearing at all.
		let seen_latest = watching_latest && (arrived || !self.unread_shown);
		let raise_unread = missed
			&& (state.timeline.iter().next().is_some() || opening_unread)
			&& (opening_unread || self.hold_read_ack || !seen_latest);
		// Once raised, the banner stays with its divider for the rest of the visit, unless the
		// reader dismissed it and nothing newer has arrived since.
		let dismissed = self.unread_dismissed == Some(channel_latest);
		let kept_unread = self.unread_session && self.unread_boundary.is_some() && !dismissed;
		let show_unread = (raise_unread || kept_unread) && !dismissed;
		let can_jump_unread = show_unread && (state.can_jump_unread() || kept_unread);
		// Latest-message metadata can outlive a deleted message. A complete, visible
		// latest page has nowhere useful to jump; targeted pages still need navigation.
		// Older history needs no bar of its own: the round control leads back to the present.
		self.unread_shown = show_unread
			&& (!whole_conversation_visible
				|| browsing_history
				|| opening_unread
				|| self.hold_read_ack
				|| kept_unread);
		if self.unread_shown {
			self.unread_session |= self.unread_boundary.is_some();
			let summary = self.unread_summary(state);
			let (jump_unread, mark_read) =
				unread_banner(ui, banner_rect(area), can_jump_unread, summary.as_deref());
			if jump_unread {
				if state.can_jump_unread() {
					self.unread_jump = true;
					self.browse_away();
				} else if let Some(boundary) = self.unread_boundary {
					// The section was acknowledged during this visit; its divider is still loaded.
					self.request_reply_target(boundary);
				}
				// The reader is at the section now; only later arrivals bring the banner back.
				self.unread_dismissed = Some(channel_latest);
			}
			if mark_read {
				self.unread_dismissed = Some(channel_latest);
				self.hold_read_ack = false;
				self.queue_mark_channel_read(state);
			}
		}
		// Older pages appended to the live timeline keep their cursor after loading; that
		// alone must not raise the bar the moment a reader nudges upward. Only pages that are
		// detached from the live edge (targeted or forward history) show it immediately.
		let detached_page = state.history_targeted || state.history_after.is_some();
		let unread = state
			.selected
			.is_some_and(|channel| state.missed(channel) == Some(true));
		// Messages that landed at the live edge after the reader last had it on screen.
		let new_below = if self.following || browsing_history || !self.at_current_latest {
			0
		} else {
			self.seen_latest
				.or(self.unread_dismissed.flatten())
				.map_or(0, |seen| {
					state.timeline.iter().filter(|m| m.id > seen).count()
				})
		};
		self.present_control = None;
		let mut go_present = false;
		if (!self.following && distance_from_bottom > PRESENT_CONTROL_SCREENS * area.height())
			|| (self.target_browsing && !(at_bottom && unread))
			|| detached_page
			|| new_below > 0
		{
			// A control on the right edge, not a bar across the conversation: it says the
			// same thing with far less furniture and never covers a message being read.
			let label = (new_below > 0).then(|| {
				crate::i18n::translate_count(
					"timeline-present-control-new-messages",
					new_below,
					&[],
				)
			});
			let (rect, present) = present_control(ui, area, unread, label.as_deref());
			self.present_control = Some(rect);
			go_present |= present;
		}
		// Escape takes the same way back, but does nothing when the reader is already there.
		go_present |= escaped
			&& (browsing_history
				|| distance_from_bottom > 0.5
				|| !self.following
				|| !self.at_current_latest);
		if go_present {
			self.left_live_edge = false;
			if browsing_history {
				self.latest = true;
			}
			if distance_from_bottom > 0.5 && !browsing_history && !self.instant_scrolling {
				// Glide back so the reader keeps their place in the conversation.
				self.target_browsing = false;
				self.present_scroll = Some((output.state.clamped_offset().y, 0.0));
			} else {
				self.follow_latest(state);
			}
			ui.ctx().request_repaint();
		}
		if let Some((message_id, attachment_id)) = self.pending_viewer
			&& state.timeline.get(message_id).is_some()
		{
			self.pending_viewer = None;
			self.embed_viewing = None;
			self.viewing = Some((message_id, attachment_id));
		}
		self.show_fullscreen_video(ui.ctx(), state);
		if let Some((message, media)) = self.download.embed_view_request.take()
			&& let Some(source) = display_message(state, message)
		{
			self.viewing = None;
			self.component_viewing = None;
			self.embed_viewing = Some((
				message,
				Revealed::fingerprint(source),
				model::Attachment {
					id: Id(0),
					filename: "Embed image.png".into(),
					description: None,
					content_type: Some("image/png".into()),
					size: 0,
					media,
					spoiler: false,
					duration_ms: None,
					waveform: Vec::new(),
				},
			));
		}
		if let Some((message, fingerprint, image)) = &self.embed_viewing {
			let allowed = !state.timeline.is_deleted(*message)
				&& display_message(state, *message).is_some_and(|source| {
					!source.embeds_suppressed
						&& !(self.hidden_blocked
							&& state.user_blocked(source.author.id) == Some(true))
						&& Revealed::fingerprint(source) == *fingerprint
						&& (!crate::embeds::has_embed_spoilers(source)
							|| self
								.revealed
								.get(message)
								.is_some_and(|reveal| reveal.media && reveal.matches(source)))
				});
			if !allowed
				|| crate::attachments::viewer(
					ui,
					std::slice::from_ref(image),
					image.id,
					crate::attachments::Floor::Fit,
					avatars,
					&mut self.download,
					&mut self.opening,
					state.demo,
				)
				.is_none()
			{
				self.embed_viewing = None;
			}
		}
		if let Some((message_id, attachment_id)) = self.viewing {
			let attachment_revealed = |m: &Message, target_id: Id| {
				self.revealed.get(&m.id).is_some_and(|reveal| {
					reveal.attachment_revealed(target_id) && reveal.matches(m)
				})
			};
			let message = state
				.timeline
				.get(message_id)
				.or_else(|| {
					state
						.interactions
						.ephemeral
						.iter()
						.find(|message| message.id == message_id)
				})
				// A viewer closes with its row when the tweak hides a blocked author.
				.filter(|m| !(self.hidden_blocked && state.user_blocked(m.author.id) == Some(true)))
				.filter(|m| {
					if let Some(identity) = self.component_viewing {
						identity
							== (
								m.id,
								egui::Id::unique((&m.components, &m.attachments)).value(),
							)
					} else {
						m.attachments.iter().any(|a| {
							a.id == attachment_id
								&& (!crate::embeds::attachment_spoiler(a)
									|| attachment_revealed(m, a.id))
						})
					}
				});
			self.viewing = message.and_then(|m| {
				// Paging an unrevealed message never steps onto a spoilered attachment.
				let gallery: Vec<model::Attachment> = m
					.attachments
					.iter()
					.filter(|a| {
						!crate::embeds::attachment_spoiler(a) || attachment_revealed(m, a.id)
					})
					.cloned()
					.collect();
				crate::attachments::viewer(
					ui,
					if self.component_viewing.is_some() {
						m.attachments
							.iter()
							.find(|a| a.id == attachment_id)
							.map(std::slice::from_ref)
							.unwrap_or(&[])
					} else {
						&gallery
					},
					attachment_id,
					crate::attachments::Floor::Fit,
					avatars,
					&mut self.download,
					&mut self.opening,
					state.demo,
				)
				.map(|id| (message_id, id))
			});
			if self.viewing.is_none()
				&& !self.video.active.as_ref().is_some_and(|(_, id, _)| {
					Some(*id) == self.component_viewing.map(|(message, _)| message)
				}) {
				self.component_viewing = None;
			}
		}
	}
}
/// Offline exercise of unread navigation, reply history and returning to the live edge.
#[cfg(feature = "demo")]
pub fn debug_unread_navigation_check(state: &mut State) {
	use client_core::{Command, Envelope, Event, read_state};
	let channel = state.selected.unwrap();
	let template = state.timeline.iter().next().unwrap().clone();
	let message = |id| Message {
		poll: None,
		id: Id(id),
		content: format!("Synthetic message {id}"),
		reply_to: None,
		..template.clone()
	};
	let apply = |state: &mut State, event| {
		state.apply(Envelope {
			generation: state.generation,
			event,
		});
	};
	let page = |state: &mut State, start, end| {
		apply(
			state,
			Event::History {
				channel,
				request: state.request,
				older: state.history_before.is_some(),
				messages: (start..=end).map(&message).collect(),
			},
		);
	};
	let ctx = egui::Context::default();
	let mut view = TimelineView {
		instant_scrolling: true,
		..Default::default()
	};
	let frame = |view: &mut TimelineView, state: &mut State| {
		for _ in 0..5 {
			ctx.run_ui(
				egui::RawInput {
					focused: true,
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 600.0),
					)),
					..Default::default()
				},
				|ui| {
					view.show_with_scroll(
						ui,
						state,
						&mut None,
						&mut None,
						(
							&mut crate::avatars::Avatars::default(),
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
						&mut crate::scroll::Session::default(),
					);
				},
			)
			.drop_without_applying_deltas();
		}
	};
	state.history(None);
	page(state, 451, 500);
	state
		.apply_read_state(read_state::Event::Ack {
			channel,
			message: Some(Id(499)),
			manual: true,
			mention_count: Some(0),
			version: None,
		})
		.unwrap();
	frame(&mut view, state);
	let count = state.timeline.row_count();
	assert!(
		state.open_unread().is_none(),
		"Loaded unread must scroll locally"
	);
	assert_eq!(state.search_target, Some(Id(500)));
	assert_eq!(state.timeline.row_count(), count);
	view.browse_away();
	frame(&mut view, state);
	assert_eq!(view.highlighted.map(|(id, _)| id), Some(Id(500)));
	view.follow_latest(state);
	frame(&mut view, state);
	assert_eq!(view.mark_read.take(), Some(Id(500)));
	let Command::MarkRead { request, .. } = state.prepare_mark_read(Id(500)).unwrap() else {
		panic!("Expected read acknowledgement");
	};
	state
		.apply_read_state(read_state::Event::Result {
			channel,
			message: Id(500),
			request,
			result: Ok(()),
		})
		.unwrap();

	// Opening an unloaded reply preserves the read marker and only offers history navigation.
	state.reply = Some(client_core::Reply::to(Id(100)));
	assert!(state.open_reply_target(Id(100)).is_some());
	page(state, 51, 100);
	frame(&mut view, state);
	assert_eq!(state.missed(channel), Some(false));
	assert!(!state.show_missed_banner());
	assert!(state.can_load_newer() && view.present_control.is_some());
	assert!(view.mark_read.is_none());
	let Command::History { after, .. } = state.newer_history().unwrap() else {
		panic!("History");
	};
	assert_eq!(after, Some(Id(100)));
	page(state, 101, 150);
	apply(
		state,
		Event::Delete {
			channel,
			id: Id(150),
		},
	);
	let Command::History { after, .. } = state.newer_history().unwrap() else {
		panic!("History");
	};
	assert_eq!(
		after,
		Some(Id(150)),
		"Deleted trailing rows must not rewind pagination"
	);

	// Older pagination must not disable acknowledgement at the retained live edge.
	state.history(None);
	page(state, 451, 500);
	view.follow_latest(state);
	frame(&mut view, state);
	assert!(state.older_history().is_some());
	page(state, 401, 450);
	apply(state, Event::Message(message(501)));
	frame(&mut view, state);
	assert_eq!(view.mark_read.take(), Some(Id(501)));
	assert_eq!(state.live_edge_latest(), Some(Id(501)));
	apply(state, Event::Message(message(502)));

	// Once the bounded window evicts its newest end, live arrivals cannot bridge the gap.
	for end in (50..=400).rev().step_by(50) {
		assert!(state.older_history().is_some());
		page(state, end - 49, end);
	}
	assert!(state.history_targeted);
	assert!(state.live_edge_latest().is_none());
	apply(
		state,
		Event::Delete {
			channel,
			id: Id(100),
		},
	);
	apply(state, Event::Message(message(503)));
	assert!(state.timeline.get(Id(503)).is_none());
	view.follow_latest(state);
	assert!(
		view.latest,
		"Sending from detached history must request the present page"
	);
	assert_eq!(state.missed(channel), Some(true));
	assert_eq!(
		centered_offset(&[(Id(1), 2000.0)], Id(1), 600.0, 2000.0),
		0.0
	);
}

#[cfg(test)]
#[path = "pending_tests.rs"]
mod pending_tests;
#[cfg(test)]
mod tests {
	use super::*;

	/// Text actually painted this frame, in painting order.
	fn painted_labels(shape: &egui::Shape, out: &mut Vec<String>) {
		match shape {
			egui::Shape::Text(t) => out.push(t.galley.job.text.clone()),
			egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| painted_labels(s, out)),
			_ => {}
		}
	}

	#[test]
	fn relationship_filter_borrows_rows_without_changing_retained_messages() {
		let mut state = loading_unread_channel(false);
		state.demo = false;
		let blocked = text_message(1);
		let mut ignored = text_message(2);
		ignored.author.id = Id(3);
		let mut unknown = text_message(3);
		unknown.author.id = Id(4);
		assert_eq!(state.user_blocked(Id(4)), None);
		for message in [blocked.clone(), ignored.clone(), unknown] {
			state.timeline.insert(message, false, false).unwrap();
		}
		let ids = |state: &State, ignored_too| {
			display_rows(state, true, ignored_too)
				.map(|message| message.id)
				.collect::<Vec<_>>()
		};
		assert_eq!(ids(&state, true), vec![Id(1), Id(2), Id(3)]);
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::UserAction(client_core::user_actions::Event::Relationships(
				Some(vec![(Id(2), true)]),
			)),
		});
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::UserAction(client_core::user_actions::Event::Restrictions(
				Some(vec![(ignored.author, "Ignored".into(), true)]),
			)),
		});
		assert_eq!(ids(&state, false), vec![Id(2), Id(3)]);
		assert_eq!(ids(&state, true), vec![Id(3)]);
		assert_eq!(state.timeline.display_iter().count(), 3);
		assert_eq!(state.user_blocked(Id(4)), Some(false));
	}

	#[test]
	fn folded_runs_join_consecutive_known_authors_and_open_by_any_member() {
		let mut state = loading_unread_channel(false);
		state.demo = false;
		let authored = |id, author| {
			let mut message = text_message(id);
			message.author.id = Id(author);
			message
		};
		// Two blocked authors in a row, an ordinary author, an ignored author, then blocked again.
		let messages = [
			authored(1, 10),
			authored(2, 11),
			authored(3, 12),
			authored(4, 13),
			authored(5, 10),
			authored(6, 10),
		];
		for message in messages.clone() {
			state.timeline.insert(message, false, false).unwrap();
		}
		let layout = |state: &State, filter, expanded: &[Id]| {
			inspect_layout(state, None, filter, None, expanded)
				.into_iter()
				.map(|row| {
					(
						row.message.id,
						row.fold.map(|fold| (fold.kind, fold.count, fold.expanded)),
					)
				})
				.collect::<Vec<_>>()
		};
		// Unknown relationship state never folds a message.
		assert!(
			layout(&state, (false, false), &[])
				.iter()
				.all(|(_, fold)| fold.is_none())
		);
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::UserAction(client_core::user_actions::Event::Relationships(
				Some(vec![(Id(10), true), (Id(11), true)]),
			)),
		});
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::UserAction(client_core::user_actions::Event::Restrictions(
				Some(vec![(messages[3].author.clone(), "Ignored".into(), true)]),
			)),
		});
		use FoldKind::{Blocked, Ignored};
		assert_eq!(
			layout(&state, (false, false), &[]),
			vec![
				(Id(1), Some((Blocked, 2, false))),
				(Id(3), None),
				(Id(4), Some((Ignored, 1, false))),
				(Id(5), Some((Blocked, 2, false))),
			]
		);
		// A later member opens its whole run, so a run that grows stays open.
		assert_eq!(
			layout(&state, (false, false), &[Id(6)])[3..],
			[(Id(5), Some((Blocked, 2, true))), (Id(6), None)]
		);
		// The hide filter removes blocked rows instead of folding them.
		assert_eq!(
			layout(&state, (true, false), &[]),
			vec![(Id(3), None), (Id(4), Some((Ignored, 1, false)))]
		);
	}

	#[test]
	fn short_history_loads_older_only_after_explicit_upward_input() {
		let mut state = loading_unread_channel(false);
		state.freshness = model::Freshness::Fresh;
		state.history_pending = false;
		let current_id = ((1_788_998_580_000u64 - 1_420_070_400_000) << 22) | 1;
		let mut current = text_message(current_id);
		current.content = "Existing synthetic message".into();
		state.channels[0].last_message = Some(Id(current_id));
		let older_id = current_id - (86_400_000u64 << 22);
		state
			.apply_read_state(client_core::read_state::Event::Snapshot {
				entries: Some(vec![(Id(20), Some(Id(older_id)), 0)]),
				version: Some(2),
				partial: false,
			})
			.unwrap();
		state.timeline.insert(current, false, false).unwrap();
		assert!(state.can_load_older());
		let ctx = egui::Context::default();
		let mut view = TimelineView::default();
		for _ in 0..5 {
			banner_frame(&ctx, &mut view, &mut state, vec![], false);
			assert!(
				!view.load_older,
				"idle short history must not drain older pages"
			);
		}
		let initial = banner_frame(&ctx, &mut view, &mut state, vec![], false);
		let initial_y = initial
			.iter()
			.find(|(text, _)| text == "Existing synthetic message")
			.unwrap()
			.1
			.top();
		let wheel = |delta| {
			vec![
				egui::Event::PointerMoved(egui::pos2(400.0, 300.0)),
				egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Point,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Unknown,
					delta: egui::vec2(0.0, delta),
					modifiers: egui::Modifiers::NONE,
				},
			]
		};
		banner_frame(&ctx, &mut view, &mut state, wheel(-60.0), false);
		assert!(!view.load_older);
		banner_frame(&ctx, &mut view, &mut state, wheel(120.0), false);
		assert!(
			view.load_older,
			"upward scroll must reach history even when rows fit in one view"
		);
		assert!(!view.following);
		assert!(state.older_history().is_some());
		for _ in 0..3 {
			banner_frame(&ctx, &mut view, &mut state, vec![], false);
			assert!(
				!view.following && view.target_browsing,
				"waiting for a page preserves browsing intent"
			);
		}
		banner_frame(&ctx, &mut view, &mut state, wheel(120.0), false);
		assert!(
			!view.load_older,
			"pending history must suppress duplicate requests"
		);
		// End the gesture before the response so buffered wheel motion is not
		// mistaken for history restoration. The unread boundary also stays on
		// the existing message, rather than changing its row's chrome.
		banner_frame(
			&ctx,
			&mut view,
			&mut state,
			vec![egui::Event::MouseWheel {
				unit: egui::MouseWheelUnit::Point,
				phase: egui::TouchPhase::End,
				source: egui::MouseWheelSource::Unknown,
				delta: egui::Vec2::ZERO,
				modifiers: egui::Modifiers::NONE,
			}],
			false,
		);
		assert!(!view.following && view.target_browsing);
		let mut older = text_message(older_id);
		older.content = "Synthetic older text\n\n".repeat(40);
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::History {
				channel: Id(20),
				request: state.request,
				older: true,
				messages: vec![older],
			},
		});
		assert!(!state.history_pending);
		for _ in 0..4 {
			banner_frame(&ctx, &mut view, &mut state, vec![], false);
			assert!(
				!view.following && view.target_browsing,
				"an arriving older page must not jump to the live edge"
			);
		}
		let restored = banner_frame(&ctx, &mut view, &mut state, vec![], false);
		let restored_y = restored
			.iter()
			.find(|(text, _)| text == "Existing synthetic message")
			.unwrap()
			.1
			.top();
		assert!(
			(initial_y - restored_y).abs() <= 2.0,
			"older history preserves the message position: {initial_y} -> {restored_y}"
		);
		view.follow_latest(&state);
		assert!(
			view.following && !view.target_browsing,
			"explicit latest navigation still resumes following"
		);
	}

	#[test]
	fn older_page_placeholder_keeps_the_reading_position() {
		let mut state = loading_unread_channel(false);
		state.freshness = model::Freshness::Fresh;
		state.history_pending = false;
		// Older rows land on an earlier day, so the first loaded row keeps its date divider
		// and its height: any movement below comes from the placeholder alone. The history is
		// long enough, and the older page short enough, that each restored offset stays within
		// the previous frame's scroll range; egui springs back from a forced overscroll.
		let day = 1_788_998_580_000u64 - 1_420_070_400_000;
		let id = |day: u64, index: u64| ((day + index * 1_000) << 22) | 1;
		let row = |id: u64, index: u64| {
			let mut message = text_message(id);
			message.content = format!("Synthetic row {index}");
			message
		};
		for index in 0..60 {
			state
				.timeline
				.insert(row(id(day, index), index), false, false)
				.unwrap();
		}
		let latest = Id(id(day, 59));
		state.channels[0].last_message = Some(latest);
		state
			.apply_read_state(client_core::read_state::Event::Snapshot {
				entries: Some(vec![(Id(20), Some(latest), 0)]),
				version: Some(2),
				partial: false,
			})
			.unwrap();
		let ctx = egui::Context::default();
		let mut view = TimelineView {
			instant_scrolling: true,
			..Default::default()
		};
		let frame = |view: &mut TimelineView, state: &mut State, events| {
			banner_frame(&ctx, view, state, events, false)
		};
		for _ in 0..3 {
			frame(&mut view, &mut state, vec![]);
		}
		let wheel = |phase| {
			vec![
				egui::Event::PointerMoved(egui::pos2(400.0, 300.0)),
				egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Point,
					phase,
					source: egui::MouseWheelSource::Unknown,
					delta: egui::vec2(0.0, 120.0),
					modifiers: egui::Modifiers::NONE,
				},
			]
		};
		for _ in 0..40 {
			frame(&mut view, &mut state, wheel(egui::TouchPhase::Move));
			if view.load_older {
				break;
			}
		}
		assert!(view.load_older, "reading upward reaches older history");
		frame(&mut view, &mut state, wheel(egui::TouchPhase::End));
		// Let smoothed wheel motion drain at the top, so it cannot scroll into new rows later.
		for _ in 0..60 {
			frame(&mut view, &mut state, vec![]);
		}
		let reading = |labels: Vec<(String, egui::Rect)>| {
			labels
				.into_iter()
				.find(|(text, _)| text == "Synthetic row 3")
				.map(|(_, rect)| rect.top())
				.expect("the reading row stays painted")
		};
		let before = reading(frame(&mut view, &mut state, vec![]));
		assert!(state.older_history().is_some());
		for _ in 0..8 {
			frame(&mut view, &mut state, vec![]);
		}
		assert_eq!(
			view.rows.first().map(|(id, _)| *id),
			Some(OLDER),
			"a pending older page leads with its placeholder"
		);
		let pending = reading(frame(&mut view, &mut state, vec![]));
		assert!(
			(before - pending).abs() <= 1.0,
			"the placeholder opens above the reader: {before} -> {pending}"
		);
		let older_day = day - 2 * 86_400_000;
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::History {
				channel: Id(20),
				request: state.request,
				older: true,
				messages: (0..10)
					.rev()
					.map(|index| row(id(older_day, index), 100 + index))
					.collect(),
			},
		});
		for _ in 0..8 {
			frame(&mut view, &mut state, vec![]);
		}
		assert_ne!(view.rows.first().map(|(id, _)| *id), Some(OLDER));

		let loaded = reading(frame(&mut view, &mut state, vec![]));
		assert!(
			(before - loaded).abs() <= 1.0,
			"the older page replaces the placeholder in place: {before} -> {loaded}"
		);
	}

	// Synthetic regressions: no transport or acknowledgement worker is running.
	fn banner_frame(
		ctx: &egui::Context,
		view: &mut TimelineView,
		state: &mut State,
		events: Vec<egui::Event>,
		shift_widget_order: bool,
	) -> Vec<(String, egui::Rect)> {
		banner_frame_bounds(ctx, view, state, events, shift_widget_order, false)
	}

	fn banner_frame_bounds(
		ctx: &egui::Context,
		view: &mut TimelineView,
		state: &mut State,
		events: Vec<egui::Event>,
		shift_widget_order: bool,
		actual_glyphs: bool,
	) -> Vec<(String, egui::Rect)> {
		banner_frame_bounds_width(
			ctx,
			view,
			state,
			events,
			shift_widget_order,
			actual_glyphs,
			900.0,
		)
	}

	fn banner_frame_bounds_width(
		ctx: &egui::Context,
		view: &mut TimelineView,
		state: &mut State,
		events: Vec<egui::Event>,
		shift_widget_order: bool,
		actual_glyphs: bool,
		width: f32,
	) -> Vec<(String, egui::Rect)> {
		fn collect(
			shape: &egui::Shape,
			labels: &mut Vec<(String, egui::Rect)>,
			actual_glyphs: bool,
		) {
			match shape {
				egui::Shape::Text(text) => {
					let mut rect = text.galley.rect.translate(text.pos.to_vec2());
					if actual_glyphs {
						// Wrapped labels include the occupied author space in their galley
						// rectangle; inspect actual first-row glyphs for painted text positions.
						if let Some(row) = text.galley.rows.first()
							&& let Some(glyph) = row.glyphs.first()
						{
							rect.min.x = text.pos.x + row.pos.x + glyph.pos.x;
						}
					}
					labels.push((text.galley.job.text.clone(), rect));
				}
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						collect(shape, labels, actual_glyphs);
					}
				}
				_ => {}
			}
		}
		let output = ctx.run_ui(
			egui::RawInput {
				focused: true,
				events,
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(width, 600.0),
				)),
				..Default::default()
			},
			|ui| {
				// A conditional sibling changes auto IDs without moving the bar.
				if shift_widget_order {
					ui.skip_ahead_auto_ids(1);
				}
				view.show(
					ui,
					state,
					&mut None,
					&mut None,
					(
						&mut crate::avatars::Avatars::default(),
						&mut crate::profiles::ProfileSession::default(),
					),
					None,
				);
			},
		);
		assert!(
			output
				.platform_output
				.commands
				.iter()
				.all(|command| matches!(command, egui::OutputCommand::TextSelectionSettled(_))),
			"{:?}",
			output.platform_output.commands
		);
		let mut labels = vec![];
		for shape in &output.shapes {
			collect(&shape.shape, &mut labels, actual_glyphs);
		}
		output.drop_without_applying_deltas();
		labels
	}

	fn loading_unread_channel(cached_reply: bool) -> State {
		let mut state = State {
			auth: client_core::auth::AuthState::Authenticated,
			gateway_connected: true,
			freshness: model::Freshness::Loading,
			history_pending: true,
			history_targeted: false,
			history_before: None,
			history_after: None,
			older_exhausted: false,
			selected: Some(Id(20)),
			channels: vec![model::Channel {
				user_limit: None,
				bitrate: None,
				slowmode: 0,
				id: Id(20),
				guild: None,
				parent_id: None,
				position: 0,
				name: "Synthetic unread conversation".into(),
				kind: 1,
				recipients: vec![],
				member_list_id: None,
				tags: None,
				message_count: None,
				icon: None,
				last_message: Some(Id(20)),
				owner: None,
			}],
			..Default::default()
		};
		state
			.apply_read_state(client_core::read_state::Event::Snapshot {
				entries: Some(vec![(Id(20), Some(Id(10)), 0)]),
				version: Some(1),
				partial: false,
			})
			.unwrap();
		if cached_reply {
			let mut message = text_message(20);
			message.reply_to = Some(Id(9));
			message.reactions = Some(vec![model::Reaction {
				emoji: model::ReactionEmoji {
					id: None,
					name: Some("wave".into()),
				},
				count: 1,
				me: false,
				me_burst: false,
			}]);
			state.timeline.insert(message, false, false).unwrap();
		}
		state
	}

	#[test]
	fn embed_lightbox_reuses_viewer_and_closes_when_source_is_hidden_or_changed() {
		for reason in [0, 1, 2] {
			let mut state = loading_unread_channel(false);
			state.freshness = model::Freshness::Fresh;
			state.history_pending = false;
			let mut message = text_message(20);
			let media = model::EmbedMedia {
				url: Some("https://cdn.discordapp.com/attachments/1/2/synthetic.png".into()),
				width: 100,
				height: 100,
				..Default::default()
			};
			message.embeds.push(model::Embed {
				kind: "image".into(),
				image: Some(media.clone()),
				description: (reason == 2).then(|| "||Synthetic spoiler||".into()),
				..Default::default()
			});
			message.attachments.push(model::Attachment {
				id: Id(10),
				filename: "Synthetic image.png".into(),
				description: None,
				content_type: Some("image/png".into()),
				size: 64,
				media: media.clone(),
				spoiler: false,
				duration_ms: None,
				waveform: vec![],
			});
			state
				.timeline
				.insert(message.clone(), false, false)
				.unwrap();
			let ctx = egui::Context::default();
			let mut view = TimelineView::default();
			for _ in 0..4 {
				banner_frame(&ctx, &mut view, &mut state, vec![], false);
			}
			if reason == 2 {
				view.download.view_embed(message.id, &media);
				banner_frame(&ctx, &mut view, &mut state, vec![], false);
				assert!(view.embed_viewing.is_none(), "unrevealed media never opens");
				view.revealed
					.insert(message.id, Revealed::new(&message, 0, true));
			}
			view.download.view_embed(message.id, &media);
			banner_frame(&ctx, &mut view, &mut state, vec![], false);
			assert!(view.embed_viewing.is_some());
			assert!(view.opening.is_none() && view.download.request.is_none());
			view.pending_viewer = Some((message.id, Id(10)));
			banner_frame(&ctx, &mut view, &mut state, vec![], false);
			assert!(
				view.embed_viewing.is_none() && view.viewing == Some((message.id, Id(10))),
				"an ordinary attachment replaces the embed viewer"
			);
			view.download.view_embed(message.id, &media);
			banner_frame(&ctx, &mut view, &mut state, vec![], false);
			assert!(
				view.embed_viewing.is_some() && view.viewing.is_none(),
				"an embed replaces the ordinary attachment viewer"
			);
			if reason == 1 {
				message.embeds_suppressed = true;
			} else {
				message.content.push_str(" edited");
			}
			state.timeline.insert(message.clone(), true, false).unwrap();
			banner_frame(&ctx, &mut view, &mut state, vec![], false);
			assert!(view.embed_viewing.is_none());
			if reason == 2 {
				view.download.view_embed(message.id, &media);
				banner_frame(&ctx, &mut view, &mut state, vec![], false);
				assert!(
					view.embed_viewing.is_none(),
					"editing invalidates previous spoiler permission"
				);
			} else if reason == 0 {
				view.download.view_embed(message.id, &media);
				banner_frame(&ctx, &mut view, &mut state, vec![], false);
				assert!(view.embed_viewing.is_some());
				let mut channel = state.channels[0].clone();
				channel.id = Id(21);
				state.channels.push(channel);
				state.selected = Some(Id(21));
				banner_frame(&ctx, &mut view, &mut state, vec![], false);
				assert!(
					view.embed_viewing.is_none(),
					"channel navigation resets the embed viewer"
				);
			}
		}
	}

	#[test]
	fn sticker_link_requests_native_animation_once_even_with_a_duplicate_preview() {
		let mut state = loading_unread_channel(false);
		state.freshness = model::Freshness::Fresh;
		state.history_pending = false;
		let mut message = text_message(501);
		let url = "https://media.discordapp.net/stickers/123.gif?size=160&lossless=true";
		message.content = format!("[Wave]({url})");
		message.embeds = vec![model::Embed {
			kind: "gifv".into(),
			url: Some(url.into()),
			thumbnail: Some(model::EmbedMedia {
				url: Some(url.into()),
				proxy_url: Some(url.into()),
				width: 160,
				height: 160,
				..Default::default()
			}),
			..Default::default()
		}];
		state.channels[0].last_message = Some(message.id);
		state.timeline.insert(message, false, false).unwrap();
		let mut emoji = text_message(502);
		emoji.content = "https://cdn.discordapp.com/emojis/456.gif?size=48".into();
		state.channels[0].last_message = Some(emoji.id);
		state.timeline.insert(emoji, false, false).unwrap();
		let ctx = egui::Context::default();
		ctx.set_pixels_per_point(2.0);
		let mut view = TimelineView::default();
		let mut images = crate::avatars::Avatars::default();
		images.set_animation(true);
		ctx.run_ui(Default::default(), |ui| {
			view.show(
				ui,
				&mut state,
				&mut None,
				&mut None,
				(&mut images, &mut crate::profiles::ProfileSession::default()),
				None,
			);
		})
		.drop_without_applying_deltas();
		let requests = images.take_requests();
		assert!(
			requests.iter().any(|key| key == "anim:sticker-123-4"),
			"{requests:?}"
		);
		assert!(
			!requests.iter().any(|key| key.contains("stickers/123")),
			"{requests:?}"
		);
		assert!(
			requests
				.iter()
				.filter_map(|key| crate::Rendition::parse(key))
				.any(|r| {
					r.source.as_str() == "https://cdn.discordapp.com/emojis/456.gif"
						&& r.motion == crate::Motion::Animated
						&& r.size.longest() as f32 >= crate::attachments::EMOJI_DISPLAY_EDGE * 2.0
				}),
			"{requests:?}"
		);
	}

	#[test]
	fn attachments_render_above_embeds_and_link_previews() {
		let mut state = loading_unread_channel(false);
		state.freshness = model::Freshness::Fresh;
		state.history_pending = false;
		let id = ((1_788_998_580_000u64 - 1_420_070_400_000) << 22) | 1;
		let mut message = text_message(id);
		message.content = "Message with attachment and embed".into();
		message.attachments.push(model::Attachment {
			id: Id(10),
			filename: "synthetic-upload.txt".into(),
			description: None,
			content_type: Some("text/plain".into()),
			size: 128,
			media: model::EmbedMedia::default(),
			spoiler: false,
			duration_ms: None,
			waveform: vec![],
		});
		message.embeds.push(model::Embed {
			kind: "rich".into(),
			title: Some("Synthetic link preview card".into()),
			description: Some("Card description text".into()),
			..Default::default()
		});
		state.channels[0].last_message = Some(Id(id));
		state.timeline.insert(message, false, false).unwrap();
		let ctx = egui::Context::default();
		let mut view = TimelineView::default();
		let labels = banner_frame(&ctx, &mut view, &mut state, vec![], false);
		let attachment_rect = labels
			.iter()
			.find(|(text, _)| text == "synthetic-upload.txt")
			.expect("attachment filename rendered")
			.1;
		let embed_rect = labels
			.iter()
			.find(|(text, _)| text == "Synthetic link preview card")
			.expect("embed title rendered")
			.1;
		assert!(
			attachment_rect.max.y <= embed_rect.min.y,
			"attachment (bottom: {}) must render above embed card (top: {})",
			attachment_rect.max.y,
			embed_rect.min.y
		);
	}

	/// A compact row's embeds and uploads start under the time column, so a long author name
	/// does not push them right of a short one's.
	#[test]
	fn compact_media_starts_at_the_same_x_whatever_the_author_name() {
		let mut state = loading_unread_channel(false);
		state.freshness = model::Freshness::Fresh;
		state.history_pending = false;
		for (index, name) in ["Al", "Marguerite"].into_iter().enumerate() {
			// Minutes apart, so no two rows share a day divider or a clock.
			let at = 1_788_998_580_000u64 + index as u64 * 180_000;
			let id = ((at - 1_420_070_400_000) << 22) | 1;
			let mut message = text_message(id);
			message.author.id = Id(2 + index as u64);
			message.author.name = name.into();
			message.content = format!("Body {index}");
			message.attachments.push(model::Attachment {
				id: Id(10 + index as u64),
				filename: format!("upload-{index}.txt"),
				description: None,
				content_type: Some("text/plain".into()),
				size: 128,
				media: model::EmbedMedia::default(),
				spoiler: false,
				duration_ms: None,
				waveform: vec![],
			});
			message.embeds.push(model::Embed {
				kind: "rich".into(),
				title: Some(format!("Embed title {index}")),
				description: Some("Card description text".into()),
				..Default::default()
			});
			state.channels[0].last_message = Some(Id(id));
			state.timeline.insert(message, false, false).unwrap();
		}
		let ctx = egui::Context::default();
		let mut view = TimelineView {
			compact_messages: true,
			..Default::default()
		};
		// The first frame applies the compact layout.
		banner_frame_bounds(&ctx, &mut view, &mut state, vec![], false, true);
		let labels = banner_frame_bounds(&ctx, &mut view, &mut state, vec![], false, true);
		let left = |text: &str| {
			labels
				.iter()
				.find(|(label, _)| label.contains(text))
				.unwrap_or_else(|| panic!("{text:?} rendered"))
				.1
				.left()
		};
		for (short, long) in [
			("Embed title 0", "Embed title 1"),
			("upload-0.txt", "upload-1.txt"),
		] {
			assert!(
				(left(short) - left(long)).abs() < 0.5,
				"{short:?} at {} and {long:?} at {} must share a left edge",
				left(short),
				left(long)
			);
		}
		assert!(
			left("Embed title 1") < left("Body 1"),
			"media must start before the body text that follows the long name"
		);
	}

	/// Compact media sits below the header and wrapped text. Wrapped text keeps its own
	/// column for the second line, and a text-only row does not reserve an empty media line.
	#[test]
	fn compact_media_sits_below_header_and_wrapped_text() {
		let mut state = loading_unread_channel(false);
		state.freshness = model::Freshness::Fresh;
		state.history_pending = false;
		let wrapped = "This synthetic compact message body is long enough to wrap onto a second line so the second line can be checked below the username and above media.";
		let single = "Plain compact line";
		let two_lines = "Another synthetic compact body long enough to wrap onto a second line without media so its height reflects only wrapped text.";
		for (index, content) in [wrapped, single, two_lines].into_iter().enumerate() {
			let at = 1_788_998_580_000u64 + index as u64 * 180_000;
			let id = ((at - 1_420_070_400_000) << 22) | 1;
			let mut message = text_message(id);
			message.author.id = Id(2 + index as u64);
			message.author.name = if index == 0 { "Sam" } else { "Alex" }.into();
			message.content = content.into();
			if index == 0 {
				message.attachments.push(model::Attachment {
					id: Id(10),
					filename: "compact-upload.txt".into(),
					description: None,
					content_type: Some("text/plain".into()),
					size: 128,
					media: model::EmbedMedia::default(),
					spoiler: false,
					duration_ms: None,
					waveform: vec![],
				});
				message.embeds.push(model::Embed {
					kind: "rich".into(),
					title: Some("Compact embed title".into()),
					description: Some("Card description text".into()),
					..Default::default()
				});
			}
			state.channels[0].last_message = Some(Id(id));
			state.timeline.insert(message, false, false).unwrap();
		}
		let ids: Vec<Id> = state.timeline.iter().map(|message| message.id).collect();
		let ctx = egui::Context::default();
		let mut view = TimelineView {
			compact_messages: true,
			..Default::default()
		};
		let mut render = || {
			let mut shapes = vec![];
			let output = ctx.run_ui(
				egui::RawInput {
					focused: true,
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(600.0, 600.0),
					)),
					..Default::default()
				},
				|ui| {
					view.show(
						ui,
						&mut state,
						&mut None,
						&mut None,
						(
							&mut crate::avatars::Avatars::default(),
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					);
				},
			);
			fn collect(
				shape: &egui::Shape,
				shapes: &mut Vec<(String, egui::Rect, Vec<egui::Rect>)>,
			) {
				match shape {
					egui::Shape::Text(text) => {
						let rect = text.galley.rect.translate(text.pos.to_vec2());
						let rows = text
							.galley
							.rows
							.iter()
							.map(|row| {
								let left = text.pos.x
									+ row.pos.x
									+ row.glyphs.first().map_or(0.0, |glyph| glyph.pos.x);
								let top = text.pos.y + row.pos.y;
								egui::Rect::from_min_max(
									egui::pos2(left, top),
									egui::pos2(left + row.size.x, top + row.size.y),
								)
							})
							.collect();
						shapes.push((text.galley.job.text.clone(), rect, rows));
					}
					egui::Shape::Vec(inner) => {
						for shape in inner {
							collect(shape, shapes);
						}
					}
					_ => {}
				}
			}
			for shape in &output.shapes {
				collect(&shape.shape, &mut shapes);
			}
			output.drop_without_applying_deltas();
			shapes
		};
		// The first frame applies the compact layout; the next settles measured row heights.
		render();
		let shapes = render();
		let find = |needle: &str| {
			shapes
				.iter()
				.find(|(text, ..)| text.contains(needle))
				.unwrap_or_else(|| panic!("{needle:?} rendered"))
		};
		let author = find("Sam");
		let body = find(wrapped);
		let attachment = find("compact-upload.txt");
		let embed = find("Compact embed title");
		assert!(
			body.2.len() >= 2,
			"body must wrap to at least two lines: {:?}",
			body.1
		);
		let (first, second) = (&body.2[0], &body.2[1]);
		assert!(
			(second.left() - first.left()).abs() < 0.5,
			"second line of text must keep the body column: {first:?} vs {second:?}"
		);
		assert!(
			second.left() > author.1.right(),
			"second line of text must stay right of the author column: {second:?} vs {:?}",
			author.1
		);
		assert!(
			second.top() >= author.1.bottom() - 1.0,
			"second line of text must sit below the author line: {second:?} vs {:?}",
			author.1
		);
		for (name, rect) in [("attachment", attachment.1), ("embed", embed.1)] {
			assert!(
				rect.top() > author.1.bottom(),
				"{name} must start below the author line: {rect:?} vs {:?}",
				author.1
			);
			assert!(
				rect.top() > body.1.bottom(),
				"{name} must start after wrapped text: {rect:?} vs {:?}",
				body.1
			);
		}
		let height = |index: usize| {
			view.rows
				.iter()
				.find(|(id, _)| *id == ids[index])
				.unwrap_or_else(|| panic!("row {index} measured"))
				.1
		};
		let line_height = second.bottom() - first.bottom();
		let (single_height, two_line_height) = (height(1), height(2));
		assert!(
			two_line_height - single_height > line_height * 0.5,
			"a text-only row must keep one-line height: single {single_height}, two lines {two_line_height}, line {line_height}"
		);
	}

	/// Channel switches keep cached video posters while stopping playback.
	#[test]
	fn channel_switch_keeps_video_posters_but_stops_playback() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut state = loading_unread_channel(false);
		state.freshness = model::Freshness::Fresh;
		state.history_pending = false;
		let mut view = TimelineView::default();
		banner_frame(&ctx, &mut view, &mut state, vec![], false);
		let attachment = model::Attachment {
			id: Id(10),
			filename: "clip.mp4".into(),
			description: None,
			content_type: Some("video/mp4".into()),
			size: 128,
			media: model::EmbedMedia {
				width: 720,
				height: 1280,
				..Default::default()
			},
			spoiler: false,
			duration_ms: None,
			waveform: vec![],
		};
		assert!(
			view.video
				.accept_poster(&ctx, Id(10), 2, 1, &[1, 1, 1, 255, 2, 2, 2, 255])
		);
		view.video.active = Some((Id(20), Id(20), attachment));
		view.video.state = crate::video::VideoState::Playing;
		let mut channel = state.channels[0].clone();
		channel.id = Id(21);
		state.channels.push(channel);
		state.selected = Some(Id(21));
		banner_frame(&ctx, &mut view, &mut state, vec![], false);
		assert!(
			view.video.posters.contains_key(&Id(10)),
			"posters survive channel switches"
		);
		assert!(view.video.poster_seen.contains(&Id(10)));
		assert!(
			view.video.active.is_none(),
			"switching channels stops playback"
		);
		assert_eq!(view.video.state, crate::video::VideoState::Idle);
		assert!(view.video.command.is_none());
	}

	#[test]
	fn unread_banner_is_visible_as_soon_as_an_unread_channel_is_joined() {
		let ctx = egui::Context::default();
		for cached_reply in [true, false] {
			let mut state = loading_unread_channel(cached_reply);
			let mut view = TimelineView::default();
			let labels = banner_frame(&ctx, &mut view, &mut state, vec![], false);
			assert!(
				labels.iter().any(|(text, _)| text == "Mark as read"),
				"cached reply {cached_reply} while history is still loading showed {labels:?}"
			);
			assert!(
				view.mark_read.is_none(),
				"the loading frame must not acknowledge the channel"
			);
		}
	}

	#[test]
	fn complete_short_channels_never_flash_banners_but_tall_unread_content_is_preserved() {
		for (count, tall, latest) in [
			(0, false, 20),
			(1, false, 20),
			(1, false, 21),
			(1, true, 20),
		] {
			let mut state = test_support::demo_state();
			state.timeline.clear();
			state.selected = Some(Id(20));
			state.auth = client_core::auth::AuthState::Authenticated;
			state.gateway_connected = true;
			state.freshness = model::Freshness::Fresh;
			state.history_pending = false;
			state.history_targeted = false;
			state.history_before = None;
			state.history_after = None;
			state.older_exhausted = true;
			state.channels = vec![model::Channel {
				user_limit: None,
				bitrate: None,
				slowmode: 0,
				id: Id(20),
				guild: None,
				parent_id: None,
				position: 0,
				name: "Synthetic complete channel".into(),
				kind: 1,
				recipients: vec![],
				member_list_id: None,
				tags: None,
				message_count: None,
				icon: None,
				// Empty/short history can retain stale service latest metadata.
				last_message: Some(Id(latest)),
				owner: None,
			}];
			state
				.apply_read_state(client_core::read_state::Event::Snapshot {
					entries: Some(vec![(Id(20), None, 0)]),
					version: None,
					partial: false,
				})
				.unwrap();
			if count == 1 {
				let mut message = text_message(20);
				if tall {
					message.content = "Synthetic tall unread row\n\n".repeat(250);
				}
				state.timeline.insert(message, false, false).unwrap();
			}
			let ctx = egui::Context::default();
			let mut view = TimelineView::default();
			for _ in 0..5 {
				let labels = banner_frame(&ctx, &mut view, &mut state, vec![], false);
				if tall {
					// Tall unread content opens at its latest message and is read there.
					assert!(view.following && !view.hold_read_ack);
					assert!(
						view.scroll_offset > 400.0,
						"unread join opened at offset {}",
						view.scroll_offset
					);
					continue;
				}
				if count == 0 {
					for forbidden in [
						"Mark as read",
						"Viewing older messages",
						"Jump to unread",
						"New messages below",
						"Jump to present",
					] {
						assert!(
							!labels.iter().any(|(text, _)| text == forbidden),
							"{count} messages unexpectedly showed {forbidden}"
						);
					}
					assert!(!view.hold_read_ack && view.following);
				} else {
					// Opening a short unread channel reads it; the banner does not stay up.
					assert!(
						!labels.iter().any(|(text, _)| text == "Mark as read"),
						"a short unread channel kept its banner after opening: {labels:?}"
					);
					assert!(view.following && !view.hold_read_ack);
				}
			}
			assert_eq!(view.mark_read, Some(Id(latest)));
			if tall {
				// Scrolling to the live edge of tall unread content acknowledges it and resolves
				// both banners, even when the service latest ID names a deleted message.
				state.channels[0].last_message = Some(Id(21));
				view.mark_read = None;
				view.anchor = Some((Id(20), f32::MAX));
				view.revision = u64::MAX;
				banner_frame(&ctx, &mut view, &mut state, vec![], false);
				let labels = banner_frame(
					&ctx,
					&mut view,
					&mut state,
					vec![
						egui::Event::PointerMoved(egui::pos2(450.0, 300.0)),
						egui::Event::MouseWheel {
							unit: egui::MouseWheelUnit::Point,
							delta: egui::vec2(0.0, -600.0),
							modifiers: egui::Modifiers::NONE,
							phase: egui::TouchPhase::Move,
							source: egui::MouseWheelSource::Unknown,
						},
					],
					false,
				);
				assert!(view.following && !view.target_browsing);
				assert_eq!(view.mark_read.take(), Some(Id(21)));
				for forbidden in [
					"Mark as read",
					"Next messages",
					"New messages below",
					"Jump to present",
				] {
					assert!(
						!labels.iter().any(|(text, _)| text == forbidden),
						"tall stale channel still showed {forbidden}"
					);
				}
			}
			if count == 1 && !tall && latest == 20 {
				// A read snapshot arriving after a local reply jump must not resume reading.
				state.read_state.reset();
				let mut view = TimelineView::default();
				state.search_target = Some(Id(20));
				banner_frame(&ctx, &mut view, &mut state, vec![], false);
				state
					.apply_read_state(client_core::read_state::Event::Snapshot {
						entries: Some(vec![(Id(20), None, 0)]),
						version: None,
						partial: false,
					})
					.unwrap();
				banner_frame(&ctx, &mut view, &mut state, vec![], false);
				assert!(view.target_browsing && view.mark_read.is_none());
			}
		}
	}

	/// Jumped to a conversation's first messages, a window too short to scroll fetches the next
	/// newer page by itself instead of waiting for a scroll that cannot happen.
	#[test]
	fn a_short_window_at_a_target_fetches_newer_messages_by_itself() {
		let mut state = test_support::demo_state();
		state.timeline.clear();
		state.selected = Some(Id(20));
		state.freshness = model::Freshness::Fresh;
		state.history_pending = false;
		state.history_targeted = true;
		state.history_before = Some(Id(3));
		state
			.channels
			.iter_mut()
			.find(|channel| channel.id == Id(20))
			.unwrap()
			.last_message = Some(Id(100));
		for id in 1..=2 {
			state
				.timeline
				.insert(text_message(id), false, false)
				.unwrap();
		}
		state.search_target = Some(Id(2));
		state.revision += 1;
		assert!(state.can_load_newer());
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut view = TimelineView::default();
		for _ in 0..4 {
			banner_frame(&ctx, &mut view, &mut state, vec![], false);
		}
		assert!(
			view.fill_newer,
			"the next page is requested without a scroll"
		);
		assert!(!view.load_newer);
	}

	#[test]
	fn downward_wheel_at_pinned_target_loads_next_page() {
		let mut state = test_support::demo_state();
		state.timeline.clear();
		state.selected = Some(Id(20));
		state.freshness = model::Freshness::Fresh;
		state.history_pending = false;
		state.history_targeted = true;
		state.history_before = Some(Id(51));
		state
			.channels
			.iter_mut()
			.find(|channel| channel.id == Id(20))
			.unwrap()
			.last_message = Some(Id(100));
		for id in 1..=50 {
			state
				.timeline
				.insert(text_message(id), false, false)
				.unwrap();
		}
		state.search_target = Some(Id(50));
		state.revision += 1;
		assert!(state.can_load_newer());

		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut view = TimelineView::default();
		for _ in 0..80 {
			banner_frame(&ctx, &mut view, &mut state, vec![], false);
			if view.reveal_scroll.is_none() && view.highlighted.is_some() {
				break;
			}
		}
		assert!(!view.at_current_latest);

		banner_frame(
			&ctx,
			&mut view,
			&mut state,
			vec![
				egui::Event::PointerMoved(egui::pos2(450.0, 300.0)),
				egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Point,
					delta: egui::vec2(0.0, -600.0),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Unknown,
				},
			],
			false,
		);

		assert!(view.load_newer);
		assert!(view.target_browsing);
	}

	#[test]
	fn browsing_banner_waits_several_screens_and_click_survives_widget_order_changes() {
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
		state.read_state.reset();
		state.timeline.clear();
		state.selected = Some(Id(20));
		state.history_targeted = false;
		state.history_before = None;
		state.history_after = None;
		for id in 1..=200 {
			state
				.timeline
				.insert(text_message(id), false, false)
				.unwrap();
		}
		state.revision += 1;
		let mut view = TimelineView::default();
		for _ in 0..5 {
			banner_frame(&ctx, &mut view, &mut state, vec![], false);
		}
		// Several screens of scrollback pass before the control appears at all.
		for (distance, expected) in [(1_200.0, false), (3_000.0, false), (4_200.0, true)] {
			for _ in 0..5 {
				let offset =
					view.rows.iter().map(|(_, height)| height).sum::<f32>() - 600.0 - distance;
				let (index, _, top) = visible_range(&view.rows, offset, offset);
				view.following = false;
				view.jump = false;
				view.anchor = Some((view.rows[index].0, offset - top));
				view.revision = u64::MAX;
				banner_frame(&ctx, &mut view, &mut state, vec![], false);
			}
			assert_eq!(view.present_control.is_some(), expected);
		}
		banner_frame(&ctx, &mut view, &mut state, vec![], false);
		let pos = view.present_control.unwrap().center();
		for pressed in [true, false] {
			banner_frame(
				&ctx,
				&mut view,
				&mut state,
				vec![
					egui::Event::PointerMoved(pos),
					egui::Event::PointerButton {
						pos,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					},
				],
				!pressed,
			);
		}
		assert!(
			view.present_scroll.is_some(),
			"Jump to present lost its click when sibling widget IDs changed"
		);
		// The glide back to the live edge resumes following without a teleport.
		for _ in 0..30 {
			banner_frame(&ctx, &mut view, &mut state, vec![], false);
		}
		assert!(view.present_scroll.is_none() && view.following);
		// Leaving mid-glide saves the place shown, not the live edge it has not reached.
		let offset = view.rows.iter().map(|(_, height)| height).sum::<f32>() - 600.0 - 4_200.0;
		let (index, _, top) = visible_range(&view.rows, offset, offset);
		view.following = false;
		view.left_live_edge = true;
		view.jump = false;
		view.anchor = Some((view.rows[index].0, offset - top));
		view.revision = u64::MAX;
		banner_frame(&ctx, &mut view, &mut state, vec![], false);
		view.left_live_edge = false;
		view.present_scroll = Some((view.scroll_offset, 0.0));
		banner_frame(&ctx, &mut view, &mut state, vec![], false);
		assert!(view.present_scroll.is_some() && view.following);
		state.select(Id(21));
		banner_frame(&ctx, &mut view, &mut state, vec![], false);
		assert!(
			state
				.reading(Id(20))
				.is_some_and(|cursor| cursor.message.is_some()),
			"leaving mid-glide saved a live-edge cursor"
		);
	}

	fn text_message(id: u64) -> Message {
		Message {
			poll: None,
			sticker_items: vec![],
			id: Id(id),
			channel: Id(20),
			author: model::User {
				id: Id(2),
				name: "Robin".into(),
				avatar: None,
				webhook: false,
				kind: Default::default(),
				discriminator: 0,
				username: None,
				primary_guild: None,
				cosmetics: None,
			},
			content: "Synthetic text with enough words to wrap in a narrow viewport.".into(),
			edited: false,
			edited_at: None,
			revision: 0,
			nonce: None,
			reply_to: None,
			kind: 0,
			reply_deleted: false,
			interaction: None,
			forwarded: false,
			forward_origin: None,
			unsupported: false,
			extra_content: Default::default(),
			components: vec![],
			application_id: None,
			ephemeral: false,
			flags: 0,
			embeds: vec![],
			attachments: vec![],
			author_nick: None,
			author_roles: vec![],
			mention_roles: vec![],
			mention_everyone: false,
			suppress_notifications: false,
			mentions: vec![],
			reactions: Some(vec![]),
			embeds_suppressed: false,
		}
	}

	fn click<T>(frame: &mut impl FnMut(Vec<egui::Event>) -> T, pos: egui::Pos2) {
		for pressed in [true, false] {
			frame(vec![
				egui::Event::PointerMoved(pos),
				egui::Event::PointerButton {
					pos,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: egui::Modifiers::NONE,
				},
			]);
		}
	}

	/// Drag across all of a label's text to select it.
	fn select_text<T>(frame: &mut impl FnMut(Vec<egui::Event>) -> T, text: egui::Rect) {
		let button = |pos, pressed| egui::Event::PointerButton {
			pos,
			button: egui::PointerButton::Primary,
			pressed,
			modifiers: egui::Modifiers::NONE,
		};
		let (start, end) = (
			text.left_center() + egui::vec2(1.0, 0.0),
			text.right_center(),
		);
		frame(vec![egui::Event::PointerMoved(start), button(start, true)]);
		frame(vec![egui::Event::PointerMoved(text.center())]);
		frame(vec![egui::Event::PointerMoved(end), button(end, false)]);
		frame(vec![]);
	}

	#[test]
	fn message_menu_copy_takes_the_current_selection() {
		type Labels = Vec<(String, egui::Rect)>;
		fn collect(shape: &egui::Shape, labels: &mut Labels) {
			match shape {
				egui::Shape::Text(text) => {
					labels.push((text.galley.job.text.clone(), text.visual_bounding_rect()))
				}
				egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, labels)),
				_ => {}
			}
		}
		fn open(frame: &mut impl FnMut(Vec<egui::Event>) -> (Labels, Vec<String>)) -> Labels {
			for key in [egui::Key::Tab, egui::Key::Enter] {
				frame(vec![egui::Event::Key {
					key,
					physical_key: None,
					pressed: true,
					repeat: false,
					modifiers: egui::Modifiers::NONE,
				}]);
			}
			frame(vec![]);
			frame(vec![]).0
		}
		fn row(labels: &Labels, name: &str) -> Option<egui::Pos2> {
			labels
				.iter()
				.find(|(label, _)| label == name)
				.map(|(_, rect)| rect.center())
		}
		let ctx = egui::Context::default();
		crate::select::install(&ctx);
		let message = text_message(1);
		let mut copied = vec![];
		let mut frame = |events: Vec<egui::Event>| {
			let output = ctx.run_ui(
				egui::RawInput {
					focused: true,
					events,
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(320.0, 640.0),
					)),
					..Default::default()
				},
				|ui| {
					ui.label("selected words");
					let menu = action_button(ui, crate::icons::Icon::More, "More");
					message_actions(
						egui::Popup::menu(&menu).frame(crate::design::menu_frame(ui)),
						(&message, None, &[], &mut None),
						(true, true, true, true, false),
						(None, None, &mut None),
						(&mut None, &mut false),
						&mut None,
						(&mut None, &mut None),
						(false, false, &mut None),
						(false, &mut None),
						(false, &mut None),
						Vec::new(),
						&mut None,
						(false, None, false),
						None,
					)
				},
			);
			let mut labels = vec![];
			for shape in &output.shapes {
				collect(&shape.shape, &mut labels);
			}
			let copies = output
				.platform_output
				.commands
				.iter()
				.filter_map(|command| match command {
					egui::OutputCommand::CopyText(text) => Some(text.clone()),
					_ => None,
				})
				.collect();
			output.drop_without_applying_deltas();
			(labels, copies)
		};
		frame(vec![]);
		let (labels, _) = frame(vec![]);
		let text = labels
			.iter()
			.find(|(label, _)| label == "selected words")
			.unwrap()
			.1;
		// Copy message leaves its text in the cache the selection's Copy reads.
		let labels = open(&mut frame);
		click(&mut frame, row(&labels, "Copy message").unwrap());
		// A click on text leaves an empty selection, which has nothing to copy.
		click(&mut frame, text.center());
		assert!(crate::select::has_selection(&ctx));
		let labels = open(&mut frame);
		assert!(row(&labels, "Copy").is_none());
		frame(vec![egui::Event::Key {
			key: egui::Key::Escape,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: egui::Modifiers::NONE,
		}]);
		select_text(&mut frame, text);
		let labels = open(&mut frame);
		let copy = row(&labels, "Copy").expect("selected text offers Copy");
		for pressed in [true, false] {
			copied.extend(
				frame(vec![
					egui::Event::PointerMoved(copy),
					egui::Event::PointerButton {
						pos: copy,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					},
				])
				.1,
			);
		}
		assert_eq!(
			copied,
			["selected words"],
			"not the earlier Copy message text"
		);
	}

	#[test]
	fn message_menu_allows_authorized_delete_without_exposing_other_authors_edit() {
		fn collect(shape: &egui::Shape, labels: &mut Vec<(String, egui::Rect)>) {
			match shape {
				egui::Shape::Text(text) => {
					labels.push((text.galley.job.text.clone(), text.visual_bounding_rect()))
				}
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						collect(shape, labels);
					}
				}
				_ => {}
			}
		}
		for (own, can_delete, has_embeds, embeds_suppressed, clear_click, clear_available) in [
			(false, true, true, false, None, true),
			(false, false, true, false, None, true),
			(true, false, true, false, None, true),
			(true, false, true, false, None, false),
			(true, false, true, true, None, true),
			(true, false, false, false, None, true),
			(true, false, true, false, Some(false), true),
			(true, false, true, false, Some(true), true),
		] {
			let ctx = egui::Context::default();
			crate::select::install(&ctx);
			let mut message = text_message(1);
			if has_embeds {
				message.embeds = vec![model::Embed {
					kind: "rich".into(),
					..Default::default()
				}];
			}
			message.embeds_suppressed = embeds_suppressed;
			let mut thread_request = None;
			let mut editing = None;
			let mut edit_started = false;
			let mut deleting = None;
			let mut reply = None;
			let mut clear_embeds = None;
			let mut clear_embeds_direct = None;
			let mut frame = |events: Vec<egui::Event>| {
				let output = ctx.run_ui(
					egui::RawInput {
						focused: true,
						events,
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(320.0, 640.0),
						)),
						..Default::default()
					},
					|ui| {
						ui.label("selectable text");
						let menu = action_button(ui, crate::icons::Icon::More, "More");
						message_actions(
							egui::Popup::menu(&menu).frame(crate::design::menu_frame(ui)),
							(&message, None, &[], &mut None),
							(own, true, true, can_delete, clear_available),
							(None, None, &mut reply),
							(&mut editing, &mut edit_started),
							&mut deleting,
							(&mut clear_embeds, &mut clear_embeds_direct),
							(false, false, &mut None),
							(own, &mut thread_request),
							(false, &mut None),
							Vec::new(),
							&mut None,
							(false, None, false),
							None,
						)
					},
				);
				assert!(
					output
						.platform_output
						.commands
						.iter()
						.all(|command| matches!(
							command,
							egui::OutputCommand::TextSelectionSettled(_)
						))
				);
				let mut labels = vec![];
				for shape in &output.shapes {
					collect(&shape.shape, &mut labels);
				}
				output.drop_without_applying_deltas();
				labels
			};
			frame(vec![]);
			let labels = frame(vec![]);
			// Selected text gives the menu a Copy row above the rest (#1366).
			let (_, text) = labels
				.iter()
				.find(|(label, _)| label == "selectable text")
				.unwrap();
			select_text(&mut frame, *text);
			// The real More button is keyboard reachable and opens the native egui menu.
			for key in [egui::Key::Tab, egui::Key::Enter] {
				frame(vec![egui::Event::Key {
					key,
					physical_key: None,
					pressed: true,
					repeat: false,
					modifiers: egui::Modifiers::NONE,
				}]);
			}
			frame(vec![]);
			let labels = frame(vec![]);
			assert!(labels.iter().any(|(label, _)| label == "Copy"));
			assert!(labels.iter().any(|(label, _)| label == "Copy message"));
			assert_eq!(
				labels
					.iter()
					.any(|(label, _)| label.starts_with("Create Thread")),
				own,
				"Create Thread appears only where a thread may be started"
			);
			assert_eq!(labels.iter().any(|(label, _)| label == "Edit message"), own);
			assert_eq!(
				labels.iter().any(|(label, _)| label == "Remove all embeds"),
				own && has_embeds && !embeds_suppressed && clear_available,
				"Remove All Embeds appears only for an own, unsuppressed, embed-bearing message"
			);
			let delete = labels
				.iter()
				.find(|(label, _)| label.starts_with("Delete message"));
			assert_eq!(delete.is_some(), own || can_delete);
			let action = match clear_click {
				Some(_) => labels
					.iter()
					.find(|(label, _)| label == "Remove all embeds"),
				None if own => labels.iter().find(|(label, _)| label == "Edit message"),
				None => delete,
			};
			assert!(
				clear_click.is_none() || action.is_some(),
				"Remove All Embeds label present for the clear-embeds click cases"
			);
			let click_modifiers = match clear_click {
				Some(true) => egui::Modifiers {
					shift: true,
					..Default::default()
				},
				_ => egui::Modifiers::NONE,
			};
			if let Some((_, rect)) = action {
				// Pressing a menu row clears the selection; the rows must not move
				// under the pointer, so press and release stay at the same position.
				let pos = rect.center();
				for pressed in [true, false] {
					let mut events = vec![
						egui::Event::PointerMoved(pos),
						egui::Event::PointerButton {
							pos,
							button: egui::PointerButton::Primary,
							pressed,
							modifiers: click_modifiers,
						},
					];
					events.insert(0, egui::Event::ModifiersChanged(click_modifiers));
					frame(events);
				}
			}
			assert!(reply.is_none());
			assert_eq!(
				deleting,
				(!own && can_delete).then_some((message.channel, message.id))
			);
			if let Some(shift) = clear_click {
				assert!(
					editing.is_none() && !edit_started,
					"clicking Remove All Embeds does not start an edit"
				);
				assert_eq!(
					clear_embeds,
					(!shift).then_some((message.channel, message.id)),
					"a plain click requests confirmation"
				);
				assert_eq!(
					clear_embeds_direct,
					shift.then_some((message.channel, message.id)),
					"a Shift click clears directly"
				);
			} else if own {
				assert_eq!(
					editing,
					Some((message.channel, message.id, message.content.clone()))
				);
				assert!(edit_started);
				assert!(clear_embeds.is_none() && clear_embeds_direct.is_none());
			} else {
				assert!(editing.is_none() && !edit_started);
				assert!(clear_embeds.is_none() && clear_embeds_direct.is_none());
			}
		}
	}

	#[test]
	fn embed_close_button_appears_on_embed_hover_and_clears_on_click() {
		fn collect(
			shape: &egui::Shape,
			texts: &mut Vec<(String, egui::Rect)>,
			rects: &mut Vec<egui::Rect>,
		) {
			match shape {
				egui::Shape::Text(text) => {
					texts.push((text.galley.job.text.clone(), text.visual_bounding_rect()))
				}
				egui::Shape::Mesh(mesh) => rects.push(mesh.calc_bounds()),
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						collect(shape, texts, rects);
					}
				}
				_ => {}
			}
		}
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut state = test_support::demo_state();
		state.timeline.clear();
		state.read_state.reset();
		let mut message = text_message(7000);
		message.content = "Hello".into();
		message.embeds = vec![model::Embed {
			title: Some("Visible card".into()),
			..Default::default()
		}];
		state.user = Some(message.author.clone());
		state
			.timeline
			.insert(message.clone(), false, false)
			.unwrap();
		let (channel, id) = (message.channel, message.id);
		let mut view = TimelineView::default();
		let mut avatars = crate::avatars::Avatars::default();
		let mut render = |view: &mut TimelineView, state: &mut State, events: Vec<egui::Event>| {
			let output = ctx.run_ui(
				egui::RawInput {
					focused: true,
					events,
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 600.0),
					)),
					..Default::default()
				},
				|ui| {
					view.show(
						ui,
						state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					)
				},
			);
			let mut texts = vec![];
			let mut rects = vec![];
			for shape in &output.shapes {
				collect(&shape.shape, &mut texts, &mut rects);
			}
			output.drop_without_applying_deltas();
			(texts, rects)
		};
		// The Close button sits outside the first embed card's right edge,
		// centered on its top edge: the card starts ~12px (inner margin) left
		// of its title and caps at 480px wide, so the glyph's right edge stays
		// within title.left() + 480 + 24 and its center near the title's top.
		// Compare hovered shapes against the idle set.
		let in_close_region = |rect: egui::Rect, title: egui::Rect| {
			rect.width() <= 28.0
				&& rect.height() <= 28.0
				&& rect.right() <= title.left() + 480.0 + 24.0
				&& rect.center().x > title.right()
				&& (rect.center().y - title.top()).abs() < 30.0
		};
		for _ in 0..3 {
			render(&mut view, &mut state, vec![]);
		}
		let (texts, idle_rects) = render(&mut view, &mut state, vec![]);
		let title = texts
			.iter()
			.find(|(text, _)| text.contains("Visible card"))
			.expect("embed title painted")
			.1;
		assert!(
			!idle_rects.iter().any(|rect| in_close_region(*rect, title)),
			"no Close button without hovering the embeds"
		);
		render(
			&mut view,
			&mut state,
			vec![egui::Event::PointerMoved(title.center())],
		);
		let (_, hover_rects) = render(&mut view, &mut state, vec![]);
		let new_rects: Vec<egui::Rect> = hover_rects
			.iter()
			.copied()
			.filter(|rect| in_close_region(*rect, title) && !idle_rects.contains(rect))
			.collect();
		assert!(
			!new_rects.is_empty(),
			"Close button appears at the embed card's top-right on hover"
		);
		let mut glyph = new_rects[0];
		for rect in &new_rects[1..] {
			glyph |= *rect;
		}
		// The outer (above-the-card) half of the button keeps it hovered:
		// moving there must not make the glyph vanish under the cursor.
		let outer = glyph.center() + egui::vec2(0.0, -10.0);
		render(
			&mut view,
			&mut state,
			vec![egui::Event::PointerMoved(outer)],
		);
		let (_, outer_rects) = render(&mut view, &mut state, vec![]);
		assert!(
			outer_rects.iter().any(|rect| in_close_region(*rect, title)),
			"Close button stays visible over its outer half"
		);
		for pressed in [true, false] {
			let pos = glyph.center();
			render(
				&mut view,
				&mut state,
				vec![
					egui::Event::PointerMoved(pos),
					egui::Event::PointerButton {
						pos,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					},
				],
			);
		}
		assert_eq!(view.clear_embeds, Some((channel, id)));
		assert!(view.clear_embeds_direct.is_none());
		// A narrow inline image renders far below the 550px media cap; the ×
		// anchors to its painted right edge instead of the cap.
		let mut view = TimelineView::default();
		state.timeline.clear();
		state.read_state.reset();
		let mut narrow = text_message(7001);
		narrow.content = "Hello".into();
		narrow.embeds = vec![model::Embed {
			kind: "image".into(),
			image: Some(model::EmbedMedia {
				url: Some("https://example.invalid/narrow.png".into()),
				width: 100,
				height: 300,
				..Default::default()
			}),
			..Default::default()
		}];
		state.timeline.insert(narrow, false, false).unwrap();
		for _ in 0..3 {
			render(&mut view, &mut state, vec![]);
		}
		// The pointer rests inside the tall narrow block from the previous
		// scenario; move it above the embeds so the idle set has no button.
		render(
			&mut view,
			&mut state,
			vec![egui::Event::PointerMoved(egui::pos2(450.0, 50.0))],
		);
		let (texts, idle_rects) = render(&mut view, &mut state, vec![]);
		let hello = texts
			.iter()
			.find(|(text, _)| text.contains("Hello"))
			.expect("message text painted")
			.1;
		let hover = egui::pos2(hello.left() + 30.0, hello.bottom() + 40.0);
		render(
			&mut view,
			&mut state,
			vec![egui::Event::PointerMoved(hover)],
		);
		let (_, hover_rects) = render(&mut view, &mut state, vec![]);
		let mut glyph: Option<egui::Rect> = None;
		for rect in hover_rects.iter().copied().filter(|rect| {
			rect.width() <= 28.0
				&& rect.height() <= 28.0
				&& !idle_rects.contains(rect)
				&& rect.center().y > hello.bottom()
				&& rect.center().y < hello.bottom() + 40.0
		}) {
			glyph = Some(glyph.map_or(rect, |glyph| glyph | rect));
		}
		let glyph = glyph.expect("Close button appears on narrow image hover");
		assert!(
			glyph.right() > hello.left() + 80.0 && glyph.right() <= hello.left() + 200.0,
			"Close button anchors to the narrow image's painted edge, not the 550px cap: {glyph:?}"
		);
	}

	#[test]
	fn inline_reveals_are_independent_of_media_and_reset_on_edit_and_navigation() {
		// Painted text, plus each concealed text spoiler block recorded as "Reveal spoiler".
		fn collect(
			shape: &egui::Shape,
			block: egui::Color32,
			labels: &mut Vec<(String, egui::Rect)>,
		) {
			match shape {
				egui::Shape::Text(text) => {
					labels.push((text.galley.job.text.clone(), text.visual_bounding_rect()))
				}
				egui::Shape::Rect(rect)
					if rect.fill == block
						&& rect.corner_radius == crate::channel_pill::RADIUS.into() =>
				{
					labels.push(("Reveal spoiler".into(), rect.rect));
				}
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						collect(shape, block, labels);
					}
				}
				_ => {}
			}
		}
		for width in [260.0, 800.0] {
			let ctx = egui::Context::default();
			ctx.set_visuals(if width < 300.0 {
				egui::Visuals::light()
			} else {
				egui::Visuals::dark()
			});
			let mut message = text_message(1);
			message.content =
				"Public before ||secret one|| middle ||secret two|| after `||code literal||`"
					.into();
			message.embeds = vec![model::Embed {
				title: Some("Visible card".into()),
				..Default::default()
			}];
			let mut state = State {
				demo: true,
				selected: Some(message.channel),
				..Default::default()
			};
			state
				.timeline
				.insert(message.clone(), false, false)
				.unwrap();
			let mut view = TimelineView::default();
			let mut images = crate::avatars::Avatars::default();
			let mut render = |view: &mut TimelineView, state: &mut State, events| {
				let mut block = egui::Color32::TRANSPARENT;
				let output = ctx.run_ui(
					egui::RawInput {
						focused: true,
						events,
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(width, 700.0),
						)),
						..Default::default()
					},
					|ui| {
						block = crate::design::palette(ui).muted.gamma_multiply(0.55);
						view.show(
							ui,
							state,
							&mut None,
							&mut None,
							(&mut images, &mut crate::profiles::ProfileSession::default()),
							None,
						)
					},
				);
				assert!(
					output
						.platform_output
						.commands
						.iter()
						.all(|command| matches!(
							command,
							egui::OutputCommand::TextSelectionSettled(_)
						))
				);
				let mut labels = vec![];
				for shape in &output.shapes {
					collect(&shape.shape, block, &mut labels);
				}
				output.drop_without_applying_deltas();
				assert!(view.opening.is_none() && view.channel_reference.is_none());
				labels
			};
			for _ in 0..3 {
				render(&mut view, &mut state, vec![]);
			}
			let labels = render(&mut view, &mut state, vec![]);
			let visible: String = labels.iter().map(|(text, _)| text.as_str()).collect();
			assert!(visible.contains("Public before") && visible.contains("Visible card"));
			assert!(visible.contains("||code literal||"));
			assert!(!visible.contains("secret one") && !visible.contains("secret two"));
			assert_eq!(
				labels
					.iter()
					.filter(|(text, _)| text == "Reveal spoiler")
					.count(),
				2
			);
			let click = |label: &str, labels: &[(String, egui::Rect)]| {
				let pos = labels
					.iter()
					.find(|(text, _)| text == label)
					.unwrap()
					.1
					.center();
				[true, false].map(|pressed| {
					vec![
						egui::Event::PointerMoved(pos),
						egui::Event::PointerButton {
							pos,
							button: egui::PointerButton::Primary,
							pressed,
							modifiers: egui::Modifiers::NONE,
						},
					]
				})
			};
			for events in click("Reveal spoiler", &labels) {
				render(&mut view, &mut state, events);
			}
			let labels = render(&mut view, &mut state, vec![]);
			let visible: String = labels.iter().map(|(text, _)| text.as_str()).collect();
			assert!(visible.contains("secret one") && !visible.contains("secret two"));
			assert_eq!(view.revealed[&message.id].text, 1);
			assert!(!view.revealed[&message.id].media);
			// Notification metadata changes must not conceal already revealed content.
			message.flags |= 1 << 12;
			message.suppress_notifications = true;
			state.timeline.insert(message.clone(), true, false).unwrap();
			state.revision += 1;
			let labels = render(&mut view, &mut state, vec![]);
			assert!(labels.iter().any(|(text, _)| text.contains("secret one")));
			assert_eq!(view.revealed[&message.id].text, 1);
			// Cached history keeps the wire flag but omits session notification targeting.
			message.suppress_notifications = false;
			state.timeline.insert(message.clone(), true, false).unwrap();
			state.revision += 1;
			let labels = render(&mut view, &mut state, vec![]);
			assert!(
				labels
					.iter()
					.any(|(text, _)| text == &crate::i18n::translate("message-silent-indicator"))
			);
			assert!(labels.iter().any(|(text, _)| text.contains("secret one")));
			assert_eq!(view.revealed[&message.id].text, 1);
			// Like Discord, there is no re-hide control; start the next case concealed.
			view.revealed.clear();
			render(&mut view, &mut state, vec![]);

			// A text reveal cannot grant access to a separately concealed card.
			message.embeds[0].title = Some("||hidden card||".into());
			state.timeline.insert(message.clone(), true, false).unwrap();
			state.revision += 1;
			let labels = render(&mut view, &mut state, vec![]);
			for events in click("Reveal spoiler", &labels) {
				render(&mut view, &mut state, events);
			}
			let labels = render(&mut view, &mut state, vec![]);
			assert!(
				labels
					.iter()
					.any(|(text, _)| text == "Reveal spoiler media")
			);
			assert!(!labels.iter().any(|(text, _)| text.contains("hidden card")));
			for events in click("Reveal spoiler media", &labels) {
				render(&mut view, &mut state, events);
			}
			let labels = render(&mut view, &mut state, vec![]);
			assert!(labels.iter().any(|(text, _)| text.contains("hidden card")));
			assert!(view.revealed[&message.id].media);

			message.content = "Public changed ||new secret||".into();
			state.timeline.insert(message.clone(), true, false).unwrap();
			state.revision += 1;
			let labels = render(&mut view, &mut state, vec![]);
			assert!(
				!labels
					.iter()
					.any(|(text, _)| text.contains("new secret") || text.contains("hidden card"))
			);
			assert!(view.revealed.is_empty());
			let current = labels
				.iter()
				.rfind(|(text, _)| text == "Reveal spoiler")
				.unwrap()
				.1
				.center();
			for pressed in [true, false] {
				render(
					&mut view,
					&mut state,
					vec![
						egui::Event::PointerMoved(current),
						egui::Event::PointerButton {
							pos: current,
							button: egui::PointerButton::Primary,
							pressed,
							modifiers: egui::Modifiers::NONE,
						},
					],
				);
			}
			let labels = render(&mut view, &mut state, vec![]);
			let visible: String = labels.iter().map(|(text, _)| text.as_str()).collect();
			assert!(visible.contains("new secret"));
			assert_eq!(view.revealed[&message.id].text, 1);
			state.selected = Some(Id(30));
			render(&mut view, &mut state, vec![]);
			assert!(view.revealed.is_empty());
		}
	}
	#[test]
	fn the_introduction_leads_once_the_final_older_page_is_loaded() {
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
		state.gateway_connected = true;
		state.auth = client_core::auth::AuthState::Authenticated;
		let channel = Id(21);
		let page = |state: &mut State, request, older, ids: std::ops::Range<u64>| {
			let messages = ids
				.rev()
				.map(|id| {
					let mut message = test_support::message(id, channel);
					message.attachments.clear();
					message.embeds.clear();
					message
				})
				.collect();
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: client_core::Event::History {
					channel,
					request,
					older,
					messages,
				},
			});
		};
		let Some(client_core::Command::History { request, .. }) = state.select(channel) else {
			panic!("channel history requested");
		};
		page(&mut state, request, false, 1_000_100..1_000_150);
		let mut view = TimelineView::default();
		let show = |view: &mut TimelineView, state: &mut State| {
			for _ in 0..3 {
				ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(900.0, 600.0),
						)),
						..Default::default()
					},
					|ui| {
						view.show(
							ui,
							state,
							&mut None,
							&mut None,
							(
								&mut crate::avatars::Avatars::default(),
								&mut crate::profiles::ProfileSession::default(),
							),
							None,
						);
					},
				)
				.drop_without_applying_deltas();
			}
		};
		show(&mut view, &mut state);
		assert_ne!(view.rows.first().map(|(id, _)| *id), Some(INTRO));
		let Some(client_core::Command::History { request, .. }) = state.older_history() else {
			panic!("older history requested");
		};
		page(&mut state, request, true, 1_000_000..1_000_003);
		// A finished older page leaves `history_before` set; the window is still complete.
		assert!(state.older_exhausted && state.history_before.is_some());
		show(&mut view, &mut state);
		assert_eq!(
			view.rows
				.iter()
				.take(2)
				.map(|(id, _)| *id)
				.collect::<Vec<_>>(),
			vec![INTRO, Id(1_000_000)]
		);
	}
	#[test]
	fn thread_starter_renders_above_replies_once_history_is_exhausted() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut state = test_support::chat_demo_state();
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		let (thread, parent) = state
			.channels
			.iter()
			.find(|c| {
				matches!(c.kind, 10..=12)
					&& c.parent_id
						.and_then(|id| state.channel(id))
						.is_some_and(|p| matches!(p.kind, 0 | 5))
			})
			.map(|c| (c.id, c.parent_id.unwrap()))
			.expect("fixture thread under a text channel");
		state.select(thread);
		for id in [thread.0 + 10, thread.0 + 20] {
			state
				.timeline
				.insert(test_support::message(id, thread), false, false)
				.unwrap();
		}
		state.history_pending = false;
		state.freshness = model::Freshness::Fresh;
		state.older_exhausted = true;
		let Some(client_core::Command::ThreadStarter { request, .. }) =
			state.request_thread_starter()
		else {
			panic!("thread requests its starter");
		};
		let mut starter = test_support::message(thread.0, parent);
		starter.content = "The message that started it all".into();
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::ThreadStarter {
				thread,
				request,
				result: Ok(starter),
			},
		});
		// Without read state no unread divider separates the starter from the first reply.
		state.gateway_connected = false;
		let mut view = TimelineView::default();
		let mut avatars = crate::avatars::Avatars::default();
		let mut painted = vec![];
		for _ in 0..4 {
			painted.clear();
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 1400.0),
					)),
					..Default::default()
				},
				|ui| {
					view.show(
						ui,
						&mut state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					);
				},
			);
			for shape in &output.shapes {
				painted_labels(&shape.shape, &mut painted);
			}
			output.drop_without_applying_deltas();
		}
		// The thread's introduction leads, then its starter, then the replies.
		let reply = Id(thread.0 + 10);
		assert_eq!(
			view.rows.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
			vec![INTRO, thread, reply, Id(thread.0 + 20)]
		);
		// The fixture's own content, not interface copy, shows that the starter row is painted.
		assert!(
			painted
				.iter()
				.any(|t| t == "The message that started it all"),
			"the starter is painted: {painted:?}"
		);
		// The starter is the first reply's previous row when painting too: a same-day reply by
		// its author is grouped under it, and is measured under the key the layout pass gave it.
		let grouping = RowGrouping {
			starts_day: false,
			grouped: true,
		};
		let key = row_key(
			state.timeline.get(reply).unwrap(),
			grouping,
			view.unread_boundary,
			&state,
		);
		assert_eq!(view.heights[&reply].0, key);
		assert_eq!(view.row_keys[&reply], key);
	}
	/// A selected text-channel thread with `replies` loaded down to its start, and its starter
	/// requested but not yet answered.
	fn thread_awaiting_starter(replies: u64) -> (State, Id, Id, u64) {
		let mut state = test_support::chat_demo_state();
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		let (thread, parent) = state
			.channels
			.iter()
			.find(|c| {
				matches!(c.kind, 10..=12)
					&& c.parent_id
						.and_then(|id| state.channel(id))
						.is_some_and(|p| matches!(p.kind, 0 | 5))
			})
			.map(|c| (c.id, c.parent_id.unwrap()))
			.expect("fixture thread under a text channel");
		state.select(thread);
		for n in 1..=replies {
			state
				.timeline
				.insert(
					test_support::message(thread.0 + n * 10, thread),
					false,
					false,
				)
				.unwrap();
		}
		state.history_pending = false;
		state.freshness = model::Freshness::Fresh;
		state.older_exhausted = true;
		state.gateway_connected = true;
		let Some(client_core::Command::ThreadStarter { request, .. }) =
			state.request_thread_starter()
		else {
			panic!("thread requests its starter");
		};
		state.revision += 1;
		(state, thread, parent, request)
	}
	/// Answers the starter request with a starter taller than the 600-point view.
	fn land_tall_starter(state: &mut State, thread: Id, parent: Id, request: u64) {
		let mut starter = test_support::message(thread.0, parent);
		starter.content = (1..=30)
			.map(|line| format!("Starter line {line}"))
			.collect::<Vec<_>>()
			.join("\n");
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::ThreadStarter {
				thread,
				request,
				result: Ok(starter),
			},
		});
	}
	/// Runs frames until a jump has landed and its scroll has finished.
	fn settle_jump(ctx: &egui::Context, view: &mut TimelineView, state: &mut State) {
		for _ in 0..80 {
			banner_frame(ctx, view, state, vec![], false);
			if state.search_target.is_none() && view.reveal_scroll.is_none() && !view.jump {
				break;
			}
		}
		banner_frame(ctx, view, state, vec![], false);
	}
	/// Jumping to the start of a thread shows its starter from the top, even when the starter is
	/// taller than half the viewport and centering the first reply would scroll past it, when
	/// the starter only arrives after the jump has landed, and when the thread has no replies.
	#[test]
	fn jump_to_start_shows_the_top_of_a_tall_thread_starter() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let (mut state, thread, parent, request) = thread_awaiting_starter(40);
		let mut view = TimelineView::default();
		settle_jump(&ctx, &mut view, &mut state);
		assert!(view.scroll_offset > 600.0, "opens at the newest replies");
		assert!(state.can_jump_start());
		// The starter is still on its way when the reader jumps.
		assert!(
			view.jump_to_start(&mut state).is_none(),
			"the start is already loaded"
		);
		settle_jump(&ctx, &mut view, &mut state);
		assert!(view.scroll_offset < 1.0, "the jump lands on the top");
		land_tall_starter(&mut state, thread, parent, request);
		settle_jump(&ctx, &mut view, &mut state);
		let starter_height = view.rows.iter().find(|(id, _)| *id == thread).unwrap().1;
		assert!(
			starter_height > 300.0,
			"the starter is taller than half the view"
		);
		assert!(
			view.scroll_offset < 1.0,
			"a starter arriving at the top shows from its top, not at {}",
			view.scroll_offset
		);
		// Back at the newest replies, a jump with the starter loaded lands above it too.
		view.follow_latest(&state);
		settle_jump(&ctx, &mut view, &mut state);
		assert!(view.scroll_offset > 600.0, "back at the newest replies");
		assert!(view.jump_to_start(&mut state).is_none());
		settle_jump(&ctx, &mut view, &mut state);
		assert!(
			view.scroll_offset < 1.0,
			"the jump lands on the top, not at {}",
			view.scroll_offset
		);

		// A thread without replies is all starter: its loaded start needs no request.
		let (mut state, thread, parent, request) = thread_awaiting_starter(0);
		land_tall_starter(&mut state, thread, parent, request);
		let mut view = TimelineView::default();
		settle_jump(&ctx, &mut view, &mut state);
		assert!(view.scroll_offset > 1.0, "opens at the starter's end");
		assert!(
			view.jump_to_start(&mut state).is_none(),
			"the loaded starter is the start"
		);
		settle_jump(&ctx, &mut view, &mut state);
		assert!(
			view.scroll_offset < 1.0,
			"the jump lands on the starter's top, not at {}",
			view.scroll_offset
		);
	}

	/// A reader who scrolls to the top while the last older page loads keeps their place when
	/// it lands, although the thread's starter joins the rows in the same rebuild.
	#[test]
	fn paging_to_the_start_keeps_the_reader_when_the_starter_joins() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let (mut state, thread, parent, request) = thread_awaiting_starter(0);
		land_tall_starter(&mut state, thread, parent, request);
		for n in 21..=40 {
			state
				.timeline
				.insert(
					test_support::message(thread.0 + n * 10, thread),
					false,
					false,
				)
				.unwrap();
		}
		state.older_exhausted = false;
		state.revision += 1;
		let mut view = TimelineView::default();
		settle_jump(&ctx, &mut view, &mut state);
		let Some(client_core::Command::History { request, .. }) = state.older_history() else {
			panic!("the oldest replies are requested");
		};
		let wheel_up = || {
			vec![
				egui::Event::PointerMoved(egui::pos2(450.0, 300.0)),
				egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Point,
					delta: egui::vec2(0.0, 5000.0),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Unknown,
				},
			]
		};
		for _ in 0..10 {
			banner_frame(&ctx, &mut view, &mut state, wheel_up(), false);
		}
		// egui spreads a wheel scroll over later frames; let it finish before the page lands.
		for _ in 0..120 {
			banner_frame(&ctx, &mut view, &mut state, vec![], false);
		}
		assert!(view.scroll_offset < 1.0, "the reader reached the top");
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::History {
				channel: thread,
				request,
				older: true,
				messages: (1..=20)
					.map(|n| test_support::message(thread.0 + n * 10, thread))
					.collect(),
			},
		});
		settle_jump(&ctx, &mut view, &mut state);
		assert!(state.older_exhausted);
		assert!(
			view.rows.iter().any(|(id, _)| *id == thread),
			"the starter joined"
		);
		assert!(
			view.scroll_offset > 600.0,
			"the older rows open above the reader, who stays put instead of going to {}",
			view.scroll_offset
		);
	}

	/// Only a start jump that lands opens the view at the top. A failed start request leaves no
	/// trace, and an unread jump with an empty read marker, which pages from the same zero
	/// cursor, still centers and highlights its message.
	#[test]
	fn only_a_landed_jump_to_start_opens_at_the_top() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let newest_page = || {
			let mut state = test_support::demo_state();
			state.timeline.clear();
			state.selected = Some(Id(20));
			state.freshness = model::Freshness::Fresh;
			state.history_pending = false;
			state.older_exhausted = false;
			state.gateway_connected = true;
			state
				.channels
				.iter_mut()
				.find(|channel| channel.id == Id(20))
				.unwrap()
				.last_message = Some(Id(100));
			for id in 51..=100 {
				state
					.timeline
					.insert(text_message(id), false, false)
					.unwrap();
			}
			state.revision += 1;
			state
		};
		let mut state = newest_page();
		let mut view = TimelineView::default();
		banner_frame(&ctx, &mut view, &mut state, vec![], false);
		let Some(client_core::Command::History { request, .. }) = view.jump_to_start(&mut state)
		else {
			panic!("the start is not loaded, so the oldest page is requested");
		};
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::HistoryFailed {
				channel: Id(20),
				request,
				failure: client_core::auth::Failure::Network,
			},
		});
		banner_frame(&ctx, &mut view, &mut state, vec![], false);
		// Another jump lands on what is now the first loaded message.
		state.timeline.clear();
		for id in 1..=50 {
			state
				.timeline
				.insert(text_message(id), false, false)
				.unwrap();
		}
		state.freshness = model::Freshness::Fresh;
		state.history_pending = false;
		state.history_targeted = true;
		state.search_target = Some(Id(1));
		state.revision += 1;
		banner_frame(&ctx, &mut view, &mut state, vec![], false);
		assert_eq!(
			view.highlighted.map(|(id, _)| id),
			Some(Id(1)),
			"the later jump is revealed as itself"
		);

		// Nothing in the channel was read yet, so the unread jump pages from zero.
		let mut state = newest_page();
		state
			.apply_read_state(client_core::read_state::Event::Snapshot {
				entries: Some(vec![(Id(20), None, 0)]),
				version: None,
				partial: false,
			})
			.unwrap();
		let mut view = TimelineView::default();
		banner_frame(&ctx, &mut view, &mut state, vec![], false);
		assert!(state.can_jump_unread());
		view.browse_away();
		let Some(client_core::Command::History {
			request,
			after: Some(Id(0)),
			..
		}) = state.open_unread()
		else {
			panic!("the unread page is requested from zero");
		};
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::History {
				channel: Id(20),
				request,
				older: false,
				messages: (1..=50).map(text_message).collect(),
			},
		});
		settle_jump(&ctx, &mut view, &mut state);
		assert_eq!(
			view.highlighted.map(|(id, _)| id),
			Some(Id(1)),
			"the unread jump is revealed as itself"
		);
	}
	/// Checks that the hidden-blocked-messages tweak leaves a blocked author's thread starter out
	/// of the rows, as it does their ordinary messages, and that it returns without the tweak.
	#[test]
	fn hidden_blocked_messages_tweak_leaves_out_a_blocked_thread_starter() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut state = test_support::chat_demo_state();
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		let (thread, parent) = state
			.channels
			.iter()
			.find(|c| {
				matches!(c.kind, 10..=12)
					&& c.parent_id
						.and_then(|id| state.channel(id))
						.is_some_and(|p| matches!(p.kind, 0 | 5))
			})
			.map(|c| (c.id, c.parent_id.unwrap()))
			.expect("fixture thread under a text channel");
		state.select(thread);
		state
			.timeline
			.insert(test_support::message(thread.0 + 10, thread), false, false)
			.unwrap();
		state.history_pending = false;
		state.freshness = model::Freshness::Fresh;
		state.older_exhausted = true;
		let Some(client_core::Command::ThreadStarter { request, .. }) =
			state.request_thread_starter()
		else {
			panic!("thread requests its starter");
		};
		let mut starter = test_support::message(thread.0, parent);
		starter.author.id = Id(777);
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::ThreadStarter {
				thread,
				request,
				result: Ok(starter),
			},
		});
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::UserAction(client_core::user_actions::Event::Relationship {
				user: Id(777),
				blocked: true,
			}),
		});
		let mut view = TimelineView::default();
		let mut avatars = crate::avatars::Avatars::default();
		let mut rows = |view: &mut TimelineView, state: &mut State, hide: bool| {
			for _ in 0..4 {
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(900.0, 1400.0),
						)),
						..Default::default()
					},
					|ui| {
						crate::interface_tweaks::publish(
							ui.ctx(),
							&std::sync::Arc::new(
								hide.then_some(extensions::InterfaceTweak::HiddenBlockedMessages)
									.into_iter()
									.collect(),
							),
						);
						view.show(
							ui,
							state,
							&mut None,
							&mut None,
							(
								&mut avatars,
								&mut crate::profiles::ProfileSession::default(),
							),
							None,
						);
					},
				);
				output.drop_without_applying_deltas();
			}
			view.rows.iter().map(|(id, _)| *id).collect::<Vec<_>>()
		};
		assert!(rows(&mut view, &mut state, false).contains(&thread));
		assert_eq!(view.starter_row, Some(thread));
		let hidden = rows(&mut view, &mut state, true);
		assert!(
			!hidden.contains(&thread),
			"blocked starter left out: {hidden:?}"
		);
		assert_eq!(view.starter_row, None);
		assert!(hidden.contains(&Id(thread.0 + 10)), "other rows stay");
		// Turning the tweak off on the same view brings the starter back.
		let shown = rows(&mut view, &mut state, false);
		assert!(shown.contains(&thread), "starter restored: {shown:?}");
		assert_eq!(view.starter_row, Some(thread));
		assert!(shown.contains(&Id(thread.0 + 10)));
	}
	#[test]
	fn thread_card_fits_its_preview_and_is_bounded_by_the_chat_width() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let state = test_support::demo_state();
		let mut avatars = crate::avatars::Avatars::default();
		let reply = test_support::message(31, Id(28));
		let mut layout = |width, text: &str| {
			let mut size = egui::Vec2::ZERO;
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(width, 160.0),
					)),
					..Default::default()
				},
				|ui| {
					let colors = crate::design::palette(ui);
					let (card, _) = thread_card(
						ui,
						&state,
						&mut avatars,
						ThreadCard {
							name: Some("Introductions"),
							count: Some(4),
							last: Some(&reply),
							text: Some(text),
							latest: Some(Id(1_547_722_335_191_040_000)),
						},
						&colors,
					);
					size = card.rect.size();
				},
			);
			output.drop_without_applying_deltas();
			size
		};
		let short = layout(900.0, "Hello");
		let long = "A longer synthetic preview for the inline thread card. ".repeat(5);
		let wide = layout(900.0, &long);
		let narrow = layout(230.0, &long);
		assert!(short.x < wide.x && wide.x <= 900.0);
		assert!(narrow.x <= 230.0 && narrow.x < wide.x);
		assert_eq!(short.y, narrow.y);
	}

	#[test]
	fn an_unloaded_thread_starter_offers_its_thread_card() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		ctx.enable_accesskit();
		let mut state = test_support::chat_demo_state();
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		let parent = state
			.channels
			.iter()
			.find(|c| c.id == Id(20))
			.map(|c| c.id)
			.expect("fixture text channel");
		state.select(parent);
		state.timeline.clear();
		// The service flags one message as a thread's starter, but the session never loaded
		// that thread (a private thread the account can view without being a member).
		let thread = Id(1_700_000_000_000_000_000);
		assert!(state.channel(thread).is_none());
		let mut starter = test_support::message(thread.0, parent);
		starter.flags = model::HAS_THREAD;
		starter.content = "The private thread starter".into();
		let starter_id = starter.id;
		let ordinary = test_support::message(thread.0 + 1, parent);
		for message in [starter, ordinary] {
			state.timeline.insert(message, false, false).unwrap();
		}
		state.history_pending = false;
		state.freshness = model::Freshness::Fresh;
		state.older_exhausted = true;
		let mut view = TimelineView::default();
		let mut avatars = crate::avatars::Avatars::default();
		let mut painted = vec![];
		for _ in 0..4 {
			painted.clear();
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 1400.0),
					)),
					..Default::default()
				},
				|ui| {
					view.show(
						ui,
						&mut state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					);
				},
			);
			for shape in &output.shapes {
				painted_labels(&shape.shape, &mut painted);
			}
			output.drop_without_applying_deltas();
		}
		// Only the flagged starter offers its thread, and the card is its own click target: the
		// "View thread" button and the generic "Thread" label are both gone.
		assert_eq!(view.thread_preview_request, Some(starter_id));
		assert!(
			!painted.iter().any(|text| text == "View thread ›"),
			"the card itself opens the thread: {painted:?}"
		);
		assert!(
			!painted.iter().any(|text| text == "Thread"),
			"an unknown thread name is left out instead of invented: {painted:?}"
		);

		// The bounded read fills the card: the thread's name and count, then its last author,
		// reply and relative time.
		let mut reply = test_support::message(thread.0 + 2, thread);
		reply.content = "The latest reply in this thread".into();
		let client_core::Command::ThreadPreview {
			thread: requested,
			request,
			..
		} = state
			.request_thread_preview(starter_id)
			.expect("the visible card admits one preview read")
		else {
			panic!("ThreadPreview")
		};
		assert_eq!(requested, thread);
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::ThreadPreview {
				thread,
				request,
				result: Ok(client_core::thread_previews::Loaded {
					channel: Some(model::Channel {
						user_limit: None,
						bitrate: None,
						slowmode: 0,
						id: thread,
						guild: Some(Id(10)),
						parent_id: Some(parent),
						kind: 12,
						position: 0,
						name: "Synthetic private thread".into(),
						recipients: vec![],
						last_message: Some(reply.id),
						member_list_id: None,
						tags: None,
						message_count: Some(3),
						icon: None,
						owner: None,
					}),
					last: Some(reply),
				}),
			},
		});
		view.thread_preview_request = None;
		painted.clear();
		let mut accessible = Vec::new();
		for _ in 0..2 {
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 1400.0),
					)),
					..Default::default()
				},
				|ui| {
					view.show(
						ui,
						&mut state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					);
				},
			);
			for shape in &output.shapes {
				painted_labels(&shape.shape, &mut painted);
			}
			if let Some(update) = output.platform_output.accesskit_update.as_ref() {
				accessible.extend(
					update
						.nodes
						.iter()
						.filter_map(|(_, node)| node.label().map(str::to_owned)),
				);
			}
			output.drop_without_applying_deltas();
		}
		let count = format!("{} ›", thread_count(3));
		for label in [
			"Synthetic private thread",
			count.as_str(),
			"You (synthetic)",
			"The latest reply in this thread",
		] {
			assert!(
				painted.iter().any(|text| text == label),
				"missing {label}: {painted:?}"
			);
		}
		// Painted text has no accessible node of its own, so the card names every part.
		assert!(
			accessible.iter().any(|label| {
				label.contains("Synthetic private thread")
					&& label.contains(&thread_count(3))
					&& label.contains("You (synthetic): The latest reply in this thread")
			}),
			"the card names its name, count, author and preview: {accessible:?}"
		);
		assert!(
			view.thread_preview_request.is_none(),
			"a trusted preview is not read again: {painted:?}"
		);
	}
	#[test]
	fn a_thread_preview_names_mentions_hides_spoilers_and_falls_back_to_what_a_message_carries() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let state = test_support::demo_state();
		let mut formatted = FormatCache::default();
		let mut message = text_message(7);
		message.content = "  first line\nsecond line  ".into();
		let text = |message: &Message, formatted: &mut FormatCache| {
			let mut text = None;
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(800.0, 600.0),
					)),
					..Default::default()
				},
				|ui| {
					text = Some(thread_preview_text(ui, &state, formatted, Id(20), message));
				},
			);
			output.drop_without_applying_deltas();
			text.unwrap()
		};
		assert_eq!(text(&message, &mut formatted), "first line second line");

		// A service row uses its summary, so its card is not blank.
		message.kind = 18;
		message.content = "Synthetic thread".into();
		let preview = text(&message, &mut formatted);
		assert!(preview.contains("started a thread"), "{preview}");
		message.kind = 0;

		// A mention names its author instead of the raw token.
		message.content = "Hi <@9>".into();
		message.mentions = vec![model::User {
			id: Id(9),
			name: "Synthetic".into(),
			avatar: None,
			webhook: false,
			kind: Default::default(),
			discriminator: 0,
			username: None,
			primary_guild: None,
			cosmetics: None,
		}];
		let preview = text(&message, &mut formatted);
		assert!(
			preview.contains("Synthetic") && !preview.contains('<'),
			"{preview}"
		);

		// A card cannot reveal a spoiler, so it only says there is one.
		message.content = "A ||private ending|| Z".into();
		message.mentions.clear();
		assert_eq!(text(&message, &mut formatted), "Spoiler");

		// The concealment can live in an embed instead of the message text.
		message.content.clear();
		message.embeds = vec![model::Embed {
			title: Some("||the ending||".into()),
			..Default::default()
		}];
		assert_eq!(text(&message, &mut formatted), "Spoiler");
		message.embeds.clear();

		message.content.clear();
		message.attachments = vec![model::Attachment {
			id: Id(8),
			filename: "synthetic.png".into(),
			description: None,
			content_type: None,
			size: 1,
			media: Default::default(),
			spoiler: false,
			duration_ms: None,
			waveform: vec![],
		}];
		assert_eq!(text(&message, &mut formatted), "synthetic.png");
	}
	#[test]
	fn join_and_boost_notices_use_less_space_than_other_system_rows() {
		let mut state = test_support::system_demo_state();
		let channel = state.selected.unwrap();
		state.timeline.clear();
		for (id, kind) in [(1, 0), (2, 6), (3, 7), (4, 8), (5, 11)] {
			let mut message = text_message(id);
			message.channel = channel;
			message.kind = kind;
			message.unsupported = kind != 0;
			if message.unsupported {
				message.content.clear();
			}
			state.timeline.insert(message, false, false).unwrap();
		}
		let ctx = egui::Context::default();
		ctx.all_styles_mut(|style| style.spacing.interact_size.y = 32.0);
		let mut view = TimelineView::default();
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(800.0, 600.0),
				)),
				..Default::default()
			},
			|ui| {
				view.show(
					ui,
					&mut state,
					&mut None,
					&mut None,
					(
						&mut crate::avatars::Avatars::default(),
						&mut crate::profiles::ProfileSession::default(),
					),
					None,
				);
			},
		);
		output.drop_without_applying_deltas();
		let pin_notice = view.heights[&Id(2)].1;
		for id in [Id(3), Id(4), Id(5)] {
			assert!(view.heights[&id].1 < pin_notice);
		}
	}

	#[test]
	fn grouping_respects_dates_replies_unread_and_five_minute_gaps() {
		let mut first = text_message(1);
		let mut next = text_message((60_000 << 22) | 1);
		assert_eq!(timestamp(first.id).date().to_string(), "2015-01-01");
		assert!(grouped(Some(&first), &next, None));
		let original_key = layout_key(&next);
		next.author.kind = model::AccountKind::Bot;
		assert!(!grouped(Some(&first), &next, None));
		assert_ne!(original_key, layout_key(&next));
		next.author.kind = model::AccountKind::Human;
		// A tag arriving after a cache restore widens compact names, so cached heights go stale.
		next.author.primary_guild = Some(Box::new(model::ClanTag {
			guild: Id(10),
			tag: "SPDY".into(),
			badge: None,
		}));
		assert_ne!(original_key, layout_key(&next));
		next.author.primary_guild = None;
		// A proxy webhook keeps one ID for every sender, so only name and avatar tell them apart.
		first.author.webhook = true;
		next.author.webhook = true;
		assert!(grouped(Some(&first), &next, None));
		next.author.name = "Another proxied sender".into();
		assert!(!grouped(Some(&first), &next, None));
		next.author.name = first.author.name.clone();
		next.author.avatar = Some("another-proxied-avatar".into());
		assert!(!grouped(Some(&first), &next, None));
		first.author.webhook = false;
		next.author.webhook = false;
		// A person's name or avatar change never splits their own run.
		assert!(grouped(Some(&first), &next, None));
		next.author.avatar = first.author.avatar.clone();
		next.edited = true;
		assert!(grouped(Some(&first), &next, None));
		next.edited = false;
		assert!(!grouped(Some(&first), &next, Some(next.id)));
		let idle = State::default();
		assert_ne!(
			row_key(
				&next,
				RowGrouping::new(Some(&first), &next, None, false),
				None,
				&idle
			),
			row_key(&next, RowGrouping::FIRST, None, &idle)
		);
		next.reply_to = Some(first.id);
		assert!(!grouped(Some(&first), &next, None));
		next.reply_to = None;
		first.id = Id(995 << 22);
		next.id = Id(299_999 << 22);
		assert!(grouped(Some(&first), &next, None));
		next.id = Id(300_001 << 22);
		assert!(!grouped(Some(&first), &next, None));
		first.id = Id(86_340_000 << 22);
		next.id = Id(86_400_000 << 22);
		assert!(!grouped(Some(&first), &next, None));
		assert_eq!(timestamp(Id(u64::MAX)).year(), 2154);
	}

	fn grouped(previous: Option<&Message>, message: &Message, boundary: Option<Id>) -> bool {
		let starts_day = previous
			.is_none_or(|previous| timestamp(previous.id).date() != timestamp(message.id).date());
		RowGrouping::new(previous, message, boundary, starts_day).grouped
	}
	#[test]
	fn unsupported_message_fallback_only_requests_confirmation() {
		fn button(shape: &egui::Shape) -> Option<egui::Rect> {
			match shape {
				egui::Shape::Text(t) if t.galley.job.text == "Open in Discord" => {
					Some(t.galley.rect.translate(t.pos.to_vec2()))
				}
				egui::Shape::Vec(shapes) => shapes.iter().find_map(button),
				_ => None,
			}
		}
		let mut state = test_support::demo_state();
		let channel = state
			.channels
			.iter()
			.find(|c| Some(c.id) == state.selected)
			.unwrap()
			.clone();
		let mut message = text_message(42);
		message.channel = channel.id;
		message.unsupported = true;
		state.timeline.clear();
		state.timeline.insert(message, false, false).unwrap();
		for allowed in [true, false] {
			if !allowed {
				state.channels.clear();
			}
			let ctx = egui::Context::default();
			let mut view = TimelineView::default();
			let mut avatars = crate::avatars::Avatars::default();
			let mut render = |view: &mut TimelineView, events| {
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(360.0, 600.0),
						)),
						events,
						..Default::default()
					},
					|ui| {
						view.show(
							ui,
							&mut state,
							&mut None,
							&mut None,
							(
								&mut avatars,
								&mut crate::profiles::ProfileSession::default(),
							),
							None,
						)
					},
				);
				assert!(
					output
						.platform_output
						.commands
						.iter()
						.all(|command| matches!(
							command,
							egui::OutputCommand::TextSelectionSettled(_)
						))
				);
				let rect = output.shapes.iter().find_map(|s| button(&s.shape));
				output.drop_without_applying_deltas();
				rect
			};
			for _ in 0..3 {
				render(&mut view, vec![]);
			}
			let point = render(&mut view, vec![])
				.expect("Unsupported message has a fallback")
				.center();
			assert!(view.opening.is_none());
			for pressed in [true, false] {
				render(
					&mut view,
					vec![
						egui::Event::PointerMoved(point),
						egui::Event::PointerButton {
							pos: point,
							button: egui::PointerButton::Primary,
							pressed,
							modifiers: egui::Modifiers::NONE,
						},
					],
				);
			}
			assert_eq!(
				view.browser_opening,
				if allowed {
					discord_url(&channel, Some(Id(42)))
				} else {
					None
				}
			);
		}
	}

	#[test]
	fn extra_content_markers_update_layout_and_keep_supported_text() {
		fn collect(shape: &egui::Shape, texts: &mut Vec<(String, egui::Rect)>) {
			match shape {
				egui::Shape::Text(t) => texts.push((
					t.galley.job.text.clone(),
					t.galley.rect.translate(t.pos.to_vec2()),
				)),
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						collect(shape, texts);
					}
				}
				_ => {}
			}
		}
		let mut state = test_support::demo_state();
		state.read_state.reset();
		let channel = state
			.channels
			.iter()
			.find(|c| Some(c.id) == state.selected)
			.unwrap()
			.clone();
		let mut message = text_message(42);
		message.channel = channel.id;
		message.content = "Supported text remains".into();
		let plain_key = layout_key(&message);
		let ctx = egui::Context::default();
		let mut view = TimelineView::default();
		let mut avatars = crate::avatars::Avatars::default();
		let mut render = |view: &mut TimelineView, state: &mut State, events| {
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(380.0, 650.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					view.show(
						ui,
						state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					)
				},
			);
			assert!(
				output.platform_output.commands.is_empty(),
				"Markers only offer explicit external confirmation"
			);
			let mut texts = vec![];
			for shape in &output.shapes {
				collect(&shape.shape, &mut texts);
			}
			output.drop_without_applying_deltas();
			texts
		};
		let all = model::ExtraContent {
			poll: true,
			sticker_items: true,
			stickers: true,
			components: true,
			components_v2: true,
		};
		let mut full_height = None;
		for extra in [
			all,
			model::ExtraContent {
				sticker_items: true,
				..Default::default()
			},
			model::ExtraContent {
				stickers: true,
				..Default::default()
			},
			model::ExtraContent {
				components_v2: true,
				..Default::default()
			},
			model::ExtraContent::default(),
		] {
			message.extra_content = extra;
			assert_eq!(layout_key(&message) == plain_key, !extra.any());
			let mut previous = message.clone();
			previous.id = Id(41);
			assert_eq!(grouped(Some(&previous), &message, None), !extra.any());
			state.timeline.clear();
			state
				.timeline
				.insert(message.clone(), false, false)
				.unwrap();
			state.revision += 1;
			for _ in 0..3 {
				render(&mut view, &mut state, vec![]);
			}
			let texts = render(&mut view, &mut state, vec![]);
			assert!(
				texts
					.iter()
					.any(|(text, _)| text.trim_end() == "Supported text remains")
			);
			for (label, present) in [
				("Poll · Preview unavailable", extra.poll),
				(
					"Sticker · Preview unavailable",
					extra.sticker_items || extra.stickers,
				),
				(
					"Components · Preview unavailable",
					extra.components || extra.components_v2,
				),
				("Open in Discord", extra.any()),
			] {
				assert_eq!(
					texts.iter().filter(|(text, _)| text == label).count(),
					usize::from(present),
					"{label}"
				);
			}
			assert!(
				!texts
					.iter()
					.any(|(text, _)| text == "System content · Preview unavailable")
			);
			assert!(view.opening.is_none());
			if extra == all {
				full_height = Some(view.heights[&message.id].1);
				let point = texts
					.iter()
					.find(|(text, _)| text == "Open in Discord")
					.unwrap()
					.1
					.center();
				for pressed in [true, false] {
					render(
						&mut view,
						&mut state,
						vec![
							egui::Event::PointerMoved(point),
							egui::Event::PointerButton {
								pos: point,
								button: egui::PointerButton::Primary,
								pressed,
								modifiers: egui::Modifiers::NONE,
							},
						],
					);
				}
				assert_eq!(
					view.browser_opening,
					discord_url(&channel, Some(message.id))
				);
				view.browser_opening = None;
			}
			if !extra.any() {
				assert!(
					view.heights[&message.id].1 < full_height.unwrap(),
					"Removing marker-only metadata must shrink the row"
				);
			}
		}
	}

	#[test]
	fn quick_reactions_shift_actions_and_double_click_use_existing_paths() {
		fn texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
			match shape {
				egui::Shape::Text(t) => out.push((
					t.galley.job.text.clone(),
					t.galley.rect.translate(t.pos.to_vec2()),
				)),
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						texts(shape, out);
					}
				}
				_ => {}
			}
		}
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut state = test_support::demo_state();
		state.timeline.clear();
		state.read_state.reset();
		let id = Id(60_000 << 22);
		let mut message = text_message(id.0);
		message.content = "Short".into();
		state.user = Some(message.author.clone());
		state.timeline.insert(message, false, false).unwrap();
		let mut view = TimelineView {
			quick_reactions: Some(["🚀", "👍", "❤️"]),
			double_click_reaction: Some("🎉"),
			..Default::default()
		};
		let mut avatars = crate::avatars::Avatars::default();
		let clock = std::cell::Cell::new(0.0);
		let mut render = |view: &mut TimelineView,
		                  state: &mut State,
		                  mut events: Vec<egui::Event>,
		                  modifiers: egui::Modifiers| {
			events.insert(0, egui::Event::ModifiersChanged(modifiers));
			let output = ctx.run_ui(
				egui::RawInput {
					focused: true,
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 600.0),
					)),
					time: Some(clock.replace(clock.get() + 1.0 / 60.0)),
					events,
					..Default::default()
				},
				|ui| {
					view.show(
						ui,
						state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					)
				},
			);
			let mut painted = vec![];
			for shape in &output.shapes {
				texts(&shape.shape, &mut painted);
			}
			let copied: Vec<String> = output
				.platform_output
				.commands
				.iter()
				.filter_map(|command| match command {
					egui::OutputCommand::CopyText(text) => Some(text.clone()),
					_ => None,
				})
				.collect();
			output.drop_without_applying_deltas();
			(painted, copied)
		};
		let click = |pos: egui::Pos2, modifiers: egui::Modifiers| {
			[true, false].map(|pressed| {
				vec![
					egui::Event::PointerMoved(pos),
					egui::Event::PointerButton {
						pos,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers,
					},
				]
			})
		};
		let none = egui::Modifiers::NONE;
		for _ in 0..5 {
			render(&mut view, &mut state, vec![], none);
		}
		let (idle, _) = render(&mut view, &mut state, vec![], none);
		let text = idle.iter().find(|(t, _)| t == "Short").unwrap().1;
		render(
			&mut view,
			&mut state,
			vec![egui::Event::PointerMoved(text.center())],
			none,
		);
		let toolbar = view.toolbar.unwrap().1;
		assert_eq!(toolbar.width(), 240.0);
		// The first quick reaction toggles through the shared reaction path.
		for events in click(toolbar.left_center() + egui::vec2(14.0, 0.0), none) {
			render(&mut view, &mut state, events, none);
		}
		let rocket = model::ReactionEmoji {
			id: None,
			name: Some("🚀".into()),
		};
		assert_eq!(view.reaction.take(), Some((id, Some(rocket.clone()))));
		assert_eq!(view.quick_reaction_used.take(), Some("🚀"));

		// Translate follows the three quick reactions and precedes Add Reaction.
		for events in click(toolbar.left_center() + egui::vec2(104.0, 0.0), none) {
			render(&mut view, &mut state, events, none);
		}
		let translate = view.browser_opening.take().expect("translation proposal");
		let translate = url::Url::parse(&translate).unwrap();
		assert_eq!(translate.host_str(), Some("translate.google.com"));
		assert!(
			translate
				.query_pairs()
				.any(|(key, value)| key == "text" && value == "Short")
		);

		// Shift hides quick reactions and More, adds direct utilities, and keeps Delete last.
		let shift = egui::Modifiers::SHIFT;
		render(
			&mut view,
			&mut state,
			vec![egui::Event::PointerMoved(text.center())],
			shift,
		);
		let toolbar = view.toolbar.unwrap().1;
		// This fixture grants link/edit/forward/delete, but not optional pin/mark-unread actions.
		assert_eq!(toolbar.width(), 240.0);
		let mut copied = vec![];
		for events in click(toolbar.left_center() + egui::vec2(14.0, 0.0), shift) {
			copied.extend(render(&mut view, &mut state, events, shift).1);
		}
		assert_eq!(copied, [id.to_string()]);
		for events in click(toolbar.left_center() + egui::vec2(44.0, 0.0), shift) {
			copied.extend(render(&mut view, &mut state, events, shift).1);
		}
		assert_eq!(
			copied,
			[
				id.to_string(),
				discord_url(state.channel(Id(20)).unwrap(), Some(id)).unwrap()
			]
		);
		for events in click(toolbar.right_center() - egui::vec2(14.0, 0.0), shift) {
			render(&mut view, &mut state, events, shift);
		}
		assert_eq!(view.quick_delete.take(), Some((Id(20), id)));
		render(&mut view, &mut state, vec![egui::Event::PointerGone], none);

		// Double-clicking text selects a word; beside it the independent preset toggles.
		for (pos, reacts) in [
			(text.center(), false),
			(egui::pos2(450.0, text.center().y), true),
		] {
			// Let the multi-click window lapse so this pair counts as a double click.
			clock.set(clock.get() + 2.0);
			for _ in 0..2 {
				for events in click(pos, none) {
					render(&mut view, &mut state, events, none);
				}
			}
			assert_eq!(
				view.reaction.take(),
				reacts.then(|| (
					id,
					Some(model::ReactionEmoji {
						id: None,
						name: Some("🎉".into())
					})
				)),
				"{pos:?}"
			);
			render(&mut view, &mut state, vec![egui::Event::PointerGone], none);
		}

		// Shift hides More, but the focused row still opens its full menu from the keyboard.
		view = TimelineView::default();
		for _ in 0..5 {
			render(&mut view, &mut state, vec![], none);
		}
		egui::Popup::close_all(&ctx);
		let menu_id = egui::Id::unique(("message-menu", state.generation, id));
		render(
			&mut view,
			&mut state,
			vec![egui::Event::PointerMoved(text.center())],
			none,
		);
		for pressed in [true, false] {
			render(
				&mut view,
				&mut state,
				vec![egui::Event::Key {
					key: egui::Key::F10,
					physical_key: None,
					pressed,
					repeat: false,
					modifiers: shift,
				}],
				shift,
			);
		}
		assert!(egui::Popup::is_id_open(&ctx, menu_id));
		let (menu_items, _) = render(&mut view, &mut state, vec![], shift);
		assert!(
			menu_items
				.iter()
				.any(|(text, _)| text == &crate::i18n::translate("message-menu-copy")),
			"the focused row anchor must actually paint menu content: {menu_items:?}"
		);
		// Releasing Shift brings More back, but the open menu stays on the row.
		let anchored = ctx.memory(|memory| memory.area_rect(menu_id));
		render(&mut view, &mut state, vec![], none);
		render(&mut view, &mut state, vec![], none);
		assert!(egui::Popup::is_id_open(&ctx, menu_id));
		assert_eq!(ctx.memory(|memory| memory.area_rect(menu_id)), anchored);
	}
	#[test]
	fn translation_urls_include_encoded_text_and_fit_native_external_link_limits() {
		let mut short = text_message(42);
		short.content = "hola".into();
		assert!(!translation_url(&short).expect("short text fits").1);
		for content in ["x".repeat(4000), "🦀".repeat(1000)] {
			let mut message = text_message(42);
			message.content = content;
			let (target, truncated) = translation_url(&message).expect("some text should fit");
			assert!(truncated, "a shortened translation must be disclosed");
			assert!(target.len() <= 2048, "{} bytes", target.len());
			let target = url::Url::parse(&target).unwrap();
			assert!(
				target
					.query_pairs()
					.any(|(key, value)| { key == "text" && value.chars().next().is_some() })
			);
		}
	}

	#[test]
	fn reply_target_browsing_waits_for_success_and_explicit_latest_before_acknowledging() {
		fn collect(shape: &egui::Shape, labels: &mut Vec<(String, egui::Rect)>) {
			match shape {
				egui::Shape::Text(text) => labels.push((
					text.galley.job.text.clone(),
					text.galley.rect.translate(text.pos.to_vec2()),
				)),
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						collect(shape, labels);
					}
				}
				_ => {}
			}
		}
		for (found, width) in [(true, 900.0), (false, 360.0)] {
			let ctx = egui::Context::default();
			let mut state = State {
				auth: client_core::auth::AuthState::Authenticated,
				gateway_connected: true,
				freshness: model::Freshness::Loading,
				history_pending: true,
				selected: Some(Id(20)),
				search_target: Some(Id(19)),
				channels: vec![model::Channel {
					user_limit: None,
					bitrate: None,
					slowmode: 0,
					id: Id(20),
					guild: None,
					parent_id: None,
					position: 0,
					name: "Synthetic reply conversation".into(),
					kind: 1,
					recipients: vec![],
					member_list_id: None,
					tags: None,
					message_count: None,
					icon: None,
					last_message: Some(Id(20)),
					owner: None,
				}],
				..Default::default()
			};
			state
				.timeline
				.insert(text_message(20), false, false)
				.unwrap();
			if found {
				state
					.timeline
					.insert(text_message(19), false, false)
					.unwrap();
			}
			let mut view = TimelineView::default();
			let mut avatars = crate::avatars::Avatars::default();
			let mut frame = |view: &mut TimelineView, state: &mut State, events| {
				let output = ctx.run_ui(
					egui::RawInput {
						focused: true,
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(width, 600.0),
						)),
						events,
						..Default::default()
					},
					|ui| {
						view.show(
							ui,
							state,
							&mut None,
							&mut None,
							(
								&mut avatars,
								&mut crate::profiles::ProfileSession::default(),
							),
							None,
						)
					},
				);
				assert!(
					output
						.platform_output
						.commands
						.iter()
						.all(|command| matches!(
							command,
							egui::OutputCommand::TextSelectionSettled(_)
						)),
					"{:?}",
					output.platform_output.commands
				);
				let mut labels = vec![];
				for shape in &output.shapes {
					collect(&shape.shape, &mut labels);
				}
				output.drop_without_applying_deltas();
				labels
			};
			for _ in 0..3 {
				frame(&mut view, &mut state, vec![]);
			}
			assert_eq!(state.search_target, Some(Id(19)));
			assert!(view.mark_read.is_none());
			state.freshness = model::Freshness::Stale;
			assert!(view.highlighted.is_none());
			state.history_pending = false;
			state.status = "Synthetic history failure";
			frame(&mut view, &mut state, vec![]);
			assert_eq!(state.status, "Synthetic history failure");
			assert_eq!(state.search_target, Some(Id(19)));
			assert!(view.mark_read.is_none());
			state.freshness = model::Freshness::Fresh;
			state.revision += 1;
			for _ in 0..3 {
				frame(&mut view, &mut state, vec![]);
			}
			assert!(state.search_target.is_none());
			assert_eq!(view.highlighted.map(|(id, _)| id), found.then_some(Id(19)));
			if let Some((_, until)) = &mut view.highlighted {
				*until = -1.0;
			}
			frame(&mut view, &mut state, vec![]);
			assert!(view.highlighted.is_none());
			assert!(view.target_browsing && !view.following);
			assert!(view.mark_read.is_none());
			if !found {
				assert!(state.status.starts_with("Message was not returned"));
			}
			// The whole page fits onscreen, but only an explicit latest action resumes auto-read.
			frame(&mut view, &mut state, vec![]);
			let pos = view
				.present_control
				.expect("jump to present control")
				.center();
			for pressed in [true, false] {
				frame(
					&mut view,
					&mut state,
					vec![
						egui::Event::PointerMoved(pos),
						egui::Event::PointerButton {
							pos,
							button: egui::PointerButton::Primary,
							pressed,
							modifiers: egui::Modifiers::NONE,
						},
					],
				);
			}
			frame(&mut view, &mut state, vec![]);
			assert!(!view.target_browsing);
			assert_eq!(view.mark_read.take(), Some(Id(20)));
		}
	}

	fn unread_servers() -> State {
		use model::permissions as p;
		let channels = [(10, 1), (11, 1), (20, 2)]
			.into_iter()
			.map(|(id, guild)| model::Channel {
				user_limit: None,
				bitrate: None,
				slowmode: 0,
				id: Id(id),
				guild: Some(Id(guild)),
				parent_id: None,
				position: id as i32,
				name: format!("synthetic-{id}"),
				kind: 0,
				recipients: vec![],
				member_list_id: None,
				tags: None,
				message_count: None,
				icon: None,
				last_message: None,
				owner: None,
			})
			.collect::<Vec<_>>();
		let permission_channels = channels
			.iter()
			.filter_map(|channel| {
				channel.guild.map(|guild| p::Channel {
					id: channel.id,
					guild,
					overwrites: Some(vec![]),
				})
			})
			.collect();
		let mut state = State {
			auth: client_core::auth::AuthState::Authenticated,
			gateway_connected: true,
			user: Some(model::User {
				id: Id(999),
				name: "Synthetic".into(),
				avatar: None,
				webhook: false,
				kind: Default::default(),
				discriminator: 0,
				username: None,
				primary_guild: None,
				cosmetics: None,
			}),
			guilds: [1, 2]
				.into_iter()
				.map(|id| model::Guild {
					banner: None,
					default_message_notifications: None,
					stickers: None,
					emojis: None,
					id: Id(id),
					premium_tier: None,
					premium_subscription_count: None,
					premium_progress_bar_enabled: None,
					name: format!("Server {id}"),
					icon: None,
				})
				.collect(),
			channels,
			..State::default()
		};
		state
			.permissions
			.replace(p::Snapshot {
				guilds: (1..=2)
					.map(|id| p::Guild {
						id: Id(id),
						owner: Some(Id(999)),
						member: Some(p::Member {
							roles: vec![],
							timeout_until: None,
						}),
						roles: Some(vec![p::Role {
							id: Id(id),
							name: String::new(),
							color: 0,
							secondary_color: None,
							tertiary_color: None,
							position: 0,
							hoist: false,
							managed: false,
							bits: p::VIEW_CHANNEL | p::READ_MESSAGE_HISTORY,
						}]),
					})
					.collect(),
				channels: permission_channels,
			})
			.unwrap();
		state
			.apply_read_state(client_core::read_state::Event::Snapshot {
				entries: Some(vec![
					(Id(10), Some(Id(1)), 0),
					(Id(11), Some(Id(1)), 0),
					(Id(20), Some(Id(1)), 0),
				]),
				version: Some(1),
				partial: false,
			})
			.unwrap();
		state
	}

	fn deliver_unread(state: &mut State, channel: Id, latest: u64) {
		assert_eq!(state.selected, Some(channel));
		assert!(state.history_pending);
		let messages = [latest - 1, latest]
			.into_iter()
			.map(|id| {
				let mut message = test_support::message(id, channel);
				message.content = "Synthetic tall unread row\n\n".repeat(40);
				message
			})
			.collect();
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::History {
				channel,
				request: state.request,
				older: false,
				messages,
			},
		});
		assert_eq!(state.freshness, model::Freshness::Fresh);
		assert_eq!(state.unread(channel), Some(true));
	}

	fn settle_banner(
		ctx: &egui::Context,
		view: &mut TimelineView,
		state: &mut State,
	) -> Vec<(String, egui::Rect)> {
		let mut labels = vec![];
		for _ in 0..4 {
			labels = banner_frame(ctx, view, state, vec![], false);
		}
		labels
	}

	fn expect_read_on_open(view: &mut TimelineView, latest: u64, step: &str) {
		assert!(
			!view.hold_read_ack && view.following,
			"{step}: hold={} following={}",
			view.hold_read_ack,
			view.following
		);
		assert_eq!(
			view.mark_read.take(),
			Some(Id(latest)),
			"{step} did not acknowledge the conversation it opened"
		);
	}

	#[test]
	fn server_and_channel_switches_read_each_unread_conversation_on_open() {
		let ctx = egui::Context::default();
		let mut state = unread_servers();
		let mut view = TimelineView::default();

		assert!(matches!(
			state.select(Id(10)),
			Some(client_core::Command::History { .. })
		));
		deliver_unread(&mut state, Id(10), 101);
		settle_banner(&ctx, &mut view, &mut state);
		expect_read_on_open(&mut view, 101, "channel open");

		assert!(matches!(
			state.select(Id(11)),
			Some(client_core::Command::History { .. })
		));
		deliver_unread(&mut state, Id(11), 201);
		settle_banner(&ctx, &mut view, &mut state);
		expect_read_on_open(&mut view, 201, "channel switch");

		// An untouched return reopens without a request; new activity makes it unread again.
		live_message(&mut state, Id(10), 102);
		assert!(matches!(
			state.select(Id(10)),
			Some(client_core::Command::History { .. })
		));
		deliver_unread(&mut state, Id(10), 103);
		settle_banner(&ctx, &mut view, &mut state);
		expect_read_on_open(&mut view, 103, "channel return");

		assert!(matches!(
			state.select_guild(Id(2)),
			Some(client_core::Command::History {
				channel: Id(20),
				..
			})
		));
		deliver_unread(&mut state, Id(20), 301);
		settle_banner(&ctx, &mut view, &mut state);
		expect_read_on_open(&mut view, 301, "server open");

		live_message(&mut state, Id(10), 104);
		assert!(matches!(
			state.select_guild(Id(1)),
			Some(client_core::Command::History {
				channel: Id(10),
				..
			})
		));
		deliver_unread(&mut state, Id(10), 105);
		settle_banner(&ctx, &mut view, &mut state);
		expect_read_on_open(&mut view, 105, "server return");
	}

	fn live_message(state: &mut State, channel: Id, id: u64) {
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::Message(test_support::message(id, channel)),
		});
	}

	#[test]
	fn opening_an_unread_thread_reads_it() {
		// The synthetic forum post 27 lives in server 10 under forum 26.
		let mut state = test_support::demo_state();
		state.gateway_connected = true;
		state.auth = client_core::auth::AuthState::Authenticated;
		let thread = Id(27);
		let Some(client_core::Command::History { request, .. }) = state.select(thread) else {
			panic!("thread history requested");
		};
		let latest = 1_542_322_755_993_600_000u64;
		state
			.channels
			.iter_mut()
			.find(|c| c.id == thread)
			.unwrap()
			.last_message = Some(Id(latest));
		let messages = [latest, latest - 1]
			.into_iter()
			.map(|id| {
				let mut message = text_message(id);
				message.channel = thread;
				message
			})
			.collect();
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::History {
				channel: thread,
				request,
				older: false,
				messages,
			},
		});
		state
			.apply_read_state(client_core::read_state::Event::Snapshot {
				entries: Some(vec![(thread, Some(Id(latest - 2)), 0)]),
				version: Some(1),
				partial: false,
			})
			.unwrap();
		assert_eq!(state.unread(thread), Some(true));
		let ctx = egui::Context::default();
		let mut view = TimelineView::default();
		let labels = settle_banner(&ctx, &mut view, &mut state);
		assert!(view.following && !view.hold_read_ack);
		assert_eq!(view.mark_read.take(), Some(Id(latest)));
		assert!(
			!plain(&labels)
				.iter()
				.any(|text| text.contains("new message")),
			"opening the thread left its banner up: {labels:?}"
		);
	}

	#[test]
	fn initial_unread_join_reads_on_arrival() {
		// A marker below the loaded page (10) leaves an unread section above it: the banner's
		// Jump to unread stays the way there. Otherwise opening reads the conversation.
		for (marker, width, dark, kind, older_exhausted) in [
			(Some(Id(10)), 320.0, false, 1, false),
			(Some(Id(10)), 320.0, false, 1, true),
			(None, 900.0, true, 1, true),
			(Some(Id(19)), 900.0, true, 1, false),
		] {
			let mut state = State {
				auth: client_core::auth::AuthState::Authenticated,
				gateway_connected: true,
				freshness: model::Freshness::Fresh,
				older_exhausted,
				selected: Some(Id(20)),
				channels: vec![model::Channel {
					user_limit: None,
					bitrate: None,
					slowmode: 0,
					id: Id(20),
					guild: None,
					parent_id: None,
					position: 0,
					name: "Synthetic unread conversation".into(),
					kind,
					recipients: vec![],
					member_list_id: None,
					tags: None,
					message_count: None,
					icon: None,
					last_message: Some(Id(20)),
					owner: None,
				}],
				..Default::default()
			};
			for id in [19, 20] {
				state
					.timeline
					.insert(text_message(id), false, false)
					.unwrap();
			}
			state
				.apply_read_state(client_core::read_state::Event::Snapshot {
					entries: Some(vec![(Id(20), marker, 0)]),
					version: Some(1),
					partial: false,
				})
				.unwrap();
			let ctx = egui::Context::default();
			ctx.set_visuals(if dark {
				egui::Visuals::dark()
			} else {
				egui::Visuals::light()
			});
			let mut view = TimelineView::default();
			let mut avatars = crate::avatars::Avatars::default();
			let mut frame = |view: &mut TimelineView, state: &mut State, events| {
				let output = ctx.run_ui(
					egui::RawInput {
						focused: true,
						events,
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(width, 600.0),
						)),
						..Default::default()
					},
					|ui| {
						view.show(
							ui,
							state,
							&mut None,
							&mut None,
							(
								&mut avatars,
								&mut crate::profiles::ProfileSession::default(),
							),
							None,
						);
						assert!(ui.min_rect().right() <= ui.max_rect().right() + 1.0);
					},
				);
				assert!(
					output
						.platform_output
						.commands
						.iter()
						.all(|command| matches!(
							command,
							egui::OutputCommand::TextSelectionSettled(_)
						))
				);
				output.drop_without_applying_deltas();
			};
			for _ in 0..3 {
				frame(&mut view, &mut state, vec![]);
			}
			let section_loaded = older_exhausted || marker != Some(Id(10));
			assert!(view.following);
			assert_eq!(
				view.hold_read_ack, !section_loaded,
				"kind {kind} marker {marker:?}"
			);
			assert_eq!(
				view.mark_read.take(),
				section_loaded.then_some(Id(20)),
				"kind {kind} marker {marker:?}: opening reads a loaded unread section"
			);
		}
	}

	#[test]
	fn divider_and_dismissed_banner_stay_put_when_messages_arrive_at_the_live_edge() {
		let mut state = State {
			auth: client_core::auth::AuthState::Authenticated,
			gateway_connected: true,
			freshness: model::Freshness::Fresh,
			older_exhausted: true,
			selected: Some(Id(20)),
			channels: vec![model::Channel {
				user_limit: None,
				bitrate: None,
				slowmode: 0,
				id: Id(20),
				guild: None,
				parent_id: None,
				position: 0,
				name: "Synthetic unread conversation".into(),
				kind: 1,
				recipients: vec![],
				member_list_id: None,
				tags: None,
				message_count: None,
				icon: None,
				last_message: Some(Id(40)),
				owner: None,
			}],
			..Default::default()
		};
		for id in 11..=40 {
			state
				.timeline
				.insert(text_message(id), false, false)
				.unwrap();
		}
		let marker = |state: &mut State, read: u64, version: u64| {
			state
				.apply_read_state(client_core::read_state::Event::Snapshot {
					entries: Some(vec![(Id(20), Some(Id(read)), 0)]),
					version: Some(version),
					partial: false,
				})
				.unwrap();
		};
		marker(&mut state, 32, 1);
		let ctx = egui::Context::default();
		let mut view = TimelineView::default();
		let mut labels = Vec::new();
		for _ in 0..3 {
			labels = banner_frame(&ctx, &mut view, &mut state, vec![], false);
		}
		// Opening at the live edge reads the section: the divider marks it, no banner stays.
		assert_eq!(view.unread_boundary, Some(Id(33)));
		assert!(
			!labels.iter().any(|(text, _)| text.contains("new message")),
			"opening the conversation left its banner up: {labels:?}"
		);
		assert_eq!(view.mark_read.take(), Some(Id(40)));
		marker(&mut state, 40, 2);
		// Someone else posts while the reader watches the latest message.
		state
			.timeline
			.insert(text_message(41), false, false)
			.unwrap();
		state.channels[0].last_message = Some(Id(41));
		state.revision += 1;
		for _ in 0..3 {
			labels = banner_frame(&ctx, &mut view, &mut state, vec![], false);
		}
		assert_eq!(
			view.unread_boundary,
			Some(Id(33)),
			"the divider stays at the first message that was unread on arrival"
		);
		assert!(
			!labels.iter().any(|(text, _)| text.contains("new message")),
			"a seen arrival must not revive the dismissed banner: {labels:?}"
		);
		assert_eq!(view.mark_read.take(), Some(Id(41)));
	}

	#[test]
	fn an_unread_section_above_the_page_keeps_its_banner_and_mark_as_read() {
		let ctx = egui::Context::default();
		let mut state = live_unread_channel(8);
		state.older_exhausted = false;
		// A deleted row below the marker keeps only its ID, not a loaded unread section.
		state
			.timeline
			.insert(text_message(5), false, false)
			.unwrap();
		state.timeline.delete(Id(5)).unwrap();
		assert_eq!(state.timeline.row_ids().next(), Some(Id(5)));
		let mut view = TimelineView::default();
		let labels = settle_banner(&ctx, &mut view, &mut state);
		assert!(view.following && view.hold_read_ack && view.mark_read.is_none());
		let pos = labels
			.iter()
			.find(|(text, _)| text == "Mark as read")
			.map(|(_, rect)| rect.center())
			.expect("the held unread banner offers Mark as read");
		click_at(&ctx, &mut view, &mut state, pos);
		assert_eq!(
			std::mem::take(&mut view.mark_channel_reads),
			[(Id(20), Id(40))]
		);
		let labels = banner_frame(&ctx, &mut view, &mut state, vec![], false);
		assert!(
			!labels.iter().any(|(text, _)| text == "Mark as read"),
			"Mark as read left the banner up: {labels:?}"
		);
	}

	/// A synthetic DM with messages 11..=40 loaded and a read marker at `read`.
	fn live_unread_channel(read: u64) -> State {
		let mut state = State {
			auth: client_core::auth::AuthState::Authenticated,
			gateway_connected: true,
			freshness: model::Freshness::Fresh,
			older_exhausted: true,
			selected: Some(Id(20)),
			channels: vec![model::Channel {
				user_limit: None,
				bitrate: None,
				slowmode: 0,
				id: Id(20),
				guild: None,
				parent_id: None,
				position: 0,
				name: "Synthetic live conversation".into(),
				kind: 1,
				recipients: vec![],
				member_list_id: None,
				tags: None,
				message_count: None,
				icon: None,
				last_message: Some(Id(40)),
				owner: None,
			}],
			..Default::default()
		};
		for id in 11..=40 {
			state
				.timeline
				.insert(text_message(id), false, false)
				.unwrap();
		}
		set_read_marker(&mut state, read, 1);
		state
	}

	fn set_read_marker(state: &mut State, read: u64, version: u64) {
		state
			.apply_read_state(client_core::read_state::Event::Snapshot {
				entries: Some(vec![(Id(20), Some(Id(read)), 0)]),
				version: Some(version),
				partial: false,
			})
			.unwrap();
	}

	fn arrive(state: &mut State, id: u64) {
		if state.timeline.get(Id(id)).is_none() {
			state
				.timeline
				.insert(text_message(id), false, false)
				.unwrap();
		}
		state.channels[0].last_message = Some(Id(id));
		state.revision += 1;
	}

	fn plain(labels: &[(String, egui::Rect)]) -> Vec<String> {
		labels
			.iter()
			.map(|(text, _)| text.replace(['\u{2068}', '\u{2069}'], ""))
			.collect()
	}

	fn click_at(ctx: &egui::Context, view: &mut TimelineView, state: &mut State, pos: egui::Pos2) {
		for pressed in [true, false] {
			banner_frame(
				ctx,
				view,
				state,
				vec![
					egui::Event::PointerMoved(pos),
					egui::Event::PointerButton {
						pos,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					},
				],
				false,
			);
		}
	}

	#[test]
	fn arrivals_at_a_focused_live_edge_are_read_without_a_banner() {
		let ctx = egui::Context::default();
		let mut state = live_unread_channel(40);
		let mut view = TimelineView::default();
		settle_banner(&ctx, &mut view, &mut state);
		assert!(view.following && !view.hold_read_ack);
		for (version, id) in [(2, 41), (3, 42), (4, 43)] {
			if id == 42 {
				// A tall arrival is measured after it lands; the reader still follows it.
				let mut tall = text_message(id);
				tall.content = "Synthetic tall live row\n\n".repeat(30);
				state.timeline.insert(tall, false, false).unwrap();
			}
			arrive(&mut state, id);
			for _ in 0..4 {
				let labels = plain(&banner_frame(&ctx, &mut view, &mut state, vec![], false));
				assert!(
					!labels
						.iter()
						.any(|text| text == "Mark as read" || text.contains("new message")),
					"a watched arrival raised the unread banner: {labels:?}"
				);
				assert!(
					view.following && view.present_control.is_none(),
					"{labels:?}"
				);
			}
			assert_eq!(
				view.mark_read.take(),
				Some(Id(id)),
				"the arrival is acknowledged"
			);
			set_read_marker(&mut state, id, version);
		}
		assert_eq!(
			view.unread_boundary, None,
			"watched arrivals add no divider"
		);
		// A tall private reply lands below the next shared arrival and fills the view. The
		// arrival is not seen, so it stays unread and keeps its banner until it is shown.
		arrive(&mut state, 44);
		let mut private = text_message(45);
		private.ephemeral = true;
		private.flags = 64;
		private.content = "Synthetic tall private reply\n\n".repeat(30);
		state.interactions.ephemeral.push(private);
		let labels = plain(&settle_banner(&ctx, &mut view, &mut state));
		assert!(view.following && view.mark_read.is_none());
		assert!(
			labels.iter().any(|text| text == "Mark as read"),
			"an unseen arrival lost its banner: {labels:?}"
		);
		// Wheeling down at the bottom reaches the live edge, but the arrival is still hidden.
		banner_frame(
			&ctx,
			&mut view,
			&mut state,
			vec![
				egui::Event::PointerMoved(egui::pos2(450.0, 300.0)),
				egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Point,
					delta: egui::vec2(0.0, -80.0),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Trackpad,
				},
			],
			false,
		);
		let labels = plain(&settle_banner(&ctx, &mut view, &mut state));
		assert!(view.following && view.mark_read.is_none());
		assert!(
			labels.iter().any(|text| text == "Mark as read"),
			"wheeling down dismissed the banner of an unseen arrival: {labels:?}"
		);
		state.interactions.ephemeral.clear();
		state.revision += 1;
		let labels = plain(&settle_banner(&ctx, &mut view, &mut state));
		assert_eq!(view.mark_read.take(), Some(Id(44)));
		assert!(
			!labels.iter().any(|text| text == "Mark as read"),
			"a seen arrival kept its banner: {labels:?}"
		);
	}

	#[test]
	fn opening_reads_the_section_and_later_arrivals_stay_read_at_the_bottom() {
		let ctx = egui::Context::default();
		let mut state = live_unread_channel(32);
		let mut view = TimelineView::default();
		let labels = plain(&settle_banner(&ctx, &mut view, &mut state));
		// Opening at the live edge reads the section instead of leaving its banner up.
		assert!(
			!labels.iter().any(|text| text.contains("new message")),
			"{labels:?}"
		);
		assert_eq!(view.mark_read.take(), Some(Id(40)));
		// A message arrives before the acknowledgement round trip completes, and another after.
		arrive(&mut state, 41);
		let labels = plain(&settle_banner(&ctx, &mut view, &mut state));
		assert!(
			!labels.iter().any(|text| text == "Mark as read"),
			"an arrival revived the read banner: {labels:?}"
		);
		set_read_marker(&mut state, 41, 2);
		view.mark_read = None;
		for (version, id) in [(3, 42), (4, 43)] {
			arrive(&mut state, id);
			let labels = plain(&settle_banner(&ctx, &mut view, &mut state));
			assert!(
				!labels
					.iter()
					.any(|text| text == "Mark as read" || text.contains("new message")),
				"an arrival at the bottom revived the banner: {labels:?}"
			);
			assert_eq!(view.mark_read.take(), Some(Id(id)));
			set_read_marker(&mut state, id, version);
		}
	}

	#[test]
	fn a_shown_unread_banner_stays_through_a_present_glide() {
		let ctx = egui::Context::default();
		let mut state = live_unread_channel(40);
		let mut view = TimelineView::default();
		settle_banner(&ctx, &mut view, &mut state);
		let total = |view: &TimelineView| view.rows.iter().map(|(_, height)| height).sum::<f32>();
		for _ in 0..4 {
			let offset = (total(&view) - 600.0 - 1_000.0).max(0.0);
			let (index, _, top) = visible_range(&view.rows, offset, offset);
			view.following = false;
			view.jump = false;
			view.anchor = Some((view.rows[index].0, offset - top));
			view.revision = u64::MAX;
			banner_frame(&ctx, &mut view, &mut state, vec![], false);
		}
		view.target_browsing = false;
		view.present_scroll = Some((view.scroll_offset, 0.0));
		banner_frame(&ctx, &mut view, &mut state, vec![], false);
		// A message arrives while the glide follows the live edge, so no divider holds its
		// banner, and the arrival is still below the view.
		arrive(&mut state, 41);
		let mut shown = false;
		let mut glided = 0;
		while view.present_scroll.is_some() && glided < 60 {
			glided += 1;
			let labels = plain(&banner_frame(&ctx, &mut view, &mut state, vec![], false));
			let banner = labels.iter().any(|text| text == "Mark as read");
			if view.present_scroll.is_some() {
				assert!(
					banner || !shown,
					"the banner left mid-glide, frame {glided}: {labels:?}"
				);
			}
			shown |= banner;
		}
		assert!(shown, "the unseen arrival should raise the banner");
		assert_eq!(view.unread_boundary, None);
		assert!(view.present_scroll.is_none(), "the glide should finish");
		let labels = plain(&settle_banner(&ctx, &mut view, &mut state));
		assert_eq!(view.mark_read.take(), Some(Id(41)));
		assert!(
			!labels.iter().any(|text| text == "Mark as read"),
			"arriving should read the section and drop the banner: {labels:?}"
		);
	}

	#[test]
	fn arrivals_while_scrolled_up_count_only_unseen_messages_and_offer_the_way_down() {
		let ctx = egui::Context::default();
		let mut state = live_unread_channel(32);
		let mut view = TimelineView::default();
		settle_banner(&ctx, &mut view, &mut state);
		// Read down to the live edge: the section is acknowledged and its banner leaves.
		banner_frame(
			&ctx,
			&mut view,
			&mut state,
			vec![
				egui::Event::PointerMoved(egui::pos2(450.0, 300.0)),
				egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Point,
					delta: egui::vec2(0.0, -80.0),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Unknown,
				},
			],
			false,
		);
		assert_eq!(view.mark_read.take(), Some(Id(40)));
		set_read_marker(&mut state, 40, 2);
		settle_banner(&ctx, &mut view, &mut state);
		// Scroll a screen up, then two messages arrive out of sight.
		let scroll_up = |view: &mut TimelineView, state: &mut State| {
			for _ in 0..4 {
				let total = view.rows.iter().map(|(_, height)| height).sum::<f32>();
				let offset = (total - 600.0 - 400.0).max(0.0);
				let (index, _, top) = visible_range(&view.rows, offset, offset);
				view.following = false;
				view.jump = false;
				view.anchor = Some((view.rows[index].0, offset - top));
				view.revision = u64::MAX;
				banner_frame(&ctx, view, state, vec![], false);
			}
		};
		scroll_up(&mut view, &mut state);
		assert!(!view.following);
		assert!(view.present_control.is_none(), "nothing new below yet");
		arrive(&mut state, 41);
		arrive(&mut state, 42);
		scroll_up(&mut view, &mut state);
		let labels = plain(&banner_frame(&ctx, &mut view, &mut state, vec![], false));
		assert!(
			labels
				.iter()
				.any(|text| text.starts_with("2 new messages since")),
			"the banner counts only the unseen arrivals: {labels:?}"
		);
		assert_eq!(
			view.unread_boundary,
			Some(Id(41)),
			"unseen arrivals start a new section"
		);
		assert!(
			labels.iter().any(|text| text == "2 new messages"),
			"the way down names the unseen arrivals: {labels:?}"
		);
		assert!(view.mark_read.is_none(), "unseen arrivals stay unread");
		let pos = view.present_control.expect("a way back down").center();
		click_at(&ctx, &mut view, &mut state, pos);
		for _ in 0..30 {
			banner_frame(&ctx, &mut view, &mut state, vec![], false);
		}
		assert!(view.following && view.present_control.is_none());
		assert_eq!(
			view.mark_read.take(),
			Some(Id(42)),
			"reaching the bottom reads them"
		);
		set_read_marker(&mut state, 42, 3);
		let labels = plain(&settle_banner(&ctx, &mut view, &mut state));
		assert!(
			!labels
				.iter()
				.any(|text| text == "Mark as read" || text.contains("new message")),
			"reaching the bottom reset the banner: {labels:?}"
		);
	}

	#[test]
	fn auto_read_requires_focused_latest_and_does_not_retry_failed_marker() {
		let mut state = State {
			auth: client_core::auth::AuthState::Authenticated,
			gateway_connected: true,
			freshness: model::Freshness::Fresh,
			selected: Some(Id(20)),
			channels: vec![model::Channel {
				user_limit: None,
				bitrate: None,
				slowmode: 0,
				id: Id(20),
				guild: None,
				parent_id: None,
				position: 0,
				name: "Synthetic DM".into(),
				kind: 1,
				recipients: vec![],
				member_list_id: None,
				tags: None,
				message_count: None,
				icon: None,
				last_message: Some(Id(1)),
				owner: None,
			}],
			..Default::default()
		};
		state
			.timeline
			.insert(text_message(1), false, false)
			.unwrap();
		let ctx = egui::Context::default();
		let mut view = TimelineView::default();
		let mut avatars = crate::avatars::Avatars::default();
		let mut frame = |view: &mut TimelineView, state: &mut State, focused| {
			ctx.run_ui(
				egui::RawInput {
					focused,
					..Default::default()
				},
				|ui| {
					view.show(
						ui,
						state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					);
				},
			)
			.drop_without_applying_deltas();
		};
		frame(&mut view, &mut state, false);
		assert!(view.mark_read.is_none());
		frame(&mut view, &mut state, true);
		assert_eq!(view.mark_read.take(), Some(Id(1)));
		frame(&mut view, &mut state, true);
		assert!(view.mark_read.is_none());
		state.channels[0].last_message = Some(Id(3));
		state
			.timeline
			.insert(text_message(2), false, false)
			.unwrap();
		state.revision += 1;
		state.history_before = Some(Id(2));
		frame(&mut view, &mut state, true);
		assert!(
			view.mark_read.is_none(),
			"Historical window is not the latest message"
		);
		// The latest page is the live edge; latest metadata beyond it outlived a deletion.
		state.history_before = None;
		state.revision += 1;
		frame(&mut view, &mut state, true);
		assert_eq!(view.mark_read.take(), Some(Id(3)));
	}
	#[test]
	fn underestimated_leading_row_does_not_hide_history_or_inflate_scroll_extent() {
		fn contains_final_row(shape: &egui::Shape) -> bool {
			match shape {
				egui::Shape::Text(text) => text.galley.job.text.contains("Visible final row"),
				egui::Shape::Vec(shapes) => shapes.iter().any(contains_final_row),
				_ => false,
			}
		}

		let mut state = State {
			selected: Some(Id(20)),
			revision: 1,
			demo: true,
			..Default::default()
		};
		for id in 1..=4 {
			let mut message = text_message(id);
			message.content = if id == 1 {
				"Tall leading row\n".repeat(80)
			} else if id == 4 {
				"Visible final row".into()
			} else {
				"Visible anchor row".into()
			};
			state.timeline.insert(message, false, false).unwrap();
		}
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut view = TimelineView::default();
		let mut avatars = crate::avatars::Avatars::default();
		let mut frame_number = 0;
		let mut frame = |view: &mut TimelineView, state: &mut State| {
			frame_number += 1;
			ctx.run_ui(
				egui::RawInput {
					time: Some(f64::from(frame_number) / 60.0),
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 600.0),
					)),
					..Default::default()
				},
				|ui| {
					view.show(
						ui,
						state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					)
				},
			)
		};
		for _ in 0..8 {
			frame(&mut view, &mut state).drop_without_applying_deltas();
		}

		// Force a severe underestimate without invalidating the row key, as can
		// happen when content geometry changes independently of its message data.
		let key = row_key(
			state.timeline.get(Id(1)).unwrap(),
			RowGrouping::FIRST,
			view.unread_boundary,
			&state,
		);
		view.heights.insert(Id(1), (key, 76.0));
		// An overestimated visible row shrinks on measurement; it must not leave a trailing gap.
		let final_key = view.heights[&Id(4)].0;
		// Far taller than the viewport, so a gap cannot hide behind the scroll clamp.
		view.heights.insert(Id(4), (final_key, 5000.0));
		view.following = false;
		// The extra short row before the anchor also catches premature cutoff while
		// the leading measurement cursor is still below the visible viewport.
		view.anchor = Some((Id(3), 5.0));
		view.revision = u64::MAX;
		let output = frame(&mut view, &mut state);
		let final_visible = output
			.shapes
			.iter()
			.any(|shape| shape.clip_rect.is_positive() && contains_final_row(&shape.shape));
		output.drop_without_applying_deltas();
		assert!(
			view.heights[&Id(1)].1 > 600.0,
			"Fixture must measure a tall leading row"
		);
		assert!(
			final_visible,
			"Leading measurement must not blank the visible rows"
		);
		assert!(
			view.following,
			"The compensated short content must reach its real bottom; hidden leading bounds must not create phantom scroll space"
		);
	}

	#[test]
	fn wheel_scrolling_keeps_visible_messages_stable_during_measurement() {
		fn texts(shape: &egui::Shape, out: &mut BTreeMap<String, f32>) {
			match shape {
				egui::Shape::Text(text) if text.galley.job.text.starts_with("Row ") => {
					out.insert(text.galley.job.text.clone(), text.pos.y);
				}
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						texts(shape, out);
					}
				}
				_ => {}
			}
		}
		let mut worst_error = 0.0_f32;
		for width in [900.0, 360.0] {
			let mut state = State {
				selected: Some(Id(20)),
				revision: 1,
				demo: true,
				..Default::default()
			};
			for id in 1..=500 {
				let mut message = text_message(id);
				message.content = format!("Row {id}: {}", message.content);
				if id % 7 == 0 {
					message
						.content
						.push_str(&" Long wrapping content.".repeat(24));
				}
				state.timeline.insert(message, false, false).unwrap();
			}
			let ctx = egui::Context::default();
			crate::design::apply(&ctx);
			let mut view = TimelineView {
				instant_scrolling: true,
				..Default::default()
			};
			let mut avatars = crate::avatars::Avatars::default();
			let mut frame_number = 0;
			let mut frame = |view: &mut TimelineView, delta: f32| {
				frame_number += 1;
				let output = ctx.run_ui(
					egui::RawInput {
						time: Some(f64::from(frame_number) / 60.0),
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(width, 600.0),
						)),
						events: vec![
							egui::Event::PointerMoved(egui::pos2(150.0, 200.0)),
							egui::Event::MouseWheel {
								unit: egui::MouseWheelUnit::Point,
								delta: egui::vec2(0.0, delta),
								modifiers: egui::Modifiers::NONE,
								phase: egui::TouchPhase::Move,
								source: egui::MouseWheelSource::Unknown,
							},
						],
						..Default::default()
					},
					|ui| {
						crate::scroll::apply_preferences(
							ui.ctx(),
							model::ReadingPreferences {
								smooth_scrolling: false,
								..Default::default()
							},
						);
						view.show(
							ui,
							&mut state,
							&mut None,
							&mut None,
							(
								&mut avatars,
								&mut crate::profiles::ProfileSession::default(),
							),
							None,
						)
					},
				);
				let mut labels = BTreeMap::new();
				for shape in &output.shapes {
					if shape.clip_rect.is_positive() {
						texts(&shape.shape, &mut labels);
					}
				}
				output.drop_without_applying_deltas();
				labels
			};
			for _ in 0..8 {
				frame(&mut view, 0.0);
			}
			assert!(view.instant_scrolling);
			view.following = false;
			view.anchor = Some((Id(200), 5.0));
			view.revision = u64::MAX;
			for _ in 0..8 {
				frame(&mut view, 0.0);
			}
			let mut max_error = 0.0_f32;
			// Small point deltas bypass wheel smoothing; each presented frame must move
			// the same message by one touchpad step, including frames that discover new rows.
			for (delta, frames) in [(4.0, 120), (-4.0, 240), (0.0, 4)] {
				let mut previous = frame(&mut view, delta);
				let mut comparisons = 0;
				for _ in 0..frames {
					let current = frame(&mut view, delta);
					for (text, y) in &current {
						if (50.0..500.0).contains(y)
							&& let Some(before) = previous.get(text)
						{
							max_error = max_error.max(
								(y - before - delta * crate::scroll::LINUX_TOUCHPAD_SCALE).abs(),
							);
							comparisons += 1;
						}
					}
					previous = current;
				}
				assert!(
					comparisons >= frames,
					"Every frame needs visible message evidence"
				);
			}
			println!("width={width}, maximum scroll displacement error={max_error:.3}pt");
			worst_error = worst_error.max(max_error);
		}
		assert!(
			worst_error < 1.0,
			"wheel movement must not bounce during reflow"
		);
	}
	/// A viewport with more rows than one frame reports still reaches every row.
	#[test]
	fn shown_rows_beyond_the_frame_limit_are_reported_on_later_frames() {
		let mut state = State {
			selected: Some(Id(20)),
			revision: 1,
			demo: true,
			..Default::default()
		};
		for id in 1..=500 {
			state
				.timeline
				.insert(text_message(id), false, false)
				.unwrap();
		}
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut view = TimelineView {
			compact_messages: true,
			observe_shown: true,
			..Default::default()
		};
		let mut avatars = crate::avatars::Avatars::default();
		let mut reported = BTreeSet::new();
		for _ in 0..12 {
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(2400.0, 4000.0),
					)),
					..Default::default()
				},
				|ui| {
					view.show(
						ui,
						&mut state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					);
				},
			)
			.drop_without_applying_deltas();
			assert!(view.shown.len() <= MAX_SHOWN_ROWS);
			reported.extend(std::mem::take(&mut view.shown));
		}
		assert!(
			reported.len() > MAX_SHOWN_ROWS,
			"only {} rows were reported",
			reported.len()
		);
	}
	#[test]
	fn touchpad_fast_scroll_does_not_jump_back_to_live_edge() {
		let mut state = State {
			selected: Some(Id(20)),
			revision: 1,
			demo: true,
			..Default::default()
		};
		for id in 1..=500 {
			let mut msg = text_message(id);
			if id == 480 {
				msg.embeds.push(model::Embed {
					title: Some("Arena AI: The Official AI Ranking".into()),
					description: Some("Chat, compare, vote for the world's best AI models.".into()),
					url: Some("https://arena.ai".into()),
					color: Some(0x3498db),
					image: Some(model::EmbedMedia {
						url: Some("https://arena.ai/preview.png".into()),
						proxy_url: None,
						width: 400,
						height: 250,
						placeholder: vec![],
						animated: false,
					}),
					..Default::default()
				});
			}
			if id == 470 {
				msg.attachments.push(model::Attachment {
					id: Id(999),
					filename: "vectorcraft.png".into(),
					size: 1024,
					description: None,
					content_type: Some("image/png".into()),
					spoiler: false,
					duration_ms: None,
					waveform: vec![],
					media: model::EmbedMedia {
						url: Some("https://example.com/vectorcraft.png".into()),
						proxy_url: None,
						width: 500,
						height: 300,
						placeholder: vec![],
						animated: false,
					},
				});
			}
			state.timeline.insert(msg, false, false).unwrap();
		}
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut view = TimelineView {
			unread_boundary: Some(Id(490)),
			..Default::default()
		};
		let mut avatars = crate::avatars::Avatars::default();
		let mut frame_number = 0;
		let mut frame = |view: &mut TimelineView, delta: f32| {
			frame_number += 1;
			let output = ctx.run_ui(
				egui::RawInput {
					time: Some(f64::from(frame_number) / 60.0),
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 600.0),
					)),
					events: if delta != 0.0 {
						vec![
							egui::Event::PointerMoved(egui::pos2(150.0, 200.0)),
							egui::Event::MouseWheel {
								unit: egui::MouseWheelUnit::Line,
								delta: egui::vec2(0.0, delta),
								modifiers: egui::Modifiers::NONE,
								phase: egui::TouchPhase::Move,
								source: egui::MouseWheelSource::Unknown,
							},
						]
					} else {
						vec![]
					},
					..Default::default()
				},
				|ui| {
					crate::scroll::apply_preferences(
						ui.ctx(),
						model::ReadingPreferences::default(),
					);
					view.show(
						ui,
						&mut state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					)
				},
			);
			output.drop_without_applying_deltas();
			view.scroll_offset
		};
		for _ in 0..8 {
			frame(&mut view, 0.0);
		}
		assert!(view.following);
		let mut offsets = Vec::new();
		for i in 0..30 {
			let delta = if i < 3 {
				3.25
			} else if (10..13).contains(&i) {
				-3.25
			} else {
				0.0
			};
			let offset = frame(&mut view, delta);
			offsets.push((offset, view.following));
		}
		assert!(!offsets[0].1);
		// Smooth accumulator delivers residual across frame boundary rather than abruptly stopping
		assert!(offsets[3].0 < offsets[2].0);
		// Settled and stable without snapping back to the live edge
		assert_eq!(offsets[8].0, offsets[9].0);
		assert!(!offsets[9].1);
	}
	#[test]
	fn touchpad_slow_scroll_up_from_live_edge_does_not_snap_back() {
		let mut state = State {
			selected: Some(Id(20)),
			revision: 1,
			demo: true,
			..Default::default()
		};
		for id in 1..=100 {
			state
				.timeline
				.insert(text_message(id), false, false)
				.unwrap();
		}
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut view = TimelineView::default();
		let mut avatars = crate::avatars::Avatars::default();
		let mut frame_number = 0;
		let mut frame = |view: &mut TimelineView, delta: f32| {
			frame_number += 1;
			let output = ctx.run_ui(
				egui::RawInput {
					time: Some(f64::from(frame_number) / 60.0),
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 600.0),
					)),
					events: if delta != 0.0 {
						vec![
							egui::Event::PointerMoved(egui::pos2(150.0, 200.0)),
							egui::Event::MouseWheel {
								unit: egui::MouseWheelUnit::Line,
								delta: egui::vec2(0.0, delta),
								modifiers: egui::Modifiers::NONE,
								phase: egui::TouchPhase::Move,
								source: egui::MouseWheelSource::Unknown,
							},
						]
					} else {
						vec![]
					},
					..Default::default()
				},
				|ui| {
					crate::scroll::apply_preferences(
						ui.ctx(),
						model::ReadingPreferences::default(),
					);
					view.show(
						ui,
						&mut state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					)
				},
			);
			output.drop_without_applying_deltas();
			view.scroll_offset
		};
		for _ in 0..8 {
			frame(&mut view, 0.0);
		}
		assert!(view.following);
		let live_edge = view.scroll_offset;
		let off1 = frame(&mut view, 0.02);
		assert!(!view.following);
		assert!(off1 < live_edge);

		// Idle frames must preserve the upward exit and not snap back to the live edge
		let off_idle1 = frame(&mut view, 0.0);
		assert!(!view.following);
		assert_eq!(off_idle1, off1);

		let off_idle2 = frame(&mut view, 0.0);
		assert!(!view.following);
		assert_eq!(off_idle2, off1);

		let off2 = frame(&mut view, 0.02);
		assert!(!view.following);
		assert!(off2 < off1);
	}

	#[test]
	fn scrollbar_drag_up_from_live_edge_stops_following() {
		let mut state = State {
			selected: Some(Id(20)),
			revision: 1,
			demo: true,
			..Default::default()
		};
		for id in 1..=100 {
			state
				.timeline
				.insert(text_message(id), false, false)
				.unwrap();
		}
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut view = TimelineView::default();
		let mut avatars = crate::avatars::Avatars::default();
		let mut frame_number = 0;
		let mut frame = |view: &mut TimelineView, events: Vec<egui::Event>| {
			frame_number += 1;
			let output = ctx.run_ui(
				egui::RawInput {
					time: Some(f64::from(frame_number) / 60.0),
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 600.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					crate::scroll::apply_preferences(
						ui.ctx(),
						model::ReadingPreferences::default(),
					);
					view.show(
						ui,
						&mut state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					)
				},
			);
			output.drop_without_applying_deltas();
			view.scroll_offset
		};
		for _ in 0..8 {
			frame(&mut view, vec![]);
		}
		assert!(view.following);
		let live_edge = view.scroll_offset;
		let bar = egui::pos2(895.0, 300.0);
		let pressed = frame(
			&mut view,
			vec![
				egui::Event::PointerMoved(bar),
				egui::Event::PointerButton {
					pos: bar,
					button: egui::PointerButton::Primary,
					pressed: true,
					modifiers: egui::Modifiers::NONE,
				},
			],
		);
		// A press on the track above the thumb jumps there before egui reports a drag.
		assert!(pressed < live_edge);
		assert!(
			!view.following,
			"a scrollbar track press must leave the live edge"
		);
		let offset = frame(
			&mut view,
			vec![egui::Event::PointerMoved(egui::pos2(895.0, 200.0))],
		);
		assert!(
			!view.following,
			"an upward scrollbar drag must leave the live edge"
		);
		assert!(offset < pressed, "the drag itself must move the timeline");
		let idle = frame(&mut view, vec![]);
		assert!(!view.following, "idle frames must not snap back");
		assert_eq!(idle, offset);

		// Grabbing the thumb at the live edge, with no track press, and dragging it up.
		let mut view = TimelineView::default();
		frame(
			&mut view,
			vec![
				egui::Event::PointerButton {
					pos: egui::pos2(895.0, 200.0),
					button: egui::PointerButton::Primary,
					pressed: false,
					modifiers: egui::Modifiers::NONE,
				},
				egui::Event::PointerGone,
			],
		);
		for _ in 0..8 {
			frame(&mut view, vec![]);
		}
		assert!(view.following);
		let thumb = egui::pos2(895.0, 595.0);
		let grabbed = frame(
			&mut view,
			vec![
				egui::Event::PointerMoved(thumb),
				egui::Event::PointerButton {
					pos: thumb,
					button: egui::PointerButton::Primary,
					pressed: true,
					modifiers: egui::Modifiers::NONE,
				},
			],
		);
		assert_eq!(grabbed, live_edge, "pressing the thumb must not jump");
		let dragged = frame(
			&mut view,
			vec![egui::Event::PointerMoved(egui::pos2(895.0, 400.0))],
		);
		assert!(dragged < grabbed, "the thumb drag must move the timeline");
		assert!(
			!view.following,
			"an upward thumb drag must leave the live edge"
		);
	}

	#[test]
	fn wheel_gesture_outside_timeline_preserves_following() {
		let mut state = State {
			selected: Some(Id(20)),
			revision: 1,
			demo: true,
			..Default::default()
		};
		for id in 1..=50 {
			state
				.timeline
				.insert(text_message(id), false, false)
				.unwrap();
		}
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut view = TimelineView::default();
		let mut avatars = crate::avatars::Avatars::default();
		let mut frame_number = 0;
		let mut frame = |view: &mut TimelineView, pos: egui::Pos2, delta: f32| {
			frame_number += 1;
			let output = ctx.run_ui(
				egui::RawInput {
					time: Some(f64::from(frame_number) / 60.0),
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 600.0),
					)),
					events: if delta != 0.0 {
						vec![
							egui::Event::PointerMoved(pos),
							egui::Event::MouseWheel {
								unit: egui::MouseWheelUnit::Line,
								delta: egui::vec2(0.0, delta),
								modifiers: egui::Modifiers::NONE,
								phase: egui::TouchPhase::Move,
								source: egui::MouseWheelSource::Unknown,
							},
						]
					} else {
						vec![]
					},
					..Default::default()
				},
				|ui| {
					crate::scroll::apply_preferences(
						ui.ctx(),
						model::ReadingPreferences::default(),
					);
					view.show(
						ui,
						&mut state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					)
				},
			);
			output.drop_without_applying_deltas();
			view.scroll_offset
		};
		for _ in 0..8 {
			frame(&mut view, egui::pos2(150.0, 200.0), 0.0);
		}
		assert!(view.following);
		let live_edge = view.scroll_offset;

		// Upward wheel event outside the timeline area must not exit following or move the timeline
		let off = frame(&mut view, egui::pos2(-20.0, -20.0), 1.0);
		assert!(view.following);
		assert_eq!(off, live_edge);

		// A layout shrink while that outside wheel is active is still not a timeline scroll.
		let (id, key) = view
			.heights
			.iter()
			.next()
			.map(|(id, (key, _))| (*id, *key))
			.unwrap();
		view.heights.insert(id, (key, 4_000.0));
		view.revision = u64::MAX;
		let shrunk = frame(&mut view, egui::pos2(-20.0, -20.0), 1.0);
		assert!(
			view.following,
			"an outside wheel plus a shorter row must stay on the live edge, offset {shrunk}"
		);
	}

	#[test]
	fn wheel_during_jump_to_present_keeps_the_current_place() {
		let channel = |last: u64| model::Channel {
			id: Id(20),
			guild: None,
			parent_id: None,
			position: 0,
			name: "Synthetic glide conversation".into(),
			kind: 1,
			owner: None,
			recipients: vec![],
			member_list_id: None,
			tags: None,
			message_count: None,
			icon: None,
			user_limit: None,
			bitrate: None,
			slowmode: 0,
			last_message: Some(Id(last)),
		};
		let mut state = State {
			auth: client_core::auth::AuthState::Authenticated,
			gateway_connected: true,
			freshness: model::Freshness::Fresh,
			selected: Some(Id(20)),
			channels: vec![channel(200)],
			revision: 1,
			..Default::default()
		};
		for id in 1..=200 {
			state
				.timeline
				.insert(text_message(id), false, false)
				.unwrap();
		}
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut view = TimelineView::default();
		let mut avatars = crate::avatars::Avatars::default();
		let mut frame_number = 0;
		let mut frame = |view: &mut TimelineView, state: &mut State, events: Vec<egui::Event>| {
			frame_number += 1;
			let output = ctx.run_ui(
				egui::RawInput {
					time: Some(f64::from(frame_number) / 60.0),
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 600.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					crate::scroll::apply_preferences(
						ui.ctx(),
						model::ReadingPreferences::default(),
					);
					view.show(
						ui,
						state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					)
				},
			);
			output.drop_without_applying_deltas();
			view.scroll_offset
		};
		for _ in 0..8 {
			frame(&mut view, &mut state, vec![]);
		}
		assert!(view.following);
		assert_eq!(view.mark_read.take(), Some(Id(200)));
		state
			.apply_read_state(client_core::read_state::Event::Snapshot {
				entries: Some(vec![(Id(20), Some(Id(200)), 0)]),
				version: Some(1),
				partial: false,
			})
			.unwrap();
		let live_edge = view.scroll_offset;
		// A Present glide still within the bottom tolerance stays current for the
		// notification bridge while the settled read predicate waits for arrival.
		view.present_scroll = Some((live_edge, PRESENT_SCROLL_SECS / 2.0));
		frame(&mut view, &mut state, vec![]);
		assert!(view.present_scroll.is_some() && !view.viewing_latest(Id(20)));
		assert!(
			view.notification_current(Id(20)),
			"a focused view within the bottom tolerance is current for notifications"
		);
		view.present_scroll = None;
		let away = view.rows.iter().map(|(_, height)| height).sum::<f32>() - 600.0 - 4_200.0;
		let (index, _, top) = visible_range(&view.rows, away.max(0.0), away.max(0.0));
		view.following = false;
		view.left_live_edge = true;
		view.jump = false;
		view.anchor = Some((view.rows[index].0, away.max(0.0) - top));
		view.revision = u64::MAX;
		let parked = frame(&mut view, &mut state, vec![]);
		assert!(!view.following);
		assert!(
			live_edge - parked > 1_000.0,
			"parked {parked} should sit well above the live edge {live_edge}"
		);
		// A message arrives below the parked reader. Starting the glide is not reading it.
		state
			.timeline
			.insert(text_message(201), false, false)
			.unwrap();
		state.channels = vec![channel(201)];
		view.left_live_edge = false;
		view.target_browsing = false;
		view.present_scroll = Some((view.scroll_offset, 0.0));
		let gliding = frame(&mut view, &mut state, vec![]);
		assert!(view.present_scroll.is_some() && view.following);
		assert!(
			!view.viewing_latest(Id(20)),
			"a Present glide has not reached the latest yet"
		);
		assert!(
			!view.notification_current(Id(20)),
			"a glide well above the latest is not current for notifications"
		);
		assert!(
			gliding < live_edge - 500.0,
			"the glide started from the parked place, at {gliding} vs {live_edge}"
		);
		// A wheel over another panel, and the smoothing it leaves behind, are not aimed
		// at the timeline and must not stop the glide.
		frame(
			&mut view,
			&mut state,
			vec![
				egui::Event::PointerGone,
				egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Line,
					delta: egui::vec2(0.0, 1.0),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Unknown,
				},
			],
		);
		frame(
			&mut view,
			&mut state,
			vec![egui::Event::PointerMoved(egui::pos2(150.0, 200.0))],
		);
		assert!(view.present_scroll.is_some() && view.following);
		let shown = view.scroll_offset;
		let interrupted = frame(
			&mut view,
			&mut state,
			vec![
				egui::Event::PointerMoved(egui::pos2(150.0, 200.0)),
				egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Line,
					delta: egui::vec2(0.0, 1.0),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Unknown,
				},
			],
		);
		assert!(!view.following && view.present_scroll.is_none());
		// An upward wheel moves up from the place shown, not from the glide's next step.
		assert!(
			interrupted <= shown,
			"the wheel up moved down from {shown} to {interrupted}"
		);
		assert!(
			interrupted < live_edge - 500.0,
			"the wheel jumped to the live edge: {interrupted} vs {live_edge}"
		);
		assert!(
			view.mark_read.is_none() && view.seen_latest != Some(Id(201)),
			"an interrupted glide acknowledged a message it never showed"
		);
		// Pressing the scrollbar track above the thumb mid-glide leaves the live edge too.
		view.present_scroll = Some((view.scroll_offset, 0.0));
		frame(&mut view, &mut state, vec![]);
		assert!(view.present_scroll.is_some() && view.following);
		let track = egui::pos2(895.0, 120.0);
		let pressed = frame(
			&mut view,
			&mut state,
			vec![
				egui::Event::PointerMoved(track),
				egui::Event::PointerButton {
					pos: track,
					button: egui::PointerButton::Primary,
					pressed: true,
					modifiers: egui::Modifiers::NONE,
				},
			],
		);
		assert!(!view.following && view.present_scroll.is_none());
		let idle = frame(&mut view, &mut state, vec![]);
		assert!(
			(idle - pressed).abs() < 1.0,
			"the glide pulled the reader back: {idle} vs {pressed}"
		);
		// Pressing the track below the thumb but short of the bottom picks a place too.
		let release = |pos| {
			vec![egui::Event::PointerButton {
				pos,
				button: egui::PointerButton::Primary,
				pressed: false,
				modifiers: egui::Modifiers::NONE,
			}]
		};
		frame(&mut view, &mut state, release(track));
		view.left_live_edge = false;
		view.present_scroll = Some((view.scroll_offset, 0.0));
		let glide_top = frame(&mut view, &mut state, vec![]);
		assert!(view.present_scroll.is_some() && view.following);
		let below_thumb = egui::pos2(895.0, 380.0);
		let dropped = frame(
			&mut view,
			&mut state,
			vec![
				egui::Event::PointerMoved(below_thumb),
				egui::Event::PointerButton {
					pos: below_thumb,
					button: egui::PointerButton::Primary,
					pressed: true,
					modifiers: egui::Modifiers::NONE,
				},
			],
		);
		let released = frame(&mut view, &mut state, release(below_thumb));
		assert!(
			dropped > glide_top && released < live_edge - 200.0,
			"the press should land between {glide_top} and {live_edge}, at {released}"
		);
		assert!(!view.following && view.present_scroll.is_none());
		// egui may finish its own track-click motion; the glide must not carry the view on.
		let mut settled = released;
		for _ in 0..30 {
			settled = frame(&mut view, &mut state, vec![]);
		}
		assert!(
			!view.following && (settled - released).abs() < 50.0,
			"the glide pulled the reader on: {settled} vs {released}"
		);
		// An uninterrupted glide crosses rows it has not measured yet. Measuring them must not
		// turn the rest of the glide into a jump, and it reads the latest message on arrival.
		let mut previous = frame(
			&mut view,
			&mut state,
			vec![egui::Event::PointerButton {
				pos: track,
				button: egui::PointerButton::Primary,
				pressed: false,
				modifiers: egui::Modifiers::NONE,
			}],
		);
		// Let the earlier wheel's smoothing settle so nothing but the glide moves the view.
		for _ in 0..30 {
			previous = frame(&mut view, &mut state, vec![]);
		}
		// Forget the rows below the view so the glide measures them as it passes.
		let below = view.anchor.map(|(id, _)| id);
		view.heights.retain(|id, _| Some(*id) <= below);
		view.measured_rows.retain(|id| Some(*id) <= below);
		view.left_live_edge = false;
		view.present_scroll = Some((previous, 0.0));
		let mut glide_frames = 0;
		while view.present_scroll.is_some() {
			assert!(
				view.mark_read.is_none(),
				"acknowledged before the glide arrived"
			);
			let next = frame(&mut view, &mut state, vec![]);
			glide_frames += 1;
			assert!(glide_frames < 60, "the glide never finished");
			assert!(
				next >= previous - 1.0,
				"the glide moved up: {next} vs {previous}"
			);
			previous = next;
		}
		assert!(
			glide_frames >= 10,
			"the glide ended after {glide_frames} frames, so it jumped to the live edge"
		);
		frame(&mut view, &mut state, vec![]);
		assert!(view.following);
		assert!(
			view.viewing_latest(Id(20)),
			"the live edge is viewed after the glide arrives"
		);
		assert_eq!(view.mark_read.take(), Some(Id(201)));
		// A tall arrival measures taller than its estimate, so the frame that first lays it
		// out moves the view afterwards. Reading it waits for the settled frame.
		let mut tall = text_message(202);
		tall.content = "Synthetic paragraph that wraps across the timeline width.\n".repeat(12);
		state.timeline.insert(tall, false, false).unwrap();
		state.channels = vec![channel(202)];
		state.revision += 1;
		// One pass per frame, so the reflowing pass is the one shown, not a discarded one.
		ctx.options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
		let mut reflowed = false;
		for _ in 0..6 {
			let reflows = view.reflow_frames;
			frame(&mut view, &mut state, vec![]);
			if view.reflow_frames > reflows {
				reflowed = true;
				assert!(
					view.mark_read.is_none() && view.seen_latest != Some(Id(202)),
					"read the arrival on a frame that still had to move to it"
				);
				assert!(
					!view.reads_arrivals(Id(20)),
					"the rail must not hide the conversation before the arrival settles"
				);
			}
		}
		assert!(reflowed, "the arrival should reflow");
		assert!(view.following);
		assert!(
			view.reads_arrivals(Id(20)),
			"the settled live edge is ready to read arrivals"
		);
		assert_eq!(view.mark_read.take(), Some(Id(202)));
		// A pending row that measures differently from its stored height discards its pass,
		// so that pass may not start the automatic read either.
		let nonce = String::from("synthetic-pending");
		state.pending.push(client_core::Pending {
			sticker: None,
			channel: state.selected.unwrap(),
			content: "Synthetic pending message".into(),
			draft_content: None,
			attachments: Vec::new(),
			nonce: nonce.clone(),
			delivery: model::Delivery::Sending,
			confirmed: None,
			reply: None,
			reason: None,
		});
		for _ in 0..4 {
			frame(&mut view, &mut state, vec![]);
		}
		let measured = view.pending_heights[&nonce];
		view.pending_heights.insert(nonce, measured + 40.0);
		view.mark_read = None;
		view.auto_read_attempt = None;
		frame(&mut view, &mut state, vec![]);
		assert!(
			view.mark_read.is_none(),
			"read on a pass discarded for a pending row"
		);
		frame(&mut view, &mut state, vec![]);
		assert_eq!(view.mark_read.take(), Some(Id(202)));
		state.pending.clear();
		for _ in 0..4 {
			frame(&mut view, &mut state, vec![]);
		}
		// A downward wheel from within trailing overscan reaches the bottom after layout:
		// the latest row is measured in overscan but clipped, so ACK waits for the next frame.
		let above_bottom = (view.scroll_offset - 200.0).max(0.0);
		let (index, _, top) = visible_range(&view.rows, above_bottom, above_bottom);
		view.following = false;
		view.left_live_edge = true;
		view.anchor = Some((view.rows[index].0, above_bottom - top));
		view.revision = u64::MAX;
		for _ in 0..4 {
			frame(&mut view, &mut state, vec![]);
		}
		state
			.timeline
			.insert(text_message(203), false, false)
			.unwrap();
		state.channels = vec![channel(203)];
		state.revision += 1;
		for _ in 0..4 {
			frame(&mut view, &mut state, vec![]);
		}
		assert!(
			!view.following && view.mark_read.is_none(),
			"should stay paused above the bottom before wheeling down"
		);
		let timeline_pos = egui::pos2(450.0, 300.0);
		frame(
			&mut view,
			&mut state,
			vec![
				egui::Event::PointerMoved(timeline_pos),
				egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Point,
					delta: egui::vec2(0.0, -300.0),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Trackpad,
				},
			],
		);
		assert!(
			view.mark_read.is_none(),
			"acknowledged on the wheel frame before the latest row entered the viewport"
		);
		for _ in 0..3 {
			frame(&mut view, &mut state, vec![]);
		}
		assert!(view.following);
		assert_eq!(view.mark_read.take(), Some(Id(203)));
		// Hiding the newest message via the blocked filter must not block live-edge ACK,
		// including when the filter hides every shared message in the channel.
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::UserAction(client_core::user_actions::Event::Relationship {
				user: Id(777),
				blocked: true,
			}),
		});
		view.hide_blocked_messages = true;
		let mut blocked_latest = text_message(204);
		blocked_latest.author.id = Id(777);
		state.timeline.insert(blocked_latest, false, false).unwrap();
		state.channels = vec![channel(204)];
		state.revision += 1;
		for _ in 0..4 {
			frame(&mut view, &mut state, vec![]);
		}
		assert_eq!(
			view.mark_read.take(),
			Some(Id(204)),
			"a hidden newest message blocked live-edge acknowledgement"
		);
		state.timeline.clear();
		let mut only_blocked = text_message(205);
		only_blocked.author.id = Id(777);
		state.timeline.insert(only_blocked, false, false).unwrap();
		state.channels = vec![channel(205)];
		state.revision += 1;
		for _ in 0..4 {
			frame(&mut view, &mut state, vec![]);
		}
		assert_eq!(
			view.mark_read.take(),
			Some(Id(205)),
			"an all-hidden timeline blocked live-edge acknowledgement"
		);
		// The viewport can end inside the newest row's date divider while the message itself
		// is clipped. A wheel that reaches the bottom after that layout still waits a frame.
		view.hide_blocked_messages = false;
		state.timeline.clear();
		for id in 206..=230 {
			let mut message = text_message(id);
			if id >= 229 {
				message.author.id = Id(777);
			}
			state.timeline.insert(message, false, false).unwrap();
		}
		state.channels = vec![channel(230)];
		state.revision += 1;
		for _ in 0..4 {
			frame(&mut view, &mut state, vec![]);
		}
		// Without the hide filter the blocked newest run folds into a closed bar; seeing
		// the bar reads it.
		assert!(view.folds.get(&Id(229)).is_some_and(|fold| !fold.expanded));
		assert_eq!(view.mark_read.take(), Some(Id(230)));
		let above_bottom = (view.scroll_offset - 200.0).max(0.0);
		let (index, _, top) = visible_range(&view.rows, above_bottom, above_bottom);
		view.following = false;
		view.left_live_edge = true;
		view.anchor = Some((view.rows[index].0, above_bottom - top));
		view.revision = u64::MAX;
		for _ in 0..4 {
			frame(&mut view, &mut state, vec![]);
		}
		// A day later in snowflake time, so the arrival opens with a date divider.
		let next_day = (86_400_000 << 22) + 231;
		state
			.timeline
			.insert(text_message(next_day), false, false)
			.unwrap();
		state.channels = vec![channel(next_day)];
		state.revision += 1;
		for _ in 0..4 {
			frame(&mut view, &mut state, vec![]);
		}
		let (newest, newest_height) = *view.rows.last().unwrap();
		assert_eq!(newest, Id(next_day));
		let newest_top: f32 = view.rows[..view.rows.len() - 1]
			.iter()
			.map(|(_, height)| height)
			.sum();
		// The divider is 16 points of space and a 20 point label; end inside the label.
		let viewport_top = newest_top + 26.0 - 600.0;
		let (index, _, top) = visible_range(&view.rows, viewport_top, viewport_top);
		view.anchor = Some((view.rows[index].0, viewport_top - top));
		view.revision = u64::MAX;
		for _ in 0..4 {
			frame(&mut view, &mut state, vec![]);
		}
		assert!(
			!view.following && view.mark_read.is_none(),
			"should stay paused with only the divider in view"
		);
		assert!(
			newest_height < 120.0,
			"one wheel frame must reach the bottom"
		);
		frame(
			&mut view,
			&mut state,
			vec![
				egui::Event::PointerMoved(timeline_pos),
				egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Point,
					delta: egui::vec2(0.0, -300.0),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Trackpad,
				},
			],
		);
		assert!(
			view.mark_read.is_none(),
			"acknowledged on the wheel frame that painted only the date divider"
		);
		for _ in 0..3 {
			frame(&mut view, &mut state, vec![]);
		}
		assert!(view.following);
		assert_eq!(view.mark_read.take(), Some(Id(next_day)));

		// The newest message alone in an expanded fold: its bar can be in the viewport while
		// its card is still below, which must not count as seeing the newest message.
		state.timeline.clear();
		for id in 300..=330 {
			let mut message = text_message(id);
			if id == 330 {
				message.author.id = Id(777);
			}
			state.timeline.insert(message, false, false).unwrap();
		}
		state.channels = vec![channel(330)];
		state.revision += 1;
		view.expanded_folds.clear();
		view.expand_fold(Id(330));
		view.unread_boundary = None;
		view.following = true;
		view.left_live_edge = false;
		view.target_browsing = false;
		view.present_scroll = None;
		view.anchor = None;
		view.revision = u64::MAX;
		view.auto_read_attempt = None;
		view.mark_read = None;
		for _ in 0..4 {
			frame(&mut view, &mut state, vec![]);
		}
		assert!(
			view.folds.get(&Id(330)).is_some_and(|fold| fold.expanded),
			"the newest message should be an expanded fold"
		);
		view.mark_read = None;
		view.auto_read_attempt = None;
		let (newest, newest_height) = *view.rows.last().unwrap();
		assert_eq!(newest, Id(330));
		let newest_top: f32 = view.rows[..view.rows.len() - 1]
			.iter()
			.map(|(_, height)| height)
			.sum();
		// 14 points of group lift, then a 30 point fold bar; end inside the bar.
		let viewport_top = newest_top + 30.0 - 600.0;
		let (index, _, top) = visible_range(&view.rows, viewport_top, viewport_top);
		view.following = false;
		view.left_live_edge = true;
		view.anchor = Some((view.rows[index].0, viewport_top - top));
		view.revision = u64::MAX;
		for _ in 0..4 {
			frame(&mut view, &mut state, vec![]);
		}
		assert!(
			!view.following && view.mark_read.is_none(),
			"should stay paused with only the fold bar in view"
		);
		assert!(
			newest_height - 30.0 < 120.0,
			"one wheel frame must reach the bottom"
		);
		frame(
			&mut view,
			&mut state,
			vec![
				egui::Event::PointerMoved(timeline_pos),
				egui::Event::MouseWheel {
					unit: egui::MouseWheelUnit::Point,
					delta: egui::vec2(0.0, -300.0),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Trackpad,
				},
			],
		);
		assert!(
			view.mark_read.is_none(),
			"acknowledged on the wheel frame that painted only the fold bar"
		);
		for _ in 0..3 {
			frame(&mut view, &mut state, vec![]);
		}
		assert!(view.following);
		assert_eq!(view.mark_read.take(), Some(Id(330)));
	}

	fn message_texts(shape: &egui::Shape, labels: &mut Vec<(String, egui::Rect)>) {
		match shape {
			egui::Shape::Text(text) => labels.push((
				text.galley.text().to_string(),
				text.galley.rect.translate(text.pos.to_vec2()),
			)),
			egui::Shape::Vec(shapes) => {
				for shape in shapes {
					message_texts(shape, labels);
				}
			}
			_ => {}
		}
	}

	#[test]
	fn keyboard_selection_scrolling_up_stops_following() {
		let mut state = State {
			selected: Some(Id(20)),
			revision: 1,
			demo: true,
			..Default::default()
		};
		for id in 1..=80 {
			state
				.timeline
				.insert(text_message(id), false, false)
				.unwrap();
		}
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut view = TimelineView::default();
		let mut avatars = crate::avatars::Avatars::default();
		let mut frame_number = 0;
		let mut frame = |view: &mut TimelineView, events: Vec<egui::Event>| {
			frame_number += 1;
			let output = ctx.run_ui(
				egui::RawInput {
					focused: true,
					time: Some(f64::from(frame_number) / 60.0),
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 600.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					view.show(
						ui,
						&mut state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					)
				},
			);
			let mut labels = Vec::new();
			for shape in &output.shapes {
				message_texts(&shape.shape, &mut labels);
			}
			output.drop_without_applying_deltas();
			(view.scroll_offset, labels)
		};
		for _ in 0..8 {
			frame(&mut view, vec![]);
		}
		assert!(view.following);
		let live_edge = view.scroll_offset;
		let (_, labels) = frame(&mut view, vec![]);
		let body = labels
			.iter()
			.filter(|(text, rect)| text.contains("Synthetic text") && rect.min.y < 80.0)
			.min_by(|(_, a), (_, b)| a.min.y.total_cmp(&b.min.y))
			.map(|(_, rect)| *rect)
			.expect("a message body near the top of the timeline");
		let pos = egui::pos2(body.center().x.clamp(40.0, 700.0), body.center().y.max(8.0));
		let click = |pressed| egui::Event::PointerButton {
			pos,
			button: egui::PointerButton::Primary,
			pressed,
			modifiers: egui::Modifiers::NONE,
		};
		frame(&mut view, vec![egui::Event::PointerMoved(pos), click(true)]);
		frame(
			&mut view,
			vec![egui::Event::PointerMoved(pos), click(false)],
		);
		assert!(
			crate::select::has_selection(&ctx),
			"clicking the message body must select its text"
		);
		let arrow = |pressed| egui::Event::Key {
			key: egui::Key::ArrowUp,
			physical_key: None,
			pressed,
			repeat: false,
			modifiers: egui::Modifiers::SHIFT,
		};
		for _ in 0..6 {
			frame(&mut view, vec![arrow(true)]);
			frame(&mut view, vec![arrow(false)]);
		}
		let mut offset = view.scroll_offset;
		for _ in 0..30 {
			offset = frame(&mut view, vec![]).0;
		}
		assert!(
			!view.following,
			"keyboard selection still stuck to the live edge at {offset}, started at {live_edge}"
		);
		assert!(
			offset < live_edge - 8.0,
			"selection scroll stayed at the live edge: {offset} vs {live_edge}"
		);
		// A selection scroll up during a Present glide cancels it where the reader moved.
		let (_, labels) = frame(&mut view, vec![]);
		let body = labels
			.iter()
			.filter(|(text, rect)| text.contains("Synthetic text") && rect.min.y < 80.0)
			.min_by(|(_, a), (_, b)| a.min.y.total_cmp(&b.min.y))
			.map(|(_, rect)| *rect)
			.expect("a message body near the top of the timeline");
		let pos = egui::pos2(body.center().x.clamp(40.0, 700.0), body.center().y.max(8.0));
		let click = |pressed| egui::Event::PointerButton {
			pos,
			button: egui::PointerButton::Primary,
			pressed,
			modifiers: egui::Modifiers::NONE,
		};
		frame(&mut view, vec![egui::Event::PointerMoved(pos), click(true)]);
		frame(
			&mut view,
			vec![egui::Event::PointerMoved(pos), click(false)],
		);
		view.left_live_edge = false;
		view.present_scroll = Some((view.scroll_offset, 0.0));
		frame(&mut view, vec![]);
		assert!(view.present_scroll.is_some() && view.following);
		let gliding = view.scroll_offset;
		// One press: an animated reveal moves the offset only after the key frame.
		let pressed = frame(&mut view, vec![arrow(true)]).0;
		assert!(
			pressed <= gliding + 0.5,
			"the press frame still took a glide step, {gliding} to {pressed}"
		);
		frame(&mut view, vec![arrow(false)]);
		for _ in 0..30 {
			offset = frame(&mut view, vec![]).0;
		}
		assert!(
			view.present_scroll.is_none() && !view.following && offset < gliding,
			"the glide pulled a keyboard selection from {gliding} down to {offset}"
		);
	}

	#[test]
	fn kinetic_content_drag_reaching_bottom_resumes_following() {
		let mut state = State {
			selected: Some(Id(20)),
			revision: 1,
			demo: true,
			..Default::default()
		};
		for id in 1..=80 {
			state
				.timeline
				.insert(text_message(id), false, false)
				.unwrap();
		}
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut view = TimelineView::default();
		let mut avatars = crate::avatars::Avatars::default();
		let mut frame_number = 0;
		let mut frame = |view: &mut TimelineView, events: Vec<egui::Event>| {
			frame_number += 1;
			let output = ctx.run_ui(
				egui::RawInput {
					focused: true,
					time: Some(f64::from(frame_number) / 60.0),
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 600.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					view.show(
						ui,
						&mut state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					)
				},
			);
			output.drop_without_applying_deltas();
			view.scroll_offset
		};
		for _ in 0..8 {
			frame(&mut view, vec![]);
		}
		assert!(view.following);
		let live_edge = view.scroll_offset;
		// Park above the bottom so a short downward content flick ends above the live edge
		// and coasts into it after release.
		let away = (live_edge - 220.0).max(0.0);
		let (index, _, top) = visible_range(&view.rows, away, away);
		view.following = false;
		view.left_live_edge = true;
		view.jump = false;
		view.anchor = Some((view.rows[index].0, away - top));
		view.revision = u64::MAX;
		let parked = frame(&mut view, vec![]);
		assert!(!view.following && parked < live_edge - 100.0);
		// Touchscreen content drag on the left margin so ScrollArea's background drag owns it.
		let start = egui::pos2(4.0, 420.0);
		let touch = |phase, pos| egui::Event::Touch {
			device_id: egui::TouchDeviceId(1),
			id: egui::TouchId(1),
			phase,
			pos,
			force: None,
		};
		// Register the touchscreen so ScrollArea enables background drag on the next frame.
		frame(&mut view, vec![touch(egui::TouchPhase::Cancel, start)]);
		frame(
			&mut view,
			vec![
				touch(egui::TouchPhase::Start, start),
				egui::Event::PointerMoved(start),
				egui::Event::PointerButton {
					pos: start,
					button: egui::PointerButton::Primary,
					pressed: true,
					modifiers: egui::Modifiers::NONE,
				},
			],
		);
		let mut dragged_offset = parked;
		let mut last_pos = start;
		for step in 1..=5 {
			last_pos = egui::pos2(4.0, 420.0 - 24.0 * step as f32);
			dragged_offset = frame(
				&mut view,
				vec![
					touch(egui::TouchPhase::Move, last_pos),
					egui::Event::PointerMoved(last_pos),
				],
			);
		}
		assert!(
			dragged_offset > parked + 40.0 && dragged_offset < live_edge - 20.0,
			"drag should end short of the bottom: parked={parked} dragged={dragged_offset} live_edge={live_edge}"
		);
		assert!(!view.following && view.left_live_edge);
		// Release the drag and let kinetic coasting carry the timeline to the bottom.
		frame(
			&mut view,
			vec![
				touch(egui::TouchPhase::End, last_pos),
				egui::Event::PointerButton {
					pos: last_pos,
					button: egui::PointerButton::Primary,
					pressed: false,
					modifiers: egui::Modifiers::NONE,
				},
			],
		);
		let mut coasted = view.scroll_offset;
		for _ in 0..45 {
			coasted = frame(&mut view, vec![]);
		}
		assert!(
			coasted >= live_edge - 3.0,
			"kinetic coasting should reach the bottom: coasted={coasted} live_edge={live_edge}"
		);
		assert!(
			view.following && !view.left_live_edge,
			"kinetic arrival at the bottom should resume following"
		);
	}

	#[test]
	fn channel_switch_restoring_near_bottom_anchor_keeps_left_live_edge() {
		let mut state = State {
			selected: Some(Id(20)),
			revision: 1,
			demo: true,
			..Default::default()
		};
		for id in 1..=80 {
			state
				.timeline
				.insert(text_message(id), false, false)
				.unwrap();
		}
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut view = TimelineView::default();
		let mut avatars = crate::avatars::Avatars::default();
		let mut frame_number = 0;
		let mut frame = |view: &mut TimelineView, state: &mut State| {
			frame_number += 1;
			let output = ctx.run_ui(
				egui::RawInput {
					focused: true,
					time: Some(f64::from(frame_number) / 60.0),
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 600.0),
					)),
					..Default::default()
				},
				|ui| {
					view.show(
						ui,
						state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					)
				},
			);
			output.drop_without_applying_deltas();
		};
		for _ in 0..8 {
			frame(&mut view, &mut state);
		}
		assert!(view.following);
		let near_bottom = (view.scroll_offset - 1.5).max(0.0);
		let (index, _, top) = visible_range(&view.rows, near_bottom, near_bottom);
		let anchor = view.rows[index].0;
		state.remember_reading(
			Id(20),
			client_core::ReadingCursor {
				message: Some(anchor),
				inset: near_bottom - top,
			},
		);
		// Switch away while following is cleared so returning restores the saved near-bottom anchor.
		view.following = false;
		view.left_live_edge = true;
		view.anchor = Some((anchor, near_bottom - top));
		state.selected = Some(Id(21));
		frame(&mut view, &mut state);
		state.selected = Some(Id(20));
		for _ in 0..4 {
			frame(&mut view, &mut state);
		}
		assert!(
			!view.following && view.left_live_edge,
			"restoring a near-bottom anchor must preserve left_live_edge and stay off the live edge"
		);
	}
	#[test]
	fn native_layout_virtualizes_preserves_anchor_and_jumps_after_scrolling() {
		for (width, dark) in [(900.0, true), (360.0, false)] {
			let mut state = State {
				selected: Some(Id(20)),
				revision: 1,
				demo: true,
				..Default::default()
			};
			for id in 1..=500 {
				state
					.timeline
					.insert(text_message(id), false, false)
					.unwrap();
			}
			let ctx = egui::Context::default();
			crate::design::apply(&ctx);
			ctx.set_visuals(if dark {
				egui::Visuals::dark()
			} else {
				egui::Visuals::light()
			});
			let mut view = TimelineView::default();
			let mut avatars = crate::avatars::Avatars::default();
			let mut render = |view: &mut TimelineView, state: &mut State| {
				ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(width, 600.0),
						)),
						..Default::default()
					},
					|ui| {
						view.show(
							ui,
							state,
							&mut None,
							&mut None,
							(
								&mut avatars,
								&mut crate::profiles::ProfileSession::default(),
							),
							None,
						);
					},
				)
				.drop_without_applying_deltas();
			};
			for _ in 0..8 {
				render(&mut view, &mut state);
			}
			assert!(view.following);
			assert!(
				view.heights.len() < 60,
				"Only visible rows and overscan are measured, got {}",
				view.heights.len()
			);
			state
				.timeline
				.insert(text_message(501), false, false)
				.unwrap();
			state.revision += 1;
			render(&mut view, &mut state);
			assert!(
				view.following,
				"An arriving message must keep the live edge sticky"
			);
			view.following = false;
			view.anchor = Some((Id(200), 5.0));
			view.revision = u64::MAX;
			for _ in 0..8 {
				render(&mut view, &mut state);
			}
			assert!(!view.following);
			let anchor = view.anchor.unwrap();
			assert_eq!(anchor.0, Id(200));
			// A newly measured leading row while browsing must not opt into the
			// bottom restoration used for a following layout retry.
			let (key, height) = view.heights[&Id(199)];
			assert!(height > 1.0);
			let reflows = view.reflow_frames;
			view.heights.insert(Id(199), (key, 1.0));
			view.revision = u64::MAX;
			render(&mut view, &mut state);
			assert!(view.reflow_frames > reflows);
			assert!(!view.following && !view.jump);
			assert_eq!(view.anchor, Some(anchor));
			crate::MessagingUi::default().apply_reading_preferences(
				&ctx,
				model::ReadingPreferences {
					zoom_percent: 125,
					..Default::default()
				},
			);
			for _ in 0..8 {
				render(&mut view, &mut state);
			}
			assert_eq!(
				view.anchor.unwrap().0,
				anchor.0,
				"Reading zoom preserves the anchored message"
			);
			state.timeline.insert(text_message(0), false, true).unwrap();
			state.revision += 1;
			for _ in 0..4 {
				render(&mut view, &mut state);
			}
			assert_eq!(view.anchor.unwrap().0, anchor.0);
			state.set_preserve_deleted_messages(true);
			state.timeline.delete(anchor.0).unwrap();
			state.revision += 1;
			for _ in 0..4 {
				render(&mut view, &mut state);
			}
			assert_eq!(
				view.anchor.unwrap().0,
				anchor.0,
				"Deleting the anchored row keeps that message visible"
			);
			assert!(view.heights.contains_key(&anchor.0));
			view.jump = true;
			view.following = true;
			for _ in 0..8 {
				render(&mut view, &mut state);
			}
			assert!(
				view.following,
				"Explicit jump must override persisted scroll state"
			);
		}
	}
	#[test]
	fn switching_cached_chats_keeps_message_positions_stable() {
		for (width, count) in [(900.0, 2), (360.0, 50)] {
			let mut state = test_support::demo_state();
			let ctx = egui::Context::default();
			crate::design::apply(&ctx);
			let mut view = TimelineView::default();
			let mut avatars = crate::avatars::Avatars::default();
			let mut render = |state: &mut State, events: Vec<egui::Event>| {
				let output = ctx.run_ui(
					egui::RawInput {
						events,
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(width, 480.0),
						)),
						..Default::default()
					},
					|ui| {
						view.show(
							ui,
							state,
							&mut None,
							&mut None,
							(
								&mut avatars,
								&mut crate::profiles::ProfileSession::default(),
							),
							None,
						)
					},
				);
				let y = output.shapes.iter().find_map(|shape| match &shape.shape {
					egui::Shape::Text(text) if text.galley.text().contains("Switch anchor") => {
						Some(text.pos.y)
					}
					_ => None,
				});
				output.drop_without_applying_deltas();
				(
					y,
					view.scroll_offset,
					view.following,
					view.hold_read_ack,
					view.anchor,
				)
			};
			for channel in [Id(20), Id(21)] {
				state.select(channel);
				state.history(None);
				let messages = (0..count)
					.map(|index| {
						let mut message = text_message(1000 * channel.0 + index);
						message.channel = channel;
						message.content = if index == count - 1 {
							"Switch anchor".into()
						} else {
							"A wrapped synthetic message with different measured and estimated heights. ".repeat(3)
						};
						message
					})
					.collect();
				state.apply(client_core::Envelope {
					generation: state.generation,
					event: client_core::Event::History {
						channel,
						request: state.request,
						older: false,
						messages,
					},
				});
				for _ in 0..6 {
					render(&mut state, vec![]);
				}
			}
			for channel in [Id(20), Id(21), Id(20)] {
				// A newer message known from channel metadata makes the cached window revalidate.
				state.observe_last_message(channel, Id(1000 * channel.0 + count));
				assert!(matches!(
					state.select(channel),
					Some(client_core::Command::History { .. })
				));
				assert!(state.history_pending);
				let first = render(&mut state, vec![])
					.0
					.expect("cached switch must paint last message");
				for _ in 0..4 {
					let next = render(&mut state, vec![])
						.0
						.expect("settled chat must paint last message");
					assert!(
						(first - next).abs() <= 1.0,
						"cached switch moved from {first} to {next} at width {width}"
					);
				}
				let messages = state.timeline.iter().cloned().collect();
				state.apply(client_core::Envelope {
					generation: state.generation,
					event: client_core::Event::History {
						channel,
						request: state.request,
						older: false,
						messages,
					},
				});
				let refreshed = render(&mut state, vec![])
					.0
					.expect("refreshed chat must paint last message");
				assert!(
					(first - refreshed).abs() <= 1.0,
					"refresh moved from {first} to {refreshed} at width {width}"
				);
			}
			if count == 50 {
				let (_, bottom, _, _, _) = render(&mut state, vec![]);
				let up = vec![
					egui::Event::PointerMoved(egui::pos2(width / 2.0, 240.0)),
					egui::Event::MouseWheel {
						unit: egui::MouseWheelUnit::Point,
						delta: egui::vec2(0.0, 4_000.0),
						modifiers: egui::Modifiers::NONE,
						phase: egui::TouchPhase::Move,
						source: egui::MouseWheelSource::Unknown,
					},
				];
				let mut left = bottom;
				let mut pinned = None;
				for _ in 0..6 {
					let frame = render(&mut state, up.clone());
					left = frame.1;
					pinned = frame.4;
				}
				let (pinned_id, _) = pinned.expect("scrolled channel has an anchor");
				assert!(
					left + 200.0 < bottom,
					"scroll left the live edge at {left}, bottom was {bottom}"
				);
				state.select(Id(21));
				render(&mut state, vec![]);
				assert!(
					state.select(Id(20)).is_none(),
					"a parked page scrolls locally"
				);
				let mut back = (None, 0.0, true, false, None);
				for _ in 0..8 {
					back = render(&mut state, vec![]);
				}
				assert_eq!(back.4.map(|(id, _)| id), Some(pinned_id));
				assert!(
					(back.1 - left).abs() <= 1.0,
					"loaded return moved from {left} to {}",
					back.1
				);
				assert!(!back.2 && !back.3);
				state.select(Id(21));
				render(&mut state, vec![]);
				state.clear_cached_history();
				let command = state.select(Id(20));
				let client_core::Command::History {
					before: None,
					after: Some(after),
					..
				} = command.expect("an evicted page requests history")
				else {
					panic!("evicted return did not request the page after the pinned message");
				};
				let saved = state
					.reading(Id(20))
					.expect("evicted channel keeps its cursor");
				let pinned_id = saved.message.expect("evicted cursor names a message");
				assert_eq!(after.0, pinned_id.0 - 1);
				let pinned_inset = saved.inset;
				let messages = (0..40)
					.map(|index| {
						let mut message = text_message(pinned_id.0 + index);
						message.channel = Id(20);
						message.content = "A wrapped synthetic message with different measured and estimated heights. ".repeat(3);
						message
					})
					.collect();
				state.apply(client_core::Envelope {
					generation: state.generation,
					event: client_core::Event::History {
						channel: Id(20),
						request: state.request,
						older: false,
						messages,
					},
				});
				let mut back = (None, 0.0, true, false, None);
				for _ in 0..8 {
					back = render(&mut state, vec![]);
				}
				assert_eq!(back.4.map(|(id, _)| id), Some(pinned_id));
				assert!((back.1 - pinned_inset).abs() <= 1.0);
				assert!(!back.2 && !back.3);
			}
		}
	}

	#[test]
	fn resident_preview_renders_only_selected_rows_while_revalidating() {
		fn collect(shape: &egui::Shape, labels: &mut Vec<String>) {
			match shape {
				egui::Shape::Text(text) => labels.push(text.galley.job.text.clone()),
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						collect(shape, labels);
					}
				}
				_ => {}
			}
		}
		for (width, dark) in [(900.0, true), (360.0, false)] {
			for deleted_only in [false, true] {
				let mut state = test_support::demo_state();
				state.timeline.clear();
				state.history(None);
				let messages = (500..550)
					.map(|id| {
						let mut message = text_message(id);
						message.content = format!("Resident alpha row {id}");
						message
					})
					.collect();
				state.apply(client_core::Envelope {
					generation: state.generation,
					event: client_core::Event::History {
						channel: Id(20),
						request: state.request,
						older: false,
						messages,
					},
				});
				if deleted_only {
					state.set_preserve_deleted_messages(true);
					state.apply(client_core::Envelope {
						generation: state.generation,
						event: client_core::Event::DeleteBulk {
							channel: Id(20),
							ids: (500..550).map(Id).collect(),
						},
					});
				}
				let expected: Vec<_> = state.timeline.row_ids().collect();
				assert_eq!(expected.len(), 50);
				let ctx = egui::Context::default();
				crate::design::apply(&ctx);
				ctx.set_visuals(if dark {
					egui::Visuals::dark()
				} else {
					egui::Visuals::light()
				});
				let mut view = TimelineView::default();
				let mut avatars = crate::avatars::Avatars::default();
				let mut render = |view: &mut TimelineView, state: &mut State| {
					let output = ctx.run_ui(
						egui::RawInput {
							screen_rect: Some(egui::Rect::from_min_size(
								egui::Pos2::ZERO,
								egui::vec2(width, 480.0),
							)),
							..Default::default()
						},
						|ui| {
							view.show(
								ui,
								state,
								&mut None,
								&mut None,
								(
									&mut avatars,
									&mut crate::profiles::ProfileSession::default(),
								),
								None,
							);
							assert!(ui.min_rect().right() <= ui.max_rect().right() + 1.0);
						},
					);
					assert!(
						output
							.platform_output
							.commands
							.iter()
							.all(|command| matches!(
								command,
								egui::OutputCommand::TextSelectionSettled(_)
							))
					);
					let mut labels = vec![];
					for shape in &output.shapes {
						collect(&shape.shape, &mut labels);
					}
					output.drop_without_applying_deltas();
					labels
				};
				for _ in 0..6 {
					render(&mut view, &mut state);
				}
				assert!(matches!(
					state.select(Id(21)),
					Some(client_core::Command::History {
						channel: Id(21),
						before: None,
						..
					})
				));
				let labels = render(&mut view, &mut state);
				assert!(view.rows.is_empty());
				assert!(!labels.iter().any(|text| text.contains("Resident alpha")));
				let mut beta = text_message(900);
				beta.channel = Id(21);
				beta.content = "Resident beta content".into();
				state.apply(client_core::Envelope {
					generation: state.generation,
					event: client_core::Event::History {
						channel: Id(21),
						request: state.request,
						older: false,
						messages: vec![beta],
					},
				});
				for _ in 0..3 {
					render(&mut view, &mut state);
				}
				assert_eq!(
					view.rows.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
					vec![INTRO, Id(900)]
				);
				// A newer message known from channel metadata makes the window a preview to revalidate.
				state.observe_last_message(Id(20), Id(600));
				assert!(matches!(
					state.select(Id(20)),
					Some(client_core::Command::History {
						channel: Id(20),
						before: None,
						..
					})
				));
				assert_eq!(state.freshness, model::Freshness::Loading);
				assert!(state.history_pending);
				assert_eq!(state.timeline.row_ids().collect::<Vec<_>>(), expected);
				for _ in 0..6 {
					render(&mut view, &mut state);
				}
				let labels = render(&mut view, &mut state);
				assert!(!labels.iter().any(|text| text.contains("Resident beta")));
				assert_eq!(
					view.rows.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
					expected
				);
				assert!(
					view.rows
						.iter()
						.all(|(_, height)| height.is_finite() && *height > 0.0)
				);
				assert!(
					view.following,
					"Resident navigation starts at the latest loaded row"
				);
				assert!(
					view.mark_read.is_none(),
					"Unrevalidated resident rows must not acknowledge read state"
				);
				assert!(labels.iter().any(|text| text.contains("Resident alpha")));
				if deleted_only {
					assert!(state.timeline.is_empty());
					assert!(!labels.iter().any(|text| text == "Message deleted"));
				}
			}
		}
	}

	#[test]
	fn mixed_height_virtualization_visits_only_viewport() {
		let rows: Vec<_> = (1..=500)
			.map(|id| (Id(id), if id % 2 == 0 { 100.0 } else { 40.0 }))
			.collect();
		let (start, end, top) = visible_range(&rows, 1000.0, 1500.0);
		assert!(start > 0);
		assert!(end - start < 12);
		assert!(top <= 1000.0);
		assert_eq!(visible_range(&[], 0.0, 100.0), (0, 0, 0.0));
		let neighbors = [(Id(1), 40.0), (Id(3), 100.0), (Id(4), 60.0)];
		assert_eq!(visible_range(&neighbors, 40.0, 100.0), (1, 2, 40.0));
		assert_eq!(anchor_offset(&neighbors, Id(2), 25.0), 40.0);
		assert_eq!(anchor_offset(&neighbors, Id(5), 25.0), 140.0);
		assert_eq!(anchor_offset(&neighbors, Id(3), 25.0), 65.0);
		assert_eq!(anchor_offset(&neighbors, Id(3), -25.0), 15.0);
		assert_eq!(anchor_offset(&neighbors, Id(3), -100.0), 0.0);
		assert_eq!(anchor_offset(&neighbors, Id(3), 200.0), 140.0);
		assert_eq!(anchor_offset(&[], Id(2), 25.0), 0.0);
	}

	/// Checks that the hidden-blocked-messages tweak leaves out a blocked user's messages,
	/// keeps everyone else's, and restores them when the tweak is switched off.
	#[test]
	fn hidden_blocked_messages_tweak_leaves_out_blocked_authors() {
		/// Collects the text of every painted shape, recursing into shape groups.
		fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
			match shape {
				egui::Shape::Text(text) => out.push(text.galley.job.text.clone()),
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						texts(shape, out);
					}
				}
				_ => {}
			}
		}
		let mut state = test_support::demo_state();
		state.read_state.reset();
		state.timeline.clear();
		let channel = state.selected.unwrap();
		for (id, author, body) in [
			(41, 701, "Visible synthetic body"),
			(42, 777, "Blocked synthetic body"),
			(43, 701, "Later synthetic body"),
		] {
			let mut message = text_message(id);
			message.channel = channel;
			message.author.id = Id(author);
			message.author.name = format!("Synthetic author {author}");
			message.content = body.into();
			state.timeline.insert(message, false, false).unwrap();
		}
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::UserAction(client_core::user_actions::Event::Relationship {
				user: Id(777),
				blocked: true,
			}),
		});
		assert_eq!(state.user_blocked(Id(777)), Some(true));
		let ctx = egui::Context::default();
		let mut view = TimelineView::default();
		let mut avatars = crate::avatars::Avatars::default();
		let mut render = |view: &mut TimelineView, state: &mut State, hide: bool| {
			let mut labels = Vec::new();
			for _ in 0..3 {
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(600.0, 600.0),
						)),
						..Default::default()
					},
					|ui| {
						crate::interface_tweaks::publish(
							ui.ctx(),
							&std::sync::Arc::new(
								hide.then_some(extensions::InterfaceTweak::HiddenBlockedMessages)
									.into_iter()
									.collect(),
							),
						);
						view.show(
							ui,
							state,
							&mut None,
							&mut None,
							(
								&mut avatars,
								&mut crate::profiles::ProfileSession::default(),
							),
							None,
						);
					},
				);
				labels.clear();
				for shape in &output.shapes {
					texts(&shape.shape, &mut labels);
				}
				output.drop_without_applying_deltas();
			}
			labels
		};
		let shown = |labels: &[String], body: &str| labels.iter().any(|text| text.contains(body));
		let row_ids = |view: &TimelineView| {
			view.rows
				.iter()
				.map(|(id, _)| *id)
				.filter(|id| *id != INTRO)
				.collect::<Vec<_>>()
		};
		// Without a hide filter the blocked message folds into a row of its own, like Discord.
		let folded = render(&mut view, &mut state, false);
		assert!(
			!shown(&folded, "Blocked synthetic body"),
			"folded without the tweak"
		);
		assert_eq!(row_ids(&view), vec![Id(41), Id(42), Id(43)]);
		assert!(view.folds.get(&Id(42)).is_some_and(|fold| !fold.expanded));
		// Jumping to a folded message opens its run so the target has a row to land on.
		state.search_target = Some(Id(42));
		let opened = render(&mut view, &mut state, false);
		assert!(
			shown(&opened, "Blocked synthetic body"),
			"jumping to it opens the run"
		);
		assert!(view.folds.get(&Id(42)).is_some_and(|fold| fold.expanded));
		// The tweak removes the row outright: no folded bar is left behind.
		let hidden = render(&mut view, &mut state, true);
		assert!(
			!shown(&hidden, "Blocked synthetic body"),
			"hidden with the tweak"
		);
		assert_eq!(row_ids(&view), vec![Id(41), Id(43)]);
		assert!(view.folds.is_empty());
		assert!(shown(&hidden, "Visible synthetic body") && shown(&hidden, "Later synthetic body"));
		let restored = render(&mut view, &mut state, false);
		assert!(
			shown(&restored, "Blocked synthetic body"),
			"switching off restores the opened run"
		);
	}

	/// Checks that with the double-click tweak, double-clicking beside your own message starts
	/// editing it and beside someone else's starts a reply, while the reaction preset stays idle.
	#[test]
	fn double_click_tweak_edits_own_message_and_replies_to_others() {
		let mut state = test_support::demo_state();
		state.read_state.reset();
		state.timeline.clear();
		let channel = state.selected.unwrap();
		let me = state.user.as_ref().unwrap().clone();
		for (id, author, body) in [
			(51, Id(701), "Their synthetic body"),
			(52, me.id, "Own synthetic body"),
		] {
			let mut message = text_message(id);
			message.channel = channel;
			message.author.id = author;
			message.content = body.into();
			state.timeline.insert(message, false, false).unwrap();
		}
		let ctx = egui::Context::default();
		let mut view = TimelineView {
			double_click_reaction: Some("🎉"),
			..Default::default()
		};
		let mut avatars = crate::avatars::Avatars::default();
		let mut editing = None;
		let mut time = 0.0;
		let mut render = |view: &mut TimelineView,
		                  state: &mut State,
		                  editing: &mut Option<(Id, Id, String)>,
		                  events: Vec<egui::Event>| {
			time += 1.0 / 60.0;
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(700.0, 600.0),
					)),
					time: Some(time),
					events,
					..Default::default()
				},
				|ui| {
					crate::interface_tweaks::publish(
						ui.ctx(),
						&std::sync::Arc::new(
							[extensions::InterfaceTweak::DoubleClickReplyEdit].into(),
						),
					);
					view.show(
						ui,
						state,
						editing,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					);
				},
			);
			let mut rows = Vec::new();
			let mut stack: Vec<&egui::Shape> = output.shapes.iter().map(|s| &s.shape).collect();
			while let Some(shape) = stack.pop() {
				match shape {
					egui::Shape::Text(text) => rows.push((
						text.galley.job.text.clone(),
						text.pos.y + text.galley.size().y * 0.5,
					)),
					egui::Shape::Vec(shapes) => stack.extend(shapes),
					_ => {}
				}
			}
			output.drop_without_applying_deltas();
			rows
		};
		let mut double_click = |view: &mut TimelineView,
		                        state: &mut State,
		                        editing: &mut Option<(Id, Id, String)>,
		                        body: &str| {
			let mut rows = Vec::new();
			for _ in 0..30 {
				rows = render(view, state, editing, vec![]);
			}
			let y = rows
				.iter()
				.find_map(|(text, y)| (text == body).then_some(*y))
				.expect("message laid out");
			let pos = egui::pos2(650.0, y);
			for _ in 0..2 {
				for pressed in [true, false] {
					render(
						view,
						state,
						editing,
						vec![
							egui::Event::PointerMoved(pos),
							egui::Event::PointerButton {
								pos,
								button: egui::PointerButton::Primary,
								pressed,
								modifiers: egui::Modifiers::NONE,
							},
						],
					);
				}
			}
		};
		double_click(&mut view, &mut state, &mut editing, "Their synthetic body");
		assert_eq!(state.reply_target(), Some(Id(51)));
		assert!(editing.is_none(), "someone else's message is not edited");
		state.reply = None;
		double_click(&mut view, &mut state, &mut editing, "Own synthetic body");
		assert_eq!(
			editing.as_ref().map(|(_, id, text)| (*id, text.as_str())),
			Some((Id(52), "Own synthetic body"))
		);
		assert!(
			state.reply.is_none(),
			"your own message is edited, not replied to"
		);
		assert!(view.reaction.is_none(), "the reaction preset stays idle");
	}

	#[test]
	fn deleted_only_timeline_keeps_content_without_service_actions() {
		fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
			match shape {
				egui::Shape::Text(text) => out.push(text.galley.job.text.clone()),
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						texts(shape, out);
					}
				}
				_ => {}
			}
		}
		for (width, dark) in [(240.0, false), (600.0, true)] {
			let mut state = test_support::demo_state();
			state.read_state.reset();
			state.timeline.clear();
			let mut message = text_message(42);
			message.channel = state.selected.unwrap();
			message.author.name = "Deleted synthetic author".into();
			message.content = "||Deleted synthetic body||".into();
			state
				.timeline
				.insert(message.clone(), false, false)
				.unwrap();
			let ctx = egui::Context::default();
			ctx.set_visuals(if dark {
				egui::Visuals::dark()
			} else {
				egui::Visuals::light()
			});
			let mut view = TimelineView::default();
			let mut avatars = crate::avatars::Avatars::default();
			let mut render = |view: &mut TimelineView, state: &mut State| {
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(width, 480.0),
						)),
						..Default::default()
					},
					|ui| {
						view.show(
							ui,
							state,
							&mut None,
							&mut None,
							(
								&mut avatars,
								&mut crate::profiles::ProfileSession::default(),
							),
							None,
						);
						assert!(ui.min_rect().right() <= ui.max_rect().right() + 1.0);
					},
				);
				assert!(
					output
						.platform_output
						.commands
						.iter()
						.all(|command| matches!(
							command,
							egui::OutputCommand::TextSelectionSettled(_)
						))
				);
				let mut labels = vec![];
				for shape in &output.shapes {
					texts(&shape.shape, &mut labels);
				}
				output.drop_without_applying_deltas();
				labels
			};
			for _ in 0..3 {
				render(&mut view, &mut state);
			}
			view.revealed
				.insert(message.id, Revealed::new(&message, u32::MAX, true));
			view.viewing = Some((message.id, Id(9)));
			view.toolbar = Some((message.id, egui::Rect::EVERYTHING));
			state.set_preserve_deleted_messages(true);
			state.timeline.delete(message.id).unwrap();
			state.revision += 1;
			for _ in 0..3 {
				render(&mut view, &mut state);
			}
			let labels = render(&mut view, &mut state);
			assert!(state.timeline.is_empty());
			assert_eq!(state.timeline.row_count(), 1);
			assert!(state.timeline.get_display(message.id).is_some());
			assert!(!view.rows.is_empty());
			assert!(
				labels
					.iter()
					.any(|label| label.contains("Deleted synthetic author"))
			);
			assert!(
				labels
					.iter()
					.any(|label| label.contains("Deleted synthetic body"))
			);
			for text in ["Reply", "Open in Discord"] {
				assert!(
					!labels.iter().any(|label| label.contains(text)),
					"Deleted row exposed service action {text}"
				);
			}
			assert!(view.reaction.is_none());
			let selected = state.channel(state.selected.unwrap()).unwrap();
			assert_ne!(selected.last_message, Some(message.id));
			assert_eq!(view.mark_read, selected.last_message);
		}
	}
	#[test]
	fn channel_rename_invalidates_offscreen_reference_heights() {
		check_channel_rename_heights();
	}

	fn check_channel_rename_heights() {
		let message = Message {
			poll: None,
			sticker_items: vec![],
			id: Id(1),
			channel: Id(2),
			author: model::User {
				id: Id(3),
				name: "Synthetic".into(),
				avatar: None,
				webhook: false,
				kind: Default::default(),
				discriminator: 0,
				username: None,
				primary_guild: None,
				cosmetics: None,
			},
			content: "<#4> ".repeat(12),
			author_nick: None,
			author_roles: vec![],
			mention_roles: vec![],
			mention_everyone: false,
			suppress_notifications: false,
			mentions: vec![],
			reactions: Some(vec![]),
			edited: false,
			edited_at: None,
			revision: 0,
			nonce: None,
			reply_to: None,
			kind: 0,
			reply_deleted: false,
			interaction: None,
			forwarded: false,
			forward_origin: None,
			unsupported: false,
			extra_content: Default::default(),
			components: vec![],
			application_id: None,
			ephemeral: false,
			flags: 0,
			embeds: vec![],
			embeds_suppressed: false,
			attachments: vec![],
		};
		let message_key = layout_key(&message);
		let mut tail = message.clone();
		tail.id = Id(2);
		tail.content = "ordinary text ".repeat(350);
		let mut state = State {
			demo: true,
			selected: Some(Id(2)),
			revision: 1,
			..Default::default()
		};
		state.channels.push(model::Channel {
			user_limit: None,
			bitrate: None,
			slowmode: 0,
			id: Id(4),
			guild: Some(Id(5)),
			name: "a".into(),
			kind: 0,
			parent_id: None,
			position: 0,
			recipients: vec![],
			member_list_id: None,
			tags: None,
			message_count: None,
			icon: None,
			last_message: None,
			owner: None,
		});
		// Channel names are shown only with view and read permission.
		state.user = Some(model::User {
			id: Id(9),
			name: "Synthetic viewer".into(),
			avatar: None,
			webhook: false,
			kind: Default::default(),
			discriminator: 0,
			username: None,
			primary_guild: None,
			cosmetics: None,
		});
		state.guilds.push(model::Guild {
			banner: None,
			id: Id(5),
			name: "Synthetic".into(),
			icon: None,
			emojis: None,
			stickers: None,
			default_message_notifications: None,
			premium_tier: None,
			premium_subscription_count: None,
			premium_progress_bar_enabled: None,
		});
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		state.timeline.insert(message, false, false).unwrap();
		state.timeline.insert(tail, false, false).unwrap();
		let mut view = TimelineView {
			channel: state.selected,
			anchor: Some((Id(1), 0.0)),
			..Default::default()
		};
		let mut images = crate::avatars::Avatars::default();
		let context = egui::Context::default();
		let render =
			|view: &mut TimelineView, state: &mut State, images: &mut crate::avatars::Avatars| {
				context
					.run_ui(
						egui::RawInput {
							screen_rect: Some(egui::Rect::from_min_size(
								egui::Pos2::ZERO,
								egui::vec2(360.0, 300.0),
							)),
							..Default::default()
						},
						|ui| {
							view.show(
								ui,
								state,
								&mut None,
								&mut None,
								(images, &mut crate::profiles::ProfileSession::default()),
								None,
							)
						},
					)
					.drop_without_applying_deltas();
			};
		for _ in 0..3 {
			render(&mut view, &mut state, &mut images);
		}
		let short_height = view.heights[&Id(1)].1;
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::Message(test_support::message(1_000_000, Id(4))),
		});
		render(&mut view, &mut state, &mut images);
		assert_eq!(view.heights[&Id(1)].1, short_height);
		view.following = false;
		view.anchor = Some((Id(2), 400.0));
		view.revision = u64::MAX;
		for _ in 0..3 {
			render(&mut view, &mut state, &mut images);
		}
		assert_eq!(view.heights[&Id(1)].1, short_height);
		assert_eq!(view.anchor.unwrap().0, Id(2));
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::ChannelChanged(model::ChannelPatch {
				user_limit: model::Patch::Absent,
				bitrate: model::Patch::Absent,
				slowmode: model::Patch::Absent,
				id: Id(4),
				name: model::Patch::Value("a-much-longer-channel-reference".into()),
				last_message: model::Patch::Absent,
				parent_id: model::Patch::Absent,
				position: model::Patch::Absent,
				kind: model::Patch::Absent,
				message_count: model::Patch::Absent,
				tags: model::Patch::Absent,
				icon: model::Patch::Absent,
				owner: model::Patch::Absent,
			}),
		});
		assert_eq!(layout_key(state.timeline.get(Id(1)).unwrap()), message_key);
		render(&mut view, &mut state, &mut images);
		assert!(
			!view.heights.contains_key(&Id(1)),
			"An offscreen row must lose its old label-dependent height even though its message did not change"
		);
		view.following = false;
		view.anchor = Some((Id(1), 0.0));
		view.revision = u64::MAX;
		for _ in 0..3 {
			render(&mut view, &mut state, &mut images);
		}
		assert!(
			view.heights[&Id(1)].1 > short_height + 20.0,
			"The renamed references must be measured with their new wrapped labels"
		);
		assert!(images.take_requests().is_empty());
	}

	#[test]
	fn same_id_revision_reset_does_not_reuse_reveal_or_height() {
		let mut message = Message {
			poll: None,
			sticker_items: vec![],
			reactions: Some(vec![]),
			id: Id(1),
			channel: Id(2),
			author: model::User {
				id: Id(3),
				name: "Synthetic".into(),
				avatar: None,
				webhook: false,
				kind: Default::default(),
				discriminator: 0,
				username: None,
				primary_guild: None,
				cosmetics: None,
			},
			content: "||old revealed content||".into(),
			edited: false,
			edited_at: None,
			revision: 0,
			nonce: None,
			reply_to: None,
			kind: 0,
			reply_deleted: false,
			interaction: None,
			forwarded: false,
			forward_origin: None,
			unsupported: false,
			extra_content: Default::default(),
			components: vec![],
			application_id: None,
			ephemeral: false,
			flags: 0,
			embeds: vec![],
			attachments: vec![],
			author_nick: None,
			author_roles: vec![],
			mention_roles: vec![],
			mention_everyone: false,
			suppress_notifications: false,
			mentions: Vec::new(),
			embeds_suppressed: false,
		};
		let mut view = TimelineView {
			channel: Some(Id(2)),
			..Default::default()
		};
		view.revealed
			.insert(message.id, Revealed::new(&message, u32::MAX, true));
		view.heights
			.insert(message.id, (layout_key(&message), 4000.0));
		message.content = "||new concealed content||".into();
		let current_key = layout_key(&message);
		assert_ne!(view.heights[&message.id].0, current_key);
		let mut state = State {
			selected: Some(Id(2)),
			revision: 1,
			..Default::default()
		};
		state.timeline.insert(message, false, false).unwrap();
		let context = egui::Context::default();
		// Match dimensions so this specifically exercises content invalidation, not resize.
		let output = context.run_ui(Default::default(), |ui| {
			view.width = ui.available_width();
			view.text_size = egui::TextStyle::Body.resolve(ui.style()).size;
			view.scale = ui.ctx().pixels_per_point();
			view.show(
				ui,
				&mut state,
				&mut None,
				&mut None,
				(
					&mut crate::avatars::Avatars::default(),
					&mut crate::profiles::ProfileSession::default(),
				),
				None,
			);
		});
		output.drop_without_applying_deltas();
		assert!(view.revealed.is_empty());
		assert_eq!(
			view.heights[&Id(1)].0,
			row_key(
				state.timeline.get(Id(1)).unwrap(),
				RowGrouping::FIRST,
				None,
				&state
			)
		);
		assert!(
			view.heights[&Id(1)].1 < 210.0,
			"A short concealed message must keep a compact row even in an unbounded scroll layout: {}",
			view.heights[&Id(1)].1
		);
	}
	#[test]
	fn embed_cards_conceal_spoilers_and_invalidate_reveals_on_embed_only_edits() {
		fn painted_text(shape: &egui::Shape, text: &mut String) {
			match shape {
				egui::Shape::Text(value) => text.push_str(&value.galley.job.text),
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						painted_text(shape, text);
					}
				}
				_ => {}
			}
		}
		let mut message = Message {
			poll: None,
			sticker_items: vec![],
			reactions: Some(vec![]),
			id: Id(1),
			channel: Id(2),
			author: model::User {
				id: Id(3),
				name: "Synthetic".into(),
				avatar: None,
				webhook: false,
				kind: Default::default(),
				discriminator: 0,
				username: None,
				primary_guild: None,
				cosmetics: None,
			},
			content: "Ordinary text".into(),
			edited: false,
			edited_at: None,
			revision: 0,
			nonce: None,
			reply_to: None,
			kind: 0,
			reply_deleted: false,
			interaction: None,
			forwarded: false,
			forward_origin: None,
			unsupported: false,
			extra_content: Default::default(),
			components: vec![],
			application_id: None,
			ephemeral: false,
			flags: 0,
			attachments: vec![],
			author_nick: None,
			author_roles: vec![],
			mention_roles: vec![],
			mention_everyone: false,
			suppress_notifications: false,
			mentions: Vec::new(),
			embeds_suppressed: false,
			embeds: vec![model::Embed {
				kind: "rich".into(),
				title: Some("||Hidden title||".into()),
				description: Some("Embed description".into()),
				image: Some(model::EmbedMedia {
					url: Some("https://example.com/image.png".into()),
					width: 320,
					height: 120,
					..Default::default()
				}),
				..Default::default()
			}],
		};
		// A card near the viewport bottom retains its natural height.
		let ctx = egui::Context::default();
		let mut output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(480.0, 80.0),
				)),
				..Default::default()
			},
			|ui| {
				let mut profile = crate::profiles::ProfileSession::default();
				let _ = super::super::embeds::show(
					ui,
					&message,
					&mut FormatCache::default(),
					&mut crate::avatars::Avatars::default(),
					&mut None,
					&mut None,
					&mut crate::attachments::DownloadUi::default(),
					&mut crate::audio::AudioUi::default(),
					None,
					&mut profile,
					&State {
						demo: true,
						..Default::default()
					},
					crate::design::MessageCardSurface::Conversation,
					Some(0),
					None,
				);
				assert!(
					ui.min_rect().height() > 120.0,
					"card must fit its full image plus text even in an 80 pt viewport"
				);
			},
		);
		output.textures_delta.clear();
		let mut state = State {
			demo: true,
			selected: Some(Id(2)),
			..Default::default()
		};
		state
			.timeline
			.insert(message.clone(), false, false)
			.unwrap();
		let mut view = TimelineView {
			channel: state.selected,
			..Default::default()
		};
		let mut images = crate::avatars::Avatars::default();
		let ctx = egui::Context::default();
		let render =
			|view: &mut TimelineView, state: &mut State, images: &mut crate::avatars::Avatars| {
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(900.0, 900.0),
						)),
						..Default::default()
					},
					|ui| {
						view.show(
							ui,
							state,
							&mut None,
							&mut None,
							(images, &mut crate::profiles::ProfileSession::default()),
							None,
						)
					},
				);
				assert!(
					output.platform_output.commands.is_empty(),
					"Rendering must not open external links"
				);
				let mut text = String::new();
				for shape in &output.shapes {
					painted_text(&shape.shape, &mut text);
				}
				output.drop_without_applying_deltas();
				text
			};
		render(&mut view, &mut state, &mut images);
		let concealed = render(&mut view, &mut state, &mut images);
		assert!(concealed.contains("Reveal spoiler"));
		assert!(!concealed.contains("Hidden title"));
		assert!(!concealed.contains("Embed description"));
		view.revealed
			.insert(message.id, Revealed::new(&message, u32::MAX, true));
		let revealed = render(&mut view, &mut state, &mut images);
		assert!(revealed.contains("Hidden title"));
		assert!(revealed.contains("Embed description"));
		assert!(
			images.take_requests().is_empty(),
			"Demo images never enqueue network requests"
		);
		let previous_key = layout_key(&message);
		message.embeds[0].title = Some("||Changed secret||".into());
		assert_ne!(previous_key, layout_key(&message));
		state.timeline.insert(message.clone(), true, false).unwrap();
		state.revision += 1;
		let changed = render(&mut view, &mut state, &mut images);
		assert!(view.revealed.is_empty());
		assert!(!changed.contains("Changed secret"));
		message.embeds[0].title = Some("Visible title".into());
		message.embeds_suppressed = true;
		state.timeline.insert(message.clone(), true, false).unwrap();
		state.revision += 1;
		let suppressed = render(&mut view, &mut state, &mut images);
		assert!(!suppressed.contains("Visible title"));
		assert!(!suppressed.contains("Embed description"));
		// Attachments are independent of SUPPRESS_EMBEDS, but never of spoiler consent.
		message.embeds.clear();
		message.content.clear();
		message.attachments = vec![model::Attachment {
			duration_ms: None,
			waveform: Vec::new(),
			id: Id(7),
			filename: "SPOILER_hidden.png".into(),
			description: None,
			content_type: Some("image/png".into()),
			size: 100,
			spoiler: true,
			media: model::EmbedMedia {
				url: Some("https://cdn.discordapp.com/attachments/2/7/hidden.png".into()),
				width: 320,
				height: 120,
				..Default::default()
			},
		}];
		assert!(message.attachments[0].is_image());
		state.demo = false; // Only collects image request keys; there is no network worker in this test.
		state.timeline.insert(message.clone(), true, false).unwrap();
		state.revision += 1;
		// Button mode: hidden attachments make zero media requests and stay behind the button.
		view.spoiler_media_style = model::SpoilerMediaStyle::Button;
		view.viewing = Some((message.id, Id(7)));
		let hidden = render(&mut view, &mut state, &mut images);
		assert!(!hidden.contains("SPOILER_hidden.png"));
		assert!(hidden.contains("Reveal spoiler media"));
		assert!(view.viewing.is_none());
		assert!(
			images
				.take_requests()
				.iter()
				.all(|key| !key.starts_with("media:")),
			"Hidden attachments must not request media in button mode; the visible author avatar is independent"
		);
		// Switching channels in Button mode must keep Button mode on the very first frame.
		let previous_channel = state.selected;
		state.selected = Some(Id(999));
		render(&mut view, &mut state, &mut images);
		assert_eq!(view.spoiler_media_style, model::SpoilerMediaStyle::Button);
		state.selected = previous_channel;
		let after_switch = render(&mut view, &mut state, &mut images);
		assert_eq!(view.spoiler_media_style, model::SpoilerMediaStyle::Button);
		assert!(after_switch.contains("Reveal spoiler media"));
		assert!(
			images
				.take_requests()
				.iter()
				.all(|key| !key.starts_with("media:")),
			"Switching channels in button mode must not leak a blur-mode media request"
		);
		// Blur mode (default): spoilered images render inline with a SPOILER pill, never leak
		// their filename, never open the viewer before reveal, and request only a tiny blurred
		// still when no ThumbHash placeholder is present.
		view.spoiler_media_style = model::SpoilerMediaStyle::Blur;
		view.viewing = Some((message.id, Id(7)));
		let blurred = render(&mut view, &mut state, &mut images);
		assert!(!blurred.contains("SPOILER_hidden.png"));
		assert!(!blurred.contains("Reveal spoiler media"));
		assert!(blurred.contains("SPOILER"));
		assert!(view.viewing.is_none());
		let blur_requests = images.take_requests();
		assert!(
			blur_requests
				.iter()
				.any(|key| key.contains("/2/7/") && key.contains(":64x24:")),
			"Expected tiny blurred still request, got {blur_requests:?}"
		);
		// A spoilered image with a ThumbHash placeholder uses it locally with zero media requests.
		let mut with_thumb = message.clone();
		with_thumb.attachments[0].id = Id(9);
		with_thumb.attachments[0].media.url =
			Some("https://cdn.discordapp.com/attachments/2/9/thumb.png".into());
		with_thumb.attachments[0].media.placeholder = vec![
			0xd5, 0x07, 0x12, 0x1d, 0x04, 0x67, 0x87, 0x8f, 0x77, 0x57, 0x87, 0x48, 0x87, 0x87,
			0x97, 0x87, 0x58, 0x78, 0x90, 0x95, 0x08,
		];
		state.timeline.insert(with_thumb, true, false).unwrap();
		state.revision += 1;
		render(&mut view, &mut state, &mut images);
		assert!(
			images
				.take_requests()
				.iter()
				.all(|key| !key.contains("/2/9/")),
			"ThumbHash spoiler must not request media before reveal"
		);
		// Restore original spoiler message and test reveal + edit invalidation.
		state.timeline.insert(message.clone(), true, false).unwrap();
		state.revision += 1;
		view.spoiler_media_style = model::SpoilerMediaStyle::Button;
		view.revealed
			.insert(message.id, Revealed::new(&message, u32::MAX, true));
		view.viewing = Some((message.id, Id(7)));
		render(&mut view, &mut state, &mut images); // Modal sizing pass precedes visible paint.
		render(&mut view, &mut state, &mut images);
		assert!(view.viewing.is_some());
		let requests = images.take_requests();
		assert!(!requests.is_empty() && requests.iter().all(|key| key.starts_with("media:")));
		assert!(requests.iter().any(|key| key.contains(":320x120:")));
		let previous_key = layout_key(&message);
		message.attachments[0].description = Some("Changed attachment".into());
		assert_ne!(previous_key, layout_key(&message));
		state.timeline.insert(message, true, false).unwrap();
		state.revision += 1;
		let hidden_again = render(&mut view, &mut state, &mut images);
		assert!(view.viewing.is_none() && view.revealed.is_empty());
		assert!(!hidden_again.contains("SPOILER_hidden.png"));
		assert!(images.take_requests().is_empty());
		// One spoiler conceals only itself: its unmarked neighbours show and open.
		let mut message = state.timeline.get(Id(1)).unwrap().clone();
		let spoiler = message.attachments[0].clone();
		let plain = |id: u64| model::Attachment {
			id: Id(id),
			filename: format!("plain-{id}.png"),
			description: None,
			spoiler: false,
			media: model::EmbedMedia {
				url: Some(format!(
					"https://cdn.discordapp.com/attachments/2/{id}/plain.png"
				)),
				..spoiler.media.clone()
			},
			..spoiler.clone()
		};
		message.attachments = vec![plain(6), spoiler.clone(), plain(8)];
		state.timeline.insert(message.clone(), true, false).unwrap();
		state.revision += 1;
		render(&mut view, &mut state, &mut images);
		let requests = images.take_requests();
		assert!(requests.iter().any(|key| key.contains("/2/6/")));
		assert!(requests.iter().any(|key| key.contains("/2/8/")));
		assert!(requests.iter().all(|key| !key.contains("/2/7/")));
		view.viewing = Some((message.id, Id(7)));
		render(&mut view, &mut state, &mut images);
		assert!(
			view.viewing.is_none(),
			"the spoiler cannot open before its reveal"
		);
		// Per-attachment reveal opens only the revealed spoiler without exposing another spoiler.
		let mut second_spoiler = spoiler.clone();
		second_spoiler.id = Id(10);
		second_spoiler.media.url =
			Some("https://cdn.discordapp.com/attachments/2/10/hidden-2.png".into());
		message.attachments = vec![plain(6), spoiler.clone(), second_spoiler];
		state.timeline.insert(message.clone(), true, false).unwrap();
		state.revision += 1;
		view.revealed.insert(
			message.id,
			Revealed::with_attachments(&message, 0, false, vec![Id(7)]),
		);
		view.viewing = Some((message.id, Id(7)));
		render(&mut view, &mut state, &mut images);
		assert_eq!(view.viewing, Some((message.id, Id(7))));
		view.viewing = Some((message.id, Id(10)));
		render(&mut view, &mut state, &mut images);
		assert!(
			view.viewing.is_none(),
			"revealing one spoiler attachment must not allow opening a sibling spoiler"
		);
		view.viewing = Some((message.id, Id(6)));
		render(&mut view, &mut state, &mut images);
		render(&mut view, &mut state, &mut images);
		assert_eq!(view.viewing, Some((message.id, Id(6))));
		assert!(
			images
				.take_requests()
				.iter()
				.all(|key| !key.contains("/2/10/"))
		);
	}

	fn label_ys(output: &egui::FullOutput) -> BTreeMap<String, f32> {
		fn walk(shape: &egui::Shape, out: &mut BTreeMap<String, f32>) {
			match shape {
				egui::Shape::Text(text) => {
					out.insert(text.galley.job.text.clone(), text.pos.y);
				}
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						walk(shape, out);
					}
				}
				_ => {}
			}
		}
		let mut labels = BTreeMap::new();
		for shape in &output.shapes {
			if shape.clip_rect.is_positive() {
				walk(&shape.shape, &mut labels);
			}
		}
		labels
	}

	#[test]
	fn successive_deletes_keep_the_floor() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut state = channel_messages(20, 36);
		let boundary = 86_400_000_u64 << 22;
		let first = boundary - 24;
		state.timeline.clear();
		for (offset, id) in (first..first + 36).enumerate() {
			let mut message = text_message(id);
			message.channel = Id(20);
			message.content = format!("Row {}", offset + 1);
			state.timeline.insert(message, false, false).unwrap();
		}
		state.channels[0].last_message = Some(Id(first + 35));
		state.set_preserve_deleted_messages(true);
		let mut view = TimelineView::default();
		let mut frame = 0u32;
		let mut paint = |view: &mut TimelineView, state: &mut State| {
			frame += 1;
			paint_timeline(&ctx, view, state, frame)
		};
		let mut labels = BTreeMap::new();
		for _ in 0..6 {
			labels = paint(&mut view, &mut state);
		}
		let before: f32 = view.rows.iter().map(|(_, height)| height).sum();
		let before_y = labels["Row 36"];
		for id in first..first + 24 {
			state.timeline.delete(Id(id)).unwrap();
			state.revision += 1;
			labels = paint(&mut view, &mut state);
		}
		for _ in 0..4 {
			labels = paint(&mut view, &mut state);
		}
		let after: f32 = view.rows.iter().map(|(_, height)| height).sum();
		let end_y = labels["Row 36"];
		assert!(
			view.following && (after - before).abs() < 48.0 && (end_y - before_y).abs() < 24.0,
			"successive deletes moved the floor: y={before_y:.1}->{end_y:.1} content={before:.1}->{after:.1} offset={:.1}",
			view.scroll_offset
		);
		let previous = state.timeline.get_display(Id(boundary - 1)).unwrap();
		let successor = state.timeline.get_display(Id(boundary)).unwrap();
		assert!(!grouped(Some(previous), successor, None));
		view.following = false;
		view.jump = false;
		view.anchor = Some((Id(first), 0.0));
		view.revision = u64::MAX;
		for _ in 0..4 {
			labels = paint(&mut view, &mut state);
		}
		let first_day = labels
			.keys()
			.filter(|text| text.contains("January 1,"))
			.count();
		assert_eq!(first_day, 1, "successive deletes opened extra day headers");
		view.anchor = Some((Id(boundary), 0.0));
		view.revision = u64::MAX;
		for _ in 0..4 {
			labels = paint(&mut view, &mut state);
		}
		let next_day = labels
			.keys()
			.filter(|text| text.contains("January 2,"))
			.count();
		assert_eq!(next_day, 1, "successive deletes lost the day boundary");
	}

	/// Idle frames at the live edge. A moving label is a bounce the reader can see.
	#[test]
	fn idle_bottom_message_positions_stay_put() {
		for (label, count) in [("long", 80_u64), ("short", 4)] {
			let mut state = State {
				selected: Some(Id(20)),
				revision: 1,
				demo: true,
				older_exhausted: true,
				freshness: model::Freshness::Fresh,
				..Default::default()
			};
			for id in 1..=count {
				let mut message = text_message(id);
				message.content = format!(
					"Row {id}: https://example.com/{id} synthetic idle bottom {}",
					"extra wrapping text ".repeat(if id % 3 == 0 { 10 } else { 0 })
				);
				state.timeline.insert(message, false, false).unwrap();
			}
			let ctx = egui::Context::default();
			crate::design::apply(&ctx);
			let mut view = TimelineView::default();
			let mut avatars = crate::avatars::Avatars::default();
			let mut prev: Option<BTreeMap<String, f32>> = None;
			let mut moves = Vec::new();
			for frame in 0..24 {
				if frame == 16 {
					state.revision += 1;
				}
				let pointer = if frame >= 20 {
					vec![egui::Event::PointerMoved(egui::pos2(180.0, 520.0))]
				} else {
					vec![]
				};
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(900.0, 600.0),
						)),
						time: Some(f64::from(frame) / 60.0),
						focused: true,
						events: pointer,
						..Default::default()
					},
					|ui| {
						view.show(
							ui,
							&mut state,
							&mut None,
							&mut None,
							(
								&mut avatars,
								&mut crate::profiles::ProfileSession::default(),
							),
							None,
						);
					},
				);
				let labels = label_ys(&output);
				let delay = output
					.viewport_output
					.values()
					.next()
					.map(|viewport| viewport.repaint_delay.as_secs_f32());
				if let Some(prev) = &prev {
					let mut worst = 0.0_f32;
					let mut sample = String::new();
					for (text, y) in &labels {
						if !text.starts_with("Row ") || !(80.0..560.0).contains(y) {
							continue;
						}
						if let Some(before) = prev.get(text) {
							let delta = (y - before).abs();
							if delta > worst {
								worst = delta;
								sample = format!("{text} {before:.2}->{y:.2}");
							}
						}
					}
					if worst > 0.5 {
						moves.push(format!(
							"f{frame} {worst:.2}px {sample} off={:.2} follow={} jump={} reflow={} consec={} repaint={delay:?}",
							view.scroll_offset,
							view.following,
							view.jump,
							view.reflow_frames,
							view.consecutive_reflows,
						));
					}
				}
				prev = Some(labels);
				output.drop_without_applying_deltas();
			}
			println!("{label} moves={}", moves.len());
			for line in &moves {
				println!("  {line}");
			}
			let late: Vec<_> = moves
				.iter()
				.filter(|line| {
					let frame: i32 = line
						.trim_start_matches('f')
						.split_whitespace()
						.next()
						.unwrap_or("0")
						.parse()
						.unwrap_or(0);
					frame >= 1
				})
				.cloned()
				.collect();
			assert!(late.is_empty(), "{label} moved after settle: {late:?}");
		}
	}

	fn channel_messages(channel: u64, count: u64) -> State {
		let mut state = State {
			selected: Some(Id(channel)),
			revision: 1,
			demo: true,
			older_exhausted: true,
			freshness: model::Freshness::Fresh,
			channels: vec![model::Channel {
				user_limit: None,
				bitrate: None,
				slowmode: 0,
				id: Id(channel),
				guild: None,
				parent_id: None,
				position: 0,
				name: "general".into(),
				kind: 1,
				recipients: vec![],
				member_list_id: None,
				tags: None,
				message_count: None,
				icon: None,
				last_message: (count > 0).then_some(Id(count)),
				owner: None,
			}],
			..Default::default()
		};
		for id in 1..=count {
			let mut message = text_message(id);
			message.channel = Id(channel);
			message.content = format!("Row {id}");
			state.timeline.insert(message, false, false).unwrap();
		}
		state
	}

	fn paint_timeline(
		ctx: &egui::Context,
		view: &mut TimelineView,
		state: &mut State,
		frame: u32,
	) -> BTreeMap<String, f32> {
		let mut avatars = crate::avatars::Avatars::default();
		let output = ctx.run_ui(
			egui::RawInput {
				focused: true,
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 600.0),
				)),
				time: Some(f64::from(frame) / 60.0),
				..Default::default()
			},
			|ui| {
				view.show(
					ui,
					state,
					&mut None,
					&mut None,
					(
						&mut avatars,
						&mut crate::profiles::ProfileSession::default(),
					),
					None,
				);
			},
		);
		let labels = label_ys(&output);
		output.drop_without_applying_deltas();
		labels
	}

	fn newest_y(labels: &BTreeMap<String, f32>, count: u64) -> Option<f32> {
		labels.get(&format!("Row {count}")).copied()
	}

	#[test]
	fn arriving_messages_keep_the_live_edge_in_view() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut state = channel_messages(21, 48);
		let mut view = TimelineView::default();
		let mut settled = None;
		for frame in 0..8 {
			settled = newest_y(&paint_timeline(&ctx, &mut view, &mut state, frame), 48);
		}
		let settled = settled.expect("settled tail");
		assert!(view.following, "settled view follows the live edge");
		let arrival = |id: u64| {
			let mut message = text_message(id);
			message.channel = Id(21);
			message.author.id = Id(id);
			message.content = format!("Row {id}\nsecond line\nthird line");
			message
		};
		// Ordinary message: appended to the shared timeline.
		state.timeline.insert(arrival(49), false, false).unwrap();
		state.channels[0].last_message = Some(Id(49));
		state.revision += 1;
		let row_y = |labels: &BTreeMap<String, f32>, id: u64| {
			let prefix = format!("Row {id}\n");
			labels
				.iter()
				.find(|(text, _)| text.starts_with(&prefix))
				.map(|(_, y)| *y)
		};
		let mut seen = Vec::new();
		for frame in 0..8 {
			seen.push(row_y(
				&paint_timeline(&ctx, &mut view, &mut state, 20 + frame),
				49,
			));
		}
		// Three lines of text end where the single settled line ended.
		assert!(
			seen.last()
				.is_some_and(|y| y.is_some_and(|y| y <= settled + 1.0 && y > settled - 80.0)),
			"appended message did not take the live edge: {seen:?} settled={settled} offset={} following={}",
			view.scroll_offset,
			view.following
		);
		// Private command response: merged from the interaction list, with its own footer.
		let mut private = arrival(50);
		private.ephemeral = true;
		private.flags = 64;
		private.interaction = Some(Box::new(model::Interaction {
			user: private.author.clone(),
			command: "ping".into(),
		}));
		state.interactions.ephemeral.push(private);
		state.revision += 1;
		let mut seen = Vec::new();
		for frame in 0..8 {
			seen.push(row_y(
				&paint_timeline(&ctx, &mut view, &mut state, 40 + frame),
				50,
			));
		}
		assert!(
			seen.last()
				.is_some_and(|y| y.is_some_and(|y| y < settled && y > settled - 120.0)),
			"private response did not take the live edge: {seen:?} settled={settled} offset={} following={}",
			view.scroll_offset,
			view.following
		);
		assert!(
			paint_timeline(&ctx, &mut view, &mut state, 60)
				.keys()
				.any(|text| text.starts_with("Only you can see this")),
			"private footer missing"
		);

		{
			let ctx = egui::Context::default();
			crate::design::apply(&ctx);
			let mut state = channel_messages(21, 48);
			let mut view = TimelineView::default();
			let mut settled = None;
			for frame in 0..6 {
				settled = newest_y(&paint_timeline(&ctx, &mut view, &mut state, frame), 48);
			}
			let settled = settled.expect("settled tail");

			view.heights.retain(|id, _| id.0 <= 12);
			view.following = false;
			view.target_browsing = true;
			view.jump = false;
			view.anchor = Some((Id(1), 0.0));
			view.revision = u64::MAX;
			paint_timeline(&ctx, &mut view, &mut state, 20);
			view.follow_latest(&state);
			let mut ack = Vec::new();
			for frame in 0..6 {
				ack.push(newest_y(
					&paint_timeline(&ctx, &mut view, &mut state, 30 + frame),
					48,
				));
			}
			assert!(
				ack.iter()
					.all(|y| y.is_some_and(|y| (y - settled).abs() < 1.0)),
				"ack to the bottom walked the tail {ack:?}, settled at {settled}"
			);

			let mut loading = channel_messages(22, 48);
			loading.timeline.clear();
			loading.freshness = model::Freshness::Loading;
			loading.history_pending = true;
			loading.older_exhausted = false;
			loading.channels[0].last_message = None;
			let mut opened = TimelineView::default();
			paint_timeline(&ctx, &mut opened, &mut loading, 60);
			for id in 1..=48 {
				let mut message = text_message(id);
				message.channel = Id(22);
				message.content = format!("Row {id}");
				loading.timeline.insert(message, false, false).unwrap();
			}
			loading.freshness = model::Freshness::Fresh;
			loading.history_pending = false;
			loading.older_exhausted = true;
			loading.channels[0].last_message = Some(Id(48));
			loading.revision += 1;
			let mut arrived = Vec::new();
			for frame in 0..6 {
				arrived.push(newest_y(
					&paint_timeline(&ctx, &mut opened, &mut loading, 70 + frame),
					48,
				));
			}
			assert!(
				arrived
					.iter()
					.all(|y| y.is_some_and(|y| (y - settled).abs() < 1.0)),
				"opening onto loaded history walked the tail {arrived:?}, settled at {settled}"
			);
		}
	}

	#[test]
	fn wheel_taken_by_an_embed_leaves_the_timeline_place_and_glide() {
		let mut state = State {
			selected: Some(Id(20)),
			revision: 1,
			demo: true,
			..Default::default()
		};
		// Taller than the card's 640-point bound, so the card scrolls on its own.
		let tall_embed = model::Embed {
			kind: "rich".into(),
			description: Some(
				(1..=80)
					.map(|line| format!("Synthetic embed line {line}"))
					.collect::<Vec<_>>()
					.join("\n"),
			),
			..Default::default()
		};
		for id in 1..=40 {
			let mut message = text_message(id);
			if id == 40 {
				message.embeds = vec![tall_embed.clone()];
			}
			state.timeline.insert(message, false, false).unwrap();
		}
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut view = TimelineView::default();
		let mut avatars = crate::avatars::Avatars::default();
		let mut frame_number = 0;
		let pointer = std::cell::Cell::new(egui::pos2(300.0, 300.0));
		// Notches, unless a check switches to points.
		let wheel_unit = std::cell::Cell::new(egui::MouseWheelUnit::Line);
		let mut frame = |view: &mut TimelineView, state: &mut State, lines: f32| {
			frame_number += 1;
			let mut events = vec![egui::Event::PointerMoved(pointer.get())];
			if lines != 0.0 {
				events.push(egui::Event::MouseWheel {
					unit: wheel_unit.get(),
					delta: egui::vec2(0.0, lines),
					modifiers: egui::Modifiers::NONE,
					phase: egui::TouchPhase::Move,
					source: egui::MouseWheelSource::Unknown,
				});
			}
			let output = ctx.run_ui(
				egui::RawInput {
					focused: true,
					time: Some(f64::from(frame_number) / 60.0),
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 600.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					crate::scroll::apply_preferences(
						ui.ctx(),
						model::ReadingPreferences::default(),
					);
					view.show(
						ui,
						state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
					)
				},
			);
			output.drop_without_applying_deltas();
			view.scroll_offset
		};
		for _ in 0..8 {
			frame(&mut view, &mut state, 0.0);
		}
		assert!(view.following);
		// The reader parks just inside the bottom tolerance, with the embed under the pointer.
		let near_bottom = view.scroll_offset - 1.5;
		let (index, _, top) = visible_range(&view.rows, near_bottom, near_bottom);
		view.following = false;
		view.left_live_edge = true;
		view.anchor = Some((view.rows[index].0, near_bottom - top));
		view.revision = u64::MAX;
		let parked = frame(&mut view, &mut state, 0.0);
		assert!(!view.following && (parked - near_bottom).abs() < 0.5);
		frame(&mut view, &mut state, -1.0);
		let mut settled = parked;
		for _ in 0..20 {
			settled = frame(&mut view, &mut state, 0.0);
		}
		assert!(
			(settled - parked).abs() < 0.5,
			"the embed should take the wheel, timeline moved {parked} to {settled}"
		);
		assert!(
			!view.following && view.left_live_edge,
			"scrolling only the embed resumed following"
		);
		// A Present glide keeps going when the embed takes the wheel.
		view.left_live_edge = false;
		view.present_scroll = Some((view.scroll_offset, 0.0));
		frame(&mut view, &mut state, 0.0);
		assert!(view.present_scroll.is_some());
		frame(&mut view, &mut state, -1.0);
		assert!(
			view.present_scroll.is_some() && view.following,
			"a wheel the embed took cancelled the glide"
		);
		// Over a longer glide, wheel input the embed keeps taking does not hold the glide.
		view.present_scroll = None;
		let away = parked - 200.0;
		let (index, _, top) = visible_range(&view.rows, away, away);
		view.following = false;
		view.left_live_edge = true;
		view.anchor = Some((view.rows[index].0, away - top));
		view.revision = u64::MAX;
		let start = frame(&mut view, &mut state, 0.0);
		view.left_live_edge = false;
		view.target_browsing = false;
		view.present_scroll = Some((start, 0.0));
		let mut lines = 1.0;
		let mut glided = start;
		for _ in 0..8 {
			lines = -lines;
			glided = frame(&mut view, &mut state, lines);
			assert!(
				view.present_scroll.is_some(),
				"a wheel the embed took cancelled the glide"
			);
		}
		assert!(
			glided > start + 50.0,
			"the glide held at {start} while the embed took the wheel, now at {glided}"
		);
		// Once the embed reaches its top it passes the next wheel up to the timeline. The
		// glide holds where it is shown, so that wheel never leaves the reader farther down.
		// Small point wheels arrive whole, without a smoothing backlog.
		view.present_scroll = None;
		view.following = false;
		view.left_live_edge = true;
		view.anchor = Some((view.rows[index].0, away - top));
		view.revision = u64::MAX;
		let start = frame(&mut view, &mut state, 0.0);
		wheel_unit.set(egui::MouseWheelUnit::Point);
		let embed_at_top = |timeline: Option<egui::Id>| {
			egui::scroll_area::WheelConsumer::load(&ctx)
				.is_some_and(|taker| Some(taker.id) != timeline && !taker.can_scroll_back.y)
		};
		let mut held = start;
		for _ in 0..40 {
			held = frame(&mut view, &mut state, 20.0);
			if embed_at_top(view.scroll_id) {
				break;
			}
		}
		assert!(
			embed_at_top(view.scroll_id) && (held - start).abs() < 0.5,
			"the embed should take wheels up to its top, timeline moved {start} to {held}"
		);
		view.left_live_edge = false;
		view.target_browsing = false;
		view.present_scroll = Some((held, 0.0));
		let cancelled_at = frame(&mut view, &mut state, 5.0);
		assert!(
			view.present_scroll.is_none() && !view.following && cancelled_at < held,
			"a wheel up past the embed's top moved the glide from {held} to {cancelled_at}"
		);
		// The embed took the last wheel, but this glide step would carry it out from under the
		// pointer, so the timeline would take the next wheel after the glide moved. The glide
		// holds instead, and the embed still under the pointer takes that wheel.
		let short = parked - 30.0;
		let (index, _, top) = visible_range(&view.rows, short, short);
		view.present_scroll = None;
		view.following = false;
		view.left_live_edge = true;
		view.anchor = Some((view.rows[index].0, short - top));
		view.revision = u64::MAX;
		frame(&mut view, &mut state, 0.0);
		frame(&mut view, &mut state, -20.0);
		let embed_took = |timeline: Option<egui::Id>| {
			egui::scroll_area::WheelConsumer::load(&ctx)
				.filter(|taker| {
					Some(taker.id) != timeline && taker.frame + 1 == ctx.cumulative_frame_nr()
				})
				.map(|taker| taker.rect)
		};
		let card = embed_took(view.scroll_id).expect("the embed should take a wheel down");
		pointer.set(egui::pos2(300.0, card.bottom() - 10.0));
		let shown = frame(&mut view, &mut state, 5.0);
		assert!(
			embed_took(view.scroll_id).is_some() && card.bottom() - 10.0 < 590.0,
			"the embed bottom at {} should take a wheel up",
			card.bottom()
		);
		view.left_live_edge = false;
		view.target_browsing = false;
		view.present_scroll = Some((shown, PRESENT_SCROLL_SECS - 0.001));
		let after = frame(&mut view, &mut state, 5.0);
		assert!(
			embed_took(view.scroll_id).is_some()
				&& (after - shown).abs() < 0.5
				&& view.present_scroll.is_some(),
			"the glide moved the embed away and the timeline took the wheel, {shown} to {after}"
		);
		pointer.set(egui::pos2(300.0, 300.0));
		wheel_unit.set(egui::MouseWheelUnit::Line);
		// While following at the live edge, an upward wheel consumed by the embed must not
		// stop following even if a layout clamp lowers the timeline offset on the same frame.
		view.present_scroll = None;
		view.following = true;
		view.left_live_edge = false;
		for _ in 0..4 {
			frame(&mut view, &mut state, 0.0);
		}
		// Give the embed room to scroll upward, then force a layout clamp on the upward wheel.
		frame(&mut view, &mut state, -1.0);
		for _ in 0..20 {
			frame(&mut view, &mut state, 0.0);
		}
		assert!(view.following && !view.left_live_edge);
		// The stale height keeps the row's cache key, so the rebuild lays out 100 points too
		// tall and the measured row clamps the offset back down. The embed stays under the
		// pointer; a larger stale height would scroll it out of view and hand the timeline
		// the wheel.
		let live = view.scroll_offset;
		let (key, height) = view.heights[&Id(40)];
		view.heights.insert(Id(40), (key, height + 100.0));
		view.revision = u64::MAX;
		let reflows = view.reflow_frames;
		let after_clamp = frame(&mut view, &mut state, 1.0);
		assert!(
			view.reflow_frames > reflows
				&& (after_clamp - live).abs() < 1.0
				&& embed_took(view.scroll_id).is_some(),
			"the 100-point stale height should clamp back to {live}, at {after_clamp}, with the embed taking the wheel"
		);
		assert!(
			view.following && !view.left_live_edge,
			"an upward wheel taken by the embed stopped following during a layout clamp"
		);
		// Near the top, a wheel up that the embed takes does not ask for older history.
		let mut state = State {
			auth: client_core::auth::AuthState::Authenticated,
			gateway_connected: true,
			freshness: model::Freshness::Fresh,
			selected: Some(Id(20)),
			channels: vec![model::Channel {
				id: Id(20),
				guild: None,
				parent_id: None,
				position: 0,
				name: "Synthetic history conversation".into(),
				kind: 1,
				owner: None,
				recipients: vec![],
				member_list_id: None,
				tags: None,
				message_count: None,
				icon: None,
				user_limit: None,
				bitrate: None,
				slowmode: 0,
				last_message: Some(Id(4)),
			}],
			revision: 1,
			..Default::default()
		};
		let mut tall = text_message(1);
		tall.embeds = vec![tall_embed];
		state.timeline.insert(tall, false, false).unwrap();
		for id in 2..=4 {
			state
				.timeline
				.insert(text_message(id), false, false)
				.unwrap();
		}
		let mut view = TimelineView::default();
		for _ in 0..8 {
			frame(&mut view, &mut state, 0.0);
		}
		let first = view.rows.iter().position(|(id, _)| *id == Id(1)).unwrap();
		view.following = false;
		view.left_live_edge = true;
		view.anchor = Some((view.rows[first].0, 0.0));
		view.revision = u64::MAX;
		for _ in 0..4 {
			frame(&mut view, &mut state, 0.0);
		}
		assert!(view.scroll_offset < 160.0 && state.can_load_older());
		// Scroll the card down first, so it has room to take the wheel up.
		frame(&mut view, &mut state, -1.0);
		for _ in 0..20 {
			frame(&mut view, &mut state, 0.0);
		}
		assert!(!view.load_older);
		frame(&mut view, &mut state, 1.0);
		assert!(
			!view.load_older,
			"a wheel the embed took requested older history"
		);
	}

	/// Release-only timeline workload: a fast touchpad swipe through mixed-height rows with
	/// embeds, driven through the real scroll adapter and timeline layout. It prints frame
	/// timings and layout passes; it asserts nothing about speed.
	#[test]
	#[ignore = "release timeline swipe workload; synthetic rows, no network or window"]
	fn timeline_fast_swipe_workload() {
		let embed = |lines: u64| model::Embed {
			kind: "rich".into(),
			description: Some(
				(1..=lines)
					.map(|line| format!("Synthetic embed line {line}"))
					.collect::<Vec<_>>()
					.join("\n"),
			),
			..Default::default()
		};
		let mut state = State {
			selected: Some(Id(20)),
			revision: 1,
			demo: true,
			..Default::default()
		};
		for id in 1..=400 {
			let mut message = text_message(id);
			match id % 7 {
				0 => message.embeds = vec![embed(4 + id % 26)],
				3 => {
					message.content = "Synthetic paragraph that wraps across the timeline width.\n"
						.repeat(1 + (id % 5) as usize)
				}
				_ => {}
			}
			state.timeline.insert(message, false, false).unwrap();
		}
		let mut rounds = Vec::new();
		for _ in 0..5 {
			let ctx = egui::Context::default();
			crate::design::apply(&ctx);
			let mut view = TimelineView::default();
			let mut avatars = crate::avatars::Avatars::default();
			let mut frame_number = 0_u32;
			let mut frame = |view: &mut TimelineView, state: &mut State, lines: f32| {
				frame_number += 1;
				let mut events = vec![egui::Event::PointerMoved(egui::pos2(450.0, 300.0))];
				if lines != 0.0 {
					events.push(egui::Event::MouseWheel {
						unit: egui::MouseWheelUnit::Line,
						delta: egui::vec2(0.0, lines),
						modifiers: egui::Modifiers::NONE,
						phase: egui::TouchPhase::Move,
						source: egui::MouseWheelSource::Unknown,
					});
				}
				let started = std::time::Instant::now();
				let output = ctx.run_ui(
					egui::RawInput {
						focused: true,
						time: Some(f64::from(frame_number) / 60.0),
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(900.0, 600.0),
						)),
						events,
						..Default::default()
					},
					|ui| {
						crate::scroll::apply_preferences(
							ui.ctx(),
							model::ReadingPreferences::default(),
						);
						view.show(
							ui,
							state,
							&mut None,
							&mut None,
							(
								&mut avatars,
								&mut crate::profiles::ProfileSession::default(),
							),
							None,
						);
					},
				);
				let took = started.elapsed();
				let passes = output.platform_output.num_completed_passes;
				output.drop_without_applying_deltas();
				(took, passes)
			};
			for _ in 0..20 {
				frame(&mut view, &mut state, 0.0);
			}
			let start = view.scroll_offset;
			let mut timings = Vec::new();
			let mut passes = 0;
			// 30 frames of a fast upward swipe, then 90 frames for its queue to drain.
			for n in 0..120 {
				let (took, pass_count) =
					frame(&mut view, &mut state, if n < 30 { 6.25 } else { 0.0 });
				timings.push(took);
				passes += pass_count;
			}
			timings.sort();
			let micros = |index: usize| timings[index].as_secs_f64() * 1e6;
			rounds.push((
				micros(timings.len() / 2),
				micros(timings.len() * 95 / 100),
				micros(timings.len() - 1),
				passes,
				start - view.scroll_offset,
			));
		}
		for (median, p95, max, passes, scrolled) in &rounds {
			println!(
				"timeline swipe: 120 frames, median {median:.0} us, p95 {p95:.0} us, max {max:.0} us, {passes} passes, scrolled {scrolled:.0} pt"
			);
		}
	}
}

/// Offline check that the gesture uses its saved preset instead of recommendations.
#[cfg(all(debug_assertions, feature = "demo"))]
impl crate::MessagingUi {
	pub fn debug_double_click_reaction_check(mut state: State, mut message: Message) {
		state.timeline.clear();
		state.read_state.reset();
		state.selected = Some(message.channel);
		message.content = "preset-check".into();
		message.attachments.clear();
		message.embeds.clear();
		message.reactions = Some(vec![]);
		let id = message.id;
		state.user = Some(message.author.clone());
		state.timeline.insert(message, false, false).unwrap();
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let preferences = model::ReadingPreferences {
			double_click_reaction_enabled: true,
			double_click_reaction: 3,
			..Default::default()
		};
		let mut view = TimelineView {
			quick_reactions: Some(["🚀", "👍", "😂"]),
			double_click_reaction: Some(preferences.double_click_emoji()),
			..Default::default()
		};
		let mut avatars = crate::avatars::Avatars::default();
		let mut time = 0.0;
		let mut scroll = crate::scroll::Session::default();
		let modifiers = std::cell::Cell::new(egui::Modifiers::NONE);
		let labels = std::cell::RefCell::new(Vec::<String>::new());
		let menu_id = egui::Id::unique(("message-menu", state.generation, id));
		let mut render = |view: &mut TimelineView, mut events: Vec<egui::Event>| {
			events.insert(0, egui::Event::ModifiersChanged(modifiers.get()));
			time += 1.0 / 60.0;
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 600.0),
					)),
					time: Some(time),
					events,
					..Default::default()
				},
				|ui| {
					view.show_with_scroll(
						ui,
						&mut state,
						&mut None,
						&mut None,
						(
							&mut avatars,
							&mut crate::profiles::ProfileSession::default(),
						),
						None,
						&mut scroll,
					);
				},
			);
			let y = output.shapes.iter().find_map(|shape| match &shape.shape {
				egui::Shape::Text(text) if text.galley.text() == "preset-check" => {
					Some(text.pos.y + text.galley.size().y * 0.5)
				}
				_ => None,
			});
			*labels.borrow_mut() = output
				.shapes
				.iter()
				.filter_map(|shape| match &shape.shape {
					egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
					_ => None,
				})
				.collect();
			output.drop_without_applying_deltas();
			y
		};
		for _ in 0..5 {
			render(&mut view, vec![]);
		}
		let pos = egui::pos2(450.0, render(&mut view, vec![]).expect("message laid out"));
		assert!(!model::ReadingPreferences::default().double_click_reaction_enabled);
		for enabled in [false, true] {
			view.double_click_reaction = enabled.then_some(preferences.double_click_emoji());
			for _ in 0..30 {
				render(&mut view, vec![]);
			}
			for _ in 0..2 {
				for pressed in [true, false] {
					render(
						&mut view,
						vec![
							egui::Event::PointerMoved(pos),
							egui::Event::PointerButton {
								pos,
								button: egui::PointerButton::Primary,
								pressed,
								modifiers: egui::Modifiers::NONE,
							},
						],
					);
				}
			}
			if !enabled {
				assert!(
					view.reaction.is_none(),
					"disabled double-click must not react"
				);
			}
		}
		assert_eq!(
			view.reaction,
			Some((
				id,
				Some(model::ReactionEmoji {
					id: None,
					name: Some("🎉".into())
				})
			))
		);
		modifiers.set(egui::Modifiers::NONE);
		render(&mut view, vec![egui::Event::PointerMoved(pos)]);
		let more = view.toolbar.expect("normal toolbar").1.right_center() - egui::vec2(14.0, 0.0);
		render(&mut view, vec![egui::Event::PointerMoved(more)]);
		render(&mut view, vec![]);
		assert!(
			labels
				.borrow()
				.iter()
				.any(|label| label == &crate::i18n::translate("profiles-show-more")),
			"action label appears without waiting for the tooltip delay: {:?} {:?}",
			labels.borrow(),
			view.toolbar
		);
		for pressed in [true, false] {
			render(
				&mut view,
				vec![egui::Event::PointerButton {
					pos: more,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: egui::Modifiers::NONE,
				}],
			);
		}
		assert!(
			egui::Popup::is_id_open(&ctx, menu_id),
			"Click opens More without Shift"
		);
		render(&mut view, vec![]);
		assert!(
			egui::Popup::is_id_open(&ctx, menu_id),
			"More stays open without Shift"
		);
		modifiers.set(egui::Modifiers::SHIFT);
		render(&mut view, vec![]);
		assert!(
			egui::Popup::is_id_open(&ctx, menu_id),
			"More stays open after pressing Shift and hiding its toolbar icon"
		);
		println!("Immediate message labels and normal/Shift menu checks passed.");
		println!("Double-click uses the saved reaction independently of recommendations");
	}
}
