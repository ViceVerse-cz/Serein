//! Remappable application shortcuts and the device-local global push-to-talk binding.
use crate::design;
use egui::{Event, InputState, Key, Modifiers, RichText};
use model::{CustomBinding, KeyChord, KeybindAction, Keybinds};

/// Which row is recording its next key or mouse button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaptureTarget {
	BuiltIn(KeybindAction),
	Custom(usize),
}

fn localized_action(action: KeybindAction) -> String {
	crate::i18n::translate(match action {
		KeybindAction::ShowShortcuts => "keybinds-action-show-shortcuts",
		KeybindAction::OpenSettings => "keybinds-action-open-settings",
		KeybindAction::SwitchConversation => "keybinds-action-switch-conversation",
		KeybindAction::SearchConversation => "keybinds-action-search-conversation",
		KeybindAction::CloseOverlay => "keybinds-action-close-overlay",
		KeybindAction::NavigateBack => "keybinds-action-navigate-back",
		KeybindAction::NavigateForward => "keybinds-action-navigate-forward",
		KeybindAction::PreviousChannel => "keybinds-action-previous-channel",
		KeybindAction::NextChannel => "keybinds-action-next-channel",
		KeybindAction::PreviousUnreadChannel => "keybinds-action-previous-unread-channel",
		KeybindAction::NextUnreadChannel => "keybinds-action-next-unread-channel",
		KeybindAction::PreviousServer => "keybinds-action-previous-server",
		KeybindAction::NextServer => "keybinds-action-next-server",
		KeybindAction::ToggleServerList => "keybinds-action-toggle-server-list",
		KeybindAction::MarkChannelRead => "keybinds-action-mark-channel-read",
		KeybindAction::OpenEmojiPicker => "keybinds-action-open-emoji-picker",
		KeybindAction::OpenGifPicker => "keybinds-action-open-gif-picker",
		KeybindAction::OpenStickerPicker => "keybinds-action-open-sticker-picker",
		KeybindAction::SendMessage => "lib-ime-updates-text-send-message",
		KeybindAction::InsertNewLine => "keybinds-action-insert-new-line",
		KeybindAction::EditLastMessage => "keybinds-action-edit-last-message",
		KeybindAction::Bold => "keybinds-action-bold",
		KeybindAction::Italic => "keybinds-action-italic",
		KeybindAction::Underline => "keybinds-action-underline",
		KeybindAction::Strikethrough => "keybinds-action-strikethrough",
		KeybindAction::InlineCode => "keybinds-action-inline-code",
		KeybindAction::CodeBlock => "keybinds-action-code-block",
		KeybindAction::Spoiler => "attachments-spoiler-label",
		KeybindAction::PushToTalk => "voice-voice-popup-content-push-to-talk",
		KeybindAction::PushToMute => "keybinds-action-push-to-mute",
		KeybindAction::ToggleMute => "keybinds-action-toggle-mute",
		KeybindAction::ToggleDeafen => "keybinds-action-toggle-deafen",
		KeybindAction::CopyIssueDiagnostics => "keybinds-action-copy-issue-diagnostics",
	})
}

#[cfg(test)]
#[test]
fn action_labels_follow_locale_and_conflicts_use_the_same_label() {
	use crate::i18n::{self, Language};

	let previous = i18n::current();
	i18n::set_current(Language::English);
	let english = localized_action(KeybindAction::ShowShortcuts);
	i18n::set_current(Language::Polish);
	let polish = localized_action(KeybindAction::ShowShortcuts);
	let conflict = i18n::translate_args("keybinds-conflict", &[("name", &polish)]);
	i18n::set_current(previous);

	assert_ne!(english, polish);
	assert!(conflict.contains(polish.as_str()));
	assert!(!conflict.contains(english.as_str()));
}

const NAVIGATION: &[KeybindAction] = &[
	KeybindAction::ShowShortcuts,
	KeybindAction::OpenSettings,
	KeybindAction::SwitchConversation,
	KeybindAction::SearchConversation,
	KeybindAction::CloseOverlay,
	KeybindAction::NavigateBack,
	KeybindAction::NavigateForward,
	KeybindAction::PreviousChannel,
	KeybindAction::NextChannel,
	KeybindAction::PreviousUnreadChannel,
	KeybindAction::NextUnreadChannel,
	KeybindAction::PreviousServer,
	KeybindAction::NextServer,
	KeybindAction::ToggleServerList,
];
const CHAT: &[KeybindAction] = &[
	KeybindAction::MarkChannelRead,
	KeybindAction::OpenEmojiPicker,
	KeybindAction::OpenGifPicker,
	KeybindAction::OpenStickerPicker,
];
const MESSAGES: &[KeybindAction] = &[
	KeybindAction::SendMessage,
	KeybindAction::InsertNewLine,
	KeybindAction::EditLastMessage,
];
const FORMATTING: &[KeybindAction] = &[
	KeybindAction::Bold,
	KeybindAction::Italic,
	KeybindAction::Underline,
	KeybindAction::Strikethrough,
	KeybindAction::InlineCode,
	KeybindAction::CodeBlock,
	KeybindAction::Spoiler,
];
const VOICE: &[KeybindAction] = &[
	KeybindAction::ToggleMute,
	KeybindAction::ToggleDeafen,
	KeybindAction::PushToTalk,
	KeybindAction::PushToMute,
];

pub(super) fn show(
	ui: &mut egui::Ui,
	bindings: &mut Keybinds,
	capturing: &mut Option<CaptureTarget>,
	global_status: &str,
) {
	section(
		ui,
		"keybinds-section-navigation",
		"keybinds-section-navigation-description",
		NAVIGATION,
		bindings,
		capturing,
	);
	section(
		ui,
		"keybinds-section-chat",
		"keybinds-section-chat-description",
		CHAT,
		bindings,
		capturing,
	);
	section(
		ui,
		"keybinds-section-messages",
		"keybinds-section-messages-description",
		MESSAGES,
		bindings,
		capturing,
	);
	section(
		ui,
		"keybinds-section-formatting",
		"keybinds-section-formatting-description",
		FORMATTING,
		bindings,
		capturing,
	);
	section(
		ui,
		"keybinds-section-development",
		"keybinds-section-development-description",
		&[KeybindAction::CopyIssueDiagnostics],
		bindings,
		capturing,
	);
	show_voice(ui, bindings, capturing, global_status);
	ui.add_space(10.0);
	custom_section(ui, bindings, capturing);
}

pub(super) fn show_voice(
	ui: &mut egui::Ui,
	bindings: &mut Keybinds,
	capturing: &mut Option<CaptureTarget>,
	global_status: &str,
) {
	voice_section(ui, bindings, capturing);
	ui.add_space(10.0);
	let mut release = bindings
		.push_to_talk_release_ms
		.min(model::keybinds::MAX_PUSH_TO_TALK_RELEASE_MS);
	design::slider_row(
		ui,
		"keybinds-release-delay",
		Some("keybinds-release-delay-description"),
		&mut release,
		0..=model::keybinds::MAX_PUSH_TO_TALK_RELEASE_MS,
		" ms",
	);
	bindings.push_to_talk_release_ms = release;
	ui.add_space(10.0);
	design::switch(
		ui,
		"keybinds-show-voice-enable-global-keybinds",
		Some("keybinds-show-voice-use-voice-shortcuts-while-another-app-is-focused-when-off"),
		&mut bindings.global_enabled,
	);
	if bindings.global_enabled {
		design::hint(ui, global_status);
	}
	capture(ui, bindings, capturing);
}

fn voice_section(
	ui: &mut egui::Ui,
	bindings: &mut Keybinds,
	capturing: &mut Option<CaptureTarget>,
) {
	section(
		ui,
		"keybinds-section-voice",
		"keybinds-section-voice-description",
		VOICE,
		bindings,
		capturing,
	);
}

#[derive(Clone, Copy)]
struct ConflictNotice {
	target: CaptureTarget,
	conflicting_action: KeybindAction,
	time: f64,
}

/// The "Already bound" notices still showing, at most one per row. Several rows can be cleared in
/// one frame, for example when a reset default chord now clashes with more than one custom row.
#[derive(Clone, Default)]
struct ConflictNotices(Vec<ConflictNotice>);

/// How long an "Already bound" notice shows, in seconds.
const CONFLICT_NOTICE_SECONDS: f64 = 2.5;

/// Set on the frame a shortcut button starts capture, so the Enter or Space that
/// activated it from the keyboard is not recorded as the new binding.
#[derive(Clone, Copy, Default)]
struct CaptureStarted;

