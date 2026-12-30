use crate::{MessagingUi, design};
use egui::containers::panel::PanelState;
use model::ReadingPreferences;

impl MessagingUi {
	/// Shows or hides the server rail, from the setting, its shortcut or Reset layout.
	pub(super) fn set_server_list_hidden(&mut self, hidden: bool) {
		self.hide_server_list = hidden;
	}

	/// Whether the rail is hidden this frame. The folder settings dialog is drawn with the rail,
	/// so an open one keeps the rail until it closes; the rail then hides by itself.
	pub(super) fn server_list_hidden(&self) -> bool {
		self.hide_server_list && !self.folder_editor_open()
	}

	pub fn apply_reading_preferences(&mut self, ctx: &egui::Context, value: ReadingPreferences) {
		if !value.is_valid() {
			return;
		}
		self.reading_preferences = value;
		self.avatars.set_animation(value.animate_gifs);
		self.reading_sidebar_applied = None;
		let zoom = f32::from(value.zoom_percent) / 100.0;
		if (ctx.zoom_factor() - zoom).abs() > 0.001 {
			// egui applies zoom after this pass, not synchronously inside the settings menu.
			self.reading_zoom_pending = true;
			ctx.set_zoom_factor(zoom);
		}
		ctx.request_repaint();
	}

	/// Called once per desktop frame, before loading preferences, including on sign-in.
	pub fn sync_reading_zoom(&mut self, ctx: &egui::Context) {
		self.avatars
			.set_animation(self.reading_preferences.animate_gifs);
		if std::mem::take(&mut self.reading_zoom_pending) {
			return;
		}
		let percent = (ctx.zoom_factor() * 100.0).round().clamp(50.0, 150.0) as u16;
		self.reading_preferences.zoom_percent = percent;
		let zoom = f32::from(percent) / 100.0;
		if (ctx.zoom_factor() - zoom).abs() > 0.001 {
			ctx.set_zoom_factor(zoom);
		}
	}

	/// Zoom row shared by the settings page and the signed-out appearance menu.
	pub(crate) fn zoom_row(&mut self, ui: &mut egui::Ui, value: &mut ReadingPreferences) {
		let mut zoom = self.reading_zoom_draft.unwrap_or(value.zoom_percent);
		let response = design::slider_row(
			ui,
			"reading-zoom-row-zoom",
			Some("reading-zoom-row-scales-text-and-controls-across-the-app"),
			&mut zoom,
			50..=150,
			"%",
		);
		// Applying zoom rescales this slider under the pointer, so commit only
		// once the drag ends; keyboard nudges apply immediately.
		if response.dragged() {
			self.reading_zoom_draft = Some(zoom);
		} else {
			self.reading_zoom_draft = None;
			value.zoom_percent = zoom;
		}
	}

	/// Sidebar width, member lists and server list: the Layout section of the Appearance page.
	pub fn layout_settings(&mut self, ui: &mut egui::Ui, demo: bool) {
		let mut value = self.reading_preferences;
		let mut show_servers = !self.hide_server_list;
		let reset = design::group_with_reset(
			ui,
			"reading-layout-settings-layout",
			"reading-layout-settings-reset-layout",
			|ui| {
				self.layout_preview(ui);
				ui.add_space(4.0);
				design::slider_row(
					ui,
					"reading-layout-settings-sidebar-width",
					Some(
						"reading-layout-settings-channel-and-conversation-list-width-in-wide-windows",
					),
					&mut value.sidebar_width,
					190..=360,
					" px",
				);
				design::card_divider(ui);
				design::switch(
					ui,
					"reading-layout-settings-show-people-in-servers",
					Some("reading-layout-settings-keep-the-server-member-list-open"),
					&mut value.show_members,
				);
				design::card_divider(ui);
				design::switch(
					ui,
					"reading-layout-settings-show-people-in-direct-messages",
					Some("reading-layout-settings-keep-the-member-list-open-in-direct-messages"),
					&mut value.show_members_dms,
				);
				design::card_divider(ui);
				design::switch(
					ui,
					"reading-layout-settings-show-server-list",
					Some("reading-layout-settings-server-icons-left-of-the-channel-list"),
					&mut show_servers,
				);
			},
		);
		if show_servers == self.hide_server_list {
			self.set_server_list_hidden(!show_servers);
		}
		if reset {
			self.set_server_list_hidden(false);
			self.split_chat_widths = [0; 2];
			let defaults = ReadingPreferences::default();
			value.sidebar_width = defaults.sidebar_width;
			value.show_members = defaults.show_members;
			value.show_members_dms = defaults.show_members_dms;
			self.reading_save_requested = true;
		}
		self.reading_save_notice(ui, demo);
		if value != self.reading_preferences {
			self.apply_reading_preferences(ui.ctx(), value);
		}
	}

