//! The one menu component: every context menu, dropdown and submenu is built from [`Item`] rows
//! inside [`scroll`], so they share size, type, icons, checks, separators and keyboard handling.
use crate::{design, icons, icons::Icon};
use egui::{
	Color32, FontId, Rect, Sense, Vec2,
	containers::menu::{MenuConfig, MenuState, SubMenu},
	pos2, vec2,
};

pub const WIDTH: f32 = 224.0;
const MARGIN: i8 = 8;
const ROW: f32 = 34.0;
const TEXT: f32 = 14.0;
const SUBTEXT: f32 = 12.0;
/// Space between a row's edge and its content.
const PAD: f32 = 10.0;
const ICON: f32 = 18.0;
const AVATAR: f32 = 24.0;
/// A separator's own height, its line included.
const RULE: f32 = 13.0;

/// What a row shows before its label.
#[derive(Clone, Default)]
enum Lead {
	#[default]
	None,
	Icon(Icon),
	/// A role's colour.
	Dot(Color32),
	/// Room for an avatar, painted by [`Item::pick_user`].
	Avatar,
	/// A plugin's own glyph, tinted like the bundled ones.
	Texture(egui::TextureHandle),
}

/// What a row shows at its trailing edge.
#[derive(Clone, Copy, Default, PartialEq)]
enum Trail {
	#[default]
	None,
	Arrow,
	Check(bool),
	Radio(bool),
	/// The chosen one of a list of values.
	Chosen,
}

/// One menu row. Add it with `ui.add`, or use [`Item::pick`] to also close the menu.
#[must_use]
#[derive(Clone)]
pub struct Item {
	label: String,
	subtext: Option<String>,
	lead: Lead,
	trail: Trail,
	danger: bool,
	enabled: bool,
	keep_open: bool,
}

