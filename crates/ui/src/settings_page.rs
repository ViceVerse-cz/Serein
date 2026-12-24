//! How a user-settings page is laid out: one centred column of titled sections without boxes,
//! the outline of those sections the sidebar follows, and the pictures some pages open with.
//!
//! Pages keep calling [`design::group`], [`design::card`] and [`design::card_divider`]; inside
//! [`Outline::show`] those draw sections instead of cards.
use crate::{MessagingUi, design, icons};
use client_core::State;
use egui::{RichText, pos2, vec2};
use std::cell::RefCell;

/// Widest a page's text and controls spread.
pub(super) const COLUMN: f32 = 620.0;

/// The open page's sections, as drawn last frame.
#[derive(Default)]
pub(super) struct Outline {
	pub titles: Vec<String>,
	pub active: usize,
	jump: Option<usize>,
	/// A clicked section stays marked until the next scroll, even when the page is too short to
	/// bring it to the top.
	pinned: bool,
	/// Asks the sidebar to bring the open page and its sections into view.
	pub reveal: bool,
}

struct Flow {
	titles: Vec<String>,
	active: usize,
	jump: Option<usize>,
}
thread_local! {
	static FLOW: RefCell<Option<Flow>> = const { RefCell::new(None) };
}

impl Outline {
	pub fn jump(&mut self, section: usize) {
		self.jump = Some(section);
		self.active = section;
		self.pinned = true;
	}
	/// Draws a page's content as sections and records its outline.
	pub fn show(&mut self, ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
		/// Leaves card layout to the rest of the app even if a page panics.
		struct Reset;
		impl Drop for Reset {
			fn drop(&mut self) {
				FLOW.with(|flow| flow.borrow_mut().take());
			}
		}
		let reset = Reset;
		FLOW.with(|flow| {
			*flow.borrow_mut() = Some(Flow {
				titles: Vec::new(),
				active: 0,
				jump: self.jump.take(),
			});
		});
		add(ui);
		let flow = FLOW.with(|flow| flow.borrow_mut().take());
		drop(reset);
		if let Some(flow) = flow {
			if ui.input(|input| input.smooth_scroll_delta() != egui::Vec2::ZERO) {
				self.pinned = false;
			}
			if !self.pinned || self.active >= flow.titles.len() {
				self.active = flow.active;
			}
			if self.titles != flow.titles {
				self.titles = flow.titles;
				self.reveal = true;
				ui.ctx().request_repaint();
			}
		}
	}
}

/// Whether the code running now draws inside a settings page.
pub(super) fn active() -> bool {
	FLOW.with(|flow| flow.borrow().is_some())
}

/// Starts a section: a rule after the one before, then the title with `trailing` at its right.
pub(super) fn heading<R>(
	ui: &mut egui::Ui,
	title: &str,
	trailing: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
	let p = design::palette(ui);
	let first = FLOW.with(|flow| {
		flow.borrow()
			.as_ref()
			.is_none_or(|flow| flow.titles.is_empty())
	});
	if !first {
		ui.add_space(20.0);
		let (rule, _) =
			ui.allocate_exact_size(vec2(ui.available_width(), 1.0), egui::Sense::hover());
		ui.painter().hline(
			rule.x_range(),
			rule.center().y,
			egui::Stroke::new(1.0, p.border),
		);
		ui.add_space(16.0);
	}
	let row = ui.horizontal(|ui| {
		ui.add(
			egui::Label::new(design::semibold(ui, title, 20.0).color(p.text_strong))
				.selectable(false),
		);
		ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), trailing)
			.inner
	});
	let top = row.response.rect.top();
	let reached = top <= ui.clip_rect().top() + 72.0;
	let jump = FLOW.with(|flow| {
		let mut flow = flow.borrow_mut();
		let flow = flow.as_mut()?;
		let index = flow.titles.len();
		flow.titles.push(title.to_owned());
		if reached {
			flow.active = index;
		}
		flow.jump.take_if(|jump| *jump == index)
	});
	if jump.is_some() {
		ui.scroll_to_rect(row.response.rect.expand(20.0), Some(egui::Align::Min));
	}
	row.inner
}

