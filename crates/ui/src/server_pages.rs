//! Server Tag, Boost Perks and Community pages, edited through the settings draft and save bar.
use crate::{ServerFile, avatars::Avatars, design, icons::Icon};
use client_core::State;
use egui::{Color32, RichText, Vec2};
use model::{Id, Patch, server_settings as settings, server_settings::Settings};

/// Boosts needed for each level.
const LEVELS: [u32; 3] = [2, 7, 14];

fn t(key: &str) -> String {
	crate::i18n::translate_if_key(key)
}
fn color(rgb: u32) -> Color32 {
	Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// A replacement banner or invite background waiting for the save bar.
#[derive(Default)]
pub(super) struct Art {
	pub edit: Patch<String>,
	pub preview: Option<egui::TextureHandle>,
}

// ---- Server tag ----

/// Badge names are the service's; the drawings are emoji stand-ins, not Discord's artwork.
const BADGES: [(&str, &str); 21] = [
	("server-tag-badge-sword", "⚔️"),
	("server-tag-badge-water-drop", "💧"),
	("server-tag-badge-skull", "💀"),
	("server-tag-badge-toadstool", "🍄"),
	("server-tag-badge-moon", "🌙"),
	("server-tag-badge-lightning", "⚡"),
	("server-tag-badge-leaf", "🍃"),
	("server-tag-badge-heart", "❤️"),
	("server-tag-badge-fire", "🔥"),
	("server-tag-badge-compass", "🧭"),
	("server-tag-badge-crosshairs", "🎯"),
	("server-tag-badge-flower", "🌸"),
	("server-tag-badge-force", "💥"),
	("server-tag-badge-gem", "💎"),
	("server-tag-badge-lava", "🌋"),
	("server-tag-badge-psychic", "🔮"),
	("server-tag-badge-smoke", "💨"),
	("server-tag-badge-snow", "❄️"),
	("server-tag-badge-sound", "🎵"),
	("server-tag-badge-sun", "☀️"),
	("server-tag-badge-wind", "🌀"),
];
/// Primary and secondary badge colors offered as presets.
const TAG_COLORS: [(u32, u32); 8] = [
	(0xff5c5c, 0x7a1021),
	(0xff9b3d, 0x8a3b05),
	(0xf7d64a, 0x8a6400),
	(0x5bd17a, 0x135c33),
	(0x4fc9e8, 0x0c4f73),
	(0x5b7cff, 0x1c2a8c),
	(0xb06bff, 0x4a1580),
	(0xd9dce3, 0x4b4f5c),
];

pub(super) fn tag(
	ui: &mut egui::Ui,
	state: &State,
	avatars: &mut Avatars,
	draft: &mut Settings,
	baseline: &Settings,
) {
	ui.set_max_width(ui.available_width().min(850.0));
	design::page_header(ui, "server-tag-title", Some("server-tag-subtitle"), |_| {});
	let unlocked = draft.has("GUILD_TAGS");
	if !unlocked {
		locked(ui, draft, "server-tag-locked", 3);
		ui.add_space(20.0);
	}
	ui.add_enabled_ui(unlocked, |ui| {
		design::group(ui, "server-tag-name", |ui| {
			ui.horizontal(|ui| {
				ui.spacing_mut().item_spacing.x = 12.0;
				ui.allocate_ui(egui::vec2(150.0, 38.0), |ui| {
					if design::input(
						ui,
						egui::TextEdit::singleline(&mut draft.tag)
							.char_limit(4)
							.hint_text("WUMP"),
					)
					.changed()
					{
						draft.tag.retain(char::is_alphanumeric);
						draft.tag = draft.tag.to_uppercase().chars().take(4).collect();
					}
				});
				tag_chip(ui, draft, 15.0);
			});
			design::hint(ui, "server-tag-name-detail");
		});
		if draft.tag != baseline.tag && !baseline.tag.is_empty() {
			ui.add_space(8.0);
			design::notice(ui, design::Level::Warning, "server-tag-reapply");
		}
		ui.add_space(16.0);
		design::group(ui, "server-tag-badge", |ui| {
			ui.horizontal_wrapped(|ui| {
				ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
				for (index, (name, emoji)) in (0u8..).zip(BADGES) {
					if badge_tile(ui, emoji, &t(name), draft.tag_badge == index) {
						draft.tag_badge = index;
					}
				}
			});
			design::hint(ui, "server-tag-badge-detail");
		});
		ui.add_space(16.0);
		design::group(ui, "server-tag-colors", |ui| {
			ui.horizontal_wrapped(|ui| {
				ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
				for (primary, secondary) in TAG_COLORS {
					let selected = draft.tag_primary == Some(primary)
						&& draft.tag_secondary == Some(secondary);
					if color_tile(ui, primary, secondary, selected) {
						draft.tag_primary = Some(primary);
						draft.tag_secondary = Some(secondary);
					}
				}
			});
			design::card_divider(ui);
			for (title, value, fallback) in [
				(
					"server-tag-color-primary",
					&mut draft.tag_primary,
					TAG_COLORS[5].0,
				),
				(
					"server-tag-color-secondary",
					&mut draft.tag_secondary,
					TAG_COLORS[5].1,
				),
			] {
				let current = value.unwrap_or(fallback);
				let mut rgb = [(current >> 16) as u8, (current >> 8) as u8, current as u8];
				ui.push_id(title, |ui| {
					design::row(ui, title, None, |ui| {
						if design::color_edit(ui, &mut rgb).changed() {
							*value = Some(u32::from_be_bytes([0, rgb[0], rgb[1], rgb[2]]));
						}
					});
				});
			}
		});
	});
	ui.add_space(16.0);
	design::group(ui, "server-tag-preview", |ui| {
		let Some(user) = &state.user else {
			return;
		};
		let p = design::palette(ui);
		ui.horizontal(|ui| {
			ui.spacing_mut().item_spacing.x = 12.0;
			let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), egui::Sense::hover());
			avatars.paint_user(ui, user, 40.0, rect, state.demo);
			ui.vertical(|ui| {
				ui.spacing_mut().item_spacing.y = 4.0;
				ui.horizontal(|ui| {
					ui.spacing_mut().item_spacing.x = 6.0;
					ui.label(design::medium(ui, &user.name, 15.0).color(p.text_strong));
					tag_chip(ui, draft, 12.0);
				});
				ui.label(RichText::new(t("server-tag-preview-message")).color(p.text));
			});
		});
	});
	if draft.visibility == Some(settings::PROFILE_PRIVATE) {
		ui.add_space(12.0);
		design::notice(ui, design::Level::Info, "server-tag-private");
	}
}
/// The tag as it appears beside a name: badge and letters on a small raised plate.
fn tag_chip(ui: &mut egui::Ui, draft: &Settings, size: f32) {
	let p = design::palette(ui);
	egui::Frame::new()
		.fill(p.selected)
		.corner_radius(5)
		.inner_margin(egui::Margin::symmetric(6, 2))
		.show(ui, |ui| {
			ui.spacing_mut().interact_size.y = size + 3.0;
			ui.horizontal(|ui| {
				ui.spacing_mut().item_spacing.x = 4.0;
				let (rect, _) =
					ui.allocate_exact_size(Vec2::splat(size + 3.0), egui::Sense::hover());
				let (_, emoji) = BADGES[usize::from(draft.tag_badge).min(BADGES.len() - 1)];
				paint_badge(ui, emoji, rect);
				let text = if draft.tag.is_empty() {
					"WUMP"
				} else {
					&draft.tag
				};
				ui.label(design::semibold(ui, text, size).color(p.text_strong));
			});
		});
}
fn paint_badge(ui: &egui::Ui, emoji: &str, rect: egui::Rect) {
	if let Some(image) = crate::emoji::image(ui.ctx(), emoji, rect.width()) {
		image.paint_at(ui, rect);
	}
}
/// A square choice with the selection ring every picker on these pages shares.
fn tile(ui: &mut egui::Ui, name: &str, selected: bool) -> (egui::Rect, bool) {
	let p = design::palette(ui);
	let (rect, response) = ui.allocate_exact_size(Vec2::splat(44.0), egui::Sense::click());
	response.widget_info(|| {
		egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), selected, name)
	});
	let hot = ui.is_enabled() && (response.hovered() || response.has_focus());
	let (width, edge) = if selected {
		(2.0, p.accent)
	} else {
		(1.0, if hot { p.text } else { p.border })
	};
	ui.painter().rect(
		rect,
		8,
		if hot || selected { p.hover } else { p.base },
		egui::Stroke::new(width, edge),
		egui::StrokeKind::Inside,
	);
	let clicked = response.clicked();
	response.on_hover_text(name);
	(rect, clicked)
}
fn badge_tile(ui: &mut egui::Ui, emoji: &str, name: &str, selected: bool) -> bool {
	let (rect, clicked) = tile(ui, name, selected);
	paint_badge(ui, emoji, rect.shrink(10.0));
	clicked
}
fn color_tile(ui: &mut egui::Ui, primary: u32, secondary: u32, selected: bool) -> bool {
	let (rect, clicked) = tile(ui, &format!("#{primary:06X} #{secondary:06X}"), selected);
	let center = rect.center();
	ui.painter().circle_filled(center, 13.0, color(secondary));
	ui.painter().circle_filled(center, 8.0, color(primary));
	clicked
}

