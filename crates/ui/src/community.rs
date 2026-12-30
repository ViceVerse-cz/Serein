//! Community server pages above the channel list: Server Guide and Channels & Roles.
use crate::{
	MessagingUi,
	avatars::{Avatars, cover_uv},
	design,
	i18n::{translate, translate_args, translate_count},
	icons,
};
use client_core::{Command, State, channel_list::Change, server_guide::Page};
use egui::{Align2, Color32, CornerRadius, FontId, Rect, RichText, Sense, Stroke, pos2, vec2};
use model::{
	Channel, Id, ReactionEmoji,
	onboarding::Prompt,
	server_guide::{Guide, ImageHash},
};
use std::sync::Arc;

/// Guide state holds local diagnostic labels. Other failures keep their original notice.
fn guide_notice(error: &str) -> &str {
	match error {
		"Server guide response was invalid" => "server-guide-response-invalid",
		"Server guide was not queued; try again" => "server-guide-queue-error",
		_ => error,
	}
}

/// Below this the guide's side column moves under the main one.
const TWO_COLUMNS: f32 = 720.0;
const ASIDE: f32 = 300.0;
const PAGE: f32 = 1080.0;

#[derive(Default)]
pub(crate) struct ServerPages {
	open: Option<(Id, Page)>,
	query: String,
	/// A row above the channel list was clicked this frame.
	pub(crate) requested: Option<Page>,
	pub(crate) members: crate::server_members::MembersUi,
	/// The Members page holds the shared administration state until it closes.
	holds_admin: bool,
	/// "Choose Your Channels" was closed this session.
	tip_closed: bool,
}

/// One row above the channel list.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lead {
	/// Boost Goal pill: boosts applied, and whether the goal denominator still
	/// shows (`Guild::boost_goal_pending`); rides along so the row paints statelessly.
	BoostGoal(u32, bool),
	Progress(usize, usize),
	ProgressBar(usize, usize),
	Guide,
	Roles,
	Browse,
	Members,
	Rule,
}
/// The rows Discord puts between a server's banner and its channels.
pub(crate) fn lead_rows(state: &State, guild: Id) -> Vec<Lead> {
	let pages = state.server_pages(guild);
	let mut rows = Vec::new();
	// Under the banner, before Server Guide: the row scrolls with the list, so it
	// never sticks over the server header picture (#1594).
	if let Some(g) = state.guild(guild)
		&& g.premium_progress_bar_enabled == Some(true)
	{
		rows.push(Lead::BoostGoal(
			g.premium_subscription_count.unwrap_or(0),
			g.boost_goal_pending(),
		));
	}
	if let Some((done, all)) = state.guide_progress(guild) {
		rows.extend([Lead::Progress(done, all), Lead::ProgressBar(done, all)]);
	}
	if pages.guide {
		rows.push(Lead::Guide);
	}
	if pages.roles {
		rows.push(Lead::Roles);
	} else if state.channel_list_opt_in(guild) == Some(true) {
		rows.push(Lead::Browse);
	}
	let members = state.lists_members_page(guild);
	if members {
		rows.push(Lead::Members);
	}
	if pages.guide || pages.roles || members {
		rows.push(Lead::Rule);
	}
	rows
}

fn hashed(prefix: &str, id: Id, hash: Option<ImageHash>) -> Option<String> {
	hash.map(|hash| format!("{prefix}-{id}-{hash}"))
}
/// The widest artwork a server has, best first: its guide header, discovery splash, invite
/// splash and banner.
pub(crate) fn art_key(state: &State, guild: Id) -> Option<String> {
	let look = state
		.onboarding
		.gates
		.get(&guild)
		.map(|gate| gate.look)
		.unwrap_or_default();
	hashed("home-header", guild, look.home_header)
		.or_else(|| hashed("discovery-splash", guild, look.discovery_splash))
		.or_else(|| hashed("splash", guild, look.splash))
		.or_else(|| state.guild(guild).and_then(model::Guild::banner_key))
}
/// Fills `rect` with the server's artwork, or `fallback` until it is there.
pub(crate) fn paint_art(
	ui: &mut egui::Ui,
	avatars: &mut Avatars,
	key: Option<String>,
	rect: Rect,
	radius: CornerRadius,
	(tint, fallback): (Color32, Color32),
	demo: bool,
) {
	let accent = design::palette(ui).accent.gamma_multiply(0.4);
	match key.map(|key| avatars.guild_banner(ui.ctx(), key, false, accent, demo)) {
		Some(Ok(texture)) => egui::Image::new(&texture)
			.uv(cover_uv(texture.resolution_vec2(), rect.size()))
			.tint(tint)
			.corner_radius(radius)
			.paint_at(ui, rect),
		_ => {
			ui.painter().rect_filled(rect, radius, fallback);
		}
	}
}
/// Whether `emoji` could be drawn; custom emoji appear once their image arrives.
pub(crate) fn paint_emoji(
	ui: &mut egui::Ui,
	avatars: &mut Avatars,
	emoji: &ReactionEmoji,
	rect: Rect,
	demo: bool,
) -> bool {
	let image = match emoji.id {
		Some(id) => avatars.custom_image(ui.ctx(), id, rect.width(), demo),
		None => emoji
			.name
			.as_deref()
			.and_then(|name| crate::emoji::image(ui.ctx(), name, rect.width())),
	};
	image.is_some_and(|image| {
		image.paint_at(ui, rect);
		true
	})
}

fn layout(
	ui: &egui::Ui,
	text: &str,
	font: FontId,
	color: Color32,
	width: f32,
) -> Arc<egui::Galley> {
	ui.painter().layout(
		crate::emoji::presentation(text).into_owned(),
		font,
		color,
		width,
	)
}
fn semibold(ui: &egui::Ui, size: f32) -> FontId {
	FontId::new(size, design::semibold_family(ui.ctx()))
}
fn medium(ui: &egui::Ui, size: f32) -> FontId {
	FontId::new(size, design::medium_family(ui.ctx()))
}

/// The answers to one question, two beside each other where there is room. Returns the clicked
/// answer. `common` adds how many members already gave a chosen answer.
pub(crate) fn option_grid(
	ui: &mut egui::Ui,
	avatars: &mut Avatars,
	prompt: &Prompt,
	chosen: &[Id],
	common: bool,
	demo: bool,
) -> Option<Id> {
	const GAP: f32 = 10.0;
	const PAD: f32 = 14.0;
	const EMOJI: f32 = 24.0;
	let colors = design::palette(ui);
	let enabled = ui.is_enabled();
	let dim = |color: Color32| {
		if enabled {
			color
		} else {
			color.gamma_multiply(0.6)
		}
	};
	let columns = if ui.available_width() >= 420.0 { 2 } else { 1 };
	let width = (ui.available_width() - GAP * (columns - 1) as f32) / columns as f32;
	let mut clicked = None;
	// Room for the first row's badge, which straddles the card's edge.
	ui.add_space(10.0);
	for row in prompt.options.chunks(columns) {
		let cells: Vec<_> = row
			.iter()
			.map(|option| {
				let indent = PAD
					+ if option.emoji.is_some() {
						EMOJI + 12.0
					} else {
						0.0
					};
				let text = (width - indent - PAD).max(40.0);
				let title = layout(
					ui,
					&option.title,
					medium(ui, 15.0),
					dim(colors.text_strong),
					text,
				);
				let detail = option.description.as_deref().map(|detail| {
					layout(
						ui,
						detail,
						FontId::proportional(12.5),
						dim(colors.text),
						text,
					)
				});
				let height = title.size().y + detail.as_ref().map_or(0.0, |d| d.size().y + 3.0);
				(option, indent, title, detail, height)
			})
			.collect();
		let height = cells
			.iter()
			.map(|cell| cell.4 + 26.0)
			.fold(46.0_f32, f32::max)
			.ceil();
		let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
		for (column, (option, indent, title, detail, text)) in cells.into_iter().enumerate() {
			let rect = Rect::from_min_size(
				line.min + vec2(column as f32 * (width + GAP), 0.0),
				vec2(width, height),
			);
			let on = chosen.contains(&option.id);
			let response = ui
				.interact(
					rect,
					ui.scope_id().with(("option", option.id)),
					if enabled {
						Sense::click()
					} else {
						Sense::hover()
					},
				)
				.on_hover_cursor(if enabled {
					egui::CursorIcon::PointingHand
				} else {
					egui::CursorIcon::Default
				});
			let role = if prompt.single_select {
				egui::Role::RadioButton
			} else {
				egui::Role::CheckBox
			};
			response.widget_info(|| egui::WidgetInfo::selected(role, enabled, on, &option.title));
			if response.clicked() {
				clicked = Some(option.id);
			}
			if !ui.is_rect_visible(rect.expand(12.0)) {
				continue;
			}
			let hot = enabled && (response.hovered() || response.has_focus());
			let rest = design::mix(colors.raised, colors.text_strong, 0.035);
			let fill = match (on, hot) {
				(true, _) => design::mix(rest, colors.accent, 0.12),
				(false, true) => design::mix(rest, colors.text_strong, 0.05),
				(false, false) => rest,
			};
			let stroke = if on || response.has_focus() {
				Stroke::new(1.5, dim(colors.accent))
			} else {
				Stroke::new(1.0, colors.border)
			};
			ui.painter()
				.rect(rect, 10, fill, stroke, egui::StrokeKind::Inside);
			if let Some(emoji) = &option.emoji {
				let at = Rect::from_center_size(
					pos2(rect.left() + PAD + EMOJI * 0.5, rect.center().y),
					vec2(EMOJI, EMOJI),
				);
				paint_emoji(ui, avatars, emoji, at, demo);
			}
			let mut at = pos2(rect.left() + indent, rect.center().y - text * 0.5);
			let title_height = title.size().y;
			ui.painter().galley(at, title, colors.text_strong);
			if let Some(detail) = detail {
				at.y += title_height + 3.0;
				ui.painter().galley(at, detail, colors.text);
			}
			if on {
				chosen_badge(ui, rect.right_top(), option.members.filter(|_| common));
			}
		}
		ui.add_space(GAP - ui.spacing().item_spacing.y);
	}
	clicked
}
/// The round check on a chosen answer's corner, and "+12 people in common" beside it.
fn chosen_badge(ui: &egui::Ui, corner: egui::Pos2, members: Option<u64>) {
	let colors = design::palette(ui);
	let painter = ui.painter();
	let center = corner + vec2(-2.0, 1.0);
	painter.circle_filled(center, 9.0, colors.accent);
	icons::paint(
		painter,
		icons::Icon::Check,
		Rect::from_center_size(center, vec2(12.0, 12.0)),
		colors.accent_text,
	);
	if let Some(members) = members.filter(|members| *members > 0) {
		let count = usize::try_from(members).unwrap_or(usize::MAX);
		let text = painter.layout_no_wrap(
			translate_count("onboarding-common", count, &[]),
			medium(ui, 11.5),
			colors.accent_text,
		);
		let pill = Rect::from_min_size(
			pos2(center.x - 18.0 - text.size().x - 14.0, center.y - 9.0),
			vec2(text.size().x + 14.0, 18.0),
		);
		painter.rect_filled(pill, 9, colors.accent);
		painter.galley(pill.center() - text.size() * 0.5, text, colors.accent_text);
	}
}