impl Item {
	/// `label` is shown as given; use [`Item::key`] for a localized row.
	pub fn new(label: impl Into<String>) -> Self {
		Self {
			label: label.into(),
			subtext: None,
			lead: Lead::None,
			trail: Trail::None,
			danger: false,
			enabled: true,
			keep_open: false,
		}
	}
	/// A row labelled by a localization key.
	pub fn key(key: &str) -> Self {
		Self::new(crate::i18n::translate(key))
	}
	/// A muted second line, such as the current notification level.
	pub fn subtext(mut self, text: Option<impl Into<String>>) -> Self {
		self.subtext = text
			.map(Into::into)
			.filter(|text: &String| !text.is_empty());
		self
	}
	pub fn icon(mut self, icon: Icon) -> Self {
		self.lead = Lead::Icon(icon);
		self
	}
	pub fn dot(mut self, color: Color32) -> Self {
		self.lead = Lead::Dot(color);
		self
	}
	pub fn texture(mut self, texture: egui::TextureHandle) -> Self {
		self.lead = Lead::Texture(texture);
		self
	}
	pub fn danger(mut self) -> Self {
		self.danger = true;
		self
	}
	/// A setting that is on or off, with a checkbox at the trailing edge.
	pub fn checked(mut self, on: bool) -> Self {
		self.trail = Trail::Check(on);
		self
	}
	/// One of a few exclusive values, with a radio mark at the trailing edge.
	pub fn radio(mut self, on: bool) -> Self {
		self.trail = Trail::Radio(on);
		self
	}
	/// One value of a longer list; only the current one carries a mark.
	pub fn chosen(mut self, on: bool) -> Self {
		self.trail = if on { Trail::Chosen } else { Trail::None };
		self
	}
	pub fn enabled(mut self, enabled: bool) -> Self {
		self.enabled = enabled;
		self
	}
	/// Keeps this row's submenu open while its rows are clicked, for lists of checkboxes.
	pub fn keep_open(mut self) -> Self {
		self.keep_open = true;
		self
	}
	/// Adds the row and closes the menu when it is clicked; returns whether it was.
	pub fn pick(self, ui: &mut egui::Ui) -> bool {
		let clicked = ui.add(self).clicked();
		if clicked {
			ui.close();
		}
		clicked
	}
	/// [`Item::pick`] for a person, led by their avatar.
	pub fn pick_user(
		mut self,
		ui: &mut egui::Ui,
		avatars: &mut crate::avatars::Avatars,
		user: &model::User,
		demo: bool,
	) -> bool {
		self.lead = Lead::Avatar;
		let response = ui.add(self);
		if ui.is_rect_visible(response.rect) {
			let rect = Rect::from_center_size(
				pos2(
					response.rect.left() + PAD + AVATAR / 2.0,
					response.rect.center().y,
				),
				Vec2::splat(AVATAR),
			);
			avatars.paint_user(ui, user, AVATAR, rect, demo);
		}
		if response.clicked() {
			ui.close();
		}
		response.clicked()
	}
	/// Adds the row with a submenu that opens beside it.
	pub fn submenu<R>(
		mut self,
		ui: &mut egui::Ui,
		content: impl FnOnce(&mut egui::Ui) -> R,
	) -> (egui::Response, Option<egui::InnerResponse<R>>) {
		self.trail = Trail::Arrow;
		let keep_open = self.keep_open;
		let response = ui.add(self);
		let mut config = config(ui.ctx());
		if keep_open {
			config = config.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
		}
		let inner = SubMenu::new()
			.config(config)
			.show(ui, &response, |ui| scroll(ui, content));
		(response, inner)
	}
	fn name(&self) -> String {
		match &self.subtext {
			Some(subtext) => format!("{}, {subtext}", self.label),
			None => self.label.clone(),
		}
	}
	fn row(self, ui: &mut egui::Ui) -> egui::Response {
		flush(ui);
		let colors = design::palette(ui);
		let ink = if self.danger {
			colors.danger
		} else {
			colors.text_strong
		};
		let lead = match self.lead {
			Lead::None => 0.0,
			Lead::Avatar => AVATAR + 8.0,
			_ => ICON + 8.0,
		};
		let trail = match self.trail {
			Trail::None => 0.0,
			_ => 28.0,
		};
		let width = ui.available_width();
		let room = (width - 2.0 * PAD - lead - trail).max(1.0);
		// A long translation wraps once instead of losing its end.
		let layout = |text: &str, font: FontId, color: Color32| {
			let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, room);
			job.wrap.max_rows = 2;
			ui.painter().layout_job(job)
		};
		let label = layout(
			&self.label,
			FontId::new(TEXT, design::medium_family(ui.ctx())),
			ink,
		);
		let subtext = self
			.subtext
			.as_deref()
			.map(|text| layout(text, FontId::proportional(SUBTEXT), colors.muted));
		let text = label.size().y + subtext.as_ref().map_or(0.0, |line| line.size().y + 1.0);
		let (rect, response) =
			ui.allocate_exact_size(vec2(width, (text + 14.0).max(ROW)), Sense::click());
		let enabled = ui.is_enabled();
		let (name, trail) = (self.name(), self.trail);
		response.widget_info(|| match trail {
			Trail::Check(on) => {
				egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, on, name.clone())
			}
			Trail::Radio(on) => {
				egui::WidgetInfo::selected(egui::Role::Button, enabled, on, name.clone())
			}
			Trail::Chosen => {
				egui::WidgetInfo::selected(egui::Role::Button, enabled, true, name.clone())
			}
			Trail::None | Trail::Arrow => {
				egui::WidgetInfo::labeled(egui::Role::Button, enabled, name.clone())
			}
		});
		if !ui.is_rect_visible(rect) {
			return response;
		}
		let open = trail == Trail::Arrow
			&& MenuState::from_ui(ui, |state, _| {
				state.open_item == Some(SubMenu::id_from_widget_id(response.id))
			});
		let hot = enabled && (response.hovered() || response.has_focus() || open);
		let painter = ui.painter();
		if hot {
			let fill = if self.danger {
				colors.danger.gamma_multiply(0.14)
			} else {
				highlight(ui)
			};
			painter.rect_filled(rect, 6, fill);
		}
		let center = pos2(rect.left() + PAD + ICON / 2.0, rect.center().y);
		let tint = match (self.danger, hot) {
			(true, _) => colors.danger,
			(false, true) => colors.text_strong,
			(false, false) => colors.muted,
		};
		let glyph = Rect::from_center_size(center, Vec2::splat(ICON));
		match self.lead {
			Lead::None | Lead::Avatar => {}
			Lead::Icon(icon) => icons::paint(painter, icon, glyph, tint),
			Lead::Dot(color) => {
				painter.circle_filled(center - vec2(2.0, 0.0), 6.0, color);
			}
			Lead::Texture(texture) => {
				painter.image(
					texture.id(),
					glyph,
					Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
					tint,
				);
			}
		}
		let x = rect.left() + PAD + lead;
		let mut y = rect.center().y - text / 2.0;
		let line = label.size().y;
		painter.galley(pos2(x, y), label, ink);
		if let Some(subtext) = subtext {
			y += line + 1.0;
			painter.galley(pos2(x, y), subtext, colors.muted);
		}
		let mark = |size: f32| {
			Rect::from_center_size(
				pos2(rect.right() - PAD - 9.0, rect.center().y),
				Vec2::splat(size),
			)
		};
		match trail {
			Trail::None => {}
			Trail::Arrow => icons::paint(
				painter,
				Icon::ChevronRight,
				mark(14.0).translate(vec2(3.0, 0.0)),
				tint,
			),
			Trail::Check(on) => design::checkbox_mark(ui, mark(18.0), on, false, hot),
			Trail::Radio(on) => design::radio_mark(ui, mark(18.0), on, hot),
			Trail::Chosen => icons::paint(painter, Icon::Check, mark(14.0), colors.accent),
		}
		response
	}
}