/// Lone side-modifier recording: the key that went down alone, recorded when it comes back up.
/// egui reports side modifiers only as physical key presses, so Ctrl+K arrives as ControlLeft
/// then K: the K press disarms and the combo is recorded instead.
#[derive(Clone, Default, Debug)]
struct SideCapture {
	armed: Option<Key>,
	/// Side keys seen down. A press while another is held is never alone, and nothing arms
	/// again until every one of them is released.
	held: u8,
	tainted: bool,
	/// Other keys held, tracked in event order, so a side press now is part of a combination.
	others: Vec<Key>,
}

fn is_side_key(key: Key) -> bool {
	model::keybinds::is_side_modifier(key.name())
}

fn side_bit(key: Key) -> u8 {
	model::keybinds::SIDE_MODIFIERS
		.iter()
		.position(|name| *name == key.name())
		.map_or(0, |index| 1 << index)
}

/// Advances recording by one egui event and returns the side key to bind, if any.
fn side_step(state: &mut SideCapture, event: &Event) -> Option<&'static str> {
	match event {
		Event::Key {
			key,
			pressed: true,
			repeat: false,
			..
		} if is_side_key(*key) => {
			state.tainted |= state.held != 0;
			state.held |= side_bit(*key);
			state.armed = (!state.tainted && state.others.is_empty()).then_some(*key);
		}
		Event::Key {
			key,
			pressed: false,
			..
		} if is_side_key(*key) => {
			state.held &= !side_bit(*key);
			let recorded = (state.armed == Some(*key)).then(|| key.name());
			state.armed = None;
			if state.held == 0 {
				state.tainted = false;
			}
			return recorded;
		}
		Event::Key {
			key,
			pressed,
			repeat: false,
			..
		} if !is_side_key(*key) => {
			// Bounded by the distinct keys a keyboard can hold at once.
			state.others.retain(|held| held != key);
			if *pressed {
				state.others.push(*key);
			}
			state.armed = None;
		}
		// egui-winit turns Ctrl+C/X/V into these instead of key presses.
		Event::PointerButton { pressed: true, .. } | Event::Copy | Event::Cut | Event::Paste(_) => {
			state.armed = None;
		}
		// Releases made in another app never arrive, so forget every key, as egui does.
		Event::WindowFocused(false) => *state = SideCapture::default(),
		_ => {}
	}
	None
}

fn side_capture_id() -> egui::Id {
	egui::Id::unique("keybind_side_capture")
}

/// The Wayland portal cannot fire an unmodified key, so a side modifier would be a dead binding.
fn side_keys_supported() -> bool {
	!(cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some())
}

fn capture(ui: &mut egui::Ui, bindings: &mut Keybinds, capturing: &mut Option<CaptureTarget>) {
	let Some(target) = *capturing else {
		return;
	};
	if ui
		.data_mut(|data| data.remove_temp::<CaptureStarted>(capture_started_id()))
		.is_some()
	{
		// Keys already down when recording starts mean a later side press is not alone.
		let (held, others) = ui.input(|input| {
			let held = input
				.keys_down
				.iter()
				.fold(0, |held, key| held | side_bit(*key));
			let others = input
				.keys_down
				.iter()
				.copied()
				.filter(|key| !is_side_key(*key))
				.collect();
			(held, others)
		});
		let side = SideCapture {
			held,
			tainted: held != 0,
			others,
			..SideCapture::default()
		};
		ui.data_mut(|data| data.insert_temp(side_capture_id(), side));
		return;
	}
	let action = match target {
		CaptureTarget::BuiltIn(action) => Some(action),
		CaptureTarget::Custom(index) => bindings.custom.get(index).map(|binding| binding.action),
	};
	let side_allowed = action.is_some_and(KeybindAction::is_global) && side_keys_supported();
	let mut side = ui.data_mut(|data| {
		data.get_temp_mut_or_default::<SideCapture>(side_capture_id())
			.clone()
	});
	let mut captured = None;
	let mut cancelled = false;
	for event in ui.input(|input| input.events.clone()) {
		if side_allowed && let Some(name) = side_step(&mut side, &event) {
			captured = Some(KeyChord::new(name, 0));
			break;
		}
		match event {
			Event::Key {
				key,
				pressed: true,
				repeat: false,
				modifiers,
				..
			} if !is_side_key(key) => {
				if key == Key::Escape {
					cancelled = true;
				} else if let Some(name) = key_name(key) {
					captured = Some(KeyChord::new(name, modifier_bits(modifiers)));
				}
				// A key with no binding name is ignored, and later events still update side
				// recording, so its release is not missed.
				if cancelled || captured.is_some() {
					break;
				}
			}
			// Left and right click stay reserved for pointing, so either one cancels.
			Event::PointerButton {
				button,
				pressed: true,
				modifiers,
				..
			} => {
				match button_name(button) {
					Some(name) => captured = Some(KeyChord::new(name, modifier_bits(modifiers))),
					None => cancelled = true,
				}
				break;
			}
			_ => {}
		}
	}
	ui.data_mut(|data| data.insert_temp(side_capture_id(), side));
	if cancelled || captured.is_some() {
		// The press that ended capture must not also act on the rest of this frame.
		ui.input_mut(|input| {
			input
				.events
				.retain(|event| !matches!(event, Event::PointerButton { pressed: true, .. }));
		});
	}
	if cancelled {
		*capturing = None;
	} else if let Some(chord) = captured {
		let conflict = match target {
			CaptureTarget::BuiltIn(action) => bindings.conflict(&chord, Some(action), None),
			CaptureTarget::Custom(index) => bindings.custom_conflict(index, &chord),
		};
		if let Some(other) = conflict {
			show_conflict(ui, target, other);
		} else {
			match target {
				CaptureTarget::BuiltIn(action) => *bindings.chord_mut(action) = chord,
				CaptureTarget::Custom(index) => {
					if let Some(binding) = bindings.custom.get_mut(index) {
						binding.chord = chord;
					}
				}
			}
			ui.data_mut(|data| {
				data.remove_temp::<ConflictNotices>(egui::Id::unique("keybind_conflict"));
			});
		}
		*capturing = None;
	}
}

/// Shows the "Already bound" notice on the row `target`.
fn show_conflict(ui: &egui::Ui, target: CaptureTarget, conflicting_action: KeybindAction) {
	let now = ui.input(|input| input.time);
	ui.data_mut(|data| {
		let mut notices: ConflictNotices = data
			.get_temp(egui::Id::unique("keybind_conflict"))
			.unwrap_or_default();
		// Expired notices and this row's older one go, so the list stays within the row count.
		notices.0.retain(|notice| {
			notice.target != target && now - notice.time < CONFLICT_NOTICE_SECONDS
		});
		notices.0.push(ConflictNotice {
			target,
			conflicting_action,
			time: now,
		});
		data.insert_temp(egui::Id::unique("keybind_conflict"), notices);
	});
	ui.ctx().request_repaint();
}

fn section(
	ui: &mut egui::Ui,
	title: &str,
	description: &str,
	actions: &[KeybindAction],
	bindings: &mut Keybinds,
	capturing: &mut Option<CaptureTarget>,
) {
	design::group(ui, title, |ui| {
		design::hint(ui, description);
		ui.add_space(4.0);
		for (index, action) in actions.iter().copied().enumerate() {
			if index > 0 {
				design::card_divider(ui);
			}
			row(ui, action, bindings, capturing);
		}
	});
}