/// Discord's guide glyph, a signpost with two boards.
fn signpost(painter: &egui::Painter, rect: Rect, color: Color32) {
	let at = |x: f32, y: f32| rect.min + vec2(x, y) * (rect.width() / 24.0);
	painter.rect_filled(Rect::from_min_max(at(11.0, 2.0), at(13.0, 22.0)), 1, color);
	for points in [
		[
			at(4.0, 4.0),
			at(18.0, 4.0),
			at(21.0, 7.0),
			at(18.0, 10.0),
			at(4.0, 10.0),
		],
		[
			at(20.0, 11.5),
			at(20.0, 17.0),
			at(6.5, 17.0),
			at(4.0, 14.25),
			at(6.5, 11.5),
		],
	] {
		painter.add(egui::Shape::convex_polygon(
			points.to_vec(),
			color,
			Stroke::NONE,
		));
	}
}
/// Channels & Roles: a list under a magnifier.
fn list_search(painter: &egui::Painter, rect: Rect, color: Color32) {
	let scale = rect.width() / 24.0;
	let at = |x: f32, y: f32| rect.min + vec2(x, y) * scale;
	let stroke = Stroke::new(2.0 * scale, color);
	for (y, right) in [(5.0, 21.0), (10.0, 21.0), (15.0, 11.0), (20.0, 11.0)] {
		painter.line_segment([at(3.0, y), at(right, y)], stroke);
	}
	painter.circle_stroke(at(16.5, 16.5), 3.2 * scale, stroke);
	painter.line_segment([at(19.0, 19.0), at(21.5, 21.5)], stroke);
}
fn page_icon(painter: &egui::Painter, page: Page, rect: Rect, color: Color32) {
	match page {
		Page::Guide => signpost(painter, rect, color),
		Page::Customize | Page::Browse => list_search(painter, rect, color),
		Page::Members => icons::paint(painter, icons::Icon::People, rect, color),
	}
}

/// Viewable channels grouped like the sidebar: uncategorized first, then each category. A
/// query keeps matching channels and categories whose name matches.
fn groups<'a>(
	state: &'a State,
	guild: Id,
	query: &str,
) -> Vec<(Option<&'a Channel>, Vec<&'a Channel>)> {
	let query = query.trim().to_lowercase();
	let rank = |c: &&Channel| (matches!(c.kind, 2 | 13), c.position, c.id);
	let mut categories: Vec<_> = state
		.channels
		.iter()
		.filter(|c| c.guild == Some(guild) && c.kind == 4 && state.can_view(c.id))
		.collect();
	categories.sort_unstable_by_key(|c| (c.position, c.id));
	let matches = |c: &Channel| {
		query.is_empty()
			|| c.name.to_lowercase().contains(&query)
			|| c.topic
				.as_ref()
				.is_some_and(|t| t.to_lowercase().contains(&query))
	};
	let channels: Vec<_> = state
		.channels
		.iter()
		.filter(|c| {
			c.guild == Some(guild)
				&& !matches!(c.kind, 4 | 10..=12)
				&& !state.onboarding.resources.contains(&c.id)
				&& state.can_view(c.id)
		})
		.collect();
	let children = |parent: Option<Id>, all: bool| {
		let mut list: Vec<_> = channels
			.iter()
			.copied()
			.filter(|c| {
				(match parent {
					Some(parent) => c.parent_id == Some(parent),
					None => c
						.parent_id
						.is_none_or(|id| !categories.iter().any(|cat| cat.id == id)),
				}) && (all || matches(c))
			})
			.collect();
		list.sort_unstable_by_key(rank);
		list
	};
	let mut groups = vec![(None, children(None, false))];
	for category in &categories {
		groups.push((
			Some(*category),
			children(Some(category.id), matches(category)),
		));
	}
	// A category without channels has nothing to follow.
	groups.retain(|(_, list)| !list.is_empty());
	groups
}

impl MessagingUi {
	/// Shows a server page in place of the conversation.
	pub fn open_server_page(&mut self, state: &mut State, guild: Id, page: Page) {
		if state.guild(guild).is_none() {
			return;
		}
		if self.community.open.map(|(id, _)| id) != Some(guild) {
			self.community.query.clear();
		}
		state.leave_conversation();
		self.navigation_channel = None;
		self.guild = Some(guild);
		self.community.open = Some((guild, page));
	}
	/// The open page; choosing a channel or another server closes it.
	pub(crate) fn server_page(&mut self, state: &State) -> Option<(Id, Page)> {
		let (guild, page) = self.community.open?;
		if state.selected.is_some() || self.guild != Some(guild) || state.guild(guild).is_none() {
			self.community.open = None;
			return None;
		}
		let pages = state.server_pages(guild);
		match page {
			Page::Guide if !pages.guide => {
				self.community.open = None;
				None
			}
			Page::Members if !state.can_open_member_settings(guild) => {
				self.community.open = None;
				None
			}
			Page::Customize if !pages.roles => Some((guild, Page::Browse)),
			page => Some((guild, page)),
		}
	}
	/// Asks for what the visible server's guide, questions and unsent answers need next.
	pub(crate) fn poll_server_page(&mut self, state: &mut State, commands: &mut Vec<Command>) {
		let page = self.server_page(state).map(|(_, page)| page);
		let members = page == Some(Page::Members);
		if self.community.holds_admin && !members && !self.server_settings.is_open() {
			state.close_server_admin();
		}
		self.community.holds_admin = members;
		if let Some(command) = state.poll_server_guide(self.guild, page) {
			commands.push(command);
		}
	}