impl egui::Widget for Item {
	fn ui(self, ui: &mut egui::Ui) -> egui::Response {
		if self.enabled {
			self.row(ui)
		} else {
			ui.add_enabled_ui(false, |ui| self.row(ui)).inner
		}
	}
}

/// The separator owed to the next row, tracked per menu so optional groups never leave a
/// doubled, leading or trailing line.
#[derive(Clone, Copy, Default)]
struct Rule {
	pass: u64,
	rows: bool,
	owed: bool,
}

fn rule_id(ui: &egui::Ui) -> egui::Id {
	egui::Id::unique(("menu-rule", ui.layer_id()))
}

fn rule(ui: &egui::Ui) -> Rule {
	let pass = ui.ctx().cumulative_pass_nr();
	ui.data(|data| data.get_temp::<Rule>(rule_id(ui)))
		.filter(|rule| rule.pass == pass)
		.unwrap_or(Rule {
			pass,
			..Default::default()
		})
}

/// Starts a new group of rows. The line is drawn only once another row follows.
pub fn separator(ui: &egui::Ui) {
	let mut rule = rule(ui);
	rule.owed = rule.rows;
	ui.data_mut(|data| data.insert_temp(rule_id(ui), rule));
}

/// Draws the separator owed to the row about to be added. Content that is not an [`Item`]
/// calls this first.
pub fn flush(ui: &mut egui::Ui) {
	let mut state = rule(ui);
	if state.owed {
		let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), RULE), Sense::hover());
		ui.painter().hline(
			rect.x_range(),
			rect.center().y.round() + 0.5,
			edge(ui.ctx()),
		);
	}
	state.owed = false;
	state.rows = true;
	ui.data_mut(|data| data.insert_temp(rule_id(ui), state));
}

/// A quiet line of text between rows, such as why an action is unavailable.
pub fn note(ui: &mut egui::Ui, text: impl Into<String>) {
	flush(ui);
	let color = design::palette(ui).muted;
	egui::Frame::new()
		.inner_margin(egui::Margin::symmetric(PAD as i8, 6))
		.show(ui, |ui| {
			ui.add(
				egui::Label::new(design::regular(ui, text, SUBTEXT).color(color))
					.wrap()
					.selectable(false),
			);
		});
}

/// A quiet title over a group of rows.
pub fn heading(ui: &mut egui::Ui, key: &str) {
	flush(ui);
	let color = design::palette(ui).muted;
	egui::Frame::new()
		.inner_margin(egui::Margin {
			left: PAD as i8,
			right: PAD as i8,
			top: 6,
			bottom: 4,
		})
		.show(ui, |ui| {
			ui.add(
				egui::Label::new(
					design::medium(ui, crate::i18n::translate(key), SUBTEXT).color(color),
				)
				.selectable(false),
			);
		});
}

/// A filter field above a long list of rows.
pub fn filter(ui: &mut egui::Ui, text: &mut String, hint: &str) -> egui::Response {
	flush(ui);
	let response = design::search_input(ui, text, hint, ui.available_width());
	ui.add_space(6.0);
	response
}

/// Fill of a hovered row on the menu's own surface.
pub fn highlight(ui: &egui::Ui) -> Color32 {
	let colors = design::palette(ui);
	design::mix(fill(ui.ctx()), colors.text_strong, 0.075)
}

/// Menus sit one step above the page: raised in dark appearances, the page's own near-white in light.
fn fill(ctx: &egui::Context) -> Color32 {
	let colors = design::palette_for(ctx);
	let raised = if ctx.theme() == egui::Theme::Dark {
		colors.raised
	} else {
		colors.chat
	};
	Color32::from_rgb(raised.r(), raised.g(), raised.b())
}

/// The menu's outline and the lines between its groups.
fn edge(ctx: &egui::Context) -> egui::Stroke {
	let ink = design::palette_for(ctx).text_strong;
	egui::Stroke::new(1.0, design::mix(fill(ctx), ink, 0.1))
}

/// Shared sizes for a menu's `Ui`; [`scroll`] applies them itself.
pub fn setup(ui: &mut egui::Ui) {
	ui.set_width(WIDTH);
	ui.spacing_mut().item_spacing.y = 0.0;
}

