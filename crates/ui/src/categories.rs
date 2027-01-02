use crate::channel_marks::{self, Emphasis};
use crate::design::LazyHover;
use crate::shortcuts::{Heading, Roster, Scope, ShortcutView};
use crate::{MessagingUi, design};
use client_core::State;
use egui::RichText;
use model::{Channel, Id, Shortcut};
use std::collections::{BTreeMap, BTreeSet};

/// Voice and stage channels keep a separate position list, drawn below other channels.
pub(super) fn voice_lane(kind: u8) -> bool {
	matches!(kind, 2 | 13)
}

fn sidebar_rank(channel: &Channel) -> (bool, i32, Id) {
	(voice_lane(channel.kind), channel.position, channel.id)
}

/// Where a channel row came from. A mirrored guild channel differs from its tree copy by slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Slot {
	Tree,
	Roster(Shortcut),
}

enum Row<'a> {
	Heading(Heading),
	Category(&'a Channel, usize),
	Channel(&'a Channel, Slot, bool),
	Participant(&'a client_core::voice::RosterEntry),
}

#[derive(Clone, Copy)]
enum CachedRow {
	Heading(Heading),
	Category(usize, usize),
	Channel(usize, Slot, bool),
	Participant(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CacheKey {
	generation: u64,
	revision: u64,
	category_activity: u64,
	gateway_connected: bool,
	guild: Option<Id>,
	selected: Option<Id>,
	show_hidden: bool,
	hide_muted: bool,
	relationships: u64,
	/// Threads leave the list once their archive window passes, without any event.
	minute: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ChannelDrag(Id);

#[derive(Clone, Copy)]
struct PinnedDmDrag {
	channel: Id,
	generation: u64,
}

#[derive(Clone, Copy)]
struct DropRow {
	id: Id,
	kind: u8,
	parent: Option<Id>,
	rect: egui::Rect,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ChannelMove {
	parent: Option<Id>,
	position: i32,
	lock_permissions: bool,
	shifts: Vec<(Id, i32)>,
}

/// Assign collision-free positions to movable rows in their new order.
/// Obfuscated stubs keep their positions and are never included in a move request.
/// Same-parent moves reuse the shared slot pool. Cross-parent moves keep every
/// destination slot (movable and hidden) and give the source a fresh slot after
/// the destination maximum, so a prepend/append never duplicates an occupied slot.
fn assign_movable_positions(
	ordered: &[&Channel],
	source: Id,
	same_parent: bool,
) -> (i32, Vec<(Id, i32)>) {
	let mut free: Vec<i32> = ordered
		.iter()
		.filter(|c| !c.obfuscated)
		.map(|c| c.position.max(0))
		.collect();
	free.sort_unstable();
	if same_parent {
		let mut shifts = Vec::new();
		let mut position = 0;
		let mut slots = free.iter().copied();
		for channel in ordered.iter().filter(|c| !c.obfuscated) {
			let Some(pos) = slots.next() else { break };
			if channel.id == source {
				position = pos;
			} else if channel.position != pos {
				shifts.push((channel.id, pos));
			}
		}
		(position, shifts)
	} else {
		let fresh = ordered
			.iter()
			.map(|c| c.position.max(0))
			.max()
			.map_or(0, |max| max + 1);
		let mut shifts = Vec::new();
		let mut slots = free.iter().copied();
		for channel in ordered.iter().filter(|c| !c.obfuscated) {
			if channel.id == source {
				continue;
			}
			let Some(pos) = slots.next() else { break };
			if channel.position != pos {
				shifts.push((channel.id, pos));
			}
		}
		(fresh, shifts)
	}
}

fn drop_move(
	state: &State,
	source: &Channel,
	target: DropRow,
	pointer_y: f32,
) -> Option<ChannelMove> {
	if source.id == target.id || matches!(source.kind, 10..=12) {
		return None;
	}
	if source.kind == 4 {
		if target.kind != 4 {
			return None;
		}
		let mut categories: Vec<_> = state
			.channels
			.iter()
			.filter(|c| c.guild == source.guild && c.kind == 4)
			.collect();
		categories.sort_unstable_by_key(|c| (c.position, c.id));
		let source_idx = categories.iter().position(|c| c.id == source.id)?;
		categories.remove(source_idx);
		let target_idx = categories.iter().position(|c| c.id == target.id)?;
		let after = pointer_y >= target.rect.center().y;
		let new_idx = if after { target_idx + 1 } else { target_idx };
		categories.insert(new_idx, source);
		let (position, shifts) = assign_movable_positions(&categories, source.id, true);
		return Some(ChannelMove {
			parent: None,
			position,
			lock_permissions: false,
			shifts,
		});
	}
	if target.kind == 4 {
		if pointer_y >= target.rect.top() + 8.0 {
			let mut siblings: Vec<_> = state
				.channels
				.iter()
				.filter(|c| {
					c.guild == source.guild
						&& c.parent_id == Some(target.id)
						&& voice_lane(c.kind) == voice_lane(source.kind)
						&& !matches!(c.kind, 4 | 10..=12)
				})
				.collect();
			siblings.sort_unstable_by_key(|c| sidebar_rank(c));
			if let Some(pos) = siblings.iter().position(|c| c.id == source.id) {
				siblings.remove(pos);
			}
			siblings.insert(0, source);
			let same = source.parent_id == Some(target.id);
			let (position, shifts) = assign_movable_positions(&siblings, source.id, same);
			return Some(ChannelMove {
				parent: Some(target.id),
				position,
				lock_permissions: source.parent_id != Some(target.id),
				shifts,
			});
		}
		if source.parent_id.is_some() {
			let mut siblings: Vec<_> = state
				.channels
				.iter()
				.filter(|c| {
					c.guild == source.guild
						&& c.parent_id.is_none()
						&& voice_lane(c.kind) == voice_lane(source.kind)
						&& !matches!(c.kind, 4 | 10..=12)
				})
				.collect();
			siblings.sort_unstable_by_key(|c| sidebar_rank(c));
			let new_idx = siblings.len() as i32;
			return Some(ChannelMove {
				parent: None,
				position: new_idx,
				lock_permissions: false,
				shifts: Vec::new(),
			});
		}
		return None;
	}
	if matches!(target.kind, 10..=12) {
		return None;
	}
	let mut siblings: Vec<_> = state
		.channels
		.iter()
		.filter(|c| {
			c.guild == source.guild
				&& c.parent_id == target.parent
				&& voice_lane(c.kind) == voice_lane(source.kind)
				&& !matches!(c.kind, 4 | 10..=12)
		})
		.collect();
	siblings.sort_unstable_by_key(|c| sidebar_rank(c));
	if let Some(pos) = siblings.iter().position(|c| c.id == source.id) {
		siblings.remove(pos);
	}
	let target_idx = siblings.iter().position(|c| c.id == target.id)?;
	let after = pointer_y >= target.rect.center().y;
	let new_idx = if after { target_idx + 1 } else { target_idx };
	siblings.insert(new_idx, source);
	let same = source.parent_id == target.parent;
	let (position, shifts) = assign_movable_positions(&siblings, source.id, same);
	Some(ChannelMove {
		parent: target.parent,
		position,
		lock_permissions: source.parent_id != target.parent && target.parent.is_some(),
		shifts,
	})
}

#[derive(Default)]
pub(super) struct Cache {
	key: Option<CacheKey>,
	rows: Vec<CachedRow>,
	/// Listed text conversations in sidebar order, for previous/next channel shortcuts.
	order: Vec<Id>,
}
impl Cache {
	pub(super) fn invalidate(&mut self) {
		self.key = None;
	}

	/// The listed conversation before or after `from` that passes `wanted`, wrapping around.
	/// From outside the list, the first or last one.
	pub(super) fn step(
		&self,
		from: Option<Id>,
		forward: bool,
		wanted: impl Fn(Id) -> bool,
	) -> Option<Id> {
		let len = self.order.len();
		let start = from.and_then(|id| self.order.iter().position(|current| *current == id));
		(1..=len)
			.map(|offset| match (start, forward) {
				(Some(start), true) => (start + offset) % len,
				(Some(start), false) => (start + len - offset) % len,
				(None, true) => offset - 1,
				(None, false) => len - offset,
			})
			.map(|index| self.order[index])
			.find(|id| Some(*id) != from && wanted(*id))
	}
}

#[cfg(any(test, feature = "demo"))]
fn rows<'a>(
	state: &'a State,
	scope: Scope,
	roster: &Roster<'a>,
	collapsed: &BTreeSet<Id>,
	show_hidden: bool,
) -> Vec<Row<'a>> {
	rows_at(
		state,
		scope,
		roster,
		collapsed,
		show_hidden,
		ThreadRules {
			now: now_ms(),
			hide_muted: false,
		},
	)
}

fn now_ms() -> i64 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map_or(0, |elapsed| elapsed.as_millis() as i64)
}

/// Inputs to Discord's thread listing that are not part of the session state.
#[derive(Clone, Copy)]
struct ThreadRules {
	/// Unix milliseconds, for archive windows and timed mutes.
	now: i64,
	hide_muted: bool,
}

fn rows_at<'a>(
	state: &'a State,
	scope: Scope,
	roster: &Roster<'a>,
	collapsed: &BTreeSet<Id>,
	show_hidden: bool,
	rules: ThreadRules,
) -> Vec<Row<'a>> {
	let guild = scope.guild();
	let channels = &state.channels;
	let mut categories: Vec<_> = channels
		.iter()
		.filter(|c| guild.is_some() && c.guild == guild && c.kind == 4)
		.collect();
	categories.sort_unstable_by_key(|c| (c.position, c.id));
	let category_ids: BTreeSet<_> = categories.iter().map(|c| c.id).collect();
	let mut groups: BTreeMap<Option<Id>, Vec<&Channel>> = BTreeMap::new();
	let admitted = |c: &Channel| {
		scope.admits(c, state)
			&& (show_hidden || state.can_view(c.id))
			&& !roster.lifted(c.id)
			&& (c.obfuscated || state.channel_listed(c))
	};
	// Threads appear only beneath their parents, following Discord's relevance rules.
	let mut threads = guild.map_or_else(BTreeMap::new, |guild| {
		state.sidebar_threads(guild, rules.now, rules.hide_muted)
	});
	for list in threads.values_mut() {
		list.retain(|c| {
			admitted(c)
				&& !c
					.parent_id
					.is_some_and(|id| state.channel(id).is_some_and(|p| p.obfuscated))
		});
	}
	for channel in channels
		.iter()
		.filter(|c| !matches!(c.kind, 10..=12) && admitted(c))
	{
		let parent = channel.parent_id.filter(|id| category_ids.contains(id));
		groups.entry(parent).or_default().push(channel);
	}
	for group in groups.values_mut() {
		if guild.is_some() {
			group.sort_unstable_by_key(|c| sidebar_rank(c));
		} else {
			group.sort_unstable_by_key(|c| std::cmp::Reverse((state.channel_activity(c), c.id)));
		}
	}
	let append = |channel: &'a Channel, slot: Slot, rows: &mut Vec<Row<'a>>| {
		rows.push(Row::Channel(channel, slot, false));
		rows.extend(
			threads
				.get(&channel.id)
				.into_iter()
				.flatten()
				.map(|c| Row::Channel(c, slot, true)),
		);
	};
	let count = |channels: &[&Channel]| {
		channels
			.iter()
			.map(|c| 1 + threads.get(&c.id).map_or(0, Vec::len))
			.sum::<usize>()
	};
	let mut rows = Vec::new();
	for section in roster.sections() {
		rows.push(Row::Heading(section.heading));
		for channel in &section.channels {
			append(channel, Slot::Roster(section.kind), &mut rows);
		}
	}
	let mut tree = Vec::new();
	for channel in groups.remove(&None).unwrap_or_default() {
		append(channel, Slot::Tree, &mut tree);
	}
	for category in categories {
		let children = groups.remove(&Some(category.id)).unwrap_or_default();
		if category.obfuscated && !show_hidden {
			// The hidden header is opt-in; its independently visible children stay listed.
			for channel in children {
				append(channel, Slot::Tree, &mut tree);
			}
			continue;
		}
		// Opt-in mode drops a category with nothing listed even while showing hidden ones.
		if children.is_empty()
			&& (!show_hidden || (!category.obfuscated && !state.channel_listed(category)))
		{
			continue;
		}
		tree.push(Row::Category(category, count(&children)));
		// Hidden categories have no working expand control, so their readable children remain shown.
		let collapsed = !category.obfuscated && collapsed.contains(&category.id);
		for channel in children {
			if !collapsed {
				append(channel, Slot::Tree, &mut tree);
			} else if matches!(channel.kind, 0 | 5 | 15 | 16)
				&& state.can_view(channel.id)
				&& !state.muted_for_guild_rail(channel)
				&& crate::notifications::row_activity(state, channel, true).0
			{
				tree.push(Row::Channel(channel, Slot::Tree, false));
			}
		}
	}
	// Home keeps its heading even with no unpinned DMs: it carries the New Message action.
	if let Some(heading) = scope.remainder_heading() {
		rows.push(Row::Heading(heading));
	}
	rows.extend(tree);
	rows
}

/// Collapsible category chrome. Real categories and shortcut headings share this painter.
fn hidden_row(ui: &mut egui::Ui, channel: &Channel, height: f32) {
	let label = format!(
		"{} · {} · {}",
		crate::i18n::translate("channel-hidden-name"),
		crate::i18n::translate_if_key(kind_label(channel.kind)),
		crate::i18n::translate("channel-hidden-access")
	);
	ui.push_id(channel.id, |ui| {
		ui.add_enabled_ui(false, |ui| {
			ui.horizontal(|ui| {
				ui.set_min_height(height);
				crate::icons::inline(
					ui,
					crate::icons::Icon::Lock,
					16.0,
					ui.visuals().weak_text_color(),
				);
				ui.label(crate::i18n::translate("channel-hidden-name"))
			})
			.inner
			.on_disabled_hover_text(&label)
			.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, false, label.as_str()));
		});
	});
}
fn category_header(
	ui: &mut egui::Ui,
	id: impl egui::AsIdSalt,
	name: &str,
	// `None` leaves the count out of the tooltip and accessible label.
	count: Option<usize>,
	collapsed: bool,
	(row_height, text_size): (f32, f32),
	draggable: bool,
) -> egui::Response {
	let colors = design::palette(ui);
	let (rect, response) = ui
		.push_id(id, |ui| {
			ui.allocate_exact_size(
				egui::vec2(ui.available_width(), row_height),
				if draggable {
					egui::Sense::click_and_drag()
				} else {
					egui::Sense::click()
				},
			)
		})
		.inner;
	let color = if response.hovered() || response.has_focus() {
		colors.text_strong
	} else {
		colors.muted
	};
	crate::icons::paint(
		ui.painter(),
		if collapsed {
			crate::icons::Icon::ChevronRight
		} else {
			crate::icons::Icon::ChevronDown
		},
		egui::Rect::from_center_size(
			egui::pos2(rect.left() + 7.0, rect.bottom() - 13.0),
			egui::Vec2::splat(12.0),
		),
		color,
	);
	let mut job = egui::text::LayoutJob::simple_singleline(
		crate::emoji::presentation(name).to_uppercase(),
		egui::FontId::new(text_size, crate::design::semibold_family(ui.ctx())),
		color,
	);
	job.wrap.max_width = (rect.width() - 24.0).max(10.0);
	job.wrap.max_rows = 1;
	job.wrap.break_anywhere = true;
	let label = ui.painter().layout_job(job);
	let label_rect = egui::Rect::from_min_size(
		egui::pos2(rect.left() + 16.0, rect.bottom() - 6.0 - label.size().y),
		egui::vec2(rect.width() - 24.0, label.size().y),
	);
	ui.painter()
		.with_clip_rect(label_rect)
		.galley(label_rect.min, label, color);
	let counted = |separator: &str| {
		count.map_or_else(String::new, |count| {
			format!(
				"{separator}{count} {}",
				crate::i18n::translate("categories-category-header-channels")
			)
		})
	};
	let response = response.on_hover_text_with(|| {
		format!(
			"{name} {}{} · {}",
			crate::i18n::translate("categories-category-header-category"),
			counted(" · "),
			crate::i18n::translate_if_key(if collapsed {
				"categories-category-header-expand"
			} else {
				"categories-category-header-collapse"
			})
		)
	});
	response.widget_info(|| {
		egui::WidgetInfo::labeled(
			egui::Role::Button,
			true,
			format!(
				"{name} {}, {}{}",
				crate::i18n::translate("categories-category-header-category"),
				crate::i18n::translate_if_key(if collapsed {
					"categories-category-header-collapsed"
				} else {
					"categories-category-header-expanded"
				}),
				counted(", ")
			),
		)
	});
	response
}