	/// One row above the channels; returns the page a click opens.
	pub(crate) fn lead_row(&mut self, ui: &mut egui::Ui, lead: Lead, height: f32) -> Option<Page> {
		let colors = design::palette(ui);
		let scale = f32::from(self.text_sizes.channels) / 100.0;
		let (rect, response) = ui.allocate_exact_size(
			vec2(ui.available_width(), height),
			if matches!(lead, Lead::Rule | Lead::BoostGoal(..)) {
				Sense::hover()
			} else {
				Sense::click()
			},
		);
		let painter = ui.painter();
		let (page, label) = match lead {
			Lead::BoostGoal(boosts, pending) => {
				// Display only until the Server Boosts screen lands (#1556): hover
				// sense, no chevron, so it never promises navigation it cannot do.
				let goal = model::Guild::BOOST_GOAL;
				let count = if pending {
					translate_args(
						"boost-goal-count",
						&[("boosts", &boosts.to_string()), ("goal", &goal.to_string())],
					)
				} else {
					// At/past every known goal (33, incl. the 36-goal servers) Discord
					// drops the denominator: bare count under the \u{1f389} label.
					// $count selects plurals (cs/pl/ru); $boosts fills the other catalogs.
					translate_count(
						"boost-goal-boosts",
						boosts as usize,
						&[("boosts", &boosts.to_string())],
					)
				};
				let label = if pending {
					translate("boost-goal")
				} else {
					translate("boost-goal-complete")
				};
				let pill = rect.shrink2(vec2(0.0, 4.0));
				painter.rect_filled(pill, 13, colors.hover);
				if boosts > 0 {
					let frac = (boosts as f32 / goal.max(1) as f32).clamp(0.0, 1.0);
					let inner = pill.shrink(2.0);
					let fill = Rect::from_min_size(
						inner.min,
						vec2(
							(inner.width() * frac)
								.max(inner.height())
								.min(inner.width()),
							inner.height(),
						),
					);
					let pink = Color32::from_rgb(0xff, 0x4c, 0xd2);
					painter.rect_filled(fill, 11, pink.gamma_multiply(0.35));
				}
				let font = FontId::proportional(12.0 * scale);
				let count_galley = painter.layout_no_wrap(count.clone(), font.clone(), colors.text);
				let count_left = pill.right() - count_galley.size().x - 8.0;
				let label_max = (count_left - pill.left() - 16.0).max(0.0);
				let shown_label = {
					let probe = painter.layout_no_wrap(label.clone(), font.clone(), colors.text);
					if probe.size().x <= label_max {
						label.clone()
					} else {
						// Clip beside the count instead of painting over it; the
						// ellipsis counts against the budget.
						let ellipsis_w = painter
							.layout_no_wrap("\u{2026}".to_owned(), font.clone(), colors.text)
							.size()
							.x;
						if ellipsis_w > label_max {
							String::new()
						} else {
							let mut shown = String::new();
							for ch in label.chars() {
								let candidate = format!("{shown}{ch}");
								let w = painter
									.layout_no_wrap(candidate.clone(), font.clone(), colors.text)
									.size()
									.x;
								if w + ellipsis_w > label_max {
									break;
								}
								shown = candidate;
							}
							format!("{shown}\u{2026}")
						}
					}
				};
				let label_galley = painter.layout_no_wrap(shown_label, font.clone(), colors.text);
				painter.galley(
					pos2(
						pill.left() + 8.0,
						pill.center().y - label_galley.size().y / 2.0,
					),
					label_galley,
					colors.text,
				);
				painter.galley(
					pos2(count_left, pill.center().y - count_galley.size().y / 2.0),
					count_galley,
					colors.text,
				);
				let accessible = format!("{label}, {count}");
				response.widget_info(|| {
					egui::WidgetInfo::labeled(
						egui::Role::Label,
						ui.is_enabled(),
						accessible.clone(),
					)
				});
				return None;
			}
			Lead::Progress(done, all) | Lead::ProgressBar(done, all) => {
				let values = [("done", &*done.to_string()), ("total", &*all.to_string())];
				let count = translate_args("server-guide-progress", &values);
				let title = translate("server-guide-get-started");
				response.widget_info(|| {
					egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{title}, {count}"))
				});
				let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
				if matches!(lead, Lead::Progress(..)) {
					let y = rect.bottom() - 11.0;
					painter.text(
						pos2(rect.left() + 8.0, y),
						Align2::LEFT_CENTER,
						title,
						semibold(ui, 13.5 * scale),
						colors.text_strong,
					);
					icons::paint(
						painter,
						icons::Icon::ChevronRight,
						Rect::from_center_size(pos2(rect.right() - 13.0, y), vec2(12.0, 12.0)),
						colors.text_strong,
					);
					painter.text(
						pos2(rect.right() - 23.0, y),
						Align2::RIGHT_CENTER,
						count,
						medium(ui, 12.0 * scale),
						colors.text,
					);
				} else {
					let track = Rect::from_min_size(
						rect.min + vec2(8.0, 5.0),
						vec2(rect.width() - 16.0, 4.0),
					);
					painter.rect_filled(track, 2, colors.hover);
					let share = (done as f32 / all.max(1) as f32).max(0.03);
					let bar = Rect::from_min_size(track.min, vec2(track.width() * share, 4.0));
					painter.rect_filled(bar, 2, colors.positive);
					painter.hline(
						rect.x_range(),
						rect.top() + 22.0,
						Stroke::new(1.0, colors.border),
					);
				}
				return response.clicked().then_some(Page::Guide);
			}
			Lead::Rule => {
				painter.hline(
					rect.x_range().shrink(8.0),
					rect.center().y - 6.0,
					Stroke::new(1.0, colors.border),
				);
				return None;
			}
			Lead::Guide => (Page::Guide, "server-guide-title"),
			Lead::Roles => (Page::Customize, "channels-roles-title"),
			Lead::Browse => (Page::Browse, "channel-browser-title"),
			Lead::Members => (Page::Members, "server-settings-page-members"),
		};
		let label = translate(label);
		let active = self.community.open.is_some_and(|(guild, open)| {
			let tab = |page| match page {
				Page::Customize => Page::Browse,
				page => page,
			};
			Some(guild) == self.guild && tab(open) == tab(page)
		});
		response
			.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, &label));
		let hot = response.hovered() || response.has_focus();
		let row = rect.shrink2(vec2(0.0, 1.0));
		if active || hot {
			let fill = if active {
				colors.selected
			} else {
				design::row_highlight(ui, colors.hover, 1.0)
			};
			painter.rect_filled(row, 8, fill);
		}
		let color = if active || hot {
			colors.text_strong
		} else {
			colors.muted
		};
		let glyph =
			Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), vec2(20.0, 20.0));
		page_icon(painter, page, glyph, color);
		painter.text(
			pos2(rect.left() + 36.0, rect.center().y),
			Align2::LEFT_CENTER,
			label,
			medium(ui, 15.0 * scale),
			color,
		);
		response.clicked().then_some(page)
	}

	/// Header and body of the open page, filling the conversation area.
	pub(crate) fn show_server_page(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		(guild, page): (Id, Page),
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		let fill = if design::has_section_background(ui) {
			design::section_surface(
				ui,
				design::window_palette(ui).chat,
				design::ImageSection::TopBar,
			)
		} else {
			Color32::TRANSPARENT
		};
		let title = match page {
			Page::Guide => "server-guide-title",
			Page::Members => "server-settings-page-members",
			_ if state.server_pages(guild).roles => "channels-roles-title",
			_ => "channel-browser-title",
		};
		egui::Panel::top("channel-header")
			.exact_size(48.0)
			.show_separator_line(false)
			.frame(
				egui::Frame::new()
					.fill(fill)
					.inner_margin(egui::Margin::symmetric(16, 0)),
			)
			.show(ui, |ui| {
				let rect = ui.max_rect();
				ui.painter().hline(
					rect.x_range().expand(16.0),
					rect.bottom(),
					Stroke::new(1.0, colors.border),
				);
				ui.horizontal_centered(|ui| {
					ui.spacing_mut().item_spacing.x = 8.0;
					let (icon, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
					page_icon(ui.painter(), page, icon, colors.muted);
					ui.add(
						egui::Label::new(
							design::semibold(ui, translate(title), 16.0).color(colors.text_strong),
						)
						.truncate()
						.selectable(false),
					);
					if !self.shows_title_bar() {
						ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
							self.inbox.button(ui, state)
						});
					}
				});
			});
		if page == Page::Members {
			self.community.members.show(
				ui,
				state,
				guild,
				&mut crate::server_members::Host {
					avatars: &mut self.avatars,
					profile: &mut self.profile,
					user_action: &mut self.user_action,
					hide_tags: self.cosmetics.hide_clan_tags,
					covered: self.server_settings.is_open(),
				},
				commands,
			);
			return;
		}
		let tab = page != Page::Guide;
		egui::ScrollArea::vertical()
			.id_salt(("server-page", guild, tab, page == Page::Browse))
			.auto_shrink([false, false])
			.show(ui, |ui| {
				let side = ((ui.available_width() - PAGE) * 0.5).max(16.0);
				let width = ui.available_width() - side * 2.0;
				ui.add_space(16.0);
				ui.horizontal_top(|ui| {
					// A spacer does not receive the horizontal item gap.
					let left = if tab {
						side
					} else {
						side - ui.spacing().item_spacing.x
					};
					ui.add_space(left);
					ui.vertical(|ui| {
						ui.set_width(width);
						match page {
							Page::Guide => self.guide_page(ui, state, guild, commands),
							_ => self.roles_page(ui, state, guild, page, commands),
						}
					});
				});
				ui.add_space(32.0);
			});
	}

	fn guide_page(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		let demo = state.demo;
		let Some(server) = state.guild(guild).cloned() else {
			return;
		};
		ui.spacing_mut().item_spacing.y = 8.0;
		let width = ui.available_width();
		let height = (width * 0.25).clamp(120.0, 260.0);
		let (art, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
		paint_art(
			ui,
			&mut self.avatars,
			art_key(state, guild),
			art,
			CornerRadius::same(16),
			(
				Color32::WHITE,
				design::mix(colors.raised, colors.accent, 0.25),
			),
			demo,
		);
		let icon = Rect::from_min_size(
			pos2(art.left() + 24.0, art.bottom() - 52.0),
			vec2(96.0, 96.0),
		);
		let chat = design::window_palette(ui).chat;
		ui.painter().rect_filled(icon.expand(7.0), 26, chat);
		self.avatars.paint_guild(ui, &server, icon, demo, 22);
		ui.add_space(52.0);
		egui::Frame::new()
			.inner_margin(egui::Margin::symmetric(16, 0))
			.show(ui, |ui| self.guide_body(ui, state, &server, commands));
	}

	fn guide_body(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		server: &model::Guild,
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		let guild = server.id;
		let mut invite = None;
		ui.horizontal(|ui| {
			ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
				if let Some(channel) = state.invite_channel(guild)
					&& design::button(ui, "server-guide-invite", design::ButtonKind::Outline)
						.clicked()
				{
					invite = Some(channel);
				}
				ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
					let features = state
						.onboarding
						.gates
						.get(&guild)
						.map(|gate| gate.features)
						.unwrap_or_default();
					ui.spacing_mut().item_spacing.x = 10.0;
					ui.add(
						egui::Label::new(
							design::semibold(ui, crate::emoji::presentation(&server.name), 28.0)
								.color(colors.text_strong),
						)
						.truncate(),
					);
					if features.verified || features.partnered {
						icons::inline(ui, icons::Icon::Verified, 24.0, colors.accent);
					}
				});
			});
		});
		if let Some(channel) = invite {
			self.server_menu.open_invite(state, guild, channel);
		}
		ui.add_space(20.0);
		if state.server_guide_cache_blocked(guild) {
			design::notice(ui, design::Level::Warning, "channels-roles-cache-full");
			return;
		}
		if state.guide_completion_history_full(guild) {
			design::notice(ui, design::Level::Warning, "server-guide-history-full");
		}
		let entry = state.server_guide(guild);
		let error = entry.and_then(|entry| entry.guide_error);
		if let Some(error) = error {
			design::notice(ui, design::Level::Error, guide_notice(error));
			if design::button(ui, "onboarding-show-try-again", design::ButtonKind::Outline)
				.clicked()
			{
				state.retry_server_guide(guild);
			}
			return;
		}
		let Some(guide) = entry.and_then(|entry| entry.guide.clone()) else {
			crate::skeleton::cards(
				ui,
				&translate("onboarding-body-loading"),
				crate::skeleton::Card {
					height: 66.0,
					avatar: 40.0,
					gap: 8.0,
					lines: 2,
				},
				4,
			);
			return;
		};
		let mut open = None;
		let wide = ui.available_width() >= TWO_COLUMNS;
		ui.horizontal_top(|ui| {
			ui.spacing_mut().item_spacing.x = 24.0;
			let main = if wide {
				ui.available_width() - ASIDE - 24.0
			} else {
				ui.available_width()
			};
			ui.vertical(|ui| {
				ui.set_width(main);
				self.guide_main(ui, state, guild, &guide, &mut open);
				if !wide {
					ui.add_space(16.0);
					self.guide_aside(ui, state, server, &guide, &mut open);
				}
			});
			if wide {
				ui.vertical(|ui| {
					ui.set_width(ASIDE);
					self.guide_aside(ui, state, server, &guide, &mut open);
				});
			}
		});
		if let Some(channel) = open
			&& let Some(command) = state.select(channel)
		{
			commands.push(command);
		}
	}

	fn guide_main(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		guild: Id,
		guide: &Guide,
		open: &mut Option<Id>,
	) {
		let colors = design::palette(ui);
		let demo = state.demo;
		let new = state.new_member(guild) || guide.resources.is_empty();
		if let Some(message) = guide.message.as_ref().filter(|_| new) {
			self.welcome_card(ui, state, guild, guide, message);
			ui.add_space(16.0);
		}
		let heading = |ui: &mut egui::Ui, key: &str| {
			ui.label(design::semibold(ui, translate(key), 18.0).color(colors.text_strong));
		};
		if new {
			let rules = state
				.onboarding
				.gates
				.get(&guild)
				.and_then(|gate| gate.look.rules_channel)
				.filter(|id| state.can_view(*id));
			if guide.tasks.is_empty() && rules.is_none() {
				if guide.message.is_none() {
					design::empty_state(
						ui,
						icons::Icon::Compass,
						"server-guide-title",
						"server-guide-empty",
					);
				}
				return;
			}
			heading(ui, "server-guide-get-started");
			for task in &guide.tasks {
				let place = state.channel(task.channel);
				let detail = place.map(|c| format!("#{}", c.name));
				let row = Row {
					title: &task.title,
					detail: detail.as_deref(),
					image: hashed("task-icon", task.channel, task.icon),
					emoji: task.emoji.as_ref(),
					glyph: icons::channel(place.map_or(0, |c| c.kind)),
					done: Some(guide.done(task.channel)),
				};
				if guide_row(ui, &mut self.avatars, row, demo) {
					*open = Some(task.channel);
				}
			}
			if let Some(rules) = rules {
				let title = translate("server-guide-read-rules");
				let row = Row {
					title: &title,
					detail: None,
					image: None,
					emoji: None,
					glyph: icons::Icon::FileText,
					done: None,
				};
				if ui
					.push_id("rules", |ui| guide_row(ui, &mut self.avatars, row, demo))
					.inner
				{
					*open = Some(rules);
				}
			}
		} else {
			heading(ui, "server-guide-resources");
			for resource in &guide.resources {
				let row = Row {
					title: &resource.title,
					detail: resource.description.as_deref(),
					image: hashed("resource-icon", resource.channel, resource.icon),
					emoji: resource.emoji.as_ref(),
					glyph: icons::Icon::FileText,
					done: None,
				};
				if guide_row(ui, &mut self.avatars, row, demo) {
					*open = Some(resource.channel);
				}
			}
		}
	}

	/// The welcome message under its author, whose picture straddles the card's upper edge.
	fn welcome_card(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		guild: Id,
		guide: &Guide,
		message: &str,
	) {
		let colors = design::palette(ui);
		let author = guide.author.as_ref();
		let width = ui.available_width();
		let mut job = egui::text::LayoutJob::default();
		job.wrap.max_width = width - 32.0;
		let plain = egui::TextFormat {
			font_id: FontId::proportional(15.0),
			color: colors.text,
			line_height: Some(21.0),
			..Default::default()
		};
		let own = state.user.as_ref().map_or("", |user| user.name.as_str());
		for (index, part) in message.split("[@username]").enumerate() {
			if index > 0 {
				job.append(
					&format!("@{own}"),
					0.0,
					egui::TextFormat {
						font_id: semibold(ui, 15.0),
						color: colors.text_strong,
						..plain.clone()
					},
				);
			}
			job.append(&crate::emoji::presentation(part), 0.0, plain.clone());
		}
		let text = ui.painter().layout_job(job);
		let above = if author.is_some() { 20.0 } else { 0.0 };
		let head = if author.is_some() { 24.0 } else { 0.0 };
		let (area, response) = ui.allocate_exact_size(
			vec2(width, above + 14.0 + head + text.size().y + 14.0),
			Sense::hover(),
		);
		response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text.text()));
		let card = area.with_min_y(area.top() + above);
		ui.painter().rect_filled(card, 10, colors.raised);
		if let Some(author) = author {
			let face = Rect::from_min_size(area.min + vec2(18.0, 0.0), vec2(44.0, 44.0));
			self.avatars
				.paint_user(ui, author, face.width(), face, state.demo);
			let name = layout(
				ui,
				&author.name,
				medium(ui, 14.0),
				colors.text_strong,
				(width - 120.0).max(40.0),
			);
			let at = pos2(face.right() + 8.0, card.top() + 8.0);
			let end = at.x + name.size().x;
			let middle = at.y + name.size().y * 0.5;
			ui.painter().galley(at, name, colors.text_strong);
			let owner = state
				.permissions
				.guilds
				.get(&guild)
				.and_then(|server| server.owner);
			if owner == Some(author.id) {
				icons::paint(
					ui.painter(),
					icons::Icon::Crown,
					Rect::from_center_size(pos2(end + 12.0, middle), vec2(14.0, 14.0)),
					colors.warning,
				);
			}
		}
		ui.painter()
			.galley(card.min + vec2(16.0, 14.0 + head), text, colors.text);
	}

	fn guide_aside(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		server: &model::Guild,
		guide: &Guide,
		open: &mut Option<Id>,
	) {
		let colors = design::palette(ui);
		let demo = state.demo;
		let profile = guide.profile.as_ref();
		let width = ui.available_width();
		let card = ui.painter().add(egui::Shape::Noop);
		let top = ui.cursor().top();
		let (art, _) = ui.allocate_exact_size(vec2(width, 116.0), Sense::hover());
		let key = server.banner_key().or_else(|| art_key(state, server.id));
		let brand = profile
			.and_then(|profile| profile.brand_color)
			.map_or(colors.accent, |rgb| {
				Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
			});
		paint_art(
			ui,
			&mut self.avatars,
			key,
			art,
			CornerRadius {
				nw: 12,
				ne: 12,
				sw: 0,
				se: 0,
			},
			(Color32::WHITE, design::mix(colors.raised, brand, 0.5)),
			demo,
		);
		let icon = Rect::from_min_size(
			pos2(art.left() + 16.0, art.bottom() - 32.0),
			vec2(60.0, 60.0),
		);
		ui.painter()
			.rect_filled(icon.expand(4.0), 18, colors.raised);
		self.avatars.paint_guild(ui, server, icon, demo, 15);
		ui.add_space(30.0);
		egui::Frame::new()
			.inner_margin(egui::Margin::symmetric(16, 0))
			.show(ui, |ui| {
				ui.spacing_mut().item_spacing.y = 5.0;
				let features = state
					.onboarding
					.gates
					.get(&server.id)
					.map(|gate| gate.features)
					.unwrap_or_default();
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing.x = 6.0;
					ui.add(
						egui::Label::new(
							design::semibold(ui, crate::emoji::presentation(&server.name), 16.0)
								.color(colors.text_strong),
						)
						.truncate(),
					);
					if features.verified || features.partnered {
						icons::inline(ui, icons::Icon::Verified, 16.0, colors.accent);
					}
				});
				let muted = |text: String| RichText::new(text).size(13.0).color(colors.muted);
				let counts = profile.map(|profile| {
					[
						(profile.online_count, "guild-tag-online", colors.positive),
						(profile.member_count, "guild-tag-members", colors.muted),
					]
				});
				if let Some(counts) = counts {
					ui.horizontal_wrapped(|ui| {
						ui.spacing_mut().item_spacing.x = 5.0;
						for (count, key, dot) in counts {
							let Some(count) = count else { continue };
							let (at, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
							ui.painter().circle_filled(at.center(), 4.0, dot);
							let count = usize::try_from(count).unwrap_or(usize::MAX);
							ui.label(muted(translate_count(key, count, &[])));
							ui.add_space(4.0);
						}
					});
				}
				let created = model::threads::snowflake_ms(server.id).div_euclid(1000);
				if let Ok(created) = time::OffsetDateTime::from_unix_timestamp(created) {
					let date = crate::local_time::short_date(created.date());
					ui.label(muted(translate_args(
						"server-guide-established",
						&[("date", &date)],
					)));
				}
				if let Some(profile) = profile {
					if !profile.description.is_empty() {
						ui.add_space(2.0);
						ui.add(egui::Label::new(muted(profile.description.clone())).wrap());
					}
					if !profile.traits.is_empty() {
						ui.add_space(4.0);
						ui.horizontal_wrapped(|ui| {
							ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
							for item in &profile.traits {
								let text = match item.emoji.as_deref().filter(|e| !e.is_empty()) {
									Some(emoji) => format!("{emoji} {}", item.label),
									None => item.label.clone(),
								};
								egui::Frame::new()
									.fill(colors.hover)
									.corner_radius(6)
									.inner_margin(egui::Margin::symmetric(8, 3))
									.show(ui, |ui| {
										ui.label(RichText::new(text).size(12.0).color(colors.text));
									});
							}
						});
					}
				}
			});
		ui.add_space(8.0);
		let whole = Rect::from_min_max(art.min, pos2(art.right(), ui.cursor().top().max(top)));
		ui.painter().set(
			card,
			egui::epaint::RectShape::new(
				whole,
				12,
				colors.raised,
				Stroke::new(1.0, colors.border),
				egui::StrokeKind::Outside,
			),
		);
		// Returning members get the resources as the page's main list.
		if guide.resources.is_empty() || !state.new_member(server.id) {
			return;
		}
		ui.add_space(8.0);
		egui::Frame::new()
			.fill(colors.raised)
			.corner_radius(12)
			.inner_margin(egui::Margin::symmetric(8, 12))
			.show(ui, |ui| {
				ui.set_width(ui.available_width());
				ui.spacing_mut().item_spacing.y = 2.0;
				ui.horizontal(|ui| {
					ui.add_space(8.0);
					ui.label(
						design::semibold(ui, translate("server-guide-resources"), 14.5)
							.color(colors.text_strong),
					);
				});
				ui.add_space(4.0);
				for resource in &guide.resources {
					if self.resource_line(ui, resource, demo) {
						*open = Some(resource.channel);
					}
				}
			});
	}
	fn resource_line(
		&mut self,
		ui: &mut egui::Ui,
		resource: &model::server_guide::Resource,
		demo: bool,
	) -> bool {
		let colors = design::palette(ui);
		let (rect, response) =
			ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
		response
			.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &resource.title));
		let hot = response.hovered() || response.has_focus();
		if hot {
			ui.painter().rect_filled(rect, 8, colors.hover);
		}
		let icon =
			Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), vec2(24.0, 24.0));
		guide_icon(
			ui,
			&mut self.avatars,
			hashed("resource-icon", resource.channel, resource.icon),
			resource.emoji.as_ref(),
			icons::Icon::FileText,
			icon,
			demo,
		);
		let color = if hot { colors.text_strong } else { colors.text };
		let text = layout(ui, &resource.title, medium(ui, 14.5), color, f32::INFINITY);
		ui.painter()
			.with_clip_rect(rect.shrink2(vec2(6.0, 0.0)))
			.galley(
				pos2(rect.left() + 40.0, rect.center().y - text.size().y * 0.5),
				text,
				color,
			);
		response
			.on_hover_cursor(egui::CursorIcon::PointingHand)
			.clicked()
	}

	fn roles_page(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		page: Page,
		commands: &mut Vec<Command>,
	) {
		let groups = groups(state, guild, &self.community.query);
		if state.server_pages(guild).roles {
			let count = groups.iter().map(|(_, list)| list.len()).sum::<usize>();
			if let Some(page) = tabs(ui, page, (page == Page::Browse).then_some(count)) {
				self.community.open = Some((guild, page));
			}
			ui.add_space(16.0);
		}
		if page == Page::Customize {
			self.questions(ui, state, guild, commands);
			return;
		}
		if state.member_questions_allowed(guild) && state.server_guide_cache_blocked(guild) {
			design::notice(ui, design::Level::Warning, "channels-roles-cache-full");
		}
		let mut change = None;
		let mut open = None;
		browse(
			ui,
			state,
			(guild, &groups),
			&mut self.community.query,
			&mut self.community.tip_closed,
			(&mut change, &mut open),
		);
		if let Some(change) = change
			&& let Some(command) = state.change_channel_list(guild, change)
		{
			commands.push(command);
		}
		if let Some(channel) = open
			&& let Some(command) = state.select(channel)
		{
			commands.push(command);
		}
	}

	fn questions(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		if !state.member_questions_allowed(guild) {
			design::empty_state(
				ui,
				icons::Icon::Sliders,
				"channels-roles-title",
				"channels-roles-none",
			);
			return;
		}
		let colors = design::palette(ui);
		let demo = state.demo;
		if state.server_guide_cache_blocked(guild) {
			design::notice(ui, design::Level::Warning, "channels-roles-cache-full");
			return;
		}
		let entry = state.server_guide(guild);
		let error = entry.and_then(|entry| entry.prompts_error);
		let mut retry = false;
		if let Some(error) = error {
			design::notice(ui, design::Level::Error, guide_notice(error));
			if entry.is_none_or(|entry| {
				entry.prompts.is_none()
					|| entry
						.prompts
						.as_ref()
						.and_then(Option::as_ref)
						.is_some_and(|p| !p.responses_known)
			}) {
				ui.add_space(8.0);
				retry =
					design::button(ui, "onboarding-show-try-again", design::ButtonKind::Outline)
						.clicked();
			}
			ui.add_space(8.0);
		}
		if entry.is_some_and(|e| e.has_suspended_draft())
			&& design::button(ui, "channels-roles-discard", design::ButtonKind::Outline).clicked()
		{
			state.discard_answers(guild);
			return;
		}
		if retry {
			state.retry_server_guide(guild);
			return;
		}
		let entry = state.server_guide(guild);
		let Some(prompts) = entry.and_then(|entry| entry.prompts.as_ref()) else {
			if error.is_none() {
				crate::skeleton::cards(
					ui,
					&translate("onboarding-body-loading"),
					crate::skeleton::Card {
						height: 170.0,
						avatar: 0.0,
						gap: 16.0,
						lines: 2,
					},
					3,
				);
			}
			return;
		};
		let Some(onboarding) = prompts.as_ref().filter(|p| !p.prompts.is_empty()) else {
			design::empty_state(
				ui,
				icons::Icon::Sliders,
				"channels-roles-title",
				"channels-roles-none",
			);
			return;
		};
		let chosen = entry.map_or(&[][..], |entry| &entry.chosen);
		let busy = entry.is_some_and(|e| e.saving);
		let editable = onboarding.responses_known && !busy;
		let mut picked = None;
		let roles = state.guild_roles(guild).unwrap_or_default();
		let mut section = |ui: &mut egui::Ui, fresh: bool, avatars: &mut Avatars| {
			let mut first = true;
			for prompt in onboarding.prompts.iter().filter(|p| p.fresh == fresh) {
				if std::mem::take(&mut first) {
					let title = if fresh {
						"channels-roles-new-options"
					} else {
						"channels-roles-questions"
					};
					ui.label(
						design::semibold(ui, translate(title), 16.0).color(colors.text_strong),
					);
					if !fresh {
						ui.label(
							RichText::new(translate("channels-roles-questions-hint"))
								.size(12.5)
								.color(colors.muted),
						);
					}
					ui.add_space(8.0);
				}
				if let Some(option) = question_card(ui, avatars, prompt, chosen, guild, roles, demo)
				{
					picked = Some((prompt.id, option));
				}
				ui.add_space(14.0);
			}
			!first
		};
		ui.add_enabled_ui(editable, |ui| {
			if section(ui, true, &mut self.avatars) {
				ui.separator();
				ui.add_space(12.0);
			}
			section(ui, false, &mut self.avatars);
		});
		ui.separator();
		ui.add_space(12.0);
		let (mut save, mut discard) = (false, false);
		ui.horizontal_wrapped(|ui| {
			ui.add_enabled_ui(state.can_save_answers(guild), |ui| {
				save = design::button(ui, "server-admin-dialog-save", design::ButtonKind::Primary)
					.clicked();
			});
			ui.add_enabled_ui(editable && entry.is_some_and(|e| e.unsaved()), |ui| {
				discard = design::button(ui, "channels-roles-discard", design::ButtonKind::Neutral)
					.clicked();
			});
			if busy {
				ui.label(translate("channel-browser-saving"));
			}
		});
		if discard {
			state.discard_answers(guild);
		}
		if save && let Some(command) = state.save_answers(guild) {
			commands.push(command);
		}
		if let Some((prompt, option)) = picked {
			state.choose_answer(guild, prompt, option);
			ui.ctx().request_repaint();
		}
	}
}