	/// Media, link and scrolling behaviour shown on the Chat page.
	pub fn chat_reading_settings(&mut self, ui: &mut egui::Ui, demo: bool) {
		let mut value = self.reading_preferences;
		let reset = design::group_with_reset(
			ui,
			"reading-chat-reading-settings-messages-and-media",
			"reading-chat-reading-settings-reset-chat",
			|ui| {
				self.message_author_rows(ui);
				design::card_divider(ui);
				design::switch(
					ui,
					"reading-chat-reading-settings-hide-image-and-gif-links",
					Some(
						"reading-chat-reading-settings-hide-standalone-links-when-their-image-or-gif-preview-is",
					),
					&mut value.hide_media_links,
				);
				design::card_divider(ui);
				let mut blur_spoilers = self.spoiler_media_style == model::SpoilerMediaStyle::Blur;
				if design::switch(
					ui,
					"reading-chat-reading-settings-blur-spoiler-media",
					Some("reading-chat-reading-settings-blur-spoiler-media-description"),
					&mut blur_spoilers,
				)
				.changed()
				{
					self.spoiler_media_style = if blur_spoilers {
						model::SpoilerMediaStyle::Blur
					} else {
						model::SpoilerMediaStyle::Button
					};
				}
				// Hidden kinds fold into rows that download nothing until opened one at a time.
				for (key, description, value) in [
					(
						"reading-chat-reading-settings-show-link-previews",
						"reading-chat-reading-settings-show-link-previews-description",
						&mut self.link_media.link_previews,
					),
					(
						"reading-chat-reading-settings-show-linked-media",
						"reading-chat-reading-settings-show-linked-media-description",
						&mut self.link_media.linked_media,
					),
					(
						"reading-chat-reading-settings-show-attachment-media",
						"reading-chat-reading-settings-show-attachment-media-description",
						&mut self.link_media.attachment_media,
					),
				] {
					design::card_divider(ui);
					design::switch(ui, key, Some(description), value);
				}
				design::card_divider(ui);
				design::switch(
					ui,
					"reading-chat-reading-settings-hide-blocked-messages",
					Some("reading-chat-reading-settings-hide-blocked-messages-description"),
					&mut self.hide_blocked_messages,
				);
				design::card_divider(ui);
				// Only does something together with the switch above.
				if self.hide_blocked_messages {
					design::switch(
						ui,
						"reading-chat-reading-settings-hide-ignored-messages",
						Some("reading-chat-reading-settings-hide-ignored-messages-description"),
						&mut self.hide_ignored_messages,
					);
					design::card_divider(ui);
				}
				// Appearance › Server tags hides tags everywhere; this switch then shows that it is off.
				let hidden_everywhere = self.cosmetics.hide_clan_tags;
				ui.add_enabled_ui(!hidden_everywhere, |ui| {
					let mut server_tags = !self.hide_chat_server_tags && !hidden_everywhere;
					if design::switch(
						ui,
						"reading-chat-reading-settings-show-server-tags",
						Some(if hidden_everywhere {
							"reading-chat-reading-settings-show-server-tags-hidden-everywhere"
						} else {
							"reading-chat-reading-settings-show-server-tags-description"
						}),
						&mut server_tags,
					)
					.changed()
					{
						self.hide_chat_server_tags = !server_tags;
					}
				});
				design::card_divider(ui);
				design::switch(
					ui,
					"reading-double-click-reaction",
					None,
					&mut value.double_click_reaction_enabled,
				);
				if value.double_click_reaction_enabled {
					design::row(ui, "emoji-picker-popup-emoji", None, |ui| {
						crate::design::Select::from_id_salt("double-click-reaction")
							.width(96.0)
							.selected_text(
								egui::RichText::new(value.double_click_emoji()).size(22.0),
							)
							.show_ui(ui, |ui| {
								for (index, emoji) in ReadingPreferences::DOUBLE_CLICK_REACTIONS
									.iter()
									.enumerate()
								{
									ui.selectable_value(
										&mut value.double_click_reaction,
										index as u8,
										egui::RichText::new(*emoji).size(22.0),
									);
								}
							});
					});
				}
				design::card_divider(ui);
				design::switch(
					ui,
					"reading-chat-reading-settings-confirm-before-opening-links",
					Some(
						"reading-chat-reading-settings-ask-before-opening-external-links-discord-links-always-open-directly",
					),
					&mut value.confirm_external_links,
				);
			},
		);
		design::group(
			ui,
			&crate::i18n::translate("reading-chat-reading-settings-scrolling"),
			|ui| {
				design::slider_row(
					ui,
					"reading-chat-reading-settings-scrolling-speed",
					Some(
						"reading-chat-reading-settings-mouse-wheel-and-trackpad-movement-100-is-the-default",
					),
					&mut value.scroll_speed_percent,
					25..=300,
					"%",
				);
				ui.add_space(10.0);
				design::switch(
					ui,
					"reading-chat-reading-settings-middle-click-scrolling",
					Some("reading-chat-reading-settings-middle-click-scrolling-description"),
					&mut value.middle_click_autoscroll,
				);
			},
		);
		if reset {
			let defaults = ReadingPreferences::default();
			value.hide_media_links = defaults.hide_media_links;
			self.hide_blocked_messages = false;
			self.hide_ignored_messages = false;
			self.hide_chat_server_tags = false;
			self.spoiler_media_style = model::SpoilerMediaStyle::default();
			self.link_media = model::LinkMediaPreferences::default();
			value.double_click_reaction_enabled = defaults.double_click_reaction_enabled;
			value.double_click_reaction = defaults.double_click_reaction;
			value.confirm_external_links = defaults.confirm_external_links;
			value.scroll_speed_percent = defaults.scroll_speed_percent;
			value.middle_click_autoscroll = defaults.middle_click_autoscroll;
			self.reading_save_requested = true;
		}
		self.reading_save_notice(ui, demo);
		if value != self.reading_preferences {
			self.apply_reading_preferences(ui.ctx(), value);
		}
	}