fn eyebrow_row(
	ui: &mut egui::Ui,
	label: &str,
	row_height: f32,
	// Home names its sections in plain words; a server's shelves match its categories.
	caption: bool,
	trailing: bool,
) -> (egui::Rect, bool) {
	let label = crate::i18n::translate_if_key(label);
	let colors = design::palette(ui);
	let mut clicked = false;
	let response = ui.allocate_ui_with_layout(
		egui::vec2(ui.available_width(), row_height),
		egui::Layout::left_to_right(egui::Align::Center),
		|ui| {
			// The row spans the list even though its contents are a short caption.
			ui.set_width(ui.available_width());
			ui.add_space(8.0);
			let text = if caption {
				design::medium(ui, &label, 14.0).color(colors.muted)
			} else {
				design::eyebrow(ui, label, colors.muted)
			};
			ui.add(egui::Label::new(text).selectable(false));
			if trailing {
				// Discord's New Message action sits at the right end of the DM list heading.
				ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
					ui.add_space(4.0);
					clicked = crate::icons::button(
						ui,
						crate::icons::Icon::Plus,
						24.0,
						&crate::i18n::translate("new-message-title"),
					)
					.clicked();
				});
			}
		},
	);
	(response.response.rect, clicked)
}

fn shelf_row(rows: &[CachedRow], index: usize) -> bool {
	match rows.get(index).copied() {
		Some(CachedRow::Heading(heading)) => heading.shelf(),
		Some(CachedRow::Channel(_, Slot::Roster(_), _)) => true,
		Some(CachedRow::Participant(_)) => rows[..index]
			.iter()
			.rev()
			.find_map(|row| match row {
				CachedRow::Participant(_) => None,
				CachedRow::Channel(_, slot, _) => Some(matches!(slot, Slot::Roster(_))),
				_ => Some(false),
			})
			.unwrap_or(false),
		_ => false,
	}
}

/// Thread rows start after the spine's elbow, aligned under their parent's name.
const THREAD_INDENT: f32 = 26.0;
/// Height of a server channel row; a server banner holds whole rows of it.
pub(super) const CHANNEL_ROW: f32 = 34.0;

/// The tree line from the parent's icon: a rounded elbow into this thread, continuing
/// down when another thread follows.
fn paint_thread_spine(ui: &egui::Ui, rect: egui::Rect, continues: bool, color: egui::Color32) {
	let stroke = egui::Stroke::new(1.5, color.gamma_multiply(0.8));
	// Parent icons are centred 18 points in; the spine also bridges the row gap above.
	let x = rect.left() + 18.0;
	let y = rect.center().y;
	let radius = 8.0;
	let top = rect.top() - ui.spacing().item_spacing.y;
	let painter = ui.painter();
	painter.line_segment([egui::pos2(x, top), egui::pos2(x, y - radius)], stroke);
	painter.add(egui::epaint::QuadraticBezierShape::from_points_stroke(
		[
			egui::pos2(x, y - radius),
			egui::pos2(x, y),
			egui::pos2(x + radius, y),
		],
		false,
		egui::Color32::TRANSPARENT,
		stroke,
	));
	painter.line_segment(
		[
			egui::pos2(x + radius, y),
			egui::pos2(rect.left() + THREAD_INDENT - 2.0, y),
		],
		stroke,
	);
	if continues {
		painter.line_segment(
			[egui::pos2(x, y - radius), egui::pos2(x, rect.bottom())],
			stroke,
		);
	}
}

fn paint_shelf_rule(ui: &egui::Ui, rect: egui::Rect, rows: &[CachedRow], index: usize) {
	if rows.get(index + 1).is_none() {
		return;
	}
	if !shelf_row(rows, index) || shelf_row(rows, index + 1) {
		return;
	}
	let colors = design::palette(ui);
	ui.painter().hline(
		rect.x_range().shrink(8.0),
		rect.bottom() + 7.5,
		egui::Stroke::new(1.0, colors.border),
	);
}

fn kind_label(kind: u8) -> &'static str {
	match kind {
		4 => "categories-category-header-category",
		0 => "categories-paint-shelf-rule-text-channel",
		1 => "categories-paint-shelf-rule-direct-message",
		2 => "categories-paint-shelf-rule-server-voice-channel",
		3 => "categories-paint-shelf-rule-group-direct-message",
		5 => "categories-paint-shelf-rule-announcement-channel",
		10..=12 => "categories-paint-shelf-rule-thread",
		13 => "categories-paint-shelf-rule-stage-channel",
		14 => "categories-paint-shelf-rule-directory-not-implemented",
		15 => "categories-paint-shelf-rule-forum-loaded-posts",
		16 => "categories-paint-shelf-rule-media-loaded-posts",
		_ => "categories-paint-shelf-rule-unknown-channel-type-not-implemented",
	}
}