/// Shows which roles the selected answers in this question could grant.
fn preview_question_roles(
	ui: &mut egui::Ui,
	guild: Id,
	known: &[model::permissions::Role],
	prompt: &Prompt,
	chosen: &[Id],
) {
	let selected: std::collections::BTreeSet<_> = prompt
		.options
		.iter()
		.filter(|option| chosen.contains(&option.id))
		.flat_map(|option| option.roles.iter().copied())
		.filter(|id| *id != guild)
		.collect();
	if selected.is_empty() {
		return;
	}
	let names: Vec<_> = known
		.iter()
		.filter(|role| selected.contains(&role.id))
		.map(|role| role.name.trim())
		.filter(|name| !name.is_empty())
		.collect();
	let colors = design::palette(ui);
	ui.add_space(8.0);
	ui.label(
		RichText::new(translate("channels-roles-preview"))
			.color(colors.muted)
			.size(12.5),
	);
	if !names.is_empty() {
		ui.label(names.join(" · "));
	}
	if names.len() < selected.len() {
		ui.label(translate("channels-roles-unknown"));
	}
}

fn question_card(
	ui: &mut egui::Ui,
	avatars: &mut Avatars,
	prompt: &Prompt,
	chosen: &[Id],
	guild: Id,
	roles: &[model::permissions::Role],
	demo: bool,
) -> Option<Id> {
	let colors = design::palette(ui);
	let card = egui::Frame::new()
		.fill(design::mix(
			design::window_palette(ui).chat,
			colors.raised,
			0.55,
		))
		.stroke(Stroke::new(1.0, colors.border))
		.corner_radius(10)
		.inner_margin(egui::Margin::same(16))
		.show(ui, |ui| {
			ui.set_width(ui.available_width());
			ui.spacing_mut().item_spacing.y = 0.0;
			ui.horizontal_wrapped(|ui| {
				ui.label(
					design::semibold(ui, crate::emoji::presentation(&prompt.title), 15.5)
						.color(colors.text_strong),
				);
				if prompt.required {
					ui.label(RichText::new("*").color(colors.danger));
				}
			});
			ui.add_space(2.0);
			let picked = ui
				.push_id(prompt.id, |ui| {
					option_grid(ui, avatars, prompt, chosen, false, demo)
				})
				.inner;
			if !prompt.single_select {
				ui.add_space(4.0);
				ui.label(
					RichText::new(translate("channels-roles-choose-all"))
						.size(12.5)
						.color(colors.muted),
				);
			}
			preview_question_roles(ui, guild, roles, prompt, chosen);
			picked
		});
	if prompt.fresh {
		let text = ui.painter().layout_no_wrap(
			translate("channels-roles-new").to_uppercase(),
			semibold(ui, 11.0),
			colors.accent_text,
		);
		let corner = card.response.rect.right_top();
		let pill = Rect::from_min_size(
			pos2(corner.x - text.size().x - 28.0, corner.y - 9.0),
			vec2(text.size().x + 16.0, 18.0),
		);
		ui.painter().rect_filled(pill, 9, colors.accent);
		ui.painter()
			.galley(pill.center() - text.size() * 0.5, text, colors.accent_text);
	}
	card.inner
}

