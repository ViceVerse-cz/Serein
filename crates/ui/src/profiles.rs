//! Compact profile popout anchored beside the clicked user, populated only from the selected
//! service profile and already retained presence.
use crate::{
	avatars::Avatars,
	design,
	icons::{self, Icon},
	markdown::FormatCache,
};
use client_core::{State, profile::ProfileView};
use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Stroke, UiBuilder, Vec2, pos2, vec2};
use model::{Id, User};

/// Voice presence follows the person across views, using only known, visible calls.
pub(crate) fn voice_users(state: &State) -> std::collections::BTreeSet<Id> {
	if !state.gateway_connected {
		return Default::default();
	}
	let mut users: std::collections::BTreeSet<_> = state
		.voice
		.roster
		.iter()
		.filter(|entry| {
			state.guilds.iter().any(|guild| guild.id == entry.guild)
				&& state.can_view(entry.channel)
		})
		.map(|entry| entry.participant.user)
		.collect();
	for (channel, participants) in state.voice.dm_call_participants() {
		if state.can_view(channel) {
			users.extend(participants.iter().map(|participant| participant.user));
		}
	}
	if let Some(call) = &state.voice.active
		&& call.guild.is_none()
		&& state.can_view(call.channel)
	{
		users.extend(call.participants.iter().map(|participant| participant.user));
	}
	users
}

/// Same rules as `voice_users` for one person; stops at the first match and allocates nothing,
/// so single-user callers do not scan the whole roster into a set each redraw.
pub(crate) fn user_in_voice(state: &State, user: Id) -> bool {
	state.gateway_connected
		&& (state.voice.roster.iter().any(|entry| {
			entry.participant.user == user
				&& state.guilds.iter().any(|guild| guild.id == entry.guild)
				&& state.can_view(entry.channel)
		}) || state
			.voice
			.dm_call_participants()
			.any(|(channel, participants)| {
				participants
					.iter()
					.any(|participant| participant.user == user)
					&& state.can_view(channel)
			})
			|| state.voice.active.as_ref().is_some_and(|call| {
				call.guild.is_none()
					&& call
						.participants
						.iter()
						.any(|participant| participant.user == user)
					&& state.can_view(call.channel)
			}))
}

/// The server voice channel someone is in, for the profile's "In voice" card.
pub(crate) struct VoiceSpot<'a> {
	pub(crate) guild: &'a model::Guild,
	pub(crate) channel: &'a model::Channel,
	/// The person's own roster entry first, then up to two others, for the avatar tile.
	pub(crate) shown: Vec<&'a client_core::voice::RosterEntry>,
	/// Everyone in the channel, the person included.
	pub(crate) count: usize,
	/// Why Join is disabled, ready to show; `None` when it is offered.
	pub(crate) blocked: Option<String>,
}

/// Where `user` is in voice, under the voice badge's visibility rules. Server channels only:
/// a private call is already offered from its own conversation. `calls_blocked` is the
/// session-wide reason no call can start, from [`ProfileSession::calls_blocked`].
pub(crate) fn voice_spot<'a>(
	state: &'a State,
	user: Id,
	calls_blocked: Option<&'static str>,
) -> Option<VoiceSpot<'a>> {
	if !state.gateway_connected {
		return None;
	}
	let own = state
		.voice
		.roster
		.iter()
		.find(|entry| entry.participant.user == user && state.can_view(entry.channel))?;
	let guild = state.guild(own.guild)?;
	let channel = state
		.channel(own.channel)
		.filter(|channel| channel.guild == Some(guild.id))?;
	let mut shown = vec![own];
	let mut count = 0;
	for entry in state
		.voice
		.roster
		.iter()
		.filter(|e| e.channel == own.channel)
	{
		count += 1;
		if shown.len() < 3 && entry.participant.user != user {
			shown.push(entry);
		}
	}
	Some(VoiceSpot {
		guild,
		channel,
		shown,
		count,
		blocked: join_blocked(state, channel.id, calls_blocked),
	})
}

/// The custom status as Discord's thought bubble: a small dot off the avatar, then a rounded
/// bubble of at most three lines, always below the banner. On the account's own card, hovering
/// it or focusing its controls offers edit and clear. Returns its bounds and any action picked.
fn status_bubble(
	ui: &egui::Ui,
	avatar: Rect,
	banner: Rect,
	theme: &Theme,
	text: &str,
	(full, own): (bool, bool),
) -> Option<(Rect, Option<Action>)> {
	let left = avatar.right() + 10.0;
	let room = banner.right() - PAD - left;
	if room < 60.0 {
		return None;
	}
	let width = room.min(if full { 240.0 } else { 190.0 });
	let mut job = egui::text::LayoutJob::single_section(
		text.to_owned(),
		egui::TextFormat::simple(egui::FontId::proportional(13.0), theme.text),
	);
	job.wrap = egui::text::TextWrapping {
		max_width: width - 28.0,
		max_rows: 3,
		break_anywhere: false,
		overflow_character: Some('…'),
	};
	let galley = ui.painter().layout_job(job);
	let size = galley.size() + vec2(28.0, 20.0);
	let bubble = Rect::from_min_size(
		pos2(left + 8.0, banner.bottom() + 8.0),
		vec2(size.x.max(48.0), size.y),
	);
	let fill = theme.card.lerp_to_gamma(Color32::BLACK, 0.3);
	let stroke = Stroke::new(1.0, theme.border);
	let painter = ui.painter();
	painter.circle(pos2(left + 1.0, bubble.top() - 1.0), 4.0, fill, stroke);
	painter.rect(bubble, 14, fill, stroke, egui::StrokeKind::Inside);
	painter.galley(bubble.min + vec2(14.0, 10.0), galley, theme.text);
	let id = egui::Id::unique(("profile-status-bubble", full));
	ui.interact(bubble, id, egui::Sense::hover())
		.on_hover_text(text);
	if !own {
		return Some((bubble, None));
	}
	// Discord's tools ride the bubble's top-right corner: pencil, then trash.
	const TOOL: f32 = 26.0;
	let tools = Rect::from_min_size(
		pos2(
			bubble.right() - 2.0 * TOOL - 10.0,
			bubble.top() - TOOL * 0.5,
		),
		vec2(2.0 * TOOL + 6.0, TOOL),
	);
	let pointer = ui.ctx().pointer_hover_pos();
	let near = pointer.is_some_and(|pos| bubble.contains(pos) || tools.expand(2.0).contains(pos));
	let controls = [
		(Icon::Pencil, "profiles-status-edit", Action::EditStatus),
		(Icon::Trash, "profiles-status-clear", Action::ClearStatus),
	];
	let responses: [_; 2] = std::array::from_fn(|index| {
		let rect = Rect::from_min_size(
			tools.min + vec2(3.0 + index as f32 * TOOL, 0.0),
			Vec2::splat(TOOL),
		);
		ui.interact(rect, id.with(("tool", index)), egui::Sense::click())
	});
	let visible = near || responses.iter().any(egui::Response::has_focus);
	if visible {
		painter.rect(tools, 8, fill, stroke, egui::StrokeKind::Inside);
	}
	let mut picked = None;
	for ((icon, label, action), response) in controls.into_iter().zip(responses) {
		if visible {
			let color = if response.hovered() || response.has_focus() {
				theme.text
			} else {
				theme.muted
			};
			icons::paint(painter, icon, response.rect.shrink(6.0), color);
			if response.has_focus() {
				painter.rect_stroke(
					response.rect.shrink(2.0),
					4,
					Stroke::new(1.0, theme.text),
					egui::StrokeKind::Inside,
				);
			}
		}
		let label = crate::i18n::translate(label);
		response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
		if response.on_hover_text(label).clicked() {
			picked = Some(action);
		}
	}
	Some((bubble, picked))
}

/// Prefix a status row with the shared voice badge, reserving room for its existing text.
pub(crate) fn voice_badge(ui: &mut egui::Ui, in_voice: bool, has_status: bool) {
	if !in_voice {
		return;
	}
	let colors = design::palette(ui);
	let label = crate::i18n::translate("member-in-voice");
	icons::inline(ui, Icon::Speaker, 12.0, colors.positive);
	let width = ui.available_width() * if has_status { 0.5 } else { 1.0 };
	ui.scope(|ui| {
		ui.set_max_width(width);
		ui.add(
			egui::Label::new(RichText::new(&label).size(12.0).color(colors.muted))
				.truncate()
				.selectable(false),
		)
		.on_hover_text(&label);
	});
	if has_status {
		ui.label(RichText::new("·").size(12.0).color(colors.muted));
	}
}

pub(crate) fn server_tag_width(ui: &egui::Ui, tag: Option<&model::ClanTag>) -> f32 {
	tag.map_or(0.0, |tag| {
		let text = ui.painter().layout_no_wrap(
			tag.tag.clone(),
			egui::FontId::proportional(10.0),
			design::palette(ui).text,
		);
		text.size().x + 8.0 + if tag.badge.is_some() { 13.0 } else { 0.0 }
	})
}

pub(crate) fn server_tag(
	ui: &mut egui::Ui,
	tag: &model::ClanTag,
	avatars: &mut Avatars,
	demo: bool,
) -> egui::Response {
	let colors = design::palette(ui);
	let mut frame = egui::Frame::new()
		.fill(colors.raised)
		.corner_radius(4)
		.inner_margin(egui::Margin::symmetric(4, 1))
		.begin(ui);
	{
		let ui = &mut frame.content_ui;
		ui.spacing_mut().item_spacing.x = 3.0;
		if tag.badge.is_some() {
			avatars.show_icon(ui, tag.badge_key(), 10.0, demo, "Server tag badge");
		}
		ui.add(egui::Label::new(RichText::new(&tag.tag).size(10.0).strong()).selectable(false));
	}
	let response = frame.allocate_space(ui).interact(egui::Sense::click());
	record_guild_tag_opener(ui, &response);
	if response.hovered() || response.has_focus() {
		frame.frame.fill = colors.hover;
	}
	frame.paint(ui);
	response.widget_info(|| {
		egui::WidgetInfo::labeled(
			egui::Role::Button,
			true,
			format!(
				"{} {}",
				crate::i18n::translate("profiles-server-tag-server-tag"),
				tag.tag
			),
		)
	});
	response
		.on_hover_cursor(egui::CursorIcon::PointingHand)
		.on_hover_text(crate::i18n::translate("guild-tag-click-hint"))
}

pub enum Action {
	Edit,
	EditServer(Id),
	Close,
	Retry,
	/// Open the anchored server tag info popout for a clicked guild tag.
	GuildTag {
		tag: model::ClanTag,
		anchor: Rect,
	},
	/// Explicitly submitted text from the profile footer; the DM may need creating first.
	SendMessage {
		user: User,
		content: String,
	},
	/// Open the DM from the profile footer without submitting its draft.
	OpenDirect(User),
	AddFriend(Id),
	RemoveFriend,
	AcceptFriend(Id),
	Profile(User),
	/// Open a mutual server picked from the card.
	Server(Id),
	/// Join the server voice channel shown in the card's "In voice" section.
	JoinVoice {
		guild: Id,
		channel: Id,
	},
	Avatar {
		media: model::EmbedMedia,
		points: f32,
		grid: crate::attachments::PixelGrid,
	},
	Banner(model::EmbedMedia),
	/// Shared user action picked from the card's overflow menu.
	Menu(crate::user_menu::Action),
	/// The account's badge order and hidden set, confirmed in the customize menu.
	SaveBadges(model::badges::BadgeSettings),
	/// The pencil on the account's own status bubble.
	EditStatus,
	/// The trash can on the account's own status bubble.
	ClearStatus,
	/// Start following this friend's Spotify track on the signed-in account's device.
	ListenAlong {
		user: Id,
		sync_id: String,
		started_at: Option<u64>,
		ends_at: Option<u64>,
	},
	/// Stop following the friend's Spotify track.
	StopListenAlong,
	/// Play or pause the signed-in account's own Spotify playback.
	SpotifyPlayPause {
		play: bool,
	},
	SpotifyNext,
	SpotifyPrevious,
}

impl Action {
	/// The Spotify request this action carries, if it is a playback action.
	pub(crate) fn spotify_request(self) -> Option<crate::SpotifyRequest> {
		Some(match self {
			Action::ListenAlong {
				user,
				sync_id,
				started_at,
				ends_at,
			} => crate::SpotifyRequest::ListenAlong {
				user,
				sync_id,
				started_at,
				ends_at,
			},
			Action::StopListenAlong => crate::SpotifyRequest::StopListenAlong,
			Action::SpotifyPlayPause { play } => {
				if play {
					crate::SpotifyRequest::Play
				} else {
					crate::SpotifyRequest::Pause
				}
			}
			Action::SpotifyNext => crate::SpotifyRequest::Next,
			Action::SpotifyPrevious => crate::SpotifyRequest::Previous,
			_ => return None,
		})
	}
}

/// Shared Rich Presence card for member profiles and the account preview.
pub(crate) fn activity_card(
	ui: &mut egui::Ui,
	activity: &model::RichActivity,
	avatars: &mut Avatars,
	demo: bool,
	(fill, muted): (Color32, Color32),
) {
	let spotify = is_spotify(activity);
	// Discord lays listening and watching out as media: "Listening to {app}", then the track
	// (details), artist (state), album (large_text) and a seek bar instead of a game timer.
	let media = matches!(activity.kind, 2 | 3);
	egui::Frame::new()
		.fill(fill)
		.corner_radius(RADIUS)
		.inner_margin(10)
		.show(ui, |ui| {
			ui.set_width(ui.available_width());
			// Like Discord, the overflow menu only appears while the card is hovered.
			let card_hovered = ui.response().contains_pointer();
			ui.horizontal(|ui| {
				let heading = if media {
					activity_summary(activity)
				} else {
					activity_verb(activity)
				};
				ui.add(
					egui::Label::new(design::semibold(ui, &heading, 12.0).color(muted)).truncate(),
				);
				if spotify {
					icons::inline(ui, Icon::Spotify, 14.0, muted);
				}
				ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
					// Keyboard focus and an open menu keep the button visible off-hover.
					let more_id = ui.next_auto_id();
					if !card_hovered
						&& !ui.memory(|memory| memory.has_focus(more_id))
						&& !egui::Popup::is_id_open(ui.ctx(), more_id.with("popup"))
					{
						ui.set_opacity(0.0);
					}
					let more = icons::button(
						ui,
						Icon::More,
						20.0,
						&crate::i18n::translate("profiles-activity-card-activity-options"),
					);
					egui::Popup::menu(&more).show(|ui| {
						if ui
							.button(crate::i18n::translate(
								"profiles-activity-card-copy-activity",
							))
							.clicked()
						{
							let mut text = activity_summary(activity);
							for line in [&activity.details, &activity.state].into_iter().flatten() {
								text.push('\n');
								text.push_str(line);
							}
							ui.copy_text(text);
							ui.close();
						}
					});
				});
			});
			ui.add_space(4.0);
			ui.horizontal_top(|ui| {
				ui.spacing_mut().item_spacing.x = 10.0;
				if let Some(image) = &activity.image {
					let mut artwork = avatars.show_icon(
						ui,
						Some(image.key()),
						64.0,
						demo,
						&format!("{} activity artwork", activity.name),
					);
					if let Some(caption) = &activity.large_text {
						artwork = artwork.on_hover_text(caption);
					}
					if let Some(badge) = &activity.small_image {
						let rect = Rect::from_center_size(
							artwork.rect.right_bottom() - Vec2::splat(6.0),
							Vec2::splat(24.0),
						);
						ui.painter().circle_filled(rect.center(), 14.0, fill);
						ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
							avatars.show_icon(ui, Some(badge.key()), 24.0, demo, "Activity badge");
						});
					}
				} else if spotify {
					icons::inline(ui, Icon::Spotify, 64.0, design::palette(ui).positive);
				}
				ui.vertical(|ui| {
					ui.set_width(ui.available_width());
					ui.spacing_mut().item_spacing.y = 2.0;
					let title = if media {
						activity.details.as_deref().unwrap_or(&activity.name)
					} else {
						&activity.name
					};
					ui.add(egui::Label::new(design::semibold(ui, title, 14.0)).truncate())
						.on_hover_text(title);
					for text in [
						activity.details.as_deref().filter(|_| !media),
						activity.state.as_deref(),
						activity.large_text.as_deref().filter(|_| media),
					]
					.into_iter()
					.flatten()
					{
						ui.add(
							egui::Label::new(RichText::new(text).size(12.0).color(muted))
								.truncate(),
						)
						.on_hover_text(text);
					}
					let now = std::time::SystemTime::now()
						.duration_since(std::time::UNIX_EPOCH)
						.unwrap_or_default()
						.as_millis() as u64;
					let playback = activity
						.started_at
						.zip(activity.ends_at)
						.filter(|(start, end)| media && end > start);
					if let Some((start, end)) = playback {
						let elapsed = now.saturating_sub(start).min(end - start);
						ui.horizontal(|ui| {
							ui.spacing_mut().item_spacing.x = 4.0;
							ui.label(
								RichText::new(playback_time(elapsed))
									.monospace()
									.size(12.0)
									.color(muted),
							);
							let total = RichText::new(playback_time(end - start))
								.monospace()
								.size(12.0)
								.color(muted);
							ui.with_layout(
								egui::Layout::right_to_left(egui::Align::Center),
								|ui| {
									ui.label(total);
									ui.add(
										egui::ProgressBar::new(
											elapsed as f32 / (end - start) as f32,
										)
										.desired_width(ui.available_width())
										.desired_height(4.0)
										.fill(muted),
									);
								},
							);
						});
					} else if let Some(elapsed) =
						activity_timer(activity.started_at, activity.ends_at, now)
					{
						let color = design::palette(ui).positive;
						ui.horizontal(|ui| {
							ui.spacing_mut().item_spacing.x = 4.0;
							icons::inline(
								ui,
								if spotify {
									Icon::Spotify
								} else {
									Icon::GameController
								},
								14.0,
								color,
							);
							ui.label(RichText::new(elapsed).monospace().size(12.0).color(color));
						});
					}
					if activity
						.ends_at
						.map_or(activity.started_at.is_some(), |end| end > now)
						&& ui.is_rect_visible(ui.min_rect())
					{
						ui.ctx()
							.request_repaint_after(std::time::Duration::from_secs(1));
					}
				});
			});
		});
}

/// Rich Presence stack: one activity gets the full card, the rest collapse to one-line rows
/// that swap in when clicked. The choice is keyed by activity name, not position.
pub(crate) fn activity_list(
	ui: &mut egui::Ui,
	id: egui::Id,
	activities: &[model::RichActivity],
	avatars: &mut Avatars,
	demo: bool,
	(fill, muted): (Color32, Color32),
) {
	let key = |activity: &model::RichActivity| egui::Id::unique((activity.kind, &activity.name));
	let chosen = ui.data(|data| data.get_temp::<egui::Id>(id));
	let main = chosen
		.and_then(|chosen| activities.iter().position(|a| key(a) == chosen))
		.unwrap_or(0);
	let Some(activity) = activities.get(main) else {
		return;
	};
	activity_card(ui, activity, avatars, demo, (fill, muted));
	for (index, activity) in activities.iter().enumerate() {
		if index != main && activity_row(ui, activity, avatars, demo, (fill, muted)).clicked() {
			ui.data_mut(|data| data.insert_temp(id, key(activity)));
		}
	}
}

/// Discord's "In voice" card: who is there, the channel and its server, and a Join button.
fn voice_card(
	ui: &mut egui::Ui,
	state: &State,
	user: &User,
	spot: &VoiceSpot,
	avatars: &mut Avatars,
	(theme, fill): (&Theme, Color32),
) -> Option<Action> {
	let mut action = None;
	egui::Frame::new()
		.fill(fill)
		.corner_radius(RADIUS)
		.inner_margin(10)
		.show(ui, |ui| {
			ui.set_width(ui.available_width());
			let heading = crate::i18n::translate("member-in-voice");
			ui.label(design::semibold(ui, heading, 12.0).color(theme.muted));
			ui.add_space(4.0);
			ui.horizontal_top(|ui| {
				ui.spacing_mut().item_spacing.x = 10.0;
				voice_tile(ui, state, user, spot, avatars, (theme, fill));
				ui.vertical(|ui| {
					ui.set_width(ui.available_width());
					ui.spacing_mut().item_spacing.y = 2.0;
					ui.horizontal(|ui| {
						ui.spacing_mut().item_spacing.x = 4.0;
						icons::inline(ui, Icon::Speaker, 14.0, theme.muted);
						let name = &spot.channel.name;
						ui.add(
							egui::Label::new(design::semibold(ui, name, 14.0).color(theme.text))
								.truncate(),
						)
						.on_hover_text(name);
					});
					let server = crate::i18n::translate_args(
						"profiles-in-voice-server",
						&[("server", spot.guild.name.as_str())],
					);
					ui.add(
						egui::Label::new(RichText::new(&server).size(12.0).color(theme.muted))
							.truncate(),
					)
					.on_hover_text(&server);
					ui.add_space(6.0);
					let blocked = spot.blocked.as_deref();
					let mut join = ui
						.add_enabled_ui(blocked.is_none(), |ui| join_button(ui, theme, fill))
						.inner;
					if let Some(reason) = blocked {
						join = join.on_disabled_hover_text(reason);
					}
					if join.clicked() {
						action = Some(Action::JoinVoice {
							guild: spot.guild.id,
							channel: spot.channel.id,
						});
					}
				});
			});
		});
	action
}

/// Why the card's Join is disabled, ready to show. It refuses whatever the join path refuses:
/// the session-wide reasons in `calls_blocked` (shown as the call buttons show them), any call
/// this device holds in that channel, failed ones included (those are dismissed from the call
/// card first), channels it cannot call and full rooms, in `MessagingUi::call_unavailable`'s
/// order.
pub(crate) fn join_blocked(
	state: &State,
	channel: Id,
	calls_blocked: Option<&'static str>,
) -> Option<String> {
	if let Some(reason) = calls_blocked {
		return Some(reason.to_owned());
	}
	let key = match state
		.voice
		.active
		.as_ref()
		.filter(|call| call.channel == channel)
	{
		Some(call) if call.phase == client_core::voice::Phase::Failed => {
			Some("profiles-in-voice-failed")
		}
		Some(_) => Some("profiles-in-voice-joined"),
		None => (!state.can_call(channel)).then_some("profiles-in-voice-unavailable"),
	};
	key.map(crate::i18n::translate)
		.or_else(|| state.call_full(channel).map(str::to_owned))
}

/// Up to three of the channel's people on a rounded tile, the profile's owner first. A larger
/// crowd gives its last place to a "+N" count; hovering the tile names who is shown.
fn voice_tile(
	ui: &mut egui::Ui,
	state: &State,
	user: &User,
	spot: &VoiceSpot,
	avatars: &mut Avatars,
	(theme, fill): (&Theme, Color32),
) {
	const TILE: f32 = 72.0;
	let (rect, response) = ui.allocate_exact_size(Vec2::splat(TILE), egui::Sense::hover());
	let crowd = spot.count > spot.shown.len();
	let drawn = if crowd { 2 } else { spot.shown.len() };
	fn person<'a>(
		state: &'a State,
		user: &'a User,
		entry: &'a client_core::voice::RosterEntry,
	) -> (Option<&'a User>, &'a str) {
		if entry.participant.user == user.id {
			(Some(user), state.user_display_name(user))
		} else {
			crate::voice::resolve_member(state, entry)
		}
	}
	if ui.is_rect_visible(rect) {
		let tile = fill.lerp_to_gamma(theme.text, 0.08);
		ui.painter().rect_filled(rect, 10, tile);
		let (size, places): (f32, &[(f32, f32)]) = match spot.shown.len() {
			// Centres at least an avatar apart, so faces never cover each other.
			1 => (40.0, &[(0.5, 0.5)]),
			2 => (30.0, &[(0.32, 0.32), (0.68, 0.68)]),
			_ => (28.0, &[(0.3, 0.3), (0.7, 0.47), (0.33, 0.72)]),
		};
		for (index, &(x, y)) in places.iter().enumerate() {
			let center = rect.min + vec2(x, y) * TILE;
			// A ring in the tile's colour separates overlapping avatars.
			ui.painter().circle_filled(center, size * 0.5 + 2.0, tile);
			if index >= drawn {
				ui.painter().circle_filled(center, size * 0.5, theme.chip);
				ui.painter().text(
					center,
					egui::Align2::CENTER_CENTER,
					format!("+{}", spot.count - drawn),
					egui::FontId::new(11.0, design::semibold_family(ui.ctx())),
					theme.text,
				);
				continue;
			}
			let place = Rect::from_center_size(center, Vec2::splat(size));
			match spot
				.shown
				.get(index)
				.and_then(|entry| person(state, user, entry).0)
			{
				Some(shown) => {
					// A child, not a scope: the tile already holds this space in the row.
					let mut child = ui.new_child(UiBuilder::new().max_rect(place));
					avatars.show_quiet(&mut child, shown, size, state.demo);
				}
				None => {
					ui.painter()
						.circle_filled(center, size * 0.5, theme.muted.gamma_multiply(0.5));
				}
			}
		}
	}
	response.on_hover_ui(|ui| {
		let mut names = spot.shown[..drawn]
			.iter()
			.map(|entry| person(state, user, entry).1)
			.collect::<Vec<_>>()
			.join(", ");
		if crowd {
			names.push_str(&format!(", +{}", spot.count - drawn));
		}
		ui.label(names);
	});
}

/// The card's Join button, filled from the card's own colours so profile themes keep contrast.
fn join_button(ui: &mut egui::Ui, theme: &Theme, fill: Color32) -> egui::Response {
	let label = crate::i18n::translate("profiles-in-voice-join");
	let galley = ui.painter().layout_no_wrap(
		label.clone(),
		egui::FontId::new(14.0, design::medium_family(ui.ctx())),
		theme.text,
	);
	let (rect, response) =
		ui.allocate_exact_size(vec2(galley.size().x + 32.0, 32.0), egui::Sense::click());
	let enabled = ui.is_enabled();
	let hot = enabled && (response.hovered() || response.has_focus());
	let painter = ui.painter();
	painter.rect_filled(
		rect,
		8,
		fill.lerp_to_gamma(theme.text, if hot { 0.2 } else { 0.12 }),
	);
	if response.has_focus() {
		painter.rect_stroke(
			rect.expand(2.0),
			10,
			Stroke::new(2.0, theme.text),
			egui::StrokeKind::Outside,
		);
	}
	painter.galley_with_override_text_color(
		rect.center() - galley.size() * 0.5,
		galley,
		if enabled {
			theme.text
		} else {
			theme.muted.gamma_multiply(0.6)
		},
	);
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
	if enabled {
		response.on_hover_cursor(egui::CursorIcon::PointingHand)
	} else {
		response
	}
}

fn activity_row(
	ui: &mut egui::Ui,
	activity: &model::RichActivity,
	avatars: &mut Avatars,
	demo: bool,
	(fill, muted): (Color32, Color32),
) -> egui::Response {
	let (rect, response) =
		ui.allocate_exact_size(vec2(ui.available_width(), 36.0), egui::Sense::click());
	let hot = response.hovered() || response.has_focus();
	response.widget_info(|| {
		egui::WidgetInfo::labeled(
			egui::Role::Button,
			true,
			format!(
				"{} {}",
				crate::i18n::translate("profiles-activity-row-show"),
				activity_summary(activity)
			),
		)
	});
	if !ui.is_rect_visible(rect) {
		return response.on_hover_cursor(egui::CursorIcon::PointingHand);
	}
	let colors = design::palette(ui);
	ui.painter().rect_filled(
		rect,
		8,
		if hot {
			design::mix(fill, colors.text, 0.06)
		} else {
			fill
		},
	);
	let icon = Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), Vec2::splat(24.0));
	if let Some(image) = &activity.image {
		let mut ui = ui.new_child(UiBuilder::new().max_rect(icon));
		avatars.show_icon(&mut ui, Some(image.key()), 24.0, demo, &activity.name);
	} else {
		let glyph = if is_spotify(activity) {
			Icon::Spotify
		} else {
			Icon::GameController
		};
		icons::paint(ui.painter(), glyph, icon.shrink(2.0), muted);
	}
	let chevron = Rect::from_center_size(
		pos2(rect.right() - 18.0, rect.center().y),
		Vec2::splat(16.0),
	);
	icons::paint(
		ui.painter(),
		Icon::ChevronDown,
		chevron,
		if hot { colors.text } else { muted },
	);
	let mut text = ui.new_child(
		UiBuilder::new()
			.max_rect(Rect::from_x_y_ranges(
				icon.right() + 8.0..=(chevron.left() - 6.0).max(icon.right() + 9.0),
				rect.y_range(),
			))
			.layout(egui::Layout::left_to_right(egui::Align::Center)),
	);
	text.spacing_mut().item_spacing.x = 6.0;
	let verb = activity_verb(activity);
	if !verb.is_empty() {
		text.add(egui::Label::new(RichText::new(verb).size(12.0).color(muted)).selectable(false));
	}
	text.add(
		egui::Label::new(design::semibold(ui, activity_title(activity), 13.0))
			.truncate()
			.selectable(false),
	);
	response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn activity_timer(start: Option<u64>, end: Option<u64>, now: u64) -> Option<String> {
	match end {
		Some(end) => {
			activity_elapsed(0, end.saturating_sub(now)).map(|time| format!("{time} remaining"))
		}
		None => start.and_then(|start| activity_elapsed(start, now)),
	}
}

/// Seek bar position: Discord pads minutes ("01:30"), hours only when needed.
fn playback_time(ms: u64) -> String {
	let seconds = ms / 1000;
	if seconds >= 3600 {
		format!(
			"{}:{:02}:{:02}",
			seconds / 3600,
			seconds / 60 % 60,
			seconds % 60
		)
	} else {
		format!("{:02}:{:02}", seconds / 60, seconds % 60)
	}
}

fn activity_elapsed(start: u64, now: u64) -> Option<String> {
	let seconds = now.checked_sub(start)? / 1000;
	Some(if seconds >= 3600 {
		format!(
			"{}:{:02}:{:02}",
			seconds / 3600,
			seconds / 60 % 60,
			seconds % 60
		)
	} else {
		format!("{}:{:02}", seconds / 60, seconds % 60)
	})
}

const WIDTH: f32 = 340.0;
const PAD: f32 = 12.0;
const AVATAR: f32 = 80.0;
/// Card-coloured ring separating the profile avatar from the banner.
const AVATAR_RING: f32 = 6.0;
const RADIUS: u8 = 12;
/// Diameter of the translucent action circles laid over the banner.
const CIRCLE: f32 = 32.0;
/// The centred "View Full Profile" card.
const FULL_WIDTH: f32 = 1000.0;
/// Tallest the full profile's columns grow; longer profiles scroll inside it.
const FULL_MAX_COLUMN: f32 = 640.0;
const FULL_AVATAR: f32 = 120.0;
const FULL_BANNER: f32 = 160.0;
/// Inset of the full profile's identity column; text, actions and the avatar share this edge.
const FULL_PAD: f32 = 28.0;
/// Height of the full profile's action row buttons.
const FULL_ACTION: f32 = 36.0;