impl MessagingUi {
	/// Hide Muted Channels belongs to a server, but its worker is addressed by channel.
	pub(super) fn set_muted_channels_hidden(&mut self, state: &State, guild: Id, hidden: bool) {
		let channel = state
			.channels
			.iter()
			.find(|channel| channel.guild == Some(guild) && state.can_view(channel.id));
		if let Some(channel) = channel {
			self.channel_move = Some((
				channel.id,
				client_core::channel_actions::Action::HideMuted(hidden),
			));
		}
		self.channel_cache.invalidate();
	}
	/// Draws the conversation or channel sidebar for the current server or Home, with its
	/// categories, request groups and voice participants, and returns a channel to open.
	pub(super) fn channel_list(&mut self, ui: &mut egui::Ui, state: &mut State) -> Option<Id> {
		let voice_users = crate::profiles::voice_users(state);
		let language = self.language;
		let hide_muted = self
			.guild
			.is_some_and(|guild| state.hides_muted_channels(guild) == Some(true));
		let scope = Scope::of(self.guild);
		let shortcuts_available = self.shortcuts_available(state);
		let now = now_ms();
		let key = CacheKey {
			generation: state.generation,
			revision: state.channel_list_revision(),
			category_activity: if self.guild.is_some()
				&& !self.channel_preferences.collapsed_categories.is_empty()
			{
				state.category_activity_revision()
			} else {
				0
			},
			gateway_connected: state.gateway_connected,
			guild: self.guild,
			selected: state.selected,
			show_hidden: self.show_hidden_channels,
			hide_muted,
			relationships: state.relationship_view(),
			minute: now / 60_000,
		};
		if self.channel_cache.key != Some(key) {
			let categories: BTreeSet<_> = state
				.channels
				.iter()
				.filter(|c| c.kind == 4)
				.map(|c| c.id)
				.collect();
			let before = self.channel_preferences.collapsed_categories.len();
			self.channel_preferences
				.collapsed_categories
				.retain(|id| categories.contains(id));
			self.channel_preferences_changed |=
				before != self.channel_preferences.collapsed_categories.len();
			let roster = Roster::build(
				state,
				&self.channel_preferences,
				scope,
				self.show_hidden_channels,
			);
			let collapsed: BTreeSet<_> = self
				.channel_preferences
				.collapsed_categories
				.iter()
				.copied()
				.collect();
			let mut channel_rows = rows_at(
				state,
				scope,
				&roster,
				&collapsed,
				self.show_hidden_channels,
				ThreadRules { now, hide_muted },
			);
			if hide_muted {
				// Thread rows already follow Discord's mute and mention rules; they leave only
				// with their parent.
				let focus = state
					.selected
					.and_then(|id| state.channel(id))
					.map(|selected| match selected.kind {
						10..=12 => selected.parent_id,
						_ => Some(selected.id),
					});
				let mut parent_kept = true;
				channel_rows.retain(|row| match row {
					Row::Channel(_, _, true) => parent_kept,
					Row::Channel(channel, ..) => {
						parent_kept = focus == Some(Some(channel.id))
							|| state.guild_channel_muted(channel.id) != Some(true);
						parent_kept
					}
					_ => true,
				});
				let mut index = 0;
				while index < channel_rows.len() {
					if matches!(channel_rows[index], Row::Heading(..))
						&& !matches!(channel_rows.get(index + 1), Some(Row::Channel(..)))
					{
						channel_rows.remove(index);
					} else {
						index += 1;
					}
				}
			}
			let mut participants = BTreeMap::<Id, Vec<_>>::new();
			for entry in &state.voice.roster {
				if Some(entry.guild) == self.guild {
					participants.entry(entry.channel).or_default().push(entry);
				}
			}
			let mut rows = Vec::with_capacity(channel_rows.len() + state.voice.roster.len());
			for row in channel_rows {
				let channel = match &row {
					Row::Channel(channel, _, _)
						if channel.is_guild_voice()
							&& (!channel.is_stage() || state.can_view(channel.id)) =>
					{
						Some((channel.id, channel.is_stage()))
					}
					_ => None,
				};
				rows.push(row);
				if let Some((id, stage)) = channel
					&& let Some(entries) = participants.remove(&id)
				{
					let own = state.user.as_ref().map(|user| user.id);
					rows.extend(
						entries
							.into_iter()
							.filter(|entry| {
								!stage
									|| entry.participant.stage_speaker()
									|| Some(entry.participant.user) == own
									|| entry.participant.request_to_speak
							})
							.map(Row::Participant),
					);
				}
			}
			// Rosters lift their channels out of the tree, so each id appears once.
			self.channel_cache.order.clear();
			self.channel_cache
				.order
				.extend(rows.iter().filter_map(|row| match row {
					Row::Channel(channel, ..) if !voice_lane(channel.kind) => Some(channel.id),
					_ => None,
				}));
			let participants: BTreeMap<_, _> = state
				.voice
				.roster
				.iter()
				.enumerate()
				.map(|(i, p)| ((p.channel, p.participant.user), i))
				.collect();
			self.channel_cache.rows = rows
				.into_iter()
				.map(|row| match row {
					Row::Heading(heading) => CachedRow::Heading(heading),
					Row::Category(c, n) => CachedRow::Category(
						state.channel_index(c.id).expect("current channel row"),
						n,
					),
					Row::Channel(c, slot, nested) => CachedRow::Channel(
						state.channel_index(c.id).expect("current channel row"),
						slot,
						nested,
					),
					Row::Participant(p) => {
						CachedRow::Participant(participants[&(p.channel, p.participant.user)])
					}
				})
				.collect();
			self.channel_cache.key = Some(key);
		}
		let colors = design::palette(ui);
		let mut selected = None;
		if self.guild.is_some() && self.channel_cache.rows.is_empty() {
			ui.label(RichText::new(language.text("no-conversations")).color(colors.muted));
		}
		let dm_list = self.guild.is_none();
		let row_height = if dm_list { 44.0 } else { CHANNEL_ROW };
		let text_scale = f32::from(self.text_sizes.channels) / 100.0;
		let name_size = 15.0 * text_scale;
		// An empty DM remainder still gets its "no conversations" line under the heading.
		let empty_dms = dm_list
			&& matches!(
				self.channel_cache.rows.last(),
				None | Some(CachedRow::Heading(Heading::DirectMessages))
			);
		// A server banner's rows and the server's own pages lead the list and scroll with it.
		let banner_rows = self.banner_rows;
		let lead = self
			.guild
			.map_or_else(Vec::new, |guild| crate::community::lead_rows(state, guild));
		let home = if dm_list {
			self.home_rows(state)
		} else {
			Vec::new()
		};
		let mut opened_page = None;
		let row_count = self.channel_cache.rows.len()
			+ usize::from(empty_dms)
			+ banner_rows
			+ lead.len()
			+ home.len();
		let previous_spacing = ui.spacing().item_spacing.y;
		ui.spacing_mut().item_spacing.y = 0.0;
		let mut drop_rows = Vec::new();
		// Rows a voice member can be dropped on, with the channel each belongs to.
		let mut voice_rows: Vec<(Id, egui::Rect)> = Vec::new();
		let mut pinned_rows = Vec::new();
		let output = self
			.scroll
			.attach(
				ui,
				("channel-list", self.guild),
				egui::ScrollArea::vertical().auto_shrink([false, false]),
			)
			.show_rows(ui, row_height, row_count, |ui, range| {
				let pinned_drag = egui::DragAndDrop::payload::<PinnedDmDrag>(ui.ctx());
				let channel_drag = egui::DragAndDrop::payload::<ChannelDrag>(ui.ctx());
				let voice_drag = egui::DragAndDrop::payload::<crate::voice::VoiceDrag>(ui.ctx());
				let dragging = if dm_list {
					pinned_drag
						.as_ref()
						.is_some_and(|drag| drag.generation == state.generation)
				} else {
					channel_drag.is_some() || voice_drag.is_some()
				};
				let viewport = ui.clip_rect();
				if dragging
					&& let Some(pointer) = ui.ctx().pointer_hover_pos()
					&& viewport.contains(pointer)
				{
					let edge = 28.0_f32.min(viewport.height() / 2.0);
					let delta = if pointer.y < viewport.top() + edge {
						8.0
					} else if pointer.y > viewport.bottom() - edge {
						-8.0
					} else {
						0.0
					};
					if delta != 0.0 {
						ui.scroll_with_delta_animation(
							egui::vec2(0.0, delta),
							egui::style::ScrollAnimation::none(),
						);
						ui.ctx()
							.request_repaint_after(std::time::Duration::from_millis(16));
					}
				}
				let mut watch = crate::drag::Watch::new(ui, &mut self.lifted_row);
				let opacity = ui.opacity();
				for index in range {
					watch.row_done(ui, &mut self.lifted_row);
					ui.set_opacity(opacity);
					let Some(index) = index.checked_sub(banner_rows) else {
						ui.allocate_exact_size(
							egui::vec2(ui.available_width(), row_height),
							egui::Sense::hover(),
						);
						continue;
					};
					if let Some(lead) = lead.get(index).copied() {
						opened_page = self.lead_row(ui, lead, row_height).or(opened_page);
						continue;
					}
					let index = index - lead.len();
					if let Some(page) = home.get(index).copied() {
						self.home_row(ui, state, page, index, row_height);
						if index + 1 == home.len() {
							let y = ui.min_rect().bottom() + 0.5;
							ui.painter().hline(
								ui.max_rect().x_range(),
								y,
								egui::Stroke::new(1.0, colors.border),
							);
						}
						continue;
					}
					let index = index - home.len();
					let Some(row) = self.channel_cache.rows.get(index).copied() else {
						ui.label(
							RichText::new(language.text("no-conversations")).color(colors.muted),
						);
						continue;
					};
					// The dragged row stays in its place, faded, while its copy follows the pointer.
					let held = match row {
						CachedRow::Category(channel, _) => {
							channel_drag.as_deref()
								== Some(&ChannelDrag(state.channels[channel].id))
						}
						CachedRow::Channel(channel, slot, nested) => {
							let id = state.channels[channel].id;
							(slot == Slot::Tree
								&& !nested
								&& channel_drag.as_deref() == Some(&ChannelDrag(id)))
								|| (slot == Slot::Roster(Shortcut::Pinned)
									&& pinned_drag.as_ref().is_some_and(|drag| drag.channel == id))
						}
						CachedRow::Participant(entry) => {
							let entry = &state.voice.roster[entry];
							voice_drag.as_ref().is_some_and(|drag| {
								drag.1 == entry.channel && drag.2 == entry.participant.user
							})
						}
						_ => false,
					};
					if held {
						ui.multiply_opacity(0.35);
					}
					match row {
						CachedRow::Heading(heading) => {
							let (rect, new_message) = eyebrow_row(
								ui,
								&crate::i18n::translate_if_key(heading.key()),
								row_height,
								dm_list,
								dm_list && heading == Heading::DirectMessages,
							);
							paint_shelf_rule(ui, rect, &self.channel_cache.rows, index);
							if new_message {
								self.new_message.open(state);
							}
						}
						CachedRow::Participant(entry) => {
							let entry = &state.voice.roster[entry];
							let response = ui.horizontal(|ui| {
								ui.add_space(28.0);
								self.voice_participant(ui, state, entry);
							});
							voice_rows.push((entry.channel, response.response.rect));
							paint_shelf_rule(
								ui,
								response.response.rect,
								&self.channel_cache.rows,
								index,
							);
						}
						CachedRow::Category(category, count) => {
							let category = &state.channels[category];
							if category.obfuscated {
								hidden_row(ui, category, row_height);
								continue;
							}
							let draggable = !state.channel_action_pending()
								&& state.can_manage_channel(category.id);
							let collapsed =
								self.channel_preferences.category_collapsed(category.id);
							let response = category_header(
								ui,
								category.id,
								&category.name,
								Some(count),
								collapsed,
								(row_height, 12.0 * text_scale),
								draggable,
							);
							if draggable && response.drag_started_by(egui::PointerButton::Primary) {
								response.dnd_set_drag_payload(ChannelDrag(category.id));
							}
							if draggable {
								drop_rows.push(DropRow {
									id: category.id,
									kind: category.kind,
									parent: category.parent_id,
									rect: response.rect,
								});
							}
							if response.clicked() {
								self.channel_cache.key = None;
								match self
									.channel_preferences
									.set_category_collapsed(category.id, !collapsed)
								{
									model::PreferenceEdit::Changed => {
										self.channel_preferences_changed = true;
									}
									model::PreferenceEdit::CapacityReached => {
										self.channel_menu.report_capacity(state.generation)
									}
									model::PreferenceEdit::Unchanged => {}
								}
							}
							self.channel_menu.context(
								&response,
								state,
								category,
								ShortcutView::new(&self.channel_preferences, shortcuts_available),
							);
						}
						CachedRow::Channel(channel, slot, nested) => {
							let channel = &state.channels[channel];
							if channel.obfuscated {
								hidden_row(ui, channel, row_height);
								continue;
							}
							let draggable_pin = shortcuts_available
								&& slot == Slot::Roster(Shortcut::Pinned)
								&& state.can_view(channel.id);
							let draggable = slot == Slot::Tree
								&& !nested
								&& !state.channel_action_pending()
								&& state.can_manage_channel(channel.id);
							let active = state.selected == Some(channel.id);
							if channel.is_guild_voice() {
								let (response, open_chat) = ui
									.push_id(slot, |ui| {
										self.voice_channel_button(
											ui, state, channel, active, draggable,
										)
									})
									.inner;
								if draggable
									&& response.drag_started_by(egui::PointerButton::Primary)
								{
									response.dnd_set_drag_payload(ChannelDrag(channel.id));
								}
								voice_rows.push((channel.id, response.rect));
								if slot == Slot::Tree && !nested {
									drop_rows.push(DropRow {
										id: channel.id,
										kind: channel.kind,
										parent: channel.parent_id,
										rect: response.rect,
									});
								}
								self.channel_menu.context(
									&response,
									state,
									channel,
									ShortcutView::new(
										&self.channel_preferences,
										shortcuts_available,
									),
								);
								self.preload.conversation(&response, || Some(channel.id));
								if open_chat {
									self.voice_chat_open = true;
									self.focus_switched_composer = true;
									selected = Some(channel.id);
								} else if response.clicked() {
									selected = Some(channel.id);
								}
								if !open_chat && response.double_clicked() {
									self.voice_join = Some(channel.id);
								}
								paint_shelf_rule(
									ui,
									response.rect,
									&self.channel_cache.rows,
									index,
								);
								continue;
							}
							let access = state.channel_access(channel.id);
							let visible = !access.hidden();
							// Forum containers open their post list; Discord lists them as browsable rows.
							let forum = channel.guild.is_some() && matches!(channel.kind, 15 | 16);
							let (unread, count) =
								crate::notifications::row_activity(state, channel, visible);
							let new_posts = if visible && forum {
								state.forum_new_count(channel.id)
							} else {
								0
							};
							let enabled = visible && (channel.supports_text() || forum);
							// Kinds Serein cannot render keep Discord's own destination.
							let external = (!channel.supports_text() && !forum)
								.then(|| crate::markdown::discord_url(channel, None))
								.flatten()
								.filter(|_| visible);
							let (rect, response) = ui
								.push_id((channel.id, slot), |ui| {
									ui.allocate_exact_size(
										egui::vec2(ui.available_width(), row_height),
										if enabled || channel.guild.is_some() {
											if draggable || draggable_pin {
												egui::Sense::click_and_drag()
											} else {
												egui::Sense::click()
											}
										} else {
											egui::Sense::hover()
										},
									)
								})
								.inner;
							let row = rect.shrink2(egui::vec2(0.0, 1.0));
							if draggable && response.drag_started_by(egui::PointerButton::Primary) {
								response.dnd_set_drag_payload(ChannelDrag(channel.id));
							}
							if draggable_pin {
								pinned_rows.push((channel.id, rect));
								if response.drag_started_by(egui::PointerButton::Primary) {
									response.dnd_set_drag_payload(PinnedDmDrag {
										channel: channel.id,
										generation: state.generation,
									});
								}
							}
							if slot == Slot::Tree && !nested {
								drop_rows.push(DropRow {
									id: channel.id,
									kind: channel.kind,
									parent: channel.parent_id,
									rect,
								});
							}
							// The avatar and action buttons are widgets on top; hovering them still highlights the row.
							let pointer_over = ui.rect_contains_pointer(rect);
							let hovered = enabled && (pointer_over || response.has_focus());
							// Threads hang off a spine below their parent's icon, as in Discord;
							// their highlight starts where the elbow ends.
							let highlight = if nested {
								let next_nested = matches!(
									self.channel_cache.rows.get(index + 1),
									Some(CachedRow::Channel(_, _, true))
								);
								paint_thread_spine(ui, rect, next_nested, colors.muted);
								row.with_min_x(row.left() + THREAD_INDENT)
							} else {
								row
							};
							if active {
								ui.painter().rect_filled(highlight, 8, colors.selected);
							} else if hovered {
								ui.painter().rect_filled(
									highlight,
									8,
									crate::design::row_highlight(ui, colors.hover, 1.0),
								);
							}
							if active
								&& dm_list
								&& channel.kind == 1
								&& let Some(user) = channel.recipients.first()
							{
								self.avatars.paint_nameplate(
									ui,
									user,
									row,
									8,
									hovered,
									access.muted(),
									state.demo,
								);
							}
							if unread && !active && !access.muted() {
								ui.painter().rect_filled(
									egui::Rect::from_center_size(
										egui::pos2(row.left() - 6.0, row.center().y),
										egui::vec2(4.0, 8.0),
									),
									2,
									colors.text_strong,
								);
							}
							let name_color = channel_marks::tint(
								&colors,
								access,
								if !enabled {
									Emphasis::Unavailable
								} else if active || hovered {
									Emphasis::Focused
								} else if unread {
									Emphasis::Unread
								} else {
									Emphasis::Idle
								},
							);
							let new_label = (new_posts > 0).then(|| {
								ui.painter().layout_no_wrap(
									format!(
										"{} {}",
										if new_posts > 99 {
											"99+".to_owned()
										} else {
											new_posts.to_string()
										},
										language.text("new")
									),
									egui::FontId::proportional(12.0),
									colors.muted,
								)
							});
							let badge_width = new_label
								.as_ref()
								.map_or(if count > 0 { 34.0 } else { 0.0 }, |label| {
									label.size().x + 12.0
								});
							let trailing = badge_width
								+ if external.is_some() { 30.0 } else { 0.0 }
								+ channel_marks::trailing(access);
							let content = egui::Rect::from_min_max(
								egui::pos2(highlight.left() + 8.0, row.top()),
								egui::pos2(row.right() - 8.0 - trailing, row.bottom()),
							);
							let mut inner = ui.new_child(
								egui::UiBuilder::new()
									.max_rect(content)
									.layout(egui::Layout::left_to_right(egui::Align::Center)),
							);
							inner.spacing_mut().item_spacing.x = if dm_list { 12.0 } else { 6.0 };
							let mut glyph = None;
							if channel.guild.is_none() {
								if channel.kind == 3 {
									let avatar = self
										.avatars
										.show_group(&mut inner, channel, 32.0, state.demo);
									if state.direct_typing(channel.id, std::time::Instant::now()) {
										crate::profiles::typing_badge(
											&mut inner,
											avatar.rect,
											None,
											colors.sidebar,
										);
									}
									self.group_menu.context(
										&avatar,
										state,
										channel,
										ShortcutView::new(
											&self.channel_preferences,
											shortcuts_available,
										),
									);
									if enabled {
										self.preload.conversation(&avatar, || Some(channel.id));
									}
									if enabled && avatar.clicked() {
										selected = Some(channel.id);
									}
								} else if let Some(user) = channel.recipients.first() {
									let avatar =
										self.avatars.show(&mut inner, user, 32.0, state.demo);
									let (status, _, _, clients) =
										crate::profiles::presence(state, user.id, None);
									let status =
										crate::profiles::shown_status(state, user.id, status);
									if channel.kind == 1
										&& state
											.direct_typing(channel.id, std::time::Instant::now())
									{
										crate::profiles::typing_badge(
											&mut inner,
											avatar.rect,
											status,
											colors.sidebar,
										);
									} else if channel.kind == 1
										&& let Some(status) = status
									{
										crate::profiles::presence_badge(
											&mut inner,
											avatar.rect,
											status,
											clients,
											colors.sidebar,
										);
									}
									if channel.kind == 1 {
										crate::user_menu::show_with_pin(
											&avatar,
											state,
											user,
											crate::user_menu::Place::Conversation(channel.id),
											&mut self.profile,
											&mut self.user_action,
											Some(ShortcutView::new(
												&self.channel_preferences,
												shortcuts_available,
											)),
										);
									}
									// The avatar is part of the row: clicking it opens the conversation,
									// the profile stays behind the context menu and the header avatar.
									if enabled {
										self.preload.conversation(&avatar, || Some(channel.id));
									}
									if enabled && avatar.clicked() {
										selected = Some(channel.id);
									}
								} else {
									design::avatar(&mut inner, &channel.name, 32.0);
								}
							} else if !nested {
								let icon = match channel.kind {
									5 => crate::icons::Icon::Megaphone,
									13 => crate::icons::Icon::Stage,
									15 | 16 => crate::icons::Icon::Forum,
									10..=12 => crate::icons::Icon::Thread,
									_ => crate::icons::Icon::Hash,
								};
								let (rect, _) = inner.allocate_exact_size(
									egui::Vec2::splat(20.0),
									egui::Sense::hover(),
								);
								glyph = Some(rect);
								channel_marks::paint_glyph(
									inner.painter(),
									access,
									icon,
									rect,
									name_color.gamma_multiply(
										if (active || hovered) && !access.dim() {
											1.0
										} else {
											0.85
										},
									),
								);
							}
							let mut label =
								crate::emoji::presentation(state.conversation_name(channel))
									.into_owned();
							if !enabled && visible {
								label.push_str(" · unavailable");
							}
							let subtitle = if dm_list && channel.kind == 1 {
								channel.recipients.first().and_then(|user| {
									let (_, custom, activities, _) =
										crate::profiles::presence(state, user.id, None);
									crate::profiles::subtitle(custom, activities)
								})
							} else {
								(dm_list && channel.kind == 3).then(|| {
									format!(
										"{} {}",
										channel.recipients.len() + 1,
										language.text("members-count")
									)
								})
							};
							let direct_user = (dm_list && channel.kind == 1)
								.then(|| channel.recipients.first())
								.flatten();
							let in_voice =
								direct_user.is_some_and(|user| voice_users.contains(&user.id));
							let mut tag_clicked = false;
							let mut show_name = |ui: &mut egui::Ui| {
								ui.allocate_ui_with_layout(
									egui::vec2(ui.available_width(), 18.0_f32.max(name_size + 2.0)),
									egui::Layout::left_to_right(egui::Align::Center),
									|ui| {
										ui.spacing_mut().item_spacing.x = 5.0;
										if let Some(user) = direct_user {
											let server_tag = user
												.primary_guild
												.as_deref()
												.filter(|_| !self.avatars.cosmetics.hide_clan_tags);
											let (status, clients) = if self.show_device_indicator {
												let (status, _, _, clients) =
													crate::profiles::presence(state, user.id, None);
												(status, clients)
											} else {
												(None, model::ClientPlatforms::default())
											};
											let trailing =
												crate::profiles::server_tag_width(ui, server_tag)
													+ if server_tag.is_some() { 5.0 } else { 0.0 }
													+ crate::profiles::platform_badges_width(
														status, clients, 5.0,
													);
											crate::name_styles::in_row(hovered, || {
												crate::account_badge::name(
													ui,
													user,
													&label,
													name_size,
													(name_color, None, colors.sidebar),
													egui::Sense::hover(),
													trailing,
												)
											});
											if let Some(tag) = server_tag {
												let tag_resp = crate::profiles::server_tag(
													ui,
													tag,
													&mut self.avatars,
													state.demo,
												);
												if self.profile.guild_tag_click(&tag_resp, tag) {
													tag_clicked = true;
												}
											}
											if self.show_device_indicator {
												crate::profiles::platform_badges(
													ui, status, clients,
												);
											}
										} else {
											ui.add(
												egui::Label::new(
													design::medium(ui, &label, name_size)
														.color(name_color),
												)
												.truncate()
												.selectable(false),
											);
										}
									},
								);
							};
							if subtitle.is_some() || in_voice {
								inner.allocate_ui_with_layout(
									egui::vec2(inner.available_width(), 32.0),
									egui::Layout::top_down(egui::Align::Min),
									|ui| {
										ui.spacing_mut().item_spacing.y = 0.0;
										ui.spacing_mut().interact_size.y = 14.0;
										show_name(ui);
										ui.horizontal(|ui| {
											ui.spacing_mut().item_spacing.x = 4.0;
											crate::profiles::voice_badge(
												ui,
												in_voice,
												subtitle.is_some(),
											);
											if let Some(subtitle) = subtitle {
												ui.add(
													egui::Label::new(
														RichText::new(subtitle)
															.size(12.0)
															.color(colors.muted),
													)
													.truncate()
													.selectable(false),
												);
											}
										});
									},
								);
							} else {
								show_name(&mut inner);
							}
							let lane = channel_marks::trailing(access);
							if let Some(url) = &external {
								let mut open = ui.new_child(
									egui::UiBuilder::new()
										.max_rect(egui::Rect::from_center_size(
											row.right_center() - egui::vec2(18.0 + lane, 0.0),
											egui::Vec2::splat(28.0),
										))
										.layout(egui::Layout::left_to_right(egui::Align::Center)),
								);
								if crate::icons::button(
									&mut open,
									crate::icons::Icon::External,
									28.0,
									&language.text("open-in-discord"),
								)
								.clicked()
								{
									self.timeline.browser_opening = Some(url.clone());
								}
							}
							if let Some(label) = new_label {
								let pos = row.right_center()
									- egui::vec2(8.0 + lane + label.size().x, label.size().y * 0.5);
								ui.painter().galley(pos, label, colors.muted);
							}
							if count > 0 {
								crate::notifications::badge(
									ui,
									row.right_center()
										- egui::vec2(
											20.0 + lane
												+ if external.is_some() { 30.0 } else { 0.0 },
											0.0,
										),
									count,
									if active {
										colors.selected
									} else if hovered {
										colors.hover
									} else {
										colors.sidebar
									},
								);
							}
							if let Some(glyph) = glyph {
								channel_marks::paint(
									ui.painter(),
									access,
									row,
									glyph,
									name_color,
									true,
								);
							}
							let response = response.on_hover_text_with(|| {
								format!(
									"{} · {}{}{}",
									channel.name,
									crate::i18n::translate_if_key(kind_label(channel.kind)),
									channel_marks::label(access),
									if unread && !forum && state.channel_unread(channel).is_none() {
										" · Session activity; read sync unavailable"
									} else if count > 0 {
										" · Notification count may be a lower bound"
									} else if !visible {
										" · Unavailable with current permission information"
									} else {
										""
									}
								)
							});
							response.widget_info(|| {
								egui::WidgetInfo::labeled(
									egui::Role::Button,
									enabled,
									format!(
										"{}{}{}; {} {}",
										channel.name,
										channel_marks::label(access),
										if unread {
											crate::i18n::translate("categories-channel-list-unread")
										} else {
											String::new()
										},
										count,
										crate::i18n::translate(
											"categories-channel-list-notifications"
										)
									),
								)
							});
							if channel.kind == 1
								&& let Some(user) = channel.recipients.first()
							{
								crate::user_menu::show_with_pin(
									&response,
									state,
									user,
									crate::user_menu::Place::Conversation(channel.id),
									&mut self.profile,
									&mut self.user_action,
									Some(ShortcutView::new(
										&self.channel_preferences,
										shortcuts_available,
									)),
								);
							}
							let view =
								ShortcutView::new(&self.channel_preferences, shortcuts_available);
							if channel.kind == 3 && channel.guild.is_none() {
								self.group_menu.context(&response, state, channel, view);
							}
							if channel.guild.is_some() {
								self.channel_menu.context(&response, state, channel, view);
							}
							if enabled {
								self.preload.conversation(&response, || Some(channel.id));
							}
							if enabled && response.clicked() && !tag_clicked {
								selected = Some(channel.id);
							}
							if !enabled
								&& response.clicked()
								&& let Some(url) = external
							{
								self.timeline.browser_opening = Some(url);
							}
							paint_shelf_rule(ui, rect, &self.channel_cache.rows, index);
						}
					}
				}
				watch.row_done(ui, &mut self.lifted_row);
				ui.set_opacity(opacity);
			});
		let over = crate::drag::show(ui, self.lifted_row.as_ref(), output.inner_rect);
		self.channel_list_view = Some((output.inner_rect, output.state.unclamped_offset().y));
		if let Some(drag) = egui::DragAndDrop::payload::<PinnedDmDrag>(ui.ctx())
			&& drag.generation == state.generation
			&& let Some(pointer) = ui.ctx().pointer_hover_pos()
			&& output.inner_rect.contains(pointer)
			&& let Some(&(target, rect)) =
				pinned_rows.iter().find(|(_, rect)| rect.contains(pointer))
			&& drag.channel != target
		{
			let after = pointer.y >= rect.center().y;
			let y = if after { rect.bottom() } else { rect.top() };
			over.hline(rect.x_range(), y, (3.0, colors.positive));
			if ui.input(|input| input.pointer.button_released(egui::PointerButton::Primary)) {
				egui::DragAndDrop::take_payload::<PinnedDmDrag>(ui.ctx());
				self.reorder_pinned(state, drag.channel, target, after);
			}
		}
		if let Some(source) = egui::DragAndDrop::payload::<ChannelDrag>(ui.ctx())
			&& let Some(pointer) = ui.ctx().pointer_hover_pos()
			&& output.inner_rect.contains(pointer)
			&& let Some(channel) = state.channel(source.0)
			&& let Some(target) = drop_rows
				.iter()
				.copied()
				.find(|row| pointer.y >= row.rect.top() && pointer.y <= row.rect.bottom())
			&& let Some(change) = drop_move(state, channel, target, pointer.y)
		{
			if target.kind == 4 && change.parent == Some(target.id) {
				over.rect_stroke(
					target.rect.shrink(1.0),
					6,
					(2.0, colors.positive),
					egui::StrokeKind::Inside,
				);
			} else {
				let y = if pointer.y < target.rect.center().y {
					target.rect.top()
				} else {
					target.rect.bottom()
				};
				over.hline(target.rect.x_range(), y, (3.0, colors.positive));
			}
			if ui.input(|input| input.pointer.any_released()) {
				egui::DragAndDrop::take_payload::<ChannelDrag>(ui.ctx());
				self.channel_cache.key = None;
				self.channel_move = Some((
					source.0,
					client_core::channel_actions::Action::Move {
						parent: change.parent,
						position: change.position,
						lock_permissions: change.lock_permissions,
						shifts: change.shifts,
					},
				));
			}
		}
		if let Some(target) = self.voice_drop(ui, state, &voice_rows, output.inner_rect, &over) {
			selected = Some(target);
		}
		if let Some(guild) = self.guild {
			let content_bottom =
				output.inner_rect.top() - output.state.unclamped_offset().y + output.content_size.y;
			if content_bottom < output.inner_rect.bottom() {
				let empty = egui::Rect::from_min_max(
					egui::pos2(
						output.inner_rect.left(),
						content_bottom.max(output.inner_rect.top()),
					),
					output.inner_rect.max,
				);
				let response = ui.interact(
					empty,
					ui.scope_id().with(("server-channel-area", guild)),
					crate::design::menu_anchor_sense(),
				);
				let mut next = hide_muted;
				self.channel_menu
					.sidebar_context(&response, state, guild, &mut next);
				if next != hide_muted {
					self.set_muted_channels_hidden(state, guild, next);
				}
			}
		}
		ui.spacing_mut().item_spacing.y = previous_spacing;
		if opened_page.is_some() {
			self.community.requested = opened_page;
		}
		selected
	}
}

