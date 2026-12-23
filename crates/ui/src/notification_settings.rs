//! Device notification sections; message alerts, sounds and badges are stored locally.
use crate::{MessagingUi, design};
use model::notification_preferences::Sound;

impl MessagingUi {
	/// The account's idle timeout in seconds, or the default until it has been read.
	pub fn idle_timeout(&self) -> u32 {
		match self.idle_timeout_secs {
			0 => crate::DEFAULT_IDLE_TIMEOUT_SECS,
			secs => secs,
		}
	}
}

/// Whole minutes; an account value between presets rounds to the nearest minute.
fn idle_label(secs: u32) -> String {
	crate::i18n::translate_count(
		"settings-idle-after-minutes",
		((secs + 30) / 60) as usize,
		&[],
	)
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn notification_controls_change_real_state_and_emit_preview_requests() {
		fn texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
			match shape {
				egui::Shape::Text(t) => {
					out.push((t.galley.job.text.clone(), t.visual_bounding_rect()))
				}
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						texts(shape, out);
					}
				}
				_ => {}
			}
		}
		/// The speaker button right before a sound's name.
		fn preview(labels: &[(String, egui::Rect)], label: &str) -> egui::Pos2 {
			let (_, rect) = labels
				.iter()
				.find(|(text, _)| text == label)
				.unwrap_or_else(|| panic!("missing sound {label}"));
			rect.left_center() - egui::vec2(20.0, 0.0)
		}
		for (width, dark) in [(320.0, true), (900.0, false)] {
			let ctx = egui::Context::default();
			ctx.set_visuals(if dark {
				egui::Visuals::dark()
			} else {
				egui::Visuals::light()
			});
			let mut view = MessagingUi::default();
			let render = |view: &mut MessagingUi, events| {
				let mut labels = vec![];
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(width, 3600.0),
						)),
						events,
						focused: true,
						..Default::default()
					},
					|ui| {
						view.notification_settings(ui, true);
						assert!(
							ui.min_rect().width() <= width,
							"notification settings overflow"
						);
					},
				);
				for shape in &output.shapes {
					texts(&shape.shape, &mut labels);
				}
				output.drop_without_applying_deltas();
				labels
			};
			let labels = render(&mut view, vec![]);
			let folded = labels
				.iter()
				.find(|(text, _)| text.ends_with("more sounds"))
				.expect("call sounds start folded")
				.1
				.center();
			for pressed in [true, false] {
				render(
					&mut view,
					vec![
						egui::Event::PointerMoved(folded),
						egui::Event::PointerButton {
							pos: folded,
							button: egui::PointerButton::Primary,
							pressed,
							modifiers: egui::Modifiers::NONE,
						},
					],
				);
			}
			let labels = render(&mut view, vec![]);
			for label in [
				"Overview",
				"Sounds",
				"Badges",
				"Enable Unread Message Badge",
				"Incoming Ring",
				"Microphone Muted",
				"Microphone Unmuted",
				&crate::i18n::translate("notification-sound-deafen"),
				&crate::i18n::translate("notification-sound-undeafen"),
				"Sound Volume",
				"Disable All Notification Sounds",
			] {
				assert!(
					labels.iter().any(|(s, _)| s.eq_ignore_ascii_case(label)),
					"missing {label}"
				);
			}
			for label in ["Email", "Advanced", "Friends come online"] {
				assert!(!labels.iter().any(|(s, _)| s == label), "stale {label}");
			}
			for (label, sound) in [
				("Outgoing Ring", Sound::OutgoingRing),
				(
					&crate::i18n::translate("notification-sound-camera-on"),
					Sound::CameraOn,
				),
				(
					&crate::i18n::translate("notification-sound-screen-share-started"),
					Sound::ScreenShareOn,
				),
				(
					&crate::i18n::translate("notification-sound-call-joined"),
					Sound::UserJoin,
				),
				(
					&crate::i18n::translate("notification-sound-user-left-call"),
					Sound::UserLeave,
				),
				("Push to Talk Activate", Sound::PttStart),
				("Push to Talk Deactivate", Sound::PttStop),
				(
					&crate::i18n::translate("notification-sound-viewer-joined-stream"),
					Sound::ViewerJoin,
				),
			] {
				let point = preview(&labels, label);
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
				assert_eq!(view.notification_preview.take(), Some(sound));
			}
			let labels = render(&mut view, vec![]);
			let point = preview(&labels, "New Message");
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
			assert_eq!(view.notification_preview.take(), Some(Sound::Message));
		}
	}
}
impl MessagingUi {
	pub(super) fn notification_settings(&mut self, ui: &mut egui::Ui, demo: bool) {
		design::group(ui, "notification-settings-tab-overview", |ui| {
			design::switch(
				ui,
				"notification-settings-notification-settings-enable-desktop-notifications",
				Some(
					"notification-settings-notification-settings-for-per-channel-or-per-server-notifications-right-click-the",
				),
				&mut self.notifications_enabled,
			);
			if !demo && !self.notification_status.is_empty() {
				design::hint(ui, self.notification_status);
			}
			design::card_divider(ui);
			design::switch(
				ui,
				"settings-auto-idle",
				Some("settings-auto-idle-description"),
				&mut self.auto_idle,
			);
			if self.auto_idle {
				design::card_divider(ui);
				let shown = self.idle_timeout();
				design::row(ui, "settings-idle-after", None, |ui| {
					crate::design::Select::from_id_salt("settings-idle-after")
						.selected_text(idle_label(shown))
						.width(ui.available_width().min(160.0))
						.show_ui(ui, |ui| {
							for minutes in [1, 2, 5, 10, 15, 30, 60] {
								ui.selectable_value(
									&mut self.idle_timeout_secs,
									minutes * 60,
									idle_label(minutes * 60),
								);
							}
						});
				});
				if !self.idle_timeout_status.is_empty() {
					design::hint(ui, self.idle_timeout_status);
				}
			}
		});
		design::group(ui, "notification-settings-tab-sounds", |ui| {
			design::slider_row(
				ui,
				"notification-settings-notification-settings-sound-volume",
				Some(
					"notification-settings-notification-settings-adjusts-the-volume-of-all-notification-sounds-and-ringtones",
				),
				&mut self.notification_options.volume,
				0..=100,
				"%",
			);
			design::card_divider(ui);
			design::switch(
				ui,
				"notification-settings-notification-settings-disable-all-notification-sounds",
				Some(
					"notification-settings-notification-settings-disables-notification-sounds-your-individual-sound-preferences-are-saved",
				),
				&mut self.notification_options.disable_sounds,
			);
			design::card_divider(ui);
			let sounds = vec![
				(
					"notification-settings-sound-new-message",
					&mut self.notification_options.new_message,
					Sound::Message,
				),
				(
					"notification-settings-sound-current-channel",
					&mut self.notification_options.current_channel,
					Sound::CurrentChannel,
				),
				(
					"notification-settings-sound-incoming-ring",
					&mut self.notification_options.incoming_ring,
					Sound::IncomingRing,
				),
				(
					"notification-settings-sound-outgoing-ring",
					&mut self.notification_options.outgoing_ring,
					Sound::OutgoingRing,
				),
				(
					"notification-settings-sound-microphone-muted",
					&mut self.notification_options.mute,
					Sound::Mute,
				),
				(
					"notification-settings-sound-microphone-unmuted",
					&mut self.notification_options.unmute,
					Sound::Unmute,
				),
				(
					"notification-settings-notification-settings-push-to-talk-activate",
					&mut self.notification_options.ptt_start,
					Sound::PttStart,
				),
				(
					"notification-settings-notification-settings-push-to-talk-deactivate",
					&mut self.notification_options.ptt_stop,
					Sound::PttStop,
				),
				(
					"notification-settings-sound-deafen",
					&mut self.notification_options.deafen,
					Sound::Deafen,
				),
				(
					"notification-settings-sound-undeafen",
					&mut self.notification_options.undeafen,
					Sound::Undeafen,
				),
				(
					"notification-settings-sound-camera-on",
					&mut self.notification_options.camera_on,
					Sound::CameraOn,
				),
				(
					"notification-settings-sound-screen-share-started",
					&mut self.notification_options.screen_share_on,
					Sound::ScreenShareOn,
				),
				(
					"notification-settings-sound-call-joined",
					&mut self.notification_options.user_join,
					Sound::UserJoin,
				),
				(
					"notification-settings-sound-user-left-call",
					&mut self.notification_options.user_leave,
					Sound::UserLeave,
				),
				(
					"notification-settings-sound-viewer-joined-stream",
					&mut self.notification_options.viewer_join,
					Sound::ViewerJoin,
				),
			];
			let preview = &mut self.notification_preview;
			let mut sound_row = |ui: &mut egui::Ui, (label, value, sound): (&str, &mut bool, _)| {
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing.x = 8.0;
					if crate::icons::button(
						ui,
						crate::icons::Icon::Speaker,
						28.0,
						"notification-settings-notification-settings-preview-sound",
					)
					.clicked()
					{
						*preview = Some(sound);
					}
					ui.vertical(|ui| design::switch(ui, label, None, value));
				});
			};
			// Messages and rings are what people silence; the call cues stay folded.
			let mut sounds = sounds.into_iter();
			ui.scope(|ui| {
				for sound in sounds.by_ref().take(3) {
					sound_row(ui, sound);
				}
			});
			let title = crate::i18n::translate_args(
				"settings-more-sounds",
				&[("count", &sounds.len().to_string())],
			);
			crate::settings_page::more(
				ui,
				"sounds",
				&title,
				"settings-more-sounds-description",
				|ui| {
					for sound in sounds {
						sound_row(ui, sound);
					}
				},
			);
			if !self.notification_sound_status.is_empty() {
				design::card_divider(ui);
				design::notice(ui, design::Level::Warning, self.notification_sound_status);
			}
		});
		design::group(ui, "notification-settings-tab-badges", |ui| {
			let supported = cfg!(any(
				target_os = "windows",
				target_os = "macos",
				target_os = "linux"
			));
			ui.add_enabled_ui(supported, |ui| {
				design::switch(
					ui,
					"notification-settings-notification-settings-enable-unread-message-badge",
					Some(if supported {
						"notification-settings-notification-settings-shows-a-red-badge-on-the-app-icon-when-you"
					} else {
						"notification-settings-notification-settings-app-icon-badges-are-not-available-on-this-platform-yet"
					}),
					&mut self.notification_options.unread_badge,
				);
			});
		});
	}
}