/// Square secondary action beside the full profile's primary button.
fn square_action(ui: &mut egui::Ui, theme: &Theme, icon: Icon, label: &str) -> egui::Response {
	let label = crate::i18n::translate_if_key(label);
	let (rect, response) = ui.allocate_exact_size(Vec2::splat(FULL_ACTION), egui::Sense::click());
	let enabled = ui.is_enabled();
	let hot = enabled && (response.hovered() || response.has_focus());
	ui.painter()
		.rect_filled(rect, 8, if hot { theme.chip_hover } else { theme.chip });
	icons::paint(
		ui.painter(),
		icon,
		rect.shrink(9.0),
		if enabled {
			theme.text
		} else {
			theme.muted.gamma_multiply(0.6)
		},
	);
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
	response.on_hover_text(label)
}
/// Server tag chip beside the profile name or username.
fn clan_chip(
	ui: &mut egui::Ui,
	theme: &Theme,
	avatars: &mut Avatars,
	clan: &model::ClanTag,
	demo: bool,
) -> egui::Response {
	let mut frame = egui::Frame::new()
		.fill(theme.chip)
		.corner_radius(6)
		.inner_margin(egui::Margin::symmetric(6, 2))
		.begin(ui);
	{
		let ui = &mut frame.content_ui;
		ui.spacing_mut().item_spacing.x = 4.0;
		avatars.show_icon(ui, clan.badge_key(), 14.0, demo, "Server tag badge");
		ui.add(
			egui::Label::new(RichText::new(&clan.tag).size(12.0).strong())
				.selectable(false)
				.extend(),
		);
	}
	let response = frame.allocate_space(ui).interact(egui::Sense::click());
	record_guild_tag_opener(ui, &response);
	if response.hovered() || response.has_focus() {
		frame.frame.fill = theme.chip_hover;
	}
	frame.paint(ui);
	response.widget_info(|| {
		egui::WidgetInfo::labeled(
			egui::Role::Button,
			true,
			format!(
				"{} {}",
				crate::i18n::translate("profiles-show-server-tag"),
				clan.tag
			),
		)
	});
	response
		.on_hover_cursor(egui::CursorIcon::PointingHand)
		.on_hover_text(crate::i18n::translate("guild-tag-click-hint"))
}
/// Discord's official support request form. No supported in-app reporting API is used.
const REPORT_URL: &str = "https://support.discord.com/hc/en-us/requests/new";

/// Best known account username: a loaded or recently cached profile, then the relationship lists.
pub(crate) fn known_username(state: &State, user: Id) -> Option<String> {
	state
		.profile
		.as_ref()
		.and_then(|view| view.data.as_ref())
		.filter(|data| data.user.id == user && !data.username.is_empty())
		.or_else(|| {
			state
				.own_profile
				.data
				.as_ref()
				.filter(|data| data.user.id == user && !data.username.is_empty())
		})
		.or_else(|| {
			state
				.known_profile(user)
				.filter(|data| !data.username.is_empty())
		})
		.map(|data| data.username.clone())
		.or_else(|| state.friend_username(user).map(str::to_owned))
		.or_else(|| state.restricted_user(user).map(|(_, name, _)| name.clone()))
		.or_else(|| {
			state
				.pending_friends()
				// Requests without a valid profile carry a placeholder instead of a username.
				.find(|(person, name, _)| person.id == user && !name.starts_with("User ID: "))
				.map(|(_, name, _)| name.clone())
		})
}
/// Copies the account username, disabled until one is known.
pub(crate) fn copy_username_button(ui: &mut egui::Ui, state: &State, user: &User) {
	let username = known_username(state, user.id);
	if ui
		.add_enabled(
			username.is_some(),
			egui::Button::new(crate::i18n::translate("profiles-copy-username")),
		)
		.on_disabled_hover_text(crate::i18n::translate("profiles-username-unavailable"))
		.clicked()
		&& let Some(username) = username
	{
		ui.ctx().copy_text(username);
		ui.close();
	}
}
/// Ignore toggle backed by the account relationship; blocked users stay on Unblock instead.
pub(crate) fn ignore_button(
	ui: &mut egui::Ui,
	state: &State,
	user: &User,
	enabled: bool,
) -> Option<crate::user_menu::Action> {
	let ignored = state.user_ignored(user.id);
	let label = if ignored == Some(true) {
		"profiles-unignore"
	} else {
		"profiles-ignore"
	};
	let clicked = ui
		.add_enabled(
			enabled && ignored.is_some() && state.user_blocked(user.id) == Some(false),
			egui::Button::new(crate::i18n::translate(label)),
		)
		.on_hover_text(crate::i18n::translate("profiles-ignore-hint"))
		.clicked();
	if !clicked {
		return None;
	}
	ui.close();
	Some(crate::user_menu::Action::Ignore {
		user: user.id,
		ignored: ignored != Some(true),
	})
}
/// Opens Discord's support form in the browser and copies the user ID it asks for.
pub(crate) fn report_button(ui: &mut egui::Ui, user: &User) {
	let colors = design::palette(ui);
	if ui
		.button(
			RichText::new(crate::i18n::translate("profiles-report-user-profile"))
				.color(colors.danger),
		)
		.on_hover_text(crate::i18n::translate("profiles-report-hint"))
		.clicked()
	{
		ui.ctx().copy_text(user.id.to_string());
		ui.ctx().open_url(egui::OpenUrl::new_tab(REPORT_URL));
		ui.close();
	}
}

pub(crate) fn friend_target(state: &State, user: &User) -> bool {
	!user.webhook
		&& user.kind == model::AccountKind::Human
		&& state.user.as_ref().is_some_and(|own| own.id != user.id)
}
/// Whether the account may send relationship and moderation requests right now.
pub(crate) fn actions_enabled(state: &State) -> bool {
	!state.user_action_pending()
		&& (state.demo
			|| (state.gateway_connected
				&& state.auth == client_core::auth::AuthState::Authenticated))
}
/// Translucent round button over the banner; disabled circles still show their tooltip.
fn header_circle(ui: &mut egui::Ui, icon: Icon, label: &str, enabled: bool) -> egui::Response {
	let label = crate::i18n::translate_if_key(label);
	let (rect, response) = ui.allocate_exact_size(
		Vec2::splat(CIRCLE),
		if enabled {
			egui::Sense::click()
		} else {
			egui::Sense::hover()
		},
	);
	let lit = enabled && (response.hovered() || response.has_focus());
	ui.painter().circle_filled(
		rect.center(),
		CIRCLE * 0.5,
		if lit {
			Color32::from_black_alpha(200)
		} else {
			Color32::from_black_alpha(140)
		},
	);
	icons::paint(
		ui.painter(),
		icon,
		rect.shrink(8.0),
		if enabled {
			Color32::WHITE
		} else {
			Color32::from_white_alpha(120)
		},
	);
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
	response.on_hover_text(label)
}
/// Add-friend circle; hidden for blocked users, whose relationship lives in the overflow menu.
fn friend_button(ui: &mut egui::Ui, state: &State, user: &User, compact: bool) -> Option<Action> {
	if !friend_target(state, user) || state.user_blocked(user.id) != Some(false) {
		return None;
	}
	let friend = state.friends().any(|friend| friend.id == user.id);
	if friend && !compact {
		ui.label(RichText::new(crate::i18n::translate("friends")).strong());
		return None;
	}
	let request = state
		.pending_friends()
		.find(|(person, _, _)| person.id == user.id);
	let (icon, label, action) = if friend {
		(
			Icon::Check,
			"profiles-friend-action-remove",
			Some(Action::RemoveFriend),
		)
	} else if let Some((_, _, incoming)) = request {
		if *incoming {
			(
				Icon::AddPeople,
				"profiles-friend-action-accept",
				Some(Action::AcceptFriend(user.id)),
			)
		} else {
			(Icon::AddPeople, "profiles-friend-action-sent", None)
		}
	} else if !state.friends_known() || !state.friend_requests_known() {
		(Icon::AddPeople, "profiles-friend-action-loading", None)
	} else {
		(
			Icon::AddPeople,
			"friends-add",
			Some(Action::AddFriend(user.id)),
		)
	};
	let enabled = action.is_some()
		&& state.friends_known()
		&& state.friend_requests_known()
		&& actions_enabled(state);
	let response = if compact {
		header_circle(ui, icon, &crate::i18n::translate(label), enabled)
	} else {
		// Adding or accepting is the profile's one primary action; other states stay quiet.
		let colors = design::palette(ui);
		let primary = matches!(action, Some(Action::AddFriend(_) | Action::AcceptFriend(_)));
		let (fill, text) = if primary {
			(colors.accent, colors.accent_text)
		} else {
			(
				ui.visuals().widgets.inactive.weak_bg_fill,
				ui.visuals().text_color(),
			)
		};
		ui.add_enabled(
			enabled,
			egui::Button::new((
				icons::atom(icon, 18.0, text),
				RichText::new(crate::i18n::translate(label))
					.strong()
					.family(design::ink_family(ui, design::Weight::Medium, text, fill))
					.color(text),
			))
			.fill(fill)
			.stroke(Stroke::NONE)
			.corner_radius(8)
			.min_size(vec2(0.0, FULL_ACTION)),
		)
	};
	if response.clicked() { action } else { None }
}
/// Overflow menu behind the three-dots circle: webhook copy, notes, mute, block and friend removal.
fn more_menu(
	ui: &mut egui::Ui,
	state: &State,
	user: &User,
	dm_channel: Option<Id>,
	profile_guild: Option<Id>,
	full: &mut bool,
) -> Option<Action> {
	let colors = design::palette(ui);
	let mut action = None;
	ui.set_min_width(200.0);
	ui.spacing_mut().button_padding = vec2(8.0, 6.0);
	let own_profile = state.user.as_ref().is_some_and(|own| own.id == user.id);
	// The footer owns message composition, so the menu does not repeat it.
	if user.webhook
		&& ui
			.button(crate::i18n::translate("profiles-more-menu-copy-webhook-id"))
			.clicked()
	{
		ui.ctx().copy_text(user.id.to_string());
		ui.close();
	}
	if !user.webhook {
		if !*full
			&& ui
				.button(crate::i18n::translate("profiles-view-full-profile"))
				.clicked()
		{
			*full = true;
			ui.close();
		}
		copy_username_button(ui, state, user);
	}
	if user.webhook || own_profile {
		if own_profile {
			ui.separator();
			if let Some(guild) = profile_guild
				&& ui
					.button(crate::i18n::translate("profiles-show-edit-server-profile"))
					.clicked()
			{
				action = Some(Action::EditServer(guild));
				ui.close();
			}
			if ui
				.button(crate::i18n::translate(if profile_guild.is_some() {
					"profiles-more-menu-edit-main-profile"
				} else {
					"profiles-show-edit-profile"
				}))
				.clicked()
			{
				action = Some(Action::Edit);
				ui.close();
			}
		}
		if !user.webhook {
			ui.separator();
			copy_user_id_button(ui, user);
		}
		return action;
	}
	let enabled = actions_enabled(state);
	let friend = state.friends().any(|friend| friend.id == user.id);
	ui.separator();
	if ui
		.add_enabled(
			enabled,
			egui::Button::new(crate::i18n::translate("profiles-more-menu-add-note")),
		)
		.clicked()
	{
		action = Some(Action::Menu(crate::user_menu::Action::Note(user.clone())));
		ui.close();
	}
	if ui
		.add_enabled(
			enabled && friend,
			egui::Button::new(crate::i18n::translate_if_key(
				&(if state.friend_nickname(user.id).is_some() {
					crate::i18n::translate("profiles-more-menu-edit-friend-nickname")
				} else {
					crate::i18n::translate("profiles-more-menu-add-friend-nickname")
				}),
			)),
		)
		.on_disabled_hover_text(crate::i18n::translate(
			"profiles-more-menu-private-nicknames-are-available-for-confirmed-friends",
		))
		.clicked()
	{
		action = Some(Action::Menu(crate::user_menu::Action::Nickname(
			user.clone(),
		)));
		ui.close();
	}
	ui.separator();
	if let Some(channel) = dm_channel {
		let muted = state.dm_muted(channel) == Some(true);
		if ui
			.add_enabled(
				enabled,
				egui::Button::new(crate::i18n::translate_if_key(
					&(if muted {
						crate::i18n::translate("profiles-more-menu-unmute")
					} else {
						crate::i18n::translate("profiles-more-menu-mute")
					}),
				)),
			)
			.on_hover_text(crate::i18n::translate(
				"profiles-more-menu-mute-this-direct-message-s-notifications-until-you-unmute-it",
			))
			.clicked()
		{
			action = Some(Action::Menu(crate::user_menu::Action::Mute {
				channel,
				muted: !muted,
			}));
			ui.close();
		}
	} else {
		ui.add_enabled(
			false,
			egui::Button::new(crate::i18n::translate("profiles-more-menu-mute")),
		)
		.on_disabled_hover_text(crate::i18n::translate(
			"profiles-more-menu-no-open-direct-message-with-this-user",
		));
	}
	if friend
		&& ui
			.add_enabled(
				enabled,
				egui::Button::new(crate::i18n::translate("profiles-more-menu-remove-friend")),
			)
			.clicked()
	{
		action = Some(Action::RemoveFriend);
		ui.close();
	}
	ui.separator();
	if let Some(ignore) = ignore_button(ui, state, user, enabled) {
		action = Some(Action::Menu(ignore));
	}
	let blocked = state.user_blocked(user.id) == Some(true);
	if ui
		.add_enabled(
			enabled,
			egui::Button::new(
				RichText::new(crate::i18n::translate_if_key(
					&(if blocked {
						crate::i18n::translate("profiles-more-menu-unblock")
					} else {
						crate::i18n::translate("profiles-more-menu-block")
					}),
				))
				.color(colors.danger),
			),
		)
		.clicked()
	{
		action = Some(Action::Menu(crate::user_menu::Action::Block {
			user: user.id,
			blocked: !blocked,
		}));
		ui.close();
	}
	report_button(ui, user);
	ui.separator();
	copy_user_id_button(ui, user);
	action
}

fn copy_user_id_button(ui: &mut egui::Ui, user: &User) {
	if ui
		.button(crate::i18n::translate(
			"server-admin-member-menu-copy-user-id",
		))
		.clicked()
	{
		ui.ctx().copy_text(user.id.to_string());
		ui.close();
	}
}

impl crate::MessagingUi {
	pub(super) fn confirm_friend_removal(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		commands: &mut Vec<client_core::Command>,
	) {
		let Some((generation, user)) = &self.friend_removal else {
			return;
		};
		if *generation != state.generation || !state.friends().any(|friend| friend.id == user.id) {
			self.friend_removal = None;
			return;
		}
		let result = crate::dialog::Confirm::new(
			("remove-profile-friend", user.id),
			"profiles-remove-friend-title",
			crate::i18n::translate_args("profiles-remove-friend-message", &[("user", &user.name)]),
		)
		.danger()
		.confirm_label("profiles-more-menu-remove-friend")
		.enabled(
			!state.user_action_pending()
				&& state.friends_known()
				&& state.friend_requests_known()
				&& (state.demo
					|| (state.gateway_connected
						&& state.auth == client_core::auth::AuthState::Authenticated)),
		)
		.show(ctx);
		match result {
			Some(crate::dialog::Choice::Confirmed) => {
				if let Some(command) = state.remove_friend(user.id) {
					commands.push(command);
				}
				self.friend_removal = None;
			}
			Some(crate::dialog::Choice::Cancelled) => self.friend_removal = None,
			None => {}
		}
	}
}

pub fn presence_label(status: &str) -> String {
	crate::i18n::translate(match status {
		"online" => "status-online",
		"idle" => "status-idle",
		"dnd" => "status-dnd",
		"offline" => "status-offline",
		_ => "friends-presence-unavailable",
	})
}
pub(crate) fn presence_color(status: &str) -> Color32 {
	match status {
		"online" => Color32::from_rgb(35, 165, 89),
		"idle" => Color32::from_rgb(240, 178, 50),
		"dnd" => Color32::from_rgb(242, 63, 67),
		_ => Color32::from_rgb(128, 132, 142),
	}
}
/// Dot radius, ring width and centre. Banner avatars use a ~19 px dot tucked onto the avatar's
/// lower-right rim; list avatars keep a thin ring in the corner.
fn presence_badge_metrics(rect: Rect) -> (f32, f32, egui::Pos2) {
	let (radius, ring, inset) = if rect.width() >= AVATAR {
		(rect.width() * 0.12, 4.0, rect.width() * 0.15)
	} else {
		let radius = (rect.width() * 0.17).clamp(5.0, 10.0);
		(radius, 2.0, radius + 0.5)
	};
	(radius, ring, rect.right_bottom() - Vec2::splat(inset))
}
/// A simultaneous desktop session keeps the regular status dot.
fn shows_phone(status: &str, clients: model::ClientPlatforms) -> bool {
	clients.mobile && !clients.desktop && status == "online"
}
/// The phone stands taller than the status disc, centred a little above it.
fn phone_body(center: egui::Pos2, radius: f32) -> Rect {
	Rect::from_center_size(
		center - vec2(0.0, radius * 0.3),
		vec2(radius * 1.8, radius * 3.0),
	)
}
fn presence_badge_rect(rect: Rect, mobile: bool) -> Rect {
	let (radius, ring, center) = presence_badge_metrics(rect);
	let disc = Rect::from_center_size(center, Vec2::splat((radius + ring) * 2.0));
	if mobile {
		disc.union(phone_body(center, radius).expand(ring))
	} else {
		disc
	}
}
fn pointer_on_presence(
	status: Option<&str>,
	clients: model::ClientPlatforms,
	avatar: Rect,
	pointer: Option<egui::Pos2>,
) -> bool {
	status.is_some_and(|status| {
		pointer.is_some_and(|pos| {
			presence_badge_rect(avatar, shows_phone(status, clients)).contains(pos)
		})
	})
}
/// Discord sends no presence for an offline friend or DM recipient, so theirs reads offline
/// while the client knows it would have one. Anyone else without a presence shows none.
pub(crate) fn shown_status<'a>(
	state: &State,
	user: Id,
	status: Option<&'a str>,
) -> Option<&'a str> {
	status.or_else(|| state.absent_presence_offline(user).then_some("offline"))
}
pub(crate) fn presence_badge(
	ui: &mut egui::Ui,
	rect: Rect,
	status: &str,
	clients: model::ClientPlatforms,
	ring: Color32,
) {
	let (radius, ring_width, center) = presence_badge_metrics(rect);
	let mobile = shows_phone(status, clients);
	paint_status(
		ui.painter(),
		center,
		radius,
		status,
		mobile,
		(ring, ring_width),
	);
	ui.allocate_rect(presence_badge_rect(rect, mobile), egui::Sense::hover())
		.on_hover_text(presence_label(status));
}

/// One kind of client session a member can be active from, derived from the
/// `client_status` presence Discord already sent. The model has no separate
/// console flag, so a VR session is the fourth platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Platform {
	Desktop,
	Mobile,
	Web,
	Vr,
}

impl Platform {
	fn icon(self) -> icons::Icon {
		match self {
			Self::Desktop => icons::Icon::Television,
			Self::Mobile => icons::Icon::DeviceMobile,
			Self::Web => icons::Icon::Globe,
			Self::Vr => icons::Icon::GameController,
		}
	}

	fn label_key(self) -> &'static str {
		match self {
			Self::Desktop => "platform-desktop",
			Self::Mobile => "platform-mobile",
			Self::Web => "platform-web",
			Self::Vr => "platform-vr",
		}
	}
}

/// The platforms a user is active from under `status`, in display order. Only
/// online, idle and do-not-disturb read as active; anything else (including no
/// presence at all) shows no device, whatever flags arrived with it.
pub(crate) fn platforms(
	status: Option<&str>,
	clients: model::ClientPlatforms,
) -> [Option<Platform>; 4] {
	if !matches!(status, Some("online" | "idle" | "dnd")) {
		return [None; 4];
	}
	[
		clients.desktop.then_some(Platform::Desktop),
		clients.mobile.then_some(Platform::Mobile),
		clients.web.then_some(Platform::Web),
		clients.vr.then_some(Platform::Vr),
	]
}

/// Small muted device icons with tooltips, for member lists, the DM list and
/// message authors. No-op when the user has no active platform.
pub(crate) fn platform_badges(
	ui: &mut egui::Ui,
	status: Option<&str>,
	clients: model::ClientPlatforms,
) {
	let color = design::palette(ui).muted;
	for platform in platforms(status, clients).into_iter().flatten() {
		let (rect, response) =
			ui.allocate_exact_size(egui::Vec2::splat(16.0), egui::Sense::hover());
		icons::paint(ui.painter(), platform.icon(), rect, color);
		response.on_hover_text(crate::i18n::translate(platform.label_key()));
	}
}

/// Width the device icons will occupy (16 px each plus the row's item
/// spacing between them), for reserving trailing space beside a name so they
/// cannot be pushed into whatever follows the row. `spacing` is the row's
/// `item_spacing.x`: 5 px in the list rows, 8 px in message headers.
pub(crate) fn platform_badges_width(
	status: Option<&str>,
	clients: model::ClientPlatforms,
	spacing: f32,
) -> f32 {
	let count = platforms(status, clients).into_iter().flatten().count();
	count as f32 * 16.0 + count.saturating_sub(1) as f32 * spacing
}

/// `(online, total)` for a loaded member list, from the group counts Discord
/// already sent. The list's own total counts group-header rows (and only
/// equals a member count when no groups arrived), so it is never used here.
/// Both sides are `None` while no group counts are known, so callers omit
/// them rather than inventing figures.
pub(crate) fn member_counts(list: &model::MemberList) -> (Option<u64>, Option<u64>) {
	if list.groups.is_empty() {
		return (None, None);
	}
	let total = list
		.groups
		.iter()
		.fold(0u64, |sum, (_, count)| sum.saturating_add(*count));
	// Online members sit in the `online` group and in hoisted-role groups;
	// only the `offline` group is not online.
	let mut online: Option<u64> = None;
	for (id, count) in &list.groups {
		if id != "offline" {
			online = Some(online.unwrap_or(0).saturating_add(*count));
		}
	}
	(online, (total > 0).then_some(total))
}

/// A member's profile theme colors, unless a plain-profiles tweak hides them.
pub(crate) fn shown_theme_colors(
	ctx: &egui::Context,
	profile: &model::UserProfile,
) -> Option<[u32; 2]> {
	profile
		.theme_colors
		.filter(|_| !crate::interface_tweaks::on(ctx, extensions::InterfaceTweak::PlainProfiles))
}

/// Discord's typing badge: the status disc stretched leftward into a pill of the status
/// colour holding three dots that pulse in turn. A group has no status, so `None` is grey.
pub(crate) fn typing_badge(ui: &mut egui::Ui, rect: Rect, status: Option<&str>, ring: Color32) {
	let (radius, ring_width, center) = presence_badge_metrics(rect);
	let pill = Rect::from_min_max(
		pos2(center.x + radius - radius * 4.4, center.y - radius),
		pos2(center.x + radius, center.y + radius),
	);
	let painter = ui.painter();
	painter.rect_filled(pill.expand(ring_width), radius + ring_width, ring);
	painter.rect_filled(pill, radius, presence_color(status.unwrap_or("offline")));
	let time = ui.input(|input| input.time);
	let animate =
		!crate::interface_tweaks::on(ui.ctx(), extensions::InterfaceTweak::StaticTypingIndicator);
	for dot in 0..3 {
		// Each dot brightens a third of a 1.2 s cycle after the previous one.
		let phase = (time / 1.2 - f64::from(dot) / 3.0).rem_euclid(1.0);
		let pulse = if animate {
			(1.0 - (phase * std::f64::consts::TAU).cos()) as f32 / 2.0
		} else {
			1.0
		};
		painter.circle_filled(
			pos2(
				pill.center().x + (dot as f32 - 1.0) * radius * 1.15,
				pill.center().y,
			),
			radius * 0.34,
			Color32::WHITE.gamma_multiply(0.45 + 0.55 * pulse),
		);
	}
	// Animates only while someone is typing; indicators expire within ten seconds, so still
	// dots still need a slow frame to disappear on time.
	ui.ctx()
		.request_repaint_after(std::time::Duration::from_millis(if animate {
			50
		} else {
			1000
		}));
	ui.allocate_rect(pill.expand(ring_width), egui::Sense::hover())
		.on_hover_text(crate::i18n::translate("typing-badge-typing"));
}

/// Discord's status glyphs, each set in a surface-coloured `ring` around a `radius` disc: a
/// green disc online, a yellow crescent idle, a red disc with a bar for Do Not Disturb, a
/// grey ring offline or invisible, and a green phone for someone online from a phone.
pub(crate) fn paint_status(
	painter: &egui::Painter,
	center: egui::Pos2,
	radius: f32,
	status: &str,
	mobile: bool,
	(ring, ring_width): (Color32, f32),
) {
	let color = presence_color(status);
	if mobile {
		// Discord's phone: a 3:5 rounded body, a large screen and a round home button.
		let body = phone_body(center, radius);
		let (width, height) = (body.width(), body.height());
		let corner = width * 0.2;
		painter.rect_filled(body.expand(ring_width), corner + ring_width, ring);
		painter.rect_filled(body, corner, color);
		let screen = Rect::from_min_max(
			body.min + vec2(width * 0.15, height * 0.15),
			pos2(body.max.x - width * 0.15, body.min.y + height * 0.575),
		);
		painter.rect_filled(screen, 0.0, ring);
		painter.circle_filled(
			pos2(body.center().x, body.min.y + height * 0.825),
			height * 0.085,
			ring,
		);
		return;
	}
	painter.circle_filled(center, radius + ring_width, ring);
	painter.circle_filled(center, radius, color);
	match status {
		"idle" => {
			// The crescent: a disc of the ring colour bites the upper left.
			painter.circle_filled(center - Vec2::splat(radius * 0.45), radius * 0.72, ring);
		}
		"dnd" => {
			painter.rect_filled(
				Rect::from_center_size(center, vec2(radius * 1.25, radius * 0.5)),
				radius * 0.25,
				ring,
			);
		}
		"online" => {}
		// Offline and invisible are a hollow ring.
		_ => {
			painter.circle_filled(center, radius * 0.5, ring);
		}
	}
}
/// Keep known guild presence through range loads and reconnects; access loss clears the snapshot.
pub(crate) fn presence(
	state: &State,
	user: Id,
	guild: Option<Id>,
) -> (
	Option<&str>,
	Option<&str>,
	&[model::RichActivity],
	model::ClientPlatforms,
) {
	let remote = if let Some(member) = state
		.members
		.as_ref()
		.filter(|list| {
			guild.is_some()
				&& list.guild == guild
				&& list.freshness != model::Freshness::Unavailable
				&& (state.demo || state.can_view(list.channel))
		})
		.and_then(|list| {
			list.slots
				.iter()
				.flatten()
				.filter_map(|slot| match slot {
					model::MemberSlot::Person(m) => Some(m),
					_ => None,
				})
				.find(|member| member.user.id == user)
		}) {
		(
			member.status.as_deref(),
			member.custom_status.as_deref(),
			member.activities.as_slice(),
			member.clients,
		)
	} else {
		state.presence_for(user).map_or(
			(None, None, &[][..], model::ClientPlatforms::default()),
			|presence| {
				(
					presence.status.as_deref(),
					presence.custom_status.as_deref(),
					presence.activities.as_slice(),
					presence.clients,
				)
			},
		)
	};
	with_local_activity(state, user, remote)
}

pub(crate) fn member_presence<'a>(
	state: &'a State,
	member: &'a model::Member,
	guild: Option<Id>,
) -> (
	Option<&'a str>,
	Option<&'a str>,
	&'a [model::RichActivity],
	model::ClientPlatforms,
) {
	let remote = if guild.is_some()
		&& state.members.as_ref().is_some_and(|list| {
			list.guild == guild
				&& list.freshness != model::Freshness::Unavailable
				&& (state.demo || state.can_view(list.channel))
		}) {
		(
			member.status.as_deref(),
			member.custom_status.as_deref(),
			member.activities.as_slice(),
			member.clients,
		)
	} else {
		state.presence_for(member.user.id).map_or(
			(None, None, &[][..], model::ClientPlatforms::default()),
			|p| {
				(
					p.status.as_deref(),
					p.custom_status.as_deref(),
					p.activities.as_slice(),
					p.clients,
				)
			},
		)
	};
	with_local_activity(state, member.user.id, remote)
}

fn with_local_activity<'a>(
	state: &'a State,
	user: Id,
	remote: (
		Option<&'a str>,
		Option<&'a str>,
		&'a [model::RichActivity],
		model::ClientPlatforms,
	),
) -> (
	Option<&'a str>,
	Option<&'a str>,
	&'a [model::RichActivity],
	model::ClientPlatforms,
) {
	if state.user.as_ref().is_some_and(|own| own.id == user) && !state.local_activities().is_empty()
	{
		(remote.0, remote.1, state.local_activities(), remote.3)
	} else {
		remote
	}
}

pub(crate) fn is_spotify(activity: &model::RichActivity) -> bool {
	activity.kind == 2 && activity.name.eq_ignore_ascii_case("Spotify")
}

/// Whether a Spotify announcement's end time has passed; the worker would
/// reject it, so the card must not offer Listen Along for it.
fn announcement_ended(activity: &model::RichActivity) -> bool {
	activity.ends_at.is_some_and(|end| {
		let now_ms = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.map_or(0, |elapsed| {
				u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
			});
		end <= now_ms
	})
}