	/// Text, density and motion shown on the Accessibility page.
	pub fn accessibility_settings(&mut self, ui: &mut egui::Ui, demo: bool) {
		let mut value = self.reading_preferences;
		let reset = design::group_with_reset(
			ui,
			"fonts-show-typography",
			"settings-accessibility-reset",
			|ui| {
				self.custom_font.show(ui);
				for (label, size) in [
					("settings-text-size-chat", &mut self.text_sizes.chat),
					("settings-text-size-channels", &mut self.text_sizes.channels),
					("settings-text-size-members", &mut self.text_sizes.members),
				] {
					design::card_divider(ui);
					design::slider_row(ui, label, None, size, model::TextSizes::RANGE, "%");
				}
			},
		);
		design::group(ui, "settings-accessibility-density", |ui| {
			self.zoom_row(ui, &mut value);
			design::card_divider(ui);
			design::switch(
				ui,
				"reading-chat-reading-settings-compact-message-spacing",
				Some("reading-chat-reading-settings-tighter-gaps-between-message-groups"),
				&mut value.compact_messages,
			);
			design::card_divider(ui);
			ui.add_enabled_ui(value.compact_messages, |ui| {
				design::switch(
					ui,
					"reading-chat-reading-settings-show-avatars-in-compact-mode",
					Some("reading-chat-reading-settings-show-avatars-in-compact-mode-description"),
					&mut value.show_avatars_in_compact,
				);
			});
		});
		design::group(ui, "settings-motion", |ui| {
			design::row(
				ui,
				"settings-reduce-motion",
				Some("settings-reduce-motion-description"),
				|ui| {
					if let Some(selected) = design::segmented(
						ui,
						&[
							"settings-appearance-sync-with-system",
							"settings-reduce-motion-on",
							"settings-reduce-motion-off",
						],
						self.reduce_motion.index(),
					) && let Some(choice) = model::ReduceMotion::from_index(selected)
					{
						self.reduce_motion = choice;
					}
				},
			);
			design::card_divider(ui);
			design::switch(
				ui,
				"reading-chat-reading-settings-animate-gifs",
				Some("reading-chat-reading-settings-visible-chat-gifs-play-automatically"),
				&mut value.animate_gifs,
			);
			design::card_divider(ui);
			design::switch(
				ui,
				"reading-chat-reading-settings-smooth-scrolling",
				Some(
					"reading-chat-reading-settings-animate-wheel-movement-and-jumps-between-messages",
				),
				&mut value.smooth_scrolling,
			);
		});
		if reset {
			let defaults = ReadingPreferences::default();
			value.zoom_percent = defaults.zoom_percent;
			value.compact_messages = defaults.compact_messages;
			value.show_avatars_in_compact = defaults.show_avatars_in_compact;
			value.animate_gifs = defaults.animate_gifs;
			value.smooth_scrolling = defaults.smooth_scrolling;
			self.text_sizes = model::TextSizes::default();
			self.reduce_motion = model::ReduceMotion::default();
			self.reading_save_requested = true;
		}
		self.reading_save_notice(ui, demo);
		if value != self.reading_preferences {
			self.apply_reading_preferences(ui.ctx(), value);
		}
	}