/// Whole-row button with a title, a line about it and a glyph at the right.
fn wide_row(
	ui: &mut egui::Ui,
	leading: Option<icons::Icon>,
	title: &str,
	detail: &str,
	glyph: icons::Icon,
) -> egui::Response {
	let title = crate::i18n::translate_if_key(title);
	let detail = crate::i18n::translate_if_key(detail);
	let p = design::palette(ui);
	let width = ui.available_width();
	let inset = if leading.is_some() { 52.0 } else { 0.0 };
	let text_width = (width - inset - 56.0).max(80.0);
	let family = design::medium_family(ui.ctx());
	let name = ui.painter().layout(
		title.clone(),
		egui::FontId::new(15.0, family),
		p.text_strong,
		text_width,
	);
	let line = ui.painter().layout(
		detail,
		egui::FontId::proportional(13.0),
		p.muted,
		text_width,
	);
	let text = name.size().y + 2.0 + line.size().y;
	let (rect, response) =
		ui.allocate_exact_size(vec2(width, text.max(40.0) + 12.0), egui::Sense::click());
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &title));
	let hot = response.hovered() || response.has_focus();
	if hot {
		ui.painter()
			.rect_filled(rect.expand2(vec2(8.0, 0.0)), 8, p.hover);
	}
	if let Some(icon) = leading {
		let tile =
			egui::Rect::from_center_size(rect.left_center() + vec2(20.0, 0.0), vec2(40.0, 40.0));
		ui.painter().rect_filled(tile, 8, p.raised);
		icons::paint(ui.painter(), icon, tile.shrink(10.0), p.text);
	}
	let mut at = pos2(rect.left() + inset, rect.center().y - text / 2.0);
	let height = name.size().y;
	ui.painter().galley(at, name, p.text_strong);
	at.y += height + 2.0;
	ui.painter().galley(at, line, p.muted);
	let button =
		egui::Rect::from_center_size(rect.right_center() - vec2(18.0, 0.0), vec2(32.0, 32.0));
	if leading.is_none() {
		ui.painter().rect_filled(button, 8, p.raised);
	}
	icons::paint(
		ui.painter(),
		glyph,
		button.shrink(9.0),
		if hot { p.text_strong } else { p.muted },
	);
	response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Link to another page that holds what people look for here.
pub(super) fn related(ui: &mut egui::Ui, icon: icons::Icon, title: &str, detail: &str) -> bool {
	wide_row(ui, Some(icon), title, detail, icons::Icon::ChevronRight).clicked()
}

/// Rarely changed settings, folded away until asked for. Stays as left while the app runs.
pub(super) fn more(
	ui: &mut egui::Ui,
	id: &str,
	title: &str,
	detail: &str,
	add: impl FnOnce(&mut egui::Ui),
) {
	let id = egui::Id::unique(("settings-more", id));
	let mut open = ui.data(|data| data.get_temp::<bool>(id).unwrap_or(false));
	let glyph = if open {
		icons::Icon::ChevronDown
	} else {
		icons::Icon::ChevronRight
	};
	if wide_row(ui, None, title, detail, glyph).clicked() {
		open = !open;
		ui.data_mut(|data| data.insert_temp(id, open));
	}
	if open {
		add(ui);
	}
}

/// Thin bar for how much of a budget is used.
pub(super) fn meter(ui: &mut egui::Ui, used: u64, limit: u64) {
	let p = design::palette(ui);
	let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), egui::Sense::hover());
	ui.painter().rect_filled(rect, 4, p.selected);
	let part = (used as f64 / limit.max(1) as f64).clamp(0.0, 1.0) as f32;
	if part > 0.0 {
		let width = (rect.width() * part).max(8.0);
		let fill = if part > 0.9 { p.warning } else { p.accent };
		ui.painter()
			.rect_filled(rect.with_max_x(rect.left() + width), 4, fill);
	}
}