/// Whether Spotify actions draw on one profile, and the host-confirmed playback state
/// they reflect. Refreshed by the view before the card draws.
#[derive(Clone, Default)]
pub(crate) struct SpotifyControls {
	pub(crate) enabled: bool,
	pub(crate) busy: bool,
	pub(crate) listening: Option<Id>,
	pub(crate) own_playing: Option<bool>,
	pub(crate) own_title: Option<String>,
	pub(crate) own_artist: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Transport {
	Play,
	Pause,
	Next,
	Previous,
}

/// Transport glyphs drawn directly: the bundled atlas has no play, pause or skip cells
/// and these four shapes stay crisp at button size without growing it.
fn paint_transport(painter: &egui::Painter, glyph: Transport, rect: Rect, color: Color32) {
	let c = rect.center();
	let h = 6.5;
	let bar = |x: f32| Rect::from_center_size(pos2(x, c.y), vec2(3.0, 13.0));
	let polygon = |points: [Pos2; 3]| {
		painter.add(egui::Shape::convex_polygon(
			points.into_iter().collect(),
			color,
			Stroke::NONE,
		));
	};
	match glyph {
		Transport::Play => polygon([
			pos2(c.x - 4.5, c.y - h),
			pos2(c.x - 4.5, c.y + h),
			pos2(c.x + 6.5, c.y),
		]),
		Transport::Pause => {
			painter.rect_filled(bar(c.x - 4.0), 1.0, color);
			painter.rect_filled(bar(c.x + 4.0), 1.0, color);
		}
		Transport::Next => {
			polygon([
				pos2(c.x - 6.5, c.y - h),
				pos2(c.x - 6.5, c.y + h),
				pos2(c.x + 3.5, c.y),
			]);
			painter.rect_filled(bar(c.x + 6.0), 1.0, color);
		}
		Transport::Previous => {
			polygon([
				pos2(c.x + 6.5, c.y - h),
				pos2(c.x + 6.5, c.y + h),
				pos2(c.x - 3.5, c.y),
			]);
			painter.rect_filled(bar(c.x - 6.0), 1.0, color);
		}
	}
}

fn transport_button(ui: &mut egui::Ui, glyph: Transport, label: &str) -> egui::Response {
	let (rect, response) = ui.allocate_exact_size(vec2(30.0, 30.0), egui::Sense::click());
	let palette = design::palette(ui);
	if ui.is_enabled() && (response.hovered() || response.has_focus()) {
		ui.painter()
			.circle_filled(rect.center(), 15.0, palette.hover);
	}
	let color = if ui.is_enabled() {
		palette.text
	} else {
		palette.muted
	};
	paint_transport(ui.painter(), glyph, rect, color);
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
	response.on_hover_text(label)
}

/// Spotify actions under a profile's activity stack: Listen Along for a friend's
/// track, transport for the signed-in account's own playback. Draws nothing while
/// the opt-in is off or neither side has Spotify state to act on.
pub(crate) fn spotify_controls(
	ui: &mut egui::Ui,
	controls: &SpotifyControls,
	owner: Option<Id>,
	state: &State,
	activities: &[model::RichActivity],
) -> Option<Action> {
	if !controls.enabled {
		return None;
	}
	let owner = owner?;
	let mut action = None;
	if state.user.as_ref().is_some_and(|me| me.id == owner) {
		if controls.own_playing.is_none() && !activities.iter().any(is_spotify) {
			return None;
		}
		let playing = controls.own_playing.unwrap_or(true);
		ui.add_space(4.0);
		ui.add_enabled_ui(!controls.busy, |ui| {
			ui.horizontal(|ui| {
				ui.spacing_mut().item_spacing.x = 6.0;
				if transport_button(
					ui,
					Transport::Previous,
					&crate::i18n::translate("spotify-previous-track"),
				)
				.clicked()
				{
					action = Some(Action::SpotifyPrevious);
				}
				let (glyph, key) = if playing {
					(Transport::Pause, "spotify-pause")
				} else {
					(Transport::Play, "spotify-play")
				};
				if transport_button(ui, glyph, &crate::i18n::translate(key)).clicked() {
					action = Some(Action::SpotifyPlayPause { play: !playing });
				}
				if transport_button(
					ui,
					Transport::Next,
					&crate::i18n::translate("spotify-next-track"),
				)
				.clicked()
				{
					action = Some(Action::SpotifyNext);
				}
				if let Some(title) = &controls.own_title {
					let label = match controls.own_artist.as_deref() {
						Some(artist) if !artist.is_empty() => format!("{title} · {artist}"),
						_ => title.clone(),
					};
					ui.add(
						egui::Label::new(
							RichText::new(&label)
								.size(12.0)
								.color(design::palette(ui).muted),
						)
						.truncate(),
					)
					.on_hover_text(label);
				}
			});
		});
		return action;
	}
	ui.add_space(4.0);
	if controls.listening == Some(owner) {
		// Stop stays available even when this profile load shows no Spotify
		// activity for the followed friend (e.g. a guild row without one).
		let clicked = ui
			.add_enabled_ui(!controls.busy, |ui| {
				design::button(
					ui,
					"spotify-stop-listening-along",
					design::ButtonKind::Outline,
				)
			})
			.inner
			.clicked();
		if clicked {
			action = Some(Action::StopListenAlong);
		}
		return action;
	}
	let activity = activities.iter().find(|activity| {
		is_spotify(activity) && activity.sync_id.is_some() && !announcement_ended(activity)
	})?;
	let clicked = ui
		.add_enabled_ui(!controls.busy, |ui| {
			design::button(ui, "spotify-listen-along", design::ButtonKind::Outline)
		})
		.inner
		.clicked();
	if clicked {
		action = Some(Action::ListenAlong {
			user: owner,
			sync_id: activity.sync_id.clone().unwrap_or_default(),
			started_at: activity.started_at,
			ends_at: activity.ends_at,
		});
	}
	action
}

fn activity_verb(activity: &model::RichActivity) -> String {
	crate::i18n::translate_if_key(match activity.kind {
		0 => "profiles-activity-verb-playing",
		1 => "profiles-activity-verb-streaming",
		2 => "profiles-activity-verb-listening-to",
		3 => "profiles-activity-verb-watching",
		5 => "profiles-activity-verb-competing-in",
		_ => "profiles-activity-verb-activity",
	})
}

fn activity_summary(activity: &model::RichActivity) -> String {
	format!("{} {}", activity_verb(activity), activity.name)
}

fn activity_title(activity: &model::RichActivity) -> &str {
	if activity.kind == 2
		&& let Some(title) = activity
			.details
			.as_deref()
			.map(str::trim)
			.filter(|s| !s.is_empty())
	{
		return title;
	}
	&activity.name
}

pub(crate) fn subtitle(custom: Option<&str>, activities: &[model::RichActivity]) -> Option<String> {
	let Some(first) = activities.first() else {
		return custom.map(str::to_owned);
	};
	let song = activities.iter().find(|row| row.kind == 2);
	if let Some(song) = song {
		if let Some(game) = activities.iter().find(|row| row.kind == 0) {
			return Some(format!("{} · ♪ {}", game.name, activity_title(song)));
		}
		if first.kind == 2 && activity_title(song) != song.name {
			return Some(activity_title(song).to_owned());
		}
	}
	Some(activity_summary(first))
}

pub(crate) fn account_activities(state: &State) -> &[model::RichActivity] {
	let Some(user) = &state.user else { return &[] };
	if !state.local_activities().is_empty() {
		return state.local_activities();
	}
	if !state.gateway_connected && !state.demo {
		return &[];
	}
	let guild = state
		.selected
		.and_then(|id| state.channel(id))
		.and_then(|c| c.guild);
	presence(state, user.id, guild).2
}

fn rgb(value: u32) -> Color32 {
	Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}
fn luma(color: Color32) -> f32 {
	let [r, g, b, _] = color.to_array();
	(0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)) / 255.0
}
/// Card colors: the shared palette, or the profile theme when the account configured one.
pub(crate) struct Theme {
	pub(crate) gradient: Option<(Color32, Color32)>,
	pub(crate) text: Color32,
	pub(crate) muted: Color32,
	pub(crate) link: Color32,
	/// Translucent body panel laid over the gradient.
	pub(crate) panel: Color32,
	/// Chips and secondary buttons inside the panel.
	pub(crate) chip: Color32,
	pub(crate) chip_hover: Color32,
	pub(crate) border: Color32,
	pub(crate) divider: Color32,
	pub(crate) card: Color32,
}
impl Theme {
	pub(crate) fn new(colors: &design::Palette, theme: Option<[u32; 2]>) -> Self {
		match theme {
			Some([top, bottom]) => {
				let bright = Self::bright([top, bottom]);
				let (top, bottom) = (
					Self::overlaid(rgb(top), bright),
					Self::overlaid(rgb(bottom), bright),
				);
				let text = if bright {
					Color32::from_rgb(24, 27, 31)
				} else {
					Color32::from_rgb(242, 243, 245)
				};
				// Bound every channel so contrast also holds between gradient endpoints.
				let channel = |a: u8, b: u8| if bright { a.min(b) } else { a.max(b) };
				let background = Color32::from_rgb(
					channel(top.r(), bottom.r()),
					channel(top.g(), bottom.g()),
					channel(top.b(), bottom.b()),
				);
				let readable = |color: Color32| {
					let rgb = (u32::from(color.r()) << 16)
						| (u32::from(color.g()) << 8)
						| u32::from(color.b());
					design::role_name_color(rgb, background, text)
				};
				Self {
					gradient: Some((top, bottom)),
					text,
					muted: readable(if bright {
						Color32::from_rgb(70, 76, 84)
					} else {
						Color32::from_rgb(190, 195, 201)
					}),
					link: readable(if bright {
						Color32::from_rgb(0, 75, 160)
					} else {
						Color32::from_rgb(0, 176, 244)
					}),
					// The overlaid gradient already carries the contrast; the body only
					// separates itself slightly, as Discord's sections do.
					panel: if bright {
						Color32::from_white_alpha(40)
					} else {
						Color32::from_black_alpha(48)
					},
					chip: if bright {
						Color32::from_black_alpha(18)
					} else {
						Color32::from_white_alpha(20)
					},
					chip_hover: if bright {
						Color32::from_black_alpha(36)
					} else {
						Color32::from_white_alpha(40)
					},
					border: if bright {
						Color32::from_black_alpha(48)
					} else {
						Color32::from_white_alpha(32)
					},
					divider: if bright {
						Color32::from_black_alpha(30)
					} else {
						Color32::from_white_alpha(24)
					},
					card: top.lerp_to_gamma(bottom, 0.3),
				}
			}
			None => Self {
				gradient: None,
				text: colors.text,
				muted: colors.muted,
				link: colors.link,
				panel: colors.raised,
				chip: colors.hover,
				chip_hover: colors.selected,
				border: colors.border,
				divider: colors.border,
				card: colors.surface,
			},
		}
	}
	/// White over a bright theme takes dark text, black over a dark one takes light text.
	fn bright([top, bottom]: [u32; 2]) -> bool {
		(luma(rgb(top)) + luma(rgb(bottom))) * 0.5 > 0.5
	}
	/// Estimated 60% overlay from the reference colors: black for dark themes and white for
	/// light ones, so a profile reads as a tinted card rather than the raw picked colors.
	fn overlaid(color: Color32, bright: bool) -> Color32 {
		color.lerp_to_gamma(
			if bright {
				Color32::WHITE
			} else {
				Color32::BLACK
			},
			0.6,
		)
	}
	/// The banner of a themed profile without banner art: its overlaid top color.
	pub(crate) fn banner(theme: [u32; 2]) -> Color32 {
		Self::overlaid(rgb(theme[0]), Self::bright(theme))
	}
	pub(crate) fn background(&self, rect: Rect) -> egui::Shape {
		let radius = f32::from(RADIUS);
		let mut shapes = vec![
			egui::Shape::Rect(
				egui::epaint::Shadow {
					offset: [0, 8],
					blur: 24,
					spread: 0,
					color: Color32::from_black_alpha(140),
				}
				.as_shape(rect, RADIUS),
			),
			egui::Shape::rect_filled(rect, RADIUS, self.card),
		];
		if let Some((top, bottom)) = self.gradient {
			// Rounded caps in the end colors, with the flat gradient band between them, so the
			// corners stay round instead of being squared off by the mesh.
			shapes.push(egui::Shape::rect_filled(rect, RADIUS, top));
			// egui clamps corner radii to half the rectangle height. The gradient band
			// covers this cap's upper half, leaving the full-radius bottom corners.
			shapes.push(egui::Shape::rect_filled(
				Rect::from_min_max(
					pos2(rect.left(), rect.bottom() - 2.0 * radius),
					rect.right_bottom(),
				),
				CornerRadius {
					nw: 0,
					ne: 0,
					sw: RADIUS,
					se: RADIUS,
				},
				bottom,
			));
			let band = Rect::from_min_max(
				pos2(rect.left(), rect.top() + radius),
				pos2(rect.right(), rect.bottom() - radius),
			);
			let mut mesh = egui::Mesh::default();
			mesh.colored_vertex(band.left_top(), top);
			mesh.colored_vertex(band.right_top(), top);
			mesh.colored_vertex(band.left_bottom(), bottom);
			mesh.colored_vertex(band.right_bottom(), bottom);
			mesh.add_triangle(0, 1, 2);
			mesh.add_triangle(1, 3, 2);
			shapes.push(egui::Shape::mesh(mesh));
		}
		shapes.push(egui::Shape::rect_stroke(
			rect,
			RADIUS,
			Stroke::new(1.0, self.border),
			egui::StrokeKind::Inside,
		));
		egui::Shape::Vec(shapes)
	}
}
/// Section title; adds breathing room before every section after the first.
fn section(ui: &mut egui::Ui, theme: &Theme, count: &mut usize, text: &str, full: bool) {
	let text = crate::i18n::translate_if_key(text);
	if *count > 0 {
		ui.add_space(if full { 18.0 } else { 10.0 });
	}
	*count += 1;
	if full {
		ui.label(
			RichText::new(sentence(&text))
				.size(13.0)
				.strong()
				.color(theme.muted),
		);
		ui.add_space(4.0);
	} else {
		ui.label(RichText::new(text).size(12.0).strong().color(theme.muted));
		ui.add_space(2.0);
	}
}
/// Stand-ins for the sections every profile that is not private lists, laid out like [`section`]
/// and the row under it: Member Since with its date row and, when `note` is shown, the private
/// note. About Me, roles and connections depend on the profile, so they are not sketched.
fn pending_sections(ui: &mut egui::Ui, count: &mut usize, full: bool, note: bool) {
	let (gap, after_heading, heading, body) = if full {
		(18.0, 4.0, 13.0, 15.0)
	} else {
		(10.0, 2.0, 12.0, 13.0)
	};
	if *count > 0 {
		ui.add_space(gap);
	}
	let drawn = 1 + usize::from(note);
	*count += drawn;
	// Labels lay text out on whole-point rows.
	let (heading, body) = ui.fonts_mut(|fonts| {
		(
			fonts
				.row_height(&egui::FontId::proportional(heading))
				.round(),
			fonts.row_height(&egui::FontId::proportional(body)).round(),
		)
	});
	let spacing = ui.spacing().item_spacing.y;
	// The date row is a wrapped horizontal row, at least one control tall.
	let date = ui.spacing().interact_size.y.max(body);
	let section = heading + spacing + after_heading;
	let note_height = if note {
		spacing + gap + section + body
	} else {
		0.0
	};
	let height = section + date + note_height;
	crate::skeleton::custom(
		ui,
		&crate::i18n::translate("profiles-show-loading-profile"),
		vec2(ui.available_width(), height),
		|painter, rect, fill| {
			// (section top, heading width, row height, row width) for Member Since, then the note.
			let note_top = rect.top() + section + date + spacing + gap;
			let sections = [
				(rect.top(), 88.0, date, 160.0),
				(note_top, 56.0, body, rect.width() * 0.6),
			];
			for (top, heading_width, row, row_width) in sections.into_iter().take(drawn) {
				crate::skeleton::bar(
					painter,
					fill,
					pos2(rect.left(), top + (heading - 10.0) * 0.5),
					vec2(heading_width, 10.0),
				);
				crate::skeleton::bar(
					painter,
					fill,
					pos2(rect.left(), top + section + (row - 10.0) * 0.5),
					vec2(row_width.min(rect.width()), 10.0),
				);
			}
		},
	);
}
/// The compact card's all-caps headings read as shouting at full-profile scale.
fn sentence(text: &str) -> String {
	let turkish = crate::i18n::current().resolved() == crate::i18n::Language::Turkish;
	let mut chars = text.chars();
	chars.next().map_or_else(String::new, |first| {
		let first = if turkish && first == 'i' { 'İ' } else { first };
		first
			.to_uppercase()
			.chain(chars.flat_map(|c| match (turkish, c) {
				(true, 'I') => 'ı'.to_lowercase(),
				(true, 'İ') => 'i'.to_lowercase(),
				_ => c.to_lowercase(),
			}))
			.collect()
	})
}
fn divider(ui: &mut egui::Ui, theme: &Theme) {
	ui.add_space(4.0);
	let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), egui::Sense::hover());
	ui.painter().hline(
		rect.x_range(),
		rect.center().y,
		Stroke::new(1.0, theme.divider),
	);
	ui.add_space(4.0);
}
/// Which mutual list the side panel beside the card shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mutuals {
	Servers,
	Friends,
}
const MUTUALS_WIDTH: f32 = 300.0;

/// Inline "3 Mutual Servers" link under the name; opens the matching side panel.
fn mutual_link(ui: &mut egui::Ui, theme: &Theme, icon: Icon, text: String) -> egui::Response {
	let galley = ui
		.painter()
		.layout_no_wrap(text, egui::FontId::proportional(14.0), theme.muted);
	let (rect, response) = ui.allocate_exact_size(
		vec2(22.0 + galley.size().x, galley.size().y.max(20.0)),
		egui::Sense::click(),
	);
	let color = if response.hovered() {
		theme.text
	} else {
		theme.muted
	};
	icons::paint(
		ui.painter(),
		icon,
		Rect::from_center_size(pos2(rect.left() + 8.0, rect.center().y), Vec2::splat(16.0)),
		color,
	);
	let text = pos2(rect.left() + 22.0, rect.center().y - galley.size().y * 0.5);
	let width = galley.size().x;
	let label = galley.text().to_owned();
	ui.painter()
		.galley_with_override_text_color(text, galley, color);
	if response.hovered() {
		ui.painter().hline(
			text.x..=text.x + width,
			rect.bottom() - 1.0,
			Stroke::new(1.0, color),
		);
	}
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
	response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Height of a [`mutual_row`].
const MUTUAL_ROW: f32 = 44.0;

/// One clickable row in the mutuals panel: a 32 px face painted by `face`, then the name and
/// optional secondary subtitle (such as a server nickname).
fn mutual_row(
	ui: &mut egui::Ui,
	theme: &Theme,
	name: &str,
	subtitle: Option<&str>,
	face: impl FnOnce(&mut egui::Ui, Rect),
) -> egui::Response {
	fn line_layout(
		ui: &egui::Ui,
		text: &str,
		size: f32,
		color: Color32,
		max_width: f32,
	) -> std::sync::Arc<egui::Galley> {
		let mut job = egui::text::LayoutJob::single_section(
			text.to_owned(),
			egui::TextFormat::simple(egui::FontId::proportional(size), color),
		);
		job.wrap = egui::text::TextWrapping {
			max_width,
			max_rows: 1,
			break_anywhere: true,
			overflow_character: Some('…'),
		};
		ui.painter().layout_job(job)
	}

	let (rect, response) =
		ui.allocate_exact_size(vec2(ui.available_width(), MUTUAL_ROW), egui::Sense::click());
	if response.hovered() {
		ui.painter().rect_filled(rect, 8, theme.chip_hover);
	}
	let avatar = Rect::from_min_size(
		pos2(rect.left() + 8.0, rect.center().y - 16.0),
		Vec2::splat(32.0),
	);
	face(ui, avatar);
	let text_x = avatar.right() + 12.0;
	let max_width = (rect.right() - avatar.right() - 20.0).max(0.0);
	let galley = line_layout(ui, name, 14.0, theme.text, max_width);
	if let Some(subtitle) = subtitle {
		let sub_galley = line_layout(ui, subtitle, 12.0, theme.muted, max_width);
		let total_height = galley.size().y + 2.0 + sub_galley.size().y;
		let top = rect.center().y - total_height * 0.5;
		let sub_y = top + galley.size().y + 2.0;
		ui.painter().galley(pos2(text_x, top), galley, theme.text);
		ui.painter()
			.galley(pos2(text_x, sub_y), sub_galley, theme.muted);
		response.widget_info(|| {
			egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name}, {subtitle}"))
		});
	} else {
		ui.painter().galley(
			pos2(text_x, rect.center().y - galley.size().y * 0.5),
			galley,
			theme.text,
		);
		response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
	}
	response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Clickable mutual server or friend rows, shared by the side panel and the full profile.
fn mutual_rows(
	ui: &mut egui::Ui,
	kind: Mutuals,
	data: &model::UserProfile,
	state: &State,
	avatars: &mut Avatars,
	theme: &Theme,
) -> Option<Action> {
	let mut action = None;
	match kind {
		Mutuals::Servers => {
			for mutual in &data.mutual_guilds {
				let guild = state.guilds.iter().find(|g| g.id == mutual.id);
				let name = guild.map_or_else(
					|| {
						format!(
							"{} {}",
							crate::i18n::translate("profiles-show-server-2"),
							mutual.id
						)
					},
					|guild| guild.name.clone(),
				);
				let nick = mutual
					.nick
					.as_deref()
					.map(str::trim)
					.filter(|nick| !nick.is_empty());
				let row = mutual_row(ui, theme, &name, nick, |ui, rect| {
					if let Some(guild) = guild {
						avatars.paint_guild(ui, guild, rect, state.demo, 16);
					} else {
						ui.painter().circle_filled(rect.center(), 16.0, theme.chip);
					}
				});
				if row.clicked() && guild.is_some() {
					action = Some(Action::Server(mutual.id));
				}
			}
		}
		Mutuals::Friends => {
			for friend in &data.mutual_friends {
				let row = mutual_row(
					ui,
					theme,
					state.user_display_name(friend),
					None,
					|ui, rect| {
						ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
							avatars.show_plain(ui, friend, 32.0, state.demo);
						});
					},
				);
				if row.clicked() {
					action = Some(Action::Profile(friend.clone()));
				}
			}
		}
	}
	action
}

/// Side panel listing mutual servers or friends, pointing at the link that opened it.
#[allow(clippy::too_many_arguments)]
fn mutuals_panel(
	ctx: &egui::Context,
	kind: Mutuals,
	data: &model::UserProfile,
	state: &State,
	avatars: &mut Avatars,
	theme: &Theme,
	(card, link, bounds): (Rect, Rect, Rect),
	user: Id,
) -> (Rect, Option<Action>) {
	let mut action = None;
	let left = card.left() - 12.0 - MUTUALS_WIDTH;
	let on_left = left >= bounds.left();
	let x = if on_left { left } else { card.right() + 12.0 };
	let (title, count) = match kind {
		Mutuals::Servers => ("profiles-show-mutual-servers", data.mutual_guilds.len()),
		Mutuals::Friends => ("profiles-show-mutual-friends", data.mutual_friends.len()),
	};
	let area = egui::Area::new(egui::Id::unique(("profile-mutuals-panel", user)))
		.kind(egui::UiKind::Popup)
		.order(egui::Order::Foreground)
		.fixed_pos(pos2(x, (link.center().y - 40.0).max(bounds.top())))
		.constrain_to(bounds)
		.interactable(true)
		.show(ctx, |ui| {
			// Area remembers its previous size; let the list grow past the first, empty frame.
			ui.set_max_height(bounds.height());
			ui.style_mut().interaction.selectable_labels = false;
			ui.visuals_mut().override_text_color = Some(theme.text);
			egui::Frame::new()
				.fill(theme.card)
				.stroke(Stroke::new(1.0, theme.border))
				.corner_radius(RADIUS)
				.shadow(egui::epaint::Shadow {
					offset: [0, 8],
					blur: 24,
					spread: 0,
					color: Color32::from_black_alpha(140),
				})
				.show(ui, |ui| {
					ui.set_width(MUTUALS_WIDTH);
					ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
					egui::Frame::new()
						.inner_margin(egui::Margin {
							left: 16,
							right: 16,
							top: 14,
							bottom: 10,
						})
						.show(ui, |ui| {
							ui.horizontal(|ui| {
								ui.label(
									RichText::new(crate::i18n::translate(title))
										.size(15.0)
										.strong(),
								);
								ui.with_layout(
									egui::Layout::right_to_left(egui::Align::Center),
									|ui| {
										ui.label(
											RichText::new(count.to_string())
												.size(14.0)
												.strong()
												.color(theme.muted),
										);
									},
								);
							});
						});
					let (line, _) = ui
						.allocate_exact_size(vec2(ui.available_width(), 1.0), egui::Sense::hover());
					ui.painter().hline(
						line.x_range(),
						line.center().y,
						Stroke::new(1.0, theme.divider),
					);
					egui::Frame::new().inner_margin(8).show(ui, |ui| {
						egui::ScrollArea::vertical()
							.id_salt(("profile-mutuals", user, title))
							.max_height((bounds.height() - 80.0).clamp(88.0, 360.0))
							.min_scrolled_height((bounds.height() - 80.0).clamp(88.0, 360.0))
							.show(ui, |ui| {
								action = mutual_rows(ui, kind, data, state, avatars, theme);
							});
					});
				});
		});
	let rect = area.response.rect;
	// Small tail pointing back at the link that opened the panel.
	let y = link
		.center()
		.y
		.clamp(rect.top() + 18.0, rect.bottom() - 18.0);
	let (edge, tip) = if on_left {
		(rect.right() - 1.0, rect.right() + 7.0)
	} else {
		(rect.left() + 1.0, rect.left() - 7.0)
	};
	let painter = ctx.layer_painter(area.response.layer_id);
	painter.add(egui::Shape::convex_polygon(
		vec![pos2(edge, y - 8.0), pos2(tip, y), pos2(edge, y + 8.0)],
		theme.card,
		Stroke::NONE,
	));
	painter.line_segment(
		[pos2(edge + (tip - edge) / 8.0, y - 7.0), pos2(tip, y)],
		Stroke::new(1.0, theme.border),
	);
	painter.line_segment(
		[pos2(tip, y), pos2(edge + (tip - edge) / 8.0, y + 7.0)],
		Stroke::new(1.0, theme.border),
	);
	(rect, action)
}

/// Display name and glyph for a connected account's service.
fn brand(kind: &str) -> (&str, Icon) {
	match kind {
		"github" => ("GitHub", Icon::GitHub),
		"twitch" => ("Twitch", Icon::Twitch),
		"steam" => ("Steam", Icon::Steam),
		"spotify" => ("Spotify", Icon::Spotify),
		"youtube" => ("YouTube", Icon::YouTube),
		"twitter" => ("X", Icon::XLogo),
		"reddit" => ("Reddit", Icon::Reddit),
		"facebook" => ("Facebook", Icon::Facebook),
		"instagram" => ("Instagram", Icon::Instagram),
		"tiktok" => ("TikTok", Icon::TikTok),
		"paypal" => ("PayPal", Icon::PayPal),
		"amazon-music" => ("Amazon Music", Icon::Amazon),
		"bluesky" => ("Bluesky", Icon::Bluesky),
		"mastodon" => ("Mastodon", Icon::Mastodon),
		"skype" => ("Skype", Icon::Skype),
		// Neither icon set ships an Xbox mark (Microsoft brand guidelines); keep the controller.
		"xbox" => ("Xbox", Icon::GameController),
		"playstation" => ("PlayStation", Icon::PlayStation),
		"battlenet" => ("Battle.net", Icon::BattleNet),
		"epicgames" => ("Epic Games", Icon::EpicGames),
		"leagueoflegends" => ("League of Legends", Icon::LeagueOfLegends),
		"riotgames" => ("Riot Games", Icon::RiotGames),
		"bungie" => ("Bungie.net", Icon::Bungie),
		"roblox" => ("Roblox", Icon::Roblox),
		"crunchyroll" => ("Crunchyroll", Icon::Crunchyroll),
		"domain" => ("Domain", Icon::Globe),
		"ebay" => ("eBay", Icon::Ebay),
		other => (other, Icon::Link),
	}
}

/// Public profile page for a connected account, when the service has one. Names and IDs are
/// restricted to plain path characters so they can never change the destination host.
fn connection_url(connection: &model::ProfileConnection) -> Option<String> {
	fn plain(value: &str) -> bool {
		!value.is_empty()
			&& value
				.chars()
				.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
			&& !value.contains("..")
	}
	let (name, id) = (connection.name.as_str(), connection.id.as_str());
	let by_name = |base: &str| plain(name).then(|| format!("{base}{name}"));
	let by_id = |base: &str| plain(id).then(|| format!("{base}{id}"));
	match connection.kind.as_str() {
		"github" => by_name("https://github.com/"),
		"twitch" => by_name("https://www.twitch.tv/"),
		"steam" => by_id("https://steamcommunity.com/profiles/"),
		"spotify" => by_id("https://open.spotify.com/user/"),
		"youtube" => by_id("https://www.youtube.com/channel/"),
		"twitter" => by_name("https://x.com/"),
		"reddit" => by_name("https://www.reddit.com/user/"),
		"instagram" => by_name("https://www.instagram.com/"),
		"tiktok" => by_name("https://www.tiktok.com/@"),
		"bluesky" => by_name("https://bsky.app/profile/"),
		"roblox" => by_id("https://www.roblox.com/users/").map(|url| url + "/profile"),
		"ebay" => by_name("https://www.ebay.com/usr/"),
		"mastodon" => {
			let (user, host) = name.trim_start_matches('@').split_once('@')?;
			(plain(user) && plain(host) && host.contains('.'))
				.then(|| format!("https://{host}/@{user}"))
		}
		"domain" => (plain(name) && name.contains('.')).then(|| format!("https://{name}")),
		_ => None,
	}
}

/// Row of connected-account glyphs; clicking one queues its profile page for the link prompt.
fn connection_icons(
	ui: &mut egui::Ui,
	theme: &Theme,
	connections: &[model::ProfileConnection],
	opening: &mut Option<String>,
	named: bool,
) {
	let row_width = ui.available_width().max(36.0);
	let mut connection = |ui: &mut egui::Ui, connection: &model::ProfileConnection| {
		let (label, icon) = brand(&connection.kind);
		let url = connection_url(connection);
		let sense = if url.is_some() {
			egui::Sense::click()
		} else {
			egui::Sense::hover()
		};
		let mut tip = format!("{label}: {}", connection.name);
		if connection.verified {
			tip.push_str(" ✓");
		}
		let response = if named {
			// Full profile: a brand tile, the account name and an outbound arrow per row.
			let name = ui.painter().layout_no_wrap(
				connection.name.clone(),
				egui::FontId::proportional(15.0),
				theme.text,
			);
			let arrow = if url.is_some() { 22.0 } else { 0.0 };
			let width = (40.0 + name.size().x + arrow).min(row_width);
			let (rect, response) = ui.allocate_exact_size(vec2(width, 32.0), sense);
			let tile = Rect::from_min_size(rect.min, Vec2::splat(32.0));
			ui.painter().rect_filled(tile, 8, Color32::WHITE);
			icons::paint(
				ui.painter(),
				icon,
				tile.shrink(6.0),
				Color32::from_rgb(24, 27, 31),
			);
			let text = pos2(tile.right() + 8.0, rect.center().y - name.size().y * 0.5);
			let name_right = (text.x + name.size().x).min(rect.right() - arrow);
			if response.hovered() && url.is_some() {
				ui.painter().hline(
					text.x..=name_right,
					text.y + name.size().y,
					Stroke::new(1.0, theme.text),
				);
			}
			ui.painter()
				.with_clip_rect(Rect::from_x_y_ranges(
					rect.left()..=name_right,
					rect.y_range(),
				))
				.galley(text, name, theme.text);
			if url.is_some() {
				icons::paint(
					ui.painter(),
					Icon::External,
					Rect::from_center_size(
						pos2(name_right + 12.0, rect.center().y),
						Vec2::splat(14.0),
					),
					theme.muted,
				);
			}
			response
		} else {
			let (rect, response) = ui.allocate_exact_size(Vec2::splat(36.0), sense);
			if response.hovered() {
				ui.painter()
					.circle_filled(rect.center(), 18.0, theme.chip_hover);
			}
			icons::paint(ui.painter(), icon, rect.shrink(7.0), theme.text);
			response
		};
		response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, &tip));
		let response = response.on_hover_text(tip);
		if let Some(url) = url
			&& response
				.on_hover_cursor(egui::CursorIcon::PointingHand)
				.clicked()
		{
			*opening = Some(url);
		}
	};
	if named {
		ui.vertical(|ui| {
			ui.spacing_mut().item_spacing.y = 8.0;
			for item in connections {
				connection(ui, item);
			}
		});
	} else {
		ui.horizontal_wrapped(|ui| {
			ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
			for item in connections {
				connection(ui, item);
			}
		});
	}
}

