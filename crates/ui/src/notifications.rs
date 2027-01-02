use crate::{MessagingUi, design};
use client_core::{Command, State};
use egui::{Align2, Color32, FontId};
use model::Id;

/// Fixed width of the server rail column.
pub(super) const RAIL_WIDTH: f32 = 64.0;
/// Home, server and folder tiles on the rail.
pub(super) const RAIL_TILE: f32 = 40.0;
/// Direct-message avatars, a touch larger than server tiles like Discord's.
pub(super) const RAIL_AVATAR: f32 = 42.0;
/// Inset from the rail edge; centres a tile in the column.
const RAIL_MARGIN: i8 = ((RAIL_WIDTH - RAIL_TILE) / 2.0) as i8;

/// Longest a badge of a server without new messages can lag a timed mute that ran out.
const BADGE_REFRESH_MS: i64 = 10_000;

#[derive(Default)]
pub(super) struct RailCache {
	key: Option<(u64, u64, bool, Option<Id>)>,
	/// Position in the state's log of servers that received messages.
	log: u64,
	/// Unix milliseconds of the last pass over every server.
	scanned: i64,
	voice_key: Option<(u64, u64)>,
	// Fixed-size records only: at most MAX_NAV * size_of::<(Id, (bool, u32))>() bytes
	// for badges, 15 * size_of::<Id>() bytes for direct-message rows and at most
	// voice::MAX_ROSTER * size_of::<Id>() bytes for servers with someone in voice.
	guild_badges: Box<[(Id, (bool, u32))]>,
	direct: Box<[Id]>,
	voice_guilds: Box<[Id]>,
}
impl RailCache {
	/// Reads the badges again: every server's after most changes, but only the servers that
	/// received messages when nothing else changed, so chatter in a large account stays cheap.
	pub(super) fn sync(&mut self, state: &State) -> bool {
		let call = direct_call(state);
		let key = (
			state.generation,
			state.rail_revision(),
			state.gateway_connected,
			call,
		);
		let log = state.rail_log();
		let same = self.key == Some(key);
		let voice_key = Some((state.rail_revision(), state.rail_voice_revision()));
		if same && self.log == log && self.voice_key == voice_key {
			return false;
		}
		if !same || self.voice_key != voice_key {
			// Hidden-channel participants stay off the rail like their sidebar rows.
			let mut voice: Vec<Id> = state
				.voice
				.roster
				.iter()
				.filter(|r| state.can_view(r.channel))
				.map(|r| r.guild)
				.collect();
			voice.sort_unstable();
			voice.dedup();
			self.voice_guilds = voice.into_boxed_slice();
			self.voice_key = voice_key;
		}
		let now = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.map_or(0, |elapsed| elapsed.as_millis() as i64);
		let recent = (0..BADGE_REFRESH_MS).contains(&(now - self.scanned));
		if same && recent && self.log == log {
			return true;
		}
		if same
			&& recent
			&& let Some(guilds) = state.rail_guilds_since(self.log)
			&& guilds
				.iter()
				.all(|guild| self.badge_index(*guild).is_some())
		{
			let badges = read_badges(state, now, &guilds);
			for (guild, badge) in guilds.into_iter().zip(badges) {
				if let Some(index) = self.badge_index(guild) {
					self.guild_badges[index].1 = badge;
				}
			}
		} else {
			let mut guilds: Vec<Id> = state
				.channels
				.iter()
				.take(client_core::MAX_NAV)
				.filter_map(|channel| channel.guild)
				.collect();
			guilds.sort_unstable();
			guilds.dedup();
			let badges = read_badges(state, now, &guilds);
			self.guild_badges = guilds.into_iter().zip(badges).collect();
			self.direct = state.unread_directs(call).into_boxed_slice();
			self.scanned = now;
		}
		self.log = log;
		self.key = Some(key);
		true
	}
	fn badge_index(&self, guild: Id) -> Option<usize> {
		self.guild_badges
			.binary_search_by_key(&guild, |(id, _)| *id)
			.ok()
	}
	pub(super) fn guild_badge(&self, guild: Id) -> (bool, u32) {
		self.badge_index(guild)
			.map(|index| self.guild_badges[index].1)
			.unwrap_or_default()
	}
	pub(super) fn guild_voice(&self, guild: Id) -> bool {
		self.voice_guilds.binary_search(&guild).is_ok()
	}
}
/// Unread mark and mention count of each of the sorted `guilds`.
fn read_badges(state: &State, now: i64, guilds: &[Id]) -> Vec<(bool, u32)> {
	let mut badges = vec![(false, 0_u32); guilds.len()];
	for channel in state.channels.iter().take(client_core::MAX_NAV) {
		let Some(index) = channel
			.guild
			.and_then(|guild| guilds.binary_search(&guild).ok())
		else {
			continue;
		};
		let badge = &mut badges[index];
		// One unread channel lights the server, so the rest only add their mentions.
		badge.0 = badge.0 || state.lights_guild_rail(channel, now);
		badge.1 = badge.1.saturating_add(state.mention_count(channel.id));
	}
	badges
}
fn direct_call(state: &State) -> Option<Id> {
	state
		.voice
		.active
		.as_ref()
		.filter(|call| call.guild.is_none())
		.map(|call| call.channel)
}