/// Which parts a [`window`] miniature shows.
#[derive(Clone, Copy)]
pub(super) struct Miniature {
	pub servers: bool,
	pub members: bool,
	/// Share of the width the channel list takes.
	pub sidebar: f32,
}
impl Default for Miniature {
	fn default() -> Self {
		Self {
			servers: true,
			members: false,
			sidebar: 0.24,
		}
	}
}

/// A miniature of the main window in the colours of `p`.
pub(super) fn window(
	painter: &egui::Painter,
	rect: egui::Rect,
	p: &design::Palette,
	parts: Miniature,
) {
	let painter = &painter.with_clip_rect(rect.intersect(painter.clip_rect()));
	let unit = (rect.height() / 12.0).clamp(4.0, 12.0);
	let bar = |left: f32, y: f32, width: f32, height: f32, color: egui::Color32| {
		let bar = egui::Rect::from_min_size(pos2(left, y), vec2(width.max(0.0), height));
		painter.rect_filled(bar, height / 2.0, color);
	};
	let faint = p.muted.gamma_multiply(0.55);
	painter.rect_filled(rect, 8, p.base.to_opaque());
	let mut left = rect.left();
	if parts.servers {
		let rail = unit * 2.2;
		for index in 0..4 {
			let at = pos2(
				left + rail / 2.0,
				rect.top() + unit * (1.8 + 2.0 * index as f32),
			);
			let color = if index == 0 {
				p.accent
			} else {
				p.selected.to_opaque()
			};
			painter.circle_filled(at, unit * 0.7, color);
		}
		left += rail;
	}
	let list = egui::Rect::from_min_max(
		pos2(left, rect.top() + unit * 0.8),
		pos2(left + rect.width() * parts.sidebar, rect.bottom()),
	);
	painter.rect_filled(list, 0, p.sidebar.to_opaque());
	let mut chat = egui::Rect::from_min_max(pos2(list.right(), list.top()), rect.max);
	if parts.members {
		let members = chat.with_min_x(chat.right() - rect.width() * 0.17);
		chat.max.x = members.left();
		painter.rect_filled(members, 0, p.sidebar.to_opaque());
		for index in 0..4 {
			let y = members.top() + unit * (1.4 + 1.8 * index as f32);
			painter.circle_filled(pos2(members.left() + unit, y), unit * 0.5, faint);
			bar(
				members.left() + unit * 1.9,
				y - unit * 0.2,
				members.width() - unit * 2.8,
				unit * 0.4,
				faint,
			);
		}
	}
	painter.rect_filled(chat, 0, p.chat.to_opaque());
	for (index, width) in [0.55, 0.75, 0.45, 0.65, 0.5].into_iter().enumerate() {
		let y = list.top() + unit * (1.2 + 1.5 * index as f32);
		if index == 1 {
			let row = egui::Rect::from_min_max(
				pos2(list.left() + unit * 0.4, y - unit * 0.5),
				pos2(list.right() - unit * 0.4, y + unit * 0.9),
			);
			painter.rect_filled(row, unit * 0.3, p.selected.to_opaque());
		}
		let color = if index == 1 { p.text } else { faint };
		bar(
			list.left() + unit * 0.9,
			y,
			(list.width() - unit * 1.8) * width,
			unit * 0.4,
			color,
		);
	}
	for (index, width) in [0.7, 0.45, 0.6].into_iter().enumerate() {
		let y = chat.top() + unit * (1.0 + 2.6 * index as f32);
		if y + unit * 1.6 > chat.bottom() - unit * 2.0 {
			break;
		}
		painter.circle_filled(
			pos2(chat.left() + unit * 1.5, y + unit * 0.7),
			unit * 0.7,
			p.accent,
		);
		let text = chat.left() + unit * 2.8;
		let room = chat.right() - text - unit;
		bar(text, y, room * 0.25, unit * 0.5, p.text_strong);
		bar(text, y + unit, room * width, unit * 0.45, p.muted);
	}
	let composer = egui::Rect::from_min_max(
		pos2(chat.left() + unit * 0.7, chat.bottom() - unit * 1.9),
		pos2(chat.right() - unit * 0.7, chat.bottom() - unit * 0.6),
	);
	painter.rect_filled(composer, unit * 0.4, p.raised.to_opaque());
}