fn row(
	ui: &mut egui::Ui,
	action: KeybindAction,
	bindings: &mut Keybinds,
	capturing: &mut Option<CaptureTarget>,
) {
	let colors = design::palette(ui);
	let target = CaptureTarget::BuiltIn(action);
	let active = *capturing == Some(target);
	let (blink_factor, fade_alpha, conflict_text) = conflict_visual(ui, target);

	ui.horizontal(|ui| {
		ui.set_min_height(46.0);
		ui.allocate_ui_with_layout(
			egui::vec2((ui.available_width() - 210.0).max(0.0), 46.0),
			egui::Layout::left_to_right(egui::Align::Center),
			|ui| {
				ui.label(localized_action(action));
				if bindings.builtin_is_global(action) && bindings.global_enabled {
					ui.label(
						RichText::new(crate::i18n::translate("keybinds-row-global"))
							.size(10.0)
							.color(design::accent_text_on_raised(ui)),
					);
				}
				side_needs_global_hint(ui, action, bindings.chord(action), bindings.global_enabled);
				if let Some(msg) = &conflict_text {
					let text_color = colors.danger.gamma_multiply(fade_alpha);
					ui.add_space(6.0);
					ui.label(RichText::new(msg).size(11.0).color(text_color));
				}
			},
		);
		ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
			if design::text_action(ui, &crate::i18n::translate("keybinds-row-reset")).clicked() {
				let default = Keybinds::default().chord(action).clone();
				// Reset must not create a duplicate: an older profile can hold the default chord
				// on another action (see settle_new_actions), leaving this row unassigned. An
				// empty default (an optional action) is the way to clear a row, so it never
				// clashes — several rows can be unassigned at once.
				if !default.key.is_empty()
					&& let Some(other) = bindings.conflict(&default, Some(action), None)
				{
					show_conflict(ui, target, other);
				} else {
					*bindings.chord_mut(action) = default;
					if *capturing == Some(target) {
						*capturing = None;
					}
					ui.data_mut(|data| {
						data.remove_temp::<ConflictNotices>(egui::Id::unique("keybind_conflict"));
					});
				}
			}
			if shortcut_button(ui, bindings.chord(action), active, blink_factor).clicked() {
				*capturing = Some(target);
				ui.data_mut(|data| {
					data.remove_temp::<ConflictNotices>(egui::Id::unique("keybind_conflict"));
					data.insert_temp(capture_started_id(), CaptureStarted);
				});
			}
		});
	});
}

/// Lone side modifiers are read only by the global key poller.
fn side_needs_global_hint(
	ui: &mut egui::Ui,
	action: KeybindAction,
	chord: &KeyChord,
	global_enabled: bool,
) {
	if action.is_global() && !global_enabled && model::keybinds::is_side_modifier(&chord.key) {
		ui.label(
			RichText::new(crate::i18n::translate(
				"keybinds-side-modifier-needs-global",
			))
			.size(11.0)
			.color(design::palette(ui).muted),
		);
	}
}

/// Final card: extra bindings the user adds on top of the fixed rows above.
fn custom_section(
	ui: &mut egui::Ui,
	bindings: &mut Keybinds,
	capturing: &mut Option<CaptureTarget>,
) {
	let remove = design::group(
		ui,
		&crate::i18n::translate("keybinds-custom-section-custom-bindings"),
		|ui| {
			design::hint(
				ui,
				&crate::i18n::translate(
					"keybinds-custom-section-add-extra-shortcuts-for-any-action-each-key-or-mouse-button-combination-can-only-be-used-once",
				),
			);
			ui.add_space(4.0);
			let mut remove = None;
			for index in 0..bindings.custom.len() {
				if index > 0 {
					design::card_divider(ui);
				}
				if custom_row(ui, index, bindings, capturing) {
					remove = Some(index);
				}
			}
			if !bindings.custom.is_empty() {
				ui.add_space(8.0);
			}
			let at_limit = bindings.custom.len() >= model::keybinds::MAX_CUSTOM_BINDINGS;
			ui.add_enabled_ui(!at_limit, |ui| {
				if design::secondary_button(
					ui,
					&crate::i18n::translate("keybinds-custom-section-add-binding"),
				)
				.clicked()
				{
					bindings.custom.push(CustomBinding {
						action: KeybindAction::ALL[0],
						chord: KeyChord::new("", 0),
					});
					ui.data_mut(|data| {
						data.remove_temp::<ConflictNotices>(egui::Id::unique("keybind_conflict"));
					});
				}
			});
			remove
		},
	);
	if let Some(index) = remove {
		bindings.custom.remove(index);
		*capturing = match *capturing {
			Some(CaptureTarget::Custom(captured)) if captured == index => None,
			Some(CaptureTarget::Custom(captured)) if captured > index => {
				Some(CaptureTarget::Custom(captured - 1))
			}
			other => other,
		};
		ui.data_mut(|data| {
			data.remove_temp::<ConflictNotices>(egui::Id::unique("keybind_conflict"));
		});
	}
}

fn custom_row(
	ui: &mut egui::Ui,
	index: usize,
	bindings: &mut Keybinds,
	capturing: &mut Option<CaptureTarget>,
) -> bool {
	let colors = design::palette(ui);
	let target = CaptureTarget::Custom(index);
	let active = *capturing == Some(target);
	let action = bindings.custom[index].action;
	let (blink_factor, fade_alpha, conflict_text) = conflict_visual(ui, target);
	let mut remove = false;

	ui.horizontal(|ui| {
		ui.set_min_height(46.0);
		ui.allocate_ui_with_layout(
			egui::vec2((ui.available_width() - 210.0).max(0.0), 46.0),
			egui::Layout::left_to_right(egui::Align::Center),
			|ui| {
				crate::design::Select::from_id_salt(("keybind-custom-action", index))
					.width((ui.available_width() - 12.0).clamp(80.0, 210.0))
					.selected_text(localized_action(action))
					.show_ui(ui, |ui| {
						for candidate in KeybindAction::ALL {
							ui.selectable_value(
								&mut bindings.custom[index].action,
								candidate,
								localized_action(candidate),
							);
						}
					});
				// A lone side modifier only works on voice actions.
				let binding = &mut bindings.custom[index];
				if !binding.action.is_global()
					&& model::keybinds::is_side_modifier(&binding.chord.key)
				{
					binding.chord = KeyChord::new("", 0);
				}
				// Picking another action, or a saved profile, can leave a row on a chord that
				// another action already uses. A cleared row is empty and skipped, so this runs once.
				let chord = bindings.custom[index].chord.clone();
				if chord != KeyChord::new("", 0)
					&& let Some(other) = bindings.custom_conflict(index, &chord)
				{
					bindings.custom[index].chord = KeyChord::new("", 0);
					show_conflict(ui, target, other);
				}
				if action.is_global() && bindings.global_enabled {
					ui.label(
						RichText::new(crate::i18n::translate("keybinds-row-global"))
							.size(10.0)
							.color(design::accent_text_on_raised(ui)),
					);
				}
				side_needs_global_hint(
					ui,
					action,
					&bindings.custom[index].chord,
					bindings.global_enabled,
				);
				if let Some(msg) = &conflict_text {
					let text_color = colors.danger.gamma_multiply(fade_alpha);
					ui.add_space(6.0);
					ui.label(RichText::new(msg).size(11.0).color(text_color));
				}
			},
		);
		ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
			if design::text_action(ui, &crate::i18n::translate("keybinds-custom-row-remove"))
				.clicked()
			{
				remove = true;
			}
			if shortcut_button(ui, &bindings.custom[index].chord, active, blink_factor).clicked() {
				*capturing = Some(target);
				ui.data_mut(|data| {
					data.remove_temp::<ConflictNotices>(egui::Id::unique("keybind_conflict"));
					data.insert_temp(capture_started_id(), CaptureStarted);
				});
			}
		});
	});
	remove
}

/// Blink strength, fade alpha and the conflict message for the row being captured.
fn conflict_visual(ui: &egui::Ui, target: CaptureTarget) -> (f32, f32, Option<String>) {
	let notices: Option<ConflictNotices> =
		ui.data(|data| data.get_temp(egui::Id::unique("keybind_conflict")));
	let Some(notice) =
		notices.and_then(|notices| notices.0.into_iter().find(|notice| notice.target == target))
	else {
		return (0.0, 0.0, None);
	};
	let elapsed = (ui.input(|input| input.time) - notice.time) as f32;
	const TOTAL_DURATION: f32 = CONFLICT_NOTICE_SECONDS as f32;
	const FADE_START: f32 = 1.0;
	if elapsed >= TOTAL_DURATION {
		return (0.0, 0.0, None);
	}
	ui.ctx().request_repaint();
	let blink_factor = if elapsed < 0.6 {
		let pulse = (elapsed * std::f32::consts::PI * 5.0).sin().abs();
		pulse * pulse
	} else {
		0.0
	};
	let fade_alpha = if elapsed < FADE_START {
		1.0
	} else {
		(1.0 - (elapsed - FADE_START) / (TOTAL_DURATION - FADE_START)).clamp(0.0, 1.0)
	};
	(
		blink_factor,
		fade_alpha,
		Some(crate::i18n::translate_args(
			"keybinds-conflict",
			&[("name", &localized_action(notice.conflicting_action))],
		)),
	)
}

fn modifier_bits(modifiers: Modifiers) -> u8 {
	let mut bits = 0;
	if modifiers.command {
		bits |= model::keybinds::PRIMARY;
	}
	if modifiers.shift {
		bits |= model::keybinds::SHIFT;
	}
	if modifiers.alt {
		bits |= model::keybinds::ALT;
	}
	if modifiers.ctrl && !modifiers.command {
		bits |= model::keybinds::CTRL;
	}
	bits
}