/// Offline regression check for attachment permission and opened-thread ordering.
#[cfg(feature = "demo")]
pub fn debug_thread_navigation_check(state: &mut State) {
	let parent = Id(26);
	state.auth = client_core::auth::AuthState::Authenticated;
	state.gateway_connected = true;
	state.select(parent);
	let visible = |state: &State| {
		rows(
			state,
			Scope::Guild(Id(10)),
			&Roster::default(),
			&BTreeSet::new(),
			false,
		)
		.into_iter()
		.filter_map(|row| match row {
			Row::Channel(c, _, true) if c.parent_id == Some(parent) => Some(c.id),
			_ => None,
		})
		.collect::<Vec<_>>()
	};
	assert!(visible(state).is_empty(), "Loaded threads are not visits");
	let template = state.channel(Id(27)).unwrap().clone();
	for id in 1000..1005 {
		let client_core::Command::CreatePost {
			request,
			attachments,
			..
		} = state
			.create_post_with_attachments(parent, "Image post", "", &["synthetic.png"], &[])
			.unwrap()
		else {
			panic!("Expected post command")
		};
		assert_eq!(attachments, ["synthetic.png"]);
		assert!(
			!state.can_create_post(parent),
			"Duplicate submissions stay blocked"
		);
		assert!(
			state.can_attach_post(parent),
			"Pending post must allow its upload"
		);
		state.gateway_connected = false;
		assert!(!state.can_attach_post(parent));
		state.gateway_connected = true;
		let mut post = template.clone();
		post.id = Id(id);
		state.apply_post(parent, request, Ok(post));
		let created = state.posting.created.take().unwrap();
		assert!(
			state
				.forum_posts(parent)
				.iter()
				.any(|post| post.id == created)
		);
		state.select(created);
		assert_eq!(
			visible(state),
			[created],
			"The open post lists even unjoined"
		);
		state.select(parent);
	}
	assert!(visible(state).is_empty(), "Opening a post does not join it");
	let now = now_ms();
	let changes = (1000..1005)
		.map(|id| model::threads::Change {
			id: Id(id),
			member: model::Patch::Value(model::threads::Member {
				joined: now - 5_000 + id as i64,
				muted: false,
				mute_end: None,
			}),
			meta: Some(model::threads::Meta {
				auto_archive_minutes: 60,
				activity: now,
			}),
			pinned: Some(false),
		})
		.collect();
	state.apply(client_core::Envelope {
		generation: state.generation,
		event: client_core::Event::ThreadInfo {
			guild: Id(10),
			changes,
		},
	});
	let joined = [Id(1004), Id(1003), Id(1002), Id(1001), Id(1000)];
	assert_eq!(visible(state), joined);
	state.select(Id(1002));
	assert_eq!(
		visible(state),
		joined,
		"Selecting a joined post keeps its row"
	);
	state.select(Id(1000));
	assert_eq!(visible(state), joined);
	println!(
		"Thread debug check passed: image post dispatch permission, created posts, open and joined threads, newest join first."
	);
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_direct_message_heading_offers_new_message_at_the_far_right() {
		const WIDTH: f32 = 320.0;
		let ctx = egui::Context::default();
		design::apply(&ctx);
		let click = |pos: egui::Pos2| {
			let mut clicked = false;
			for (moved, pressed) in [(true, false), (false, true), (false, false)] {
				let mut events = vec![];
				if moved {
					events.push(egui::Event::PointerMoved(pos));
				} else {
					events.push(egui::Event::PointerButton {
						pos,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					});
				}
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(WIDTH, 44.0),
						)),
						events,
						..Default::default()
					},
					|ui| {
						let (rect, hit) = eyebrow_row(ui, "Direct Messages", 44.0, true, true);
						clicked = hit;
						assert!(
							(rect.width() - WIDTH).abs() < 1.0,
							"the heading row spans the list, not its caption: {}",
							rect.width()
						);
					},
				);
				output.drop_without_applying_deltas();
			}
			clicked
		};
		// The button is drawn at the right end of the row, not on top of the caption.
		assert!(
			click(egui::pos2(WIDTH - 12.0, 22.0)),
			"the plus is at the far right"
		);
		assert!(
			!click(egui::pos2(120.0, 22.0)),
			"the caption itself is not a button"
		);
	}

	#[test]
	fn channel_rows_reuse_guild_messages_and_invalidate_on_navigation_changes() {
		let mut state = test_support::demo_state();
		let selected = state.selected.unwrap();
		let mut view = MessagingUi {
			guild: state.channel(selected).unwrap().guild,
			..Default::default()
		};
		let ctx = egui::Context::default();
		let frame = |view: &mut MessagingUi, state: &mut State| {
			ctx.run_ui(egui::RawInput::default(), |ui| {
				view.channel_list(ui, state);
			})
			.drop_without_applying_deltas();
		};
		frame(&mut view, &mut state);
		let mut key = view.channel_cache.key;
		let mut rows = view.channel_cache.rows.as_ptr();
		assert!(!view.channel_cache.rows.is_empty());
		for id in 1_000_000..1_000_010 {
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: client_core::Event::Message(test_support::message(id, selected)),
			});
			frame(&mut view, &mut state);
			let minute = key.map_or(0, |key| key.minute);
			assert!(view.channel_cache.key.map(|now| CacheKey { minute, ..now }) == key);
			// The key holds the wall-clock minute: a new one rebuilds the rows by design.
			if view.channel_cache.key != key {
				key = view.channel_cache.key;
				rows = view.channel_cache.rows.as_ptr();
				continue;
			}
			assert_eq!(view.channel_cache.rows.as_ptr(), rows);
		}
		// Account navigation may be changed directly by local helpers or fixtures.
		state.channels.reverse();
		state.invalidate_navigation();
		frame(&mut view, &mut state);
		assert!(view.channel_cache.key != key);
		for row in &view.channel_cache.rows {
			if let CachedRow::Channel(index, ..) = row {
				assert_eq!(state.channels[*index].guild, view.guild);
			}
		}
		let key = view.channel_cache.key;
		state.gateway_connected = !state.gateway_connected;
		frame(&mut view, &mut state);
		assert!(view.channel_cache.key != key);
		let key = view.channel_cache.key;
		state.revision += 1;
		frame(&mut view, &mut state);
		assert!(view.channel_cache.key != key);
		let direct = state
			.channels
			.iter()
			.find(|c| c.guild.is_none())
			.unwrap()
			.id;
		view.guild = None;
		frame(&mut view, &mut state);
		let key = view.channel_cache.key;
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::Message(test_support::message(2_000_000, direct)),
		});
		frame(&mut view, &mut state);
		assert!(
			view.channel_cache.key != key,
			"DM activity changes row order"
		);
	}

	#[test]
	fn collapsed_category_reveals_only_the_unread_channel_until_acknowledged() {
		use client_core::{Envelope, Event, read_state};
		let mut state = test_support::demo_state();
		state.guilds[0].id = Id(100);
		state.channels = vec![
			channel(4, 4, 0, None),
			channel(7, 0, 0, Some(Id(4))),
			channel(9, 0, 1, Some(Id(4))),
		];
		state.invalidate_navigation();
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		let apply = |state: &mut State, event| {
			state.apply(Envelope {
				generation: state.generation,
				event,
			})
		};
		apply(
			&mut state,
			Event::ReadState(read_state::Event::Snapshot {
				entries: Some(vec![(Id(7), Some(Id(1000)), 0), (Id(9), Some(Id(1000)), 0)]),
				version: Some(2),
				partial: false,
			}),
		);
		let mut view = MessagingUi {
			guild: Some(Id(100)),
			channel_preferences: model::ChannelPreferences {
				collapsed_categories: vec![Id(4)],
				..Default::default()
			},
			..Default::default()
		};
		let ctx = egui::Context::default();
		let frame = |view: &mut MessagingUi, state: &mut State| {
			ctx.run_ui(egui::RawInput::default(), |ui| {
				view.channel_list(ui, state);
			})
			.drop_without_applying_deltas();
		};
		frame(&mut view, &mut state);
		assert!(view.channel_cache.order.is_empty());
		apply(
			&mut state,
			Event::Message(test_support::message(1001, Id(7))),
		);
		frame(&mut view, &mut state);
		assert_eq!(view.channel_cache.order, [Id(7)]);
		let key = view.channel_cache.key;
		apply(
			&mut state,
			Event::Message(test_support::message(1003, Id(7))),
		);
		frame(&mut view, &mut state);
		// The minute is wall-clock time; only the session inputs must stay put.
		let minute = key.map_or(0, |key| key.minute);
		assert!(
			view.channel_cache.key.map(|now| CacheKey { minute, ..now }) == key,
			"already-unread traffic keeps the row cache"
		);
		apply(
			&mut state,
			Event::ReadState(read_state::Event::Ack {
				channel: Id(7),
				message: Some(Id(1003)),
				manual: false,
				mention_count: Some(0),
				version: Some(3),
			}),
		);
		frame(&mut view, &mut state);
		assert!(view.channel_cache.order.is_empty());
		assert!(view.channel_preferences.category_collapsed(Id(4)));
	}

	#[test]
	fn shortcuts_survive_collapsed_categories_without_duplicates_or_orphan_threads() {
		let mut state = test_support::demo_state();
		state.guilds[0].id = Id(100);
		state.channels = vec![
			channel(4, 4, 0, None),
			channel(7, 0, 0, Some(Id(4))),
			channel(8, 11, 0, Some(Id(7))),
			channel(9, 0, 1, Some(Id(4))),
		];
		state.invalidate_navigation();
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		state.select(Id(8));
		let preferences = model::ChannelPreferences {
			pinned: vec![Id(7)],
			favorites: vec![Id(7), Id(9)],
			..Default::default()
		};
		let scope = Scope::Guild(Id(100));
		let ids = |rows: &[Row<'_>]| {
			rows.iter()
				.filter_map(|row| match row {
					Row::Channel(channel, ..) => Some(channel.id),
					_ => None,
				})
				.collect::<Vec<_>>()
		};
		for collapsed in [BTreeSet::new(), BTreeSet::from([Id(4)])] {
			let roster = Roster::build(&state, &preferences, scope, false);
			let output = rows(&state, scope, &roster, &collapsed, false);
			let found = ids(&output);
			assert_eq!(found.iter().filter(|id| **id == Id(7)).count(), 1);
			assert_eq!(found.iter().filter(|id| **id == Id(9)).count(), 1);
			assert!(matches!(output[0], Row::Heading(Heading::Favorites)));
			assert!(matches!(
				output[2],
				Row::Channel(c, Slot::Roster(Shortcut::Favorite), true) if c.id == Id(8)
			));
			assert!(output.iter().all(|row| {
				!matches!(row, Row::Channel(c, Slot::Tree, _) if matches!(c.id, Id(7) | Id(9)))
			}));
		}
		// Favorites follow the opt-in channel list like the rest of the sidebar.
		state
			.apply_notification_preferences(client_core::notifications::Event::Settings {
				entries: vec![client_core::notifications::Setting {
					overrides_known: true,
					guild: Some(Id(100)),
					channels: vec![(Id(7), None, None)],
					flags: Some(client_core::channel_list::OPT_IN_CHANNELS_ON),
					channel_flags: vec![(Id(7), client_core::channel_list::OPT_IN_ENABLED)],
					..Default::default()
				}],
				replace: true,
			})
			.unwrap();
		let roster = Roster::build(&state, &preferences, scope, false);
		assert_eq!(roster.sections()[0].channels.len(), 1);
		assert!(!roster.lifted(Id(9)));
		state.permissions = Default::default();
		assert!(
			Roster::build(&state, &preferences, scope, false)
				.sections()
				.is_empty()
		);
	}
	fn channel(id: u64, kind: u8, position: i32, parent_id: Option<Id>) -> Channel {
		Channel {
			user_limit: None,
			bitrate: None,
			topic: None,
			slowmode: 0,
			last_message: None,
			id: Id(id),
			guild: Some(Id(100)),
			parent_id,
			position,
			name: format!("Synthetic {id}"),
			kind,
			recipients: vec![],
			obfuscated: false,
			member_list_id: None,
			tags: None,
			message_count: None,
			icon: None,
			owner: None,
		}
	}
	#[test]
	fn channel_drop_reorders_and_syncs_new_category_permissions() {
		let state = State {
			channels: vec![
				channel(1, 0, 1, Some(Id(10))),
				channel(2, 0, 0, Some(Id(20))),
				channel(3, 0, 1, Some(Id(20))),
			],
			..State::default()
		};
		let source = channel(1, 0, 1, Some(Id(10)));
		let target = DropRow {
			id: Id(2),
			kind: 0,
			parent: Some(Id(20)),
			rect: egui::Rect::from_min_max(egui::pos2(0.0, 10.0), egui::pos2(100.0, 30.0)),
		};
		let outcome = drop_move(&state, &source, target, 29.0).unwrap();
		assert_eq!(outcome.parent, Some(Id(20)));
		assert_eq!(outcome.position, 1);
		assert!(outcome.lock_permissions);
		assert_eq!(outcome.shifts, vec![(Id(3), 2)]);

		let same_parent = channel(3, 0, 1, Some(Id(20)));
		let reorder = drop_move(&state, &same_parent, target, 11.0).unwrap();
		assert_eq!(reorder.position, 0);
		assert_eq!(reorder.shifts, vec![(Id(2), 1)]);
	}
	#[test]
	fn category_drop_reorders_sibling_categories() {
		let mut cat1 = channel(10, 4, 0, None);
		cat1.guild = Some(Id(100));
		let mut cat2 = channel(20, 4, 1, None);
		cat2.guild = Some(Id(100));
		let state = State {
			channels: vec![cat1.clone(), cat2.clone()],
			..State::default()
		};
		let target = DropRow {
			id: Id(20),
			kind: 4,
			parent: None,
			rect: egui::Rect::from_min_max(egui::pos2(0.0, 10.0), egui::pos2(100.0, 30.0)),
		};
		let outcome = drop_move(&state, &cat1, target, 25.0).unwrap();
		assert_eq!(outcome.parent, None);
		assert_eq!(outcome.position, 1);
		assert_eq!(outcome.shifts, vec![(Id(20), 0)]);
	}
	#[test]
	fn category_drop_skips_hidden_stubs_when_reordering() {
		let mut cat_a = channel(10, 4, 0, None);
		cat_a.guild = Some(Id(100));
		let hidden = Channel::hidden_stub(Id(15), Id(100), 4, None, 1);
		let mut cat_b = channel(20, 4, 2, None);
		cat_b.guild = Some(Id(100));
		let state = State {
			channels: vec![cat_a.clone(), hidden, cat_b.clone()],
			..State::default()
		};
		let target = DropRow {
			id: Id(20),
			kind: 4,
			parent: None,
			rect: egui::Rect::from_min_max(egui::pos2(0.0, 10.0), egui::pos2(100.0, 30.0)),
		};
		let outcome = drop_move(&state, &cat_a, target, 25.0).unwrap();
		assert_eq!(outcome.position, 2);
		assert_eq!(outcome.shifts, vec![(Id(20), 0)]);
		assert!(outcome.shifts.iter().all(|(id, _)| *id != Id(15)));
	}
	#[test]
	fn channel_drop_skips_hidden_stubs_in_target_category() {
		let source = channel(1, 0, 1, Some(Id(10)));
		let visible = channel(2, 0, 0, Some(Id(20)));
		let hidden = Channel::hidden_stub(Id(4), Id(100), 0, Some(Id(20)), 1);
		let mut tail = channel(3, 0, 2, Some(Id(20)));
		tail.guild = Some(Id(100));
		let state = State {
			channels: vec![
				{
					let mut c = source.clone();
					c.guild = Some(Id(100));
					c
				},
				{
					let mut c = visible.clone();
					c.guild = Some(Id(100));
					c
				},
				hidden,
				tail,
			],
			..State::default()
		};
		let target = DropRow {
			id: Id(3),
			kind: 0,
			parent: Some(Id(20)),
			rect: egui::Rect::from_min_max(egui::pos2(0.0, 10.0), egui::pos2(100.0, 30.0)),
		};
		let mut src = source.clone();
		src.guild = Some(Id(100));
		let outcome = drop_move(&state, &src, target, 29.0).unwrap();
		assert_eq!(outcome.parent, Some(Id(20)));
		assert_eq!(outcome.position, 2);
		assert_eq!(outcome.shifts, vec![(Id(2), 0)]);
		assert!(outcome.shifts.iter().all(|(id, _)| *id != Id(4)));
	}
	#[test]
	fn hidden_channels_are_opt_in() {
		let state = State {
			channels: vec![Channel::hidden_stub(Id(1), Id(100), 0, None, 0)],
			..State::default()
		};
		assert!(!MessagingUi::default().show_hidden_channels);
		let list = |show_hidden| {
			rows(
				&state,
				Scope::Guild(Id(100)),
				&Roster::default(),
				&BTreeSet::new(),
				show_hidden,
			)
		};
		assert!(list(false).is_empty());
		assert_eq!(list(true).len(), 1);
	}
	#[test]
	fn hidden_categories_follow_opt_in_and_ignore_collapsed_state() {
		let mut state = test_support::demo_state();
		state.guilds[0].id = Id(100);
		state.channels = vec![
			Channel::hidden_stub(Id(4), Id(100), 4, None, 0),
			channel(7, 0, 0, Some(Id(4))),
		];
		state.invalidate_navigation();
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		let collapsed = BTreeSet::from([Id(4)]);
		let listed = |show_hidden| {
			rows(
				&state,
				Scope::Guild(Id(100)),
				&Roster::default(),
				&collapsed,
				show_hidden,
			)
		};
		let visible = listed(false);
		assert!(matches!(
			visible.as_slice(),
			[Row::Channel(channel, Slot::Tree, false)] if channel.id == Id(7)
		));
		let hidden = listed(true);
		assert_eq!(hidden.len(), 2);
		assert!(matches!(&hidden[0], Row::Category(category, _) if category.id == Id(4)));
		assert!(matches!(
			&hidden[1],
			Row::Channel(channel, Slot::Tree, false) if channel.id == Id(7)
		));
	}
	#[test]
	fn categories_without_visible_children_follow_hidden_visibility() {
		let mut state = test_support::demo_state();
		state.guilds[0].id = Id(100);
		state.channels = vec![
			channel(4, 4, 0, None),
			Channel::hidden_stub(Id(7), Id(100), 0, Some(Id(4)), 0),
		];
		state.invalidate_navigation();
		let mut permissions = test_support::permission_snapshot(&state);
		permissions.channels.retain(|c| c.id != Id(7));
		state.permissions.replace(permissions).unwrap();
		assert!(state.can_view(Id(4)));
		assert!(!state.can_view(Id(7)));
		assert!(
			rows(
				&state,
				Scope::Guild(Id(100)),
				&Roster::default(),
				&BTreeSet::new(),
				false,
			)
			.is_empty()
		);
		assert_eq!(
			rows(
				&state,
				Scope::Guild(Id(100)),
				&Roster::default(),
				&BTreeSet::new(),
				true,
			)
			.len(),
			2
		);
		// Obfuscated children may be omitted from navigation entirely.
		state.channels.retain(|c| c.id != Id(7));
		assert!(
			rows(
				&state,
				Scope::Guild(Id(100)),
				&Roster::default(),
				&BTreeSet::new(),
				false,
			)
			.is_empty()
		);
		assert_eq!(
			rows(
				&state,
				Scope::Guild(Id(100)),
				&Roster::default(),
				&BTreeSet::new(),
				true,
			)
			.len(),
			1
		);
		state.channels.push(channel(7, 0, 0, Some(Id(4))));
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		assert!(matches!(
			rows(
				&state,
				Scope::Guild(Id(100)),
				&Roster::default(),
				&BTreeSet::from([Id(4)]),
				false,
			)
			.as_slice(),
			[Row::Category(_, 1)]
		));
	}

	/// Regression: the DM heading carries New Message, so it stays without unpinned DMs.
	#[test]
	fn the_direct_message_heading_stays_when_no_unpinned_dms_remain() {
		let mut state = test_support::demo_state();
		state.channels.retain(|c| c.guild.is_some());
		let heading_last = |state: &State, preferences: &model::ChannelPreferences| {
			let roster = Roster::build(state, preferences, Scope::Home, false);
			let output = rows(state, Scope::Home, &roster, &BTreeSet::new(), false);
			matches!(output.last(), Some(Row::Heading(Heading::DirectMessages)))
		};
		assert!(heading_last(&state, &Default::default()), "no DMs at all");
		let mut dm = channel(30, 1, 0, None);
		dm.guild = None;
		state.channels.push(dm);
		let pinned = model::ChannelPreferences {
			pinned: vec![Id(30)],
			..Default::default()
		};
		assert!(heading_last(&state, &pinned), "every DM is pinned");
	}

	#[test]
	fn dragging_a_pin_reorders_the_sidebar_and_marks_preferences_for_save() {
		let mut state = test_support::demo_state();
		let mut view = MessagingUi {
			channel_preferences: model::ChannelPreferences {
				pinned: vec![Id(29), Id(22)],
				..Default::default()
			},
			..Default::default()
		};
		let ctx = egui::Context::default();
		let frame = |view: &mut MessagingUi, state: &mut State, events| {
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(360.0, 600.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					view.channel_list(ui, state);
				},
			)
			.drop_without_applying_deltas();
		};
		frame(&mut view, &mut state, vec![]);
		let scroll = view.channel_list_view.unwrap().0;
		let position = |id, offset| {
			let row = view.channel_cache.rows.iter().position(|row| {
				matches!(row, CachedRow::Channel(index, Slot::Roster(Shortcut::Pinned), _) if state.channels[*index].id == id)
			}).unwrap();
			let row = row + view.home_rows(&state).len();
			egui::pos2(scroll.center().x, scroll.top() + row as f32 * 44.0 + offset)
		};
		let source = position(Id(22), 24.0);
		let target = position(Id(29), 10.0);
		let button = |pos, pressed| egui::Event::PointerButton {
			pos,
			pressed,
			button: egui::PointerButton::Primary,
			modifiers: egui::Modifiers::NONE,
		};
		frame(
			&mut view,
			&mut state,
			vec![egui::Event::PointerMoved(source)],
		);
		frame(&mut view, &mut state, vec![button(source, true)]);
		frame(
			&mut view,
			&mut state,
			vec![egui::Event::PointerMoved(target)],
		);
		assert!(egui::DragAndDrop::payload::<PinnedDmDrag>(&ctx).is_some());
		// The copy under the pointer is the row that was picked up, not a neighbour.
		assert!(view.lifted_row.as_ref().unwrap().covers(source));
		assert!(!view.lifted_row.as_ref().unwrap().covers(target));
		frame(&mut view, &mut state, vec![button(target, false)]);
		frame(&mut view, &mut state, vec![]);
		assert!(view.lifted_row.is_none());
		assert_eq!(view.channel_preferences.pinned, [Id(22), Id(29)]);
		assert!(view.channel_preferences_changed);
		let shown_pins = view.channel_cache.rows.iter().filter_map(|row| match row {
			CachedRow::Channel(index, Slot::Roster(Shortcut::Pinned), _) => {
				Some(state.channels[*index].id)
			}
			_ => None,
		});
		assert!(shown_pins.eq([Id(22), Id(29)]));

		for id in 50..75 {
			let mut dm = channel(id, 3, 0, None);
			dm.guild = None;
			state.channels.push(dm);
			view.channel_preferences.pinned.push(Id(id));
		}
		state.invalidate_navigation();
		frame(&mut view, &mut state, vec![]);
		let (viewport, start) = view.channel_list_view.unwrap();
		egui::DragAndDrop::set_payload(
			&ctx,
			PinnedDmDrag {
				channel: Id(22),
				generation: state.generation,
			},
		);
		let bottom = egui::pos2(viewport.center().x, viewport.bottom() - 8.0);
		frame(
			&mut view,
			&mut state,
			vec![egui::Event::PointerMoved(bottom)],
		);
		frame(
			&mut view,
			&mut state,
			vec![egui::Event::PointerMoved(viewport.center())],
		);
		let down = view.channel_list_view.unwrap().1;
		assert!(down > start);
		let top = egui::pos2(viewport.center().x, viewport.top() + 8.0);
		frame(&mut view, &mut state, vec![egui::Event::PointerMoved(top)]);
		frame(
			&mut view,
			&mut state,
			vec![egui::Event::PointerMoved(viewport.center())],
		);
		assert!(view.channel_list_view.unwrap().1 < down);
	}

	#[test]
	fn direct_and_group_messages_follow_activity_together() {
		let mut state = test_support::demo_state();
		state.channels.retain(|c| c.guild.is_some());
		for (id, kind, latest) in [
			(30, 1, Some(100)),
			(31, 1, Some(300)),
			(32, 3, Some(200)),
			(33, 3, None),
			(34, 1, None),
			(35, 3, Some(300)),
		] {
			let mut dm = channel(id, kind, 0, None);
			dm.guild = None;
			dm.last_message = latest.map(Id);
			state.channels.push(dm);
		}
		let order = |state: &State| {
			rows(
				state,
				Scope::Home,
				&Roster::default(),
				&BTreeSet::new(),
				true,
			)
			.into_iter()
			.filter_map(|row| match row {
				Row::Channel(channel, ..) => Some(channel.id.0),
				_ => None,
			})
			.collect::<Vec<_>>()
		};
		assert_eq!(order(&state), [35, 31, 32, 30, 34, 33]);
		for latest in [model::Patch::Value(Id(90)), model::Patch::Null] {
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: client_core::Event::ReadState(client_core::read_state::Event::Latest(vec![
					(Id(30), latest),
				])),
			});
			assert_eq!(order(&state), [35, 31, 32, 30, 34, 33]);
		}
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::Message(test_support::message(400, Id(32))),
		});
		assert_eq!(order(&state), [32, 35, 31, 30, 34, 33]);
		// Delayed older messages and deletion must not undo recent activity.
		for event in [
			client_core::Event::Message(test_support::message(150, Id(32))),
			client_core::Event::Delete {
				channel: Id(32),
				id: Id(400),
			},
			client_core::Event::Delete {
				channel: Id(35),
				id: Id(300),
			},
			client_core::Event::DeleteBulk {
				channel: Id(31),
				ids: vec![Id(300)],
			},
		] {
			state.apply(client_core::Envelope {
				generation: state.generation,
				event,
			});
			assert_eq!(order(&state), [32, 35, 31, 30, 34, 33]);
		}
		assert_eq!(state.selected, Some(Id(20)));
		let Some(client_core::Command::History { request, .. }) = state.select(Id(30)) else {
			panic!("Synthetic DM requests history");
		};
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::History {
				channel: Id(30),
				request,
				older: false,
				messages: vec![],
			},
		});
		state
			.drafts
			.insert(Id(30), "Synthetic outgoing activity".into());
		let Some(client_core::Command::Send { nonce, .. }) = state.prepare_send() else {
			panic!("Synthetic DM can send");
		};
		assert_eq!(order(&state), [32, 35, 31, 30, 34, 33]);
		let mut sent = test_support::message(600, Id(30));
		sent.nonce = Some(nonce.clone());
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::SendResult {
				nonce,
				result: Ok(sent),
			},
		});
		assert_eq!(order(&state), [30, 32, 35, 31, 34, 33]);
		assert_eq!(state.selected, Some(Id(30)));
		let mut prefs = model::ChannelPreferences {
			pinned: vec![Id(30), Id(32), Id(34)],
			..Default::default()
		};
		assert!(!prefs.reorder_pinned(Id(30), Id(35), true));
		assert!(prefs.reorder_pinned(Id(30), Id(34), true));
		assert!(!prefs.reorder_pinned(Id(30), Id(34), true));
		assert!(prefs.reorder_pinned(Id(34), Id(32), false));
		let roster = Roster::build(&state, &prefs, Scope::Home, true);
		let ordered = rows(&state, Scope::Home, &roster, &BTreeSet::new(), true)
			.into_iter()
			.filter_map(|row| match row {
				Row::Channel(channel, ..) => Some(channel.id.0),
				_ => None,
			})
			.collect::<Vec<_>>();
		assert_eq!(ordered, [34, 32, 30, 35, 31, 33]);
		state.channels.retain(|c| c.guild.is_some());
		assert!(order(&state).is_empty());
	}
	#[test]
	fn unsupported_channel_opens_confirmation_by_keyboard_without_selecting() {
		let mut state = State {
			user: Some(model::User {
				id: Id(2),
				name: "Synthetic".into(),
				avatar: None,
				webhook: false,
				kind: Default::default(),
				discriminator: 0,
				username: None,
				primary_guild: None,
				cosmetics: None,
			}),
			guilds: vec![model::Guild {
				banner: None,
				default_message_notifications: None,
				stickers: None,
				id: Id(100),
				name: "Synthetic".into(),
				icon: None,
				emojis: None,
				premium_tier: None,
				premium_subscription_count: None,
				premium_progress_bar_enabled: None,
			}],
			channels: vec![channel(9, 14, 0, None)],
			demo: true,
			..State::default()
		};
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		let mut view = MessagingUi {
			guild: Some(Id(100)),
			..Default::default()
		};
		for permitted in [true, false] {
			if !permitted {
				state.permissions = Default::default();
			}
			view.timeline.browser_opening = None;
			let ctx = egui::Context::default();
			for key in [egui::Key::Tab, egui::Key::Enter] {
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(240.0, 180.0),
						)),
						events: vec![egui::Event::Key {
							key,
							physical_key: None,
							pressed: true,
							repeat: false,
							modifiers: egui::Modifiers::NONE,
						}],
						..Default::default()
					},
					|ui| {
						assert!(view.channel_list(ui, &mut state).is_none());
						assert!(ui.min_rect().right() <= ui.max_rect().right() + 1.0);
					},
				);
				assert!(output.platform_output.commands.is_empty());
				output.drop_without_applying_deltas();
			}
			assert_eq!(
				view.timeline.browser_opening.as_deref(),
				permitted.then_some("https://discord.com/channels/100/9")
			);
			assert!(state.selected.is_none());
		}
		view.timeline.browser_opening = Some("https://discord.com/channels/100/9".into());
		view.clear();
		assert!(view.timeline.browser_opening.is_none());
	}

	#[test]
	fn collapsed_categories_follow_service_order_selection_and_buttons() {
		let channels = vec![
			channel(8, 0, 2, Some(Id(4))),
			channel(4, 4, 1, None),
			channel(7, 0, 2, Some(Id(4))),
			channel(9, 2, 0, Some(Id(5))),
			channel(5, 4, 2, None),
			channel(3, 0, 0, Some(Id(99))),
			channel(2, 0, 1, None),
		];
		let ids = |rows: Vec<Row<'_>>| {
			rows.into_iter()
				.map(|r| match r {
					Row::Channel(c, ..) | Row::Category(c, _) => c.id.0,
					Row::Participant(entry) => entry.participant.user.0,
					Row::Heading(..) => 0,
				})
				.collect::<Vec<_>>()
		};
		fn tree(state: &State, collapsed: BTreeSet<Id>) -> Vec<Row<'_>> {
			rows(
				state,
				Scope::Guild(Id(100)),
				&Roster::default(),
				&collapsed,
				true,
			)
		}
		let layout = State {
			channels: channels.clone(),
			..State::default()
		};
		assert_eq!(ids(tree(&layout, BTreeSet::new())), [3, 2, 4, 7, 8, 5, 9]);
		assert_eq!(ids(tree(&layout, BTreeSet::from([Id(4)]))), [3, 2, 4, 5, 9]);
		let mut hierarchy = vec![
			channel(4, 4, 0, None),
			channel(7, 15, 0, Some(Id(4))),
			channel(8, 11, 1, Some(Id(7))),
			channel(9, 12, 0, Some(Id(7))),
			channel(10, 0, 1, Some(Id(4))),
			channel(11, 10, 0, Some(Id(10))),
			channel(12, 16, 2, Some(Id(4))),
			channel(13, 11, 0, Some(Id(12))),
			channel(20, 11, 0, Some(Id(999))), // missing parent
			channel(21, 11, 0, Some(Id(4))),   // category is not a thread parent
			channel(22, 11, 0, Some(Id(23))),  // thread-parent cycle
			channel(23, 12, 0, Some(Id(22))),
			channel(24, 11, 0, Some(Id(24))), // self parent
			channel(25, 11, 0, Some(Id(26))), // other guild
			channel(26, 0, 0, None),
			channel(27, 11, 0, Some(Id(28))), // parent/child source cycle
			channel(28, 0, 0, Some(Id(27))),
		];
		hierarchy.iter_mut().find(|c| c.id == Id(26)).unwrap().guild = Some(Id(101));
		// Every thread is joined and pinned, so only the hierarchy decides where it lists;
		// 9 was joined after 8 and lists first.
		let thread_info = [9, 8, 11, 13, 20, 21, 22, 23, 24, 25, 27]
			.into_iter()
			.map(|id| {
				let info = model::threads::Info {
					member: Some(model::threads::Member {
						joined: i64::from(id == 9),
						muted: false,
						mute_end: None,
					}),
					meta: Some(model::threads::Meta {
						auto_archive_minutes: 60,
						activity: 0,
					}),
					pinned: true,
				};
				(Id(id), info)
			})
			.collect();
		let hierarchy_state = State {
			channels: hierarchy.clone(),
			thread_info,
			..State::default()
		};
		// Orphaned, cyclic and cross-server threads have no parent row to list beneath.
		let expanded = tree(&hierarchy_state, BTreeSet::new());
		assert_eq!(ids(expanded), [28, 4, 7, 9, 8, 10, 11, 12, 13]);
		let collapsed = tree(&hierarchy_state, BTreeSet::from([Id(4)]));
		assert_eq!(ids(collapsed), [28, 4]);
		assert!(!hierarchy[1].supports_text() && !hierarchy[6].supports_text());
		assert!(hierarchy[2].supports_text());
		assert_eq!(
			crate::i18n::Language::English.text(kind_label(16)),
			"Media · loaded posts"
		);
		assert!(!channels[1].supports_text());
		assert_eq!(
			crate::i18n::Language::English.text(kind_label(15)),
			"Forum · loaded posts"
		);
		let mut state = State {
			user: Some(model::User {
				id: Id(2),
				name: "Synthetic member".into(),
				avatar: None,
				webhook: false,
				kind: Default::default(),
				discriminator: 0,
				username: None,
				primary_guild: None,
				cosmetics: None,
			}),
			guilds: vec![model::Guild {
				banner: None,
				default_message_notifications: None,
				stickers: None,
				id: Id(100),
				name: "Synthetic guild".into(),
				icon: None,
				emojis: None,
				premium_tier: None,
				premium_subscription_count: None,
				premium_progress_bar_enabled: None,
			}],
			channels,
			demo: true,
			..State::default()
		};
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		assert!(state.select(Id(4)).is_none());
		let ctx = egui::Context::default();
		let mut view = MessagingUi {
			guild: Some(Id(100)),
			channel_preferences: model::ChannelPreferences {
				collapsed_categories: vec![Id(999)],
				..Default::default()
			},
			..MessagingUi::default()
		};
		let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
			assert!(view.channel_list(ui, &mut state).is_none());
		});
		output.textures_delta.clear();
		assert!(view.channel_preferences.collapsed_categories.is_empty());
		assert!(state.selected.is_none());
		// A category is a keyboard-operable button, never a history-selection command.
		state.channels = vec![channel(4, 4, 0, None), channel(8, 0, 0, Some(Id(4)))];
		state.selected = Some(Id(8));
		// Direct fixture replacement must invalidate derived views, as State::apply does.
		state.revision += 1;
		state.invalidate_navigation();
		let ctx = egui::Context::default();
		for key in [egui::Key::Tab, egui::Key::Enter] {
			let input = egui::RawInput {
				events: vec![egui::Event::Key {
					key,
					physical_key: None,
					pressed: true,
					repeat: false,
					modifiers: egui::Modifiers::NONE,
				}],
				..Default::default()
			};
			let mut output = ctx.run_ui(input, |ui| {
				assert!(view.channel_list(ui, &mut state).is_none());
			});
			output.textures_delta.clear();
		}
		assert!(view.channel_preferences.category_collapsed(Id(4)));
		assert_eq!(state.selected, Some(Id(8)));
		ctx.run_ui(egui::RawInput::default(), |ui| {
			assert!(view.channel_list(ui, &mut state).is_none());
		})
		.drop_without_applying_deltas();
		assert!(matches!(
			view.channel_cache.rows.as_slice(),
			[CachedRow::Category(_, 1)]
		));
		// Forum containers never request history; joined posts remain keyboard-selectable.
		state.channels = vec![channel(7, 15, 0, None), channel(8, 11, 0, Some(Id(7)))];
		state.thread_info.insert(
			Id(8),
			model::threads::Info {
				member: Some(model::threads::Member {
					joined: 0,
					muted: false,
					mute_end: None,
				}),
				meta: None,
				pinned: true,
			},
		);
		state.revision += 1;
		state.invalidate_navigation();
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		state.selected = None;
		state.select(Id(8));
		assert!(state.select(Id(7)).is_none());
		assert_eq!(state.selected, Some(Id(7)));
		let ctx = egui::Context::default();
		let mut picked = None;
		// The forum row itself is a destination; the second Tab reaches the loaded post.
		for key in [egui::Key::Tab, egui::Key::Tab, egui::Key::Enter] {
			ctx.run_ui(
				egui::RawInput {
					events: vec![egui::Event::Key {
						key,
						physical_key: None,
						pressed: true,
						repeat: false,
						modifiers: egui::Modifiers::NONE,
					}],
					..Default::default()
				},
				|ui| {
					picked = view.channel_list(ui, &mut state).or(picked);
				},
			)
			.drop_without_applying_deltas();
		}
		assert_eq!(picked, Some(Id(8)));
		assert!(view.archive_parent.is_none());
	}
	#[test]
	fn issue_341_visible_children_keep_category_heading() {
		let mut state = test_support::chat_demo_state();
		state
			.channels
			.iter_mut()
			.find(|channel| channel.id == Id(23))
			.unwrap()
			.name = "lowercase".into();
		state.permissions.channels.remove(&Id(23));
		state.permissions.clear_cache();
		assert!(!state.can_view(Id(23)) && state.can_view(Id(20)));
		let rows = rows(
			&state,
			Scope::Guild(Id(10)),
			&Roster::default(),
			&BTreeSet::new(),
			false,
		);
		assert!(
			rows.iter().any(
				|row| matches!(row, Row::Category(category, _) if category.name == "lowercase")
			)
		);
	}

	#[test]
	fn voice_unread_marks_need_the_call_and_mentions_stay() {
		let mut state = test_support::demo_state();
		state.gateway_connected = true;
		for id in [Id(20), Id(25)] {
			state
				.channels
				.iter_mut()
				.find(|channel| channel.id == id)
				.unwrap()
				.last_message = Some(Id(800));
		}
		let mark = |state: &mut State, mentions: u32, version: u64| {
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: client_core::Event::ReadState(client_core::read_state::Event::Snapshot {
					partial: false,
					entries: Some(vec![
						(Id(20), Some(Id(100)), 3),
						(Id(25), Some(Id(100)), mentions),
					]),
					version: Some(version),
				}),
			});
		};
		mark(&mut state, 3, 2);
		state.select(Id(22));
		assert_eq!(
			state.channel_unread(state.channel(Id(25)).unwrap()),
			Some(true)
		);
		assert_eq!(state.mention_count(Id(25)), 3);

		let mut view = MessagingUi {
			guild: Some(Id(10)),
			..Default::default()
		};
		let ctx = egui::Context::default();
		ctx.enable_accesskit();
		design::apply(&ctx);
		let colors = design::palette_for(&ctx);
		let paint = |state: &mut State, view: &mut MessagingUi| {
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(280.0, 1600.0),
					)),
					..Default::default()
				},
				|ui| {
					assert!(view.channel_list(ui, state).is_none());
				},
			);
			fn walk(
				shape: &egui::Shape,
				texts: &mut Vec<(String, egui::Pos2, egui::Color32)>,
				rects: &mut Vec<(egui::Rect, egui::Color32)>,
			) {
				match shape {
					egui::Shape::Text(text) => {
						let color = text
							.galley
							.job
							.sections
							.first()
							.map(|section| section.format.color)
							.unwrap_or(text.fallback_color);
						texts.push((text.galley.job.text.clone(), text.pos, color));
					}
					egui::Shape::Rect(rect) => rects.push((rect.rect, rect.fill)),
					egui::Shape::Vec(children) => {
						for shape in children {
							walk(shape, texts, rects);
						}
					}
					_ => {}
				}
			}
			let (mut texts, mut rects) = (Vec::new(), Vec::new());
			for clipped in &output.shapes {
				walk(&clipped.shape, &mut texts, &mut rects);
			}
			let labels: Vec<String> = output
				.platform_output
				.accesskit_update
				.iter()
				.flat_map(|update| update.nodes.iter())
				.filter_map(|(_, node)| node.label().map(str::to_owned))
				.collect();
			let indicators = |name: &str| {
				let name_row = texts.iter().find(|(text, ..)| text == name);
				let (pos, color) = name_row
					.map(|(_, pos, color)| (*pos, *color))
					.unwrap_or((egui::Pos2::ZERO, egui::Color32::TRANSPARENT));
				let near = |rect: egui::Rect| (rect.center().y - pos.y).abs() < 20.0;
				let badge = rects.iter().any(|(rect, fill)| {
					*fill == colors.badge_fill() && near(*rect) && rect.height() >= 16.0
				});
				let pill = rects.iter().any(|(rect, fill)| {
					*fill == colors.text_strong
						&& near(*rect)
						&& rect.width() <= 6.0
						&& rect.height() <= 12.0
				});
				let label = labels.iter().find(|label| label.contains(name)).cloned();
				format!(
					"name={name} painted={} strong={} accent={} badge={badge} pill={pill} label={label:?}",
					name_row.is_some(),
					color == colors.text_strong,
					color == colors.accent,
				)
			};
			let painted = (indicators("getting-started"), indicators("hangout"));
			output.drop_without_applying_deltas();
			painted
		};
		let expect = |voice: &str, badge: bool, pill: bool, unread_label: bool, note: &str| {
			assert_eq!(voice.contains("badge=true"), badge, "{note}: {voice}");
			assert_eq!(voice.contains("pill=true"), pill, "{note}: {voice}");
			assert_eq!(voice.contains(", unread"), unread_label, "{note}: {voice}");
		};

		let (text, voice) = paint(&mut state, &mut view);
		assert!(
			text.contains("badge=true")
				&& text.contains("pill=true")
				&& text.contains("strong=true"),
			"text control must keep its mention badge and unread pill: {text}"
		);
		expect(
			&voice,
			true,
			false,
			false,
			"a mention shows outside the call, an unread mark does not",
		);
		assert!(
			voice.contains("strong=false"),
			"an unread voice name stays idle outside the call: {voice}"
		);

		mark(&mut state, 0, 3);
		assert_eq!(state.mention_count(Id(25)), 0);
		assert_eq!(
			state.channel_unread(state.channel(Id(25)).unwrap()),
			Some(true)
		);
		let (_, voice) = paint(&mut state, &mut view);
		expect(
			&voice,
			false,
			false,
			false,
			"plain unread stays hidden outside the call",
		);

		state.voice.active = Some(client_core::voice::Call {
			channel: Id(25),
			guild: Some(Id(10)),
			connected_at: None,
			channel_started_at: None,
			server_muted: false,
			server_deafened: false,
			request: 1,
			phase: client_core::voice::Phase::Connecting,
			muted: false,
			deafened: false,
			participants: vec![],
			camera: false,
			watching: [None; client_core::voice::MAX_WATCHED_STREAMS],
			error: None,
			reconnecting: None,
			suppressed: false,
			request_to_speak: false,
		});
		let (_, voice) = paint(&mut state, &mut view);
		expect(
			&voice,
			false,
			false,
			false,
			"joining is not yet connected, so unread stays hidden",
		);

		state.voice.active.as_mut().unwrap().phase = client_core::voice::Phase::Connected;
		let (_, voice) = paint(&mut state, &mut view);
		expect(
			&voice,
			false,
			true,
			true,
			"plain unread appears once the call is connected",
		);
		assert!(
			voice.contains("accent=true"),
			"the connected call keeps the accent name beside the unread pill: {voice}"
		);

		mark(&mut state, 3, 4);
		let (_, voice) = paint(&mut state, &mut view);
		expect(
			&voice,
			true,
			true,
			true,
			"a mention and the unread mark both show while connected",
		);
	}

	#[test]
	fn channel_row_highlights_when_hovering_avatar() {
		let mut state = test_support::demo_state();
		state.selected = None;
		let mut view = MessagingUi {
			guild: None,
			..Default::default()
		};
		let ctx = egui::Context::default();
		design::apply(&ctx);
		let colors = design::palette_for(&ctx);

		fn walk(shape: &egui::Shape, rects: &mut Vec<(egui::Rect, egui::Color32)>) {
			match shape {
				egui::Shape::Rect(rect) => rects.push((rect.rect, rect.fill)),
				egui::Shape::Vec(children) => {
					for shape in children {
						walk(shape, rects);
					}
				}
				_ => {}
			}
		}

		// First frame with pointer outside: no row is hovered.
		let mut rects_idle = Vec::new();
		let output_idle = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(280.0, 1600.0),
				)),
				events: vec![egui::Event::PointerMoved(egui::pos2(-10.0, -10.0))],
				..Default::default()
			},
			|ui| {
				view.channel_list(ui, &mut state);
			},
		);
		for clipped in &output_idle.shapes {
			walk(&clipped.shape, &mut rects_idle);
		}
		output_idle.drop_without_applying_deltas();

		let hover_color = crate::design::row_highlight(
			&egui::Ui::new(ctx.clone(), egui::Id::NULL, egui::UiBuilder::new()),
			colors.hover,
			1.0,
		);

		assert!(
			!rects_idle.iter().any(|(_, fill)| *fill == hover_color),
			"no row highlight when pointer is outside"
		);

		// Second frame with pointer placed over the avatar area of the first row (e.g. x = 20, y = 20).
		let mut rects_hover = Vec::new();
		let output_hover = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(280.0, 1600.0),
				)),
				events: vec![egui::Event::PointerMoved(egui::pos2(20.0, 66.0))],
				..Default::default()
			},
			|ui| {
				view.channel_list(ui, &mut state);
			},
		);
		for clipped in &output_hover.shapes {
			walk(&clipped.shape, &mut rects_hover);
		}
		output_hover.drop_without_applying_deltas();

		assert!(
			rects_hover
				.iter()
				.any(|(rect, fill)| *fill == hover_color && rect.contains(egui::pos2(20.0, 66.0))),
			"row highlight must be painted when pointer hovers over the avatar widget"
		);
	}

	#[test]
	fn long_voice_channel_names_use_one_elided_row() {
		fn find<'a>(shape: &'a egui::Shape, text: &str) -> Option<&'a egui::Galley> {
			match shape {
				egui::Shape::Text(text_shape) if text_shape.galley.job.text == text => {
					Some(text_shape.galley.as_ref())
				}
				egui::Shape::Vec(children) => children.iter().find_map(|shape| find(shape, text)),
				_ => None,
			}
		}

		let long = "Quiet room with a deliberately long name that must not wrap";
		let mut state = test_support::voice_demo_state();
		state
			.channels
			.iter_mut()
			.find(|c| c.id == Id(25))
			.unwrap()
			.name = long.into();
		state.invalidate_navigation();
		let mut view = MessagingUi {
			guild: Some(Id(10)),
			..Default::default()
		};
		let ctx = egui::Context::default();
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(180.0, 1600.0),
				)),
				..Default::default()
			},
			|ui| {
				view.channel_list(ui, &mut state);
			},
		);
		let galley = output
			.shapes
			.iter()
			.find_map(|shape| find(&shape.shape, long))
			.unwrap_or_else(|| {
				let texts: Vec<_> = output
					.shapes
					.iter()
					.filter_map(|shape| match &shape.shape {
						egui::Shape::Text(text) => Some(text.galley.job.text.clone()),
						_ => None,
					})
					.collect();
				panic!("voice channel name missing; texts: {texts:?}");
			});
		let (elided, rows) = (galley.elided, galley.rows.len());
		output.drop_without_applying_deltas();
		assert!(elided, "long voice channel names should end in an ellipsis");
		assert_eq!(rows, 1, "voice channel rows hold a single line");
	}

	#[test]
	fn double_clicking_voice_row_joins_through_call_request() {
		fn walk(shape: &egui::Shape, rows: &mut BTreeMap<String, egui::Pos2>) {
			match shape {
				egui::Shape::Text(text) => {
					rows.insert(
						text.galley.job.text.clone(),
						text.pos + egui::vec2(4.0, 4.0),
					);
				}
				egui::Shape::Vec(children) => children.iter().for_each(|s| walk(s, rows)),
				_ => {}
			}
		}
		let mut state = test_support::voice_demo_state();
		state.demo = false;
		state.gateway_connected = true;
		let limit = |state: &mut State, limit| {
			let room = state.channels.iter_mut().find(|c| c.id == Id(37)).unwrap();
			room.user_limit = limit;
		};
		limit(&mut state, None);
		let mut view = MessagingUi {
			guild: Some(Id(10)),
			voice_available: true,
			..Default::default()
		};
		let ctx = egui::Context::default();
		ctx.enable_accesskit();
		let chat_label = view.language.text("show-chat");
		let chat_position = std::cell::Cell::new(None);
		let mut time = 0.0;
		// Returns the channel row picked, call commands and row positions after one frame.
		let mut frame = |view: &mut MessagingUi, state: &mut State, step, events| {
			time += step;
			let mut picked = None;
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(280.0, 1600.0),
					)),
					time: Some(time),
					events,
					..Default::default()
				},
				|ui| picked = view.channel_list(ui, state),
			);
			if let Some(bounds) =
				output
					.platform_output
					.accesskit_update
					.as_ref()
					.and_then(|update| {
						update.nodes.iter().find_map(|(_, node)| {
							(node.label() == Some(chat_label.as_str()))
								.then(|| node.bounds())
								.flatten()
						})
					}) {
				chat_position.set(Some(egui::pos2(
					((bounds.x0 + bounds.x1) / 2.0) as f32,
					((bounds.y0 + bounds.y1) / 2.0) as f32,
				)));
			}
			let mut rows = BTreeMap::new();
			for clipped in &output.shapes {
				walk(&clipped.shape, &mut rows);
			}
			output.drop_without_applying_deltas();
			let mut commands = Vec::new();
			view.apply_voice_join(state, &mut commands);
			(picked, commands, rows)
		};
		let (_, _, rows) = frame(&mut view, &mut state, 0.05, vec![]);
		assert!(chat_position.get().is_none());
		frame(
			&mut view,
			&mut state,
			0.05,
			vec![egui::Event::PointerMoved(rows["Quiet room"])],
		);
		let chat = chat_position
			.get()
			.expect("hover exposes the voice chat shortcut");
		frame(
			&mut view,
			&mut state,
			0.05,
			vec![egui::Event::PointerMoved(chat)],
		);
		for pressed in [true, false] {
			let (picked, commands, _) = frame(
				&mut view,
				&mut state,
				0.05,
				vec![egui::Event::PointerButton {
					pos: chat,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: egui::Modifiers::NONE,
				}],
			);
			assert_eq!(picked, (!pressed).then_some(Id(37)));
			assert!(commands.is_empty() && view.voice_switch.is_none());
		}
		assert!(view.voice_chat_open);
		let mut click = |view: &mut MessagingUi, state: &mut State, name: &str, times| {
			// Separate scenarios fall outside egui's double-click window.
			let (_, _, rows) = frame(view, state, 1.0, vec![]);
			let pos = rows[name];
			frame(view, state, 0.05, vec![egui::Event::PointerMoved(pos)]);
			let mut picked = None;
			let mut commands = Vec::new();
			for _ in 0..times {
				for pressed in [true, false] {
					let (row, sent, _) = frame(
						view,
						state,
						0.05,
						vec![egui::Event::PointerButton {
							pos,
							button: egui::PointerButton::Primary,
							pressed,
							modifiers: egui::Modifiers::NONE,
						}],
					);
					picked = row.or(picked);
					commands.extend(sent);
				}
			}
			(picked, commands)
		};

		// A single click opens the channel without touching the call.
		let (picked, commands) = click(&mut view, &mut state, "Quiet room", 1);
		assert_eq!(picked, Some(Id(37)));
		assert!(commands.is_empty() && view.voice_switch.is_none());

		// From another call, a double-click still waits for the switch confirmation.
		let (picked, commands) = click(&mut view, &mut state, "Quiet room", 2);
		assert_eq!(picked, Some(Id(37)));
		assert!(commands.is_empty() && view.voice_switch.is_some());
		view.voice_switch = None;

		// A full room refuses before any switch would leave the current call.
		limit(&mut state, Some(2));
		let (_, commands) = click(&mut view, &mut state, "Quiet room", 2);
		assert!(commands.is_empty() && view.voice_switch.is_none());
		limit(&mut state, None);

		// Double-clicking the current call's channel is a no-op.
		let (_, commands) = click(&mut view, &mut state, "Room 3,5", 2);
		assert!(commands.is_empty() && view.voice_switch.is_none());

		// Unavailable voice never joins.
		view.voice_available = false;
		state.voice.active = None;
		let (_, commands) = click(&mut view, &mut state, "Quiet room", 2);
		assert!(commands.is_empty() && view.voice_switch.is_none());

		view.voice_available = true;
		let (_, commands) = click(&mut view, &mut state, "Quiet room", 2);
		assert!(matches!(
			commands.as_slice(),
			[client_core::Command::Voice(
				client_core::voice::Command::Join {
					channel: Id(37),
					ring: false,
					..
				}
			)]
		));
	}
}