fn creation_date(id: Id) -> Option<String> {
	local_date(((id.0 >> 22) + 1_420_070_400_000) as i64 / 1000)
}
fn local_date(seconds: i64) -> Option<String> {
	time::OffsetDateTime::from_unix_timestamp(seconds)
		.ok()
		.map(|date| crate::local_time::local(date).date().to_string())
}

/// The role name a plugin receives, held to the host's role-target rules: control
/// characters dropped and at most Discord's role-name length.
fn role_target_name(name: &str) -> String {
	name.chars()
		.filter(|c| !c.is_control())
		.take(extensions::MAX_ROLE_NAME_CHARS)
		.collect()
}

/// Draws a member's role chips, collapsing overflow into a `+N` chip, with a plugin role
/// menu on each chip when an enabled plugin offers role actions, and a trailing `+` chip
/// that opens the assignable-role checklist when the viewer may edit the member's roles.
pub(crate) fn role_chips(
	ui: &mut egui::Ui,
	theme: &Theme,
	state: &State,
	user: Id,
	guild: &model::GuildProfile,
) -> Option<crate::user_menu::Action> {
	let roles = state.profile_roles(user, guild);
	let can_assign = !state.member_menu_roles(guild.guild, user).is_empty();
	if roles.is_empty() && !can_assign {
		return None;
	}
	let mut picked = None;
	let add_width = 25.0;
	let max_width = ui.available_width();
	let widths: Vec<_> = roles
		.iter()
		.map(|role| {
			(ui.painter()
				.layout_no_wrap(
					role.name.clone(),
					egui::FontId::proportional(12.0),
					theme.text,
				)
				.size()
				.x
				+ 25.0)
				.min(max_width)
		})
		.collect();
	let expanded_id = ui.make_persistent_id(("profile-roles-expanded", guild.guild, user));
	let expanded = crate::interface_tweaks::on(ui.ctx(), extensions::InterfaceTweak::ExpandedRoles)
		|| ui.data(|data| data.get_temp::<bool>(expanded_id).unwrap_or(false));
	let fits = |widths: &[f32]| {
		let mut rows = 1;
		let mut used = 0.0;
		for width in widths {
			if used > 0.0 && used + 4.0 + width > max_width {
				rows += 1;
				used = 0.0;
			}
			used += if used == 0.0 { *width } else { 4.0 + width };
		}
		rows <= 2
	};
	let visible = if expanded {
		roles.len()
	} else {
		(0..=roles.len())
			.rev()
			.find(|&count| {
				let hidden = roles.len() - count;
				let mut row = widths[..count].to_vec();
				if hidden > 0 {
					row.push(25.0 + hidden.to_string().len() as f32 * 7.0);
				}
				if can_assign {
					row.push(add_width);
				}
				fits(&row)
			})
			.unwrap_or(0)
	};
	ui.horizontal_wrapped(|ui| {
		ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
		for (role, width) in roles.iter().zip(&widths).take(visible) {
			let galley = crate::role_names::galley(
				ui,
				&role.name,
				egui::FontId::proportional(12.0),
				// Only the dot carries the role color.
				None,
				theme.chip,
				theme.text,
				(*width - 21.0).max(0.0),
			);
			let size = vec2(*width, galley.size().y + 6.0);
			let menu =
				crate::extensions_ui::has_context_actions(ui.ctx(), extensions::Surface::Role);
			let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
			// Keyed by role so an open menu stays on its chip when live updates reorder roles.
			let id = egui::Id::unique(("profile-role-chip", guild.guild, user, role.id));
			let response = ui.interact(
				rect,
				id,
				if menu {
					egui::Sense::click()
				} else {
					egui::Sense::hover()
				},
			);
			let target_name = role_target_name(&role.name);
			// With plugin role actions the chip is a control: screen readers announce it as a
			// button named after the role, its color when it has one so equal names stay
			// distinguishable, and the Extensions menu it opens on any activation.
			if menu {
				response.widget_info(|| {
					let extensions = crate::i18n::translate("timeline-message-actions-extensions");
					let label = if role.color == 0 {
						format!("{target_name}, {extensions}")
					} else {
						format!(
							"{target_name}, #{:06X}, {extensions}",
							role.color & 0xff_ffff
						)
					};
					egui::WidgetInfo::labeled(egui::Role::Button, true, label)
				});
			}
			ui.painter().rect_filled(rect, 6, theme.chip);
			let color = if role.color == 0 {
				theme.muted
			} else {
				rgb(role.color)
			};
			ui.painter()
				.circle_filled(pos2(rect.left() + 10.0, rect.center().y), 4.0, color);
			ui.painter().with_clip_rect(rect.shrink(3.0)).galley(
				pos2(rect.left() + 18.0, rect.center().y - galley.size().y * 0.5),
				galley,
				theme.text,
			);
			let response = response.on_hover_text(&role.name);
			if menu {
				let mut popup = crate::user_menu::popup(&response, id.with("menu"));
				if response.clicked() {
					popup = popup
						.open_memory(Some(egui::SetOpenCommand::Bool(true)))
						.at_position(response.rect.left_bottom());
				}
				let target = extensions::MenuTarget::Role {
					guild_id: guild.guild.to_string(),
					role_id: role.id.to_string(),
					user_id: Some(user.to_string()),
					name: target_name,
					color: role.color & 0xff_ffff,
				};
				popup.show(|ui| crate::extensions_ui::context_menu_entries(ui, &target));
			}
		}
		let hidden = roles.len() - visible;
		if hidden > 0 {
			let label = format!("+{hidden}");
			let galley = ui.painter().layout_no_wrap(
				label.clone(),
				egui::FontId::proportional(12.0),
				theme.text,
			);
			let (rect, response) = ui.allocate_exact_size(
				vec2(galley.size().x + 16.0, galley.size().y + 6.0),
				egui::Sense::click(),
			);
			ui.painter().rect_filled(rect, 6, theme.chip);
			ui.painter().galley(
				pos2(
					rect.center().x - galley.size().x * 0.5,
					rect.center().y - galley.size().y * 0.5,
				),
				galley,
				theme.text,
			);
			response
				.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label.clone()));
			if response
				.on_hover_text(crate::i18n::translate(
					"profiles-role-chips-show-remaining-roles",
				))
				.clicked()
			{
				ui.data_mut(|data| data.insert_temp(expanded_id, true));
			}
		}
		if can_assign {
			let label = crate::i18n::translate("profiles-role-chips-add-role");
			let height = ui
				.painter()
				.layout_no_wrap("+".into(), egui::FontId::proportional(12.0), theme.text)
				.size()
				.y
				+ 6.0;
			let (rect, response) =
				ui.allocate_exact_size(vec2(add_width, height), egui::Sense::click());
			let fill = if response.hovered() || response.has_focus() {
				theme.chip_hover
			} else {
				theme.chip
			};
			ui.painter().rect_filled(rect, 6, fill);
			icons::paint(
				ui.painter(),
				Icon::Plus,
				egui::Rect::from_center_size(rect.center(), vec2(12.0, 12.0)),
				theme.text,
			);
			response
				.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label.clone()));
			let response = response.on_hover_text(&label);
			// Stays open while roles are toggled so several can be assigned in one go.
			egui::Popup::menu(&response)
				.id(ui.make_persistent_id(("profile-role-add", guild.guild, user)))
				.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
				.show(|ui| {
					picked = crate::user_menu::role_checkboxes(ui, state, guild.guild, user);
				});
		}
	});
	picked
}

/// Board game cover art size.
const BOARD_COVER: Vec2 = vec2(84.0, 112.0);

/// One board entry: portrait cover, then the name, tag chips and comment centred beside it.
fn board_game(
	ui: &mut egui::Ui,
	game: &model::ProfileGame,
	avatars: &mut Avatars,
	demo: bool,
	theme: &Theme,
) {
	// Names normally arrive with the board; an unresolved entry still needs a stable label.
	let name = game
		.name
		.clone()
		.unwrap_or_else(|| format!("Game {}", game.id));
	ui.horizontal(|ui| {
		ui.spacing_mut().item_spacing.x = 16.0;
		let cover = avatars.show_cover(ui, game.cover_key(), BOARD_COVER, demo, &name);
		let mut text = ui.new_child(
			UiBuilder::new()
				.max_rect(Rect::from_x_y_ranges(
					cover.rect.right() + 16.0..=ui.max_rect().right(),
					cover.rect.y_range(),
				))
				.layout(egui::Layout::top_down(egui::Align::Min)),
		);
		// Centre the block on the cover's midline using last frame's measured height.
		let id = ui.auto_id_with(("board-game-height", game.id));
		let height = text.data(|data| data.get_temp::<f32>(id)).unwrap_or(0.0);
		text.add_space(((BOARD_COVER.y - height) * 0.5).max(0.0));
		let top = text.cursor().top();
		board_text(&mut text, game, &name, theme);
		let measured = text.min_rect().bottom() - top;
		if (measured - height).abs() > 0.5 {
			text.data_mut(|data| data.insert_temp(id, measured));
			text.ctx().request_repaint();
		}
		// A wrapped title/comment can be taller than the cover. Reserve its full row.
		ui.advance_cursor_after_rect(text.min_rect());
	});
}
fn board_text(ui: &mut egui::Ui, game: &model::ProfileGame, name: &str, theme: &Theme) {
	ui.spacing_mut().item_spacing.y = 8.0;
	ui.add(egui::Label::new(RichText::new(name).size(17.0).strong().color(theme.text)).wrap());
	if !game.tags.is_empty() {
		ui.horizontal_wrapped(|ui| {
			ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
			for tag in &game.tags {
				let tag = sentence(&tag.replace('_', " "));
				egui::Frame::new()
					.stroke(Stroke::new(1.0, theme.border))
					.corner_radius(8)
					.inner_margin(egui::Margin::symmetric(10, 4))
					.show(ui, |ui| {
						ui.label(RichText::new(tag).size(13.0).color(theme.muted));
					});
			}
		});
	}
	if let Some(comment) = game.comment.as_deref().filter(|c| !c.trim().is_empty()) {
		ui.add(egui::Label::new(RichText::new(comment).size(14.0).color(theme.muted)).wrap());
	}
}

#[cfg(all(debug_assertions, feature = "demo"))]
pub(crate) fn debug_board_layout() {
	let language = crate::i18n::current();
	crate::i18n::set_current(crate::i18n::Language::Turkish);
	assert_eq!(sentence("HAKKIMDA"), "Hakkımda");
	assert_eq!(sentence("ETKİNLİK"), "Etkinlik");
	crate::i18n::set_current(language);
	let ctx = egui::Context::default();
	let mut avatars = Avatars::default();
	let game = model::ProfileGame {
		id: Id(7),
		name: Some("A synthetic game".into()),
		icon: None,
		cover: None,
		comment: Some("A long game comment with wrapping. ".repeat(7)),
		tags: vec![],
	};
	for _ in 0..3 {
		let output = ctx.run_ui(Default::default(), |ui| {
			ui.set_width(220.0);
			let theme = Theme::new(&design::palette(ui), None);
			let row = ui.scope(|ui| board_game(ui, &game, &mut avatars, true, &theme));
			assert!(
				row.response.rect.height() > 112.0,
				"long comments extend the row"
			);
			let next = ui.label("Next game");
			assert!(next.rect.top() >= row.response.rect.bottom());
		});
		output.drop_without_applying_deltas();
	}
}

#[cfg(all(debug_assertions, feature = "demo"))]
pub(crate) fn debug_activity_panel(state: &State) {
	let ctx = egui::Context::default();
	let activity = model::RichActivity {
		kind: 0,
		name: "Synthetic current activity".into(),
		details: None,
		state: None,
		large_text: None,
		image: None,
		small_image: None,
		started_at: None,
		ends_at: None,
		sync_id: None,
	};
	for activities in [&[][..], std::slice::from_ref(&activity)] {
		let mut avatars = Avatars::default();
		let output = ctx.run_ui(Default::default(), |ui| {
			let theme = Theme::new(&design::palette(ui), None);
			full_panel(
				ui,
				&mut FullTab::Activity,
				None,
				None,
				state,
				activities,
				None,
				&mut avatars,
				&theme,
				&SpotifyControls::default(),
			);
		});
		let labels: Vec<_> = output
			.shapes
			.iter()
			.filter_map(|shape| match &shape.shape {
				egui::Shape::Text(text) => Some(text.galley.text()),
				_ => None,
			})
			.collect();
		let empty = crate::i18n::translate("profiles-activity-empty");
		assert_eq!(
			labels.iter().any(|label| *label == empty),
			activities.is_empty()
		);
		if !activities.is_empty() {
			assert!(labels.contains(&"Synthetic current activity"));
		}
		output.drop_without_applying_deltas();
	}
	println!(
		"Profile activity renders current presence before metadata and has an honest empty state."
	);
}

/// A [`mutual_row`]: a 32px face inset 8px, then the name 12px after it.
const PENDING_MUTUAL: crate::skeleton::Row = crate::skeleton::Row {
	height: MUTUAL_ROW,
	avatar: 32.0,
	square: false,
	lines: 1,
	inset: 8.0,
};

/// The Board tab while the profile loads. A loaded board is often only its "empty" or
/// "unavailable" line, so one text line stands in for it.
fn pending_board(ui: &mut egui::Ui, label: &str) {
	let line = ui.text_style_height(&egui::TextStyle::Body);
	crate::skeleton::custom(
		ui,
		label,
		vec2(ui.available_width(), line),
		|painter, rect, fill| {
			crate::skeleton::bar(
				painter,
				fill,
				pos2(rect.left(), rect.center().y - 5.0),
				vec2((rect.width() * 0.5).min(200.0), 10.0),
			);
		},
	);
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum FullTab {
	#[default]
	Board,
	Activity,
	Friends,
	Servers,
}

#[allow(clippy::too_many_arguments)]
fn full_panel(
	ui: &mut egui::Ui,
	tab: &mut FullTab,
	data: Option<&model::UserProfile>,
	view: Option<&ProfileView>,
	state: &State,
	activities: &[model::RichActivity],
	voice: Option<(&User, &VoiceSpot)>,
	avatars: &mut Avatars,
	theme: &Theme,
	spotify: &SpotifyControls,
) -> Option<Action> {
	let mut action = None;
	// Text tabs with an underline, sharing one baseline rule, rather than filled pills.
	let tabs = ui.horizontal_wrapped(|ui| {
		ui.spacing_mut().item_spacing = vec2(28.0, 8.0);
		for (value, label) in [
			(FullTab::Board, crate::i18n::translate("profiles-board")),
			(
				FullTab::Activity,
				sentence(&crate::i18n::translate("profiles-show-activity")),
			),
			(
				FullTab::Friends,
				format!(
					"{} {}",
					data.map_or(0, |p| p.mutual_friends.len()),
					crate::i18n::translate("profiles-show-mutual-friends")
				),
			),
			(
				FullTab::Servers,
				format!(
					"{} {}",
					data.map_or(0, |p| p.mutual_guilds.len()),
					crate::i18n::translate("profiles-show-mutual-servers")
				),
			),
		] {
			let selected = *tab == value;
			let galley = ui.painter().layout_no_wrap(
				label.clone(),
				egui::FontId::new(16.0, design::medium_family(ui.ctx())),
				theme.text,
			);
			let (rect, response) =
				ui.allocate_exact_size(galley.size() + vec2(0.0, 14.0), egui::Sense::click());
			let color = if selected || response.hovered() || response.has_focus() {
				theme.text
			} else {
				theme.muted
			};
			ui.painter()
				.galley_with_override_text_color(rect.min, galley, color);
			if selected {
				ui.painter().rect_filled(
					Rect::from_min_max(pos2(rect.left(), rect.bottom() - 2.0), rect.right_bottom()),
					1,
					theme.text,
				);
			}
			response.widget_info(|| {
				egui::WidgetInfo::selected(egui::Role::Tab, true, selected, &label)
			});
			if response
				.on_hover_cursor(egui::CursorIcon::PointingHand)
				.clicked()
			{
				*tab = value;
			}
		}
	});
	let rule = tabs.response.rect.bottom();
	ui.painter().hline(
		ui.max_rect().x_range(),
		rule,
		Stroke::new(1.0, theme.divider),
	);
	ui.add_space(20.0);
	ui.push_id(("full-profile-tab", *tab as u8), |ui| {
		ui.spacing_mut().item_spacing.y = 12.0;
		if *tab != FullTab::Activity && view.is_none_or(|view| view.loading) && data.is_none() {
			let label = crate::i18n::translate("profiles-show-loading-profile");
			if *tab == FullTab::Board {
				pending_board(ui, &label);
			} else {
				let gap = ui.spacing().item_spacing.y;
				crate::skeleton::rows_spaced(ui, &label, PENDING_MUTUAL, 3, gap);
			}
			return;
		}
		match tab {
			FullTab::Board => {
				let Some(board) = data.and_then(|data| data.board.as_ref()) else {
					ui.label(crate::i18n::translate("profiles-board-unavailable"));
					return;
				};
				if board.iter().all(|widget| widget.games.is_empty()) {
					ui.label(crate::i18n::translate("profiles-board-empty"));
				}
				for (index, widget) in board
					.iter()
					.enumerate()
					.filter(|(_, widget)| !widget.games.is_empty())
				{
					egui::Frame::new()
						.fill(theme.panel)
						.corner_radius(12)
						.inner_margin(20)
						.show(ui, |ui| {
							ui.set_width(ui.available_width());
							ui.spacing_mut().item_spacing.y = 16.0;
							ui.label(
								RichText::new(widget.kind.title())
									.strong()
									.size(16.0)
									.color(theme.text),
							);
							let id = ui.scope_id().with((
								"board-expanded",
								data.map(|data| data.user.id),
								index,
							));
							let expanded =
								ui.data(|data| data.get_temp::<bool>(id)).unwrap_or(false);
							for game in
								widget
									.games
									.iter()
									.take(if expanded { usize::MAX } else { 2 })
							{
								board_game(ui, game, avatars, state.demo, theme);
							}
							if widget.games.len() > 2 {
								let label = crate::i18n::translate(if expanded {
									"profiles-board-show-less"
								} else {
									"profiles-board-show-more"
								});
								let response = ui.add(
									egui::Label::new(
										RichText::new(label).size(15.0).color(theme.muted),
									)
									.sense(egui::Sense::click()),
								);
								if response.hovered() {
									ui.painter().hline(
										response.rect.x_range(),
										response.rect.bottom(),
										Stroke::new(1.0, theme.muted),
									);
								}
								if response
									.on_hover_cursor(egui::CursorIcon::PointingHand)
									.clicked()
								{
									ui.data_mut(|data| data.insert_temp(id, !expanded));
								}
							}
						});
				}
			}
			FullTab::Activity => {
				activity_list(
					ui,
					ui.scope_id().with("current-profile-activity"),
					activities,
					avatars,
					state.demo,
					(theme.panel, theme.muted),
				);
				if let Some(picked) = spotify_controls(
					ui,
					spotify,
					data.map(|data| data.user.id).or(view.map(|view| view.user)),
					state,
					activities,
				) {
					action = Some(picked);
				}
				if let Some((user, spot)) = voice
					&& let Some(picked) =
						voice_card(ui, state, user, spot, avatars, (theme, theme.panel))
				{
					action = Some(picked);
				}
				if activities.is_empty() && voice.is_none() {
					ui.label(
						RichText::new(crate::i18n::translate("profiles-activity-empty"))
							.color(theme.muted),
					);
				}
			}
			FullTab::Friends | FullTab::Servers => {
				if let Some(data) = data {
					let friends = *tab == FullTab::Friends;
					if if friends {
						data.mutual_friends.is_empty()
					} else {
						data.mutual_guilds.is_empty()
					} {
						ui.label(crate::i18n::translate("profiles-mutuals-empty"));
					}
					action = mutual_rows(
						ui,
						if friends {
							Mutuals::Friends
						} else {
							Mutuals::Servers
						},
						data,
						state,
						avatars,
						theme,
					);
				}
			}
		}
	});
	action
}

pub(crate) fn profile_opener_id() -> egui::Id {
	egui::Id::unique("serein-profile-opener")
}

fn guild_tag_opener_id() -> egui::Id {
	egui::Id::unique("serein-guild-tag-opener")
}

fn record_guild_tag_opener(ui: &egui::Ui, response: &egui::Response) {
	if response.contains_pointer() {
		let pass = ui.ctx().cumulative_pass_nr();
		ui.data_mut(|data| data.insert_temp(guild_tag_opener_id(), (pass, response.rect)));
	}
}

#[derive(Default)]
pub struct ProfileSession {
	/// This account's own custom status, which presence updates never carry for itself.
	pub(crate) own_status: String,
	/// Why no call can start this frame, whichever channel; set by the view before drawing.
	pub(crate) calls_blocked: Option<&'static str>,
	/// An image viewer is drawn over the card this frame. The view sets it before drawing: the
	/// card runs before the viewer, so without it the viewer's click-away press and Escape would
	/// also dismiss the card beneath.
	pub(crate) viewer_open: bool,
	open: Option<User>,
	anchor: Option<(Id, Pos2)>,
	trigger: Option<Rect>,
	pending: Vec<ProfileEffect>,
	message_target: Option<(u64, Id)>,
	message_draft: String,
	message_pending: bool,
	message_ime: bool,
	/// A newly opened card puts the caret in its message field once it can take input, so
	/// clicking someone lets you type a direct message straight away.
	message_autofocus: bool,
	/// Last laid-out composer height, so the scrollable details leave room for it.
	message_height: f32,
	bio_identity: Option<egui::Id>,
	bio_revealed: u32,
	/// Shown as the centred full profile instead of the anchored popout.
	full: bool,
	full_tab: FullTab,
	/// The one automatic note read made for the open card, so a failure is not retried.
	note_requested: Option<(u64, Id)>,
	/// The person under the pointer this frame and whether they are pressed, for preloading.
	hovered: Option<(Id, bool)>,
	/// Badge customize menu and directory over the open card.
	badges: crate::badges::BadgePanels,
	/// Anchored server tag info popout opened by clicking a guild tag chip.
	guild_tag: Option<GuildTagOpen>,
	/// Spotify control availability for the open card; the view refreshes it each frame.
	pub(crate) spotify: SpotifyControls,
}

#[derive(Clone)]
struct GuildTagOpen {
	tag: model::ClanTag,
	anchor: Rect,
	opened_this_frame: bool,
}

pub enum GuildTagAction {
	Close,
	Retry,
	OpenServer(Id),
}

pub enum ProfileEffect {
	ClearCore,
}

impl ProfileSession {
	fn reset_card_input(&mut self) {
		self.message_target = None;
		self.message_draft = String::new();
		self.message_pending = false;
		self.message_ime = false;
		self.message_autofocus = true;
		self.bio_identity = None;
		self.bio_revealed = 0;
	}

	fn reconcile_card_input(&mut self, generation: u64, user: Id) {
		if self.message_target != Some((generation, user)) {
			self.reset_card_input();
			self.message_target = Some((generation, user));
			self.full_tab = FullTab::Board;
		}
	}

	/// A rejected send keeps the text available for an explicit retry. Accepting it means the
	/// existing message pipeline has retained its own copy, so the footer can release its draft.
	pub fn finish_message(&mut self, user: Id, accepted: bool) {
		if self
			.message_target
			.is_some_and(|(_, target)| target == user)
		{
			self.message_pending = false;
			if accepted {
				self.message_draft = String::new();
			}
		}
	}

	/// True once a docked card asked for the full profile; the request is consumed.
	pub fn take_full_request(&mut self) -> bool {
		std::mem::take(&mut self.full)
	}

	/// The unsent footer draft typed for `user` in `generation`, if any.
	pub fn message_draft(&self, generation: u64, user: Id) -> Option<&String> {
		(self.message_target == Some((generation, user)) && !self.message_draft.trim().is_empty())
			.then_some(&self.message_draft)
	}

	/// Takes the footer draft after moving it into the destination composer.
	pub fn take_message_draft(&mut self, generation: u64, user: Id) -> Option<String> {
		if self.message_target == Some((generation, user)) && !self.message_draft.trim().is_empty()
		{
			self.message_pending = false;
			Some(std::mem::take(&mut self.message_draft))
		} else {
			None
		}
	}

	#[cfg(test)]
	pub(crate) fn set_message_draft(&mut self, generation: u64, user: Id, draft: &str) {
		self.reconcile_card_input(generation, user);
		self.message_draft = draft.to_owned();
	}

	pub fn open_user(&self) -> Option<&User> {
		self.open.as_ref()
	}

	/// Opens the centred full profile, as from the popout's "View Full Profile".
	pub fn open_full(&mut self, user: User) {
		self.command_open(user);
		self.full = true;
	}

	/// Whether the open card should read its private note now; true once per card.
	pub fn note_wanted(&mut self, generation: u64, user: Id) -> bool {
		if self.note_requested == Some((generation, user)) {
			return false;
		}
		self.note_requested = Some((generation, user));
		true
	}

	pub fn anchor_or_place(&mut self, ctx: &egui::Context, user_id: Id) -> Pos2 {
		match self.anchor {
			Some((id, pos)) if id == user_id => pos,
			_ => {
				let pos = ctx
					.input(|i| i.pointer.interact_pos().or(i.pointer.latest_pos()))
					.unwrap_or_else(|| ctx.content_rect().center());
				self.anchor = Some((user_id, pos));
				pos
			}
		}
	}

	pub fn disarm(&mut self) {
		self.trigger = None;
	}

	/// The person the pointer rested on or pressed this frame; clears it for the next frame.
	pub(crate) fn take_hovered(&mut self) -> Option<(Id, bool)> {
		self.hovered.take()
	}

	pub fn person_click(
		&mut self,
		ui: &egui::Ui,
		primary: &egui::Response,
		nested: Option<&egui::Response>,
		user: &User,
	) {
		let arm = match nested {
			Some(nested) if nested.contains_pointer() => Some(nested),
			_ if primary.contains_pointer() => Some(primary),
			_ => None,
		};
		if let Some(response) = arm {
			ui.data_mut(|data| data.insert_temp(profile_opener_id(), response.rect));
			if !user.webhook {
				self.hovered = Some((user.id, response.is_pointer_button_down_on()));
			}
		}
		let clicked = match nested {
			Some(nested) if nested.clicked() => true,
			_ if primary.clicked() => true,
			_ => false,
		};
		if !clicked {
			return;
		}
		if self.open.as_ref().is_some_and(|open| open.id == user.id) {
			self.hide();
			return;
		}
		if self.open.as_ref().is_some_and(|open| open.id != user.id) {
			self.pending.push(ProfileEffect::ClearCore);
		}
		self.reset_card_input();
		self.full = false;
		self.open = Some(user.clone());
	}

	pub fn command_open(&mut self, user: User) {
		self.full = false;
		if self.open.as_ref().is_none_or(|open| open.id != user.id) {
			self.badges.close();
			self.reset_card_input();
		}
		if self.open.as_ref().is_some_and(|open| open.id != user.id) {
			self.pending.push(ProfileEffect::ClearCore);
		}
		self.open = Some(user);
	}

	pub fn navigate(&mut self, user: User) {
		self.badges.close();
		self.reset_card_input();
		self.pending.push(ProfileEffect::ClearCore);
		self.open = Some(user);
		self.anchor = None;
	}

	/// Drops the card and keeps the loaded profile.
	pub fn hide(&mut self) {
		self.badges.close();
		self.reset_card_input();
		self.full = false;
		self.viewer_open = false;
		self.note_requested = None;
		self.open = None;
		self.anchor = None;
		self.trigger = None;
	}

	pub fn close(&mut self) {
		if self.open.is_some() {
			self.pending.push(ProfileEffect::ClearCore);
		}
		self.hide();
	}

	pub fn guild_tag_open(&self) -> bool {
		self.guild_tag.is_some()
	}

	pub fn guild_tag_target(&self) -> Option<&model::ClanTag> {
		self.guild_tag.as_ref().map(|open| &open.tag)
	}

	pub fn open_guild_tag(&mut self, tag: model::ClanTag, anchor: Rect) {
		if self.guild_tag.as_ref().is_some_and(|open| open.tag == tag) {
			self.guild_tag = None;
			return;
		}
		self.guild_tag = Some(GuildTagOpen {
			tag,
			anchor,
			opened_this_frame: true,
		});
	}

	pub fn guild_tag_click(&mut self, response: &egui::Response, tag: &model::ClanTag) -> bool {
		if response.clicked() {
			self.open_guild_tag(tag.clone(), response.rect);
			return true;
		}
		false
	}

	pub fn close_guild_tag(&mut self) {
		self.guild_tag = None;
	}

	/// Fixture-only: opens the anchored server tag popout for synthetic preview captures.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_guild_tag(&mut self, tag: model::ClanTag, anchor: Rect) {
		self.guild_tag = Some(GuildTagOpen {
			tag,
			anchor,
			opened_this_frame: false,
		});
	}

	/// Fixture-only: opens a badge menu over `user`'s card using the synthetic catalog.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_badges(&mut self, user: Id, directory: Option<u32>, anchor: Pos2) {
		match directory {
			Some(selected) => self.badges.open_directory(user, Some(selected)),
			None => self.badges.open_customize(
				user,
				anchor,
				&crate::badges::synthetic_catalog(),
				&Default::default(),
			),
		}
	}

	pub fn close_unless_armed(&mut self, ctx: &egui::Context) {
		// The full profile covers its opener, so a backdrop click always dismisses it.
		let keep = !self.full
			&& self.trigger.is_some_and(|rect| {
				ctx.input(|input| {
					input.pointer.any_pressed()
						&& input
							.pointer
							.interact_pos()
							.is_some_and(|pos| rect.contains(pos))
				})
			});
		if !keep {
			self.close();
		}
	}

	pub fn ingest_opener_rect(&mut self, ctx: &egui::Context) {
		if let Some(rect) = ctx.data(|data| data.get_temp::<Rect>(profile_opener_id())) {
			self.trigger = Some(rect);
		}
	}

	pub fn drain_effects(&mut self) -> Vec<ProfileEffect> {
		std::mem::take(&mut self.pending)
	}
}