// ---- Boosts ----

/// What a locked perk needs and how close the server is.
fn locked(ui: &mut egui::Ui, draft: &Settings, message: &str, level: u8) {
	let p = design::palette(ui);
	egui::Frame::new()
		.fill(p.accent.gamma_multiply(0.12))
		.stroke(egui::Stroke::new(1.0, p.accent.gamma_multiply(0.45)))
		.corner_radius(8)
		.inner_margin(egui::Margin::symmetric(14, 12))
		.show(ui, |ui| {
			ui.set_width(ui.available_width());
			ui.horizontal(|ui| {
				ui.spacing_mut().item_spacing.x = 10.0;
				let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::hover());
				crate::icons::paint(ui.painter(), Icon::Lock, rect, p.accent);
				let need = LEVELS[usize::from(level.clamp(1, 3)) - 1];
				let boosts = crate::i18n::translate_args(
					"server-boost-have",
					&[
						("have", &draft.boosts.to_string()),
						("need", &need.to_string()),
					],
				);
				ui.vertical(|ui| {
					ui.spacing_mut().item_spacing.y = 2.0;
					ui.add(
						egui::Label::new(design::medium(ui, t(message), 14.0).color(p.text_strong))
							.wrap(),
					);
					if message != "server-tag-locked" {
						ui.label(RichText::new(boosts).size(13.0).color(p.muted));
					}
				});
			});
		});
}
/// The boost count along a track with a mark at each level.
fn level_meter(ui: &mut egui::Ui, draft: &Settings) {
	let p = design::palette(ui);
	let (rect, response) =
		ui.allocate_exact_size(egui::vec2(ui.available_width(), 46.0), egui::Sense::hover());
	let track = egui::Rect::from_min_max(
		egui::pos2(rect.left() + 12.0, rect.top() + 9.0),
		egui::pos2(rect.right() - 12.0, rect.top() + 15.0),
	);
	// Equal thirds read better than a linear scale: the first level sits at two boosts.
	let mut reached = 0.0;
	let mut from = 0;
	for (index, need) in LEVELS.into_iter().enumerate() {
		let part = draft.boosts.saturating_sub(from).min(need - from) as f32 / (need - from) as f32;
		if index == 0 || reached >= index as f32 {
			reached = index as f32 + part;
		}
		from = need;
	}
	let reached = reached.max(f32::from(draft.boost_tier.min(3))) / 3.0;
	ui.painter().rect_filled(track, 3, p.base);
	let mut fill = track;
	fill.set_width(track.width() * reached.min(1.0));
	ui.painter().rect_filled(fill, 3, p.accent);
	for level in 0u8..=3 {
		let done = draft.boost_tier >= level;
		let x = egui::lerp(track.x_range(), f32::from(level) / 3.0);
		let at = egui::pos2(x, track.center().y);
		ui.painter()
			.circle_filled(at, 9.0, if done { p.accent } else { p.base });
		ui.painter().circle_stroke(
			at,
			9.0,
			egui::Stroke::new(1.0, if done { p.accent } else { p.border }),
		);
		if done {
			crate::icons::paint(
				ui.painter(),
				Icon::Check,
				egui::Rect::from_center_size(at, Vec2::splat(10.0)),
				Color32::WHITE,
			);
		}
		let label = if level == 0 {
			t("server-boost-level-none")
		} else {
			crate::i18n::translate_args("server-boost-level", &[("level", &level.to_string())])
		};
		let align = match level {
			0 => egui::Align2::LEFT_TOP,
			3 => egui::Align2::RIGHT_TOP,
			_ => egui::Align2::CENTER_TOP,
		};
		let x = match level {
			0 => rect.left(),
			3 => rect.right(),
			_ => x,
		};
		ui.painter().text(
			egui::pos2(x, track.bottom() + 11.0),
			align,
			label,
			egui::FontId::proportional(12.0),
			if draft.boost_tier == level {
				p.text_strong
			} else {
				p.muted
			},
		);
	}
	response.widget_info(|| {
		egui::WidgetInfo::labeled(
			egui::Role::ProgressIndicator,
			true,
			format!("{} / {}", draft.boosts, LEVELS[2]),
		)
	});
}