	pub(super) fn reading_save_notice(&mut self, ui: &mut egui::Ui, demo: bool) {
		if !demo && self.reading_status.contains("could not") {
			design::notice(ui, design::Level::Warning, self.reading_status);
			if design::text_action(
				ui,
				&crate::i18n::translate(
					"reading-reading-save-notice-retry-saving-reading-settings",
				),
			)
			.clicked()
			{
				self.reading_save_requested = true;
			}
		}
	}

	/// `panel` is the resizable panel id and `reserved` the fixed width it holds besides the list.
	pub(super) fn prepare_reading_sidebar(
		&mut self,
		ui: &egui::Ui,
		panel: &str,
		reserved: f32,
	) -> f32 {
		// Preserve space for the conversation at high zoom. Temporary viewport limits
		// must not replace the user's preferred width on disk.
		let maximum = (ui.available_width() - reserved - 260.0).clamp(190.0, 360.0);
		let constrained = f32::from(self.reading_preferences.sidebar_width) > maximum;
		if self.reading_sidebar_applied != Some(self.reading_preferences.sidebar_width)
			|| self.reading_sidebar_constrained != constrained
		{
			ui.ctx()
				.data_mut(|data| data.remove::<PanelState>(ui.scope_id().with(panel)));
			self.reading_sidebar_applied = Some(self.reading_preferences.sidebar_width);
		}
		self.reading_sidebar_constrained = constrained;
		maximum
	}