impl MessagingUi {
	/// Three sample messages drawn with the reader's own text size, density, font and colours.
	pub(super) fn message_preview(&mut self, ui: &mut egui::Ui, state: &State) {
		let p = design::palette(ui);
		let size = ui
			.style()
			.text_styles
			.get(&egui::TextStyle::Body)
			.map_or(15.0, |font| font.size)
			* f32::from(self.text_sizes.chat)
			/ 100.0;
		let gap = f32::from(crate::timeline::group_gap(
			self.reading_preferences.compact_messages,
		));
		let own = state.user.clone();
		let name = own.as_ref().map_or_else(
			|| crate::i18n::translate("your-account"),
			|user| user.name.clone(),
		);
		let clock = crate::local_time::clock(crate::local_time::now());
		egui::Frame::new()
			.fill(p.chat.to_opaque())
			.stroke(egui::Stroke::new(1.0, p.border))
			.corner_radius(8)
			.inner_margin(egui::Margin::symmetric(16, 14))
			.show(ui, |ui| {
				ui.set_width(ui.available_width());
				ui.spacing_mut().item_spacing.y = gap;
				for (index, lines) in [
					&["settings-preview-first", "settings-preview-second"][..],
					&["settings-preview-third"][..],
				]
				.into_iter()
				.enumerate()
				{
					if self.reading_preferences.compact_messages {
						for (row, line) in lines.iter().enumerate() {
							ui.horizontal_wrapped(|ui| {
								ui.spacing_mut().item_spacing.x = 8.0;
								ui.spacing_mut().interact_size.y = 0.0;
								if row == 0 {
									ui.label(RichText::new(&clock).size(size * 0.8).color(p.muted));
									ui.label(design::medium(ui, &name, size).color(p.text_strong));
								}
								let text = crate::i18n::translate(line);
								ui.label(RichText::new(text).size(size).color(p.text));
								if index == 1 {
									let link = RichText::new("https://discord.com");
									ui.label(link.size(size).color(p.link));
								}
							});
						}
						continue;
					}
					ui.horizontal_top(|ui| {
						ui.spacing_mut().item_spacing = vec2(12.0, 2.0);
						if let Some(user) = &own {
							self.avatars.show_quiet(ui, user, 40.0, state.demo);
						} else {
							design::avatar(ui, &name, 40.0);
						}
						ui.vertical(|ui| {
							ui.horizontal(|ui| {
								ui.spacing_mut().item_spacing.x = 8.0;
								ui.label(design::medium(ui, &name, size).color(p.text_strong));
								ui.label(RichText::new(&clock).size(size * 0.8).color(p.muted));
							});
							for line in lines {
								let text = crate::i18n::translate(line);
								ui.add(
									egui::Label::new(RichText::new(text).size(size).color(p.text))
										.wrap(),
								);
							}
							if index == 1 {
								ui.label(
									RichText::new("https://discord.com")
										.size(size)
										.color(p.link),
								);
							}
						});
					});
				}
			});
	}

	/// The main window in miniature, following the layout switches below it.
	pub(super) fn layout_preview(&self, ui: &mut egui::Ui) {
		let p = design::window_palette(ui);
		let width = ui.available_width().min(380.0);
		let (rect, _) =
			ui.allocate_exact_size(vec2(ui.available_width(), 180.0), egui::Sense::hover());
		let frame = egui::Rect::from_center_size(rect.center(), vec2(width, 172.0));
		let value = self.reading_preferences;
		window(
			ui.painter(),
			frame,
			&p,
			Miniature {
				servers: !self.hide_server_list,
				members: value.show_members,
				sidebar: f32::from(value.sidebar_width) / 1000.0,
			},
		);
		ui.painter().rect_stroke(
			frame,
			8,
			egui::Stroke::new(1.0, design::palette(ui).border),
			egui::StrokeKind::Outside,
		);
	}
}