/// Returns the file to ask for, if a background is being changed.
pub(super) fn boosts(
	ui: &mut egui::Ui,
	state: &State,
	avatars: &mut Avatars,
	draft: &mut Settings,
	banner: &mut Art,
	splash: &mut Art,
	choosing: bool,
) -> Option<ServerFile> {
	ui.set_max_width(ui.available_width().min(850.0));
	design::page_header(
		ui,
		"server-boost-title",
		Some("server-boost-subtitle"),
		|_| {},
	);
	design::card(ui, |ui| {
		let p = design::palette(ui);
		ui.horizontal(|ui| {
			ui.label(
				design::semibold(
					ui,
					crate::i18n::translate_count("server-boost-count", draft.boosts as usize, &[]),
					16.0,
				)
				.color(p.text_strong),
			);
		});
		ui.add_space(10.0);
		level_meter(ui, draft);
	});
	ui.add_space(20.0);
	design::card(ui, |ui| {
		design::switch(
			ui,
			"server-boost-progress",
			Some("server-boost-progress-detail"),
			&mut draft.progress_bar,
		);
	});
	ui.add_space(20.0);
	let mut wanted = None;
	let unlocked = draft.boost_tier >= 2 || draft.has("BANNER");
	if background(
		ui,
		state,
		avatars,
		draft,
		banner,
		ServerFile::Banner,
		unlocked,
		choosing,
	) {
		wanted = Some(ServerFile::Banner);
	}
	ui.add_space(20.0);
	let unlocked = draft.boost_tier >= 1 || draft.has("INVITE_SPLASH");
	if background(
		ui,
		state,
		avatars,
		draft,
		splash,
		ServerFile::Splash,
		unlocked,
		choosing,
	) {
		wanted = Some(ServerFile::Splash);
	}
	ui.add_space(20.0);
	wanted
}
pub(super) fn vanity_unlocked(draft: &Settings) -> bool {
	draft.boost_tier >= 3 || draft.has("VANITY_URL")
}
pub(super) fn vanity_heading(ui: &mut egui::Ui, draft: &Settings) {
	design::section(
		ui,
		"server-boost-vanity",
		Some("server-boost-vanity-detail"),
	);
	if !vanity_unlocked(draft) {
		locked(ui, draft, "server-boost-needs-three", 3);
	}
}
#[allow(clippy::too_many_arguments)]
fn background(
	ui: &mut egui::Ui,
	state: &State,
	avatars: &mut Avatars,
	draft: &mut Settings,
	art: &mut Art,
	kind: ServerFile,
	unlocked: bool,
	choosing: bool,
) -> bool {
	let banner = kind == ServerFile::Banner;
	let (title, detail, need, level) = if banner {
		(
			"server-boost-banner",
			"server-boost-banner-detail",
			"server-boost-needs-two",
			2,
		)
	} else {
		(
			"server-boost-splash",
			"server-boost-splash-detail",
			"server-boost-needs-one",
			1,
		)
	};
	design::section(ui, title, Some(detail));
	if !unlocked {
		locked(ui, draft, need, level);
		return false;
	}
	let current = if banner {
		&mut draft.banner
	} else {
		&mut draft.splash
	};
	let mut change = false;
	design::card(ui, |ui| {
		let p = design::palette(ui);
		ui.horizontal_top(|ui| {
			ui.spacing_mut().item_spacing.x = 16.0;
			let width = (ui.available_width() * 0.5).clamp(120.0, 288.0);
			let (rect, _) =
				ui.allocate_exact_size(egui::vec2(width, width * 9.0 / 16.0), egui::Sense::hover());
			let texture = art.preview.clone().or_else(|| {
				let hash = current.as_ref()?;
				let kind = if banner { "banner" } else { "splash" };
				avatars
					.guild_banner(
						ui.ctx(),
						format!("{kind}-{}-{hash}", draft.guild),
						false,
						color(draft.banner_color.unwrap_or(0x2153dc)),
						state.demo,
					)
					.ok()
			});
			ui.painter().rect(
				rect,
				8,
				p.base,
				egui::Stroke::new(1.0, p.border),
				egui::StrokeKind::Inside,
			);
			if let Some(texture) = &texture {
				egui::Image::from_texture(texture)
					.uv(cover(texture.resolution_vec2(), rect.size()))
					.corner_radius(8)
					.paint_at(ui, rect);
			} else {
				crate::icons::paint(
					ui.painter(),
					Icon::Image,
					egui::Rect::from_center_size(rect.center(), Vec2::splat(28.0)),
					p.muted,
				);
			}
			ui.vertical(|ui| {
				ui.spacing_mut().item_spacing.y = 8.0;
				change = ui
					.add_enabled_ui(!choosing, |ui| {
						design::button(ui, "server-boost-choose", design::ButtonKind::Primary)
					})
					.inner
					.clicked();
				let present = current.is_some() || matches!(art.edit, Patch::Value(_));
				if present
					&& design::button(ui, "server-boost-remove", design::ButtonKind::Outline)
						.clicked()
				{
					*current = None;
					*art = Art::default();
				}
				design::hint(
					ui,
					if banner {
						"server-boost-banner-size"
					} else {
						"server-boost-splash-size"
					},
				);
			});
		});
	});
	change
}
/// The centered part of an image that fills `frame` without distortion.
fn cover(image: Vec2, frame: Vec2) -> egui::Rect {
	let scale = (frame.x / image.x.max(1.0)).max(frame.y / image.y.max(1.0));
	let shown = frame / (image * scale).max(Vec2::splat(1.0));
	egui::Rect::from_center_size(egui::pos2(0.5, 0.5), shown.min(Vec2::splat(1.0)))
}

