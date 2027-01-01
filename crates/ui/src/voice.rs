mod viewer;
use crate::channel_marks::{self, Emphasis};
use crate::design::LazyHover;
use crate::menu::{self, Item};
use crate::{MessagingUi, design};
use client_core::{
	Command, State,
	auth::AuthState,
	voice::{Participant, Phase, RosterEntry},
};
use egui::RichText;
use model::{
	Id,
	server_admin::VoiceChange,
	voice_settings::{CameraFrameRate, InputProfile, MicrophoneQuality, NoiseSuppression},
};
pub(super) use viewer::StreamView;

const ALREADY_HERE: &str = "You are already in this call.";
const JOIN_PERMISSIONS: &str =
	"Joining this channel is unavailable with current permission information.";
const PREVIEW_CALLS: &str =
	"Calls are unavailable in the offline preview. No microphone is accessed.";
const VOICE_UNAVAILABLE: &str = "Voice is unavailable in this session.";
const RECONNECT_FIRST: &str = "Reconnect to Discord before calling.";
const WAIT_FOR_DISCONNECT: &str = "Waiting for the previous call to disconnect.";

/// Calls, profile cards and drag targets share refusals. Keep the original value
/// for state, callers and diagnostic reports, even when the language changes.
pub(super) fn call_reason(reason: &str) -> String {
	let key = match reason {
		ALREADY_HERE => "voice-join-already-here",
		JOIN_PERMISSIONS => "voice-join-permissions",
		PREVIEW_CALLS => "voice-join-preview",
		VOICE_UNAVAILABLE => "voice-join-session",
		RECONNECT_FIRST => "voice-join-reconnect",
		WAIT_FOR_DISCONNECT => "voice-join-wait",
		client_core::voice::CALL_FULL => "voice-join-limit",
		client_core::voice::CHANNEL_FULL => "voice-join-full",
		"Joining this call is no longer available" => "voice-join-unavailable",
		"You are already in another call" => "voice-join-another",
		_ => return reason.to_owned(),
	};
	crate::i18n::translate(key)
}

/// Local mutes share the 64 per-user volume slots sent to the mixer.
const MAX_USER_MUTES: usize = 64;

/// Bound per-frame audience pill rendering in large Stage channels; total count is still shown.
const MAX_STAGE_AUDIENCE_RENDERED: usize = 120;
/// Narrowest cell of one listener; a row stretches its cells to the full width.
const AUDIENCE_CELL: egui::Vec2 = egui::vec2(88.0, 88.0);
/// Narrowest speaker tile that still carries its name badge.
const SPEAKER_TILE: f32 = 236.0;

pub(super) struct VoiceDrag(pub Id, pub Id, pub Id);

#[derive(Default)]
pub struct WatchedStream {
	pub streamer: Option<Id>,
	pub texture: Option<egui::load::SizedTexture>,
	pub status: &'static str,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StageTopicEdit {
	Start,
	Edit(Id),
}

#[derive(Default)]
pub(crate) struct StageUiState {
	pub(crate) channel: Option<Id>,
	pub(crate) editing_topic: Option<StageTopicEdit>,
	pub(crate) topic_draft: String,
	pub(crate) confirm_end: Option<Id>,
	pub(crate) moderation: Option<(Id, Id, Id, bool)>,
}

pub(super) enum WatchRequest {
	Start(Id),
	Stop(Id),
}

pub(super) struct CallSwitch {
	from: (Id, u64),
	channel: Id,
	ring: bool,
	generation: u64,
	confirmed_at: Option<std::time::Instant>,
	audio: Option<(bool, bool)>,
	/// Opens the call's channel once the switch starts the join: a profile's Join opens its
	/// voice channel, and a call answered on a plugin's Friends page its conversation.
	open: bool,
}

/// One roster entry as the client shows it; see [`MessagingUi::voice_roster`].
pub struct VoiceRosterRow<'a> {
	pub entry: &'a RosterEntry,
	/// Display name when the member is loaded.
	pub name: Option<&'a str>,
	/// Avatar hash of the resolved user, when the member is loaded and has one.
	pub avatar: Option<&'a str>,
	/// Mute and deafen flags as shown, including the own call's live state.
	pub shown: Participant,
	pub speaking: bool,
}

impl MessagingUi {
	pub(super) fn exit_voice_fullscreen(&mut self) {
		if let Some((_, ctx, previous, focus)) = self.voice_fullscreen.take() {
			self.voice_fullscreen_request = Some(previous);
			ctx.memory_mut(|memory| memory.request_focus(focus));
			ctx.request_repaint();
		}
	}

	pub(super) fn is_voice_fullscreen(&self) -> bool {
		self.voice_fullscreen.is_some()
	}

	/// The fullscreen video's call channel, while it is still available in the stage.
	fn voice_fullscreen_channel(&self, state: &State) -> Option<Id> {
		let (focus, _, _, _) = self.voice_fullscreen.as_ref()?;
		state
			.voice
			.active
			.as_ref()
			.filter(|call| {
				call.phase != Phase::Failed
					&& match focus {
						StageFocus::LocalScreen => {
							self.screen.context
								== Some((state.generation, call.channel, call.request))
								&& self.screen.busy
								&& (self.screen.preview.is_some()
									|| self.screen.preview_paused
									|| self.screen.privacy_paused)
						}
						StageFocus::Stream(user) => call.watches(*user),
						StageFocus::Participant(user) => {
							self.focused_camera(state, call.channel, *user).is_some()
						}
					}
			})
			.map(|call| call.channel)
	}

	pub(super) fn show_fullscreen_voice(&mut self, ctx: &egui::Context, state: &mut State) -> bool {
		let Some((focus, _, _, _)) = self.voice_fullscreen else {
			return false;
		};
		let Some(channel) = self.voice_fullscreen_channel(state) else {
			self.exit_voice_fullscreen();
			return false;
		};
		let screen = ctx.viewport_rect();
		let controls = ctx.content_rect();
		let id = egui::Id::unique("voice-fullscreen");
		let mut exit =
			ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
		let overlay = egui::Modal::new(id)
			.area(
				egui::Modal::default_area(id)
					.fixed_pos(screen.min)
					.constrain_to(screen)
					.fade_in(false),
			)
			.backdrop_color(egui::Color32::TRANSPARENT)
			.frame(egui::Frame::NONE)
			.show(ctx, |ui| {
				ui.set_clip_rect(screen);
				ui.set_min_size(screen.size());
				let rect = egui::Rect::from_min_size(screen.min, screen.size());
				ui.painter()
					.rect_filled(rect, 0, design::stage_fill_color(ui));
				match focus {
					StageFocus::LocalScreen => self.screen_tile(ui, rect, false),
					StageFocus::Stream(user) => {
						self.stream_tile(ui, state, rect, channel, user, true)
					}
					StageFocus::Participant(user) => {
						if let Some((id, size, mirror)) = self.focused_camera(state, channel, user)
						{
							fit_camera(ui, rect, id, size, mirror);
						}
					}
				}
				let button = ui.put(
					egui::Rect::from_min_size(
						controls.right_top() + egui::vec2(-52.0, 12.0),
						egui::Vec2::splat(40.0),
					),
					egui::Button::new("")
						.fill(egui::Color32::from_black_alpha(180))
						.corner_radius(8),
				);
				crate::icons::paint(
					ui.painter(),
					crate::icons::Icon::Close,
					button.rect.shrink(9.0),
					egui::Color32::WHITE,
				);
				button.widget_info(|| {
					egui::WidgetInfo::labeled(
						egui::Role::Button,
						true,
						crate::i18n::translate("voice-exit-fullscreen"),
					)
				});
				exit |= button
					.on_hover_text(crate::i18n::translate("voice-exit-fullscreen-esc"))
					.clicked();
			});
		// "Stop watching" inside the fullscreen tile applies now, not after leaving fullscreen.
		self.apply_watch_request(state);
		exit |= overlay.should_close() || self.voice_fullscreen_channel(state).is_none();
		if exit {
			self.exit_voice_fullscreen();
		}
		true
	}

	/// Effective audio level for all watched streams, independent of participant voice levels.
	pub fn voice_stream_volume(&self) -> u16 {
		if self.voice_stream_muted {
			0
		} else {
			self.voice_stream_volume.unwrap_or(100).min(200)
		}
	}

	/// Fixed session overrides; zero IDs are unused slots. A locally muted speaker is mixed at
	/// zero gain, so unmuting restores the volume chosen for them.
	pub fn voice_user_volumes(&self) -> [(u64, u16); 64] {
		let mut values = self
			.voice_user_volumes
			.as_deref()
			.copied()
			.unwrap_or([(0, 100); 64]);
		for user in self.voice_user_muted.iter().copied() {
			if let Some(slot) = values.iter_mut().find(|(id, _)| *id == user) {
				slot.1 = 0;
			} else if let Some(index) = values.iter().position(|(id, _)| *id == 0).or_else(|| {
				values
					.iter()
					.rposition(|(id, _)| !self.voice_user_muted.contains(id))
			}) {
				values[index] = (user, 0);
			}
		}
		values
	}

	/// Locally muted speakers, for persistence to device settings.
	pub fn voice_user_mutes(&self) -> &[u64] {
		&self.voice_user_muted
	}

	/// Restore persisted local mutes, e.g. at startup.
	pub fn set_voice_user_mutes(&mut self, values: &[u64]) {
		self.voice_user_muted = values
			.iter()
			.copied()
			.filter(|user| *user != 0)
			.take(MAX_USER_MUTES)
			.collect();
	}

	pub(super) fn voice_user_locally_muted(&self, user: Id) -> bool {
		self.voice_user_muted.contains(&user.0)
	}

	pub(super) fn set_voice_user_locally_muted(&mut self, user: Id, muted: bool) {
		self.voice_user_muted.retain(|id| *id != user.0);
		if muted && self.voice_user_muted.len() < MAX_USER_MUTES {
			self.voice_user_muted.push(user.0);
		}
	}

	/// Non-default volume overrides, for persistence to device settings.
	pub fn voice_user_volume_overrides(&self) -> Vec<(u64, u16)> {
		self.voice_user_volumes
			.as_deref()
			.into_iter()
			.flatten()
			.filter(|(id, volume)| *id != 0 && *volume != 100)
			.copied()
			.collect()
	}

	/// Restore persisted per-user volume overrides, e.g. at startup.
	pub fn set_voice_user_volume_overrides(&mut self, values: &[(u64, u16)]) {
		if values.is_empty() {
			self.voice_user_volumes = None;
			return;
		}
		let mut array = [(0u64, 100u16); 64];
		for (slot, value) in array.iter_mut().zip(values.iter().take(64)) {
			*slot = *value;
		}
		self.voice_user_volumes = Some(Box::new(array));
	}

	pub(super) fn set_voice_user_volume(&mut self, user: Id, volume: u16) {
		if volume == 100 {
			if let Some(slot) = self
				.voice_user_volumes
				.as_deref_mut()
				.and_then(|values| values.iter_mut().find(|(id, _)| *id == user.0))
			{
				*slot = (0, 100);
			}
			return;
		}
		let values = self
			.voice_user_volumes
			.get_or_insert_with(|| Box::new([(0, 100); 64]));
		let index = values
			.iter()
			.position(|(id, _)| *id == user.0)
			.or_else(|| values.iter().position(|(id, _)| *id == 0))
			.unwrap_or_else(|| {
				values.rotate_left(1);
				63
			});
		values[index] = (user.0, volume);
	}

	fn voice_participant_menu(
		&mut self,
		response: &egui::Response,
		state: &State,
		entry: &RosterEntry,
	) {
		crate::user_menu::popup(response, egui::Popup::default_response_id(response))
			.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
			.show(|ui| {
				menu::scroll(ui, |ui| self.voice_participant_items(ui, state, entry));
			});
	}

	fn voice_participant_items(&mut self, ui: &mut egui::Ui, state: &State, entry: &RosterEntry) {
		let (guild, channel, user) = (entry.guild, entry.channel, entry.participant.user);
		let own = state.user.as_ref().is_some_and(|own| own.id == user);
		let connected =
			state.demo || (state.gateway_connected && state.auth == AuthState::Authenticated);
		if let Some(call) = state
			.voice
			.active
			.as_ref()
			.filter(|call| call.channel == channel && call.guild.is_none())
			&& !own
			&& !call.participants.iter().any(|p| p.user == user)
		{
			let stop = state.voice.ringing(call.channel).contains(&user);
			if Item::key(if stop {
				"voice-recipient-stop-ringing"
			} else {
				"voice-recipient-ring"
			})
			.enabled(
				state
					.ring_recipient(call.channel, call.request, user, stop)
					.is_some(),
			)
			.pick(ui)
			{
				self.ring_request = Some((call.channel, call.request, user, stop));
			}
			menu::separator(ui);
		}
		if !own && !inactive_recipient(state, channel, user) {
			let muted = self.voice_user_locally_muted(user);
			if ui
				.add(Item::key("voice-voice-participant-menu-mute").checked(muted))
				.on_hover_text(crate::i18n::translate(
					"voice-voice-participant-menu-silence-this-person-on-this-device-only-nobody-else-is",
				))
				.clicked()
			{
				self.set_voice_user_locally_muted(user, !muted);
			}
			let mut volume = self
				.voice_user_volumes
				.as_deref()
				.and_then(|values| values.iter().find(|(id, _)| *id == user.0))
				.map_or(100, |(_, volume)| *volume);
			let before = volume;
			egui::Frame::new()
				.inner_margin(egui::Margin::symmetric(10, 6))
				.show(ui, |ui| {
					gain_slider(ui, &mut volume, "voice-voice-participant-menu-user-volume");
				});
			if before != 100
				&& ui
					.add(Item::key("voice-voice-participant-menu-reset-volume"))
					.clicked()
			{
				volume = 100;
			}
			if volume != before {
				self.set_voice_user_volume(user, volume);
			}
			menu::separator(ui);
		}
		if state.is_stage_channel(channel) && state.can_manage_stage_speakers(channel) && !own {
			let enabled = !state.voice.stage_pending && connected;
			let participant = &entry.participant;
			let rows: &[(&str, bool)] = if participant.suppressed && participant.request_to_speak {
				&[
					("stage-invite-to-speak", false),
					("stage-dismiss-request", true),
				]
			} else if participant.suppressed {
				&[("stage-invite-to-speak", false)]
			} else if participant.stage_invited() {
				&[("stage-dismiss-request", true)]
			} else {
				&[("stage-move-to-audience", true)]
			};
			for (label, suppress) in rows {
				if Item::key(label).enabled(enabled).pick(ui) {
					self.stage_ui.moderation = Some((guild, channel, user, *suppress));
				}
			}
			menu::separator(ui);
		}
		let muted = entry.participant.server_muted;
		let enabled = !state.server_admin.pending && connected;
		if state.can_moderate_voice(guild, channel, user, VoiceChange::Mute(!muted))
			&& Item::key("voice-server-mute")
				.checked(muted)
				.danger()
				.enabled(enabled)
				.pick(ui)
		{
			self.voice_moderation = Some((guild, channel, user, VoiceChange::Mute(!muted)));
		}
		if state.can_moderate_voice(guild, channel, user, VoiceChange::Move(None)) {
			Item::key("voice-move-to")
				.enabled(enabled)
				.submenu(ui, |ui| {
					for target in state.channels.iter().filter(|target| {
						target.guild == Some(guild)
							&& target.is_guild_voice()
							&& target.id != channel
							&& state.can_view(target.id)
							&& state.permission(target.id, model::permissions::CONNECT)
								== Some(true)
					}) {
						let row = Item::new(&target.name).icon(crate::icons::Icon::Speaker);
						if ui.push_id(target.id, |ui| row.pick(ui)).inner {
							self.voice_moderation =
								Some((guild, channel, user, VoiceChange::Move(Some(target.id))));
						}
					}
				});
			if Item::key("voice-disconnect-member")
				.danger()
				.enabled(enabled)
				.pick(ui)
			{
				self.voice_moderation = Some((guild, channel, user, VoiceChange::Move(None)));
			}
		}
		menu::separator(ui);
		if let Some(member) = resolve_member(state, entry).0 {
			crate::user_menu::contents_inner(
				ui,
				state,
				member,
				crate::user_menu::Place::Conversation(channel),
				&mut self.profile,
				&mut self.user_action,
				None,
			);
		}
	}

	pub(super) fn is_speaking(
		&self,
		state: &State,
		channel: Id,
		participant: &Participant,
	) -> bool {
		!inactive_recipient(state, channel, participant.user)
			&& !self.voice_user_locally_muted(participant.user)
			&& !participant.muted
			&& !participant.deafened
			&& !participant.server_muted
			&& !participant.server_deafened
			&& state.voice.active.as_ref().is_some_and(|call| {
				call.channel == channel
					&& matches!(call.phase, Phase::Connected | Phase::Waiting)
					&& !call.deafened
					&& !call.server_deafened
			})
			&& self.voice_speaking.contains(&participant.user)
	}

	/// Everyone in a voice channel the account can view, as the client shows them: the
	/// resolved display name when the member is loaded, the shown mute and deafen flags,
	/// and whether the speaking indicator is lit. Channels without a positive view grant
	/// are left out, like the directory. The active call's channel comes first, so callers
	/// that cap the rows never drop the call on busy accounts. For plugin snapshots; no
	/// audio data leaves this summary.
	pub fn voice_roster<'a>(
		&'a self,
		state: &'a State,
	) -> impl Iterator<Item = VoiceRosterRow<'a>> + 'a {
		// The roster is kept in update order, so the call just joined sits at the end.
		let call = state.voice.active.as_ref().map(|call| call.channel);
		let rows = &state.voice.roster;
		let ordered = rows
			.iter()
			.filter(move |entry| Some(entry.channel) == call)
			.chain(rows.iter().filter(move |entry| Some(entry.channel) != call));
		// Snapshots and the change key walk every row each frame, so rows needing the
		// member fallback share one index of the loaded list. It is built on first use:
		// rows filtered out or already carrying their member never pay for it.
		let mut index = None;
		ordered.filter_map(move |entry| {
			if !state.can_view(entry.channel) {
				return None;
			}
			let shown = shown_participant(state, entry);
			let member = entry.member.as_ref().or_else(|| {
				index
					.get_or_insert_with(|| MemberIndex::build(state))
					.get(entry.guild, entry.participant.user)
			});
			let (user, name) = resolve_member_with(state, member, entry);
			Some(VoiceRosterRow {
				entry,
				name,
				avatar: user.and_then(|user| user.avatar.as_deref()),
				speaking: self.is_speaking(state, entry.channel, &shown),
				shown,
			})
		})
	}

	pub(super) fn voice_channel_button(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		channel: &model::Channel,
		selected: bool,
		draggable: bool,
	) -> (egui::Response, bool) {
		let colors = design::palette(ui);
		let call = state
			.voice
			.active
			.as_ref()
			.filter(|c| c.channel == channel.id);
		let connected = call.is_some_and(|c| matches!(c.phase, Phase::Waiting | Phase::Connected));
		let elapsed = call.and_then(elapsed_label);
		let access = state.channel_access(channel.id);
		let viewable = !access.hidden();
		let focus_before_row = ui.memory(|memory| memory.focused());
		let (rect, response) = ui
			.push_id(channel.id, |ui| {
				ui.allocate_exact_size(
					egui::vec2(ui.available_width(), 34.0),
					if viewable {
						if draggable {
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
		let hovered = viewable && (response.hovered() || response.has_focus());
		if selected {
			ui.painter().rect_filled(row, 8, colors.selected);
		} else if hovered {
			ui.painter()
				.rect_filled(row, 8, crate::design::row_highlight(ui, colors.hover, 1.0));
		}
		let (unread, count) = crate::notifications::row_activity(state, channel, viewable);
		let unread_while_connected = unread && connected;
		let text_color = channel_marks::tint(
			&colors,
			access,
			if !viewable {
				Emphasis::Unavailable
			} else if connected {
				Emphasis::Connected
			} else if selected || hovered {
				Emphasis::Focused
			} else {
				Emphasis::Idle
			},
		);
		if unread_while_connected && !selected && !access.muted() {
			ui.painter().rect_filled(
				egui::Rect::from_center_size(
					egui::pos2(row.left() - 6.0, row.center().y),
					egui::vec2(4.0, 8.0),
				),
				2,
				colors.text_strong,
			);
		}
		let glyph = egui::Rect::from_center_size(
			row.left_center() + egui::vec2(18.0, 0.0),
			egui::Vec2::splat(20.0),
		);
		let locked = voice_channel_locked(state, channel);
		let stage = channel.is_stage();
		let stage_instance = (stage && viewable)
			.then(|| state.voice.stage_instance(channel.id))
			.flatten();
		let icon = if locked {
			crate::icons::Icon::Lock
		} else if stage {
			crate::icons::Icon::Stage
		} else {
			crate::icons::Icon::Speaker
		};
		if locked {
			// A full lock replaces the speaker, so no cutout or small corner badge is needed.
			crate::icons::paint(ui.painter(), icon, glyph, text_color);
		} else {
			channel_marks::paint_glyph(ui.painter(), access, icon, glyph, text_color);
		}
		channel_marks::paint(ui.painter(), access, row, glyph, text_color, !locked);
		let marks = channel_marks::trailing(access);
		let chat_id = response.id.with("chat");
		let show_chat = viewable
			&& (response.container_hovered()
				|| focus_before_row == Some(response.id)
				|| response.has_focus()
				|| ui.memory(|memory| memory.has_focus(chat_id)));
		let chat_width = if show_chat { 26.0 } else { 0.0 };
		let mut open_chat = false;
		if show_chat {
			let button = egui::Rect::from_center_size(
				row.right_center() - egui::vec2(16.0 + marks, 0.0),
				egui::Vec2::splat(24.0),
			);
			let chat = ui.interact(button, chat_id, egui::Sense::click());
			let label = self.language.text("show-chat");
			chat.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
			if chat.hovered() || chat.has_focus() {
				ui.painter().rect_filled(button, 5, colors.hover);
			}
			crate::icons::paint(
				ui.painter(),
				crate::icons::Icon::Forum,
				button.shrink(4.0),
				text_color,
			);
			open_chat = chat.on_hover_text(label).clicked();
		}
		let occupancy = channel.user_limit.map(|limit| {
			let people = state
				.voice
				.roster
				.iter()
				.filter(|r| r.channel == channel.id)
				.count();
			(people, limit)
		});
		let limit_width = if occupancy.is_some() { 56.0 } else { 0.0 };
		let elapsed_width = if elapsed.is_some() { 64.0 } else { 0.0 };
		let badge_width = if count > 0 { 34.0 } else { 0.0 };
		let live_dot_width = if stage_instance.is_some() && !locked {
			14.0
		} else {
			0.0
		};
		let name_width = (row.width()
			- 40.0
			- limit_width
			- elapsed_width
			- badge_width
			- live_dot_width
			- marks
			- chat_width)
			.max(10.0);
		let mut name_job = egui::text::LayoutJob::simple_singleline(
			channel.name.clone(),
			egui::FontId::new(
				15.0 * f32::from(self.text_sizes.channels) / 100.0,
				design::medium_family(ui.ctx()),
			),
			text_color,
		);
		name_job.wrap.max_width = name_width;
		name_job.wrap.max_rows = 1;
		name_job.wrap.break_anywhere = true;
		let name = ui.painter().layout_job(name_job);
		let name_rect = egui::Rect::from_min_size(
			egui::pos2(row.left() + 34.0, row.center().y - name.size().y * 0.5),
			egui::vec2(name_width, name.size().y),
		);
		ui.painter()
			.with_clip_rect(name_rect)
			.galley(name_rect.min, name, text_color);
		if let Some((people, limit)) = occupancy {
			user_limit_pill(
				ui,
				row.right_center() - egui::vec2(8.0 + marks + chat_width, 0.0),
				people,
				limit,
			);
		}
		if let Some(elapsed) = &elapsed {
			ui.painter().text(
				row.right_center() - egui::vec2(8.0 + marks + chat_width + limit_width, 0.0),
				egui::Align2::RIGHT_CENTER,
				elapsed,
				egui::FontId::monospace(11.0),
				text_color,
			);
		}
		if count > 0 {
			crate::notifications::badge(
				ui,
				row.right_center()
					- egui::vec2(20.0 + marks + chat_width + limit_width + elapsed_width, 0.0),
				count,
				if selected {
					colors.selected
				} else if hovered {
					colors.hover
				} else {
					colors.sidebar
				},
			);
		}
		if stage_instance.is_some() && !locked {
			ui.painter().circle_filled(
				row.right_center()
					- egui::vec2(
						10.0 + marks + chat_width + limit_width + elapsed_width + badge_width,
						0.0,
					),
				4.0,
				colors.positive,
			);
		}
		if elapsed.is_some() && ui.is_rect_visible(response.rect) {
			ui.ctx()
				.request_repaint_after(std::time::Duration::from_secs(1));
		}
		response.widget_info(|| {
			egui::WidgetInfo::selected(
				egui::Role::Button,
				viewable,
				selected,
				format!(
					"{} {}{}{}{}{}{}; {} {}",
					channel.name,
					crate::i18n::translate(if stage {
						"categories-paint-shelf-rule-stage-channel"
					} else {
						"voice-voice-channel-button-voice-channel"
					}),
					occupancy.map_or(String::new(), |(people, limit)| format!(
						", {people}/{limit}"
					)),
					if locked {
						format!(
							", {}",
							crate::i18n::translate("profiles-in-voice-unavailable")
						)
					} else {
						String::new()
					},
					channel_marks::label(access),
					if connected {
						crate::i18n::translate("voice-voice-channel-button-connected")
					} else {
						String::new()
					},
					if unread_while_connected {
						crate::i18n::translate("categories-channel-list-unread")
					} else {
						String::new()
					},
					count,
					crate::i18n::translate("categories-channel-list-notifications")
				),
			)
		});
		let topic_suffix = stage_instance
			.map(|inst| format!(" · {}", inst.topic))
			.unwrap_or_default();
		let action_label = if stage {
			crate::i18n::translate("stage-view-channel")
		} else {
			crate::i18n::translate("voice-view-channel")
		};
		let response = response.on_hover_text_with(|| {
			format!(
				"{} · {}{}{}{}{}{}",
				channel.name,
				action_label,
				topic_suffix,
				occupancy.map_or(String::new(), |(people, limit)| format!(
					" · {}",
					crate::i18n::translate_args(
						"voice-channel-occupancy",
						&[
							("people", &people.to_string()),
							("limit", &limit.to_string()),
						],
					)
				)),
				if locked {
					format!(
						" · {}",
						crate::i18n::translate("profiles-in-voice-unavailable")
					)
				} else {
					String::new()
				},
				channel_marks::label(access),
				if connected {
					format!(" · {}", crate::i18n::translate("voice-channel-connected"))
				} else {
					String::new()
				}
			)
		});
		(response, open_chat)
	}

	/// Moves the dragged voice member to the channel under the pointer; the channel and everyone
	/// listed in it are one target. Returns the channel to open when the account moved itself.
	pub(super) fn voice_drop(
		&mut self,
		ui: &egui::Ui,
		state: &State,
		rows: &[(Id, egui::Rect)],
		list: egui::Rect,
		over: &egui::Painter,
	) -> Option<Id> {
		let source = egui::DragAndDrop::payload::<VoiceDrag>(ui.ctx())?;
		let pointer = ui
			.ctx()
			.pointer_hover_pos()
			.filter(|pointer| list.contains(*pointer))?;
		let group = rows
			.chunk_by(|(a, _), (b, _)| a == b)
			.find(|group| group.iter().any(|(_, rect)| rect.contains(pointer)))?;
		let target = group[0].0;
		if target == source.1 || state.channel(target)?.guild != Some(source.0) {
			return None;
		}
		let own = state.user.as_ref().is_some_and(|user| user.id == source.2)
			&& state
				.voice
				.active
				.as_ref()
				.is_some_and(|call| call.guild == Some(source.0) && call.channel == source.1);
		let change = VoiceChange::Move(Some(target));
		let unavailable = if own {
			self.call_unavailable(state, target)
		} else if state.can_moderate_voice(source.0, source.1, source.2, change) {
			None
		} else {
			return None;
		};
		let colors = design::palette(ui);
		let rect = group
			.iter()
			.fold(egui::Rect::NOTHING, |all, (_, rect)| all.union(*rect));
		over.rect_stroke(
			rect.shrink(1.0),
			6,
			(
				2.0,
				if unavailable.is_some() {
					colors.danger
				} else {
					colors.positive
				},
			),
			egui::StrokeKind::Inside,
		);
		if !ui.input(|input| input.pointer.any_released()) {
			return None;
		}
		egui::DragAndDrop::take_payload::<VoiceDrag>(ui.ctx());
		if !own {
			self.voice_moderation = Some((source.0, source.1, source.2, change));
			return None;
		}
		if let Some(reason) = unavailable {
			self.toasts.push(design::Level::Error, call_reason(reason));
			return None;
		}
		self.voice_join = Some(target);
		Some(target)
	}

	pub(super) fn voice_participant(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		entry: &RosterEntry,
	) {
		let colors = design::palette(ui);
		let member = roster_member(state, entry);
		let (user, name) = resolve_member_with(state, member, entry);
		let name = &*participant_name(name);
		// Like the member list, the name takes the member's highest colored role.
		let role_colors = member
			.and_then(|member| state.member_roles(entry.guild, member).1)
			.map(|role| role.colors());
		ui.push_id(
			("voice-participant", entry.channel, entry.participant.user),
			|ui| {
				let own = state
					.user
					.as_ref()
					.is_some_and(|user| user.id == entry.participant.user);
				let draggable = (state.demo
					|| (state.gateway_connected && state.auth == AuthState::Authenticated))
					&& if own {
						state.voice.active.as_ref().is_some_and(|call| {
							call.guild == Some(entry.guild) && call.channel == entry.channel
						})
					} else {
						!state.server_admin.pending
							&& state.can_moderate_voice(
								entry.guild,
								entry.channel,
								entry.participant.user,
								VoiceChange::Move(None),
							)
					};
				let (rect, row) = ui.allocate_exact_size(
					egui::vec2(ui.available_width(), 34.0),
					if draggable {
						egui::Sense::click_and_drag()
					} else {
						egui::Sense::click()
					},
				);
				if draggable && row.drag_started_by(egui::PointerButton::Primary) {
					row.dnd_set_drag_payload(VoiceDrag(
						entry.guild,
						entry.channel,
						entry.participant.user,
					));
				}
				row.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
				let hovered = row.contains_pointer() || row.has_focus();
				if hovered {
					ui.painter().rect_filled(
						rect.shrink2(egui::vec2(0.0, 1.0)),
						8,
						crate::design::row_highlight(ui, colors.hover, 1.0),
					);
				}
				let name_color = if hovered {
					colors.text_strong
				} else {
					colors.muted
				};
				// Keep the avatar and LIVE pill clear of the row's rounded hover edge while
				// the row itself still spans the full width for hit testing.
				let content = rect.shrink2(egui::vec2(8.0, 0.0));
				let mut inner = ui.new_child(
					egui::UiBuilder::new()
						.max_rect(content)
						.layout(egui::Layout::left_to_right(egui::Align::Center)),
				);
				inner.spacing_mut().item_spacing.x = 6.0;
				// The name label carries the row's only tooltip.
				let avatar = match user {
					Some(user) => self.avatars.show_quiet(&mut inner, user, 28.0, state.demo),
					None => {
						let (r, response) = inner
							.allocate_exact_size(egui::Vec2::splat(28.0), egui::Sense::hover());
						design::paint_avatar(&inner, name, 28.0, r);
						response
					}
				};
				if self.is_speaking(state, entry.channel, &entry.participant) {
					speaking_avatar(&inner, &avatar, name);
				}
				let locally_muted = self.voice_user_locally_muted(entry.participant.user);
				let shown = shown_participant(state, entry);
				inner.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
					// Deafening implies muted; Discord shows only the headphones then.
					if shown.deafened || shown.server_deafened {
						status_icon(
							ui,
							crate::icons::Icon::HeadphonesSlash,
							colors.muted,
							if shown.server_deafened {
								"voice-voice-participant-deafened-by-server"
							} else {
								"voice-voice-participant-deafened"
							},
						);
					} else if shown.muted || shown.server_muted {
						status_icon(
							ui,
							crate::icons::Icon::MicrophoneSlash,
							colors.muted,
							if shown.server_muted {
								"voice-voice-participant-muted-by-server"
							} else {
								"voice-voice-participant-microphone-muted"
							},
						);
					}
					if locally_muted {
						status_icon(
							ui,
							crate::icons::Icon::Speaker,
							colors.danger,
							"voice-voice-participant-muted-for-you-on-this-device",
						);
					}
					if entry.participant.streaming {
						live_badge(ui);
					}
					if state.is_stage_channel(entry.channel) && shown.request_to_speak {
						let (color, key) = if shown.stage_invited() {
							(colors.positive, "stage-invited-badge")
						} else {
							(colors.accent, "stage-requested-badge")
						};
						status_icon(ui, crate::icons::Icon::Hand, color, key);
					}
					ui.allocate_ui_with_layout(
						egui::vec2(ui.available_width(), 28.0),
						egui::Layout::left_to_right(egui::Align::Center),
						|ui| {
							let mut font = egui::TextStyle::Body.resolve(ui.style());
							font.size *= f32::from(self.text_sizes.members) / 100.0;
							let text = crate::role_names::galley(
								ui,
								name,
								font,
								role_colors,
								if hovered {
									colors.hover
								} else {
									colors.sidebar
								},
								name_color,
								ui.available_width(),
							);
							ui.add(
								egui::Label::new(text)
									.truncate()
									.show_tooltip_when_elided(false)
									.selectable(false),
							)
							.on_hover_text(name);
						},
					);
				});
				self.voice_participant_menu(&row, state, entry);
				if entry.participant.streaming {
					self.stream_preview_popup(ui, &row, state, entry);
				}
				if let Some(user) = user {
					self.profile.person_click(ui, &row, None, user);
				}
			},
		);
	}

	/// Shows the hover preview of a participant's live stream with a Watch button, requesting the
	/// preview image when the popup opens and sizing it for the large-preview tweak.
	fn stream_preview_popup(
		&mut self,
		ui: &mut egui::Ui,
		row: &egui::Response,
		state: &State,
		entry: &RosterEntry,
	) {
		let target = (entry.guild, entry.channel, entry.participant.user);
		// A large-preview tweak doubles the image; the popup grows around it.
		let scale: f32 = if crate::interface_tweaks::on(
			ui.ctx(),
			extensions::InterfaceTweak::LargeStreamPreview,
		) {
			2.0
		} else {
			1.0
		};
		// The popup opens beside the row and keeps that anchor. Fit the image to the space
		// below the row instead of letting a too-tall card flip above it after the first
		// measurement; the tweak still doubles the image when the window has room.
		let viewport = ui.ctx().content_rect();
		let fit = ((viewport.right() - row.rect.right() - 8.0 - 24.0) / 300.0)
			.min((viewport.bottom() - row.rect.top() - 8.0 - 110.0) / 169.0)
			.max(0.4);
		let image = egui::vec2(300.0, 169.0)
			* if scale > 1.0 {
				scale.min(fit)
			} else {
				fit.min(1.0)
			};
		// Keep the card at a position computed from its known height. A popup area would
		// otherwise re-clamp after measuring the content, visibly shifting the card after it
		// first appears. The top is clamped once so the whole card stays on screen.
		let height = image.y + 110.0;
		let top = row.rect.top().clamp(
			viewport.top() + 8.0,
			(viewport.bottom() - height - 8.0).max(viewport.top() + 8.0),
		);
		// Stream previews are a direct roster interaction, so don't wait for the general tooltip
		// delay. Keep the popup open while the pointer crosses the gap from the row into its
		// contents.
		let pointer = ui.ctx().pointer_hover_pos();
		let over_popup = pointer.is_some_and(|pointer| {
			self.stream_preview_hover.is_some_and(|(previous, rect)| {
				previous == target && rect.expand(8.0).contains(pointer)
			})
		});
		let everything_visible = ui.ctx().memory(|memory| memory.everything_is_visible());
		let open = everything_visible || row.contains_pointer() || over_popup;
		if open {
			let frame = ui.ctx().cumulative_frame_nr();
			if !self
				.stream_preview_open
				.is_some_and(|(previous, last_frame)| {
					previous == target && frame <= last_frame.saturating_add(1)
				}) {
				self.stream_preview_request = Some(target);
			}
			self.stream_preview_open = Some((target, frame));
		}
		let colors = design::palette(ui);
		let mut watch_clicked = false;
		let shown = open.then(|| {
			egui::Area::new(egui::Id::unique(("stream-preview", target)))
				.order(egui::Order::Tooltip)
				.fixed_pos(egui::pos2(row.rect.right() + 8.0, top))
				// The position is already clamped above; disabling the area's own constraint
				// keeps the card from moving once its measured size is known.
				.constrain(false)
				.interactable(true)
				.sense(egui::Sense::click())
				.accessibility_parent(row.id)
				.accessible_name(crate::i18n::translate("voice-stream-preview"))
				.show(ui.ctx(), |ui| {
					egui::Frame::popup(&row.ctx.style_of(row.ctx.theme()))
						.fill(colors.raised)
						.inner_margin(12)
						.corner_radius(10)
						.show(ui, |ui| {
							ui.set_width(image.x);
							ui.spacing_mut().item_spacing.y = 10.0;
							ui.horizontal(|ui| {
								ui.label(
									design::semibold(
										ui,
										crate::i18n::translate("voice-streaming-now"),
										15.0,
									)
									.color(colors.text_strong),
								);
								live_badge(ui);
							});
							let watching =
								self.watching(state, entry.channel, entry.participant.user);
							let is_own = state
								.user
								.as_ref()
								.is_some_and(|user| user.id == entry.participant.user);
							let can_watch = !watching
								&& self.can_watch(state, entry.channel, entry.participant.user);
							// Already watching: a click focuses the stream instead of starting it.
							let focusable = watching && !is_own;
							let watch_actionable = can_watch || focusable;
							let url = state
								.voice
								.preview
								.as_ref()
								.filter(|preview| {
									(preview.guild, preview.channel, preview.user) == target
								})
								.and_then(|preview| preview.url.clone())
								.or_else(|| {
									state.demo.then(|| {
										format!(
											"https://cdn.discordapp.com/streams/guild:{}:{}:{}/0123456789abcdef.png",
											entry.guild, entry.channel, entry.participant.user
										)
									})
								});
							let image_rect = if let Some(url) = url {
								self.avatars
									.show_media(
										ui,
										&model::EmbedMedia {
											url: Some(url),
											width: 512,
											height: 288,
											..Default::default()
										},
										image,
										state.demo,
										crate::avatars::Surface::Banner,
									)
									.response
									.rect
							} else {
								let (rect, _) = ui.allocate_exact_size(image, egui::Sense::hover());
								ui.painter().rect_filled(rect, 8, colors.canvas);
								let preview = state.voice.preview.as_ref().filter(|preview| {
									(preview.guild, preview.channel, preview.user) == target
								});
								if preview.is_some_and(|preview| preview.loading) {
									ui.put(
										egui::Rect::from_center_size(
											rect.center(),
											egui::Vec2::splat(24.0),
										),
										egui::Spinner::new().color(colors.muted),
									);
								} else {
									ui.painter().text(
										rect.center(),
										egui::Align2::CENTER_CENTER,
										preview.and_then(|preview| preview.error).map_or_else(
											|| {
												crate::i18n::translate(
													"voice-preview-hidden-or-unavailable",
												)
											},
											str::to_owned,
										),
										egui::FontId::proportional(13.0),
										colors.muted,
									);
								}
								rect
							};
							// The preview frame itself is a second watch target. Its hover overlay makes the
							// action explicit without relying on the button below it.
							let preview_response = ui.interact(
								image_rect,
								ui.scope_id().with("stream-preview-click"),
								if watch_actionable {
									egui::Sense::click()
								} else {
									egui::Sense::hover()
								},
							);
							let overlay = if is_own {
								Some("voice-you-re-streaming")
							} else if watching {
								Some("profiles-activity-verb-watching")
							} else if can_watch {
								Some("voice-watch-stream")
							} else {
								None
							};
							if let Some(label) = overlay
								&& preview_response.hovered()
							{
								ui.painter().rect_filled(
									image_rect,
									8,
									egui::Color32::from_black_alpha(150),
								);
								ui.painter().text(
									image_rect.center(),
									egui::Align2::CENTER_CENTER,
									crate::i18n::translate(label),
									egui::FontId::new(16.0, design::medium_family(ui.ctx())),
									egui::Color32::WHITE,
								);
								if watch_actionable {
									ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
								}
							}
							if watch_actionable && preview_response.clicked() {
								self.stream_preview_watch =
									Some((entry.channel, entry.participant.user));
								watch_clicked = true;
							}
							let button_label = if is_own {
								"voice-you-re-streaming"
							} else if watching {
								"profiles-activity-verb-watching"
							} else {
								"voice-watch-stream"
							};
							let button = ui
								.add_enabled_ui(watch_actionable, |ui| {
									design::positive_icon_button(
										ui,
										crate::icons::Icon::ScreenShare,
										button_label,
									)
								})
								.inner
								.on_disabled_hover_text(crate::i18n::translate(if is_own {
									"voice-already-streaming-here"
								} else if watching {
									"voice-already-watching-stream"
								} else if Self::watch_limit_reached(state, entry.channel) {
									"voice-stop-watching-before-another"
								} else {
									"voice-join-before-watching"
								}));
							if button.clicked() {
								self.stream_preview_watch =
									Some((entry.channel, entry.participant.user));
								watch_clicked = true;
							}
						})
						.inner
				})
		});
		if watch_clicked {
			// The watch action closes the preview instead of reopening it under the pointer.
			self.stream_preview_hover = None;
			self.stream_preview_open = None;
		} else if open {
			self.stream_preview_hover = shown.as_ref().map(|shown| (target, shown.response.rect));
		} else if self
			.stream_preview_hover
			.is_some_and(|(previous, _)| previous == target)
		{
			// A later streaming row must not clear the card owned by the row under the pointer.
			self.stream_preview_hover = None;
		}
		if !open
			&& self
				.stream_preview_open
				.is_some_and(|(previous, _)| previous == target)
		{
			self.stream_preview_open = None;
		}
	}

	pub(super) fn apply_stream_preview_watch(
		&mut self,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		let Some((channel, user)) = self.stream_preview_watch else {
			return;
		};
		// DM calls have no guild roster entry; their live shares come from the call itself.
		let live = state.voice.roster.iter().any(|entry| {
			entry.channel == channel
				&& entry.participant.user == user
				&& entry.participant.streaming
		}) || state.voice.active.as_ref().is_some_and(|call| {
			call.channel == channel
				&& call.guild.is_none()
				&& matches!(call.phase, Phase::Connected | Phase::Waiting)
				&& call
					.participants
					.iter()
					.any(|participant| participant.user == user && participant.streaming)
		});
		if !live {
			self.stream_preview_watch = None;
			state.status = "This stream is no longer live";
			return;
		}
		let mut open_stage = false;
		match state
			.voice
			.active
			.as_ref()
			.map(|call| (call.channel, call.phase))
		{
			None => {
				if self
					.request_call_audio(state, channel, false, None, commands)
					.is_err()
				{
					self.stream_preview_watch = None;
					state.status = "Could not join this stream's voice channel";
				} else {
					open_stage = true;
				}
			}
			Some((active, _)) if active != channel => {
				self.stream_preview_watch = None;
				state.status = "Leave the current call before watching this stream";
			}
			Some((_, Phase::Connected | Phase::Waiting)) => {
				self.stream_preview_watch = None;
				if self.watching(state, channel, user) {
					// Already watched: focusing needs no free watch slot, even when both are occupied.
					self.voice_focus = Some(StageFocus::Stream(user));
					open_stage = true;
				} else if self.start_watching(state, user) {
					open_stage = true;
				} else if Self::watch_limit_reached(state, channel) {
					state.status = "Stop watching a stream before opening another";
				} else {
					state.status = "This stream is not available in the connected voice channel";
				}
			}
			Some((_, Phase::Failed)) => {
				self.stream_preview_watch = None;
			}
			Some((_, _)) => {}
		}
		// Watching from the sidebar preview must bring its stage into view instead of leaving
		// the user reading another conversation while the share starts behind it.
		if open_stage && let Some(command) = state.select(channel) {
			commands.push(command);
		}
	}

	/// Guild voice channel: Discord-style black stage with participant tiles and, when
	/// connected, the call control bar; otherwise a Join Voice button.
	pub(super) fn voice_channel(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		channel: Id,
		commands: &mut Vec<Command>,
	) {
		let call = state.voice.active.as_ref().filter(|c| c.channel == channel);
		let connected = call.is_some();
		let invited = call.is_some_and(client_core::voice::Call::stage_invited);
		let audience =
			call.is_some_and(|call| call.phase == Phase::Failed || call.stage_listen_only());
		let is_stage = state.is_stage_channel(channel);
		// A Stage has its own page, but an enlarged video is shown as in any voice channel.
		if is_stage && !(connected && self.voice_focus.is_some() && state.can_view(channel)) {
			self.stage_channel(ui, state, channel, commands);
			return;
		}
		let stage = ui.available_rect_before_wrap();
		ui.painter()
			.rect_filled(stage, 0, design::stage_fill_color(ui));
		let (rect, _) = ui.allocate_exact_size(stage.size(), egui::Sense::hover());
		let notices = self.stage_notices(state, channel, connected);
		let bottom = CONTROL_HEIGHT + 2.0 * STAGE_MARGIN;
		// In the call, the bar fades in on hover and an enlarged video fills the stage.
		// An invitation to speak stays in sight until it is answered.
		let reveal = if connected && !invited {
			chrome_reveal(ui, rect, "voice-stage-chrome")
		} else {
			1.0
		};
		let full = connected && self.voice_focus.is_some() && !self.voice_focus_participants;
		let body = if full {
			rect
		} else {
			egui::Rect::from_min_max(
				rect.left_top() + egui::vec2(STAGE_MARGIN, STAGE_MARGIN),
				egui::pos2(rect.right() - STAGE_MARGIN, rect.bottom() - bottom),
			)
		};
		let mut body_ui = ui.new_child(
			egui::UiBuilder::new()
				.max_rect(body)
				.layout(egui::Layout::top_down(egui::Align::Min)),
		);
		// A short stage clips notices and tiles instead of drawing them over the call bar.
		body_ui.set_clip_rect(body.intersect(ui.clip_rect()));
		stage_notices(&mut body_ui, &notices);
		call_failure(
			&mut body_ui,
			state
				.voice
				.active
				.as_ref()
				.filter(|c| c.channel == channel)
				.and_then(|c| c.error),
			STAGE_TEXT,
		);
		if is_stage {
			stage_failure(&mut body_ui, state);
		}

		let entries = if is_stage {
			// Raised hands and the audience stay on the Stage's own page.
			let roster = state.voice.roster.iter();
			roster
				.filter(|entry| {
					entry.channel == channel && shown_participant(state, entry).stage_speaker()
				})
				.cloned()
				.collect()
		} else {
			stage_participants(state, channel)
		};
		if entries.is_empty() {
			self.voice_focus = None;
			body_ui.add_space((body_ui.available_height() * 0.4).max(0.0));
			body_ui.vertical_centered(|ui| {
				ui.label(
					design::semibold(
						ui,
						crate::i18n::translate_if_key(if !state.demo && !state.gateway_connected {
							"voice-voice-channel-participant-list-unavailable-while-disconnected"
						} else {
							"voice-voice-channel-no-one-s-here-yet"
						}),
						18.0,
					)
					.color(STAGE_TEXT),
				);
			});
		} else {
			if !state.demo && !state.gateway_connected {
				body_ui.label(
					RichText::new(crate::i18n::translate(
						"voice-voice-channel-last-known-participants-a-reconnect-to-refresh",
					))
					.small()
					.color(STAGE_MUTED),
				);
			}
			self.voice_chrome_hidden = 1.0 - reveal;
			self.participant_tiles(&mut body_ui, state, channel, &entries, false);
			self.voice_chrome_hidden = 0.0;
		}

		self.apply_watch_request(state);
		self.apply_tile_profile_request(ui.ctx(), state, commands);
		let bar = egui::Rect::from_min_max(
			egui::pos2(rect.left(), rect.bottom() - bottom),
			rect.right_bottom(),
		);
		if full {
			chrome_shade(ui, rect, 96.0, false, reveal);
		}
		let mut bar_ui = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(
			egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
		));
		if connected {
			bar_ui.set_opacity(reveal);
			if is_stage && audience {
				self.stage_audience_controls(&mut bar_ui, state, channel, commands);
			} else {
				self.call_controls(&mut bar_ui, state, channel, commands);
			}
		} else {
			bar_ui.horizontal_centered(|ui| {
				ui.add_space((ui.available_width() - 160.0).max(0.0) * 0.5);
				self.call_button(ui, state, channel, commands);
			});
		}
	}

	fn stage_channel(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		channel: Id,
		commands: &mut Vec<Command>,
	) {
		if self.stage_ui.channel != Some(channel) {
			self.stage_ui = StageUiState {
				channel: Some(channel),
				..Default::default()
			};
		}
		let active = state
			.voice
			.active
			.as_ref()
			.filter(|call| call.channel == channel)
			.map(|call| (call.phase, call.stage_listen_only(), call.error));
		let has_call = active.is_some();
		let live_call = active.is_some_and(|(phase, _, _)| phase != Phase::Failed);
		let listen_only =
			active.is_none_or(|(phase, listen_only, _)| phase == Phase::Failed || listen_only);
		let call_error = active.and_then(|(_, _, error)| error);
		if !state.can_view(channel) {
			self.stage_ui.confirm_end = None;
			self.stage_ui.editing_topic = None;
			let stage = ui.available_rect_before_wrap();
			ui.painter()
				.rect_filled(stage, 0, design::stage_fill_color(ui));
			let (rect, _) = ui.allocate_exact_size(stage.size(), egui::Sense::hover());
			let bottom = CONTROL_HEIGHT + 2.0 * STAGE_MARGIN;
			let body = egui::Rect::from_min_max(
				rect.left_top() + egui::vec2(STAGE_MARGIN, STAGE_MARGIN),
				egui::pos2(rect.right() - STAGE_MARGIN, rect.bottom() - bottom),
			);
			let mut body_ui = ui.new_child(
				egui::UiBuilder::new()
					.max_rect(body)
					.layout(egui::Layout::top_down(egui::Align::Min)),
			);
			body_ui.set_clip_rect(body.intersect(ui.clip_rect()));
			call_failure(&mut body_ui, call_error, STAGE_TEXT);
			body_ui.centered_and_justified(|ui| {
				ui.label(
					RichText::new(crate::i18n::translate("profiles-in-voice-unavailable"))
						.color(STAGE_MUTED)
						.size(14.0),
				);
			});
			if has_call {
				let bar = egui::Rect::from_min_max(
					egui::pos2(rect.left(), rect.bottom() - bottom),
					rect.right_bottom(),
				);
				let mut bar_ui = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(
					egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
				));
				if listen_only {
					self.stage_audience_controls(&mut bar_ui, state, channel, commands);
				} else {
					self.call_controls(&mut bar_ui, state, channel, commands);
				}
			}
			return;
		}
		let guild = state.channel(channel).and_then(|c| c.guild);
		let instance = state.voice.stage_instance(channel).cloned();
		let current_instance_id = instance.as_ref().map(|inst| inst.id);
		if self.stage_ui.confirm_end != current_instance_id {
			self.stage_ui.confirm_end = None;
		}
		let editor_stale = match self.stage_ui.editing_topic {
			Some(StageTopicEdit::Start) => current_instance_id.is_some(),
			Some(StageTopicEdit::Edit(id)) => current_instance_id != Some(id),
			None => false,
		};
		if editor_stale {
			self.stage_ui.editing_topic = None;
		}
		let can_manage_speakers = state.can_manage_stage_speakers(channel);
		let stage_actions_enabled = !state.voice.stage_pending
			&& (state.demo || (state.gateway_connected && state.auth == AuthState::Authenticated));

		let stage = ui.available_rect_before_wrap();
		ui.painter()
			.rect_filled(stage, 0, design::stage_fill_color(ui));
		let (rect, _) = ui.allocate_exact_size(stage.size(), egui::Sense::hover());
		let notices = self.stage_notices(state, channel, has_call);
		let bottom = CONTROL_HEIGHT + 2.0 * STAGE_MARGIN;
		let body = egui::Rect::from_min_max(
			rect.left_top() + egui::vec2(STAGE_MARGIN, STAGE_MARGIN),
			egui::pos2(rect.right() - STAGE_MARGIN, rect.bottom() - bottom),
		);
		let mut body_ui = ui.new_child(
			egui::UiBuilder::new()
				.max_rect(body)
				.layout(egui::Layout::top_down(egui::Align::Min)),
		);
		body_ui.set_clip_rect(body.intersect(ui.clip_rect()));
		stage_notices(&mut body_ui, &notices);
		call_failure(&mut body_ui, call_error, STAGE_TEXT);
		stage_failure(&mut body_ui, state);

		self.stage_header(
			&mut body_ui,
			state,
			channel,
			instance.as_ref(),
			live_call && !listen_only,
			stage_actions_enabled,
			commands,
		);

		body_ui.add_space(12.0);
		let own_id = state.user.as_ref().map(|user| user.id);
		let mut speakers = Vec::new();
		let mut requests = Vec::new();
		let mut audience = Vec::with_capacity(MAX_STAGE_AUDIENCE_RENDERED);
		let mut audience_total = 0usize;
		let mut seen_own = false;
		for entry in state
			.voice
			.roster
			.iter()
			.filter(|entry| entry.channel == channel)
		{
			let is_own = own_id == Some(entry.participant.user);
			if is_own {
				seen_own = true;
			}
			let shown = shown_participant(state, entry);
			if shown.stage_speaker() {
				if is_own {
					speakers.insert(0, entry.clone());
				} else {
					speakers.push(entry.clone());
				}
			} else if shown.request_to_speak && can_manage_speakers {
				if is_own {
					requests.insert(0, entry.clone());
				} else {
					requests.push(entry.clone());
				}
			} else {
				audience_total += 1;
				if is_own {
					if audience.len() >= MAX_STAGE_AUDIENCE_RENDERED {
						audience.pop();
					}
					audience.insert(0, entry.clone());
				} else if audience.len() < MAX_STAGE_AUDIENCE_RENDERED {
					audience.push(entry.clone());
				}
			}
		}
		if !seen_own
			&& let Some(call) = state
				.voice
				.active
				.as_ref()
				.filter(|call| call.channel == channel && call.phase != Phase::Failed)
			&& let Some(user) = &state.user
		{
			let entry = RosterEntry {
				guild: call.guild.unwrap_or(Id(0)),
				channel,
				participant: Participant {
					user: user.id,
					muted: call.muted,
					deafened: call.deafened,
					server_muted: call.server_muted,
					server_deafened: call.server_deafened,
					video: call.camera,
					streaming: false,
					suppressed: call.suppressed,
					request_to_speak: call.request_to_speak,
				},
				member: None,
			};
			let shown = shown_participant(state, &entry);
			if shown.stage_speaker() {
				speakers.insert(0, entry);
			} else if shown.request_to_speak && can_manage_speakers {
				requests.insert(0, entry);
			} else {
				audience_total += 1;
				if audience.len() >= MAX_STAGE_AUDIENCE_RENDERED {
					audience.pop();
				}
				audience.insert(0, entry);
			}
		}

		let speakers_heading =
			crate::i18n::translate_count("stage-speakers-count", speakers.len(), &[]);
		let requests_heading =
			crate::i18n::translate_count("stage-requests-count", requests.len(), &[]);
		let audience_heading =
			crate::i18n::translate_count("stage-audience-count", audience_total, &[]);
		let mut moderate_action: Option<(Id, Id, bool)> = None;

		egui::ScrollArea::vertical()
			.id_salt(("stage-body-scroll", channel))
			.auto_shrink([false, false])
			.show(&mut body_ui, |ui| {
				let mut member_index = None;
				// The scroll bar gets its own strip beside the tiles.
				ui.set_max_width(ui.available_width() - 12.0);
				ui.spacing_mut().item_spacing.y = TILE_GAP;
				if stage_section(
					ui,
					("speakers", channel),
					crate::icons::Icon::Microphone,
					&speakers_heading,
				) {
					if speakers.is_empty() {
						let (rect, _) = ui.allocate_exact_size(
							egui::vec2(ui.available_width(), 120.0),
							egui::Sense::hover(),
						);
						ui.painter().rect_filled(rect, 8, PILL_FILL);
						crate::icons::paint(
							ui.painter(),
							crate::icons::Icon::Stage,
							egui::Rect::from_center_size(
								rect.center() - egui::vec2(0.0, 14.0),
								egui::Vec2::splat(28.0),
							),
							STAGE_MUTED,
						);
						ui.painter().text(
							rect.center() + egui::vec2(0.0, 18.0),
							egui::Align2::CENTER_CENTER,
							crate::i18n::translate("stage-no-speakers"),
							egui::FontId::proportional(13.0),
							STAGE_MUTED,
						);
					} else {
						self.stage_speakers(ui, state, channel, &speakers, &mut member_index);
					}
				}

				if !requests.is_empty() {
					ui.add_space(8.0);
					if stage_section(
						ui,
						("requests", channel),
						crate::icons::Icon::Hand,
						&requests_heading,
					) {
						for entry in &requests {
							if let Some(suppress) = self.stage_request(
								ui,
								state,
								entry,
								stage_actions_enabled,
								&mut member_index,
							) && let Some(guild) = guild
							{
								moderate_action = Some((guild, entry.participant.user, suppress));
							}
						}
					}
				}

				ui.add_space(8.0);
				if !stage_section(
					ui,
					("audience", channel),
					crate::icons::Icon::People,
					&audience_heading,
				) {
					return;
				}
				if audience_total == 0 {
					ui.label(
						RichText::new(crate::i18n::translate("stage-no-audience"))
							.color(STAGE_MUTED)
							.size(13.0),
					);
					return;
				}
				let width = ui.available_width();
				let columns = ((width / AUDIENCE_CELL.x).floor() as usize).max(1);
				let cell = egui::vec2(width / columns as f32, AUDIENCE_CELL.y);
				ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
				for row in audience.chunks(columns) {
					ui.horizontal(|ui| {
						for entry in row {
							self.stage_listener(ui, state, entry, cell, &mut member_index);
						}
					});
				}
				let audience_overflow = audience_total.saturating_sub(audience.len());
				if audience_overflow > 0 {
					ui.add_space(8.0);
					ui.vertical_centered(|ui| {
						ui.label(
							RichText::new(crate::i18n::translate_count(
								"stage-audience-more",
								audience_overflow,
								&[],
							))
							.size(13.0)
							.color(STAGE_MUTED),
						);
					});
				}
			});
		if let Some((guild, user, suppress)) = moderate_action
			&& let Some(command) = state.moderate_stage_speaker(guild, channel, user, suppress)
		{
			commands.push(command);
		}

		self.apply_watch_request(state);
		self.apply_tile_profile_request(ui.ctx(), state, commands);
		let bar = egui::Rect::from_min_max(
			egui::pos2(rect.left(), rect.bottom() - bottom),
			rect.right_bottom(),
		);
		let mut bar_ui = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(
			egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
		));
		if has_call {
			if listen_only {
				self.stage_audience_controls(&mut bar_ui, state, channel, commands);
			} else {
				self.call_controls(&mut bar_ui, state, channel, commands);
			}
		} else {
			bar_ui.horizontal_centered(|ui| {
				ui.add_space((ui.available_width() - 160.0).max(0.0) * 0.5);
				self.call_button(ui, state, channel, commands);
			});
		}
	}

	/// What the stage is about, whether it is live, and the moderator's actions.
	#[allow(clippy::too_many_arguments)] // The stage's shared state.
	fn stage_header(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		channel: Id,
		instance: Option<&model::StageInstance>,
		on_stage: bool,
		enabled: bool,
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		let is_moderator = state.is_stage_moderator(channel);
		let channel_name = state
			.channel(channel)
			.map_or_else(String::new, |c| c.name.clone());
		ui.horizontal(|ui| {
			ui.set_min_height(44.0);
			ui.spacing_mut().item_spacing.x = 8.0;
			let (mark, _) = ui.allocate_exact_size(egui::Vec2::splat(44.0), egui::Sense::hover());
			ui.painter().rect_filled(mark, 12, PILL_FILL);
			crate::icons::paint(
				ui.painter(),
				crate::icons::Icon::Stage,
				egui::Rect::from_center_size(mark.center(), egui::Vec2::splat(24.0)),
				if instance.is_some() {
					colors.positive
				} else {
					STAGE_MUTED
				},
			);
			ui.add_space(4.0);
			// The actions claim their width first, so a long topic wraps beside them.
			ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
				if is_moderator && self.stage_ui.editing_topic.is_none() {
					match instance {
						Some(inst) if self.stage_ui.confirm_end == Some(inst.id) => {
							if stage_button(ui, "stage-confirm-end", Some(colors.danger), enabled) {
								let confirmed_id = self.stage_ui.confirm_end.take();
								if state
									.voice
									.stage_instance(channel)
									.is_some_and(|cur| Some(cur.id) == confirmed_id)
									&& let Some(command) = state.end_stage(channel)
								{
									commands.push(command);
								}
							}
							if stage_button(ui, "stage-cancel", None, true) {
								self.stage_ui.confirm_end = None;
							}
						}
						Some(inst) => {
							if stage_button(ui, "stage-end", None, enabled) {
								self.stage_ui.confirm_end = Some(inst.id);
							}
							if stage_button(ui, "stage-edit-topic", None, enabled) {
								self.stage_ui.editing_topic = Some(StageTopicEdit::Edit(inst.id));
								self.stage_ui.topic_draft = inst.topic.clone();
							}
						}
						None => {
							if stage_button(ui, "stage-start", Some(colors.positive), enabled) {
								self.stage_ui.editing_topic = Some(StageTopicEdit::Start);
								self.stage_ui.topic_draft.clear();
							}
						}
					}
				}
				if on_stage
					&& stage_button(ui, "stage-move-to-audience", None, enabled)
					&& let Some(command) = state.set_self_stage_suppressed(channel, true)
				{
					commands.push(command);
				}
				ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
					ui.spacing_mut().item_spacing.y = 3.0;
					ui.add(
						egui::Label::new(
							design::semibold(
								ui,
								instance.map_or(channel_name.as_str(), |inst| inst.topic.as_str()),
								17.0,
							)
							.color(STAGE_TEXT),
						)
						.wrap(),
					);
					ui.horizontal(|ui| {
						ui.spacing_mut().item_spacing.x = 6.0;
						let detail = if instance.is_some() {
							let (dot, _) = ui
								.allocate_exact_size(egui::Vec2::splat(8.0), egui::Sense::hover());
							ui.painter()
								.circle_filled(dot.center(), 4.0, colors.positive);
							ui.label(
								design::semibold(
									ui,
									crate::i18n::translate("stage-live-badge"),
									12.0,
								)
								.color(colors.positive),
							);
							channel_name.clone()
						} else {
							crate::i18n::translate("stage-no-active-instance")
						};
						ui.add(
							egui::Label::new(RichText::new(detail).size(13.0).color(STAGE_MUTED))
								.truncate(),
						);
					});
				});
			});
		});
		if is_moderator && let Some(edit_mode) = self.stage_ui.editing_topic {
			ui.add_space(8.0);
			ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
				ui.set_max_height(36.0);
				ui.spacing_mut().item_spacing.x = 8.0;
				if stage_button(ui, "stage-cancel", None, true) {
					self.stage_ui.editing_topic = None;
				}
				let topic_valid = model::valid_stage_topic(self.stage_ui.topic_draft.trim());
				let submit_key = match edit_mode {
					StageTopicEdit::Edit(_) => "stage-save-topic",
					StageTopicEdit::Start => "stage-start",
				};
				if stage_button(
					ui,
					submit_key,
					Some(colors.positive),
					enabled && topic_valid,
				) {
					let draft = self.stage_ui.topic_draft.clone();
					self.stage_ui.editing_topic = None;
					let command = match edit_mode {
						StageTopicEdit::Edit(id)
							if state
								.voice
								.stage_instance(channel)
								.is_some_and(|cur| cur.id == id) =>
						{
							state.update_stage_topic(channel, draft)
						}
						StageTopicEdit::Start if state.voice.stage_instance(channel).is_none() => {
							state.start_stage(channel, draft)
						}
						_ => None,
					};
					if let Some(command) = command {
						commands.push(command);
					}
				}
				design::input(
					ui,
					egui::TextEdit::singleline(&mut self.stage_ui.topic_draft)
						.char_limit(model::MAX_STAGE_TOPIC_CHARS)
						.hint_text(crate::i18n::translate("stage-topic-placeholder")),
				);
			});
		}
	}

	/// The speakers in the same tiles as a voice channel, up to four across.
	fn stage_speakers<'a>(
		&mut self,
		ui: &mut egui::Ui,
		state: &'a State,
		channel: Id,
		speakers: &'a [RosterEntry],
		member_index: &mut Option<MemberIndex<'a>>,
	) {
		let width = ui.available_width().max(1.0);
		let (count, has_media) = {
			let tiles = self.stage_tiles(state, channel, speakers);
			let has_media = tiles.iter().any(|tile| {
				matches!(tile, Tile::Stream(_) | Tile::LocalScreen)
					|| self.tile_has_video(state, channel, tile)
			});
			(tiles.len().max(1), has_media)
		};
		let columns = (((width + TILE_GAP) / (SPEAKER_TILE + TILE_GAP)).floor() as usize)
			.clamp(1, 4)
			.min(count);
		// A lone speaker or two stay close to the size they have in a full row.
		let tile = ((width - TILE_GAP * (columns - 1) as f32) / columns as f32)
			.clamp(24.0, SPEAKER_TILE * 1.45);
		let height = tile * 9.0 / 16.0;
		let rows = count.div_ceil(columns) as f32;
		let height = rows * height + TILE_GAP * (rows - 1.0);
		// Tiles shorter than 132 points omit name badges.
		let compact = tile * 9.0 / 16.0 < 132.0;
		if width >= 40.0 && (!compact || has_media) {
			let (grid, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
			let mut tiles = ui.new_child(
				egui::UiBuilder::new()
					.max_rect(grid)
					.layout(egui::Layout::top_down(egui::Align::Min)),
			);
			self.participant_tiles(&mut tiles, state, channel, speakers, false);
		}
		if width < 40.0 || compact {
			// Named rows keep every speaker identifiable in a narrow column.
			for entry in speakers {
				let (rect, response) =
					ui.allocate_exact_size(egui::vec2(width, 40.0), egui::Sense::click());
				self.stage_person_row(ui, state, entry, rect, &response, member_index);
			}
		}
	}

	/// Avatar and name on a plate; returns where the name ends.
	fn stage_person_row<'a>(
		&mut self,
		ui: &mut egui::Ui,
		state: &'a State,
		entry: &'a RosterEntry,
		rect: egui::Rect,
		response: &egui::Response,
		member_index: &mut Option<MemberIndex<'a>>,
	) -> f32 {
		let (user, name) = resolve_stage_member(state, member_index, entry);
		let name = &*participant_name(name);
		ui.painter().rect_filled(rect, 8, PILL_FILL);
		if response.hovered() || response.has_focus() {
			ui.painter()
				.rect_filled(rect, 8, egui::Color32::from_white_alpha(12));
		}
		let avatar = egui::Rect::from_center_size(
			egui::pos2(rect.left() + 24.0, rect.center().y),
			egui::Vec2::splat(28.0),
		);
		self.stage_avatar(ui, state, user, name, avatar);
		let mut job = egui::text::LayoutJob::simple_singleline(
			name.to_owned(),
			egui::FontId::new(14.0, design::medium_family(ui.ctx())),
			STAGE_TEXT,
		);
		job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() * 0.45).max(24.0));
		let galley = ui.painter().layout_job(job);
		let left = avatar.right() + 10.0;
		let end = left + galley.size().x;
		ui.painter().galley(
			egui::pos2(left, rect.center().y - galley.size().y * 0.5),
			galley,
			STAGE_TEXT,
		);
		response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
		self.voice_participant_menu(response, state, entry);
		if let Some(user) = user {
			self.profile.person_click(ui, response, None, user);
		}
		end
	}

	fn stage_avatar(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		user: Option<&model::User>,
		name: &str,
		rect: egui::Rect,
	) {
		match user {
			Some(user) => {
				// A detached child: the caller laid out the whole row or cell already.
				let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect));
				self.avatars
					.show_quiet(&mut inner, user, rect.width(), state.demo);
			}
			None => design::paint_avatar(ui, name, rect.width(), rect),
		}
	}

	/// A raised hand with the moderator's answer: `Some(false)` invites, `Some(true)` dismisses.
	fn stage_request<'a>(
		&mut self,
		ui: &mut egui::Ui,
		state: &'a State,
		entry: &'a RosterEntry,
		enabled: bool,
		member_index: &mut Option<MemberIndex<'a>>,
	) -> Option<bool> {
		let colors = design::palette(ui);
		let invited = shown_participant(state, entry).stage_invited();
		let own = state
			.user
			.as_ref()
			.is_some_and(|own| own.id == entry.participant.user);
		let (rect, response) =
			ui.allocate_exact_size(egui::vec2(ui.available_width(), 48.0), egui::Sense::click());
		let end = self.stage_person_row(ui, state, entry, rect, &response, member_index);
		let mut answer = None;
		let mut actions = ui.new_child(
			egui::UiBuilder::new()
				.id_salt(("stage-request", entry.participant.user))
				.max_rect(egui::Rect::from_min_max(
					egui::pos2(end + 12.0, rect.top()),
					rect.right_bottom() - egui::vec2(8.0, 0.0),
				))
				.layout(egui::Layout::right_to_left(egui::Align::Center)),
		);
		actions.spacing_mut().item_spacing.x = 8.0;
		if !own {
			if stage_button(&mut actions, "stage-dismiss-request", None, enabled) {
				answer = Some(true);
			}
			if !invited
				&& stage_button(
					&mut actions,
					"stage-invite-to-speak",
					Some(colors.positive),
					enabled,
				) {
				answer = Some(false);
			}
		}
		let (color, key) = if invited {
			(colors.positive, "stage-invited-badge")
		} else {
			(colors.accent, "stage-requested-badge")
		};
		actions.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
			ui.spacing_mut().item_spacing.x = 5.0;
			crate::icons::inline(ui, crate::icons::Icon::Hand, 15.0, color);
			ui.add(
				egui::Label::new(
					RichText::new(crate::i18n::translate(key))
						.color(STAGE_MUTED)
						.size(12.0),
				)
				.truncate(),
			);
		});
		answer
	}

	/// One listener: a round avatar over the name, with a raised hand on its corner.
	fn stage_listener<'a>(
		&mut self,
		ui: &mut egui::Ui,
		state: &'a State,
		entry: &'a RosterEntry,
		size: egui::Vec2,
		member_index: &mut Option<MemberIndex<'a>>,
	) {
		let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
		if !ui.is_rect_visible(rect) {
			return;
		}
		let (user, name) = resolve_stage_member(state, member_index, entry);
		let name = &*participant_name(name);
		if response.hovered() || response.has_focus() {
			ui.painter()
				.rect_filled(rect.shrink(2.0), 8, egui::Color32::from_white_alpha(14));
		}
		let avatar = egui::Rect::from_center_size(
			egui::pos2(rect.center().x, rect.top() + 34.0),
			egui::Vec2::splat(48.0),
		);
		self.stage_avatar(ui, state, user, name, avatar);
		let mut job = egui::text::LayoutJob::simple_singleline(
			name.to_owned(),
			egui::FontId::new(12.0, design::medium_family(ui.ctx())),
			STAGE_TEXT,
		);
		job.wrap = egui::text::TextWrapping::truncate_at_width((size.x - 12.0).max(24.0));
		let galley = ui.painter().layout_job(job);
		ui.painter().galley(
			egui::pos2(
				rect.center().x - galley.size().x * 0.5,
				avatar.bottom() + 6.0,
			),
			galley,
			STAGE_TEXT,
		);
		let shown = shown_participant(state, entry);
		if shown.request_to_speak {
			let colors = design::palette(ui);
			let badge = avatar.right_top() + egui::vec2(-5.0, 6.0);
			ui.painter()
				.circle_filled(badge, 12.0, design::stage_fill_color(ui));
			ui.painter().circle_filled(
				badge,
				10.0,
				if shown.stage_invited() {
					colors.positive
				} else {
					colors.accent
				},
			);
			crate::icons::paint(
				ui.painter(),
				crate::icons::Icon::Hand,
				egui::Rect::from_center_size(badge, egui::Vec2::splat(13.0)),
				egui::Color32::WHITE,
			);
		}
		response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
		self.voice_participant_menu(&response, state, entry);
		if let Some(user) = user {
			self.profile.person_click(ui, &response, None, user);
		}
	}

	fn stage_audience_controls(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		channel: Id,
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		let Some(call) = state.voice.active.as_ref() else {
			return;
		};
		let phase = call.phase;
		let invited = phase != Phase::Failed && call.stage_invited();
		let invite_gen = state.voice.stage_invite_generation;
		let raised = call.suppressed && call.request_to_speak;
		let deafened = self.voice_deafened;
		let controls = self.controls_enabled(state);
		let voice_toggles = controls || state.demo;
		let connected = matches!(phase, Phase::Connected | Phase::Waiting);
		let stage_actions_enabled = connected
			&& voice_toggles
			&& state.can_view(channel)
			&& !state.voice.stage_pending
			&& (state.demo || (state.gateway_connected && state.auth == AuthState::Authenticated));
		let can_raise = stage_actions_enabled && (raised || state.can_request_to_speak(channel));
		let can_speak_self = stage_actions_enabled && state.can_manage_stage_speakers(channel);
		let bar = ui.max_rect();
		let watched = self.enlarged_stream(state);
		// As in a voice call, the red action stops watching while a share is enlarged.
		let leave_label = crate::i18n::translate(if watched.is_some() {
			"voice-stop-watching"
		} else if phase == Phase::Failed {
			"voice-call-controls-dismiss-call"
		} else {
			"stage-leave-quietly"
		});
		let accept_label = crate::i18n::translate("stage-accept-invite");
		let decline_label = crate::i18n::translate("stage-decline-invite");
		let hand_label = crate::i18n::translate(if raised {
			"stage-lower-hand"
		} else {
			"stage-raise-hand"
		});
		let speak_label = crate::i18n::translate("stage-speak-on-stage");
		let mut accept_invite = false;
		let mut decline_invite = false;
		let mut toggle_hand = false;
		let mut speak_self = false;
		let mut deafen_clicked = false;
		let mut leave = false;

		let font = egui::FontId::new(13.0, design::medium_family(ui.ctx()));
		let full_pill_w = if invited {
			let accept_w = ui
				.painter()
				.layout_no_wrap(accept_label.clone(), font.clone(), STAGE_TEXT)
				.size()
				.x
				+ 28.0;
			let decline_w = ui
				.painter()
				.layout_no_wrap(decline_label.clone(), font.clone(), STAGE_TEXT)
				.size()
				.x
				+ 28.0;
			18.0 + 40.0 + 6.0 + accept_w + 6.0 + decline_w
		} else {
			let hand_w = ui
				.painter()
				.layout_no_wrap(hand_label.clone(), font.clone(), STAGE_TEXT)
				.size()
				.x
				+ 28.0;
			let speak_w = if can_speak_self {
				ui.painter()
					.layout_no_wrap(speak_label.clone(), font.clone(), STAGE_TEXT)
					.size()
					.x
					+ 28.0
			} else {
				0.0
			};
			18.0 + 40.0 + 6.0 + hand_w + if can_speak_self { 6.0 + speak_w } else { 0.0 }
		};
		let leave_w = ui
			.painter()
			.layout_no_wrap(leave_label.clone(), font, STAGE_TEXT)
			.size()
			.x
			+ 32.0;
		const COMPACT_BTN_W: f32 = 32.0;
		const COMPACT_INNER_GAP: f32 = 2.0;
		const COMPACT_PILL_PAD: f32 = 10.0;
		const COMPACT_BAR_GAP: f32 = 6.0;
		const COMPACT_LEAVE_W: f32 = 40.0;
		const OVERFLOW_BTN_W: f32 = 40.0;

		#[derive(Clone, Copy, PartialEq, Eq)]
		enum AudienceBarMode {
			Full,
			CompactIcons,
			OverflowMenu,
			LeaveOnly,
		}

		let bar_w = (bar.width() - 2.0 * STAGE_MARGIN).max(0.0);
		let full_total_w = full_pill_w + BAR_GAP + leave_w;
		let compact_count = if invited || can_speak_self { 3 } else { 2 };
		let compact_pill_w = COMPACT_PILL_PAD
			+ compact_count as f32 * COMPACT_BTN_W
			+ (compact_count - 1) as f32 * COMPACT_INNER_GAP;
		let compact_total_w = compact_pill_w + COMPACT_BAR_GAP + COMPACT_LEAVE_W;
		let overflow_total_w =
			COMPACT_PILL_PAD + OVERFLOW_BTN_W + COMPACT_BAR_GAP + COMPACT_LEAVE_W;
		let focused = self.voice_focus.is_some();
		let video_focused = match self.voice_focus {
			Some(StageFocus::LocalScreen | StageFocus::Stream(_)) => true,
			Some(StageFocus::Participant(user)) => {
				self.focused_camera(state, channel, user).is_some()
			}
			None => false,
		};
		let side = self.view_controls_width(watched, focused, video_focused);
		let side = if compact_total_w + BAR_GAP + side <= bar_w {
			side
		} else {
			0.0
		};
		let avail_w = bar_w - if side > 0.0 { side + BAR_GAP } else { 0.0 };
		// Reserve space for Leave before placing secondary controls; fall back from full text to
		// compact icons, an overflow menu, or Leave alone so narrow panes never clip actions.
		let (mode, total_w, bar_gap) = if full_total_w <= avail_w {
			(AudienceBarMode::Full, full_total_w, BAR_GAP)
		} else if compact_total_w <= avail_w {
			(
				AudienceBarMode::CompactIcons,
				compact_total_w,
				COMPACT_BAR_GAP,
			)
		} else if overflow_total_w <= avail_w {
			(
				AudienceBarMode::OverflowMenu,
				overflow_total_w,
				COMPACT_BAR_GAP,
			)
		} else {
			(
				AudienceBarMode::LeaveOnly,
				COMPACT_LEAVE_W.min(bar.width().max(24.0)),
				0.0,
			)
		};
		let left = if mode == AudienceBarMode::LeaveOnly {
			(bar.center().x - total_w * 0.5).max(bar.left())
		} else {
			(bar.center().x - total_w * 0.5)
				.min(bar.left() + STAGE_MARGIN + avail_w - total_w)
				.max(bar.left() + STAGE_MARGIN)
		};
		let mut row = ui.new_child(
			egui::UiBuilder::new()
				.max_rect(egui::Rect::from_min_size(
					egui::pos2(left, bar.center().y - CONTROL_HEIGHT * 0.5),
					egui::vec2(total_w, CONTROL_HEIGHT),
				))
				.layout(egui::Layout::left_to_right(egui::Align::Center)),
		);
		let deaf_icon = if deafened {
			crate::icons::Icon::HeadphonesSlash
		} else {
			crate::icons::Icon::Headphones
		};
		let deaf_key = if deafened {
			"voice-mute-toggle-undeafen"
		} else {
			"voice-mute-toggle-deafen"
		};
		let hand_key = if raised {
			"stage-lower-hand"
		} else {
			"stage-raise-hand"
		};
		row.horizontal_centered(|ui| {
			ui.spacing_mut().item_spacing.x = bar_gap;
			if mode != AudienceBarMode::LeaveOnly {
				let pill_margin = if mode == AudienceBarMode::Full { 8 } else { 4 };
				egui::Frame::new()
					.fill(PILL_FILL)
					.stroke(egui::Stroke::new(
						1.0,
						PILL_FILL.blend(egui::Color32::from_white_alpha(18)),
					))
					.corner_radius(12)
					.inner_margin(egui::Margin::symmetric(pill_margin, 0))
					.show(ui, |ui| {
						ui.set_height(CONTROL_HEIGHT);
						ui.horizontal_centered(|ui| match mode {
							AudienceBarMode::Full => {
								ui.spacing_mut().item_spacing.x = 6.0;
								deafen_clicked = stage_control(
									ui,
									"deafen",
									deaf_icon,
									40.0,
									voice_toggles,
									if deafened { colors.danger } else { STAGE_TEXT },
									deaf_key,
								)
								.clicked();
								if invited {
									accept_invite = ui
										.push_id(("stage-accept", channel, invite_gen), |ui| {
											ui.add_enabled(
												stage_actions_enabled,
												egui::Button::new(
													RichText::new(&accept_label)
														.color(egui::Color32::WHITE)
														.size(13.0),
												)
												.fill(colors.positive)
												.corner_radius(8)
												.min_size(egui::vec2(0.0, 34.0)),
											)
											.clicked()
										})
										.inner;
									decline_invite = ui
										.push_id(("stage-decline", channel, invite_gen), |ui| {
											ui.add_enabled(
												stage_actions_enabled,
												egui::Button::new(
													RichText::new(&decline_label)
														.color(STAGE_TEXT)
														.size(13.0),
												)
												.fill(TILE_FILL)
												.corner_radius(8)
												.min_size(egui::vec2(0.0, 34.0)),
											)
											.clicked()
										})
										.inner;
								} else {
									toggle_hand = ui
										.push_id(hand_key, |ui| {
											ui.add_enabled(
												can_raise,
												egui::Button::new(
													RichText::new(&hand_label)
														.color(if raised {
															egui::Color32::WHITE
														} else {
															STAGE_TEXT
														})
														.size(13.0),
												)
												.fill(if raised {
													colors.accent
												} else {
													TILE_FILL
												})
												.corner_radius(8)
												.min_size(egui::vec2(0.0, 34.0)),
											)
											.clicked()
										})
										.inner;
									if can_speak_self {
										speak_self = ui
											.push_id("stage-speak", |ui| {
												ui.add_enabled(
													can_speak_self,
													egui::Button::new(
														RichText::new(&speak_label)
															.color(egui::Color32::WHITE)
															.size(13.0),
													)
													.fill(colors.positive)
													.corner_radius(8)
													.min_size(egui::vec2(0.0, 34.0)),
												)
												.clicked()
											})
											.inner;
									}
								}
							}
							AudienceBarMode::CompactIcons => {
								ui.spacing_mut().item_spacing.x = COMPACT_INNER_GAP;
								deafen_clicked = stage_control(
									ui,
									"deafen",
									deaf_icon,
									COMPACT_BTN_W,
									voice_toggles,
									if deafened { colors.danger } else { STAGE_TEXT },
									deaf_key,
								)
								.clicked();
								if invited {
									accept_invite = stage_control(
										ui,
										("accept", channel, invite_gen),
										crate::icons::Icon::Check,
										COMPACT_BTN_W,
										stage_actions_enabled,
										colors.positive,
										"stage-accept-invite",
									)
									.clicked();
									decline_invite = stage_control(
										ui,
										("decline", channel, invite_gen),
										crate::icons::Icon::Close,
										COMPACT_BTN_W,
										stage_actions_enabled,
										STAGE_TEXT,
										"stage-decline-invite",
									)
									.clicked();
								} else {
									toggle_hand = stage_control(
										ui,
										hand_key,
										crate::icons::Icon::Hand,
										COMPACT_BTN_W,
										can_raise,
										if raised { colors.accent } else { STAGE_TEXT },
										hand_key,
									)
									.clicked();
									if can_speak_self {
										speak_self = stage_control(
											ui,
											"speak",
											crate::icons::Icon::Microphone,
											COMPACT_BTN_W,
											can_speak_self,
											colors.positive,
											"stage-speak-on-stage",
										)
										.clicked();
									}
								}
							}
							AudienceBarMode::OverflowMenu => {
								let more = stage_control(
									ui,
									"more",
									crate::icons::Icon::More,
									OVERFLOW_BTN_W,
									true,
									STAGE_TEXT,
									"friends-more",
								);
								menu::dropdown_end(&more, |ui| {
									if Item::key("voice-mute-toggle-deafen")
										.checked(deafened)
										.enabled(voice_toggles)
										.pick(ui)
									{
										deafen_clicked = true;
									}
									if invited {
										if Item::new(&accept_label)
											.enabled(stage_actions_enabled)
											.pick(ui)
										{
											accept_invite = true;
										}
										if Item::new(&decline_label)
											.enabled(stage_actions_enabled)
											.pick(ui)
										{
											decline_invite = true;
										}
									}
								});
							}
							AudienceBarMode::LeaveOnly => {}
						});
					});
			}

			let can_leave = watched.is_some() || !state.demo;
			if mode == AudienceBarMode::Full {
				let hang_up = ui
					.add_enabled(
						can_leave,
						egui::Button::new(
							RichText::new(&leave_label)
								.color(egui::Color32::WHITE)
								.size(13.0),
						)
						.fill(colors.danger)
						.corner_radius(12)
						.min_size(egui::vec2(0.0, CONTROL_HEIGHT)),
					)
					.on_disabled_hover_text(crate::i18n::translate(
						"voice-call-controls-leaving-is-unavailable-in-the-offline-preview",
					));
				leave = hang_up.clicked();
			} else {
				let leave_btn_w = COMPACT_LEAVE_W.min(bar.width().max(24.0));
				let enabled = can_leave;
				let (rect, response) = ui.allocate_exact_size(
					egui::vec2(leave_btn_w, CONTROL_HEIGHT),
					if enabled {
						egui::Sense::click()
					} else {
						egui::Sense::hover()
					},
				);
				let fill = if !enabled {
					colors.danger.gamma_multiply(0.45)
				} else if response.hovered() || response.has_focus() {
					colors.danger.gamma_multiply(0.85)
				} else {
					colors.danger
				};
				ui.painter().rect_filled(rect, 12, fill);
				crate::icons::paint(
					ui.painter(),
					if watched.is_some() {
						crate::icons::Icon::Close
					} else {
						crate::icons::Icon::HangUp
					},
					egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(20.0)),
					egui::Color32::WHITE,
				);
				response.widget_info(|| {
					egui::WidgetInfo::labeled(egui::Role::Button, enabled, &leave_label)
				});
				let response = response.on_hover_text(if enabled {
					leave_label.clone()
				} else {
					crate::i18n::translate(
						"voice-call-controls-leaving-is-unavailable-in-the-offline-preview",
					)
				});
				leave = enabled && response.clicked();
			}
		});
		if deafen_clicked {
			let (muted, deafened) = self.toggle_voice(true);
			if let Some(command) = state.set_call_mute(muted, deafened) {
				commands.push(command);
			}
		}
		if accept_invite && let Some(command) = state.accept_stage_invite(channel) {
			commands.push(command);
		}
		if decline_invite && let Some(command) = state.decline_stage_invite(channel) {
			commands.push(command);
		}
		if toggle_hand && let Some(command) = state.request_to_speak(channel, !raised) {
			commands.push(command);
		}
		if speak_self && let Some(command) = state.set_self_stage_suppressed(channel, false) {
			commands.push(command);
		}
		if side > 0.0 {
			self.view_controls(ui, bar, side, watched, video_focused);
		}
		if leave {
			if let Some(streamer) = watched {
				self.watch_request = Some(WatchRequest::Stop(streamer));
			} else if let Some(command) = state.leave_call() {
				commands.push(command);
			}
		}
	}

	/// Which stage tiles a channel would show, in stage order.
	fn stage_tiles<'a>(
		&self,
		state: &State,
		channel: Id,
		entries: &'a [RosterEntry],
	) -> Vec<Tile<'a>> {
		let call = state
			.voice
			.active
			.as_ref()
			.filter(|call| call.channel == channel && call.phase != Phase::Failed);
		let mut tiles = Vec::with_capacity(entries.len() + 2);
		if call.is_some_and(|call| {
			self.screen.context == Some((state.generation, channel, call.request))
				&& self.screen.busy
				&& (self.screen.preview.is_some()
					|| self.screen.preview_paused
					|| self.screen.privacy_paused)
		}) {
			tiles.push(Tile::LocalScreen);
		}
		// Watched shares lead, followed by previews of the remaining remote streams.
		let watching = call.into_iter().flat_map(|call| call.watching).flatten();
		tiles.extend(watching.map(Tile::Stream));
		let own = state.user.as_ref().map(|user| user.id);
		tiles.extend(
			entries
				.iter()
				.filter(|entry| entry.participant.streaming)
				.map(|entry| entry.participant.user)
				.filter(|user| !call.is_some_and(|call| call.watches(*user)) && Some(*user) != own)
				.map(Tile::Stream),
		);
		tiles.extend(entries.iter().map(Tile::Participant));
		tiles
	}

	/// True once any stage tile carries video or a live share, so the direct-message stage
	/// can grow.
	pub(super) fn stage_shows_video(&self, state: &State, channel: Id) -> bool {
		let entries = stage_participants(state, channel);
		self.stage_tiles(state, channel, &entries)
			.iter()
			.any(|tile| {
				matches!(tile, Tile::Stream(_)) || self.tile_has_video(state, channel, tile)
			})
	}

	/// Stage tiles: a best-fit grid, or one enlarged video with the rest in a strip below.
	///
	/// `dm` drops the tile plates while no one shares video, matching Discord's
	/// direct-message calls where idle participants are avatars on the stage.
	fn participant_tiles(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		channel: Id,
		entries: &[RosterEntry],
		dm: bool,
	) {
		let tiles = self.stage_tiles(state, channel, entries);
		if tiles.is_empty() {
			return;
		}
		// Focus survives only while that tile still shows video; Escape restores the grid.
		let focus = self.voice_focus.filter(|focus| {
			tiles
				.iter()
				.any(|tile| tile.focus() == *focus && self.tile_has_video(state, channel, tile))
		});
		let had_focus = focus.is_some();
		let focus = focus.filter(|_| !ui.input(|input| input.key_pressed(egui::Key::Escape)));
		if had_focus && focus.is_none() {
			self.tile_focus_escape_frame = true;
		}
		self.voice_focus = focus;
		// A live share turns the avatar-only DM stage into boxed tiles, as in Discord.
		let video = tiles.iter().any(|tile| {
			matches!(tile, Tile::Stream(_) | Tile::LocalScreen)
				|| self.tile_has_video(state, channel, tile)
		});
		let frameless = dm && !video && !state.is_group_dm(channel);
		let area = ui.available_rect_before_wrap();
		if area.width() < 40.0 || area.height() < 40.0 {
			return;
		}
		let mut toggle = None;
		if let Some(focus) = focus {
			let index = tiles
				.iter()
				.position(|tile| tile.focus() == focus)
				.expect("validated focus");
			// Keep other streams reachable while a stream is enlarged. The toggle adds the
			// remaining participants to the strip.
			// A short stage drops the strip instead of squeezing the enlarged tile.
			let show_participants = self.voice_focus_participants;
			let strip_tiles = tiles
				.iter()
				.enumerate()
				.filter(|(position, tile)| {
					*position != index
						&& (show_participants
							|| (matches!(focus, StageFocus::Stream(_))
								&& matches!(tile, Tile::Stream(_))))
				})
				.map(|(_, tile)| tile);
			let strip_count = strip_tiles.clone().count();
			let strip = if strip_count > 0 && area.height() >= MIN_STRIP + TILE_GAP + MIN_FOCUS {
				(area.height() * 0.18).clamp(MIN_STRIP, 124.0)
			} else {
				0.0
			};
			let main = egui::Rect::from_min_size(
				area.min,
				egui::vec2(
					area.width(),
					area.height() - strip - if strip > 0.0 { TILE_GAP } else { 0.0 },
				),
			);
			toggle = self.tile(ui, state, channel, &tiles[index], main, false, true);
			if strip > 0.0 {
				// Narrow stages show as many square-or-wider tiles as fit, never clipped ones.
				let fits = ((area.width() + TILE_GAP) / (strip + TILE_GAP)).floor() as usize;
				let shown = strip_count.min(fits.max(1));
				let width = ((area.width() - TILE_GAP * (shown as f32 - 1.0)) / shown as f32)
					.min(strip * 16.0 / 9.0);
				let size = egui::vec2(width, strip);
				let row = size.x * shown as f32 + TILE_GAP * (shown as f32 - 1.0);
				let mut x = area.center().x - row * 0.5;
				let top = main.bottom() + TILE_GAP;
				for tile in strip_tiles.take(shown) {
					let rect = egui::Rect::from_min_size(egui::pos2(x, top), size);
					x += size.x + TILE_GAP;
					if let Some(focus) = self.tile(ui, state, channel, tile, rect, false, false) {
						toggle = Some(focus);
					}
				}
			}
		} else {
			// Pick the column count that makes the tiles largest inside the stage, so two
			// participants fill the width instead of sitting in a corner. Frameless DM avatars
			// instead keep Discord's tight spacing and shrink to fit a short panel.
			let (columns, size) = if frameless {
				frameless_fit(tiles.len(), area.size())
			} else {
				best_fit(tiles.len(), area.size(), 620.0)
			};
			if size.x < CROWD_TILE && !frameless && !state.is_stage_channel(channel) {
				if let Some(focus) = self.crowd_tiles(ui, state, channel, &tiles) {
					self.voice_focus = (self.voice_focus != Some(focus)).then_some(focus);
				}
				return;
			}
			if size.x < 24.0 || size.y < 24.0 {
				return;
			}
			let rows = tiles.len().div_ceil(columns);
			let content = size.y * rows as f32 + TILE_GAP * (rows as f32 - 1.0);
			let top = area.top() + ((area.height() - content) * 0.5).max(0.0);
			for row in 0..rows {
				let first = row * columns;
				let in_row = (tiles.len() - first).min(columns);
				let width = size.x * in_row as f32 + TILE_GAP * (in_row as f32 - 1.0);
				let mut x = area.center().x - width * 0.5;
				let y = top + (size.y + TILE_GAP) * row as f32;
				for tile in &tiles[first..first + in_row] {
					let rect = egui::Rect::from_min_size(egui::pos2(x, y), size);
					x += size.x + TILE_GAP;
					if let Some(focus) = self.tile(ui, state, channel, tile, rect, frameless, false)
					{
						toggle = Some(focus);
					}
				}
			}
		}
		if let Some(focus) = toggle {
			self.voice_focus = (self.voice_focus != Some(focus)).then_some(focus);
		}
	}

	/// Tiles of a call too large to fit the stage at a readable size: they keep that size and
	/// scroll, and only the rows in view are drawn.
	fn crowd_tiles(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		channel: Id,
		tiles: &[Tile<'_>],
	) -> Option<StageFocus> {
		let mut toggle = None;
		// The scroll bar gets its own strip beside the tiles.
		let width = ui.available_width() - 12.0;
		let columns = (((width + TILE_GAP) / (CROWD_TILE + TILE_GAP)).floor() as usize).max(1);
		let tile = (width - TILE_GAP * (columns - 1) as f32) / columns as f32;
		let size = egui::vec2(tile, tile * 9.0 / 16.0);
		ui.spacing_mut().item_spacing.y = TILE_GAP;
		egui::ScrollArea::vertical()
			.id_salt(("call-crowd", channel))
			.auto_shrink([false, false])
			.show_rows(ui, size.y, tiles.len().div_ceil(columns), |ui, rows| {
				for row in rows {
					let (line, _) =
						ui.allocate_exact_size(egui::vec2(width, size.y), egui::Sense::hover());
					let mut min = line.min;
					for tile in tiles.iter().skip(row * columns).take(columns) {
						let rect = egui::Rect::from_min_size(min, size);
						min.x += size.x + TILE_GAP;
						toggle = self
							.tile(ui, state, channel, tile, rect, false, false)
							.or(toggle);
					}
				}
			});
		toggle
	}

	fn watching(&self, state: &State, channel: Id, streamer: Id) -> bool {
		state.voice.active.as_ref().is_some_and(|call| {
			call.channel == channel && call.phase != Phase::Failed && call.watches(streamer)
		})
	}

	fn remote_texture(&self, user: Id) -> Option<&egui::load::SizedTexture> {
		self.voice_remote_video
			.iter()
			.find(|(id, _)| *id == user)
			.map(|(_, texture)| texture)
	}

	fn camera_picture(
		&self,
		state: &State,
		channel: Id,
		user: Id,
		remote_video: bool,
	) -> Option<(egui::TextureId, egui::Vec2, bool)> {
		if state.user.as_ref().is_some_and(|own| own.id == user) {
			state.voice.active.as_ref().filter(|call| {
				call.channel == channel && call.camera && call.phase != Phase::Failed
			})?;
			self.voice_camera_preview
				.as_ref()
				.map(|texture| (texture.id(), texture.resolution_vec2(), true))
		} else if remote_video {
			self.remote_texture(user)
				.map(|texture| (texture.id, texture.size, false))
		} else {
			None
		}
	}

	fn focused_camera(
		&self,
		state: &State,
		channel: Id,
		user: Id,
	) -> Option<(egui::TextureId, egui::Vec2, bool)> {
		let call = state
			.voice
			.active
			.as_ref()
			.filter(|call| call.channel == channel && call.phase != Phase::Failed)?;
		let remote_video = if call.guild.is_some() {
			state.voice.roster.iter().any(|entry| {
				entry.channel == channel
					&& entry.participant.user == user
					&& entry.participant.video
			})
		} else {
			call.participants
				.iter()
				.any(|entry| entry.user == user && entry.video)
		};
		self.camera_picture(state, channel, user, remote_video)
	}

	fn tile_has_video(&self, state: &State, channel: Id, tile: &Tile<'_>) -> bool {
		match tile {
			Tile::LocalScreen => {
				self.screen.preview.is_some()
					|| self.screen.preview_paused
					|| self.screen.privacy_paused
			}
			Tile::Stream(streamer) => self.watching(state, channel, *streamer),
			Tile::Participant(entry) => self
				.camera_picture(
					state,
					channel,
					entry.participant.user,
					entry.participant.video,
				)
				.is_some(),
		}
	}

	/// One stage tile. Returns its focus key when a video tile is clicked to enlarge or restore.
	#[allow(clippy::too_many_arguments)] // Placement and framing flags of one tile.
	fn tile(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		channel: Id,
		tile: &Tile<'_>,
		rect: egui::Rect,
		frameless: bool,
		focused: bool,
	) -> Option<StageFocus> {
		let has_video = self.tile_has_video(state, channel, tile);
		let response = ui.interact(
			rect,
			ui.scope_id().with(("voice-tile", tile.key())),
			if has_video || matches!(tile, Tile::Participant(_) | Tile::Stream(_)) {
				egui::Sense::click()
			} else {
				egui::Sense::hover()
			},
		);
		if !ui.is_rect_visible(rect) {
			return None;
		}
		// Only boxed, video-less participant tiles show (and preload) banner art.
		if !frameless
			&& !has_video
			&& let Tile::Participant(entry) = tile
		{
			let user = entry.participant.user;
			if !self.tile_profile_requests.contains(&user) {
				self.tile_profile_requests.push(user);
			}
		}
		let compact = rect.height() < 132.0;
		let hint = match tile {
			Tile::LocalScreen => {
				self.screen_tile(ui, rect, compact);
				self.screen
					.capture_status
					.unwrap_or("voice-screen-local-preview")
			}
			Tile::Stream(streamer) if has_video => {
				self.stream_tile(ui, state, rect, channel, *streamer, false);
				if !focused
					&& Self::watch_limit_reached(state, channel)
					&& rect.width() >= 56.0
					&& rect.height() >= 48.0
				{
					let close = egui::Rect::from_min_size(
						rect.right_top() + egui::vec2(-32.0, 6.0),
						egui::Vec2::splat(26.0),
					);
					let stop = ui.put(
						close,
						egui::Button::new("").fill(egui::Color32::from_black_alpha(180)),
					);
					crate::icons::paint(
						ui.painter(),
						crate::icons::Icon::Close,
						stop.rect.shrink(6.0),
						STAGE_TEXT,
					);
					stop.widget_info(|| {
						egui::WidgetInfo::labeled(
							egui::Role::Button,
							true,
							crate::i18n::translate("voice-stop-watching"),
						)
					});
					if stop
						.on_hover_text(crate::i18n::translate("voice-stop-watching-this-stream"))
						.clicked()
					{
						self.watch_request = Some(WatchRequest::Stop(*streamer));
					}
				}
				menu::show(
					egui::Popup::context_menu(&response)
						.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
					|ui| self.stream_menu(ui, *streamer),
				);
				"voice-screen-share-you-are-watching"
			}
			Tile::Stream(streamer) => {
				let watch = self.stream_invite_tile(ui, state, rect, channel, *streamer, compact);
				let can_watch = self.can_watch(state, channel, *streamer);
				response.widget_info(|| {
					egui::WidgetInfo::labeled(
						egui::Role::Button,
						can_watch,
						crate::i18n::translate("voice-watch-stream"),
					)
				});
				if can_watch && (watch || response.clicked()) {
					// In the call, watch directly (DM calls have no guild roster entry);
					// otherwise join the channel first, like the hover preview's button.
					if state
						.voice
						.active
						.as_ref()
						.is_some_and(|call| call.channel == channel)
					{
						self.watch_request = Some(WatchRequest::Start(*streamer));
					} else {
						self.stream_preview_watch = Some((channel, *streamer));
					}
				}
				if can_watch {
					response.on_hover_cursor(egui::CursorIcon::PointingHand);
					return None;
				}
				if Self::watch_limit_reached(state, channel) {
					"voice-stop-watching-before-another"
				} else {
					"voice-join-before-watching"
				}
			}
			Tile::Participant(entry) => {
				self.participant_tile(ui, state, entry, rect, frameless, compact);
				self.voice_participant_menu(&response, state, entry);
				""
			}
		};
		let hint = crate::i18n::translate_if_key(hint);
		if has_video {
			let label = crate::i18n::translate(if focused {
				"voice-click-to-return-to-grid"
			} else {
				"voice-click-to-enlarge"
			});
			response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
			let hover = if hint.is_empty() {
				label.to_owned()
			} else {
				format!("{hint} · {label}")
			};
			if response.clicked() {
				return Some(tile.focus());
			}
			response.on_hover_text(hover);
		} else if !hint.is_empty() {
			response.on_hover_text(hint);
		}
		None
	}

	fn screen_tile(&self, ui: &mut egui::Ui, rect: egui::Rect, compact: bool) {
		if self.screen.privacy_paused {
			ui.painter().rect_filled(rect, 8, egui::Color32::BLACK);
			ui.painter().with_clip_rect(rect).text(
				rect.center(),
				egui::Align2::CENTER_CENTER,
				crate::i18n::translate("screen-private-paused"),
				egui::FontId::proportional(16.0),
				STAGE_TEXT,
			);
			return;
		}
		if self.screen.preview_paused {
			Self::paint_paused_preview(ui, rect);
			return;
		}
		let content = self
			.screen
			.preview
			.as_ref()
			.map(|texture| {
				let content = fit_rect(rect, texture.resolution_vec2());
				ui.put(
					content,
					egui::Image::from_texture((texture.id(), content.size())).corner_radius(8),
				);
				content
			})
			.unwrap_or(rect);
		if !compact {
			let badge = content.intersect(ui.ctx().content_rect());
			name_badge(
				ui,
				badge,
				&crate::i18n::translate("voice-your-screen"),
				None,
				self.badge_opacity(),
			);
		}
	}

	fn paint_paused_preview(ui: &egui::Ui, rect: egui::Rect) {
		ui.painter().rect_filled(rect, 8, egui::Color32::BLACK);
		let width = (rect.width() - 48.0).max(40.0);
		let title_size = if rect.height() < 160.0 { 16.0 } else { 22.0 };
		let body_size = if rect.height() < 160.0 { 13.0 } else { 16.0 };
		let title = ui.painter().layout(
			crate::i18n::translate("screen-preview-paused-title"),
			egui::FontId::new(title_size, design::semibold_family(ui.ctx())),
			egui::Color32::WHITE,
			width,
		);
		let body = ui.painter().layout(
			crate::i18n::translate("screen-preview-paused-body"),
			egui::FontId::proportional(body_size),
			STAGE_MUTED,
			width,
		);
		let gap = 8.0;
		let top = rect.center().y - (title.size().y + gap + body.size().y) / 2.0;
		let title_height = title.size().y;
		ui.painter().galley(
			egui::pos2(rect.center().x - title.size().x / 2.0, top),
			title,
			egui::Color32::WHITE,
		);
		ui.painter().galley(
			egui::pos2(
				rect.center().x - body.size().x / 2.0,
				top + title_height + gap,
			),
			body,
			STAGE_MUTED,
		);
	}

	/// The screen share this device chose to watch: the latest decoded picture or a status.
	fn stream_tile(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		rect: egui::Rect,
		channel: Id,
		streamer: Id,
		overlay: bool,
	) {
		let name = participant_user(state, channel, streamer).map_or_else(
			|| crate::i18n::translate("voice-participant"),
			|user| user.name.clone(),
		);
		let stream = self
			.voice_streams
			.iter()
			.find(|stream| stream.streamer == Some(streamer));
		let content = match stream.and_then(|stream| stream.texture.as_ref()) {
			Some(texture) => self.stream_picture(ui, rect, streamer, *texture, overlay),
			None => {
				ui.painter().rect_filled(rect, 8, TILE_FILL);
				if rect.height() >= 132.0 {
					let status = stream
						.map(|stream| stream.status)
						.filter(|status| !status.is_empty())
						.map_or_else(
							|| crate::i18n::translate("voice-connecting-to-stream"),
							crate::i18n::translate_if_key,
						);
					let spinner = egui::Rect::from_center_size(
						rect.center() - egui::vec2(0.0, 18.0),
						egui::Vec2::splat(24.0),
					);
					ui.put(spinner, egui::Spinner::new().color(STAGE_MUTED));
					ui.painter().text(
						rect.center() + egui::vec2(0.0, 18.0),
						egui::Align2::CENTER_CENTER,
						status,
						egui::FontId::proportional(13.0),
						STAGE_MUTED,
					);
				}
				rect
			}
		};
		let content = if overlay {
			content.intersect(ui.ctx().content_rect())
		} else {
			content
		};
		// Even a small strip-sized share names whose screen it is.
		if content.height() >= 72.0 {
			name_badge(
				ui,
				content,
				&crate::i18n::translate_args("voice-user-screen", &[("name", &name)]),
				None,
				self.badge_opacity(),
			);
		}
		// Fullscreen has no call bar, so it keeps its own small audio and stop actions.
		// Keep the menu control inside the safe area while the video itself is viewport-sized.
		let menu_rect = if overlay { content } else { rect };
		self.stream_menu_button(ui, menu_rect, streamer);
		if overlay {
			self.stream_overlay_controls(ui, content, streamer);
		}
	}

	/// Bottom-right actions over a fullscreen share: stream audio and Stop watching.
	fn stream_overlay_controls(&mut self, ui: &mut egui::Ui, content: egui::Rect, streamer: Id) {
		let height = 40.0;
		let stop_label = crate::i18n::translate("voice-stop-watching");
		let font = egui::FontId::new(13.0, design::medium_family(ui.ctx()));
		let galley = ui
			.painter()
			.layout_no_wrap(stop_label.clone(), font, egui::Color32::WHITE);
		let stop = egui::Rect::from_min_size(
			content.right_bottom() - egui::vec2(16.0 + galley.size().x + 24.0, 16.0 + height),
			egui::vec2(galley.size().x + 24.0, height),
		);
		let audio = egui::Rect::from_min_size(
			stop.left_top() - egui::vec2(8.0 + height, 0.0),
			egui::Vec2::splat(height),
		);
		let danger = design::palette(ui).danger;
		let response = ui.allocate_rect(audio, egui::Sense::click());
		ui.painter().rect_filled(
			audio,
			8,
			egui::Color32::from_black_alpha(if response.hovered() { 220 } else { 170 }),
		);
		crate::icons::paint(
			ui.painter(),
			crate::icons::Icon::Speaker,
			audio.shrink(10.0),
			if self.voice_stream_volume() == 0 {
				danger
			} else {
				egui::Color32::WHITE
			},
		);
		response.widget_info(|| {
			egui::WidgetInfo::labeled(
				egui::Role::Button,
				true,
				crate::i18n::translate("voice-stream-tile-stream-audio"),
			)
		});
		menu::dropdown_keep(&response, |ui| self.stream_menu(ui, streamer));
		let response = ui.allocate_rect(stop, egui::Sense::click());
		ui.painter().rect_filled(
			stop,
			8,
			if response.hovered() {
				danger
			} else {
				egui::Color32::from_black_alpha(170)
			},
		);
		ui.painter().galley(
			stop.center() - galley.size() * 0.5,
			galley,
			egui::Color32::WHITE,
		);
		response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &stop_label));
		if response
			.on_hover_text(crate::i18n::translate("voice-stop-receiving-screen-share"))
			.clicked()
		{
			self.watch_request = Some(WatchRequest::Stop(streamer));
		}
	}

	/// Whether a click on a live share's box may start watching it (joining if needed).
	fn can_watch(&self, state: &State, channel: Id, streamer: Id) -> bool {
		let connected = state.voice.active.as_ref().is_some_and(|call| {
			call.channel == channel
				&& matches!(call.phase, Phase::Connected | Phase::Waiting)
				&& call.has_watch_slot()
		});
		(connected || (state.voice.active.is_none() && state.can_call(channel)))
			&& state.user.as_ref().is_none_or(|user| user.id != streamer)
	}

	fn watch_limit_reached(state: &State, channel: Id) -> bool {
		state
			.voice
			.active
			.as_ref()
			.is_some_and(|call| call.channel == channel && !call.has_watch_slot())
	}

	/// A live share nobody here watches yet: a dark box with a LIVE pill,
	/// the streamer's name and a Watch Stream button. Returns true when the box is clicked.
	fn stream_invite_tile(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		rect: egui::Rect,
		channel: Id,
		streamer: Id,
		compact: bool,
	) -> bool {
		ui.painter().rect_filled(rect, 8, PILL_FILL);
		let fallback = crate::i18n::translate("voice-participant");
		let name = participant_user(state, channel, streamer)
			.map_or(fallback.as_str(), |user| user.name.as_str());
		live_pill(ui, rect.left_top(), compact);
		let enabled = self.can_watch(state, channel, streamer);
		if !compact {
			self.watch_stream_button(ui, rect, name, enabled);
		}
		// One click target over the whole box, button included.
		let response = ui.interact(
			rect,
			ui.scope_id().with(("voice-watch-stream", streamer)),
			if enabled {
				egui::Sense::click()
			} else {
				egui::Sense::hover()
			},
		);
		enabled && response.clicked()
	}

	fn watch_stream_button(&self, ui: &mut egui::Ui, rect: egui::Rect, name: &str, enabled: bool) {
		let opacity = self.badge_opacity();
		name_badge(
			ui,
			rect,
			&crate::i18n::translate_args("voice-user-screen", &[("name", name)]),
			None,
			opacity,
		);
		let font = egui::FontId::new(14.0, design::medium_family(ui.ctx()));
		let label = crate::i18n::translate("voice-watch-stream");
		let galley = ui
			.painter()
			.layout_no_wrap(label.to_owned(), font, egui::Color32::WHITE);
		let icon = 18.0;
		let size = egui::vec2(galley.size().x + icon + 8.0 + 32.0, 36.0);
		let button = egui::Rect::from_center_size(rect.center(), size);
		if !rect.contains_rect(button) {
			return;
		}
		let fill = if !enabled {
			egui::Color32::from_white_alpha(24)
		} else if ui.rect_contains_pointer(button) {
			egui::Color32::from_white_alpha(56)
		} else {
			egui::Color32::from_white_alpha(36)
		};
		ui.painter().rect_filled(button, 8, fill);
		let text = if enabled {
			egui::Color32::WHITE
		} else {
			STAGE_MUTED
		};
		let left = button.center().x - (galley.size().x + icon + 8.0) * 0.5;
		crate::icons::paint(
			ui.painter(),
			crate::icons::Icon::ScreenShare,
			egui::Rect::from_min_size(
				egui::pos2(left, button.center().y - icon * 0.5),
				egui::Vec2::splat(icon),
			),
			text,
		);
		ui.painter().galley(
			egui::pos2(left + icon + 8.0, button.center().y - galley.size().y * 0.5),
			galley,
			text,
		);
	}

	fn stream_audio_controls(&mut self, ui: &mut egui::Ui) {
		ui.set_width(220.0);
		ui.checkbox(
			&mut self.voice_stream_muted,
			crate::i18n::translate("voice-stream-audio-controls-mute-stream-audio"),
		);
		gain_slider(
			ui,
			self.voice_stream_volume.get_or_insert(100),
			"voice-stream-audio-controls-stream-volume",
		);
	}

	/// Apply a tile's watch click once the stage has mutable state again.
	pub(super) fn apply_watch_request(&mut self, state: &mut State) {
		match self.watch_request.take() {
			Some(WatchRequest::Start(user)) => {
				self.start_watching(state, user);
			}
			Some(WatchRequest::Stop(user)) => {
				state.stop_watching(user);
				if self.voice_focus == Some(StageFocus::Stream(user)) {
					self.voice_focus = None;
				}
			}
			None => {}
		}
	}

	pub(super) fn start_watching(&mut self, state: &mut State, user: Id) -> bool {
		if state.watch_stream(user).is_none() {
			return false;
		}
		self.focus_watched_stream(state, user);
		true
	}

	fn focus_watched_stream(&mut self, state: &State, user: Id) {
		let only_stream = state
			.voice
			.active
			.as_ref()
			.is_some_and(|call| call.watching.iter().flatten().count() == 1);
		self.voice_focus = only_stream.then_some(StageFocus::Stream(user));
	}
	/// Sends one profile preload for the visible boxed tiles noted this frame,
	/// skipping cached targets, failures cooling down, or an in-flight request.
	/// Schedules a repaint for a cap/cooldown wait independently of hover preloading.
	pub(super) fn apply_tile_profile_request(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		let now = std::time::Instant::now();
		let mut wake = None;
		let mut sent = false;
		let mut requests = std::mem::take(&mut self.tile_profile_requests);
		if let Some(last) = self.tile_profile_last
			&& let Some(index) = requests.iter().position(|user| *user == last)
		{
			let len = requests.len();
			if len > 1 {
				requests.rotate_left((index + 1) % len);
			}
		}
		for user in requests {
			if let Some(command) = state.preload_docked_profile(user, now) {
				commands.push(command);
				self.tile_profile_last = Some(user);
				sent = true;
				break;
			}
			if let Some(wait) = state.docked_profile_wake(user, now) {
				wake = Some(wake.map_or(wait, |current: std::time::Duration| current.min(wait)));
			}
		}
		if !sent && let Some(wait) = wake {
			ctx.request_repaint_after(wait);
		}
	}

	pub(super) fn apply_ring_request(&mut self, state: &mut State, commands: &mut Vec<Command>) {
		if let Some((channel, request, recipient, stop)) = self.ring_request.take()
			&& let Some(command) = state.ring_recipient(channel, request, recipient, stop)
		{
			state.voice.ring_error = None;
			commands.push(command);
		}
	}

	fn participant_tile(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		entry: &RosterEntry,
		rect: egui::Rect,
		frameless: bool,
		compact: bool,
	) {
		let size = rect.size();
		let (user, name) = resolve_member(state, entry);
		let name = &*participant_name(name);
		let colors = design::palette(ui);
		let inactive = inactive_recipient(state, entry.channel, entry.participant.user);
		// `camera_picture` mirrors the local preview and resolves remote camera textures.
		let video = self.camera_picture(
			state,
			entry.channel,
			entry.participant.user,
			entry.participant.video,
		);
		let mut profile_art = false;
		if !frameless {
			if video.is_none() {
				// A boxed tile wears the participant's banner or accent when their profile
				// is already loaded, under a dark overlay that keeps the avatar readable;
				// without one the tile keeps its plain fill.
				let guild = (entry.guild.0 != 0).then_some(entry.guild);
				match state.tile_profile(entry.participant.user, guild) {
					Some(profile) => {
						profile_art = true;
						self.avatars.paint_banner(
							ui,
							profile,
							rect,
							egui::CornerRadius::same(8),
							state.demo,
						);
						ui.painter()
							.rect_filled(rect, 8, egui::Color32::from_black_alpha(96));
					}
					None => {
						ui.painter().rect_filled(rect, 8, TILE_FILL);
					}
				}
			} else {
				ui.painter().rect_filled(rect, 8, TILE_FILL);
			}
		}
		if let Some((id, image, mirror)) = video {
			fit_camera(ui, rect, id, image, mirror);
		}
		let speaking = self.is_speaking(state, entry.channel, &entry.participant);
		let avatar_size = tile_avatar(size, frameless);
		let ringing = inactive
			&& state
				.voice
				.ringing(entry.channel)
				.contains(&entry.participant.user);
		let offset = if compact {
			0.0
		} else if frameless {
			14.0
		} else {
			10.0
		};
		let avatar_rect = egui::Rect::from_center_size(
			rect.center() - egui::vec2(0.0, offset),
			egui::Vec2::splat(avatar_size),
		);
		let mut avatar_ui = ui.new_child(egui::UiBuilder::new().max_rect(avatar_rect));
		if video.is_some() {
			avatar_ui.set_opacity(0.0);
		} else if ringing {
			// Only a ringing recipient keeps a faded seat before joining.
			avatar_ui.set_opacity(0.45);
		}
		if ringing && video.is_none() {
			ringing_pulse(ui, avatar_rect);
		}
		let avatar = if let Some(user) = user {
			self.avatars
				.show(&mut avatar_ui, user, avatar_size, state.demo)
		} else {
			design::avatar(&mut avatar_ui, name, avatar_size)
		};
		// Mute state reads as Discord's red ring plus the matching slashed glyph.
		let shown = shown_participant(state, entry);
		let silenced = if inactive {
			None
		} else if shown.deafened || shown.server_deafened {
			Some(crate::icons::Icon::HeadphonesSlash)
		} else if shown.muted || shown.server_muted {
			Some(crate::icons::Icon::MicrophoneSlash)
		} else if self.voice_user_locally_muted(entry.participant.user) {
			// Silenced on this device only; the speaker glyph separates it from a microphone mute.
			Some(crate::icons::Icon::Speaker)
		} else {
			None
		};
		if let Some(icon) = silenced
			&& video.is_none()
		{
			ui.painter().circle_stroke(
				avatar.rect.center(),
				avatar.rect.width() * 0.5 + 2.0,
				egui::Stroke::new(2.0, colors.danger),
			);
			// The badge scales down with small avatars so it never hides the face.
			let radius = (avatar_size * 0.2).clamp(7.0, 12.0);
			let badge = avatar.rect.right_bottom() - egui::Vec2::splat(avatar_size * 0.14);
			ui.painter()
				.circle_filled(badge, radius, design::stage_fill_color(ui));
			ui.painter()
				.circle_filled(badge, radius - 2.0, colors.badge_fill());
			crate::icons::paint(
				ui.painter(),
				icon,
				egui::Rect::from_center_size(badge, egui::Vec2::splat(radius)),
				egui::Color32::WHITE,
			);
		}
		if silenced.is_none() && speaking {
			if video.is_none() && frameless {
				speaking_avatar(ui, &avatar, name);
			}
			if !frameless {
				ui.painter().rect_stroke(
					rect.shrink(1.0),
					8,
					egui::Stroke::new(2.0, colors.positive),
					egui::StrokeKind::Inside,
				);
			}
		}
		self.voice_participant_menu(&avatar, state, entry);
		if inactive {
			let label = crate::i18n::translate(if ringing {
				"voice-recipient-ringing"
			} else {
				"voice-recipient-not-in-call"
			});
			let status = format!("{name} · {label}");
			avatar.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &status));
			avatar.clone().on_hover_text(status);
			// Plates keep a small corner status; the frameless DM stage relies on the ring.
			if !frameless && !compact {
				let label_rect = egui::Rect::from_min_size(
					rect.left_top() + egui::vec2(8.0, 6.0),
					egui::vec2((size.x - 16.0).max(16.0), 18.0),
				);
				if profile_art {
					ui.painter()
						.rect_filled(label_rect, 4, egui::Color32::from_black_alpha(160));
				}
				ui.put(
					label_rect,
					egui::Label::new(RichText::new(label).size(11.0).color(STAGE_MUTED)).truncate(),
				);
			}
		}
		if let Some(user) = user {
			self.profile.person_click(ui, &avatar, None, user);
		}
		// Discord's LIVE pill marks a streamer on every tile size; strip tiles get a small one
		// so it never covers the avatar.
		if entry.participant.streaming {
			live_pill(ui, rect.left_top(), compact);
		}
		if compact {
			return;
		}
		// Name label with the mute glyph: a bottom-left badge on plates, centred under the
		// avatar once the plates are gone.
		if frameless {
			// One truncated line: tight avatar spacing must not wrap long names into the bar.
			let mut job = egui::text::LayoutJob::simple_singleline(
				name.to_owned(),
				egui::FontId::new(13.0, design::medium_family(ui.ctx())),
				STAGE_TEXT,
			);
			job.wrap = egui::text::TextWrapping::truncate_at_width((size.x - 8.0).max(20.0));
			let galley = ui.painter().layout_job(job);
			ui.painter().galley(
				egui::pos2(
					rect.center().x - galley.size().x * 0.5,
					avatar_rect.bottom() + 24.0 - galley.size().y * 0.5,
				),
				galley,
				STAGE_TEXT,
			);
		} else {
			name_badge(
				ui,
				rect,
				name,
				silenced.filter(|_| video.is_some()),
				self.badge_opacity(),
			);
		}
	}

	fn stage_notices(&self, state: &State, channel: Id, connected: bool) -> Vec<(String, bool)> {
		let mut notices = Vec::new();
		if let Some(call) = state.voice.active.as_ref().filter(|c| c.channel == channel) {
			if let Some((_, _, error)) = state
				.voice
				.ring_error
				.filter(|(id, request, _)| *id == channel && *request == call.request)
			{
				notices.push((error.into(), true));
			}
			// Screen-share and stream outcomes arrive as toasts; progress lives in the
			// tiles and control tooltips, so the stage carries no status line for them.
			if !self.voice_camera_status.is_empty() {
				notices.push((self.voice_camera_status.into(), false));
			}
			if call.server_deafened {
				notices.push((crate::i18n::translate("voice-deafened-by-server"), false));
			} else if call.server_muted {
				notices.push((crate::i18n::translate("voice-muted-by-server"), false));
			}
			if call.stage_listen_only() && self.voice_focus.is_some() {
				// The audience bar says it already; a line here would only shrink the video.
			} else if !state.demo && !state.can_speak(channel) {
				notices.push((
					crate::i18n::translate("voice-speaking-unavailable-can-listen"),
					false,
				));
			} else if !state.demo
				&& state.permission(channel, model::permissions::USE_VAD) != Some(true)
			{
				notices.push((crate::i18n::translate("voice-push-to-talk-required"), false));
			}
		} else if !connected {
			if state.demo {
				notices.push((crate::i18n::translate("voice-demo-notice"), false));
			} else if let Some(reason) = self.call_unavailable(state, channel) {
				notices.push((call_reason(reason), false));
			}
		}
		notices
	}

	pub(crate) fn call_unavailable(&self, state: &State, channel: Id) -> Option<&'static str> {
		self.calls_unavailable(state).or_else(|| {
			if state
				.voice
				.active
				.as_ref()
				.is_some_and(|call| call.channel == channel)
			{
				Some(ALREADY_HERE)
			} else if !state.can_call(channel) {
				Some(JOIN_PERMISSIONS)
			} else {
				// Refused here, before any switch leaves the current call for a full room.
				state.call_full(channel)
			}
		})
	}

	/// Why no call can start right now, whichever channel: the part of [`Self::call_unavailable`]
	/// that profile cards receive each frame, as they cannot see this view.
	pub(crate) fn calls_unavailable(&self, state: &State) -> Option<&'static str> {
		if state.demo {
			Some(PREVIEW_CALLS)
		} else if !self.voice_available {
			Some(VOICE_UNAVAILABLE)
		} else if state.auth != AuthState::Authenticated || !state.gateway_connected {
			Some(RECONNECT_FIRST)
		} else if self
			.voice_switch
			.as_ref()
			.is_some_and(|switch| switch.confirmed_at.is_some())
		{
			Some(WAIT_FOR_DISCONNECT)
		} else {
			None
		}
	}

	/// Device-free membership check with a synthetic connected DM call.
	#[cfg(all(debug_assertions, feature = "demo"))]
	pub fn debug_call_membership_check(mut state: State) {
		state.demo = false;
		let call = state.voice.active.as_ref().unwrap();
		let channel = call.channel;
		let own = state.user.as_ref().unwrap().id;
		let peer = call
			.participants
			.iter()
			.find(|p| p.user != own)
			.unwrap()
			.user;
		assert!(
			stage_participants(&state, channel)
				.iter()
				.any(|p| p.participant.user == peer)
		);
		state.apply_voice(client_core::voice::Event::State {
			guild: None,
			member: None,
			server_muted: false,
			server_deafened: false,
			request: None,
			channel: None,
			user: peer,
			session: None,
			negotiation_revision: None,
			muted: false,
			deafened: false,
			video: false,
			streaming: false,
			suppressed: false,
			request_to_speak: false,
		});
		assert!(
			!stage_participants(&state, channel)
				.iter()
				.any(|p| p.participant.user == peer)
		);
		for ringing in [vec![peer], vec![]] {
			let expected = !ringing.is_empty();
			state.apply_voice(client_core::voice::Event::Call {
				channel,
				ringing: Some(ringing),
				participants: None,
				unavailable: false,
			});
			assert_eq!(
				stage_participants(&state, channel)
					.iter()
					.any(|p| p.participant.user == peer),
				expected
			);
		}
	}

	/// Device-free check; the caller supplies an offline synthetic call fixture.
	#[cfg(all(debug_assertions, feature = "demo"))]
	pub fn debug_call_switch_check(mut state: State) {
		state.demo = false;
		state.gateway_connected = true;
		assert!(state.start_call(Id(25), false).is_some());
		let mut view = Self {
			voice_available: true,
			..Default::default()
		};
		let mut commands = Vec::new();
		view.request_call(&mut state, Id(22), false, &mut commands);
		assert!(commands.is_empty());
		let from = view
			.voice_switch
			.as_ref()
			.expect("switch requires confirmation")
			.from;
		assert_eq!(state.voice.active.as_ref().unwrap().channel, from.0);
		assert!(state.leave_call().is_some());
		view.voice_switch.as_mut().unwrap().confirmed_at = Some(std::time::Instant::now());
		let ctx = egui::Context::default();
		state.apply_voice(client_core::voice::Event::Departed {
			channel: from.0,
			request: from.1 + 1,
		});
		view.show_call_switch(&ctx, &mut state, &mut commands);
		assert!(commands.is_empty());
		state.apply_voice(client_core::voice::Event::Departed {
			channel: from.0,
			request: from.1,
		});
		view.show_call_switch(&ctx, &mut state, &mut commands);
		assert!(commands.is_empty(), "audio teardown must complete too");
		view.voice_switch_ready = true;
		view.show_call_switch(&ctx, &mut state, &mut commands);
		assert!(matches!(
			commands.as_slice(),
			[Command::Voice(client_core::voice::Command::Join {
				channel: Id(22),
				ring: false,
				..
			})]
		));
		assert!(view.voice_switch.is_none());
		view.request_call(&mut state, Id(25), false, &mut commands);
		assert!(view.voice_switch.is_some());
		state.gateway_connected = false;
		view.show_call_switch(&ctx, &mut state, &mut commands);
		assert!(view.voice_switch.is_none());
	}

	pub(super) fn apply_voice_join(&mut self, state: &mut State, commands: &mut Vec<Command>) {
		if let Some(channel) = self.voice_join.take() {
			self.request_call(state, channel, false, commands);
			// A double-clicked row has no disabled button to explain why nothing joined.
			if let Some(full) = state.call_full(channel) {
				self.toasts
					.push(crate::design::Level::Error, call_reason(full));
			}
		}
	}

	pub(crate) fn request_call(
		&mut self,
		state: &mut State,
		channel: Id,
		ring: bool,
		commands: &mut Vec<Command>,
	) {
		let _ = self.request_call_audio(state, channel, ring, None, commands);
	}

	pub(crate) fn request_call_with_audio(
		&mut self,
		state: &mut State,
		channel: Id,
		ring: bool,
		muted: bool,
		deafened: bool,
		commands: &mut Vec<Command>,
	) -> Result<(), String> {
		self.request_call_audio(state, channel, ring, Some((muted, deafened)), commands)
	}

	pub(crate) fn request_call_audio(
		&mut self,
		state: &mut State,
		channel: Id,
		ring: bool,
		audio: Option<(bool, bool)>,
		commands: &mut Vec<Command>,
	) -> Result<(), String> {
		if let Some(reason) = self.call_unavailable(state, channel) {
			return Err(reason.into());
		}
		if let Some(call) = &state.voice.active {
			// A failed call has nothing left to keep, so it is ended without asking, and so is
			// any call when the owner turned the confirmation off.
			let skip_dialog = call.phase == Phase::Failed || self.skip_call_switch_confirmation;
			self.voice_switch = Some(CallSwitch {
				from: (call.channel, call.request),
				channel,
				ring,
				generation: state.generation,
				confirmed_at: None,
				audio,
				open: false,
			});
			if skip_dialog && let Some(command) = state.leave_call() {
				self.voice_switch
					.as_mut()
					.expect("pending switch")
					.confirmed_at = Some(std::time::Instant::now());
				commands.push(command);
			}
		} else {
			let (muted, deafened) = audio.unwrap_or((self.voice_muted, self.voice_deafened));
			let command = state.try_start_call(channel, ring, muted, deafened)?;
			if audio.is_some() {
				self.voice_muted = muted;
				self.voice_deafened = deafened;
			}
			commands.push(command);
		}
		Ok(())
	}

	/// A profile's Join: a non-ringing join that opens the channel once it starts. When another
	/// call must be left first, the channel opens only after that switch is confirmed, so
	/// "Stay in call" leaves the user where they were. A refused join says why and goes nowhere.
	pub(crate) fn join_from_profile(
		&mut self,
		state: &mut State,
		guild: Id,
		channel: Id,
		commands: &mut Vec<Command>,
	) -> Result<(), String> {
		self.request_call_audio(state, channel, false, None, commands)?;
		self.open_once_started(state, Some(guild), channel, commands);
		Ok(())
	}

	/// Opens the channel of a requested call once it starts: at once when it already has, or
	/// when the switch it waits on starts it. A DM call answered on a plugin's Friends page
	/// opens its conversation this way, as that layout's control row may carry no call
	/// controls and the stage shows only beside its own conversation.
	pub(super) fn open_once_started(
		&mut self,
		state: &mut State,
		guild: Option<Id>,
		channel: Id,
		commands: &mut Vec<Command>,
	) {
		if let Some(switch) = self
			.voice_switch
			.as_mut()
			.filter(|switch| switch.channel == channel)
		{
			switch.open = true;
		} else if state
			.voice
			.active
			.as_ref()
			.is_some_and(|call| call.channel == channel)
		{
			self.open_call_channel(state, guild, channel, commands);
		}
	}

	fn open_call_channel(
		&mut self,
		state: &mut State,
		guild: Option<Id>,
		channel: Id,
		commands: &mut Vec<Command>,
	) {
		if self.server_settings.navigate_away(state) {
			self.guild = guild;
			if let Some(command) = state.select(channel) {
				commands.push(command);
			}
		}
	}

	pub(super) fn show_call_switch(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		let Some(switch) = &self.voice_switch else {
			return;
		};
		if switch.generation != state.generation
			|| !self.voice_available
			|| !state.can_call(switch.channel)
		{
			self.voice_switch = None;
			return;
		}
		if let Some(started) = switch.confirmed_at {
			if state.voice.active.is_some() {
				self.voice_switch = None;
			} else if (state.voice.departed == Some(switch.from)
				|| state.voice.abandoned == Some(switch.from))
				&& self.voice_switch_ready
			{
				let switch = self.voice_switch.take().expect("pending switch");
				let (muted, deafened) = switch
					.audio
					.unwrap_or((self.voice_muted, self.voice_deafened));
				match state.try_start_call(switch.channel, switch.ring, muted, deafened) {
					Ok(command) => {
						if switch.audio.is_some() {
							self.voice_muted = muted;
							self.voice_deafened = deafened;
						}
						commands.push(command);
						if switch.open {
							let guild = state.channel(switch.channel).and_then(|known| known.guild);
							self.open_call_channel(state, guild, switch.channel, commands);
						}
					}
					// The room filled while the old call ended: say why nothing joined.
					Err(reason) => self
						.toasts
						.push(crate::design::Level::Error, call_reason(reason)),
				}
			} else if started.elapsed() >= std::time::Duration::from_secs(12) {
				self.voice_switch = None;
				state.status = "Call switch cancelled: previous call did not finish disconnecting. Try joining again.";
			} else {
				ctx.request_repaint_after(std::time::Duration::from_millis(100));
			}
			return;
		}
		if state
			.voice
			.active
			.as_ref()
			.map(|call| (call.channel, call.request))
			!= Some(switch.from)
		{
			self.voice_switch = None;
			return;
		}
		let name = state.channel(switch.channel).map_or_else(
			|| crate::i18n::translate("voice-switch-call-selected-channel"),
			|channel| channel.name.clone(),
		);
		match crate::dialog::Confirm::new(
			"switch-call",
			"voice-switch-call-title",
			crate::i18n::translate_args("voice-switch-call-message", &[("name", &name)]),
		)
		.confirm_label("voice-switch-call-confirm")
		.cancel_label("voice-switch-call-cancel")
		.show(ctx)
		{
			Some(crate::dialog::Choice::Confirmed) => {
				if let Some(command) = state.leave_call() {
					self.voice_switch
						.as_mut()
						.expect("pending switch")
						.confirmed_at = Some(std::time::Instant::now());
					commands.push(command);
				}
			}
			Some(crate::dialog::Choice::Cancelled) => self.voice_switch = None,
			None => {}
		}
	}

	pub(super) fn call_button(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		channel: Id,
		commands: &mut Vec<Command>,
	) -> egui::Response {
		let unavailable = self.call_unavailable(state, channel);
		let incoming = state.voice.incoming == Some(channel);
		let guild = state
			.channels
			.iter()
			.any(|c| c.id == channel && c.is_guild_voice());
		let stage = state.is_stage_channel(channel);
		let label = if stage {
			"stage-join"
		} else if guild {
			"invites-show-join-voice"
		} else if incoming {
			"voice-answer-call"
		} else if state.voice.has_dm_call(channel) {
			"voice-call-bar-join-call"
		} else {
			"voice-start-voice-call"
		};
		let hint = if let Some(reason) = unavailable {
			call_reason(reason)
		} else if stage {
			crate::i18n::translate("stage-join-hint")
		} else if state.can_speak(channel) {
			crate::i18n::translate("voice-join-audio-hint")
		} else {
			crate::i18n::translate("voice-join-to-listen-hint")
		};
		let label = crate::i18n::translate_if_key(label);
		// Guild channels keep Discord's green Join Voice button; DM headers use an icon.
		let response = if guild {
			let colors = design::palette(ui);
			ui.add_enabled(
				unavailable.is_none(),
				egui::Button::new(design::medium(ui, &label, 15.0).color(egui::Color32::WHITE))
					.fill(colors.positive)
					.stroke(egui::Stroke::NONE)
					.corner_radius(8)
					.min_size(egui::vec2(160.0, 40.0)),
			)
		} else {
			ui.add_enabled_ui(unavailable.is_none(), |ui| {
				crate::icons::button(ui, crate::icons::Icon::Phone, 32.0, &label)
			})
			.inner
		}
		.on_hover_text(&hint)
		.on_disabled_hover_text(hint);
		if response.clicked() {
			self.request_call(state, channel, !guild && !incoming, commands);
		}
		response
	}

	pub(super) fn voice_settings(&mut self, ui: &mut egui::Ui, demo: bool, active: bool) {
		let trigger = crate::icons::button(
			ui,
			crate::icons::Icon::Headphones,
			32.0,
			&crate::i18n::translate("voice-voice-settings-output-settings"),
		);
		self.voice_settings_popup(&trigger, demo, active, false);
	}

	/// Input or output half of Discord's voice popout, matching the chevron that opened it.
	fn voice_settings_popup(
		&mut self,
		trigger: &egui::Response,
		demo: bool,
		active: bool,
		input: bool,
	) {
		let id = trigger.id.with("voice-settings-open");
		let mut open = trigger
			.ctx
			.data_mut(|data| *data.get_temp_mut_or_default::<bool>(id));

		if trigger.clicked() {
			open = !open;
		}
		// Device dropdowns use egui's popup memory; keep the parent independently open.
		let close_behavior = if egui::Popup::is_any_open(&trigger.ctx) {
			egui::PopupCloseBehavior::IgnoreClicks
		} else {
			egui::PopupCloseBehavior::CloseOnClickOutside
		};
		egui::Popup::menu(trigger)
			.open_bool(&mut open)
			.style(|_: &mut egui::Style| {})
			.width(340.0)
			.close_behavior(close_behavior)
			.frame(
				egui::Frame::popup(&trigger.ctx.style_of(trigger.ctx.theme()))
					.inner_margin(16)
					.corner_radius(12),
			)
			.show(|ui| {
				ui.set_width(308.0);
				ui.spacing_mut().item_spacing.y = 10.0;
				ui.label(design::semibold(
					ui,
					crate::i18n::translate_if_key(if input {
						"voice-voice-settings-popup-input"
					} else {
						"voice-voice-settings-popup-output"
					}),
					18.0,
				));
				egui::ScrollArea::vertical()
					.max_height((ui.ctx().content_rect().height() - 180.0).clamp(180.0, 460.0))
					.show(ui, |ui| self.voice_popup_content(ui, demo, active, input));
				ui.separator();
				if design::full_width_button(
					ui,
					"voice-voice-settings-popup-all-voice-settings",
					design::ButtonKind::Outline,
				)
				.clicked()
				{
					self.open_voice_settings();
					ui.close();
				}
			});
		trigger.ctx.data_mut(|data| data.insert_temp(id, open));
	}

	/// One half of the voice popout: the device, its level and the toggles that belong to it.
	fn voice_popup_content(&mut self, ui: &mut egui::Ui, demo: bool, active: bool, input: bool) {
		let colors = design::palette(ui);
		ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
		if !demo && !self.voice_available {
			design::notice(
				ui,
				design::Level::Info,
				&crate::i18n::translate(
					"voice-voice-popup-content-install-a-voice-enabled-build-to-use-these-controls",
				),
			);
		}
		ui.add_enabled_ui(!demo && self.voice_available, |ui| {
			// Both settings surfaces share this path. Queue discovery once, without opening streams.
			if ui.is_enabled() && self.voice_device_status.is_empty() {
				self.voice_device_status = VOICE_DEVICES_LOOKING;
				self.voice_refresh_devices = true;
				ui.ctx().request_repaint();
			}
			let label = ui.label(design::medium(
				ui,
				crate::i18n::translate_if_key(if input {
					"voice-voice-popup-content-microphone"
				} else {
					"voice-voice-popup-content-speakers"
				}),
				15.0,
			));
			if input {
				device_combo(
					ui,
					"voice-input",
					crate::icons::Icon::Microphone,
					&self.voice_inputs,
					&mut self.voice_input,
				)
				.labelled_by(label.id);
				gain_slider(
					ui,
					&mut self.voice_gain.input_percent,
					"voice-voice-popup-content-microphone-gain",
				);
			} else {
				device_combo(
					ui,
					"voice-output",
					crate::icons::Icon::Headphones,
					&self.voice_outputs,
					&mut self.voice_output,
				)
				.labelled_by(label.id);
				gain_slider(
					ui,
					&mut self.voice_gain.output_percent,
					"voice-voice-popup-content-speaker-volume",
				);
			}
			ui.horizontal(|ui| {
				ui.spacing_mut().item_spacing.x = 4.0;
				if design::text_action(ui, "voice-voice-popup-content-refresh-devices").clicked() {
					self.voice_refresh_devices = true;
				}
				if self.voice_gain != crate::VoiceGain::default()
					&& design::text_action(ui, "voice-voice-popup-content-reset-levels").clicked()
				{
					self.voice_gain = crate::VoiceGain::default();
				}
			});
			if input {
				ui.separator();
				let mut suppression =
					self.voice_processing.effective().suppression != NoiseSuppression::Off;
				if design::switch(
					ui,
					"voice-voice-popup-content-noise-suppression",
					None,
					&mut suppression,
				)
				.changed()
				{
					self.voice_processing.edit().suppression = if suppression {
						NoiseSuppression::default()
					} else {
						NoiseSuppression::Off
					};
				}
				design::switch(
					ui,
					"voice-voice-popup-content-push-to-talk",
					None,
					&mut self.voice_push_to_talk,
				);
			}
		});
		if self.voice_microphone_unavailable {
			ui.label(
				RichText::new(crate::i18n::translate(
					"voice-voice-popup-content-microphone-unavailable-a-choose-another-input-you-are-still-connected",
				))
				.size(12.0)
				.color(colors.warning),
			);
		}
		if let Some(problem) = device_problem(self.voice_device_status) {
			ui.label(
				RichText::new(crate::i18n::translate_if_key(problem))
					.size(12.0)
					.color(colors.warning),
			);
		}
		if active
			&& !input
			&& let Some(code) = &self.voice_privacy_code
		{
			egui::CollapsingHeader::new(crate::i18n::translate(
				"voice-voice-popup-content-voice-privacy-code",
			))
			.show(ui, |ui| {
				ui.add(
					egui::Label::new(RichText::new(code).monospace())
						.selectable(true)
						.wrap(),
				);
			});
		}
	}

	fn microphone_preview_controls(&mut self, ui: &mut egui::Ui, active: bool) {
		let colors = design::palette(ui);
		ui.label(design::medium(
			ui,
			crate::i18n::translate("voice-microphone-preview-controls-microphone-test"),
			15.0,
		));
		ui.label(
			RichText::new(crate::i18n::translate_if_key(if active && !self.voice_call_preview_available {
				"voice-microphone-preview-controls-in-call-unavailable"
			} else {
				"voice-microphone-preview-controls-hear-yourself-through-your-selected-speakers-use-headphones-to-avoid"
			}))
			.size(13.0)
			.color(colors.muted),
		);
		ui.horizontal(|ui| {
			ui.spacing_mut().item_spacing.x = 12.0;
			ui.add_enabled_ui(
				!active || self.voice_call_preview_available || self.voice_preview_requested,
				|ui| {
					if design::button(
						ui,
						&crate::i18n::translate_if_key(if self.voice_preview_requested {
							"voice-microphone-preview-controls-stop-testing"
						} else {
							"voice-microphone-preview-controls-start-testing"
						}),
						if self.voice_preview_requested {
							design::ButtonKind::Outline
						} else {
							design::ButtonKind::Primary
						},
					)
					.clicked()
					{
						self.voice_preview_requested = !self.voice_preview_requested;
						self.voice_preview_status = "";
						self.voice_preview_level = None;
						ui.ctx().request_repaint();
					}
				},
			);
			if self.voice_preview_requested || active {
				let db = self.voice_preview_level.unwrap_or(-100.0);
				ui.label(
					RichText::new(format!(
						"{} {db:.0} dBFS",
						crate::i18n::translate("voice-microphone-preview-controls-input-level")
					))
					.size(13.0)
					.color(colors.muted),
				);
			}
		});
		let (rect, _) =
			ui.allocate_exact_size(egui::vec2(ui.available_width(), 18.0), egui::Sense::hover());
		let level = ((self.voice_preview_level.unwrap_or(-100.0) + 80.0) / 80.0).clamp(0.0, 1.0);
		let bars = (rect.width() / 9.0).floor().max(1.0) as usize;
		for index in 0..bars {
			let fraction = index as f32 / bars as f32;
			let color = if fraction < level {
				if fraction > 0.9 {
					colors.danger
				} else if fraction > 0.7 {
					colors.warning
				} else {
					colors.positive
				}
			} else {
				colors.border
			};
			let left = rect.left() + index as f32 * rect.width() / bars as f32;
			ui.painter().rect_filled(
				egui::Rect::from_min_size(
					egui::pos2(left, rect.top()),
					egui::vec2((rect.width() / bars as f32 - 3.0).max(1.0), rect.height()),
				),
				2.0,
				color,
			);
		}
		if !self.voice_preview_status.is_empty() {
			ui.label(
				RichText::new(crate::i18n::translate_if_key(self.voice_preview_status))
					.size(13.0)
					.color(colors.muted),
			);
		}
	}

	pub(super) fn voice_settings_content(
		&mut self,
		ui: &mut egui::Ui,
		demo: bool,
		active: bool,
		compact: bool,
	) {
		let colors = design::palette(ui);
		ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
		ui.spacing_mut().item_spacing.y = if compact { 6.0 } else { 12.0 };
		if !demo && !self.voice_available {
			design::notice(
				ui,
				design::Level::Info,
				&crate::i18n::translate(
					"voice-voice-settings-content-install-a-voice-enabled-build-to-use-these-controls",
				),
			);
		}
		ui.add_enabled_ui(!demo && self.voice_available, |ui| {
			if compact {
				self.voice_audio_controls(ui);
				egui::CollapsingHeader::new(crate::i18n::translate(
					"voice-voice-settings-content-voice-processing-input-mode",
				))
				.show(ui, |ui| self.voice_processing_controls(ui));
			} else {
				design::group(
					ui,
					&crate::i18n::translate("voice-voice-settings-content-devices-levels"),
					|ui| {
						self.voice_audio_controls(ui);
						design::card_divider(ui);
						self.microphone_preview_controls(ui, active);
					},
				);
				design::group(
					ui,
					&crate::i18n::translate("voice-voice-settings-content-voice-processing"),
					|ui| self.voice_processing_controls(ui),
				);
			}
		});
		if !compact {
			crate::keybinds::show_voice(
				ui,
				&mut self.keybinds,
				&mut self.keybind_capture,
				self.global_keybind_status,
			);
		}
		design::group(
			ui,
			&crate::i18n::translate("voice-voice-settings-content-camera"),
			|ui| self.camera_settings_content(ui, demo),
		);
		if cfg!(target_os = "linux") && !compact {
			design::group(ui, "voice-screen-share-developer", |ui| {
				if self.screen_share_amd_border_safe && !self.screen_share_va.amd_single_pass {
					design::row(ui, "voice-screen-share-amd", None, |ui| {
						ui.label(crate::i18n::translate("voice-screen-share-automatic"));
					});
					design::card_divider(ui);
				}
				design::switch(
					ui,
					"voice-screen-share-amd-single-pass",
					Some("voice-screen-share-amd-single-pass-description"),
					&mut self.screen_share_va.amd_single_pass,
				);
				design::card_divider(ui);
				design::switch(
					ui,
					"voice-screen-share-border-safe",
					Some("voice-screen-share-border-safe-description"),
					&mut self.screen_share_va.force_non_amd,
				);
			});
		}
		if active && let Some(code) = &self.voice_privacy_code {
			egui::CollapsingHeader::new(crate::i18n::translate(
				"voice-voice-settings-content-voice-privacy-code",
			))
			.show(ui, |ui| {
				ui.add(
					egui::Label::new(RichText::new(code).monospace())
						.selectable(true)
						.wrap(),
				);
				ui.label(
					RichText::new(crate::i18n::translate(
						"voice-voice-settings-content-compare-with-the-other-participants-this-code-changes-with-the",
					))
					.size(12.0)
					.color(colors.muted),
				);
			});
		}
	}

	fn camera_settings_content(&mut self, ui: &mut egui::Ui, demo: bool) {
		let colors = design::palette(ui);
		ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
		if !cfg!(any(
			target_os = "windows",
			target_os = "macos",
			target_os = "linux"
		)) {
			ui.label(crate::i18n::translate(
				"voice-camera-settings-content-camera-capture-is-unavailable-on-this-platform",
			));
			return;
		}
		if demo && self.voice_cameras.is_empty() {
			self.voice_cameras = vec![
				(
					"synthetic-integrated".into(),
					"Integrated Camera (preview)".into(),
				),
				("synthetic-usb".into(), "USB Camera (preview)".into()),
			];
		}
		if ui.is_enabled()
			&& !demo
			&& self.voice_camera_device_status.is_empty()
			&& !self.voice_camera_devices_loading
		{
			self.voice_camera_device_status = "voice-camera-looking";
			self.voice_refresh_cameras = true;
			ui.ctx().request_repaint();
		}
		let label = ui.label(design::medium(
			ui,
			crate::i18n::translate("voice-camera-settings-content-camera-device"),
			15.0,
		));
		device_combo(
			ui,
			"voice-camera",
			crate::icons::Icon::Video,
			&self.voice_cameras,
			&mut self.voice_camera_device,
		)
		.labelled_by(label.id);
		ui.add_space(8.0);
		ui.label(design::medium(
			ui,
			crate::i18n::translate("screen-body-frame-rate"),
			15.0,
		));
		let selected = usize::from(self.voice_camera_rate == CameraFrameRate::Fps30);
		if let Some(selected) = design::segmented(ui, &["15 fps", "30 fps"], selected) {
			self.voice_camera_rate = if selected == 0 {
				CameraFrameRate::Fps15
			} else {
				CameraFrameRate::Fps30
			};
		}
		ui.horizontal(|ui| {
			ui.spacing_mut().item_spacing.x = 4.0;
			ui.add_enabled_ui(!demo && !self.voice_camera_devices_loading, |ui| {
				if design::text_action(
					ui,
					&crate::i18n::translate("voice-camera-settings-content-refresh-cameras"),
				)
				.clicked()
				{
					self.voice_refresh_cameras = true;
				}
			});
			if !self.voice_camera_device_status.is_empty() && !demo {
				ui.label(
					RichText::new(crate::i18n::translate_if_key(
						self.voice_camera_device_status,
					))
					.size(12.0)
					.color(colors.muted),
				);
			}
		});
		if !demo {
			design::hint(
				ui,
				&crate::i18n::translate(
					"voice-camera-settings-content-changing-devices-stops-your-camera-and-takes-effect-the-next",
				),
			);
		}
		if self.voice_settings_open() {
			design::card_divider(ui);
			let width = ui.available_width();
			let (rect, _) = ui.allocate_exact_size(
				egui::vec2(width, (width * 9.0 / 16.0).clamp(160.0, 300.0)),
				egui::Sense::hover(),
			);
			ui.painter().rect_filled(rect, 12, colors.base);
			let texture = self
				.camera_test_texture
				.as_ref()
				.or(self.voice_camera_preview.as_ref());
			let has_picture = texture.is_some();
			if let Some(texture) = texture {
				let size = texture.resolution_vec2();
				let scale = (rect.width() / size.x).min(rect.height() / size.y);
				egui::Image::new(texture)
					.uv(egui::Rect::from_min_max(
						egui::pos2(1.0, 0.0),
						egui::pos2(0.0, 1.0),
					))
					.corner_radius(12)
					.paint_at(
						ui,
						egui::Rect::from_center_size(rect.center(), size * scale),
					);
			}
			if !has_picture || self.camera_test_requested {
				let center = if has_picture {
					egui::pos2(rect.center().x, rect.bottom() - 34.0)
				} else {
					rect.center()
				};
				let button_area = egui::Rect::from_center_size(center, egui::vec2(width, 44.0));
				let overlay = egui::UiBuilder::new()
					.max_rect(button_area)
					.layout(egui::Layout::top_down(egui::Align::Center));
				ui.scope_builder(overlay, |ui| {
					ui.add_enabled_ui(!demo && self.camera_test_available, |ui| {
						let (icon, label) = if self.camera_test_requested {
							(
								crate::icons::Icon::VideoSlash,
								"voice-settings-stop-preview",
							)
						} else {
							(crate::icons::Icon::Video, "voice-settings-preview-camera")
						};
						let mut response = design::fitting_primary_icon_button(ui, icon, label);
						if !self.camera_test_blocked.is_empty() {
							response = response.on_disabled_hover_text(
								crate::i18n::translate_if_key(self.camera_test_blocked),
							);
						}
						if response.clicked() {
							self.camera_test_requested = !self.camera_test_requested;
							self.camera_test_status = "";
						}
					});
				});
			}
			if !self.camera_test_status.is_empty() {
				design::hint(ui, self.camera_test_status);
			}
		}
	}

	fn camera_settings_popup(&mut self, trigger: &egui::Response, demo: bool) {
		let id = trigger.id.with("camera-settings-open");
		let mut open = trigger
			.ctx
			.data_mut(|data| *data.get_temp_mut_or_default::<bool>(id));
		if trigger.clicked() {
			open = !open;
		}
		let close_behavior = if egui::Popup::is_any_open(&trigger.ctx) {
			egui::PopupCloseBehavior::IgnoreClicks
		} else {
			egui::PopupCloseBehavior::CloseOnClickOutside
		};
		egui::Popup::menu(trigger)
			.open_bool(&mut open)
			.style(|_: &mut egui::Style| {})
			.width(300.0)
			.close_behavior(close_behavior)
			.show(|ui| self.camera_settings_content(ui, demo));
		trigger.ctx.data_mut(|data| data.insert_temp(id, open));
	}

	pub(super) fn voice_audio_controls(&mut self, ui: &mut egui::Ui) {
		// Both settings surfaces use this path. Queue discovery once, without opening streams.
		if ui.is_enabled() && self.voice_device_status.is_empty() {
			self.voice_device_status = VOICE_DEVICES_LOOKING;
			self.voice_refresh_devices = true;
			ui.ctx().request_repaint();
		}
		let colors = design::palette(ui);
		let mut device = |ui: &mut egui::Ui, input: bool| {
			let label = ui.label(design::medium(
				ui,
				crate::i18n::translate_if_key(if input {
					"voice-voice-audio-controls-microphone"
				} else {
					"voice-voice-audio-controls-speakers"
				}),
				15.0,
			));
			if input {
				device_combo(
					ui,
					"voice-input",
					crate::icons::Icon::Microphone,
					&self.voice_inputs,
					&mut self.voice_input,
				)
				.labelled_by(label.id);
			} else {
				device_combo(
					ui,
					"voice-output",
					crate::icons::Icon::Headphones,
					&self.voice_outputs,
					&mut self.voice_output,
				)
				.labelled_by(label.id);
			}
		};
		if ui.available_width() >= 480.0 {
			ui.spacing_mut().item_spacing.x = 16.0;
			ui.columns(2, |columns| {
				device(&mut columns[0], true);
				device(&mut columns[1], false);
			});
		} else {
			device(ui, true);
			device(ui, false);
		}
		gain_controls(ui, &mut self.voice_gain);
		ui.horizontal(|ui| {
			ui.spacing_mut().item_spacing.x = 4.0;
			if design::text_action(
				ui,
				&crate::i18n::translate("voice-voice-audio-controls-refresh-devices"),
			)
			.clicked()
			{
				self.voice_refresh_devices = true;
			}
			if self.voice_gain != crate::VoiceGain::default()
				&& design::text_action(
					ui,
					&crate::i18n::translate("voice-voice-audio-controls-reset-levels"),
				)
				.clicked()
			{
				self.voice_gain = crate::VoiceGain::default();
			}
			if let Some(problem) = device_problem(self.voice_device_status) {
				ui.label(
					RichText::new(crate::i18n::translate_if_key(problem))
						.size(12.0)
						.color(colors.warning),
				);
			}
		});
		if self.voice_microphone_unavailable {
			design::notice(
				ui,
				design::Level::Warning,
				&crate::i18n::translate(
					"voice-voice-audio-controls-microphone-unavailable-a-choose-another-input-you-are-still-connected",
				),
			);
		}
	}

	fn voice_processing_controls(&mut self, ui: &mut egui::Ui) {
		let colors = design::palette(ui);
		design::section(
			ui,
			&crate::i18n::translate("voice-voice-processing-controls-input-profile"),
			Some(&crate::i18n::translate(
				"voice-voice-processing-controls-applies-to-calls-and-your-local-microphone-test",
			)),
		);
		for (profile, label, detail) in [
			(
				InputProfile::VoiceIsolation,
				"voice-settings-profile-isolation",
				"voice-settings-profile-isolation-description",
			),
			(
				InputProfile::Studio,
				"voice-settings-profile-studio",
				"voice-settings-profile-studio-description",
			),
			(
				InputProfile::Custom,
				"voice-settings-profile-custom",
				"voice-settings-profile-custom-description",
			),
		] {
			if design::radio_row(
				ui,
				self.voice_processing.profile == profile,
				label,
				Some(detail),
			)
			.clicked()
			{
				self.voice_processing.profile = profile;
			}
		}
		let fell_back = "voice-settings-suppression-fallback";
		if self.voice_processing.profile == InputProfile::VoiceIsolation
			&& self.voice_suppression_fell_back
		{
			design::hint(ui, fell_back);
		}
		if self.voice_processing.profile == InputProfile::Custom {
			design::card_divider(ui);
			let processing = &mut self.voice_processing.custom;
			let mut sensitivity = processing.sensitivity_db.is_some();
			if design::switch(
				ui,
				"voice-voice-processing-controls-input-threshold",
				Some(if sensitivity {
					"voice-voice-processing-controls-only-transmit-sound-above-this-level-lower-values-pick-up"
				} else {
					"voice-voice-processing-controls-open-microphone-mute-and-push-to-talk-still-apply"
				}),
				&mut sensitivity,
			)
			.changed()
			{
				processing.sensitivity_db = sensitivity.then_some(-55);
			}
			if let Some(db) = &mut processing.sensitivity_db {
				ui.add_space(4.0);
				design::slider(ui, db, -80..=0, " dBFS");
			}
			if let Some(level) = self.voice_preview_level {
				ui.add(
					egui::ProgressBar::new(((level + 80.0) / 80.0).clamp(0.0, 1.0))
						.text(crate::i18n::translate_args(
							"voice-settings-input-level",
							&[("level", &format!("{level:.0}"))],
						))
						.fill(
							if processing
								.sensitivity_db
								.is_none_or(|threshold| level >= f32::from(threshold))
							{
								colors.positive
							} else {
								colors.warning
							},
						),
				);
			} else {
				design::hint(
					ui,
					&crate::i18n::translate(
						"voice-voice-processing-controls-start-the-microphone-test-or-join-a-call-to-see",
					),
				);
			}
			design::card_divider(ui);
			let choices = [
				(NoiseSuppression::Auto, "network-mode-auto"),
				(NoiseSuppression::Off, "voice-voice-processing-controls-off"),
				(NoiseSuppression::RnNoise, "RNNoise"),
				(NoiseSuppression::WebRtc, "WebRTC"),
				(NoiseSuppression::DeepFilterNet, "DeepFilterNet"),
			];
			design::row(
				ui,
				"voice-voice-processing-controls-noise-suppression",
				Some(
					"voice-voice-processing-controls-removes-keyboard-fan-and-room-noise-from-your-microphone",
				),
				|ui| {
					crate::design::Select::from_id_salt("voice-noise-suppression")
						.selected_text(crate::i18n::translate_if_key(
							choices
								.iter()
								.find(|(value, _)| *value == processing.suppression)
								.map_or("voice-voice-processing-controls-off", |(_, label)| *label),
						))
						.width(ui.available_width().min(160.0))
						.show_ui(ui, |ui| {
							for (value, label) in choices {
								ui.selectable_value(
									&mut processing.suppression,
									value,
									crate::i18n::translate_if_key(label),
								);
							}
						});
				},
			);
			if processing.suppression == NoiseSuppression::Auto {
				design::hint(
					ui,
					if self.voice_suppression_fell_back {
						fell_back
					} else {
						"voice-settings-suppression-auto-description"
					},
				);
			}
			// RNNoise has no strength, so the control waits while it stands in.
			if match processing.suppression {
				NoiseSuppression::WebRtc | NoiseSuppression::DeepFilterNet => true,
				NoiseSuppression::Auto => !self.voice_suppression_fell_back,
				NoiseSuppression::Off | NoiseSuppression::RnNoise => false,
			} {
				ui.add_space(6.0);
				let strength = [
					"voice-settings-suppression-low",
					"voice-settings-suppression-moderate",
					"voice-settings-suppression-high",
					"voice-settings-suppression-very-high",
				];
				design::row(
					ui,
					"voice-voice-processing-controls-suppression-strength",
					None,
					|ui| {
						crate::design::Select::from_id_salt("voice-suppression-strength")
							.selected_text(crate::i18n::translate_if_key(
								strength[usize::from(processing.suppression_level.min(3))],
							))
							.width(ui.available_width().min(160.0))
							.show_ui(ui, |ui| {
								for (index, label) in strength.iter().enumerate() {
									ui.selectable_value(
										&mut processing.suppression_level,
										index as u8,
										crate::i18n::translate_if_key(label),
									);
								}
							});
					},
				);
			}
			design::card_divider(ui);
			design::switch(
				ui,
				"voice-voice-processing-controls-echo-cancellation",
				Some(
					"voice-voice-processing-controls-reduce-speaker-audio-picked-up-by-your-microphone",
				),
				&mut processing.echo_cancellation,
			);
			design::card_divider(ui);
			design::switch(
				ui,
				"voice-voice-processing-controls-automatic-gain-control",
				Some("voice-voice-processing-controls-adjust-microphone-loudness-automatically"),
				&mut processing.automatic_gain,
			);
		}
		design::card_divider(ui);
		design::switch(
			ui,
			"voice-voice-processing-controls-push-to-talk",
			Some(
				"voice-voice-processing-controls-hold-your-configured-shortcut-when-you-want-to-speak",
			),
			&mut self.voice_push_to_talk,
		)
		.on_hover_text(crate::i18n::translate(
			"voice-voice-processing-controls-mute-and-deafen-always-take-priority",
		));
		design::card_divider(ui);
		crate::settings_page::more(
			ui,
			"voice",
			"settings-voice-advanced",
			"settings-voice-advanced-description",
			|ui| self.advanced_voice_controls(ui),
		);
	}

	fn advanced_voice_controls(&mut self, ui: &mut egui::Ui) {
		let mut confirm = !self.skip_call_switch_confirmation;
		if design::switch(
			ui,
			"voice-voice-processing-controls-confirm-before-switching-calls",
			Some(
				"voice-voice-processing-controls-ask-before-leaving-your-current-call-to-join-another",
			),
			&mut confirm,
		)
		.changed()
		{
			self.skip_call_switch_confirmation = !confirm;
		}
		design::card_divider(ui);
		design::section(
			ui,
			"voice-settings-microphone-quality",
			Some("voice-settings-microphone-quality-description"),
		);
		for (quality, label, detail) in [
			(
				MicrophoneQuality::Channel,
				"voice-settings-quality-channel",
				"voice-settings-quality-channel-description",
			),
			(
				MicrophoneQuality::Maximum,
				"voice-settings-quality-maximum",
				"voice-settings-quality-maximum-description",
			),
		] {
			if design::radio_row(
				ui,
				self.voice_microphone_quality == quality,
				label,
				Some(detail),
			)
			.clicked()
			{
				self.voice_microphone_quality = quality;
			}
		}
	}

	/// Whether the local mute/deafen controls may emit commands for the active call.
	fn controls_enabled(&self, state: &State) -> bool {
		self.voice_available
			&& !state.demo
			&& state
				.voice
				.active
				.as_ref()
				.is_some_and(|call| call.phase != Phase::Failed)
	}

	fn queue_voice_toggle_cue(&mut self, deafen: bool, active: bool) {
		let cue = match (deafen, active) {
			(true, true) => model::notification_preferences::Sound::Deafen,
			(true, false) => model::notification_preferences::Sound::Undeafen,
			(false, true) => model::notification_preferences::Sound::Mute,
			(false, false) => model::notification_preferences::Sound::Unmute,
		};
		if self.notification_options.allows(cue) {
			self.notification_preview = Some(cue);
		}
	}

	/// Applies one mute (`deafen == false`) or deafen toggle to the newest local choice and
	/// queues its cue. Deafening implies muted; undeafening restores the earlier microphone.
	pub fn toggle_voice(&mut self, deafen: bool) -> (bool, bool) {
		let before = (self.voice_muted, self.voice_deafened);
		let after = client_core::voice::toggle_self_voice(before.0, before.1, deafen);
		(self.voice_muted, self.voice_deafened) = after;
		if after.1 != before.1 {
			self.queue_voice_toggle_cue(true, after.1);
		} else {
			self.queue_voice_toggle_cue(false, after.0);
		}
		after
	}

	/// Which glyph the mute/deafen toggle paints. `ptm_held` is a held push-to-mute
	/// on an otherwise live microphone: still slashed, but the caller paints it in
	/// the neutral tone rather than the red latched-mute tone. A toggled mute keeps
	/// red even while the key is held, and deafen never shows a microphone.
	fn mute_toggle_icon(deafen: bool, muted: bool, ptm_held: bool) -> crate::icons::Icon {
		match (deafen, muted) {
			(true, true) => crate::icons::Icon::HeadphonesSlash,
			(true, false) => crate::icons::Icon::Headphones,
			(false, _) if muted || ptm_held => crate::icons::Icon::MicrophoneSlash,
			(false, _) => crate::icons::Icon::Microphone,
		}
	}

	/// Mute or deafen toggle: red slashed glyph while active, like Discord's user area.
	/// A held push-to-mute on an otherwise live microphone shows the slashed
	/// microphone in the neutral tone instead, so a momentary hold reads
	/// differently from a latched mute.
	pub(super) fn mute_toggle(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
		deafen: bool,
		size: f32,
	) -> egui::Response {
		let colors = design::palette(ui);
		let Some(call) = state.voice.active.as_ref() else {
			let active = if deafen {
				self.voice_deafened
			} else {
				self.voice_muted || self.voice_deafened
			};
			let label = crate::i18n::translate_if_key(match (deafen, active) {
				(true, true) => "voice-mute-toggle-undeafen",
				(true, false) => "voice-mute-toggle-deafen",
				(false, true) => "voice-mute-toggle-unmute",
				(false, false) => "voice-mute-toggle-mute",
			});
			let (rect, response) =
				ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::click());
			if response.hovered() || response.has_focus() {
				ui.painter().rect_filled(rect, 6, colors.hover);
			}
			crate::icons::paint(
				ui.painter(),
				match (deafen, active) {
					(true, true) => crate::icons::Icon::HeadphonesSlash,
					(true, false) => crate::icons::Icon::Headphones,
					(false, true) => crate::icons::Icon::MicrophoneSlash,
					(false, false) => crate::icons::Icon::Microphone,
				},
				rect.shrink(size * 0.2),
				if active { colors.danger } else { colors.muted },
			);
			response.widget_info(|| {
				egui::WidgetInfo::selected(egui::Role::Button, true, active, &label)
			});
			if response.clicked() {
				self.toggle_voice(deafen);
			}
			return response.on_hover_text(format!(
				"{label}; {}",
				crate::i18n::translate("voice-mute-toggle-applies-to-your-next-call")
			));
		};
		let channel = call.channel;
		let call_muted = call.muted;
		let can_speak = state.can_speak(channel);
		let active = if deafen {
			self.voice_deafened
		} else {
			self.voice_muted || call_muted || self.voice_deafened || !can_speak
		};
		// A momentary push-to-mute stays neutral unless mute/deafen is latched.
		let ptm = !deafen && !active && self.voice_ptm_active;
		let enabled =
			(self.controls_enabled(state) || state.demo) && (deafen || can_speak || state.demo);
		let label = crate::i18n::translate_if_key(match (deafen, active) {
			(true, true) => "voice-mute-toggle-undeafen",
			(true, false) => "voice-mute-toggle-deafen",
			(false, true) => "voice-mute-toggle-unmute",
			(false, false) => "voice-mute-toggle-mute",
		});
		let response = ui
			.add_enabled_ui(enabled, |ui| {
				let (rect, response) =
					ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::click());
				if response.hovered() || response.has_focus() {
					ui.painter().rect_filled(rect, 6, colors.hover);
				}
				let icon = Self::mute_toggle_icon(deafen, active, ptm);
				let color = if !enabled {
					colors.muted.gamma_multiply(0.5)
				} else if active {
					colors.danger
				} else if ptm {
					colors.muted
				} else if response.hovered() || response.has_focus() {
					colors.text_strong
				} else {
					colors.muted
				};
				crate::icons::paint(ui.painter(), icon, rect.shrink(size * 0.2), color);
				response.widget_info(|| {
					egui::WidgetInfo::selected(egui::Role::Button, enabled, active, &label)
				});
				response
			})
			.inner
			.on_hover_text(crate::i18n::translate_if_key(
				&(if enabled {
					label.clone()
				} else if !can_speak && !deafen {
					crate::i18n::translate(
						"voice-mute-toggle-speaking-is-unavailable-in-this-channel",
					)
				} else {
					crate::i18n::translate(
						"voice-mute-toggle-controls-are-unavailable-in-this-build-or-preview",
					)
				}),
			));
		if response.clicked() {
			let (muted, deafened) =
				if !deafen && call_muted && !self.voice_muted && !self.voice_deafened {
					self.queue_voice_toggle_cue(false, false);
					(false, false)
				} else {
					self.toggle_voice(deafen)
				};
			if let Some(command) = state.set_call_mute(muted, deafened) {
				commands.push(command);
			}
		}
		response
	}

	/// Discord's call control bar: one media pill and the red hang-up button.
	fn call_controls(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		channel: Id,
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		let Some(call) = state.voice.active.as_ref() else {
			return;
		};
		let phase = call.phase;
		let camera = call.camera;
		let can_camera = self.voice_camera_available
			&& state.can_camera(channel)
			&& matches!(phase, Phase::Connected | Phase::Waiting);
		let can_speak = state.can_speak(channel);
		let call_muted = call.muted;
		let deafened = self.voice_deafened;
		let muted = self.voice_muted || call_muted || deafened || !can_speak;
		let controls = self.controls_enabled(state);
		let voice_toggles = controls || state.demo;
		let focused = self.voice_focus.is_some();
		let video_focused = match self.voice_focus {
			Some(StageFocus::LocalScreen | StageFocus::Stream(_)) => true,
			Some(StageFocus::Participant(user)) => {
				self.focused_camera(state, channel, user).is_some()
			}
			None => false,
		};
		// Discord's call bar: microphone and camera with their device menus, then share and
		// more, then the red action; view actions sit at the right edge.
		let watched = self.enlarged_stream(state);
		let bar = ui.max_rect();
		// A narrow stage sheds secondary controls (view toggles, device chevrons, then
		// share/more) before shrinking the primary call controls.
		let actions = 2.0 * 48.0;
		let media_button =
			((bar.width() - 2.0 * STAGE_MARGIN - BAR_GAP - HANG_UP) / 3.0).clamp(32.0, 48.0);
		let media_buttons = 3.0 * media_button;
		let essential = media_buttons + BAR_GAP + HANG_UP;
		let side = self.view_controls_width(watched, focused, video_focused);
		let side_shown = bar.width() - 2.0 * STAGE_MARGIN >= essential + BAR_GAP + side;
		let side = if side_shown { side } else { 0.0 };
		let room = bar.width() - 2.0 * STAGE_MARGIN - if side > 0.0 { side + BAR_GAP } else { 0.0 };
		let chevrons = room >= 2.0 * 28.0 + actions + BAR_GAP + essential;
		let media = media_buttons + if chevrons { 2.0 * 28.0 } else { 0.0 };
		let actions_shown = room >= media + BAR_GAP + actions + BAR_GAP + HANG_UP;
		let width = media
			+ BAR_GAP
			+ if actions_shown {
				actions + BAR_GAP
			} else {
				0.0
			}
			+ HANG_UP;
		let left = (bar.center().x - width * 0.5)
			.min(bar.right() - STAGE_MARGIN - side - BAR_GAP - width)
			.max(bar.left() + STAGE_MARGIN);
		let mut camera_clicked = false;
		let mut mute_clicked = false;
		let mut deafen_clicked = false;
		let mut leave = false;
		let mut stop_watching = false;
		let mut row = ui.new_child(
			egui::UiBuilder::new()
				.max_rect(egui::Rect::from_min_size(
					egui::pos2(left, bar.center().y - CONTROL_HEIGHT * 0.5),
					egui::vec2(width, CONTROL_HEIGHT),
				))
				.layout(egui::Layout::left_to_right(egui::Align::Center)),
		);
		row.spacing_mut().item_spacing.x = BAR_GAP;
		pill(&mut row, media, |ui| {
			let mic = control(
				ui,
				if muted {
					crate::icons::Icon::MicrophoneSlash
				} else {
					crate::icons::Icon::Microphone
				},
				media_button,
				voice_toggles && (can_speak || state.demo),
				if muted { colors.danger } else { STAGE_TEXT },
				if muted {
					"voice-mute-toggle-unmute"
				} else {
					"voice-mute-toggle-mute"
				},
				if !can_speak {
					"voice-mute-toggle-speaking-is-unavailable-in-this-channel"
				} else if muted {
					"voice-turn-on-microphone"
				} else {
					"voice-turn-off-microphone"
				},
			);
			mute_clicked = mic.clicked();
			if chevrons {
				let settings = control(
					ui,
					crate::icons::Icon::ChevronDown,
					28.0,
					true,
					STAGE_TEXT,
					"voice-voice-settings",
					"voice-microphone-and-speaker-settings",
				);
				self.voice_settings_popup(&settings, state.demo, true, true);
			}
			let label = if deafened {
				"voice-mute-toggle-undeafen"
			} else {
				"voice-mute-toggle-deafen"
			};
			deafen_clicked = control(
				ui,
				if deafened {
					crate::icons::Icon::HeadphonesSlash
				} else {
					crate::icons::Icon::Headphones
				},
				media_button,
				voice_toggles,
				if deafened { colors.danger } else { STAGE_TEXT },
				label,
				label,
			)
			.clicked();
			camera_clicked = control(
				ui,
				if camera {
					crate::icons::Icon::Video
				} else {
					crate::icons::Icon::VideoSlash
				},
				media_button,
				controls && (camera || can_camera),
				if camera { colors.positive } else { STAGE_TEXT },
				if camera {
					"voice-turn-off-camera"
				} else {
					"voice-turn-on-camera"
				},
				if camera {
					"voice-stop-sharing-camera"
				} else if state.demo {
					"voice-camera-off-in-preview"
				} else if !cfg!(any(
					target_os = "macos",
					target_os = "windows",
					target_os = "linux"
				)) {
					"voice-camera-unavailable-platform"
				} else if !self.voice_camera_available {
					"voice-camera-requires-h264"
				} else if !state.can_camera(channel) {
					"voice-camera-unavailable-permissions"
				} else {
					"voice-share-selected-camera"
				},
			)
			.clicked();
			if chevrons {
				let camera_settings = control(
					ui,
					crate::icons::Icon::ChevronDown,
					28.0,
					true,
					STAGE_TEXT,
					"voice-voice-card-section-camera-settings",
					"voice-choose-a-camera",
				);
				self.camera_settings_popup(&camera_settings, state.demo);
			}
		});
		if actions_shown {
			pill(&mut row, actions, |ui| {
				self.screen_share_control(ui, state);
				let more = control(
					ui,
					crate::icons::Icon::More,
					48.0,
					true,
					STAGE_TEXT,
					"voice-more-options",
					"voice-more-call-options",
				);
				menu::dropdown_end(&more, |ui| {
					if Item::key("voice-mute-toggle-deafen")
						.checked(deafened)
						.enabled(voice_toggles)
						.pick(ui)
					{
						deafen_clicked = true;
					}
				});
			});
		}
		// While a watched share is enlarged, the red action stops watching, as in Discord.
		let hang_up = {
			let enabled = watched.is_some() || !state.demo;
			let label = if watched.is_some() {
				crate::i18n::translate("voice-stop-watching")
			} else {
				crate::i18n::translate_if_key(if phase == Phase::Failed {
					"voice-call-controls-dismiss-call"
				} else {
					"voice-call-controls-disconnect"
				})
			};
			let response = red_action(
				&mut row,
				egui::vec2(HANG_UP, CONTROL_HEIGHT),
				if watched.is_some() {
					crate::icons::Icon::Close
				} else {
					crate::icons::Icon::HangUp
				},
				enabled,
				&label,
			);
			response.on_hover_text(if enabled {
				label.clone()
			} else {
				crate::i18n::translate(
					"voice-call-controls-leaving-is-unavailable-in-the-offline-preview",
				)
			})
		};
		if hang_up.clicked() {
			if watched.is_some() {
				stop_watching = true;
			} else {
				leave = !state.demo;
			}
		}
		if side_shown {
			self.view_controls(ui, bar, side, watched, video_focused);
		}
		if stop_watching && let Some(streamer) = watched {
			self.watch_request = Some(WatchRequest::Stop(streamer));
		}
		if camera_clicked && let Some(command) = state.set_call_camera(!camera) {
			self.voice_camera_status = "";
			commands.push(command);
		}
		// Each toggle reads the newest choice, so two in one frame never undo each other.
		for (clicked, deafen) in [(mute_clicked, false), (deafen_clicked, true)] {
			if clicked {
				let (muted, deafened) =
					if !deafen && call_muted && !self.voice_muted && !self.voice_deafened {
						self.queue_voice_toggle_cue(false, false);
						(false, false)
					} else {
						self.toggle_voice(deafen)
					};
				if let Some(command) = state.set_call_mute(muted, deafened) {
					commands.push(command);
				}
			}
		}
		if leave && let Some(command) = state.leave_call() {
			commands.push(command);
		}
	}

	/// The watched share that is enlarged right now.
	fn enlarged_stream(&self, state: &State) -> Option<Id> {
		match self.voice_focus {
			Some(StageFocus::Stream(user)) => state
				.voice
				.active
				.as_ref()
				.is_some_and(|call| call.watches(user))
				.then_some(user),
			_ => None,
		}
	}

	/// Room [`Self::view_controls`] needs at the right edge of a call bar.
	fn view_controls_width(&self, watched: Option<Id>, focused: bool, video_focused: bool) -> f32 {
		[watched.is_some(), focused, video_focused]
			.iter()
			.filter(|shown| **shown)
			.count() as f32
			* 44.0
	}

	/// Fullscreen, participants and stream volume for an enlarged video.
	fn view_controls(
		&mut self,
		ui: &mut egui::Ui,
		bar: egui::Rect,
		side: f32,
		watched: Option<Id>,
		video_focused: bool,
	) {
		let colors = design::palette(ui);
		let mut view = ui.new_child(
			egui::UiBuilder::new()
				.max_rect(egui::Rect::from_min_max(
					egui::pos2(bar.right() - STAGE_MARGIN - side, bar.top()),
					egui::pos2(bar.right() - STAGE_MARGIN, bar.bottom()),
				))
				.layout(egui::Layout::right_to_left(egui::Align::Center)),
		);
		view.spacing_mut().item_spacing.x = 4.0;
		if video_focused {
			let fullscreen = fullscreen_control(&mut view, STAGE_TEXT);
			if fullscreen.clicked() {
				let previous = view.input(|input| input.viewport().fullscreen.unwrap_or(false));
				self.voice_fullscreen = self
					.voice_focus
					.map(|focus| (focus, view.ctx().clone(), previous, fullscreen.id));
				self.voice_fullscreen_request = Some(true);
			}
		}
		if self.voice_focus.is_some() {
			let shown = self.voice_focus_participants;
			if control(
				&mut view,
				crate::icons::Icon::People,
				40.0,
				true,
				if shown { colors.accent } else { STAGE_TEXT },
				if shown {
					"voice-hide-participants"
				} else {
					"voice-show-participants"
				},
				if shown {
					"voice-hide-participants-detail"
				} else {
					"voice-show-participants-detail"
				},
			)
			.clicked()
			{
				self.voice_focus_participants = !shown;
			}
		}
		if watched.is_some() {
			let volume = control(
				&mut view,
				crate::icons::Icon::Speaker,
				40.0,
				true,
				if self.voice_stream_volume() == 0 {
					colors.danger
				} else {
					STAGE_TEXT
				},
				"voice-stream-audio-controls-stream-volume",
				"voice-watched-streams-audio",
			);
			egui::Popup::menu(&volume)
				.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
				.show(|ui| self.stream_audio_controls(ui));
		}
	}

	fn screen_share_control(&mut self, ui: &mut egui::Ui, state: &State) {
		let suppressed = state
			.voice
			.active
			.as_ref()
			.is_some_and(client_core::voice::Call::stage_listen_only);
		let enabled = self.screen.busy
			|| (state.demo && !suppressed)
			|| (self.screen.supported
				&& !self.screen.restarting
				&& state.voice.active.as_ref().is_some_and(|call| {
					matches!(call.phase, Phase::Connected | Phase::Waiting)
						&& state.can_stream(call.channel)
				}));
		let label = if self.screen.busy {
			"voice-stop-sharing"
		} else {
			"screen-show-share-your-screen"
		};
		let color = if self.screen.busy {
			egui::Color32::WHITE
		} else {
			STAGE_TEXT
		};
		// While sharing, the button sits on a filled accent plate like Discord's live state.
		let plate = ui.painter().add(egui::Shape::Noop);
		let response = control(
			ui,
			if self.screen.busy {
				crate::icons::Icon::StopScreenShare
			} else {
				crate::icons::Icon::ScreenShare
			},
			48.0,
			enabled,
			color,
			label,
			if enabled {
				self.screen
					.capture_status
					.unwrap_or(if self.screen.status.is_empty() {
						label
					} else {
						&*self.screen.status
					})
			} else if self.screen.restarting {
				"screen-show-previous-screen-share-is-still-closing"
			} else {
				"voice-screen-share-requirements"
			},
		);
		if self.screen.busy {
			let accent = design::palette(ui).accent;
			let fill = if response.hovered() || response.has_focus() {
				accent.gamma_multiply(1.15)
			} else {
				accent
			};
			ui.painter().set(
				plate,
				egui::Shape::rect_filled(response.rect.shrink(4.0), 8, fill),
			);
		}
		if response.clicked() {
			self.screen.launch(state);
		}
	}

	fn badge_opacity(&self) -> f32 {
		1.0 - self.voice_chrome_hidden
	}

	/// The DM call this conversation shows as a stage, if any.
	pub(super) fn dm_call_stage(&self, state: &State) -> Option<Id> {
		state
			.voice
			.active
			.as_ref()
			.filter(|call| call.guild.is_none() && Some(call.channel) == state.selected)
			.map(|call| call.channel)
	}

	/// DM call stage above the conversation, plus the incoming-call banner. `header` carries
	/// the conversation header's flags when the stage draws that header itself.
	pub(super) fn call_bar(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
		header: Option<(bool, bool, bool)>,
	) {
		let colors = design::palette(ui);
		let selected = state.selected;
		if let Some(channel) = state
			.voice
			.active
			.as_ref()
			.filter(|call| call.guild.is_none() && Some(call.channel) == selected)
			.map(|call| call.channel)
		{
			let stage = self.stage_shows_video(state, channel) || state.is_group_dm(channel);
			// The stage also carries the conversation header when it draws one.
			let height = if stage {
				(ui.available_height() * 0.74).clamp(320.0, 900.0)
			} else {
				(ui.available_height() * 0.36).clamp(240.0, 320.0)
					+ if header.is_some() { 48.0 } else { 0.0 }
			};
			// Dragging the bottom edge resizes the call; video and voice-only keep separate sizes.
			// The conversation and composer below always keep at least 160 points.
			let maximum = (ui.available_height() - 160.0).max(180.0);
			let id = if stage {
				"dm-call-video"
			} else {
				"dm-call-voice"
			};
			let saved = self.dm_call_heights[usize::from(stage)];
			let height = if saved == 0 { height } else { f32::from(saved) };
			// Only a drag changes the remembered height; a small window merely limits it.
			let resize = ui.scope_id().with(id).with("__resize");
			let shown = egui::Panel::top(id)
				.resizable(true)
				.default_size(height.min(maximum))
				.size_range(180.0..=maximum)
				.show_separator_line(false)
				.frame(egui::Frame::new().fill(design::stage_fill_color(ui)))
				.show(ui, |ui| {
					let rect = ui.max_rect();
					// The children below do not grow this Ui; claim the whole panel so its
					// background follows a resize and egui keeps the dragged size.
					ui.expand_to_include_rect(rect);
					let reveal = chrome_reveal(ui, rect, "dm-call-chrome");
					let top = rect.top() + if header.is_some() { 48.0 } else { 0.0 };
					let notices = self.stage_notices(state, channel, true);
					let error = state.voice.active.as_ref().and_then(|c| c.error);
					let bar_top = rect.bottom() - CONTROL_HEIGHT - STAGE_MARGIN - TILE_GAP;
					let notice_rect = egui::Rect::from_min_max(
						egui::pos2(rect.left() + STAGE_MARGIN, top + STAGE_MARGIN),
						egui::pos2(rect.right() - STAGE_MARGIN, bar_top),
					);
					let mut notice_ui = ui.new_child(
						egui::UiBuilder::new()
							.max_rect(notice_rect)
							.layout(egui::Layout::top_down(egui::Align::Min)),
					);
					notice_ui.set_clip_rect(notice_rect.intersect(ui.clip_rect()));
					stage_notices(&mut notice_ui, &notices);
					call_failure(&mut notice_ui, error, STAGE_TEXT);
					// Without notices the avatars may use the whole height of a shrunken panel.
					let body_top = if notices.is_empty() && error.is_none() {
						top + TILE_GAP
					} else {
						notice_ui.cursor().top() + TILE_GAP
					};
					// An enlarged video fills the whole stage under the hover chrome, like
					// Discord; the grid keeps clear of the header and the call bar.
					let body = if self.voice_focus.is_some() {
						egui::Rect::from_min_max(
							rect.min,
							egui::pos2(
								rect.right(),
								if self.voice_focus_participants {
									bar_top
								} else {
									rect.bottom()
								},
							),
						)
					} else {
						egui::Rect::from_min_max(
							egui::pos2(rect.left() + STAGE_MARGIN, body_top),
							egui::pos2(rect.right() - STAGE_MARGIN, bar_top.max(body_top)),
						)
					};
					let mut body_ui = ui.new_child(
						egui::UiBuilder::new()
							.max_rect(body)
							.layout(egui::Layout::top_down(egui::Align::Min)),
					);
					body_ui.set_clip_rect(body.intersect(ui.clip_rect()));
					self.voice_chrome_hidden = 1.0 - reveal;
					self.participant_tiles(
						&mut body_ui,
						state,
						channel,
						&stage_participants(state, channel),
						true,
					);
					self.voice_chrome_hidden = 0.0;
					if self.voice_focus.is_some() {
						chrome_shade(ui, rect, 72.0, true, reveal);
						chrome_shade(ui, rect, 96.0, false, reveal);
					}
					if let Some((selected_voice, show_members, wide_members)) = header {
						let mut header_ui = ui.new_child(
							egui::UiBuilder::new()
								.max_rect(egui::Rect::from_min_max(
									egui::pos2(rect.left() + 16.0, rect.top()),
									egui::pos2(rect.right() - 16.0, top),
								))
								.layout(egui::Layout::left_to_right(egui::Align::Center)),
						);
						// The stage is dark in every theme, so its header reads as dark.
						header_ui.visuals_mut().dark_mode = true;
						header_ui.set_opacity(reveal);
						self.channel_header_row(
							&mut header_ui,
							state,
							selected_voice,
							show_members,
							wide_members,
							commands,
						);
					}
					let bar = egui::Rect::from_min_max(
						egui::pos2(rect.left(), rect.bottom() - CONTROL_HEIGHT - STAGE_MARGIN),
						egui::pos2(rect.right(), rect.bottom() - STAGE_MARGIN),
					);
					let mut bar_ui = ui.new_child(
						egui::UiBuilder::new()
							.max_rect(bar)
							.layout(egui::Layout::left_to_right(egui::Align::Center)),
					);
					bar_ui.set_opacity(reveal);
					self.call_controls(&mut bar_ui, state, channel, commands);
				});
			if ui.ctx().drag_stopped_id() == Some(resize) {
				self.dm_call_heights[usize::from(stage)] =
					shown.response.rect.height().round() as u16;
			}
			self.apply_watch_request(state);
			self.apply_tile_profile_request(ui.ctx(), state, commands);
		}
		let existing = selected.filter(|channel| {
			state.voice.has_dm_call(*channel)
				&& state.can_view(*channel)
				&& state
					.voice
					.active
					.as_ref()
					.is_none_or(|call| call.channel != *channel)
		});
		if let Some(channel) = state.voice.incoming.or(existing) {
			let incoming = state.voice.incoming == Some(channel);
			let conversation = state.channel(channel).cloned();
			let name = state.channels.iter().find(|c| c.id == channel).map_or_else(
				|| crate::i18n::translate("switcher-kind-direct-message"),
				|c| c.name.clone(),
			);
			let unavailable = self.call_unavailable(state, channel);
			egui::Panel::top("dm-incoming")
				.show_separator_line(false)
				.frame(
					egui::Frame::new()
						.fill(colors.raised)
						.inner_margin(egui::Margin::symmetric(16, 10)),
				)
				.show(ui, |ui| {
					ui.horizontal(|ui| {
						ui.spacing_mut().item_spacing.x = 12.0;
						match conversation.as_ref() {
							Some(group) if group.kind == 3 => {
								self.avatars.show_group(ui, group, 40.0, state.demo);
							}
							Some(dm) if dm.kind == 1 && !dm.recipients.is_empty() => {
								let user = &dm.recipients[0];
								self.avatars.show(ui, user, 40.0, state.demo);
							}
							_ => {
								design::avatar(ui, &name, 40.0);
							}
						}
						ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
							ui.spacing_mut().item_spacing.x = 8.0;
							if incoming {
								let decline = round_action(
									ui,
									crate::icons::Icon::HangUp,
									colors.danger,
									!state.demo,
									"stage-decline-invite",
								);
								if decline.clicked()
									&& let Some(command) = state.decline_call()
								{
									commands.push(command);
								}
							}
							let hint = unavailable.map(call_reason);
							let answer = if incoming {
								round_action(
									ui,
									crate::icons::Icon::Phone,
									colors.positive,
									unavailable.is_none(),
									"voice-answer",
								)
							} else {
								ui.add_enabled(
									unavailable.is_none(),
									egui::Button::new(
										design::medium(
											ui,
											crate::i18n::translate("voice-call-bar-join-call"),
											13.0,
										)
										.color(egui::Color32::WHITE),
									)
									.fill(colors.positive)
									.min_size(egui::vec2(84.0, 36.0)),
								)
							}
							.on_disabled_hover_text(hint.as_deref().unwrap_or_default());
							if answer.clicked() {
								self.request_call(state, channel, false, commands);
							}
							let subtitle = if incoming {
								hint.unwrap_or_else(|| {
									crate::i18n::translate("voice-call-bar-incoming-call")
								})
							} else if !state.gateway_connected {
								crate::i18n::translate("voice-call-bar-reconnect-to-refresh-call")
							} else {
								crate::i18n::translate("voice-call-bar-call-in-progress")
							};
							ui.with_layout(
								egui::Layout::left_to_right(egui::Align::Center),
								|ui| {
									ui.vertical(|ui| {
										ui.spacing_mut().item_spacing.y = 2.0;
										ui.add(
											egui::Label::new(
												design::semibold(ui, &name, 15.0)
													.color(colors.text_strong),
											)
											.truncate(),
										);
										ui.label(
											RichText::new(subtitle).size(13.0).color(colors.muted),
										);
									});
								},
							);
						});
					});
				});
		}
	}

	/// Discord's live strip above "Voice Connected" while this device's own share is
	/// capturing: source, chosen quality and stream controls. Returns whether it drew.
	pub(super) fn voice_stream_section(&mut self, ui: &mut egui::Ui, state: &State) -> bool {
		let Some(call) = state
			.voice
			.active
			.as_ref()
			.filter(|call| call.phase != Phase::Failed)
		else {
			return false;
		};
		if !self.screen.sharing
			|| !self.screen.busy
			|| self.screen.context != Some((state.generation, call.channel, call.request))
		{
			return false;
		}
		let Some(share) = self.screen.started.clone() else {
			return false;
		};
		let colors = design::palette(ui);
		let title = share
			.title
			.unwrap_or_else(|| crate::i18n::translate("voice-your-screen"));
		let quality = if self.screen.privacy_paused {
			crate::i18n::translate("screen-private-paused")
		} else {
			format!("{}p {}FPS", share.height, share.fps)
		};
		let mut stop = false;
		let mut edit_settings = false;
		egui::Frame::new()
			.inner_margin(egui::Margin::same(8))
			.show(ui, |ui| {
				ui.set_width(ui.available_width());
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing.x = 10.0;
					let (tile, _) =
						ui.allocate_exact_size(egui::Vec2::splat(40.0), egui::Sense::hover());
					ui.painter().rect_filled(tile, 8, colors.base);
					crate::icons::paint(
						ui.painter(),
						crate::icons::Icon::ScreenShare,
						tile.shrink(10.0),
						colors.text_strong,
					);
					ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
						stop = crate::icons::button(
							ui,
							crate::icons::Icon::StopScreenShare,
							32.0,
							"voice-stop-streaming",
						)
						.clicked();
						edit_settings = ui
							.add_enabled_ui(!self.screen.applying_settings(), |ui| {
								crate::icons::button(
									ui,
									crate::icons::Icon::Gear,
									32.0,
									&crate::i18n::translate(if self.screen.privacy_paused {
										"screen-private-resume"
									} else {
										"screen-live-stream-settings"
									}),
								)
							})
							.inner
							.clicked();
						ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
							ui.vertical(|ui| {
								ui.spacing_mut().item_spacing.y = 0.0;
								ui.add(
									egui::Label::new(
										design::semibold(ui, title, 15.0).color(colors.text_strong),
									)
									.truncate()
									.selectable(false),
								);
								ui.add(
									egui::Label::new(
										RichText::new(quality).size(12.0).color(colors.accent),
									)
									.truncate()
									.selectable(false),
								);
							});
						});
					});
				});
			});
		if stop {
			self.screen.launch(state);
		} else if edit_settings {
			self.screen.edit_settings();
		}
		true
	}

	/// Call details drawn inside the account card while connected: Discord's "Voice
	/// Connected" header, then a row of quick actions above the identity row.
	pub(super) fn voice_card_section(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		let Some(call) = state.voice.active.as_ref() else {
			return;
		};
		let colors = design::palette(ui);
		let phase = call.phase;
		let channel_id = call.channel;
		let guild_id = call.guild;
		let camera = call.camera;
		let suppressed = call.stage_listen_only();
		let connected = matches!(phase, Phase::Connected | Phase::Waiting);
		let error = call.error;
		let reconnecting = call.reconnecting;
		let reconnecting_title =
			reconnecting.map(|_| crate::i18n::translate("voice-voice-card-section-reconnecting"));
		let channel = state.channel(call.channel).map_or_else(
			|| crate::i18n::translate("switcher-kind-direct-message"),
			|c| c.name.clone(),
		);
		let guild = call
			.guild
			.and_then(|id| state.guild(id))
			.map(|g| g.name.clone());
		let detail = match guild {
			Some(guild) => format!("{channel} / {guild}"),
			None => channel,
		};
		let tooltip = [
			Some(detail.clone()),
			elapsed_tooltip(call),
			Some(crate::i18n::translate("voice-switch-to-this-channel")),
		]
		.into_iter()
		.flatten()
		.collect::<Vec<_>>()
		.join("\n");
		// First, so a long name never cuts the time off.
		let detail = match elapsed_label(call) {
			Some(elapsed) => format!("{elapsed} · {detail}"),
			None => detail,
		};
		let title = if state.demo && phase != Phase::Failed {
			"voice-panel-preview"
		} else if phase == Phase::Failed {
			"voice-panel-call-failed"
		} else if connected {
			"voice-panel-connected"
		} else if let Some(title) = &reconnecting_title {
			title.as_str()
		} else {
			"voice-panel-connecting"
		};
		let color = if phase == Phase::Failed {
			colors.danger
		} else if connected || state.demo {
			colors.positive
		} else {
			colors.warning
		};
		egui::Frame::new()
			.inner_margin(egui::Margin {
				left: 8,
				right: 8,
				top: 8,
				bottom: 8,
			})
			.show(ui, |ui| {
				ui.set_width(ui.available_width());
				ui.spacing_mut().item_spacing.y = 8.0;
				if self.voice_microphone_unavailable {
					ui.label(
						RichText::new(crate::i18n::translate(
							"voice-voice-card-section-microphone-unavailable-a-still-connected-choose-another-input-in-audio",
						))
						.size(12.0)
						.color(colors.warning),
					);
				}
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing.x = 10.0;
					// Square status tile like Discord's, tinted with the connection colour.
					let sense = if connected { egui::Sense::click() } else { egui::Sense::hover() };
					let (tile, connection) = ui.allocate_exact_size(egui::Vec2::splat(40.0), sense);
					let highlighted = connected && (connection.hovered() || connection.has_focus());
					ui.painter().rect_filled(tile, 8, if highlighted { colors.hover } else { colors.base });
					crate::icons::paint(
						ui.painter(),
						crate::icons::Icon::InCall,
						tile.shrink(10.0),
						color,
					);
					if connected {
						connection.widget_info(|| egui::WidgetInfo::labeled(
							egui::Role::Button,
							true,
							crate::i18n::translate("voice-connection-title"),
						));
						self.voice_latency.popup(connection.on_hover_cursor(egui::CursorIcon::PointingHand));
					}
					ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
						ui.spacing_mut().item_spacing.x = 2.0;
						let label = crate::i18n::translate(if phase == Phase::Failed {
							"voice-voice-card-section-dismiss-call"
						} else {
							"voice-voice-card-section-disconnect"
						});
						// The only hang-up button that stays on screen, so it stands out.
						let leave = red_action(
							ui,
							egui::Vec2::splat(40.0),
							crate::icons::Icon::HangUp,
							!state.demo,
							&label,
						)
						.on_hover_text(&label);
						if leave.clicked()
							&& let Some(command) = state.leave_call()
						{
							commands.push(command);
						}
						ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
							ui.vertical(|ui| {
								ui.spacing_mut().item_spacing.y = 0.0;
								ui.add(
									egui::Label::new(
										design::semibold(
											ui,
											crate::i18n::translate_if_key(title),
											15.0,
										)
										.color(color),
									)
									.truncate()
									.selectable(false),
								);
								let response = ui.add(
								    egui::Label::new(
        								RichText::new(detail).size(12.0).color(colors.muted),
    								)
  									.truncate()
										.show_tooltip_when_elided(false)
										.selectable(false)
										.sense(egui::Sense::click()),
								);

								if response.clicked() {
    								self.guild = guild_id;

    								if state.selected != Some(channel_id)
        								&& let Some(command) = state.select(channel_id)
    								{
        								commands.push(command);
    								}

    									self.navigation_channel = Some(channel_id);
								}

								response
										.on_hover_cursor(egui::CursorIcon::PointingHand)
									.on_hover_text(tooltip);
							});
						});
					});
				});
				call_failure(ui, error, colors.text_strong);
				if let Some((attempt, reason)) = reconnecting {
					ui.add(
						egui::Label::new(
							RichText::new(reconnect_detail(reason, attempt))
								.size(12.0)
								.color(colors.muted),
						)
						.wrap()
						.selectable(true),
					);
				}
				let controls = self.controls_enabled(state);
				let can_camera = self.voice_camera_available
					&& state.can_camera(channel_id)
					&& matches!(phase, Phase::Connected | Phase::Waiting);
				let can_share = self.screen.busy
					|| (state.demo && !suppressed)
					|| (self.screen.supported
						&& !self.screen.restarting
						&& matches!(phase, Phase::Connected | Phase::Waiting)
						&& state.can_stream(channel_id));
				let processing = !state.demo && self.voice_available;
				let mut camera_clicked = false;
				let mut share_clicked = false;
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing.x = 8.0;
					let width = ((ui.available_width() - 3.0 * 8.0 - 24.0) / 3.0).max(24.0);
					camera_clicked = card_action(
						ui,
						width,
						if camera {
							crate::icons::Icon::Video
						} else {
							crate::icons::Icon::VideoSlash
						},
						controls && (camera || can_camera),
						camera,
						if camera {
							"voice-turn-off-camera"
						} else {
							"voice-turn-on-camera"
						},
						if camera {
							"voice-stop-sharing-camera"
						} else if state.demo {
							"voice-camera-off-in-preview"
						} else if !self.voice_camera_available {
							"voice-camera-requires-h264"
						} else if !state.can_camera(channel_id) {
							"voice-camera-unavailable-permissions"
						} else {
							"voice-share-selected-camera"
						},
					)
					.clicked();
					let camera_settings = crate::icons::button(
						ui,
						crate::icons::Icon::ChevronDown,
						24.0,
						&crate::i18n::translate("voice-voice-card-section-camera-settings"),
					);
					self.camera_settings_popup(&camera_settings, state.demo);
					share_clicked = card_action(
						ui,
						width,
						if self.screen.busy {
							crate::icons::Icon::StopScreenShare
						} else {
							crate::icons::Icon::ScreenShare
						},
						can_share,
						self.screen.busy,
						if self.screen.busy {
							"voice-stop-sharing"
						} else {
							"screen-show-share-your-screen"
						},
						if can_share {
							if let Some(status) = self.screen.capture_status {
								status
							} else if self.screen.busy {
								"voice-stop-sharing-your-screen"
							} else {
								"voice-share-a-screen-or-window"
							}
						} else if self.screen.restarting {
							"screen-show-previous-screen-share-is-still-closing"
						} else {
							"voice-screen-share-requirements"
						},
					)
					.clicked();
					if card_action(
						ui,
						width,
						crate::icons::Icon::Soundboard,
						processing,
						self.voice_processing.effective().suppression != NoiseSuppression::Off,
						if self.voice_processing.effective().suppression != NoiseSuppression::Off {
							"voice-turn-off-noise-suppression"
						} else {
							"voice-turn-on-noise-suppression"
						},
						if processing {
							"voice-noise-suppression-detail"
						} else {
							"voice-noise-suppression-unavailable"
						},
					)
					.clicked()
					{
						let enabled =
							self.voice_processing.effective().suppression != NoiseSuppression::Off;
						self.voice_processing.edit().suppression = if enabled {
							NoiseSuppression::Off
						} else {
							NoiseSuppression::default()
						};
					}
				});
				if camera_clicked && let Some(command) = state.set_call_camera(!camera) {
					self.voice_camera_status = "";
					commands.push(command);
				}
				if share_clicked {
					self.screen.launch(state);
				}
			});
		if connected && ui.is_rect_visible(ui.max_rect()) {
			ui.ctx()
				.request_repaint_after(std::time::Duration::from_secs(1));
		}
	}

	/// Mic or headphones toggle followed by Discord's small chevron opening voice settings.
	pub(super) fn mute_toggle_with_settings(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
		deafen: bool,
	) {
		let chevron = crate::icons::button(
			ui,
			crate::icons::Icon::ChevronDown,
			20.0,
			&crate::i18n::translate_if_key(if deafen {
				"voice-mute-toggle-with-settings-output-settings"
			} else {
				"voice-mute-toggle-with-settings-input-settings"
			}),
		);
		self.voice_settings_popup(&chevron, state.demo, state.voice.active.is_some(), !deafen);
		self.mute_toggle(ui, state, commands, deafen, 32.0);
	}
}

/// Quick action in the in-call account card: filled cell, accent glyph while the feature is on.
fn card_action(
	ui: &mut egui::Ui,
	width: f32,
	icon: crate::icons::Icon,
	enabled: bool,
	active: bool,
	label: &str,
	hint: &str,
) -> egui::Response {
	let label = crate::i18n::translate_if_key(label);
	let hint = crate::i18n::translate_if_key(hint);
	let colors = design::palette(ui);
	let (rect, response) = ui.allocate_exact_size(
		egui::vec2(width, 40.0),
		if enabled {
			egui::Sense::click()
		} else {
			egui::Sense::hover()
		},
	);
	let fill = if enabled && (response.hovered() || response.has_focus()) {
		colors.selected
	} else {
		colors.hover
	};
	ui.painter().rect_filled(rect, 8, fill);
	let color = if !enabled {
		colors.muted.gamma_multiply(0.5)
	} else if active {
		colors.accent
	} else {
		colors.text_strong
	};
	crate::icons::paint(
		ui.painter(),
		icon,
		egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(20.0)),
		color,
	);
	response
		.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, active, &label));
	response.on_hover_text(hint)
}

/// Discord's call stage is theme-tinted and translucent; pills and tiles sit on it in fixed greys.
/// Stage fill comes from [`design::stage_fill_color`]: the applied theme's chat
/// colour darkened to stay dark, at 75% opacity, so the backdrop shows through.
const TILE_FILL: egui::Color32 = egui::Color32::from_rgb(0x2b, 0x2d, 0x31);
const PILL_FILL: egui::Color32 = egui::Color32::from_rgb(0x1e, 0x1f, 0x22);
const STAGE_TEXT: egui::Color32 = design::STAGE_TEXT;
const STAGE_MUTED: egui::Color32 = design::STAGE_MUTED;
const STAGE_MARGIN: f32 = 16.0;
const TILE_GAP: f32 = 8.0;
/// Narrowest tile of a call. More people than fit at this width scroll.
const CROWD_TILE: f32 = 156.0;
/// Frameless DM tile height and the horizontal room beside each avatar for its name.
const FRAMELESS_HEIGHT: f32 = 132.0;
const FRAMELESS_MARGIN: f32 = 20.0;
/// Below these, the enlarged view hides its participant strip instead of overlapping it.
const MIN_STRIP: f32 = 64.0;
const MIN_FOCUS: f32 = 80.0;
/// Height shared by every control, pill and the hang-up button in the call bar.
const CONTROL_HEIGHT: f32 = 48.0;
const HANG_UP: f32 = 64.0;
const BAR_GAP: f32 = 12.0;

/// Green ring like Discord's speaking indicator; the accessible label still names the state.
/// Which stage tile is enlarged; cleared automatically when it stops showing video.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageFocus {
	LocalScreen,
	Stream(Id),
	Participant(Id),
}

enum Tile<'a> {
	LocalScreen,
	Stream(Id),
	Participant(&'a RosterEntry),
}
impl Tile<'_> {
	fn focus(&self) -> StageFocus {
		match self {
			Self::LocalScreen => StageFocus::LocalScreen,
			Self::Stream(streamer) => StageFocus::Stream(*streamer),
			Self::Participant(entry) => StageFocus::Participant(entry.participant.user),
		}
	}
	/// Stable interaction identity, so a tile keeps its hover while the layout changes.
	fn key(&self) -> (u8, u64) {
		match self.focus() {
			StageFocus::LocalScreen => (0, 0),
			StageFocus::Stream(user) => (1, user.0),
			StageFocus::Participant(user) => (2, user.0),
		}
	}
}

/// Avatar diameter for a stage tile, never larger than the tile itself.
fn tile_avatar(size: egui::Vec2, frameless: bool) -> f32 {
	let avatar = if size.y < 132.0 {
		(size.y * 0.5).clamp(28.0, 48.0)
	} else if frameless {
		(size.y * 0.58).clamp(56.0, 112.0)
	} else {
		(size.y * 0.42).clamp(48.0, 128.0)
	};
	avatar.min(size.x - 8.0).min(size.y - 8.0).max(12.0)
}

/// Frameless DM avatars: Discord-tight columns (avatar plus a small name margin), wrapping
/// and shrinking so every row stays inside `area`.
fn frameless_fit(count: usize, area: egui::Vec2) -> (usize, egui::Vec2) {
	let count = count.max(1);
	let mut height = area.y.min(FRAMELESS_HEIGHT);
	loop {
		let width = tile_avatar(egui::vec2(f32::INFINITY, height), true) + FRAMELESS_MARGIN;
		let columns = (((area.x + TILE_GAP) / (width + TILE_GAP)).floor() as usize).clamp(1, count);
		let rows = count.div_ceil(columns);
		let needed = height * rows as f32 + TILE_GAP * (rows as f32 - 1.0);
		if needed <= area.y || height <= 24.0 {
			let fitted = ((area.y - TILE_GAP * (rows as f32 - 1.0)) / rows as f32).min(height);
			return (columns, egui::vec2(width.min(area.x), fitted));
		}
		height = (height - 8.0).max(24.0);
	}
}

/// Column count and tile size that make the tiles largest inside `area`, at 16:9.
fn best_fit(count: usize, area: egui::Vec2, cap: f32) -> (usize, egui::Vec2) {
	let mut best = (1, egui::Vec2::ZERO);
	for columns in 1..=count.max(1) {
		let rows = count.div_ceil(columns);
		let width = (area.x - TILE_GAP * (columns - 1) as f32) / columns as f32;
		let height = (area.y - TILE_GAP * (rows - 1) as f32) / rows as f32;
		if width <= 0.0 || height <= 0.0 {
			continue;
		}
		let width = width.min(height * 16.0 / 9.0).min(cap);
		// Prefer side-by-side tiles when the size cap makes multiple layouts tie.
		if width >= best.1.x {
			best = (columns, egui::vec2(width, width * 9.0 / 16.0));
		}
	}
	if best.1.x <= 0.0 {
		best = (count.max(1), egui::Vec2::ZERO);
	}
	best
}

/// The largest centred rectangle of the image's aspect ratio inside `rect`.
fn fit_rect(rect: egui::Rect, image: egui::Vec2) -> egui::Rect {
	if image.x <= 0.0 || image.y <= 0.0 {
		return rect;
	}
	let size = image * (rect.width() / image.x).min(rect.height() / image.y);
	egui::Rect::from_center_size(rect.center(), size)
}

/// Fit the whole camera image, preserving the local preview's mirror.
fn fit_camera(
	ui: &mut egui::Ui,
	rect: egui::Rect,
	id: egui::TextureId,
	image: egui::Vec2,
	mirror: bool,
) {
	if image.x <= 0.0 || image.y <= 0.0 {
		return;
	}
	let rect = fit_rect(rect, image);
	let mut uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
	if mirror {
		std::mem::swap(&mut uv.min.x, &mut uv.max.x);
	}
	egui::Image::from_texture((id, rect.size()))
		.uv(uv)
		.corner_radius(8)
		.paint_at(ui, rect);
}

/// Bottom-left translucent name plate, optionally with the mute glyph.
fn name_badge(
	ui: &mut egui::Ui,
	rect: egui::Rect,
	name: &str,
	icon: Option<crate::icons::Icon>,
	opacity: f32,
) {
	if opacity <= 0.0 {
		return;
	}
	let mut painter = ui.painter().clone();
	painter.multiply_opacity(opacity);
	let font = egui::FontId::new(13.0, design::medium_family(ui.ctx()));
	let icon_width = if icon.is_some() { 20.0 } else { 0.0 };
	// One line, truncated with an ellipsis; the tile hover text carries the full name.
	let mut job = egui::text::LayoutJob::simple_singleline(name.to_owned(), font, STAGE_TEXT);
	job.wrap.max_width = (rect.width() * 0.6 - icon_width).max(20.0);
	job.wrap.max_rows = 1;
	job.wrap.break_anywhere = true;
	let galley = ui.painter().layout_job(job);
	let badge = egui::Rect::from_min_size(
		rect.left_bottom() + egui::vec2(8.0, -8.0 - 24.0),
		egui::vec2(galley.size().x + 16.0 + icon_width, 24.0),
	);
	painter.rect_filled(badge, 6, egui::Color32::from_black_alpha(160));
	painter.galley(
		egui::pos2(badge.left() + 8.0, badge.center().y - galley.size().y * 0.5),
		galley,
		STAGE_TEXT,
	);
	if let Some(icon) = icon {
		crate::icons::paint(
			&painter,
			icon,
			egui::Rect::from_center_size(
				egui::pos2(badge.right() - 14.0, badge.center().y),
				egui::Vec2::splat(14.0),
			),
			design::palette(ui).danger,
		);
	}
}

/// Call chrome fades in while the pointer is over the stage or one of its menus is open.
fn chrome_reveal(ui: &egui::Ui, stage: egui::Rect, id: &str) -> f32 {
	let shown = ui.rect_contains_pointer(stage) || egui::Popup::is_any_open(ui.ctx());
	ui.ctx().animate_bool_with_time(
		egui::Id::unique(id),
		shown,
		crate::motion::time(ui.ctx(), 0.15),
	)
}

/// A dark gradient behind the header (`top`) or the call bar over an enlarged video.
fn chrome_shade(ui: &egui::Ui, stage: egui::Rect, height: f32, top: bool, reveal: f32) {
	if reveal <= 0.0 {
		return;
	}
	let dark = egui::Color32::from_black_alpha((170.0 * reveal) as u8);
	let rect = if top {
		egui::Rect::from_min_size(stage.min, egui::vec2(stage.width(), height))
	} else {
		egui::Rect::from_min_max(egui::pos2(stage.left(), stage.bottom() - height), stage.max)
	};
	let (start, end) = if top {
		(dark, egui::Color32::TRANSPARENT)
	} else {
		(egui::Color32::TRANSPARENT, dark)
	};
	let mut mesh = egui::Mesh::default();
	mesh.colored_vertex(rect.left_top(), start);
	mesh.colored_vertex(rect.right_top(), start);
	mesh.colored_vertex(rect.left_bottom(), end);
	mesh.colored_vertex(rect.right_bottom(), end);
	mesh.add_triangle(0, 1, 2);
	mesh.add_triangle(1, 2, 3);
	ui.painter().add(mesh);
}

/// Discord's ringing seat: a grey ring breathing outward from the avatar.
fn ringing_pulse(ui: &egui::Ui, avatar: egui::Rect) {
	const PERIOD: f64 = 1.6;
	let phase = (ui.input(|input| input.time) % PERIOD / PERIOD) as f32;
	ui.painter().circle_stroke(
		avatar.center(),
		avatar.width() * 0.5 + 4.0 + phase * 14.0,
		egui::Stroke::new(3.0, STAGE_MUTED.gamma_multiply(0.9 * (1.0 - phase))),
	);
	// The pulse only needs a smooth 30 fps while someone is being rung.
	ui.ctx()
		.request_repaint_after(std::time::Duration::from_millis(33));
}

fn speaking_avatar(ui: &egui::Ui, avatar: &egui::Response, name: &str) {
	let colors = design::palette(ui);
	// Inset the centered stroke so the ring stays inside the avatar.
	ui.painter().circle_stroke(
		avatar.rect.center(),
		avatar.rect.width() * 0.5 - 1.5,
		egui::Stroke::new(3.0, colors.positive),
	);
	let label = crate::i18n::translate_args("voice-user-speaking", &[("name", name)]);
	// Callers own the avatar's tooltip; a second one here would stack under it.
	avatar.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &label));
}

/// Why media dropped and how far the automatic rejoin is; transport advice to rejoin by
/// hand does not apply while the client is already doing it.
fn reconnect_detail(reason: &str, attempt: u8) -> String {
	crate::i18n::translate_args(
		"voice-voice-card-section-reconnect-attempt",
		&[
			("reason", reason.trim_end_matches("; rejoin the call")),
			("attempt", &attempt.to_string()),
			(
				"total",
				&client_core::voice::MAX_REJOIN_ATTEMPTS.to_string(),
			),
		],
	)
}

fn call_failure(ui: &mut egui::Ui, error: Option<&str>, color: egui::Color32) {
	let Some(error) = error else { return };
	ui.horizontal_top(|ui| {
		ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
			if crate::icons::button(
				ui,
				crate::icons::Icon::Copy,
				28.0,
				&crate::i18n::translate("voice-call-failure-copy-failure-reason"),
			)
			.clicked()
			{
				ui.ctx()
					.copy_text(format!("Serein call failed\nReason: {error}"));
			}
			ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
				ui.add(
					egui::Label::new(RichText::new(call_reason(error)).size(12.0).color(color))
						.wrap()
						.selectable(true),
				);
			});
		});
	});
}

fn stage_notices(ui: &mut egui::Ui, notices: &[(String, bool)]) {
	ui.spacing_mut().item_spacing.y = 2.0;
	for (text, strong) in notices {
		ui.add(
			egui::Label::new(
				RichText::new(text)
					.size(if *strong { 13.0 } else { 12.0 })
					.color(if *strong { STAGE_TEXT } else { STAGE_MUTED }),
			)
			.truncate()
			.selectable(false),
		);
	}
	if !notices.is_empty() {
		ui.add_space(6.0);
	}
	ui.spacing_mut().item_spacing.y = 8.0;
}

/// Why the last Stage action failed.
fn stage_failure(ui: &mut egui::Ui, state: &State) {
	let Some(error) = state.voice.stage_error else {
		return;
	};
	let danger = design::palette(ui).danger;
	egui::Frame::new()
		.fill(danger.gamma_multiply(0.18))
		.stroke(egui::Stroke::new(1.0, danger.gamma_multiply(0.5)))
		.corner_radius(8)
		.inner_margin(egui::Margin::symmetric(12, 8))
		.show(ui, |ui| {
			ui.label(RichText::new(error).color(STAGE_TEXT).size(13.0));
		});
	ui.add_space(8.0);
}

/// Heading of one part of a stage; clicking it folds the part away. Returns whether it is open.
fn stage_section(
	ui: &mut egui::Ui,
	id: impl std::hash::Hash + std::fmt::Debug,
	icon: crate::icons::Icon,
	title: &str,
) -> bool {
	let id = egui::Id::unique(("stage-section", id));
	let closed = ui.data(|data| data.get_temp::<bool>(id).unwrap_or(false));
	let (rect, response) =
		ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::click());
	let hot = response.hovered() || response.has_focus();
	let color = if hot {
		egui::Color32::WHITE
	} else {
		STAGE_TEXT
	};
	let glyph = |x: f32, size: f32| {
		egui::Rect::from_center_size(egui::pos2(x, rect.center().y), egui::Vec2::splat(size))
	};
	crate::icons::paint(
		ui.painter(),
		icon,
		glyph(rect.left() + 9.0, 18.0),
		STAGE_MUTED,
	);
	ui.painter().text(
		egui::pos2(rect.left() + 26.0, rect.center().y),
		egui::Align2::LEFT_CENTER,
		title,
		egui::FontId::new(14.0, design::semibold_family(ui.ctx())),
		color,
	);
	crate::icons::paint(
		ui.painter(),
		if closed {
			crate::icons::Icon::ChevronRight
		} else {
			crate::icons::Icon::ChevronDown
		},
		glyph(rect.right() - 11.0, 16.0),
		if hot { color } else { STAGE_MUTED },
	);
	response.widget_info(|| {
		egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), !closed, title)
	});
	if response.clicked() {
		ui.data_mut(|data| data.insert_temp(id, !closed));
	}
	response.on_hover_cursor(egui::CursorIcon::PointingHand);
	!closed
}

/// Text button on the dark stage, in the call controls' own colours in every theme.
fn stage_button(ui: &mut egui::Ui, key: &str, fill: Option<egui::Color32>, enabled: bool) -> bool {
	ui.add_enabled(
		enabled,
		egui::Button::new(design::medium(ui, crate::i18n::translate(key), 13.0).color(
			if fill.is_some() {
				egui::Color32::WHITE
			} else {
				STAGE_TEXT
			},
		))
		.fill(fill.unwrap_or(TILE_FILL))
		.stroke(egui::Stroke::NONE)
		.corner_radius(8)
		.min_size(egui::vec2(0.0, 32.0)),
	)
	.clicked()
}

/// Rounded dark group holding several call controls. Every pill is exactly `CONTROL_HEIGHT`
/// tall and `width` wide so the groups and the hang-up button share one baseline.
fn pill<R>(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
	let (rect, _) = ui.allocate_exact_size(egui::vec2(width, CONTROL_HEIGHT), egui::Sense::hover());
	ui.painter().rect_filled(rect, 12, PILL_FILL);
	ui.painter().rect_stroke(
		rect,
		12,
		egui::Stroke::new(1.0, PILL_FILL.blend(egui::Color32::from_white_alpha(18))),
		egui::StrokeKind::Inside,
	);
	let mut inner = ui.new_child(
		egui::UiBuilder::new()
			.max_rect(rect)
			.layout(egui::Layout::left_to_right(egui::Align::Center)),
	);
	inner.spacing_mut().item_spacing.x = 0.0;
	add(&mut inner)
}

/// One control inside a pill; disabled controls stay visible but inert, like Discord's.
fn control(
	ui: &mut egui::Ui,
	icon: crate::icons::Icon,
	width: f32,
	enabled: bool,
	color: egui::Color32,
	label: &str,
	hint: &str,
) -> egui::Response {
	let label = crate::i18n::translate_if_key(label);
	let hint = crate::i18n::translate_if_key(hint);
	let (rect, response) = ui.allocate_exact_size(
		egui::vec2(width, CONTROL_HEIGHT),
		if enabled {
			egui::Sense::click()
		} else {
			egui::Sense::hover()
		},
	);
	paint_control(ui, rect, &response, icon, width, enabled, color);
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
	response.on_hover_text(hint)
}

/// Like [`control`], with an explicit action ID so swapping controls in a slot mid-press
/// cannot fire the replacement action on pointer release.
fn stage_control(
	ui: &mut egui::Ui,
	id_salt: impl std::hash::Hash + std::fmt::Debug,
	icon: crate::icons::Icon,
	width: f32,
	enabled: bool,
	color: egui::Color32,
	label: &str,
) -> egui::Response {
	let label = crate::i18n::translate_if_key(label);
	let (_, rect) = ui.allocate_space(egui::vec2(width, CONTROL_HEIGHT));
	let response = ui.interact(
		rect,
		ui.scope_id().with(("stage-control", id_salt)),
		if enabled {
			egui::Sense::click()
		} else {
			egui::Sense::hover()
		},
	);
	paint_control(ui, rect, &response, icon, width, enabled, color);
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
	response.on_hover_text(label)
}

fn paint_control(
	ui: &egui::Ui,
	rect: egui::Rect,
	response: &egui::Response,
	icon: crate::icons::Icon,
	width: f32,
	enabled: bool,
	color: egui::Color32,
) {
	if enabled && (response.hovered() || response.has_focus()) {
		ui.painter()
			.rect_filled(rect.shrink(4.0), 8, egui::Color32::from_white_alpha(28));
	}
	let size = if width < 40.0 { 14.0 } else { 22.0 };
	crate::icons::paint(
		ui.painter(),
		icon,
		egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(size)),
		if enabled {
			color
		} else {
			STAGE_MUTED.gamma_multiply(0.45)
		},
	);
}

fn fullscreen_control(ui: &mut egui::Ui, color: egui::Color32) -> egui::Response {
	let (rect, response) =
		ui.allocate_exact_size(egui::vec2(48.0, CONTROL_HEIGHT), egui::Sense::click());
	if response.hovered() || response.has_focus() {
		ui.painter()
			.rect_filled(rect.shrink(4.0), 8, egui::Color32::from_white_alpha(28));
	}
	crate::icons::paint(
		ui.painter(),
		crate::icons::Icon::Fullscreen,
		egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(22.0)),
		color,
	);
	response.widget_info(|| {
		egui::WidgetInfo::labeled(
			egui::Role::Button,
			true,
			crate::i18n::translate("voice-fullscreen"),
		)
	});
	response.on_hover_text(crate::i18n::translate("voice-view-fullscreen"))
}

/// Filled red button that ends something: hangs up a call or stops watching a stream.
fn red_action(
	ui: &mut egui::Ui,
	size: egui::Vec2,
	icon: crate::icons::Icon,
	enabled: bool,
	label: &str,
) -> egui::Response {
	let danger = design::palette(ui).danger;
	let (rect, response) = ui.allocate_exact_size(
		size,
		if enabled {
			egui::Sense::click()
		} else {
			egui::Sense::hover()
		},
	);
	let fill = if !enabled {
		danger.gamma_multiply(0.45)
	} else if response.hovered() || response.has_focus() {
		danger.gamma_multiply(0.85)
	} else {
		danger
	};
	ui.painter().rect_filled(rect, size.y * 0.25, fill);
	crate::icons::paint(
		ui.painter(),
		icon,
		egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(22.0)),
		egui::Color32::WHITE,
	);
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
	response
}

/// Circular filled action (answer/decline) used by the incoming-call banner.
fn round_action(
	ui: &mut egui::Ui,
	icon: crate::icons::Icon,
	fill: egui::Color32,
	enabled: bool,
	label: &str,
) -> egui::Response {
	let label = crate::i18n::translate_if_key(label);
	let (rect, response) = ui.allocate_exact_size(
		egui::Vec2::splat(40.0),
		if enabled {
			egui::Sense::click()
		} else {
			egui::Sense::hover()
		},
	);
	let fill = if !enabled {
		fill.gamma_multiply(0.45)
	} else if response.hovered() || response.has_focus() {
		fill.gamma_multiply(0.85)
	} else {
		fill
	};
	ui.painter().circle_filled(rect.center(), 20.0, fill);
	crate::icons::paint(
		ui.painter(),
		icon,
		egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(20.0)),
		egui::Color32::WHITE,
	);
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
	response.on_hover_text(label)
}

/// Resolve the display name and user for a roster entry from the entry, member list or self.
/// Include the local call participant before its gateway roster update arrives.
fn stage_participants(state: &State, channel: Id) -> Vec<RosterEntry> {
	let call = state
		.voice
		.active
		.as_ref()
		.filter(|call| call.channel == channel);
	let mut entries: Vec<_> = if let Some(call) = call.filter(|call| call.guild.is_none()) {
		call.participants
			.iter()
			.map(|participant| RosterEntry {
				guild: Id(0),
				channel,
				participant: *participant,
				member: None,
			})
			.collect()
	} else {
		state
			.voice
			.roster
			.iter()
			.filter(|entry| entry.channel == channel)
			.cloned()
			.collect()
	};
	if call.is_some_and(|call| call.guild.is_none() && call.phase != Phase::Failed)
		&& let Some(conversation) = state.channel(channel)
	{
		for user in conversation
			.recipients
			.iter()
			.take(client_core::voice::MAX_PARTICIPANTS - 1)
		{
			if state.voice.ringing(channel).contains(&user.id)
				&& entries.len() < client_core::voice::MAX_PARTICIPANTS
				&& !entries
					.iter()
					.any(|entry| entry.participant.user == user.id)
			{
				entries.push(RosterEntry {
					guild: Id(0),
					channel,
					member: None,
					participant: Participant {
						user: user.id,
						muted: false,
						deafened: false,
						server_muted: false,
						server_deafened: false,
						video: false,
						streaming: false,
						suppressed: false,
						request_to_speak: false,
					},
				});
			}
		}
	}
	if let Some(call) = call.filter(|call| call.phase != Phase::Failed)
		&& let Some(user) = &state.user
	{
		if let Some(index) = entries
			.iter()
			.position(|entry| entry.participant.user == user.id)
		{
			entries.swap(0, index);
		} else {
			entries.insert(
				0,
				RosterEntry {
					guild: call.guild.unwrap_or(Id(0)),
					channel,
					participant: Participant {
						user: user.id,
						muted: call.muted,
						deafened: call.deafened,
						server_muted: call.server_muted,
						server_deafened: call.server_deafened,
						video: call.camera,
						streaming: false,
						suppressed: call.suppressed,
						request_to_speak: call.request_to_speak,
					},
					member: None,
				},
			);
		}
	}
	entries
}

/// The local participant follows this device's toggles at once instead of waiting for the
/// gateway echo, so a deafen shows the deafened glyph immediately (and in the offline preview).
pub(super) fn shown_participant(state: &State, entry: &RosterEntry) -> Participant {
	let mut participant = entry.participant;
	if let Some(call) = state
		.voice
		.active
		.as_ref()
		.filter(|call| call.channel == entry.channel && call.phase != Phase::Failed)
		&& state
			.user
			.as_ref()
			.is_some_and(|own| own.id == participant.user)
	{
		participant.deafened = call.deafened;
		participant.muted = call.self_muted();
		participant.server_muted |= call.server_muted;
		participant.server_deafened |= call.server_deafened;
		participant.suppressed = call.suppressed;
		participant.request_to_speak = call.request_to_speak;
	}
	participant
}

fn inactive_recipient(state: &State, channel: Id, user: Id) -> bool {
	state.voice.active.as_ref().is_some_and(|call| {
		call.channel == channel
			&& call.guild.is_none()
			&& state.user.as_ref().is_some_and(|own| own.id != user)
			&& !call
				.participants
				.iter()
				.any(|participant| participant.user == user)
	})
}

pub(crate) fn resolve_member<'a>(
	state: &'a State,
	entry: &'a RosterEntry,
) -> (Option<&'a model::User>, Option<&'a str>) {
	resolve_member_with(state, roster_member(state, entry), entry)
}

/// The participant's guild member, from the roster entry or the loaded member list.
fn roster_member<'a>(state: &'a State, entry: &'a RosterEntry) -> Option<&'a model::Member> {
	entry.member.as_ref().or_else(|| {
		state
			.members
			.as_ref()
			.filter(|list| list.guild == Some(entry.guild))
			.and_then(|list| {
				list.slots
					.iter()
					.flatten()
					.filter_map(|slot| match slot {
						model::MemberSlot::Person(m) => Some(m),
						_ => None,
					})
					.find(|m| m.user.id == entry.participant.user)
			})
	})
}

/// A resolved name, or a stand-in while the member is not loaded.
pub(crate) fn participant_name(name: Option<&str>) -> std::borrow::Cow<'_, str> {
	name.map_or_else(
		|| crate::i18n::translate("voice-participant").into(),
		Into::into,
	)
}

/// [`resolve_member`] with the member already resolved, so a roster walker can share one
/// [`MemberIndex`] instead of rescanning the member list per row.
fn resolve_member_with<'a>(
	state: &'a State,
	member: Option<&'a model::Member>,
	entry: &'a RosterEntry,
) -> (Option<&'a model::User>, Option<&'a str>) {
	let user = member
		.map(|m| &m.user)
		.or_else(|| participant_user(state, entry.channel, entry.participant.user));
	let name = member
		.and_then(|m| m.nick.as_deref())
		.or_else(|| user.map(|u| u.name.as_str()));
	(user, name)
}

/// Resolve a guild Stage participant's user and display name in O(1) using a shared
/// [`MemberIndex`], avoiding per-row scans of `state.members` or `state.voice.roster`.
fn resolve_stage_member<'a>(
	state: &'a State,
	members: &mut Option<MemberIndex<'a>>,
	entry: &'a RosterEntry,
) -> (Option<&'a model::User>, Option<&'a str>) {
	let member = entry.member.as_ref().or_else(|| {
		members
			.get_or_insert_with(|| MemberIndex::build(state))
			.get(entry.guild, entry.participant.user)
	});
	let user = member.map(|m| &m.user).or_else(|| {
		state
			.user
			.as_ref()
			.filter(|u| u.id == entry.participant.user)
	});
	let name = member
		.and_then(|m| m.nick.as_deref())
		.or_else(|| user.map(|u| u.name.as_str()));
	(user, name)
}

/// The loaded member list indexed by user, so a whole roster resolves names without
/// rescanning the slots per row. Only the guild the list was loaded for resolves, like
/// the per-row scan it replaces.
struct MemberIndex<'a> {
	guild: Option<Id>,
	members: std::collections::HashMap<Id, &'a model::Member>,
}

impl<'a> MemberIndex<'a> {
	fn build(state: &'a State) -> Self {
		let Some(list) = state.members.as_ref() else {
			return Self {
				guild: None,
				members: std::collections::HashMap::new(),
			};
		};
		// The first matching slot wins, as the per-row scan did.
		let mut members = std::collections::HashMap::with_capacity(list.slots.len());
		for member in list.slots.iter().flatten().filter_map(|slot| match slot {
			model::MemberSlot::Person(member) => Some(member),
			_ => None,
		}) {
			members.entry(member.user.id).or_insert(member);
		}
		Self {
			guild: list.guild,
			members,
		}
	}

	fn get(&self, guild: Id, user: Id) -> Option<&'a model::Member> {
		if self.guild != Some(guild) {
			return None;
		}
		self.members.get(&user).copied()
	}
}

/// Find a call participant's user from self, DM recipients or the roster.
pub(super) fn participant_user(state: &State, channel: Id, user: Id) -> Option<&model::User> {
	state
		.user
		.as_ref()
		.filter(|u| u.id == user)
		.or_else(|| {
			state
				.channels
				.iter()
				.find(|c| c.id == channel)
				.and_then(|c| c.recipients.iter().find(|u| u.id == user))
		})
		.or_else(|| {
			state
				.voice
				.roster
				.iter()
				.find(|e| e.channel == channel && e.participant.user == user)
				.and_then(|e| e.member.as_ref())
				.map(|m| &m.user)
		})
}

/// Labelled percentage slider shared by the voice popout and the settings page.
fn gain_slider(ui: &mut egui::Ui, value: &mut u16, title: &str) -> egui::Response {
	let title = crate::i18n::translate_if_key(title);
	ui.scope(|ui| {
		let colors = design::palette(ui);
		ui.spacing_mut().item_spacing.y = 4.0;
		let label = ui.label(RichText::new(title).size(13.0).color(colors.muted));
		design::slider(ui, value, 0..=200, "%").labelled_by(label.id)
	})
	.inner
}

fn gain_controls(ui: &mut egui::Ui, gain: &mut crate::VoiceGain) -> [egui::Response; 2] {
	let slider = gain_slider;
	if ui.available_width() >= 480.0 {
		ui.columns(2, |columns| {
			[
				slider(
					&mut columns[0],
					&mut gain.input_percent,
					"voice-voice-popup-content-microphone-gain",
				),
				slider(
					&mut columns[1],
					&mut gain.output_percent,
					"voice-voice-popup-content-speaker-volume",
				),
			]
		})
	} else {
		[
			slider(
				ui,
				&mut gain.input_percent,
				"voice-voice-popup-content-microphone-gain",
			),
			slider(
				ui,
				&mut gain.output_percent,
				"voice-voice-popup-content-speaker-volume",
			),
		]
	}
}

fn elapsed_seconds(call: &client_core::voice::Call) -> Option<u64> {
	if !matches!(call.phase, Phase::Waiting | Phase::Connected) {
		return None;
	}
	Some(
		call.channel_started_at
			.or(call.connected_at)?
			.elapsed()
			.as_secs(),
	)
}

/// Says what the call time counts from: the call may have started before this user joined.
fn elapsed_tooltip(call: &client_core::voice::Call) -> Option<String> {
	let seconds = elapsed_seconds(call)?;
	let time = format!(
		"{:02}:{:02}:{:02}",
		seconds / 3600,
		seconds / 60 % 60,
		seconds % 60
	);
	let key = if call.channel_started_at.is_some() {
		"voice-panel-elapsed-since-start"
	} else {
		"voice-panel-elapsed-since-join"
	};
	Some(crate::i18n::translate_args(key, &[("time", &time)]))
}

fn elapsed_label(call: &client_core::voice::Call) -> Option<String> {
	let seconds = elapsed_seconds(call)?;
	Some(if seconds < 600 {
		format!("{:01}:{:02}", seconds / 60, seconds % 60)
	} else if seconds < 3600 {
		format!("{:02}:{:02}", seconds / 60, seconds % 60)
	} else {
		format!(
			"{:02}:{:02}:{:02}",
			seconds / 3600,
			seconds / 60 % 60,
			seconds % 60
		)
	})
}

fn status_icon(ui: &mut egui::Ui, icon: crate::icons::Icon, color: egui::Color32, label: &str) {
	let label = crate::i18n::translate_if_key(label);
	let (rect, response) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
	crate::icons::paint(ui.painter(), icon, rect.shrink(1.0), color);
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
	response.on_hover_text(label);
}

/// Discord's LIVE pill in a stage tile's top-left corner.
fn live_pill(ui: &egui::Ui, corner: egui::Pos2, compact: bool) {
	let (pill, font, margin) = if compact {
		(egui::vec2(30.0, 15.0), 9.0, 5.0)
	} else {
		(egui::vec2(40.0, 20.0), 11.0, 8.0)
	};
	// Longer translations widen the pill instead of spilling past it, like `live_badge`.
	let galley = ui.painter().layout_no_wrap(
		crate::i18n::translate("voice-live-badge-live"),
		egui::FontId::new(font, design::medium_family(ui.ctx())),
		egui::Color32::WHITE,
	);
	let pill = egui::vec2(pill.x.max(galley.size().x + 8.0), pill.y);
	let live = egui::Rect::from_min_size(corner + egui::Vec2::splat(margin), pill);
	ui.painter()
		.rect_filled(live, 4, design::palette(ui).badge_fill());
	ui.painter().galley(
		live.center() - galley.size() * 0.5,
		galley,
		egui::Color32::WHITE,
	);
}

/// Discord's LIVE pill, sized for the channel list row rather than a stage tile.
fn live_badge(ui: &mut egui::Ui) {
	let text = crate::i18n::translate("voice-live-badge-live");
	let font_id = egui::FontId::new(9.0, design::medium_family(ui.ctx()));
	let galley = ui
		.painter()
		.layout_no_wrap(text, font_id, egui::Color32::WHITE);
	let width = (galley.size().x + 8.0).max(32.0);
	let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 16.0), egui::Sense::hover());
	let colors = design::palette(ui);
	ui.painter().rect_filled(rect, 4, colors.badge_fill());
	ui.painter().galley(
		rect.center() - galley.size() * 0.5,
		galley,
		egui::Color32::WHITE,
	);
	response.widget_info(|| {
		egui::WidgetInfo::labeled(
			egui::Role::Label,
			true,
			crate::i18n::translate("voice-live-badge-live-2"),
		)
	});
	response.on_hover_text(crate::i18n::translate("voice-live-badge-streaming"));
}

/// Device discovery is underway; shown only as the select's contents, never as text.
pub const VOICE_DEVICES_LOOKING: &str = "Looking for audio devices…";
/// Devices are listed; the selects say everything this would.
pub const VOICE_DEVICES_LOADED: &str = "Audio devices loaded";

/// A device status worth showing: a failure, not routine discovery progress.
fn device_problem(status: &'static str) -> Option<&'static str> {
	(!status.is_empty() && status != VOICE_DEVICES_LOOKING && status != VOICE_DEVICES_LOADED)
		.then_some(status)
}

fn device_combo(
	ui: &mut egui::Ui,
	id: &str,
	icon: crate::icons::Icon,
	devices: &[(String, String)],
	selected: &mut Option<String>,
) -> egui::Response {
	let label = match selected.as_ref() {
		None => crate::i18n::translate("voice-device-default"),
		Some(id) => devices.iter().find(|(key, _)| key == id).map_or_else(
			|| crate::i18n::translate("voice-device-combo-device-unavailable"),
			|(_, label)| label.clone(),
		),
	};
	crate::design::Select::from_id_salt(id)
		.icon(icon)
		.selected_text(&label)
		.width(ui.available_width())
		.truncate()
		.height(220.0)
		.show_ui(ui, |ui| {
			ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
			ui.selectable_value(
				selected,
				None,
				crate::i18n::translate("voice-device-default"),
			);
			for (id, label) in devices.iter().take(32) {
				ui.selectable_value(selected, Some(id.clone()), label)
					.on_hover_text(label);
			}
		})
		.response
		.on_hover_text(&label)
}

/// Discord replaces a voice channel's speaker with a full lock when this account cannot connect.
/// Unknown permissions leave the normal icon alone; only a proven denial locks it.
pub(crate) fn voice_channel_locked(state: &State, channel: &model::Channel) -> bool {
	channel.guild.is_some()
		&& state.permission(channel.id, model::permissions::CONNECT) == Some(false)
}

/// Discord's two-part occupancy pill, people then limit, right-aligned to `right`.
fn user_limit_pill(ui: &egui::Ui, right: egui::Pos2, people: usize, limit: u16) {
	let colors = design::palette(ui);
	let pill = egui::Rect::from_min_size(right - egui::vec2(48.0, 10.0), egui::vec2(48.0, 20.0));
	let (left, right) = pill.split_left_right_at_fraction(0.5);
	let painter = ui.painter();
	painter.rect_filled(
		left,
		egui::CornerRadius {
			nw: 10,
			sw: 10,
			ne: 0,
			se: 0,
		},
		colors.base,
	);
	painter.rect_filled(
		right,
		egui::CornerRadius {
			nw: 0,
			sw: 0,
			ne: 10,
			se: 10,
		},
		colors.raised,
	);
	for (rect, value) in [(left, people.min(99)), (right, usize::from(limit.min(99)))] {
		painter.text(
			rect.center(),
			egui::Align2::CENTER_CENTER,
			format!("{value:02}"),
			egui::FontId::monospace(11.0),
			colors.text,
		);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn fullscreen_camera_fits_the_video_and_covers_the_viewport_insets() {
		let ctx = egui::Context::default();
		let mut state = test_support::voice_demo_state();
		state.voice.active.as_mut().unwrap().camera = true;
		let user = state.user.as_ref().unwrap().id;
		let texture = ctx.load_texture(
			"fullscreen-camera-test",
			egui::ColorImage::filled([16, 9], egui::Color32::WHITE),
			egui::TextureOptions::default(),
		);
		let texture_id = texture.id();
		let mut view = MessagingUi {
			voice_camera_preview: Some(texture),
			voice_fullscreen: Some((
				StageFocus::Participant(user),
				ctx.clone(),
				false,
				egui::Id::unique("camera-test-focus"),
			)),
			..Default::default()
		};
		let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(420.0, 320.0));
		let input = || egui::RawInput {
			screen_rect: Some(viewport),
			safe_area_insets: Some(egui::SafeAreaInsets(egui::epaint::MarginF32 {
				bottom: 24.0,
				top: 26.0,
				right: 36.0,
				..Default::default()
			})),
			..Default::default()
		};
		ctx.run_ui(input(), |_| {
			assert!(view.show_fullscreen_voice(&ctx, &mut state));
		})
		.drop_without_applying_deltas();
		let mut expected_fill = None;
		let output = ctx.run_ui(input(), |ui| {
			assert!(view.show_fullscreen_voice(&ctx, &mut state));
			expected_fill = Some(design::stage_fill_color(ui));
		});
		let covers_viewport = output.shapes.iter().any(|shape| {
			shape.clip_rect.contains_rect(viewport)
				&& matches!(
					&shape.shape,
					 egui::Shape::Rect(rect) if rect.rect == viewport && Some(rect.fill) == expected_fill
				)
		});
		let camera = output.shapes.iter().find_map(|shape| {
			let egui::Shape::Rect(rect) = &shape.shape else {
				return None;
			};
			let brush = rect.brush.as_ref()?;
			(brush.fill_texture_id == texture_id).then_some((rect.rect, brush.uv))
		});
		let close = output.shapes.iter().find_map(|shape| match &shape.shape {
			egui::Shape::Rect(rect) if rect.fill == egui::Color32::from_black_alpha(180) => {
				Some(rect.rect)
			}
			_ => None,
		});
		output.drop_without_applying_deltas();
		assert!(covers_viewport);
		let (image, uv) = camera.expect("fullscreen camera texture");
		assert!(image.height() < viewport.height());
		assert!((image.aspect_ratio() - 16.0 / 9.0).abs() < 0.01);
		assert_eq!(uv.min, egui::pos2(1.0, 0.0));
		assert_eq!(uv.max, egui::pos2(0.0, 1.0));
		let close = close.expect("fullscreen close button");
		assert!(ctx.content_rect().contains_rect(close));
		let fullscreen = view.voice_fullscreen.clone();
		let pos = close.center();
		for pressed in [true, false] {
			let mut raw = input();
			raw.events = vec![
				egui::Event::PointerMoved(pos),
				egui::Event::PointerButton {
					pos,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: egui::Modifiers::NONE,
				},
			];
			ctx.run_ui(raw, |_| {
				view.show_fullscreen_voice(&ctx, &mut state);
			})
			.drop_without_applying_deltas();
		}
		assert_eq!(view.take_voice_fullscreen_request(), Some(false));
		view.voice_fullscreen = fullscreen;
		state.voice.active.as_mut().unwrap().camera = false;
		ctx.run_ui(input(), |_| {
			assert!(!view.show_fullscreen_voice(&ctx, &mut state));
		})
		.drop_without_applying_deltas();
		assert_eq!(view.take_voice_fullscreen_request(), Some(false));
	}

	#[test]
	fn voice_chat_shortcut_accepts_tab_and_enter_without_a_pointer() {
		let state = test_support::voice_demo_state();
		let channel = state.channel(Id(37)).unwrap();
		let ctx = egui::Context::default();
		let mut view = MessagingUi::default();
		let mut frame = |events| {
			let mut result = None;
			ctx.run_ui(
				egui::RawInput {
					events,
					..Default::default()
				},
				|ui| {
					let (row, open_chat) =
						view.voice_channel_button(ui, &state, channel, false, false);
					result = Some((row.id, open_chat));
					let _ = ui.button("Next control");
				},
			)
			.drop_without_applying_deltas();
			result.unwrap()
		};
		let (row, _) = frame(vec![]);
		ctx.memory_mut(|memory| memory.request_focus(row));
		let key = |key| egui::Event::Key {
			key,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: egui::Modifiers::NONE,
		};
		frame(vec![key(egui::Key::Tab)]);
		assert_eq!(
			ctx.memory(|memory| memory.focused()),
			Some(row.with("chat"))
		);
		assert!(frame(vec![key(egui::Key::Enter)]).1);
	}

	#[test]
	fn profile_join_opens_its_channel_only_once_a_switch_starts_the_join() {
		let mut state = test_support::call_demo_state();
		state.demo = false;
		state.gateway_connected = true;
		let before = state.selected;
		assert_ne!(before, Some(Id(25)));
		let mut view = MessagingUi {
			voice_available: true,
			voice_switch_ready: true,
			..Default::default()
		};
		let mut commands = Vec::new();
		// A full room is refused before the live call is left for it.
		let base = state.voice.roster.len();
		state
			.voice
			.roster
			.extend((1000..1064).map(|user| client_core::voice::RosterEntry {
				guild: Id(10),
				channel: Id(25),
				participant: client_core::voice::Participant {
					user: Id(user),
					muted: false,
					deafened: false,
					server_muted: false,
					server_deafened: false,
					video: false,
					streaming: false,
					suppressed: false,
					request_to_speak: false,
				},
				member: None,
			}));
		let room = state.channels.iter_mut().find(|c| c.id == Id(25));
		room.unwrap().user_limit = Some(64);
		assert_eq!(
			view.join_from_profile(&mut state, Id(10), Id(25), &mut commands),
			Err(client_core::voice::CHANNEL_FULL.to_owned())
		);
		assert!(view.voice_switch.is_none() && commands.is_empty());
		assert!(state.voice.active.is_some(), "the live call is kept");
		state.voice.roster.truncate(base);
		view.join_from_profile(&mut state, Id(10), Id(25), &mut commands)
			.unwrap();
		assert!(commands.is_empty(), "the live call asks first");
		assert_eq!(state.selected, before, "nothing opens before the switch");
		// "Stay in call" drops the switch, and with it the channel it would have opened.
		let pending = view.voice_switch.take();
		view.show_call_switch(&egui::Context::default(), &mut state, &mut commands);
		assert!(commands.is_empty());
		assert_eq!(state.selected, before);
		// Confirming leaves the old call, joins without ringing, then opens the channel.
		view.voice_switch = pending;
		let origin = view.voice_switch.as_ref().unwrap().from;
		assert!(state.leave_call().is_some());
		view.voice_switch.as_mut().unwrap().confirmed_at = Some(std::time::Instant::now());
		// While the old call finishes leaving, a card's Join says so instead of being offered.
		assert!(
			crate::profiles::join_blocked(&state, Id(25), view.calls_unavailable(&state)).is_some()
				&& view.call_unavailable(&state, Id(25)).is_some()
		);
		state.apply_voice(client_core::voice::Event::Departed {
			channel: origin.0,
			request: origin.1,
		});
		view.show_call_switch(&egui::Context::default(), &mut state, &mut commands);
		assert!(matches!(
			commands.first(),
			Some(Command::Voice(client_core::voice::Command::Join {
				channel: Id(25),
				ring: false,
				..
			}))
		));
		assert_eq!((view.guild, state.selected), (Some(Id(10)), Some(Id(25))));
	}

	/// A DM call answered on a plugin's Friends page while another call is live opens its
	/// conversation, outside any server, only once the switch starts it.
	#[test]
	fn answered_call_opens_its_conversation_once_a_switch_starts_it() {
		let mut state = test_support::call_demo_state();
		state.demo = false;
		state.gateway_connected = true;
		// The fixture's live call is the DM with Robin; the group DM rings, and is answered
		// from the Friends page with nothing selected.
		let dm = Id(29);
		state.open_home();
		state.voice.incoming = Some(dm);
		let mut view = MessagingUi {
			voice_available: true,
			voice_switch_ready: true,
			guild: Some(Id(10)),
			..Default::default()
		};
		let mut commands = Vec::new();
		view.request_call(&mut state, dm, false, &mut commands);
		view.open_once_started(&mut state, None, dm, &mut commands);
		assert!(commands.is_empty(), "the live call asks first");
		assert_ne!(state.selected, Some(dm), "nothing opens before the switch");
		let origin = view.voice_switch.as_ref().unwrap().from;
		assert!(state.leave_call().is_some());
		view.voice_switch.as_mut().unwrap().confirmed_at = Some(std::time::Instant::now());
		state.apply_voice(client_core::voice::Event::Departed {
			channel: origin.0,
			request: origin.1,
		});
		view.show_call_switch(&egui::Context::default(), &mut state, &mut commands);
		assert_eq!(
			state.voice.active.as_ref().map(|call| call.channel),
			Some(dm)
		);
		assert_eq!((view.guild, state.selected), (None, Some(dm)));
	}

	#[test]
	fn explicit_join_audio_waits_for_call_switch_and_survives_teardown() {
		let mut state = test_support::call_demo_state();
		state.demo = false;
		state.gateway_connected = true;
		let mut view = MessagingUi {
			voice_available: true,
			..Default::default()
		};
		let before = (view.voice_muted, view.voice_deafened);
		let mut commands = Vec::new();
		view.request_call_with_audio(&mut state, Id(25), false, true, true, &mut commands)
			.unwrap();
		assert_eq!((view.voice_muted, view.voice_deafened), before);
		assert!(commands.is_empty());
		let origin = view.voice_switch.as_ref().unwrap().from;
		assert!(state.leave_call().is_some());
		view.voice_switch.as_mut().unwrap().confirmed_at = Some(std::time::Instant::now());
		state.apply_voice(client_core::voice::Event::Departed {
			channel: origin.0,
			request: origin.1,
		});
		let ctx = egui::Context::default();
		view.show_call_switch(&ctx, &mut state, &mut commands);
		assert!(commands.is_empty());
		assert_eq!((view.voice_muted, view.voice_deafened), before);
		view.voice_switch_ready = true;
		view.show_call_switch(&ctx, &mut state, &mut commands);
		assert!(matches!(
			&commands[..],
			[Command::Voice(client_core::voice::Command::Join {
				channel: Id(25),
				mute: true,
				deaf: true,
				..
			})]
		));
		assert_eq!((view.voice_muted, view.voice_deafened), (true, true));
		commands.clear();
		assert!(
			view.request_call_with_audio(
				&mut state,
				Id(999999),
				false,
				false,
				false,
				&mut commands
			)
			.is_err()
		);
		assert_eq!((view.voice_muted, view.voice_deafened), (true, true));
		assert!(commands.is_empty());

		// With the confirmation turned off, the same request leaves at once and joins after the
		// departure, through the path "Switch call" takes, without ever showing the dialog.
		let joined = state
			.voice
			.active
			.as_ref()
			.map(|call| (call.channel, call.request));
		assert_eq!(joined.map(|(channel, _)| channel), Some(Id(25)));
		view.skip_call_switch_confirmation = true;
		view.voice_switch_ready = false;
		view.request_call(&mut state, origin.0, false, &mut commands);
		assert!(matches!(
			&commands[..],
			[Command::Voice(client_core::voice::Command::Leave { .. })]
		));
		assert!(view.voice_switch.as_ref().unwrap().confirmed_at.is_some());
		commands.clear();
		let (channel, request) = joined.unwrap();
		state.apply_voice(client_core::voice::Event::Departed { channel, request });
		// The join still waits for local audio teardown, as after "Switch call".
		view.show_call_switch(&ctx, &mut state, &mut commands);
		assert!(commands.is_empty());
		view.voice_switch_ready = true;
		view.show_call_switch(&ctx, &mut state, &mut commands);
		assert!(matches!(
			&commands[..],
			[Command::Voice(client_core::voice::Command::Join { channel, .. })] if *channel == origin.0
		));
		assert!(view.voice_switch.is_none());
	}

	#[test]
	fn deafening_mutes_and_undeafening_restores_the_microphone() {
		let mut view = MessagingUi::default();
		assert_eq!(view.toggle_voice(true), (false, true));
		assert_eq!(
			view.notification_preview,
			Some(model::notification_preferences::Sound::Deafen)
		);
		assert_eq!(view.toggle_voice(true), (false, false));
		view.toggle_voice(false);
		assert_eq!(view.toggle_voice(true), (true, true));
		assert_eq!(view.toggle_voice(true), (true, false));
		view.toggle_voice(true);
		// The microphone button while deafened clears both, with Discord's undeafen cue.
		assert_eq!(view.toggle_voice(false), (false, false));
		assert_eq!(
			view.notification_preview,
			Some(model::notification_preferences::Sound::Undeafen)
		);
	}

	#[test]
	fn local_mutes_zero_one_speaker_and_keep_their_stored_volume() {
		let mut view = MessagingUi::default();
		view.set_voice_user_volume_overrides(&[(7, 150)]);
		assert!(!view.voice_user_locally_muted(Id(7)));
		view.set_voice_user_locally_muted(Id(7), true);
		assert_eq!(view.voice_user_mutes(), [7]);
		assert!(view.voice_user_volumes().contains(&(7, 0)));
		// Muting is device-local and never rewrites the volume chosen for that speaker.
		assert_eq!(view.voice_user_volume_overrides(), vec![(7, 150)]);
		view.set_voice_user_locally_muted(Id(9), true);
		assert!(view.voice_user_volumes().contains(&(9, 0)));
		view.set_voice_user_locally_muted(Id(7), false);
		assert!(view.voice_user_volumes().contains(&(7, 150)));
		assert_eq!(view.voice_user_mutes(), [9]);
		view.set_voice_user_mutes(&(0..200).collect::<Vec<u64>>());
		assert_eq!(view.voice_user_mutes().len(), MAX_USER_MUTES);
		assert!(!view.voice_user_mutes().contains(&0));
	}

	#[test]
	fn voice_moderation_checks_permissions_source_and_reconciles_demo_actions() {
		use model::{
			permissions as p,
			server_admin::{Action, Result as Outcome},
		};
		let mut state = test_support::voice_demo_state();
		let guild = Id(10);
		let metadata = state.permissions.guilds.get_mut(&guild).unwrap();
		metadata.owner = Some(Id(99));
		metadata
			.roles
			.as_mut()
			.unwrap()
			.iter_mut()
			.find(|role| role.id == guild)
			.unwrap()
			.bits = p::VIEW_CHANNEL | p::CONNECT | p::MUTE_MEMBERS | p::MOVE_MEMBERS;
		for id in [Id(25), Id(37)] {
			state.permissions.channels.insert(
				id,
				p::Channel {
					id,
					guild,
					overwrites: Some(vec![]),
				},
			);
		}
		state.permissions.clear_cache();
		assert!(state.can_moderate_voice(guild, Id(25), Id(2), VoiceChange::Move(Some(Id(37)))));
		assert!(!state.can_moderate_voice(guild, Id(25), Id(1), VoiceChange::Mute(true)));
		assert!(!state.can_moderate_voice(guild, Id(25), Id(2), VoiceChange::Move(Some(Id(25)))));
		assert!(!state.can_moderate_voice(guild, Id(25), Id(2), VoiceChange::Move(Some(Id(20)))));
		state
			.permissions
			.channels
			.get_mut(&Id(37))
			.unwrap()
			.overwrites = Some(vec![p::Overwrite {
			id: guild,
			kind: 0,
			allow: 0,
			deny: p::CONNECT,
		}]);
		state.permissions.clear_cache();
		assert!(!state.can_moderate_voice(guild, Id(25), Id(2), VoiceChange::Move(Some(Id(37)))));
		state
			.permissions
			.channels
			.get_mut(&Id(37))
			.unwrap()
			.overwrites = Some(vec![]);
		state.permissions.clear_cache();
		for change in [
			VoiceChange::Mute(true),
			VoiceChange::Mute(false),
			VoiceChange::Move(Some(Id(37))),
			VoiceChange::Move(None),
		] {
			let channel = state
				.voice
				.roster
				.iter()
				.find(|entry| entry.participant.user == Id(2))
				.unwrap()
				.channel;
			let action = Action::Voice {
				user: Id(2),
				channel,
				change,
			};
			let Command::ServerAdmin { request, .. } =
				state.request_server_admin(guild, action.clone()).unwrap()
			else {
				panic!()
			};
			assert!(
				state.request_server_admin(guild, action.clone()).is_none(),
				"one outstanding mutation"
			);
			assert!(state.server_admin_command_allowed(guild, request, &action));
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: client_core::Event::ServerAdmin(client_core::server_admin::Event {
					guild,
					request,
					result: Ok(Outcome::VoiceUpdated(Id(2))),
				}),
			});
			assert!(!state.server_admin.pending);
			match change {
				VoiceChange::Mute(muted) => assert_eq!(
					state
						.voice
						.roster
						.iter()
						.find(|entry| entry.participant.user == Id(2))
						.unwrap()
						.participant
						.server_muted,
					muted
				),
				VoiceChange::Move(to) => assert_eq!(
					state
						.voice
						.roster
						.iter()
						.find(|entry| entry.participant.user == Id(2))
						.map(|entry| entry.channel),
					to
				),
			}
		}
		assert!(
			!state.can_moderate_voice(guild, Id(37), Id(2), VoiceChange::Mute(true)),
			"departed source cannot be moderated"
		);
	}

	#[test]
	fn voice_moderation_menu_click_records_server_action() {
		for (label, change) in [
			("Server mute", VoiceChange::Mute(true)),
			("Disconnect", VoiceChange::Move(None)),
		] {
			let mut state = test_support::voice_demo_state();
			state.permissions.guilds.get_mut(&Id(10)).unwrap().owner =
				Some(state.user.as_ref().unwrap().id);
			state.permissions.clear_cache();
			let entry = state
				.voice
				.roster
				.iter()
				.find(|entry| entry.participant.user == Id(2))
				.unwrap()
				.clone();
			let ctx = egui::Context::default();
			crate::design::apply(&ctx);
			let mut view = MessagingUi::default();
			let frame = |view: &mut MessagingUi, events| {
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(600.0, 700.0),
						)),
						events,
						..Default::default()
					},
					|ui| view.voice_participant(ui, &state, &entry),
				);
				let button = output.shapes.iter().find_map(|shape| match &shape.shape {
					egui::Shape::Text(text) if text.galley.job.text == label => {
						Some(text.galley.rect.translate(text.pos.to_vec2()).center())
					}
					_ => None,
				});
				output.drop_without_applying_deltas();
				button
			};
			frame(&mut view, vec![]);
			let point = egui::pos2(100.0, 17.0);
			let click = |point, button, pressed| {
				vec![
					egui::Event::PointerMoved(point),
					egui::Event::PointerButton {
						pos: point,
						button,
						pressed,
						modifiers: egui::Modifiers::NONE,
					},
				]
			};
			for pressed in [true, false] {
				frame(
					&mut view,
					click(point, egui::PointerButton::Secondary, pressed),
				);
			}
			let point = frame(&mut view, vec![]).expect("moderation menu item");
			for pressed in [true, false] {
				frame(
					&mut view,
					click(point, egui::PointerButton::Primary, pressed),
				);
			}
			assert_eq!(view.voice_moderation, Some((Id(10), Id(25), Id(2), change)));
			assert!(
				view.voice_user_mutes().is_empty(),
				"server mute is distinct from local mute"
			);
		}
	}

	#[test]
	fn voice_move_controls_dispatch_and_reject_denied_destinations() {
		use model::{permissions as p, server_admin::Action};
		for (dragging, own) in [(false, false), (true, false), (true, true)] {
			for denied in [false, true] {
				let mut state = test_support::voice_demo_state();
				let guild = Id(10);
				if own {
					state.demo = false;
					state.auth = AuthState::Authenticated;
					state.gateway_connected = true;
					state
						.channels
						.iter_mut()
						.find(|c| c.id == Id(37))
						.unwrap()
						.user_limit = None;
				}
				let metadata = state.permissions.guilds.get_mut(&guild).unwrap();
				metadata.owner = Some(Id(99));
				metadata
					.roles
					.as_mut()
					.unwrap()
					.iter_mut()
					.find(|role| role.id == guild)
					.unwrap()
					.bits = p::VIEW_CHANNEL | p::CONNECT | if own { 0 } else { p::MOVE_MEMBERS };
				for id in [Id(25), Id(37)] {
					state.permissions.channels.insert(
						id,
						p::Channel {
							id,
							guild,
							overwrites: Some(vec![]),
						},
					);
				}
				if denied {
					state
						.permissions
						.channels
						.get_mut(&Id(37))
						.unwrap()
						.overwrites = Some(vec![p::Overwrite {
						id: guild,
						kind: 0,
						allow: 0,
						deny: p::CONNECT,
					}]);
				}
				state.permissions.clear_cache();
				let participant = if own {
					state.user.as_ref().unwrap().id
				} else {
					Id(2)
				};
				let entry = state
					.voice
					.roster
					.iter()
					.find(|e| e.participant.user == participant)
					.unwrap()
					.clone();
				let ctx = egui::Context::default();
				crate::design::apply(&ctx);
				let mut view = MessagingUi {
					guild: Some(guild),
					voice_available: own,
					..Default::default()
				};
				let frame = |view: &mut MessagingUi, state: &mut State, events| {
					let output = ctx.run_ui(
						egui::RawInput {
							screen_rect: Some(egui::Rect::from_min_size(
								egui::Pos2::ZERO,
								egui::vec2(600.0, 900.0),
							)),
							events,
							..Default::default()
						},
						|ui| {
							if dragging {
								view.channel_list(ui, state);
							} else {
								view.voice_participant(ui, state, &entry);
							}
						},
					);
					let text: Vec<_> = output
						.shapes
						.iter()
						.filter_map(|shape| match &shape.shape {
							egui::Shape::Text(t) => Some((
								t.galley.job.text.clone(),
								t.galley.rect.translate(t.pos.to_vec2()).center(),
							)),
							_ => None,
						})
						.collect();
					output.drop_without_applying_deltas();
					text
				};
				let click = |pos, button, pressed| {
					vec![
						egui::Event::PointerMoved(pos),
						egui::Event::PointerButton {
							pos,
							button,
							pressed,
							modifiers: egui::Modifiers::NONE,
						},
					]
				};
				let text = frame(&mut view, &mut state, vec![]);
				if dragging {
					let (_, name) =
						resolve_member_with(&state, roster_member(&state, &entry), &entry);
					let name = name.unwrap().split_whitespace().next().unwrap();
					let source = text
						.iter()
						.find(|(text, _)| text.starts_with(name))
						.expect("participant row")
						.1;
					let target = text
						.iter()
						.find(|(text, _)| text == "Quiet room")
						.expect("destination channel")
						.1;
					frame(
						&mut view,
						&mut state,
						click(source, egui::PointerButton::Primary, true),
					);
					frame(
						&mut view,
						&mut state,
						vec![egui::Event::PointerMoved(source + egui::vec2(16.0, 0.0))],
					);
					assert!(
						egui::DragAndDrop::has_payload_of_type::<super::VoiceDrag>(&ctx),
						"participant begins voice drag"
					);
					frame(
						&mut view,
						&mut state,
						vec![egui::Event::PointerMoved(target)],
					);
					frame(
						&mut view,
						&mut state,
						click(target, egui::PointerButton::Primary, false),
					);
				} else {
					for pressed in [true, false] {
						frame(
							&mut view,
							&mut state,
							click(
								egui::pos2(100.0, 17.0),
								egui::PointerButton::Secondary,
								pressed,
							),
						);
					}
					let text = frame(&mut view, &mut state, vec![]);
					let submenu = text
						.iter()
						.find(|(text, _)| text == "Move to")
						.expect("move submenu")
						.1;
					for pressed in [true, false] {
						frame(
							&mut view,
							&mut state,
							click(submenu, egui::PointerButton::Primary, pressed),
						);
					}
					let text = frame(&mut view, &mut state, vec![]);
					let destination = text.iter().find(|(text, _)| text == "Quiet room");
					if denied {
						assert!(destination.is_none(), "denied destination is excluded");
					} else {
						for pressed in [true, false] {
							frame(
								&mut view,
								&mut state,
								click(
									destination.unwrap().1,
									egui::PointerButton::Primary,
									pressed,
								),
							);
						}
					}
				}
				if own {
					assert_eq!(view.voice_join, (!denied).then_some(Id(37)));
					assert_eq!(view.voice_moderation, None);
					continue;
				}
				let expected =
					(!denied).then_some((guild, Id(25), Id(2), VoiceChange::Move(Some(Id(37)))));
				assert_eq!(
					view.voice_moderation, expected,
					"dragging={dragging}, denied={denied}"
				);
				let mut commands = Vec::new();
				ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(1000.0, 900.0),
						)),
						..Default::default()
					},
					|ui| commands = view.show(ui, &mut state),
				)
				.drop_without_applying_deltas();
				let actions: Vec<_> = commands
					.into_iter()
					.filter_map(|command| match command {
						client_core::Command::ServerAdmin { action, .. } => match *action {
							Action::Voice {
								user,
								channel,
								change,
							} => Some((user, channel, change)),
							_ => None,
						},
						_ => None,
					})
					.collect();
				assert_eq!(
					actions,
					if denied {
						vec![]
					} else {
						vec![(Id(2), Id(25), VoiceChange::Move(Some(Id(37))))]
					}
				);
			}
		}
	}

	#[test]
	fn camera_settings_bound_layout_and_only_request_discovery_once() {
		let mut disabled = MessagingUi::default();
		egui::Context::default()
			.run_ui(Default::default(), |ui| {
				ui.add_enabled_ui(false, |ui| disabled.camera_settings_content(ui, false));
			})
			.drop_without_applying_deltas();
		assert!(!disabled.voice_refresh_cameras);
		assert!(disabled.voice_camera_device_status.is_empty());
		for demo in [false, true] {
			for theme in [egui::Theme::Dark, egui::Theme::Light] {
				let ctx = egui::Context::default();
				ctx.set_theme(theme);
				let mut messaging = MessagingUi {
					voice_cameras: vec![(
						"synthetic-camera".into(),
						"Long synthetic camera name ".repeat(20),
					)],
					voice_camera_device: Some("synthetic-camera".into()),
					..Default::default()
				};
				for width in [240.0, 640.0] {
					for frame in 0..2 {
						let mut output = ctx.run_ui(
							egui::RawInput {
								screen_rect: Some(egui::Rect::from_min_size(
									egui::Pos2::ZERO,
									egui::vec2(width, 600.0),
								)),
								..Default::default()
							},
							|ui| {
								let available = ui.available_width();
								let content =
									ui.scope(|ui| messaging.camera_settings_content(ui, demo));
								assert!(content.response.rect.width() <= available + 1.0);
							},
						);
						output.textures_delta.clear();
						assert_eq!(
							messaging.voice_camera_device.as_deref(),
							Some("synthetic-camera")
						);
						assert_eq!(
							messaging.voice_refresh_cameras,
							!demo
								&& cfg!(any(
									target_os = "windows",
									target_os = "macos",
									target_os = "linux"
								))
								&& width == 240.0
								&& frame == 0
						);
						assert!(messaging.voice_camera_preview.is_none());
						messaging.voice_refresh_cameras = false;
					}
				}
			}
		}
	}

	#[test]
	#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
	fn russian_camera_preview_actions_fit_and_remain_clickable() {
		use crate::i18n::{self, Language};

		let previous = i18n::current();
		i18n::set_current(Language::Russian);
		for (width, elided) in [(360.0, false), (168.0, true)] {
			let ctx = egui::Context::default();
			crate::fonts::install(&ctx);
			design::apply(&ctx);
			let frame = |view: &mut MessagingUi, events| {
				ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(width, 600.0),
						)),
						events,
						..Default::default()
					},
					|ui| view.camera_settings_content(ui, false),
				)
			};
			let mut view = MessagingUi {
				camera_test_available: true,
				..Default::default()
			};
			view.open_voice_settings();
			for key in [
				"voice-settings-preview-camera",
				"voice-settings-stop-preview",
			] {
				let label = i18n::translate(key);
				let mut output = frame(&mut view, vec![egui::Event::PointerGone]);
				output.textures_delta.clear();
				let (label_index, text) = output
					.shapes
					.iter()
					.enumerate()
					.find_map(|(index, shape)| match &shape.shape {
						egui::Shape::Text(text) if text.galley.job.text == label => {
							Some((index, text))
						}
						_ => None,
					})
					.expect("camera action label");
				let mut backgrounds =
					output.shapes[..label_index]
						.iter()
						.rev()
						.filter_map(|shape| match &shape.shape {
							egui::Shape::Rect(shape)
								if shape.fill != egui::Color32::TRANSPARENT =>
							{
								Some(shape.rect)
							}
							_ => None,
						});
				let button = backgrounds.next().expect("camera action background");
				let preview = backgrounds.next().expect("camera preview background");
				assert!(preview.contains_rect(button));
				assert!(button.contains_rect(text.visual_bounding_rect()));
				assert_eq!(text.galley.elided, elided, "{key} at {width} points");
				output.drop_without_applying_deltas();

				let pos = button.center();
				let was_requested = view.camera_test_requested;
				for pressed in [true, false] {
					frame(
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
					)
					.drop_without_applying_deltas();
				}
				assert_ne!(view.camera_test_requested, was_requested);
			}
		}
		i18n::set_current(previous);
	}

	#[test]
	fn camera_popup_selects_second_device_without_starting_capture() {
		fn labels(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
			match shape {
				egui::Shape::Text(text) => out.push((
					text.galley.job.text.clone(),
					text.galley.rect.translate(text.pos.to_vec2()),
				)),
				egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| labels(shape, out)),
				_ => {}
			}
		}
		let ctx = egui::Context::default();
		let frame = |messaging: &mut MessagingUi, events: Vec<egui::Event>| {
			let mut output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(640.0, 600.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					let trigger = ui.button(crate::i18n::translate("voice-labels-choose-camera"));
					messaging.camera_settings_popup(&trigger, true);
				},
			);
			output.textures_delta.clear();
			let mut text = vec![];
			for shape in output.shapes {
				labels(&shape.shape, &mut text);
			}
			text
		};
		let click = |messaging: &mut MessagingUi, pos: egui::Pos2| {
			for pressed in [true, false] {
				frame(
					messaging,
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
		};
		let mut messaging = MessagingUi::default();
		for label in ["Choose camera", "System default", "USB Camera (preview)"] {
			frame(&mut messaging, vec![]);
			let text = frame(&mut messaging, vec![]);
			let pos = text
				.iter()
				.find(|(text, _)| text == label)
				.unwrap_or_else(|| panic!("Missing control: {label}"))
				.1
				.center();
			click(&mut messaging, pos);
		}
		assert_eq!(
			messaging.voice_camera_device.as_deref(),
			Some("synthetic-usb")
		);
		assert!(!messaging.voice_refresh_cameras);
		assert!(messaging.voice_camera_preview.is_none());
		assert!(
			frame(&mut messaging, vec![])
				.iter()
				.any(|(text, _)| text == "Camera device"),
			"Selecting a device keeps the parent camera popup open"
		);
		let text = frame(&mut messaging, vec![]);
		let fifteen = text
			.iter()
			.find(|(text, _)| text == "15 fps")
			.expect("Missing 15 fps option")
			.1
			.center();
		click(&mut messaging, fifteen);
		assert_eq!(messaging.voice_camera_rate, CameraFrameRate::Fps15);
		assert!(messaging.voice_camera_preview.is_none());
		let text = frame(&mut messaging, vec![]);
		let thirty = text
			.iter()
			.find(|(text, _)| text == "30 fps")
			.expect("Missing 30 fps option")
			.1
			.center();
		click(&mut messaging, thirty);
		assert_eq!(messaging.voice_camera_rate, CameraFrameRate::Fps30);
	}

	#[test]
	fn existing_call_can_offer_recipient_action_after_prejoin_metadata_and_confirmation() {
		let mut state = test_support::existing_call_demo_state();
		state.demo = false;
		state.apply_voice(client_core::voice::Event::Call {
			channel: Id(22),
			ringing: Some(vec![]),
			participants: Some(vec![]),
			unavailable: false,
		});
		assert!(state.start_call(Id(22), false).is_some());
		let call = state.voice.active.as_mut().unwrap();
		let request = call.request;
		// Synthetic confirmed media phase; this test never starts a transport/device.
		call.phase = Phase::Waiting;
		let mut view = MessagingUi {
			voice_available: true,
			..Default::default()
		};
		view.ring_request = Some((Id(22), request, Id(2), false));
		let mut commands = vec![];
		view.apply_ring_request(&mut state, &mut commands);
		assert!(matches!(
			commands.as_slice(),
			[Command::Voice(client_core::voice::Command::RingRecipient {
				channel: Id(22),
				recipient: Id(2),
				stop: false,
				..
			})]
		));
		assert!(inactive_recipient(&state, Id(22), Id(2)));
	}

	#[test]
	fn dm_stage_includes_only_ringing_absent_recipients_without_speaking_or_mute_state() {
		let mut state = test_support::call_demo_state();
		let call = state.voice.active.as_mut().unwrap();
		let channel = call.channel;
		let request = call.request;
		call.participants.retain(|p| p.user == Id(1));
		assert_eq!(stage_participants(&state, channel).len(), 1);
		state.demo = false;
		state.apply_voice(client_core::voice::Event::Call {
			channel,
			ringing: Some(vec![Id(2)]),
			participants: None,
			unavailable: false,
		});
		let entries = stage_participants(&state, channel);
		assert_eq!(entries.len(), 2);
		assert_eq!(entries[0].participant.user, Id(1));
		let peer = entries
			.iter()
			.find(|entry| entry.participant.user == Id(2))
			.unwrap();
		assert!(inactive_recipient(&state, channel, Id(2)));
		assert!(!peer.participant.muted);
		let mut view = MessagingUi::default();
		view.voice_speaking.push(Id(2));
		assert!(!view.is_speaking(&state, channel, &peer.participant));
		state.voice.ring_error = Some((channel, request, "Synthetic recipient error"));
		assert!(
			view.stage_notices(&state, channel, true)
				.contains(&("Synthetic recipient error".into(), true))
		);
		state.voice.ring_error = Some((channel, request + 1, "Stale recipient error"));
		assert!(
			!view
				.stage_notices(&state, channel, true)
				.iter()
				.any(|(text, _)| text == "Stale recipient error")
		);
		view.ring_request = Some((channel, request + 1, Id(2), false));
		let mut commands = vec![];
		view.apply_ring_request(&mut state, &mut commands);
		assert!(commands.is_empty());
		assert!(view.ring_request.is_none());
	}

	#[test]
	fn dragging_the_dm_call_edge_remembers_only_that_height() {
		let ctx = egui::Context::default();
		let mut state = test_support::call_demo_state();
		let mut view = MessagingUi {
			voice_available: true,
			..Default::default()
		};
		let mut frame = |view: &mut MessagingUi, height: f32, events| {
			let mut bottom = 0.0;
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, height),
					)),
					events,
					..Default::default()
				},
				|ui| {
					view.call_bar(ui, &mut state, &mut vec![], None);
					bottom = ui.available_rect_before_wrap().top();
				},
			)
			.drop_without_applying_deltas();
			bottom
		};
		let button = |pos, pressed| egui::Event::PointerButton {
			pos,
			button: egui::PointerButton::Primary,
			pressed,
			modifiers: egui::Modifiers::NONE,
		};
		frame(&mut view, 800.0, vec![]);
		// A small window limits the panel without becoming the remembered size.
		frame(&mut view, 400.0, vec![]);
		let bottom = frame(&mut view, 800.0, vec![]);
		assert_eq!(view.dm_call_heights, [0, 0]);
		let from = egui::pos2(450.0, bottom);
		let to = from + egui::vec2(0.0, 90.0);
		frame(&mut view, 800.0, vec![egui::Event::PointerMoved(from)]);
		frame(&mut view, 800.0, vec![button(from, true)]);
		frame(&mut view, 800.0, vec![egui::Event::PointerMoved(to)]);
		frame(&mut view, 800.0, vec![button(to, false)]);
		let [voice, video] = view.dm_call_heights;
		assert!(
			(f32::from(voice.max(video)) - to.y).abs() <= 6.0,
			"{voice} {video} {to}"
		);
		assert_eq!(
			voice.min(video),
			0,
			"The other call layout keeps its own size"
		);
	}

	#[test]
	fn existing_dm_call_banner_joins_without_ringing_and_disables_unavailable_actions() {
		use crate::i18n::{self, Language};

		fn frame(
			ctx: &egui::Context,
			messaging: &mut MessagingUi,
			state: &mut State,
			width: f32,
			events: Vec<egui::Event>,
		) -> (Vec<(String, egui::Rect)>, Vec<Command>) {
			fn labels(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
				match shape {
					egui::Shape::Text(text) => out.push((
						text.galley.job.text.clone(),
						text.galley.rect.translate(text.pos.to_vec2()),
					)),
					egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| labels(shape, out)),
					_ => {}
				}
			}
			let mut commands = vec![];
			let mut output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(width, 480.0),
					)),
					events,
					..Default::default()
				},
				|ui| messaging.call_bar(ui, state, &mut commands, None),
			);
			output.textures_delta.clear();
			let mut text = vec![];
			for shape in output.shapes {
				labels(&shape.shape, &mut text);
			}
			(text, commands)
		}
		// With no hover, the caller's subtitle must explain why answering is disabled.
		for (connected, voice_available, key) in [
			(false, true, "voice-join-reconnect"),
			(true, false, "voice-join-session"),
			(true, true, "voice-call-bar-incoming-call"),
		] {
			let mut state = test_support::existing_call_demo_state();
			state.demo = false;
			state.gateway_connected = connected;
			state.voice.incoming = Some(Id(22));
			let mut messaging = MessagingUi {
				voice_available,
				..Default::default()
			};
			let ctx = egui::Context::default();
			let previous = i18n::current();
			i18n::set_current(Language::Polish);
			let (_, initial) = frame(&ctx, &mut messaging, &mut state, 900.0, vec![]);
			let (labels, commands) = frame(&ctx, &mut messaging, &mut state, 900.0, vec![]);
			i18n::set_current(previous);
			let expected = Language::Polish.text(key);
			assert!(labels.iter().any(|(label, _)| label == &expected), "{key}");
			assert!(initial.is_empty() && commands.is_empty());
			assert_eq!(state.voice.incoming, Some(Id(22)));
		}

		for width in [320.0, 900.0] {
			for dark in [false, true] {
				for mode in 0..5 {
					let mut state = test_support::existing_call_demo_state();
					state.demo = mode == 1;
					state.gateway_connected = mode != 2;
					if mode == 4 {
						assert!(state.start_call(Id(25), false).is_some());
					}
					state
						.channels
						.iter_mut()
						.find(|c| c.id == Id(22))
						.unwrap()
						.name = "A long synthetic caller name ".repeat(8);
					let mut messaging = MessagingUi {
						voice_available: mode != 3,
						..Default::default()
					};
					let ctx = egui::Context::default();
					ctx.set_visuals(if dark {
						egui::Visuals::dark()
					} else {
						egui::Visuals::light()
					});
					frame(&ctx, &mut messaging, &mut state, width, vec![]);
					let (text, commands) = frame(&ctx, &mut messaging, &mut state, width, vec![]);
					assert!(
						commands.is_empty(),
						"Showing an ongoing call must never join"
					);
					let join = text
						.iter()
						.find(|(label, _)| label == "Join call")
						.expect("Visible Join call button")
						.1;
					assert!(
						join.left() >= 0.0 && join.right() <= width,
						"Join must fit narrow layouts"
					);
					assert!(text.iter().any(|(label, _)| label
						== if mode == 2 {
							"Reconnect to refresh call"
						} else {
							"Call in progress"
						}));
					let mut sent = vec![];
					for pressed in [true, false] {
						let (_, commands) = frame(
							&ctx,
							&mut messaging,
							&mut state,
							width,
							vec![
								egui::Event::PointerMoved(join.center()),
								egui::Event::PointerButton {
									pos: join.center(),
									button: egui::PointerButton::Primary,
									pressed,
									modifiers: egui::Modifiers::NONE,
								},
							],
						);
						sent.extend(commands);
					}
					if mode == 0 {
						assert!(matches!(
							sent.as_slice(),
							[Command::Voice(client_core::voice::Command::Join {
								channel: Id(22),
								ring: false,
								..
							})]
						));
					} else {
						assert!(
							sent.is_empty(),
							"Demo, offline, voice-unavailable and busy states cannot join"
						);
					}
					state.apply_voice(client_core::voice::Event::Deleted { channel: Id(22) });
					let (text, _) = frame(&ctx, &mut messaging, &mut state, width, vec![]);
					assert!(
						!text
							.iter()
							.any(|(label, _)| label == "Join call" || label == "Call in progress")
					);
				}
			}
		}
	}

	#[test]
	fn guild_voice_requires_explicit_keyboard_join_and_demo_never_emits_media() {
		let mut state = test_support::demo_state();
		state.demo = false;
		assert!(matches!(
			state.select(Id(25)),
			Some(client_core::Command::History {
				channel: Id(25),
				..
			})
		));
		assert_eq!(state.selected, Some(Id(25)));
		assert!(state.voice.active.is_none());
		let mut messaging = MessagingUi {
			voice_available: true,
			..Default::default()
		};
		let context = egui::Context::default();
		let mut commands = vec![];
		context
			.run_ui(Default::default(), |ui| {
				messaging
					.call_button(ui, &mut state, Id(25), &mut commands)
					.request_focus();
			})
			.drop_without_applying_deltas();
		assert!(commands.is_empty());
		assert!(state.voice.active.is_none());
		let enter = egui::RawInput {
			events: vec![egui::Event::Key {
				key: egui::Key::Enter,
				physical_key: None,
				pressed: true,
				repeat: false,
				modifiers: egui::Modifiers::NONE,
			}],
			..Default::default()
		};
		context
			.run_ui(enter, |ui| {
				messaging.call_button(ui, &mut state, Id(25), &mut commands);
			})
			.drop_without_applying_deltas();
		assert!(matches!(
			commands.as_slice(),
			[Command::Voice(client_core::voice::Command::Join {
				channel: Id(25),
				ring: false,
				..
			})]
		));
		let call = state.voice.active.as_mut().unwrap();
		assert!(elapsed_label(call).is_none());
		call.connected_at = Some(std::time::Instant::now() - std::time::Duration::from_secs(3663));
		call.phase = Phase::Waiting;
		assert_eq!(elapsed_label(call).as_deref(), Some("01:01:03"));
		call.connected_at = Some(std::time::Instant::now() - std::time::Duration::from_secs(65));
		assert_eq!(elapsed_label(call).as_deref(), Some("1:05"));
		call.connected_at = Some(std::time::Instant::now() - std::time::Duration::from_secs(3599));
		assert_eq!(elapsed_label(call).as_deref(), Some("59:59"));
		call.connected_at = Some(std::time::Instant::now() - std::time::Duration::from_secs(3600));
		assert_eq!(elapsed_label(call).as_deref(), Some("01:00:00"));
		let tooltip = |key, time| Some(crate::i18n::translate_args(key, &[("time", time)]));
		assert_eq!(
			elapsed_tooltip(call),
			tooltip("voice-panel-elapsed-since-join", "01:00:00")
		);
		call.channel_started_at =
			Some(std::time::Instant::now() - std::time::Duration::from_secs(7540));
		assert_eq!(elapsed_label(call).as_deref(), Some("02:05:40"));
		assert_eq!(
			elapsed_tooltip(call),
			tooltip("voice-panel-elapsed-since-start", "02:05:40")
		);
		call.phase = Phase::Failed;
		assert!(elapsed_label(call).is_none());
		state.demo = true;
		for width in [640.0, 1120.0] {
			let mut output = context.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(width, 480.0),
					)),
					..Default::default()
				},
				|ui| {
					assert!(
						messaging
							.show(ui, &mut state)
							.iter()
							.all(|c| !matches!(c, Command::Voice(_) | Command::History { .. }))
					);
				},
			);
			output.textures_delta.clear();
		}
		assert!(messaging.take_avatar_requests().is_empty());
		state.voice.active = None;
		assert!(messaging.call_unavailable(&state, Id(25)).is_some());
		state.demo = false;
		messaging.voice_available = false;
		assert!(
			messaging
				.call_unavailable(&state, Id(25))
				.unwrap()
				.contains("Voice is unavailable")
		);
	}

	/// Checks that the large-stream-preview tweak doubles the hover preview image.
	#[test]
	fn large_stream_preview_tweak_doubles_the_preview() {
		let mut state = test_support::demo_state();
		state.voice.roster = vec![RosterEntry {
			guild: Id(10),
			channel: Id(25),
			participant: client_core::voice::Participant {
				user: Id(2),
				muted: false,
				deafened: false,
				server_muted: false,
				server_deafened: false,
				video: false,
				streaming: true,
				suppressed: false,
				request_to_speak: false,
			},
			member: None,
		}];
		// The image area: a tile of the preview's exact size.
		let preview = |large: bool| {
			let mut messaging = MessagingUi::default();
			if large {
				messaging
					.set_interface_tweaks([extensions::InterfaceTweak::LargeStreamPreview].into());
			}
			let ctx = egui::Context::default();
			ctx.memory_mut(|memory| memory.set_everything_is_visible(true));
			let mut sizes = Vec::new();
			for _ in 0..2 {
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(1400.0, 900.0),
						)),
						..Default::default()
					},
					|ui| {
						crate::interface_tweaks::publish(ui.ctx(), &messaging.interface_tweaks);
						ui.set_width(190.0);
						messaging.voice_participant(ui, &state, &state.voice.roster[0]);
					},
				);
				sizes.clear();
				let mut stack: Vec<_> =
					output.shapes.iter().map(|clipped| &clipped.shape).collect();
				while let Some(shape) = stack.pop() {
					match shape {
						egui::Shape::Vec(shapes) => stack.extend(shapes),
						egui::Shape::Rect(rect) => sizes.push(rect.rect.size()),
						_ => {}
					}
				}
				output.drop_without_applying_deltas();
			}
			sizes
		};
		// The popup frame is the largest rectangle; media never upscales past its 512 px source.
		let frame = |sizes: &[egui::Vec2]| {
			sizes
				.iter()
				.copied()
				.max_by(|a, b| (a.x * a.y).total_cmp(&(b.x * b.y)))
				.unwrap()
		};
		let normal = preview(false);
		assert!(
			normal
				.iter()
				.any(|size| (*size - egui::vec2(300.0, 169.0)).length() < 2.0),
			"{normal:?}"
		);
		let large = preview(true);
		assert!(
			frame(&large).x > frame(&normal).x * 1.8,
			"{normal:?} -> {large:?}"
		);
		assert!(
			large
				.iter()
				.any(|size| size.x >= 511.0 && size.y >= 287.0 && size.y < 400.0),
			"preview image at full source size: {large:?}"
		);
	}

	#[test]
	fn streaming_roster_hover_requests_preview_without_delay() {
		let mut state = test_support::demo_state();
		state.voice.roster = vec![RosterEntry {
			guild: Id(10),
			channel: Id(25),
			participant: client_core::voice::Participant {
				user: Id(2),
				muted: false,
				deafened: false,
				server_muted: false,
				server_deafened: false,
				video: false,
				streaming: true,
				suppressed: false,
				request_to_speak: false,
			},
			member: None,
		}];
		let mut messaging = MessagingUi::default();
		let ctx = egui::Context::default();
		fn render(
			ctx: &egui::Context,
			messaging: &mut MessagingUi,
			state: &State,
			pointer: egui::Pos2,
			time: f64,
		) {
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(640.0, 420.0),
					)),
					events: vec![egui::Event::PointerMoved(pointer)],
					time: Some(time),
					..Default::default()
				},
				|ui| {
					ui.set_width(190.0);
					messaging.voice_participant(ui, state, &state.voice.roster[0]);
				},
			)
			.drop_without_applying_deltas();
		}
		// The first pass only establishes the pointer position.
		render(&ctx, &mut messaging, &state, egui::pos2(20.0, 17.0), 0.0);
		render(&ctx, &mut messaging, &state, egui::pos2(20.0, 17.0), 0.01);
		assert!(
			messaging.stream_preview_open.is_some(),
			"hovering the row opens the preview without waiting for a tooltip delay"
		);
		assert_eq!(
			messaging.stream_preview_request,
			Some((Id(10), Id(25), Id(2)))
		);
		render(&ctx, &mut messaging, &state, egui::pos2(20.0, 17.0), 0.02);
		assert_eq!(
			messaging.stream_preview_request.take(),
			Some((Id(10), Id(25), Id(2))),
			"An uninterrupted hover requests only once"
		);
		render(&ctx, &mut messaging, &state, egui::pos2(620.0, 400.0), 0.03);
		assert!(
			messaging.stream_preview_open.is_none(),
			"the preview must close once the pointer leaves the row"
		);
		assert!(
			messaging.stream_preview_hover.is_none(),
			"a closed preview must not claim the pointer is still over it"
		);
	}

	#[test]
	fn stream_preview_keeps_its_anchor_near_the_window_bottom() {
		let mut state = test_support::demo_state();
		state.voice.roster = vec![RosterEntry {
			guild: Id(10),
			channel: Id(25),
			participant: client_core::voice::Participant {
				user: Id(2),
				muted: false,
				deafened: false,
				server_muted: false,
				server_deafened: false,
				video: false,
				streaming: true,
				suppressed: false,
				request_to_speak: false,
			},
			member: None,
		}];
		let mut messaging = MessagingUi::default();
		let ctx = egui::Context::default();
		fn render(
			ctx: &egui::Context,
			messaging: &mut MessagingUi,
			state: &State,
			pointer: egui::Pos2,
			time: f64,
		) {
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(640.0, 400.0),
					)),
					events: vec![egui::Event::PointerMoved(pointer)],
					time: Some(time),
					..Default::default()
				},
				|ui| {
					ui.set_width(190.0);
					ui.add_space(300.0);
					messaging.voice_participant(ui, state, &state.voice.roster[0]);
				},
			)
			.drop_without_applying_deltas();
		}
		let pointer = egui::pos2(20.0, 317.0);
		let mut tops = Vec::new();
		for frame in 0..5 {
			render(
				&ctx,
				&mut messaging,
				&state,
				pointer,
				f64::from(frame) * 0.01,
			);
			tops.push(messaging.stream_preview_hover.map(|(_, rect)| rect.top()));
		}
		assert!(tops[1].is_some(), "hovering near the bottom opens the card");
		assert!(
			tops[1..].iter().all(|top| *top == tops[1]),
			"the card must not move after its first visible frame: {tops:?}"
		);
	}

	#[test]
	fn watching_a_second_stream_draws_both_textures_in_the_grid() {
		let mut state = test_support::voice_demo_state();
		let channel = state.voice.active.as_ref().unwrap().channel;
		let call = state.voice.active.as_mut().unwrap();
		call.participants
			.iter_mut()
			.find(|p| p.user == Id(2))
			.unwrap()
			.streaming = true;
		let mut messaging = MessagingUi::default();
		assert!(messaging.start_watching(&mut state, Id(2)));
		assert_eq!(messaging.voice_focus, Some(StageFocus::Stream(Id(2))));
		messaging
			.apply_extension_account_action(
				&mut state,
				extensions::AppAction::WatchStream {
					user_id: "3".into(),
				},
				&mut Vec::new(),
			)
			.unwrap();
		assert_eq!(messaging.voice_focus, None);

		let ctx = egui::Context::default();
		let textures = [Id(2), Id(3)].map(|streamer| {
			ctx.load_texture(
				format!("stream-{streamer}"),
				egui::ColorImage::filled([16, 9], egui::Color32::WHITE),
				egui::TextureOptions::LINEAR,
			)
		});
		for (slot, (streamer, texture)) in messaging
			.voice_streams
			.iter_mut()
			.zip([Id(2), Id(3)].into_iter().zip(&textures))
		{
			*slot = WatchedStream {
				streamer: Some(streamer),
				texture: Some(egui::load::SizedTexture::from_handle(texture)),
				status: "",
			};
		}
		let entries = stage_participants(&state, channel);
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(900.0, 480.0),
				)),
				..Default::default()
			},
			|ui| messaging.participant_tiles(ui, &state, channel, &entries, false),
		);
		let painted = textures.each_ref().map(|texture| output.shapes.iter().any(|shape| {
			matches!(&shape.shape, egui::Shape::Rect(rect) if rect.brush.as_ref().is_some_and(|brush| brush.fill_texture_id == texture.id()))
		}));
		output.drop_without_applying_deltas();
		assert_eq!(painted, [true, true]);

		messaging.watch_request = Some(WatchRequest::Stop(Id(2)));
		messaging.apply_watch_request(&mut state);
		assert!(messaging.watching(&state, channel, Id(3)));
		assert!(!messaging.watching(&state, channel, Id(2)));
	}

	/// A Stage enlarges a watched share like a voice channel: the whole picture over the whole
	/// page, with fullscreen in the bar, for the audience as well as for speakers.
	#[test]
	fn stage_audience_enlarges_a_watched_stream_and_opens_fullscreen() {
		for speaker in [false, true] {
			let ctx = egui::Context::default();
			let mut state = test_support::stage_demo_state(speaker);
			let channel = Id(25);
			let call = state.voice.active.as_mut().unwrap();
			call.watching[0] = Some(Id(2));
			let texture = ctx.load_texture(
				"stage-stream-test",
				egui::ColorImage::filled([16, 9], egui::Color32::WHITE),
				egui::TextureOptions::default(),
			);
			let mut view = MessagingUi {
				voice_focus: Some(StageFocus::Stream(Id(2))),
				..Default::default()
			};
			view.voice_streams[0] = WatchedStream {
				streamer: Some(Id(2)),
				texture: Some(egui::load::SizedTexture::from_handle(&texture)),
				status: "",
			};
			let page = egui::vec2(1000.0, 640.0);
			let button = egui::pos2(
				page.x - STAGE_MARGIN - 24.0,
				page.y - STAGE_MARGIN - CONTROL_HEIGHT * 0.5,
			);
			let press = |pos, pressed| egui::Event::PointerButton {
				pos,
				button: egui::PointerButton::Primary,
				pressed,
				modifiers: egui::Modifiers::NONE,
			};
			let mut video = None;
			for events in [
				vec![egui::Event::PointerMoved(button)],
				vec![press(button, true)],
				vec![press(button, false)],
			] {
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, page)),
						events,
						..Default::default()
					},
					|ui| view.voice_channel(ui, &mut state, channel, &mut Vec::new()),
				);
				video = output.shapes.iter().find_map(|shape| match &shape.shape {
					egui::Shape::Rect(rect) => rect
						.brush
						.as_ref()
						.is_some_and(|brush| brush.fill_texture_id == texture.id())
						.then_some(rect.rect),
					_ => None,
				});
				output.drop_without_applying_deltas();
			}
			let video = video.expect("the watched share is painted");
			assert!((video.aspect_ratio() - 16.0 / 9.0).abs() < 0.01);
			assert!(
				video.width() > page.x * 0.95,
				"speaker {speaker}: {video:?}"
			);
			assert_eq!(view.take_voice_fullscreen_request(), Some(true));
			ctx.run_ui(egui::RawInput::default(), |_| {
				assert!(view.show_fullscreen_voice(&ctx, &mut state));
			})
			.drop_without_applying_deltas();
			assert!(
				view.is_voice_fullscreen(),
				"the share keeps fullscreen open"
			);
		}
	}

	/// Only visible, boxed participant tiles note profile preloads: frameless DM
	/// avatars and hidden participant strips stay out of the shared profile budget.
	#[test]
	fn only_visible_boxed_tiles_note_profile_preloads() {
		let ctx = egui::Context::default();
		let area = std::cell::Cell::new(egui::vec2(900.0, 480.0));
		let render = |messaging: &mut MessagingUi, state: &State, channel: Id, dm: bool| {
			let entries = stage_participants(state, channel);
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, area.get())),
					..Default::default()
				},
				|ui| messaging.participant_tiles(ui, state, channel, &entries, dm),
			)
			.drop_without_applying_deltas();
		};
		// Voice-only one-to-one DM: frameless avatars never paint banners.
		let dm_state = test_support::call_demo_state();
		let channel = dm_state.voice.active.as_ref().unwrap().channel;
		let mut messaging = MessagingUi::default();
		render(&mut messaging, &dm_state, channel, true);
		assert!(
			messaging.tile_profile_requests.is_empty(),
			"frameless DM tiles never request profiles"
		);
		// Guild call: boxed participant tiles do request, but an enlarged stream's
		// hidden participant strip does not.
		let mut state = test_support::voice_demo_state();
		let channel = state.voice.active.as_ref().unwrap().channel;
		let mut messaging = MessagingUi::default();
		render(&mut messaging, &state, channel, false);
		assert!(
			!messaging.tile_profile_requests.is_empty(),
			"boxed tiles request profiles"
		);
		messaging.tile_profile_requests.clear();
		let call = state.voice.active.as_mut().unwrap();
		call.watching[0] = Some(Id(3));
		messaging.voice_focus = Some(StageFocus::Stream(Id(3)));
		messaging.voice_focus_participants = false;
		render(&mut messaging, &state, channel, false);
		assert!(
			messaging.tile_profile_requests.is_empty(),
			"hidden participant strip requests nothing"
		);
		// A crowd too large for a small window scrolls at a readable size: the first rows are
		// there, and nobody out of view costs a tile.
		let mut state = test_support::voice_demo_state();
		let template = state.voice.roster[0].clone();
		state.voice.roster.extend((1000..1250).map(|user| {
			let mut entry = template.clone();
			entry.participant.user = Id(user);
			entry
		}));
		let mut messaging = MessagingUi::default();
		area.set(egui::vec2(400.0, 300.0));
		render(&mut messaging, &state, channel, false);
		assert!((4..20).contains(&messaging.tile_profile_requests.len()));
	}

	/// The tile preload sweep rotates past the last attempted participant, so a
	/// renewed minute cap does not keep retrying earlier failures before later tiles.
	#[test]
	fn tile_preload_sweep_rotates_past_previous_participant() {
		let mut state = test_support::voice_demo_state();
		state.demo = false;
		state.auth = AuthState::Authenticated;
		state.gateway_connected = true;
		let ctx = egui::Context::default();
		let mut view = MessagingUi {
			tile_profile_last: Some(Id(1)),
			tile_profile_requests: vec![Id(1), Id(2), Id(3)],
			..Default::default()
		};
		let mut commands = Vec::new();
		view.apply_tile_profile_request(&ctx, &mut state, &mut commands);
		assert_eq!(view.tile_profile_last, Some(Id(2)));
		let Some(Command::Prefetch(inner)) = commands.first() else {
			panic!("profile preload expected");
		};
		let Command::Profile { user, .. } = inner.as_ref() else {
			panic!("profile command expected");
		};
		assert_eq!(*user, Id(2));
	}

	#[test]
	fn stream_preview_cards_stay_open_with_two_streamers_in_one_channel() {
		let participant = |user| RosterEntry {
			guild: Id(10),
			channel: Id(25),
			participant: client_core::voice::Participant {
				user,
				muted: false,
				deafened: false,
				server_muted: false,
				server_deafened: false,
				video: false,
				streaming: true,
				suppressed: false,
				request_to_speak: false,
			},
			member: None,
		};
		let mut state = test_support::demo_state();
		state.voice.roster = vec![participant(Id(2)), participant(Id(3))];
		let mut messaging = MessagingUi::default();
		let ctx = egui::Context::default();
		fn render(
			ctx: &egui::Context,
			messaging: &mut MessagingUi,
			state: &State,
			pointer: egui::Pos2,
			time: f64,
		) {
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(640.0, 800.0),
					)),
					events: vec![egui::Event::PointerMoved(pointer)],
					time: Some(time),
					..Default::default()
				},
				|ui| {
					ui.set_width(190.0);
					ui.add_space(300.0);
					for entry in &state.voice.roster {
						messaging.voice_participant(ui, state, entry);
					}
				},
			)
			.drop_without_applying_deltas();
		}
		let first = (Id(10), Id(25), Id(2));
		let second = (Id(10), Id(25), Id(3));
		render(&ctx, &mut messaging, &state, egui::pos2(20.0, 317.0), 0.0);
		render(&ctx, &mut messaging, &state, egui::pos2(20.0, 317.0), 0.01);
		assert_eq!(
			messaging.stream_preview_hover.map(|(target, _)| target),
			Some(first),
			"the first card owns the hover after its row"
		);
		// Move into the first card without crossing the second row.
		render(&ctx, &mut messaging, &state, egui::pos2(210.0, 310.0), 0.02);
		assert_eq!(
			messaging.stream_preview_hover.map(|(target, _)| target),
			Some(first),
			"the second streaming row must not clear the open card's hover"
		);
		// Switching to the second row and then into its card still works.
		render(&ctx, &mut messaging, &state, egui::pos2(20.0, 351.0), 0.03);
		assert_eq!(
			messaging.stream_preview_hover.map(|(target, _)| target),
			Some(second)
		);
		render(&ctx, &mut messaging, &state, egui::pos2(210.0, 344.0), 0.04);
		assert_eq!(
			messaging.stream_preview_hover.map(|(target, _)| target),
			Some(second),
			"the second card stays open once the pointer enters it"
		);
	}

	#[test]
	fn live_stream_section_shows_only_this_devices_capturing_share_in_the_active_call() {
		let mut state = test_support::voice_demo_state();
		state.demo = false;
		let call = state.voice.active.as_ref().unwrap();
		let context = (state.generation, call.channel, call.request);
		let mut messaging = MessagingUi::default();
		messaging.screen.context = Some(context);
		messaging.screen.busy = true;
		messaging.screen.sharing = true;
		messaging.screen.started = Some(crate::screen::LiveShare {
			title: None,
			height: 720,
			fps: 60,
		});
		let ctx = egui::Context::default();
		let drawn = |messaging: &mut MessagingUi| {
			let mut shown = false;
			ctx.run_ui(egui::RawInput::default(), |ui| {
				shown = messaging.voice_stream_section(ui, &state);
			})
			.textures_delta
			.clear();
			shown
		};
		assert!(drawn(&mut messaging));
		// Capture has not produced a frame yet, e.g. the system picker is still open.
		messaging.screen.sharing = false;
		assert!(!drawn(&mut messaging));
		messaging.screen.sharing = true;
		// A share left over from an earlier call never labels this one.
		messaging.screen.context = Some((context.0, context.1, context.2 + 1));
		assert!(!drawn(&mut messaging));
		messaging.screen.context = Some(context);
		messaging.screen.busy = false;
		assert!(!drawn(&mut messaging));
	}

	/// Clicks the given streamer's preview image (`click_button` false) or its
	/// watch button (true) and returns the recorded watch intent.
	fn watched_preview_click_intent(watched: Id, click_button: bool) -> Option<(Id, Id)> {
		let participant = |user| RosterEntry {
			guild: Id(10),
			channel: Id(25),
			participant: client_core::voice::Participant {
				user,
				muted: false,
				deafened: false,
				server_muted: false,
				server_deafened: false,
				video: false,
				streaming: true,
				suppressed: false,
				request_to_speak: false,
			},
			member: None,
		};
		let mut state = test_support::voice_demo_state();
		state.voice.roster = vec![participant(Id(2)), participant(watched)];
		state.voice.active.as_mut().unwrap().watching[0] = Some(watched);
		let mut messaging = MessagingUi::default();
		assert!(
			messaging.watching(&state, Id(25), watched),
			"the demo call watches the given streamer"
		);
		let ctx = egui::Context::default();
		fn render(
			ctx: &egui::Context,
			messaging: &mut MessagingUi,
			state: &State,
			events: Vec<egui::Event>,
			time: f64,
		) {
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(640.0, 800.0),
					)),
					events,
					time: Some(time),
					..Default::default()
				},
				|ui| {
					ui.set_width(190.0);
					ui.add_space(300.0);
					for entry in &state.voice.roster {
						messaging.voice_participant(ui, state, entry);
					}
				},
			)
			.drop_without_applying_deltas();
		}
		let hover = |pos: egui::Pos2| vec![egui::Event::PointerMoved(pos)];
		// Hover the watched streamer's row (below the 300pt spacer, near y=351)
		// until its preview card is shown.
		render(
			&ctx,
			&mut messaging,
			&state,
			hover(egui::pos2(20.0, 351.0)),
			0.0,
		);
		render(
			&ctx,
			&mut messaging,
			&state,
			hover(egui::pos2(20.0, 351.0)),
			0.01,
		);
		let card = messaging
			.stream_preview_hover
			.map(|(_, rect)| rect)
			.expect("the watched streamer's preview is open");
		let click = |pos: egui::Pos2, pressed: bool| {
			vec![
				egui::Event::PointerMoved(pos),
				egui::Event::PointerButton {
					pos,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: egui::Modifiers::NONE,
				},
			]
		};
		// Hover the card first, like a real pointer arriving from the row.
		let click_pos = if click_button {
			// Button: centred horizontally, and centred in the 44pt-tall button
			// above the frame's 12pt bottom margin.
			egui::pos2(card.center().x, card.bottom() - 34.0)
		} else {
			card.center()
		};
		render(&ctx, &mut messaging, &state, hover(click_pos), 0.015);
		render(&ctx, &mut messaging, &state, click(click_pos, true), 0.02);
		render(&ctx, &mut messaging, &state, click(click_pos, false), 0.03);
		messaging.stream_preview_watch
	}

	#[test]
	fn clicking_the_preview_of_a_watched_stream_requests_it() {
		assert_eq!(
			watched_preview_click_intent(Id(3), false),
			Some((Id(25), Id(3))),
			"clicking the preview of an already-watched stream requests it again so it can be focused"
		);
		assert_eq!(
			watched_preview_click_intent(Id(3), true),
			Some((Id(25), Id(3))),
			"clicking the Watching button of an already-watched stream requests it again"
		);
		assert_eq!(
			watched_preview_click_intent(Id(1), false),
			None,
			"clicking the preview of your own watched stream does nothing"
		);
		assert_eq!(
			watched_preview_click_intent(Id(1), true),
			None,
			"clicking the button of your own watched stream does nothing"
		);
	}

	#[test]
	fn stream_preview_watch_clears_rejected_and_completed_intents() {
		for phase in [Phase::Connected, Phase::Waiting] {
			for present in [false, true] {
				let mut state = test_support::voice_demo_state();
				// Watching from the sidebar while another conversation is open.
				state.selected = Some(Id(20));
				let call = state.voice.active.as_mut().unwrap();
				call.phase = phase;
				if !present {
					call.participants
						.retain(|participant| participant.user != Id(3));
				}
				let mut messaging = MessagingUi {
					stream_preview_watch: Some((Id(25), Id(3))),
					..Default::default()
				};
				let mut commands = vec![];
				messaging.apply_stream_preview_watch(&mut state, &mut commands);
				assert!(messaging.stream_preview_watch.is_none());
				assert_eq!(
					state
						.voice
						.active
						.as_ref()
						.unwrap()
						.primary_watched_stream(),
					present.then_some(Id(3))
				);
				assert_eq!(
					state.selected,
					Some(if present { Id(25) } else { Id(20) }),
					"a successful watch opens its stage; a rejected one leaves navigation alone"
				);
				assert_eq!(
					messaging.voice_focus,
					present.then_some(StageFocus::Stream(Id(3)))
				);
				if !present {
					assert!(commands.is_empty());
					assert_eq!(
						state.status,
						"This stream is not available in the connected voice channel"
					);
				} else {
					state.status = "";
					state.selected = Some(Id(20));
					messaging.voice_focus = None;
					messaging.stream_preview_watch = Some((Id(25), Id(3)));
					messaging.apply_stream_preview_watch(&mut state, &mut commands);
					assert!(messaging.stream_preview_watch.is_none());
					assert!(state.status.is_empty());
					assert_eq!(state.selected, Some(Id(25)));
					assert_eq!(messaging.voice_focus, Some(StageFocus::Stream(Id(3))));
					// All watch slots occupied: focusing the already-watched stream
					// must not depend on a free slot.
					for (id, slot) in
						(5..).zip(&mut state.voice.active.as_mut().unwrap().watching[1..])
					{
						*slot = Some(Id(id));
					}
					state.selected = Some(Id(20));
					messaging.voice_focus = None;
					messaging.stream_preview_watch = Some((Id(25), Id(3)));
					messaging.apply_stream_preview_watch(&mut state, &mut commands);
					assert!(messaging.stream_preview_watch.is_none());
					assert_eq!(state.selected, Some(Id(25)));
					assert_eq!(messaging.voice_focus, Some(StageFocus::Stream(Id(3))));
				}
			}
		}
	}

	#[test]
	fn viewing_an_incoming_call_never_answers_and_preview_cannot_call() {
		let mut state = State {
			demo: true,
			selected: Some(Id(1)),
			auth: AuthState::Authenticated,
			gateway_connected: true,
			channels: vec![model::Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				last_message: None,
				id: Id(1),
				guild: None,
				parent_id: None,
				position: 0,
				name: "Synthetic DM".into(),
				kind: 1,
				recipients: vec![model::User {
					id: Id(2),
					name: "Synthetic peer".into(),
					avatar: None,
					webhook: false,
					kind: Default::default(),
					discriminator: 0,
					username: None,
					primary_guild: None,
					cosmetics: None,
				}],
				member_list_id: None,
				tags: None,
				message_count: None,
				icon: None,
				owner: None,
			}],
			..Default::default()
		};
		state.voice.incoming = Some(Id(1));
		let mut messaging = MessagingUi {
			voice_available: true,
			..Default::default()
		};
		let context = egui::Context::default();
		let output = context.run_ui(Default::default(), |ui| {
			let commands = messaging.show(ui, &mut state);
			assert!(
				commands
					.iter()
					.all(|command| !matches!(command, Command::Voice(_)))
			);
		});
		output.drop_without_applying_deltas();
		assert!(state.voice.active.is_none());
		assert_eq!(state.voice.incoming, Some(Id(1)));
		assert!(messaging.call_unavailable(&state, Id(1)).is_some());
		state.demo = false;
		let output = context.run_ui(Default::default(), |ui| {
			let commands = messaging.show(ui, &mut state);
			assert!(
				commands
					.iter()
					.all(|command| !matches!(command, Command::Voice(_)))
			);
		});
		output.drop_without_applying_deltas();
		assert!(
			state.voice.active.is_none(),
			"Incoming calls require an explicit answer"
		);
		messaging.voice_available = false;
		assert!(
			messaging
				.call_unavailable(&state, Id(1))
				.unwrap()
				.contains("Voice is unavailable")
		);
		messaging.voice_available = true;
		assert!(messaging.call_unavailable(&state, Id(1)).is_none());
	}

	#[test]
	fn joining_a_voice_channel_speaks_the_selected_language() {
		use crate::i18n::{self, Language};

		fn collect(shape: &egui::Shape, out: &mut Vec<String>) {
			match shape {
				egui::Shape::Text(text) => out.push(text.galley.job.text.clone()),
				egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, out)),
				_ => {}
			}
		}
		// Everything drawn while the pointer rests on the widget, its tooltip included.
		fn hovered(mut show: impl FnMut(&mut egui::Ui) -> egui::Response) -> Vec<String> {
			let ctx = egui::Context::default();
			ctx.all_styles_mut(|style| {
				style.interaction.tooltip_delay = 0.0;
				style.interaction.show_tooltips_only_when_still = false;
			});
			let mut pointer = egui::Pos2::ZERO;
			let mut texts = vec![];
			for time in 0..4 {
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(700.0, 300.0),
						)),
						time: Some(f64::from(time)),
						events: vec![egui::Event::PointerMoved(pointer)],
						..Default::default()
					},
					|ui| pointer = show(ui).rect.center(),
				);
				texts.clear();
				for shape in &output.shapes {
					collect(&shape.shape, &mut texts);
				}
				output.drop_without_applying_deltas();
			}
			texts
		}

		let mut state = test_support::voice_demo_state();
		state.demo = false;
		state.gateway_connected = true;
		state.voice.active = None;
		let mut view = MessagingUi {
			voice_available: true,
			..Default::default()
		};
		let previous = i18n::current();
		i18n::set_current(Language::Russian);
		let join = hovered(|ui| view.call_button(ui, &mut state, Id(25), &mut vec![]));
		let full = state.channel(Id(37)).unwrap().clone();
		let row = hovered(|ui| view.voice_channel_button(ui, &state, &full, false, false).0);
		i18n::set_current(previous);

		for key in ["invites-show-join-voice", "voice-join-audio-hint"] {
			assert_ne!(Language::Russian.text(key), Language::English.text(key));
			assert!(
				join.contains(&Language::Russian.text(key)),
				"{key}: {join:?}"
			);
		}
		let tooltip = format!(
			"{} · {} · {}",
			full.name,
			Language::Russian.text("voice-view-channel"),
			Language::Russian.text_with_args(
				"voice-channel-occupancy",
				&[("people", "2"), ("limit", "2")]
			),
		);
		assert!(
			row.iter().any(|text| text.starts_with(&tooltip)),
			"{tooltip}: {row:?}"
		);
	}

	#[test]
	fn live_badge_expands_to_fit_multilingual_label() {
		let prev_lang = crate::i18n::current();
		crate::i18n::set_current(crate::i18n::Language::Spanish);
		let ctx = egui::Context::default();
		let text = crate::i18n::translate("voice-live-badge-live");
		let font_id = egui::FontId::new(9.0, design::medium_family(&ctx));
		let mut expected_width = 0.0;
		let output = ctx.run_ui(Default::default(), |ui| {
			let galley =
				ui.painter()
					.layout_no_wrap(text.clone(), font_id.clone(), egui::Color32::WHITE);
			expected_width = (galley.size().x + 8.0).max(32.0);
		});
		output.drop_without_applying_deltas();
		assert!(expected_width > 32.0);
		let mut badge_width = 0.0;
		let output = ctx.run_ui(Default::default(), |ui| {
			live_badge(ui);
			badge_width = ui.min_rect().width();
		});
		output.drop_without_applying_deltas();
		assert_eq!(badge_width, expected_width);
		crate::i18n::set_current(prev_lang);
	}

	#[test]
	fn inaccessible_voice_channels_use_a_lock_instead_of_the_speaker() {
		use model::permissions as p;
		let mut state = test_support::voice_demo_state();
		let channel = state.channel(Id(26)).unwrap().clone();
		// An unknown permission is not a denial: the speaker stays.
		let known = std::mem::take(&mut state.permissions);
		assert_eq!(state.permission(channel.id, p::CONNECT), None);
		assert!(!voice_channel_locked(&state, &channel));
		state.permissions = known;
		let guild = Id(10);
		let metadata = state.permissions.guilds.get_mut(&guild).unwrap();
		metadata.owner = Some(Id(99));
		metadata
			.roles
			.as_mut()
			.unwrap()
			.iter_mut()
			.find(|role| role.id == guild)
			.unwrap()
			.bits = p::VIEW_CHANNEL | p::CONNECT;
		state.permissions.channels.insert(
			channel.id,
			p::Channel {
				id: channel.id,
				guild,
				overwrites: Some(vec![]),
			},
		);
		state.permissions.clear_cache();
		assert!(!voice_channel_locked(&state, &channel));
		state
			.permissions
			.channels
			.get_mut(&channel.id)
			.unwrap()
			.overwrites = Some(vec![p::Overwrite {
			id: guild,
			kind: 0,
			allow: 0,
			deny: p::CONNECT,
		}]);
		state.permissions.clear_cache();
		assert!(voice_channel_locked(&state, &channel));
	}

	#[test]
	fn locked_voice_row_paints_the_lock_without_the_corner_badge() {
		use model::permissions as p;
		let mut state = test_support::voice_demo_state();
		let channel = state.channel(Id(26)).unwrap().clone();
		let guild = Id(10);
		let member = state.user.as_ref().unwrap().id;
		let metadata = state.permissions.guilds.get_mut(&guild).unwrap();
		metadata.owner = Some(Id(99));
		metadata
			.roles
			.as_mut()
			.unwrap()
			.iter_mut()
			.find(|role| role.id == guild)
			.unwrap()
			.bits = p::VIEW_CHANNEL | p::CONNECT;
		state.permissions.channels.insert(
			channel.id,
			p::Channel {
				id: channel.id,
				guild,
				overwrites: Some(vec![]),
			},
		);
		state.permissions.clear_cache();

		// Capture the atlas UV of each glyph by painting it on its own.
		let icon_uv = |icon: crate::icons::Icon| {
			let ctx = egui::Context::default();
			let output = ctx.run_ui(Default::default(), |ui| {
				crate::icons::paint(
					ui.painter(),
					icon,
					egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(20.0, 20.0)),
					egui::Color32::WHITE,
				);
			});
			let uv = output
				.shapes
				.iter()
				.find_map(|shape| match &shape.shape {
					egui::Shape::Mesh(mesh) => Some(mesh.vertices[0].uv),
					_ => None,
				})
				.expect("reference icon mesh");
			output.drop_without_applying_deltas();
			uv
		};
		let lock_uv = icon_uv(crate::icons::Icon::Lock);
		let speaker_uv = icon_uv(crate::icons::Icon::Speaker);
		// Both lock sizes share one atlas UV, so keep each mesh's bounds with it.
		let row_meshes = |state: &State| {
			let ctx = egui::Context::default();
			let mut view = MessagingUi::default();
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(280.0, 40.0),
					)),
					..Default::default()
				},
				|ui| {
					view.voice_channel_button(ui, state, &channel, false, false);
				},
			);
			let meshes: Vec<_> = output
				.shapes
				.iter()
				.filter_map(|shape| match &shape.shape {
					egui::Shape::Mesh(mesh) => Some((mesh.vertices[0].uv, mesh.calc_bounds())),
					_ => None,
				})
				.collect();
			output.drop_without_applying_deltas();
			meshes
		};

		let allowed = row_meshes(&state);
		let speaker = allowed
			.iter()
			.find(|(uv, _)| *uv == speaker_uv)
			.expect("allowed row keeps the speaker");
		assert!(
			!allowed.iter().any(|(uv, _)| *uv == lock_uv),
			"allowed row has no lock"
		);

		// Deny both to @everyone so the row qualifies for the corner badge, then give
		// this member VIEW_CHANNEL back so the row stays viewable but CONNECT stays denied.
		state
			.permissions
			.channels
			.get_mut(&channel.id)
			.unwrap()
			.overwrites = Some(vec![
			p::Overwrite {
				id: guild,
				kind: 0,
				allow: 0,
				deny: p::VIEW_CHANNEL | p::CONNECT,
			},
			p::Overwrite {
				id: member,
				kind: 1,
				allow: p::VIEW_CHANNEL,
				deny: 0,
			},
		]);
		state.permissions.clear_cache();
		let access = state.channel_access(channel.id);
		assert!(
			access.limited() && !access.hidden() && voice_channel_locked(&state, &channel),
			"the denied fixture must be limited, viewable and locked"
		);
		let denied = row_meshes(&state);
		let locks: Vec<_> = denied.iter().filter(|(uv, _)| *uv == lock_uv).collect();
		assert_eq!(
			locks.len(),
			1,
			"the corner lock is suppressed under the full lock"
		);
		assert!(
			!denied.iter().any(|(uv, _)| *uv == speaker_uv),
			"denied row drops the speaker"
		);
		let lock = locks[0].1;
		let size_gap = (lock.width() - speaker.1.width())
			.abs()
			.max((lock.height() - speaker.1.height()).abs());
		let center_gap = (lock.center().x - speaker.1.center().x)
			.abs()
			.max((lock.center().y - speaker.1.center().y).abs());
		assert!(
			size_gap < 1.0 && center_gap < 1.0,
			"the lock must fill the speaker slot: {lock:?} vs {:?}",
			speaker.1
		);
	}
}