fn egui_modifiers(bits: u8) -> Modifiers {
	Modifiers {
		alt: bits & model::keybinds::ALT != 0,
		ctrl: bits & model::keybinds::CTRL != 0,
		shift: bits & model::keybinds::SHIFT != 0,
		mac_cmd: false,
		command: bits & model::keybinds::PRIMARY != 0,
	}
}

/// Extra Shift still matches, so a symbol that needs Shift on some layouts keeps working. Extra
/// Alt does not: Windows reports AltGr as Ctrl+Alt, and AltGr+Q must type @ rather than run
/// a Ctrl+Q shortcut.
/// Whether `chord` can fire while a text field has keyboard focus: a mouse button, an F-key, or a
/// chord with Ctrl, Cmd or Alt. A plain or Shift-only key would type text instead.
pub(crate) fn works_while_typing(chord: &KeyChord) -> bool {
	let function_key = chord
		.key
		.strip_prefix('F')
		.and_then(|number| number.parse::<u8>().ok())
		.is_some_and(|number| (1..=35).contains(&number));
	function_key
		|| model::keybinds::is_mouse_button(&chord.key)
		|| chord.modifiers
			& (model::keybinds::PRIMARY | model::keybinds::CTRL | model::keybinds::ALT)
			!= 0
}

pub(crate) fn pressed(input: &mut InputState, chord: &KeyChord) -> bool {
	let wanted = egui_modifiers(chord.modifiers);
	let modifiers_match = |modifiers: Modifiers| {
		modifiers.matches_logically(wanted) && (wanted.alt || !modifiers.alt)
	};
	if let Some(button) = button_from_name(&chord.key) {
		return consume_button(input, button, modifiers_match);
	}
	let Some(key) = key_name_to_egui(&chord.key) else {
		return false;
	};
	let matched = input.events.iter().any(|event| {
		matches!(event, Event::Key { key: event_key, pressed: true, modifiers, .. }
			if *event_key == key && modifiers_match(*modifiers))
	});
	matched && input.consume_key(wanted, key)
}

pub(crate) fn pressed_exact(input: &mut InputState, chord: &KeyChord) -> bool {
	if let Some(button) = button_from_name(&chord.key) {
		return consume_button(input, button, |modifiers| {
			modifier_bits(modifiers) == chord.modifiers
		});
	}
	let Some(key) = key_name_to_egui(&chord.key) else {
		return false;
	};
	let matched = input.events.iter().any(|event| {
		matches!(event, Event::Key { key: event_key, pressed: true, repeat: false, modifiers, .. }
			if *event_key == key && modifier_bits(*modifiers) == chord.modifiers)
	});
	matched && input.consume_key(egui_modifiers(chord.modifiers), key)
}

/// Removes this frame's presses of `button` when one matches, like `consume_key`.
fn consume_button(
	input: &mut InputState,
	button: egui::PointerButton,
	matches: impl Fn(Modifiers) -> bool,
) -> bool {
	let matched = input.events.iter().any(|event| {
		matches!(event, Event::PointerButton { button: pressed_button, pressed: true, modifiers, .. }
			if *pressed_button == button && matches(*modifiers))
	});
	if matched {
		input.events.retain(|event| {
			!matches!(event, Event::PointerButton { button: pressed_button, pressed: true, .. }
				if *pressed_button == button)
		});
	}
	matched
}

/// Whether `chord` is held. A hold starts like `pressed`, where extra Alt never matches. Once
/// `holding`, extra modifiers no longer end it: Alt+Tab, Shift or Ctrl pressed over a
/// push-to-talk key keep transmitting until the key or one of its own modifiers is released.
pub(crate) fn down(input: &InputState, chord: &KeyChord, holding: bool) -> bool {
	if holding && continues(input, chord) {
		return keeps(chord, input.modifiers);
	}
	if !key_state(input, chord).0 {
		return false;
	}
	let wanted = egui_modifiers(chord.modifiers);
	input.modifiers.matches_logically(wanted) && (wanted.alt || !input.modifiers.alt)
}

/// Whether a hold of `chord` from the last frame may go on into this one. A release and a new
/// press in one frame start a new hold, which must match exactly. That goes for the chord's
/// own modifiers too, seen in the frame's modifier changes.
pub(crate) fn continues(input: &InputState, chord: &KeyChord) -> bool {
	let (held, released) = key_state(input, chord);
	held && !released
		&& input.events.iter().all(|event| match event {
			Event::ModifiersChanged(modifiers) => keeps(chord, *modifiers),
			_ => true,
		})
}

/// Whether the key or button of `chord` is down without a release this frame, so it has stayed
/// down since an earlier frame or was just pressed.
pub(crate) fn still_down(input: &InputState, chord: &KeyChord) -> bool {
	let (held, released) = key_state(input, chord);
	held && !released
}

/// Whether the key or button of `chord` is down, and whether it was released this frame.
fn key_state(input: &InputState, chord: &KeyChord) -> (bool, bool) {
	match button_from_name(&chord.key) {
		Some(button) => (
			input.pointer.button_down(button),
			input.pointer.button_released(button),
		),
		None => key_name_to_egui(&chord.key).map_or((false, false), |key| {
			(input.key_down(key), input.key_released(key))
		}),
	}
}

/// Whether every modifier `chord` names is down, whatever else is. Each modifier on its own:
/// on macOS, `modifier_bits` drops Ctrl while Command is down.
fn keeps(chord: &KeyChord, modifiers: Modifiers) -> bool {
	let needs = |bit| chord.modifiers & bit != 0;
	(!needs(model::keybinds::PRIMARY) || modifiers.command)
		&& (!needs(model::keybinds::CTRL) || modifiers.ctrl)
		&& (!needs(model::keybinds::SHIFT) || modifiers.shift)
		&& (!needs(model::keybinds::ALT) || modifiers.alt)
}

fn chord_parts(chord: &KeyChord) -> Vec<String> {
	let mut parts: Vec<String> = Vec::new();
	if chord.modifiers & model::keybinds::PRIMARY != 0 {
		parts.push(
			if cfg!(target_os = "macos") {
				"⌘"
			} else {
				"Ctrl"
			}
			.into(),
		);
	}
	if chord.modifiers & model::keybinds::CTRL != 0 {
		parts.push("Ctrl".into());
	}
	if chord.modifiers & model::keybinds::ALT != 0 {
		parts.push(
			if cfg!(target_os = "macos") {
				"⌥"
			} else {
				"Alt"
			}
			.into(),
		);
	}
	if chord.modifiers & model::keybinds::SHIFT != 0 {
		parts.push("Shift".into());
	}
	parts.push(display_key(&chord.key));
	parts
}

fn shortcut_button(
	ui: &mut egui::Ui,
	chord: &KeyChord,
	active: bool,
	blink: f32,
) -> egui::Response {
	let colors = design::palette(ui);
	let (rect, response) = ui.allocate_exact_size(egui::vec2(152.0, 34.0), egui::Sense::click());
	let fill = if active {
		colors.accent.gamma_multiply(0.18)
	} else if blink > 0.0 {
		colors.danger.gamma_multiply(0.12 + 0.18 * blink)
	} else if response.hovered() {
		colors.hover
	} else {
		colors.raised
	};
	let border_color = if active {
		colors.accent
	} else if blink > 0.0 {
		colors.danger.gamma_multiply(0.4 + 0.6 * blink)
	} else {
		colors.border
	};
	let stroke_width = if active || blink > 0.0 { 1.5 } else { 1.0 };
	ui.painter().rect(
		rect,
		6,
		fill,
		egui::Stroke::new(stroke_width, border_color),
		egui::StrokeKind::Inside,
	);
	if active {
		ui.painter().text(
			rect.center(),
			egui::Align2::CENTER_CENTER,
			crate::i18n::translate("keybinds-press-keys"),
			egui::FontId::new(12.0, design::medium_family(ui.ctx())),
			colors.text_strong,
		);
		return response;
	}

	let font = egui::FontId::new(11.0, design::medium_family(ui.ctx()));
	let labels = chord_parts(chord);
	let widths: Vec<f32> = labels
		.iter()
		.map(|label| {
			ui.painter()
				.layout_no_wrap(label.clone(), font.clone(), colors.text_strong)
				.size()
				.x
				+ 14.0
		})
		.collect();
	let total = widths.iter().sum::<f32>() + (widths.len().saturating_sub(1) as f32 * 4.0);
	let mut x = rect.center().x - total * 0.5;
	for (label, width) in labels.iter().zip(widths) {
		let key_rect = egui::Rect::from_min_size(
			egui::pos2(x, rect.center().y - 12.0),
			egui::vec2(width, 24.0),
		);
		ui.painter().rect_filled(
			egui::Rect::from_min_max(
				key_rect.left_top(),
				key_rect.right_bottom() + egui::vec2(0.0, 2.0),
			),
			4,
			colors.border,
		);
		let face = key_rect.translate(egui::vec2(0.0, -1.0));
		ui.painter().rect(
			face,
			4,
			colors.chat,
			egui::Stroke::new(1.0, colors.border),
			egui::StrokeKind::Inside,
		);
		let galley = ui
			.painter()
			.layout_no_wrap(label.clone(), font.clone(), colors.text_strong);
		ui.painter().galley(
			face.center() - galley.size() * 0.5,
			galley,
			colors.text_strong,
		);
		x += width + 4.0;
	}
	response
}