// ---- Community ----

/// Locales Discord offers as a server's primary language, by their own names.
const LOCALES: [(&str, &str); 32] = [
	("id", "Bahasa Indonesia"),
	("da", "Dansk"),
	("de", "Deutsch"),
	("en-GB", "English, UK"),
	("en-US", "English, US"),
	("es-ES", "Español"),
	("es-419", "Español, LATAM"),
	("fr", "Français"),
	("hr", "Hrvatski"),
	("it", "Italiano"),
	("lt", "Lietuviškai"),
	("hu", "Magyar"),
	("nl", "Nederlands"),
	("no", "Norsk"),
	("pl", "Polski"),
	("pt-BR", "Português do Brasil"),
	("ro", "Română"),
	("fi", "Suomi"),
	("sv-SE", "Svenska"),
	("vi", "Tiếng Việt"),
	("tr", "Türkçe"),
	("cs", "Čeština"),
	("el", "Ελληνικά"),
	("bg", "Български"),
	("ru", "Pусский"),
	("uk", "Українська"),
	("hi", "हिन्दी"),
	("th", "ไทย"),
	("zh-CN", "中文"),
	("ja", "日本語"),
	("zh-TW", "繁體中文"),
	("ko", "한국어"),
];

#[derive(Default)]
pub(super) struct CommunityDraft {
	rules: Option<Id>,
	updates: Option<Id>,
	agreed: bool,
}