/// Customize and Browse Channels, underlined; returns the newly chosen one.
fn tabs(ui: &mut egui::Ui, page: Page, count: Option<usize>) -> Option<Page> {
	let colors = design::palette(ui);
	let mut chosen = None;
	let line = ui
		.horizontal_wrapped(|ui| {
			ui.spacing_mut().item_spacing.x = 32.0;
			for (tab, label) in [
				(Page::Customize, "channels-roles-customize"),
				(Page::Browse, "channel-browser-title"),
			] {
				let active = tab == page;
				let label = translate(label);
				let text = ui.painter().layout_no_wrap(
					label.clone(),
					medium(ui, 15.0),
					Color32::PLACEHOLDER,
				);
				let count = count.filter(|_| tab == Page::Browse).map(|count| {
					ui.painter().layout_no_wrap(
						count.to_string(),
						semibold(ui, 11.5),
						colors.text_strong,
					)
				});
				let pill = count.as_ref().map_or(0.0, |c| c.size().x + 12.0);
				let extra = if count.is_some() { pill + 8.0 } else { 0.0 };
				let (rect, response) =
					ui.allocate_exact_size(vec2(text.size().x + extra, 40.0), Sense::click());
				response.widget_info(|| {
					egui::WidgetInfo::selected(egui::Role::Tab, true, active, &label)
				});
				let color = if active {
					colors.accent
				} else if response.hovered() || response.has_focus() {
					colors.text_strong
				} else {
					colors.muted
				};
				let left = rect.left() + text.size().x + 8.0;
				ui.painter().galley(
					pos2(rect.left(), rect.center().y - text.size().y * 0.5),
					text,
					color,
				);
				if let Some(count) = count {
					let pill =
						Rect::from_min_size(pos2(left, rect.center().y - 9.0), vec2(pill, 18.0));
					ui.painter().rect_filled(pill, 9, colors.hover);
					ui.painter().galley(
						pill.center() - count.size() * 0.5,
						count,
						colors.text_strong,
					);
				}
				if active {
					ui.painter().hline(
						rect.x_range(),
						rect.bottom() - 1.0,
						Stroke::new(2.0, colors.accent),
					);
				}
				if response
					.on_hover_cursor(egui::CursorIcon::PointingHand)
					.clicked()
				{
					chosen = Some(tab);
				}
			}
		})
		.response
		.rect;
	ui.painter().hline(
		line.left()..=ui.max_rect().right(),
		line.bottom(),
		Stroke::new(1.0, colors.border),
	);
	chosen
}