/// Compact message composer; Enter sends, Shift+Enter adds a line. It retains one bounded
/// draft until the caller accepts the send.
fn message_input(
	ui: &mut egui::Ui,
	user: &User,
	state: &State,
	session: &mut ProfileSession,
	theme: &Theme,
) -> Option<Action> {
	let id = egui::Id::unique(("profile-message-input", state.generation, user.id));
	let enabled = state.can_open_user_dm(user) && !session.message_pending;
	// Waits for a frame without a click: egui hands focus back on any click outside the
	// field, which would include the one that opened the card.
	if session.message_autofocus && enabled {
		if ui.input(|input| input.pointer.any_pressed() || input.pointer.any_click()) {
			ui.ctx().request_repaint();
		} else {
			session.message_autofocus = false;
			ui.ctx().memory_mut(|memory| memory.request_focus(id));
		}
	}
	let focused = ui.ctx().memory(|memory| memory.has_focus(id));
	let ime_this_frame = session.message_ime
		|| (focused && ui.input(|input| input.events.iter().any(crate::ime_updates_text)));
	if focused || session.message_ime {
		ui.input(|input| {
			for event in &input.events {
				match event {
					egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => {
						session.message_ime = !text.is_empty();
					}
					egui::Event::Ime(egui::ImeEvent::Commit(_)) => session.message_ime = false,
					_ => {}
				}
			}
		});
	}
	// Plain Enter is always the send key here, even while a send is pending; only Shift+Enter
	// inserts a line break.
	let enter = focused
		&& !ime_this_frame
		&& !ui.input(|input| {
			input.events.iter().any(|event| {
				matches!(
					event,
					egui::Event::Key {
						key: egui::Key::Enter,
						pressed: true,
						repeat: true,
						..
					}
				)
			})
		})
		&& ui.input(|input| {
			input.events.iter().any(|event| {
				matches!(event, egui::Event::Key {
					key: egui::Key::Enter, pressed: true, repeat: false, modifiers, ..
				} if modifiers.is_none())
			})
		})
		&& ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
		&& enabled;
	let placeholder =
		crate::i18n::translate_args("profiles-message-placeholder", &[("user", &user.name)]);
	let colors = design::palette(ui);
	let can_send = enabled && !ime_this_frame && !session.message_draft.trim().is_empty();
	let mut clicked = false;
	let mut open_clicked = false;
	let top = ui.cursor().top();
	egui::Frame::new()
		// Profile theme colours keep the composer legible over bright or saturated gradients.
		.fill(theme.panel)
		.stroke(Stroke::new(
			1.0,
			// A quiet focus cue in the profile's own text colour; accent blue clashes with themes.
			if focused { theme.muted } else { theme.border },
		))
		.corner_radius(10)
		.inner_margin(egui::Margin {
			left: 12,
			right: 5,
			top: 5,
			bottom: 5,
		})
		.show(ui, |ui| {
			ui.horizontal(|ui| {
				let button = 30.0;
				let spacing = ui.spacing().item_spacing.x;
				let edit_width = (ui.available_width() - 2.0 * button - 2.0 * spacing).max(1.0);
				let row = ui.text_style_height(&egui::TextStyle::Body);
				// Shrinks to one line and scrolls past four; the row stays as tall as the button.
				egui::ScrollArea::vertical()
					.id_salt(("profile-message-scroll", user.id))
					.max_width(edit_width)
					.max_height(row * 4.0 + button - row)
					.min_scrolled_height(button)
					.auto_shrink([false, true])
					.stick_to_bottom(true)
					.show(ui, |ui| {
						ui.add_enabled(
							enabled,
							egui::TextEdit::multiline(&mut session.message_draft)
								.id(id)
								.char_limit(client_core::MAX_CONTENT)
								.desired_width(edit_width)
								.desired_rows(1)
								.min_size(vec2(0.0, button))
								.align(egui::Align2::LEFT_CENTER)
								.frame(egui::Frame::NONE)
								.text_color(theme.text)
								.hint_text(RichText::new(placeholder).color(theme.muted)),
						);
					});
				let open_label = crate::i18n::translate("profiles-message-open-chat");
				let (_, open_rect) = ui.allocate_space(Vec2::splat(button));
				let open = ui.interact(
					open_rect,
					egui::Id::unique(("profile-open-chat", state.generation, user.id)),
					if enabled {
						egui::Sense::click()
					} else {
						egui::Sense::hover()
					},
				);
				let open_hot = enabled && (open.hovered() || open.has_focus());
				ui.painter().circle_filled(
					open_rect.center(),
					button / 2.0,
					if open_hot {
						theme.chip_hover
					} else if enabled {
						theme.chip
					} else {
						Color32::TRANSPARENT
					},
				);
				icons::paint(
					ui.painter(),
					Icon::Forum,
					open_rect.shrink(8.0),
					if enabled {
						if open_hot { theme.text } else { theme.muted }
					} else {
						theme.muted.gamma_multiply(0.7)
					},
				);
				open.widget_info(|| {
					egui::WidgetInfo::labeled(egui::Role::Button, enabled, &open_label)
				});
				open_clicked = open.on_hover_text(open_label).clicked();
				let (rect, response) = ui.allocate_exact_size(
					Vec2::splat(button),
					if can_send {
						egui::Sense::click()
					} else {
						egui::Sense::hover()
					},
				);
				let label = crate::i18n::translate("profiles-message-send");
				if session.message_pending {
					egui::Spinner::new()
						.size(16.0)
						.color(theme.muted)
						.paint_at(ui, rect.shrink(7.0));
				} else {
					if can_send {
						ui.painter().circle_filled(
							rect.center(),
							button / 2.0,
							if response.hovered() {
								colors.accent.gamma_multiply(0.85)
							} else {
								colors.accent
							},
						);
					}
					icons::paint(
						ui.painter(),
						Icon::Send,
						rect.shrink(8.0),
						if can_send {
							colors.accent_text
						} else {
							theme.muted.gamma_multiply(0.7)
						},
					);
				}
				if can_send {
					response
						.clone()
						.on_hover_cursor(egui::CursorIcon::PointingHand);
				}
				response.widget_info(|| {
					egui::WidgetInfo::labeled(egui::Role::Button, can_send, &label)
				});
				clicked = response.on_hover_text(label).clicked();
			});
		});
	// One quiet status line: progress, why sending is unavailable, or the length budget.
	let length = session.message_draft.chars().count();
	let hint = if session.message_pending {
		Some((
			crate::i18n::translate("profiles-message-sending"),
			theme.muted,
		))
	} else if !state.can_open_user_dm(user) && !state.user_action_pending() {
		Some((
			crate::i18n::translate("profiles-message-offline"),
			theme.text,
		))
	} else if length + 200 > client_core::MAX_CONTENT {
		Some((
			format!("{length} / {}", client_core::MAX_CONTENT),
			if length >= client_core::MAX_CONTENT {
				colors.danger
			} else {
				theme.muted
			},
		))
	} else {
		None
	};
	if let Some((text, color)) = hint {
		ui.add(egui::Label::new(RichText::new(text).size(11.0).color(color)).truncate());
	}
	session.message_height = ui.cursor().top() - top;
	// TextEdit caps Unicode characters, which also bounds UTF-8 bytes to four per character.
	if session.message_draft.capacity() > client_core::MAX_CONTENT * 4 {
		session.message_draft.shrink_to_fit();
	}
	if open_clicked && enabled {
		Some(Action::OpenDirect(user.clone()))
	} else if (enter || clicked)
		&& !session.message_pending
		&& !session.message_draft.trim().is_empty()
	{
		session.message_pending = true;
		Some(Action::SendMessage {
			user: user.clone(),
			content: session.message_draft.clone(),
		})
	} else {
		None
	}
}

/// Render the whole biography; spoiler reveals reset when the card shows another bio.
#[allow(clippy::too_many_arguments)]
fn biography(
	ui: &mut egui::Ui,
	user: Id,
	bio: &str,
	state: &State,
	avatars: &mut Avatars,
	opening: &mut Option<String>,
	formatted: &mut FormatCache,
	session: &mut ProfileSession,
) -> Option<User> {
	let identity = egui::Id::unique((user, bio));
	if session.bio_identity != Some(identity) {
		session.bio_identity = Some(identity);
		session.bio_revealed = 0;
	}
	let mut linked = ProfileSession::default();
	let mut surface = crate::select::Surface::new(ui, "profile-bio");
	formatted.get(user, bio).show_references(
		ui,
		opening,
		&[],
		None,
		&mut linked,
		(&[], &mut None, &state.guilds, &[]),
		(avatars, state.demo, &mut session.bio_revealed),
		&mut surface,
		crate::design::MessageCardSurface::Opaque,
	);
	surface.finish(ui);
	linked.open_user().cloned()
}

/// Shows the popout beside `anchor`; returns an action when the card wants to change or close.
#[allow(clippy::too_many_arguments)]
#[allow(dead_code)]
#[cfg(test)]
pub fn show(
	ui: &mut egui::Ui,
	user: &User,
	view: Option<&ProfileView>,
	state: &State,
	avatars: &mut Avatars,
	opening: &mut Option<String>,
	formatted: &mut FormatCache,
	confirm_links: bool,
	anchor: Pos2,
) -> Option<Action> {
	show_with_session(
		ui,
		user,
		view,
		state,
		avatars,
		opening,
		formatted,
		confirm_links,
		anchor,
		&mut ProfileSession::default(),
	)
}

/// Shows a card with one session-scoped footer draft and explicit biography expansion state.
#[allow(clippy::too_many_arguments)]
pub fn show_with_session(
	ui: &mut egui::Ui,
	user: &User,
	view: Option<&ProfileView>,
	state: &State,
	avatars: &mut Avatars,
	opening: &mut Option<String>,
	formatted: &mut FormatCache,
	confirm_links: bool,
	anchor: Pos2,
	session: &mut ProfileSession,
) -> Option<Action> {
	card_view(
		ui,
		user,
		(view, None),
		state,
		avatars,
		(opening, formatted, confirm_links),
		Some(anchor),
		session,
	)
}

/// The profile docked beside a direct message, like Discord's user profile panel: the same
/// card at the panel's width, scrolling inside it and never dismissed by outside clicks.
/// "View Full Profile" sets `session.full`; the caller opens the centred profile from it.
/// Without the open `view`, the card draws from `cached` profile data.
#[allow(clippy::too_many_arguments)]
pub fn show_docked(
	ui: &mut egui::Ui,
	user: &User,
	view: Option<&ProfileView>,
	cached: Option<&model::UserProfile>,
	state: &State,
	avatars: &mut Avatars,
	opening: &mut Option<String>,
	formatted: &mut FormatCache,
	confirm_links: bool,
	session: &mut ProfileSession,
) -> Option<Action> {
	card_view(
		ui,
		user,
		(view, cached),
		state,
		avatars,
		(opening, formatted, confirm_links),
		None,
		session,
	)
}