pub(super) fn community(
	ui: &mut egui::Ui,
	state: &State,
	draft: &mut Settings,
	baseline: &Settings,
	setup: &mut CommunityDraft,
) {
	ui.set_max_width(ui.available_width().min(850.0));
	if draft.community() {
		community_overview(ui, state, draft, baseline);
	} else {
		community_setup(ui, state, draft, baseline, setup);
	}
}
fn community_setup(
	ui: &mut egui::Ui,
	state: &State,
	draft: &mut Settings,
	baseline: &Settings,
	setup: &mut CommunityDraft,
) {
	design::page_header(
		ui,
		"server-community-enable-title",
		Some("server-community-enable-subtitle"),
		|_| {},
	);
	if baseline.community() {
		design::notice(
			ui,
			design::Level::Warning,
			"server-community-disabling-note",
		);
		ui.add_space(16.0);
	}
	design::card(ui, |ui| {
		for (index, (icon, title, detail)) in [
			(
				Icon::ChartBar,
				"server-community-grow",
				"server-community-grow-detail",
			),
			(
				Icon::People,
				"server-community-engage",
				"server-community-engage-detail",
			),
			(
				Icon::Bell,
				"server-community-updates",
				"server-community-updates-detail",
			),
		]
		.into_iter()
		.enumerate()
		{
			if index > 0 {
				design::card_divider(ui);
			}
			ui.horizontal(|ui| {
				let p = design::palette(ui);
				ui.spacing_mut().item_spacing.x = 14.0;
				crate::server_tools::icon_disc(ui, icon);
				ui.vertical(|ui| {
					ui.spacing_mut().item_spacing.y = 2.0;
					ui.add(
						egui::Label::new(design::medium(ui, t(title), 15.0).color(p.text_strong))
							.wrap(),
					);
					ui.add(
						egui::Label::new(RichText::new(t(detail)).size(13.0).color(p.muted)).wrap(),
					);
				});
			});
		}
	});
	ui.add_space(24.0);
	design::section(
		ui,
		"server-community-setup",
		Some("server-community-setup-detail"),
	);
	design::card(ui, |ui| {
		channel_rows(
			ui,
			state,
			draft.guild,
			&mut setup.rules,
			&mut setup.updates,
			"server-community-create-channel",
		);
	});
	ui.add_space(24.0);
	design::section(
		ui,
		"server-community-changes",
		Some("server-community-changes-detail"),
	);
	design::card(ui, |ui| {
		let p = design::palette(ui);
		ui.spacing_mut().item_spacing.y = 8.0;
		for text in [
			"server-community-change-verification",
			"server-community-change-filter",
			"server-community-change-notifications",
		] {
			ui.horizontal(|ui| {
				ui.spacing_mut().item_spacing.x = 8.0;
				let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
				crate::icons::paint(ui.painter(), Icon::Check, rect, p.positive);
				ui.add(egui::Label::new(RichText::new(t(text)).size(14.0).color(p.text)).wrap());
			});
		}
		design::hint(ui, "server-community-review-everyone");
	});
	ui.add_space(20.0);
	design::card(ui, |ui| {
		design::switch(
			ui,
			"server-community-agree",
			Some("server-community-agree-detail"),
			&mut setup.agreed,
		);
		if design::text_action(ui, "server-community-guidelines").clicked() {
			ui.ctx()
				.open_url(egui::OpenUrl::new_tab("https://discord.com/guidelines"));
		}
	});
	ui.add_space(16.0);
	if ui
		.add_enabled_ui(setup.agreed, |ui| {
			design::button(ui, "server-community-enable", design::ButtonKind::Primary)
		})
		.inner
		.clicked()
	{
		draft.rules_channel_id = setup.rules;
		draft.updates_channel_id = setup.updates;
		draft.enable_community();
		*setup = CommunityDraft::default();
	}
}
fn community_overview(ui: &mut egui::Ui, state: &State, draft: &mut Settings, baseline: &Settings) {
	design::page_header(
		ui,
		"server-community-title",
		Some("server-community-subtitle"),
		|_| {},
	);
	if !baseline.community() {
		design::notice(ui, design::Level::Info, "server-community-save-to-finish");
		ui.add_space(16.0);
	}
	design::card(ui, |ui| {
		channel_rows(
			ui,
			state,
			draft.guild,
			&mut draft.rules_channel_id,
			&mut draft.updates_channel_id,
			"server-safety-channel-none",
		);
		design::card_divider(ui);
		design::row(
			ui,
			"server-community-language",
			Some("server-community-language-detail"),
			|ui| {
				let current = LOCALES
					.iter()
					.find(|(code, _)| *code == draft.locale)
					.map_or(draft.locale.clone(), |(_, name)| (*name).to_owned());
				design::Select::from_id_salt("server-locale")
					.selected_text(current)
					.width(240.0_f32.min(ui.available_width()))
					.show_ui(ui, |ui| {
						for (code, name) in LOCALES {
							ui.selectable_value(&mut draft.locale, code.to_owned(), name);
						}
					});
			},
		);
	});
	ui.add_space(24.0);
	design::card(ui, |ui| {
		design::row(
			ui,
			"server-community-disable",
			Some("server-community-disable-detail"),
			|ui| {
				if design::button(ui, "server-community-disable", design::ButtonKind::Danger)
					.clicked()
				{
					draft.set(settings::COMMUNITY, false);
					// Undoing an unsaved setup also drops the channels it would have created.
					for id in [&mut draft.rules_channel_id, &mut draft.updates_channel_id] {
						if *id == Some(settings::CREATE_CHANNEL) {
							*id = None;
						}
					}
				}
			},
		);
	});
}
fn channel_rows(
	ui: &mut egui::Ui,
	state: &State,
	guild: Id,
	rules: &mut Option<Id>,
	updates: &mut Option<Id>,
	none: &str,
) {
	for (salt, title, detail, id) in [
		(
			"community-rules",
			"server-community-rules-channel",
			"server-community-rules-channel-detail",
			rules,
		),
		(
			"community-updates",
			"server-community-updates-channel",
			"server-community-updates-channel-detail",
			updates,
		),
	] {
		if salt == "community-updates" {
			design::card_divider(ui);
		}
		design::row(ui, title, Some(detail), |ui| {
			crate::server_settings::pick_channel(ui, state, guild, salt, id, none, false);
		});
	}
}