type Group<'a> = (Option<&'a Channel>, Vec<&'a Channel>);

fn browse(
	ui: &mut egui::Ui,
	state: &State,
	(guild, groups): (Id, &[Group<'_>]),
	query: &mut String,
	tip_closed: &mut bool,
	(change, open): (&mut Option<Change>, &mut Option<Id>),
) {
	let colors = design::palette(ui);
	design::input(
		ui,
		egui::TextEdit::singleline(query).hint_text(translate("channel-browser-search")),
	);
	let enabled = state.can_change_channel_list(guild);
	let status = state.channel_list_status(guild).map_or_else(
		|| {
			(!enabled).then(|| {
				translate(if state.channel_list_pending() {
					"channel-browser-saving"
				} else {
					"channel-browser-unavailable"
				})
			})
		},
		|status| Some(crate::i18n::translate_if_key(status)),
	);
	if let Some(status) = status {
		ui.label(RichText::new(status).size(12.5).color(colors.muted));
	}
	ui.add_space(8.0);
	if !*tip_closed {
		*tip_closed = tip_card(ui);
		ui.add_space(12.0);
	}
	if groups.is_empty() {
		ui.label(RichText::new(translate("channels-roles-no-match")).color(colors.muted));
	}
	for (category, channels) in groups {
		if let Some(category) = category {
			ui.add_space(6.0);
			ui.horizontal(|ui| {
				let label = translate("channel-browser-follow-category");
				let text = ui
					.painter()
					.layout_no_wrap(label, medium(ui, 16.0), colors.text)
					.size()
					.x;
				let side = text + 72.0;
				let name = (ui.available_width() - side).max(80.0);
				ui.allocate_ui_with_layout(
					vec2(name, 40.0),
					egui::Layout::left_to_right(egui::Align::Center),
					|ui| {
						ui.set_width(name);
						ui.add(
							egui::Label::new(
								design::semibold(
									ui,
									crate::emoji::presentation(&category.name),
									18.0,
								)
								.color(colors.text_strong),
							)
							.truncate(),
						);
					},
				);
				let mut on = state.channel_followed(category);
				ui.add_enabled_ui(enabled, |ui| {
					ui.push_id(category.id, |ui| {
						if design::switch(ui, "channel-browser-follow-category", None, &mut on)
							.changed()
						{
							*change = Some(Change::List {
								channel: category.id,
								listed: on,
							});
						}
					});
				});
			});
		}
		let first = ui.cursor().top();
		let shape = ui.painter().add(egui::Shape::Noop);
		ui.scope(|ui| {
			ui.spacing_mut().item_spacing.y = 0.0;
			for (index, channel) in channels.iter().enumerate() {
				browse_row(ui, state, channel, (index > 0, enabled), (change, open));
			}
		});
		let list = Rect::from_min_max(
			pos2(ui.min_rect().left(), first),
			pos2(ui.max_rect().right(), ui.min_rect().bottom()),
		);
		ui.painter().set(
			shape,
			egui::epaint::RectShape::new(
				list,
				8,
				design::mix(design::window_palette(ui).chat, colors.raised, 0.55),
				Stroke::new(1.0, colors.border),
				egui::StrokeKind::Inside,
			),
		);
		ui.add_space(14.0);
	}
}

/// One bounded line, including pasted CR/LF and Unicode line separators.
fn topic_preview(topic: &str) -> String {
	let mut result = String::new();
	let mut separate = false;
	for c in topic.chars().take(1024) {
		if c.is_whitespace() {
			separate = !result.is_empty();
		} else {
			if separate {
				result.push(' ');
				separate = false;
			}
			result.push(c);
		}
	}
	result
}

fn browse_row(
	ui: &mut egui::Ui,
	state: &State,
	channel: &Channel,
	(rule, enabled): (bool, bool),
	(change, open): (&mut Option<Change>, &mut Option<Id>),
) {
	let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
	let on = state.channel_followed(channel);
	let mark = Rect::from_center_size(pos2(rect.right() - 26.0, rect.center().y), vec2(22.0, 22.0));
	let check = ui.interact(
		mark.expand(9.0),
		ui.scope_id().with(("listed", channel.id)),
		if enabled {
			Sense::click()
		} else {
			Sense::hover()
		},
	);
	check.widget_info(|| {
		egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, on, &channel.name)
	});
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &channel.name));
	if check.clicked() {
		*change = Some(Change::List {
			channel: channel.id,
			listed: !on,
		});
	} else if response.clicked() {
		*open = Some(channel.id);
	}
	if !ui.is_rect_visible(rect) {
		return;
	}
	let colors = design::palette(ui);
	let painter = ui.painter();
	if response.hovered() || response.has_focus() {
		painter.rect_filled(rect.shrink(1.0), 7, colors.hover.gamma_multiply(0.6));
	}
	if rule {
		painter.hline(rect.x_range(), rect.top(), Stroke::new(1.0, colors.border));
	}
	let ink = if on { colors.text } else { colors.muted };
	let active = channel
		.last_message
		.filter(|_| channel.kind != 4)
		.and_then(|id| {
			time::OffsetDateTime::from_unix_timestamp(
				model::threads::snowflake_ms(id).div_euclid(1000),
			)
			.ok()
		})
		.map(|at| {
			let ago = crate::local_time::ago(at);
			translate_args("channels-roles-active", &[("ago", &ago)])
		});
	let default = channel
		.guild
		.is_some_and(|g| state.onboarding_default_channel(g, channel.id));
	let details = [
		default.then(|| translate("channels-roles-default")),
		channel
			.topic
			.as_deref()
			.map(topic_preview)
			.filter(|s| !s.is_empty()),
		active,
	]
	.into_iter()
	.flatten()
	.collect::<Vec<_>>()
	.join(" · ");
	let y = rect.center().y - if details.is_empty() { 0.0 } else { 9.0 };
	icons::paint(
		painter,
		icons::channel(channel.kind),
		Rect::from_center_size(pos2(rect.left() + 24.0, y), vec2(18.0, 18.0)),
		colors.muted,
	);
	let name = layout(ui, &channel.name, medium(ui, 15.0), ink, f32::INFINITY);
	let clip = painter.with_clip_rect(
		rect.with_max_x(mark.left() - 12.0)
			.intersect(ui.clip_rect()),
	);
	clip.galley(pos2(rect.left() + 40.0, y - name.size().y * 0.5), name, ink);
	if !details.is_empty() {
		clip.text(
			pos2(rect.left() + 15.0, y + 20.0),
			Align2::LEFT_CENTER,
			details,
			FontId::proportional(12.0),
			colors.muted,
		);
	}
	let fill = match (on, enabled) {
		(true, true) => colors.accent,
		(true, false) => colors.accent.gamma_multiply(0.5),
		(false, _) => colors.base,
	};
	let edge = if check.has_focus() || (check.hovered() && enabled) {
		colors.accent
	} else {
		colors.border
	};
	painter.rect(
		mark,
		6,
		fill,
		Stroke::new(1.0, edge),
		egui::StrokeKind::Inside,
	);
	if on {
		icons::paint(
			painter,
			icons::Icon::Check,
			mark.shrink(4.0),
			colors.accent_text,
		);
	}
}