/// A popout at `anchor`, the centred full profile, or (without an anchor) the docked card.
#[allow(clippy::too_many_arguments)]
fn card_view(
	ui: &mut egui::Ui,
	user: &User,
	(view, cached): (Option<&ProfileView>, Option<&model::UserProfile>),
	state: &State,
	avatars: &mut Avatars,
	(opening, formatted, confirm_links): (&mut Option<String>, &mut FormatCache, bool),
	anchor: Option<Pos2>,
	session: &mut ProfileSession,
) -> Option<Action> {
	let docked = anchor.is_none();
	let anchor = anchor.unwrap_or_default();
	let dock_width = ui.available_width();
	let dock_height = ui.available_height();
	session.reconcile_card_input(state.generation, user.id);
	let colors = design::palette(ui);
	let viewport = ui.ctx().content_rect();
	let view = view.filter(|_| !user.webhook);
	let full = session.full && !user.webhook && !docked;
	let mut expand = full;
	let bounds = viewport.shrink(if full { 32.0 } else { 8.0 });
	let full_width = FULL_WIDTH.min(bounds.width());
	let split = full_width >= 700.0;
	let width = if split {
		(full_width - 72.0) * 0.46
	} else {
		full_width - 48.0
	};
	let (width, banner_height, avatar_size, pad) = if full {
		(width, FULL_BANNER, FULL_AVATAR, FULL_PAD)
	} else {
		(if docked { dock_width } else { WIDTH }, 105.0, AVATAR, PAD)
	};
	// Height shared by both full-profile columns below the close button.
	let column = ((bounds.height() - 48.0).max(80.0) - 36.0).min(FULL_MAX_COLUMN);
	let data = view
		.and_then(|v| v.data.as_ref())
		.or(cached.filter(|_| !user.webhook));
	// Overflow of an equipped frame beyond the card: top, bottom and each side.
	let frame_overflow = data
		.and_then(|d| d.frame.as_deref())
		.filter(|_| avatars.cosmetics.frames)
		.map(|frame| frame.overflow(width));
	// Docked, the frame's overhang stays inside the panel: the card narrows to make room.
	let (width, frame_overflow) = match frame_overflow {
		Some([_, _, side]) if docked => {
			let narrowed = (width - 2.0 * side).max(160.0);
			(
				narrowed,
				data.and_then(|d| d.frame.as_deref())
					.map(|frame| frame.overflow(narrowed)),
			)
		}
		_ => (width, frame_overflow),
	};
	// What the docked card and its frame may paint over: the panel, never the header above.
	let dock_clip = docked.then(|| ui.clip_rect());
	// Docked, the card is exactly the panel's height less the frame's overhang; its details
	// scroll inside it while the banner, frame, effect and footer stay where they are.
	let bounds = if docked {
		let [top, bottom, _] = frame_overflow.unwrap_or_default();
		Rect::from_min_size(
			ui.max_rect().min,
			vec2(width, (dock_height - top - bottom).max(200.0)),
		)
	} else {
		bounds
	};
	// The popout keeps an equipped frame's overflow on screen with the card.
	let bounds = match frame_overflow {
		Some([top, bottom, side]) if !full && !docked => {
			let framed = Rect::from_min_max(
				bounds.min + vec2(side, top),
				bounds.max - vec2(side, bottom),
			);
			if framed.is_positive() { framed } else { bounds }
		}
		_ => bounds,
	};
	let theme = Theme::new(&colors, data.and_then(|d| shown_theme_colors(ui.ctx(), d)));
	// The board column sits on the modal, not the profile theme, so it keeps app colors.
	let panel_theme = Theme::new(&colors, None);
	let guild = state
		.selected
		.and_then(|id| state.channels.iter().find(|c| c.id == id))
		.and_then(|c| c.guild);
	let (status, custom, activities, clients) = if user.webhook {
		(None, None, [].as_slice(), model::ClientPlatforms::default())
	} else {
		let (status, custom, activities, clients) = presence(state, user.id, guild);
		// A guild row without a status defers to the friend's or recipient's own presence,
		// with its platforms so the phone shows.
		let (status, clients) = match (status, state.presence_for(user.id)) {
			(None, Some(direct)) if direct.status.is_some() => {
				(direct.status.as_deref(), direct.clients)
			}
			_ => (status, clients),
		};
		(
			shown_status(state, user.id, status),
			custom,
			activities,
			clients,
		)
	};
	let in_voice = !user.webhook && user_in_voice(state, user.id);
	let spot = in_voice
		.then(|| voice_spot(state, user.id, session.calls_blocked))
		.flatten();
	let dm_channel = state
		.channels
		.iter()
		.find(|c| c.kind == 1 && c.recipients.iter().any(|u| u.id == user.id))
		.map(|c| c.id);
	let mut action = None;
	let menu_id = egui::Id::unique(("user-profile-more", user.id, docked));
	// A menu that was already open owns Escape and clicks on its own items this frame. Role
	// chip menus may extend past the card, so any open popup keeps the card open too.
	let menu_open =
		egui::Popup::is_id_open(ui.ctx(), menu_id) || egui::Popup::is_any_open(ui.ctx());
	// The mutuals side panel stays open across frames until toggled, dismissed or navigated.
	let mutuals_id = egui::Id::unique(("profile-mutuals", user.id, docked));
	let mut mutuals = ui.ctx().data(|d| d.get_temp::<Mutuals>(mutuals_id));
	let mut mutual_anchor = None;
	let mut mutual_links = Vec::new();
	let mut full_tab = session.full_tab;
	let voice_card_shown = spot.is_some() && (!full || full_tab == FullTab::Activity);
	let mut panel_action = None;
	let mut close = false;
	// Docked, the card's surface, frame and effect stay fixed at the panel's size while
	// everything from the banner down scrolls inside it, above a pinned footer.
	const DOCK_FOOTER: f32 = 52.0;
	let dock_card = docked.then(|| {
		let [top, _, side] = frame_overflow.unwrap_or_default();
		Rect::from_min_size(
			ui.max_rect().min + vec2(side, top),
			vec2(width, bounds.height()),
		)
	});
	let dock_layers = docked.then(|| {
		(
			ui.painter().add(egui::Shape::Noop),
			ui.painter().add(egui::Shape::Noop),
		)
	});
	let own_card = state.user.as_ref().is_some_and(|own| own.id == user.id);
	let catalog = data.and_then(|d| d.badge_catalog.as_deref());
	// A clicked badge: where to anchor the menu and which badge it was.
	let mut badge_click: Option<(Pos2, Option<u32>)> = None;
	let card_spotify = session.spotify.clone();
	let mut card = |ui: &mut egui::Ui, avatars: &mut Avatars| {
		ui.set_width(width);
		ui.set_max_width(width);
		if !docked {
			// Area remembers its previous size; let details grow beyond a short prior profile.
			ui.set_max_height(bounds.height());
		}
		if full && split {
			// The identity column spans the modal like the board beside it.
			ui.set_min_height(column);
		}
		ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
		// Cross-label drag selection paints stray highlights in this dense card.
		ui.style_mut().interaction.selectable_labels = false;
		// Back frame layers sit behind the card; front layers and the effect cover it.
		let (frame_back, background) = dock_layers.unwrap_or_else(|| {
			(
				ui.painter().add(egui::Shape::Noop),
				ui.painter().add(egui::Shape::Noop),
			)
		});
		{
			// egui resolves strong, button and spinner colors from the widget strokes rather
			// than the override, so a bright theme needs every stroke recolored too.
			let visuals = ui.visuals_mut();
			visuals.override_text_color = Some(theme.text);
			visuals.hyperlink_color = theme.link;
			let widgets = &mut visuals.widgets;
			for widget in [
				&mut widgets.noninteractive,
				&mut widgets.inactive,
				&mut widgets.hovered,
				&mut widgets.active,
				&mut widgets.open,
			] {
				widget.fg_stroke.color = theme.text;
				widget.bg_stroke = Stroke::NONE;
			}
			widgets.inactive.weak_bg_fill = theme.chip;
			widgets.hovered.weak_bg_fill = theme.chip_hover;
			widgets.active.weak_bg_fill = theme.chip_hover;
		}

		// Header: banner, overlapping avatar with presence, badge pill.
		let has_banner = data.as_ref().and_then(|d| d.banner_url()).is_some();
		let sense = if has_banner {
			egui::Sense::click()
		} else {
			egui::Sense::hover()
		};
		// Discord heads a profile that is private to this viewer with a locked strip.
		let private = data.is_some_and(|d| d.private);
		// The height budget starts here, so it includes the strip above the banner.
		let header_top = ui.cursor().top();
		if private {
			let (strip, _) = ui.allocate_exact_size(vec2(width, 30.0), egui::Sense::hover());
			ui.painter().rect_filled(
				strip,
				CornerRadius {
					nw: RADIUS,
					ne: RADIUS,
					sw: 0,
					se: 0,
				},
				theme.panel,
			);
			let label = ui.painter().layout_no_wrap(
				crate::i18n::translate("profiles-private-profile"),
				egui::FontId::new(13.0, design::semibold_family(ui.ctx())),
				theme.text,
			);
			let lock = 14.0;
			let start = strip.center().x - (lock + 6.0 + label.size().x) * 0.5;
			icons::paint(
				ui.painter(),
				Icon::Lock,
				Rect::from_center_size(
					pos2(start + lock * 0.5, strip.center().y),
					Vec2::splat(lock),
				),
				theme.text,
			);
			ui.painter().galley(
				pos2(start + lock + 6.0, strip.center().y - label.size().y * 0.5),
				label,
				theme.text,
			);
			ui.add_space(-ui.spacing().item_spacing.y);
		}
		let (banner, banner_response) = ui.allocate_exact_size(vec2(width, banner_height), sense);
		let top_corners = if private {
			CornerRadius::ZERO
		} else {
			CornerRadius {
				nw: RADIUS,
				ne: RADIUS,
				sw: 0,
				se: 0,
			}
		};
		if let Some(data) = data {
			avatars.paint_banner(ui, data, banner, top_corners, state.demo);
		} else {
			ui.painter().rect_filled(banner, top_corners, colors.raised);
		}
		// Action circles in the banner's top-right corner: add friend, then the overflow menu.
		let circles = Rect::from_min_size(
			pos2(
				banner.right() - PAD - 2.0 * CIRCLE - 8.0,
				banner.top() + PAD,
			),
			vec2(2.0 * CIRCLE + 8.0, CIRCLE),
		);
		if !full {
			ui.scope_builder(
				UiBuilder::new()
					.max_rect(circles)
					.layout(egui::Layout::right_to_left(egui::Align::Center)),
				|ui| {
					ui.spacing_mut().item_spacing.x = 8.0;
					let more = header_circle(ui, Icon::More, "profiles-show-more", true);
					let menu_guild = data
						.and_then(|d| d.guild.as_ref().map(|g| g.guild))
						.or_else(|| view.and_then(|v| v.guild))
						.filter(|guild| state.guild(*guild).is_some());
					egui::Popup::menu(&more).id(menu_id).show(|ui| {
						if let Some(picked) =
							more_menu(ui, state, user, dm_channel, menu_guild, &mut expand)
						{
							action = Some(picked);
						}
					});
					if let Some(friend_action) = friend_button(ui, state, user, true) {
						action = Some(friend_action);
					}
				},
			);
		}

		let avatar_rect = Rect::from_min_size(
			banner.left_bottom() + vec2(pad + 4.0, -avatar_size * 0.5 - 6.0),
			Vec2::splat(avatar_size),
		);
		if has_banner {
			let pointer_in_subwidgets = ui.input(|i| {
				i.pointer.hover_pos().is_some_and(|pos| {
					(!full && circles.contains(pos)) || avatar_rect.contains(pos)
				})
			});
			let banner_response = if !pointer_in_subwidgets {
				banner_response
					.on_hover_cursor(egui::CursorIcon::ZoomIn)
					.on_hover_text(crate::i18n::translate("profiles-show-view-banner"))
			} else {
				banner_response
			};
			banner_response.widget_info(|| {
				egui::WidgetInfo::labeled(
					egui::Role::Button,
					true,
					crate::i18n::translate("profiles-show-view-banner"),
				)
			});
			let pointer_interact_in_subwidgets = ui.input(|i| {
				i.pointer.interact_pos().is_some_and(|pos| {
					(!full && circles.contains(pos)) || avatar_rect.contains(pos)
				})
			});
			if banner_response.clicked()
				&& !pointer_interact_in_subwidgets
				&& let Some(data) = data
				&& let Some(url) = data.banner_url()
			{
				action = Some(Action::Banner(model::EmbedMedia {
					url: Some(url),
					width: 2048,
					height: 1024,
					..Default::default()
				}));
			}
		}
		ui.painter().circle_filled(
			avatar_rect.center(),
			avatar_size * 0.5 + AVATAR_RING,
			theme.card,
		);
		let pointer_on_presence = pointer_on_presence(
			status,
			clients,
			avatar_rect,
			ui.input(|input| input.pointer.hover_pos()),
		);
		ui.scope_builder(UiBuilder::new().max_rect(avatar_rect), |ui| {
			let mut response = avatars.with_avatar_animation(true, |avatars| {
				if let Some(data) = data {
					avatars.show_profile_avatar(ui, data, avatar_size, state.demo)
				} else {
					avatars.show(ui, user, avatar_size, state.demo)
				}
			});
			let image_avatar = full || user.webhook;
			let label = crate::i18n::translate(if image_avatar {
				"profiles-show-view-profile-picture"
			} else {
				"profiles-view-full-profile"
			});
			response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
			if !pointer_on_presence {
				response = response
					.on_hover_cursor(if image_avatar {
						egui::CursorIcon::ZoomIn
					} else {
						egui::CursorIcon::PointingHand
					})
					.on_hover_text(label);
			}
			if response.clicked() && !pointer_on_presence && !image_avatar {
				expand = true;
			} else if response.clicked() && !pointer_on_presence {
				const AVATAR_VIEW_EDGE: u32 = 2048;
				let mut url = data.map_or(user, |data| &data.user).avatar_url();
				if let Some(data) = data
					&& let Some(member) = data.guild.as_ref()
					&& let Some(hash) = member
						.avatar
						.as_deref()
						.filter(|hash| model::valid_avatar_hash(hash))
				{
					let ext = if hash.starts_with("a_") { "gif" } else { "png" };
					url = format!(
						"https://cdn.discordapp.com/guilds/{}/users/{}/avatars/{hash}.{ext}?size=128",
						member.guild, data.user.id
					);
				}
				let grid = if url.contains("size=128") {
					url = url.replace("size=128", &format!("size={AVATAR_VIEW_EDGE}"));
					crate::attachments::PixelGrid::Declared
				} else {
					crate::attachments::PixelGrid::Decoded
				};
				action = Some(Action::Avatar {
					media: model::EmbedMedia {
						url: Some(url),
						width: AVATAR_VIEW_EDGE,
						height: AVATAR_VIEW_EDGE,
						..Default::default()
					},
					points: avatar_size,
					grid,
				});
			}
		});
		if let Some(status) = status {
			presence_badge(ui, avatar_rect, status, clients, theme.card);
		}
		// Discord shows the custom status as a thought bubble beside the avatar.
		let own = state.user.as_ref().is_some_and(|own| own.id == user.id);
		let thought = if own {
			(!session.own_status.trim().is_empty()).then(|| session.own_status.clone())
		} else {
			custom
				.filter(|text| !text.trim().is_empty())
				.map(str::to_owned)
		};
		let mut header_bottom = avatar_rect.bottom();
		if let Some(text) = thought.as_deref()
			&& let Some((bubble, picked)) =
				status_bubble(ui, avatar_rect, banner, &theme, text, (full, own))
		{
			header_bottom = header_bottom.max(bubble.bottom());
			if picked.is_some() {
				action = picked;
			}
		}
		let shown = data.map_or_else(Vec::new, |d| {
			model::badges::displayed_badges(&d.badges, catalog)
		});
		let (icon_badges, text_badges): (Vec<_>, Vec<_>) =
			shown.iter().partition(|b| b.icon_key().is_some());
		// The account can reach its hidden badges even when none are shown.
		let manage_badges = own_card
			&& icon_badges.is_empty()
			&& catalog.is_some_and(|c| c.owned().next().is_some());
		// The full profile lists badges inline after the username instead.
		// With a status bubble in its place, the popout lists badges under the name instead.
		if (!icon_badges.is_empty() || manage_badges) && !full && thought.is_none() {
			const BADGE: f32 = 22.0;
			let right = banner.right() - PAD;
			let count = icon_badges.len().max(1) as f32;
			let width = (count * BADGE + (count - 1.0) * 4.0 + 12.0)
				.min(right - avatar_rect.right() - 12.0);
			let pill = Rect::from_min_max(
				pos2(right - width, banner.bottom() + 8.0),
				pos2(right, banner.bottom() + 200.0),
			);
			let response = ui.scope_builder(UiBuilder::new().max_rect(pill), |ui| {
				egui::Frame::new()
					.fill(theme.panel)
					.corner_radius(RADIUS)
					.inner_margin(6)
					.show(ui, |ui| {
						ui.set_width(width - 12.0);
						ui.horizontal_wrapped(|ui| {
							ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
							for badge in &icon_badges {
								let response = crate::badges::badge_icon(
									ui, avatars, badge, catalog, BADGE, state.demo,
								);
								if response.clicked() {
									badge_click =
										Some((response.rect.left_bottom(), badge.number()));
								}
							}
							if manage_badges {
								let response = icons::button(
									ui,
									Icon::Sparkle,
									BADGE,
									&crate::i18n::translate("badges-manage"),
								);
								if response.clicked() {
									badge_click = Some((response.rect.left_bottom(), None));
								}
							}
						});
					});
			});
			header_bottom = header_bottom.max(response.response.rect.bottom());
		}
		ui.add_space((header_bottom + if full { 16.0 } else { 10.0 } - ui.cursor().top()).max(0.0));

		egui::Frame::new()
			.inner_margin(egui::Margin {
				left: pad as i8,
				right: pad as i8,
				top: 0,
				bottom: pad as i8,
			})
			.show(ui, |ui| {
				ui.spacing_mut().item_spacing.y = 8.0;
				// Reserve space only for footer rows that are actually displayed.
				let message_target = !user.webhook
					&& state.user.as_ref().is_some_and(|own| own.id != user.id)
					&& state.user_blocked(user.id) != Some(true);
				let own = state.user.as_ref().is_some_and(|own| own.id == user.id);
				let has_action = own || message_target || user.webhook;
				let footer = if full {
					0.0
				} else if message_target && !own && !docked {
					session.message_height.max(32.0) + 8.0
				} else if has_action {
					40.0
				} else {
					0.0
				};
				// The full profile sits directly on its themed column instead of a nested box.
				egui::Frame::new()
					.fill(if full {
						Color32::TRANSPARENT
					} else {
						theme.panel
					})
					.corner_radius(RADIUS)
					.inner_margin(if full { 0 } else { 12 })
					.show(ui, |ui| {
						ui.set_width(ui.available_width());
						ui.spacing_mut().item_spacing = vec2(6.0, 3.0);
						if view.is_some_and(|v| v.error.is_some())
							|| data.is_some_and(|data| data.limited)
						{
							design::notice(
								ui,
								design::Level::Warning,
								&crate::i18n::translate(
									"profiles-show-unable-to-load-parts-of-profile",
								),
							);
							ui.add_space(6.0);
						}
						let display = data
							.and_then(|p| {
								p.guild
									.as_ref()
									.and_then(|g| g.nick.as_deref())
									.or(state.friend_nickname(user.id))
									.or(p.global_name.as_deref())
							})
							.unwrap_or_else(|| state.user_display_name(user));
						let display = display.split_whitespace().collect::<Vec<_>>().join(" ");
						// Ordinary user payloads already carry the server identity. Keep it visible
						// while the extended profile loads or when that optional request fails.
						let clan = data
							.map(|data| data.clan.as_ref())
							.unwrap_or(user.primary_guild.as_deref())
							.filter(|_| !avatars.cosmetics.hide_clan_tags);
						let tag_width = clan.filter(|_| !full).map_or(0.0, |clan| {
							ui.painter()
								.layout_no_wrap(
									clan.tag.clone(),
									egui::FontId::proportional(12.0),
									theme.text,
								)
								.size()
								.x
								+ 38.0
						});
						ui.horizontal(|ui| {
							ui.spacing_mut().item_spacing.x = 8.0;
							ui.allocate_ui_with_layout(
								vec2(
									(ui.available_width() - tag_width).max(0.0),
									if full { 34.0 } else { 24.0 },
								),
								egui::Layout::left_to_right(egui::Align::Center),
								|ui| {
									// Like Discord, the profile name stays neutral (roles show as
									// chips) unless the account wears a Nitro name style.
									crate::name_styles::label(
										ui,
										crate::name_styles::style(
											data.map_or(user, |data| &data.user),
										),
										&display,
										egui::FontId::new(
											if full { 26.0 } else { 20.0 },
											design::semibold_family(ui.ctx()),
										),
										None,
										if full { theme.card } else { theme.panel },
										theme.text,
										egui::Sense::hover(),
										true,
										true,
									);
								},
							);
							if let Some(clan) = clan.filter(|_| !full) {
								let chip = clan_chip(ui, &theme, avatars, clan, state.demo);
								if chip.clicked() {
									action = Some(Action::GuildTag {
										tag: clan.clone(),
										anchor: chip.rect,
									});
								}
							}
						});
						let mut identity = Vec::new();
						if let Some(data) = data {
							identity.push(if data.user.discriminator > 0 {
								format!("{}#{:04}", data.username, data.user.discriminator)
							} else {
								data.username.clone()
							});
							let pronouns = data
								.guild
								.as_ref()
								.map(|g| g.pronouns.as_str())
								.filter(|s| !s.is_empty())
								.unwrap_or(&data.pronouns);
							if !pronouns.is_empty() {
								identity.push(pronouns.to_owned());
							}
						} else if user.webhook {
							identity.push("Webhook".into());
						} else {
							identity.push(user.name.clone());
						}
						if full {
							// Username, pronouns, server tag and badges share one wrapping row.
							ui.horizontal_wrapped(|ui| {
								ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
								ui.add(
									egui::Label::new(
										RichText::new(identity.join(" • ")).size(15.0),
									)
									.selectable(true),
								);
								if let Some(clan) = clan {
									let chip = clan_chip(ui, &theme, avatars, clan, state.demo);
									if chip.clicked() {
										action = Some(Action::GuildTag {
											tag: clan.clone(),
											anchor: chip.rect,
										});
									}
								}
								for badge in &icon_badges {
									let response = crate::badges::badge_icon(
										ui, avatars, badge, catalog, 22.0, state.demo,
									);
									if response.clicked() {
										badge_click =
											Some((response.rect.left_bottom(), badge.number()));
									}
								}
								if manage_badges {
									let response = icons::button(
										ui,
										Icon::Sparkle,
										22.0,
										&crate::i18n::translate("badges-manage"),
									);
									if response.clicked() {
										badge_click = Some((response.rect.left_bottom(), None));
									}
								}
							});
						} else {
							ui.add(
								egui::Label::new(
									RichText::new(identity.join(" • "))
										.size(14.0)
										.color(theme.muted),
								)
								.truncate()
								.selectable(true),
							);
							if thought.is_some() && (!icon_badges.is_empty() || manage_badges) {
								ui.horizontal_wrapped(|ui| {
									ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
									for badge in &icon_badges {
										let response = crate::badges::badge_icon(
											ui, avatars, badge, catalog, 20.0, state.demo,
										);
										if response.clicked() {
											badge_click =
												Some((response.rect.left_bottom(), badge.number()));
										}
									}
									if manage_badges {
										let response = icons::button(
											ui,
											Icon::Sparkle,
											20.0,
											&crate::i18n::translate("badges-manage"),
										);
										if response.clicked() {
											badge_click = Some((response.rect.left_bottom(), None));
										}
									}
								});
							}
						}

						if full {
							ui.add_space(16.0);
							ui.horizontal_wrapped(|ui| {
								ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
								if let Some(picked) = friend_button(ui, state, user, false) {
									action = Some(picked);
								}
								if !own
									&& ui
										.add_enabled_ui(state.can_open_user_dm(user), |ui| {
											square_action(
												ui,
												&theme,
												Icon::Forum,
												"profiles-message-send",
											)
										})
										.inner
										.clicked()
								{
									action = Some(Action::Menu(crate::user_menu::Action::Message(
										user.clone(),
									)));
								}
								let more =
									square_action(ui, &theme, Icon::More, "profiles-show-more");
								let menu_guild = data
									.and_then(|d| d.guild.as_ref().map(|g| g.guild))
									.or_else(|| view.and_then(|v| v.guild))
									.filter(|guild| state.guild(*guild).is_some());
								egui::Popup::menu(&more).id(menu_id).show(|ui| {
									if let Some(picked) = more_menu(
										ui,
										state,
										user,
										dm_channel,
										menu_guild,
										&mut expand,
									) {
										action = Some(picked);
									}
								});
							});
							ui.add_space(12.0);
						}
						if !text_badges.is_empty() {
							ui.add_space(2.0);
							ui.horizontal_wrapped(|ui| {
								ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
								for badge in &text_badges {
									egui::Frame::new()
										.fill(theme.chip)
										.corner_radius(6)
										.inner_margin(egui::Margin::symmetric(6, 2))
										.show(ui, |ui| {
											ui.label(RichText::new(&badge.description).size(11.0));
										})
										.response
										.on_hover_text(&badge.id);
								}
							});
						}
						if let Some(data) = data.filter(|data| {
							!full
								&& !own
								&& (!data.mutual_guilds.is_empty()
									|| !data.mutual_friends.is_empty())
						}) {
							ui.add_space(4.0);
							// Wrap: translated labels (e.g. Czech) can outgrow the fixed card width.
							ui.horizontal_wrapped(|ui| {
								ui.spacing_mut().item_spacing = vec2(16.0, 4.0);
								for (kind, count, icon, one, many) in [
									(
										Mutuals::Servers,
										data.mutual_guilds.len(),
										Icon::Servers,
										"profiles-show-mutual-server",
										"profiles-show-mutual-servers",
									),
									(
										Mutuals::Friends,
										data.mutual_friends.len(),
										Icon::People,
										"profiles-show-mutual-friend",
										"profiles-show-mutual-friends",
									),
								] {
									if count == 0 {
										continue;
									}
									let key = if count == 1 { one } else { many };
									let link = mutual_link(
										ui,
										&theme,
										icon,
										format!("{count} {}", crate::i18n::translate(key)),
									);
									if link.clicked() {
										mutuals = (mutuals != Some(kind)).then_some(kind);
									}
									if mutuals == Some(kind) {
										mutual_anchor = Some(link.rect);
									}
									mutual_links.push(link.rect);
								}
							});
						}
						// The "In voice" card says it already when it is on screen.
						if in_voice && !voice_card_shown {
							ui.add_space(4.0);
							ui.horizontal(|ui| {
								ui.spacing_mut().item_spacing.x = 4.0;
								voice_badge(ui, in_voice, false);
							});
						}
						// Until the first profile arrives, its always-present sections are sketched
						// where the details list them. Reloading a profile already shown keeps it
						// on screen without a placeholder or spinner (owner decision).
						let pending =
							!user.webhook && data.is_none() && view.is_none_or(|view| view.loading);
						if let Some(error) = view.and_then(|v| v.error) {
							ui.add_space(4.0);
							if ui
								.small_button(crate::i18n::translate("profiles-show-retry-profile"))
								.on_hover_text(error)
								.clicked()
							{
								action = Some(Action::Retry);
							}
						}
						if data.is_some() || pending || !activities.is_empty() || spot.is_some() {
							if full {
								ui.add_space(8.0);
							} else {
								divider(ui, &theme);
							}
							let used = ui.cursor().top() - header_top;
							// No floor here: a busy profile (many badges, connections, a long
							// bio) must still fit `bounds`, or the card's rounded bottom
							// corner renders past the window edge and looks square.
							let max_height = if full || docked {
								f32::INFINITY
							} else {
								(bounds.height() - used - footer - 48.0).max(0.0)
							};
							let details = |ui: &mut egui::Ui| {
								ui.spacing_mut().item_spacing.y = 4.0;
								let body = if full { 15.0 } else { 13.0 };
								let mut sections = 0;
								if !full && !activities.is_empty() {
									sections += 1;
									activity_list(
										ui,
										egui::Id::unique(("profile-activity", user.id, docked)),
										activities,
										avatars,
										state.demo,
										(theme.chip, theme.muted),
									);
								}
								if !full
									&& let Some(picked) = spotify_controls(
										ui,
										&card_spotify,
										Some(user.id),
										state,
										activities,
									) {
									action = Some(picked);
								}
								if !full && let Some(spot) = &spot {
									if !activities.is_empty() {
										ui.add_space(4.0);
									}
									sections += 1;
									if let Some(picked) = voice_card(
										ui,
										state,
										user,
										spot,
										avatars,
										(&theme, theme.chip),
									) {
										action = Some(picked);
									}
								}
								if pending {
									pending_sections(
										ui,
										&mut sections,
										full,
										!own && !crate::interface_tweaks::on(
											ui.ctx(),
											extensions::InterfaceTweak::HiddenProfileNotes,
										),
									);
								}
								if let Some(data) = data.filter(|d| d.private) {
									// The service withheld the rest; say so, like Discord.
									egui::Frame::new()
										.fill(theme.chip)
										.corner_radius(RADIUS)
										.inner_margin(12)
										.show(ui, |ui| {
											ui.set_width(ui.available_width());
											ui.add(
												egui::Label::new(
													RichText::new(crate::i18n::translate_args(
														"profiles-private-notice",
														&[(
															"name",
															state.user_display_name(&data.user),
														)],
													))
													.size(body),
												)
												.wrap(),
											);
										});
									sections += 1;
								}
								if let Some(data) = data {
									let bio = data
										.guild
										.as_ref()
										.map(|g| g.bio.as_str())
										.filter(|s| !s.is_empty())
										.unwrap_or(&data.bio);
									if !bio.is_empty() {
										section(
											ui,
											&theme,
											&mut sections,
											"profiles-show-about-me",
											full,
										);
										if let Some(next) = biography(
											ui, user.id, bio, state, avatars, opening, formatted,
											session,
										) {
											action = Some(Action::Profile(next));
										}
									}
									if let Some(guild) = data.guild.as_ref() {
										let roles = state.profile_roles(data.user.id, guild);
										if !roles.is_empty()
											|| !state
												.member_menu_roles(guild.guild, data.user.id)
												.is_empty()
										{
											section(
												ui,
												&theme,
												&mut sections,
												"profiles-show-roles",
												full,
											);
											if let Some(picked) =
												role_chips(ui, &theme, state, data.user.id, guild)
											{
												action = Some(Action::Menu(picked));
											}
										}
									}
									if !data.private {
										section(
											ui,
											&theme,
											&mut sections,
											"profiles-show-member-since",
											full,
										);
										ui.horizontal_wrapped(|ui| {
											ui.spacing_mut().item_spacing.x = 6.0;
											if let Some(date) = creation_date(user.id) {
												icons::inline(
													ui,
													Icon::Calendar,
													16.0,
													theme.muted,
												);
												ui.label(RichText::new(date).size(body));
											}
											if let Some(joined) = data
												.guild
												.as_ref()
												.and_then(|g| g.joined_at.as_deref())
											{
												let server = data
													.guild
													.as_ref()
													.and_then(|g| {
														state
															.guilds
															.iter()
															.find(|known| known.id == g.guild)
													})
													.map_or_else(
														|| {
															crate::i18n::translate(
																"profiles-show-server-2",
															)
														},
														|g| g.name.clone(),
													);
												ui.label(
													RichText::new("•")
														.size(body)
														.color(theme.muted),
												);
												ui.label(
													RichText::new(format!(
														"{server} {}",
														joined.split('T').next().unwrap_or(joined)
													))
													.size(body),
												);
											}
										});
									}
									if let Some(since) =
										state.friend_since(user.id).and_then(local_date)
									{
										section(
											ui,
											&theme,
											&mut sections,
											"profiles-show-friends-since",
											full,
										);
										ui.horizontal(|ui| {
											ui.spacing_mut().item_spacing.x = 6.0;
											icons::inline(ui, Icon::People, 16.0, theme.muted);
											ui.label(RichText::new(since).size(body));
										});
									}
									if full && !data.connections.is_empty() {
										section(
											ui,
											&theme,
											&mut sections,
											"profiles-show-connections",
											full,
										);
										connection_icons(
											ui,
											&theme,
											&data.connections,
											opening,
											full,
										);
									}
									// Discord keeps the private note at the bottom of the profile.
									if !own
										&& !user.webhook
										&& !data.private
										&& !crate::interface_tweaks::on(
											ui.ctx(),
											extensions::InterfaceTweak::HiddenProfileNotes,
										) {
										section(
											ui,
											&theme,
											&mut sections,
											"profiles-show-note",
											full,
										);
										let note = state
											.user_note(user.id)
											.filter(|note| !note.trim().is_empty());
										let text = note.map_or_else(
											|| {
												RichText::new(crate::i18n::translate(
													"profiles-show-note-hint",
												))
												.color(theme.muted)
											},
											RichText::new,
										);
										let enabled = actions_enabled(state);
										let response = ui
											.add(egui::Label::new(text.size(body)).wrap().sense(
												if enabled {
													egui::Sense::click()
												} else {
													egui::Sense::hover()
												},
											))
											.on_hover_text(crate::i18n::translate(
												"profiles-show-note-only-you",
											));
										if enabled
											&& response
												.on_hover_cursor(egui::CursorIcon::PointingHand)
												.clicked()
										{
											action = Some(Action::Menu(
												crate::user_menu::Action::Note(user.clone()),
											));
										}
									}
								}
							};
							if full {
								ui.push_id("profile-details", details);
							} else {
								egui::ScrollArea::vertical()
									.id_salt("profile-details")
									.max_height(max_height)
									.auto_shrink([false, true])
									.show(ui, details);
							}
						}
					});
				// Footer: one full-width primary action when available. The docked card
				// draws its own below the scrolling content.
				if docked {
				} else if state.user.as_ref().is_some_and(|own| own.id == user.id) {
					let edit_guild = data
						.and_then(|d| d.guild.as_ref().map(|g| g.guild))
						.or_else(|| view.and_then(|v| v.guild))
						.filter(|guild| state.guild(*guild).is_some());
					let label = crate::i18n::translate(if edit_guild.is_some() {
						"profiles-show-edit-server-profile"
					} else {
						"profiles-show-edit-profile"
					});
					if ui
						.add_sized(
							[ui.available_width(), 32.0],
							egui::Button::new(
								RichText::new(label)
									.family(design::ink_family(
										ui,
										design::Weight::Medium,
										colors.accent_text,
										colors.accent,
									))
									.color(colors.accent_text),
							)
							.fill(colors.accent)
							.stroke(Stroke::NONE)
							.corner_radius(RADIUS),
						)
						.clicked()
					{
						action = Some(edit_guild.map_or(Action::Edit, Action::EditServer));
					}
				} else if message_target && !full {
					if let Some(submitted) = message_input(ui, user, state, session, &theme) {
						action = Some(submitted);
					}
				} else if user.webhook
					&& ui
						.add_sized(
							[ui.available_width(), 32.0],
							egui::Button::new(
								RichText::new(crate::i18n::translate(
									"profiles-show-copy-webhook-id",
								))
								.size(13.0)
								.strong(),
							)
							.corner_radius(RADIUS),
						)
						.clicked()
				{
					ui.ctx().copy_text(user.id.to_string());
				}
				if state.demo {
					ui.label(
						RichText::new(crate::i18n::translate(
							"profiles-show-offline-preview-synthetic",
						))
						.size(11.0)
						.color(theme.muted),
					);
				}
			});
		let rect = dock_card.unwrap_or_else(|| ui.min_rect());
		if !docked {
			ui.painter().set(background, theme.background(rect));
		}
		// The private strip and banner span the card, so its outline goes back over them.
		ui.painter().rect_stroke(
			rect,
			RADIUS,
			Stroke::new(1.0, theme.border),
			egui::StrokeKind::Inside,
		);
		if let Some(data) = data {
			paint_collectibles(
				ui,
				avatars,
				data,
				rect,
				frame_back,
				(full, dock_clip),
				state.demo,
			);
		}
	};
	let rect = if full {
		let id = egui::Id::unique("user-profile-full");
		let modal = egui::Modal::new(id)
			.backdrop_color(crate::dialog::backdrop(ui.ctx()))
			.frame(
				egui::Frame::new()
					.fill(colors.sidebar)
					.corner_radius(12)
					.inner_margin(24),
			)
			.show(ui.ctx(), |ui| {
				ui.set_width(full_width - 48.0);
				let origin = ui.cursor().min;
				let close_rect = Rect::from_min_size(
					pos2(origin.x + ui.available_width() - 28.0, origin.y),
					Vec2::splat(28.0),
				);
				ui.scope_builder(UiBuilder::new().max_rect(close_rect), |ui| {
					close = icons::button(ui, Icon::Close, 28.0, "Close").clicked();
				});
				ui.add_space(4.0);
				egui::ScrollArea::vertical()
					.id_salt(("full-profile-content", user.id))
					.max_height(column)
					// Keep the modal tall enough to grow after showing a short profile.
					.min_scrolled_height(column)
					.auto_shrink([false, false])
					.show(ui, |ui| {
						if split {
							ui.horizontal_top(|ui| {
								ui.spacing_mut().item_spacing.x = 24.0;
								ui.allocate_ui_with_layout(
									vec2(width, column),
									egui::Layout::top_down(egui::Align::Min),
									|ui| {
										if let Some([top, ..]) = frame_overflow {
											ui.add_space(top);
										}
										card(ui, avatars);
										// Painted overflow does not grow the scroll area.
										if let Some([_, bottom, _]) = frame_overflow {
											ui.add_space(bottom);
										}
									},
								);
								ui.allocate_ui_with_layout(
									vec2(ui.available_width(), column),
									egui::Layout::top_down(egui::Align::Min),
									|ui| {
										panel_action = full_panel(
											ui,
											&mut full_tab,
											data,
											view,
											state,
											activities,
											spot.as_ref().map(|spot| (user, spot)),
											avatars,
											&panel_theme,
											&card_spotify,
										);
									},
								);
							});
						} else {
							if let Some([top, ..]) = frame_overflow {
								ui.add_space(top);
							}
							card(ui, avatars);
							ui.add_space(
								frame_overflow.map_or(20.0, |[_, bottom, _]| bottom + 20.0),
							);
							panel_action = full_panel(
								ui,
								&mut full_tab,
								data,
								view,
								state,
								activities,
								spot.as_ref().map(|spot| (user, spot)),
								avatars,
								&panel_theme,
								&card_spotify,
							);
						}
					});
			});
		// A centred modal positions itself from the previous pass's size; settle before showing.
		let size = modal.response.rect.size();
		let key = id.with(("settled", user.id));
		let settled = ui
			.ctx()
			.data(|data| data.get_temp::<Vec2>(key))
			.is_some_and(|previous| (previous - size).length() < 0.5);
		if !settled {
			ui.ctx().data_mut(|data| data.insert_temp(key, size));
			if !ui.ctx().will_discard() {
				ui.ctx().request_discard("full profile layout settling");
			}
		}
		modal.response.rect
	} else if let (Some(card_rect), Some((_, background))) = (dock_card, dock_layers) {
		ui.painter().set(background, theme.background(card_rect));
		let content = Rect::from_min_max(
			card_rect.min,
			pos2(card_rect.right(), card_rect.bottom() - DOCK_FOOTER),
		);
		ui.scope_builder(UiBuilder::new().max_rect(content), |ui| {
			egui::ScrollArea::vertical()
				.id_salt(("docked-profile", user.id))
				.max_height(content.height())
				.auto_shrink([false, false])
				.show(ui, |ui| card(ui, avatars));
		});
		// Beside the conversation itself, the card offers the full profile, not a message box.
		if !user.webhook {
			let footer = Rect::from_min_max(
				pos2(card_rect.left() + PAD, content.bottom() + 8.0),
				pos2(card_rect.right() - PAD, card_rect.bottom() - 8.0),
			);
			let button = ui.put(
				footer,
				egui::Button::new(
					RichText::new(crate::i18n::translate("view-full-profile")).color(theme.text),
				)
				.fill(theme.chip)
				.stroke(Stroke::NONE)
				.corner_radius(RADIUS),
			);
			if button.clicked() {
				expand = true;
			}
		}
		card_rect
	} else {
		let x = if anchor.x + 12.0 + width <= bounds.right() {
			anchor.x + 12.0
		} else {
			(anchor.x - 12.0 - width).max(bounds.left())
		};
		egui::Area::new(egui::Id::unique("user-profile-popout"))
			.kind(egui::UiKind::Popup)
			.order(egui::Order::Foreground)
			.fixed_pos(pos2(x, (anchor.y - 40.0).max(bounds.top())))
			.constrain_to(bounds)
			.interactable(true)
			.show(ui.ctx(), |ui| card(ui, avatars))
			.response
			.rect
	};
	session.full_tab = full_tab;
	action = action.or(panel_action);
	if close {
		action = Some(Action::Close);
	}
	if let (Some((anchor, badge)), Some(catalog)) = (badge_click, catalog) {
		if own_card && !catalog.limited {
			// The account's badges open its customize menu, like the official client.
			session.badges.open_customize(
				user.id,
				anchor + vec2(0.0, 6.0),
				catalog,
				&state.badge_editor,
			);
		} else if own_card {
			session.badges.open_directory(user.id, badge);
		} else if let Some(badge) =
			badge.filter(|id| catalog.get(*id).is_some_and(|entry| entry.owned))
		{
			session.badges.open_directory(user.id, Some(badge));
		}
	}
	let badge_panels = session.badges.is_open();
	let mut badge_rects = Vec::new();
	if let Some(data) = data {
		let (rects, picked) = session.badges.show(
			ui.ctx(),
			data,
			own_card,
			&state.badge_editor,
			avatars,
			state.demo,
		);
		badge_rects = rects;
		if let Some(crate::badges::BadgeAction::Save(settings)) = picked {
			action = action.or(Some(Action::SaveBadges(settings)));
		}
	}
	if expand && !full {
		// Reopen centred; the side panel belongs to the popout only.
		session.full = true;
		mutuals = None;
		mutual_anchor = None;
	}
	let mut panel = None;
	if let (Some(kind), Some(link), Some(data)) = (mutuals, mutual_anchor, data) {
		let (panel_rect, panel_action) = mutuals_panel(
			ui.ctx(),
			kind,
			data,
			state,
			avatars,
			&theme,
			(rect, link, bounds),
			user.id,
		);
		panel = Some(panel_rect);
		action = action.or(panel_action);
	} else {
		mutuals = None;
	}
	let pressed = ui.ctx().input(|i| {
		i.pointer
			.any_pressed()
			.then(|| i.pointer.interact_pos())
			.flatten()
	});
	let viewer_open = session.viewer_open;
	let pressed = pressed.filter(|_| !viewer_open);
	let in_panel = |pos: Pos2| panel.is_some_and(|panel| panel.contains(pos));
	let in_badges = |pos: Pos2| badge_rects.iter().any(|r: &Rect| r.contains(pos));
	// Clicking outside a badge menu closes the menu, not the card beneath it.
	if badge_panels && pressed.is_some_and(|pos| !in_badges(pos)) {
		session.badges.close();
	}
	let pressed_outside = !menu_open
		&& !badge_panels
		&& pressed.is_some_and(|pos| !rect.contains(pos) && !in_panel(pos));
	if pressed.is_some_and(|pos| {
		!in_panel(pos) && !mutual_links.iter().any(|link: &Rect| link.contains(pos))
	}) {
		mutuals = None;
	}
	// Escape closes the side panel before the card.
	let panel_escape = mutuals.is_some()
		&& !viewer_open
		&& ui
			.ctx()
			.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
	if panel_escape || action.is_some() {
		mutuals = None;
	}
	ui.ctx().data_mut(|d| match mutuals {
		Some(kind) => {
			d.insert_temp(mutuals_id, kind);
		}
		None => d.remove::<Mutuals>(mutuals_id),
	});
	// Escape closes an open badge menu before the card.
	let badge_escape = badge_panels
		&& !viewer_open
		&& !panel_escape
		&& ui
			.ctx()
			.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
	if badge_escape {
		session.badges.close_top();
	}
	let escape = !docked
		&& !viewer_open
		&& opening.is_none()
		&& !menu_open
		&& !panel_escape
		&& !badge_escape
		&& ui
			.ctx()
			.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
	if !docked && (pressed_outside || escape) && opening.is_none() && action.is_none() {
		action = Some(Action::Close);
	}
	crate::markdown::confirm_external_link(ui.ctx(), opening, confirm_links);
	action
}

/// Time since this card's effect became ready to play; it restarts whenever the card reopens.
/// `None` until the layers have loaded, so the timeline does not run ahead of its artwork.
fn effect_clock(
	ctx: &egui::Context,
	user: Id,
	sku: Id,
	kind: (bool, bool),
	ready: bool,
) -> Option<std::time::Duration> {
	// One record per card kind, replaced when another profile or effect shows there.
	let id = egui::Id::unique(("profile-effect-clock", kind));
	let frame = ctx.cumulative_frame_nr();
	let now = std::time::Instant::now();
	let start = ctx
		.data(|data| data.get_temp::<(Id, Id, Option<std::time::Instant>, u64)>(id))
		.filter(|(shown, effect, _, last)| *shown == user && *effect == sku && frame <= last + 1)
		.and_then(|(_, _, start, _)| start)
		.or(ready.then_some(now));
	ctx.data_mut(|data| data.insert_temp(id, (user, sku, start, frame)));
	start.map(|start| now.saturating_duration_since(start))
}

/// The equipped profile frame and effect around and over a finished card.
fn paint_collectibles(
	ui: &mut egui::Ui,
	avatars: &mut Avatars,
	data: &model::UserProfile,
	card: Rect,
	frame_back: egui::layers::ShapeIdx,
	(full, dock_clip): (bool, Option<Rect>),
	demo: bool,
) {
	if let Some(effect) = data.effect.as_deref().filter(|_| avatars.cosmetics.effects) {
		// The popout, full profile and docked card each keep their own clock and fade.
		let kind = (full, dock_clip.is_some());
		let ready = avatars.effect_ready(ui, effect, demo);
		let elapsed = effect_clock(ui.ctx(), data.user.id, effect.sku, kind, ready);
		// Docked, the effect covers the whole fixed card, not just its scrolling details.
		if let Some(panel) = dock_clip {
			ui.set_clip_rect(panel);
		}
		// The effect steps back while the pointer is over the card, so its text stays readable.
		let hovered = ui
			.ctx()
			.pointer_hover_pos()
			.is_some_and(|pointer| card.contains(pointer) && ui.clip_rect().contains(pointer));
		let fade = ui.ctx().animate_bool_with_time(
			egui::Id::unique(("profile-effect-hover", kind)),
			hovered,
			0.2,
		);
		avatars.paint_effect(
			ui,
			effect,
			card,
			f32::from(RADIUS),
			elapsed,
			1.0 - 0.75 * fade,
			demo,
		);
	}
	let Some(frame) = data.frame.as_deref().filter(|_| avatars.cosmetics.frames) else {
		return;
	};
	// The popout floats over the app; the full profile keeps its frame inside the modal.
	let clip = if let Some(panel) = dock_clip {
		panel
	} else if full {
		let [_, _, side] = frame.overflow(card.width());
		ui.clip_rect().expand2(vec2(side, 0.0))
	} else {
		ui.ctx().content_rect()
	};
	// The card's own clip stops at its constrained bounds; the frame overflows them on purpose.
	let mut painter = ui.painter().clone();
	painter.set_clip_rect(clip.intersect(ui.ctx().content_rect()));
	let back = avatars.frame_shapes(ui.ctx(), frame, card, clip, false, demo);
	painter.set(frame_back, egui::Shape::Vec(back));
	for shape in avatars.frame_shapes(ui.ctx(), frame, card, clip, true, demo) {
		painter.add(shape);
	}
}

// Explicit offline-only data; never a fallback for a failed service request.
#[cfg(any(test, feature = "demo"))]
pub fn synthetic(user: &User, guild: Option<Id>) -> model::UserProfile {
	let hash = |c: char| c.to_string().repeat(32);
	model::UserProfile {
        user: user.clone(),
        username: "serein.preview".into(),
        board: Some(vec![model::ProfileGameWidget {
            kind: model::ProfileGameWidgetKind::Favorite,
            games: vec![model::ProfileGame { id: Id(90001), name: Some("Synthetic favorite game".into()), icon: Some(hash('b')), cover: Some(hash('b')), comment: None, tags: vec![] }],
        }, model::ProfileGameWidget {
            kind: model::ProfileGameWidgetKind::Rotation,
            games: vec![model::ProfileGame { id: Id(90002), name: Some("Synthetic co-op game".into()), icon: Some(hash('c')), cover: Some(hash('c')), comment: Some("Evening co-op".into()), tags: vec!["Open to play".into()] }],
        }]),
        global_name: Some(user.name.clone()),
        banner: Some(hash('a')),
        accent_color: Some(0x315c68),
        bio: "Building a quieter place for conversations.\n**Native profile preview** · all details here are synthetic.".into(),
        pronouns: "they / them".into(),
        badges: vec![
            model::ProfileBadge {
                id: "preview_one".into(),
                description: "Synthetic badge one".into(),
                icon: Some(hash('c')),
                art: None,
            },
            model::ProfileBadge {
                id: "preview_two".into(),
                description: "Synthetic badge two".into(),
                icon: Some(hash('d')),
                art: None,
            },
            model::ProfileBadge {
                id: "preview_text".into(),
                description: "Text badge".into(),
                icon: None,
                art: None,
            },
        ],
        connections: vec![model::ProfileConnection {
            kind: "github".into(),
            id: "1".into(),
            name: "synthetic-profile".into(),
            verified: true,
        }],
		mutual_guilds: guild
            .map(|id| vec![model::ProfileGuild { id, nick: None }])
            .unwrap_or_default(),
		mutual_friends: guild
			.map(|_| {
				vec![User {
					id: Id(42),
					name: "Mutual friend".into(),
					avatar: None,
					webhook: false,
					kind: Default::default(),
					discriminator: 0,
					username: None,
					primary_guild: None,
					cosmetics: None,
				}]
			})
			.unwrap_or_default(),
		guild: guild.map(|guild| model::GuildProfile {
			guild,
			roles: vec![],
			nick: None,
			avatar: None,
			banner: None,
			bio: String::new(),
			pronouns: String::new(),
			joined_at: Some("2026-01-01T00:00:00Z".into()),
		}),
        theme_colors: Some([0x1f3a4d, 0x3b2a5e]),
        clan: Some(model::ClanTag {
            guild: guild.unwrap_or(Id(10)),
            tag: "SRN".into(),
            badge: Some(hash('b')),
        }),
        effect_sku: Some(Id(9201)),
        frame_sku: Some(Id(9202)),
        effect: Some(Box::new(synthetic_effect())),
        frame: Some(Box::new(synthetic_frame())),
        badge_catalog: Some(Box::new(crate::badges::synthetic_catalog())),
        private: false,
        limited: false,
    }
}