// ---- Safety ----

/// Moderation switches under the verification and filter levels. Returns a requested change of
/// the two-factor requirement, which is not part of the saved draft.
pub(super) fn moderation(
	ui: &mut egui::Ui,
	state: &State,
	draft: &mut Settings,
	busy: bool,
) -> Option<bool> {
	let mut mfa = None;
	ui.add_space(24.0);
	design::section(ui, "server-safety-moderators", None);
	design::card(ui, |ui| {
		let owner = state.owns_guild(draft.guild);
		let mut required = draft.moderator_mfa;
		ui.add_enabled_ui(owner && !busy, |ui| {
			if design::switch(
				ui,
				"server-safety-mfa",
				Some(if owner {
					"server-safety-mfa-detail"
				} else {
					"server-safety-mfa-owner"
				}),
				&mut required,
			)
			.changed()
			{
				mfa = Some(required);
			}
		});
		design::card_divider(ui);
		let mut admin = draft.has(settings::PRUNE_REQUIRES_ADMIN);
		if design::switch(
			ui,
			"server-safety-prune",
			Some("server-safety-prune-detail"),
			&mut admin,
		)
		.changed()
		{
			draft.set(settings::PRUNE_REQUIRES_ADMIN, admin);
		}
		design::card_divider(ui);
		let community = draft.community();
		let mut listed = community || draft.has(settings::MEMBER_LIST);
		ui.add_enabled_ui(!community, |ui| {
			if design::switch(
				ui,
				"server-safety-members",
				Some(if community {
					"server-safety-members-community"
				} else {
					"server-safety-members-detail"
				}),
				&mut listed,
			)
			.changed()
			{
				draft.set(settings::MEMBER_LIST, listed);
			}
		});
	});
	ui.add_space(24.0);
	design::section(
		ui,
		"server-safety-alerts",
		Some("server-safety-alerts-detail"),
	);
	design::card(ui, |ui| {
		design::row(
			ui,
			"server-safety-channel",
			Some("server-safety-channel-detail"),
			|ui| {
				crate::server_settings::pick_channel(
					ui,
					state,
					draft.guild,
					"server-safety",
					&mut draft.safety_channel_id,
					"server-safety-channel-none",
					false,
				);
			},
		);
		design::card_divider(ui);
		let ready = draft.safety_channel_id.is_some() || draft.community();
		let mut alerts = draft.activity_alerts();
		ui.add_enabled_ui(ready || alerts, |ui| {
			if design::switch(
				ui,
				"server-safety-activity",
				Some(if ready {
					"server-safety-activity-detail"
				} else {
					"server-safety-activity-needs-channel"
				}),
				&mut alerts,
			)
			.changed()
			{
				draft.set_activity_alerts(alerts);
			}
		});
	});
	mfa
}