fn home_request_label(friends: u32, messages: u32) -> String {
	let mut parts = vec![crate::i18n::translate("direct-messages")];
	if friends > 0 {
		parts.push(crate::i18n::translate_count(
			"notifications-friend-requests",
			friends as usize,
			&[],
		));
	}
	if messages > 0 {
		parts.push(crate::i18n::translate_count(
			"notifications-message-requests",
			messages as usize,
			&[],
		));
	}
	parts.join(" · ")
}

pub(super) fn row_activity(state: &State, channel: &model::Channel, visible: bool) -> (bool, u32) {
	// Muted conversations stay quiet, like Discord's dimmed rows.
	if channel.guild.is_none() && state.dm_muted(channel.id) == Some(true) {
		return (false, 0);
	}
	let forum = channel.guild.is_some() && matches!(channel.kind, 15 | 16);
	// A forum lights only for posts the account has not seen, never its own boundary.
	let unread = visible
		&& if forum {
			state.forum_unread(channel.id)
		} else {
			state.channel_unread(channel) == Some(true) || state.unread_count(channel.id) > 0
		};
	let count = if !visible || forum {
		0
	} else if channel.guild.is_some() {
		state.mention_count(channel.id)
	} else {
		state.unread_count(channel.id)
	};
	(unread, count)
}