/// Locally drawn sparkles on the official 450 x 880 effect canvas; never service artwork.
#[cfg(any(test, feature = "demo"))]
fn synthetic_effect() -> model::ProfileEffect {
	let asset = |c: char| model::EffectAsset {
		shop: false,
		hash: c.to_string().repeat(64),
	};
	model::ProfileEffect {
		sku: Id(9201),
		title: "Synthetic sparkles".into(),
		label: "Synthetic sparkles drift across the profile".into(),
		still: Some(asset('e')),
		layers: vec![model::EffectLayer {
			asset: asset('f'),
			looping: true,
			position: [0, 0],
			size: model::EFFECT_CANVAS,
			start_ms: 0,
			duration_ms: 720,
			loop_delay_ms: 0,
			z: 100,
		}],
	}
}

/// Locally drawn vines pinned to the card's top and bottom; never service artwork.
#[cfg(any(test, feature = "demo"))]
fn synthetic_frame() -> model::ProfileFrame {
	let staple = |id: u64, anchor| model::FrameLayer {
		id: Id(id),
		kind: model::FrameLayerKind::Staple,
		front: true,
		anchor,
		responsive: false,
	};
	model::ProfileFrame {
		sku: Id(9202),
		label: "Synthetic vines along the profile edges".into(),
		inner_width: 1200,
		overflow_top: 160,
		overflow_bottom: 160,
		overflow_horizontal: 48,
		layers: vec![
			staple(9203, model::FrameAnchor::Top),
			staple(9204, model::FrameAnchor::Bottom),
		],
	}
}

fn guild_tag_error_key(error: client_core::profile::GuildTagError) -> &'static str {
	use client_core::profile::GuildTagError;
	match error {
		GuildTagError::Unavailable => "guild-tag-error-unavailable",
		GuildTagError::Disconnected => "guild-tag-error-disconnected",
		GuildTagError::InvalidResponse => "guild-tag-error-invalid",
		GuildTagError::Capacity => "guild-tag-error-capacity",
		GuildTagError::Forbidden => "guild-tag-error-forbidden",
		GuildTagError::RateLimited => "guild-tag-error-rate-limited",
		GuildTagError::Network => "guild-tag-error-network",
	}
}

/// Anchored server tag info popout rendered above the workspace and any open profile card.
pub fn show_guild_tag(
	ui: &mut egui::Ui,
	state: &State,
	avatars: &mut Avatars,
	session: &mut ProfileSession,
	viewer_open: bool,
) -> Option<GuildTagAction> {
	let open = session.guild_tag.as_mut()?;
	let opened_this_frame = std::mem::replace(&mut open.opened_this_frame, false);
	let tag = open.tag.clone();
	let anchor = open.anchor;

	let colors = design::palette(ui);
	let bounds = ui.ctx().content_rect().shrink(12.0);
	let width = 300.0_f32.min(bounds.width().max(220.0));
	// Popout chrome height: banner (64) + body margins/padding (~42) + name row (22)
	// + button (32) + spacing. Used to bound both position and scroll height.
	const CHROME: f32 = 64.0 + 42.0 + 22.0 + 32.0 + 12.0;
	let mut pos = if anchor.right() + 8.0 + width <= bounds.right() {
		pos2(anchor.right() + 8.0, anchor.top())
	} else if anchor.left() - 8.0 - width >= bounds.left() {
		pos2(anchor.left() - 8.0 - width, anchor.top())
	} else {
		pos2(
			anchor
				.left()
				.clamp(bounds.left(), (bounds.right() - width).max(bounds.left())),
			anchor.bottom() + 6.0,
		)
	};
	let max_top = (bounds.bottom() - CHROME).max(bounds.top());
	pos.y = pos.y.clamp(bounds.top(), max_top);

	let view = state.guild_tag.as_ref().filter(|view| view.tag == tag);
	let data = view.and_then(|view| view.data.as_ref());
	let known_guild = state.guild(tag.guild);
	let guild_name = data
		.map(|d| d.name.as_str())
		.or_else(|| known_guild.map(|g| g.name.as_str()))
		.map(str::to_owned)
		.unwrap_or_else(|| {
			format!(
				"{} {}",
				crate::i18n::translate("profiles-show-server-2"),
				tag.guild
			)
		});
	let fallback;
	let stub = match known_guild {
		Some(guild) => guild,
		None => {
			fallback = model::Guild {
				default_message_notifications: None,
				stickers: None,
				emojis: None,
				id: tag.guild,
				name: guild_name.clone(),
				icon: data.and_then(|d| d.icon.clone()),
				banner: None,
			};
			&fallback
		}
	};
	let banner_color = data
		.and_then(|d| d.brand_color)
		.map(|rgb| {
			Color32::from_rgb(
				((rgb >> 16) & 0xff) as u8,
				((rgb >> 8) & 0xff) as u8,
				(rgb & 0xff) as u8,
			)
		})
		.unwrap_or_else(|| colors.accent.linear_multiply(0.45));

	let mut action = None;
	let area = egui::Area::new(egui::Id::unique("guild-tag-popout"))
		.order(egui::Order::Foreground)
		.fixed_pos(pos)
		.constrain_to(bounds)
		.show(ui.ctx(), |ui| {
			egui::Frame::new()
				.fill(colors.sidebar)
				.stroke(Stroke::new(1.0, colors.border))
				.corner_radius(12)
				.shadow(egui::Shadow {
					offset: [0, 6],
					blur: 18,
					spread: 0,
					color: Color32::from_black_alpha(96),
				})
				.inner_margin(0)
				.show(ui, |ui| {
					ui.set_width(width);
					ui.spacing_mut().item_spacing = vec2(6.0, 6.0);

					// Header banner band
					let (banner_rect, _) =
						ui.allocate_exact_size(vec2(width, 64.0), egui::Sense::hover());
					ui.painter().rect_filled(
						banner_rect,
						CornerRadius {
							nw: 12,
							ne: 12,
							sw: 0,
							se: 0,
						},
						banner_color,
					);
					// Top-right close button over banner
					let close_rect = Rect::from_center_size(
						pos2(banner_rect.right() - 18.0, banner_rect.top() + 18.0),
						Vec2::splat(24.0),
					);
					ui.painter().circle_filled(
						close_rect.center(),
						12.0,
						Color32::from_black_alpha(90),
					);
					let mut close_ui = ui.new_child(UiBuilder::new().max_rect(close_rect).layout(
						egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
					));
					if icons::button(
						&mut close_ui,
						Icon::Close,
						22.0,
						&crate::i18n::translate("guild-tag-close"),
					)
					.clicked()
					{
						action = Some(GuildTagAction::Close);
					}

					// Overlapping rounded guild icon
					let icon_rect = Rect::from_min_size(
						pos2(banner_rect.left() + 14.0, banner_rect.bottom() - 24.0),
						Vec2::splat(48.0),
					);
					ui.painter()
						.rect_filled(icon_rect.expand(4.0), 14, colors.sidebar);
					avatars.paint_guild(ui, stub, icon_rect, state.demo, 12);

					// Body
					egui::Frame::new()
						.inner_margin(egui::Margin {
							left: 14,
							right: 14,
							top: 28,
							bottom: 14,
						})
						.show(ui, |ui| {
							ui.set_width(width - 28.0);
							ui.spacing_mut().item_spacing = vec2(6.0, 6.0);

							// Server name + tag chip
							ui.horizontal(|ui| {
								ui.spacing_mut().item_spacing.x = 6.0;
								let display_tag =
									data.and_then(|d| d.tag.as_deref()).unwrap_or(&tag.tag);
								let chip_reserve = ui
									.painter()
									.layout_no_wrap(
										display_tag.to_owned(),
										egui::FontId::proportional(11.0),
										colors.text,
									)
									.size()
									.x
									+ 26.0;
								ui.allocate_ui_with_layout(
									vec2((ui.available_width() - chip_reserve).max(60.0), 22.0),
									egui::Layout::left_to_right(egui::Align::Center),
									|ui| {
										ui.add(
											egui::Label::new(design::semibold(
												ui,
												&guild_name,
												16.0,
											))
											.truncate()
											.selectable(true),
										)
										.on_hover_text(&guild_name);
									},
								);
								egui::Frame::new()
									.fill(colors.raised)
									.corner_radius(5)
									.inner_margin(egui::Margin::symmetric(5, 2))
									.show(ui, |ui| {
										ui.spacing_mut().item_spacing.x = 4.0;
										let badge_tag = model::ClanTag {
											guild: tag.guild,
											tag: display_tag.to_owned(),
											badge: data
												.and_then(|d| d.badge.clone())
												.or_else(|| tag.badge.clone()),
										};
										if badge_tag.badge.is_some() {
											avatars.show_icon(
												ui,
												badge_tag.badge_key(),
												12.0,
												state.demo,
												"Server tag badge",
											);
										}
										ui.add(
											egui::Label::new(
												RichText::new(display_tag).size(11.0).strong(),
											)
											.selectable(false),
										);
									});
							});

							// Online & member counts
							if let Some(data) = data
								&& (data.online_count.is_some() || data.member_count.is_some())
							{
								ui.horizontal_wrapped(|ui| {
									ui.spacing_mut().item_spacing = vec2(10.0, 4.0);
									if let Some(online) = data.online_count {
										ui.horizontal(|ui| {
											ui.spacing_mut().item_spacing.x = 5.0;
											let (dot, _) = ui.allocate_exact_size(
												Vec2::splat(8.0),
												egui::Sense::hover(),
											);
											ui.painter().circle_filled(
												dot.center(),
												4.0,
												colors.positive,
											);
											let shown = online.min(u64::from(u32::MAX));
											ui.label(
												RichText::new(crate::i18n::translate_count(
													"guild-tag-online",
													usize::try_from(shown).unwrap_or(usize::MAX),
													&[],
												))
												.size(12.0)
												.color(colors.muted),
											);
										});
									}
									if let Some(members) = data.member_count {
										ui.horizontal(|ui| {
											ui.spacing_mut().item_spacing.x = 5.0;
											let (dot, _) = ui.allocate_exact_size(
												Vec2::splat(8.0),
												egui::Sense::hover(),
											);
											ui.painter().circle_filled(
												dot.center(),
												4.0,
												colors.muted,
											);
											let shown = members.min(u64::from(u32::MAX));
											ui.label(
												RichText::new(crate::i18n::translate_count(
													"guild-tag-members",
													usize::try_from(shown).unwrap_or(usize::MAX),
													&[],
												))
												.size(12.0)
												.color(colors.muted),
											);
										});
									}
								});
							}

							// Loading / error / description & traits (scrollable so long descriptions
							// never push the close control or Open server button off-screen).
							egui::ScrollArea::vertical()
								.id_salt("guild-tag-body")
								.max_height((bounds.height() - CHROME).clamp(80.0, 320.0))
								.show(ui, |ui| {
									ui.set_width(ui.available_width());
									if view.is_some_and(|v| v.loading) && data.is_none() {
										crate::skeleton::custom(
											ui,
											&crate::i18n::translate("guild-tag-loading"),
											vec2(ui.available_width(), 44.0),
											|painter, rect, fill| {
												for (index, top) in
													[0.0, 17.0, 34.0].into_iter().enumerate()
												{
													crate::skeleton::bar(
														painter,
														fill,
														pos2(rect.left(), rect.top() + top),
														vec2(
															rect.width()
																* crate::skeleton::width_factor(
																	index,
																),
															10.0,
														),
													);
												}
											},
										);
									} else if let Some(error) = view.and_then(|v| v.error) {
										ui.label(
											RichText::new(crate::i18n::translate(
												guild_tag_error_key(error),
											))
											.size(12.5)
											.color(colors.muted),
										);
										if ui
											.button(crate::i18n::translate("guild-tag-retry"))
											.clicked()
										{
											action = Some(GuildTagAction::Retry);
										}
									} else if let Some(data) = data {
										if !data.description.is_empty() {
											ui.add(
												egui::Label::new(
													RichText::new(&data.description)
														.size(13.0)
														.color(colors.muted),
												)
												.wrap()
												.selectable(true),
											);
										}
										if !data.traits.is_empty() {
											ui.horizontal_wrapped(|ui| {
												ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
												for item in &data.traits {
													let text = match &item.emoji {
														Some(emoji) if !emoji.is_empty() => {
															format!("{emoji} {}", item.label)
														}
														_ => item.label.clone(),
													};
													egui::Frame::new()
														.fill(colors.raised)
														.corner_radius(6)
														.inner_margin(egui::Margin::symmetric(7, 3))
														.show(ui, |ui| {
															ui.label(
																RichText::new(text)
																	.size(11.5)
																	.color(colors.text),
															);
														});
												}
											});
										}
									}
								});

							if known_guild.is_some() {
								ui.add_space(4.0);
								let open_button = egui::Button::new(
									RichText::new(crate::i18n::translate("guild-tag-open-server"))
										.strong()
										.color(colors.accent_text),
								)
								.fill(colors.accent)
								.corner_radius(6)
								.min_size(vec2(ui.available_width(), 32.0));
								if ui
									.vertical_centered_justified(|ui| {
										ui.add(open_button)
											.on_hover_cursor(egui::CursorIcon::PointingHand)
									})
									.inner
									.clicked()
								{
									action = Some(GuildTagAction::OpenServer(tag.guild));
								}
							}
						});
				});
		});

	let pass = ui.ctx().cumulative_pass_nr();
	let opener = ui
		.ctx()
		.data(|data| data.get_temp::<(u64, Rect)>(guild_tag_opener_id()))
		.filter(|(recorded_pass, _)| *recorded_pass == pass)
		.map(|(_, rect)| rect);
	if action.is_none()
		&& !opened_this_frame
		&& !viewer_open
		&& ui.ctx().input(|i| {
			i.pointer.any_pressed()
				&& i.pointer.interact_pos().is_some_and(|p| {
					!area.response.rect.contains(p) && !opener.is_some_and(|rect| rect.contains(p))
				})
		}) {
		action = Some(GuildTagAction::Close);
	}
	action
}

#[cfg(test)]
mod tests {
	use super::*;
	/// Checks that role names with control characters or past the role-name limit still
	/// produce a role target the host accepts.
	#[test]
	fn role_target_names_always_pass_host_validation() {
		let long = "x".repeat(extensions::MAX_ROLE_NAME_CHARS + 50);
		for (name, expected) in [
			("Mod\u{7}er\nator", "Moderator".to_owned()),
			(long.as_str(), "x".repeat(extensions::MAX_ROLE_NAME_CHARS)),
		] {
			let sanitized = role_target_name(name);
			assert_eq!(sanitized, expected);
			extensions::MenuTarget::Role {
				guild_id: "1".into(),
				role_id: "2".into(),
				user_id: Some("3".into()),
				name: sanitized,
				color: 0x3498db,
			}
			.validate()
			.expect("sanitized role target is valid");
			let raw = extensions::MenuTarget::Role {
				guild_id: "1".into(),
				role_id: "2".into(),
				user_id: Some("3".into()),
				name: name.into(),
				color: 0x3498db,
			};
			assert!(raw.validate().is_err(), "the unsanitized name is rejected");
		}
	}

	/// Device derivation follows the active status, and counts come only from
	/// figures the member list already carries.
	#[test]
	fn platforms_and_member_counts_derive_from_sent_presence_only() {
		use super::{Platform, member_counts, platforms};
		let all = model::ClientPlatforms {
			desktop: true,
			mobile: true,
			web: true,
			vr: true,
		};
		assert_eq!(
			platforms(Some("online"), all),
			[
				Some(Platform::Desktop),
				Some(Platform::Mobile),
				Some(Platform::Web),
				Some(Platform::Vr)
			]
		);
		assert_eq!(
			platforms(
				Some("idle"),
				model::ClientPlatforms {
					web: true,
					..Default::default()
				}
			),
			[None, None, Some(Platform::Web), None]
		);
		assert_eq!(platforms(Some("offline"), all), [None; 4]);
		assert_eq!(platforms(None, all), [None; 4]);
		assert!(!super::shows_phone("online", all));
		assert!(super::shows_phone(
			"online",
			model::ClientPlatforms {
				mobile: true,
				..Default::default()
			}
		));

		// The gateway's list total is Σ(count + 1) — positions including group
		// headers — so the member total must come from the group counts alone.
		let mut list = model::MemberList {
			guild: Some(Id(10)),
			channel: Id(20),
			request: 1,
			start: 0,
			slots: Vec::new(),
			total: 18,
			lazy: true,
			freshness: model::Freshness::Fresh,
			groups: vec![
				("42".into(), 3),
				("online".into(), 5),
				("offline".into(), 7),
			],
			ranges: Vec::new(),
		};
		// 3 in the hoisted role group plus 5 in `online` are online; 7 offline are not.
		assert_eq!(member_counts(&list), (Some(8), Some(15)));
		list.groups.clear();
		assert_eq!(member_counts(&list), (None, None));
	}

	fn tweaks(ctx: &egui::Context, on: &[extensions::InterfaceTweak]) {
		crate::interface_tweaks::publish(ctx, &std::sync::Arc::new(on.iter().copied().collect()));
	}

	/// Checks that the plain-profiles tweak hides a member's profile theme colors.
	#[test]
	fn plain_profiles_tweak_hides_member_theme_colors() {
		let ctx = egui::Context::default();
		let user = test_support::message(1, Id(10)).author;
		let profile = synthetic(&user, None);
		assert!(profile.theme_colors.is_some());
		tweaks(&ctx, &[]);
		assert_eq!(shown_theme_colors(&ctx, &profile), profile.theme_colors);
		tweaks(&ctx, &[extensions::InterfaceTweak::PlainProfiles]);
		assert_eq!(shown_theme_colors(&ctx, &profile), None);
	}