/// The popup frame of every menu.
pub fn frame(ctx: &egui::Context) -> egui::Frame {
	egui::Frame::popup(&ctx.style_of(ctx.theme()))
		.fill(fill(ctx))
		.stroke(edge(ctx))
		.inner_margin(MARGIN)
		.corner_radius(8)
}

/// Gives submenus the same frame as their parent menu.
fn config(ctx: &egui::Context) -> MenuConfig {
	let (fill, edge) = (fill(ctx), edge(ctx));
	let mut config = MenuConfig::default().submenu_gap(4.0);
	config.style = egui::style::StyleModifier::from(move |style: &mut egui::Style| {
		egui::containers::menu::menu_style(style);
		style.spacing.menu_margin = egui::Margin::same(MARGIN);
		style.visuals.window_fill = fill;
		style.visuals.window_stroke = edge;
		style.visuals.menu_corner_radius = 8.into();
	});
	config
}

/// A plain egui menu button whose popup looks like every other menu.
pub fn button<'a>(
	ctx: &egui::Context,
	button: egui::Button<'a>,
) -> egui::containers::menu::MenuButton<'a> {
	egui::containers::menu::MenuButton::from_button(button).config(config(ctx))
}

/// Most of the viewport, floored so rows stay usable in very short windows.
fn max_height(ctx: &egui::Context) -> f32 {
	(ctx.content_rect().height() * 0.8).max(120.0)
}

/// The body of a menu. A menu taller than the window scrolls instead of clipping, and keyboard
/// focus is brought into view only on the frame it changes, so it never fights the wheel.
pub fn scroll<R>(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui) -> R) -> R {
	setup(ui);
	let max_height = max_height(ui.ctx());
	let layer = ui.layer_id();
	let last_focus = egui::Id::unique(("menu-scroll-focus", layer, ui.scope_id()));
	let previous = ui
		.ctx()
		.data(|d| d.get_temp::<Option<egui::Id>>(last_focus))
		.flatten();
	egui::ScrollArea::vertical()
		.min_scrolled_height(max_height)
		.max_height(max_height)
		.scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
		.show(ui, |ui| {
			let out = content(ui);
			let focused = ui.ctx().memory(|m| m.focused());
			ui.ctx().data_mut(|d| d.insert_temp(last_focus, focused));
			if focused != previous
				&& let Some(id) = focused
				&& let Some(response) = ui.ctx().read_response(id)
				&& response.layer_id == layer
			{
				response.scroll_to_me(None);
			}
			out
		})
		.inner
}

/// Shows `popup` as a menu: shared frame, width and scrolling.
pub fn show<R>(
	popup: egui::Popup<'_>,
	content: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<egui::InnerResponse<R>> {
	let frame = frame(popup.ctx());
	popup.frame(frame).show(|ui| scroll(ui, content))
}

/// A dropdown below `button`, toggled by clicking it.
pub fn dropdown<R>(
	button: &egui::Response,
	content: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<egui::InnerResponse<R>> {
	show(egui::Popup::menu(button).gap(6.0), content)
}

/// A dropdown that stays open while its settings are changed.
pub fn dropdown_keep<R>(
	button: &egui::Response,
	content: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<egui::InnerResponse<R>> {
	show(
		egui::Popup::menu(button)
			.gap(6.0)
			.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
		content,
	)
}

/// Dropdowns opened from the trailing edge of a row or header.
pub fn dropdown_end<R>(
	button: &egui::Response,
	content: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<egui::InnerResponse<R>> {
	show(
		egui::Popup::menu(button)
			.align(egui::RectAlign::BOTTOM_END)
			.gap(6.0),
		content,
	)
}

/// The nested "Apps" submenu: one entry per application, each with its context commands.
/// `commands` is bounded by the catalog loader; grouping keeps first-seen order.
pub fn apps(
	ui: &mut egui::Ui,
	item: Item,
	commands: &[model::application_commands::Command],
	enabled: bool,
	on_pick: &mut dyn FnMut(&model::application_commands::Command),
) {
	if commands.is_empty() {
		return;
	}
	// Grouped by application ID, since display names can collide.
	let mut apps: Vec<(model::Id, &str)> = Vec::new();
	for command in commands {
		if !apps.iter().any(|(id, _)| *id == command.application_id) {
			apps.push((command.application_id, &command.application_name));
		}
	}
	item.submenu(ui, |ui| {
		for (app, name) in &apps {
			Item::new(*name).submenu(ui, |ui| {
				for command in commands.iter().filter(|c| c.application_id == *app) {
					if Item::new(&command.name).enabled(enabled).pick(ui) {
						on_pick(command);
					}
				}
			});
		}
	});
}