pub(super) fn badge(ui: &egui::Ui, center: egui::Pos2, count: u32, ring: Color32) {
	badge_scaled(ui, center, count, ring, 1.0);
}
pub(super) fn count_badge_width(count: u32) -> f32 {
	if count > 99 {
		29.0
	} else if count > 9 {
		23.0
	} else {
		18.0
	}
}
fn badge_scaled(ui: &egui::Ui, center: egui::Pos2, count: u32, ring: Color32, scale: f32) {
	let label = if count > 99 {
		"99+".into()
	} else {
		count.to_string()
	};
	let width = count_badge_width(count);
	let rect = egui::Rect::from_center_size(center, egui::vec2(width, 18.0) * scale);
	let colors = design::palette(ui);
	ui.painter()
		.rect_filled(rect.expand(2.0 * scale), (11.0 * scale) as u8, ring);
	ui.painter()
		.rect_filled(rect, (9.0 * scale) as u8, colors.badge_fill());
	// A fixed text size keeps the pop-in from laying out glyphs at every intermediate size.
	if scale < 0.8 {
		return;
	}
	ui.painter().text(
		center,
		Align2::CENTER_CENTER,
		label,
		FontId::new(11.5, crate::design::semibold_family(ui.ctx())),
		Color32::WHITE,
	);
}
/// Duration of rail hover/selection motion: egui's `animation_time` (1/12 s by default),
/// so 0 disables it. Hover feedback must feel immediate; longer reads as lag.
pub(super) fn rail_motion(ui: &egui::Ui) -> f32 {
	ui.style().animation_time
}
/// Rail pill on the window edge: short for unread, taller on hover, full when selected.
/// Each state eases on wall-clock time under `id`, so slow frames never stretch the motion
/// (egui's `animate_value` advances at most one frame step per frame); idle frames only
/// read the stored values.
pub(super) fn rail_indicator(
	ui: &egui::Ui,
	id: egui::Id,
	rect: egui::Rect,
	selected: bool,
	hovered: bool,
	unread: bool,
) {
	// The rail is not virtualized; scrolled-out rows skip the animation lookup too.
	if !ui.is_rect_visible(rect.expand2(egui::vec2(16.0, 0.0))) {
		return;
	}
	let time = rail_motion(ui);
	let ease = |key: &str, on: bool| {
		ui.ctx().animate_bool_with_time_and_easing(
			id.with(key),
			on,
			time,
			egui::emath::easing::cubic_out,
		)
	};
	let height = (34.0 * ease("rail-pill-selected", selected))
		.max(17.0 * ease("rail-pill-hover", hovered))
		.max(7.0 * ease("rail-pill-unread", unread));
	if height < 0.5 {
		return;
	}
	let pill = egui::Rect::from_center_size(
		egui::pos2(rect.left() - f32::from(RAIL_MARGIN) + 1.0, rect.center().y),
		egui::vec2(8.0, height),
	);
	ui.painter()
		.rect_filled(pill, 4, design::palette(ui).text_strong);
}
/// Mention badge that pops in when `count` first becomes non-zero.
pub(super) fn rail_badge(ui: &egui::Ui, id: egui::Id, rect: egui::Rect, count: u32, ring: Color32) {
	if !ui.is_rect_visible(rect) {
		return;
	}
	let shown = ui.ctx().animate_bool_with_time_and_easing(
		id.with("rail-badge"),
		count > 0,
		rail_motion(ui) * 1.5,
		egui::emath::easing::back_out,
	);
	if count == 0 || shown <= 0.0 {
		return;
	}
	badge_scaled(
		ui,
		rect.right_bottom() - egui::vec2(8.0, 8.0),
		count,
		ring,
		shown,
	);
}
/// Green speaker badge on the rail avatar of the conversation you are calling in.
fn call_badge(ui: &egui::Ui, rect: egui::Rect) {
	speaker_badge(ui, rect, design::palette(ui).positive, Color32::WHITE);
}
/// Speaker badge on a server icon: green for your own call, neutral when others are in voice.
pub(super) fn voice_badge(ui: &egui::Ui, rect: egui::Rect, own_call: bool) {
	if !ui.is_rect_visible(rect) {
		return;
	}
	let colors = design::palette(ui);
	if own_call {
		call_badge(ui, rect);
	} else {
		speaker_badge(ui, rect, colors.raised, colors.text_strong);
	}
}
fn speaker_badge(ui: &egui::Ui, rect: egui::Rect, fill: Color32, glyph: Color32) {
	// Mirrors the mention badge's geometry at the top corner so the two line up.
	let center = rect.right_top() + egui::vec2(-8.0, 8.0);
	ui.painter()
		.circle_filled(center, 11.0, design::window_palette(ui).base);
	ui.painter().circle_filled(center, 9.0, fill);
	crate::icons::paint(
		ui.painter(),
		crate::icons::Icon::Speaker,
		egui::Rect::from_center_size(center, egui::Vec2::splat(11.0)),
		glyph,
	);
}
fn indicator(ui: &egui::Ui, id: egui::Id, response: &egui::Response, unread: bool, count: u32) {
	let hovered = response.hovered() || response.has_focus();
	rail_indicator(ui, id, response.rect, false, hovered, unread);
	rail_badge(ui, id, response.rect, count, design::palette(ui).base);
}
impl MessagingUi {
	pub fn viewing_latest(&self, channel: Id) -> bool {
		self.timeline.viewing_latest(channel)
	}