fn display_key(name: &str) -> String {
	match name {
		"" => crate::i18n::translate("keybinds-unassigned"),
		"ArrowUp" => "↑".into(),
		"ArrowDown" => "↓".into(),
		"ArrowLeft" => "←".into(),
		"ArrowRight" => "→".into(),
		"Escape" => "Esc".into(),
		"Enter" => "↵".into(),
		"Slash" => "/".into(),
		"PageDown" => "PgDn".into(),
		"PageUp" => "PgUp".into(),
		"Insert" => "Ins".into(),
		"MediaPlayPause" => "Play / Pause".into(),
		"MediaTrackNext" => "Next Track".into(),
		"MediaTrackPrevious" => "Previous Track".into(),
		"MediaStop" => "Media Stop".into(),
		"AudioVolumeMute" => "Volume Mute".into(),
		"AudioVolumeDown" => "Volume Down".into(),
		"AudioVolumeUp" => "Volume Up".into(),
		"CapsLock" => "Caps Lock".into(),
		"NumLock" => "Num Lock".into(),
		"ScrollLock" => "Scroll Lock".into(),
		"PrintScreen" => "PrtSc".into(),
		"Menu" => "Menu".into(),
		"Fn" => "Fn".into(),
		"ControlLeft" if cfg!(target_os = "macos") => "Left Control".into(),
		"ControlRight" if cfg!(target_os = "macos") => "Right Control".into(),
		"AltLeft" if cfg!(target_os = "macos") => "Left Option".into(),
		"AltRight" if cfg!(target_os = "macos") => "Right Option".into(),
		"ControlLeft" => "Left Ctrl".into(),
		"ControlRight" => "Right Ctrl".into(),
		"ShiftLeft" => "Left Shift".into(),
		"ShiftRight" => "Right Shift".into(),
		"AltLeft" => "Left Alt".into(),
		"AltRight" => "Right Alt".into(),
		"MouseMiddle" => "Mouse 3".into(),
		"MouseExtra1" => "Mouse 4".into(),
		"MouseExtra2" => "Mouse 5".into(),
		"OpenBracket" => "[".into(),
		"CloseBracket" => "]".into(),
		"OpenCurlyBracket" => "{".into(),
		"CloseCurlyBracket" => "}".into(),
		"Backslash" => "\\".into(),
		"IntlBackslash" => "\\".into(),
		"Semicolon" => ";".into(),
		"Colon" => ":".into(),
		"Quote" => "'".into(),
		"Backtick" => "`".into(),
		"Minus" => "-".into(),
		"Equals" => "=".into(),
		"Comma" => ",".into(),
		"Period" => ".".into(),
		"Plus" => "+".into(),
		"Pipe" => "|".into(),
		"Questionmark" => "?".into(),
		"Exclamationmark" => "!".into(),
		name if name
			.strip_prefix("Num")
			.is_some_and(|digit| digit.len() == 1) =>
		{
			name[3..].into()
		}
		other => other.to_uppercase(),
	}
}

fn capture_started_id() -> egui::Id {
	egui::Id::unique("keybind_capture_started")
}

/// Bindable mouse buttons, named for [`model::keybinds::is_mouse_button`].
const BUTTONS: &[(egui::PointerButton, &str)] = &[
	(egui::PointerButton::Middle, "MouseMiddle"),
	(egui::PointerButton::Extra1, "MouseExtra1"),
	(egui::PointerButton::Extra2, "MouseExtra2"),
];

fn button_name(button: egui::PointerButton) -> Option<&'static str> {
	BUTTONS
		.iter()
		.find(|(candidate, _)| *candidate == button)
		.map(|(_, name)| *name)
}

pub(crate) fn button_from_name(name: &str) -> Option<egui::PointerButton> {
	BUTTONS
		.iter()
		.find(|(_, candidate)| *candidate == name)
		.map(|(button, _)| *button)
}

fn key_name(key: Key) -> Option<&'static str> {
	KEYS.iter()
		.find(|(candidate, _)| *candidate == key)
		.map(|(_, name)| *name)
}

fn key_name_to_egui(name: &str) -> Option<Key> {
	KEYS.iter()
		.find(|(_, candidate)| *candidate == name)
		.map(|(key, _)| *key)
}