	/// Checks that the expanded-roles tweak lists every role instead of a `+N` overflow chip.
	#[test]
	fn expanded_roles_tweak_shows_every_role() {
		let mut state = test_support::chat_demo_state();
		let mut snapshot = test_support::permission_snapshot(&state);
		let guild = snapshot.guilds[0].id;
		let roles: Vec<Id> = (0..12).map(|i| Id(500 + i)).collect();
		for (index, id) in roles.iter().enumerate() {
			snapshot.guilds[0]
				.roles
				.as_mut()
				.unwrap()
				.push(model::permissions::Role {
					name: format!("Synthetic role {index}"),
					color: 0,
					secondary_color: None,
					tertiary_color: None,
					position: index as i32 + 1,
					hoist: false,
					managed: false,
					id: *id,
					bits: 0,
				});
		}
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::Permissions(client_core::permissions::Event::Snapshot(
				snapshot,
			)),
		});
		let member = model::GuildProfile {
			guild,
			roles,
			nick: None,
			avatar: None,
			banner: None,
			bio: String::new(),
			pronouns: String::new(),
			joined_at: None,
		};
		let drawn = |on: &[extensions::InterfaceTweak]| {
			let ctx = egui::Context::default();
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						vec2(300.0, 600.0),
					)),
					..Default::default()
				},
				|ui| {
					tweaks(ui.ctx(), on);
					let theme = Theme::new(&design::palette(ui), None);
					role_chips(ui, &theme, &state, Id(42), &member);
				},
			);
			let mut texts = Vec::new();
			let mut stack: Vec<_> = output.shapes.iter().map(|clipped| &clipped.shape).collect();
			while let Some(shape) = stack.pop() {
				match shape {
					egui::Shape::Text(text) => texts.push(text.galley.text().to_owned()),
					egui::Shape::Vec(shapes) => stack.extend(shapes),
					_ => {}
				}
			}
			output.drop_without_applying_deltas();
			texts
		};
		let collapsed = drawn(&[]);
		assert!(
			collapsed.iter().any(|text| text.starts_with('+')),
			"{collapsed:?}"
		);
		let expanded = drawn(&[extensions::InterfaceTweak::ExpandedRoles]);
		assert!(
			!expanded.iter().any(|text| text.starts_with('+')),
			"{expanded:?}"
		);
		assert_eq!(
			expanded
				.iter()
				.filter(|text| text.starts_with("Synthetic role"))
				.count(),
			12
		);
	}

	#[test]
	fn mixed_profile_gradients_keep_text_readable_at_and_between_endpoints() {
		let palette = design::colors(true, Default::default());
		for raw in [
			[0xffffff, 0x010101],
			[0x010101, 0xffffff],
			[0xffffff, 0x000000],
			[0x000000, 0xffffff],
			[0xff0000, 0x00ff00],
			[0x0000ff, 0xff00ff],
			[0x515153, 0x373738],
		] {
			let theme = Theme::new(&palette, Some(raw));
			let (top, bottom) = theme.gradient.unwrap();
			let [r, g, b, alpha] = theme.panel.to_srgba_unmultiplied();
			for step in 0..=16 {
				let background = top.lerp_to_gamma(bottom, step as f32 / 16.0);
				let body =
					background.lerp_to_gamma(Color32::from_rgb(r, g, b), f32::from(alpha) / 255.0);
				for background in [background, body] {
					for foreground in [theme.text, theme.muted, theme.link] {
						let a = design::luminance(foreground) + 0.05;
						let b = design::luminance(background) + 0.05;
						assert!(
							a.max(b) / a.min(b) >= 4.5,
							"{raw:x?}, step {step}, {foreground:?} on {background:?}"
						);
					}
				}
			}
		}
	}
	#[test]
	fn bright_profile_gradient_is_softened_without_flattening_the_body() {
		let palette = design::colors(true, Default::default());
		let raw = [0xffb02e, 0xf16e38];
		let theme = Theme::new(&palette, Some(raw));
		let (top, bottom) = theme.gradient.unwrap();
		let composite = |background: Color32, alpha: u8| {
			background.lerp_to_gamma(Color32::WHITE, f32::from(alpha) / 255.0)
		};
		let contrast = |foreground: Color32, background: Color32| {
			let a = design::luminance(foreground) + 0.05;
			let b = design::luminance(background) + 0.05;
			a.max(b) / a.min(b)
		};
		assert_ne!(top, bottom, "retain the profile's two-color gradient");
		for (raw, softened) in raw.into_iter().map(rgb).zip([top, bottom]) {
			let body = composite(softened, theme.panel.a());
			let before = composite(raw, 170);
			assert!((luma(body) - luma(softened)).abs() < (luma(before) - luma(raw)).abs());
			for foreground in [theme.text, theme.muted, theme.link] {
				assert!(
					contrast(foreground, body) >= 4.5,
					"profile text needs readable contrast"
				);
			}
		}
		// Dark themes take Discord's 60% black overlay: #515153 → #373738 reads near #202021.
		let dark = Theme::new(&palette, Some([0x515153, 0x373738]));
		let (top, bottom) = dark.gradient.unwrap();
		for (color, raw) in [(top, 0x51u8), (bottom, 0x37)] {
			let expected = (f32::from(raw) * 0.4).round();
			assert!((f32::from(color.r()) - expected).abs() <= 2.0, "{color:?}");
		}
		assert_eq!(Theme::banner([0x515153, 0x373738]), top);
		assert_eq!(dark.panel, Color32::from_black_alpha(48));
		assert!(Theme::new(&palette, None).gradient.is_none());
	}

	fn enter(repeat: bool) -> egui::Event {
		egui::Event::Key {
			key: egui::Key::Enter,
			physical_key: None,
			pressed: true,
			repeat,
			modifiers: egui::Modifiers::NONE,
		}
	}

	#[test]
	fn profile_message_input_submits_nonfriend_once_and_preserves_rejected_text() {
		let state = test_support::demo_state();
		let mut user = test_support::message(1, Id(22)).author;
		user.id = Id(991);
		assert!(state.can_open_user_dm(&user));
		assert!(!state.friends().any(|friend| friend.id == user.id));
		assert!(
			!state
				.channels
				.iter()
				.any(|channel| channel.recipients.iter().any(|u| u.id == user.id))
		);
		let mut session = ProfileSession::default();
		session.reconcile_card_input(state.generation, user.id);
		let ctx = egui::Context::default();
		let id = egui::Id::unique(("profile-message-input", state.generation, user.id));
		let frame = |session: &mut ProfileSession, mut events: Vec<egui::Event>| {
			let mut release = enter(false);
			if let egui::Event::Key { pressed, .. } = &mut release {
				*pressed = false;
			}
			events.insert(0, release);
			ctx.memory_mut(|memory| memory.request_focus(id));
			let mut action = None;
			ctx.run_ui(input(vec2(400.0, 200.0), events), |ui| {
				let theme = Theme::new(&design::palette(ui), None);
				action = message_input(ui, &user, &state, session, &theme);
			})
			.drop_without_applying_deltas();
			action
		};
		assert!(frame(&mut session, vec![egui::Event::Text("hello".into())]).is_none());
		assert_eq!(session.message_draft, "hello");
		assert!(
			matches!(frame(&mut session, vec![enter(false)]), Some(Action::SendMessage { user: target, content }) if target.id == user.id && content == "hello")
		);
		assert!(session.message_pending);
		assert!(frame(&mut session, vec![enter(false)]).is_none());
		session.finish_message(user.id, false);
		assert_eq!(session.message_draft, "hello");
		assert!(matches!(
			frame(&mut session, vec![enter(false)]),
			Some(Action::SendMessage { .. })
		));
		session.finish_message(user.id, true);
		assert!(session.message_draft.is_empty());
		assert!(!session.message_pending);
		assert!(
			frame(
				&mut session,
				vec![egui::Event::Text("   ".into()), enter(false)]
			)
			.is_none()
		);
	}

	#[test]
	fn profile_message_footer_opens_chat_without_sending_its_draft() {
		let state = test_support::demo_state();
		let mut user = test_support::message(1, Id(22)).author;
		user.id = Id(991);
		assert!(state.can_open_user_dm(&user));
		let mut session = ProfileSession::default();
		session.reconcile_card_input(state.generation, user.id);
		session.message_draft = "keep this unsent".into();
		let ctx = egui::Context::default();
		let id = egui::Id::unique(("profile-open-chat", state.generation, user.id));
		let frame = |session: &mut ProfileSession, events| {
			let mut action = None;
			ctx.run_ui(input(vec2(400.0, 200.0), events), |ui| {
				let theme = Theme::new(&design::palette(ui), None);
				action = message_input(ui, &user, &state, session, &theme);
			})
			.drop_without_applying_deltas();
			action
		};
		frame(&mut session, vec![]);
		let center = ctx
			.read_response(id)
			.expect("open chat button")
			.rect
			.center();
		let pointer = |pressed| {
			vec![
				egui::Event::PointerMoved(center),
				egui::Event::PointerButton {
					pos: center,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: egui::Modifiers::NONE,
				},
			]
		};
		assert!(frame(&mut session, pointer(true)).is_none());
		assert!(matches!(
			frame(&mut session, pointer(false)),
			Some(Action::OpenDirect(target)) if target.id == user.id
		));
		assert_eq!(session.message_draft, "keep this unsent");
		assert!(!session.message_pending);
	}

	#[test]
	fn profile_message_input_takes_focus_after_the_opening_click_only_once() {
		let state = test_support::demo_state();
		let mut user = test_support::message(1, Id(22)).author;
		user.id = Id(991);
		assert!(state.can_open_user_dm(&user));
		let mut session = ProfileSession::default();
		session.reconcile_card_input(state.generation, user.id);
		let ctx = egui::Context::default();
		let id = egui::Id::unique(("profile-message-input", state.generation, user.id));
		let elsewhere = egui::pos2(390.0, 190.0);
		let button = |pressed| {
			vec![
				egui::Event::PointerMoved(elsewhere),
				egui::Event::PointerButton {
					pos: elsewhere,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: egui::Modifiers::NONE,
				},
			]
		};
		let frame = |session: &mut ProfileSession, events| {
			ctx.run_ui(input(vec2(400.0, 200.0), events), |ui| {
				let theme = Theme::new(&design::palette(ui), None);
				message_input(ui, &user, &state, session, &theme);
			})
			.drop_without_applying_deltas();
			ctx.memory(|memory| memory.has_focus(id))
		};
		// The press and release that opened the card would hand a fresh focus straight back.
		assert!(!frame(&mut session, button(true)));
		assert!(!frame(&mut session, button(false)));
		assert!(frame(&mut session, vec![]));
		// Clicking away keeps the caret out; the card does not grab it again.
		frame(&mut session, button(true));
		frame(&mut session, button(false));
		assert!(!frame(&mut session, vec![]));
	}

	#[test]
	fn profile_message_input_bounds_unicode_and_ignores_ime_enter() {
		let state = test_support::demo_state();
		let mut user = test_support::message(1, Id(22)).author;
		user.id = Id(991);
		let mut session = ProfileSession::default();
		session.reconcile_card_input(state.generation, user.id);
		let ctx = egui::Context::default();
		let id = egui::Id::unique(("profile-message-input", state.generation, user.id));
		let frame = |session: &mut ProfileSession, mut events: Vec<egui::Event>| {
			let mut release = enter(false);
			if let egui::Event::Key { pressed, .. } = &mut release {
				*pressed = false;
			}
			events.insert(0, release);
			ctx.memory_mut(|memory| memory.request_focus(id));
			let mut action = None;
			ctx.run_ui(input(vec2(400.0, 200.0), events), |ui| {
				let theme = Theme::new(&design::palette(ui), None);
				action = message_input(ui, &user, &state, session, &theme);
			})
			.drop_without_applying_deltas();
			action
		};
		assert!(
			frame(
				&mut session,
				vec![egui::Event::Text(
					"🦀".repeat(client_core::MAX_CONTENT + 20)
				)]
			)
			.is_none()
		);
		assert_eq!(
			session.message_draft.chars().count(),
			client_core::MAX_CONTENT
		);
		assert!(session.message_draft.capacity() <= client_core::MAX_CONTENT * 4);
		session.message_draft = "hello".into();
		assert!(
			frame(
				&mut session,
				vec![
					egui::Event::Ime(egui::ImeEvent::Preedit {
						text: "ni".into(),
						active_range_chars: None
					}),
					enter(false)
				]
			)
			.is_none()
		);
		assert!(session.message_ime);
		assert!(frame(&mut session, vec![enter(false)]).is_none());
		assert!(
			frame(
				&mut session,
				vec![
					egui::Event::Ime(egui::ImeEvent::Commit("你".into())),
					enter(false)
				]
			)
			.is_none()
		);
		assert!(!session.message_ime);
		assert!(matches!(
			frame(&mut session, vec![enter(false)]),
			Some(Action::SendMessage { .. })
		));
	}

	#[test]
	fn profile_footer_draft_resets_on_target_generation_and_hide() {
		let mut session = ProfileSession::default();
		session.reconcile_card_input(1, Id(2));
		session.message_draft = "first person".into();
		session.reconcile_card_input(1, Id(2));
		assert_eq!(session.message_draft, "first person");
		session.reconcile_card_input(1, Id(3));
		assert!(session.message_draft.is_empty());
		session.message_draft = "second account".into();
		session.reconcile_card_input(2, Id(3));
		assert!(session.message_draft.is_empty());
		session.message_draft = "temporary".into();
		session.message_pending = true;
		session.hide();
		assert!(session.message_draft.is_empty());
		assert!(!session.message_pending);
	}

	#[test]
	fn biography_message_pill_uses_known_server_and_keeps_original_destination() {
		let state = test_support::demo_state();
		let ctx = egui::Context::default();
		crate::icons::install(&ctx);
		let mut avatars = Avatars::default();
		let mut session = ProfileSession::default();
		let mut formatted = FormatCache::default();
		let url = "https://discord.com/channels/10/20/100";
		let mut frame = |events| {
			let mut opening = None;
			let output = ctx.run_ui(input(vec2(500.0, 850.0), events), |ui| {
				biography(
					ui,
					Id(1),
					url,
					&state,
					&mut avatars,
					&mut opening,
					&mut formatted,
					&mut session,
				);
			});
			let mut painted = String::new();
			for shape in &output.shapes {
				text(&shape.shape, &mut painted);
			}
			assert!(painted.contains(&state.guilds[0].name));
			assert!(!painted.contains("unknown-channel"));
			assert!(
				output
					.platform_output
					.commands
					.iter()
					.all(|command| !matches!(command, egui::OutputCommand::OpenUrl(_)))
			);
			output.drop_without_applying_deltas();
			opening
		};
		assert_eq!(frame(vec![]), None);
		for key in [egui::Key::Tab, egui::Key::Enter] {
			let opening = frame(vec![egui::Event::Key {
				key,
				physical_key: None,
				pressed: true,
				repeat: false,
				modifiers: egui::Modifiers::NONE,
			}]);
			assert_eq!(opening, (key == egui::Key::Enter).then(|| url.to_owned()));
		}
	}

	#[test]
	fn biography_keeps_spoilers_hidden() {
		let state = test_support::demo_state();
		let user = test_support::message(1, Id(22)).author;
		let ctx = egui::Context::default();
		let mut avatars = Avatars::default();
		let mut session = ProfileSession::default();
		let mut formatted = FormatCache::default();
		let mut painted = String::new();
		let output = ctx.run_ui(input(vec2(500.0, 850.0), vec![]), |ui| {
			biography(
				ui,
				user.id,
				"before ||private text that must stay hidden even across several wrapped lines|| after",
				&state,
				&mut avatars,
				&mut None,
				&mut formatted,
				&mut session,
			);
		});
		for shape in &output.shapes {
			text(&shape.shape, &mut painted);
		}
		output.drop_without_applying_deltas();
		assert!(!painted.contains("private text"));
		assert_eq!(session.bio_revealed, 0);
	}

	#[test]
	fn profile_friend_button_requires_confirmation_and_tracks_relationships() {
		use client_core::user_actions::{Action as UserAction, Event};
		let mut person = test_support::message(1, Id(22)).author;
		person.id = Id(2);
		let mut owner = person.clone();
		owner.id = Id(1);
		let mut state = State {
			user: Some(owner),
			demo: true,
			..Default::default()
		};
		for event in [
			Event::Friends(Some(vec![(person.clone(), "synthetic".into())])),
			Event::Requests(Some(vec![])),
		] {
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: client_core::Event::UserAction(event),
			});
		}
		let ctx = egui::Context::default();
		let size = vec2(500.0, 600.0);
		let mut view = crate::MessagingUi::default();
		let mut commands = Vec::new();
		let mut chosen = None;
		let render_button = |events, chosen: &mut Option<Action>| {
			ctx.run_ui(input(size, events), |ui| {
				if let Some(action) = friend_button(ui, &state, &person, true) {
					*chosen = Some(action);
				}
			})
		};
		let output = render_button(vec![], &mut chosen);
		let position = output
			.shapes
			.iter()
			.find_map(|s| match &s.shape {
				egui::Shape::Circle(c) if (c.radius - CIRCLE * 0.5).abs() < 0.5 => Some(c.center),
				_ => None,
			})
			.expect("friend circle");
		output.drop_without_applying_deltas();
		let pointer = |position, pressed| {
			vec![
				egui::Event::PointerMoved(position),
				egui::Event::PointerButton {
					pos: position,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: egui::Modifiers::NONE,
				},
			]
		};
		render_button(pointer(position, true), &mut chosen).drop_without_applying_deltas();
		render_button(pointer(position, false), &mut chosen).drop_without_applying_deltas();
		assert!(matches!(chosen, Some(Action::RemoveFriend)));
		assert!(!state.user_action_pending());
		view.friend_removal = Some((state.generation, person.clone()));
		for _ in 0..3 {
			ctx.run_ui(input(size, vec![]), |_| {
				view.confirm_friend_removal(&ctx, &mut state, &mut commands)
			})
			.drop_without_applying_deltas();
		}
		let escape = egui::Event::Key {
			key: egui::Key::Escape,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: egui::Modifiers::NONE,
		};
		ctx.run_ui(input(size, vec![escape]), |_| {
			view.confirm_friend_removal(&ctx, &mut state, &mut commands)
		})
		.drop_without_applying_deltas();
		assert!(view.friend_removal.is_none());
		assert!(commands.is_empty());
		assert_eq!(state.friends().count(), 1);
		view.friend_removal = Some((state.generation, person.clone()));
		let mut confirm_position = None;
		for _ in 0..3 {
			let output = ctx.run_ui(input(size, vec![]), |_| {
				view.confirm_friend_removal(&ctx, &mut state, &mut commands)
			});
			confirm_position = output
				.shapes
				.iter()
				.find_map(|s| match &s.shape {
					egui::Shape::Text(t) if t.galley.job.text == "Remove Friend" => {
						Some(t.pos + t.galley.size() * 0.5)
					}
					_ => None,
				})
				.or(confirm_position);
			output.drop_without_applying_deltas();
		}
		for pressed in [true, false] {
			ctx.run_ui(
				input(size, pointer(confirm_position.unwrap(), pressed)),
				|_| view.confirm_friend_removal(&ctx, &mut state, &mut commands),
			)
			.drop_without_applying_deltas();
		}
		assert!(matches!(
			commands.as_slice(),
			[client_core::Command::UserAction {
				action: UserAction::ProfileFriend {
					user: Id(2),
					friend: false
				},
				..
			}]
		));
		assert!(view.friend_removal.is_none());
		view.friend_removal = Some((state.generation - 1, person));
		view.confirm_friend_removal(&ctx, &mut state, &mut commands);
		assert!(
			view.friend_removal.is_none(),
			"stale account confirmation must be discarded"
		);
	}
	fn text(shape: &egui::Shape, output: &mut String) {
		match shape {
			egui::Shape::Text(s) => output.push_str(&s.galley.job.text),
			egui::Shape::Vec(items) => {
				for shape in items {
					text(shape, output);
				}
			}
			_ => {}
		}
	}
	fn input(size: egui::Vec2, events: Vec<egui::Event>) -> egui::RawInput {
		egui::RawInput {
			screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
			events,
			..Default::default()
		}
	}
	#[test]
	fn hidden_badges_remain_manageable_with_status_and_unmapped_badges_do_not_open_directory() {
		for (own, full) in [(true, false), (true, true), (false, false)] {
			let ctx = egui::Context::default();
			ctx.enable_accesskit();
			let state = test_support::demo_state();
			let user = if own {
				state.user.clone().unwrap()
			} else {
				test_support::message(1, Id(22)).author
			};
			assert_eq!(state.user.as_ref().unwrap().id == user.id, own);
			let mut data = synthetic(&user, None);
			data.badges.clear();
			let catalog = data.badge_catalog.as_deref_mut().unwrap();
			catalog
				.badges
				.retain(|badge| badge.owned && model::badges::hideable(badge.id));
			for badge in &mut catalog.badges {
				badge.hidden = true;
			}
			let label = if own {
				crate::i18n::translate("badges-manage")
			} else {
				data.badges.push(model::ProfileBadge {
					id: "unmapped-badge".into(),
					description: "Synthetic unmapped badge".into(),
					icon: Some("a".repeat(32)),
					art: None,
				});
				"Synthetic unmapped badge".into()
			};
			let view = ProfileView {
				user: user.id,
				guild: None,
				request: 0,
				loading: false,
				error: None,
				data: Some(data),
			};
			let mut session = ProfileSession {
				own_status: "Synthetic badge management status".into(),
				full,
				..Default::default()
			};
			let mut avatars = Avatars::default();
			let mut frame = |events| {
				ctx.run_ui(input(vec2(1200.0, 800.0), events), |ui| {
					show_with_session(
						ui,
						&user,
						Some(&view),
						&state,
						&mut avatars,
						&mut None,
						&mut FormatCache::default(),
						false,
						pos2(300.0, 100.0),
						&mut session,
					);
				})
			};
			for _ in 0..3 {
				frame(vec![]).drop_without_applying_deltas();
			}
			let output = frame(vec![]);
			if own {
				let mut painted = String::new();
				for shape in &output.shapes {
					text(&shape.shape, &mut painted);
				}
				assert!(painted.contains("Synthetic badge management status"));
			}
			let bounds = output
				.platform_output
				.accesskit_update
				.as_ref()
				.unwrap()
				.nodes
				.iter()
				.find_map(|(_, node)| {
					(node.label() == Some(label.as_str()))
						.then(|| node.bounds())
						.flatten()
				})
				.expect("The badge action remains reachable");
			let target = pos2(
				((bounds.x0 + bounds.x1) * 0.5) as f32,
				((bounds.y0 + bounds.y1) * 0.5) as f32,
			);
			output.drop_without_applying_deltas();
			for pressed in [true, false] {
				frame(vec![
					egui::Event::PointerMoved(target),
					egui::Event::PointerButton {
						pos: target,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					},
				])
				.drop_without_applying_deltas();
			}
			assert_eq!(session.badges.is_open(), own, "own={own}, full={full}");
			assert!(avatars.take_requests().is_empty());
		}
	}
	#[test]
	fn account_uses_received_title_until_local_game_and_music_take_over() {
		let mut state = test_support::demo_state();
		state.selected = Some(Id(20));
		let song = model::RichActivity {
			kind: 2,
			name: "YouTube Music".into(),
			details: Some("Night Drive".into()),
			state: Some("Artist".into()),
			large_text: None,
			image: None,
			small_image: None,
			started_at: None,
			ends_at: None,
		};
		let user = state.user.clone().unwrap();
		state.members = Some(model::MemberList {
			guild: Some(Id(10)),
			channel: Id(20),
			request: 1,
			total: 1,
			lazy: false,
			groups: vec![],
			ranges: vec![],
			freshness: model::Freshness::Fresh,
			start: 0,
			slots: vec![Some(model::MemberSlot::Person(model::Member {
				roles: vec![],
				user: user.clone(),
				nick: None,
				status: Some("online".into()),
				custom_status: None,
				activities: vec![song.clone()],
				clients: Default::default(),
			}))],
		});
		let label =
			|state: &client_core::State| super::subtitle(None, super::account_activities(state));
		assert_eq!(label(&state), song.details);
		let game = model::RichActivity {
			kind: 0,
			name: "Game".into(),
			details: None,
			..song.clone()
		};
		let next = model::RichActivity {
			details: Some("Next song".into()),
			..song.clone()
		};
		assert!(state.set_local_activities(vec![game.clone(), next.clone()]));
		assert_eq!(
			super::account_activities(&state),
			presence(&state, user.id, Some(Id(10))).2
		);
		let both = label(&state).unwrap();
		assert!(both.starts_with(&game.name) && both.ends_with(next.details.as_deref().unwrap()));
		assert!(!state.set_local_activities(vec![next, game]));
		assert!(state.set_local_activities(vec![]));
		assert_eq!(label(&state), song.details);
		state.members.as_mut().unwrap().freshness = model::Freshness::Unavailable;
		assert!(label(&state).is_none());
	}

	#[test]
	fn dm_presence_does_not_use_a_visible_guild_snapshot() {
		let mut state = test_support::demo_state();
		let user = test_support::message(1, Id(22)).author;
		state.members = Some(model::MemberList {
			guild: Some(Id(10)),
			channel: Id(20),
			request: 1,
			total: 1,
			lazy: false,
			groups: vec![],
			ranges: vec![],
			freshness: model::Freshness::Fresh,
			start: 0,
			slots: vec![Some(model::MemberSlot::Person(model::Member {
				roles: vec![],
				user: user.clone(),
				nick: None,
				status: Some("idle".into()),
				custom_status: Some("Server status".into()),
				activities: vec![],
				clients: model::ClientPlatforms::default(),
			}))],
		});
		state.direct_presences.push(model::MemberPresence {
			user: user.id,
			status: Some("online".into()),
			custom_status: Some("Direct status".into()),
			activities: vec![],
			clients: model::ClientPlatforms::default(),
		});
		assert_eq!(
			presence(&state, user.id, Some(Id(10))).1,
			Some("Server status")
		);
		assert_eq!(presence(&state, user.id, None).1, Some("Direct status"));
		state.gateway_connected = false;
		state.demo = false;
		assert_eq!(
			presence(&state, user.id, None),
			(None, None, [].as_slice(), model::ClientPlatforms::default())
		);
		// Known guild presence survives a reconnect; losing the list clears it.
		assert_eq!(
			presence(&state, user.id, Some(Id(10))).1,
			Some("Server status")
		);
		state.members.as_mut().unwrap().freshness = model::Freshness::Unavailable;
		assert_eq!(
			presence(&state, user.id, Some(Id(10))),
			(None, None, [].as_slice(), model::ClientPlatforms::default())
		);
	}

	#[test]
	fn own_card_shows_the_account_custom_status_as_a_bubble() {
		for full in [false, true] {
			for (own, live, cached, expected) in [
				(
					true,
					"Live account status",
					Some("Old guild status"),
					Some("Live account status"),
				),
				(true, "", Some("Old guild status"), None),
				(true, " \t ", Some("Old guild status"), None),
				(
					true,
					"Live account status",
					None,
					Some("Live account status"),
				),
				(
					false,
					"Unrelated account status",
					Some("Remote user status"),
					Some("Remote user status"),
				),
			] {
				let ctx = egui::Context::default();
				let mut state = test_support::demo_state();
				let account = state.user.clone().unwrap();
				let user = if own {
					account
				} else {
					test_support::message(1, Id(22)).author
				};
				state.selected = Some(Id(20));
				state.members = Some(model::MemberList {
					guild: Some(Id(10)),
					channel: Id(20),
					request: 1,
					total: 1,
					lazy: false,
					groups: vec![],
					ranges: vec![],
					freshness: model::Freshness::Fresh,
					start: 0,
					slots: vec![Some(model::MemberSlot::Person(model::Member {
						roles: vec![],
						user: user.clone(),
						nick: None,
						status: Some("online".into()),
						custom_status: cached.map(str::to_owned),
						activities: vec![],
						clients: model::ClientPlatforms::default(),
					}))],
				});
				let view = ProfileView {
					user: user.id,
					guild: Some(Id(10)),
					request: 0,
					loading: false,
					error: None,
					data: Some(synthetic(&user, None)),
				};
				let mut session = ProfileSession {
					own_status: live.into(),
					full,
					..Default::default()
				};
				let mut painted = String::new();
				for _ in 0..2 {
					let output = ctx.run_ui(
						egui::RawInput {
							screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))),
							..Default::default()
						},
						|ui| {
							show_with_session(
								ui,
								&user,
								Some(&view),
								&state,
								&mut Avatars::default(),
								&mut None,
								&mut FormatCache::default(),
								false,
								pos2(300.0, 100.0),
								&mut session,
							);
						},
					);
					painted.clear();
					output
						.shapes
						.iter()
						.for_each(|shape| text(&shape.shape, &mut painted));
					output.drop_without_applying_deltas();
				}
				if let Some(expected) = expected {
					assert!(painted.contains(expected), "{painted:?}");
				}
				if let Some(cached) = cached.filter(|cached| Some(*cached) != expected) {
					assert!(!painted.contains(cached), "{painted:?}");
				}
			}
		}
	}

	#[test]
	fn private_profiles_show_the_lock_strip_and_notice_and_hide_withheld_sections() {
		let ctx = egui::Context::default();
		let state = test_support::demo_state();
		let user = state
			.channels
			.iter()
			.find(|channel| channel.kind == 1)
			.and_then(|channel| channel.recipients.first().cloned())
			.unwrap();
		let painted = |private: bool| {
			let mut data = synthetic(&user, None);
			data.private = private;
			let view = ProfileView {
				user: user.id,
				guild: None,
				request: 0,
				loading: false,
				error: None,
				data: Some(data),
			};
			let mut session = ProfileSession::default();
			let mut painted = Vec::new();
			for _ in 0..2 {
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 900.0))),
						..Default::default()
					},
					|ui| {
						show_with_session(
							ui,
							&user,
							Some(&view),
							&state,
							&mut Avatars::default(),
							&mut None,
							&mut FormatCache::default(),
							false,
							pos2(300.0, 60.0),
							&mut session,
						);
					},
				);
				painted.clear();
				fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
					match shape {
						egui::Shape::Text(text) => out.push(text.galley.job.text.clone()),
						egui::Shape::Vec(shapes) => {
							shapes.iter().for_each(|shape| walk(shape, out))
						}
						_ => {}
					}
				}
				output
					.shapes
					.iter()
					.for_each(|shape| walk(&shape.shape, &mut painted));
				output.drop_without_applying_deltas();
			}
			painted
		};
		let private = painted(true);
		assert!(
			private.iter().any(|text| text == "Private Profile"),
			"{private:?}"
		);
		assert!(
			private
				.iter()
				.any(|text| text.contains("profile is private"))
		);
		assert!(
			!private
				.iter()
				.any(|text| text == "MEMBER SINCE" || text == "NOTE")
		);
		let public = painted(false);
		assert!(!public.iter().any(|text| text == "Private Profile"));
		assert!(public.iter().any(|text| text == "MEMBER SINCE"));
	}

	/// Checks that the hidden-profile-notes tweak leaves the note section out of profiles.
	#[test]
	fn hidden_profile_notes_tweak_leaves_out_the_note() {
		let ctx = egui::Context::default();
		let state = test_support::demo_state();
		let user = state
			.channels
			.iter()
			.find(|channel| channel.kind == 1)
			.and_then(|channel| channel.recipients.first().cloned())
			.unwrap();
		let painted = |hidden: bool| {
			let view = ProfileView {
				user: user.id,
				guild: None,
				request: 0,
				loading: false,
				error: None,
				data: Some(synthetic(&user, None)),
			};
			let mut session = ProfileSession::default();
			let mut painted = Vec::new();
			for _ in 0..2 {
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 900.0))),
						..Default::default()
					},
					|ui| {
						tweaks(
							ui.ctx(),
							if hidden {
								&[extensions::InterfaceTweak::HiddenProfileNotes]
							} else {
								&[]
							},
						);
						show_with_session(
							ui,
							&user,
							Some(&view),
							&state,
							&mut Avatars::default(),
							&mut None,
							&mut FormatCache::default(),
							true,
							pos2(300.0, 60.0),
							&mut session,
						);
					},
				);
				painted.clear();
				let mut stack: Vec<_> =
					output.shapes.iter().map(|clipped| &clipped.shape).collect();
				while let Some(shape) = stack.pop() {
					match shape {
						egui::Shape::Text(text) => painted.push(text.galley.job.text.clone()),
						egui::Shape::Vec(shapes) => stack.extend(shapes),
						_ => {}
					}
				}
				output.drop_without_applying_deltas();
			}
			painted
		};
		assert!(painted(false).iter().any(|text| text == "NOTE"));
		assert!(!painted(true).iter().any(|text| text == "NOTE"));
	}

	#[test]
	fn a_stranger_without_presence_shows_no_status() {
		let state = State {
			gateway_connected: true,
			..State::default()
		};
		assert_eq!(shown_status(&state, Id(7), None), None);
		assert_eq!(shown_status(&state, Id(7), Some("idle")), Some("idle"));
	}

	#[test]
	fn docked_card_keeps_its_frame_inside_the_panel_and_scrolls() {
		let ctx = egui::Context::default();
		let state = test_support::demo_state();
		let user = state
			.channels
			.iter()
			.find(|channel| channel.kind == 1)
			.and_then(|channel| channel.recipients.first().cloned())
			.unwrap();
		let data = synthetic(&user, None);
		assert!(data.frame.is_some());
		let view = ProfileView {
			user: user.id,
			guild: None,
			request: 0,
			loading: false,
			error: None,
			data: Some(data),
		};
		let mut avatars = Avatars::default();
		avatars.cosmetics = model::CosmeticPreferences::SHOWN;
		let panel = Rect::from_min_size(pos2(900.0, 48.0), vec2(340.0, 500.0));
		let mut session = ProfileSession::default();
		let mut shapes = Vec::new();
		for _ in 0..3 {
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 600.0))),
					..Default::default()
				},
				|ui| {
					ui.scope_builder(UiBuilder::new().max_rect(panel), |ui| {
						ui.set_clip_rect(panel);
						show_docked(
							ui,
							&user,
							Some(&view),
							None,
							&state,
							&mut avatars,
							&mut None,
							&mut FormatCache::default(),
							false,
							&mut session,
						);
					});
				},
			);
			shapes = output.shapes.clone();
			output.drop_without_applying_deltas();
		}
		assert!(!shapes.is_empty());
		for shape in &shapes {
			// Nothing reaches the header above the panel or the conversation beside it.
			let clip = shape.clip_rect;
			assert!(
				clip.top() >= panel.top() - 0.5
					&& clip.left() >= panel.left() - 0.5
					&& clip.bottom() <= panel.bottom() + 0.5,
				"{clip:?}"
			);
			// The card fits the panel; only its details scroll, so nothing runs below it.
			let visible = shape.shape.visual_bounding_rect().intersect(clip);
			assert!(
				!visible.is_positive() || visible.bottom() <= panel.bottom() + 0.5,
				"{visible:?}"
			);
		}
	}

	#[test]
	fn mutual_servers_show_server_nicknames_and_truncate_narrow_rows() {
		let ctx = egui::Context::default();
		let mut state = test_support::demo_state();
		for (id, name) in [
			(Id(901), "Alpha Guild"),
			(Id(902), "Beta Guild"),
			(Id(903), "Gamma Guild"),
			(
				Id(904),
				"Very Long Guild Name That Must Truncate Within The Panel Width",
			),
		] {
			state.guilds.push(model::Guild {
				default_message_notifications: None,
				stickers: None,
				emojis: None,
				id,
				name: name.into(),
				icon: None,
				banner: None,
			});
		}
		let user = User {
			id: Id(500),
			name: "Tester".into(),
			avatar: None,
			webhook: false,
			kind: Default::default(),
			discriminator: 0,
			username: None,
			primary_guild: None,
			cosmetics: None,
		};
		let mut data = synthetic(&user, None);
		data.mutual_guilds = vec![
			model::ProfileGuild {
				id: Id(901),
				nick: Some("Server Alias".into()),
			},
			model::ProfileGuild {
				id: Id(902),
				nick: None,
			},
			model::ProfileGuild {
				id: Id(903),
				nick: Some("   ".into()),
			},
			model::ProfileGuild {
				id: Id(904),
				nick: Some("Very Long Server Nickname That Also Truncates On One Line".into()),
			},
		];
		let mut avatars = Avatars::default();
		let container = Rect::from_min_size(Pos2::ZERO, vec2(MUTUALS_WIDTH, 300.0));
		let mut painted = Vec::new();
		let mut row_bounds = Vec::new();
		for _ in 0..2 {
			painted.clear();
			row_bounds.clear();
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0))),
					..Default::default()
				},
				|ui| {
					let theme = Theme::new(&design::palette(ui), None);
					ui.scope_builder(UiBuilder::new().max_rect(container), |ui| {
						ui.set_width(MUTUALS_WIDTH);
						ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
						let _ =
							mutual_rows(ui, Mutuals::Servers, &data, &state, &mut avatars, &theme);
					});
				},
			);
			let mut stack: Vec<_> = output.shapes.iter().map(|clipped| &clipped.shape).collect();
			while let Some(shape) = stack.pop() {
				match shape {
					egui::Shape::Text(text) => {
						painted.push((text.galley.job.text.clone(), text.galley.rows.len()));
						row_bounds.push(shape.visual_bounding_rect());
					}
					egui::Shape::Vec(shapes) => stack.extend(shapes),
					_ => {}
				}
			}
			output.drop_without_applying_deltas();
		}
		assert!(
			painted.iter().any(|(text, _)| text == "Server Alias"),
			"{painted:?}"
		);
		assert!(
			!painted.iter().any(|(text, _)| text.trim().is_empty()),
			"{painted:?}"
		);
		assert_eq!(
			painted.len(),
			10,
			"expected 4 guild initials + 4 guild names + 2 non-empty nicks: {painted:?}"
		);
		assert!(painted.iter().all(|(_, rows)| *rows == 1), "{painted:?}");
		for bounds in row_bounds {
			assert!(
				bounds.right() <= MUTUALS_WIDTH + 0.5 && bounds.bottom() <= container.bottom(),
				"{bounds:?}"
			);
		}
		let click_pos = pos2(80.0, MUTUAL_ROW * 0.5);
		let mut clicked_action = None;
		for events in [
			vec![
				egui::Event::PointerMoved(click_pos),
				egui::Event::PointerButton {
					pos: click_pos,
					button: egui::PointerButton::Primary,
					pressed: true,
					modifiers: egui::Modifiers::NONE,
				},
			],
			vec![egui::Event::PointerButton {
				pos: click_pos,
				button: egui::PointerButton::Primary,
				pressed: false,
				modifiers: egui::Modifiers::NONE,
			}],
		] {
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0))),
					events,
					..Default::default()
				},
				|ui| {
					let theme = Theme::new(&design::palette(ui), None);
					ui.scope_builder(UiBuilder::new().max_rect(container), |ui| {
						ui.set_width(MUTUALS_WIDTH);
						ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
						if let Some(action) =
							mutual_rows(ui, Mutuals::Servers, &data, &state, &mut avatars, &theme)
						{
							clicked_action = Some(action);
						}
					});
				},
			);
			output.drop_without_applying_deltas();
		}
		assert!(matches!(clicked_action, Some(Action::Server(Id(901)))));
	}

	#[test]
	fn opening_distinct_guild_tags_in_same_guild_replaces_target_instead_of_toggling() {
		let mut session = ProfileSession::default();
		let anchor = Rect::from_min_size(pos2(10.0, 20.0), vec2(40.0, 20.0));
		let first = model::ClanTag {
			guild: Id(42),
			tag: "SRN".into(),
			badge: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
		};
		let second = model::ClanTag {
			guild: Id(42),
			tag: "ALT".into(),
			badge: Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into()),
		};
		session.open_guild_tag(first.clone(), anchor);
		assert_eq!(session.guild_tag_target(), Some(&first));
		session.open_guild_tag(second.clone(), anchor);
		assert_eq!(session.guild_tag_target(), Some(&second));
		session.open_guild_tag(second, anchor);
		assert_eq!(session.guild_tag_target(), None);
	}

	#[test]
	fn scrolled_guild_tag_opener_dismisses_at_old_anchor_and_toggles_at_moved_rect() {
		let ctx = egui::Context::default();
		let state = test_support::demo_state();
		let mut avatars = Avatars::default();
		let mut session = ProfileSession::default();
		let tag = model::ClanTag {
			guild: Id(42),
			tag: "SRN".into(),
			badge: None,
		};
		let screen = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0));
		let slot_a = Rect::from_min_size(pos2(24.0, 24.0), vec2(120.0, 28.0));
		let slot_b = Rect::from_min_size(pos2(24.0, 260.0), vec2(120.0, 28.0));

		let mut run_frame = |slot: Rect, events: Vec<egui::Event>, session: &mut ProfileSession| {
			let mut opener_rect = Rect::NOTHING;
			let mut opener_clicked = false;
			let mut popout_action = None;
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(screen),
					events,
					..Default::default()
				},
				|ui| {
					ui.scope_builder(UiBuilder::new().max_rect(slot), |ui| {
						let response = server_tag(ui, &tag, &mut avatars, true);
						opener_rect = response.rect;
						opener_clicked = response.clicked();
					});
					popout_action = show_guild_tag(ui, &state, &mut avatars, session, false);
				},
			);
			output.drop_without_applying_deltas();
			(opener_rect, opener_clicked, popout_action)
		};

		// Open anchored at the initial chip rect and consume the opening frame.
		let (rect_a, _, _) = run_frame(slot_a, Vec::new(), &mut session);
		session.open_guild_tag(tag.clone(), rect_a);
		let (_, _, action) = run_frame(slot_a, Vec::new(), &mut session);
		assert!(action.is_none());

		// After scrolling the opener to slot_b, pressing the stale rect_a must dismiss.
		let (rect_b, _, action) = run_frame(
			slot_b,
			vec![
				egui::Event::PointerMoved(rect_a.center()),
				egui::Event::PointerButton {
					pos: rect_a.center(),
					button: egui::PointerButton::Primary,
					pressed: true,
					modifiers: egui::Modifiers::NONE,
				},
			],
			&mut session,
		);
		assert!(matches!(action, Some(GuildTagAction::Close)));
		let _ = run_frame(
			slot_b,
			vec![egui::Event::PointerButton {
				pos: rect_a.center(),
				button: egui::PointerButton::Primary,
				pressed: false,
				modifiers: egui::Modifiers::NONE,
			}],
			&mut session,
		);

		// Re-open anchored at rect_a, move pointer over moved rect_b, then press+release:
		// press must not outside-dismiss, and release must toggle the popout closed.
		session.close_guild_tag();
		session.open_guild_tag(tag.clone(), rect_a);
		let _ = run_frame(
			slot_b,
			vec![egui::Event::PointerMoved(rect_b.center())],
			&mut session,
		);
		let (_, _, press_action) = run_frame(
			slot_b,
			vec![egui::Event::PointerButton {
				pos: rect_b.center(),
				button: egui::PointerButton::Primary,
				pressed: true,
				modifiers: egui::Modifiers::NONE,
			}],
			&mut session,
		);
		assert!(press_action.is_none());
		let (_, clicked, release_action) = run_frame(
			slot_b,
			vec![egui::Event::PointerButton {
				pos: rect_b.center(),
				button: egui::PointerButton::Primary,
				pressed: false,
				modifiers: egui::Modifiers::NONE,
			}],
			&mut session,
		);
		assert!(release_action.is_none());
		assert!(clicked);
		session.open_guild_tag(tag, rect_b);
		assert_eq!(session.guild_tag_target(), None);
	}
}