	pub(super) fn record_reading_sidebar(&mut self, width: f32) {
		// Applying settings from within this panel invalidates its old geometry;
		// wait for the following frame before observing a user resize.
		if !self.reading_sidebar_constrained
			&& self.reading_sidebar_applied == Some(self.reading_preferences.sidebar_width)
			&& width.is_finite()
			&& (190.0..=360.0).contains(&width.round())
		{
			self.reading_preferences.sidebar_width = width.round() as u16;
			self.reading_sidebar_applied = Some(self.reading_preferences.sidebar_width);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn reading_controls_reset_retry_and_preserve_session_notification_opt_in() {
		fn labels(shape: &egui::Shape, found: &mut Vec<(String, egui::Rect)>) {
			match shape {
				egui::Shape::Text(text) => found.push((
					text.galley.job.text.clone(),
					text.galley.rect.translate(text.pos.to_vec2()),
				)),
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						labels(shape, found);
					}
				}
				_ => {}
			}
		}
		// Labels are looked up by their English text, whatever the host locale is.
		crate::i18n::set_current(crate::i18n::Language::English);
		let ctx = egui::Context::default();
		let mut view = MessagingUi {
			notifications_enabled: true,
			..Default::default()
		};
		let frame = |view: &mut MessagingUi, events| {
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(480.0, 3600.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					view.layout_settings(ui, false);
					view.accessibility_settings(ui, false);
					view.chat_reading_settings(ui, false);
				},
			);
			assert!(output.platform_output.commands.is_empty());
			let mut found = vec![];
			for shape in &output.shapes {
				labels(&shape.shape, &mut found);
			}
			output.drop_without_applying_deltas();
			found
		};
		let custom = ReadingPreferences {
			zoom_percent: 125,
			sidebar_width: 300,
			show_members: false,
			show_members_dms: false,
			compact_messages: true,
			show_avatars_in_compact: false,
			double_click_reaction_enabled: false,
			double_click_reaction: 0,
			animate_gifs: false,
			smooth_scrolling: true,
			scroll_speed_percent: 100,
			middle_click_autoscroll: true,
			hide_media_links: true,
			confirm_external_links: true,
		};
		view.apply_reading_preferences(&ctx, custom);
		for _ in 0..3 {
			frame(&mut view, vec![]);
		}
		assert!((ctx.zoom_factor() - 1.25).abs() < 0.001);
		assert_eq!(view.reading_preferences, custom);
		let found = frame(&mut view, vec![]);
		let people = found
			.iter()
			.find(|(text, _)| text == "Show People in servers")
			.unwrap()
			.1
			.center();
		for pressed in [true, false] {
			frame(
				&mut view,
				vec![
					egui::Event::PointerMoved(people),
					egui::Event::PointerButton {
						pos: people,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					},
				],
			);
		}
		assert!(view.reading_preferences.show_members);
		let found = frame(&mut view, vec![]);
		let smooth = found
			.iter()
			.find(|(text, _)| text == "Smooth scrolling")
			.unwrap()
			.1
			.center();
		for pressed in [true, false] {
			frame(
				&mut view,
				vec![
					egui::Event::PointerMoved(smooth),
					egui::Event::PointerButton {
						pos: smooth,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					},
				],
			);
		}
		assert!(!view.reading_preferences.smooth_scrolling);
		// Reset layout also brings back a hidden server list and the automatic column widths.
		view.hide_server_list = true;
		view.split_chat_widths = [480, 400];
		for _ in 0..2 {
			for label in ["Reset layout", "Reset accessibility", "Reset chat"] {
				let found = frame(&mut view, vec![]);
				let reset = found
					.iter()
					.find(|(text, _)| text == label)
					.unwrap()
					.1
					.center();
				for pressed in [true, false] {
					frame(
						&mut view,
						vec![
							egui::Event::PointerMoved(reset),
							egui::Event::PointerButton {
								pos: reset,
								button: egui::PointerButton::Primary,
								pressed,
								modifiers: egui::Modifiers::NONE,
							},
						],
					);
				}
			}
			assert_eq!(view.reading_preferences, ReadingPreferences::default());
			assert!(!view.hide_server_list);
			assert_eq!(view.split_chat_widths, [0; 2]);
			assert!(
				std::mem::take(&mut view.reading_save_requested),
				"Even an already-default reset overrides a pending startup load"
			);
			for _ in 0..2 {
				frame(&mut view, vec![]);
			}
		}
		assert!(
			view.notifications_enabled,
			"Reading defaults do not change OS notification consent"
		);
		view.reading_status = "Reading settings could not be saved";
		let found = frame(&mut view, vec![]);
		let retry = found
			.iter()
			.find(|(text, _)| text == "Retry saving reading settings")
			.unwrap()
			.1
			.center();
		for pressed in [true, false] {
			frame(
				&mut view,
				vec![
					egui::Event::PointerMoved(retry),
					egui::Event::PointerButton {
						pos: retry,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					},
				],
			);
		}
		assert!(view.reading_save_requested);
		view.apply_reading_preferences(
			&ctx,
			ReadingPreferences {
				zoom_percent: 151,
				..custom
			},
		);
		assert_eq!(view.reading_preferences, ReadingPreferences::default());
	}
}