const KEYS: &[(Key, &str)] = &[
	(Key::ArrowDown, "ArrowDown"),
	(Key::ArrowLeft, "ArrowLeft"),
	(Key::ArrowRight, "ArrowRight"),
	(Key::ArrowUp, "ArrowUp"),
	(Key::Escape, "Escape"),
	(Key::Tab, "Tab"),
	(Key::Backspace, "Backspace"),
	(Key::Enter, "Enter"),
	(Key::Space, "Space"),
	(Key::Insert, "Insert"),
	(Key::Delete, "Delete"),
	(Key::Home, "Home"),
	(Key::End, "End"),
	(Key::PageUp, "PageUp"),
	(Key::PageDown, "PageDown"),
	(Key::Slash, "Slash"),
	(Key::Backtick, "Backtick"),
	(Key::Minus, "Minus"),
	(Key::Equals, "Equals"),
	(Key::Comma, "Comma"),
	(Key::Period, "Period"),
	(Key::Colon, "Colon"),
	(Key::Semicolon, "Semicolon"),
	(Key::Backslash, "Backslash"),
	(Key::IntlBackslash, "IntlBackslash"),
	(Key::Pipe, "Pipe"),
	(Key::Questionmark, "Questionmark"),
	(Key::Exclamationmark, "Exclamationmark"),
	(Key::OpenBracket, "OpenBracket"),
	(Key::CloseBracket, "CloseBracket"),
	(Key::OpenCurlyBracket, "OpenCurlyBracket"),
	(Key::CloseCurlyBracket, "CloseCurlyBracket"),
	(Key::Plus, "Plus"),
	(Key::Quote, "Quote"),
	(Key::Num0, "Num0"),
	(Key::Num1, "Num1"),
	(Key::Num2, "Num2"),
	(Key::Num3, "Num3"),
	(Key::Num4, "Num4"),
	(Key::Num5, "Num5"),
	(Key::Num6, "Num6"),
	(Key::Num7, "Num7"),
	(Key::Num8, "Num8"),
	(Key::Num9, "Num9"),
	(Key::A, "A"),
	(Key::B, "B"),
	(Key::C, "C"),
	(Key::D, "D"),
	(Key::E, "E"),
	(Key::F, "F"),
	(Key::G, "G"),
	(Key::H, "H"),
	(Key::I, "I"),
	(Key::J, "J"),
	(Key::K, "K"),
	(Key::L, "L"),
	(Key::M, "M"),
	(Key::N, "N"),
	(Key::O, "O"),
	(Key::P, "P"),
	(Key::Q, "Q"),
	(Key::R, "R"),
	(Key::S, "S"),
	(Key::T, "T"),
	(Key::U, "U"),
	(Key::V, "V"),
	(Key::W, "W"),
	(Key::X, "X"),
	(Key::Y, "Y"),
	(Key::Z, "Z"),
	(Key::F1, "F1"),
	(Key::F2, "F2"),
	(Key::F3, "F3"),
	(Key::F4, "F4"),
	(Key::F5, "F5"),
	(Key::F6, "F6"),
	(Key::F7, "F7"),
	(Key::F8, "F8"),
	(Key::F9, "F9"),
	(Key::F10, "F10"),
	(Key::F11, "F11"),
	(Key::F12, "F12"),
	(Key::F13, "F13"),
	(Key::F14, "F14"),
	(Key::F15, "F15"),
	(Key::F16, "F16"),
	(Key::F17, "F17"),
	(Key::F18, "F18"),
	(Key::F19, "F19"),
	(Key::F20, "F20"),
	(Key::F21, "F21"),
	(Key::F22, "F22"),
	(Key::F23, "F23"),
	(Key::F24, "F24"),
	(Key::BrowserBack, "BrowserBack"),
	(Key::BrowserForward, "BrowserForward"),
	(Key::BrowserRefresh, "BrowserRefresh"),
	(Key::BrowserSearch, "BrowserSearch"),
	(Key::BrowserHome, "BrowserHome"),
	(Key::BrowserFavorites, "BrowserFavorites"),
	(Key::BrowserStop, "BrowserStop"),
	(Key::MediaPlayPause, "MediaPlayPause"),
	(Key::MediaTrackNext, "MediaTrackNext"),
	(Key::MediaTrackPrevious, "MediaTrackPrevious"),
	(Key::MediaStop, "MediaStop"),
	(Key::AudioVolumeMute, "AudioVolumeMute"),
	(Key::AudioVolumeDown, "AudioVolumeDown"),
	(Key::AudioVolumeUp, "AudioVolumeUp"),
	(Key::LaunchMail, "LaunchMail"),
	(Key::LaunchApp1, "LaunchApp1"),
	(Key::LaunchApp2, "LaunchApp2"),
	(Key::CapsLock, "CapsLock"),
	(Key::NumLock, "NumLock"),
	(Key::ScrollLock, "ScrollLock"),
	(Key::PrintScreen, "PrintScreen"),
	(Key::Pause, "Pause"),
	(Key::Menu, "Menu"),
	(Key::Fn, "Fn"),
	(Key::Eject, "Eject"),
	(Key::Help, "Help"),
	(Key::Power, "Power"),
	(Key::Sleep, "Sleep"),
	(Key::Clear, "Clear"),
];

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_action_name_resolves_to_a_catalog_key() {
		// A renamed mapping would otherwise fall back to English in every language.
		for action in KeybindAction::ALL {
			assert!(
				crate::i18n::try_translate_args(
					match action {
						KeybindAction::ShowShortcuts => "keybinds-action-show-shortcuts",
						KeybindAction::OpenSettings => "keybinds-action-open-settings",
						KeybindAction::SwitchConversation => "keybinds-action-switch-conversation",
						KeybindAction::SearchConversation => "keybinds-action-search-conversation",
						KeybindAction::CloseOverlay => "keybinds-action-close-overlay",
						KeybindAction::NavigateBack => "keybinds-action-navigate-back",
						KeybindAction::NavigateForward => "keybinds-action-navigate-forward",
						KeybindAction::PreviousChannel => "keybinds-action-previous-channel",
						KeybindAction::NextChannel => "keybinds-action-next-channel",
						KeybindAction::PreviousUnreadChannel =>
							"keybinds-action-previous-unread-channel",
						KeybindAction::NextUnreadChannel => "keybinds-action-next-unread-channel",
						KeybindAction::PreviousServer => "keybinds-action-previous-server",
						KeybindAction::NextServer => "keybinds-action-next-server",
						KeybindAction::ToggleServerList => "keybinds-action-toggle-server-list",
						KeybindAction::MarkChannelRead => "keybinds-action-mark-channel-read",
						KeybindAction::OpenEmojiPicker => "keybinds-action-open-emoji-picker",
						KeybindAction::OpenGifPicker => "keybinds-action-open-gif-picker",
						KeybindAction::OpenStickerPicker => "keybinds-action-open-sticker-picker",
						KeybindAction::SendMessage => "lib-ime-updates-text-send-message",
						KeybindAction::InsertNewLine => "keybinds-action-insert-new-line",
						KeybindAction::EditLastMessage => "keybinds-action-edit-last-message",
						KeybindAction::Bold => "keybinds-action-bold",
						KeybindAction::Italic => "keybinds-action-italic",
						KeybindAction::Underline => "keybinds-action-underline",
						KeybindAction::Strikethrough => "keybinds-action-strikethrough",
						KeybindAction::InlineCode => "keybinds-action-inline-code",
						KeybindAction::CodeBlock => "keybinds-action-code-block",
						KeybindAction::Spoiler => "attachments-spoiler-label",
						KeybindAction::PushToTalk => "voice-voice-popup-content-push-to-talk",
						KeybindAction::PushToMute => "keybinds-action-push-to-mute",
						KeybindAction::ToggleMute => "keybinds-action-toggle-mute",
						KeybindAction::ToggleDeafen => "keybinds-action-toggle-deafen",
						KeybindAction::CopyIssueDiagnostics =>
							"keybinds-action-copy-issue-diagnostics",
					},
					&[],
				)
				.is_some(),
				"missing catalog key for {action:?}"
			);
		}
	}

	#[test]
	fn a_voice_hold_survives_extra_modifiers_but_needs_its_own() {
		let ctx = egui::Context::default();
		let key = |key, pressed, modifiers| Event::Key {
			key,
			physical_key: None,
			pressed,
			repeat: false,
			modifiers,
		};
		// Returns `down` for `chord` this frame, fresh and while already holding.
		let frame = |chord: &KeyChord, modifiers: Modifiers, events: Vec<Event>| {
			let mut held = (false, false);
			let mut output = ctx.run_ui(
				egui::RawInput {
					events: [vec![Event::ModifiersChanged(modifiers)], events].concat(),
					..Default::default()
				},
				|ui| ui.input(|input| held = (down(input, chord, false), down(input, chord, true))),
			);
			output.textures_delta.clear();
			held
		};
		let v = KeyChord::new("V", 0);
		assert_eq!(
			frame(
				&v,
				Modifiers::NONE,
				vec![key(Key::V, true, Modifiers::NONE)]
			),
			(true, true)
		);
		// Alt goes down for Alt+Tab: a fresh Alt+V is not push-to-talk, a running hold continues.
		assert_eq!(frame(&v, Modifiers::ALT, vec![]), (false, true));
		assert_eq!(
			frame(&v, Modifiers::ALT, vec![key(Key::V, false, Modifiers::ALT)]),
			(false, false)
		);
		// A chord's own modifier still ends the hold when released.
		let ctrl_b = KeyChord::new("B", model::keybinds::PRIMARY);
		frame(
			&ctrl_b,
			Modifiers::COMMAND,
			vec![key(Key::B, true, Modifiers::COMMAND)],
		);
		// Command pressed over a held Ctrl+B leaves Ctrl down, so the hold continues.
		let ctrl_cmd = Modifiers {
			ctrl: true,
			mac_cmd: true,
			command: true,
			..Modifiers::NONE
		};
		let ctrl = KeyChord::new("B", model::keybinds::CTRL);
		frame(
			&ctrl,
			Modifiers::CTRL,
			vec![key(Key::B, true, Modifiers::CTRL)],
		);
		assert!(frame(&ctrl, ctrl_cmd, vec![]).1);
		// Command released and pressed again within one frame ends that hold too, so the
		// Command+Alt+B left at the end of the frame is a fresh press, not Command+B.
		let command_alt = Modifiers::COMMAND | Modifiers::ALT;
		assert_eq!(
			frame(
				&ctrl_b,
				command_alt,
				vec![
					Event::ModifiersChanged(Modifiers::ALT),
					Event::ModifiersChanged(command_alt)
				]
			),
			(false, false)
		);
		assert_eq!(frame(&ctrl_b, Modifiers::NONE, vec![]), (false, false));
	}

	#[test]
	fn default_push_to_talk_does_not_consume_typing() {
		let bindings = Keybinds::default();
		assert!(bindings.is_valid());
		assert_eq!(
			chord_parts(bindings.chord(KeybindAction::SwitchConversation)).join(" + "),
			if cfg!(target_os = "macos") {
				"⌘ + K"
			} else {
				"Ctrl + K"
			}
		);
		let ctx = egui::Context::default();
		let mut down_without_consuming = false;
		let mut output = ctx.run_ui(
			egui::RawInput {
				events: vec![Event::Key {
					key: Key::V,
					physical_key: None,
					pressed: true,
					repeat: false,
					modifiers: Modifiers::NONE,
				}],
				..Default::default()
			},
			|ui| {
				down_without_consuming = ui.input(|input| {
					down(input, bindings.chord(KeybindAction::PushToTalk), false)
						&& input.events.iter().any(|event| {
							matches!(
								event,
								Event::Key {
									key: Key::V,
									pressed: true,
									..
								}
							)
						})
				})
			},
		);
		output.textures_delta.clear();
		assert!(down_without_consuming);
	}

	#[test]
	fn conflicting_keybind_leaves_binding_unchanged() {
		let mut bindings = Keybinds::default();
		let mut capturing = Some(CaptureTarget::BuiltIn(KeybindAction::ToggleDeafen));
		let mute_chord = bindings.chord(KeybindAction::ToggleMute).clone();
		let deafen_before = bindings.chord(KeybindAction::ToggleDeafen).clone();

		let ctx = egui::Context::default();
		let mut output = ctx.run_ui(
			egui::RawInput {
				events: vec![Event::Key {
					key: Key::M,
					physical_key: None,
					pressed: true,
					repeat: false,
					modifiers: egui_modifiers(mute_chord.modifiers),
				}],
				..Default::default()
			},
			|ui| {
				capture(ui, &mut bindings, &mut capturing);
			},
		);
		output.textures_delta.clear();

		assert_eq!(capturing, None);
		assert_eq!(bindings.chord(KeybindAction::ToggleDeafen), &deafen_before);

		// Only a Toggle Mute row may repeat the in-app default, to add a global bind beside it.
		bindings.custom = [
			KeybindAction::ToggleDeafen,
			KeybindAction::Bold,
			KeybindAction::ToggleMute,
		]
		.map(|action| CustomBinding {
			action,
			chord: KeyChord::new("", 0),
		})
		.to_vec();
		for index in 0..bindings.custom.len() {
			let mut capturing = Some(CaptureTarget::Custom(index));
			capture_frame(
				&egui::Context::default(),
				vec![Event::Key {
					key: Key::M,
					physical_key: None,
					pressed: true,
					repeat: false,
					modifiers: egui_modifiers(mute_chord.modifiers),
				}],
				&mut bindings,
				&mut capturing,
			);
			assert_eq!(capturing, None);
		}
		let recorded: Vec<bool> = bindings
			.custom
			.iter()
			.map(|binding| binding.chord == mute_chord)
			.collect();
		assert_eq!(recorded, [false, false, true]);
	}

	/// Renders the custom bindings card for one frame and returns the context, so the conflict
	/// notice can be read back.
	fn custom_section_frame(bindings: &mut Keybinds) -> egui::Context {
		let ctx = egui::Context::default();
		let mut capturing = None;
		let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
			custom_section(ui, bindings, &mut capturing);
		});
		output.textures_delta.clear();
		ctx
	}

	fn conflict_notices(ctx: &egui::Context) -> Vec<(CaptureTarget, KeybindAction)> {
		let notices: Option<ConflictNotices> =
			ctx.data(|data| data.get_temp(egui::Id::unique("keybind_conflict")));
		notices
			.map(|notices| notices.0)
			.unwrap_or_default()
			.into_iter()
			.map(|notice| (notice.target, notice.conflicting_action))
			.collect()
	}

	#[test]
	fn custom_rows_on_the_other_default_voice_chord_are_cleared_each_with_a_notice() {
		let defaults = Keybinds::default();
		let mut bindings = Keybinds {
			custom: vec![
				CustomBinding {
					action: KeybindAction::ToggleDeafen,
					chord: defaults.toggle_mute.clone(),
				},
				CustomBinding {
					action: KeybindAction::ToggleMute,
					chord: defaults.toggle_deafen.clone(),
				},
			],
			..Default::default()
		};
		let ctx = custom_section_frame(&mut bindings);

		assert_eq!(bindings.custom[0].chord, KeyChord::new("", 0));
		assert_eq!(bindings.custom[1].chord, KeyChord::new("", 0));
		// Both rows were cleared in one frame, so each keeps its own notice.
		assert_eq!(
			conflict_notices(&ctx),
			[
				(CaptureTarget::Custom(0), KeybindAction::ToggleMute),
				(CaptureTarget::Custom(1), KeybindAction::ToggleDeafen),
			]
		);
	}

	#[test]
	fn custom_mute_row_keeps_the_in_app_default_mute_chord() {
		let mute = Keybinds::default().toggle_mute;
		let mut bindings = Keybinds {
			custom: vec![CustomBinding {
				action: KeybindAction::ToggleMute,
				chord: mute.clone(),
			}],
			..Default::default()
		};
		let ctx = custom_section_frame(&mut bindings);

		assert_eq!(bindings.custom[0].chord, mute);
		assert_eq!(conflict_notices(&ctx), []);
	}

	fn press(button: egui::PointerButton) -> Event {
		Event::PointerButton {
			pos: egui::pos2(100.0, 100.0),
			button,
			pressed: true,
			modifiers: Modifiers::NONE,
		}
	}

	fn capture_frame(
		ctx: &egui::Context,
		events: Vec<Event>,
		bindings: &mut Keybinds,
		capturing: &mut Option<CaptureTarget>,
	) {
		let mut output = ctx.run_ui(
			egui::RawInput {
				events,
				..Default::default()
			},
			|ui| capture(ui, bindings, capturing),
		);
		output.textures_delta.clear();
	}

	#[test]
	fn symbol_keys_bind_and_display() {
		assert_eq!(display_key("OpenBracket"), "[");
		assert_eq!(display_key("CloseBracket"), "]");
		assert_eq!(display_key("Backslash"), "\\");
		assert_eq!(display_key("Semicolon"), ";");
		assert_eq!(display_key("Quote"), "'");
		assert_eq!(display_key("Minus"), "-");
		assert_eq!(display_key("Slash"), "/");

		let mut bindings = Keybinds::default();
		let mut capturing = Some(CaptureTarget::BuiltIn(KeybindAction::PushToTalk));
		let ctx = egui::Context::default();
		capture_frame(
			&ctx,
			vec![Event::Key {
				key: Key::OpenBracket,
				physical_key: None,
				pressed: true,
				repeat: false,
				modifiers: Modifiers::COMMAND | Modifiers::SHIFT,
			}],
			&mut bindings,
			&mut capturing,
		);
		assert_eq!(capturing, None);
		assert_eq!(
			bindings.chord(KeybindAction::PushToTalk),
			&KeyChord::new(
				"OpenBracket",
				modifier_bits(Modifiers::COMMAND | Modifiers::SHIFT)
			)
		);
		let parts = chord_parts(bindings.chord(KeybindAction::PushToTalk));
		assert_eq!(parts.last().map(String::as_str), Some("["));
	}

	#[test]
	fn mouse_buttons_bind_and_hold() {
		assert_eq!(display_key("MouseMiddle"), "Mouse 3");
		assert_eq!(display_key("MouseExtra1"), "Mouse 4");
		assert_eq!(display_key("MouseExtra2"), "Mouse 5");
		for (button, name) in BUTTONS {
			assert!(model::keybinds::is_mouse_button(name));
			assert_eq!(button_from_name(name), Some(*button));
		}

		let mut bindings = Keybinds::default();
		let mut capturing = Some(CaptureTarget::BuiltIn(KeybindAction::PushToTalk));
		let ctx = egui::Context::default();
		capture_frame(
			&ctx,
			vec![press(egui::PointerButton::Extra1)],
			&mut bindings,
			&mut capturing,
		);
		assert_eq!(capturing, None);
		assert_eq!(
			bindings.chord(KeybindAction::PushToTalk),
			&KeyChord::new("MouseExtra1", 0)
		);

		let mut held = false;
		let mut output = ctx.run_ui(
			egui::RawInput {
				events: vec![press(egui::PointerButton::Extra1)],
				..Default::default()
			},
			|ui| {
				held =
					ui.input(|input| down(input, bindings.chord(KeybindAction::PushToTalk), false))
			},
		);
		output.textures_delta.clear();
		assert!(held);
	}

	#[test]
	fn push_to_mute_starts_unassigned() {
		let mut bindings = Keybinds::default();
		assert_eq!(
			chord_parts(bindings.chord(KeybindAction::PushToMute)),
			vec!["Unassigned"]
		);
		let ctx = egui::Context::default();
		let mut pressed_unassigned = true;
		let mut output = ctx.run_ui(
			egui::RawInput {
				events: vec![press(egui::PointerButton::Middle)],
				..Default::default()
			},
			|ui| {
				pressed_unassigned = ui.input_mut(|input| {
					pressed(input, bindings.chord(KeybindAction::PushToMute))
						|| down(input, bindings.chord(KeybindAction::PushToMute), false)
				});
			},
		);
		output.textures_delta.clear();
		assert!(!pressed_unassigned);

		let mut capturing = Some(CaptureTarget::BuiltIn(KeybindAction::PushToMute));
		capture_frame(
			&ctx,
			vec![press(egui::PointerButton::Extra2)],
			&mut bindings,
			&mut capturing,
		);
		assert_eq!(
			chord_parts(bindings.chord(KeybindAction::PushToMute)),
			vec!["Mouse 5"]
		);
	}

	#[test]
	fn pointing_buttons_cancel_capture() {
		let mut bindings = Keybinds::default();
		let ctx = egui::Context::default();
		for button in [egui::PointerButton::Primary, egui::PointerButton::Secondary] {
			let mut capturing = Some(CaptureTarget::BuiltIn(KeybindAction::ToggleMute));
			capture_frame(&ctx, vec![press(button)], &mut bindings, &mut capturing);
			assert_eq!(capturing, None);
		}
		assert_eq!(bindings, Keybinds::default());
	}

	#[test]
	fn activating_key_is_not_captured() {
		let mut bindings = Keybinds::default();
		let mut capturing = Some(CaptureTarget::BuiltIn(KeybindAction::PushToTalk));
		let enter = Event::Key {
			key: Key::Enter,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: Modifiers::NONE,
		};
		let ctx = egui::Context::default();
		ctx.data_mut(|data| data.insert_temp(capture_started_id(), CaptureStarted));
		capture_frame(&ctx, vec![enter], &mut bindings, &mut capturing);
		assert_eq!(
			capturing,
			Some(CaptureTarget::BuiltIn(KeybindAction::PushToTalk))
		);
		assert_eq!(bindings, Keybinds::default());
	}

	fn key(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
		Event::Key {
			key,
			physical_key: None,
			pressed,
			repeat: false,
			modifiers,
		}
	}

	/// Runs `before` with no capture, starts capturing `action` as a click does, then runs one
	/// frame per event list.
	fn record_after(
		action: KeybindAction,
		before: Vec<Event>,
		frames: Vec<Vec<Event>>,
	) -> (Keybinds, bool) {
		let mut bindings = Keybinds::default();
		let mut capturing = None;
		let ctx = egui::Context::default();
		capture_frame(&ctx, before, &mut bindings, &mut capturing);
		capturing = Some(CaptureTarget::BuiltIn(action));
		ctx.data_mut(|data| data.insert_temp(capture_started_id(), CaptureStarted));
		capture_frame(&ctx, Vec::new(), &mut bindings, &mut capturing);
		for events in frames {
			capture_frame(&ctx, events, &mut bindings, &mut capturing);
		}
		(bindings, capturing.is_some())
	}

	fn record(action: KeybindAction, frames: Vec<Vec<Event>>) -> (Keybinds, bool) {
		record_after(action, Vec::new(), frames)
	}

	#[test]
	fn lone_side_modifier_records_on_release() {
		let down = key(Key::ControlRight, true, Modifiers::CTRL);
		let up = key(Key::ControlRight, false, Modifiers::NONE);
		// Press and release in separate frames, and in one frame.
		for frames in [
			vec![vec![down.clone()], vec![up.clone()]],
			vec![vec![down.clone(), up.clone()]],
		] {
			let (bindings, still) = record(KeybindAction::PushToTalk, frames);
			// Wayland cannot fire a lone modifier, so it is not offered there.
			if !side_keys_supported() {
				assert!(still);
				assert_eq!(bindings, Keybinds::default());
				continue;
			}
			assert!(!still);
			assert_eq!(
				bindings.chord(KeybindAction::PushToTalk),
				&KeyChord::new("ControlRight", 0)
			);
			assert_eq!(
				chord_parts(bindings.chord(KeybindAction::PushToTalk))
					.last()
					.map(String::as_str),
				Some(if cfg!(target_os = "macos") {
					"Right Control"
				} else {
					"Right Ctrl"
				})
			);
		}
		// Non-voice rows wait for a real shortcut.
		let (bindings, still) = record(KeybindAction::Bold, vec![vec![down], vec![up]]);
		assert!(still);
		assert_eq!(bindings, Keybinds::default());
	}

	#[test]
	fn side_modifier_does_not_record_with_other_input() {
		let ctrl = |pressed| {
			key(
				Key::ControlLeft,
				pressed,
				if pressed {
					Modifiers::CTRL
				} else {
					Modifiers::NONE
				},
			)
		};
		// Ctrl+K records the combo, not Left Ctrl.
		let (bindings, still) = record(
			KeybindAction::PushToTalk,
			vec![
				vec![ctrl(true)],
				vec![key(Key::K, true, Modifiers::CTRL)],
				vec![ctrl(false)],
			],
		);
		assert!(!still);
		assert_eq!(
			bindings.chord(KeybindAction::PushToTalk),
			&KeyChord::new("K", modifier_bits(Modifiers::CTRL))
		);
		let shift = |pressed| key(Key::ShiftRight, pressed, Modifiers::NONE);
		let alt = |pressed| key(Key::AltLeft, pressed, Modifiers::NONE);
		for frames in [
			// Two side keys overlapping record neither.
			vec![
				vec![ctrl(true)],
				vec![shift(true)],
				vec![shift(false)],
				vec![ctrl(false)],
			],
			// A third side key while the first is still held is not alone either.
			vec![
				vec![ctrl(true)],
				vec![shift(true)],
				vec![shift(false)],
				vec![alt(true)],
				vec![alt(false)],
			],
			// egui-winit reports Ctrl+C as Copy, not a C press.
			vec![vec![ctrl(true)], vec![Event::Copy], vec![ctrl(false)]],
			// Focus moving to another app, where egui sees nothing, disarms.
			vec![
				vec![ctrl(true)],
				vec![Event::WindowFocused(false)],
				vec![ctrl(false)],
			],
			// A key already down when capture started has no press to arm it.
			vec![vec![ctrl(false)]],
		] {
			let (bindings, still) = record(KeybindAction::PushToTalk, frames);
			assert!(still);
			assert_eq!(bindings, Keybinds::default());
		}
		for before in [
			// Left Ctrl held from before the click makes a Right Shift tap an overlap too.
			vec![ctrl(true)],
			// So does any other key held from before the click.
			vec![key(Key::A, true, Modifiers::NONE)],
		] {
			let (bindings, still) = record_after(
				KeybindAction::PushToTalk,
				before,
				vec![vec![shift(true)], vec![shift(false)]],
			);
			assert!(still);
			assert_eq!(bindings, Keybinds::default());
		}
	}

	#[test]
	fn focus_loss_forgets_side_keys_released_elsewhere() {
		let shift = |pressed| key(Key::ShiftRight, pressed, Modifiers::NONE);
		// Left Ctrl goes down, focus leaves, and its release happens in another app.
		let (bindings, still) = record(
			KeybindAction::PushToTalk,
			vec![
				vec![key(Key::ControlLeft, true, Modifiers::CTRL)],
				vec![Event::WindowFocused(false)],
				vec![Event::WindowFocused(true)],
				vec![shift(true)],
				vec![shift(false)],
			],
		);
		if side_keys_supported() {
			assert!(!still);
			assert_eq!(
				bindings.chord(KeybindAction::PushToTalk),
				&KeyChord::new("ShiftRight", 0)
			);
		}
	}

	#[test]
	fn side_recording_follows_event_order_within_a_frame() {
		let rctrl = |pressed| key(Key::ControlRight, pressed, Modifiers::NONE);
		// F35 has no binding name, so only its effect on the side key is observed.
		let other = |pressed| key(Key::F35, pressed, Modifiers::NONE);
		for (frames, recorded) in [
			// A complete lone tap, then another key in the same frame: the tap counts.
			(vec![vec![rctrl(true), rctrl(false), other(true)]], true),
			// Another key held through the tap: not alone, though it is up by frame end.
			(
				vec![vec![other(true), rctrl(true), rctrl(false), other(false)]],
				false,
			),
			// An unbound key pressed and released in one frame leaves nothing held behind.
			(
				vec![
					vec![other(true), other(false)],
					vec![rctrl(true)],
					vec![rctrl(false)],
				],
				true,
			),
		] {
			let (bindings, still) = record(KeybindAction::PushToTalk, frames);
			let recorded = recorded && side_keys_supported();
			assert_eq!(still, !recorded);
			assert_eq!(
				bindings.chord(KeybindAction::PushToTalk) == &KeyChord::new("ControlRight", 0),
				recorded
			);
		}
	}
}