/// "Choose Your Channels" with its drawn channel list; returns whether it was closed.
fn tip_card(ui: &mut egui::Ui) -> bool {
	let colors = design::palette(ui);
	let width = ui.available_width();
	let (rect, _) = ui.allocate_exact_size(vec2(width, 118.0), Sense::hover());
	ui.painter().rect_filled(rect, 10, colors.sidebar);
	let art = Rect::from_min_size(rect.min + vec2(16.0, 16.0), vec2(150.0, 102.0));
	let with_art = width >= 520.0;
	if with_art {
		let painter = ui.painter();
		painter.rect_filled(
			art,
			CornerRadius {
				nw: 8,
				ne: 8,
				sw: 0,
				se: 0,
			},
			colors.hover,
		);
		for (line, (indent, length, on)) in [
			(0.0, 72.0, true),
			(0.0, 72.0, false),
			(16.0, 70.0, false),
			(0.0, 72.0, false),
		]
		.into_iter()
		.enumerate()
		{
			let ink = if on { colors.text_strong } else { colors.muted };
			let y = art.top() + 18.0 + line as f32 * 21.0;
			icons::paint(
				painter,
				icons::Icon::Hash,
				Rect::from_center_size(pos2(art.left() + 18.0 + indent, y), vec2(13.0, 13.0)),
				ink,
			);
			painter.line_segment(
				[
					pos2(art.left() + 32.0 + indent, y),
					pos2(art.left() + 32.0 + indent + length - indent * 0.5, y),
				],
				Stroke::new(4.0, ink),
			);
			let (icon, tint) = match line {
				0 => (icons::Icon::Check, colors.positive),
				2 => (icons::Icon::Close, colors.danger),
				_ => continue,
			};
			icons::paint(
				painter,
				icon,
				Rect::from_center_size(pos2(art.right() - 20.0, y), vec2(14.0, 14.0)),
				tint,
			);
		}
	}
	let left = if with_art {
		art.right() + 20.0
	} else {
		rect.left() + 16.0
	};
	let room = rect.right() - left - 48.0;
	let title = layout(
		ui,
		&translate("channels-roles-tip-title"),
		semibold(ui, 17.0),
		colors.text_strong,
		room,
	);
	let body = layout(
		ui,
		&translate("channels-roles-tip-body"),
		FontId::proportional(14.0),
		colors.text,
		room,
	);
	let mut at = pos2(
		left,
		rect.center().y - (title.size().y + 6.0 + body.size().y) * 0.5,
	);
	let step = title.size().y + 6.0;
	ui.painter().galley(at, title, colors.text_strong);
	at.y += step;
	ui.painter().galley(at, body, colors.text);
	let close = Rect::from_min_size(rect.right_top() + vec2(-40.0, 8.0), vec2(32.0, 32.0));
	// A child of its own, so the page continues below the card rather than the button.
	let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(close));
	let label = translate("onboarding-show-close");
	icons::button(ui, icons::Icon::Close, 32.0, &label).clicked()
}

struct Row<'a> {
	title: &'a str,
	detail: Option<&'a str>,
	image: Option<String>,
	emoji: Option<&'a ReactionEmoji>,
	glyph: icons::Icon,
	/// Whether a task is finished; `None` for rows that are not tasks.
	done: Option<bool>,
}
fn guide_icon(
	ui: &mut egui::Ui,
	avatars: &mut Avatars,
	image: Option<String>,
	emoji: Option<&ReactionEmoji>,
	glyph: icons::Icon,
	rect: Rect,
	demo: bool,
) {
	let colors = design::palette(ui);
	if image.is_some() {
		let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(rect));
		avatars.show_icon(ui, image, rect.width(), demo, "");
		return;
	}
	ui.painter()
		.circle_filled(rect.center(), rect.width() * 0.5, colors.base);
	let inner = Rect::from_center_size(rect.center(), rect.size() * 0.5);
	if !emoji.is_some_and(|emoji| paint_emoji(ui, avatars, emoji, inner, demo)) {
		icons::paint(ui.painter(), glyph, inner, colors.muted);
	}
}
/// A task or resource as a full-width card; returns whether it was clicked.
fn guide_row(ui: &mut egui::Ui, avatars: &mut Avatars, row: Row<'_>, demo: bool) -> bool {
	let colors = design::palette(ui);
	let width = ui.available_width();
	let room = width - 72.0 - if row.done.is_some() { 56.0 } else { 16.0 };
	let title = layout(ui, row.title, medium(ui, 15.0), colors.text_strong, room);
	let detail = row
		.detail
		.map(|text| layout(ui, text, FontId::proportional(12.5), colors.muted, room));
	let text = title.size().y + detail.as_ref().map_or(0.0, |d| d.size().y + 2.0);
	let (rect, response) =
		ui.allocate_exact_size(vec2(width, (text + 26.0).max(64.0)), Sense::click());
	response.widget_info(|| match row.done {
		Some(done) => egui::WidgetInfo::selected(egui::Role::Button, true, done, row.title),
		None => egui::WidgetInfo::labeled(egui::Role::Button, true, row.title),
	});
	let hot = response.hovered() || response.has_focus();
	let fill = if hot { colors.hover } else { colors.raised };
	ui.painter().rect_filled(rect, 10, fill);
	let icon = Rect::from_center_size(pos2(rect.left() + 40.0, rect.center().y), vec2(40.0, 40.0));
	guide_icon(ui, avatars, row.image, row.emoji, row.glyph, icon, demo);
	let mut at = pos2(rect.left() + 72.0, rect.center().y - text * 0.5);
	let step = title.size().y + 2.0;
	ui.painter().galley(at, title, colors.text_strong);
	if let Some(detail) = detail {
		at.y += step;
		ui.painter().galley(at, detail, colors.muted);
	}
	if let Some(done) = row.done {
		let center = pos2(rect.right() - 32.0, rect.center().y);
		if done {
			ui.painter().circle_filled(center, 11.0, colors.positive);
			icons::paint(
				ui.painter(),
				icons::Icon::Check,
				Rect::from_center_size(center, vec2(14.0, 14.0)),
				Color32::WHITE,
			);
		} else {
			ui.painter()
				.circle_stroke(center, 10.0, Stroke::new(1.5, colors.muted));
		}
	}
	response
		.on_hover_cursor(egui::CursorIcon::PointingHand)
		.clicked()
}

#[cfg(test)]
mod tests {
	use super::*;
	use client_core::{
		Envelope, Event,
		onboarding::Event as OnboardingEvent,
		server_guide::{Action, Outcome},
	};
	use model::onboarding::{Features, GuildGate, Onboarding, PromptOption};