	/// The rail's add-a-server tile: a rounded square with a plus that opens the native
	/// join/create-server flow. The server rail and the plugin interface dock share it, each
	/// at its own tile size.
	pub(super) fn add_server_tile(&mut self, ui: &mut egui::Ui, state: &State, size: f32) {
		let colors = design::palette(ui);
		let (rect, response) =
			ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::click());
		let hovered = response.hovered() || response.has_focus();
		ui.painter().rect_filled(
			rect,
			(size * 0.35) as u8,
			if hovered {
				colors.accent
			} else {
				design::glass(ui, colors.raised).0
			},
		);
		crate::icons::paint(
			ui.painter(),
			crate::icons::Icon::Plus,
			rect.shrink(size * 0.25),
			if hovered {
				colors.accent_text
			} else {
				colors.text
			},
		);
		let name = crate::i18n::translate("notifications-notification-rail-add-a-server");
		response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name.clone()));
		design::rail_name(&response, name);
		if response.clicked() {
			self.join_server.open_picker(state.generation);
		}
	}

	/// Draws the server rail: the Home button with its request badge, direct conversations with
	/// unread messages, and servers and folders with their badges.
	/// Leaves the open server for direct messages, as the rail's home tile does.
	pub(super) fn open_home(&mut self, state: &mut State, commands: &mut Vec<Command>) {
		self.guild = None;
		if let Some(command) = state.open_messages() {
			commands.push(command);
		}
		self.search.open = false;
	}

	/// The home tile beside the server name while the rail is hidden. Its right-click menu
	/// marks everything read, like the tile's.
	pub(super) fn home_button(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
		on_banner: bool,
	) {
		let colors = design::palette(ui);
		let (rect, response) =
			ui.allocate_exact_size(egui::Vec2::splat(28.0), egui::Sense::click());
		let lit = response.hovered() || response.has_focus();
		if lit {
			let fill = if on_banner {
				egui::Color32::from_black_alpha(96)
			} else {
				colors.hover
			};
			ui.painter().rect_filled(rect, 6.0, fill);
		}
		let color = match (on_banner, lit) {
			(true, _) => egui::Color32::WHITE,
			(false, true) => colors.text_strong,
			(false, false) => colors.muted,
		};
		crate::icons::paint(
			ui.painter(),
			crate::icons::Icon::Serein,
			egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(18.0)),
			color,
		);
		let label = crate::i18n::translate("direct-messages");
		response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label.clone()));
		let response = response.on_hover_text(&label);
		crate::menu::show(egui::Popup::context_menu(&response), |ui| {
			self.server_menu.all_read_item(ui, state);
		});
		if response.clicked() {
			self.open_home(state, commands);
		}
	}

	pub(super) fn notification_rail(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		let mut selected = None;
		self.rail_cache.sync(state);
		egui::Panel::left("guilds")
			.resizable(false)
			.exact_size(RAIL_WIDTH)
			.show_separator_line(false)
			.frame(
				egui::Frame::new()
					.fill(design::section_surface(
						ui,
						design::window_palette(ui).base,
						design::ImageSection::ServerList,
					))
					.inner_margin(egui::Margin {
						left: RAIL_MARGIN,
						right: RAIL_MARGIN,
						top: if self.shows_title_bar() {
							4
						} else {
							RAIL_MARGIN
						},
						bottom: 8,
					}),
			)
			.show(ui, |ui| {
				// Discord stacks rail tiles 8 points apart.
				ui.spacing_mut().item_spacing.y = 8.0;
				let home = self.guild.is_none();
				let (rect, response) =
					ui.allocate_exact_size(egui::Vec2::splat(RAIL_TILE), egui::Sense::click());
				let hovered = response.hovered() || response.has_focus();
				// Rests rounder and morphs to the squircle when hovered or selected.
				let lit = ui.ctx().animate_bool_with_time_and_easing(
					response.id.with("rail-morph"),
					home || hovered,
					rail_motion(ui),
					egui::emath::easing::cubic_out,
				);
				let radius = egui::lerp(16.0..=11.0, lit).round() as u8;
				ui.painter().rect_filled(
					rect,
					radius,
					design::glass(ui, colors.raised)
						.0
						.lerp_to_gamma(colors.accent, lit),
				);
				crate::icons::paint(
					ui.painter(),
					crate::icons::Icon::Serein,
					rect.shrink(9.0),
					colors.text.lerp_to_gamma(colors.accent_text, lit),
				);
				rail_indicator(ui, response.id, rect, home, hovered, false);
				let (friends, messages) = if crate::interface_tweaks::on(
					ui.ctx(),
					extensions::InterfaceTweak::HiddenRequestCounts,
				) {
					// The tooltip and accessible name omit the counts with the badge.
					(0, 0)
				} else {
					state.home_request_parts()
				};
				rail_badge(
					ui,
					response.id,
					rect,
					friends.saturating_add(messages),
					design::window_palette(ui).base,
				);
				let label = home_request_label(friends, messages);
				response.widget_info(|| {
					egui::WidgetInfo::selected(egui::Role::Button, true, home, label.clone())
				});
				design::rail_name(&response, &label);
				crate::menu::show(egui::Popup::context_menu(&response), |ui| {
					self.server_menu.all_read_item(ui, state);
				});
				if response.clicked() {
					self.open_home(state, commands);
				}
				self.scroll
					.attach(
						ui,
						"guild-list",
						egui::ScrollArea::vertical().scroll_bar_visibility(
							egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
						),
					)
					.show(ui, |ui| {
						ui.spacing_mut().item_spacing.y = 8.0;
						// Your own call keeps its conversation on the rail, like Discord's.
						let call = direct_call(state);
						// Copy one ID at a time so row actions can borrow the UI without cloning the cache.
						for index in 0..self.rail_cache.direct.len() {
							let Some(channel) = state.channel(self.rail_cache.direct[index]) else {
								continue;
							};
							let in_call = Some(channel.id) == call;
							// The conversation read at its live edge in a focused window is
							// acknowledged this frame. Listing it until that ACK returns would
							// flash its avatar on every incoming message. An open settings
							// dialog disables this `ui` and the timeline's, which stops that read.
							if !in_call
								&& Some(channel.id) == state.selected
								&& ui.is_enabled()
								&& ui.input(|i| i.focused)
								&& self.timeline.reads_arrivals(channel.id)
							{
								continue;
							}
							let response = if channel.kind == 3 {
								self.avatars
									.show_group_rail(ui, channel, RAIL_AVATAR, state.demo)
							} else if let Some(user) = channel.recipients.first() {
								self.avatars.show_rail(ui, user, RAIL_AVATAR, state.demo)
							} else {
								let (rect, response) = ui.allocate_exact_size(
									egui::Vec2::splat(RAIL_AVATAR),
									egui::Sense::click(),
								);
								design::paint_avatar(ui, &channel.name, RAIL_AVATAR, rect);
								response
							};
							if channel.kind == 1
								&& let Some(user) = channel.recipients.first()
							{
								crate::user_menu::show(
									&response,
									state,
									user,
									crate::user_menu::Place::Conversation(channel.id),
									&mut self.profile,
									&mut self.user_action,
								);
							}
							let (unread, count) = row_activity(state, channel, true);
							// Keyed by channel: auto ids shift as unread conversations come and go.
							let id = ui.scope_id().with(("rail-direct", channel.id));
							indicator(ui, id, &response, unread, count);
							if in_call {
								call_badge(ui, response.rect);
							}
							response.widget_info(|| {
								egui::WidgetInfo::labeled(
									egui::Role::Button,
									true,
									format!(
										"{} {}{}, {} {}",
										crate::i18n::translate(
											"notifications-notification-rail-open"
										),
										channel.name,
										if in_call {
											crate::i18n::translate(
												"notifications-notification-rail-in-a-call",
											)
										} else if unread {
											crate::i18n::translate(
												"notifications-notification-rail-unread",
											)
										} else {
											String::new()
										},
										count,
										crate::i18n::translate(
											"notifications-notification-rail-notifications"
										)
									),
								)
							});
							design::rail_name(&response, &channel.name);
							self.preload.conversation(&response, || Some(channel.id));
							if response.clicked() {
								self.guild = None;
								selected = Some(channel.id);
							}
						}
						let (line, _) = ui
							.allocate_exact_size(egui::vec2(RAIL_TILE, 2.0), egui::Sense::hover());
						ui.painter().rect_filled(
							egui::Rect::from_center_size(line.center(), egui::vec2(27.0, 2.0)),
							1,
							design::glass(ui, colors.raised).0,
						);
						self.server_folders(ui, state, commands);
						self.add_server_tile(ui, state, RAIL_TILE);
					});
			});
		if let Some(id) = selected
			&& let Some(command) = state.select(id)
		{
			commands.push(command);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use client_core::{Envelope, Event, read_state};

	fn apply(state: &mut State, event: Event) {
		state.apply(Envelope {
			generation: state.generation,
			event,
		});
	}

	#[test]
	fn home_rail_opens_friends_from_a_guild_channel() {
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
		let mut view = MessagingUi {
			guild: state
				.selected
				.and_then(|id| state.channel(id))
				.and_then(|channel| channel.guild),
			..Default::default()
		};
		view.search.open = true;
		let mut frame = |events| {
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(800.0, 700.0),
					)),
					events,
					..Default::default()
				},
				|ui| view.notification_rail(ui, &mut state, &mut vec![]),
			);
			output.drop_without_applying_deltas();
		};
		frame(vec![]);
		for pressed in [true, false] {
			frame(vec![
				egui::Event::PointerMoved(egui::pos2(34.0, 27.0)),
				egui::Event::PointerButton {
					pos: egui::pos2(34.0, 27.0),
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: egui::Modifiers::NONE,
				},
			]);
		}
		assert_eq!(view.guild, None);
		assert_eq!(state.selected, None);
		assert!(!view.search.open);
	}

	/// The open DM is acknowledged while read at its live edge, so it never flashes on the
	/// rail while that acknowledgement is in flight (#1200).
	#[test]
	fn rail_omits_the_direct_conversation_read_at_its_live_edge() {
		let mut state = test_support::notification_demo_state();
		state.selected = Some(Id(22));
		let name = state.channel(Id(22)).unwrap().name.clone();
		let ctx = egui::Context::default();
		ctx.enable_accesskit();
		let mut view = MessagingUi::default();
		// `enabled: false` draws the rail as an open settings dialog leaves it.
		let listed = |view: &mut MessagingUi, state: &mut State, focused: bool, enabled: bool| {
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(800.0, 700.0),
					)),
					focused,
					..Default::default()
				},
				|ui| {
					if !enabled {
						ui.disable();
					}
					view.notification_rail(ui, state, &mut vec![]);
				},
			);
			let listed = output
				.platform_output
				.accesskit_update
				.iter()
				.flat_map(|update| update.nodes.iter())
				.filter_map(|(_, node)| node.label())
				.any(|label| label.contains(&name));
			output.drop_without_applying_deltas();
			listed
		};
		assert!(
			listed(&mut view, &mut state, true, true),
			"scrolled away from the latest message, the unread DM stays listed"
		);
		view.timeline.read_at_live_edge(Id(22), false);
		assert!(!listed(&mut view, &mut state, true, true));
		assert!(
			listed(&mut view, &mut state, false, true),
			"an unfocused window does not acknowledge, so the DM stays listed"
		);
		assert!(
			listed(&mut view, &mut state, true, false),
			"an open settings dialog stops the read, so the DM stays listed"
		);
		view.timeline.read_at_live_edge(Id(22), true);
		assert!(
			listed(&mut view, &mut state, true, true),
			"a held read keeps its unread section, so the DM stays listed"
		);
	}

	/// Checks that the hidden-request-counts tweak removes the request count from the Home
	/// button and the Friends Pending tab.
	#[test]
	fn hidden_request_counts_tweak_clears_home_and_pending_badges() {
		let mut state = test_support::notification_demo_state();
		assert_eq!(state.home_request_parts(), (2, 1));
		let pending = state
			.pending_friends()
			.filter(|(_, _, incoming)| *incoming)
			.count();
		// Accessibility labels of the latest frame, which also carry the Home tooltip text.
		let labels = std::cell::RefCell::new(Vec::<String>::new());
		let drawn = |state: &mut State, hidden: bool| {
			let ctx = egui::Context::default();
			ctx.enable_accesskit();
			let mut view = MessagingUi::default();
			if hidden {
				view.set_interface_tweaks([extensions::InterfaceTweak::HiddenRequestCounts].into());
			}
			let mut texts = Vec::new();
			for _ in 0..2 {
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(1200.0, 800.0),
						)),
						..Default::default()
					},
					|ui| {
						view.show(ui, state);
					},
				);
				texts.clear();
				let mut stack: Vec<_> =
					output.shapes.iter().map(|clipped| &clipped.shape).collect();
				while let Some(shape) = stack.pop() {
					match shape {
						egui::Shape::Text(text) => texts.push((
							text.galley.text().to_owned(),
							egui::Rect::from_min_size(text.pos, text.galley.size()),
						)),
						egui::Shape::Vec(shapes) => stack.extend(shapes),
						_ => {}
					}
				}
				*labels.borrow_mut() = output
					.platform_output
					.accesskit_update
					.as_ref()
					.map(|update| {
						update
							.nodes
							.iter()
							.filter_map(|(_, node)| node.label().map(str::to_owned))
							.collect()
					})
					.unwrap_or_default();
				output.drop_without_applying_deltas();
			}
			texts
		};
		// The Home button's badge is the rail's only "3"; its vertical position depends on the
		// platform's title bar, so the check counts rail badges rather than placing one.
		let rail_threes = |texts: &[(String, egui::Rect)]| {
			texts
				.iter()
				.filter(|(text, rect)| text == "3" && rect.center().x < RAIL_WIDTH)
				.count()
		};
		let shown = rail_threes(&drawn(&mut state, false));
		assert_eq!(shown, 1, "Home shows 3 requests");
		let hidden = rail_threes(&drawn(&mut state, true));
		assert_eq!(hidden, 0, "Home hides the request count");
		// The Home button's accessible name and tooltip leave the counts out with the badge.
		let counted = home_request_label(2, 1);
		let plain = home_request_label(0, 0);
		assert_ne!(counted, plain);
		drawn(&mut state, false);
		assert!(
			labels.borrow().contains(&counted),
			"Home names its requests"
		);
		drawn(&mut state, true);
		assert!(labels.borrow().contains(&plain), "{:?}", labels.borrow());
		assert!(
			!labels.borrow().contains(&counted),
			"Home omits its requests"
		);
		// Friends view: the Pending tab carries the incoming count only without the tweak.
		state.open_messages();
		let label = pending.to_string();
		let tab = |texts: &[(String, egui::Rect)]| {
			let pending_tab = texts
				.iter()
				.find(|(text, _)| text == &crate::i18n::translate("friends-pending"))
				.map(|(_, rect)| *rect)
				.expect("Pending tab drawn");
			texts.iter().any(|(text, rect)| {
				*text == label
					&& (rect.center().y - pending_tab.center().y).abs() < 8.0
					&& rect.left() > pending_tab.left()
					&& rect.left() < pending_tab.right() + 40.0
			})
		};
		assert!(tab(&drawn(&mut state, false)), "Pending shows its count");
		assert!(!tab(&drawn(&mut state, true)), "Pending hides its count");
		// The message-request group in the conversation list keeps its count off as well.
		let heading = crate::i18n::translate("message-requests-title");
		let group = |texts: &[(String, egui::Rect)]| {
			let row = texts
				.iter()
				.find(|(text, _)| text.eq_ignore_ascii_case(&heading))
				.map(|(_, rect)| *rect)
				.expect("message requests group drawn");
			texts
				.iter()
				.any(|(text, rect)| text == "1" && (rect.center().y - row.center().y).abs() < 12.0)
		};
		assert!(
			group(&drawn(&mut state, false)),
			"request group shows its count"
		);
		assert!(
			!group(&drawn(&mut state, true)),
			"request group hides its count"
		);
	}

	/// Badges read only for the servers that received messages match a pass over every server.
	#[test]
	fn rail_cache_catches_up_on_messages_like_a_full_pass() {
		let mut state = test_support::notification_demo_state();
		let me = state.user.clone().unwrap();
		let channels: Vec<Id> = state
			.channels
			.iter()
			.filter(|channel| !matches!(channel.kind, 2 | 4))
			.map(|channel| channel.id)
			.collect();
		let mut cache = RailCache::default();
		cache.sync(&state);
		let mut changed = false;
		for round in 0..3 {
			for (index, channel) in channels.iter().enumerate() {
				let id = (2_000_000_000_000 + (round * 100 + index) as u64) << 22;
				let mut message = test_support::message(id, *channel);
				if (index + round) % 2 == 0 {
					message.mentions = vec![me.clone()];
				}
				apply(&mut state, Event::Message(message));
				// Skipping a pass now and then leaves several servers to catch up on.
				if index % 3 != 0 {
					let before = cache.guild_badges.clone();
					cache.sync(&state);
					changed |= before != cache.guild_badges;
					let mut full = RailCache::default();
					full.sync(&state);
					assert_eq!(cache.guild_badges, full.guild_badges);
					assert_eq!(cache.direct, full.direct);
				}
			}
		}
		assert!(changed, "the messages must reach the badges");
		// Voice activity alone must not hold back the periodic pass that ends timed mutes.
		cache.scanned = 0;
		cache.voice_key = None;
		cache.sync(&state);
		assert_ne!(cache.scanned, 0);
	}

	#[test]
	fn rail_cache_reuses_idle_rows_and_tracks_unread_ack_permissions_and_removal() {
		let mut state = test_support::notification_demo_state();
		let mut cache = RailCache::default();
		assert!(cache.sync(&state));
		assert_eq!(
			state.channel_unread(state.channel(Id(27)).unwrap()),
			Some(true),
			"Threads omitted from known read-state start unread"
		);
		assert_eq!(&*cache.direct, &[Id(22)]);
		assert!(!cache.direct.contains(&Id(43)));
		assert_eq!(state.home_request_count(), 3);
		assert_eq!(state.home_request_parts(), (2, 1));
		let avery = state
			.pending_friends()
			.find(|(user, _, incoming)| *incoming && user.id == Id(8001))
			.map(|(user, _, _)| user.clone())
			.expect("demo incoming Avery");
		apply(
			&mut state,
			Event::ChannelCreated(model::Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				id: Id(44),
				guild: None,
				parent_id: None,
				position: 0,
				name: "Overlapping request (synthetic)".into(),
				kind: 1,
				recipients: vec![avery],
				last_message: None,
				icon: None,
				obfuscated: false,
				member_list_id: None,
				tags: None,
				message_count: None,
				owner: None,
			}),
		);
		apply(
			&mut state,
			Event::UserAction(client_core::user_actions::Event::MessageRequest {
				channel: Id(44),
				pending: true,
			}),
		);
		assert!(state.channel(Id(44)).is_some());
		assert_eq!(state.home_request_parts(), (2, 2));
		assert_eq!(state.home_request_count(), 4);
		let robin = state.friend(Id(1001)).cloned().expect("demo friend Robin");
		apply(
			&mut state,
			Event::ChannelCreated(model::Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				id: Id(45),
				guild: None,
				parent_id: None,
				position: 0,
				name: "Friend-flagged request (synthetic)".into(),
				kind: 1,
				recipients: vec![robin],
				last_message: None,
				icon: None,
				obfuscated: false,
				member_list_id: None,
				tags: None,
				message_count: None,
				owner: None,
			}),
		);
		apply(
			&mut state,
			Event::UserAction(client_core::user_actions::Event::MessageRequest {
				channel: Id(45),
				pending: true,
			}),
		);
		assert!(state.channel(Id(45)).is_some());
		assert_eq!(state.home_request_parts(), (2, 2));
		assert_eq!(state.home_request_count(), 4);
		assert!(cache.sync(&state));
		assert_eq!(cache.guild_badge(Id(10)), (true, 1));
		for _ in 0..10 {
			assert!(!cache.sync(&state));
		}
		let badges = cache.guild_badges.as_ptr();
		apply(
			&mut state,
			Event::Reactions(client_core::reactions::Event::Cleared {
				channel: Id(22),
				message: Id(1003),
				emoji: None,
			}),
		);
		assert!(!cache.sync(&state));
		assert_eq!(cache.guild_badges.as_ptr(), badges);
		state.revision += 1;
		assert!(cache.sync(&state));
		apply(
			&mut state,
			Event::ReadState(read_state::Event::Ack {
				channel: Id(22),
				message: Some(Id(1003)),
				manual: false,
				mention_count: Some(0),
				version: None,
			}),
		);
		assert!(cache.sync(&state));
		assert!(cache.direct.is_empty());
		apply(
			&mut state,
			Event::Message(test_support::message(1007, Id(22))),
		);
		assert!(cache.sync(&state));
		assert_eq!(&*cache.direct, &[Id(22)]);
		apply(
			&mut state,
			Event::Permissions(client_core::permissions::Event::UnavailableGuild(Id(10))),
		);
		assert!(cache.sync(&state));
		assert_eq!(cache.guild_badge(Id(10)), (false, 0));
		apply(&mut state, Event::Unavailable(Id(22)));
		assert!(cache.sync(&state));
		assert!(cache.direct.is_empty());
		state.logout();
		assert!(cache.sync(&state));
		assert!(cache.guild_badges.is_empty());

		{
			let mut state = test_support::demo_state();
			let template = state.channel(Id(22)).unwrap().clone();
			for id in 100..116 {
				apply(
					&mut state,
					Event::ChannelCreated(model::Channel {
						id: Id(id),
						last_message: Some(Id(200)),
						..template.clone()
					}),
				);
			}
			apply(
				&mut state,
				Event::ReadState(read_state::Event::Snapshot {
					partial: false,
					entries: Some(
						std::iter::once((Id(20), Some(Id(495)), 0))
							.chain((100..=115).map(|id| (Id(id), Some(Id(1)), 0)))
							.collect(),
					),
					version: Some(1),
				}),
			);
			let mut cache = RailCache::default();
			assert!(cache.sync(&state));
			assert!(!cache.direct.contains(&Id(43)));
			assert_eq!(
				&*cache.direct,
				&(101..=115).rev().map(Id).collect::<Vec<_>>()
			);
			// Exercise the local command preparation gate; no command is dispatched by this test.
			state.demo = false;
			let revision = state.revision;
			assert!(state.start_call(Id(22), false).is_some());
			assert_eq!(state.revision, revision);
			assert!(cache.sync(&state));
			assert_eq!(cache.direct.len(), 15);
			assert_eq!(cache.direct[0], Id(22));
			assert_eq!(cache.direct[14], Id(102));
			assert!(state.leave_call().is_some());
			assert_eq!(state.revision, revision);
			assert!(cache.sync(&state));
			assert_eq!(cache.direct[0], Id(115));
			assert_eq!(cache.direct[14], Id(101));
			// Session failure through a local completion must also retire unread visibility.
			state.folders_pending = true;
			state.apply_guild_folders(Err(client_core::auth::Failure::Expired));
			assert!(cache.sync(&state));
			assert!(cache.direct.is_empty());
			apply(&mut state, Event::Resumed);
			assert!(cache.sync(&state));
			assert_eq!(cache.direct.len(), 15);
		}
	}
}