	#[test]
	fn customization_controls_save_and_discard_without_granting_local_roles() {
		let mut state = test_support::chat_demo_state();
		let guild = state.guilds[0].id;
		let generation = state.generation;
		state.apply(Envelope {
			generation,
			event: Event::Onboarding(OnboardingEvent::Gates {
				snapshot: false,
				gates: vec![GuildGate {
					guild,
					features: Some(Features {
						community: true,
						onboarding: true,
						..Default::default()
					}),
					level: None,
					member: None,
					look: None,
				}],
			}),
		});
		let Some(Command::Onboarding { request, .. }) =
			state.poll_server_guide(Some(guild), Some(Page::Customize))
		else {
			panic!("load")
		};
		let role = Id(101);
		let current_role = Id(102);
		let other_role = Id(103);
		let mut snapshot = test_support::permission_snapshot(&state);
		let row = snapshot.guilds.iter_mut().find(|g| g.id == guild).unwrap();
		let mut existing = row.roles.as_ref().unwrap()[0].clone();
		existing.id = current_role;
		existing.name = "Confirmed fixture role".into();
		let mut possible = existing.clone();
		possible.id = role;
		possible.name = "Possible fixture role".into();
		let mut other = possible.clone();
		other.id = other_role;
		other.name = "Other question role".into();
		let mut blank = other.clone();
		blank.id = Id(999);
		blank.name = " ".into();
		row.roles
			.as_mut()
			.unwrap()
			.extend([existing, possible, other, blank]);
		row.member.as_mut().unwrap().roles = vec![current_role];
		for channel in &mut snapshot.channels {
			if channel.id == Id(21) {
				channel.overwrites = Some(vec![model::permissions::Overwrite {
					id: guild,
					kind: 0,
					allow: 0,
					deny: model::permissions::VIEW_CHANNEL,
				}]);
			}
		}
		state.apply(Envelope {
			generation,
			event: Event::Permissions(client_core::permissions::Event::Snapshot(snapshot)),
		});
		state.apply(Envelope {
			generation,
			event: Event::NotificationPreferences(client_core::notifications::Event::Settings {
				entries: vec![client_core::notifications::Setting {
					guild: Some(guild),
					flags: Some(client_core::channel_list::OPT_IN_CHANNELS_ON),
					overrides_known: true,
					..Default::default()
				}],
				replace: true,
			}),
		});
		state.apply(Envelope {
			generation,
			event: Event::Onboarding(OnboardingEvent::Guide {
				guild,
				request,
				result: Ok(Outcome::Prompts(Some(Box::new(Onboarding {
					prompts: vec![
						Prompt {
							id: Id(1),
							title: "Pick".into(),
							single_select: false,
							required: false,
							joining: false,
							fresh: false,
							options: vec![PromptOption {
								id: Id(2),
								title: "Synthetic option".into(),
								description: None,
								emoji: None,
								roles: vec![role, role, guild],
								channels: vec![],
								members: None,
							}],
						},
						Prompt {
							id: Id(3),
							title: "Another question".into(),
							single_select: true,
							required: false,
							joining: false,
							fresh: false,
							options: vec![PromptOption {
								id: Id(4),
								title: "Another option".into(),
								description: None,
								emoji: None,
								roles: vec![other_role, Id(999)],
								channels: vec![],
								members: None,
							}],
						},
					],
					responses: vec![],
					responses_known: true,
					default_channels: vec![Id(20), Id(21)],
				})))),
			}),
		});
		let before = state.onboarding_member_roles(guild).map(<[Id]>::to_vec);
		assert_eq!(before.as_deref(), Some(&[current_role][..]));
		assert!(state.onboarding_default_channel(guild, Id(20)));
		assert!(!state.onboarding_default_channel(guild, Id(21)));
		assert!(!state.channel_followed(state.channel(Id(20)).unwrap()));
		let ctx = egui::Context::default();
		ctx.enable_accesskit();
		design::apply(&ctx);
		let mut view = MessagingUi::default();
		let mut commands = vec![];
		let mut frame =
			|state: &mut State, commands: &mut Vec<Command>, events: Vec<egui::Event>| {
				let mut output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(880., 900.))),
						focused: true,
						events,
						..Default::default()
					},
					|ui| view.questions(ui, state, guild, commands),
				);
				let nodes = output
					.platform_output
					.accesskit_update
					.take()
					.unwrap()
					.nodes;
				output.drop_without_applying_deltas();
				nodes
			};
		let click = |nodes: &[(egui::accesskit::NodeId, egui::accesskit::Node)], label: &str| {
			let (id, _) = nodes
				.iter()
				.find(|(_, n)| n.label() == Some(label) && !n.is_disabled())
				.expect(label);
			vec![egui::Event::AccessKitActionRequest(
				egui::accesskit::ActionRequest {
					action: egui::accesskit::Action::Click,
					target_tree: egui::accesskit::TreeId::ROOT,
					target_node: *id,
					data: None,
				},
			)]
		};
		frame(&mut state, &mut commands, vec![]);
		let nodes = frame(&mut state, &mut commands, vec![]);
		frame(&mut state, &mut commands, click(&nodes, "Synthetic option"));
		assert!(commands.is_empty());
		assert_eq!(state.server_guide(guild).unwrap().chosen, [Id(2)]);
		let nodes = frame(&mut state, &mut commands, vec![]);
		let labels: Vec<_> = nodes
			.iter()
			.filter_map(|(_, n)| n.label().or_else(|| n.value()))
			.collect();
		assert!(!labels.contains(&"Confirmed fixture role"));
		assert!(!labels.contains(&"Other question role"));
		let position = |nodes: &[(egui::accesskit::NodeId, egui::accesskit::Node)], label| {
			nodes
				.iter()
				.find_map(|(_, node)| {
					(node.label().or_else(|| node.value()) == Some(label))
						.then(|| node.bounds().map(|bounds| bounds.y0))
						.flatten()
				})
				.expect(label)
		};
		assert!(position(&nodes, "Synthetic option") < position(&nodes, "Possible fixture role"));
		assert!(position(&nodes, "Possible fixture role") < position(&nodes, "Another question"));
		frame(&mut state, &mut commands, click(&nodes, "Another option"));
		let nodes = frame(&mut state, &mut commands, vec![]);
		assert!(position(&nodes, "Another option") < position(&nodes, "Other question role"));
		assert!(
			position(&nodes, "Other question role")
				< position(&nodes, &translate("channels-roles-unknown"))
		);
		frame(
			&mut state,
			&mut commands,
			click(&nodes, &translate("channels-roles-discard")),
		);
		assert!(state.server_guide(guild).unwrap().chosen.is_empty());
		assert!(commands.is_empty());
		let nodes = frame(&mut state, &mut commands, vec![]);
		frame(&mut state, &mut commands, click(&nodes, "Synthetic option"));
		let nodes = frame(&mut state, &mut commands, vec![]);
		frame(
			&mut state,
			&mut commands,
			click(&nodes, &translate("server-admin-dialog-save")),
		);
		let [
			Command::Onboarding {
				action: client_core::onboarding::Action::Guide(Action::Answer { chosen, .. }),
				..
			},
		] = commands.as_slice()
		else {
			panic!("expected exactly one saving command")
		};
		assert_eq!(chosen.as_slice(), [Id(2)]);
		assert_eq!(state.onboarding_member_roles(guild), before.as_deref());
		assert!(state.server_guide(guild).unwrap().saving);
	}
	#[test]
	fn both_community_tabs_are_reachable_in_a_narrow_body() {
		let mut state = test_support::chat_demo_state();
		let guild = state.guilds[0].id;
		state.onboarding.gates.insert(
			guild,
			client_core::onboarding::Gate {
				features: Features {
					community: true,
					onboarding: true,
					..Default::default()
				},
				..Default::default()
			},
		);
		let ctx = egui::Context::default();
		ctx.enable_accesskit();
		design::apply(&ctx);
		let mut view = MessagingUi::default();
		let mut output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(260.0, 700.0))),
				..Default::default()
			},
			|ui| view.show_server_page(ui, &mut state, (guild, Page::Browse), &mut Vec::new()),
		);
		let update = output.platform_output.accesskit_update.take().unwrap();
		output.drop_without_applying_deltas();
		for key in ["channels-roles-customize", "channel-browser-title"] {
			let label = translate(key);
			let bounds = update
				.nodes
				.iter()
				.find(|(_, node)| {
					node.role() == egui::accesskit::Role::Tab
						&& !node.is_disabled()
						&& node.label() == Some(label.as_str())
				})
				.and_then(|(_, node)| node.bounds())
				.expect(&label);
			assert!(
				bounds.x0 >= 0.0 && bounds.x1 <= 260.0,
				"{label} clipped: {bounds:?}"
			);
		}
	}

	#[test]
	fn browse_topic_preview_paints_one_line_inside_the_row() {
		let state = test_support::chat_demo_state();
		let mut channel = state.channel(Id(20)).unwrap().clone();
		channel.topic = Some("  Topic first\r\nTopic second\u{2028}Topic third\n  ".into());
		let ctx = egui::Context::default();
		design::apply(&ctx);
		let row = std::cell::Cell::new(Rect::NOTHING);
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(550., 250.))),
				..Default::default()
			},
			|ui| {
				let start = ui.cursor().top();
				browse_row(ui, &state, &channel, (false, false), (&mut None, &mut None));
				row.set(Rect::from_min_max(
					pos2(ui.min_rect().left(), start),
					pos2(ui.min_rect().right(), start + 56.0),
				));
			},
		);
		let detail = output
			.shapes
			.iter()
			.find_map(|shape| {
				if let egui::Shape::Text(text) = &shape.shape
					&& text.galley.job.text.contains("Topic first")
				{
					Some(text)
				} else {
					None
				}
			})
			.map(|detail| {
				(
					detail.galley.job.text.clone(),
					detail.galley.rows.len(),
					detail.visual_bounding_rect(),
				)
			});
		output.drop_without_applying_deltas();
		let (text, lines, bounds) = detail.expect("painted topic");
		assert!(text.starts_with("Topic first Topic second Topic third · "));
		assert_eq!(lines, 1);
		assert!(row.get().contains_rect(bounds));
	}
}
